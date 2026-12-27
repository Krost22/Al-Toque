//! Ver y descargar de los almacenes: lo mismo para la app, el navegador y el panel. Nada de aquí cambia un almacén.

use std::convert::Infallible;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path as Folder, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use altoque_core::hub::api::{HubEvent, HubInfo, Membership, SelectedFile, StorePage, StoreQuery, StoreSelection};
use altoque_core::log;
use altoque_core::transfer::{Category, kinds, names};
use axum::Json;
use axum::body::Body;
use axum::extract::{Form, Path, Query, Request, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use http::{HeaderMap, HeaderValue, StatusCode, header};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use tokio::io::DuplexStream;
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
    let mut response = serve(file, request).await.map(|body| hub.traffic.count(body));
    if response.status() == StatusCode::NOT_FOUND {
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

/// Un archivo, entero o desde donde quien descarga se quedó.
async fn serve(file: PathBuf, request: Request) -> Response {
    let (method, since) = (request.method().clone(), request.headers().get(header::IF_RANGE).cloned());
    let send = async |request| ServeFile::new(&file).oneshot(request).await.expect("ServeFile no falla").map(Body::new);
    let response = send(request).await;
    let is_other = since.is_some_and(|since| response.headers().get(header::LAST_MODIFIED) != Some(&since));
    if response.status() != StatusCode::PARTIAL_CONTENT || !is_other {
        return response;
    }
    // Lo cambiaron desde que empezó a bajarlo: va entero, para que no se peguen una parte del viejo y otra del nuevo.
    let mut whole = Request::new(Body::empty());
    *whole.method_mut() = method;
    send(whole).await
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
pub async fn zip(
    State(hub): Shared,
    visitor: Visitor,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<ZipForm>,
) -> Result<Response> {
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
    let spanish = super::reads_spanish(&headers);
    let headers = [
        (header::CONTENT_TYPE, "application/zip".to_owned()),
        (header::CONTENT_DISPOSITION, disposition("attachment", &format!("{name}.zip"))),
        (header::CACHE_CONTROL, "no-store".to_owned()),
    ];
    let store = store.clone();
    let body = body_from(move |output| write_zip(&store.root, &selected, spanish, output));
    Ok((headers, hub.traffic.count(body)).into_response())
}

/// Un cuerpo que se escribe mientras se manda. Si algo lo interrumpe, la descarga falla: terminarla como si nada dejaría un
/// archivo cortado que parece completo.
fn body_from(write: impl FnOnce(SyncIoBridge<DuplexStream>) -> io::Result<()> + Send + 'static) -> Body {
    let (reader, writer) = tokio::io::duplex(1 << 20);
    // Si quien descarga se va, la siguiente escritura falla y el hilo termina.
    let writing = tokio::task::spawn_blocking(move || write(SyncIoBridge::new(writer)));
    let ending = futures_util::stream::once(async move {
        let error = writing.await.unwrap_or_else(|e| Err(io::Error::other(e))).err()?;
        log::write(format!("Descarga sin terminar: {error}"));
        Some(Err(error))
    });
    Body::from_stream(ReaderStream::new(reader).chain(ending.filter_map(std::future::ready)))
}

fn write_zip(root: &Folder, files: &[SelectedFile], spanish: bool, output: impl Write) -> io::Result<()> {
    // Sin comprimir: fotos, videos y documentos ya lo están, y así va a la velocidad de la red.
    let options = |size: u64| {
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .large_file(size > 0xF000_0000)
            .unix_permissions(0o644)
    };
    let mut zip = zip::ZipWriter::new_stream(output);
    let mut buffer = vec![0; 256 << 10];
    let (mut missing, mut partial) = (Vec::new(), Vec::new());
    for file in files {
        // Se lee el principio antes de anotarlo en el ZIP: uno que se borró, o que otro programa no suelta, se queda fuera.
        let mut start = || -> Result<_> {
            let mut source = File::open(files::resolve(root, &file.path)?)?;
            Ok((source.metadata()?.len(), read(&mut source, &mut buffer)?, source))
        };
        let Ok((size, mut some, mut source)) = start() else {
            missing.push(file.save.as_str());
            continue;
        };
        zip.start_file(&file.save, options(size)).map_err(io::Error::other)?;
        // Hasta donde llegaba al abrirlo: si le siguen escribiendo, no se acabaría nunca.
        let mut left = size;
        while left > 0 && some > 0 {
            let now = left.min(some as u64);
            zip.write_all(&buffer[..now as usize])?;
            left -= now;
            some = if left > 0 { read(&mut source, &mut buffer).unwrap_or(0) } else { 0 };
        }
        if left > 0 {
            partial.push(file.save.as_str());
        }
    }
    if !missing.is_empty() || !partial.is_empty() {
        log::write(format!("Un ZIP salió con {} archivos de menos: no se pudieron leer.", missing.len() + partial.len()));
        let mut name = if spanish { "!FALTAN ARCHIVOS.txt" } else { "!MISSING FILES.txt" }.to_owned();
        while files.iter().any(|f| f.save.eq_ignore_ascii_case(&name)) {
            name = names::numbered(&name, 2, true);
        }
        zip.start_file(name, options(0)).map_err(io::Error::other)?;
        zip.write_all(note(&missing, &partial, spanish).as_bytes())?;
    }
    zip.finish().map_err(io::Error::other)?.into_inner().flush()
}

fn read(source: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    loop {
        match source.read(buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            done => return done,
        }
    }
}

/// Lo que se cuenta dentro del ZIP: el navegador solo sabe decir que la descarga terminó.
fn note(missing: &[&str], partial: &[&str], spanish: bool) -> String {
    let (not_here, not_whole) = if spanish {
        (
            "Estos archivos no están en este ZIP porque el servidor no los pudo leer. Puede que los acaben de borrar o que otro \
             programa los tenga abiertos:",
            "De estos solo llegó una parte, así que no sirven:",
        )
    } else {
        (
            "These files aren't in this ZIP because the server couldn't read them. They may have just been deleted or be open in \
             another program:",
            "Only part of these arrived, so they can't be used:",
        )
    };
    let mut text = String::new();
    for (title, list) in [(not_here, missing), (not_whole, partial)].into_iter().filter(|(_, list)| !list.is_empty()) {
        text += &format!("{title}\r\n\r\n");
        list.iter().for_each(|name| text += &format!("- {name}\r\n"));
        text += "\r\n";
    }
    text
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

#[cfg(test)]
mod tests {
    use super::*;

    fn chosen(path: &str) -> SelectedFile {
        SelectedFile { path: path.into(), save: path.into(), size: 1, modified: Default::default() }
    }

    fn zip_of(root: &Folder, files: &[SelectedFile], spanish: bool) -> Vec<(String, String)> {
        let mut bytes = Vec::new();
        write_zip(root, files, spanish, &mut bytes).unwrap();
        let mut zip = zip::ZipArchive::new(io::Cursor::new(bytes)).unwrap();
        let names: Vec<_> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        let mut read = |name: String| {
            let text = io::read_to_string(zip.by_name(&name).unwrap()).unwrap();
            (name, text)
        };
        names.into_iter().map(&mut read).collect()
    }

    /// Entre elegirlo y descargarlo pueden borrarlo. Los demás llegan, y dentro dice cuál falta.
    #[test]
    fn el_zip_dice_lo_que_le_falta() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("obra")).unwrap();
        for name in ["obra/a.txt", "obra/z.txt"] {
            std::fs::write(dir.path().join(name), name).unwrap();
        }
        let files = [chosen("obra/a.txt"), chosen("obra/borrado.txt"), chosen("obra/z.txt")];
        let inside = zip_of(dir.path(), &files, true);
        assert_eq!(inside[..2], [("obra/a.txt".into(), "obra/a.txt".into()), ("obra/z.txt".into(), "obra/z.txt".into())]);
        let (name, text) = &inside[2];
        assert_eq!(name, "!FALTAN ARCHIVOS.txt");
        assert!(text.contains("- obra/borrado.txt\r\n") && !text.contains("a.txt"), "{text}");
        assert_eq!(zip_of(dir.path(), &files, false)[2].0, "!MISSING FILES.txt");
        // Con todo en su sitio no sobra nada.
        assert_eq!(zip_of(dir.path(), &[chosen("obra/a.txt")], true).len(), 1);
    }

    /// Un archivo de más de un búfer, y uno vacío.
    #[test]
    fn el_zip_lleva_cada_archivo_entero() {
        let dir = tempfile::tempdir().unwrap();
        let long = "0123456789abcdef".repeat(50_000);
        std::fs::write(dir.path().join("largo.txt"), &long).unwrap();
        std::fs::write(dir.path().join("vacío.txt"), "").unwrap();
        let inside = zip_of(dir.path(), &[chosen("largo.txt"), chosen("vacío.txt")], true);
        assert!(inside == [("largo.txt".into(), long), ("vacío.txt".into(), String::new())]);
    }

    #[tokio::test]
    async fn lo_que_se_interrumpe_no_parece_completo() {
        let whole = body_from(|mut output| output.write_all(b"entero"));
        assert_eq!(&axum::body::to_bytes(whole, 100).await.unwrap()[..], b"entero");
        let cut = body_from(|mut output| output.write_all(b"medio").and(Err(io::Error::other("se desconectó el disco"))));
        assert!(axum::body::to_bytes(cut, 100).await.is_err());
        assert!(axum::body::to_bytes(body_from(|_| panic!("a propósito")), 100).await.is_err());
    }
}
