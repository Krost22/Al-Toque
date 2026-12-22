//! Los almacenes: carpetas del servidor que toda la red puede ver y descargar, y que solo cambia quien administra.

pub mod files;
pub mod index;

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use altoque_core::hub::api::StoreInfo;
use altoque_core::thumbs::Thumbs;
use altoque_core::{log, secure_file, transfer};
use chrono::{DateTime, Utc};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use parking_lot::{Mutex, RwLock};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use self::index::Index;
use crate::config::StoreConfig;
use crate::events::{Events, Signal};

/// Los cambios llegan en ráfagas (copiar una carpeta): se espera a que se calmen.
const SETTLE: Duration = Duration::from_millis(400);
/// Hay carpetas (de red, sobre todo) que no avisan sus cambios.
const RECHECK: Duration = Duration::from_secs(300);
const THUMB_SIDE: u32 = 360;

/// Un almacén en marcha: su configuración, su índice y quien vigila la carpeta.
pub struct Store {
    pub id: String,
    config: RwLock<Arc<StoreConfig>>,
    pub root: PathBuf,
    index: RwLock<Arc<Index>>,
    /// Dónde se recuerda cuándo apareció cada archivo.
    added_file: PathBuf,
    changed: Arc<Notify>,
    /// Un recorrido a la vez. Dice si hay fechas por guardar aunque no aparezca nada nuevo (algo cambió de lugar).
    scanning: Mutex<bool>,
    events: Events,
    stop: CancellationToken,
    _watcher: Option<RecommendedWatcher>,
}

impl Drop for Store {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Store {
    fn open(config: StoreConfig, root: PathBuf, added_file: PathBuf, events: Events) -> Arc<Self> {
        let changed = Arc::new(Notify::new());
        let notify = changed.clone();
        let watcher = notify::recommended_watcher(move |_| notify.notify_one())
            .and_then(|mut watcher| watcher.watch(&root, RecursiveMode::Recursive).map(|()| watcher))
            .inspect_err(|e| log::write(format!("No se puede vigilar {}: {e}", root.display())))
            .ok();
        let stop = CancellationToken::new();
        let store = Arc::new(Self {
            id: config.id.clone(),
            config: RwLock::new(Arc::new(config)),
            root,
            index: RwLock::default(),
            added_file,
            changed: changed.clone(),
            scanning: Mutex::new(false),
            events,
            stop: stop.clone(),
            _watcher: watcher,
        });
        let weak = Arc::downgrade(&store);
        let root = store.root.clone();
        tokio::spawn(stop.run_until_cancelled_owned(async move {
            // Subidas que quedaron a medias si el servidor se apagó de golpe.
            let _ = tokio::task::spawn_blocking(move || transfer::sweep(&root)).await;
            loop {
                let Some(store) = weak.upgrade() else { return };
                let started = Instant::now();
                let _ = tokio::task::spawn_blocking(move || store.refresh()).await;
                let took = started.elapsed();
                let _ = tokio::time::timeout(RECHECK, changed.notified()).await;
                // En una carpeta enorme cada recorrido cuesta: no se hace uno detrás de otro.
                tokio::time::sleep(SETTLE.max(took * 2)).await;
            }
        }));
        store
    }

    pub fn config(&self) -> Arc<StoreConfig> {
        self.config.read().clone()
    }

    pub fn index(&self) -> Arc<Index> {
        self.index.read().clone()
    }

    /// Hubo cambios: en breve se vuelve a mirar la carpeta.
    pub fn refresh_soon(&self) {
        self.changed.notify_one();
    }

