//! Emparejamiento por comparación numérica con compromiso.
//!
//! Los números se intercambian dentro del canal TLS y el código incluye las huellas que ve cada lado: un intermediario
//! provoca códigos distintos.
//!
//! Con cada persona se sigue un solo intento. Si las dos lo piden a la vez se cruzan dos, cada uno con su código: queda el que
//! empezó el identificador menor, o el del otro lado si es de una versión que no sabe ceder.

use std::collections::{HashMap, VecDeque};
use std::net::{SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::bus::Event;
use crate::error::{ConnectFailure, Error, Result, codes};
use crate::log;
use crate::protocol::messages::{ErrorMessage, Hello, PairCommit, PairConfirm, PairNonce, caps, purposes};
use crate::protocol::{FrameType, PeerConnection};
use crate::security::{keys, random_bytes, same_bytes, sha256, visuals};
use crate::shared::Shared;
use crate::storage::TrustedPeer;

pub const WINDOW: Duration = Duration::from_secs(120);
const LOCK: Duration = Duration::from_secs(300);
const STEP_TIMEOUT: Duration = Duration::from_secs(30);
const USER_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_FAILURES: u32 = 3;
/// A cuántas personas se atiende a la vez.
const MAX_AT_ONCE: usize = 6;
/// Solicitudes sin «Conectar» abierto que se muestran por minuto, como mucho. Entre todas: inventarse identidades es gratis.
const MAX_REQUESTS_PER_MINUTE: usize = 20;
/// Tras un «No», ese equipo no puede volver a pedir durante un rato.
const DECLINED_COOLDOWN: Duration = Duration::from_secs(120);
/// Lo que se le da a una versión anterior para quitar de su pantalla el intento que se dejó: si el código del siguiente llegara
/// antes, quitaría ese.
const SETTLE: Duration = Duration::from_millis(400);
/// Lo que puede haber entre que a un lado y al otro se les acaba el tiempo de comparar.
const SAME_TIME: Duration = Duration::from_secs(5);
/// Cuánto tarda, como mucho, en verse que el otro lado dejó su intento por el de aquí.
const YIELD_TIME: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PairingOutcome {
    Paired,
    /// El usuario de este equipo dijo que el código no coincide.
    Rejected,
    /// El otro usuario dijo que no coincide o canceló.
    RemoteRejected,
    /// El compromiso no cuadró: posible intermediario.
    Tampered,
    Failed,
    Timeout,
    Locked,
    NotPairing,
    /// El otro usuario dijo que no hace un momento: todavía no se le vuelve a preguntar.
    Declined,
    /// El otro equipo está atendiendo a demasiadas personas.
    Busy,
}

/// Código de 6 dígitos que la interfaz muestra en ambas pantallas para compararlo.
#[derive(Debug)]
pub struct PairingPrompt {
    pub peer_id: String,
    pub peer_name: String,
    /// Avatar que mostró el otro equipo en su HELLO (solo decorativo).
    pub peer_avatar: Option<String>,
    /// Por ejemplo "482 913".
    pub code: String,
    pub is_initiator: bool,
    /// Llegó sin que este equipo abriera «Conectar»: alguien cercano pide conectarse.
    pub is_request: bool,
    decision: watch::Sender<Option<bool>>,
}

impl PairingPrompt {
    pub fn confirm(&self, matches: bool) {
        self.decision.send_if_modified(|d| d.is_none() && d.replace(matches).is_none());
    }

    async fn decided(&self) -> bool {
        let mut decision = self.decision.subscribe();
        decision.wait_for(Option::is_some).await.is_ok_and(|d| d.unwrap_or(false))
    }
}

/// Hasta dónde llegó un intento.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Stage {
    Calling,
    /// Contestó el otro lado; si empezó él, ya tiene con qué calcular el código.
    Met,
    /// El código está a la vista.
    Comparing,
}

