//! Las ventanas: el panel, la esquina de avisos, los chats fijados y el visor de fotos. Se crean cuando hacen falta: mientras
//! nadie mira, la app es solo el núcleo y el ícono de la bandeja.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use altoque_core::log;
use altoque_core::storage::{MAX_PINNED, PinnedChat};
use altoque_session::{Card, Topic};
use parking_lot::Mutex;
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, Monitor, PhysicalPosition, PhysicalSize, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, Window, WindowEvent, Wry, webview::NewWindowResponse,
};

use crate::app::App;
use crate::rehearsal;
use crate::system::{self, Care, Fallen};

/// Las páginas llegan por un protocolo propio.
pub const SCHEME: &str = "altoque";

pub const PANEL: &str = "panel";
pub const CORNER: &str = "corner";
pub const VIEWER: &str = "viewer";
const CHAT: &str = "chat-";

const PANEL_SIZE: (f64, f64) = (420.0, 680.0);
const CHAT_SIZE: (f64, f64) = (340.0, 460.0);
/// La altura de un chat fijado que se encogió a su cabecera.
pub const COLLAPSED: f64 = 58.0;
const CORNER_WIDTH: f64 = 384.0;
/// Separación con el borde de la pantalla.
const MARGIN: f64 = 14.0;
/// Si una página no avisa que se dibujó, la ventana se muestra igual.
const PATIENCE: Duration = Duration::from_secs(3);
/// Cuántas veces se intenta crear una ventana, y cuánto se espera entre una y otra.
const BUILD_TRIES: usize = 12;
const BUILD_WAIT: Duration = Duration::from_millis(400);
/// Si el visor web se cae más veces que esto en un minuto, no se insiste: la ventana vuelve cuando la persona la pida.
const MAX_FALLS: usize = 3;
/// Lo que ya no se ve se conserva un rato, por si vuelve enseguida: el panel escondido, tal como estaba, y la esquina vacía.
/// Después se suelta entero, y con la última página se va también el visor web, que es casi toda la memoria que usa la app.
const KEEP: Duration = Duration::from_secs(30);
/// Lo que tarda en irse el visor web cuando ya no lo usa nadie.
const FAREWELL: Duration = Duration::from_secs(5);
/// Al tocar el ícono de la bandeja, el panel pierde el foco un instante antes de que llegue el toque.
const JUST_NOW: Duration = Duration::from_millis(400);
/// Opciones del visor web de Windows. Para dibujar una ventana pequeña no hace falta la tarjeta gráfica, y tenerla lista ocupa
/// más que la app entera; tampoco hacen falta los servicios con los que un navegador se pone al día por internet. Las dos primeras
/// son las que pone Tauri si no se le da ninguna.
#[cfg(windows)]
const BROWSER: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required \
    --disable-gpu --disable-background-networking --disable-component-update --disable-domain-reliability --disable-extensions \
    --disable-sync";

#[derive(Default)]
pub struct Windows {
    /// Crear una ventana lleva un momento: de a una, para no crear dos veces la misma.
    opening: Mutex<()>,
    /// Las que se muestran en cuanto su página termine de dibujarse; el valor dice si toman el foco.
    waiting: Mutex<Vec<(String, bool)>>,
    panel_open: AtomicBool,
    /// Cada cambio de tamaño o de lugar invalida el guardado anterior: se guarda cuando se quedan quietas.
    moved: AtomicU64,
    corner_height: Mutex<Option<f64>>,
    corner_turn: AtomicU64,
    collapsed: Mutex<HashSet<String>>,
    /// Cuándo se cayó el visor web de cada ventana.
    falls: Mutex<HashMap<String, Vec<Instant>>>,
    /// Las que ya se mostraron, y cuánta atención reciben.
    care: Mutex<HashMap<String, Care>>,
    /// Cambia cada vez que el panel se ve o se deja de ver.
    panel_turn: AtomicU64,
    left: Mutex<Left>,
}

/// Cómo estaba el panel, para volver a abrirlo igual.
#[derive(Debug, Clone, Default)]
struct Left {
    route: String,
    at: Option<PhysicalPosition<i32>>,
    maximized: bool,
    /// Cuándo perdió el foco.
    since: Option<Instant>,
}

