//! Linux.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use altoque_core::log;
use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};

use super::{Care, Fallen, MenuPeer, Sound};

#[path = "unix.rs"]
mod unix;
pub use unix::*;

pub fn language() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().filter_map(|name| std::env::var(name).ok()).find(|v| !v.is_empty())
}

/// Cada escritorio tiene su propio menú contextual: en Linux se envía arrastrando o con `AlToque send`.
pub fn integrate(_exe: &Path, _peers: &[MenuPeer], _spanish: bool) {}

pub fn unintegrate() {}

pub fn set_quit_task(_exe: &Path, _title: &str) {}

pub fn set_startup(exe: &Path, on: bool) {
    let config = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    let Some(dir) = config.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config"))) else { return };
    let file = dir.join("autostart/altoque.desktop");
    let result = if on {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Al Toque\nExec=\"{}\" --background\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        std::fs::create_dir_all(dir.join("autostart")).and_then(|()| std::fs::write(&file, text))
    } else if file.exists() {
        std::fs::remove_file(&file)
    } else {
        Ok(())
    };
    if let Err(error) = result {
        log::write(format!("No se pudo configurar el inicio automático: {error}"));
    }
}

pub fn open(target: &OsStr) -> io::Result<()> {
    launch("xdg-open", &[target])
}

pub fn reveal(path: &Path) -> io::Result<()> {
    let folder = if path.is_dir() { Some(path) } else { path.parent() };
    open(folder.ok_or(io::ErrorKind::NotFound)?.as_os_str())
}

pub fn play(_sound: Sound) {}

/// No hay un contador: quien vigila compara el contenido.
pub fn clipboard_count() -> Option<u64> {
    None
}

pub fn clipboard_is_private() -> bool {
    false
}

pub fn show_quietly(window: &WebviewWindow, position: PhysicalPosition<i32>, size: PhysicalSize<u32>) {
    let _ = window.set_size(size);
    let _ = window.set_position(position);
    let _ = window.show();
}

pub fn hide_quietly(window: &WebviewWindow) {
    let _ = window.hide();
}

/// WebKitGTK se entera solo de que su ventana no se ve, y deja de dibujar.
pub fn rest(_window: &WebviewWindow, _care: impl Fn() -> Care + Send + 'static) {}

pub fn round_corners(_window: &WebviewWindow) {}

/// Avisa si se cae el visor web de esa ventana.
pub fn watch_webview(window: &WebviewWindow, fallen: impl Fn(Fallen) + Send + 'static) {
    use webkit2gtk::WebViewExt;
    let _ = window.with_webview(move |webview| {
        webview.inner().connect_web_process_terminated(move |_, _| fallen(Fallen::Page));
    });
}
