//! Interfaces de red local aptas para descubrir y recibir: sin VPN ni adaptadores virtuales por defecto.

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use netdev::Interface;
use netdev::interface::state::OperState;
use netdev::interface::types::InterfaceType;
use parking_lot::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalInterface {
    pub name: String,
    pub address: Ipv4Addr,
    pub mask: Ipv4Addr,
}

impl LocalInterface {
    pub fn broadcast(&self) -> Ipv4Addr {
        Ipv4Addr::from(u32::from(self.address) | !u32::from(self.mask))
    }

    pub fn contains(&self, other: Ipv4Addr) -> bool {
        let mask = u32::from(self.mask);
        u32::from(self.address) & mask == u32::from(other) & mask
    }
}

const VIRTUAL_HINTS: [&str; 29] = [
    "virtual",
    "vmware",
    "virtualbox",
    "hyper-v",
    "vethernet",
    "wsl",
    "docker",
    "tap-windows",
    "tap adapter",
    "wireguard",
    "tailscale",
    "zerotier",
    "vpn",
    "openvpn",
    "nordlynx",
    "fortinet",
    "anyconnect",
    "npcap",
    "bluetooth",
    "teredo",
    "isatap",
    "pangp",
    "wintun",
    "radmin",
    "hamachi",
    "loopback adapter",
    "warp",
    "proton",
    "mullvad",
];

const VIRTUAL_PREFIXES: [&str; 16] = [
    "docker",
    "br-",
    "veth",
    "virbr",
    "vboxnet",
    "vmnet",
    "tun",
    "tap",
    "wg",
    "tailscale",
    "zt",
    "utun",
    "llw",
    "awdl",
    "anpi",
    "bridge",
];

static INCLUDE_LOOPBACK: AtomicBool = AtomicBool::new(false);

/// Para pruebas en un mismo equipo: incluye la interfaz de loopback.
pub fn include_loopback(include: bool) {
    INCLUDE_LOOPBACK.store(include, Ordering::Relaxed);
}

fn loopback_included() -> bool {
    INCLUDE_LOOPBACK.load(Ordering::Relaxed) || std::env::var_os("ALTOQUE_DISCOVERY_LOOPBACK").is_some_and(|v| v == "1")
}

fn is_virtual(nic: &Interface) -> bool {
    if matches!(nic.if_type, InterfaceType::Tunnel | InterfaceType::Ppp) {
        return true;
    }
    let description = nic.description.as_deref().unwrap_or_default().to_lowercase();
    let name = nic.friendly_name.as_deref().unwrap_or(&nic.name).to_lowercase();
    // Con un conmutador externo de Hyper-V la red real de la PC pasa por "vEthernet (…)": si tiene puerta de enlace, es
    // la red de verdad y no un adaptador interno (WSL, Docker, "Default Switch").
    let has_gateway = nic.gateway.as_ref().is_some_and(|g| g.ipv4.iter().any(|ip| !ip.is_unspecified()));
    if (name.starts_with("vethernet") || description.contains("hyper-v")) && has_gateway {
        return false;
    }
    VIRTUAL_HINTS.iter().any(|h| description.contains(h) || name.contains(h))
        || (!cfg!(windows) && VIRTUAL_PREFIXES.iter().any(|p| name.starts_with(p)))
}

pub fn interfaces(exclude_virtual: bool) -> Vec<LocalInterface> {
    let mut list: Vec<_> = netdev::get_interfaces()
        .into_iter()
        .filter(|nic| {
            !nic.is_loopback() && !matches!(nic.oper_state, OperState::Down | OperState::NotPresent | OperState::LowerLayerDown)
        })
        .filter(|nic| !(exclude_virtual && is_virtual(nic)))
        .flat_map(|nic| {
            let name = nic.friendly_name.clone().unwrap_or_else(|| nic.name.clone());
            nic.ipv4.into_iter().map(move |net| {
                let mask = if net.prefix_len() == 0 { Ipv4Addr::new(255, 255, 255, 0) } else { net.netmask() };
                LocalInterface { name: name.clone(), address: net.addr(), mask }
            })
        })
        .collect();
    if loopback_included() {
        list.push(LocalInterface { name: "loopback".into(), address: Ipv4Addr::LOCALHOST, mask: Ipv4Addr::new(255, 0, 0, 0) });
    }
    list
}

struct Cached {
    at: Instant,
    exclude_virtual: bool,
    list: Vec<LocalInterface>,
}

static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

/// Versión con caché de unos segundos, para el camino caliente de conexiones entrantes.
pub fn interfaces_cached(exclude_virtual: bool) -> Vec<LocalInterface> {
    if let Some(c) =
        CACHE.lock().as_ref().filter(|c| c.exclude_virtual == exclude_virtual && c.at.elapsed() < Duration::from_secs(5))
    {
        return c.list.clone();
    }
    let list = interfaces(exclude_virtual);
    *CACHE.lock() = Some(Cached { at: Instant::now(), exclude_virtual, list: list.clone() });
    list
}

pub fn invalidate_cache() {
    *CACHE.lock() = None;
}

/// ¿La dirección local de una conexión entrante pertenece a una interfaz admitida?
pub fn is_eligible(local: Ipv4Addr, exclude_virtual: bool) -> bool {
    if local.is_loopback() {
        return loopback_included();
    }
    interfaces_cached(exclude_virtual).iter().any(|i| i.address == local)
}

/// Dirección principal, para el código de conexión.
pub fn primary_address(exclude_virtual: bool) -> Option<Ipv4Addr> {
    let all: Vec<_> = interfaces(exclude_virtual).into_iter().map(|i| i.address).filter(|a| !a.is_loopback()).collect();
    all.iter().find(|a| a.is_private()).or(all.first()).copied()
}

/// Direcciones de este equipo ahora mismo. Barato: sirve para notar un cambio de red.
pub fn address_snapshot() -> Vec<Ipv4Addr> {
    let mut list: Vec<_> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.ip() {
            std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_link_local() => Some(ip),
            _ => None,
        })
        .collect();
    list.sort_unstable();
    list
}
