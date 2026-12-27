//! Los equipos de la red: quiénes están unidos, quiénes lo piden y quiénes están conectados ahora.
//!
//! Para unirse, cada lado aporta un número al azar y el equipo se compromete con el suyo antes de ver el del servidor. De los
//! dos números y de las dos claves sale el mismo código de seis cifras en ambos lados: si alguien se puso en medio, no
//! coincide.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use altoque_core::hub::api::{JoinRequest, Membership, Profile};
use altoque_core::hub::join_code;
use altoque_core::security::{random_bytes, same_bytes, sha256};
use altoque_core::text;
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::config::Saved;
use crate::events::{Events, Signal};

const JOIN_TIMEOUT: Duration = Duration::from_secs(60);
/// Cuántas veces se puede empezar a unirse en ese plazo, entre todos los equipos. Cada intento deja calcular un código: sin tope,
/// alguien en medio probaría hasta que le saliera el mismo que ve la persona a la que quiere suplantar.
const MAX_JOINS: usize = 60;
const JOINS_WINDOW: Duration = Duration::from_secs(600);
/// Cualquiera en la red puede pedir unirse: las solicitudes tienen tope y vencen.
const MAX_PENDING: usize = 100;
const PENDING_DAYS: i64 = 7;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Device {
    pub id: String,
    /// El nombre que eligió la persona.
    pub name: String,
    /// Cómo lo llama quien administra.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub os: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    pub version: String,
    /// Mientras espera que lo acepten: el código que esa persona ve en su pantalla.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Puede administrar el servidor desde la app, sin contraseña.
    pub admin: bool,
    /// Desde cuándo está unido, o cuándo lo pidió.
    pub since: DateTime<Utc>,
    pub seen: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<IpAddr>,
}

impl Device {
    pub fn display_name(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }

    fn present(&mut self, profile: Profile) {
        let short = |text: String| text.chars().filter(|c| c.is_ascii_graphic()).take(24).collect();
        self.name = text::clean_alias(&profile.alias).unwrap_or_else(|| "Equipo".into());
        self.avatar = profile.avatar.as_deref().and_then(text::clean_avatar);
        self.os = short(profile.os);
        self.version = short(profile.version);
    }
}

struct Joining {
    commit: [u8; 32],
    nonce: [u8; 32],
    profile: Profile,
    at: Instant,
}

pub struct Devices {
    saved: Saved<HashMap<String, Device>>,
    joining: Mutex<HashMap<String, Joining>>,
    /// Cuándo se empezó a unir cada uno de los últimos.
    joins: Mutex<VecDeque<Instant>>,
    /// Conexiones abiertas por equipo.
    online: Mutex<HashMap<String, usize>>,
    events: Events,
}

/// Mientras vive, el equipo cuenta como conectado.
pub struct Online {
    devices: std::sync::Arc<Devices>,
    id: String,
}

impl Drop for Online {
    fn drop(&mut self) {
        let mut online = self.devices.online.lock();
        if let Some(count) = online.get_mut(&self.id) {
            *count -= 1;
            if *count == 0 {
                online.remove(&self.id);
                drop(online);
                self.devices.saved.touch(|all| all.get_mut(&self.id).map(|d| d.seen = Utc::now()));
                self.devices.events.emit(Signal::Presence);
            }
        }
    }
}

impl Devices {
    pub fn load(path: PathBuf, events: Events) -> io::Result<Self> {
        let (joining, joins, online) = (Mutex::default(), Mutex::default(), Mutex::default());
        Ok(Self { saved: Saved::load(path)?, joining, joins, online, events })
    }

    // ── Consultas ───────────────────────────────────────────────────────────────

    pub fn is_empty(&self) -> bool {
        self.saved.read(HashMap::is_empty)
    }

    pub fn membership(&self, id: &str) -> Membership {
        self.saved.read(|all| match all.get(id) {
            None => Membership::Guest,
            Some(d) if d.code.is_some() => Membership::Pending,
            Some(_) => Membership::Member,
        })
    }

    pub fn is_member(&self, id: &str) -> bool {
        self.membership(id) == Membership::Member
    }

    pub fn is_admin(&self, id: &str) -> bool {
        self.saved.read(|all| all.get(id).is_some_and(|d| d.admin && d.code.is_none()))
    }

    pub fn name_of(&self, id: &str) -> Option<String> {
        self.saved.read(|all| all.get(id).map(|d| d.display_name().to_owned()))
    }

    pub fn member_ids(&self) -> Vec<String> {
        self.saved.read(|all| all.values().filter(|d| d.code.is_none()).map(|d| d.id.clone()).collect())
    }

    /// Primero quienes esperan, después por nombre.
    pub fn list(&self) -> Vec<Device> {
        let mut list = self.saved.read(|all| all.values().cloned().collect::<Vec<_>>());
        list.sort_by_cached_key(|d| (d.code.is_none(), text::fold(d.display_name())));
        list
    }

    pub fn is_online(&self, id: &str) -> bool {
        self.online.lock().contains_key(id)
    }

    pub fn online_count(&self) -> usize {
        self.online.lock().len()
    }

    /// Equipos conectados que ven los almacenes sin haberse unido.
    pub fn guests_online(&self) -> usize {
        let online: Vec<_> = self.online.lock().keys().cloned().collect();
        online.iter().filter(|id| self.membership(id) == Membership::Guest).count()
    }

