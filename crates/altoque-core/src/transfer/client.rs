//! Lado emisor: oferta, espera la decisión y envía los archivos por 1 a 4 conexiones de datos.
//!
//! Con un compañero de confianza que sabe reanudar, un corte de red (cambio de Wi-Fi, suspensión) no termina el envío: se
//! reconecta solo —en la dirección nueva, si cambió— y cada archivo sigue desde donde quedó. Tampoco lo termina que esté ocupado con
//! otros: se espera en la fila hasta que toque.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::net::SocketAddrV4;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc as sync_mpsc;
use std::time::{Duration, Instant};

use chrono::Utc;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use tokio::task::{JoinSet, spawn_blocking};
use tokio_util::sync::CancellationToken;

use super::names::{self, Rules};
use super::server::OFFER_TIMEOUT;
use super::{COMMON_FILES, Manifest, OutgoingFile, TransferInfo, TransferState, lent};
use crate::discovery::code::ConnectionCode;
use crate::error::{Code, ConnectFailure, Error, Result, codes, known_code};
use crate::protocol::frames::{self, COMMON_OFFER, HEADER_SIZE, MAX_CHUNK};
use crate::protocol::messages::{
    Decision, DecisionResult, ErrorMessage, Farewell, FileEnd, FileResult, Hello, Offer, StreamOpen, caps, purposes,
};
use crate::protocol::{Frame, FrameType, PeerConnection};
use crate::security::{base32, keys, same_bytes, sha256};
use crate::shared::Shared;
use crate::text;

const DECISION_TIMEOUT: Duration = OFFER_TIMEOUT.saturating_add(Duration::from_secs(15));
/// Quien está en la fila del otro equipo recibe un aviso cada 30 segundos: si faltan varios, se cortó.
const QUEUED_TIMEOUT: Duration = Duration::from_secs(90);
/// Cada cuánto se vuelve a llamar a quien está ocupado y no sabe hacer fila. Admite 60 llamadas por minuto.
const CALL_AGAIN: Duration = Duration::from_millis(2500);
/// Un disco lento puede tardar en confirmar el último archivo; si el otro equipo se cae, el corte se nota mucho antes.
const RESULTS_TIMEOUT: Duration = Duration::from_secs(900);
const FOREVER: Duration = Duration::from_secs(86_400);
const MAX_DATA_CONNECTIONS: usize = 4;
/// Cortes que se aguantan en un mismo envío antes de darlo por perdido.
const MAX_RESUMES: usize = 20;
/// Esperas entre intentos de reconexión tras un corte (unos dos minutos y medio en total).
const RECONNECT_DELAYS: [u64; 10] = [1, 2, 3, 5, 8, 13, 20, 30, 30, 30];

/// A quién se envía y cómo se comprueba su identidad.
#[derive(Debug, Clone)]
pub struct Target {
    pub addr: SocketAddrV4,
    pub name: String,
    /// deviceId anunciado o elegido; la clave del certificado debe corresponderle.
    pub expected_id: Option<String>,
    /// Clave fijada de un compañero de confianza; debe coincidir byte a byte.
    pub pinned_key: Option<Vec<u8>>,
    /// Código de conexión usado; su huella parcial debe coincidir.
    pub code: Option<ConnectionCode>,
    /// La dirección sale de la caché de otra sesión. Si ahí responde otra clave, lo más probable es que la IP se haya
    /// reasignado: se informa como "no pude conectar", no como suplantación.
    pub from_cache: bool,
}

/// Busca la dirección actual del compañero tras un corte.
pub type Relocate = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Option<Target>> + Send>> + Send + Sync>;

pub struct TransferClient {
    shared: Arc<Shared>,
    /// Los envíos que esperan por un compañero ocupado se turnan para llamarlo.
    lines: Mutex<HashMap<Vec<u8>, Arc<tokio::sync::Mutex<()>>>>,
    /// Solo para pruebas: esperas de reconexión y una pausa por bloque.
    #[doc(hidden)]
    pub reconnect_delays: Mutex<Vec<Duration>>,
    #[doc(hidden)]
    pub chunk_delay: Mutex<Duration>,
}

/// Un archivo por enviar: su token de un solo uso y desde qué byte.
struct Job {
    file: OutgoingFile,
    token: String,
    offset: i64,
}

/// Lo que se reparten las conexiones de datos.
struct Queue {
    jobs: Mutex<VecDeque<Job>>,
    /// Ya no queda nada por repartir.
    empty: CancellationToken,
}

impl Queue {
    fn next(&self) -> Option<Job> {
        let mut jobs = self.jobs.lock();
        let job = jobs.pop_front();
        if jobs.is_empty() {
            self.empty.cancel();
        }
        job
    }
}

