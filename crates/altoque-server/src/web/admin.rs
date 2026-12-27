//! El panel: lo que puede hacer quien administra.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use altoque_core::discovery::network;
use altoque_core::hub::Rules;
use altoque_core::hub::api::StoreInfo;
use altoque_core::security::{base32, visuals};
use altoque_core::text;
use altoque_core::transfer::names;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use futures_util::StreamExt;
use http::{HeaderMap, StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;

use super::Caller;
use super::auth::{Admin, MIN_PASSWORD, Visitor, hash_password};
use super::browse::admin_events;
use crate::Hub;
use crate::activity::{ActivityPage, ActivityQuery};
use crate::config::StoreConfig;
use crate::devices::Device;
use crate::events::Signal;
use crate::failure::{Failure, Result};
use crate::store::files::{self, Conflict, Discarded, Upload};
use crate::store::{Store, index};

type Shared = State<Arc<Hub>>;

/// Si hace menos de esto que pasó algo, alguien está subiendo o bajando.
const IN_USE: Duration = Duration::from_secs(10);

pub fn router() -> Router<Arc<Hub>> {
    Router::new()
        .route("/state", get(state))
        .route("/setup", post(setup))
        .route("/login", post(login))
        .route("/logout", post(logout))
        .route("/overview", get(overview))
        .route("/live", get(live))
        .route("/events", get(admin_events))
        .route("/settings", post(settings))
        .route("/password", post(password))
        .route("/update", post(update))
        .route("/devices/accept", post(accept))
        .route("/devices/{id}", post(edit_device).delete(remove_device))
        .route("/activity", get(activity).delete(clear_activity))
        .route("/activity.csv", get(activity_csv))
        .route("/activity/{session}/stop", post(stop))
        .route("/stores", post(create_store))
        .route("/stores/order", post(order_stores))
        .route("/stores/{id}", post(edit_store).delete(remove_store))
        .route("/stores/{id}/check", post(check_upload))
        .route("/stores/{id}/files/{*path}", put(upload).layer(DefaultBodyLimit::disable()))
        .route("/stores/{id}/folder", post(create_folder))
        .route("/stores/{id}/move", post(move_items))
        .route("/stores/{id}/delete", post(delete_items))
        .route("/stores/{id}/pin", post(pin))
        .route("/stores/{id}/trash", get(trash).delete(empty_trash))
        .route("/stores/{id}/trash/{item}", post(restore).merge(delete(purge)))
}

// ── Entrar ──────────────────────────────────────────────────────────────────────

/// Lo que se sabe antes de entrar.
async fn state(State(hub): Shared, Extension(caller): Extension<Caller>, request: Request) -> Result<Json<Value>> {
    let (parts, _) = request.into_parts();
    let configured = hub.config.read(|c| c.password.is_some());
    let (local, here, secure) = match caller {
        Caller::Browser { ip, secure } => (network::is_this_computer(ip), hub.is_beside(ip), secure),
        Caller::Device { .. } => (false, false, true),
    };
    Ok(Json(json!({
        "configured": configured,
        "admin": Visitor::of(&hub, &parts)?.admin,
        "name": hub.name(),
        "needsCode": !configured && !here,
        "secure": secure || local,
    })))
}

fn browser(caller: &Caller) -> Result<(std::net::IpAddr, bool)> {
    match caller {
        Caller::Browser { ip, secure } if *secure || network::is_this_computer(*ip) => Ok((*ip, *secure)),
        _ => Err(Failure::new(StatusCode::FORBIDDEN, "insecure")),
    }
}

fn session(hub: &Hub, secure: bool) -> Response {
    ([(header::SET_COOKIE, hub.auth.open(secure))], Json(json!({}))).into_response()
}

fn check_new_password(password: &str) -> Result<()> {
    let length = password.chars().count();
    if (MIN_PASSWORD..=200).contains(&length) { Ok(()) } else { Err(Failure::bad("shortPassword", MIN_PASSWORD.to_string())) }
}

#[derive(Deserialize)]
struct Setup {
    name: String,
    password: String,
    #[serde(default)]
    code: String,
}

/// La primera vez: nombre y contraseña. Desde otro equipo hace falta además el código que muestra el servidor.
async fn setup(State(hub): Shared, Extension(caller): Extension<Caller>, Json(new): Json<Setup>) -> Result<Response> {
    let (ip, secure) = browser(&caller)?;
    if hub.config.read(|c| c.password.is_some()) {
        return Err(Failure::new(StatusCode::CONFLICT, "configured"));
    }
    if !hub.is_beside(ip) {
        hub.auth.check_setup_code(ip, &new.code)?;
    }
    check_new_password(&new.password)?;
    let name = text::clean_alias(&new.name).ok_or_else(|| Failure::bad("name", ""))?;
    let password = tokio::task::spawn_blocking(move || hash_password(&new.password)).await.map_err(std::io::Error::other)?;
    let claimed = hub.config.update(|c| {
        // Dos personas a la vez: gana la primera.
        let free = c.password.is_none();
        if free {
            c.name = name;
            c.password = Some(password);
        }
        free
    })?;
    if !claimed {
        return Err(Failure::new(StatusCode::CONFLICT, "configured"));
    }
    hub.forget_setup_code();
    hub.events.emit(Signal::Hub);
    Ok(session(&hub, secure))
}

#[derive(Deserialize)]
struct Login {
    password: String,
}

async fn login(State(hub): Shared, Extension(caller): Extension<Caller>, Json(given): Json<Login>) -> Result<Response> {
    let (ip, secure) = browser(&caller)?;
    let stored = hub.config.read(|c| c.password.clone()).ok_or_else(|| Failure::new(StatusCode::CONFLICT, "setup"))?;
    hub.auth.check_password(ip, stored, given.password).await?;
    Ok(session(&hub, secure))
}

async fn logout(State(hub): Shared, Extension(caller): Extension<Caller>, headers: HeaderMap) -> Result<Response> {
    let (_, secure) = browser(&caller)?;
    Ok(([(header::SET_COOKIE, hub.auth.close(&headers, secure))], Json(json!({}))).into_response())
}

#[derive(Deserialize)]
struct NewPassword {
    #[serde(default)]
    current: String,
    next: String,
}

async fn password(State(hub): Shared, visitor: Visitor, _: Admin, Json(change): Json<NewPassword>) -> Result<Response> {
    check_new_password(&change.next)?;
    let secure = match &visitor.caller {
        Caller::Browser { ip, secure } => {
            if let Some(stored) = hub.config.read(|c| c.password.clone()) {
                hub.auth.check_password(*ip, stored, change.current).await?;
            }
            *secure
        }
        Caller::Device { .. } => true,
    };
    let hashed = tokio::task::spawn_blocking(move || hash_password(&change.next)).await.map_err(std::io::Error::other)?;
    hub.config.update(|c| c.password = Some(hashed))?;
    hub.auth.close_all();
    Ok(session(&hub, secure))
}

// ── Resumen ─────────────────────────────────────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeviceView {
    #[serde(flatten)]
    device: Device,
    color: String,
    pending: bool,
    online: bool,
}

