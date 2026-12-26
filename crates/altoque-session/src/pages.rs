//! Las páginas de la app y lo que muestran: fotos de los chats y archivos de los almacenes.
//!
//! Se las da el propio programa a su visor web, sin abrir ningún puerto. Nada de lo que viene de otros se sirve como página:
//! las de la app pueden pedirle cosas al programa, y un archivo ajeno no debe poder.

use std::borrow::Cow;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use altoque_core::hub::{encode_path, next_chunk};
use altoque_core::security::sha256;
use altoque_core::transfer::{kinds, lent};
use altoque_core::{Error, codes};
use http::{Method, Request, Response, StatusCode, header};
use include_dir::{Dir, include_dir};
use percent_encoding::percent_decode_str;

use crate::session::Session;

static UI: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../../ui");

/// Para diseñar sin recompilar: `ALTOQUE_UI` apunta a la carpeta `ui` (solo en compilaciones de desarrollo).
static LIVE: LazyLock<Option<PathBuf>> =
    LazyLock::new(|| std::env::var_os("ALTOQUE_UI").filter(|_| cfg!(debug_assertions)).map(PathBuf::from));

const POLICY: &str = "default-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:; frame-src 'self'; \
                      connect-src 'self' ipc: http://ipc.localhost; object-src 'none'; base-uri 'none'; form-action 'none'; \
                      frame-ancestors 'none'";
/// Para lo ajeno: ni programas, ni formularios, ni pedir nada.
const FOREIGN: &str = "default-src 'none'; img-src 'self'; media-src 'self'; style-src 'unsafe-inline'; frame-ancestors 'self'";

/// Las respuestas van enteras en memoria: un video se manda por partes de este tamaño.
const PART: u64 = 2 << 20;
/// Lo más grande que se manda de una vez cuando no se pide por partes (una foto, un PDF).
const WHOLE: usize = 160 << 20;

/// Un servidor que deja de mandar no deja una foto cargando para siempre.
const STALLED: Duration = Duration::from_secs(20);

pub type Body = Cow<'static, [u8]>;

fn plain(status: StatusCode) -> Response<Body> {
    let mut response = Response::new(Body::default());
    *response.status_mut() = status;
    response
}

pub async fn serve(session: Option<Arc<Session>>, request: Request<Vec<u8>>) -> Response<Body> {
    let path = request.uri().path().trim_matches('/').to_owned();
    let parts: Vec<_> = path.split('/').map(|p| percent_decode_str(p).decode_utf8_lossy().into_owned()).collect();
    let parts: Vec<_> = parts.iter().map(String::as_str).collect();
    let answer = match (parts.as_slice(), session) {
        (["app" | "comun", ..], _) => page(&path, &request),
        (["photo", peer, message, index], Some(session)) => photo(&session, peer, message, index, &request).await,
        (["portrait", hash], Some(session)) => portrait(&session, hash).await,
        (["store", hub, store, kind @ ("raw" | "thumb"), rest @ ..], Some(session)) => {
            foreign(&session, hub, store, kind, &rest.join("/"), &request).await
        }
        _ => None,
    };
    answer.unwrap_or_else(|| plain(StatusCode::NOT_FOUND))
}

fn mime(name: &str) -> &'static str {
    match kinds::extension(name).as_str() {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        _ => kinds::guess_mime(name).unwrap_or("application/octet-stream"),
    }
}

fn page(path: &str, request: &Request<Vec<u8>>) -> Option<Response<Body>> {
    let live = LIVE.as_ref().and_then(|dir| std::fs::read(dir.join(path)).ok().filter(|_| !path.contains("..")));
    let content = live.map(Cow::Owned).or_else(|| Some(UI.get_file(path)?.contents().into()))?;
    let tag = format!("\"{}\"", &hex(&content)[..16]);
    let known = request.headers().get(header::IF_NONE_MATCH).is_some_and(|t| t == tag.as_str());
    let response = Response::builder()
        .status(if known { StatusCode::NOT_MODIFIED } else { StatusCode::OK })
        .header(header::ETAG, tag)
        .header(header::CACHE_CONTROL, "no-cache")
        .header(header::CONTENT_TYPE, mime(path))
        .header(header::CONTENT_SECURITY_POLICY, POLICY);
    response.body(if known { Body::default() } else { content }).ok()
}

fn hex(content: &[u8]) -> String {
    sha256(content).iter().map(|b| format!("{b:02x}")).collect()
}

/// Una foto de una conversación. Se pide por su lugar en el chat, nunca por una ruta.
async fn photo(session: &Session, peer: &str, message: &str, index: &str, request: &Request<Vec<u8>>) -> Option<Response<Body>> {
    let file = session.chat_file(peer, message, index.parse().ok()?)?;
    let name = file.file_name()?.to_string_lossy().into_owned();
    if kinds::categorize(&name).family() != "image" {
        return None;
    }
    // De una que prestó otra app y ya se devolvió queda la miniatura.
    let small = request.uri().query() == Some("thumb") || lent::is_gone(&file);
    let (file, kind) = match session.thumbs.get(&file).await {
        Ok(thumb) if small => (thumb, "image/jpeg"),
        _ => (file, mime(&name)),
    };
    let size = tokio::fs::metadata(&file).await.ok()?.len();
    if size > WHOLE as u64 {
        return None;
    }
    let read = move || {
        let mut bytes = Vec::with_capacity(size as usize);
        lent::open(&file)?.read_to_end(&mut bytes).map(|_| bytes)
    };
    let bytes = tokio::task::spawn_blocking(read).await.ok()?.ok()?;
    guarded(StatusCode::OK, kind, None, "private, max-age=3600", bytes)
}