/// Estado del cálculo del hash al terminar cada bloque: tras un corte se sigue desde ahí sin volver a leer el archivo.
struct Checkpoints {
    modified: Option<std::time::SystemTime>,
    marks: VecDeque<(i64, Sha256)>,
}

/// Cubre de sobra lo que puede estar en camino al cortarse.
const MAX_MARKS: usize = 1024;

/// Lo que sobrevive a los cortes de un mismo envío.
struct Progress {
    info: Arc<TransferInfo>,
    manifest: Arc<Manifest>,
    /// Los que el receptor ya confirmó, para no contarlos dos veces al reanudar.
    results: Mutex<HashSet<String>>,
    checkpoints: Mutex<HashMap<String, Checkpoints>>,
    /// Por qué no salió entero alguno: aquí se sabe, y el receptor solo ve que se interrumpió.
    problems: Mutex<HashMap<String, &'static str>>,
}

impl Progress {
    fn record(&self, file_id: &str, ok: bool, error: Option<Code>) {
        self.checkpoints.lock().remove(file_id);
        if !self.results.lock().insert(file_id.to_owned()) {
            return;
        }
        if ok {
            return self.info.file_done(None);
        }
        let name = self.manifest.files.get(file_id).map_or("", OutgoingFile::name);
        let why = self.problems.lock().remove(file_id).map(Code::Borrowed).or(error);
        self.info.file_lost(name, why.unwrap_or(Code::Borrowed(codes::IO)));
    }

    /// Lo que hay que enviar según la decisión. Al reanudar, lo ya terminado se cuenta (una sola vez) y lo demás sigue desde
    /// donde dice tener el receptor.
    fn jobs(&self, decision: Decision, resuming: bool) -> Result<VecDeque<Job>> {
        let mut seen = HashSet::new();
        let mut jobs = VecDeque::new();
        for accepted in decision.files.unwrap_or_default() {
            let file = self.manifest.files.get(&accepted.file_id).filter(|_| seen.insert(accepted.file_id.clone()));
            let file = file.ok_or_else(|| Error::protocol("decisión con archivos desconocidos o repetidos"))?;
            if accepted.done == Some(true) && resuming {
                self.record(&file.id, accepted.failed != Some(true), None);
                continue;
            }
            let fresh = accepted.offset == 0 && accepted.done.is_none() && accepted.failed.is_none();
            if !(resuming || fresh) || !base32::is_valid(&accepted.token, 26) || !(0..=file.size).contains(&accepted.offset) {
                return Err(Error::protocol("decisión con datos inválidos"));
            }
            jobs.push_back(Job { file: file.clone(), token: accepted.token, offset: accepted.offset });
        }
        Ok(jobs)
    }
}

