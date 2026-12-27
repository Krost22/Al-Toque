//! Sella archivos de configuración con HMAC-SHA256 para detectar cambios hechos por fuera de la app.

use std::io;
use std::path::Path;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use hmac::{Hmac, KeyInit, Mac};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use super::{SecretProtector, protector, random_bytes};
use crate::secure_file::{self, Stored};

#[derive(Clone)]
pub struct Sealer {
    key: [u8; 32],
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    #[serde(default)]
    v: i32,
    payload: Option<String>,
    mac: Option<String>,
}

impl Sealer {
    /// Un archivo sellado. `Damaged`: ni él ni su copia tienen el sello de este equipo.
    pub fn load<T: DeserializeOwned>(&self, path: &Path) -> io::Result<Stored<T>> {
        secure_file::load(path, |raw| serde_json::from_str(&self.unseal(&String::from_utf8_lossy(raw))?).ok())
    }

    pub fn save(&self, path: &Path, value: &impl Serialize) -> io::Result<()> {
        secure_file::save(path, self.seal(serde_json::to_string(value).map_err(io::Error::other)?).as_bytes())
    }

    pub fn from_key(key: [u8; 32]) -> Self {
        Self { key }
    }

    fn mac(&self, payload: &str) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).expect("HMAC admite cualquier llave");
        mac.update(payload.as_bytes());
        mac
    }

    pub fn seal(&self, payload: String) -> String {
        let mac = BASE64_STANDARD.encode(self.mac(&payload).finalize().into_bytes());
        serde_json::to_string(&Envelope { v: 1, payload: Some(payload), mac: Some(mac) }).expect("texto serializable")
    }

    /// El contenido si el sello es válido; `None` si falta o fue alterado.
    pub fn unseal(&self, envelope: &str) -> Option<String> {
        let envelope: Envelope = serde_json::from_str(envelope).ok()?;
        let payload = envelope.payload?;
        let mac = BASE64_STANDARD.decode(envelope.mac?).ok()?;
        self.mac(&payload).verify_slice(&mac).is_ok().then_some(payload)
    }
}

/// Una llave de 32 bytes protegida por el sistema.
pub(crate) fn load_key(path: &Path, protector: &dyn SecretProtector) -> io::Result<Stored<[u8; 32]>> {
    protector::load(path, protector, |key| key.try_into().ok())
}

pub(crate) fn new_key(path: &Path, protector: &dyn SecretProtector) -> io::Result<[u8; 32]> {
    let key = random_bytes();
    secure_file::save(path, &protector.protect(&key)?)?;
    Ok(key)
}
