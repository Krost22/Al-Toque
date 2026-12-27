//! Enlace permanente con cada compañero de confianza que está en línea.
//!
//! Al conectarse, cada lado manda lo que al otro le falta del chat, y después los mensajes llegan al momento. También dice cuál
//! es su foto de perfil, y manda la imagen solo si el otro no la tiene. Hay una sola
//! conexión por pareja: si los dos marcan a la vez, queda la que inició el equipo de identificador menor. Una señal de vida
//! cada 15 s detecta las conexiones muertas (por ejemplo, al cambiar de red) y el enlace se rehace con la dirección nueva.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddrV4;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, TimeDelta, Utc};
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use super::ChatStore;
use crate::bus::Event;
use crate::error::{Error, Result};
use crate::protocol::messages::{
    CallMe, ChatAck, ChatSync, ChatWire, Farewell, Hello, Ping, PortraitAsk, PortraitIs, caps, purposes,
};
use crate::protocol::{FrameType, PeerConnection};
use crate::security::{same_bytes, visuals};
use crate::shared::Shared;
use crate::{log, portraits};

const PING_INTERVAL: Duration = Duration::from_secs(15);
const DEAD_AFTER: Duration = Duration::from_secs(45);
/// Tras un cambio de red, cuánto se espera a que un enlace dé señales antes de rehacerlo.
const SUSPECT_TIMEOUT: Duration = Duration::from_secs(8);
const TICK: Duration = Duration::from_secs(3);
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
const BACKOFF: [u64; 6] = [2, 4, 8, 15, 30, 60];
/// Dos enlaces que nacen con menos de esto de diferencia son los dos lados marcando a la vez.
const SIMULTANEOUS: Duration = Duration::from_secs(5);
/// A un equipo que no habla el enlace se le vuelve a probar cada 10 minutos.
const INCOMPATIBLE_BACKOFF: u64 = 600;

struct Link {
    conn: Arc<PeerConnection>,
    peer: String,
    outgoing: bool,
    created: Instant,
    /// Cuánto va atrasado su reloj respecto al de aquí.
    clock_gap: TimeDelta,
    /// Si no da señales antes de este momento, se da por muerto.
    deadline: Mutex<Instant>,
    /// Hasta qué número de mis mensajes ya mandé por este enlace; `None` hasta que llegue su primer CHAT_SYNC.
    sent_up_to: tokio::sync::Mutex<Option<i64>>,
    /// Su versión entiende las fotos de perfil.
    portraits: bool,
    /// Y sabe llamar cuando se le pide.
    calls_back: bool,
    /// La foto que se le pidió y todavía no llega.
    asked: Mutex<Option<String>>,
    cancel: CancellationToken,
}

impl Link {
    fn new(conn: Arc<PeerConnection>, outgoing: bool, hello: &Hello) -> Arc<Self> {
        let now = Instant::now();
        Arc::new(Self {
            peer: conn.remote_id.clone(),
            conn,
            outgoing,
            created: now,
            clock_gap: hello.clock_gap(Utc::now()),
            deadline: Mutex::new(now + DEAD_AFTER),
            sent_up_to: tokio::sync::Mutex::new(None),
            portraits: hello.has(caps::PORTRAIT),
            calls_back: hello.has(caps::CALLBACK),
            asked: Mutex::default(),
            cancel: CancellationToken::new(),
        })
    }

    fn heard(&self) {
        *self.deadline.lock() = Instant::now() + DEAD_AFTER;
    }

    fn silence(&self) -> Duration {
        DEAD_AFTER.saturating_sub(self.deadline.lock().saturating_duration_since(Instant::now()))
    }
}

#[derive(Default)]
struct Retry {
    failures: usize,
    next: Option<Instant>,
}

#[derive(Default)]
struct State {
    links: HashMap<String, Arc<Link>>,
    retries: HashMap<String, Retry>,
    dialing: HashSet<String>,
    /// Desde cuándo no hay enlace con quien lo tenía.
    lost: HashMap<String, DateTime<Utc>>,
}

