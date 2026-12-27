//! Mensajes del protocolo. Los campos desconocidos se rechazan: lo nuevo se anuncia antes como capacidad.

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::text;

pub mod purposes {
    pub const TRANSFER: &str = "transfer";
    pub const PAIR: &str = "pair";
    pub const PROBE: &str = "probe";
    /// Enlace permanente entre dos compañeros de confianza: chats y presencia.
    pub const LINK: &str = "link";
    /// Llama porque se lo pidieron: de ahí en adelante manda quien lo pidió, como si hubiera llamado él.
    pub const ANSWER: &str = "answer";
}

pub mod caps {
    use super::{DateTime, Utc, text};

    /// Habla el enlace permanente y sincroniza chats.
    pub const CHAT: &str = "chat";
    /// Acepta solicitudes de conexión sin que su usuario abra «Emparejar» (las ve como un aviso).
    pub const PAIR_REQUEST: &str = "pairreq";
    /// Retoma un envío cortado desde donde quedó cada archivo.
    pub const RESUME: &str = "resume";
    /// Es un servidor de Al Toque: comparte almacenes y administra la red.
    pub const HUB: &str = "hub";
    /// Conoce las reglas de un servidor: entiende E_RULES.
    pub const RULES: &str = "rules";
    /// Si las dos personas piden conectarse a la vez, sabe dejar su intento por el del otro. También entiende por qué no se le
    /// atiende: E_DECLINED y E_BUSY.
    pub const PAIR_YIELDS: &str = "pairyield";

    /// Manda y recibe fotos de perfil por el enlace permanente.
    pub const PORTRAIT: &str = "portrait";
    /// Entiende QUEUED: sabe que su envío está en la fila y espera el tiempo que haga falta.
    pub const QUEUE: &str = "queue";
    /// Admite un envío con todos los archivos que caben en [`MAX_FILES`](crate::transfer::MAX_FILES): los de antes no pasan de
    /// unos quince mil.
    pub const MANY: &str = "many";
    /// Arregla los nombres que su sistema no admite. Los de antes rechazan el envío entero por uno solo.
    pub const NAMES: &str = "names";
    /// Llama cuando se le pide: entiende CALL_ME, y [`CALL_ME`] en lo que le contestan a sus anuncios.
    pub const CALLBACK: &str = "callback";
    /// En la respuesta a lo que un equipo anuncia: «no llego a ti, llámame tú». No es de quien la manda, sino para quien la recibe.
    pub const CALL_ME: &str = "callme";

    pub const LOCAL: [&str; 12] =
        ["burst", "metadata", "message", CHAT, RESUME, RULES, PAIR_YIELDS, PORTRAIT, QUEUE, MANY, NAMES, CALLBACK];

    /// Prefijo con el que el avatar viaja dentro de las capacidades del HELLO.
    const AVATAR_PREFIX: &str = "av:";
    /// Y el puerto en el que escucha quien lo manda. (Las versiones en C# rechazan un HELLO con campos que no conocen).
    const PORT_PREFIX: &str = "port:";
    /// Y qué hora tiene, en milisegundos. Los relojes no van iguales, y sin corregirlos los chats saldrían desordenados.
    const CLOCK_PREFIX: &str = "now:";

    pub fn for_hello(avatar: Option<&str>, port: Option<u16>, now: DateTime<Utc>) -> Vec<String> {
        let avatar = avatar.and_then(text::clean_avatar).map(|a| format!("{AVATAR_PREFIX}{a}"));
        let port = port.map(|p| format!("{PORT_PREFIX}{p}"));
        let clock = format!("{CLOCK_PREFIX}{}", now.timestamp_millis());
        LOCAL.iter().map(ToString::to_string).chain(avatar).chain(port).chain([clock]).collect()
    }

    pub fn clock_of(caps: &[String]) -> Option<DateTime<Utc>> {
        caps.iter().find_map(|c| c.strip_prefix(CLOCK_PREFIX)?.parse().ok()).and_then(DateTime::from_timestamp_millis)
    }

    pub fn port_of(caps: &[String]) -> Option<u16> {
        caps.iter().find_map(|c| c.strip_prefix(PORT_PREFIX)?.parse().ok()).filter(|p| *p > 0)
    }