/// La dirección de una página de la app. `route` va después de `#`.
fn url(page: &str, route: &str) -> Url {
    let origin = if cfg!(windows) { "http://altoque.localhost" } else { "altoque://localhost" };
    Url::parse(&format!("{origin}/app/{page}.html#{route}")).expect("dirección propia")
}

/// Solo se navega entre las páginas de la app.
fn is_ours(url: &Url) -> bool {
    let ours = matches!((url.scheme(), url.host_str()), ("http", Some("altoque.localhost")) | (SCHEME, Some("localhost")));
    // Un PDF de un almacén se muestra dentro de un marco.
    (ours && (url.path().starts_with("/app/") || url.path().starts_with("/store/"))) || url.as_str() == "about:blank"
}

fn away(position: PhysicalPosition<i32>) -> PhysicalPosition<i32> {
    if rehearsal::is_on() { PhysicalPosition::new(position.x - 30_000, position.y) } else { position }
}

/// La esquina de abajo a la derecha, junto a la bandeja. En macOS el ícono vive arriba: la de arriba a la derecha.
fn corner_of(monitor: &Monitor, size: PhysicalSize<u32>) -> PhysicalPosition<i32> {
    let (area, margin) = (monitor.work_area(), (MARGIN * monitor.scale_factor()) as i32);
    let right = area.position.x + area.size.width as i32 - size.width as i32 - margin;
    let y = if cfg!(target_os = "macos") { margin } else { area.size.height as i32 - size.height as i32 - margin };
    PhysicalPosition::new(right.max(area.position.x), area.position.y + y.max(0))
}

type Place = (PhysicalPosition<i32>, PhysicalSize<u32>);
type Builder<'a> = WebviewWindowBuilder<'a, Wry, AppHandle>;

fn overlap((a, first): Place, (b, second): Place) -> bool {
    let meet = |from: i32, length: u32, other: i32, extent: u32| from < other + extent as i32 && other < from + length as i32;
    meet(a.x, first.width, b.x, second.width) && meet(a.y, first.height, b.y, second.height)
}

fn is_open(window: &Window) -> bool {
    window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false)
}

fn main_monitor(handle: &AppHandle) -> Option<Monitor> {
    handle.primary_monitor().ok().flatten().or_else(|| handle.available_monitors().ok()?.into_iter().next())
}

pub fn chat_label(peer: &str) -> String {
    format!("{CHAT}{peer}")
}

impl App {
    /// Una ventana sin marco del sistema: la dibuja su página. Se crea escondida y aparece ya dibujada.
    fn build(
        self: &Arc<Self>,
        label: &str,
        page: &str,
        route: &str,
        shape: impl Fn(Builder) -> Builder,
    ) -> Option<WebviewWindow> {
        // Si la app se acaba de cerrar de golpe, el visor web anterior tarda un momento en soltar sus archivos.
        for _ in 0..BUILD_TRIES {
            match self.try_build(label, page, route, &shape) {
                Ok(window) => {
                    system::round_corners(&window);
                    let (app, label) = (self.clone(), label.to_owned());
                    system::watch_webview(&window, move |fallen| app.recover(&label, fallen));
                    return Some(window);
                }
                Err(error) => log::write(format!("No se pudo abrir la ventana «{label}»: {error}")),
            }
            std::thread::sleep(BUILD_WAIT);
        }
        None
    }

    fn try_build(
        &self,
        label: &str,
        page: &str,
        route: &str,
        shape: impl Fn(Builder) -> Builder,
    ) -> tauri::Result<WebviewWindow> {
        let builder = WebviewWindowBuilder::new(&self.handle, label, WebviewUrl::CustomProtocol(url(page, route)))
            .title("Al Toque")
            .visible(false)
            .decorations(false)
            .shadow(true)
            .browser_accelerator_keys(false)
            .zoom_hotkeys_enabled(false)
            .general_autofill_enabled(false)
            .on_navigation(is_ours)
            .on_new_window(|_, _| NewWindowResponse::Deny);
        // Con datos propios (portable o pruebas), también los del navegador van ahí.
        let paths = &self.agent.shared.paths;
        let builder = if paths.is_portable || system::is_isolated() {
            builder.data_directory(paths.config_dir.join("webview"))
        } else {
            builder
        };
        let mut builder = shape(builder);
        #[cfg(windows)]
        {
            builder = builder.additional_browser_args(BROWSER);
        }
        if rehearsal::is_on() {
            builder = builder.skip_taskbar(true).focused(false);
        }
        builder.build()
    }

