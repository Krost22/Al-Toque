//! Ubicación de los datos locales.

use std::io;
use std::path::{Path, PathBuf};

use crate::{info, secure_file};

pub const PORTABLE_FLAG: &str = "portable.flag";
pub const HOME_VARIABLE: &str = "ALTOQUE_HOME";

/// En modo portable (existe `portable.flag` junto al ejecutable) todo se guarda en una subcarpeta del ejecutable.
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub is_portable: bool,
}

impl AppPaths {
    pub fn settings_file(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }
    pub fn trust_file(&self) -> PathBuf {
        self.config_dir.join("trust.json")
    }
    pub fn identity_file(&self) -> PathBuf {
        self.config_dir.join("identity.bin")
    }
    pub fn seal_key_file(&self) -> PathBuf {
        self.config_dir.join("seal.key")
    }
    pub fn history_file(&self) -> PathBuf {
        self.config_dir.join("history.jsonl")
    }
    pub fn peer_cache_file(&self) -> PathBuf {
        self.config_dir.join("peers-cache.json")
    }
    pub fn log_dir(&self) -> PathBuf {
        self.config_dir.join("logs")
    }
    pub fn chat_dir(&self) -> PathBuf {
        self.config_dir.join("chats")
    }
    pub fn chat_key_file(&self) -> PathBuf {
        self.config_dir.join("chat.key")
    }

    /// Imágenes pegadas en un chat: se guardan aquí para enviarlas y verlas después.
    pub fn pasted_dir(&self) -> PathBuf {
        self.config_dir.join("pasted")
    }

    /// Fotos de perfil: la propia y las de los compañeros.
    pub fn portrait_dir(&self) -> PathBuf {
        self.config_dir.join("portraits")
    }

    /// Servidor al que está unido este equipo.
    pub fn hub_file(&self) -> PathBuf {
        self.config_dir.join("hub.json")
    }

    /// Los datos con los que se empieza aparte cuando los de siempre no se dejan abrir (ver `profile.rs`).
    pub fn apart(&self, number: usize) -> Self {
        Self { config_dir: self.config_dir.join(format!("profile-{number}")), is_portable: self.is_portable }
    }

    pub fn create(dir: impl AsRef<Path>, is_portable: bool) -> io::Result<Self> {
        let config_dir = std::path::absolute(dir.as_ref())?;
        secure_file::ensure_private_dir(&config_dir)?;
        Ok(Self { config_dir, is_portable })
    }

    pub fn resolve() -> io::Result<Self> {
        if let Some(dir) = home_override() {
            return Self::create(dir, false);
        }
        if let Some(dir) = exe_dir()
            && dir.join(PORTABLE_FLAG).is_file()
        {
            return Self::create(dir.join(format!("{}.data", info::ID)), true);
        }
        let base = dirs::config_dir().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "sin carpeta de configuración"))?;
        // En Linux la carpeta va en minúsculas, como es costumbre en ~/.config.
        Self::create(base.join(if cfg!(target_os = "linux") { "altoque" } else { info::ID }), false)
    }
}

/// Carpeta de datos pedida a mano (desarrollo y pruebas): permite varios agentes en el mismo equipo.
pub fn home_override() -> Option<PathBuf> {
    std::env::var_os(HOME_VARIABLE).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Un programa de Windows por su ruta completa. Por el nombre a secas se buscaría primero junto a quien lo llama, y en
/// «Descargas» cualquiera pudo dejar otro que se llame igual.
#[cfg(windows)]
pub fn windows_program(name: &str) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buffer = [0; 260];
    // SAFETY: el búfer va con su tamaño, y el sistema dice cuánto escribió en él.
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    let dir = buffer.get(..length).filter(|dir| !dir.is_empty()).map(std::ffi::OsString::from_wide);
    PathBuf::from(dir.unwrap_or_else(|| r"C:\Windows\System32".into())).join(name)
}

pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}
