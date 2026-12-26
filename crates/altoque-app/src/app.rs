//! La sesión en el escritorio: sus ventanas, la bandeja, el menú del clic derecho y el portapapeles.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use altoque_core::storage::AppSettings;
use altoque_core::{Agent, info, log, thumbs};
use altoque_session::updates::{Installer, Ready, finish};
use altoque_session::{Host, Later, Pick, Session, Sound, Topic};
use parking_lot::Mutex;
use serde_json::{Map, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::copying::Copying;
use crate::system::{self, MenuPeer};
use crate::tray::Tray;
use crate::windows::{self, Windows};
use crate::{installing, rehearsal};

pub struct App {
    pub session: Arc<Session>,
    pub handle: AppHandle,
    pub copying: Copying,
    pub tray: Tray,
    pub windows: Windows,
    /// Lo que muestra ahora el menú del clic derecho.
    menu: Mutex<Option<Vec<MenuPeer>>>,
}

/// Todo lo que no es del escritorio lo sabe la sesión.
impl Deref for App {
    type Target = Arc<Session>;

    fn deref(&self) -> &Self::Target {
        &self.session
    }
}

impl App {
    pub fn new(handle: AppHandle, agent: Arc<Agent>) -> Arc<Self> {
        Arc::new(Self {
            session: Session::new(agent),
            handle,
            copying: Copying::default(),
            tray: Tray::default(),
            windows: Windows::default(),
            menu: Mutex::default(),
        })
    }

    pub fn start(self: &Arc<Self>, background: bool) {
        self.session.start(Desktop(self.clone()));
        self.tray.install(self);
        self.refresh_integration();
        self.refresh_startup();
        self.copying.start(self);
        let settings = self.settings();
        if !settings.welcome_done || !background {
            self.show_panel("");
        }
        for pinned in settings.pinned_chats.unwrap_or_default() {
            self.open_chat_window(&pinned.peer_id);
        }
        self.trim_later();
    }

    fn settings_changed(self: &Arc<Self>, before: &AppSettings, after: &AppSettings) {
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
        if after.allow_public_networks && !before.allow_public_networks {
            self.open_public_firewall();
        }
    }

    /// Windows bloquea por su cuenta lo que llega en redes públicas: se le pide permiso una sola vez.
    pub fn open_public_firewall(self: &Arc<Self>) {
        if !cfg!(windows) || system::is_isolated() || self.settings().public_firewall_rule_added {
            return;
        }
        let app = self.clone();
        self.agent.shared.runtime.spawn_blocking(move || {
            if system::request_firewall(true) {
                app.agent.shared.update_settings(|s| s.public_firewall_rule_added = true);
            }
        });
    }

    /// El menú del clic derecho lista a los compañeros: se reescribe cuando cambian.
    fn refresh_integration(self: &Arc<Self>) {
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

    // ── Cerrar ──────────────────────────────────────────────────────────────────

    pub fn quit(self: &Arc<Self>) {
        self.close(None);
    }

    /// Cierra avisando a los demás. `then` corre al final, con todo ya guardado (reiniciar, instalar una versión).
    fn close(self: &Arc<Self>, then: Option<Box<dyn FnOnce() + Send>>) {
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

/// Lo que la sesión le pide a este aparato.
struct Desktop(Arc<App>);

impl Host for Desktop {
    fn emit(&self, event: &str, value: Value) {
        let _ = self.0.handle.emit(event, value);
    }

    fn has_pages(&self) -> bool {
        !self.0.handle.webview_windows().is_empty()
    }

    fn is_panel_open(&self) -> bool {
        self.0.is_panel_open()
    }

    fn is_panel_focused(&self) -> bool {
        self.0.is_panel_focused()
    }

    fn show_panel(&self, route: &str) {
        self.0.show_panel(route);
    }

    fn choose<'a>(&'a self, page: &'a str, title: &'a str, what: Pick) -> Later<'a, Vec<PathBuf>> {
        Box::pin(async move {
            if rehearsal::is_on() {
                return rehearsal::chosen();
            }
            let dialog = self.0.dialog(page).set_title(title);
            let chosen = match what {
                Pick::Folders => dialog.pick_folders().await,
                Pick::Files | Pick::Photos => dialog.pick_files().await,
                Pick::Portrait => {
                    let images = self.0.session.t("Imágenes", "Images");
                    dialog.add_filter(images, thumbs::EXTENSIONS).pick_file().await.map(|file| vec![file])
                }
            };
            chosen.unwrap_or_default().into_iter().map(|f| f.path().to_owned()).collect()
        })
    }

    fn choose_place<'a>(&'a self, page: &'a str, title: &'a str, start: Option<PathBuf>) -> Later<'a, Option<PathBuf>> {
        Box::pin(async move {
            if rehearsal::is_on() {
                return rehearsal::chosen().into_iter().next();
            }
            let dialog = self.0.dialog(page).set_title(title);
            let dialog = start.into_iter().fold(dialog, |dialog, folder| dialog.set_directory(folder));
            dialog.pick_folder().await.map(|folder| folder.path().to_owned())
        })
    }

    fn open(&self, path: &Path) -> io::Result<()> {
        system::open(path.as_os_str())
    }

    fn reveal(&self, path: &Path) -> io::Result<()> {
        system::reveal(path)
    }

    fn browse(&self, url: &str) -> io::Result<()> {
        system::open(OsStr::new(url))
    }

    fn changed(&self, topics: &BTreeSet<Topic>) {
        let any = |of: &[Topic]| of.iter().any(|t| topics.contains(t));
        if any(&[Topic::Me, Topic::People, Topic::Update]) {
            self.0.tray.refresh(&self.0);
        }
        if any(&[Topic::People]) {
            self.0.refresh_integration();
        }
        if any(&[Topic::Corner]) {
            self.0.refresh_corner();
        }
    }

    fn settings_changed(&self, before: &AppSettings, after: &AppSettings) {
        self.0.settings_changed(before, after);
    }

    fn progress(&self, percent: Option<u8>) {
        self.0.show_taskbar_progress(percent);
    }

    fn forgotten(&self, peer: &str) {
        self.0.unpin(peer);
    }

    fn merged(&self, from: &str, into: &str) {
        if self.0.is_pinned(from) {
            self.0.unpin(from);
            self.0.pin(into);
        }
    }

    fn play(&self, sound: Sound) {
        if !rehearsal::is_on() {
            system::play(sound);
        }
    }

    fn send_copied(&self) {
        self.0.copying.send_now(&self.0);
    }

    fn language(&self) -> Option<String> {
        system::language()
    }

    fn extras(&self) -> Map<String, Value> {
        Map::from_iter([("shortcut".to_owned(), self.0.copying.view())])
    }

    fn installer(&self) -> Option<Box<dyn Installer>> {
        installing::detect()
    }

    fn install(&self, ready: Box<dyn Ready>) {
        let arguments = if self.is_panel_open() { vec![] } else { vec!["--background"] };
        self.0.close(Some(Box::new(move || finish(ready, Some(arguments)))));
    }

    fn restart(&self) {
        self.0.close(Some(Box::new(|| {
            let started = system::exe().map(|exe| std::process::Command::new(exe).arg("--restart").spawn());
            if !matches!(started, Some(Ok(_))) {
                log::write("No se pudo volver a abrir la app.");
            }
        })));
    }

    fn quit(&self) {
        self.0.quit();
    }
}
