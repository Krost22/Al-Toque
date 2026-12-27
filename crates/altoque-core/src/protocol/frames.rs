//! Tramas sobre un flujo TLS: `[u32 longitud][u8 tipo][contenido]`, con límites estrictos por tipo.

use std::io;
use std::time::Duration;

use serde::{Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::{Error, Result, codes};
use crate::portraits;

pub const HEADER_SIZE: usize = 5;
pub const MAX_CHUNK: usize = 1 << 20;
const MAX_CONTROL: usize = 1 << 20;
/// La de un envío con todos los archivos que se admiten, con nombres largos.
const MAX_OFFER: usize = 64 << 20;
/// Un permiso por archivo.
const MAX_DECISION: usize = 16 << 20;
/// Lo que admiten las versiones sin [`MANY`](super::messages::caps::MANY), y lo que se le lee a quien no es compañero.
pub const COMMON_OFFER: usize = 16 << 20;
/// Una trama grande tiene, además de su plazo, lo que tarda en llegar por la red más lenta que se espera (bytes por segundo).
const SLOWEST: usize = 128 << 10;

/// Tipo de trama. Cualquier valor desconocido cierra la conexión.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FrameType {
    Hello = 1,
    Offer = 2,
    Decision = 3,
    StreamOpen = 4,
    Chunk = 5,
    FileEnd = 7,
    FileResult = 8,
    /// Solo hacia quien anuncia `queue`.
    Queued = 9,
    Cancel = 11,
    Error = 12,
    Bye = 13,
    PairCommit = 20,
    PairNonce = 21,
    PairReveal = 22,
    PairConfirm = 23,
    // Enlace permanente entre compañeros de confianza (chats).
    ChatSync = 30,
    ChatMessage = 31,
    ChatAck = 32,
    Ping = 33,
    Pong = 34,
    // Fotos de perfil, solo hacia quien anuncia `portrait`.
    PortraitIs = 35,
    PortraitAsk = 36,
    Portrait = 37,
    /// Solo hacia quien anuncia `callback`.
    CallMe = 38,
}

impl FrameType {
    const ALL: [Self; 24] = [
        Self::Hello,
        Self::Offer,
        Self::Decision,
        Self::StreamOpen,
        Self::Chunk,
        Self::FileEnd,
        Self::FileResult,
        Self::Queued,
        Self::Cancel,
        Self::Error,
        Self::Bye,
        Self::PairCommit,
        Self::PairNonce,
        Self::PairReveal,
        Self::PairConfirm,
        Self::ChatSync,
        Self::ChatMessage,
        Self::ChatAck,
        Self::Ping,
        Self::Pong,
        Self::PortraitIs,
        Self::PortraitAsk,
        Self::Portrait,
        Self::CallMe,
    ];

    fn from_byte(byte: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|t| *t as u8 == byte)
    }

    fn max_payload(self) -> usize {
        match self {
            Self::Offer => MAX_OFFER,
            Self::Decision => MAX_DECISION,
            Self::Chunk => MAX_CHUNK,
            Self::Portrait => portraits::MAX_BYTES,
            _ => MAX_CONTROL,
        }
    }
}

#[derive(Debug)]
pub struct Frame {
    pub kind: FrameType,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn parse<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_slice(&self.payload).map_err(|e| Error::protocol(format!("{:?}: JSON inválido ({e})", self.kind)))
    }
}

pub struct FrameReader<R> {
    from: R,
    max_offer: usize,
}

impl<R: AsyncRead + Unpin> FrameReader<R> {
    pub fn new(from: R) -> Self {
        Self { from, max_offer: COMMON_OFFER }
    }

    /// De un compañero se lee una oferta de las más grandes. La de cualquier otro ocuparía demasiada memoria para nada.
    pub fn allow_huge_offers(&mut self) {
        self.max_offer = MAX_OFFER;
    }

