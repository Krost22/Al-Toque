//! Anuncio UDP. Es solo una pista de quién está en la red: nunca marca a un equipo como verificado.

use serde::{Deserialize, Serialize};

use crate::security::keys::is_valid_device_id;
use crate::text;

const APP: &str = "altoque";
pub const MAX_BYTES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PacketType {
    Announce,
    Query,
    Reply,
    Bye,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Packet {
    app: String,
    pub v: i32,
    pub t: PacketType,
    pub id: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub port: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caps: Option<Vec<String>>,
    /// Valor al azar, para descartar duplicados.
    pub n: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    /// Avatar elegido; viaja solo junto con el alias.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub av: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub busy: bool,
    /// La ventana de emparejamiento está abierta.
    #[serde(default, skip_serializing_if = "is_default")]
    pub pairing: bool,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl Packet {
    pub fn new(t: PacketType, id: &str) -> Self {
        Self {
            app: APP.into(),
            v: crate::info::PROTOCOL_VERSION,
            t,
            id: id.into(),
            port: 0,
            caps: None,
            n: crate::security::base32::encode(&crate::security::random_bytes::<8>()),
            alias: None,
            os: None,
            av: None,
            busy: false,
            pairing: false,
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("anuncio serializable")
    }

    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() > MAX_BYTES {
            return None;
        }
        let p: Self = serde_json::from_slice(data).ok()?;
        let listens = matches!(p.t, PacketType::Announce | PacketType::Reply);
        let caps = p.caps.as_deref().unwrap_or_default();
        (p.app == APP
            && p.v >= 1
            && is_valid_device_id(&p.id)
            && p.n.len() <= 32
            && (!listens || (1..=65535).contains(&p.port))
            && caps.len() <= 16
            && caps.iter().all(|c| c.len() <= 32)
            && p.os.as_deref().is_none_or(|os| os.len() <= 16)
            && p.alias.as_deref().is_none_or(|a| text::clean_alias(a).as_deref() == Some(a))
            && p.av.as_deref().is_none_or(|a| text::clean_avatar(a).is_some()))
        .then_some(p)
    }
}
