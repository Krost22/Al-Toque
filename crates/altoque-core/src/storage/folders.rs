//! Carpetas del usuario.

use std::path::PathBuf;

use parking_lot::Mutex;

use crate::info;

static DOWNLOADS_OVERRIDE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Carpeta de descargas que impone la plataforma (en Android, la pública del teléfono).
pub fn set_downloads(dir: PathBuf) {
    *DOWNLOADS_OVERRIDE.lock() = Some(dir);
}

pub fn downloads() -> PathBuf {
    DOWNLOADS_OVERRIDE
        .lock()
        .clone()
        .or_else(dirs::download_dir)
        .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
        .unwrap_or_else(std::env::temp_dir)
}

pub fn default_receive_folder() -> PathBuf {
    downloads().join(info::NAME)
}
