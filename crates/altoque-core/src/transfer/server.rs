//! Lado receptor: ofertas, emparejamientos, enlaces y conexiones de datos. Solo acepta datos dentro de una sesión aceptada
//! y con un token válido.

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddrV4;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use parking_lot::Mutex;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::task::{JoinHandle, spawn_blocking};
use tokio_util::sync::CancellationToken;

use super::incoming::{IncomingFile, ensure_directories};
use super::names::Rules;
use super::offer::{Answer, IncomingOffer};
use super::session::{ReceiveSession, ReceiveState, Turn};
use super::{COMMON_FILES, Direction, PlannedFile, ReceivePlan, TransferInfo, TransferState, missing_space};
use crate::activity::Activity;
use crate::bus::Event;
use crate::chat::LinkService;
use crate::discovery::network;
use crate::error::{Code, Error, Result, codes};
use crate::log;
use crate::pairing::PairingService;
use crate::protocol::frames::MAX_CHUNK;
use crate::protocol::messages::{
    CallMe, Decision, DecisionResult, ErrorMessage, Farewell, FileEnd, FileResult, Hello, Offer, Queued, StreamOpen, caps,
    purposes,
};
use crate::protocol::{FrameType, Listener, ListenerConfig, PeerConnection, Secured, tls};
use crate::security::{base32, keys, visuals};
use crate::shared::Shared;
use crate::storage::{ConflictPolicy, ReceiveMode};

pub const OFFER_TIMEOUT: Duration = Duration::from_secs(120);
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(10);
const FOREVER: Duration = Duration::from_secs(86_400);
/// Cuánto espera una recepción en pausa a que el emisor vuelva (cambio de red, suspensión breve).
const PARK_TIMEOUT: Duration = Duration::from_secs(300);
/// Lo que se acepta solo se recibe de a pocos; lo demás espera su turno.
const RECEIVING_AT_ONCE: usize = 3;
/// Envíos de un mismo compañero que pueden estar esperando.
const MAX_WAITING_FROM_CONTACT: usize = 20;
/// Un desconocido no puede llenar la pantalla de solicitudes: una a la vez cada uno, y estas entre todos.
const MAX_WAITING_FROM_STRANGERS: usize = 3;
const MAX_OFFERS_PER_MINUTE: usize = 5;
/// Cada cuánto se le recuerda a quien está en la fila que sigue en ella.
const QUEUED_EVERY: Duration = Duration::from_secs(30);
/// Las versiones que no entienden la fila se cansan de esperar a los 135 segundos: antes se les dice que se está ocupado.
const PATIENCE_OF_OLDER: Duration = Duration::from_secs(100);
/// Un compañero puede mandar muchas cosas seguidas; esto solo frena a un programa que se volvió loco.
const MAX_FROM_CONTACT: usize = 60;
const REMEMBERED_CANCELS: usize = 64;
/// Conexiones abiertas a la vez con quienes pidieron que se les llame.
const MAX_CALLS_BACK: usize = 64;
/// Lo que llega en un anuncio lo pudo escribir cualquiera: por ahí no se llama a más de estos por minuto.
const MAX_HEARD_CALLS: usize = 30;
/// Archivos que se terminan de guardar a la vez por conexión: con miles de archivos chicos, el disco no frena a la red.
const PARALLEL_SAVES: usize = 8;

/// Cómo terminó el canal de control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gone {
    Cancel,
    Bye,
    Closed,
    Protocol,
}

pub struct TransferServer {
    shared: Arc<Shared>,
    pairing: Arc<PairingService>,
    links: Arc<LinkService>,
    activity: Arc<Activity>,
    listener: Mutex<Option<Listener>>,
    sessions: Mutex<HashMap<String, Arc<ReceiveSession>>>,
    places: Arc<Semaphore>,
    offer_times: Mutex<HashMap<String, VecDeque<Instant>>>,
    /// Lo que se canceló aquí. Si el emisor no se enteró, creerá que fue un corte y querrá seguir.
    cancelled: Mutex<VecDeque<String>>,
    calls_back: Arc<Semaphore>,
    park_timeout: Mutex<Duration>,
    stop: CancellationToken,
}