impl TransferClient {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            lines: Mutex::default(),
            reconnect_delays: Mutex::new(RECONNECT_DELAYS.map(Duration::from_secs).to_vec()),
            chunk_delay: Mutex::new(Duration::ZERO),
        }
    }

    /// Ejecuta el envío completo. El resultado queda en `info`.
    pub async fn send(&self, target: Target, manifest: Arc<Manifest>, info: Arc<TransferInfo>, relocate: Option<Relocate>) {
        let control = Mutex::new(None);
        let from_cache = target.from_cache;
        let run = self.run(target, manifest, &info, relocate, &control);
        let result = info.cancel.clone().run_until_cancelled(run).await.unwrap_or(Err(Error::Cancelled));
        let control = control.into_inner();
        let in_sight = || info.details().peer_id.and_then(|id| self.shared.peers.resolve(&id)).is_some_and(|(_, online)| online);
        let (state, error) = match result {
            Ok(()) => {
                info.finish();
                (info.state(), None)
            }
            Err(Error::Cancelled) => {
                if let Some(conn) = &control {
                    conn.try_send(FrameType::Cancel, &info.farewell()).await;
                }
                (TransferState::Cancelled, Some(Error::Cancelled))
            }
            Err(Error::Timeout) if info.state() == TransferState::WaitingForAccept => {
                (TransferState::Failed, Some(Error::code(codes::ACCEPT_TIMEOUT)))
            }
            Err(Error::Connect(ConnectFailure::IdentityMismatch)) if from_cache => {
                (TransferState::Failed, Some(Error::Connect(ConnectFailure::Unreachable)))
            }
            Err(Error::Connect(ConnectFailure::Unreachable)) if in_sight() => {
                (TransferState::Failed, Some(Error::code(codes::BLOCKED)))
            }
            Err(error) => {
                let state = match error.to_code().as_ref() {
                    codes::CANCELLED => TransferState::Cancelled,
                    codes::DECLINED | codes::ACCEPT_TIMEOUT => TransferState::Declined,
                    _ => TransferState::Failed,
                };
                (state, Some(error))
            }
        };
        if let Some(error) = error {
            let detail = match &error {
                Error::Transfer { detail, .. } => detail.clone(),
                other => Some(other.to_string()),
            };
            info.set_state(state, Some(error.to_code()), detail);
        }
        if let Some(conn) = control {
            conn.close().await;
            conn.abort();
        }
    }

    async fn run(
        &self,
        mut target: Target,
        manifest: Arc<Manifest>,
        info: &Arc<TransferInfo>,
        relocate: Option<Relocate>,
        control: &Mutex<Option<Arc<PeerConnection>>>,
    ) -> Result<()> {
        info.advance(TransferState::Connecting);
        let mut conn = self.connect(&target, None, None).await?;
        *control.lock() = Some(conn.clone());
        let trusted = self.shared.trust.is_trusted_key(&conn.remote_key);
        let hello = self.greet(&conn, &target).await?;
        info.edit(|d| {
            d.peer_id = Some(conn.remote_id.clone());
            d.peer_trusted = trusted;
            d.peer_avatar = hello.avatar();
            if let Some(alias) = hello.clean_alias().filter(|_| !trusted) {
                d.peer_name = alias;
            }
        });
        // Lo que no permite el servidor de la red ni siquiera se ofrece.
        let files = manifest.offer.files.iter().map(|f| (f.path.as_str(), f.size));
        if let Err(broken) = self.shared.rules().check(&conn.remote_id, files) {
            return Err(Error::with(codes::RULES, serde_json::to_string(&broken).unwrap_or_default()));
        }
        let can_resume = trusted && hello.has(caps::RESUME);
        let (offered, frame) = {
            let manifest = manifest.clone();
            run_blocking(move || adapt(&manifest.offer, &hello, trusted)).await?
        };
        let session = manifest.offer.session_id.clone();
        let mut call = Call { info, relocate: relocate.as_ref(), control, key: conn.remote_key.clone(), session, frame };

        conn.send_encoded(&call.frame).await?;
        wait_for_answer(info);
        let mut waited = false;
        let decision = match read_decision(&conn, &call.session, info).await {
            // Está con otros envíos. A quien no es compañero no se le insiste.
            Err(error) if trusted && (is_busy(&error) || (info.state() == TransferState::Queued && is_cut(&error, info))) => {
                waited = true;
                let decision;
                (conn, decision, target) = self.call_again(&call, target, error).await?;
                decision
            }
            answer => answer?,
        };

        let progress = Arc::new(Progress {
            info: info.clone(),
            manifest,
            results: Mutex::default(),
            checkpoints: Mutex::default(),
            problems: Mutex::default(),
        });
        let mut jobs = progress.jobs(decision, waited)?;
        let sizes: HashMap<_, _> = jobs.iter().map(|j| (j.file.id.clone(), j.file.size)).collect();
        let unreadable = &progress.manifest.unreadable;
        info.edit(|d| {
            d.total_bytes = sizes.values().sum();
            d.file_count = sizes.len() + unreadable.len();
        });
        unreadable.iter().for_each(|name| info.file_lost(name, Code::Borrowed(codes::UNREADABLE)));
        info.advance(TransferState::Transferring);

        if can_resume {
            let offer = Offer { resume: Some(true), ..offered };
            call.frame = run_blocking(move || encoded(&offer)).await?;
        }
        let mut resumes = 0;
        while !jobs.is_empty() {
            match self.run_jobs(&conn, &target, jobs, &progress).await {
                Ok(()) => break,
                Err(error) if can_resume && resumes < MAX_RESUMES && error.is_connection_loss() => {
                    resumes += 1;
                    conn.abort();
                    let decision;
                    (conn, decision, target) = self.call_again(&call, target, error).await?;
                    jobs = progress.jobs(decision, true)?;
                    // Lo que el receptor ya tiene (algo pudo perderse en vuelo al cortarse).
                    let done: i64 = progress.results.lock().iter().filter_map(|id| sizes.get(id)).sum();
                    info.set_transferred(done + jobs.iter().map(|j| j.offset).sum::<i64>());
                    info.advance(TransferState::Transferring);
                }
                Err(error) => return Err(error),
            }
        }
        conn.try_send(FrameType::Bye, &Farewell::default()).await;
        Ok(())
    }

    async fn greet(&self, conn: &PeerConnection, target: &Target) -> Result<Hello> {
        let greeting = async {
            conn.send(FrameType::Hello, &self.shared.hello(purposes::TRANSFER)).await?;
            conn.expect(Duration::from_secs(10), &[FrameType::Hello, FrameType::Error]).await
        };
        // En TLS 1.3 el receptor rechaza nuestro certificado después del apretón de manos: se nota al leer.
        let frame = greeting.await.map_err(|e| if matches!(e, Error::Closed) { Error::code(codes::POLICY) } else { e })?;
        if frame.kind == FrameType::Error {
            return Err(remote_error(&frame));
        }
        let hello: Hello = frame.parse()?;
        self.shared.peer_verified(&conn.remote_id, Some(target.addr), &hello);
        conn.calls_back.store(hello.has(caps::CALLBACK), Ordering::Relaxed);
        Ok(hello)
    }

    /// `control`: la conexión del envío, si ya la hay.
    async fn connect(
        &self,
        target: &Target,
        expected_key: Option<Vec<u8>>,
        control: Option<&PeerConnection>,
    ) -> Result<Arc<PeerConnection>> {
        let key = expected_key.as_ref().or(target.pinned_key.as_ref());
        let peer = key.map(|key| keys::device_id(key)).or_else(|| target.expected_id.clone());
        let peer = peer.or_else(|| self.shared.peers.caller_at(*target.addr.ip()));
        let target_check = target.clone();
        let own_id = self.shared.identity.device_id.clone();
        let accept = Arc::new(move |key: &[u8]| {
            if let Some(pinned) = expected_key.as_ref().or(target_check.pinned_key.as_ref()) {
                return same_bytes(pinned, key);
            }
            let id = keys::device_id(key);
            id != own_id
                && target_check.expected_id.as_ref().is_none_or(|expected| *expected == id)
                && target_check.code.as_ref().is_none_or(|code| code.matches(&sha256(key)))
        });
        let through = control.filter(|control| control.calls_back.load(Ordering::Relaxed));
        self.shared.reach(target.addr, peer.as_deref(), accept, through).await
    }

    /// Vuelve a llamar a un compañero hasta que conteste, con la misma oferta. Si está ocupado se le espera lo que haga falta. Si se
    /// cortó, se busca su dirección actual (pudo cambiar de red) y se insiste unos minutos: si no vuelve, el envío falla como "no se
    /// pudo conectar".
    async fn call_again(
        &self,
        call: &Call<'_>,
        mut target: Target,
        mut why: Error,
    ) -> Result<(Arc<PeerConnection>, Decision, Target)> {
        let delays = self.reconnect_delays.lock().clone();
        let mut cuts = 0;
        let mut turn = None;
        loop {
            // La conexión de antes ya no sirve ni para avisar que se cancela.
            call.control.lock().take();
            if is_busy(&why) {
                cuts = 0;
                call.info.edit(|d| d.accept_deadline = None);
                call.info.advance(TransferState::Queued);
                if turn.is_none() {
                    // De los que esperan por él, solo llama el primero.
                    let line = self.lines.lock().entry(call.key.clone()).or_default().clone();
                    turn = Some(line.lock_owned().await);
                }
                tokio::time::sleep(CALL_AGAIN).await;
            } else {
                // Que los demás de la fila no esperen a que este se rinda para saberlo.
                turn = None;
                call.info.advance(TransferState::Reconnecting);
                let delay = delays.get(cuts).ok_or_else(|| Error::with(codes::UNREACHABLE, "No volvió la conexión."))?;
                cuts += 1;
                tokio::time::sleep(*delay).await;
                if let Some(relocate) = call.relocate
                    && let Some(found) = relocate().await
                {
                    target = found;
                }
            }
            let attempt = async {
                let conn = self.connect(&target, Some(call.key.clone()), None).await?;
                *call.control.lock() = Some(conn.clone());
                self.greet(&conn, &target).await?;
                conn.send_encoded(&call.frame).await?;
                let decision = read_decision(&conn, &call.session, call.info).await?;
                Ok((conn, decision))
            };
            why = match attempt.await {
                Ok((conn, decision)) => return Ok((conn, decision, target)),
                Err(error) if is_busy(&error) || is_cut(&error, call.info) => error,
                Err(error) => return Err(error),
            };
        }
    }

    /// Envía la lista por 1 a 4 conexiones de datos. La primera falla corta las demás.
    async fn run_jobs(
        &self,
        control: &Arc<PeerConnection>,
        target: &Target,
        jobs: VecDeque<Job>,
        progress: &Arc<Progress>,
    ) -> Result<()> {
        let workers = jobs.len().min(MAX_DATA_CONNECTIONS);
        let queue = Arc::new(Queue { jobs: Mutex::new(jobs), empty: CancellationToken::new() });
        let mut running = JoinSet::new();
        for _ in 0..workers {
            let opened = tokio::select! {
                biased;
                // Si son chicos, las que ya están abiertas se lo reparten todo antes. Y el receptor, que ya lo tiene, a otra ni le
                // contesta.
                () = queue.empty.cancelled() => break,
                opened = self.connect(target, Some(control.remote_key.clone()), Some(control)) => opened,
            };
            match opened {
                Ok(conn) => running.spawn(send_files(conn, queue.clone(), progress.clone(), *self.chunk_delay.lock())),
                // Las demás son para ir más rápido: si una no se abre, se sigue con las que hay.
                Err(_) if !running.is_empty() => break,
                Err(error) => return Err(error),
            };
        }
        settle(running, watch_control(control, &progress.info)).await
    }

    /// Comprueba que el puerto responde y devuelve quién contesta (para "Conectar por IP").
    pub async fn probe(&self, target: &Target) -> Result<(String, Hello)> {
        let conn = self.connect(target, None, None).await?;
        conn.send(FrameType::Hello, &self.shared.hello(purposes::PROBE)).await?;
        let hello: Hello = conn.expect(Duration::from_secs(5), &[FrameType::Hello]).await?.parse()?;
        self.shared.peer_verified(&conn.remote_id, Some(target.addr), &hello);
        conn.close().await;
        Ok((conn.remote_id.clone(), hello))
    }
}

