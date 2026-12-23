//! Emparejamiento por comparación numérica con compromiso.
//!
//! Los números se intercambian dentro del canal TLS y el código incluye las huellas que ve cada lado: un intermediario
//! provoca códigos distintos.

use std::collections::{HashMap, VecDeque};
use std::net::{SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::{Semaphore, watch};

use crate::bus::Event;
use crate::error::{ConnectFailure, Error, Result, codes};
use crate::log;
use crate::protocol::messages::{ErrorMessage, Hello, PairCommit, PairConfirm, PairNonce, purposes};
use crate::protocol::{FrameType, PeerConnection};
use crate::security::{keys, random_bytes, same_bytes, sha256};
use crate::shared::Shared;
use crate::storage::TrustedPeer;

pub const WINDOW: Duration = Duration::from_secs(120);
const LOCK: Duration = Duration::from_secs(300);
const STEP_TIMEOUT: Duration = Duration::from_secs(30);
const USER_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_FAILURES: u32 = 3;
/// Solicitudes sin «Emparejar» abierto que se muestran por minuto, como mucho.
const MAX_REQUESTS_PER_MINUTE: usize = 3;
/// Tras «Ahora no» (o sin respuesta), ese equipo no puede volver a pedir durante un rato.
const DECLINED_COOLDOWN: Duration = Duration::from_secs(600);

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
    /// Llegó sin que este equipo abriera «Emparejar»: alguien cercano pide conectarse.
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

#[derive(Default)]
struct State {
    window_until: Option<DateTime<Utc>>,
    locked_until: Option<Instant>,
    failures: u32,
    recent_requests: VecDeque<Instant>,
    declined_until: HashMap<String, Instant>,
}

pub struct PairingService {
    shared: Arc<Shared>,
    busy: Semaphore,
    state: Mutex<State>,
}

impl PairingService {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self { shared, busy: Semaphore::new(1), state: Mutex::default() }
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

    /// Lado receptor: alguien se conectó con propósito "pair".
    pub async fn respond(&self, conn: &PeerConnection, hello: &Hello) {
        let refuse = async |code: &str| conn.try_send(FrameType::Error, &ErrorMessage { code: code.into(), message: None }).await;
        if self.is_locked() {
            return refuse(codes::PAIRING_LOCKED).await;
        }
        // Con «Emparejar» cerrado, puede ser una solicitud de alguien cercano (si este equipo las acepta).
        let is_request = !self.is_window_open();
        if is_request && !self.take_request(&conn.remote_id) {
            return refuse(codes::NOT_PAIRING).await;
        }
        let Ok(_busy) = self.busy.try_acquire() else { return refuse(codes::BUSY).await };
        let outcome = self.respond_steps(conn, hello, is_request).await.unwrap_or(PairingOutcome::Failed);
        self.record(outcome);
        // «Ahora no» o sin respuesta a una solicitud: ese equipo espera antes de volver a pedir.
        if is_request && matches!(outcome, PairingOutcome::Rejected | PairingOutcome::Timeout) {
            self.state.lock().declined_until.insert(conn.remote_id.clone(), Instant::now() + DECLINED_COOLDOWN);
        }
        self.finished(&conn.remote_id, outcome);
    }

    async fn respond_steps(&self, conn: &PeerConnection, hello: &Hello, is_request: bool) -> Result<PairingOutcome> {
        conn.send(FrameType::Hello, &self.shared.hello(purposes::PAIR)).await?;
        let commit = decode_hex32(&conn.expect(STEP_TIMEOUT, &[FrameType::PairCommit]).await?.parse::<PairCommit>()?.commit)?;
        let own_nonce = random_bytes::<32>();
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
        Ok(self.compare(conn, hello, code, false, is_request).await)
    }

    /// ¿Se muestra esta solicitud? Con un tope por minuto y una espera tras un «no».
    fn take_request(&self, device_id: &str) -> bool {
        if !self.shared.accepts_request_from(device_id) {
            return false;
        }
        let now = Instant::now();
        let mut state = self.state.lock();
        state.declined_until.retain(|_, until| *until > now);
        while state.recent_requests.front().is_some_and(|t| now - *t > Duration::from_secs(60)) {
            state.recent_requests.pop_front();
        }
        if state.declined_until.contains_key(device_id) || state.recent_requests.len() >= MAX_REQUESTS_PER_MINUTE {
            return false;
        }
        state.recent_requests.push_back(now);
        true
    }

    /// Lado iniciador: me conecto a un equipo con la ventana abierta o que acepta solicitudes.
    pub async fn pair_with(&self, addr: SocketAddrV4, expected_id: Option<String>) -> PairingOutcome {
        let accept = {
            let expected = expected_id.clone();
            Arc::new(move |key: &[u8]| expected.as_deref().is_none_or(|id| keys::device_id(key) == id))
        };
        let conn = match PeerConnection::connect(addr.into(), &self.shared.identity, accept).await {
            Ok(conn) => conn,
            Err(Error::Connect(ConnectFailure::Rejected)) => return PairingOutcome::NotPairing,
            Err(_) => return PairingOutcome::Failed,
        };
        let outcome = self.initiate(&conn).await.unwrap_or(PairingOutcome::Failed);
        conn.close().await;
        self.finished(&conn.remote_id, outcome);
        outcome
    }

    async fn initiate(&self, conn: &PeerConnection) -> Result<PairingOutcome> {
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
                _ => PairingOutcome::Failed,
            });
        }
        let hello: Hello = frame.parse()?;
        if hello.purpose != purposes::PAIR {
            return Err(Error::protocol("propósito inesperado"));
        }
        let own_nonce = random_bytes::<32>();
        conn.send(FrameType::PairCommit, &PairCommit { commit: hex::encode(sha256(&own_nonce)) }).await?;
        let their_nonce = decode_hex32(&conn.expect(STEP_TIMEOUT, &[FrameType::PairNonce]).await?.parse::<PairNonce>()?.nonce)?;
        conn.send(FrameType::PairReveal, &PairNonce { nonce: hex::encode(own_nonce) }).await?;
        let code = compute_code(&self.shared.identity.fingerprint, &conn.remote_fingerprint, &own_nonce, &their_nonce);
        Ok(self.compare(conn, &hello, code, true, false).await)
    }

    /// Muestra el código, intercambia las confirmaciones y, si ambos dicen que sí, fija la clave.
    async fn compare(
        &self,
        conn: &PeerConnection,
        hello: &Hello,
        code: String,
        is_initiator: bool,
        is_request: bool,
    ) -> PairingOutcome {
        let prompt = Arc::new(PairingPrompt {
            peer_id: conn.remote_id.clone(),
            peer_name: hello.clean_alias().unwrap_or_else(|| "Equipo sin nombre".into()),
            peer_avatar: hello.avatar(),
            code,
            is_initiator,
            is_request,
            decision: watch::Sender::new(None),
        });
        self.shared.bus.emit(Event::Pairing(prompt.clone()));

        let remote = async {
            let frame = conn.expect(USER_TIMEOUT + STEP_TIMEOUT, &[FrameType::PairConfirm, FrameType::Error]).await;
            frame.is_ok_and(|f| f.kind == FrameType::PairConfirm && f.parse::<PairConfirm>().is_ok_and(|c| c.ok))
        };
        let local = tokio::time::timeout(USER_TIMEOUT, prompt.decided());
        tokio::pin!(remote, local);
        let answer = async |ok| conn.try_send(FrameType::PairConfirm, &PairConfirm { ok }).await;
        let refused =
            |decision: Result<bool, _>| if decision.is_err() { PairingOutcome::Timeout } else { PairingOutcome::Rejected };

        tokio::select! {
            accepted = &mut remote => {
                if !accepted {
                    answer(false).await;
                    return PairingOutcome::RemoteRejected;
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
            paired_at: Utc::now(),
            auto_accept: true,
            favorite: false,
        });
        if let Err(error) = saved {
            log::write(format!("No se pudo guardar el compañero: {error}"));
            return PairingOutcome::Failed;
        }
        self.close_window();
        let dialed = match conn.remote_addr {
            SocketAddr::V4(addr) if is_initiator => Some(addr),
            _ => conn.listens_at(hello),
        };
        self.shared.peer_verified(&conn.remote_id, dialed, hello);
        PairingOutcome::Paired
    }

    fn record(&self, outcome: PairingOutcome) {
        match outcome {
            PairingOutcome::Paired => self.state.lock().failures = 0,
            PairingOutcome::Rejected | PairingOutcome::RemoteRejected | PairingOutcome::Tampered => self.strike(),
            _ => {}
        }
    }

    /// Un fallo. Con unos pocos seguidos no se empareja a nadie durante un rato.
    fn strike(&self) {
        let mut state = self.state.lock();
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

    fn finished(&self, device_id: &str, outcome: PairingOutcome) {
        self.shared.bus.emit(Event::PairingFinished { device_id: device_id.to_owned(), outcome });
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
