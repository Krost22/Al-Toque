//! Combina las pistas del descubrimiento, la lista de confianza y la caché de direcciones.
//!
//! Los desconocidos solo aparecen si anuncian un nombre (visibles para equipos cercanos, modo "Todos" o emparejamiento).

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::Serialize;

use super::Hint;
use crate::bus::{Bus, Event};
use crate::protocol::messages::{Hello, caps};
use crate::storage::{PeerCache, PeerCacheEntry, TrustStore};

const OFFLINE_AFTER: Duration = Duration::from_secs(140);
const MAX_LIVE: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Presence {
    Online,
    /// Conocido por caché; aún no se ha visto en esta red.
    Checking,
    Offline,
}

/// Instantánea de un equipo para la interfaz.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerInfo {
    pub device_id: String,
    pub name: String,
    pub os: Option<String>,
    pub avatar: Option<String>,
    pub addr: Option<SocketAddrV4>,
    pub presence: Presence,
    pub trusted: bool,
    pub favorite: bool,
    pub auto_accept: bool,
    pub busy: bool,
    /// Tiene la ventana de emparejamiento abierta.
    pub pairing: bool,
    /// Acepta solicitudes de conexión aunque no tenga «Emparejar» abierto.
    pub accepts_requests: bool,
    /// Es un servidor de Al Toque.
    pub hub: bool,
    /// Se comprobó su clave por TLS en esta ejecución.
    pub verified: bool,
    pub last_seen: DateTime<Utc>,
}

#[derive(Default)]
struct Live {
    addr: Option<SocketAddrV4>,
    alias: Option<String>,
    os: Option<String>,
    /// Avatar anunciado por UDP: una pista sin autenticar, como el alias.
    avatar: Option<String>,
    /// Avatar recibido en un HELLO por TLS (no se puede falsificar).
    verified_avatar: Option<String>,
    busy: bool,
    pairing: bool,
    caps: Vec<String>,
    last_seen: DateTime<Utc>,
}

impl Live {
    fn has(&self, cap: &str) -> bool {
        self.caps.iter().any(|c| c == cap)
    }
}

#[derive(Default)]
struct State {
    live: HashMap<String, Live>,
    verified: HashSet<String>,
}

pub struct PeerDirectory {
    trust: Arc<TrustStore>,
    cache: Arc<PeerCache>,
    bus: Bus,
    state: Mutex<State>,
}

impl PeerDirectory {
    pub fn new(trust: Arc<TrustStore>, cache: Arc<PeerCache>, bus: Bus) -> Self {
        Self { trust, cache, bus, state: Mutex::default() }
    }

    pub fn on_hint(&self, hint: Hint) {
        let now = Utc::now();
        self.remember(&hint.device_id, hint.addr, hint.os.clone());
        {
            let mut state = self.state.lock();
            if !state.live.contains_key(&hint.device_id) && state.live.len() >= MAX_LIVE {
                let oldest = state.live.iter().min_by_key(|(_, p)| p.last_seen).map(|(id, _)| id.clone());
                oldest.and_then(|id| state.live.remove(&id));
            }
            let peer = state.live.entry(hint.device_id).or_default();
            peer.addr = Some(hint.addr);
            peer.alias = hint.alias;
            peer.os = hint.os.or(peer.os.take());
            peer.avatar = hint.avatar.or(peer.avatar.take());
            peer.busy = hint.busy;
            peer.pairing = hint.pairing;
            peer.caps = hint.caps;
            peer.last_seen = now;
        }
        self.bus.emit(Event::Peers);
    }

    /// Para reencontrarse con un compañero la próxima vez, aunque en esa red no lleguen los anuncios.
    fn remember(&self, device_id: &str, addr: SocketAddrV4, os: Option<String>) {
        let Some(trusted) = self.trust.find(device_id) else { return };
        self.cache.remember(PeerCacheEntry {
            device_id: device_id.to_owned(),
            alias: Some(trusted.alias),
            os: os.or(trusted.os),
            address: Some(addr.ip().to_string()),
            port: addr.port().into(),
            last_seen: Utc::now(),
        });
    }

    pub fn on_bye(&self, device_id: &str) {
        if self.state.lock().live.remove(device_id).is_some() {
            self.bus.emit(Event::Peers);
        }
    }

    /// Se perdió la conexión con ese equipo y no contesta. Si se anunció después, sigue ahí.
    pub fn on_lost(&self, device_id: &str, since: DateTime<Utc>) {
        let gone = {
            let mut state = self.state.lock();
            let silent = state.live.get(device_id).is_some_and(|p| p.last_seen <= since);
            silent && state.live.remove(device_id).is_some()
        };
        if gone {
            self.bus.emit(Event::Peers);
        }
    }

    /// La clave se comprobó por TLS en una conexión real. `reachable_at` es dónde escucha: a donde se le marcó o, si marcó él,
    /// donde dice que escucha (las versiones en C# no lo dicen).
    pub fn mark_verified(&self, id: &str, reachable_at: Option<SocketAddrV4>, hello: &Hello) {
        if let Some(addr) = reachable_at {
            self.remember(id, addr, hello.clean_os());
        }
        {
            let mut state = self.state.lock();
            state.verified.insert(id.to_owned());
            if reachable_at.is_some() {
                state.live.entry(id.to_owned()).or_default();
            }
            if let Some(peer) = state.live.get_mut(id) {
                peer.addr = reachable_at.or(peer.addr);
                peer.alias = peer.alias.take().or_else(|| hello.clean_alias());
                peer.os = peer.os.take().or_else(|| hello.clean_os());
                peer.verified_avatar = hello.avatar().or(peer.verified_avatar.take());
                // Un servidor al que se llega por su dirección no se anunció: sin esto parecería una persona.
                if hello.has(caps::HUB) && !peer.has(caps::HUB) {
                    peer.caps.push(caps::HUB.into());
                }
                peer.last_seen = Utc::now();
            }
        }
        self.bus.emit(Event::Peers);
    }

