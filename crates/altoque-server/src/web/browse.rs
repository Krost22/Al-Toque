//! Ver y descargar de los almacenes: lo mismo para la app, el navegador y el panel. Nada de aquí cambia un almacén.

use std::convert::Infallible;
use std::io::{self, Write};
use std::sync::Arc;
use std::time::Duration;

use altoque_core::hub::api::{HubEvent, HubInfo, Membership, SelectedFile, StorePage, StoreQuery, StoreSelection};
use altoque_core::transfer::{Category, kinds};
use axum::Json;
use axum::body::Body;
use axum::extract::{Form, Path, Query, Request, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use http::{HeaderValue, header};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;
use tokio_util::io::{ReaderStream, SyncIoBridge};
use tower::ServiceExt;
use tower_http::services::ServeFile;

use super::Caller;
use super::auth::{Admin, Visitor};
use crate::Hub;
use crate::activity::Party;
use crate::events::{Signal, Topic};
use crate::failure::{Failure, Result};
use crate::store::{Store, files};

type Shared = State<Arc<Hub>>;

pub async fn hub(State(hub): Shared, visitor: Visitor) -> Json<HubInfo> {
    Json(hub.info_for(&visitor))
}

/// El almacén, si quien pregunta lo puede ver.
fn open(hub: &Hub, visitor: &Visitor, id: &str) -> Result<Arc<Store>> {
    let visible = |s: &Arc<Store>| visitor.admin || visitor.member || !s.config().members_only;
    hub.stores.find(id).filter(visible).ok_or_else(Failure::gone)
}

pub async fn items(
    State(hub): Shared,
    visitor: Visitor,
    Path(id): Path<String>,
    Query(mut query): Query<StoreQuery>,
) -> Result<Json<StorePage>> {
    let store = open(&hub, &visitor, &id)?;
    query.path = query.path.trim_matches('/').to_owned();
    let index = store.index();
    if !query.path.is_empty() && !index.entries.get(&query.path).is_some_and(|e| e.dir) {
        return Err(Failure::gone());
    }
    Ok(Json(index.query(&query, &store.config().pinned)))
}

pub async fn select(
    State(hub): Shared,
    visitor: Visitor,
    Path(id): Path<String>,
    Json(selection): Json<StoreSelection>,
) -> Result<Json<Vec<SelectedFile>>> {
    let store = open(&hub, &visitor, &id)?;
    let selected = store.index().select(&selection.paths);
    if selected.is_empty() {
        return Err(Failure::gone());
    }
    note_download(&hub, &store, &visitor, &selected);
    Ok(Json(selected))
}

fn note_download(hub: &Hub, store: &Store, visitor: &Visitor, files: &[SelectedFile]) {
    let to = match &visitor.caller {
        Caller::Device { id, ip } => {
            Party { name: hub.devices.name_of(id).unwrap_or_else(|| ip.to_canonical().to_string()), id: Some(id.clone()) }
        }
        Caller::Browser { ip, .. } => Party { id: None, name: ip.to_canonical().to_string() },
    };
    let names = files.iter().map(|f| f.save.clone()).take(altoque_core::hub::api::MAX_NAMES).collect();
    hub.activity.downloaded(&store.config().name, to, names, files.len(), files.iter().map(|f| f.size).sum());
}

#[derive(Deserialize)]
pub struct RawQuery {
    /// Bajarlo en vez de verlo.
    #[serde(default)]
    download: bool,
}

/// Cómo se muestra cada archivo en el navegador. Lo que podría ejecutar algo va como texto o solo se descarga.
fn content_type(name: &str) -> Option<&'static str> {
    let mime = kinds::guess_mime(name);
    match kinds::categorize(name) {
        Category::Image | Category::Video | Category::Audio => mime,
        Category::Text => Some("text/plain; charset=utf-8"),
        Category::Document if mime == Some("application/pdf") => mime,
        _ => None,
    }
}