fn remote_error(frame: &Frame) -> Error {
    match frame.parse::<ErrorMessage>() {
        Ok(error) => Error::Transfer {
            code: known_code(error.code).unwrap_or(Code::Borrowed(codes::PROTOCOL)),
            detail: error.message.and_then(|m| text::clean_short(&m, 200)),
        },
        Err(error) => error,
    }
}

/// Lo que hace falta para volver a llamar en un mismo envío.
struct Call<'a> {
    info: &'a Arc<TransferInfo>,
    relocate: Option<&'a Relocate>,
    /// La conexión por la que se avisa si se cancela.
    control: &'a Mutex<Option<Arc<PeerConnection>>>,
    key: Vec<u8>,
    session: String,
    /// La oferta, ya codificada.
    frame: Vec<u8>,
}

/// La oferta como la entiende el otro equipo, y ya codificada. Una versión anterior rechaza el envío entero por un nombre que su
/// sistema no admite, así que se le manda arreglado; y no le caben tantos archivos.
fn adapt(offer: &Offer, hello: &Hello, trusted: bool) -> Result<(Offer, Vec<u8>)> {
    let mut offer = offer.clone();
    let admits_many = hello.has(caps::MANY);
    if !admits_many && offer.files.len() > COMMON_FILES {
        return Err(Error::code(codes::OUTDATED));
    }
    if !hello.has(caps::NAMES) {
        let files: Vec<_> = offer.files.iter().map(|f| f.path.as_str()).collect();
        let dirs: Vec<_> = offer.dirs.iter().flatten().map(String::as_str).collect();
        let (names, folders) =
            names::repair_all(&files, &dirs, Rules::of_older(&hello.os)).map_err(|e| Error::with(codes::TOO_LARGE, e))?;
        for (file, name) in offer.files.iter_mut().zip(names) {
            file.path = name.components.join("/");
        }
        offer.dirs = offer.dirs.map(|_| folders.iter().map(|parts| parts.join("/")).collect());
    }
    let frame = encoded(&offer)?;
    if frame.len() - HEADER_SIZE > COMMON_OFFER && !(admits_many && trusted) {
        return Err(Error::code(if admits_many { codes::TOO_LARGE } else { codes::OUTDATED }));
    }
    Ok((offer, frame))
}