    /// Vuelve a mirar la carpeta y avisa si algo cambió.
    pub fn refresh(&self) {
        let mut unsaved = self.scanning.lock();
        let before = self.index();
        let known = std::fs::read(&self.added_file).ok();
        let first = known.is_none();
        let added: HashMap<String, DateTime<Utc>> = if before.entries.is_empty() {
            known.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
        } else {
            before.entries.iter().map(|(path, e)| (path.clone(), e.added)).collect()
        };
        let config = self.config();
        let index = index::scan(&self.root, &config.only, &added, first);
        if index == *before && !first {
            return;
        }
        let same_paths = index.entries.len() == added.len() && index.entries.keys().all(|p| added.contains_key(p));
        if std::mem::take(&mut *unsaved) || first || !same_paths {
            let dates: HashMap<_, _> = index.entries.iter().map(|(path, e)| (path, e.added)).collect();
            let saved = serde_json::to_vec(&dates).map_err(io::Error::other);
            if let Err(error) = saved.and_then(|json| secure_file::write(&self.added_file, &json)) {
                log::write(format!("No se pudo guardar el índice de «{}»: {error}", config.name));
            }
        }
        *self.index.write() = Arc::new(index);
        self.announce();
    }

    /// Avisa que hay algo distinto que ver.
    pub fn announce(&self) {
        self.events.emit(Signal::Store { id: self.id.clone(), members_only: self.config().members_only });
    }

    /// Algo cambió de lugar: conserva su fecha de llegada, no es nuevo.
    pub fn moved(&self, from: &str, to: &str) {
        *self.scanning.lock() = true;
        let mut slot = self.index.write();
        let mut index = Index { entries: slot.entries.clone(), ..Index::default() };
        let inside = format!("{from}/");
        let paths: Vec<_> = index.entries.keys().filter(|p| *p == from || p.starts_with(&inside)).cloned().collect();
        for path in paths {
            if let Some(entry) = index.entries.remove(&path) {
                index.entries.insert(format!("{to}{}", &path[from.len()..]), entry);
            }
        }
        *slot = Arc::new(index);
    }

    pub fn info(&self) -> StoreInfo {
        let (index, config) = (self.index(), self.config());
        StoreInfo {
            id: self.id.clone(),
            name: config.name.clone(),
            description: config.description.clone(),
            files: index.files,
            bytes: index.bytes,
            updated: index.updated,
            members_only: config.members_only,
            kinds: index.kinds.clone(),
        }
    }
}

pub struct Stores {
    /// Aquí van las carpetas de los almacenes creados desde el panel.
    pub dir: PathBuf,
    index_dir: PathBuf,
    open: RwLock<Vec<Arc<Store>>>,
    pub thumbs: Thumbs,
    events: Events,
}

impl Stores {
    pub fn new(data: &Path, events: Events) -> io::Result<Self> {
        let dir = data.join("almacenes");
        std::fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            index_dir: data.join("indices"),
            open: RwLock::default(),
            thumbs: Thumbs::new(data.join("miniaturas"), THUMB_SIDE),
            events,
        })
    }

    pub fn root_of(&self, config: &StoreConfig) -> PathBuf {
        // `join` con una ruta absoluta devuelve esa ruta.
        self.dir.join(&config.folder)
    }

    /// Abre los nuevos, cierra los que ya no están y vuelve a mirar los que ahora admiten otros tipos.
    pub fn sync(&self, configs: &[StoreConfig]) {
        let mut open = self.open.write();
        let mut old = std::mem::take(&mut *open);
        for config in configs {
            let root = self.root_of(config);
            let store = match old.iter().position(|s| s.id == config.id && s.root == root) {
                Some(i) => {
                    let store = old.swap_remove(i);
                    let before = std::mem::replace(&mut *store.config.write(), Arc::new(config.clone()));
                    if before.only != config.only {
                        store.refresh_soon();
                    }
                    store
                }
                None => {
                    let added_file = self.index_dir.join(format!("{}.json", config.id));
                    Store::open(config.clone(), root, added_file, self.events.clone())
                }
            };
            open.push(store);
        }
    }

    pub fn all(&self) -> Vec<Arc<Store>> {
        self.open.read().clone()
    }

    pub fn find(&self, id: &str) -> Option<Arc<Store>> {
        self.open.read().iter().find(|s| s.id == id).cloned()
    }

    pub fn forget(&self, id: &str) {
        let _ = std::fs::remove_file(self.index_dir.join(format!("{id}.json")));
    }

    pub fn tidy(&self) {
        self.thumbs.tidy();
        self.all().iter().for_each(|s| files::tidy(&s.root));
    }
}
