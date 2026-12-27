//! Mandar: lo que espera destino, los envíos que se muestran y reintentar.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use altoque_core::security::base32;
use altoque_core::storage::HistoryEntry;
use altoque_core::transfer::{Direction, MAX_FILES, TransferInfo, lent};
use altoque_core::{Destination, Picked, log};
use parking_lot::Mutex;
use serde::Serialize;

use crate::session::Session;
use crate::state::{Topic, recent_id};

/// Lo elegido que todavía no tiene a quién ir: archivos, o un texto que comparte otra app.
#[derive(Clone)]
pub(crate) struct Pending {
    pub paths: Vec<PathBuf>,
    pub text: Option<String>,
    /// Para quién lo pide otra app. Es una propuesta: sale cuando la persona lo confirma.
    to: Option<String>,
    /// Cuántos archivos son en total, contando los de las carpetas, y cuánto pesan. Se mide aparte.
    measured: Option<(usize, u64)>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingView {
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<String>,
    names: Vec<String>,
    items: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    files: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<u64>,
}

#[derive(Default)]
pub struct Sending {
    pending: Mutex<Option<Pending>>,
    turn: AtomicU64,
    shown: Mutex<Vec<Arc<TransferInfo>>>,
    /// De qué acción salió cada envío, cuando fue a varias personas.
    batches: Mutex<HashMap<String, String>>,
    after_pairing: Mutex<Option<Waiting>>,
}

/// Lo que saldrá solo en cuanto esa persona acepte conectarse.
struct Waiting {
    peer: String,
    what: Pending,
    message: Option<String>,
}

impl Sending {
    pub fn show(&self, info: &Arc<TransferInfo>) {
        let mut shown = self.shown.lock();
        if !shown.iter().any(|t| t.id == info.id) {
            shown.push(info.clone());
        }
    }

    pub fn forget(&self, id: &str) {
        self.shown.lock().retain(|t| t.id != id || !t.is_finished());
        self.batches.lock().remove(id);
    }

    /// Los envíos a varios comparten una tarjeta.
    pub fn card_of(&self, info: &TransferInfo) -> String {
        self.batches.lock().get(&info.id).unwrap_or(&info.id).clone()
    }

    /// Lo pendiente sale solo cuando esa persona acepte conectarse.
    pub fn wait_for_pairing(&self, peer: &str, message: Option<String>) {
        let what = self.pending.lock().clone();
        *self.after_pairing.lock() = what.map(|what| Waiting { peer: peer.to_owned(), what, message });
    }

    pub fn take_waiting(&self, peer: &str) -> Option<(Pending, Option<String>)> {
        self.after_pairing.lock().take_if(|w| w.peer == peer).map(|w| (w.what, w.message))
    }
}

/// Cuántos archivos hay y cuánto pesan. No sigue enlaces, como el envío.
fn measure(paths: &[PathBuf]) -> (usize, u64) {
    let (mut files, mut bytes, mut queue) = (0, 0, paths.to_vec());
    while let Some(path) = queue.pop().filter(|_| files < MAX_FILES) {
        match path.symlink_metadata() {
            Ok(meta) if meta.is_dir() => queue.extend(std::fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path())),
            Ok(meta) if meta.is_file() => {
                files += 1;
                bytes += meta.len();
            }
            _ => {}
        }
    }
    (files, bytes)
}

impl Session {
    // ── Lo que espera destino ───────────────────────────────────────────────────

    pub fn set_pending(self: &Arc<Self>, paths: Vec<PathBuf>) {
        self.hold(paths, None, None);
    }

    /// Lo elegido en el menú del clic derecho. Una selección grande va llegando por partes: se suman.
    pub(crate) fn pick(self: &Arc<Self>, picked: Picked, route: &str) {
        let mut paths = picked.paths;
        if picked.more {
            let before = self.sending.pending.lock().as_ref().map(|p| p.paths.clone()).unwrap_or_default();
            paths.retain(|p| !before.contains(p));
            paths.splice(0..0, before);
        }
        self.set_pending(paths);
        self.host().show_panel(route);
    }

