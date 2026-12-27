//! Todo entra por un solo puerto. El primer byte dice si la conexión viene cifrada, y lo que pide el apretón de manos dice si
//! es un equipo con Al Toque (TLS mutuo: su clave es su identidad) o un navegador.

pub mod admin;
pub mod assets;
pub mod auth;
pub mod browse;
mod peers;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use altoque_core::discovery::network;
use altoque_core::error::codes;
use altoque_core::hub::api;
use altoque_core::protocol::messages::{ErrorMessage, Hello, caps, purposes};
use altoque_core::protocol::{FrameType, PeerConnection, Secured, configure, tls};
use altoque_core::security::keys;
use altoque_core::{info, log};
use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use http::{HeaderMap, HeaderValue, StatusCode, header};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::timeout;
use tokio_rustls::LazyConfigAcceptor;
use tokio_rustls::rustls::server::Acceptor;
use tower::ServiceExt;

use crate::Hub;
use crate::failure::Failure;

const HANDSHAKE: Duration = Duration::from_secs(10);
const MAX_CONNECTIONS: usize = 4096;
/// Hasta este tamaño, una petición se recibe entera antes de decidir nada.
const SMALL: usize = 64 << 10;
/// Primer byte de una conexión TLS.
const TLS_HANDSHAKE: u8 = 0x16;

/// Quién llama.
#[derive(Debug, Clone)]
pub enum Caller {
    Device { id: String, ip: IpAddr },
    Browser { ip: IpAddr, secure: bool },
}

pub fn router(hub: Arc<Hub>) -> Router {
    Router::new()
        .route(api::PATH_HUB, get(browse::hub))
        .route(api::PATH_EVENTS, get(browse::events))
        .route("/api/stores/{id}/items", get(browse::items))
        .route("/api/stores/{id}/select", post(browse::select))
        .route("/api/stores/{id}/raw/{*path}", get(browse::raw))
        .route("/api/stores/{id}/thumb/{*path}", get(browse::thumb))
        .route("/api/stores/{id}/zip", post(browse::zip))
        .route(api::PATH_JOIN, post(peers::join))
        .route(api::PATH_JOIN_REVEAL, post(peers::reveal))
        .route(api::PATH_LEAVE, post(peers::leave))
        .route(api::PATH_PROFILE, post(peers::profile))
        .route(api::PATH_ACTIVITY, post(peers::activity).layer(DefaultBodyLimit::max(8 << 20)))
        .route("/api/updates/{name}", get(crate::updates::serve))
        .nest("/api/admin", admin::router().route("/log", get(admin::log_file)))
        .fallback(assets::serve)
        .layer(from_fn_with_state(hub.clone(), guard))
        .with_state(hub)
}

/// En qué idioma se le escribe a quien pregunta, con el mismo criterio que la página.
fn reads_spanish(headers: &HeaderMap) -> bool {
    headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()).is_none_or(|l| l.trim().to_lowercase().starts_with("es"))
}

fn length_of(headers: &HeaderMap) -> Option<u64> {
    headers.get(header::CONTENT_LENGTH)?.to_str().ok()?.parse().ok()
}

/// Si se contesta que no con el cuerpo todavía en camino, la conexión se corta y quien pregunta no llega a leer el motivo. Lo
/// pequeño se espera; lo grande pregunta antes de mandarse (`admin::check_upload`).
async fn settle(request: Request) -> Option<Request> {
    if !length_of(request.headers()).is_some_and(|length| (1..=SMALL as u64).contains(&length)) {
        return Some(request);
    }
    let (parts, body) = request.into_parts();
    let body = timeout(HANDSHAKE, axum::body::to_bytes(body, SMALL)).await.ok()?.ok()?;
    Some(Request::from_parts(parts, Body::from(body)))
}

/// Revisa de dónde vienen las peticiones del navegador y pone las cabeceras de seguridad comunes.
async fn guard(State(hub): State<Arc<Hub>>, request: Request, next: Next) -> Response {
    if matches!(request.extensions().get(), Some(Caller::Browser { .. }))
        && let Err(failure) = auth::check_browser(&hub, request.method(), request.headers(), request.uri().path())
    {
        return failure.into_response();
    }
    let Some(request) = settle(request).await else { return Failure::bad("interrupted", "").into_response() };
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert("cross-origin-resource-policy", HeaderValue::from_static("same-origin"));
    headers.insert("cross-origin-opener-policy", HeaderValue::from_static("same-origin"));
    if !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

/// Solo se atiende a la red local, aunque el servidor tenga una dirección pública.
fn is_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let shared = u32::from(ip) & 0xFFC0_0000 == u32::from(Ipv4Addr::new(100, 64, 0, 0));
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || shared
                || network::interfaces_cached(false).iter().any(|i| i.contains(ip))
        }
        IpAddr::V6(ip) => ip.is_unique_local() || ip.is_unicast_link_local() || ip == Ipv6Addr::LOCALHOST,
    }
}

