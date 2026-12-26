//! Lo que otras apps prestan para mandarlo. Se devuelve en cuanto llega a todos.

use std::collections::HashSet;
use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use altoque_core::log;
use altoque_core::transfer::{Direction, TransferState, lent};
use altoque_session::Session;
use parking_lot::Mutex;
use serde::{Deserialize, Deserializer};

/// De cuántas tandas que no salieron bien se guarda lo prestado, por si se reintenta.
const KEPT: usize = 8;
/// Entre elegir los archivos y que algo los use no pasa ni un segundo.
const UNUSED: Duration = Duration::from_secs(60);
/// De cuántas fotos por tanda se guarda la miniatura, para seguir viéndolas en la conversación.
const THUMBS: usize = 24;

/// Un archivo ya abierto por la otra app.
#[derive(Debug, Deserialize)]
pub struct Item {
    name: String,
    #[serde(rename = "fd", deserialize_with = "adopt")]
    file: File,
}

impl Item {
    pub fn new(name: &str, file: File) -> Self {
        Self { name: name.to_owned(), file }
    }
}

#[cfg(target_os = "android")]
fn adopt<'de, D: Deserializer<'de>>(given: D) -> Result<File, D::Error> {
    use std::os::fd::FromRawFd;
    let descriptor = i32::deserialize(given)?;
    // SAFETY: Java lo suelta con `detachFd` justo antes de pasarlo, y no lo vuelve a tocar.
    Ok(unsafe { File::from_raw_fd(descriptor) })
}

/// Para probar en la computadora: una ruta.
#[cfg(not(target_os = "android"))]
fn adopt<'de, D: Deserializer<'de>>(given: D) -> Result<File, D::Error> {
    File::open(String::deserialize(given)?).map_err(serde::de::Error::custom)
}

struct Batch {
    folder: PathBuf,
    paths: Vec<PathBuf>,
    since: Instant,
    sent: bool,
    failed: bool,
}

#[derive(Default)]
pub struct Outgoing(Mutex<Vec<Batch>>);

impl Outgoing {
    /// Toma lo prestado y dice con qué rutas se manda. Lo que no se pueda leer se salta.
    pub fn take_in(&self, items: Vec<Item>) -> Vec<PathBuf> {
        if items.is_empty() {
            return Vec::new();
        }
        let folder = match lent::new_folder() {
            Ok(folder) => folder,
            Err(error) => {
                log::write(format!("No hay dónde preparar lo elegido: {error}"));
                return Vec::new();
            }
        };
        let lend = |item: Item| {
            let path = lent::lend(&folder, &item.name, item.file);
            path.inspect_err(|error| log::write(format!("No se pudo leer lo elegido: {error}"))).ok()
        };
        let paths: Vec<_> = items.into_iter().filter_map(lend).collect();
        self.0.lock().push(Batch { folder, paths: paths.clone(), since: Instant::now(), sent: false, failed: false });
        paths
    }

    /// Devuelve lo que ya nadie necesita.
    pub fn tidy(&self, session: &Arc<Session>) {
        let mut batches = self.0.lock();
        if batches.is_empty() {
            return;
        }
        let (waiting, shown) = (session.waiting_paths(), session.shown());
        let mut spare = batches.len().saturating_sub(KEPT);
        let done = batches.extract_if(.., |batch| {
            let is_ours = |paths: &[PathBuf]| paths.iter().any(|p| p.starts_with(&batch.folder));
            let ours = shown.iter().filter(|t| t.direction == Direction::Send && is_ours(&t.details().sources));
            let states: Vec<_> = ours.map(|t| t.state()).collect();
            if !states.is_empty() {
                batch.sent = true;
                batch.failed = states.iter().any(|s| s.is_finished() && *s != TransferState::Completed);
            }
            if is_ours(&waiting) || states.iter().any(|s| !s.is_finished()) {
                return false;
            }
            let is_over = if batch.sent { !batch.failed } else { batch.since.elapsed() > UNUSED };
            let leaves = is_over || spare > 0;
            spare = spare.saturating_sub(usize::from(leaves));
            leaves
        });
        for batch in done {
            session.spawn(give_back(session.clone(), batch));
        }
    }
}

/// De las fotos que se mandaron queda la miniatura, que se hace ahora que todavía se pueden leer.
async fn give_back(session: Arc<Session>, batch: Batch) {
    let mut kept = HashSet::new();
    for path in batch.paths.into_iter().take(if batch.sent { THUMBS } else { 0 }) {
        if session.keep_thumb(&path).await {
            kept.insert(path);
        }
    }
    let _ = tokio::task::spawn_blocking(move || lent::give_back(&batch.folder, |path| kept.contains(path))).await;
}
