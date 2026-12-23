//! Descubrimiento por UDP multicast (239.255.0.0/16, TTL 1) con broadcast dirigido a la subred como respaldo.
//!
//! Anuncia al iniciar, al cambiar de red y cada 30 a 60 s; responde consultas con un retardo aleatorio.

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rand::RngExt;
use socket2::{Domain, Protocol, SockRef, Socket, Type};
use tokio::net::UdpSocket;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::network;
use super::packet::{MAX_BYTES, Packet, PacketType};
use crate::{info, log};

const RATE_WINDOW: Duration = Duration::from_secs(10);
const RATE_MAX: u32 = 30;
const DUPLICATE_WINDOW: Duration = Duration::from_secs(5);

/// Lo que este equipo anuncia.
#[derive(Debug, Clone, Default)]
pub struct Advert {
    pub port: u16,
    pub alias: Option<String>,
    pub avatar: Option<String>,
    pub busy: bool,
    pub pairing: bool,
    pub caps: Vec<String>,
}

/// Pista recibida por UDP. No prueba nada: la identidad se verifica después con TLS.
#[derive(Debug, Clone)]
pub struct Hint {
    pub device_id: String,
    pub addr: SocketAddrV4,
    pub alias: Option<String>,
    pub os: Option<String>,
    pub avatar: Option<String>,
    pub busy: bool,
    pub pairing: bool,
    pub caps: Vec<String>,
}

pub trait DiscoveryHandler: Send + Sync + 'static {
    /// `None` = invisible.
    fn advert(&self) -> Option<Advert>;
    fn exclude_virtual(&self) -> bool;
    fn on_hint(&self, hint: Hint);
    fn on_bye(&self, device_id: &str);
}

struct Inner {
    own_id: String,
    port: u16,
    handler: Arc<dyn DiscoveryHandler>,
    socket: UdpSocket,
    /// También se pregunta desde un puerto propio. En el de siempre puede haber otro programa de este mismo equipo (el
    /// servidor de la red y la app), y lo que va dirigido al equipo le llega a uno solo: en Windows, al que abrió primero.
    asking: Option<UdpSocket>,
    joined: Mutex<HashSet<Ipv4Addr>>,
    announce: Notify,
    stop: CancellationToken,
}

pub struct DiscoveryService(Arc<Inner>);

impl DiscoveryService {
    /// Hay que llamarlo dentro del runtime de tokio.
    pub fn start(own_id: &str, port: u16, handler: Arc<dyn DiscoveryHandler>) -> io::Result<Self> {
        let inner = Arc::new(Inner {
            own_id: own_id.to_owned(),
            port,
            handler,
            socket: open_socket(port)?,
            asking: open_socket(0).ok(),
            joined: Mutex::default(),
            announce: Notify::new(),
            stop: CancellationToken::new(),
        });
        inner.join_groups();
        tokio::spawn(receive_loop(inner.clone(), |inner| Some(&inner.socket)));
        tokio::spawn(receive_loop(inner.clone(), |inner| inner.asking.as_ref()));
        tokio::spawn(announce_loop(inner.clone()));
        Ok(Self(inner))
    }

    /// Anuncia en breve (agrupa varias peticiones seguidas).
    pub fn announce_soon(&self) {
        self.0.announce.notify_one();
    }

    /// Pregunta quién está, para no esperar al siguiente anuncio.
    pub fn query(&self) {
        self.0.send(PacketType::Query, None);
    }

    /// Avisa que este equipo deja de estar visible.
    pub fn say_goodbye(&self) {
        self.0.send(PacketType::Bye, None);
    }

    pub fn network_changed(&self) {
        network::invalidate_cache();
        self.0.join_groups();
        self.announce_soon();
    }

    pub fn stop(&self) {
        if !self.0.stop.is_cancelled() {
            if self.0.handler.advert().is_some() {
                self.say_goodbye();
            }
            self.0.stop.cancel();
        }
    }
}

impl Drop for DiscoveryService {
    fn drop(&mut self) {
        self.stop();
    }
}