    /// Lo que comparte otra app: archivos, o un texto. `to`: la persona que dice, que queda elegida.
    pub fn hold(self: &Arc<Self>, paths: Vec<PathBuf>, text: Option<String>, to: Option<String>) {
        let paths: Vec<_> = paths.into_iter().filter(|p| p.symlink_metadata().is_ok()).collect();
        let turn = self.sending.turn.fetch_add(1, Ordering::Relaxed) + 1;
        let some = !paths.is_empty() || text.is_some();
        *self.sending.pending.lock() = some.then(|| Pending { paths: paths.clone(), text, to, measured: None });
        self.touch(Topic::Pending);
        if paths.is_empty() {
            return;
        }
        let session = self.clone();
        self.agent.shared.runtime.spawn_blocking(move || {
            let measured = measure(&paths);
            if session.sending.turn.load(Ordering::Relaxed) == turn {
                if let Some(pending) = session.sending.pending.lock().as_mut() {
                    pending.measured = Some(measured);
                }
                session.touch(Topic::Pending);
            }
        });
    }

    pub fn clear_pending(self: &Arc<Self>) {
        self.take_pending();
    }

    pub(crate) fn take_pending(self: &Arc<Self>) -> Option<Pending> {
        let pending = self.sending.pending.lock().take();
        if pending.is_some() {
            self.set_pending(Vec::new());
        }
        pending
    }

    /// Todos los archivos que esperan: a que se elija a quién, o a que alguien acepte conectarse.
    pub fn waiting_paths(&self) -> Vec<PathBuf> {
        let mut paths = self.sending.pending.lock().as_ref().map(|p| p.paths.clone()).unwrap_or_default();
        paths.extend(self.sending.after_pairing.lock().iter().flat_map(|w| w.what.paths.clone()));
        paths
    }

    pub fn pending_view(&self) -> Option<PendingView> {
        let pending = self.sending.pending.lock().clone()?;
        let name = |p: &PathBuf| p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned();
        Some(PendingView {
            text: pending.text,
            to: pending.to,
            names: pending.paths.iter().take(3).map(name).collect(),
            items: pending.paths.len(),
            files: pending.measured.map(|m| m.0),
            bytes: pending.measured.map(|m| m.1),
        })
    }

    // ── Enviar ──────────────────────────────────────────────────────────────────

    pub(crate) fn send_pending(self: &Arc<Self>, people: Vec<Destination>, what: Pending, message: Option<String>) {
        let Some(text) = what.text else { return self.send_to(people, what.paths, message) };
        // Un texto es un mensaje, así que solo va a compañeros.
        for to in people {
            if let Destination::Peer(peer) = to {
                self.agent.send_chat(&peer, &text);
            }
        }
    }

    /// Manda lo mismo a una o varias personas.
    pub fn send_to(self: &Arc<Self>, people: Vec<Destination>, paths: Vec<PathBuf>, message: Option<String>) {
        if paths.is_empty() {
            return;
        }
        let batch = (people.len() > 1).then(base32::random_id);
        // Primero se anota de qué acción es y después empieza: la tarjeta de la esquina ya sabe con quién va.
        let mut batches = batch.as_ref().map(|_| self.sending.batches.lock());
        for to in people {
            let info = self.agent.begin_send(to, paths.clone(), message.clone());
            if let (Some(batches), Some(batch)) = (batches.as_mut(), &batch) {
                batches.insert(info.id.clone(), batch.clone());
            }
        }
    }

    pub fn shown(&self) -> Vec<Arc<TransferInfo>> {
        self.sending.shown.lock().clone()
    }

    pub fn batch_of(&self, id: &str) -> Option<String> {
        self.sending.batches.lock().get(id).cloned()
    }

    pub fn find_shown(&self, id: &str) -> Option<Arc<TransferInfo>> {
        self.sending.shown.lock().iter().find(|t| t.id == id).cloned()
    }

    /// Vuelve a mandar lo que todavía exista. Falso si ya no queda nada de lo que se envió.
    pub fn retry(self: &Arc<Self>, peer: &str, paths: Vec<PathBuf>, message: Option<String>) -> bool {
        let there: Vec<_> = paths.into_iter().filter(|p| p.symlink_metadata().is_ok() && !lent::is_gone(p)).collect();
        if there.is_empty() {
            return false;
        }
        // Un doble clic no lo manda dos veces.
        let going = |t: &Arc<TransferInfo>| {
            let d = t.details();
            t.direction == Direction::Send && d.peer_id.as_deref() == Some(peer) && *d.sources == there
        };
        if self.agent.activity.active().iter().any(going) {
            return true;
        }
        log::write(format!("Se reintenta un envío ({} elementos).", there.len()));
        self.send_to(vec![Destination::Peer(peer.to_owned())], there, message);
        true
    }

    pub fn find_recent(&self, id: &str) -> Option<HistoryEntry> {
        self.agent.shared.history.recent(usize::MAX).into_iter().find(|e| recent_id(e) == id)
    }
}
