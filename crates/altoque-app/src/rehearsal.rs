//! Ensayos con la app de verdad, solo en compilaciones de desarrollo. Con `ALTOQUE_ENSAYO=<puerto>` las ventanas existen pero
//! fuera de la pantalla, nada suena, no se toca el portapapeles y lo que se abriría queda anotado en el registro. Lo que una
//! persona elegiría o copiaría se lee de `elegir.txt` y `copiado.txt`, en la carpeta de datos.

use std::io;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use altoque_core::{log, paths};

const VARIABLE: &str = "ALTOQUE_ENSAYO";
const CHOSEN: &str = "elegir.txt";
const COPIED: &str = "copiado.txt";

pub fn is_on() -> bool {
    cfg!(debug_assertions) && std::env::var_os(VARIABLE).is_some()
}

/// Las copias de un ensayo se encuentran entre ellas, y no con las de otro que corra a la vez.
pub fn port() -> Option<u16> {
    std::env::var(VARIABLE).ok().filter(|_| is_on())?.parse().ok()
}

/// Cuánto se conserva una ventana que ya no se ve: en un ensayo, los milisegundos de `ALTOQUE_SUELTA`.
pub fn keep() -> Option<Duration> {
    std::env::var("ALTOQUE_SUELTA").ok().filter(|_| is_on())?.parse().ok().map(Duration::from_millis)
}

/// Deja anotado lo que se habría abierto.
pub fn note(target: impl AsRef<std::ffi::OsStr>) -> io::Result<()> {
    log::write(format!("Ensayo: se abriría {}", target.as_ref().to_string_lossy()));
    Ok(())
}

fn file(name: &str) -> PathBuf {
    paths::home_override().unwrap_or_default().join(name)
}

fn listed(name: &str) -> Vec<PathBuf> {
    let text = std::fs::read_to_string(file(name)).unwrap_or_default();
    text.lines().map(PathBuf::from).filter(|p| p.is_absolute() && p.exists()).collect()
}

/// Lo que se elige en los diálogos del sistema.
pub fn chosen() -> Vec<PathBuf> {
    listed(CHOSEN)
}

/// Lo copiado: archivos, si cada línea es la ruta de uno; si no, texto.
pub fn copied() -> (Vec<PathBuf>, String) {
    (listed(COPIED), std::fs::read_to_string(file(COPIED)).unwrap_or_default())
}

/// Cambia cada vez que se copia algo.
pub fn copied_mark() -> Option<u64> {
    let modified = file(COPIED).metadata().ok()?.modified().ok()?;
    modified.duration_since(UNIX_EPOCH).ok().map(|d| d.as_micros() as u64)
}
