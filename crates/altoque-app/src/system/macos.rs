//! macOS.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use altoque_core::log;
use objc2_app_kit::{NSPasteboard, NSWindow};
use objc2_foundation::{NSLocale, NSString};
use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};

use super::{Care, Fallen, MenuPeer, Sound};

#[path = "unix.rs"]
mod unix;
pub use unix::*;

/// El idioma que la persona eligió en Ajustes del Sistema: a una app abierta desde el Dock no le llega por el entorno.
pub fn language() -> Option<String> {
    NSLocale::preferredLanguages().firstObject().map(|language| language.to_string())
}

pub fn integrate(_exe: &Path, _peers: &[MenuPeer], _spanish: bool) {}

pub fn unintegrate() {}

pub fn set_quit_task(_exe: &Path, _title: &str) {}

pub fn set_startup(exe: &Path, on: bool) {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return };
    let dir = home.join("Library/LaunchAgents");
    let file = dir.join("com.krostgames.altoque.plist");
    let result = if on {
        let path = exe.to_string_lossy().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let text = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.krostgames.altoque</string>
  <key>ProgramArguments</key><array><string>{path}</string><string>--background</string></array>
  <key>RunAtLoad</key><true/>
</dict>
</plist>
"#
        );
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, text))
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
    launch("open", &[target])
}

pub fn reveal(path: &Path) -> io::Result<()> {
    if path.is_dir() { open(path.as_os_str()) } else { launch("open", &[OsStr::new("-R"), path.as_os_str()]) }
}

pub fn play(sound: Sound) {
    let name = match sound {
        Sound::Incoming => "Glass",
        Sound::Success => "Pop",
        Sound::Error => "Basso",
    };
    let _ = launch("afplay", &[OsStr::new(&format!("/System/Library/Sounds/{name}.aiff"))]);
}

/// Cambia cada vez que alguien copia algo.
pub fn clipboard_count() -> Option<u64> {
    u64::try_from(NSPasteboard::generalPasteboard().changeCount()).ok()
}

/// ¿Quien lo copió pidió que no se guarde? Lo hacen los gestores de contraseñas.
pub fn clipboard_is_private() -> bool {
    let Some(types) = NSPasteboard::generalPasteboard().types() else { return false };
    ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType"]
        .into_iter()
        .any(|private| types.containsObject(&NSString::from_str(private)))
}

/// Muestra la ventana sin activar la app: quien está escribiendo en otro programa sigue escribiendo ahí.
pub fn show_quietly(window: &WebviewWindow, position: PhysicalPosition<i32>, size: PhysicalSize<u32>) {
    let _ = window.set_size(size);
    let _ = window.set_position(position);
    let window = window.clone();
    let _ = window.clone().run_on_main_thread(move || {
        if let Ok(pointer) = window.ns_window() {
            // SAFETY: es la ventana de esta app, viva mientras exista `window`, y estamos en el hilo principal.
            unsafe { &*pointer.cast::<NSWindow>() }.orderFrontRegardless();
        }
    });
}

pub fn hide_quietly(window: &WebviewWindow) {
    let _ = window.hide();
}

/// WKWebView se entera solo de que su ventana no se ve, y deja de dibujar.
pub fn rest(_window: &WebviewWindow, _care: impl Fn() -> Care + Send + 'static) {}

pub fn round_corners(_window: &WebviewWindow) {}

/// En macOS avisa la aplicación entera, no cada ventana (ver `lib.rs`).
pub fn watch_webview(_window: &WebviewWindow, _fallen: impl Fn(Fallen) + Send + 'static) {}
