//! Escucha TCP: acepta conexiones, completa el TLS mutuo y entrega cada una a quien corresponda.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;

use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use super::connection::{Secured, receive};
use super::tls::AcceptKey;
use crate::discovery::network;
use crate::log;
use crate::security::DeviceIdentity;

/// Los enlaces de chat ocupan una conexión por compañero en línea.
const MAX_CONNECTIONS: usize = 96;

pub type Handler = Arc<dyn Fn(Secured) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

pub struct ListenerConfig {
    pub identity: DeviceIdentity,
    pub alpn: Vec<&'static [u8]>,
    /// Política durante el apretón de manos: si no pasa, se corta sin revelar nada.
    pub allow_key: AcceptKey,
    /// ¿La dirección local pertenece a una interfaz admitida?
    pub allow_local: Arc<dyn Fn(Ipv4Addr) -> bool + Send + Sync>,
    pub handler: Handler,
}

pub struct Listener {
    pub port: u16,
    stop: CancellationToken,
}

impl Listener {
    /// Escucha en el puerto preferido o, si está ocupado, en uno libre.
    pub fn start(preferred: u16, config: ListenerConfig) -> io::Result<Self> {
        let candidates = [preferred, preferred.saturating_add(1), preferred.saturating_add(2), 0];
        let listener = candidates
            .iter()
            .find_map(|port| bind(network::listen_address().into(), *port).ok())
            .ok_or_else(|| io::Error::other("no hay puerto TCP disponible"))?;
        let port = listener.local_addr()?.port();
        let stop = CancellationToken::new();
        tokio::spawn(stop.clone().run_until_cancelled_owned(accept_loop(listener, Arc::new(config))));
        log::write(format!("Escuchando en el puerto {port}."));
        Ok(Self { port, stop })
    }
}

impl Drop for Listener {
    /// Deja de aceptar conexiones nuevas; las que están en curso siguen.
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

/// Con `::` atiende IPv6 e IPv4 a la vez.
pub fn bind(ip: IpAddr, port: u16) -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::for_address((ip, port).into()), Type::STREAM, Some(Protocol::TCP))?;
    if ip.is_ipv6() {
        socket.set_only_v6(false)?;
    }
    #[cfg(windows)]
    exclusive(&socket)?;
    #[cfg(not(windows))]
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&SocketAddr::from((ip, port)).into())?;
    socket.listen(128)?;
    TcpListener::from_std(socket.into())
}

/// Que otro programa no pueda escuchar en el mismo puerto y quedarse con las conexiones.
#[cfg(windows)]
fn exclusive(socket: &Socket) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{SO_EXCLUSIVEADDRUSE, SOL_SOCKET, setsockopt};
    let on = 1i32;
    // SAFETY: el valor es un entero de 4 bytes que vive durante la llamada, con su tamaño exacto.
    let result = unsafe { setsockopt(socket.as_raw_socket() as _, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, (&raw const on).cast(), 4) };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

async fn accept_loop(listener: TcpListener, config: Arc<ListenerConfig>) {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let Ok((tcp, from)) = listener.accept().await else {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            continue;
        };
        let Ok(slot) = slots.clone().try_acquire_owned() else { continue };
        let config = config.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let local = tcp.local_addr().map(|a| a.ip());
            if !matches!(local, Ok(IpAddr::V4(ip)) if (config.allow_local)(ip)) {
                return log::write(format!("Conexión de {} descartada: llegó por una VPN o una red virtual.", from.ip()));
            }
            if let Some(secured) = receive(tcp, &config.identity, &config.alpn, config.allow_key.clone()).await {
                (config.handler)(secured).await;
            }
        });
    }
}
