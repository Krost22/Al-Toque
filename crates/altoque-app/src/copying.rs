//! Copiar y enviar: el atajo manda lo que está en el portapapeles y, si se quiere, al copiar algo aparece un botón para enviarlo.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use altoque_core::chat;
use altoque_core::{Destination, log};
use arboard::Clipboard;
use chrono::Local;
use parking_lot::Mutex;
use serde::Serialize;
use tauri::Manager;

use crate::app::App;
use crate::corner::Card;
use crate::state::Topic;
use crate::{rehearsal, system};

/// Más largo que esto no entra en un mensaje: va como archivo de texto.
const MAX_TEXT: usize = 8000;
const POLL: Duration = Duration::from_millis(400);
/// Donde no hay contador de copias se compara el contenido, que cuesta más.
const SLOW_POLL: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone)]
enum Copied {
    Files(Vec<PathBuf>),
    Text(String),
    /// Una imagen, ya guardada como PNG.
    Picture(PathBuf),
}

/// Lo que cuenta la tarjeta de la esquina.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyView {
    /// "offer" (botón para enviarlo), "pick" (elegir a quién), "sent" o "empty".
    step: &'static str,
    /// "files", "text" o "picture".
    what: &'static str,
    preview: String,
    count: usize,
    /// A quién va, si ya se sabe.
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<String>,
}

#[derive(Default)]
pub struct Copying {
    held: Mutex<Option<Copied>>,
    /// Por qué no funciona el atajo: "used" (otro programa lo tiene) o "unsupported".
    problem: Mutex<Option<&'static str>>,
    enabled: Mutex<bool>,
    /// Cambia para que termine quien vigilaba con los ajustes anteriores.
    watcher: AtomicU64,
}

impl Copied {
    fn view(&self, step: &'static str, target: Option<String>) -> CopyView {
        let (what, preview, count) = match self {
            Self::Files(paths) => {
                let name = paths.first().and_then(|p| p.file_name()).unwrap_or_default();
                ("files", name.to_string_lossy().into_owned(), paths.len())
            }
            Self::Text(text) => ("text", text.trim().chars().take(140).collect(), 1),
            Self::Picture(_) => ("picture", String::new(), 1),
        };
        CopyView { step, what, preview, count, target }
    }
}

/// Lo copiado ahora: archivos, texto o una imagen, en ese orden (copiar un archivo también deja su nombre como texto).
fn read_clipboard(app: &App) -> Option<Copied> {
    if rehearsal::is_on() {
        let (files, text) = rehearsal::copied();
        let text = Some(text).filter(|t| !t.trim().is_empty()).map(Copied::Text);
        return Some(files).filter(|f| !f.is_empty()).map(Copied::Files).or(text);
    }
    let mut clipboard = Clipboard::new().ok()?;
    if let Ok(files) = clipboard.get().file_list()
        && !files.is_empty()
    {
        return Some(Copied::Files(files));
    }
    if let Ok(text) = clipboard.get().text()
        && !text.trim().is_empty()
    {
        return Some(Copied::Text(text));
    }
    save_picture(app, &mut clipboard).map(Copied::Picture)
}

/// Guarda la imagen copiada como PNG: hace falta un archivo para mandarla y para verla después en el chat.
fn save_picture(app: &App, clipboard: &mut Clipboard) -> Option<PathBuf> {
    let picture = clipboard.get().image().ok()?;
    let (width, height) = (u32::try_from(picture.width).ok()?, u32::try_from(picture.height).ok()?);
    let pixels = image::RgbaImage::from_raw(width, height, picture.bytes.into_owned())?;
    let dir = app.agent.shared.paths.pasted_dir();
    altoque_core::secure_file::ensure_private_dir(&dir).ok()?;
    let file = dir.join(format!("{} {}.png", app.t("Imagen", "Image"), Local::now().format("%Y-%m-%d %H%M%S%3f")));
    pixels.save(&file).inspect_err(|e| log::write(format!("No se pudo guardar la imagen copiada: {e}"))).ok()?;
    Some(file)
}