impl DeviceView {
    fn new(hub: &Hub, mut device: Device) -> Self {
        device.avatar = Some(visuals::avatar(device.avatar.as_deref(), &device.id).to_owned());
        Self {
            color: visuals::color_hex(&device.id),
            pending: device.code.is_some(),
            online: hub.devices.is_online(&device.id),
            device,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StoreView {
    #[serde(flatten)]
    info: StoreInfo,
    only: Vec<String>,
    /// Dónde está en este servidor.
    folder: PathBuf,
    /// La carpeta ya existía: al quitar el almacén no se toca.
    external: bool,
    /// Falta la carpeta (un disco desconectado).
    missing: bool,
}

async fn overview(State(hub): Shared, _: Admin) -> Json<Value> {
    let stores: Vec<_> = hub
        .stores
        .all()
        .iter()
        .map(|s| StoreView {
            info: s.info(),
            only: s.config().only.clone(),
            folder: s.root.clone(),
            external: s.config().folder.is_absolute(),
            missing: !s.root.is_dir(),
        })
        .collect();
    let devices: Vec<_> = hub.devices.list().into_iter().map(|d| DeviceView::new(&hub, d)).collect();
    let settings = hub.config.read(|c| {
        json!({
            "autoAccept": c.auto_accept,
            "browserAccess": c.browser_access,
            "shareUpdates": c.share_updates,
            "autoUpdate": c.auto_update,
            "keepDays": c.keep_days,
        })
    });
    Json(json!({
        "name": hub.name(),
        "version": altoque_core::info::VERSION,
        "addresses": hub.addresses(),
        "code": hub.code(),
        "settings": settings,
        "rules": hub.config.read(|c| c.rules.clone()),
        "devices": devices,
        "guests": hub.devices.guests_online(),
        "stores": stores,
        "freeBytes": hub.free_bytes(),
        "update": hub.updates.view(),
    }))
}

/// Lo que se está enviando ahora, y lo de hoy.
async fn live(State(hub): Shared, _: Admin) -> Json<Value> {
    let today = hub.activity.query(&ActivityQuery { days: 1, limit: 1, ..ActivityQuery::default() });
    Json(json!({ "live": hub.activity.live(), "today": { "count": today.total, "bytes": today.bytes } }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsChange {
    name: Option<String>,
    auto_accept: Option<bool>,
    browser_access: Option<bool>,
    share_updates: Option<bool>,
    auto_update: Option<bool>,
    keep_days: Option<u32>,
    rules: Option<Rules>,
}

async fn settings(State(hub): Shared, _: Admin, Json(change): Json<SettingsChange>) -> Result<()> {
    let name = match change.name.as_deref() {
        Some(name) => Some(text::clean_alias(name).ok_or_else(|| Failure::bad("name", ""))?),
        None => None,
    };
    hub.config.update(|c| {
        c.name = name.unwrap_or_else(|| std::mem::take(&mut c.name));
        c.auto_accept = change.auto_accept.unwrap_or(c.auto_accept);
        c.browser_access = change.browser_access.unwrap_or(c.browser_access);
        c.share_updates = change.share_updates.unwrap_or(c.share_updates);
        c.auto_update = change.auto_update.unwrap_or(c.auto_update);
        c.keep_days = change.keep_days.unwrap_or(c.keep_days).clamp(1, 3650);
        if let Some(mut rules) = change.rules {
            // La lista de unidos la pone el servidor al repartirlas.
            rules.members.clear();
            rules.normalize();
            c.rules = rules;
        }
    })?;
    hub.events.emit(Signal::Hub);
    Ok(())
}

#[derive(Deserialize)]
struct UpdateNow {
    /// Aunque se corte lo que alguien esté subiendo o bajando.
    #[serde(default)]
    force: bool,
}

/// Buscar una versión nueva y, si la hay, instalarla ya.
async fn update(State(hub): Shared, _: Admin, Json(how): Json<UpdateNow>) -> Result<Json<Value>> {
    hub.updates.check(&hub).await;
    if hub.updates.view().can_install {
        if !how.force && !hub.traffic.is_calm(IN_USE) {
            return Err(Failure::new(StatusCode::CONFLICT, "inUse"));
        }
        hub.updates.install(&hub, || true).await;
    }
    Ok(Json(json!(hub.updates.view())))
}

// ── Equipos ─────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct Accept {
    /// Uno, o todos los que esperan.
    id: Option<String>,
}

async fn accept(State(hub): Shared, _: Admin, Json(which): Json<Accept>) -> Result<()> {
    hub.devices.accept(which.id.as_deref())?;
    hub.members_changed();
    Ok(())
}

#[derive(Deserialize)]
struct DeviceChange {
    label: Option<String>,
    admin: Option<bool>,
}

async fn edit_device(State(hub): Shared, _: Admin, Path(id): Path<String>, Json(change): Json<DeviceChange>) -> Result<()> {
    Ok(hub.devices.edit(&id, change.label, change.admin)?)
}

async fn remove_device(State(hub): Shared, _: Admin, Path(id): Path<String>) -> Result<()> {
    hub.devices.remove(&id)?;
    hub.members_changed();
    Ok(())
}

// ── Actividad ───────────────────────────────────────────────────────────────────

async fn activity(State(hub): Shared, _: Admin, Query(query): Query<ActivityQuery>) -> Json<ActivityPage> {
    Json(hub.activity.query(&query))
}

async fn activity_csv(State(hub): Shared, _: Admin, Query(query): Query<ActivityQuery>) -> Response {
    let name = format!("attachment; filename=\"actividad-{}.csv\"", chrono::Local::now().format("%Y-%m-%d"));
    (
        [(header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()), (header::CONTENT_DISPOSITION, name)],
        hub.activity.csv(&query),
    )
        .into_response()
}

async fn clear_activity(State(hub): Shared, _: Admin) {
    hub.activity.clear();
}

async fn stop(State(hub): Shared, _: Admin, Path(session): Path<String>) -> Result<()> {
    let devices = hub.activity.stop(&session);
    if devices.is_empty() {
        return Err(Failure::gone());
    }
    hub.events.emit(Signal::Stop { session, devices });
    Ok(())
}

// ── Almacenes ───────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
struct StoreChange {
    name: Option<String>,
    description: Option<String>,
    members_only: Option<bool>,
    only: Option<Vec<String>>,
    /// Solo al crearlo: una carpeta del servidor que ya existe.
    folder: Option<String>,
}

impl StoreChange {
    fn apply(self, store: &mut StoreConfig) -> Result<()> {
        if let Some(name) = self.name {
            store.name = text::clean_alias(&name).ok_or_else(|| Failure::bad("name", ""))?;
        }
        if let Some(description) = self.description {
            store.description = text::clean_short(&description, 300).unwrap_or_default();
        }
        store.members_only = self.members_only.unwrap_or(store.members_only);
        if let Some(only) = self.only {
            store.only =
                only.into_iter().map(|o| o.trim().to_ascii_lowercase()).filter(|o| (2..=20).contains(&o.len())).collect();
            store.only.sort();
            store.only.dedup();
            store.only.truncate(50);
        }
        Ok(())
    }
}

/// El nombre de la carpeta de un almacén nuevo: reconocible para quien la abra en el servidor.
fn folder_name(hub: &Hub, name: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_control() || r#"\/:<>"|?*"#.contains(c) { '_' } else { c }).collect();
    let base = names::clean_component(clean.trim().trim_matches('.')).unwrap_or_else(|_| "Almacén".into());
    let free = |candidate: &String| !hub.stores.dir.join(candidate).exists();
    std::iter::once(base.clone()).chain((2..).map(|i| format!("{base} {i}"))).find(free).unwrap_or(base)
}

async fn create_store(State(hub): Shared, _: Admin, Json(change): Json<StoreChange>) -> Result<Json<Value>> {
    let mut store =
        StoreConfig { id: base32::random_id()[..10].to_owned(), created: chrono::Utc::now(), ..StoreConfig::default() };
    let folder = change.folder.clone().map(|f| f.trim().trim_matches('"').to_owned()).filter(|f| !f.is_empty());
    change.apply(&mut store)?;
    if store.name.is_empty() {
        return Err(Failure::bad("name", ""));
    }
    store.folder = match folder {
        Some(folder) => hub.check_shared_folder(&folder)?,
        None => {
            let name = folder_name(&hub, &store.name);
            std::fs::create_dir_all(hub.stores.dir.join(&name))?;
            name.into()
        }
    };
    let id = store.id.clone();
    hub.change_stores(|stores| stores.push(store))?;
    Ok(Json(json!({ "id": id })))
}

async fn edit_store(State(hub): Shared, _: Admin, Path(id): Path<String>, Json(change): Json<StoreChange>) -> Result<()> {
    let mut config = StoreConfig::clone(&find(&hub, &id)?.config());
    change.apply(&mut config)?;
    hub.change_stores(|stores| {
        if let Some(store) = stores.iter_mut().find(|s| s.id == id) {
            *store = config;
        }
    })
}

/// Una carpeta que ya existía solo deja de compartirse. La de un almacén creado aquí se guarda un mes por si acaso.
async fn remove_store(State(hub): Shared, _: Admin, Path(id): Path<String>) -> Result<()> {
    let store = find(&hub, &id)?;
    let (root, external) = (store.root.clone(), store.config().folder.is_absolute());
    drop(store);
    hub.change_stores(|stores| stores.retain(|s| s.id != id))?;
    hub.stores.forget(&id);
    if !external && root.is_dir() {
        hub.retire_folder(&root)?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Order {
    ids: Vec<String>,
}

async fn order_stores(State(hub): Shared, _: Admin, Json(order): Json<Order>) -> Result<()> {
    hub.change_stores(|stores| stores.sort_by_key(|s| order.ids.iter().position(|id| *id == s.id).unwrap_or(usize::MAX)))
}

fn find(hub: &Hub, id: &str) -> Result<Arc<Store>> {
    hub.stores.find(id).ok_or_else(Failure::gone)
}

/// Un trabajo con el disco, fuera de los hilos que atienden la red. Al terminar se vuelve a mirar la carpeta.
async fn on_disk<T: Send + 'static>(store: &Arc<Store>, work: impl FnOnce(&Store) -> Result<T> + Send + 'static) -> Result<T> {
    let store = store.clone();
    let job = move || {
        let result = work(&store);
        store.refresh();
        result
    };
    tokio::task::spawn_blocking(job).await.map_err(std::io::Error::other)?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
struct UploadQuery {
    conflict: Conflict,
    /// Fecha del archivo, en milisegundos.
    modified: Option<u64>,
}

/// La fecha que dice el navegador, en milisegundos.
fn date(modified: Option<u64>) -> Option<SystemTime> {
    modified.map(|ms| SystemTime::UNIX_EPOCH + Duration::from_millis(ms.min(4_102_444_800_000)))
}

/// Dónde queda lo que se sube, si se puede recibir.
fn may_upload(store: &Store, path: &str, how: &UploadQuery, size: Option<u64>) -> Result<PathBuf> {
    let target = files::locate(&store.root, path)?;
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    if !index::is_allowed(&store.config().only, &name) {
        return Err(Failure::bad("kind", name));
    }
    if how.conflict == Conflict::Ask && target.symlink_metadata().is_ok() {
        let same = size.zip(date(how.modified)).is_some_and(|(size, date)| files::is_there(&target, size, date));
        return Err(if same { Failure::already_there() } else { Failure::conflict() });
    }
    if let (Some(size), Some(free)) = (size, crate::free_bytes(&store.root))
        && size > free
    {
        return Err(Failure::new(StatusCode::INSUFFICIENT_STORAGE, "diskFull"));
    }
    Ok(target)
}

#[derive(Deserialize)]
struct Check {
    path: String,
    size: u64,
    #[serde(flatten)]
    how: UploadQuery,
}

/// Lo que no es pequeño se pregunta antes de mandarlo: negarse con el archivo en camino corta la conexión, y el navegador
/// contaría un corte en vez del motivo.
async fn check_upload(State(hub): Shared, _: Admin, Path(id): Path<String>, Json(new): Json<Check>) -> Result<()> {
    may_upload(&*find(&hub, &id)?, &new.path, &new.how, Some(new.size)).map(drop)
}

/// El cuerpo de la petición es el archivo tal cual.
async fn upload(
    State(hub): Shared,
    _: Admin,
    Path((id, path)): Path<(String, String)>,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    body: axum::body::Body,
) -> Result<Json<Value>> {
    let store = find(&hub, &id)?;
    let target = may_upload(&store, &path, &query, super::length_of(&headers))?;
    let mut upload = Upload::create(&target).await?;
    let mut writer = tokio::io::BufWriter::with_capacity(1 << 20, &mut upload.file);
    let mut body = body.into_data_stream();
    while let Some(chunk) = body.next().await {
        // Si se corta a mitad, lo escrito se descarta solo.
        let chunk = chunk.map_err(|_| Failure::bad("interrupted", ""))?;
        hub.traffic.moved();
        writer.write_all(&chunk).await?;
    }
    let _saving = hub.traffic.saving();
    writer.flush().await?;
    let placed = upload.finish(store.root.clone(), target, date(query.modified), query.conflict).await?;
    // Suben muchos seguidos: el índice se rehace cuando se calman.
    store.refresh_soon();
    Ok(Json(json!({ "name": placed.file_name().unwrap_or_default().to_string_lossy() })))
}

#[derive(Deserialize)]
struct NewFolder {
    path: String,
}

async fn create_folder(State(hub): Shared, _: Admin, Path(id): Path<String>, Json(new): Json<NewFolder>) -> Result<()> {
    on_disk(&find(&hub, &id)?, move |store| Ok(std::fs::create_dir(files::locate(&store.root, &new.path)?)?)).await
}

#[derive(Deserialize)]
struct Move {
    paths: Vec<String>,
    /// Carpeta de destino ("" es la raíz)…
    #[serde(default)]
    to: String,
    /// …o, con un solo elemento, su nombre nuevo en la misma carpeta.
    name: Option<String>,
    #[serde(default)]
    conflict: Conflict,
}

async fn move_items(State(hub): Shared, _: Admin, Path(id): Path<String>, Json(order): Json<Move>) -> Result<()> {
    let store = find(&hub, &id)?;
    let moved = on_disk(&store, move |store| {
        let mut moved = Vec::new();
        for path in &order.paths {
            let from = files::resolve(&store.root, path)?;
            let (parent, own_name) = path.rsplit_once('/').unwrap_or(("", path));
            let (folder, name) = order.name.as_deref().map_or((order.to.as_str(), own_name), |name| (parent, name));
            let wanted = if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") };
            if wanted == *path {
                continue;
            }
            if format!("{wanted}/").starts_with(&format!("{path}/")) && from.is_dir() {
                return Err(Failure::bad("inside", "Una carpeta no cabe dentro de sí misma."));
            }
            if from.is_file() && !index::is_allowed(&store.config().only, name) {
                return Err(Failure::bad("kind", name));
            }
            let placed = files::place(&store.root, &from, &files::locate(&store.root, &wanted)?, order.conflict)?;
            let relative = placed.strip_prefix(&store.root).unwrap_or(&placed);
            let to = relative.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            store.moved(path, &to);
            moved.push((path.clone(), to));
        }
        Ok(moved)
    })
    .await?;
    // Lo fijado sigue fijado en su lugar nuevo.
    let follows = |pinned: &str, from: &str| pinned == from || pinned.starts_with(&format!("{from}/"));
    if moved.iter().any(|(from, _)| store.config().pinned.iter().any(|p| follows(p, from))) {
        hub.change_stores(|stores| {
            for store in stores.iter_mut().filter(|s| s.id == id) {
                for (from, to) in &moved {
                    let pinned = std::mem::take(&mut store.pinned);
                    let rename = |p: String| if follows(&p, from) { format!("{to}{}", &p[from.len()..]) } else { p };
                    store.pinned = pinned.into_iter().map(rename).collect();
                }
            }
        })?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Items {
    paths: Vec<String>,
    #[serde(default)]
    pinned: bool,
}

/// A la papelera. Devuelve lo borrado, para poder deshacer.
async fn delete_items(
    State(hub): Shared,
    _: Admin,
    Path(id): Path<String>,
    Json(items): Json<Items>,
) -> Result<Json<Vec<Discarded>>> {
    let store = find(&hub, &id)?;
    let discarded = on_disk(&store, move |store| {
        items
            .paths
            .iter()
            .map(|path| files::discard(&store.root, &files::resolve(&store.root, path)?))
            .collect::<Result<Vec<_>>>()
    });
    Ok(Json(discarded.await?))
}

async fn pin(State(hub): Shared, _: Admin, Path(id): Path<String>, Json(items): Json<Items>) -> Result<()> {
    hub.change_stores(|stores| {
        if let Some(store) = stores.iter_mut().find(|s| s.id == id) {
            for path in items.paths {
                if items.pinned {
                    store.pinned.insert(path);
                } else {
                    store.pinned.remove(&path);
                }
            }
        }
    })?;
    find(&hub, &id)?.announce();
    Ok(())
}

async fn trash(State(hub): Shared, _: Admin, Path(id): Path<String>) -> Result<Json<Vec<Discarded>>> {
    Ok(Json(files::trash(&find(&hub, &id)?.root)))
}

async fn restore(State(hub): Shared, _: Admin, Path((id, item)): Path<(String, String)>) -> Result<()> {
    on_disk(&find(&hub, &id)?, move |store| files::restore(&store.root, &item)).await
}

async fn purge(State(hub): Shared, _: Admin, Path((id, item)): Path<(String, String)>) -> Result<()> {
    on_disk(&find(&hub, &id)?, move |store| files::purge(&store.root, Some(&item))).await
}

async fn empty_trash(State(hub): Shared, _: Admin, Path(id): Path<String>) -> Result<()> {
    on_disk(&find(&hub, &id)?, |store| files::purge(&store.root, None)).await
}

/// El registro del servidor, para pedir ayuda.
pub async fn log_file(State(hub): Shared, _: Admin) -> Result<Response> {
    let file = tokio::fs::File::open(hub.paths.log_dir().join(crate::LOG_FILE)).await?;
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], axum::body::Body::from_stream(ReaderStream::new(file)))
        .into_response())
}