    // ── Conexión ────────────────────────────────────────────────────────────────

    pub fn connected(self: &std::sync::Arc<Self>, id: &str, address: IpAddr) -> Online {
        *self.online.lock().entry(id.to_owned()).or_default() += 1;
        self.saved.touch(|all| {
            if let Some(device) = all.get_mut(id) {
                device.seen = Utc::now();
                device.address = Some(address);
            }
        });
        self.events.emit(Signal::Presence);
        Online { devices: self.clone(), id: id.to_owned() }
    }

    pub fn set_profile(&self, id: &str, profile: Profile) -> io::Result<()> {
        self.saved.update(|all| all.get_mut(id).map(|d| d.present(profile)))?;
        self.events.emit(Signal::Presence);
        Ok(())
    }

    // ── Unirse ──────────────────────────────────────────────────────────────────

    /// Primer paso: el equipo se compromete con su número y recibe el del servidor. `None` si el pedido no tiene sentido.
    pub fn begin_join(&self, id: &str, request: JoinRequest) -> Option<[u8; 32]> {
        let mut commit = [0; 32];
        hex::decode_to_slice(&request.commit, &mut commit).ok()?;
        let nonce = random_bytes::<32>();
        let mut joining = self.joining.lock();
        joining.retain(|_, j| j.at.elapsed() < JOIN_TIMEOUT);
        if joining.len() >= MAX_PENDING && !joining.contains_key(id) || !self.may_join() {
            return None;
        }
        joining.insert(id.to_owned(), Joining { commit, nonce, profile: request.profile, at: Instant::now() });
        Some(nonce)
    }

    fn may_join(&self) -> bool {
        let mut joins = self.joins.lock();
        while joins.front().is_some_and(|at| at.elapsed() >= JOINS_WINDOW) {
            joins.pop_front();
        }
        let free = joins.len() < MAX_JOINS;
        if free {
            joins.push_back(Instant::now());
        }
        free
    }

    /// Segundo paso: revela su número. Queda esperando, o unido si no hace falta que nadie lo acepte.
    pub fn finish_join(&self, hub_id: &str, id: &str, nonce: &str, auto_accept: bool) -> io::Result<bool> {
        let mut theirs = [0; 32];
        let joining = self.joining.lock().remove(id).filter(|j| j.at.elapsed() < JOIN_TIMEOUT);
        let Some(joining) =
            joining.filter(|j| hex::decode_to_slice(nonce, &mut theirs).is_ok() && same_bytes(&sha256(&theirs), &j.commit))
        else {
            return Ok(false);
        };
        let code = join_code(id, hub_id, &theirs, &joining.nonce);
        let now = Utc::now();
        self.saved.update(|all| {
            all.retain(|_, d| d.code.is_none() || now - d.since < chrono::Duration::days(PENDING_DAYS));
            let waiting = all.values().filter(|d| d.code.is_some()).count();
            if waiting >= MAX_PENDING && !all.contains_key(id) {
                let oldest = all.values().filter(|d| d.code.is_some()).min_by_key(|d| d.since).map(|d| d.id.clone());
                oldest.and_then(|id| all.remove(&id));
            }
            let known = all.get(id).is_some_and(|d| d.code.is_none());
            let device = all.entry(id.to_owned()).or_insert_with(|| Device { id: id.to_owned(), ..Device::default() });
            device.present(joining.profile);
            device.seen = now;
            // Quien ya estaba unido (reinstaló y vuelve con la misma identidad) no espera otra vez.
            if !known {
                device.since = now;
                device.code = (!auto_accept).then_some(code);
            }
        })?;
        self.events.emit(Signal::Device(id.to_owned()));
        Ok(true)
    }

    // ── Administración ──────────────────────────────────────────────────────────

    /// Acepta a uno, o a todos los que esperan.
    pub fn accept(&self, id: Option<&str>) -> io::Result<()> {
        let accepted = self.saved.update(|all| {
            let waiting = all.values_mut().filter(|d| d.code.is_some() && id.is_none_or(|id| id == d.id));
            waiting
                .map(|d| {
                    d.code = None;
                    d.since = Utc::now();
                    d.id.clone()
                })
                .collect::<Vec<_>>()
        })?;
        accepted.into_iter().for_each(|id| self.events.emit(Signal::Device(id)));
        Ok(())
    }

    /// Rechaza una solicitud o quita un equipo unido.
    pub fn remove(&self, id: &str) -> io::Result<()> {
        if self.saved.update(|all| all.remove(id))?.is_some() {
            self.events.emit(Signal::Device(id.to_owned()));
        }
        Ok(())
    }

    pub fn edit(&self, id: &str, label: Option<String>, admin: Option<bool>) -> io::Result<()> {
        if self.saved.read(|all| !all.contains_key(id)) {
            return Err(io::ErrorKind::NotFound.into());
        }
        self.saved.update(|all| {
            if let Some(device) = all.get_mut(id) {
                if let Some(label) = label {
                    device.label = text::clean_alias(&label).filter(|l| *l != device.name);
                }
                device.admin = admin.unwrap_or(device.admin);
            }
        })?;
        self.events.emit(Signal::Device(id.to_owned()));
        Ok(())
    }

    /// Guarda cuándo se vio a cada uno.
    pub fn flush(&self) {
        let _ = self.saved.update(|_| ());
    }
}
