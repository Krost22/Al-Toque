//! Compañeros de confianza con sus claves fijadas, en un archivo sellado con HMAC.

use std::io;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::security::{Sealer, keys, same_bytes};
use crate::{paths::AppPaths, portraits, secure_file, text};

pub const MAX_PEERS: usize = 512;

/// Compañero emparejado. La identidad es la clave pública, nunca la IP ni el nombre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustedPeer {
    pub device_id: String,
    /// SubjectPublicKeyInfo, fijada durante el emparejamiento.
    #[serde(with = "base64_bytes")]
    pub public_key: Vec<u8>,
    /// Alias que anunciaba el compañero al emparejar.
    #[serde(default)]
    pub alias: String,
    /// Nombre local opcional que le pone el usuario.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    /// Último avatar que mostró el compañero (solo decorativo).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    /// La huella de su foto de perfil, si puso una.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portrait: Option<String>,
    #[serde(default)]
    pub paired_at: DateTime<Utc>,
    /// Recibir sus envíos sin preguntar (los programas siempre preguntan).
    #[serde(default = "yes")]
    pub auto_accept: bool,
    #[serde(default)]
    pub favorite: bool,
}

fn yes() -> bool {
    true
}

mod base64_bytes {
    use base64::prelude::{BASE64_STANDARD, Engine as _};
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&BASE64_STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        BASE64_STANDARD.decode(String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

impl TrustedPeer {
    pub fn display_name(&self) -> &str {
        self.local_name.as_deref().filter(|n| !n.trim().is_empty()).unwrap_or(&self.alias)
    }

    fn is_valid(&self) -> bool {
        keys::is_valid_device_id(&self.device_id) && keys::device_id(&self.public_key) == self.device_id
    }
}

pub struct TrustStore {
    path: PathBuf,
    sealer: Sealer,
    peers: RwLock<Vec<TrustedPeer>>,
    /// La lista fue modificada fuera de la app y se descartó por seguridad.
    pub was_tampered: bool,
}

impl TrustStore {
    pub fn load(paths: &AppPaths, sealer: Sealer) -> io::Result<Self> {
        let raw = secure_file::read_text(&paths.trust_file());
        let exists = raw.is_some();
        let loaded = raw.and_then(|r| sealer.unseal(&r)).and_then(|p| serde_json::from_str::<Vec<TrustedPeer>>(&p).ok());
        let was_tampered = exists && loaded.is_none();
        let peers = loaded.unwrap_or_default().into_iter().filter(TrustedPeer::is_valid).take(MAX_PEERS).collect();
        let store = Self { path: paths.trust_file(), sealer, peers: RwLock::new(peers), was_tampered };
        if was_tampered {
            store.save(&store.peers.read())?;
        }
        Ok(store)
    }

    pub fn all(&self) -> Vec<TrustedPeer> {
        self.peers.read().clone()
    }

    pub fn find(&self, device_id: &str) -> Option<TrustedPeer> {
        self.peers.read().iter().find(|p| p.device_id == device_id).cloned()
    }

    pub fn contains(&self, device_id: &str) -> bool {
        self.peers.read().iter().any(|p| p.device_id == device_id)
    }

    /// Comprueba que la clave presentada coincide exactamente con la fijada.
    pub fn is_trusted_key(&self, spki: &[u8]) -> bool {
        let id = keys::device_id(spki);
        self.peers.read().iter().any(|p| p.device_id == id && same_bytes(&p.public_key, spki))
    }

    pub fn add_or_replace(&self, mut peer: TrustedPeer) -> io::Result<()> {
        if !peer.is_valid() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "compañero inválido"));
        }
        let mut peers = self.peers.write();
        let mut next = peers.clone();
        if let Some(old) = next.iter_mut().find(|p| p.device_id == peer.device_id) {
            // Al volver a emparejar se conservan las preferencias locales.
            peer.local_name = peer.local_name.or_else(|| old.local_name.take());
            peer.avatar = peer.avatar.or_else(|| old.avatar.take());
            peer.portrait = peer.portrait.or_else(|| old.portrait.take());
            peer.favorite |= old.favorite;
            peer.auto_accept = old.auto_accept;
            *old = peer;
        } else if next.len() < MAX_PEERS {
            next.push(peer);
        } else {
            return Err(io::Error::other("demasiados compañeros de confianza"));
        }
        self.save(&next)?;
        *peers = next;
        Ok(())
    }

    pub fn update(&self, device_id: &str, change: impl FnOnce(&mut TrustedPeer)) -> io::Result<bool> {
        let mut peers = self.peers.write();
        let mut next = peers.clone();
        let Some(peer) = next.iter_mut().find(|p| p.device_id == device_id) else { return Ok(false) };
        let (id, key) = (peer.device_id.clone(), peer.public_key.clone());
        change(peer);
        peer.device_id = id;
        peer.public_key = key;
        peer.local_name = peer.local_name.as_deref().and_then(text::clean_alias);
        peer.avatar = peer.avatar.as_deref().and_then(text::clean_avatar);
        peer.portrait = peer.portrait.take().filter(|hash| portraits::is_hash(hash));
        self.save(&next)?;
        *peers = next;
        Ok(true)
    }

    pub fn remove(&self, device_id: &str) -> io::Result<bool> {
        let mut peers = self.peers.write();
        let next: Vec<_> = peers.iter().filter(|p| p.device_id != device_id).cloned().collect();
        let removed = next.len() < peers.len();
        if removed {
            self.save(&next)?;
            *peers = next;
        }
        Ok(removed)
    }

    fn save(&self, peers: &[TrustedPeer]) -> io::Result<()> {
        let json = serde_json::to_string(peers).map_err(io::Error::other)?;
        secure_file::write(&self.path, self.sealer.seal(json).as_bytes())
    }
}
