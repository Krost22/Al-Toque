//! Sella archivos de configuración con HMAC-SHA256 para detectar cambios hechos por fuera de la app.

use base64::prelude::{BASE64_STANDARD, Engine as _};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use super::SecretProtector;
use crate::{paths::AppPaths, secure_file};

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
    pub fn load_or_create(paths: &AppPaths, protector: &dyn SecretProtector) -> std::io::Result<Self> {
        Ok(Self { key: load_or_create_key(&paths.seal_key_file(), protector)?.0 })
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

/// Una llave de 32 bytes protegida por el sistema. Dice también si hubo que crearla porque la anterior no se pudo leer.
pub(crate) fn load_or_create_key(path: &std::path::Path, protector: &dyn SecretProtector) -> std::io::Result<([u8; 32], bool)> {
    let stored = secure_file::read(path);
    if let Some(key) = stored.as_deref().and_then(|s| protector.unprotect(s)).and_then(|k| k.try_into().ok()) {
        return Ok((key, false));
    }
    let fresh = super::random_bytes::<32>();
    secure_file::write(path, &protector.protect(&fresh)?)?;
    Ok((fresh, stored.is_some()))
}
