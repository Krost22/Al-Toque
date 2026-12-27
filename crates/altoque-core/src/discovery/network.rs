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
    /// Una VPN, o la red de Docker o de una máquina virtual.
    pub is_virtual: bool,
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
fn has_gateway(nic: &Interface) -> bool {
    nic.gateway.as_ref().is_some_and(|g| g.ipv4.iter().any(|ip| !ip.is_unspecified()))
}

#[cfg(not(target_os = "android"))]
fn is_virtual(nic: &Interface) -> bool {
    use netdev::interface::types::InterfaceType;
    if matches!(nic.if_type, InterfaceType::Tunnel | InterfaceType::Ppp) {
        return true;
    }
    let description = nic.description.as_deref().unwrap_or_default().to_lowercase();
    let name = nic.friendly_name.as_deref().unwrap_or(&nic.name).to_lowercase();
    // La Wi-Fi que comparte esta misma PC con Windows: quien se une a ella está al lado.
    if description.contains("wi-fi direct") || description.contains("hosted network") {
        return false;
    }
    // Con un conmutador externo de Hyper-V la red real de la PC pasa por "vEthernet (…)": si tiene puerta de enlace, es
    // la red de verdad y no un adaptador interno (WSL, Docker, "Default Switch").
    if (name.starts_with("vethernet") || description.contains("hyper-v")) && has_gateway(nic) {
        return false;
    }
    VIRTUAL_HINTS.iter().any(|h| description.contains(h) || name.contains(h))
        || (!cfg!(windows) && VIRTUAL_PREFIXES.iter().any(|p| name.starts_with(p)))
}

/// Por dónde se descubre y se recibe.
pub fn interfaces(exclude_virtual: bool) -> Vec<LocalInterface> {
    let mut list = all();
    list.retain(|i| !(exclude_virtual && i.is_virtual));
    list
}

fn all() -> Vec<LocalInterface> {
    if is_only_here() {
        let (address, mask) = (Ipv4Addr::LOCALHOST, Ipv4Addr::new(255, 0, 0, 0));
        return vec![LocalInterface { name: "loopback".into(), address, mask, is_virtual: false }];
    }
    adapters()
}

/// En un teléfono, los datos móviles no son la red del lugar.
#[cfg(target_os = "android")]
fn adapters() -> Vec<LocalInterface> {
    const MOBILE: [&str; 6] = ["rmnet", "rev_rmnet", "ccmni", "v4-", "clat", "pdp"];
    let is = |list: &[&str], name: &str| list.iter().any(|prefix| name.starts_with(prefix));
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|nic| !nic.is_loopback() && !is(&MOBILE, &nic.name))
        .filter_map(|nic| match nic.addr {
            if_addrs::IfAddr::V4(v4) => {
                let is_virtual = is(&VIRTUAL_PREFIXES, &nic.name);
                Some(LocalInterface { name: nic.name, address: v4.ip, mask: v4.netmask, is_virtual })
            }
            if_addrs::IfAddr::V6(_) => None,
        })
        .collect()
}

#[cfg(not(target_os = "android"))]
fn adapters() -> Vec<LocalInterface> {
    use netdev::interface::state::OperState;
    let mut nics = netdev::get_interfaces();
    // Primero la que lleva a internet: de ella sale la dirección que se muestra y la del código, no de la Wi-Fi que se comparte.
    nics.sort_by_key(|nic| !has_gateway(nic));
    nics.into_iter()
        .filter(|nic| {
            !nic.is_loopback() && !matches!(nic.oper_state, OperState::Down | OperState::NotPresent | OperState::LowerLayerDown)
        })
        .flat_map(|nic| {
            let (name, is_virtual) = (nic.friendly_name.clone().unwrap_or_else(|| nic.name.clone()), is_virtual(&nic));
            nic.ipv4.into_iter().map(move |net| {
                let mask = if net.prefix_len() == 0 { Ipv4Addr::new(255, 255, 255, 0) } else { net.netmask() };
                LocalInterface { name: name.clone(), address: net.addr(), mask, is_virtual }
            })
        })
        .collect()
}

/// Direcciones de este equipo en la red, para mostrarlas.
pub fn addresses(exclude_virtual: bool) -> Vec<Ipv4Addr> {
    adapters().into_iter().filter(|i| !(exclude_virtual && i.is_virtual)).map(|i| i.address).collect()
}