/// Un intento en curso con alguien, lo haya empezado quien sea.
struct Attempt {
    peer: String,
    outgoing: bool,
    stage: watch::Sender<Stage>,
    /// Se deja: se sigue otro con la misma persona, o ya no se quiere.
    dropped: CancellationToken,
    outcome: watch::Sender<Option<PairingOutcome>>,
}

impl Attempt {
    fn new(peer: &str, outgoing: bool) -> Arc<Self> {
        Arc::new(Self {
            peer: peer.to_owned(),
            outgoing,
            stage: watch::Sender::new(Stage::Calling),
            dropped: CancellationToken::new(),
            outcome: watch::Sender::new(None),
        })
    }

    async fn ended(&self) -> PairingOutcome {
        let mut outcome = self.outcome.subscribe();
        outcome.wait_for(Option::is_some).await.ok().and_then(|o| *o).unwrap_or(PairingOutcome::Failed)
    }

    /// Falso si termina sin que el otro lado llegue a contestar.
    async fn meets(&self) -> bool {
        let mut stage = self.stage.subscribe();
        tokio::select! {
            biased;
            met = stage.wait_for(|stage| *stage >= Stage::Met) => met.is_ok(),
            _ = self.ended() => false,
        }
    }

    fn reached(&self, stage: Stage) -> bool {
        *self.stage.borrow() >= stage
    }
}

/// Un intento anotado. Al soltarlo se quita, y quien lo esperaba sabe cómo acabó.
struct Running<'a> {
    service: &'a PairingService,
    attempt: Arc<Attempt>,
    outcome: PairingOutcome,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.service.state.lock().attempts.retain(|a| !Arc::ptr_eq(a, &self.attempt));
        self.attempt.outcome.send_replace(Some(self.outcome));
    }
}

#[derive(Default)]
struct State {
    window_until: Option<DateTime<Utc>>,
    locked_until: Option<Instant>,
    failures: u32,
    last_failure: Option<Instant>,
    recent_requests: VecDeque<Instant>,
    declined_until: HashMap<String, Instant>,
    /// Con quién quiere conectarse la persona de este equipo: si también se lo piden de allá, se atiende siempre.
    expected_until: HashMap<String, Instant>,
    attempts: Vec<Arc<Attempt>>,
}

pub struct PairingService {
    shared: Arc<Shared>,
    answer_time: Mutex<Duration>,
    state: Mutex<State>,
}