    /// Lee la siguiente trama en `payload` (que se reutiliza); `None` si el otro lado cerró limpiamente entre tramas.
    pub async fn read_into(&mut self, payload: &mut Vec<u8>, timeout: Duration) -> Result<Option<FrameType>> {
        payload.clear();
        let mut header = [0u8; HEADER_SIZE];
        let starting = async {
            let first = self.from.read(&mut header).await?;
            if first > 0 {
                self.from.read_exact(&mut header[first..]).await?;
            }
            io::Result::Ok(first > 0)
        };
        if !tokio::time::timeout(timeout, starting).await.map_err(|_| Error::Timeout)?.map_err(|_| Error::Closed)? {
            return Ok(None);
        }
        let kind = FrameType::from_byte(header[4])
            .ok_or_else(|| Error::protocol(format!("tipo de trama desconocido: {}", header[4])))?;
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let most = if kind == FrameType::Offer { self.max_offer } else { kind.max_payload() };
        if length > most {
            return Err(Error::protocol(format!("{kind:?}: trama demasiado grande ({length} bytes)")));
        }
        payload.reserve(length);
        let patience = timeout.saturating_add(Duration::from_secs((length / SLOWEST) as u64));
        let mut body = (&mut self.from).take(length as u64);
        let got = tokio::time::timeout(patience, body.read_to_end(payload)).await.map_err(|_| Error::Timeout)?;
        let got = got.map_err(|_| Error::Closed)?;
        if got < length { Err(Error::Closed) } else { Ok(Some(kind)) }
    }

    pub async fn read_or_end(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        let mut payload = Vec::new();
        Ok(self.read_into(&mut payload, timeout).await?.map(|kind| Frame { kind, payload }))
    }

    pub async fn read(&mut self, timeout: Duration) -> Result<Frame> {
        self.read_or_end(timeout).await?.ok_or(Error::Closed)
    }

    /// Lee una trama que debe ser de uno de los tipos permitidos; cualquier otro es una violación.
    pub async fn expect(&mut self, timeout: Duration, allowed: &[FrameType]) -> Result<Frame> {
        let frame = self.read(timeout).await?;
        if allowed.contains(&frame.kind) {
            Ok(frame)
        } else {
            Err(Error::protocol(format!("mensaje inesperado: {:?}", frame.kind)))
        }
    }
}

/// Añade una trama completa a `buffer`: varias se pueden juntar en una sola escritura.
pub fn encode<T: Serialize>(buffer: &mut Vec<u8>, kind: FrameType, message: &T) -> Result<()> {
    let start = buffer.len();
    buffer.extend([0; HEADER_SIZE]);
    serde_json::to_writer(&mut *buffer, message).map_err(|e| Error::protocol(e.to_string()))?;
    seal(buffer, start, kind)
}

/// Escribe el encabezado de la trama que empieza en `start` y llega hasta el final de `buffer`.
pub fn seal(buffer: &mut [u8], start: usize, kind: FrameType) -> Result<()> {
    let length = buffer.len() - start - HEADER_SIZE;
    if length > kind.max_payload() {
        return Err(Error::code(codes::TOO_LARGE));
    }
    buffer[start..start + 4].copy_from_slice(&(length as u32).to_be_bytes());
    buffer[start + 4] = kind as u8;
    Ok(())
}

pub struct FrameWriter<W>(pub W);

impl<W: AsyncWrite + Unpin> FrameWriter<W> {
    pub async fn send<T: Serialize>(&mut self, kind: FrameType, message: &T) -> Result<()> {
        let mut buffer = Vec::new();
        encode(&mut buffer, kind, message)?;
        self.write(&buffer).await?;
        self.flush().await
    }

    /// Tramas ya codificadas. No espera a que salgan: eso lo hace `flush`.
    pub async fn write(&mut self, frames: &[u8]) -> Result<()> {
        self.0.write_all(frames).await.map_err(|_| Error::Closed)
    }

    pub async fn flush(&mut self) -> Result<()> {
        self.0.flush().await.map_err(|_| Error::Closed)
    }
}