impl TransferServer {
    pub fn new(shared: Arc<Shared>, pairing: Arc<PairingService>, links: Arc<LinkService>, activity: Arc<Activity>) -> Arc<Self> {
        let this = Arc::new(Self {
            shared,
            pairing,
            links,
            activity,
            listener: Mutex::new(None),
            sessions: Mutex::default(),
            places: Arc::new(Semaphore::new(RECEIVING_AT_ONCE)),
            offer_times: Mutex::default(),
            cancelled: Mutex::default(),
            calls_back: Arc::new(Semaphore::new(MAX_CALLS_BACK)),
            park_timeout: Mutex::new(PARK_TIMEOUT),
            stop: CancellationToken::new(),
        });
        let watchdog = Arc::downgrade(&this);
        let stop = this.stop.clone();
        this.shared.runtime.spawn(stop.run_until_cancelled_owned(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                let Some(server) = watchdog.upgrade() else { return };
                server.check_idle();
            }
        }));
        this
    }

    pub fn port(&self) -> Option<u16> {
        self.listener.lock().as_ref().map(|l| l.port)
    }

    pub fn has_active_sessions(&self) -> bool {
        self.sessions.lock().values().any(|s| s.is_active())
    }

    pub fn listen(self: &Arc<Self>, preferred_port: u16) {
        let mut listener = self.listener.lock();
        if listener.is_some() {
            return;
        }
        let (keys, shared, handler) = (self.clone(), self.shared.clone(), self.clone());
        let config = ListenerConfig {
            identity: self.shared.identity.clone(),
            alpn: vec![tls::PEER_ALPN],
            allow_key: Arc::new(move |key| keys.allows_key(key)),
            allow_local: Arc::new(move |ip| network::is_eligible(ip, shared.settings.read(|s| s.exclude_virtual_adapters))),
            handler: Arc::new(move |secured| {
                let server = handler.clone();
                Box::pin(async move { server.handle(secured).await })
            }),
        };
        let _runtime = self.shared.runtime.enter();
        match Listener::start(preferred_port, config) {
            Ok(l) => {
                self.shared.set_listening(Some(l.port));
                *listener = Some(l);
            }
            Err(error) => log::write(format!("No se pudo escuchar: {error}")),
        }
    }

    /// Deja de aceptar conexiones nuevas; las sesiones en curso siguen.
    pub fn stop_listening(&self) {
        self.shared.set_listening(None);
        self.listener.lock().take();
    }

    /// Si el usuario (o el servidor de la red) cancela la recepción, se avisa al emisor y se descarta lo recibido.
    async fn watch_cancel(self: Arc<Self>, session: Arc<ReceiveSession>) {
        tokio::select! {
            () = session.finished.cancelled() => return,
            () = session.info.cancel.cancelled() => {}
        }
        {
            let mut cancelled = self.cancelled.lock();
            cancelled.push_front(session.id.clone());
            cancelled.truncate(REMEMBERED_CANCELS);
        }
        if let Some(control) = session.control() {
            control.try_send(FrameType::Cancel, &session.info.farewell()).await;
        }
        session.fail(codes::CANCELLED, None);
        self.finish(&session);
    }

    pub fn shutdown(&self) {
        self.stop_listening();
        self.stop.cancel();
        let sessions: Vec<_> = self.sessions.lock().values().cloned().collect();
        sessions.iter().for_each(|s| s.fail(codes::CANCELLED, None));
    }

    /// Política durante el apretón de manos: si no pasa, se corta sin revelar nada.
    fn allows_key(&self, key: &[u8]) -> bool {
        let id = keys::device_id(key);
        if id == self.shared.identity.device_id || self.shared.is_blocked(&id) {
            return false;
        }
        self.shared.trust.is_trusted_key(key)
            || self.is_open_to(&id)
            || self.sessions.lock().values().any(|s| s.is_active() && s.is_sender(key))
    }

    /// ¿Se atiende a ese equipo aunque no sea un compañero?
    fn is_open_to(&self, id: &str) -> bool {
        self.shared.effective_mode() == ReceiveMode::Everyone
            || self.pairing.is_window_open()
            // Un equipo cercano puede pedir conectarse, y más si aquí también se quiere (solo sirve para emparejar: lo demás exige
            // confianza).
            || self.shared.accepts_request_from(id)
            || self.pairing.expects(id)
            || self.shared.calls.expects(id)
    }

    /// Ese equipo no llega a este y pide que se le llame ahí. La conexión se atiende como si la hubiera abierto él. `heard`: lo pidió
    /// en la respuesta a un anuncio, donde nada prueba que sea él.
    pub fn call_back(self: &Arc<Self>, id: &str, addr: SocketAddrV4, heard: bool) {
        // Quien no recibe, así tampoco.
        let welcome = self.port().is_some() && !self.shared.is_blocked(id);
        if !welcome
            || !(self.shared.trust.contains(id) || self.is_open_to(id))
            || heard && !self.check_rate("anuncios", MAX_HEARD_CALLS)
        {
            return;
        }
        let Ok(place) = self.calls_back.clone().try_acquire_owned() else { return };
        let (this, id) = (self.clone(), id.to_owned());
        self.shared.runtime.spawn(async move {
            let _place = place;
            let (server, expected) = (this.clone(), id.clone());
            let accept = Arc::new(move |key: &[u8]| keys::device_id(key) == expected && server.allows_key(key));
            let conn = match PeerConnection::connect(addr.into(), &this.shared.identity, accept).await {
                Ok(conn) => Arc::new(conn),
                Err(error) => {
                    return log::write(format!("{} pidió que se le llame y no contesta: {error}.", visuals::short_code(&id)));
                }
            };
            if conn.send(FrameType::Hello, &this.shared.hello(purposes::ANSWER)).await.is_ok() {
                this.attend(conn).await;
            }
        });
    }

    async fn handle(self: &Arc<Self>, secured: Secured) {
        if let Ok(conn) = PeerConnection::new(secured) {
            self.attend(Arc::new(conn)).await;
        }
    }

    async fn attend(self: &Arc<Self>, conn: Arc<PeerConnection>) {
        let Ok(first) = conn.expect(FIRST_FRAME_TIMEOUT, &[FrameType::Hello, FrameType::StreamOpen]).await else { return };
        if first.kind == FrameType::StreamOpen {
            if let Ok(open) = first.parse::<StreamOpen>() {
                self.handle_data(&conn, open).await;
            }
            return;
        }
        let Ok(hello) = first.parse::<Hello>() else { return };
        if hello.v < 1 {
            return;
        }
        let trusted = self.shared.trust.is_trusted_key(&conn.remote_key);
        if trusted {
            self.shared.peer_verified(&conn.remote_id, conn.listens_at(&hello), &hello);
        }
        match hello.purpose.as_str() {
            purposes::PAIR => self.pairing.respond(&conn, &hello).await,
            purposes::PROBE => conn.try_send(FrameType::Hello, &self.shared.hello(purposes::PROBE)).await,
            purposes::TRANSFER => {
                if let Err(error) = self.handle_offer(&conn, &hello, trusted).await {
                    log::write(format!("Oferta descartada: {error}"));
                }
            }
            purposes::LINK if trusted => return self.links.accept(conn, &hello).await,
            purposes::ANSWER if self.shared.calls.arrived(conn.clone()) => return,
            _ => {}
        }
        conn.close().await;
    }

    async fn handle_offer(self: &Arc<Self>, conn: &Arc<PeerConnection>, hello: &Hello, trusted: bool) -> Result<()> {
        let refuse = async |code: &str| conn.send(FrameType::Error, &ErrorMessage { code: code.into(), message: None }).await;
        if !trusted && self.shared.effective_mode() != ReceiveMode::Everyone {
            // Llegó con la ventana de emparejamiento abierta: solo sirve para emparejar.
            return refuse(codes::POLICY).await;
        }
        if self.shared.is_paused_by_network() {
            return refuse(codes::NETWORK_PUBLIC).await;
        }
        conn.send(FrameType::Hello, &self.shared.hello(purposes::TRANSFER)).await?;
        if trusted {
            conn.reader.lock().await.allow_huge_offers();
        }
        let frame = conn.expect(Duration::from_secs(30), &[FrameType::Offer]).await?;
        // Puede traer cien mil archivos: se lee y se revisa fuera de los hilos que atienden la red.
        let offer: Arc<Offer> = Arc::new(run_blocking(move || frame.parse()).await?);
        if !base32::is_valid(&offer.session_id, 26) {
            return Err(Error::protocol("identificador de sesión inválido"));
        }
        if self.cancelled.lock().contains(&offer.session_id) {
            return decline(conn, &offer, codes::CANCELLED, None).await;
        }
        // El emisor vuelve tras un corte con la misma sesión: se sigue desde donde quedó, sin volver a preguntar. (Si se cortó
        // justo al responderle, él no sabe que ya se había aceptado).
        if trusted {
            let existing = self.sessions.lock().get(&offer.session_id).cloned();
            let is_back =
                |s: &Arc<ReceiveSession>| s.is_sender(&conn.remote_key) && s.can_park && !s.is_waiting() && s.matches(&offer);
            if let Some(session) = existing.filter(is_back) {
                return self.resume(conn, &session).await;
            }
        }
        let peer_id = conn.remote_id.clone();
        let allowed = if trusted {
            self.check_rate(&peer_id, MAX_FROM_CONTACT)
        } else {
            let by_address = format!("ip:{}", conn.remote_addr.ip());
            self.check_rate(&peer_id, MAX_OFFERS_PER_MINUTE) && self.check_rate(&by_address, MAX_OFFERS_PER_MINUTE)
        };
        if !allowed {
            return decline(conn, &offer, codes::RATE_LIMITED, None).await;
        }
        if offer.files.len() > COMMON_FILES && !hello.has(caps::MANY) {
            return decline(conn, &offer, codes::TOO_LARGE, None).await;
        }

        let settings = self.shared.settings.current();
        let plan = match plan_for(&offer, settings.receive_folder, settings.conflict_policy).await {
            Ok(plan) => plan,
            Err(error) => {
                log::write(format!("Oferta rechazada: {error}"));
                let code = if error.to_code() == codes::TOO_LARGE { codes::TOO_LARGE } else { codes::BAD_MANIFEST };
                return decline(conn, &offer, code, None).await;
            }
        };
        // Con el nombre que van a tener aquí: al arreglarlo puede quedar una extensión que no traía.
        if let Err(broken) = self.shared.rules().check(&peer_id, plan.files.iter().map(|f| (f.name(), f.offer.size))) {
            log::write(format!("Oferta rechazada por una regla del servidor: {broken:?}"));
            // Las versiones anteriores no conocen las reglas: para ellas es una política de este equipo.
            return decline(conn, &offer, if hello.has(caps::RULES) { codes::RULES } else { codes::POLICY }, None).await;
        }
        if let Some(missing) = missing_space(&plan) {
            return decline(conn, &offer, codes::DISK_FULL, Some(missing)).await;
        }

        let friend = self.shared.trust.find(&peer_id).filter(|_| trusted);
        let name = friend.as_ref().map(|t| t.display_name().to_owned()).or_else(|| hello.clean_alias());
        let info =
            TransferInfo::new(Direction::Receive, name.unwrap_or_else(|| visuals::short_code(&peer_id)), self.shared.bus.clone());
        let deadline = Utc::now() + OFFER_TIMEOUT;
        info.edit(|d| {
            d.session.clone_from(&offer.session_id);
            d.names = plan.sample_names();
            d.peer_id = Some(peer_id.clone());
            d.peer_avatar = hello.avatar();
            d.peer_trusted = trusted;
            d.file_count = plan.files.len();
            d.total_bytes = plan.accepted_bytes();
            d.first_name = plan.first_name();
            d.message.clone_from(&plan.message);
            d.accept_deadline = Some(deadline);
            d.folder = Some(plan.destination());
        });
        // Un compañero de confianza que sabe reanudar: un corte de red deja la sesión en pausa, no la cierra.
        let can_park = trusted && hello.has(caps::RESUME);
        let session = ReceiveSession::new(
            offer.session_id.clone(),
            conn.remote_key.clone(),
            info.clone(),
            plan,
            settings.conflict_policy,
            trusted,
            can_park,
        );
        if !self.add_session(&session) {
            return decline(conn, &offer, codes::BUSY, None).await;
        }

        info.advance(TransferState::WaitingForAccept);
        tokio::spawn(self.clone().watch_cancel(session.clone()));
        // Detecta si el emisor se retira o cancela mientras esperamos la respuesta.
        let mut gone = tokio::spawn(self.clone().read_control(conn.clone(), session.clone()));
        let auto_accept = friend.is_some_and(|t| t.auto_accept);
        let result = self.negotiate(conn, &session, &offer, auto_accept, hello.has(caps::QUEUE), &mut gone).await;
        let handed_off = result.unwrap_or_else(|error| {
            session.fail(error.to_code(), Some(error.to_string()));
            false
        });
        if !handed_off {
            self.finish(&session);
        }
        conn.close().await;
        conn.abort();
        gone.abort();
        Ok(())
    }

    /// Falso si ya hay demasiadas esperando. Las que se están recibiendo no cuentan: para eso está la fila.
    fn add_session(&self, session: &Arc<ReceiveSession>) -> bool {
        let mut sessions = self.sessions.lock();
        // Se le cortó la red mientras esperaba y vuelve a llamar: la de antes ya no espera nadie.
        if let Some(before) = sessions.get(&session.id).filter(|s| s.is_waiting() && s.is_sender(&session.sender_key)) {
            before.decline(codes::CANCELLED);
            sessions.remove(&session.id);
        }
        let waiting = |s: &&Arc<ReceiveSession>| s.is_waiting() && s.trusted == session.trusted;
        let from_same = sessions.values().filter(waiting).filter(|s| s.is_sender(&session.sender_key)).count();
        let has_room = if session.trusted {
            from_same < MAX_WAITING_FROM_CONTACT
        } else {
            from_same == 0 && sessions.values().filter(waiting).count() < MAX_WAITING_FROM_STRANGERS
        };
        let is_free = has_room && !sessions.contains_key(&session.id);
        if is_free {
            sessions.insert(session.id.clone(), session.clone());
        }
        is_free
    }

    /// Espera a que haya lugar para recibir un envío más. `None` si ya no hace falta: el emisor se fue, se canceló o no sabe
    /// esperar tanto.
    async fn wait_for_place(
        &self,
        conn: &PeerConnection,
        session: &ReceiveSession,
        offer: &Offer,
        knows_queue: bool,
        gone: &mut JoinHandle<Gone>,
    ) -> Option<OwnedSemaphorePermit> {
        let place = self.places.clone().acquire_owned();
        tokio::pin!(place);
        let since = Instant::now();
        let mut reminder = tokio::time::interval(if knows_queue { QUEUED_EVERY } else { PATIENCE_OF_OLDER });
        loop {
            tokio::select! {
                biased;
                place = &mut place => return place.ok(),
                () = session.finished.cancelled() => return None,
                _ = &mut *gone => break,
                _ = reminder.tick() => {}
            }
            if knows_queue {
                if conn.send(FrameType::Queued, &Queued { session_id: offer.session_id.clone() }).await.is_err() {
                    break;
                }
            } else if since.elapsed() >= PATIENCE_OF_OLDER {
                let _ = decline(conn, offer, codes::BUSY, None).await;
                break;
            }
        }
        session.decline(codes::CANCELLED);
        None
    }

    /// Pregunta al usuario (si hace falta), acepta y vigila la sesión. Devuelve si quedó en pausa o en manos de otra
    /// conexión: entonces esta no la cierra.
    async fn negotiate(
        self: &Arc<Self>,
        conn: &Arc<PeerConnection>,
        session: &Arc<ReceiveSession>,
        offer: &Arc<Offer>,
        auto_accept: bool,
        knows_queue: bool,
        gone: &mut JoinHandle<Gone>,
    ) -> Result<bool> {
        let (info, mut plan) = (&session.info, session.plan());
        // De un compañero de confianza se acepta sin preguntar, salvo que traiga programas: esos siempre se confirman.
        let place = if !auto_accept || plan.has_dangerous() {
            let trusted = info.details().peer_trusted;
            let deadline = info.details().accept_deadline.unwrap_or_else(Utc::now);
            let (request, answer) = IncomingOffer::new(info.clone(), plan.clone(), conn.remote_id.clone(), trusted, deadline);
            let answer = if self.shared.bus.has_listeners() {
                self.shared.bus.emit(Event::Offer(request.clone()));
                tokio::select! {
                    answer = answer => answer.ok(),
                    () = session.finished.cancelled() => {
                        request.withdraw();
                        return Ok(false);
                    }
                    _ = &mut *gone => {
                        request.withdraw();
                        session.decline(codes::CANCELLED);
                        return Ok(false);
                    }
                    () = tokio::time::sleep(OFFER_TIMEOUT) => None,
                }
            } else {
                Some(Answer::Decline { block: false })
            };
            request.withdraw();
            match answer {
                None => {
                    decline(conn, offer, codes::ACCEPT_TIMEOUT, None).await?;
                    session.decline(codes::ACCEPT_TIMEOUT);
                    return Ok(false);
                }
                Some(Answer::Decline { block }) => {
                    if block {
                        self.shared.block(&conn.remote_id);
                    }
                    decline(conn, offer, codes::DECLINED, None).await?;
                    session.decline(codes::DECLINED);
                    return Ok(false);
                }
                Some(Answer::Accept { folder, skip }) => {
                    // Otra carpeta elegida en la tarjeta: se vuelve a planificar y validar.
                    if let Some(folder) = folder.filter(|f| *f != plan.root) {
                        plan = plan_for(offer, folder, session.policy).await?;
                    }
                    plan.skip(&skip);
                    if let Some(missing) = missing_space(&plan) {
                        decline(conn, offer, codes::DISK_FULL, Some(missing)).await?;
                        session.fail(codes::DISK_FULL, None);
                        return Ok(false);
                    }
                    info.edit(|d| {
                        d.folder = Some(plan.destination());
                        d.total_bytes = plan.accepted_bytes();
                        d.file_count = plan.accepted().count();
                    });
                }
            }
            // Alguien acaba de decir que sí: empieza ya, aunque haya otros.
            self.places.clone().try_acquire_owned().ok()
        } else {
            let Some(place) = self.wait_for_place(conn, session, offer, knows_queue, gone).await else { return Ok(false) };
            Some(place)
        };

        // Nada se escribe en disco antes de este punto.
        let prepare = plan.clone();
        run_blocking(move || {
            ensure_directories(&prepare.root, &[])?;
            prepare.dirs.iter().try_for_each(|dir| ensure_directories(&prepare.root, dir))
        })
        .await?;
        let all = plan.files.len();
        let Some(files) = session.accept(plan) else { return Ok(false) };
        session.hold(place);
        let result = if files.len() == all { DecisionResult::Accepted } else { DecisionResult::Partial };
        // El turno se toma antes de responder: los datos pueden llegar enseguida.
        let turn = session.take_turn(conn.clone());
        info.advance(TransferState::Transferring);
        self.activity.started(info);
        let decision =
            Decision { session_id: offer.session_id.clone(), result, reason: None, files: Some(files), missing_bytes: None };
        conn.send(FrameType::Decision, &decision).await?;
        session.complete_if_nothing_pending();
        Ok(self.watch(conn, session, &turn, gone).await)
    }

    /// Después de la decisión: espera a que la sesión termine, a que el emisor se vaya o a que otra conexión la retome.
    async fn watch(
        &self,
        conn: &PeerConnection,
        session: &Arc<ReceiveSession>,
        turn: &Turn,
        gone: &mut JoinHandle<Gone>,
    ) -> bool {
        let gone = tokio::select! {
            biased;
            () = turn.superseded.cancelled() => return true,
            () = session.finished.cancelled() => None,
            why = gone => Some(why.unwrap_or(Gone::Closed)),
        };
        if !session.is_turn(turn) {
            return true;
        }
        match gone {
            None => {}
            // Un BYE con todo terminado da tiempo a que lleguen los últimos resultados.
            Some(Gone::Bye) => {
                if tokio::time::timeout(Duration::from_secs(120), session.finished.cancelled()).await.is_err() {
                    session.fail(codes::IO, Some("El emisor terminó sin completar.".into()));
                }
            }
            // Corte de red con un emisor que sabe reanudar: lo recibido espera a que vuelva.
            Some(Gone::Closed) if session.park(Some(turn)) => {
                log::write(format!("Recepción en pausa hasta que el emisor vuelva: {}", self.sender_code(session)));
                session.wait_for_receivers().await;
                return true;
            }
            Some(Gone::Cancel) => session.fail(codes::CANCELLED, None),
            Some(_) => session.fail(codes::UNREACHABLE, None),
        }
        if matches!(session.phase(), ReceiveState::Completed) {
            conn.try_send(FrameType::Bye, &Farewell::default()).await;
        }
        false
    }

    fn sender_code(&self, session: &ReceiveSession) -> String {
        visuals::short_code(&keys::device_id(&session.sender_key))
    }

    /// El emisor volvió tras un corte: se le dice cuánto hay de cada archivo y sigue desde ahí. Si esta sesión aún no había
    /// notado el corte, sus conexiones viejas están muertas: se pausa en el acto.
    async fn resume(self: &Arc<Self>, conn: &Arc<PeerConnection>, session: &Arc<ReceiveSession>) -> Result<()> {
        let busy = Decision {
            session_id: session.id.clone(),
            result: DecisionResult::Declined,
            reason: Some(codes::BUSY.into()),
            files: None,
            missing_bytes: None,
        };
        if !session.park(None) {
            return conn.send(FrameType::Decision, &busy).await;
        }
        session.wait_for_receivers().await;
        let Some(files) = session.resume() else { return conn.send(FrameType::Decision, &busy).await };
        session.hold(self.places.clone().try_acquire_owned().ok());
        log::write(format!("Recepción retomada: {}", self.sender_code(session)));
        let turn = session.take_turn(conn.clone());
        let mut gone = tokio::spawn(self.clone().read_control(conn.clone(), session.clone()));
        let decision = Decision { result: DecisionResult::Accepted, reason: None, files: Some(files), ..busy };
        let handed_off = if conn.send(FrameType::Decision, &decision).await.is_ok() {
            session.complete_if_nothing_pending();
            self.watch(conn, session, &turn, &mut gone).await
        } else {
            // Se volvió a cortar enseguida: otra pausa.
            session.park(Some(&turn))
        };
        if !handed_off {
            self.finish(session);
        }
        conn.close().await;
        conn.abort();
        gone.abort();
        Ok(())
    }

    /// Cierra la sesión (si quedó abierta) y avisa una sola vez que terminó.
    fn finish(&self, session: &Arc<ReceiveSession>) {
        if session.phase() == ReceiveState::Offered {
            session.decline(codes::CANCELLED);
        } else if session.is_active() {
            session.fail(codes::PROTOCOL, None);
        }
        if !session.mark_reported() {
            return;
        }
        if session.phase() == ReceiveState::Completed {
            let plan = session.plan();
            remove_empty_renamed_folders(&plan);
            session.info.settle_names(&plan.root);
        }
        {
            // Con ese identificador puede haber ya otra: volvió a llamar mientras esta se daba por perdida.
            let mut sessions = self.sessions.lock();
            if sessions.get(&session.id).is_some_and(|s| Arc::ptr_eq(s, session)) {
                sessions.remove(&session.id);
            }
        }
        self.activity.finished(&session.info);
    }

    // ── Datos ────────────────────────────────────────────────────────────────────

    async fn handle_data(&self, conn: &Arc<PeerConnection>, open: StreamOpen) {
        let session = self.sessions.lock().get(&open.session_id).cloned();
        let Some(session) = session.filter(|s| s.is_sender(&conn.remote_key) && s.add_connection(conn)) else { return };
        let result = receive_stream(conn, &session, open).await;
        session.remove_connection(conn);
        match result {
            Ok(()) | Err(Error::Cancelled) => {}
            // Sin datos hace rato con un emisor que sabe reanudar: se espera a que vuelva.
            Err(Error::Timeout) if session.park(None) => {}
            // Corte de red: lo recibido quedó guardado; la sesión se pausa cuando se note en el canal de control, o el emisor la
            // retoma antes.
            Err(Error::Closed) if session.can_park => {}
            Err(Error::Closed) => {
                // Un momento por si el emisor avisó que cancelaba: el aviso llega casi a la vez que el corte.
                let _ = tokio::time::timeout(Duration::from_millis(1500), session.finished.cancelled()).await;
                session.fail(codes::UNREACHABLE, None);
            }
            Err(error) => session.fail(error.to_code(), Some(error.to_string())),
        }
    }

    /// Lee el canal de control mientras dura la sesión. Solo admite CALL_ME y, para terminar, CANCEL o BYE.
    async fn read_control(self: Arc<Self>, conn: Arc<PeerConnection>, session: Arc<ReceiveSession>) -> Gone {
        loop {
            let frame = match conn.read_or_end(FOREVER).await {
                Ok(Some(frame)) => frame,
                Err(Error::Protocol(_)) => break,
                _ => return Gone::Closed,
            };
            match frame.kind {
                FrameType::CallMe => {
                    let Ok(CallMe { port }) = frame.parse() else { break };
                    if let Some(addr) = conn.at_port(port) {
                        self.call_back(&conn.remote_id, addr, false);
                    }
                }
                FrameType::Cancel => {
                    session.info.heard_cancel(&frame);
                    return Gone::Cancel;
                }
                FrameType::Bye => return Gone::Bye,
                _ => break,
            }
        }
        session.fail(codes::PROTOCOL, Some("Mensaje inesperado en el canal de control.".into()));
        Gone::Protocol
    }

    fn check_rate(&self, key: &str, most: usize) -> bool {
        let mut times = self.offer_times.lock();
        if times.len() > 1024 {
            times.clear();
        }
        let queue = times.entry(key.to_owned()).or_default();
        while queue.front().is_some_and(|t| t.elapsed() > Duration::from_secs(60)) {
            queue.pop_front();
        }
        let allowed = queue.len() < most;
        if allowed {
            queue.push_back(Instant::now());
        }
        allowed
    }

    fn check_idle(&self) {
        let sessions: Vec<_> = self.sessions.lock().values().cloned().collect();
        let park_timeout = *self.park_timeout.lock();
        for session in sessions {
            if session.is_idle(IDLE_TIMEOUT) {
                if !session.park(None) {
                    session.fail(codes::TIMEOUT, Some("Sin actividad.".into()));
                }
            } else if session.is_parked_longer_than(park_timeout) {
                session.fail(codes::UNREACHABLE, Some("El emisor no volvió.".into()));
                self.finish(&session);
            }
        }
    }

    /// Solo para pruebas: corta todas las conexiones de las sesiones en curso, como un cambio de red.
    #[doc(hidden)]
    pub fn drop_connections(&self) {
        self.sessions.lock().values().for_each(|s| s.drop_connections());
    }

    /// Solo para pruebas.
    #[doc(hidden)]
    pub fn set_park_timeout(&self, timeout: Duration) {
        *self.park_timeout.lock() = timeout;
    }
}