fn encoded(offer: &Offer) -> Result<Vec<u8>> {
    let mut frame = Vec::new();
    frames::encode(&mut frame, FrameType::Offer, offer)?;
    Ok(frame)
}

async fn run_blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    spawn_blocking(work).await.map_err(|e| Error::with(codes::IO, e.to_string()))?
}

/// No puede ahora, pero podrá.
fn is_busy(error: &Error) -> bool {
    matches!(error, Error::Transfer { code, .. } if matches!(code.as_ref(), codes::BUSY | codes::RATE_LIMITED))
}

/// Se cortó, o en su dirección ya no está: puede volver. Que nadie haya contestado no es un corte.
fn is_cut(error: &Error, info: &TransferInfo) -> bool {
    let unanswered = matches!(error, Error::Timeout) && info.state() == TransferState::WaitingForAccept;
    !unanswered && (matches!(error, Error::Connect(_)) || error.is_connection_loss() || error.to_code() == codes::POLICY)
}

fn wait_for_answer(info: &Arc<TransferInfo>) {
    info.edit(|d| d.accept_deadline = Some(Utc::now() + OFFER_TIMEOUT));
    info.advance(TransferState::WaitingForAccept);
}

/// La decisión del receptor; un rechazo es un error con su motivo. En su fila se espera lo que haga falta.
async fn read_decision(conn: &PeerConnection, session: &str, info: &Arc<TransferInfo>) -> Result<Decision> {
    /// Al volver a llamar, casi siempre contesta enseguida que sigue ocupado: solo se dice que espera respuesta si es así.
    const SOON: Duration = Duration::from_secs(1);
    let mut patience = DECISION_TIMEOUT;
    let frame = loop {
        let answer = conn.expect(patience, &[FrameType::Decision, FrameType::Queued, FrameType::Error]);
        tokio::pin!(answer);
        let was_busy = info.state() == TransferState::Queued && patience == DECISION_TIMEOUT;
        let frame = tokio::select! {
            frame = &mut answer => frame?,
            () = tokio::time::sleep(SOON), if was_busy => {
                wait_for_answer(info);
                answer.await?
            }
        };
        if frame.kind != FrameType::Queued {
            break frame;
        }
        info.edit(|d| d.accept_deadline = None);
        info.advance(TransferState::Queued);
        patience = QUEUED_TIMEOUT;
    };
    if frame.kind == FrameType::Error {
        return Err(remote_error(&frame));
    }
    let decision: Decision = frame.parse()?;
    if decision.session_id != session {
        return Err(Error::protocol("decisión de otra sesión"));
    }
    if decision.result == DecisionResult::Declined {
        let code = decision.reason.and_then(known_code).unwrap_or(Code::Borrowed(codes::DECLINED));
        return Err(Error::Transfer { code, detail: decision.missing_bytes.map(|m| m.to_string()) });
    }
    Ok(decision)
}

