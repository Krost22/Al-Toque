//! Cliente HTTP mínimo para hablar con un servidor de Al Toque por TLS mutuo.

use std::collections::HashMap;
use std::net::SocketAddrV4;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http::{Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::client::conn::http1::{self, SendRequest};
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::time::timeout;

use crate::error::{ConnectFailure, Error, Result, codes};
use crate::protocol::{dial, tls};
use crate::security::{DeviceIdentity, keys};

const RESPONSE_TIMEOUT: Duration = Duration::from_secs(15);
/// La lista de un almacén con todos los archivos que caben en una descarga.
const MAX_JSON: usize = 64 << 20;
const MAX_IDLE: usize = 6;

/// A qué servidor se le habla: su dirección y el deviceId que tiene que corresponder a su clave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubAddr {
    pub id: String,
    pub addr: SocketAddrV4,
}

type Sender = SendRequest<Full<Bytes>>;

pub struct HubHttp {
    identity: DeviceIdentity,
    /// Conexiones abiertas que esperan otra petición.
    idle: Arc<Mutex<HashMap<String, Vec<Sender>>>>,
}

impl HubHttp {
    pub fn new(identity: DeviceIdentity) -> Self {
        Self { identity, idle: Arc::default() }
    }

    /// Manda la petición y devuelve la respuesta con el cuerpo por leer. Un código de error HTTP es un [`Error`].
    pub async fn send(&self, hub: &HubAddr, request: Request<Full<Bytes>>) -> Result<Response<Incoming>> {
        let mut request = request;
        // Una conexión en reposo puede haberse cerrado del otro lado: entonces la petición vuelve entera y se abre otra.
        while let Some(mut sender) = self.take_idle(&hub.id) {
            match timeout(RESPONSE_TIMEOUT, sender.try_send_request(request)).await.map_err(|_| Error::Timeout)? {
                Ok(response) => return self.finish(hub, sender, response),
                Err(mut error) => match error.take_message() {
                    Some(unsent) => request = unsent,
                    None => return Err(Error::Closed),
                },
            }
        }
        let mut sender = self.open(hub).await?;
        let response = timeout(RESPONSE_TIMEOUT, sender.send_request(request)).await.map_err(|_| Error::Timeout)?;
        self.finish(hub, sender, response.map_err(|_| Error::Closed)?)
    }

    fn take_idle(&self, id: &str) -> Option<Sender> {
        let mut idle = self.idle.lock();
        let list = idle.get_mut(id)?;
        std::iter::from_fn(|| list.pop()).find(Sender::is_ready)
    }

    /// Cuando se termine de leer la respuesta, la conexión queda libre para la siguiente petición.
    fn finish(&self, hub: &HubAddr, mut sender: Sender, response: Response<Incoming>) -> Result<Response<Incoming>> {
        let (idle, id) = (Arc::downgrade(&self.idle), hub.id.clone());
        tokio::spawn(async move {
            if sender.ready().await.is_ok()
                && let Some(idle) = idle.upgrade()
            {
                let mut idle = idle.lock();
                let list = idle.entry(id).or_default();
                if list.len() < MAX_IDLE {
                    list.push(sender);
                }
            }
        });
        match response.status() {
            status if status.is_success() => Ok(response),
            StatusCode::NOT_FOUND => Err(Error::code(codes::GONE)),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(Error::code(codes::POLICY)),
            StatusCode::TOO_MANY_REQUESTS => Err(Error::code(codes::RATE_LIMITED)),
            StatusCode::PAYLOAD_TOO_LARGE => Err(Error::code(codes::TOO_LARGE)),
            // Se pidió seguir desde más allá del final: ahora es más corto.
            StatusCode::RANGE_NOT_SATISFIABLE => Err(Error::code(codes::SOURCE_CHANGED)),
            status => Err(Error::with(codes::PROTOCOL, format!("el servidor respondió {status}"))),
        }
    }