pub async fn raw(
    State(hub): Shared,
    visitor: Visitor,
    Path((id, path)): Path<(String, String)>,
    Query(query): Query<RawQuery>,
    request: Request,
) -> Result<Response> {
    let store = open(&hub, &visitor, &id)?;
    let index = store.index();
    let entry = index.entries.get(&path).filter(|e| !e.dir).ok_or_else(Failure::gone)?;
    let file = files::resolve(&store.root, &path)?;
    let name = path.rsplit('/').next().unwrap_or(&path);
    let range = request.headers().get(header::RANGE).and_then(|r| r.to_str().ok());
    if query.download && range.is_none_or(|r| r.starts_with("bytes=0-")) {
        let file = SelectedFile { path: path.clone(), save: name.to_owned(), size: entry.size, modified: entry.modified };
        note_download(&hub, &store, &visitor, &[file]);
    }
    let shown = content_type(name).filter(|_| !query.download);
    let mut response = ServeFile::new(file).oneshot(request).await.expect("ServeFile no falla").map(Body::new);
    if response.status() == http::StatusCode::NOT_FOUND {
        return Err(Failure::gone());
    }
    let headers = response.headers_mut();
    let mut set = |name, value: &str| headers.insert(name, HeaderValue::from_str(value).expect("cabecera válida"));
    set(header::CONTENT_TYPE, shown.unwrap_or("application/octet-stream"));
    set(header::CONTENT_DISPOSITION, &disposition(if shown.is_some() { "inline" } else { "attachment" }, name));
    set(header::CACHE_CONTROL, "private, no-cache");
    // Lo que suba quien administra nunca corre como si fuera parte de esta página. (El visor de PDF del navegador ya vive
    // aparte y no funciona dentro de «sandbox».)
    let sandbox = if shown == Some("application/pdf") { "" } else { "; sandbox" };
    set(
        header::CONTENT_SECURITY_POLICY,
        &format!(
            "default-src 'none'; img-src 'self'; media-src 'self'; style-src 'unsafe-inline'; frame-ancestors 'self'{sandbox}"
        ),
    );
    Ok(response)
}

fn disposition(kind: &str, name: &str) -> String {
    let ascii: String =
        name.chars().map(|c| if c.is_ascii_graphic() && !matches!(c, '"' | '\\' | ';') || c == ' ' { c } else { '_' }).collect();
    format!("{kind}; filename=\"{ascii}\"; filename*=UTF-8''{}", utf8_percent_encode(name, NON_ALPHANUMERIC))
}

pub async fn thumb(State(hub): Shared, visitor: Visitor, Path((id, path)): Path<(String, String)>) -> Result<Response> {
    let store = open(&hub, &visitor, &id)?;
    if store.index().entries.get(&path).is_none_or(|e| e.dir) {
        return Err(Failure::gone());
    }
    let thumb = hub.stores.thumbs.get(&files::resolve(&store.root, &path)?).await.map_err(|_| Failure::gone())?;
    let bytes = tokio::fs::read(thumb).await?;
    // La página pide cada versión con su fecha: se puede guardar.
    Ok(([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "private, max-age=2592000")], bytes).into_response())
}

#[derive(Deserialize)]
pub struct ZipForm {
    /// Lista de rutas en JSON.
    paths: String,
}

/// Varios archivos o carpetas en un ZIP que se arma mientras se descarga.
pub async fn zip(State(hub): Shared, visitor: Visitor, Path(id): Path<String>, Form(form): Form<ZipForm>) -> Result<Response> {
    let store = open(&hub, &visitor, &id)?;
    let paths: Vec<String> = serde_json::from_str(&form.paths).map_err(|e| Failure::bad("paths", e.to_string()))?;
    let selected = store.index().select(&paths);
    if selected.is_empty() {
        return Err(Failure::gone());
    }
    note_download(&hub, &store, &visitor, &selected);
    let config = store.config();
    let name = match paths.as_slice() {
        [one] => one.rsplit('/').next().unwrap_or(one),
        _ => &config.name,
    };
    let headers = [
        (header::CONTENT_TYPE, "application/zip".to_owned()),
        (header::CONTENT_DISPOSITION, disposition("attachment", &format!("{name}.zip"))),
        (header::CACHE_CONTROL, "no-store".to_owned()),
    ];
    let (reader, writer) = tokio::io::duplex(1 << 20);
    let store = store.clone();
    // Si quien descarga se va, la siguiente escritura falla y el hilo termina.
    tokio::task::spawn_blocking(move || {
        if let Err(error) = write_zip(&store, &selected, SyncIoBridge::new(writer)) {
            altoque_core::log::write(format!("ZIP sin terminar: {error}"));
        }
    });
    Ok((headers, Body::from_stream(ReaderStream::new(reader))).into_response())
}