fn open_socket(port: u16) -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(all(unix, not(target_os = "solaris")))]
    let _ = socket.set_reuse_port(true);
    socket.set_broadcast(true)?;
    socket.set_multicast_loop_v4(true)?;
    socket.set_multicast_ttl_v4(1)?;
    socket.set_nonblocking(true)?;
    // Fuera de Windows, atado a 127.0.0.1 no le llegaría lo que va al grupo: escucha en todas y `receive_loop` descarta lo
    // que venga de otro equipo.
    let address = if cfg!(windows) { network::listen_address() } else { Ipv4Addr::UNSPECIFIED };
    socket.bind(&SocketAddr::from((address, port)).into())?;
    UdpSocket::from_std(socket.into())
}

impl Inner {
    fn join_groups(&self) {
        let current: HashSet<_> = network::interfaces(self.handler.exclude_virtual()).into_iter().map(|i| i.address).collect();
        let mut joined = self.joined.lock();
        joined.retain(|gone| {
            let keep = current.contains(gone);
            if !keep {
                let _ = self.socket.leave_multicast_v4(info::MULTICAST_GROUP, *gone);
            }
            keep
        });
        for address in current {
            if !joined.contains(&address) {
                match self.socket.join_multicast_v4(info::MULTICAST_GROUP, address) {
                    Ok(()) => drop(joined.insert(address)),
                    Err(e) => log::write(format!("No se pudo unir al grupo multicast en {address}: {e}")),
                }
            }
        }
    }

    fn send(&self, t: PacketType, unicast: Option<SocketAddrV4>) {
        let mut packet = Packet::new(t, &self.own_id);
        if matches!(t, PacketType::Announce | PacketType::Reply) {
            let Some(advert) = self.handler.advert() else { return };
            packet.port = advert.port.into();
            packet.os = advert.alias.is_some().then(|| info::os_name().to_owned());
            packet.av = advert.avatar.filter(|_| advert.alias.is_some());
            packet.alias = advert.alias;
            packet.busy = advert.busy;
            packet.pairing = advert.pairing;
            packet.caps = Some(advert.caps);
        }
        if let Some(to) = unicast {
            let _ = self.socket.try_send_to(&packet.to_bytes(), to.into());
            return;
        }
        self.send_to_all(&self.socket, &packet);
        if let (PacketType::Query, Some(asking)) = (t, &self.asking) {
            // Es otra pregunta: con el mismo número la tomarían por repetida.
            self.send_to_all(asking, &Packet::new(t, &self.own_id));
        }
    }

    fn send_to_all(&self, socket: &UdpSocket, packet: &Packet) {
        let bytes = packet.to_bytes();
        for nic in network::interfaces_cached(self.handler.exclude_virtual()) {
            if SockRef::from(socket).set_multicast_if_v4(&nic.address).is_ok() {
                let _ = socket.try_send_to(&bytes, (info::MULTICAST_GROUP, self.port).into());
            }
            let _ = socket.try_send_to(&bytes, (nic.broadcast(), self.port).into());
        }
    }
}

async fn announce_loop(inner: Arc<Inner>) {
    let announce = async {
        // Recién abiertos, el sistema todavía no avisó que se puede enviar por ellos y lo primero se perdería sin decirlo. La
        // pregunta no se repite: los demás tardarían hasta un minuto en aparecer.
        for socket in [Some(&inner.socket), inner.asking.as_ref()].into_iter().flatten() {
            let _ = socket.writable().await;
        }
        // Ráfaga inicial para sobrevivir a pérdidas de paquetes.
        inner.send(PacketType::Announce, None);
        inner.send(PacketType::Query, None);
        for wait in [1500, 2500] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            inner.send(PacketType::Announce, None);
        }
        loop {
            let wait = Duration::from_millis(rand::rng().random_range(30_000..60_000));
            if tokio::time::timeout(wait, inner.announce.notified()).await.is_ok() {
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            inner.send(PacketType::Announce, None);
        }
    };
    inner.stop.run_until_cancelled(announce).await;
}

/// Ignora ráfagas de una misma fuente y paquetes repetidos (llegan por multicast y por broadcast).
#[derive(Default)]
struct Filter {
    rate: HashMap<Ipv4Addr, (Instant, u32)>,
    recent: HashMap<String, Instant>,
}

impl Filter {
    fn allows_from(&mut self, source: Ipv4Addr) -> bool {
        if self.rate.len() > 2048 {
            self.rate.clear();
        }
        let entry = self.rate.entry(source).or_insert((Instant::now(), 0));
        if entry.0.elapsed() > RATE_WINDOW {
            *entry = (Instant::now(), 0);
        }
        entry.1 += 1;
        // En un ensayo todas las copias comparten dirección.
        entry.1 <= if network::is_only_here() { 20 * RATE_MAX } else { RATE_MAX }
    }

