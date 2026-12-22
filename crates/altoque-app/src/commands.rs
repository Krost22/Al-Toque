//! Lo que las páginas pueden pedir. Los archivos se nombran por lo que son («el archivo 2 de este mensaje»), no por su ruta.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use altoque_core::pairing::PairingOutcome;
use altoque_core::security::visuals;
use altoque_core::storage::{ConflictPolicy, groups};
use altoque_core::transfer::{Target, kinds};
use altoque_core::{Agent, Destination, Error, codes};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{State, WebviewWindow};
use tokio::task::spawn_blocking;

use crate::app::App;
use crate::people::outcome_name;
use crate::state::{self, Message, Recent, Topic, parse_mode};
use crate::{rehearsal, system};

type Here<'a> = State<'a, Arc<App>>;

/// Por qué no se pudo. La página lo dice con palabras.
#[derive(Debug, Serialize)]
pub struct Failure {
    code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

type Result<T = ()> = std::result::Result<T, Failure>;

fn failure(code: &str) -> Failure {
    Failure { code: code.to_owned(), detail: None }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self { code: error.to_code().into_owned(), detail: Some(error.to_string()) }
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Error::disk(error).into()
    }
}

// ── Leer ────────────────────────────────────────────────────────────────────────

#[tauri::command]
pub fn read(app: Here, topics: Vec<Topic>) -> Vec<(Topic, Value)> {
    topics.into_iter().map(|t| (t, app.read(t))).collect()
}

/// La página ya se dibujó: su ventana puede aparecer.
#[tauri::command]
pub fn ready(app: Here, window: WebviewWindow) {
    app.page_ready(window.label());
}

/// Esta ventana tiene el foco y muestra esa conversación (o ninguna).
#[tauri::command]
pub fn watch(app: Here, window: WebviewWindow, peer: Option<String>) {
    app.watch(window.label(), peer);
}

// ── Enviar ──────────────────────────────────────────────────────────────────────

#[tauri::command]
pub fn send(app: Here, to: Vec<String>, paths: Option<Vec<PathBuf>>, message: Option<String>) {
    let paths = paths.unwrap_or_else(|| {
        let pending = app.pending_paths();
        app.clear_pending();
        pending
    });
    app.send_to(to.into_iter().map(Destination::Peer).collect(), paths, message);
}

#[tauri::command]
pub fn set_pending(app: Here, paths: Vec<PathBuf>) {
    app.set_pending(paths);
}

/// El diálogo del sistema para elegir archivos o carpetas. Vacío si se cierra sin elegir.
async fn pick(window: &WebviewWindow, title: &str, folders: bool) -> Vec<PathBuf> {
    if rehearsal::is_on() {
        return rehearsal::chosen();
    }
    let dialog = rfd::AsyncFileDialog::new().set_parent(window).set_title(title);
    let chosen = if folders { dialog.pick_folders().await } else { dialog.pick_files().await };
    chosen.unwrap_or_default().into_iter().map(|f| f.path().to_owned()).collect()
}

/// El diálogo para elegir dónde guardar algo.
async fn pick_place(window: &WebviewWindow, title: &str, start: Option<PathBuf>) -> Option<PathBuf> {
    if rehearsal::is_on() {
        return rehearsal::chosen().into_iter().next();
    }
    let dialog = rfd::AsyncFileDialog::new().set_parent(window).set_title(title);
    let dialog = start.into_iter().fold(dialog, |dialog, folder| dialog.set_directory(folder));
    dialog.pick_folder().await.map(|folder| folder.path().to_owned())
}

/// Elige qué enviar. Con `to`, lo elegido sale directo hacia esas personas. Falso si no se eligió nada.
#[tauri::command]
pub async fn choose(app: Here<'_>, window: WebviewWindow, folder: bool, to: Option<Vec<String>>) -> Result<bool> {
    let title = if folder {
        app.t("Elige las carpetas que quieres enviar", "Choose the folders to send")
    } else {
        app.t("Elige lo que quieres enviar", "Choose what to send")
    };
    let chosen = pick(&window, title, folder).await;
    let some = !chosen.is_empty();
    match to {
        Some(people) => app.send_to(people.into_iter().map(Destination::Peer).collect(), chosen, None),
        None if some => app.set_pending(chosen),
        None => {}
    }
    Ok(some)
}