/// Una foto de perfil: la de este equipo, la de un compañero o la que se está encuadrando. Su nombre es su huella, así que nunca
/// cambia de contenido.
async fn portrait(session: &Arc<Session>, hash: &str) -> Option<Response<Body>> {
    let draft = session.draft.lock().clone().filter(|draft| draft.hash == hash);
    let bytes = match draft {
        Some(draft) => draft.jpeg.clone(),
        None => {
            let (session, hash) = (session.clone(), hash.to_owned());
            tokio::task::spawn_blocking(move || session.agent.shared.portraits.read(&hash)).await.ok()??
        }
    };
    guarded(StatusCode::OK, "image/jpeg", None, "private, max-age=31536000, immutable", bytes)
}

fn guarded(status: StatusCode, kind: &str, range: Option<&str>, cache: &str, bytes: Vec<u8>) -> Option<Response<Body>> {
    // Solo lo que se puede mirar conserva su tipo; lo demás es un montón de bytes.
    let safe = ["image/", "video/", "audio/", "application/pdf"].iter().any(|k| kind.starts_with(k));
    let kind = if safe {
        kind
    } else if kind.starts_with("text/") {
        "text/plain; charset=utf-8"
    } else {
        "application/octet-stream"
    };
    // El visor de PDF del navegador ya va aparte, y dentro de «sandbox» no funciona.
    let policy = if kind == "application/pdf" { FOREIGN.to_owned() } else { format!("{FOREIGN}; sandbox") };
    let mut response = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, kind)
        .header(header::CACHE_CONTROL, cache)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, policy);
    if let Some(range) = range {
        response = response.header(header::CONTENT_RANGE, range);
    }
    response.body(Cow::Owned(bytes)).ok()
}

/// Un archivo o una miniatura de un almacén, pedido al servidor por la conexión cifrada de este equipo.
async fn foreign(
    session: &Session,
    hub: &str,
    store: &str,
    kind: &str,
    path: &str,
    request: &Request<Vec<u8>>,
) -> Option<Response<Body>> {
    let target = format!("/api/stores/{}/{kind}/{}", encode_path(store), encode_path(path));
    let mut ask = Request::builder().method(Method::GET).uri(target);
    if let Some(range) = request.headers().get(header::RANGE).and_then(|r| r.to_str().ok()) {
        ask = ask.header(header::RANGE, bounded(range)?);
    }
    // Qué es lo dice su nombre, como en el servidor. Lo que diga la respuesta no cuenta: uno malicioso la haría pasar por una
    // página.
    let shown = if kind == "thumb" { "image/jpeg" } else { mime(path) };
    let work = async {
        let address = session.agent.hub.address(hub)?;
        let mut response = session
            .agent
            .hub
            .http
            .send(&address, ask.body(Default::default()).map_err(|e| Error::protocol(e.to_string()))?)
            .await?;
        let status = response.status();
        let text = |name| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
        let range = text(header::CONTENT_RANGE);
        let mut bytes = Vec::new();
        while let Some(chunk) = next_chunk(response.body_mut(), STALLED).await? {
            if bytes.len() + chunk.len() > WHOLE {
                return Err(Error::code(codes::TOO_LARGE));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok((status, range, bytes))
    };
    let (status, range, bytes) = work.await.ok()?;
    // La interfaz pide cada versión con su fecha: se puede guardar.
    guarded(status, shown, range.as_deref(), "private, max-age=600", bytes)
}

/// «bytes=0-» pide todo el video: se responde con la primera parte y el reproductor pide las siguientes.
fn bounded(range: &str) -> Option<String> {
    let (start, end) = range.strip_prefix("bytes=")?.split_once('-')?;
    let Ok(start) = start.parse::<u64>() else { return Some(range.to_owned()) };
    let last = end.parse::<u64>().unwrap_or(u64::MAX).min(start.checked_add(PART - 1)?);
    Some(format!("bytes={start}-{last}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_videos_van_por_partes() {
        assert_eq!(bounded("bytes=0-").as_deref(), Some("bytes=0-2097151"));
        assert_eq!(bounded("bytes=100-199").as_deref(), Some("bytes=100-199"));
        assert_eq!(bounded("bytes=5000000-99999999").as_deref(), Some("bytes=5000000-7097151"));
        assert_eq!(bounded("bytes=-500").as_deref(), Some("bytes=-500"));
        assert_eq!(bounded("lines=1-2"), None);
    }

    #[tokio::test]
    async fn lo_ajeno_no_se_sirve_como_pagina() {
        let kind = |k: &str| {
            let response = guarded(StatusCode::OK, k, None, "", vec![]).unwrap();
            let get = |name| response.headers()[name].to_str().unwrap().to_owned();
            (get(header::CONTENT_TYPE), get(header::CONTENT_SECURITY_POLICY).contains("sandbox"))
        };
        assert_eq!(kind("text/html"), ("text/plain; charset=utf-8".into(), true));
        assert_eq!(kind("application/javascript"), ("application/octet-stream".into(), true));
        assert_eq!(kind("image/svg+xml"), ("image/svg+xml".into(), true));
        assert_eq!(kind("application/pdf"), ("application/pdf".into(), false));
        let missing = serve(None, Request::builder().uri("altoque://localhost/app/../secreto").body(vec![]).unwrap()).await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }
}