    /// Se cayó el visor web y la ventana quedó en blanco: vuelve a estar como estaba.
    pub fn recover(self: &Arc<Self>, label: &str, fallen: Fallen) {
        let again = {
            let mut falls = self.windows.falls.lock();
            let mine = falls.entry(label.to_owned()).or_default();
            mine.retain(|at| at.elapsed() < Duration::from_secs(60));
            mine.push(Instant::now());
            mine.len() <= MAX_FALLS
        };
        log::write(format!("Se cayó el visor web de «{label}» ({fallen:?}){}", if again { "." } else { " demasiadas veces." }));
        let Some(window) = self.handle.get_webview_window(label) else { return };
        if fallen == Fallen::Page && again {
            let _ = window.reload();
            return;
        }
        let focused = window.is_focused().unwrap_or(false);
        let route = self.watched(label).map(|peer| format!("/chat/{peer}")).unwrap_or_default();
        let wanted = again && (label != PANEL || self.is_panel_open());
        if label == CORNER {
            self.windows.corner_height.lock().take();
        }
        let _ = window.destroy();
        if !wanted {
            return;
        }
        let label = label.to_owned();
        self.open_window(move |app| {
            // Hasta que la anterior no termine de irse no puede haber otra con el mismo nombre.
            for _ in 0..100 {
                if app.handle.get_webview_window(&label).is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            match label.as_str() {
                PANEL => app.open_panel(&route, focused),
                CORNER => app.refresh_corner(),
                // Los chats fijados vuelven; una foto abierta en grande, no.
                _ => drop(label.strip_prefix(CHAT).map(|peer| app.open_chat_window(peer))),
            }
        });
    }

    /// Hay que llamarlo fuera del hilo de la interfaz: espera a que la ventana exista.
    fn open_window(self: &Arc<Self>, work: impl FnOnce(&Arc<Self>) + Send + 'static) {
        let app = self.clone();
        self.agent.shared.runtime.spawn_blocking(move || {
            let _turn = app.windows.opening.lock();
            work(&app);
        });
    }

    fn show_when_ready(self: &Arc<Self>, label: &str, focus: bool) {
        self.windows.waiting.lock().push((label.to_owned(), focus));
        let (app, label) = (self.clone(), label.to_owned());
        self.spawn(async move {
            tokio::time::sleep(PATIENCE).await;
            app.show_waiting(&label);
        });
    }

    /// La página de esa ventana ya se dibujó.
    pub fn page_ready(self: &Arc<Self>, label: &str) {
        if label == PANEL {
            log::write("La interfaz está lista.");
        }
        self.show_waiting(label);
    }

    /// La muestra si se pidió abrirla y todavía no se había hecho.
    fn show_waiting(self: &Arc<Self>, label: &str) {
        let waiting = {
            let mut waiting = self.windows.waiting.lock();
            waiting.iter().position(|(l, _)| l == label).map(|i| waiting.remove(i))
        };
        if let Some(((_, focus), window)) = waiting.zip(self.handle.get_webview_window(label)) {
            self.present(&window, focus);
        }
    }

    /// La ventana del panel no se cierra: se esconde (ver [`Self::hide_panel`]).
    pub fn close_window(&self, label: &str) {
        if let Some(window) = self.handle.get_webview_window(label) {
            let _ = window.close();
        }
    }

    /// Una página que no se ve descansa (ver [`system::rest`]). Antes de mostrarse por primera vez no: se está dibujando.
    fn seen(self: &Arc<Self>, label: &str, seen: bool) {
        if seen {
            self.windows.care.lock().entry(label.to_owned()).or_insert(Care::Used);
        }
        let changed = self.set_care(label, |now| match (seen, now) {
            (true, Care::Unseen) => Care::Used,
            (true, _) => now,
            (false, _) => Care::Unseen,
        });
        if changed && label == PANEL {
            let turn = self.windows.panel_turn.fetch_add(1, Ordering::Relaxed) + 1;
            if !seen {
                self.release_later(turn);
            }
        }
    }

    /// La página avisa cuando lleva un rato sin que nadie la use, y cuando vuelve a usarse.
    pub fn attended(self: &Arc<Self>, label: &str, on: bool) {
        self.set_care(label, |now| match now {
            Care::Unseen => now,
            _ if on => Care::Used,
            _ => Care::Idle,
        });
    }

    fn set_care(self: &Arc<Self>, label: &str, change: impl FnOnce(Care) -> Care) -> bool {
        {
            let mut all = self.windows.care.lock();
            let Some(care) = all.get_mut(label) else { return false };
            let next = change(*care);
            if std::mem::replace(care, next) == next {
                return false;
            }
        }
        if let Some(window) = self.handle.get_webview_window(label) {
            let (app, label) = (self.clone(), label.to_owned());
            // Se decide al llegar al hilo de la interfaz: si mientras tanto volvió a cambiar, vale lo último.
            system::rest(&window, move || app.windows.care.lock().get(&label).copied().unwrap_or(Care::Used));
        }
        true
    }

    // ── Esconder el panel ───────────────────────────────────────────────────────

    /// Sale de la pantalla y de la barra de tareas: la app se queda en el ícono de la bandeja. Hay escritorios de Linux que no
    /// tienen bandeja, y ahí la barra es la única forma de volver: solo se minimiza.
    fn hide_panel(self: &Arc<Self>) {
        let Some(panel) = self.handle.get_webview_window(PANEL) else { return };
        if !self.tray.is_there() {
            let _ = panel.minimize();
            return;
        }
        if rehearsal::is_on() {
            system::hide_quietly(&panel);
        } else {
            let _ = panel.hide();
        }
        // Esconderla no siempre produce un suceso.
        self.seen(PANEL, false);
        self.panel_changed(&panel.as_ref().window());
        // Quien no la encuentre en la barra creería que se cerró: la primera vez se dice dónde está.
        if !self.agent.shared.settings.read(|s| s.hide_explained) {
            self.agent.shared.update_settings(|s| s.hide_explained = true);
            self.corner.put(Card::hidden());
            self.touch(Topic::Corner);
        }
    }

    /// Si el panel sigue escondido al cabo de un rato, se le pregunta a su página si se puede ir. Contesta con «let_go», salvo que
    /// haya algo a medio escribir o una pregunta abierta.
    fn release_later(self: &Arc<Self>, turn: u64) {
        if !self.tray.is_there() {
            return;
        }
        let app = self.clone();
        self.spawn(async move {
            tokio::time::sleep(rehearsal::keep().unwrap_or(KEEP)).await;
            if app.windows.panel_turn.load(Ordering::Relaxed) == turn {
                let _ = app.handle.emit_to(PANEL, "rest", ());
            }
        });
    }

    /// Cierra el panel de verdad. La próxima vez se abre en `route`.
    pub fn release_panel(self: &Arc<Self>, route: String) {
        let Some(panel) = self.handle.get_webview_window(PANEL).filter(|_| !self.is_panel_open()) else { return };
        self.windows.left.lock().route = route;
        let _ = panel.destroy();
        self.trim_later();
    }

    /// Cuando el visor web se fue, se devuelve también lo que Al Toque usó para manejarlo.
    pub fn trim_later(self: &Arc<Self>) {
        let app = self.clone();
        self.spawn(async move {
            tokio::time::sleep(FAREWELL).await;
            if app.handle.webview_windows().is_empty() {
                system::trim();
            }
        });
    }

    fn present(self: &Arc<Self>, window: &WebviewWindow, focus: bool) {
        self.seen(window.label(), true);
        if rehearsal::is_on() {
            let (Ok(position), Ok(size)) = (window.outer_position(), window.outer_size()) else { return };
            system::show_quietly(window, position, size);
        } else {
            let _ = window.unminimize();
            let _ = window.show();
            if focus {
                let _ = window.set_focus();
            }
        }
        if window.label() == PANEL {
            // Escondida no se puede maximizar: aparecería a medio dibujar.
            if self.windows.left.lock().maximized && !window.is_maximized().unwrap_or(true) {
                let _ = window.maximize();
            }
            // Mostrarla sin que tome el foco no siempre produce un suceso.
            self.panel_changed(&window.as_ref().window());
        }
    }

    // ── El panel ────────────────────────────────────────────────────────────────

    pub fn is_panel_open(&self) -> bool {
        self.windows.panel_open.load(Ordering::Relaxed)
    }

    /// La persona lo está mirando.
    pub fn is_panel_focused(&self) -> bool {
        self.handle.get_webview_window(PANEL).is_some_and(|p| p.is_focused().unwrap_or(false))
    }

    /// Muestra el panel. `route` es la página que se pide (vacía: donde estaba).
    pub fn show_panel(self: &Arc<Self>, route: &str) {
        self.open_panel(route, true);
    }

    fn open_panel(self: &Arc<Self>, route: &str, focus: bool) {
        let route = route.to_owned();
        self.agent.query();
        self.open_window(move |app| {
            if let Some(panel) = app.handle.get_webview_window(PANEL) {
                // Recién creada todavía no escucha, y aparecerá sola en cuanto esté dibujada.
                let is_new = app.windows.waiting.lock().iter().any(|(label, _)| label == PANEL);
                if !route.is_empty() {
                    let _ = if is_new { panel.navigate(url("panel", &route)) } else { panel.emit_to(PANEL, "go", &route) };
                }
                if !is_new {
                    app.present(&panel, focus);
                }
                return;
            }
            let settings = app.settings();
            let (width, height) = settings.panel_width.zip(settings.panel_height).unwrap_or(PANEL_SIZE);
            let left = app.windows.left.lock().clone();
            let route = if route.is_empty() { left.route } else { route };
            let panel = app.build(PANEL, "panel", &route, |b| {
                let b = b.min_inner_size(340.0, 460.0).inner_size(width, height).always_on_top(settings.keep_on_top);
                #[cfg(target_os = "macos")]
                let b = b.decorations(true).title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
                b
            });
            let Some(panel) = panel else { return };
            app.windows.left.lock().route.clear();
            app.place(&panel, width, height, left.at);
            app.show_when_ready(PANEL, focus);
        });
    }

    /// Un toque en el ícono de la bandeja: lo esconde si se estaba usando, y si no lo trae al frente.
    pub fn toggle_panel(self: &Arc<Self>) {
        let was_used = self.windows.left.lock().since.is_some_and(|since| since.elapsed() < JUST_NOW) || self.is_panel_focused();
        match self.handle.get_webview_window(PANEL).filter(|_| self.is_panel_open() && was_used) {
            Some(_) => self.hide_panel(),
            None => self.show_panel(""),
        }
    }

    /// Ajusta el tamaño a la pantalla y la pone en su lugar, o en la esquina si no tiene uno.
    fn place(&self, window: &WebviewWindow, width: f64, height: f64, at: Option<PhysicalPosition<i32>>) {
        let saved = at.and_then(|p| {
            let monitors = self.handle.available_monitors().ok()?;
            let inside = |m: &Monitor| {
                let (corner, size) = (m.position(), m.size());
                let within = |value: i32, start: i32, length: u32| value >= start && value < start + length as i32;
                within(p.x + 40, corner.x, size.width) && within(p.y + 20, corner.y, size.height)
            };
            // Si la pantalla donde estaba ya no está conectada, la ventana quedaría perdida.
            monitors.into_iter().find(inside).map(|m| (m, p))
        });
        let (monitor, at) = match saved {
            Some((monitor, at)) => (Some(monitor), Some(at)),
            None => (main_monitor(&self.handle), None),
        };
        let Some(monitor) = monitor else { return };
        let (scale, area) = (monitor.scale_factor(), monitor.work_area());
        let most = |wanted: f64, there: u32| wanted.min(f64::from(there) / scale - 2.0 * MARGIN);
        let size = LogicalSize::new(most(width, area.size.width), most(height, area.size.height)).to_physical::<u32>(scale);
        let _ = window.set_position(away(at.unwrap_or_else(|| corner_of(&monitor, size))));
        let _ = window.set_size(size);
    }

    /// Doble clic en la cabecera: vuelve al tamaño y al lugar de siempre.
    pub fn reset_panel(&self) {
        let Some(panel) = self.handle.get_webview_window(PANEL) else { return };
        self.place(&panel, PANEL_SIZE.0, PANEL_SIZE.1, None);
        self.agent.shared.update_settings(|s| (s.panel_width, s.panel_height) = (None, None));
    }

    /// El avance de todo lo que está en marcha, en el botón de la barra de tareas.
    pub fn show_taskbar_progress(&self, percent: Option<u8>) {
        let Some(panel) = self.handle.get_webview_window(PANEL) else { return };
        let status = if percent.is_none() { ProgressBarStatus::None } else { ProgressBarStatus::Normal };
        let _ = panel.set_progress_bar(ProgressBarState { status: Some(status), progress: percent.map(|p| p.max(1).into()) });
    }

    // ── La esquina ──────────────────────────────────────────────────────────────

    /// Crea la ventana si hay tarjetas, o la esconde si ya no quedan.
    pub fn refresh_corner(self: &Arc<Self>) {
        let turn = self.windows.corner_turn.fetch_add(1, Ordering::Relaxed) + 1;
        if !self.corner.is_empty() {
            if self.handle.get_webview_window(CORNER).is_none() {
                self.open_window(|app| {
                    if app.handle.get_webview_window(CORNER).is_none() {
                        app.build(CORNER, "corner", "", |b| {
                            b.inner_size(CORNER_WIDTH, 120.0)
                                // GTK no deja achicar una ventana que la persona no puede cambiar de tamaño.
                                .resizable(cfg!(target_os = "linux"))
                                .always_on_top(true)
                                .skip_taskbar(true)
                                .focused(false)
                        });
                    }
                });
            }
            return;
        }
        let Some(corner) = self.handle.get_webview_window(CORNER) else { return };
        system::hide_quietly(&corner);
        self.seen(CORNER, false);
        let app = self.clone();
        self.spawn(async move {
            tokio::time::sleep(rehearsal::keep().unwrap_or(KEEP)).await;
            if app.windows.corner_turn.load(Ordering::Relaxed) == turn {
                app.windows.corner_height.lock().take();
                let _ = corner.destroy();
                app.trim_later();
            }
        });
    }

    /// Las tarjetas ocupan esta altura: la ventana se ajusta y aparece sin quitarle el foco a nadie.
    pub fn fit_corner(self: &Arc<Self>, height: f64) {
        *self.windows.corner_height.lock() = Some(height);
        self.place_corner();
    }

    fn place_corner(self: &Arc<Self>) {
        let Some(height) = *self.windows.corner_height.lock() else { return };
        let (Some(corner), Some(monitor)) = (self.handle.get_webview_window(CORNER), main_monitor(&self.handle)) else { return };
        if height < 1.0 || self.corner.is_empty() {
            system::hide_quietly(&corner);
            return self.seen(CORNER, false);
        }
        self.seen(CORNER, true);
        let (scale, area) = (monitor.scale_factor(), monitor.work_area());
        let most = f64::from(area.size.height) / scale - 2.0 * MARGIN;
        let size = LogicalSize::new(CORNER_WIDTH, height.min(most).ceil()).to_physical::<u32>(scale);
        let mut at = away(corner_of(&monitor, size));
        // El panel suele estar en ese mismo rincón: las tarjetas van a su lado, no encima.
        if let Some((panel, taken)) = self.panel_place()
            && overlap((at, size), (panel, taken))
        {
            let beside = panel.x - size.width as i32 - (MARGIN * scale) as i32;
            if beside >= away(area.position).x {
                at.x = beside;
            }
        }
        system::show_quietly(&corner, at, size);
    }

    /// Dónde está el panel, si se ve.
    fn panel_place(&self) -> Option<Place> {
        let panel = self.handle.get_webview_window(PANEL).filter(|_| self.is_panel_open())?;
        Some((panel.outer_position().ok()?, panel.outer_size().ok()?))
    }

    // ── Chats fijados ───────────────────────────────────────────────────────────

    pub fn is_pinned(&self, peer: &str) -> bool {
        self.agent.shared.settings.read(|s| s.pinned_chats.iter().flatten().any(|p| p.peer_id == peer))
    }

    /// Falso si ya hay demasiados.
    pub fn pin(self: &Arc<Self>, peer: &str) -> bool {
        if !self.is_pinned(peer) {
            if self.agent.shared.settings.read(|s| s.pinned_chats.iter().flatten().count()) >= MAX_PINNED {
                return false;
            }
            let fresh = PinnedChat { peer_id: peer.to_owned(), x: None, y: None, width: None, height: None, minimized: false };
            self.agent.shared.update_settings(|s| s.pinned_chats.get_or_insert_default().push(fresh));
            self.touch(Topic::Me);
        }
        self.open_chat_window(peer);
        true
    }

    pub fn unpin(self: &Arc<Self>, peer: &str) {
        if self.is_pinned(peer) {
            self.agent.shared.update_settings(|s| s.pinned_chats.get_or_insert_default().retain(|p| p.peer_id != peer));
            self.touch(Topic::Me);
        }
        if let Some(window) = self.handle.get_webview_window(&chat_label(peer)) {
            let _ = window.destroy();
        }
    }

    pub fn open_chat_window(self: &Arc<Self>, peer: &str) {
        let peer = peer.to_owned();
        self.open_window(move |app| {
            let label = chat_label(&peer);
            if let Some(window) = app.handle.get_webview_window(&label) {
                app.present(&window, true);
                return;
            }
            if !app.agent.shared.trust.contains(&peer) {
                return;
            }
            let pinned = app.settings().pinned_chats.unwrap_or_default().into_iter().find(|p| p.peer_id == peer);
            let Some(pinned) = pinned else { return };
            let (width, height) = pinned.width.zip(pinned.height).unwrap_or(CHAT_SIZE);
            let window = app.build(&label, "chat", &format!("/{peer}"), |b| {
                b.inner_size(width, height).min_inner_size(280.0, COLLAPSED).always_on_top(true).skip_taskbar(true)
            });
            let Some(window) = window else { return };
            let at = pinned.x.zip(pinned.y).map(|(x, y)| PhysicalPosition::new(x, y));
            app.place(&window, width, if pinned.minimized { COLLAPSED } else { height }, at);
            if pinned.minimized {
                app.windows.collapsed.lock().insert(peer);
            }
            app.show_when_ready(&label, false);
        });
    }

    /// Encoge un chat fijado a su cabecera, o lo vuelve a abrir.
    pub fn collapse_chat(&self, peer: &str, on: bool) {
        let Some(window) = self.handle.get_webview_window(&chat_label(peer)) else { return };
        let saved = self.settings().pinned_chats.unwrap_or_default().into_iter().find(|p| p.peer_id == peer);
        let height = saved.and_then(|p| p.height).unwrap_or(CHAT_SIZE.1);
        let (Ok(size), Ok(scale)) = (window.inner_size(), window.scale_factor()) else { return };
        if on {
            self.windows.collapsed.lock().insert(peer.to_owned());
        } else {
            self.windows.collapsed.lock().remove(peer);
        }
        let _ = window.set_size(LogicalSize::new(f64::from(size.width) / scale, if on { COLLAPSED } else { height }));
        self.agent.shared.update_settings(|s| {
            for chat in s.pinned_chats.iter_mut().flatten().filter(|p| p.peer_id == peer) {
                chat.minimized = on;
            }
        });
    }

    // ── El visor ────────────────────────────────────────────────────────────────

    pub fn open_viewer(self: &Arc<Self>, route: &str) {
        let route = route.to_owned();
        self.open_window(move |app| {
            if let Some(old) = app.handle.get_webview_window(VIEWER) {
                let _ = old.emit_to(VIEWER, "go", &route);
                app.present(&old, true);
                return;
            }
            if app.build(VIEWER, "viewer", &route, |b| b.fullscreen(!rehearsal::is_on()).skip_taskbar(true)).is_some() {
                app.show_when_ready(VIEWER, true);
            }
        });
    }

    // ── Sucesos ─────────────────────────────────────────────────────────────────

    pub fn on_window_event(self: &Arc<Self>, window: &Window, event: &WindowEvent) {
        let label = window.label();
        let peer = label.strip_prefix(CHAT);
        match event {
            WindowEvent::CloseRequested { api, .. } if label == PANEL => {
                // Cerrar no apaga nada: se sigue recibiendo.
                api.prevent_close();
                self.clear_pending();
                self.hide_panel();
            }
            WindowEvent::CloseRequested { .. } => {
                if let Some(peer) = peer {
                    self.unpin(peer);
                }
            }
            WindowEvent::Destroyed => {
                self.watch(label, None);
                self.windows.care.lock().remove(label);
                if label == PANEL {
                    self.windows.panel_open.store(false, Ordering::Relaxed);
                }
            }
            WindowEvent::Moved(_) | WindowEvent::Resized(_) | WindowEvent::Focused(_) => {
                if label == PANEL && matches!(event, WindowEvent::Focused(false)) {
                    self.windows.left.lock().since = Some(Instant::now());
                }
                // Minimizarla desde la barra de tareas o con el teclado es lo mismo que esconderla. En macOS va al Dock, que es
                // donde se la busca.
                let shrunk = label == PANEL && window.is_visible().unwrap_or(false) && window.is_minimized().unwrap_or(false);
                if shrunk && !cfg!(target_os = "macos") && self.tray.is_there() {
                    return self.hide_panel();
                }
                if label != CORNER {
                    self.seen(label, is_open(window));
                }
                if label == PANEL {
                    self.panel_changed(window);
                    if is_open(window) {
                        self.note_place(window);
                    }
                }
                if (label == PANEL || peer.is_some()) && !matches!(event, WindowEvent::Focused(_)) {
                    self.remember(window);
                }
            }
            _ => {}
        }
    }

    fn panel_changed(self: &Arc<Self>, panel: &Window) {
        let open = is_open(panel);
        let turned = self.windows.panel_open.swap(open, Ordering::Relaxed) != open;
        self.session.panel_changed(turned, open, panel.is_focused().unwrap_or(false));
        self.place_corner();
    }

    fn note_place(&self, panel: &Window) {
        let mut left = self.windows.left.lock();
        left.maximized = panel.is_maximized().unwrap_or(false);
        if !left.maximized
            && let Ok(at) = panel.outer_position()
        {
            left.at = Some(at);
        }
    }

    /// Guarda el tamaño (y el lugar, en los chats) cuando la ventana se queda quieta.
    fn remember(self: &Arc<Self>, window: &Window) {
        let turn = self.windows.moved.fetch_add(1, Ordering::Relaxed) + 1;
        let (app, window) = (self.clone(), window.clone());
        self.spawn(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if app.windows.moved.load(Ordering::Relaxed) != turn || window.is_minimized().unwrap_or(true) {
                return;
            }
            let (Ok(size), Ok(at), Ok(scale)) = (window.inner_size(), window.outer_position(), window.scale_factor()) else {
                return;
            };
            let size = size.to_logical::<f64>(scale);
            let label = window.label();
            if label == PANEL {
                if window.is_maximized().unwrap_or(false) || size.width < 1.0 {
                    return;
                }
                app.agent.shared.update_settings(|s| (s.panel_width, s.panel_height) = (Some(size.width), Some(size.height)));
            } else if let Some(peer) = label.strip_prefix(CHAT) {
                let collapsed = app.windows.collapsed.lock().contains(peer);
                app.agent.shared.update_settings(|s| {
                    for chat in s.pinned_chats.iter_mut().flatten().filter(|p| p.peer_id == peer) {
                        (chat.x, chat.y) = (Some(at.x), Some(at.y));
                        if !collapsed {
                            (chat.width, chat.height) = (Some(size.width), Some(size.height));
                        }
                    }
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_se_navega_a_las_paginas_de_la_app() {
        let ours = |text: &str| is_ours(&Url::parse(text).unwrap());
        assert!(ours("http://altoque.localhost/app/panel.html#/chat/x") && ours("altoque://localhost/app/panel.html"));
        assert!(!ours("https://example.com/app/panel.html") && !ours("http://altoque.localhost/photo/a/b/0"));
        assert!(!ours("http://altoque.localhost.evil.com/app/x.html") && !ours("file:///C:/app/x.html"));
    }
}