#[tauri::command]
pub fn cancel(app: Here, id: String) {
    if let Some(info) = app.agent.activity.find(&id) {
        info.cancel.cancel();
    }
}

#[tauri::command]
pub fn retry(app: Here, id: String) -> Result {
    let info = app.find_shown(&id).ok_or_else(|| failure(codes::GONE))?;
    let details = info.details();
    let peer = details.peer_id.ok_or_else(|| failure(codes::UNREACHABLE))?;
    app.sending.forget(&id);
    app.corner.remove(&format!("transfer:{id}"));
    app.touch(Topic::Transfers);
    app.touch(Topic::Corner);
    if app.retry(&peer, details.sources, details.message) { Ok(()) } else { Err(failure(codes::GONE)) }
}

#[tauri::command]
pub fn forget_transfer(app: Here, id: String) {
    app.sending.forget(&id);
    app.touch(Topic::Transfers);
}

/// Lo recibido: abre el archivo si es uno solo, o la carpeta con lo que llegó.
#[tauri::command]
pub async fn open_received(app: Here<'_>, id: String, folder: bool, sure: bool) -> Result {
    let details = app.find_shown(&id).ok_or_else(|| failure(codes::GONE))?.details();
    match details.completed.as_slice() {
        [one] if !folder => open_file(one.clone(), sure).await,
        [first, ..] => reveal(details.folder.filter(|_| details.completed.len() > 1).unwrap_or_else(|| first.clone())).await,
        [] => Err(failure(codes::GONE)),
    }
}

/// `sure`: la persona ya confirmó que quiere abrir un programa.
async fn open_file(path: PathBuf, sure: bool) -> Result {
    if !path.exists() {
        return Err(failure(codes::GONE));
    }
    if kinds::is_dangerous(&path.to_string_lossy()) && !sure {
        return Err(failure("dangerous"));
    }
    run(move || system::open(path.as_os_str())).await
}

async fn reveal(path: PathBuf) -> Result {
    // Si el archivo ya no está, al menos su carpeta.
    let there = if path.exists() { Some(path) } else { path.parent().filter(|p| p.is_dir()).map(Path::to_path_buf) };
    let there = there.ok_or_else(|| failure(codes::GONE))?;
    run(move || system::reveal(&there)).await
}

async fn run(work: impl FnOnce() -> std::io::Result<()> + Send + 'static) -> Result {
    spawn_blocking(work).await.map_err(|_| failure(codes::IO))?.map_err(Failure::from)
}

// ── Lo último ───────────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn history(app: Here<'_>) -> Result<Vec<Recent>> {
    let app = app.inner().clone();
    spawn_blocking(move || state::recent(&app, usize::MAX)).await.map_err(|_| failure(codes::IO))
}

#[tauri::command]
pub fn retry_recent(app: Here, id: String) -> Result {
    let entry = app.find_recent(&id).ok_or_else(|| failure(codes::GONE))?;
    let paths = entry.paths.unwrap_or_default().into_iter().map(PathBuf::from).collect();
    if app.retry(&entry.peer_id, paths, None) { Ok(()) } else { Err(failure(codes::GONE)) }
}

#[tauri::command]
pub async fn reveal_recent(app: Here<'_>, id: String) -> Result {
    let entry = app.find_recent(&id).ok_or_else(|| failure(codes::GONE))?;
    let first = entry.first_file.or(entry.folder).ok_or_else(|| failure(codes::GONE))?;
    reveal(first.into()).await
}

#[tauri::command]
pub fn clear_history(app: Here) {
    app.agent.shared.history.clear();
    app.touch(Topic::Recent);
}

// ── Ofertas ─────────────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    accept: bool,
    #[serde(default)]
    skip: HashSet<String>,
    #[serde(default)]
    block: bool,
    /// De aquí en adelante, aceptar sin preguntar lo que mande.
    #[serde(default)]
    always: bool,
}

#[tauri::command]
pub fn answer_offer(app: Here, id: String, answer: Answer) {
    let Some(offer) = app.offers().into_iter().find(|o| o.transfer.id == id) else { return };
    if answer.always && offer.trusted {
        let _ = app.agent.shared.trust.update(&offer.peer_id, |t| t.auto_accept = true);
    }
    if answer.accept {
        offer.accept(app.offer_folder(&id), answer.skip);
    } else {
        offer.decline(answer.block);
    }
    app.prune_offers();
}