impl PairingService {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self { shared, answer_time: Mutex::new(USER_TIMEOUT), state: Mutex::default() }
    }

    /// Cuánto se espera a que la persona compare el código. Solo lo cambian las pruebas.
    pub fn set_answer_time(&self, time: Duration) {
        *self.answer_time.lock() = time;
    }

    pub fn window_closes_at(&self) -> Option<DateTime<Utc>> {
        self.state.lock().window_until.filter(|until| *until > Utc::now())
    }

    pub fn is_window_open(&self) -> bool {
        self.window_closes_at().is_some()
    }

    pub fn is_locked(&self) -> bool {
        self.state.lock().locked_until.is_some_and(|until| until > Instant::now())
    }

    pub fn open_window(self: &Arc<Self>) {
        let until = Utc::now() + WINDOW;
        self.state.lock().window_until = Some(until);
        self.window_changed();
        let this = self.clone();
        self.shared.runtime.spawn(async move {
            tokio::time::sleep(WINDOW).await;
            // Si se volvió a abrir entretanto, la cierra la última.
            if this.state.lock().window_until == Some(until) {
                this.close_window();
            }
        });
    }

    fn window_changed(&self) {
        self.shared.bus.emit(Event::PairingWindow);
        self.shared.refresh.notify_one();
    }

    pub fn close_window(&self) {
        if self.state.lock().window_until.take().is_some() {
            self.window_changed();
        }
    }

    // ── Con quién ───────────────────────────────────────────────────────────────

    fn expect(&self, peer: &str) {
        let now = Instant::now();
        let mut state = self.state.lock();
        state.expected_until.retain(|_, until| *until > now);
        state.expected_until.insert(peer.to_owned(), now + WINDOW);
        state.declined_until.remove(peer);
    }

    /// ¿La persona de este equipo pidió hace poco conectarse con esa?
    pub fn expects(&self, peer: &str) -> bool {
        self.state.lock().expected_until.get(peer).is_some_and(|until| *until > Instant::now())
    }

    pub fn expects_someone(&self) -> bool {
        self.state.lock().expected_until.values().any(|until| *until > Instant::now())
    }

    /// Ya no se espera a esa persona. Si el código no llegó a verse, se deja; si se ve, se responde en él.
    pub fn give_up(&self, peer: &str) {
        let mut state = self.state.lock();
        state.expected_until.remove(peer);
        let unseen = |a: &&Arc<Attempt>| a.outgoing && a.peer == peer && !a.reached(Stage::Comparing);
        state.attempts.iter().filter(unseen).for_each(|a| a.dropped.cancel());
    }

    /// Si esa persona ya pidió conectarse, no hay que pedírselo: espera a ver en qué queda. `None` si no hay nada en curso.
    pub async fn follow(&self, peer: &str) -> Option<PairingOutcome> {
        let asked = Utc::now();
        self.expect(peer);
        self.join(peer, asked).await
    }

    /// ¿Quedó conectada esa persona después de `asked`?
    pub fn paired_since(&self, peer: &str, asked: DateTime<Utc>) -> bool {
        self.shared.trust.find(peer).is_some_and(|p| p.paired_at >= asked)
    }

    /// Espera a que termine lo que haya en curso con esa persona, si hay algo. Lo del otro lado pudo empezar y terminar mientras
    /// aquí se marcaba: si ya quedaron conectadas, es eso.
    async fn join(&self, peer: &str, asked: DateTime<Utc>) -> Option<PairingOutcome> {
        let current = || self.state.lock().attempts.iter().rev().find(|a| a.peer == peer && !a.dropped.is_cancelled()).cloned();
        let mut outcome = None;
        while outcome != Some(PairingOutcome::Paired)
            && let Some(attempt) = current()
        {
            outcome = Some(attempt.ended().await);
        }
        if self.paired_since(peer, asked) { Some(PairingOutcome::Paired) } else { outcome }
    }

    /// Anota un intento que empieza aquí, salvo que ya no se quiera conectar con esa persona o ya haya otro con ella.
    fn begin(&self, peer: &str) -> Option<Running<'_>> {
        let mut state = self.state.lock();
        let wanted = state.expected_until.get(peer).is_some_and(|until| *until > Instant::now());
        let busy = state.attempts.iter().any(|a| a.peer == peer && !a.dropped.is_cancelled());
        (wanted && !busy).then(|| self.run(&mut state, Attempt::new(peer, true)))
    }

    fn run(&self, state: &mut State, attempt: Arc<Attempt>) -> Running<'_> {
        state.attempts.push(attempt.clone());
        Running { service: self, attempt, outcome: PairingOutcome::Failed }
    }

    /// ¿Se atiende a quien llama? Devuelve su intento, ya anotado, o por qué no.
    fn admit(&self, peer: &str, is_request: bool) -> Result<Running<'_>, &'static str> {
        let expected = self.expects(peer);
        let accepted = expected || !is_request || self.shared.accepts_request_from(peer);
        let now = Instant::now();
        let mut state = self.state.lock();
        if state.locked_until.is_some_and(|until| until > now) {
            return Err(codes::PAIRING_LOCKED);
        }
        if !accepted {
            return Err(codes::NOT_PAIRING);
        }
        // A quien también se espera aquí se le atiende siempre.
        if !expected && state.attempts.iter().filter(|a| !a.outgoing && a.peer != peer).count() >= MAX_AT_ONCE {
            return Err(codes::BUSY);
        }
        if !expected && is_request {
            state.declined_until.retain(|_, until| *until > now);
            if state.declined_until.contains_key(peer) {
                return Err(codes::DECLINED);
            }
            while state.recent_requests.front().is_some_and(|t| now - *t > Duration::from_secs(60)) {
                state.recent_requests.pop_front();
            }
            if state.recent_requests.len() >= MAX_REQUESTS_PER_MINUTE {
                return Err(codes::BUSY);
            }
            state.recent_requests.push_back(now);
        }
        // Si ya lo había pedido por otra conexión, se cortó o se arrepintió: vale esta.
        state.attempts.iter().filter(|a| !a.outgoing && a.peer == peer).for_each(|a| a.dropped.cancel());
        Ok(self.run(&mut state, Attempt::new(peer, false)))
    }

    /// ¿Se sigue el intento que llegó? Si este equipo también se lo estaba pidiendo hay dos, y queda uno.
    async fn goes_on(&self, conn: &PeerConnection, hello: &Hello) -> bool {
        let mine = self.state.lock().attempts.iter().find(|a| a.outgoing && a.peer == conn.remote_id).cloned();
        let Some(mine) = mine else { return true };
        let other_yields = hello.has(caps::PAIR_YIELDS);
        // Queda el de aquí: el otro lado deja el suyo en cuanto le llega. Si no lo deja es que el de aquí ya no lo ve (se reinició),
        // y si no lo admitió se atiende el suyo.
        if other_yields
            && self.shared.identity.device_id < conn.remote_id
            && mine.meets().await
            && !matches!(conn.read(YIELD_TIME).await, Err(Error::Timeout))
        {
            return false;
        }
        mine.dropped.cancel();
        mine.ended().await;
        if !other_yields {
            tokio::time::sleep(SETTLE).await;
        }
        true
    }

    fn end(&self, mut running: Running, outcome: PairingOutcome) {
        running.outcome = outcome;
        let attempt = running.attempt.clone();
        let Attempt { peer, outgoing, .. } = &*attempt;
        let another = {
            let mut state = self.state.lock();
            if matches!(outcome, PairingOutcome::Paired | PairingOutcome::Rejected) {
                state.expected_until.remove(peer);
            }
            if outcome == PairingOutcome::Paired {
                state.failures = 0;
            }
            if outcome == PairingOutcome::Rejected && !outgoing {
                state.declined_until.insert(peer.clone(), Instant::now() + DECLINED_COOLDOWN);
            }
            state.attempts.iter().any(|a| a.peer == *peer && !Arc::ptr_eq(a, &attempt))
        };
        // Antes de contarlo: quien al saberlo lo pida otra vez no tiene que encontrarse con este.
        drop(running);
        // Del que se dejó por otro no hay nada que contar.
        if outcome == PairingOutcome::Paired || !another {
            log::write(format!("Emparejamiento con {}: {outcome:?}.", visuals::short_code(peer)));
            self.shared.bus.emit(Event::PairingFinished { device_id: peer.clone(), outcome });
        }
    }

    // ── Los dos lados ───────────────────────────────────────────────────────────

    /// Lado receptor: alguien se conectó con propósito "pair".
    pub async fn respond(&self, conn: &PeerConnection, hello: &Hello) {
        let is_request = !self.is_window_open();
        let theirs = match self.admit(&conn.remote_id, is_request) {
            Ok(running) => running,
            Err(reason) => {
                log::write(format!("Solicitud de {} sin atender: {reason}.", visuals::short_code(&conn.remote_id)));
                // Las versiones anteriores no conocen los demás motivos.
                let known = reason == codes::PAIRING_LOCKED || hello.has(caps::PAIR_YIELDS);
                let code = if known { reason } else { codes::NOT_PAIRING };
                return conn.try_send(FrameType::Error, &ErrorMessage { code: code.into(), message: None }).await;
            }
        };
        let dropped = theirs.attempt.dropped.clone();
        if !dropped.run_until_cancelled(self.goes_on(conn, hello)).await.unwrap_or(false) {
            return;
        }
        let outcome = tokio::select! {
            outcome = self.respond_steps(conn, hello, &theirs.attempt, is_request) => outcome.unwrap_or(PairingOutcome::Failed),
            () = dropped.cancelled() => {
                // Volvió a pedirlo por otra conexión después de poder calcular el código: cuenta como un fallo.
                if theirs.attempt.reached(Stage::Met) {
                    self.strike();
                }
                PairingOutcome::Failed
            }
        };
        if matches!(outcome, PairingOutcome::Rejected | PairingOutcome::RemoteRejected | PairingOutcome::Tampered) {
            self.strike();
        }
        self.end(theirs, outcome);
    }

    async fn respond_steps(
        &self,
        conn: &PeerConnection,
        hello: &Hello,
        theirs: &Attempt,
        is_request: bool,
    ) -> Result<PairingOutcome> {
        conn.send(FrameType::Hello, &self.shared.hello(purposes::PAIR)).await?;
        let commit = decode_hex32(&conn.expect(STEP_TIMEOUT, &[FrameType::PairCommit]).await?.parse::<PairCommit>()?.commit)?;
        let own_nonce = random_bytes::<32>();
        theirs.stage.send_replace(Stage::Met);
        conn.send(FrameType::PairNonce, &PairNonce { nonce: hex::encode(own_nonce) }).await?;
        let reveal =
            async { decode_hex32(&conn.expect(STEP_TIMEOUT, &[FrameType::PairReveal]).await?.parse::<PairNonce>()?.nonce) };
        // Desde que ve nuestro número, el otro lado puede calcular el código. Si se va sin mostrar el suyo, quizá no le gustó: es
        // un fallo, o alguien en medio probaría hasta que le saliera el mismo que ve la persona a la que quiere suplantar.
        let Ok(their_nonce) = reveal.await else {
            self.strike();
            return Ok(PairingOutcome::Failed);
        };
        if !same_bytes(&sha256(&their_nonce), &commit) {
            return Ok(PairingOutcome::Tampered);
        }
        let code = compute_code(&conn.remote_fingerprint, &self.shared.identity.fingerprint, &their_nonce, &own_nonce);
        Ok(self.compare(conn, hello, code, theirs, is_request).await)
    }

    /// Lado iniciador: pide conectarse a un equipo con «Conectar» abierto o que acepta solicitudes. Si esa persona ya lo pidió, o lo
    /// pide a la vez, es lo mismo: vuelve cuando quedan conectados o no hay más que esperar.
    pub async fn pair_with(&self, addr: SocketAddrV4, expected_id: Option<String>) -> PairingOutcome {
        let asked = Utc::now();
        if let Some(peer) = &expected_id
            && let Some(outcome) = self.follow(peer).await
        {
            return outcome;
        }
        self.dial(addr, expected_id, asked).await
    }

    /// Llama a ese equipo por lo que se pidió en `asked`: si desde entonces ya se conectaron, no se vuelve a preguntar.
    pub async fn dial(&self, addr: SocketAddrV4, expected_id: Option<String>, asked: DateTime<Utc>) -> PairingOutcome {
        let accept = {
            let expected = expected_id.clone();
            Arc::new(move |key: &[u8]| expected.as_deref().is_none_or(|id| keys::device_id(key) == id))
        };
        let peer = expected_id.clone().or_else(|| self.shared.peers.caller_at(*addr.ip()));
        let conn = match self.shared.reach(addr, peer.as_deref(), accept, None).await {
            Ok(conn) => conn,
            Err(error) => {
                log::write(format!("No se pudo pedir conexión en {addr}: {error}."));
                let rejected = matches!(error, Error::Connect(ConnectFailure::Rejected));
                let outcome = if rejected { PairingOutcome::NotPairing } else { PairingOutcome::Failed };
                // Puede que a ese equipo no se llegue y él sí llegue a este.
                return match &expected_id {
                    Some(peer) => self.join(peer, asked).await.unwrap_or(outcome),
                    None => outcome,
                };
            }
        };
        let peer = conn.remote_id.clone();
        if expected_id.is_none() {
            self.expect(&peer);
        }
        // Mientras se marcaba pudo arrepentirse, o llegar la solicitud del otro lado.
        let Some(mine) = self.begin(&peer) else {
            conn.close().await;
            return self.join(&peer, asked).await.unwrap_or(PairingOutcome::Failed);
        };
        let outcome = tokio::select! {
            outcome = self.initiate(&conn, &mine.attempt) => outcome.unwrap_or(PairingOutcome::Failed),
            () = mine.attempt.dropped.cancelled() => PairingOutcome::Failed,
        };
        conn.close().await;
        self.end(mine, outcome);
        if outcome == PairingOutcome::Paired {
            return outcome;
        }
        // Si se dejó por el del otro lado, o el de aquí no se admitió y el suyo sí, sigue ese.
        self.join(&peer, asked).await.unwrap_or(outcome)
    }

    async fn initiate(&self, conn: &PeerConnection, mine: &Attempt) -> Result<PairingOutcome> {
        // En TLS 1.3 el receptor rechaza nuestro certificado justo después del apretón de manos: se nota al leer.
        let greeting = async {
            conn.send(FrameType::Hello, &self.shared.hello(purposes::PAIR)).await?;
            conn.expect(STEP_TIMEOUT, &[FrameType::Hello, FrameType::Error]).await
        };
        let frame = match greeting.await {
            Ok(frame) => frame,
            Err(Error::Closed | Error::Protocol(_)) => return Ok(PairingOutcome::NotPairing),
            Err(error) => return Err(error),
        };
        if frame.kind == FrameType::Error {
            return Ok(match frame.parse::<ErrorMessage>()?.code.as_str() {
                codes::PAIRING_LOCKED => PairingOutcome::Locked,
                codes::NOT_PAIRING => PairingOutcome::NotPairing,
                codes::DECLINED => PairingOutcome::Declined,
                codes::BUSY => PairingOutcome::Busy,
                _ => PairingOutcome::Failed,
            });
        }
        let hello: Hello = frame.parse()?;
        if hello.purpose != purposes::PAIR {
            return Err(Error::protocol("propósito inesperado"));
        }
        mine.stage.send_replace(Stage::Met);
        let own_nonce = random_bytes::<32>();
        conn.send(FrameType::PairCommit, &PairCommit { commit: hex::encode(sha256(&own_nonce)) }).await?;
        let their_nonce = decode_hex32(&conn.expect(STEP_TIMEOUT, &[FrameType::PairNonce]).await?.parse::<PairNonce>()?.nonce)?;
        conn.send(FrameType::PairReveal, &PairNonce { nonce: hex::encode(own_nonce) }).await?;
        let code = compute_code(&self.shared.identity.fingerprint, &conn.remote_fingerprint, &own_nonce, &their_nonce);
        Ok(self.compare(conn, &hello, code, mine, false).await)
    }

    /// Muestra el código, intercambia las confirmaciones y, si ambos dicen que sí, fija la clave.
    async fn compare(
        &self,
        conn: &PeerConnection,
        hello: &Hello,
        code: String,
        attempt: &Attempt,
        is_request: bool,
    ) -> PairingOutcome {
        let prompt = Arc::new(PairingPrompt {
            peer_id: conn.remote_id.clone(),
            peer_name: hello.clean_alias().unwrap_or_else(|| "Equipo sin nombre".into()),
            peer_avatar: hello.avatar(),
            code,
            is_initiator: attempt.outgoing,
            is_request,
            decision: watch::Sender::new(None),
        });
        attempt.stage.send_replace(Stage::Comparing);
        self.shared.bus.emit(Event::Pairing(prompt.clone()));

        let (time, started) = (*self.answer_time.lock(), Instant::now());
        let remote = async {
            let frame = conn.expect(time + STEP_TIMEOUT, &[FrameType::PairConfirm, FrameType::Error]).await;
            frame.is_ok_and(|f| f.kind == FrameType::PairConfirm && f.parse::<PairConfirm>().is_ok_and(|c| c.ok))
        };
        let local = tokio::time::timeout(time, prompt.decided());
        tokio::pin!(remote, local);
        let answer = async |ok| conn.try_send(FrameType::PairConfirm, &PairConfirm { ok }).await;
        let refused =
            |decision: Result<bool, _>| if decision.is_err() { PairingOutcome::Timeout } else { PairingOutcome::Rejected };

        tokio::select! {
            accepted = &mut remote => {
                if !accepted {
                    answer(false).await;
                    // Al otro lado el tiempo se le acaba un instante antes: nadie respondió, y eso no es un «No».
                    let nobody = started.elapsed() + SAME_TIME >= time;
                    return if nobody { PairingOutcome::Timeout } else { PairingOutcome::RemoteRejected };
                }
                let decision = local.await;
                answer(decision == Ok(true)).await;
                if decision != Ok(true) {
                    return refused(decision);
                }
            }
            decision = &mut local => {
                answer(decision == Ok(true)).await;
                if decision != Ok(true) {
                    return refused(decision);
                }
                if !remote.await {
                    return PairingOutcome::RemoteRejected;
                }
            }
        }

        let saved = self.shared.trust.add_or_replace(TrustedPeer {
            device_id: conn.remote_id.clone(),
            public_key: conn.remote_key.clone(),
            alias: prompt.peer_name.clone(),
            local_name: None,
            os: hello.clean_os(),
            avatar: prompt.peer_avatar.clone(),
            portrait: None,
            paired_at: Utc::now(),
            auto_accept: true,
            favorite: false,
        });
        if let Err(error) = saved {
            log::write(format!("No se pudo guardar el compañero: {error}"));
            return PairingOutcome::Failed;
        }
        self.shared.unblock(&conn.remote_id);
        self.close_window();
        let listens_at = match conn.remote_addr {
            SocketAddr::V4(addr) if conn.dialed => Some(addr),
            _ => conn.listens_at(hello),
        };
        self.shared.peer_verified(&conn.remote_id, listens_at, hello);
        PairingOutcome::Paired
    }

    /// Un fallo. Con unos pocos seguidos no se atiende a nadie durante un rato.
    fn strike(&self) {
        let mut state = self.state.lock();
        // Los de hace rato ya no cuentan.
        if state.last_failure.replace(Instant::now()).is_some_and(|last| last.elapsed() > LOCK) {
            state.failures = 0;
        }
        state.failures += 1;
        if state.failures < MAX_FAILURES {
            return;
        }
        state.failures = 0;
        state.locked_until = Some(Instant::now() + LOCK);
        state.window_until = None;
        drop(state);
        self.window_changed();
    }
}

fn decode_hex32(text: &str) -> Result<[u8; 32]> {
    let mut bytes = [0; 32];
    hex::decode_to_slice(text, &mut bytes).map_err(|_| Error::protocol("valor de emparejamiento inválido"))?;
    Ok(bytes)
}

/// 6 dígitos a partir de SHA-256(huella menor ‖ huella mayor ‖ número del iniciador ‖ número del respondedor).
pub fn compute_code(
    initiator: &[u8; 32],
    responder: &[u8; 32],
    initiator_nonce: &[u8; 32],
    responder_nonce: &[u8; 32],
) -> String {
    let (first, second) = if initiator <= responder { (initiator, responder) } else { (responder, initiator) };
    let hash = sha256(&[&first[..], second, initiator_nonce, responder_nonce].concat());
    let value = u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]) % 1_000_000;
    format!("{:03} {:03}", value / 1000, value % 1000)
}
