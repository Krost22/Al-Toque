//! Lo que se dicen la versión personal y el servidor: HTTP con JSON sobre TLS mutuo (`altoque-hub/1`). La identidad de cada
//! lado es la clave de su certificado, así que ninguna petición lleva contraseñas ni fichas.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::Rules;
use crate::transfer::Direction;

pub const PATH_HUB: &str = "/api/hub";
pub const PATH_EVENTS: &str = "/api/events";
pub const PATH_JOIN: &str = "/api/join";
pub const PATH_JOIN_REVEAL: &str = "/api/join/reveal";
pub const PATH_LEAVE: &str = "/api/leave";
pub const PATH_PROFILE: &str = "/api/profile";
pub const PATH_ACTIVITY: &str = "/api/activity";
pub const PATH_STORES: &str = "/api/stores";
pub const PATH_UPDATES: &str = "/api/updates";

/// Informes por petición, como mucho.
pub const MAX_REPORTS: usize = 200;
/// Nombres de archivo que viajan en cada informe.
pub const MAX_NAMES: usize = 50;

/// Qué es este equipo para el servidor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Membership {
    /// Solo ve los almacenes abiertos a toda la red.
    #[default]
    Guest,
    /// Pidió unirse y falta que quien administra lo acepte.
    Pending,
    Member,
}

/// `GET /api/hub`: el servidor y lo que quien pregunta puede ver.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubInfo {
    pub name: String,
    pub version: String,
    pub membership: Membership,
    /// Este equipo puede administrar el servidor desde la app.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub admin: bool,
    /// Solo para los equipos unidos.
    pub rules: Rules,
    pub stores: Vec<StoreInfo>,
    /// Versión de Al Toque que reparte en la red, si la tiene.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update: Option<String>,
}

/// Un almacén: una carpeta del servidor que los demás pueden ver y descargar, nunca cambiar.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoreInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub files: usize,
    pub bytes: i64,
    /// Lo último que se añadió.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<DateTime<Utc>>,
    /// Solo la ven los equipos unidos.
    pub members_only: bool,
    /// Cuántos archivos hay de cada familia, para los filtros.
    pub kinds: BTreeMap<String, usize>,
}

/// Un archivo o una carpeta de un almacén.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoreItem {
    /// Relativa al almacén, con "/" como separador.
    pub path: String,
    pub name: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dir: bool,
    pub size: i64,
    /// Archivos dentro, si es una carpeta.
    #[serde(skip_serializing_if = "is_zero")]
    pub files: usize,
    pub modified: DateTime<Utc>,
    /// Cuándo apareció en el almacén: con esto cada equipo marca lo nuevo.
    pub added: DateTime<Utc>,
    /// Familia: "image", "document"…
    pub kind: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// Tiene miniatura.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub thumb: bool,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SortBy {
    #[default]
    Name,
    Date,
    Size,
    Kind,
}

/// `GET /api/stores/{id}/items`. Con texto o familia se busca en todo lo que cuelga de `path`; sin ellos, solo lo que hay
/// en esa carpeta.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoreQuery {
    pub path: String,
    pub q: String,
    pub kind: String,
    pub sort: SortBy,
    pub desc: bool,
    pub offset: usize,
    pub limit: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StorePage {
    pub items: Vec<StoreItem>,
    /// Cuántos hay en total con ese filtro.
    pub total: usize,
    /// Cuántos hay de cada familia sin contar el filtro por familia.
    pub kinds: BTreeMap<String, usize>,
}

/// `POST /api/stores/{id}/select`: qué archivos hay dentro de lo elegido.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StoreSelection {
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelectedFile {
    /// Ruta en el almacén.
    pub path: String,
    /// Ruta con la que se guarda: parte del elemento elegido.
    pub save: String,
    pub size: i64,
    pub modified: DateTime<Utc>,
}

/// Cómo se presenta un equipo. Viaja al pedir unirse y, ya unido, cada vez que cambia.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub alias: String,
    pub os: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRequest {
    /// SHA-256 del número que se revela después: así nadie en medio puede elegir el suyo para que los códigos coincidan.
    pub commit: String,
    pub profile: Profile,
}

/// Respuesta a [`JoinRequest`], y también lo que se manda a `/api/join/reveal`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinNonce {
    pub nonce: String,
}

/// Un envío o una recepción, contado por uno de sus dos extremos. El servidor junta los dos por `session`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferReport {
    pub session: String,
    pub direction: Direction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_id: Option<String>,
    pub peer_name: String,
    pub files: usize,
    pub bytes: i64,
    pub transferred: i64,
    pub names: Vec<String>,
    /// active, ok, partial, declined, cancelled o failed.
    pub result: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub started: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<DateTime<Utc>>,
}

/// Lo que el servidor avisa por `GET /api/events` (Server-Sent Events).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum HubEvent {
    /// Cambió el nombre, las reglas, los almacenes o si este equipo está unido: hay que volver a pedir `/api/hub`.
    Changed,
    /// Cambió el contenido de un almacén.
    Store { id: String },
    /// Quien administra detuvo este envío.
    Stop { session: String },
}