    pub fn avatar_of(caps: &[String]) -> Option<String> {
        caps.iter().find_map(|c| c.strip_prefix(AVATAR_PREFIX)).and_then(text::clean_avatar)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Hello {
    pub v: i32,
    pub purpose: String,
    pub alias: String,
    pub os: String,
    pub app_version: String,
    pub caps: Vec<String>,
}

impl Hello {
    pub fn has(&self, cap: &str) -> bool {
        self.caps.iter().any(|c| c == cap)
    }

    pub fn avatar(&self) -> Option<String> {
        caps::avatar_of(&self.caps)
    }

    /// Cuánto hay que sumarle a sus horas para tener las de aquí. `now`: cuándo llegó este saludo.
    pub fn clock_gap(&self, now: DateTime<Utc>) -> TimeDelta {
        caps::clock_of(&self.caps).map_or(TimeDelta::zero(), |theirs| now - theirs)
    }

    pub fn clean_alias(&self) -> Option<String> {
        text::clean_alias(&self.alias)
    }

    pub fn clean_os(&self) -> Option<String> {
        (self.os.len() <= 16).then(|| self.os.clone())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Offer {
    pub session_id: String,
    pub files: Vec<OfferFile>,
    /// Carpetas vacías que también hay que crear.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dirs: Option<Vec<String>>,
    pub total_size: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Reanuda la sesión del mismo id que se cortó. Solo se manda a equipos que anuncian `resume`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OfferFile {
    pub file_id: String,
    /// Ruta relativa con "/" como separador.
    pub path: String,
    pub size: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(default)]
    pub executable: bool,
}

/// «Está aceptado, pero hay otros antes». Se repite mientras dure la espera, para que se sepa que sigue en la fila. Solo se manda
/// a equipos que anuncian `queue`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Queued {
    pub session_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DecisionResult {
    Accepted,
    Partial,
    Declined,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decision {
    pub session_id: String,
    pub result: DecisionResult,
    /// Código de error cuando se rechaza (E_DECLINED, E_DISK_FULL…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<AcceptedFile>>,
    /// Bytes que faltan en disco, con E_DISK_FULL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_bytes: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcceptedFile {
    pub file_id: String,
    /// Token aleatorio de un solo uso, atado a la sesión y a la clave del emisor.
    pub token: String,
    #[serde(default)]
    pub offset: i64,
    /// Al reanudar: ese archivo ya terminó antes del corte (no se vuelve a enviar).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<bool>,
    /// Al reanudar: terminó, pero falló.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StreamOpen {
    pub session_id: String,
    pub file_id: String,
    pub token: String,
    #[serde(default)]
    pub offset: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileEnd {
    pub file_id: String,
    pub size: i64,
    /// SHA-256 del archivo completo en hexadecimal.
    pub sha256: String,
    /// El emisor no pudo leer el archivo completo (cambió o hubo un error).
    #[serde(default)]
    pub aborted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileResult {
    pub file_id: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorMessage {
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// CANCEL y BYE.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Farewell {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairCommit {
    pub commit: String,
}

/// PAIR_NONCE y PAIR_REVEAL.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairNonce {
    pub nonce: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairConfirm {
    pub ok: bool,
}

/// Al abrir el enlace: "tengo tus mensajes hasta el número N" (contiguo). El otro manda lo que falta.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatSync {
    pub have_yours: i64,
}

/// Un mensaje de chat. El id lo pone el autor y el número crece de uno en uno por conversación.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatWire {
    pub id: String,
    pub seq: i64,
    pub time: DateTime<Utc>,
    pub text: String,
}

/// Acuse: "tengo tus mensajes hasta el número N".
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatAck {
    pub received: i64,
}

/// Señal de vida del enlace (también se responde con PONG).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ping {
    #[serde(default)]
    pub t: i64,
}

/// «No llego a ti: llámame tú, que escucho en este puerto». Solo hacia quien anuncia `callback`, por el enlace o por el canal de
/// control de un envío. Se contesta abriendo una conexión que empieza con un HELLO de propósito "answer".
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallMe {
    pub port: u16,
}

/// «Mi foto de perfil es la de esta huella» (SHA-256 en hexadecimal), o ninguna. Se manda al abrir el enlace y al cambiarla.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortraitIs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

/// «Mándame la de esta huella»: la respuesta es una trama PORTRAIT con los bytes de la imagen, en JPEG.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortraitAsk {
    pub hash: String,
}
