//! Interfaces de red local aptas para descubrir y recibir: sin VPN ni adaptadores virtuales por defecto.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[cfg(not(target_os = "android"))]
use netdev::Interface;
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

#[cfg(not(target_os = "android"))]
const VIRTUAL_HINTS: [&str; 29] = [
    "virtual", "vmware", "virtualbox", "hyper-v", "vethernet", "wsl", "docker", "tap-windows", "tap adapter", "wireguard",
    "tailscale", "zerotier", "vpn", "openvpn", "nordlynx", "fortinet", "anyconnect", "npcap", "bluetooth", "teredo", "isatap",
    "pangp", "wintun", "radmin", "hamachi", "loopback adapter", "warp", "proton", "mullvad",
];

const VIRTUAL_PREFIXES: [&str; 16] = [
    "docker", "br-", "veth", "virbr", "vboxnet", "vmnet", "tun", "tap", "wg", "tailscale", "zt", "utun", "llw", "awdl", "anpi",
    "bridge",
];

static ONLY_HERE: AtomicBool = AtomicBool::new(false);
static ALSO_HERE: AtomicBool = AtomicBool::new(false);

/// Para pruebas y ensayos: todo pasa por 127.0.0.1 y nada sale de este equipo. Así Windows tampoco pregunta si el firewall
/// deja pasar al programa, que es lo que hace con cada ejecutable nuevo que escucha en la red.
pub fn stay_here() {
    ONLY_HERE.store(true, Ordering::Relaxed);
}

/// También se puede pedir desde fuera, con `ALTOQUE_SOLO_AQUI=1`.
pub fn is_only_here() -> bool {
    static ASKED: LazyLock<bool> = LazyLock::new(|| std::env::var_os("ALTOQUE_SOLO_AQUI").is_some_and(|v| v == "1"));
    ONLY_HERE.load(Ordering::Relaxed) || *ASKED
}

/// Para la autoprueba del teléfono: además de la red, se aceptan conexiones de este mismo equipo.
pub fn accept_loopback(accept: bool) {
    ALSO_HERE.store(accept, Ordering::Relaxed);
}

/// ¿Quien llama desde esa dirección está en este mismo equipo? En los ensayos, el resto de 127.0.0.0/8 hace de otro equipo.
pub fn is_this_computer(ip: IpAddr) -> bool {
    if is_only_here() { ip == IpAddr::V4(Ipv4Addr::LOCALHOST) } else { ip.is_loopback() }
}

/// En qué dirección hay que escuchar.
pub fn listen_address() -> Ipv4Addr {
    if is_only_here() { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED }
}

#[cfg(not(target_os = "android"))]
fn is_virtual(nic: &Interface) -> bool {
    use netdev::interface::types::InterfaceType;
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

/// Por dónde se descubre y se recibe.
pub fn interfaces(exclude_virtual: bool) -> Vec<LocalInterface> {
    if is_only_here() {
        return vec![LocalInterface { name: "loopback".into(), address: Ipv4Addr::LOCALHOST, mask: Ipv4Addr::new(255, 0, 0, 0) }];
    }
    adapters(exclude_virtual)
}

/// En un teléfono, los datos móviles no son la red del lugar.
#[cfg(target_os = "android")]
fn adapters(exclude_virtual: bool) -> Vec<LocalInterface> {
    const MOBILE: [&str; 6] = ["rmnet", "rev_rmnet", "ccmni", "v4-", "clat", "pdp"];
    let is = |list: &[&str], name: &str| list.iter().any(|prefix| name.starts_with(prefix));
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|nic| !nic.is_loopback() && !is(&MOBILE, &nic.name))
        .filter(|nic| !(exclude_virtual && is(&VIRTUAL_PREFIXES, &nic.name)))
        .filter_map(|nic| match nic.addr {
            if_addrs::IfAddr::V4(v4) => Some(LocalInterface { name: nic.name, address: v4.ip, mask: v4.netmask }),
            if_addrs::IfAddr::V6(_) => None,
        })
        .collect()
}

#[cfg(not(target_os = "android"))]
fn adapters(exclude_virtual: bool) -> Vec<LocalInterface> {
    use netdev::interface::state::OperState;
    netdev::get_interfaces()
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
        .collect()
}

/// Direcciones de este equipo en la red, para mostrarlas.
pub fn addresses(exclude_virtual: bool) -> Vec<Ipv4Addr> {
    adapters(exclude_virtual).into_iter().map(|i| i.address).collect()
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
        return is_only_here() || ALSO_HERE.load(Ordering::Relaxed);
    }
    interfaces_cached(exclude_virtual).iter().any(|i| i.address == local)
}

/// Dirección principal, para el código de conexión.
pub fn primary_address(exclude_virtual: bool) -> Option<Ipv4Addr> {
    let all = addresses(exclude_virtual);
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