    /// Quita a los que hace rato no se anuncian, salvo a los que siguen ahí por otra razón (hay un enlace abierto).
    pub fn sweep(&self, is_here: impl Fn(&str) -> bool) {
        let limit = Utc::now() - OFFLINE_AFTER;
        let mut state = self.state.lock();
        let before = state.live.len();
        state.live.retain(|id, p| p.last_seen >= limit || is_here(id));
        let changed = state.live.len() != before;
        drop(state);
        if changed {
            self.bus.emit(Event::Peers);
        }
    }

    /// ¿Su último anuncio dice que tiene chats? `None` si no se sabe (solo dirección guardada).
    pub fn supports_chat(&self, device_id: &str) -> Option<bool> {
        let state = self.state.lock();
        state.live.get(device_id).filter(|p| !p.caps.is_empty()).map(|p| p.has(caps::CHAT))
    }

    /// Dónde está un equipo que se anuncia y sabe llamar cuando se le pide.
    pub fn can_call(&self, device_id: &str) -> Option<SocketAddrV4> {
        self.state.lock().live.get(device_id).filter(|p| p.has(caps::CALLBACK))?.addr
    }

    /// Quién se anuncia desde esa dirección y sabe llamar cuando se le pide.
    pub fn caller_at(&self, ip: Ipv4Addr) -> Option<String> {
        let state = self.state.lock();
        let is_there = |p: &Live| p.has(caps::CALLBACK) && p.addr.is_some_and(|addr| *addr.ip() == ip);
        state.live.iter().find(|(_, p)| is_there(p)).map(|(id, _)| id.clone())
    }

    /// Dirección más reciente y si viene de un anuncio en vivo o solo de la caché de otra sesión.
    pub fn resolve(&self, device_id: &str) -> Option<(SocketAddrV4, bool)> {
        let live = self.state.lock().live.get(device_id).and_then(|p| p.addr);
        live.map(|addr| (addr, true)).or_else(|| self.cache.get(device_id)?.endpoint().map(|addr| (addr, false)))
    }

    pub fn find(&self, device_id: &str) -> Option<PeerInfo> {
        self.snapshot().into_iter().find(|p| p.device_id == device_id)
    }

    /// Los servidores de Al Toque que se anuncian en la red.
    pub fn hubs(&self) -> Vec<PeerInfo> {
        self.snapshot().into_iter().filter(|p| p.hub).collect()
    }

    pub fn snapshot(&self) -> Vec<PeerInfo> {
        let trusted = self.trust.all();
        let state = self.state.lock();
        let has = |live: Option<&Live>, cap: &str| live.is_some_and(|l| l.has(cap));
        let mut result: Vec<_> = trusted
            .iter()
            .map(|t| {
                let live = state.live.get(&t.device_id);
                let cached = live.is_none().then(|| self.cache.get(&t.device_id)).flatten();
                PeerInfo {
                    device_id: t.device_id.clone(),
                    name: t.display_name().to_owned(),
                    os: live.and_then(|l| l.os.clone()).or_else(|| t.os.clone()).or_else(|| cached.as_ref()?.os.clone()),
                    // De un compañero de confianza solo vale lo que llegó por TLS: un anuncio UDP se puede falsificar.
                    avatar: live.and_then(|l| l.verified_avatar.clone()).or_else(|| t.avatar.clone()),
                    addr: live.and_then(|l| l.addr).or_else(|| cached.as_ref()?.endpoint()),
                    presence: match (live, &cached) {
                        (Some(_), _) => Presence::Online,
                        (None, Some(_)) => Presence::Checking,
                        (None, None) => Presence::Offline,
                    },
                    trusted: true,
                    favorite: t.favorite,
                    auto_accept: t.auto_accept,
                    busy: live.is_some_and(|l| l.busy),
                    pairing: live.is_some_and(|l| l.pairing),
                    accepts_requests: false,
                    hub: has(live, caps::HUB),
                    verified: state.verified.contains(&t.device_id),
                    last_seen: live.map(|l| l.last_seen).or_else(|| cached.as_ref().map(|c| c.last_seen)).unwrap_or(t.paired_at),
                }
            })
            .collect();
        let known: HashSet<_> = trusted.iter().map(|t| t.device_id.as_str()).collect();
        result.extend(state.live.iter().filter(|(id, _)| !known.contains(id.as_str())).filter_map(|(id, live)| {
            // Un servidor no anuncia su nombre (las versiones anteriores lo tomarían por una persona): lo dice al conectar.
            let hub = has(Some(live), caps::HUB);
            Some(PeerInfo {
                device_id: id.clone(),
                name: live.alias.clone().or_else(|| hub.then(String::new))?,
                os: live.os.clone(),
                avatar: live.verified_avatar.clone().or_else(|| live.avatar.clone()),
                addr: live.addr,
                presence: Presence::Online,
                trusted: false,
                favorite: false,
                auto_accept: false,
                busy: live.busy,
                pairing: live.pairing,
                accepts_requests: has(Some(live), caps::PAIR_REQUEST),
                hub,
                verified: state.verified.contains(id),
                last_seen: live.last_seen,
            })
        }));
        result.sort_by_cached_key(|p| (Reverse(p.favorite), Reverse(p.trusted), p.presence, p.name.to_lowercase()));
        result
    }
}