    fn is_new(&mut self, packet: &Packet) -> bool {
        if self.recent.len() > 512 {
            self.recent.retain(|_, seen| seen.elapsed() < DUPLICATE_WINDOW);
            if self.recent.len() > 512 {
                self.recent.clear();
            }
        }
        self.recent
            .insert(format!("{}:{}", packet.id, packet.n), Instant::now())
            .is_none_or(|seen| seen.elapsed() >= DUPLICATE_WINDOW)
    }
}

async fn receive_loop(inner: Arc<Inner>, socket: fn(&Inner) -> Option<&UdpSocket>) {
    let Some(socket) = socket(&inner) else { return };
    let receive = async {
        let mut buffer = [0u8; 2048];
        let mut filter = Filter::default();
        loop {
            let (length, from) = match socket.recv_from(&mut buffer).await {
                Ok(received) => received,
                // En Windows, un "puerto inalcanzable" de un envío anterior aparece aquí; se sigue leyendo.
                Err(e) => {
                    if e.kind() != io::ErrorKind::ConnectionReset {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                    continue;
                }
            };
            let IpAddr::V4(source) = from.ip() else { continue };
            let foreign = network::is_only_here() && !source.is_loopback();
            if foreign || length > MAX_BYTES || !filter.allows_from(source) {
                continue;
            }
            // Contestar por una VPN que no se usa sería aparecer para nada, y apuntar a quien se ve por ella, no poder conectarse.
            // Se mira antes de descartar repetidos: el mismo paquete puede llegar también por la red buena.
            if network::is_unused(source, inner.handler.exclude_virtual()) {
                continue;
            }
            let Some(packet) = Packet::parse(&buffer[..length]).filter(|p| p.id != inner.own_id && filter.is_new(p)) else {
                continue;
            };
            handle(&inner, packet, SocketAddrV4::new(source, from.port()));
        }
    };
    inner.stop.run_until_cancelled(receive).await;
}

fn handle(inner: &Arc<Inner>, packet: Packet, from: SocketAddrV4) {
    match packet.t {
        PacketType::Query => {
            let inner = inner.clone();
            let delay = Duration::from_millis(rand::rng().random_range(0..100));
            tokio::spawn(async move {
                tokio::time::sleep(delay).await;
                inner.send(PacketType::Reply, Some(from));
            });
        }
        PacketType::Bye => inner.handler.on_bye(&packet.id),
        PacketType::Announce | PacketType::Reply => inner.handler.on_hint(Hint {
            device_id: packet.id,
            addr: SocketAddrV4::new(*from.ip(), packet.port as u16),
            alias: packet.alias,
            os: packet.os,
            avatar: packet.av,
            busy: packet.busy,
            pairing: packet.pairing,
            caps: packet.caps.unwrap_or_default(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Hidden;

    impl DiscoveryHandler for Hidden {
        fn advert(&self) -> Option<Advert> {
            None
        }
        fn exclude_virtual(&self) -> bool {
            true
        }
        fn on_hint(&self, _: Hint) {}
        fn on_bye(&self, _: &str) {}
    }

    /// La primera pregunta sale una sola vez: si se pierde, los demás no aparecen hasta que vuelvan a anunciarse. Con un solo
    /// hilo, al mandarla el sistema todavía no avisó que el socket está listo.
    #[tokio::test]
    async fn al_abrir_se_pregunta_quien_esta() {
        network::stay_here();
        let port = 47_900 + u16::from(rand::random::<u8>());
        let listening = open_socket(port).unwrap();
        for nic in network::interfaces(true) {
            listening.join_multicast_v4(info::MULTICAST_GROUP, nic.address).unwrap();
        }
        let _service = DiscoveryService::start(&"a".repeat(26), port, Arc::new(Hidden)).unwrap();
        let mut asked = HashSet::new();
        let mut buffer = [0u8; 2048];
        // Una por el puerto de siempre y otra por el propio.
        let both = async {
            while asked.len() < 2 {
                let (length, from) = listening.recv_from(&mut buffer).await.unwrap();
                if Packet::parse(&buffer[..length]).is_some_and(|p| p.t == PacketType::Query) {
                    asked.insert(from.port());
                }
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(3), both).await;
        assert_eq!(asked.len(), 2, "se preguntó desde {asked:?}");
    }
}
