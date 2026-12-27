//! Estado observable de un envío o una recepción.
//!
//! El motor lo actualiza desde varias tareas; la interfaz lo muestrea unas veces por segundo y recibe un suceso en cada
//! cambio de estado.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, AtomicI64, Ordering};
use std::time::Instant;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::bus::{Bus, Event};
use crate::error::{Code, codes};
use crate::protocol::Frame;
use crate::protocol::messages::Farewell;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    Send,
    Receive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TransferState {
    Preparing,
    Connecting,
    WaitingForAccept,
    /// El otro equipo tiene otros antes: empieza cuando le toque.
    Queued,
    Transferring,
    /// Se cortó la conexión a mitad: se espera para seguir desde donde quedó.
    Reconnecting,
    Completed,
    PartiallyCompleted,
    Declined,
    Failed,
    Cancelled,
}

impl TransferState {
    pub fn is_finished(self) -> bool {
        matches!(self, Self::Completed | Self::PartiallyCompleted | Self::Declined | Self::Failed | Self::Cancelled)
    }

    /// Cómo se guarda en el historial y en los chats.
    pub fn result(self) -> &'static str {
        match self {
            Self::Completed => "ok",
            Self::PartiallyCompleted => "partial",
            Self::Declined => "declined",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
            _ => "active",
        }
    }
}

/// Lo que cambia durante la vida del envío.
#[derive(Debug, Clone)]
pub struct Details {
    pub state: TransferState,
    pub error: Option<Code>,
    pub error_detail: Option<String>,
    /// Identificador que comparten los dos extremos; vacío si no es un envío entre equipos.
    pub session: String,
    pub peer_name: String,
    pub peer_id: Option<String>,
    pub peer_avatar: Option<String>,
    /// La clave del compañero estaba fijada (emparejado). Si no, se muestra "No verificado".
    pub peer_trusted: bool,
    /// Rutas elegidas al enviar, para poder reintentar. (Compartidas, como las de lo recibido: pueden ser miles, y esto se copia
    /// varias veces por segundo).
    pub sources: Arc<Vec<PathBuf>>,
    /// Mensaje que acompaña al envío.
    pub message: Option<String>,
    pub file_count: usize,
    pub total_bytes: i64,
    pub first_name: String,
    pub accept_deadline: Option<DateTime<Utc>>,
    /// Carpeta donde quedó lo recibido.
    pub folder: Option<PathBuf>,
    pub current_file: Option<String>,
    pub completed: Arc<Vec<PathBuf>>,
    /// Los primeros nombres de archivo, para el registro del servidor de la red.
    pub names: Vec<String>,
    /// Es una descarga de un almacén.
    pub from_store: bool,
    /// Lo detuvo quien administra el servidor de la red.
    pub stopped_by_hub: bool,
}

struct Speed {
    bytes_per_second: f64,
    last: Option<(Instant, i64)>,
}

pub struct TransferInfo {
    pub id: String,
    pub direction: Direction,
    pub started_at: DateTime<Utc>,
    details: Mutex<Details>,
    transferred: AtomicI64,
    done: AtomicI32,
    /// Lo que no llegó: su nombre y por qué.
    lost: Mutex<Vec<(String, Code)>>,
    speed: Mutex<Speed>,
    pub cancel: CancellationToken,
    bus: Bus,
}

/// Lo que ve la interfaz.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferSnapshot {
    pub id: String,
    pub direction: Direction,
    pub state: TransferState,
    pub finished: bool,
    pub error: Option<Code>,
    pub error_detail: Option<String>,
    pub peer_name: String,
    pub peer_id: Option<String>,
    pub peer_avatar: Option<String>,
    pub peer_trusted: bool,
    pub message: Option<String>,
    pub file_count: usize,
    pub files_done: i32,
    pub files_failed: i32,
    pub total_bytes: i64,
    pub transferred: i64,
    pub fraction: f64,
    pub speed: f64,
    pub seconds_left: Option<f64>,
    pub first_name: String,
    pub current_file: Option<String>,
    pub accept_deadline: Option<DateTime<Utc>>,
    pub folder: Option<PathBuf>,
    pub from_store: bool,
    pub stopped_by_hub: bool,
    pub started_at: DateTime<Utc>,
}