impl Copying {
    pub fn view(&self) -> serde_json::Value {
        let keys = if cfg!(target_os = "macos") { "⌃⌥C" } else { "Ctrl+Alt+C" };
        serde_json::json!({ "keys": keys, "problem": *self.problem.lock() })
    }

    pub fn start(&self, app: &Arc<App>) {
        let pressed = app.clone();
        hotkey::on_press(move || pressed.copying.send_now(&pressed));
        self.settings_changed(app);
    }

    pub fn settings_changed(&self, app: &Arc<App>) {
        let (enabled, offer) = app.agent.shared.settings.read(|s| (s.copy_send_enabled, s.copy_send_offer));
        if std::mem::replace(&mut *self.enabled.lock(), enabled) != enabled {
            let notify = app.clone();
            hotkey::set(app, enabled, move |problem| {
                *notify.copying.problem.lock() = problem;
                notify.touch(Topic::Me);
            });
        }
        let turn = self.watcher.fetch_add(1, Ordering::Relaxed) + 1;
        if enabled && offer {
            app.spawn(watch(app.clone(), turn));
        }
    }

    /// El atajo: manda lo copiado a quien esté fijado, o pregunta a quién.
    pub fn send_now(&self, app: &Arc<App>) {
        let app = app.clone();
        self.runtime(&app).spawn_blocking(move || {
            let Some(copied) = read_clipboard(&app) else {
                let nothing = CopyView { step: "empty", what: "text", preview: String::new(), count: 0, target: None };
                app.corner.put(Card::copy(nothing));
                app.touch(Topic::Corner);
                return;
            };
            let target = app.copy_target();
            *app.copying.held.lock() = Some(copied);
            match target {
                Some(peer) => app.send_copied(&peer),
                None => app.show_copied("pick"),
            }
        });
    }

    fn runtime(&self, app: &App) -> tokio::runtime::Handle {
        app.agent.shared.runtime.clone()
    }
}

impl App {
    /// A quién va siempre lo copiado, si se fijó a alguien y sigue siendo compañero.
    fn copy_target(&self) -> Option<String> {
        let shared = &self.agent.shared;
        shared.settings.read(|s| s.copy_send_target.clone()).filter(|id| shared.trust.contains(id) && !shared.is_blocked(id))
    }

    pub fn show_copied(&self, step: &'static str) {
        if let Some(copied) = self.copying.held.lock().as_ref() {
            self.corner.put(Card::copy(copied.view(step, self.copy_target())));
        }
        self.touch(Topic::Corner);
    }

    /// Manda lo que se tenía guardado a esa persona.
    pub fn send_copied(self: &Arc<Self>, peer: &str) {
        let Some(copied) = self.copying.held.lock().take() else { return };
        let sent = copied.view("sent", Some(peer.to_owned()));
        let to = || vec![Destination::Peer(peer.to_owned())];
        match copied {
            Copied::Text(text) if text.encode_utf16().count() <= MAX_TEXT => {
                debug_assert!(!chat::clean(&text).is_empty());
                self.agent.send_chat(peer, &text);
                self.corner.put(Card::copy(sent));
            }
            Copied::Text(text) => {
                let dir = self.agent.shared.paths.pasted_dir();
                let name = format!("{} {}.txt", self.t("Texto copiado", "Copied text"), Local::now().format("%Y-%m-%d %H%M%S"));
                let file = dir.join(name);
                let saved =
                    altoque_core::secure_file::ensure_private_dir(&dir).and_then(|()| std::fs::write(&file, text.as_bytes()));
                if saved.is_ok() {
                    self.send_to(to(), vec![file], None);
                }
                self.corner.remove("copy:");
            }
            // El envío tiene su propia tarjeta.
            Copied::Files(paths) => {
                self.corner.remove("copy:");
                self.send_to(to(), paths, None);
            }
            Copied::Picture(file) => {
                self.corner.remove("copy:");
                self.send_to(to(), vec![file], None);
            }
        }
        self.touch(Topic::Corner);
    }

