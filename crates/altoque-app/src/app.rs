//! El centro de la app: escucha al núcleo, decide qué se muestra y dónde, y avisa a las ventanas.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use altoque_core::chat::{ChatKind, ChatMessage};
use altoque_core::storage::{AppSettings, ReceiveMode};
use altoque_core::thumbs::Thumbs;
use altoque_core::transfer::{Direction, IncomingOffer, TransferInfo, TransferState};
use altoque_core::{Agent, Event, info, log};
use chrono::Utc;
use parking_lot::Mutex;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Notify;
use tokio::sync::broadcast::{Receiver, error::RecvError};

use crate::copying::Copying;
use crate::corner::{Card, Corner};
use crate::people::Prompts;
use crate::rehearsal;
use crate::sending::Sending;
use crate::state::{self, Topic};
use crate::system::{self, MenuPeer, Sound};
use crate::tray::Tray;
use crate::updates::Updates;
use crate::windows::{self, Windows};

/// Los cambios vienen juntos (una lista de equipos, un envío que empieza): se avisa una vez por todos.
const GATHER: Duration = Duration::from_millis(30);
/// Cada cuánto se mueve el progreso mientras hay algo en marcha.
const PROGRESS: Duration = Duration::from_millis(120);
/// Un mensaje que llega con más atraso que esto (el equipo estaba apagado) no salta en la esquina: queda sin leer.
const FRESH: Duration = Duration::from_secs(15);
const THUMB_SIDE: u32 = 560;

pub struct App {
    pub handle: AppHandle,
    pub agent: Arc<Agent>,
    pub corner: Corner,
    pub copying: Copying,
    pub prompts: Prompts,
    pub sending: Sending,
    pub thumbs: Thumbs,
    pub tray: Tray,
    pub updates: Updates,
    pub windows: Windows,
    offers: Mutex<Vec<Arc<IncomingOffer>>>,
    /// Otra carpeta de destino elegida en una oferta que todavía no se respondió.
    offer_folders: Mutex<HashMap<String, PathBuf>>,
    /// Qué conversación mira cada ventana que tiene el foco.
    watching: Mutex<HashMap<String, String>>,
    dirty: Mutex<BTreeSet<Topic>>,
    wake: Notify,
    /// Hay algo en marcha cuyo progreso hay que ir mostrando.
    moving: Notify,
    menu: Mutex<Option<Vec<MenuPeer>>>,
    origin: Mutex<Option<(PathBuf, bool)>>,
}

impl App {
    pub fn new(handle: AppHandle, agent: Arc<Agent>) -> Arc<Self> {
        let paths = agent.shared.paths.clone();
        Arc::new(Self {
            corner: Corner::default(),
            copying: Copying::default(),
            prompts: Prompts::default(),
            sending: Sending::default(),
            thumbs: Thumbs::new(paths.config_dir.join("thumbs"), THUMB_SIDE),
            tray: Tray::default(),
            updates: Updates::default(),
            windows: Windows::default(),
            handle,
            agent,
            offers: Mutex::default(),
            offer_folders: Mutex::default(),
            watching: Mutex::default(),
            dirty: Mutex::default(),
            wake: Notify::new(),
            moving: Notify::new(),
            menu: Mutex::default(),
            origin: Mutex::default(),
        })
    }