#[tauri::command]
pub async fn choose_offer_folder(app: Here<'_>, window: WebviewWindow, id: String) -> Result {
    let title = app.t("¿Dónde lo guardo?", "Where should it go?");
    if let Some(folder) = pick_place(&window, title, None).await {
        app.set_offer_folder(&id, folder);
    }
    Ok(())
}

// ── La esquina ──────────────────────────────────────────────────────────────────

#[tauri::command]
pub fn fit(app: Here, height: f64) {
    app.fit_corner(height);
}

#[tauri::command]
pub fn dismiss(app: Here, key: String) {
    app.corner.remove(&key);
    app.touch(Topic::Corner);
}

#[tauri::command]
pub async fn send_copied(app: Here<'_>, peer: String) -> Result {
    app.send_copied(&peer);
    Ok(())
}

/// De «¿lo envío?» a «¿a quién?».
#[tauri::command]
pub fn pick_copied(app: Here) {
    app.show_copied("pick");
}

// ── Conectarse ──────────────────────────────────────────────────────────────────

/// A quién se encontró con un código o una dirección: se guarda aquí mientras la persona decide.
#[derive(Default)]
pub struct Found(Mutex<Option<Target>>);

#[tauri::command]
pub async fn find(app: Here<'_>, found: State<'_, Found>, text: String) -> Result<Value> {
    let by_code = Agent::target_for_code(&text);
    let verified = by_code.is_some();
    let target = match by_code {
        Some(target) => Some(target),
        None => Agent::target_for_address(&text).await,
    };
    let target = target.ok_or_else(|| failure("invalid"))?;
    let (id, hub) = app.agent.probe(&target).await?;
    if id == app.agent.shared.identity.device_id {
        return Err(failure("self"));
    }
    let peer = app.agent.shared.peers.find(&id);
    let name = peer.as_ref().map(|p| p.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| visuals::short_code(&id));
    let answer = json!({
        "id": id,
        "hub": hub,
        "name": name,
        "character": visuals::avatar(peer.as_ref().and_then(|p| p.avatar.as_deref()), &id),
        "color": visuals::color_hex(&id),
        "shortCode": visuals::short_code(&id),
        "symbols": visuals::symbols(&id),
        "trusted": app.agent.shared.trust.contains(&id),
        // El código lleva la huella de la clave; una dirección suelta no comprueba nada.
        "verified": verified,
    });
    *found.0.lock() = Some(Target { expected_id: Some(id), name, ..target });
    Ok(answer)
}

/// Manda lo que espera destino a quien se acaba de encontrar, sin emparejar.
#[tauri::command]
pub fn send_to_found(app: Here, found: State<Found>, message: Option<String>) -> Result {
    let target = found.0.lock().clone().ok_or_else(|| failure(codes::UNREACHABLE))?;
    let paths = app.pending_paths();
    app.clear_pending();
    app.send_to(vec![target.into()], paths, message);
    Ok(())
}

/// Pide conectarse con alguien. Vuelve cuando los dos respondieron. `keep`: lo pendiente sale solo al quedar conectados.
#[tauri::command]
pub async fn pair(
    app: Here<'_>,
    found: State<'_, Found>,
    peer: String,
    keep: bool,
    message: Option<String>,
) -> Result<&'static str> {
    let known = found.0.lock().clone().filter(|t| t.expected_id.as_deref() == Some(&peer));
    let target = match known {
        Some(target) => Some(target),
        None => app.agent.locate(&peer, std::time::Duration::from_secs(2)).await,
    };
    let target = target.ok_or_else(|| failure(codes::UNREACHABLE))?;
    if keep {
        app.sending.wait_for_pairing(&peer, app.pending_paths(), message);
    }
    let outcome = app.agent.pairing.pair_with(target.addr, Some(peer.clone())).await;
    if outcome == PairingOutcome::Paired {
        app.clear_pending();
    } else {
        app.sending.take_waiting(&peer);
    }
    Ok(outcome_name(outcome))
}

#[tauri::command]
pub fn answer_pairing(app: Here, peer: String, matches: bool) {
    app.answer_prompt(&peer, matches);
}