async fn decline(conn: &PeerConnection, offer: &Offer, reason: &str, missing: Option<i64>) -> Result<()> {
    let decision = Decision {
        session_id: offer.session_id.clone(),
        result: DecisionResult::Declined,
        reason: Some(reason.into()),
        files: None,
        missing_bytes: missing,
    };
    conn.send(FrameType::Decision, &decision).await
}

async fn plan_for(offer: &Arc<Offer>, folder: PathBuf, policy: ConflictPolicy) -> Result<ReceivePlan> {
    let offer = offer.clone();
    run_blocking(move || ReceivePlan::build(&offer, &folder, policy, Rules::HERE)).await
}

async fn run_blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    spawn_blocking(work).await.map_err(|e| Error::with(codes::IO, e.to_string()))?
}

/// Una conexión de datos: un archivo tras otro hasta que el emisor la cierra.
async fn receive_stream(conn: &Arc<PeerConnection>, session: &Arc<ReceiveSession>, mut open: StreamOpen) -> Result<()> {
    let saves = Arc::new(Semaphore::new(PARALLEL_SAVES));
    loop {
        let Some((planned, partial)) = session.open_stream(&open, &conn.remote_key) else {
            return Err(Error::protocol("flujo de datos no autorizado"));
        };
        receive_file(conn, session, planned, partial, &saves).await?;
        let attempt = session.attempt();
        let next = attempt.run_until_cancelled(conn.read_or_end(IDLE_TIMEOUT)).await.ok_or(Error::Cancelled)??;
        let Some(frame) = next else { return Ok(()) };
        if frame.kind != FrameType::StreamOpen {
            return Err(Error::protocol("mensaje inesperado en el canal de datos"));
        }
        open = frame.parse()?;
        if open.session_id != session.id {
            return Err(Error::protocol("sesión distinta en el mismo flujo"));
        }
    }
}