    /// Lo pegado en una conversación con Ctrl+V que no es texto: archivos o una imagen. Falso si no había nada de eso.
    pub fn paste_into(self: &Arc<Self>, peer: &str) -> bool {
        let paths = match read_clipboard(self) {
            Some(Copied::Files(paths)) => paths,
            Some(Copied::Picture(file)) => vec![file],
            _ => return false,
        };
        self.send_to(vec![Destination::Peer(peer.to_owned())], paths, None);
        true
    }
}

/// Vigila las copias y ofrece mandar cada una. No se mete con lo que copian los gestores de contraseñas ni con lo que se copia
/// dentro de Al Toque.
async fn watch(app: Arc<App>, turn: u64) {
    let counts = system::clipboard_count().is_some();
    let look = || match () {
        () if rehearsal::is_on() => rehearsal::copied_mark(),
        () if counts => system::clipboard_count(),
        () => content_mark(),
    };
    let mut last = look();
    loop {
        tokio::time::sleep(if counts { POLL } else { SLOW_POLL }).await;
        if app.copying.watcher.load(Ordering::Relaxed) != turn {
            return;
        }
        let now = look();
        if now == last {
            continue;
        }
        last = now;
        let own = app.handle.webview_windows().values().any(|w| w.is_focused().unwrap_or(false));
        if own || system::clipboard_is_private() {
            continue;
        }
        let reader = app.clone();
        let copied = tokio::task::spawn_blocking(move || read_clipboard(&reader)).await.ok().flatten();
        if let Some(copied) = copied {
            *app.copying.held.lock() = Some(copied);
            app.show_copied("offer");
        }
    }
}

/// Una marca del contenido, para notar que cambió donde el sistema no lleva la cuenta.
fn content_mark() -> Option<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut clipboard = Clipboard::new().ok()?;
    let mut hasher = DefaultHasher::new();
    clipboard.get().file_list().ok().hash(&mut hasher);
    clipboard.get().text().ok().hash(&mut hasher);
    if let Ok(picture) = clipboard.get().image() {
        (picture.width, picture.height, picture.bytes.len()).hash(&mut hasher);
    }
    Some(hasher.finish())
}

/// El atajo global. Vive en el hilo de la interfaz, que es el que recibe las teclas.
mod hotkey {
    use std::cell::RefCell;
    use std::sync::Arc;

    use altoque_core::log;
    use global_hotkey::hotkey::{Code, HotKey, Modifiers};
    use global_hotkey::{Error, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

    use super::{App, rehearsal};

    thread_local! {
        static MANAGER: RefCell<Option<GlobalHotKeyManager>> = const { RefCell::new(None) };
    }

    pub fn on_press(work: impl Fn() + Send + Sync + 'static) {
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state == HotKeyState::Pressed {
                work();
            }
        }));
    }

    /// Lo activa o lo suelta y avisa si no se pudo. En Wayland ningún programa puede escuchar teclas de otros.
    pub fn set(app: &Arc<App>, on: bool, done: impl FnOnce(Option<&'static str>) + Send + 'static) {
        if rehearsal::is_on() {
            return done(None);
        }
        let key = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyC);
        let _ = app.handle.run_on_main_thread(move || {
            let problem = MANAGER.with_borrow_mut(|manager| {
                if !on {
                    let _ = manager.as_ref().map(|m| m.unregister(key));
                    return None;
                }
                if manager.is_none() {
                    *manager = GlobalHotKeyManager::new().ok();
                }
                match manager.as_ref()?.register(key) {
                    Ok(()) => None,
                    Err(Error::AlreadyRegistered(_)) => Some("used"),
                    Err(error) => {
                        log::write(format!("El atajo no está disponible: {error}"));
                        Some("unsupported")
                    }
                }
            });
            done(problem);
        });
    }
}