#[tauri::command]
pub fn pairing_window(app: Here, open: bool) {
    if open {
        app.agent.open_pairing();
    } else {
        app.agent.close_pairing();
    }
    app.touch(Topic::Pairing);
}

// ── Compañeros y grupos ─────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactChange {
    /// Vacío: vuelve al nombre que se puso esa persona.
    name: Option<String>,
    favorite: Option<bool>,
    auto_accept: Option<bool>,
}

#[tauri::command]
pub fn change_contact(app: Here, peer: String, change: ContactChange) -> Result {
    app.agent.shared.trust.update(&peer, |t| {
        if let Some(name) = change.name {
            t.local_name = altoque_core::text::clean_alias(&name).filter(|n| *n != t.alias);
        }
        t.favorite = change.favorite.unwrap_or(t.favorite);
        t.auto_accept = change.auto_accept.unwrap_or(t.auto_accept);
    })?;
    app.touch(Topic::People);
    Ok(())
}

#[tauri::command]
pub fn forget_contact(app: Here, peer: String, block: bool) -> Result {
    app.unpin(&peer);
    app.agent.forget_peer(&peer)?;
    if block {
        app.agent.shared.block(&peer);
    }
    app.touch(Topic::People);
    Ok(())
}

#[tauri::command]
pub fn answer_merge(app: Here, accept: bool) {
    app.answer_merge(accept);
}

/// Crea o cambia un grupo; sin `id`, uno nuevo.
#[tauri::command]
pub fn save_group(app: Here, id: Option<String>, name: String, members: Vec<String>) -> Result {
    let mut done = false;
    app.agent.shared.update_settings(|s| {
        let all = s.contact_groups.get_or_insert_default();
        done = match &id {
            Some(id) => groups::edit(all, id, |g| (g.name, g.members) = (name, members)),
            None => groups::create(all, &name, members).is_some(),
        };
    });
    app.touch(Topic::People);
    if done { Ok(()) } else { Err(failure("group")) }
}

#[tauri::command]
pub fn remove_group(app: Here, id: String) {
    app.agent.shared.update_settings(|s| s.contact_groups.get_or_insert_default().retain(|g| g.id != id));
    app.touch(Topic::People);
}

// ── Conversaciones ──────────────────────────────────────────────────────────────

/// Los últimos mensajes; con `before`, los anteriores a ese.
#[tauri::command]
pub fn messages(app: Here, peer: String, before: Option<String>, most: usize) -> Value {
    let mut all = app.agent.chats.messages(&peer);
    if let Some(at) = before.and_then(|id| all.iter().position(|m| m.id == id)) {
        all.truncate(at);
    }
    let start = all.len().saturating_sub(most);
    let shown: Vec<Message> = all.drain(start..).map(|m| state::message(&app, &peer, m)).collect();
    json!({ "messages": shown, "more": start > 0, "linked": app.agent.links.is_linked(&peer) })
}

#[tauri::command]
pub fn say(app: Here, peer: String, text: String) -> bool {
    app.agent.send_chat(&peer, &text).is_some()
}

#[tauri::command]
pub async fn paste(app: Here<'_>, peer: String) -> Result<bool> {
    let app = app.inner().clone();
    spawn_blocking(move || app.paste_into(&peer)).await.map_err(|_| failure(codes::IO))
}

#[tauri::command]
pub fn clear_chat(app: Here, peer: String) {
    app.agent.chats.clear(&peer);
}

#[tauri::command]
pub async fn open_chat_file(app: Here<'_>, peer: String, message: String, index: usize, folder: bool, sure: bool) -> Result {
    let path = app.chat_file(&peer, &message, index).ok_or_else(|| failure(codes::GONE))?;
    if folder { reveal(path).await } else { open_file(path, sure).await }
}

/// Todas las fotos de una conversación, para pasar de una a otra.
#[tauri::command]
pub async fn photos(app: Here<'_>, peer: String) -> Result<Vec<Value>> {
    let app = app.inner().clone();
    let list = move || {
        let mut found = Vec::new();
        for message in app.agent.chats.messages(&peer) {
            for (index, file) in message.files.unwrap_or_default().into_iter().enumerate() {
                if kinds::categorize(&file.name).family() != "image" {
                    continue;
                }
                let Some(meta) = file.path.as_deref().and_then(|p| std::fs::metadata(p).ok()) else { continue };
                found.push(json!({
                    "path": format!("{}/{index}", message.id),
                    "name": file.name,
                    "size": meta.len(),
                    "modified": message.time,
                    "kind": "image",
                }));
            }
        }
        found
    };
    spawn_blocking(list).await.map_err(|_| failure(codes::IO))
}

