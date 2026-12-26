//! El centro de la app: escucha al núcleo, decide qué se muestra y dónde, y avisa a las páginas.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use altoque_core::chat::{ChatKind, ChatMessage};
use altoque_core::portraits::Draft;
use altoque_core::storage::{AppSettings, ReceiveMode};
use altoque_core::thumbs::{self, Thumbs};
use altoque_core::transfer::{Direction, IncomingOffer, TransferInfo, TransferState};
use altoque_core::{Agent, Event};
use chrono::Utc;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio::sync::broadcast::{Receiver, error::RecvError};

use crate::commands::Found;
use crate::corner::{Card, Corner};
use crate::host::{Host, Sound};
use crate::people::Prompts;
use crate::sending::Sending;
use crate::state::{self, Topic};
use crate::updates::Updates;

/// Los cambios vienen juntos (una lista de equipos, un envío que empieza): se avisa una vez por todos.
const GATHER: Duration = Duration::from_millis(30);
/// Cada cuánto se mueve el progreso mientras hay algo en marcha.
const PROGRESS: Duration = Duration::from_millis(120);
/// Un mensaje que llega con más atraso que esto (el equipo estaba apagado) no salta en la esquina: queda sin leer.
const FRESH: Duration = Duration::from_secs(15);
const THUMB_SIDE: u32 = 560;
/// No hay nada en marcha.
const STILL: u16 = u16::MAX;

pub struct Session {
    pub agent: Arc<Agent>,
    pub corner: Corner,
    pub updates: Updates,
    pub(crate) found: Found,
    pub(crate) prompts: Prompts,
    pub(crate) sending: Sending,
    pub(crate) thumbs: Thumbs,
    /// La foto de perfil que se está encuadrando.
    pub(crate) draft: Mutex<Option<Arc<Draft>>>,
    host: OnceLock<Box<dyn Host>>,
    offers: Mutex<Vec<Arc<IncomingOffer>>>,
    /// Otra carpeta de destino elegida en una oferta que todavía no se respondió.
    offer_folders: Mutex<HashMap<String, PathBuf>>,
    /// Qué conversación mira cada ventana que tiene el foco.
    watching: Mutex<HashMap<String, String>>,
    dirty: Mutex<BTreeSet<Topic>>,
    wake: Notify,
    /// Hay algo en marcha cuyo progreso hay que ir mostrando.
    moving: Notify,
    percent: AtomicU16,
    origin: Mutex<Option<(PathBuf, bool)>>,
}

impl Session {
    pub fn new(agent: Arc<Agent>) -> Arc<Self> {
        Arc::new(Self {
            corner: Corner::default(),
            found: Found::default(),
            prompts: Prompts::default(),
            sending: Sending::default(),
            thumbs: Thumbs::new(agent.shared.paths.config_dir.join("thumbs"), THUMB_SIDE),
            draft: Mutex::default(),
            updates: Updates::default(),
            host: OnceLock::new(),
            agent,
            offers: Mutex::default(),
            offer_folders: Mutex::default(),
            watching: Mutex::default(),
            dirty: Mutex::default(),
            wake: Notify::new(),
            moving: Notify::new(),
            percent: AtomicU16::new(STILL),
            origin: Mutex::default(),
        })
    }

    pub fn start(self: &Arc<Self>, host: impl Host) {
        assert!(self.host.set(Box::new(host)).is_ok(), "la sesión ya había empezado");
        let events = self.agent.shared.bus.subscribe();
        self.agent.start();
        self.spawn(Self::follow(self.clone(), events));
        self.spawn(Self::publish(self.clone()));
        self.spawn(Self::show_progress(self.clone()));
        self.updates.start(self);
        self.tidy();
    }

    pub fn host(&self) -> &dyn Host {
        self.host.get().expect("la sesión empieza antes que sus páginas").as_ref()
    }