impl TransferInfo {
    pub fn new(direction: Direction, peer_name: impl Into<String>, bus: Bus) -> Arc<Self> {
        Arc::new(Self {
            id: hex::encode(crate::security::random_bytes::<16>()),
            direction,
            started_at: Utc::now(),
            details: Mutex::new(Details {
                state: TransferState::Preparing,
                error: None,
                error_detail: None,
                session: String::new(),
                peer_name: peer_name.into(),
                peer_id: None,
                peer_avatar: None,
                peer_trusted: false,
                sources: Arc::default(),
                message: None,
                file_count: 0,
                total_bytes: 0,
                first_name: String::new(),
                accept_deadline: None,
                folder: None,
                current_file: None,
                completed: Arc::default(),
                names: Vec::new(),
                from_store: false,
                stopped_by_hub: false,
            }),
            transferred: AtomicI64::new(0),
            done: AtomicI32::new(0),
            lost: Mutex::default(),
            speed: Mutex::new(Speed { bytes_per_second: 0.0, last: None }),
            cancel: CancellationToken::new(),
            bus,
        })
    }

    pub fn details(&self) -> Details {
        self.details.lock().clone()
    }

    pub fn edit(&self, change: impl FnOnce(&mut Details)) {
        change(&mut self.details.lock());
    }

    pub fn state(&self) -> TransferState {
        self.details.lock().state
    }

    pub fn is_finished(&self) -> bool {
        self.state().is_finished()
    }

    /// Lo que se le dice al otro equipo al cancelar.
    pub fn farewell(&self) -> Farewell {
        let reason = if self.details().stopped_by_hub { codes::STOPPED } else { codes::CANCELLED };
        Farewell { reason: Some(reason.into()) }
    }

    /// Canceló el otro equipo. El aviso del servidor de la red puede llegarle antes a él que a este.
    pub fn heard_cancel(&self, frame: &Frame) {
        if frame.parse::<Farewell>().is_ok_and(|f| f.reason.as_deref() == Some(codes::STOPPED)) {
            self.edit(|d| d.stopped_by_hub = true);
        }
    }

    /// Cambia el estado, salvo que ya haya terminado: el primer final es el que vale.
    pub fn set_state(self: &Arc<Self>, state: TransferState, error: Option<Code>, detail: Option<String>) {
        {
            let mut d = self.details.lock();
            if d.state.is_finished() {
                return;
            }
            d.state = state;
            if error.is_some() {
                d.error = error;
                d.error_detail = detail;
            }
        }
        self.bus.emit(Event::TransferChanged(self.clone()));
    }

    pub fn advance(self: &Arc<Self>, state: TransferState) {
        self.set_state(state, None, None);
    }

    /// Termina según cuántos archivos fallaron.
    pub fn finish(self: &Arc<Self>) {
        self.edit(|d| d.current_file = None);
        let Some((code, detail)) = lost_most(&self.lost.lock()) else { return self.advance(TransferState::Completed) };
        let state = if self.files_done() > 0 { TransferState::PartiallyCompleted } else { TransferState::Failed };
        self.set_state(state, Some(code), Some(detail));
    }

    pub fn add_bytes(&self, n: i64) {
        self.transferred.fetch_add(n, Ordering::Relaxed);
    }

    /// Al reanudar: lo que el receptor ya tiene (pudo perderse algo en vuelo al cortarse).
    pub fn set_transferred(&self, bytes: i64) {
        self.transferred.store(bytes.max(0), Ordering::Relaxed);
        *self.speed.lock() = Speed { bytes_per_second: 0.0, last: None };
    }

    pub fn transferred(&self) -> i64 {
        self.transferred.load(Ordering::Relaxed)
    }

    /// Llegó uno. Al recibir, dónde quedó.
    pub fn file_done(&self, path: Option<PathBuf>) {
        self.done.fetch_add(1, Ordering::Relaxed);
        if let Some(path) = path {
            Arc::make_mut(&mut self.details.lock().completed).push(path);
        }
    }

