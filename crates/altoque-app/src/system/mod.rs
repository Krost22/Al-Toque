//! Lo que depende del sistema operativo: menú del clic derecho, inicio con la sesión, firewall, sonidos y ventanas que
//! aparecen sin quitarle el foco a nadie.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use altoque_core::paths;
pub use altoque_session::Sound;

use crate::rehearsal;

#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;

pub use platform::*;

/// Qué se cayó del visor web que dibuja una ventana. Lo tumban la falta de memoria o los programas que dibujan encima de otros.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fallen {
    /// Solo la página: basta con volver a cargarla.
    Page,
    /// Todo: hay que hacer la ventana de nuevo. En Linux y macOS nunca cae más que la página.
    #[cfg_attr(not(windows), allow(dead_code))]
    Whole,
}

/// Cuánta atención recibe una ventana: de eso depende cuánta memoria se le deja a su página.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Care {
    Used,
    /// Se ve, pero hace rato que nadie la usa.
    Idle,
    Unseen,
}

/// Compañero que aparece en el menú del clic derecho.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuPeer {
    pub id: String,
    pub name: String,
}

/// Con una carpeta de datos pedida a mano (desarrollo y pruebas) no se toca nada del sistema del usuario.
pub fn is_isolated() -> bool {
    paths::home_override().is_some()
}

/// Abre un archivo, una carpeta o una dirección con el programa que le toque.
pub fn open(target: &OsStr) -> io::Result<()> {
    if rehearsal::is_on() { rehearsal::note(target) } else { platform::open(target) }
}

/// Muestra un archivo seleccionado en su carpeta, o abre la carpeta.
pub fn reveal(path: &Path) -> io::Result<()> {
    if rehearsal::is_on() { rehearsal::note(path) } else { platform::reveal(path) }
}

/// Quita lo que Al Toque puso en el sistema: el menú del clic derecho y el inicio con la sesión.
pub fn leave() {
    unintegrate();
    if let Some(exe) = exe() {
        set_startup(&exe, false);
    }
}

/// El programa que hay que volver a llamar. Un AppImage corre desde una carpeta temporal: la ruta buena es la suya.
pub fn exe() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file()).or_else(|| std::env::current_exe().ok())
}