/// Espera a las conexiones de datos; la primera falla corta las demás. Si el receptor canceló, eso es lo que pasó, aunque el corte
/// de los datos se note antes que su aviso: los dos llegan casi a la vez.
async fn settle(mut running: JoinSet<Result<()>>, watch: impl Future<Output = Option<Error>>) -> Result<()> {
    let explains = |reason: &Error, failure: &Error| failure.is_connection_loss() && reason.to_code() == codes::CANCELLED;
    tokio::pin!(watch);
    let mut watching = true;
    let mut failure: Option<Error> = None;
    loop {
        tokio::select! {
            joined = running.join_next() => match joined {
                None => break,
                Some(Ok(Err(error))) => {
                    failure.get_or_insert(error);
                    running.abort_all();
                }
                Some(_) => {}
            },
            remote = &mut watch, if watching => {
                watching = false;
                if let Some(error) = remote {
                    if failure.as_ref().is_none_or(|failure| explains(&error, failure)) {
                        failure = Some(error);
                    }
                    running.abort_all();
                }
            }
        }
    }
    let Some(failure) = failure else { return Ok(()) };
    if watching
        && failure.is_connection_loss()
        && let Ok(Some(reason)) = tokio::time::timeout(Duration::from_secs(1), &mut watch).await
        && explains(&reason, &failure)
    {
        return Err(reason);
    }
    Err(failure)
}

/// Vigila el canal de control durante la transferencia: `None` si el receptor se despidió bien.
async fn watch_control(control: &PeerConnection, info: &TransferInfo) -> Option<Error> {
    match control.read_or_end(FOREVER).await {
        Ok(Some(Frame { kind: FrameType::Bye, .. })) => None,
        Ok(Some(frame)) if frame.kind == FrameType::Cancel => {
            info.heard_cancel(&frame);
            Some(Error::code(codes::CANCELLED))
        }
        Ok(Some(frame)) if frame.kind == FrameType::Error => Some(remote_error(&frame)),
        Ok(Some(_)) => Some(Error::protocol("mensaje inesperado")),
        Ok(None) => Some(Error::Closed),
        Err(error) => Some(error),
    }
}

/// Tramas ya codificadas, listas para salir por la red.
#[derive(Default)]
struct Batch {
    bytes: Vec<u8>,
    /// Bytes de archivos que contiene, para el progreso.
    data: i64,
    /// Archivos que empiezan aquí: habrá que esperar su resultado.
    opened: Vec<String>,
    current_file: Option<String>,
}