/// Lo recibido de un archivo, según su tamaño: los chicos se juntan en memoria y se guardan de una vez; los grandes se
/// escriben (y se les calcula el hash) en otro hilo mientras la red sigue.
enum Sink {
    Memory(Vec<u8>),
    Disk { chunks: mpsc::Sender<Vec<u8>>, spare: mpsc::Receiver<Vec<u8>>, writer: JoinHandle<Result<IncomingFile>> },
}

/// Recibe CHUNK* y FILE_END. Con `partial`, sigue escribiendo donde quedó antes de un corte. Si la conexión se corta a
/// mitad, lo recibido se guarda en la sesión en lugar de borrarse.
async fn receive_file(
    conn: &Arc<PeerConnection>,
    session: &Arc<ReceiveSession>,
    planned: PlannedFile,
    partial: Option<IncomingFile>,
    saves: &Arc<Semaphore>,
) -> Result<()> {
    let file_id = planned.offer.file_id.clone();
    let size = planned.offer.size;
    let mut received = partial.as_ref().map_or(0, |p| p.written);
    let root = session.root();
    let policy = session.policy;
    let tag = session.id[..10].to_owned();
    let create = move || IncomingFile::create(planned, &root, policy, &tag);

    let (mut sink, create) = if partial.is_none() && size <= MAX_CHUNK as i64 {
        (Sink::Memory(Vec::with_capacity(size as usize)), Some(create))
    } else {
        let (chunks, mut incoming) = mpsc::channel::<Vec<u8>>(4);
        let (recycle, spare) = mpsc::channel(8);
        let writer = spawn_blocking(move || {
            let mut file = match partial {
                Some(mut file) => file.rewind().map(|()| file)?,
                None => create()?,
            };
            while let Some(chunk) = incoming.blocking_recv() {
                file.write(&chunk)?;
                let _ = recycle.try_send(chunk);
            }
            Ok(file)
        });
        (Sink::Disk { chunks, spare, writer }, None)
    };

    let attempt = session.attempt();
    let read = async {
        let mut reader = conn.reader.lock().await;
        let mut buffer = Vec::new();
        loop {
            match reader.read_into(&mut buffer, IDLE_TIMEOUT).await?.ok_or(Error::Closed)? {
                FrameType::Chunk => {
                    session.touch();
                    let length = buffer.len() as i64;
                    received += length;
                    if received > size {
                        return Err(Error::protocol("llegaron más bytes de los declarados"));
                    }
                    match &mut sink {
                        Sink::Memory(data) => data.extend_from_slice(&buffer),
                        // Si el escritor ya falló, se descarta lo que sigue: el error se informa al final del archivo.
                        Sink::Disk { chunks, spare, .. } => {
                            let next = spare.try_recv().unwrap_or_default();
                            let _ = chunks.send(std::mem::replace(&mut buffer, next)).await;
                        }
                    }
                    session.info.add_bytes(length);
                }
                FrameType::FileEnd => {
                    let end: FileEnd = serde_json::from_slice(&buffer).map_err(|e| Error::protocol(e.to_string()))?;
                    if end.file_id != file_id || (!end.aborted && end.sha256.len() != 64) {
                        return Err(Error::protocol("fin de archivo inválido"));
                    }
                    return Ok(end);
                }
                other => return Err(Error::protocol(format!("mensaje inesperado durante un archivo: {other:?}"))),
            }
        }
    };
    let end = attempt.run_until_cancelled(read).await.unwrap_or(Err(Error::Cancelled));

    let end = match end {
        Ok(end) => end,
        Err(error) => {
            // Corte a mitad del archivo: lo recibido queda guardado para cuando el emisor vuelva.
            let partial = match sink {
                Sink::Disk { chunks, writer, .. } if !matches!(error, Error::Protocol(_)) => {
                    drop(chunks);
                    writer.await.ok().and_then(Result::ok)
                }
                _ => None,
            };
            session.stash(&file_id, partial);
            return Err(error);
        }
    };

    let permit = saves.clone().acquire_owned().await.map_err(|_| Error::Closed)?;
    let (conn, session) = (conn.clone(), session.clone());
    tokio::spawn(async move {
        let _permit = permit;
        let sender = conn.remote_id.clone();
        let saved = match sink {
            _ if end.aborted => Err(Error::code(codes::SOURCE_CHANGED)),
            Sink::Memory(data) => {
                let create = create.expect("los archivos chicos se crean al final");
                run_blocking(move || {
                    let mut file = create()?;
                    file.write(&data)?;
                    file.complete(&end, &sender)
                })
                .await
            }
            Sink::Disk { chunks, writer, .. } => {
                drop(chunks);
                match writer.await.unwrap_or(Err(Error::code(codes::IO))) {
                    Ok(file) => run_blocking(move || file.complete(&end, &sender)).await,
                    Err(error) => Err(error),
                }
            }
        };
        report(&conn, &session, file_id, saved).await;
    });
    Ok(())
}