fn write_zip(store: &Store, files: &[SelectedFile], output: impl Write) -> io::Result<()> {
    let mut zip = zip::ZipWriter::new_stream(output);
    for file in files {
        // Uno que justo se borró no arruina el resto.
        let Ok(mut source) = files::resolve(&store.root, &file.path).and_then(|p| Ok(std::fs::File::open(p)?)) else {
            continue;
        };
        // Sin comprimir: fotos, videos y documentos ya lo están, y así va a la velocidad de la red.
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .large_file(file.size > 0xF000_0000)
            .unix_permissions(0o644);
        zip.start_file(&file.save, options).map_err(io::Error::other)?;
        io::copy(&mut source, &mut zip)?;
    }
    zip.finish().map_err(io::Error::other)?.into_inner().flush()
}

// ── Avisos en vivo ──────────────────────────────────────────────────────────────

/// Un flujo de avisos (Server-Sent Events). `keep` vive mientras quien escucha siga conectado.
fn watch<T, K>(hub: Arc<Hub>, keep: K, missed: T, map: impl Fn(&Hub, Signal) -> Option<T> + Send + Sync + 'static) -> Response
where
    T: Serialize + Clone + Send + Sync + 'static,
    K: Send + 'static,
{
    let (signals, map) = (hub.events.subscribe(), Arc::new(map));
    let events = futures_util::stream::unfold((signals, hub, keep), move |(mut signals, hub, keep)| {
        let (map, missed) = (map.clone(), missed.clone());
        async move {
            loop {
                let event = tokio::select! {
                    () = hub.stop.cancelled() => return None,
                    signal = signals.recv() => match signal {
                        Ok(signal) => map(&hub, signal),
                        // Se perdió alguno: que vuelva a preguntar.
                        Err(RecvError::Lagged(_)) => Some(missed.clone()),
                        Err(RecvError::Closed) => return None,
                    },
                };
                if let Some(event) = event.and_then(|e| Event::default().json_data(e).ok()) {
                    return Some((Ok::<_, Infallible>(event), (signals, hub, keep)));
                }
            }
        }
    });
    Sse::new(events).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))).into_response()
}

pub async fn events(State(hub): Shared, visitor: Visitor) -> Response {
    match visitor.caller {
        Caller::Device { id, ip } => {
            let online = hub.devices.connected(&id, ip);
            watch(hub, online, HubEvent::Changed, move |hub, signal| signal.for_device(&id, hub.devices.is_member(&id)))
        }
        Caller::Browser { .. } => watch(hub, (), HubEvent::Changed, move |_, signal| signal.for_device("", visitor.admin)),
    }
}

pub async fn admin_events(State(hub): Shared, _: Admin) -> Response {
    watch(hub, (), Topic::Hub, |_, signal| Some(signal.for_admin()))
}

impl Hub {
    pub fn info_for(&self, visitor: &Visitor) -> HubInfo {
        let sees_all = visitor.member || visitor.admin;
        let membership = match &visitor.caller {
            Caller::Device { id, .. } => self.devices.membership(id),
            Caller::Browser { .. } => Membership::Guest,
        };
        HubInfo {
            name: self.name(),
            version: altoque_core::info::VERSION.into(),
            membership,
            admin: visitor.admin,
            rules: if visitor.member { self.rules() } else { Default::default() },
            stores: self.stores.all().iter().filter(|s| sees_all || !s.config().members_only).map(|s| s.info()).collect(),
            update: self.updates.shared_version().filter(|_| visitor.member && self.config.read(|c| c.share_updates)),
        }
    }
}