// ── Ajustes ─────────────────────────────────────────────────────────────────────

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SettingsChange {
    name: Option<String>,
    avatar: Option<String>,
    language: Option<String>,
    animation_mode: Option<String>,
    conflict_policy: Option<ConflictPolicy>,
    sounds: Option<bool>,
    start_with_system: Option<bool>,
    shell_integration: Option<bool>,
    exclude_virtual_adapters: Option<bool>,
    allow_public_networks: Option<bool>,
    visible_nearby: Option<bool>,
    keep_on_top: Option<bool>,
    copy_send_enabled: Option<bool>,
    copy_send_offer: Option<bool>,
    /// Vacío: preguntar cada vez.
    copy_send_target: Option<String>,
    auto_update: Option<bool>,
    welcome_done: Option<bool>,
    tutorial_done: Option<bool>,
}

#[tauri::command]
pub fn change_settings(app: Here, change: SettingsChange) {
    let c = change;
    let opens_public = c.allow_public_networks == Some(true);
    app.change_settings(|s| {
        macro_rules! apply {
            ($($field:ident),*) => { $(if let Some(value) = c.$field { s.$field = value; })* };
        }
        if let Some(name) = c.name.as_deref().and_then(altoque_core::text::clean_alias) {
            s.alias = name;
        }
        if let Some(avatar) = c.avatar {
            s.avatar = Some(avatar);
        }
        if let Some(target) = c.copy_send_target {
            s.copy_send_target = Some(target).filter(|t| !t.is_empty());
        }
        apply!(
            language,
            animation_mode,
            conflict_policy,
            sounds,
            start_with_system,
            shell_integration,
            exclude_virtual_adapters,
            allow_public_networks,
            visible_nearby,
            keep_on_top,
            copy_send_enabled,
            copy_send_offer,
            auto_update,
            welcome_done,
            tutorial_done
        );
    });
    if opens_public {
        open_public_firewall(&app);
    }
}

/// Falso si una regla del servidor de la red no deja abrirse a todos.
#[tauri::command]
pub fn set_mode(app: Here, mode: String) -> bool {
    parse_mode(&mode).is_some_and(|mode| app.agent.set_receive_mode(mode))
}

/// Recibir en esta red pública hasta cerrar la app.
#[tauri::command]
pub fn allow_network(app: Here) {
    app.agent.allow_public_network();
    open_public_firewall(&app);
}

/// Windows bloquea por su cuenta lo que llega en redes públicas: se le pide permiso una sola vez.
fn open_public_firewall(app: &Arc<App>) {
    if !cfg!(windows) || system::is_isolated() || app.settings().public_firewall_rule_added {
        return;
    }
    let app = app.clone();
    app.agent.shared.runtime.clone().spawn_blocking(move || {
        if system::request_firewall(app.settings().port(), true) {
            app.agent.shared.update_settings(|s| s.public_firewall_rule_added = true);
        }
    });
}

#[tauri::command]
pub async fn allow_firewall(app: Here<'_>) -> Result<bool> {
    let settings = app.settings();
    spawn_blocking(move || system::request_firewall(settings.port(), settings.allow_public_networks))
        .await
        .map_err(|_| failure(codes::IO))
}

#[tauri::command]
pub async fn choose_receive_folder(app: Here<'_>, window: WebviewWindow) -> Result {
    let title = app.t("¿Dónde guardo lo que recibas?", "Where should received files go?");
    if let Some(folder) = pick_place(&window, title, Some(app.settings().receive_folder)).await {
        app.change_settings(|s| s.receive_folder = folder);
    }
    Ok(())
}

#[tauri::command]
pub async fn open_receive_folder(app: Here<'_>) -> Result {
    let folder = app.settings().receive_folder;
    std::fs::create_dir_all(&folder)?;
    run(move || system::open(folder.as_os_str())).await
}