/// Responde FILE_RESULT y anota el archivo como terminado. Un disco lleno termina toda la sesión.
async fn report(conn: &PeerConnection, session: &ReceiveSession, file_id: String, saved: Result<PathBuf>) {
    let why = |e: &Error| match e {
        Error::Transfer { code, .. } => code.clone(),
        _ => Code::Borrowed(codes::IO),
    };
    let error = saved.as_ref().err().map(why);
    if let Err(e) = &saved {
        log::write(format!("No se pudo guardar un archivo recibido: {e}"));
    }
    let result = FileResult { file_id: file_id.clone(), ok: error.is_none(), error: error.as_ref().map(ToString::to_string) };
    let _ = conn.send(FrameType::FileResult, &result).await;
    if error.as_deref() == Some(codes::DISK_FULL) {
        session.fail(codes::DISK_FULL, saved.err().map(|e| e.to_string()));
    } else {
        // Aunque la respuesta no haya llegado: al reanudar se le dice al emisor que este ya está.
        session.mark_done(&file_id, saved.map_err(|e| why(&e)));
    }
}

/// Se volvió a mandar una carpeta que ya estaba: todo coincidió con lo que había y la copia renombrada ("Fotos (1)") quedó
/// sin archivos. Se quita para no dejar carpetas vacías.
fn remove_empty_renamed_folders(plan: &ReceivePlan) {
    fn remove_if_empty(dir: &std::path::Path) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else { return false };
        let mut empty = true;
        for entry in entries.flatten() {
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            empty &= is_dir && remove_if_empty(&entry.path());
        }
        empty && std::fs::remove_dir(dir).is_ok()
    }
    let renamed: std::collections::HashSet<_> =
        plan.files.iter().filter(|f| f.wanted_path.is_some() && f.components.len() > 1).map(|f| &f.components[0]).collect();
    for top in renamed {
        let dir = plan.root.join(top);
        if dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            remove_if_empty(&dir);
        }
    }
}