    /// Uno no llegó, y los demás siguen.
    pub fn file_lost(&self, name: impl Into<String>, why: Code) {
        self.lost.lock().push((name.into(), why));
    }

    /// Si lo que llegó ya estaba igual, quedó con su nombre de siempre y no con el que se le había reservado
    /// ("fotos (1)"): es el que se muestra y el que se abre.
    pub fn settle_names(&self, root: &Path) {
        let d = self.details();
        let reserved = root.join(&d.first_name);
        if reserved.symlink_metadata().is_ok() {
            return;
        }
        let first = d.completed.first().and_then(|p| p.strip_prefix(root).ok()?.components().next());
        if let Some(name) = first.map(|c| c.as_os_str().to_string_lossy().into_owned()) {
            self.edit(|d| {
                if d.folder.as_ref() == Some(&reserved) {
                    d.folder = Some(root.join(&name));
                }
                d.first_name = name;
            });
        }
    }

    pub fn files_done(&self) -> i32 {
        self.done.load(Ordering::Relaxed)
    }

    pub fn files_failed(&self) -> i32 {
        i32::try_from(self.lost.lock().len()).unwrap_or(i32::MAX)
    }

    /// Velocidad suavizada con media móvil exponencial, en bytes por segundo.
    fn sample_speed(&self) -> f64 {
        let bytes = self.transferred();
        let mut speed = self.speed.lock();
        match speed.last {
            None => speed.last = Some((Instant::now(), bytes)),
            Some((at, before)) if at.elapsed().as_secs_f64() >= 0.2 => {
                let instant = (bytes - before) as f64 / at.elapsed().as_secs_f64();
                speed.bytes_per_second =
                    if speed.bytes_per_second <= 0.0 { instant } else { speed.bytes_per_second * 0.75 + instant * 0.25 };
                speed.last = Some((Instant::now(), bytes));
            }
            Some(_) => {}
        }
        speed.bytes_per_second.max(0.0)
    }

    pub fn snapshot(&self) -> TransferSnapshot {
        let d = self.details();
        let transferred = self.transferred();
        let speed = if d.state == TransferState::Transferring { self.sample_speed() } else { 0.0 };
        let left = (d.total_bytes - transferred).max(0) as f64;
        TransferSnapshot {
            id: self.id.clone(),
            direction: self.direction,
            state: d.state,
            finished: d.state.is_finished(),
            error: d.error,
            error_detail: d.error_detail,
            peer_name: d.peer_name,
            peer_id: d.peer_id,
            peer_avatar: d.peer_avatar,
            peer_trusted: d.peer_trusted,
            message: d.message,
            file_count: d.file_count,
            files_done: self.files_done(),
            files_failed: self.files_failed(),
            total_bytes: d.total_bytes,
            transferred,
            fraction: match d.total_bytes {
                0 => f64::from(u8::from(d.state.is_finished())),
                total => (transferred as f64 / total as f64).clamp(0.0, 1.0),
            },
            speed,
            seconds_left: (speed >= 1.0).then(|| left / speed),
            first_name: d.first_name,
            current_file: d.current_file,
            accept_deadline: d.accept_deadline,
            folder: d.folder,
            from_store: d.from_store,
            stopped_by_hub: d.stopped_by_hub,
            started_at: self.started_at,
        }
    }
}

/// Por qué faltan archivos: el motivo que más se repite, y a cuáles les pasó (`{"names":[…],"count":7}`, con los primeros).
pub(super) fn lost_most(lost: &[(String, Code)]) -> Option<(Code, String)> {
    const SHOWN: usize = 3;
    let mut counts: HashMap<&Code, usize> = HashMap::new();
    for (_, code) in lost {
        *counts.entry(code).or_default() += 1;
    }
    // Si empatan, el primero que apareció.
    let (_, code) = lost.iter().rev().max_by_key(|(_, code)| counts[code])?;
    let names: Vec<_> = lost.iter().filter(|(_, c)| c == code).take(SHOWN).map(|(name, _)| name).collect();
    Some((code.clone(), json!({ "names": names, "count": counts[code] }).to_string()))
}