/// Una identidad nueva: los compañeros tendrán que volver a conectarse.
#[tauri::command]
pub fn reset_identity(app: Here) -> Result {
    app.agent.reset_identity()?;
    app.restart();
    Ok(())
}

// ── El servidor de la red ───────────────────────────────────────────────────────

#[tauri::command]
pub async fn hub_join(app: Here<'_>, hub: String) -> Result<String> {
    Ok(app.agent.hub.join(&hub).await?)
}

#[tauri::command]
pub async fn hub_leave(app: Here<'_>) -> Result {
    app.agent.hub.leave().await;
    app.touch(Topic::Hubs);
    Ok(())
}

/// Lo que hay en una carpeta de un almacén. `query`: los mismos filtros que en la página del servidor.
#[tauri::command]
pub async fn store_items(app: Here<'_>, hub: String, store: String, query: BTreeMap<String, Value>) -> Result<Value> {
    let address = app.agent.hub.address(&hub)?;
    let text = |value: &Value| value.as_str().map_or_else(|| value.to_string(), str::to_owned);
    let query: Vec<_> = query
        .iter()
        .map(|(k, v)| (k, text(v)))
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{k}={}", altoque_core::hub::encode_path(&v).replace('/', "%2F")))
        .collect();
    let path = format!("/api/stores/{}/items?{}", altoque_core::hub::encode_path(&store), query.join("&"));
    Ok(app.agent.hub.http.get_json(&address, &path).await?)
}

#[tauri::command]
pub fn store_download(app: Here, hub: String, store: String, paths: Vec<String>) {
    app.agent.download(&hub, &store, paths);
}

/// La página del servidor en el navegador, por ejemplo para administrarlo.
#[tauri::command]
pub async fn open_hub_page(app: Here<'_>, hub: String, admin: bool) -> Result {
    let address = app.agent.hub.address(&hub)?;
    let url = format!("http://{}/{}", address.addr, if admin { "admin" } else { "" });
    run(move || system::open(OsStr::new(&url))).await
}

// ── Ventanas y sistema ──────────────────────────────────────────────────────────

#[tauri::command]
pub fn show_panel(app: Here, route: String) {
    app.show_panel(&route);
}

#[tauri::command]
pub fn reset_panel(app: Here) {
    app.reset_panel();
}

#[tauri::command]
pub fn pin(app: Here, peer: String) -> bool {
    app.pin(&peer)
}

#[tauri::command]
pub fn unpin(app: Here, peer: String) {
    app.unpin(&peer);
}

#[tauri::command]
pub fn collapse(app: Here, peer: String, on: bool) {
    app.collapse_chat(&peer, on);
}

#[tauri::command]
pub fn view_photo(app: Here, peer: String, path: String) {
    app.open_viewer(&format!("/{peer}/{path}"));
}

#[tauri::command]
pub async fn close_window(window: WebviewWindow) {
    let _ = window.close();
}

/// Guarda una copia de una foto donde la persona elija.
#[tauri::command]
pub async fn save_photo(app: Here<'_>, window: WebviewWindow, peer: String, message: String, index: usize) -> Result {
    let path = app.chat_file(&peer, &message, index).filter(|p| p.is_file()).ok_or_else(|| failure(codes::GONE))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if let Some(target) = rfd::AsyncFileDialog::new().set_parent(&window).set_file_name(name).save_file().await {
        tokio::fs::copy(path, target.path()).await?;
    }
    Ok(())
}

/// Solo páginas web: un mensaje no puede abrir otra cosa.
#[tauri::command]
pub async fn open_link(url: String) -> Result {
    let parsed = tauri::Url::parse(&url).ok().filter(|u| matches!(u.scheme(), "http" | "https"));
    let url = parsed.ok_or_else(|| failure("invalid"))?;
    run(move || system::open(OsStr::new(url.as_str()))).await
}

#[tauri::command]
pub fn check_update(app: Here) {
    app.updates.check(&app);
}

#[tauri::command]
pub async fn install_update(app: Here<'_>) -> Result {
    app.updates.install(&app).await.map_err(|_| failure("update"))
}

#[tauri::command]
pub fn update_seen(app: Here) {
    app.updates.seen(&app);
}

#[tauri::command]
pub fn quit(app: Here) {
    app.quit();
}

#[tauri::command]
pub fn is_busy(app: Here) -> bool {
    app.is_busy()
}
