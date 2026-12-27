//! Conexión TLS mutua con otro equipo. Su identidad sale del certificado del canal.

use std::net::{Shutdown, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::Serialize;
use socket2::{SockRef, TcpKeepalive};
use tokio::io::{ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio::time::timeout;
use tokio_rustls::{TlsAcceptor, TlsConnector, TlsStream};

use super::frames::{self, Frame, FrameReader, FrameType, FrameWriter, HEADER_SIZE};
use super::messages::{Hello, caps};
use super::tls::{self, AcceptKey};
use crate::error::{ConnectFailure, Error, Result};
use crate::security::{DeviceIdentity, keys, sha256};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);

/// Lo que queda tras el apretón de manos, antes de saber qué protocolo se habla encima.
pub struct Secured {
    pub stream: TlsStream<TcpStream>,
    pub remote_key: Vec<u8>,
    pub alpn: Vec<u8>,
}

/// Abre una conexión y comprueba la clave del otro lado con `accept`.
pub async fn dial(addr: SocketAddr, identity: &DeviceIdentity, alpn: &[u8], accept: AcceptKey) -> Result<Secured> {
    let unreachable = || Error::Connect(ConnectFailure::Unreachable);
    let Ok(Ok(tcp)) = timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await else { return Err(unreachable()) };
    configure(&tcp);
    let rejected = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = rejected.clone();
    let (config, seen) = tls::client(
        identity,
        alpn,
        Arc::new(move |key| {
            let ok = accept(key);
            flag.store(!ok, std::sync::atomic::Ordering::Relaxed);
            ok
        }),
    );
    let handshake = timeout(HANDSHAKE_TIMEOUT, TlsConnector::from(config).connect(tls::server_name(), tcp)).await;
    match (handshake, seen.take()) {
        (Ok(Ok(stream)), Some(remote_key)) if stream.get_ref().1.alpn_protocol() == Some(alpn) => {
            Ok(Secured { stream: stream.into(), remote_key, alpn: alpn.to_vec() })
        }
        _ if rejected.load(std::sync::atomic::Ordering::Relaxed) => Err(Error::Connect(ConnectFailure::IdentityMismatch)),
        // El sistema aceptó la conexión, pero la app no contesta: un teléfono que la tiene dormida, por ejemplo.
        (Err(_), _) => Err(unreachable()),
        _ => Err(Error::Connect(ConnectFailure::Rejected)),
    }
}

/// Completa el lado servidor. Si `accept` rechaza la clave, el apretón de manos se corta sin revelar nada.
pub async fn receive(tcp: TcpStream, identity: &DeviceIdentity, alpn: &[&[u8]], accept: AcceptKey) -> Option<Secured> {
    configure(&tcp);
    let (config, seen) = tls::server(identity, alpn, accept);
    let stream = timeout(HANDSHAKE_TIMEOUT, TlsAcceptor::from(config).accept(tcp)).await.ok()?.ok()?;
    let negotiated = stream.get_ref().1.alpn_protocol()?.to_vec();
    Some(Secured { stream: stream.into(), remote_key: seen.take()?, alpn: negotiated })
}

/// Sin esperas para juntar datos, y con señales de vida para notar los cortes.
pub fn configure(tcp: &TcpStream) {
    let _ = tcp.set_nodelay(true);
    let keepalive = TcpKeepalive::new().with_time(Duration::from_secs(15)).with_interval(Duration::from_secs(5));
    #[cfg(not(windows))]
    let keepalive = keepalive.with_retries(3);
    let _ = SockRef::from(tcp).set_tcp_keepalive(&keepalive);
}

pub struct PeerConnection {
    pub remote_key: Vec<u8>,
    pub remote_id: String,
    pub remote_fingerprint: [u8; 32],
    pub remote_addr: SocketAddr,
    /// La abrió este equipo: `remote_addr` es donde escucha el otro.
    pub dialed: bool,
    /// El otro lado llama si se le pide por esta conexión: lo dijo al saludar.
    pub calls_back: AtomicBool,
    pub reader: Mutex<FrameReader<ReadHalf<TlsStream<TcpStream>>>>,
    pub writer: Mutex<FrameWriter<WriteHalf<TlsStream<TcpStream>>>>,
    /// El mismo socket, para cortarlo desde cualquier tarea.
    socket: socket2::Socket,
}

impl PeerConnection {
    pub async fn connect(addr: SocketAddr, identity: &DeviceIdentity, accept: AcceptKey) -> Result<Self> {
        Ok(Self { dialed: true, ..Self::new(dial(addr, identity, tls::PEER_ALPN, accept).await?)? })
    }

    pub fn new(secured: Secured) -> Result<Self> {
        let tcp = secured.stream.get_ref().0;
        let remote_addr = tcp.peer_addr()?;
        let socket = SockRef::from(tcp).try_clone()?;
        let (reader, writer) = tokio::io::split(secured.stream);
        Ok(Self {
            remote_id: keys::device_id(&secured.remote_key),
            remote_fingerprint: sha256(&secured.remote_key),
            remote_key: secured.remote_key,
            remote_addr,
            dialed: false,
            calls_back: AtomicBool::new(false),
            reader: Mutex::new(FrameReader::new(reader)),
            writer: Mutex::new(FrameWriter(writer)),
            socket,
        })
    }

    /// Dónde devolverle la llamada a quien marcó. Hace falta en las redes que no dejan pasar los anuncios.
    pub fn listens_at(&self, hello: &Hello) -> Option<SocketAddrV4> {
        self.at_port(caps::port_of(&hello.caps)?)
    }

    /// Ese puerto en el equipo del otro lado.
    pub fn at_port(&self, port: u16) -> Option<SocketAddrV4> {
        match self.remote_addr {
            SocketAddr::V4(addr) => Some(SocketAddrV4::new(*addr.ip(), port)),
            SocketAddr::V6(_) => None,
        }
    }

    pub async fn send<T: Serialize>(&self, kind: FrameType, message: &T) -> Result<()> {
        self.writer.lock().await.send(kind, message).await
    }

    /// Tramas ya codificadas.
    pub async fn send_encoded(&self, frames: &[u8]) -> Result<()> {
        let mut writer = self.writer.lock().await;
        writer.write(frames).await?;
        writer.flush().await
    }

    /// Una trama que no lleva un mensaje, sino bytes.
    pub async fn send_bytes(&self, kind: FrameType, bytes: &[u8]) -> Result<()> {
        let mut frame = [&[0; HEADER_SIZE], bytes].concat();
        frames::seal(&mut frame, 0, kind)?;
        self.send_encoded(&frame).await
    }

    /// Envía sin que importe si llega: avisos justo antes de cerrar.
    pub async fn try_send<T: Serialize>(&self, kind: FrameType, message: &T) {
        let _ = timeout(Duration::from_secs(2), self.send(kind, message)).await;
    }

    pub async fn read_or_end(&self, limit: Duration) -> Result<Option<Frame>> {
        self.reader.lock().await.read_or_end(limit).await
    }

    pub async fn read(&self, limit: Duration) -> Result<Frame> {
        self.reader.lock().await.read(limit).await
    }

    pub async fn expect(&self, limit: Duration, allowed: &[FrameType]) -> Result<Frame> {
        self.reader.lock().await.expect(limit, allowed).await
    }

    /// Corta en el acto: las lecturas y escrituras en curso terminan con error.
    pub fn abort(&self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }

    /// Cierra con aviso, para que el otro lado sepa que no fue un corte.
    pub async fn close(&self) {
        use tokio::io::AsyncWriteExt;
        let _ = timeout(Duration::from_secs(1), async { self.writer.lock().await.0.shutdown().await }).await;
    }
}
