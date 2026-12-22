//! Lo que Linux y macOS resuelven igual.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use altoque_core::{ipc, paths::AppPaths};

/// Una sola copia por usuario: la que tenga tomado el archivo.
pub struct Instance(#[allow(dead_code)] File);

impl Instance {
    /// `wait`: cuánto esperar a que termine la copia anterior (al reiniciar).
    pub fn acquire(wait: Duration) -> Option<Self> {
        let dir = AppPaths::resolve().ok()?.config_dir;
        let file = File::create(dir.join(format!("agente-{}.lock", ipc::instance_key()))).ok()?;
        let deadline = Instant::now() + wait;
        while file.try_lock().is_err() {
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Some(Self(file))
    }
}

pub fn attach_console() {}

/// El componente que dibuja las ventanas viene con el sistema.
pub fn ensure_webview() -> bool {
    true
}

/// Estos sistemas no marcan las redes como públicas o privadas.
pub fn is_public_network() -> bool {
    false
}

pub fn request_firewall(_port: u16, _public: bool) -> bool {
    false
}

pub fn firewall_setup(_port: u16, _public: bool) -> bool {
    false
}

/// Lanza un programa y no lo espera.
pub fn launch(program: &str, arguments: &[&OsStr]) -> io::Result<()> {
    let mut child =
        Command::new(program).args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub fn language() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().filter_map(|name| std::env::var(name).ok()).find(|v| !v.is_empty())
}