    pub fn start(self: &Arc<Self>, background: bool) {
        let events = self.agent.shared.bus.subscribe();
        self.agent.start();
        self.spawn(Self::follow(self.clone(), events));
        self.spawn(Self::publish(self.clone()));
        self.spawn(Self::show_progress(self.clone()));
        self.tray.install(self);
        self.refresh_integration();
        self.refresh_startup();
        self.copying.start(self);
        self.updates.start(self);
        self.tidy();
        let settings = self.agent.shared.settings.current();
        if !settings.welcome_done || !background {
            self.show_panel("");
        }
        for pinned in settings.pinned_chats.unwrap_or_default() {
            self.open_chat_window(&pinned.peer_id);
        }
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
            _ => system::language().is_none_or(|l| l.to_lowercase().starts_with("es")),
        }
    }

    /// El texto en el idioma de la persona, para lo que no dibujan las páginas: bandeja, menús y diálogos del sistema.
    pub fn t<'a>(&self, es: &'a str, en: &'a str) -> &'a str {
        if self.is_spanish() { es } else { en }
    }

    pub fn play(&self, sound: Sound) {
        if self.agent.shared.settings.read(|s| s.sounds) && !rehearsal::is_on() {
            system::play(sound);
        }
    }

    /// Las fotos pegadas en los chats se guardan para mandarlas; a los dos meses ya cumplieron. Igual las miniaturas.
    fn tidy(self: &Arc<Self>) {
        let app = self.clone();
        self.agent.shared.runtime.spawn_blocking(move || {
            app.thumbs.tidy();
            let old = std::time::SystemTime::now() - Duration::from_secs(60 * 24 * 3600);
            for entry in std::fs::read_dir(app.agent.shared.paths.pasted_dir()).into_iter().flatten().flatten() {
                if entry.metadata().and_then(|m| m.modified()).is_ok_and(|m| m < old) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        });
    }

    // ── Avisar a las ventanas ───────────────────────────────────────────────────

    /// Algo de este tema cambió.
    pub fn touch(&self, topic: Topic) {
        self.dirty.lock().insert(topic);
        self.wake.notify_one();
    }

    pub fn read(&self, topic: Topic) -> serde_json::Value {
        state::read(self, topic)
    }

    async fn publish(self: Arc<Self>) {
        loop {
            self.wake.notified().await;
            tokio::time::sleep(GATHER).await;
            let topics = std::mem::take(&mut *self.dirty.lock());
            if topics.contains(&Topic::Me) || topics.contains(&Topic::People) || topics.contains(&Topic::Update) {
                self.tray.refresh(&self);
            }
            if topics.contains(&Topic::People) {
                self.refresh_integration();
            }
            if topics.contains(&Topic::Corner) {
                self.refresh_corner();
            }
            if self.handle.webview_windows().is_empty() {
                continue;
            }
            for topic in topics {
                let _ = self.handle.emit("topic", (topic, self.read(topic)));
            }
        }
    }

    async fn show_progress(self: Arc<Self>) {
        loop {
            if self.agent.activity.active().is_empty() {
                self.moving.notified().await;
            }
            self.touch(Topic::Transfers);
            self.show_taskbar_progress();
            tokio::time::sleep(PROGRESS).await;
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
            Event::PairingWindow => self.touch(Topic::Pairing),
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
                self.show_panel("");
            }
            Event::PickCode(paths) => {
                self.set_pending(paths);
                self.show_panel("/conectar");
            }
            Event::Show => self.show_panel(""),
            Event::Quit => self.quit(),
            Event::ClipboardSend => self.copying.send_now(self),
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
        if !self.is_panel_open() {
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
        // Aunque se haya escondido a mitad de camino, la tarjeta vuelve si hay algo que hacer: abrir lo que llegó o reintentar.
        let matters = match info.state() {
            TransferState::Completed => info.direction == Direction::Receive,
            TransferState::Failed | TransferState::PartiallyCompleted => true,
            _ => false,
        };
        if matters && !self.is_panel_focused() && !info.details().peer_id.is_some_and(|peer| self.is_watching(&peer)) {
            self.corner.put(Card::transfer(&self.sending.card_of(info)));
        }
        // La tarjeta de la esquina decide cuándo irse; aquí se olvida con margen de sobra.
        let (app, info) = (self.clone(), info.clone());
        self.spawn(async move {
            tokio::time::sleep(Duration::from_secs(60)).await;
            app.sending.forget(&info.id);
            app.touch(Topic::Transfers);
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
        let _ = self.handle.emit("chat", peer);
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

    /// La conversación que muestra esa ventana, si tiene el foco.
    pub fn watched(&self, window: &str) -> Option<String> {
        self.watching.lock().get(window).cloned()
    }

    /// Una ventana con el foco muestra (o deja de mostrar) una conversación.
    pub fn watch(&self, window: &str, peer: Option<String>) {
        match peer {
            Some(peer) => {
                self.agent.chats.mark_read(&peer);
                self.corner.remove(&format!("message:{peer}"));
                self.touch(Topic::Corner);
                self.watching.lock().insert(window.to_owned(), peer);
            }
            None => drop(self.watching.lock().remove(window)),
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
        if before.start_with_system != after.start_with_system {
            self.refresh_startup();
        }
        if before.shell_integration != after.shell_integration || before.language != after.language {
            *self.menu.lock() = None;
            self.refresh_integration();
        }
        if before.keep_on_top != after.keep_on_top
            && let Some(panel) = self.handle.get_webview_window(windows::PANEL)
        {
            let _ = panel.set_always_on_top(after.keep_on_top);
        }
        self.copying.settings_changed(self);
        if after.auto_update && !before.auto_update {
            self.updates.check(self);
        }
        self.touch(Topic::Me);
    }

    /// El menú del clic derecho lista a los compañeros: se reescribe cuando cambian.
    pub fn refresh_integration(self: &Arc<Self>) {
        let settings = self.settings();
        if system::is_isolated() || self.agent.shared.paths.is_portable && !settings.shell_integration {
            return;
        }
        let mut peers: Vec<_> = self.agent.shared.trust.all();
        peers.sort_by_cached_key(|p| (!p.favorite, p.display_name().to_lowercase()));
        let peers: Vec<_> =
            peers.iter().map(|p| MenuPeer { id: p.device_id.clone(), name: p.display_name().to_owned() }).collect();
        let wanted = settings.shell_integration.then_some(peers);
        {
            let mut current = self.menu.lock();
            if *current == wanted && wanted.is_some() {
                return;
            }
            current.clone_from(&wanted);
        }
        let (spanish, quit) = (self.is_spanish(), self.t("Salir de Al Toque", "Quit Al Toque").to_owned());
        self.agent.shared.runtime.spawn_blocking(move || {
            let Some(exe) = system::exe() else { return };
            match wanted {
                Some(peers) => system::integrate(&exe, &peers, spanish),
                None => system::unintegrate(),
            }
            system::set_quit_task(&exe, &quit);
        });
    }

    fn refresh_startup(&self) {
        if system::is_isolated() {
            return;
        }
        if let Some(exe) = system::exe() {
            system::set_startup(&exe, self.agent.shared.settings.read(|s| s.start_with_system));
        }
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

    /// El archivo número `index` de un mensaje.
    pub fn chat_file(&self, peer: &str, message: &str, index: usize) -> Option<PathBuf> {
        let message = self.agent.chats.message(peer, message)?;
        message.files?.into_iter().nth(index)?.path.map(PathBuf::from)
    }

    // ── Cerrar ──────────────────────────────────────────────────────────────────

    pub fn quit(self: &Arc<Self>) {
        self.close(None);
    }

    /// Vuelve a abrirse con otra identidad.
    pub fn restart(self: &Arc<Self>) {
        self.close(Some(Box::new(|| {
            let started = system::exe().map(|exe| std::process::Command::new(exe).arg("--restart").spawn());
            if !matches!(started, Some(Ok(_))) {
                log::write("No se pudo volver a abrir la app.");
            }
        })));
    }

    /// Cierra avisando a los demás. `then` corre al final, con todo ya guardado (reiniciar, instalar una versión).
    pub fn close(self: &Arc<Self>, then: Option<Box<dyn FnOnce() + Send>>) {
        let app = self.clone();
        self.spawn(async move {
            log::write("Cerrando.");
            let start = Instant::now();
            for window in app.handle.webview_windows().into_values() {
                let _ = window.hide();
            }
            app.agent.shutdown().await;
            if let Some(then) = then {
                then();
            } else {
                app.updates.install_on_exit();
            }
            log::write(format!("{} cerrado en {} ms.", info::NAME, start.elapsed().as_millis()));
            app.handle.exit(0);
        });
    }
}