/// Lo de hace unos segundos vale, para el camino caliente: lo que llega por la red.
struct Cache(Mutex<Option<(Instant, Vec<LocalInterface>)>>);

static CACHE: Cache = Cache(Mutex::new(None));

impl Cache {
    fn list(&self, look: fn() -> Vec<LocalInterface>) -> Vec<LocalInterface> {
        if let Some((_, list)) = self.0.lock().as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(5)) {
            return list.clone();
        }
        let list = look();
        *self.0.lock() = Some((Instant::now(), list.clone()));
        list
    }

    /// La interfaz con esa dirección, por la que acaba de llegar algo. Si no está en la lista, la lista es de cuando no había red.
    fn find(&self, address: Ipv4Addr, look: fn() -> Vec<LocalInterface>) -> Option<LocalInterface> {
        let find = || self.list(look).into_iter().find(|nic| nic.address == address);
        find().or_else(|| {
            self.clear();
            find()
        })
    }

    fn clear(&self) {
        *self.0.lock() = None;
    }
}

fn all_cached() -> Vec<LocalInterface> {
    CACHE.list(all)
}

pub fn interfaces_cached(exclude_virtual: bool) -> Vec<LocalInterface> {
    let mut list = all_cached();
    list.retain(|i| !(exclude_virtual && i.is_virtual));
    list
}

pub fn invalidate_cache() {
    CACHE.clear();
}

/// ¿La dirección local de una conexión entrante pertenece a una interfaz admitida?
pub fn is_eligible(local: Ipv4Addr, exclude_virtual: bool) -> bool {
    if local.is_loopback() {
        return is_only_here() || ALSO_HERE.load(Ordering::Relaxed);
    }
    CACHE.find(local, all).is_some_and(|nic| !(exclude_virtual && nic.is_virtual))
}

/// ¿Es una dirección de este mismo equipo? En los ensayos, los demás también están en 127.0.0.1.
pub fn is_own_address(ip: Ipv4Addr) -> bool {
    !is_only_here() && (ip.is_loopback() || all_cached().iter().any(|i| i.address == ip))
}

/// ¿Lo que manda ese equipo llega por una red que no se usa? Por ella nadie podría conectarse.
pub fn is_unused(other: Ipv4Addr, exclude_virtual: bool) -> bool {
    exclude_virtual && comes_through_virtual(&all_cached(), other)
}

fn comes_through_virtual(list: &[LocalInterface], other: Ipv4Addr) -> bool {
    let within = |is_virtual| list.iter().any(|i| i.is_virtual == is_virtual && i.contains(other));
    within(true) && !within(false)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn nic(name: &str, address: [u8; 4], is_virtual: bool) -> LocalInterface {
        LocalInterface { name: name.into(), address: address.into(), mask: [255, 255, 255, 0].into(), is_virtual }
    }

    #[test]
    fn al_volver_la_red_no_se_rechaza_a_quien_llama() {
        let (cache, back) = (Cache(Mutex::new(None)), || vec![nic("Wi-Fi", [192, 168, 1, 10], false)]);
        assert!(cache.list(Vec::new).is_empty(), "se miró mientras no había red");
        assert!(cache.list(back).is_empty(), "y eso vale unos segundos");
        assert!(cache.find([192, 168, 1, 10].into(), back).is_some());
        assert!(cache.find([192, 168, 1, 11].into(), back).is_none());
    }

    #[test]
    fn se_sabe_quien_llega_por_una_vpn() {
        let list = [nic("Wi-Fi", [192, 168, 1, 10], false), nic("Radmin VPN", [26, 5, 5, 1], true)];
        assert!(comes_through_virtual(&list, [26, 5, 5, 9].into()));
        assert!(!comes_through_virtual(&list, [192, 168, 1, 20].into()));
        // De una subred que no es de ninguna: llegó por un camino que no se conoce, y no se descarta.
        assert!(!comes_through_virtual(&list, [10, 0, 0, 5].into()));
        // La misma subred en las dos (la de una máquina virtual y la de verdad): puede ser la buena.
        let both = [nic("Ethernet", [192, 168, 56, 7], false), nic("VirtualBox", [192, 168, 56, 1], true)];
        assert!(!comes_through_virtual(&both, [192, 168, 56, 20].into()));
    }
}