    pub fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        self.agent.shared.runtime.spawn(work);
    }

    pub fn settings(&self) -> AppSettings {
        self.agent.shared.settings.current()
    }

    pub fn is_spanish(&self) -> bool {
        match self.agent.shared.settings.read(|s| s.language.clone()).as_str() {
            "es" => true,
            "en" => false,
            _ => self.host().language().is_none_or(|l| l.to_lowercase().starts_with("es")),
        }
    }

    /// El texto en el idioma de la persona, para lo que no dibujan las páginas: bandeja, avisos y diálogos del sistema.
    pub fn t<'a>(&self, es: &'a str, en: &'a str) -> &'a str {
        if self.is_spanish() { es } else { en }
    }

    pub fn play(&self, sound: Sound) {
        if self.agent.shared.settings.read(|s| s.sounds) {
            self.host().play(sound);
        }
    }

    /// Las fotos pegadas en los chats se guardan para mandarlas; a los dos meses ya cumplieron. Igual las miniaturas.
    fn tidy(self: &Arc<Self>) {
        let session = self.clone();
        self.agent.shared.runtime.spawn_blocking(move || {
            session.thumbs.tidy();
            let old = std::time::SystemTime::now() - Duration::from_secs(60 * 24 * 3600);
            for entry in std::fs::read_dir(session.agent.shared.paths.pasted_dir()).into_iter().flatten().flatten() {
                if entry.metadata().and_then(|m| m.modified()).is_ok_and(|m| m < old) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        });
    }

    // ── Avisar a las páginas ────────────────────────────────────────────────────

    /// Algo de este tema cambió.
    pub fn touch(&self, topic: Topic) {
        self.dirty.lock().insert(topic);
        self.wake.notify_one();
    }

    pub fn read(&self, topic: Topic) -> Value {
        state::read(self, topic)
    }

    async fn publish(self: Arc<Self>) {
        loop {
            self.wake.notified().await;
            tokio::time::sleep(GATHER).await;
            let topics = std::mem::take(&mut *self.dirty.lock());
            self.host().changed(&topics);
            if !self.host().has_pages() {
                continue;
            }
            for topic in topics {
                self.host().emit("topic", json!([topic, self.read(topic)]));
            }
        }
    }

    async fn show_progress(self: Arc<Self>) {
        loop {
            if self.agent.activity.active().is_empty() {
                self.tell_progress(None);
                self.moving.notified().await;
            }
            self.touch(Topic::Transfers);
            let moving = self.agent.activity.active();
            let (done, total) = moving.iter().fold((0, 0), |(done, total), t| {
                let size = t.details().total_bytes;
                (done + t.transferred().min(size), total + size)
            });
            let percent = if total > 0 { (done * 100 / total).clamp(0, 100) as u8 } else { 0 };
            self.tell_progress((!moving.is_empty()).then_some(percent));
            tokio::time::sleep(PROGRESS).await;
        }
    }

    fn tell_progress(&self, percent: Option<u8>) {
        let mark = percent.map_or(STILL, u16::from);
        if self.percent.swap(mark, Ordering::Relaxed) != mark {
            self.host().progress(percent);
        }
    }

    // ── Sucesos del núcleo ──────────────────────────────────────────────────────

    async fn follow(self: Arc<Self>, mut events: Receiver<Event>) {
        loop {
            match events.recv().await {
                Ok(event) => self.on_event(event),
                // Se perdieron algunos: se vuelve a mirar todo.
                Err(RecvError::Lagged(_)) => Topic::ALL.into_iter().for_each(|t| self.touch(t)),
                Err(RecvError::Closed) => break,
            }
        }
    }

    fn on_event(self: &Arc<Self>, event: Event) {
        match event {
            Event::Offer(offer) => self.on_offer(offer),
            Event::TransferStarted(info) => self.on_started(&info),
            Event::TransferChanged(_) => {
                self.prune_offers();
                self.touch(Topic::Transfers);
            }
            Event::TransferFinished(info) => self.on_finished(&info),
            Event::Pairing(prompt) => self.on_prompt(prompt),
            Event::PairingFinished { device_id, outcome } => self.on_pairing_finished(&device_id, outcome),
            Event::PairingWindow => self.on_pairing_window(),
            Event::Peers | Event::Presence(_) => self.touch(Topic::People),
            Event::Chat { peer, message } => self.on_chat(&peer, message),
            Event::ReceiveMode | Event::Settings => {
                self.touch(Topic::Me);
                self.touch(Topic::People);
            }
            Event::Network => {
                self.touch(Topic::Me);
                self.touch(Topic::Pairing);
            }
            Event::History => self.touch(Topic::Recent),
            Event::Hub => {
                self.touch(Topic::Hubs);
                self.touch(Topic::Me);
                self.updates.hub_changed(self);
            }
            Event::Pick(paths) => {
                self.set_pending(paths);
                // En su primera página, que es donde se elige a quién.
                self.host().show_panel("/");
            }
            Event::PickCode(paths) => {
                self.set_pending(paths);
                self.host().show_panel("/conectar");
            }
            Event::Show => self.host().show_panel(""),
            Event::Quit => self.host().quit(),
            Event::ClipboardSend => self.host().send_copied(),
        }
    }

    fn on_offer(self: &Arc<Self>, offer: Arc<IncomingOffer>) {
        self.corner.put(Card::offer(&offer.transfer.id));
        self.offers.lock().push(offer);
        self.touch(Topic::Offers);
        self.touch(Topic::Corner);
        self.play(Sound::Incoming);
    }

    /// Quita las que ya se respondieron, vencieron o retiró quien las mandaba.
    pub fn prune_offers(&self) {
        let mut offers = self.offers.lock();
        let before = offers.len();
        offers.retain(|o| o.is_open());
        if offers.len() == before {
            return;
        }
        self.corner.retain(|key| {
            let id = key.strip_prefix("offer:");
            id.is_none_or(|id| offers.iter().any(|o| o.transfer.id == id))
        });
        self.offer_folders.lock().retain(|id, _| offers.iter().any(|o| o.transfer.id == *id));
        drop(offers);
        self.touch(Topic::Offers);
        self.touch(Topic::Corner);
    }

    pub fn offers(&self) -> Vec<Arc<IncomingOffer>> {
        self.offers.lock().iter().filter(|o| o.is_open()).cloned().collect()
    }

    pub fn offer_folder(&self, id: &str) -> Option<PathBuf> {
        self.offer_folders.lock().get(id).cloned()
    }

    pub fn set_offer_folder(&self, id: &str, folder: PathBuf) {
        self.offer_folders.lock().insert(id.to_owned(), folder);
        self.touch(Topic::Offers);
    }

    fn on_started(self: &Arc<Self>, info: &Arc<TransferInfo>) {
        self.sending.show(info);
        self.moving.notify_one();
        self.touch(Topic::Transfers);
        if !self.host().is_panel_open() {
            self.corner.put(Card::transfer(&self.sending.card_of(info)));
            self.touch(Topic::Corner);
        }
    }

    fn on_finished(self: &Arc<Self>, info: &Arc<TransferInfo>) {
        self.prune_offers();
        self.touch(Topic::Transfers);
        self.touch(Topic::Recent);
        self.touch(Topic::Corner);
        match info.state() {
            TransferState::Completed => self.play(Sound::Success),
            TransferState::Failed | TransferState::PartiallyCompleted => self.play(Sound::Error),
            // Uno mismo lo canceló o dijo que no: no hace falta que suene.
            _ => {}
        }
        let details = info.details();
        if info.direction == Direction::Receive && !details.completed.is_empty() {
            self.host().received(&details.completed);
        }
        // Aunque se haya escondido a mitad de camino, la tarjeta vuelve si hay algo que hacer: abrir lo que llegó o reintentar.
        let matters = match info.state() {
            TransferState::Completed => info.direction == Direction::Receive,
            TransferState::Failed | TransferState::PartiallyCompleted => true,
            _ => false,
        };
        if matters && !self.host().is_panel_focused() && !details.peer_id.is_some_and(|peer| self.is_watching(&peer)) {
            self.corner.put(Card::transfer(&self.sending.card_of(info)));
        }
        // La tarjeta de la esquina decide cuándo irse; aquí se olvida con margen de sobra.
        let (session, info) = (self.clone(), info.clone());
        self.spawn(async move {
            tokio::time::sleep(Duration::from_secs(60)).await;
            session.sending.forget(&info.id);
            session.touch(Topic::Transfers);
        });
    }

    /// ¿Hay algo a medias que se cortaría al cerrar?
    pub fn is_busy(&self) -> bool {
        self.agent.activity.active().iter().any(|t| t.direction == Direction::Send || !t.is_finished())
    }

    pub fn is_running(&self, transfer: &str) -> bool {
        self.agent.activity.find(transfer).is_some()
    }

    fn on_chat(self: &Arc<Self>, peer: &str, message: Option<ChatMessage>) {
        self.host().emit("chat", peer.into());
        self.touch(Topic::People);
        let Some(message) = message.filter(|m| m.kind == ChatKind::Text && m.author == peer) else { return };
        if self.is_watching(peer) {
            self.agent.chats.mark_read(peer);
        } else if (Utc::now() - message.received_at).abs().to_std().is_ok_and(|age| age < FRESH) {
            self.corner.add_message(peer, message.text.unwrap_or_default());
            self.touch(Topic::Corner);
            self.play(Sound::Incoming);
        }
    }

    // ── Lo que mira la persona ──────────────────────────────────────────────────

    /// El panel se abrió, se escondió o recibió el foco. Las tarjetas de la esquina son para cuando no se mira: lo que ya se
    /// ve en el panel no hace falta también ahí.
    pub fn panel_changed(&self, turned: bool, open: bool, focused: bool) {
        let mut changed = turned;
        if turned && open {
            self.agent.query();
        } else if turned {
            for info in self.agent.activity.active() {
                self.corner.put(Card::transfer(&self.sending.card_of(&info)));
            }
        }
        if open && (turned || focused) {
            let seen = ["transfer:", "message:", "hidden:"];
            changed |= self.corner.retain(|key| !seen.iter().any(|kind| key.starts_with(kind)));
        }
        if changed {
            self.touch(Topic::Corner);
        }
    }

    /// La conversación que muestra esa página, si tiene el foco.
    pub fn watched(&self, page: &str) -> Option<String> {
        self.watching.lock().get(page).cloned()
    }

    /// Una página con el foco muestra (o deja de mostrar) una conversación.
    pub fn watch(&self, page: &str, peer: Option<String>) {
        match peer {
            Some(peer) => {
                self.agent.chats.mark_read(&peer);
                self.corner.remove(&format!("message:{peer}"));
                self.touch(Topic::Corner);
                self.watching.lock().insert(page.to_owned(), peer);
            }
            None => drop(self.watching.lock().remove(page)),
        }
    }

    fn is_watching(&self, peer: &str) -> bool {
        self.watching.lock().values().any(|p| p == peer)
    }

    // ── Ajustes ─────────────────────────────────────────────────────────────────

    /// Cambia los ajustes y aplica lo que dependa de ellos.
    pub fn change_settings(self: &Arc<Self>, change: impl FnOnce(&mut AppSettings)) {
        let before = self.settings();
        self.agent.update_settings(change);
        let after = self.settings();
        self.host().settings_changed(&before, &after);
        if after.auto_update && !before.auto_update {
            self.updates.check(self);
        }
        self.touch(Topic::Me);
    }

    /// ¿El disco de esa carpeta guarda la marca de origen? FAT32 y exFAT no: Windows no avisaría al abrir un programa.
    pub fn folder_keeps_origin(&self, folder: &Path) -> bool {
        let mut known = self.origin.lock();
        if let Some((_, keeps)) = known.as_ref().filter(|(path, _)| path == folder) {
            return *keeps;
        }
        let keeps = altoque_core::transfer::origin::is_supported(folder);
        *known = Some((folder.to_owned(), keeps));
        keeps
    }

    /// El código de conexión de este equipo, si hay red y se puede recibir.
    pub fn my_code(&self) -> Option<String> {
        let shared = &self.agent.shared;
        let closed = shared.is_paused_by_network() || shared.effective_mode() == ReceiveMode::Nobody;
        if closed && !self.agent.pairing.is_window_open() { None } else { self.agent.my_code() }
    }

    /// Hace la miniatura de una foto que dentro de un momento ya no se podrá leer. Falso si no es una foto o no se pudo.
    pub async fn keep_thumb(&self, photo: &Path) -> bool {
        let size = std::fs::metadata(photo).map_or(0, |m| m.len());
        thumbs::is_supported(&photo.to_string_lossy(), size as i64) && self.thumbs.get(photo).await.is_ok()
    }

    /// El archivo número `index` de un mensaje.
    pub fn chat_file(&self, peer: &str, message: &str, index: usize) -> Option<PathBuf> {
        let message = self.agent.chats.message(peer, message)?;
        message.files?.into_iter().nth(index)?.path.map(PathBuf::from)
    }
}