/// Una conexión de datos: envía archivos de la cola uno tras otro sin esperar la respuesta de cada uno; un lector
/// paralelo recoge los resultados. El disco y el hash van en su propio hilo.
async fn send_files(conn: Arc<PeerConnection>, queue: Arc<Queue>, progress: Arc<Progress>, chunk_delay: Duration) -> Result<()> {
    let (batches, mut ready) = mpsc::channel::<Batch>(3);
    let (recycle, spare) = sync_mpsc::channel::<Vec<u8>>();
    let reader = {
        let progress = progress.clone();
        spawn_blocking(move || {
            Reader { progress, queue, batches, spare, batch: Batch::default(), last_ship: Instant::now() }.run()
        })
    };
    let awaiting = Mutex::new(HashSet::new());
    let all_sent = tokio::sync::Notify::new();

    let sending = async {
        let mut writer = conn.writer.lock().await;
        while let Some(mut batch) = ready.recv().await {
            awaiting.lock().extend(batch.opened.drain(..));
            if let Some(name) = batch.current_file.take() {
                progress.info.edit(|d| d.current_file = Some(name));
            }
            writer.write(&batch.bytes).await?;
            if ready.is_empty() {
                writer.flush().await?;
            }
            progress.info.add_bytes(batch.data);
            batch.bytes.clear();
            let _ = recycle.send(batch.bytes);
            if !chunk_delay.is_zero() {
                tokio::time::sleep(chunk_delay).await;
            }
        }
        writer.flush().await?;
        reader.await.map_err(|e| Error::with(codes::IO, e.to_string()))??;
        all_sent.notify_one();
        Ok(())
    };
    let receiving = async {
        let mut sent = false;
        let mut next = Box::pin(conn.read(FOREVER));
        while !(sent && awaiting.lock().is_empty()) {
            let frame = tokio::select! {
                frame = &mut next => frame?,
                () = all_sent.notified(), if !sent => { sent = true; continue; }
                () = tokio::time::sleep(RESULTS_TIMEOUT), if sent => {
                    return Err(Error::with(codes::TIMEOUT, "El receptor no confirmó los últimos archivos."));
                }
            };
            next = Box::pin(conn.read(FOREVER));
            if frame.kind != FrameType::FileResult {
                return Err(Error::protocol("se esperaba el resultado de un archivo"));
            }
            let result: FileResult = frame.parse()?;
            if !awaiting.lock().remove(&result.file_id) {
                return Err(Error::protocol("resultado de un archivo inesperado"));
            }
            let error = result.error.and_then(known_code);
            if error.as_deref() == Some(codes::DISK_FULL) {
                return Err(Error::code(codes::DISK_FULL));
            }
            progress.record(&result.file_id, result.ok, error);
        }
        Ok(())
    };
    tokio::try_join!(sending, receiving)?;
    conn.close().await;
    Ok(())
}

/// Lee los archivos de la cola y arma las tramas. Los archivos chicos se juntan en una misma escritura.
struct Reader {
    progress: Arc<Progress>,
    queue: Arc<Queue>,
    batches: mpsc::Sender<Batch>,
    spare: sync_mpsc::Receiver<Vec<u8>>,
    batch: Batch,
    last_ship: Instant,
}

const BATCH_SIZE: usize = MAX_CHUNK + (64 << 10);

impl Reader {
    fn run(mut self) -> Result<()> {
        while let Some(job) = self.queue.next() {
            if !self.send_file(&job)? {
                return Ok(());
            }
        }
        self.ship();
        Ok(())
    }

    /// Entrega lo acumulado. Falso si el otro extremo ya no escucha: se cortó o se canceló.
    fn ship(&mut self) -> bool {
        self.last_ship = Instant::now();
        if self.batch.bytes.is_empty() {
            return !self.batches.is_closed();
        }
        let bytes = self.spare.try_recv().unwrap_or_else(|_| Vec::with_capacity(BATCH_SIZE));
        let full = std::mem::replace(&mut self.batch, Batch { bytes, ..Batch::default() });
        self.batches.blocking_send(full).is_ok()
    }

