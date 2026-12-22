//! Últimas direcciones conocidas, para mostrar a los compañeros al instante.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::security::keys::is_valid_device_id;
use crate::{paths::AppPaths, secure_file};

const MAX_ENTRIES: usize = 256;

/// Última dirección conocida de un compañero: solo una pista para reconectar, sin valor de identidad.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerCacheEntry {
    pub device_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default)]
    pub port: i32,
    #[serde(default)]
    pub last_seen: DateTime<Utc>,
}

impl PeerCacheEntry {
    pub fn endpoint(&self) -> Option<SocketAddrV4> {
        let ip: Ipv4Addr = self.address.as_deref()?.parse().ok()?;
        let port = u16::try_from(self.port).ok().filter(|p| *p > 0)?;
        Some(SocketAddrV4::new(ip, port))
    }
}

struct State {
    entries: HashMap<String, PeerCacheEntry>,
    dirty: bool,
}

pub struct PeerCache {
    path: PathBuf,
    state: Mutex<State>,
}

impl PeerCache {
    pub fn load(paths: &AppPaths) -> Self {
        let list: Vec<PeerCacheEntry> =
            secure_file::read(&paths.peer_cache_file()).and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default();
        let entries = list.into_iter().filter(|e| is_valid_device_id(&e.device_id)).map(|e| (e.device_id.clone(), e)).collect();
        Self { path: paths.peer_cache_file(), state: Mutex::new(State { entries, dirty: false }) }
    }

    pub fn get(&self, device_id: &str) -> Option<PeerCacheEntry> {
        self.state.lock().entries.get(device_id).cloned()
    }

    pub fn remember(&self, entry: PeerCacheEntry) {
        let mut state = self.state.lock();
        state.entries.insert(entry.device_id.clone(), entry);
        while state.entries.len() > MAX_ENTRIES {
            let Some(oldest) = state.entries.values().min_by_key(|e| e.last_seen).map(|e| e.device_id.clone()) else { break };
            state.entries.remove(&oldest);
        }
        state.dirty = true;
    }

    pub fn forget(&self, device_id: &str) {
        let mut state = self.state.lock();
        state.dirty |= state.entries.remove(device_id).is_some();
    }

    /// Guarda en disco si cambió algo desde la última vez.
    pub fn save(&self) {
        let json = {
            let mut state = self.state.lock();
            if !std::mem::take(&mut state.dirty) {
                return;
            }
            serde_json::to_vec(&state.entries.values().collect::<Vec<_>>())
        };
        if let Ok(json) = json {
            let _ = secure_file::write(&self.path, &json);
        }
    }
}