    async fn open(&self, hub: &HubAddr) -> Result<Sender> {
        let id = hub.id.clone();
        let accept = Arc::new(move |key: &[u8]| keys::device_id(key) == id);
        let secured = dial(hub.addr.into(), &self.identity, tls::HUB_ALPN, accept).await?;
        let (sender, connection) =
            http1::handshake(TokioIo::new(secured.stream)).await.map_err(|_| Error::Connect(ConnectFailure::Rejected))?;
        tokio::spawn(connection);
        Ok(sender)
    }

    pub async fn get(&self, hub: &HubAddr, path: &str) -> Result<Response<Incoming>> {
        self.send(hub, request(Method::GET, path, None)?).await
    }

    pub async fn get_json<T: DeserializeOwned>(&self, hub: &HubAddr, path: &str) -> Result<T> {
        read_json(self.get(hub, path).await?).await
    }

    pub async fn post<B: Serialize>(&self, hub: &HubAddr, path: &str, body: &B) -> Result<Response<Incoming>> {
        let json = serde_json::to_vec(body).map_err(|e| Error::protocol(e.to_string()))?;
        self.send(hub, request(Method::POST, path, Some(json))?).await
    }

    pub async fn post_json<B: Serialize, T: DeserializeOwned>(&self, hub: &HubAddr, path: &str, body: &B) -> Result<T> {
        read_json(self.post(hub, path, body).await?).await
    }
}

fn request(method: Method, path: &str, json: Option<Vec<u8>>) -> Result<Request<Full<Bytes>>> {
    let mut builder = Request::builder().method(method).uri(path).header(header::HOST, "altoque");
    if json.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    builder.body(Full::from(json.unwrap_or_default())).map_err(|e| Error::protocol(e.to_string()))
}

async fn read_json<T: DeserializeOwned>(response: Response<Incoming>) -> Result<T> {
    let mut body = response.into_body();
    let mut json = Vec::new();
    // El plazo es por trozo: una lista larga por una red lenta tarda, pero va llegando.
    while let Some(chunk) = next_chunk(&mut body, RESPONSE_TIMEOUT).await? {
        if json.len() + chunk.len() > MAX_JSON {
            return Err(Error::code(codes::TOO_LARGE));
        }
        json.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&json).map_err(|e| Error::protocol(e.to_string()))
}

/// El siguiente trozo del cuerpo; `None` al terminar.
pub async fn next_chunk(body: &mut Incoming, limit: Duration) -> Result<Option<Bytes>> {
    loop {
        match timeout(limit, body.frame()).await.map_err(|_| Error::Timeout)? {
            None => return Ok(None),
            Some(Err(_)) => return Err(Error::Closed),
            Some(Ok(frame)) => {
                if let Ok(data) = frame.into_data() {
                    return Ok(Some(data));
                }
            }
        }
    }
}

/// Avisos del servidor: líneas `data: {json}`. Las demás líneas (señales de vida) se ignoran.
pub struct EventStream {
    body: Incoming,
    buffer: Vec<u8>,
}

impl EventStream {
    pub fn new(response: Response<Incoming>) -> Self {
        Self { body: response.into_body(), buffer: Vec::new() }
    }

    /// Como `next`, pero se lleva el flujo y lo devuelve: la espera sobrevive aunque se atiendan otras cosas.
    pub async fn pull<T: DeserializeOwned>(mut self, limit: Duration) -> (Self, Result<T>) {
        let event = self.next(limit).await;
        (self, event)
    }

    async fn next<T: DeserializeOwned>(&mut self, limit: Duration) -> Result<T> {
        loop {
            while let Some(end) = self.buffer.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.buffer.drain(..=end).collect();
                if let Some(event) = line.strip_prefix(b"data:").and_then(|json| serde_json::from_slice(json).ok()) {
                    return Ok(event);
                }
            }
            let chunk = next_chunk(&mut self.body, limit).await?.ok_or(Error::Closed)?;
            if self.buffer.len() + chunk.len() > 1 << 20 {
                return Err(Error::protocol("aviso demasiado largo"));
            }
            self.buffer.extend_from_slice(&chunk);
        }
    }
}