    fn send_file(&mut self, job: &Job) -> Result<bool> {
        let file = &job.file;
        let open = StreamOpen {
            session_id: self.progress.manifest.offer.session_id.clone(),
            file_id: file.id.clone(),
            token: job.token.clone(),
            offset: job.offset,
        };
        // Un archivo que no se puede abrir, o que cambió desde el corte, se avisa como interrumpido; los demás siguen.
        let mut source = self.open(job);
        frames::encode(&mut self.batch.bytes, FrameType::StreamOpen, &open)?;
        self.batch.opened.push(file.id.clone());
        self.batch.current_file = Some(file.name().to_owned());

        let mut sent = job.offset;
        while sent < file.size {
            let Ok((reader, hash)) = &mut source else { break };
            let want = (file.size - sent).min(MAX_CHUNK as i64) as usize;
            let due =
                self.batch.bytes.len() + HEADER_SIZE + want > BATCH_SIZE || self.last_ship.elapsed() > Duration::from_millis(50);
            if due && !self.ship() {
                return Ok(false);
            }
            let start = self.batch.bytes.len();
            self.batch.bytes.extend([0; HEADER_SIZE]);
            let read = reader.take(want as u64).read_to_end(&mut self.batch.bytes);
            let got = self.batch.bytes.len() - start - HEADER_SIZE;
            if got == 0 {
                // Se acortó o dejó de poder leerse mientras se enviaba.
                self.batch.bytes.truncate(start);
                source = Err(if read.is_err() { codes::UNREADABLE } else { codes::SOURCE_CHANGED });
                break;
            }
            hash.update(&self.batch.bytes[start + HEADER_SIZE..]);
            frames::seal(&mut self.batch.bytes, start, FrameType::Chunk)?;
            sent += got as i64;
            self.batch.data += got as i64;
            self.mark(file, sent, hash);
        }
        // Creció mientras se enviaba.
        if let Ok((reader, _)) = &mut source
            && reader.read(&mut [0]).unwrap_or(0) > 0
        {
            source = Err(codes::SOURCE_CHANGED);
        }
        self.batch.data += file.size - sent;
        let aborted = source.is_err();
        let hash = match source {
            Ok((_, hash)) => hash,
            Err(why) => {
                self.progress.problems.lock().insert(file.id.clone(), why);
                Sha256::default()
            }
        };
        let sha256 = hash.finalize();
        let end = FileEnd { file_id: file.id.clone(), size: sent, sha256: hex::encode(sha256), aborted };
        frames::encode(&mut self.batch.bytes, FrameType::FileEnd, &end)?;
        Ok(self.batch.bytes.len() < MAX_CHUNK || self.ship())
    }

    /// Abre el archivo en su posición, con el hash de lo que el receptor ya tiene. El error es por qué no se puede mandar.
    fn open(&self, job: &Job) -> Result<(lent::Reader, Sha256), &'static str> {
        let unreadable = |e: io::Error| if e.kind() == ErrorKind::NotFound { codes::SOURCE_CHANGED } else { codes::UNREADABLE };
        let mut file = lent::open(&job.file.local_path).map_err(unreadable)?;
        let modified = file.modified();
        if job.offset == 0 {
            self.progress.checkpoints.lock().insert(job.file.id.clone(), Checkpoints { modified, marks: VecDeque::new() });
            return Ok((file, Sha256::new()));
        }
        let checkpoints = self.progress.checkpoints.lock();
        // Si el archivo cambió entre el corte y ahora, lo que tiene el receptor ya no sirve.
        let saved = checkpoints.get(&job.file.id).filter(|c| c.modified == modified).ok_or(codes::SOURCE_CHANGED)?;
        let hash = saved.marks.iter().find(|(offset, _)| *offset == job.offset).map(|(_, hash)| hash.clone());
        drop(checkpoints);
        let hash = match hash {
            Some(hash) => hash,
            None => {
                let mut hash = Sha256::new();
                let copied =
                    io::copy(&mut (&mut file).take(job.offset as u64), &mut HashWriter(&mut hash)).map_err(unreadable)?;
                if copied != job.offset as u64 {
                    return Err(codes::SOURCE_CHANGED);
                }
                hash
            }
        };
        file.seek(SeekFrom::Start(job.offset as u64)).map_err(unreadable)?;
        Ok((file, hash))
    }

    fn mark(&self, file: &OutgoingFile, sent: i64, hash: &Sha256) {
        if let Some(checkpoints) = self.progress.checkpoints.lock().get_mut(&file.id) {
            checkpoints.marks.push_back((sent, hash.clone()));
            if checkpoints.marks.len() > MAX_MARKS {
                checkpoints.marks.pop_front();
            }
        }
    }
}

struct HashWriter<'a>(&'a mut Sha256);

impl io::Write for HashWriter<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.update(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn told(cut: Error, notice: Error) -> Code {
        let mut running = JoinSet::new();
        running.spawn(async { Err(cut) });
        // Los dos quedan listos a la vez: cuál se mira antes es cosa de suerte.
        tokio::task::yield_now().await;
        settle(running, async { Some(notice) }).await.unwrap_err().to_code()
    }

    #[tokio::test]
    async fn si_el_receptor_cancelo_se_dice_aunque_el_corte_se_note_antes() {
        for _ in 0..100 {
            assert_eq!(told(Error::Closed, Error::code(codes::CANCELLED)).await, codes::CANCELLED);
            assert_eq!(told(Error::Closed, Error::Closed).await, codes::UNREACHABLE);
        }
    }
}
