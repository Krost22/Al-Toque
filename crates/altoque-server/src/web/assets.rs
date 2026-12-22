//! Las páginas del servidor, incluidas en el programa.

use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use altoque_core::discovery::network;
use altoque_core::security::sha256;
use altoque_core::transfer::kinds;
use axum::Extension;
use axum::extract::State;
use axum::response::{IntoResponse, Redirect, Response};
use http::{HeaderMap, StatusCode, Uri, header};
use include_dir::{Dir, include_dir};

use super::Caller;
use crate::Hub;

static UI: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../../ui");

/// Para diseñar sin recompilar: `ALTOQUE_UI` apunta a la carpeta `ui` (solo en compilaciones de desarrollo).
static LIVE: LazyLock<Option<PathBuf>> =
    LazyLock::new(|| std::env::var_os("ALTOQUE_UI").filter(|_| cfg!(debug_assertions)).map(PathBuf::from));

const POLICY: &str = "default-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:; frame-src 'self'; object-src 'none'; \
                      base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

pub async fn serve(State(hub): State<Arc<Hub>>, Extension(caller): Extension<Caller>, uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path().trim_matches('/');
    let file = match path {
        "" => "servidor/index.html",
        "admin" => {
            // Desde otro equipo la contraseña no puede viajar sin cifrar.
            if let Caller::Browser { ip, secure: false } = caller
                && !network::is_this_computer(ip)
            {
                let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).filter(|h| hub.is_own_host(h));
                return host.map_or(StatusCode::MISDIRECTED_REQUEST.into_response(), |h| {
                    Redirect::temporary(&format!("https://{h}/admin")).into_response()
                });
            }
            "servidor/admin.html"
        }
        // Solo lo del servidor y lo común: la interfaz de la app no hace falta aquí.
        other if other.starts_with("comun/") || other.starts_with("servidor/") => other,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let live = LIVE.as_ref().and_then(|dir| std::fs::read(dir.join(file)).ok().filter(|_| !file.contains("..")));
    let Some(content) = live.map(std::borrow::Cow::Owned).or_else(|| Some(UI.get_file(file)?.contents().into())) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let tag = format!("\"{}\"", &hex::encode(sha256(&content))[..16]);
    let mime = match kinds::extension(file).as_str() {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        _ => kinds::guess_mime(file).unwrap_or("application/octet-stream"),
    };
    let common = [
        (header::ETAG, tag.as_str()),
        (header::CACHE_CONTROL, "no-cache"),
        (header::CONTENT_TYPE, mime),
        (header::CONTENT_SECURITY_POLICY, POLICY),
    ];
    if headers.get(header::IF_NONE_MATCH).is_some_and(|t| t == tag.as_str()) {
        return (StatusCode::NOT_MODIFIED, common).into_response();
    }
    (common, content.into_owned()).into_response()
}
