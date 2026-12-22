//! Registro local y rotativo. Nunca contiene contenido de archivos ni claves.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;

const MAX_BYTES: u64 = 1 << 20;

static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Copia de cada línea para el registro del sistema (en Android, logcat).
static ECHO: Mutex<Option<fn(&str)>> = Mutex::new(None);

pub fn initialize(dir: &Path, file_name: &str) {
    *FILE.lock() = crate::secure_file::ensure_private_dir(dir).ok().map(|()| dir.join(file_name));
}

pub fn set_echo(echo: fn(&str)) {
    *ECHO.lock() = Some(echo);
}

pub fn write(message: impl AsRef<str>) {
    let message = message.as_ref();
    if let Some(echo) = *ECHO.lock() {
        echo(message);
    }
    let guard = FILE.lock();
    let Some(path) = guard.as_ref() else { return };
    if fs::metadata(path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = fs::rename(path, path.with_extension("log.1"));
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{} {message}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"));
    }
}