pub struct LinkService {
    shared: Arc<Shared>,
    chats: Arc<ChatStore>,
    state: Mutex<State>,
    stop: CancellationToken,
}

/// Por qué terminó un intento de enlace.
enum DialError {
    Failed,
    /// Es una versión sin chats.
    Incompatible,
}

impl LinkService {
    pub fn new(shared: Arc<Shared>, chats: Arc<ChatStore>) -> Arc<Self> {
        Arc::new(Self { shared, chats, state: Mutex::default(), stop: CancellationToken::new() })
    }

    pub fn start(self: &Arc<Self>) {
        let this = self.clone();
        self.shared.runtime.spawn(self.stop.clone().run_until_cancelled_owned(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            loop {
                this.tick();
                tokio::time::sleep(TICK).await;
            }
        }));
    }

    pub fn is_linked(&self, peer: &str) -> bool {
        self.state.lock().links.contains_key(peer)
    }

    pub fn count(&self) -> usize {
        self.state.lock().links.len()
    }

    /// Intentar enlazar ya con ese compañero (acaba de aparecer o hay algo que mandarle).
    pub fn kick(self: &Arc<Self>, peer: &str) {
        self.state.lock().retries.remove(peer);
        self.try_dial(peer);
    }

    /// Hay mensajes nuevos para ese compañero: si está enlazado, salen ya; si no, en cuanto se enlace.
    pub fn push(self: &Arc<Self>, peer: &str) {
        let link = self.state.lock().links.get(peer).cloned();
        match link {
            Some(link) => {
                let this = self.clone();
                self.shared.runtime.spawn(async move {
                    if this.push_through(&link).await.is_err() {
                        link.cancel.cancel();
                    }
                });
            }
            None => self.kick(peer),
        }
    }

    /// Cambió la foto de este equipo: que lo sepan los que están enlazados. Los demás se enteran al enlazarse.
    pub fn announce_portrait(self: &Arc<Self>) {
        let links: Vec<_> = self.state.lock().links.values().cloned().collect();
        for link in links {
            let this = self.clone();
            self.shared.runtime.spawn(async move {
                if this.tell_portrait(&link).await.is_err() {
                    link.cancel.cancel();
                }
            });
        }
    }

    /// Le pide a ese compañero que llame a este puerto. Falso si no hay enlace o su versión no sabe.
    pub fn ask_to_call(&self, peer: &str, port: u16) -> bool {
        let Some(link) = self.state.lock().links.get(peer).filter(|link| link.calls_back).cloned() else { return false };
        self.shared.runtime.spawn(async move {
            if link.conn.send(FrameType::CallMe, &CallMe { port }).await.is_err() {
                link.cancel.cancel();
            }
        });
        true
    }

    /// Ese equipo ya no es de confianza.
    pub fn drop_link(&self, peer: &str) {
        if let Some(link) = self.state.lock().links.get(peer) {
            link.cancel.cancel();
        }
    }

    /// La red cambió: cada enlace debe responder enseguida o se rehace.
    pub fn check_all(&self) {
        let links: Vec<_> = self.state.lock().links.values().cloned().collect();
        for link in links {
            {
                let mut deadline = link.deadline.lock();
                *deadline = (*deadline).min(Instant::now() + SUSPECT_TIMEOUT);
            }
            self.shared.runtime.spawn(async move { link.conn.try_send(FrameType::Ping, &Ping::default()).await });
        }
    }

    // ── Marcar ──────────────────────────────────────────────────────────────────

    fn tick(self: &Arc<Self>) {
        let now = Instant::now();
        let dead: Vec<_> = self.state.lock().links.values().filter(|l| *l.deadline.lock() < now).cloned().collect();
        for link in dead {
            log::write(format!("Enlace sin respuesta, se rehace: {}", visuals::short_code(&link.peer)));
            link.cancel.cancel();
        }
        for peer in self.shared.trust.all() {
            self.try_dial(&peer.device_id);
        }
    }

    fn try_dial(self: &Arc<Self>, peer: &str) {
        if self.stop.is_cancelled() || self.shared.peers.supports_chat(peer) == Some(false) {
            return;
        }
        let Some(trusted) = self.shared.trust.find(peer) else { return };
        let Some((addr, _)) = self.shared.peers.resolve(peer) else { return };
        {
            let mut state = self.state.lock();
            let waiting = state.retries.get(peer).and_then(|r| r.next).is_some_and(|next| Instant::now() < next);
            if waiting || state.links.contains_key(peer) || !state.dialing.insert(peer.to_owned()) {
                return;
            }
        }
        let (this, peer) = (self.clone(), peer.to_owned());
        self.shared.runtime.spawn(async move {
            let dialed = this.dial(addr, trusted.public_key).await;
            {
                let mut state = this.state.lock();
                state.dialing.remove(&peer);
                if let Err(reason) = &dialed {
                    // Se cortó el enlace y tampoco contesta: se apagó sin despedirse (o se quedó sin red).
                    if let Some(since) = state.lost.remove(&peer) {
                        this.shared.peers.on_lost(&peer, since);
                    }
                    let retry = state.retries.entry(peer).or_default();
                    let seconds = match reason {
                        DialError::Incompatible => INCOMPATIBLE_BACKOFF,
                        DialError::Failed => BACKOFF[retry.failures.min(BACKOFF.len() - 1)],
                    };
                    retry.failures += 1;
                    retry.next = Some(Instant::now() + Duration::from_secs(seconds));
                }
            }
            if let Ok(Some(link)) = dialed {
                this.run(link).await;
            }
        });
    }

    /// `None` si ya había un enlace mejor.
    async fn dial(&self, addr: SocketAddrV4, key: Vec<u8>) -> Result<Option<Arc<Link>>, DialError> {
        let accept = Arc::new(move |seen: &[u8]| same_bytes(seen, &key));
        let conn = PeerConnection::connect(addr.into(), &self.shared.identity, accept).await.map_err(|_| DialError::Failed)?;
        let greeting = async {
            conn.send(FrameType::Hello, &self.shared.hello(purposes::LINK)).await?;
            conn.expect(HELLO_TIMEOUT, &[FrameType::Hello]).await?.parse::<Hello>()
        };
        match greeting.await {
            Ok(hello) if hello.purpose == purposes::LINK => {
                self.shared.peer_verified(&conn.remote_id, Some(addr), &hello);
                let link = Link::new(Arc::new(conn), true, &hello);
                Ok(self.register(&link).then_some(link))
            }
            Ok(_) | Err(Error::Closed) => Err(DialError::Incompatible),
            Err(_) => Err(DialError::Failed),
        }
    }

    // ── Aceptar ─────────────────────────────────────────────────────────────────

    /// Un compañero de confianza abrió el enlace. Vuelve cuando el enlace termina.
    pub async fn accept(&self, conn: Arc<PeerConnection>, hello: &Hello) {
        // Antes que nada: su hora vale para cuando llegó.
        let link = Link::new(conn.clone(), false, hello);
        if self.stop.is_cancelled() || conn.send(FrameType::Hello, &self.shared.hello(purposes::LINK)).await.is_err() {
            return;
        }
        if self.register(&link) {
            self.run(link).await;
        } else {
            conn.try_send(FrameType::Bye, &Farewell::default()).await;
            conn.close().await;
        }
    }

    // ── Un enlace por pareja ────────────────────────────────────────────────────

    fn register(&self, link: &Arc<Link>) -> bool {
        let replaced = {
            let mut state = self.state.lock();
            let existing = state.links.get(&link.peer);
            if self.stop.is_cancelled() || existing.is_some_and(|existing| !self.prefer(link, existing)) {
                return false;
            }
            state.retries.remove(&link.peer);
            state.lost.remove(&link.peer);
            state.links.insert(link.peer.clone(), link.clone())
        };
        log::write(format!(
            "Enlace con {} ({}).",
            visuals::short_code(&link.peer),
            if link.outgoing { "saliente" } else { "entrante" }
        ));
        match replaced {
            Some(old) => old.cancel.cancel(),
            None => self.shared.bus.emit(Event::Presence(link.peer.clone())),
        }
        true
    }

    fn prefer(&self, candidate: &Link, existing: &Link) -> bool {
        let canonical = |l: &Link| l.outgoing == (self.shared.identity.device_id < l.peer);
        prefer(canonical(candidate), canonical(existing), existing.created.elapsed(), existing.silence())
    }

    fn unregister(&self, link: &Arc<Link>) {
        {
            let mut state = self.state.lock();
            if !state.links.get(&link.peer).is_some_and(|current| Arc::ptr_eq(current, link)) {
                return;
            }
            state.links.remove(&link.peer);
            // Se vuelve a intentar enseguida (cambio de red, el otro se reinició).
            state.retries.remove(&link.peer);
            state.lost.insert(link.peer.clone(), Utc::now());
        }
        self.shared.bus.emit(Event::Presence(link.peer.clone()));
    }

    // ── Conversación por el enlace ──────────────────────────────────────────────

    async fn run(&self, link: Arc<Link>) {
        let ping = async {
            loop {
                tokio::time::sleep(PING_INTERVAL).await;
                link.conn.send(FrameType::Ping, &Ping::default()).await?;
            }
        };
        let result = tokio::select! {
            () = self.stop.cancelled() => Ok(()),
            () = link.cancel.cancelled() => Ok(()),
            result = self.talk(&link) => result,
            result = ping => result,
        };
        if let Err(error) = result {
            log::write(format!("Enlace con {} cerrado: {error}", visuals::short_code(&link.peer)));
        }
        self.unregister(&link);
        link.conn.close().await;
        link.conn.abort();
    }

    async fn talk(&self, link: &Link) -> Result<()> {
        let (conn, peer) = (&link.conn, link.peer.as_str());
        conn.send(FrameType::ChatSync, &ChatSync { have_yours: self.chats.their_up_to(peer) }).await?;
        self.tell_portrait(link).await?;
        while let Some(frame) = conn.read_or_end(DEAD_AFTER).await? {
            link.heard();
            match frame.kind {
                // "Tengo tus mensajes hasta el N": va todo lo posterior.
                FrameType::ChatSync => {
                    let have = frame.parse::<ChatSync>()?.have_yours;
                    self.chats.catch_up(peer, have)?;
                    // También confirma la entrega: si un acuse se perdió al cambiar de enlace, aquí se recupera.
                    self.chats.mark_delivered(peer, have);
                    *link.sent_up_to.lock().await = Some(have);
                    self.push_through(link).await?;
                }
                FrameType::ChatMessage => {
                    let wire = frame.parse::<ChatWire>()?;
                    let time = wire.time.checked_add_signed(link.clock_gap).unwrap_or(wire.time);
                    self.chats.add_remote(peer, ChatWire { time, ..wire })?;
                    conn.send(FrameType::ChatAck, &ChatAck { received: self.chats.their_up_to(peer) }).await?;
                }
                FrameType::ChatAck => self.chats.mark_delivered(peer, frame.parse::<ChatAck>()?.received),
                FrameType::Ping => conn.send(FrameType::Pong, &Ping::default()).await?,
                FrameType::Pong => {}
                FrameType::PortraitIs => {
                    let hash = frame.parse::<PortraitIs>()?.hash.filter(|h| portraits::is_hash(h));
                    let missing = hash.clone().filter(|h| !self.shared.portraits.has(h));
                    link.asked.lock().clone_from(&missing);
                    match missing {
                        Some(hash) => conn.send(FrameType::PortraitAsk, &PortraitAsk { hash }).await?,
                        None => self.keep_portrait(peer, hash, None).await,
                    }
                }
                FrameType::PortraitAsk => {
                    let asked = frame.parse::<PortraitAsk>()?.hash;
                    // Si ya es otra, el aviso de la nueva va en camino.
                    if self.my_portrait().as_ref() == Some(&asked)
                        && let Some(jpeg) = self.shared.portraits.read(&asked)
                    {
                        conn.send_bytes(FrameType::Portrait, &jpeg).await?;
                    }
                }
                FrameType::Portrait => {
                    let hash = portraits::hash_of(&frame.payload);
                    let asked = link.asked.lock().take_if(|asked| *asked == hash);
                    if asked.is_some() {
                        self.keep_portrait(peer, asked, Some(frame.payload)).await;
                    }
                }
                FrameType::CallMe => {
                    if let Some(addr) = conn.at_port(frame.parse::<CallMe>()?.port) {
                        self.shared.calls.asked_by(peer, addr);
                    }
                }
                FrameType::Bye => return Ok(()),
                other => return Err(Error::protocol(format!("mensaje inesperado en el enlace: {other:?}"))),
            }
        }
        Ok(())
    }

    async fn push_through(&self, link: &Link) -> Result<()> {
        // Con el candado puesto: dos envíos a la vez no repiten ni desordenan mensajes.
        let mut sent = link.sent_up_to.lock().await;
        let Some(up_to) = *sent else { return Ok(()) };
        for m in self.chats.own_after(&link.peer, up_to) {
            let wire = ChatWire { id: m.id, seq: m.seq, time: m.time, text: m.text.unwrap_or_default() };
            link.conn.send(FrameType::ChatMessage, &wire).await?;
            *sent = Some(m.seq);
        }
        Ok(())
    }

    fn my_portrait(&self) -> Option<String> {
        self.shared.settings.read(|s| s.portrait.clone())
    }

    /// Dice cuál es la foto de este equipo. Si cambió mientras se decía, se repite: lo último que oye el otro es lo que vale.
    async fn tell_portrait(&self, link: &Link) -> Result<()> {
        if !link.portraits {
            return Ok(());
        }
        loop {
            let mine = self.my_portrait();
            link.conn.send(FrameType::PortraitIs, &PortraitIs { hash: mine.clone() }).await?;
            if self.my_portrait() == mine {
                return Ok(());
            }
        }
    }

    /// Una foto que no se pudo abrir no es motivo para cortar el chat: se sigue viendo lo que había.
    async fn keep_portrait(&self, peer: &str, hash: Option<String>, jpeg: Option<Vec<u8>>) {
        let (shared, id) = (self.shared.clone(), peer.to_owned());
        let kept = tokio::task::spawn_blocking(move || shared.set_portrait_of(&id, hash, jpeg.as_deref())).await;
        if let Ok(Err(error)) = kept {
            log::write(format!("No se pudo guardar la foto de {}: {error}", visuals::short_code(peer)));
        }
    }

    /// Cierra los enlaces y espera un momento a que terminen limpios.
    pub async fn shutdown(&self) {
        self.stop.cancel();
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.count() > 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// ¿Se queda el enlace nuevo? Cada lado marca solo cuando no tiene enlace, así que un enlace nuevo sobre uno que ya tiene
/// unos segundos significa que el otro perdió el viejo (cambió de red, se reinició): el nuevo lo reemplaza. Si los dos
/// marcan a la vez, manda el que inició el identificador menor; entre dos del mismo tipo, el más nuevo. Un enlace callado
/// hace rato siempre se reemplaza.
fn prefer(candidate_canonical: bool, existing_canonical: bool, age: Duration, silence: Duration) -> bool {
    silence > 2 * PING_INTERVAL || age > SIMULTANEOUS || candidate_canonical || !existing_canonical
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_enlace_por_pareja() {
        let s = Duration::from_secs;
        // Los dos marcan a la vez: queda el que inició el identificador menor.
        assert!(prefer(true, false, s(1), s(0)));
        assert!(!prefer(false, true, s(1), s(0)));
        // Entre dos del mismo tipo, el más nuevo.
        assert!(prefer(true, true, s(1), s(0)));
        assert!(prefer(false, false, s(1), s(0)));
        // El otro perdió el enlace viejo.
        assert!(prefer(false, true, s(6), s(0)));
        assert!(prefer(false, true, s(1), s(31)));
    }
}
