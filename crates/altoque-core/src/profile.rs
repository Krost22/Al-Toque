//! Los secretos con que este equipo se identifica y guarda sus datos, y la carpeta donde se dejan abrir.
//!
//! Windows solo los abre en la cuenta que los guardó: ni en otra computadora (una carpeta portable en una memoria USB) ni después
//! de que un administrador restablezca la contraseña. Entonces se empieza en una carpeta aparte. La de siempre no se toca, y
//! vuelve a usarse sola en cuanto se deja abrir.

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use crate::log;
use crate::paths::AppPaths;
use crate::secure_file::ensure_private_dir;
use crate::security::{DeviceIdentity, Sealer, SecretProtector, sealer};

/// Recién iniciada la sesión, Windows puede tardar un momento en abrir los secretos: cuánto se espera entre intento e intento.
const WAITS: [u64; 4] = [0, 300, 900, 1800];

pub struct Profile {
    pub paths: AppPaths,
    pub identity: DeviceIdentity,
    /// La identidad se creó ahora.
    pub is_new: bool,
    pub sealer: Sealer,
    pub chat_key: [u8; 32],
    /// Se empezó aparte ahora.
    pub is_apart: bool,
}

impl Profile {
    /// El que se deje abrir aquí: el de siempre o, si no, uno de los que se empezaron aparte. Si no hay ninguno, empieza otro.
    pub fn open(paths: AppPaths, protector: &dyn SecretProtector) -> io::Result<Self> {
        for wait in WAITS {
            std::thread::sleep(Duration::from_millis(wait));
            if let Some(usual) = Self::open_in(paths.clone(), protector)? {
                return Ok(usual);
            }
            for apart in (2..).map(|n| paths.apart(n)).take_while(|apart| apart.config_dir.is_dir()) {
                if apart.identity_file().is_file()
                    && let Ok(Some(apart)) = Self::open_in(apart, protector)
                {
                    // Pudo ser que Windows empezara a abrirlos justo ahora.
                    return Ok(Self::open_in(paths, protector)?.unwrap_or(apart));
                }
            }
        }
        let is_free = |apart: &AppPaths| !apart.identity_file().exists();
        let apart = (2..).map(|n| paths.apart(n)).find(is_free).expect("siempre hay otro número");
        log::write(format!(
            "Los datos de siempre no se pudieron abrir. Siguen ahí; se empieza en {}.",
            apart.config_dir.display()
        ));
        ensure_private_dir(&apart.config_dir)?;
        let opened = Self::open_in(apart, protector)?.ok_or_else(|| io::Error::other("el sistema no deja guardar secretos"))?;
        Ok(Self { is_apart: true, ..opened })
    }

    /// `None` si ahí hay algo que no se deja abrir. Lo que falte se crea.
    fn open_in(paths: AppPaths, protector: &dyn SecretProtector) -> io::Result<Option<Self>> {
        let identity = DeviceIdentity::load(&paths, protector)?;
        let seal_key = sealer::load_key(&paths.seal_key_file(), protector)?;
        let chat_key = sealer::load_key(&paths.chat_key_file(), protector)?;
        // Se crean solo si no falla ninguno: si no, quedarían mezclados los de dos sitios.
        let (Ok(identity), Ok(seal_key), Ok(chat_key)) = (identity.or_missing(), seal_key.or_missing(), chat_key.or_missing())
        else {
            return Ok(None);
        };
        let is_new = identity.is_none();
        let identity = match identity {
            Some(identity) => identity,
            None => {
                let fresh = DeviceIdentity::generate();
                fresh.save(&paths, protector)?;
                fresh
            }
        };
        let key = |stored: Option<_>, path: PathBuf| stored.map_or_else(|| sealer::new_key(&path, protector), Ok);
        let sealer = Sealer::from_key(key(seal_key, paths.seal_key_file())?);
        let chat_key = key(chat_key, paths.chat_key_file())?;
        Ok(Some(Self { paths, identity, is_new, sealer, chat_key, is_apart: false }))
    }
}