pub async fn listen(hub: Arc<Hub>, listener: TcpListener) {
    let router = router(hub.clone());
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let Ok((tcp, from)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let (Ok(slot), true) = (slots.clone().try_acquire_owned(), is_local(from.ip())) else { continue };
        let (hub, router) = (hub.clone(), router.clone());
        tokio::spawn(async move {
            let _slot = slot;
            hub.stop.clone().run_until_cancelled(answer(hub, router, tcp, from.ip())).await;
        });
    }
}

/// Mientras el servidor no puede abrir sus datos, cualquier página dice por qué.
pub async fn explain(listener: TcpListener, problem: &str) {
    let page = include_str!("excusa.html").replace("{problema}", &problem.replace('&', "&amp;").replace('<', "&lt;"));
    let router = Router::new().fallback(move || async move { (StatusCode::SERVICE_UNAVAILABLE, Html(page)) });
    loop {
        let Ok((tcp, from)) = listener.accept().await else { return };
        let router = router.clone();
        if is_local(from.ip()) {
            tokio::spawn(timeout(HANDSHAKE, serve_http(router, tcp, Caller::Browser { ip: from.ip(), secure: false })));
        }
    }
}

async fn answer(hub: Arc<Hub>, router: Router, tcp: TcpStream, ip: IpAddr) -> Option<()> {
    let ip = ip.to_canonical();
    configure(&tcp);
    let mut first = [0];
    timeout(HANDSHAKE, tcp.peek(&mut first)).await.ok()?.ok()?;
    if first[0] != TLS_HANDSHAKE {
        return serve_http(router, tcp, Caller::Browser { ip, secure: false }).await;
    }
    let hello = timeout(HANDSHAKE, LazyConfigAcceptor::new(Acceptor::default(), tcp)).await.ok()?.ok()?;
    let is_device =
        hello.client_hello().alpn().is_some_and(|mut offered| offered.any(|a| a == tls::HUB_ALPN || a == tls::PEER_ALPN));
    if !is_device {
        let stream = timeout(HANDSHAKE, hello.into_stream(hub.browser_tls.clone())).await.ok()?.ok()?;
        return serve_http(router, stream, Caller::Browser { ip, secure: true }).await;
    }
    let (config, seen) = tls::server(&hub.identity, &[tls::HUB_ALPN, tls::PEER_ALPN], Arc::new(|_: &[u8]| true));
    let stream = timeout(HANDSHAKE, hello.into_stream(config)).await.ok()?.ok()?;
    let (remote_key, alpn) = (seen.take()?, stream.get_ref().1.alpn_protocol()?.to_vec());
    if alpn == tls::PEER_ALPN {
        return answer_peer(&hub, Secured { stream: stream.into(), remote_key, alpn }).await;
    }
    serve_http(router, stream, Caller::Device { id: keys::device_id(&remote_key), ip }).await
}

async fn serve_http(router: Router, stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static, caller: Caller) -> Option<()> {
    let service = hyper::service::service_fn(move |request: http::Request<Incoming>| {
        let mut request = request.map(Body::new);
        request.extensions_mut().insert(caller.clone());
        router.clone().oneshot(request)
    });
    let mut server = http1::Builder::new();
    server.timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(120));
    server.serve_connection(TokioIo::new(stream), service).await.ok()
}

/// Alguien escribió la dirección del servidor como si fuera la de una persona: se le dice qué es. No recibe archivos.
async fn answer_peer(hub: &Hub, secured: Secured) -> Option<()> {
    let conn = PeerConnection::new(secured).ok()?;
    let hello: Hello = conn.expect(HANDSHAKE, &[FrameType::Hello]).await.ok()?.parse().ok()?;
    if hello.purpose == purposes::PROBE {
        let own = Hello {
            v: info::PROTOCOL_VERSION,
            purpose: purposes::PROBE.into(),
            alias: hub.name(),
            os: info::os_name().into(),
            app_version: info::VERSION.into(),
            caps: vec![caps::HUB.into()],
        };
        conn.try_send(FrameType::Hello, &own).await;
    } else {
        log::write("Un equipo intentó enviarle archivos al servidor.");
        conn.try_send(FrameType::Error, &ErrorMessage { code: codes::POLICY.into(), message: None }).await;
    }
    conn.close().await;
    Some(())
}
