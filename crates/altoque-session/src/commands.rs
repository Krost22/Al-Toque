//! Lo que las páginas pueden pedir. Los archivos se nombran por lo que son («el archivo 2 de este mensaje»), no por su ruta.
//!
//! Cada aparato atiende primero lo suyo (mover una ventana, fijar un chat) y deja el resto a [`invoke`].

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use altoque_core::hub::encode_path;
use altoque_core::pairing::PairingOutcome;
use altoque_core::portraits::{Draft, Square};
use altoque_core::security::visuals;
use altoque_core::storage::{ConflictPolicy, groups};
use altoque_core::text::clean_alias;
use altoque_core::transfer::{Target, kinds};
use altoque_core::{Agent, Destination, Error, codes, info};
use chrono::Utc;
use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::task::spawn_blocking;

use crate::host::Pick;
use crate::people::outcome_name;
use crate::session::Session;
use crate::state::{self, Topic, parse_mode};

/// Por qué no se pudo. La página lo dice con palabras.
#[derive(Debug, Serialize)]
pub struct Failure {
    code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

pub type Result<T = ()> = std::result::Result<T, Failure>;

pub fn failure(code: &str) -> Failure {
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

/// Lo que trae un pedido.
pub fn arguments<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|error| Failure { code: "arguments".into(), detail: Some(error.to_string()) })
}

/// La respuesta, lista para la página.
pub fn answer(result: Result<impl Serialize>) -> Result<Value> {
    result.map(|value| serde_json::to_value(value).unwrap_or_default())
}

/// Un trabajo de disco, fuera de los hilos que atienden la red.
pub async fn apart<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    spawn_blocking(work).await.map_err(|_| failure(codes::IO))
}

/// Una tabla de pedidos: cómo se llama cada uno, qué trae y qué se hace. Vale `None` si ahí no está.
#[macro_export]
macro_rules! routes {
    ($name:expr, $given:expr; $($command:ident($($field:ident: $kind:ty),*) => $work:expr,)*) => {
        match $name {
            $(stringify!($command) => {
                #[derive(serde::Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct Arguments { $($field: $kind,)* }
                Some(match $crate::commands::arguments($given) {
                    Ok(Arguments { $($field,)* }) => $crate::commands::answer($work),
                    Err(problem) => Err(problem),
                })
            })*
            _ => None,
        }
    };
}

/// Hace lo que pide `page`.
#[allow(clippy::unit_arg)] // Cada pedido en su línea, devuelva algo o no.
pub async fn invoke(on: &Arc<Session>, page: &str, name: &str, given: Value) -> Result<Value> {
    let done = routes!(name, given;
        read(topics: Vec<Topic>) => Ok(topics.into_iter().map(|t| (t, on.read(t))).collect::<Vec<_>>()),
        // Esta página tiene el foco y muestra esa conversación (o ninguna).
        watch(peer: Option<String>) => Ok(on.watch(page, peer)),

        // ── Enviar
        send(to: Vec<String>, paths: Option<Vec<PathBuf>>, message: Option<String>) => Ok(send(on, to, paths, message)),
        set_pending(paths: Vec<PathBuf>) => Ok(on.set_pending(paths)),
        choose(what: Pick, to: Option<Vec<String>>) => Ok(choose(on, page, what, to).await),
        cancel(id: String) => Ok(cancel(on, &id)),
        retry(id: String) => retry(on, &id),
        forget_transfer(id: String) => Ok(forget_transfer(on, &id)),
        open_received(id: String, folder: bool, sure: bool) => open_received(on, &id, folder, sure).await,

        // ── Lo último
        history() => history(on).await,
        retry_recent(id: String) => retry_recent(on, id).await,
        reveal_recent(id: String) => reveal_recent(on, &id).await,
        clear_history() => Ok(clear_history(on)),

        // ── Ofertas y tarjetas
        answer_offer(id: String, answer: Answer) => Ok(answer_offer(on, &id, answer)),
        choose_offer_folder(id: String) => Ok(choose_offer_folder(on, page, &id).await),
        dismiss(key: String) => Ok(dismiss(on, &key)),

        // ── Conectarse
        find(text: String) => find(on, &text).await,
        send_to_found(message: Option<String>) => send_to_found(on, message),
        pair(peer: String, keep: bool, message: Option<String>) => Ok(outcome_name(pair(on, &peer, keep, message).await)),
        answer_pairing(peer: String, matches: bool) => Ok(on.answer_prompt(&peer, matches)),
        leave_pairing(peer: String) => Ok(on.leave_pairing(&peer)),
        pairing_window(open: bool) => Ok(pairing_window(on, open)),

        // ── Compañeros y grupos
        change_contact(peer: String, change: ContactChange) => change_contact(on, &peer, change),
        forget_contact(peer: String, block: bool) => forget_contact(on, &peer, block),
        answer_merge(accept: bool) => Ok(on.answer_merge(accept)),
        save_group(id: Option<String>, name: String, members: Vec<String>) => save_group(on, id, name, members),
        remove_group(id: String) => Ok(remove_group(on, &id)),

        // ── Conversaciones
        messages(peer: String, before: Option<String>, most: usize) => Ok(messages(on, &peer, before, most)),
        say(peer: String, text: String) => Ok(on.agent.send_chat(&peer, &text).is_some()),
        clear_chat(peer: String) => Ok(on.agent.chats.clear(&peer)),
        open_chat_file(peer: String, message: String, index: usize, folder: bool, sure: bool) =>
            open_chat_file(on, on.chat_file(&peer, &message, index), folder, sure).await,
        photos(peer: String) => photos(on, peer).await,

        // ── Ajustes
        change_settings(change: SettingsChange) => Ok(change_settings(on, change)),
        // Primero se elige la imagen y después qué parte de ella queda. Sin ninguna, vuelve a verse el personaje.
        choose_portrait() => choose_portrait(on, page).await,
        set_portrait(square: Option<Square>) => set_portrait(on, square).await,
        // Falso si una regla del servidor de la red no deja abrirse a todos.
        set_mode(mode: String) => Ok(parse_mode(&mode).is_some_and(|mode| on.agent.set_receive_mode(mode))),
        allow_network() => Ok(on.agent.allow_public_network()),
        choose_receive_folder() => Ok(choose_receive_folder(on, page).await),
        open_receive_folder() => open_receive_folder(on).await,
        reset_identity() => reset_identity(on),

        // ── El servidor de la red
        hub_join(hub: String) => on.agent.hub.join(&hub).await.map_err(Failure::from),
        hub_leave() => Ok(hub_leave(on).await),
        store_items(hub: String, store: String, query: BTreeMap<String, Value>) => store_items(on, &hub, &store, query).await,
        store_download(hub: String, store: String, paths: Vec<String>) => Ok(drop(on.agent.download(&hub, &store, paths))),
        open_hub_page(hub: String, admin: bool) => open_hub_page(on, &hub, admin).await,

        // ── La app
        show_panel(route: String) => Ok(on.host().show_panel(&route)),
        open_link(url: String) => open_link(on, url).await,
        check_update() => Ok(on.updates.check(on)),
        install_update() => on.updates.install(on).await.map_err(|_| failure("update")),
        update_seen() => Ok(on.updates.seen(on)),
        is_busy() => Ok(on.is_busy()),
    );
    done.unwrap_or_else(|| Err(failure("unknown")))
}

// ── Enviar ──────────────────────────────────────────────────────────────────────

/// Sin `paths`, lo que esperaba destino.
fn send(on: &Arc<Session>, to: Vec<String>, paths: Option<Vec<PathBuf>>, message: Option<String>) {
    let to = to.into_iter().map(Destination::Peer).collect();
    match paths {
        Some(paths) => on.send_to(to, paths, message),
        None => {
            if let Some(what) = on.take_pending() {
                on.send_pending(to, what, message);
            }
        }
    }
}

/// Elige qué enviar. Con `to`, lo elegido sale directo hacia esas personas. Falso si no se eligió nada.
async fn choose(on: &Arc<Session>, page: &str, what: Pick, to: Option<Vec<String>>) -> bool {
    let title = if what == Pick::Folders {
        on.t("Elige las carpetas que quieres enviar", "Choose the folders to send")
    } else {
        on.t("Elige lo que quieres enviar", "Choose what to send")
    };
    let chosen = on.host().choose(page, title, what).await;
    let some = !chosen.is_empty();
    match to {
        Some(people) => on.send_to(people.into_iter().map(Destination::Peer).collect(), chosen, None),
        None if some => on.set_pending(chosen),
        None => {}
    }
    some
}

fn cancel(on: &Session, id: &str) {
    if let Some(info) = on.agent.activity.find(id) {
        info.cancel.cancel();
    }
}

fn retry(on: &Arc<Session>, id: &str) -> Result {
    let info = on.find_shown(id).ok_or_else(|| failure(codes::GONE))?;
    let details = info.details();
    let peer = details.peer_id.ok_or_else(|| failure(codes::UNREACHABLE))?;
    on.corner.remove(&format!("transfer:{id}"));
    on.touch(Topic::Corner);
    forget_transfer(on, id);
    if on.retry(&peer, details.sources.to_vec(), details.message) { Ok(()) } else { Err(failure(codes::GONE)) }
}

fn forget_transfer(on: &Session, id: &str) {
    on.sending.forget(id);
    on.touch(Topic::Transfers);
}

/// Lo recibido: abre el archivo si es uno solo, o la carpeta con lo que llegó.
async fn open_received(on: &Arc<Session>, id: &str, folder: bool, sure: bool) -> Result {
    let details = on.find_shown(id).ok_or_else(|| failure(codes::GONE))?.details();
    match details.completed.as_slice() {
        [one] if !folder => open_file(on, one.clone(), sure).await,
        [first, ..] => {
            let whole = details.folder.filter(|_| details.completed.len() > 1);
            reveal(on, whole.unwrap_or_else(|| first.clone())).await
        }
        [] => Err(failure(codes::GONE)),
    }
}

/// `sure`: la persona ya confirmó que quiere abrir un programa.
async fn open_file(on: &Arc<Session>, path: PathBuf, sure: bool) -> Result {
    let on = on.clone();
    let open = move || {
        if !path.exists() {
            return Err(failure(codes::GONE));
        }
        if kinds::is_dangerous(&path.to_string_lossy()) && !sure {
            return Err(failure("dangerous"));
        }
        Ok(on.host().open(&path)?)
    };
    apart(open).await?
}

async fn reveal(on: &Arc<Session>, path: PathBuf) -> Result {
    let on = on.clone();
    let reveal = move || {
        // Si el archivo ya no está, al menos su carpeta.
        let there = if path.exists() { Some(&*path) } else { path.parent().filter(|p| p.is_dir()) };
        Ok(on.host().reveal(there.ok_or_else(|| failure(codes::GONE))?)?)
    };
    apart(reveal).await?
}

// ── Lo último ───────────────────────────────────────────────────────────────────

async fn history(on: &Arc<Session>) -> Result<Vec<state::Recent>> {
    let on = on.clone();
    apart(move || state::recent(&on, usize::MAX)).await
}

async fn retry_recent(on: &Arc<Session>, id: String) -> Result {
    let on = on.clone();
    let retry = move || {
        let entry = on.find_recent(&id)?;
        let paths = entry.paths?.into_iter().map(PathBuf::from).collect();
        on.retry(&entry.peer_id, paths, None).then_some(())
    };
    apart(retry).await?.ok_or_else(|| failure(codes::GONE))
}

async fn reveal_recent(on: &Arc<Session>, id: &str) -> Result {
    let entry = on.find_recent(id).ok_or_else(|| failure(codes::GONE))?;
    let first = entry.first_file.or(entry.folder).ok_or_else(|| failure(codes::GONE))?;
    reveal(on, first.into()).await
}

fn clear_history(on: &Session) {
    on.agent.shared.history.clear();
    on.touch(Topic::Recent);
}

// ── Ofertas y tarjetas ──────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    accept: bool,
    #[serde(default)]
    skip: HashSet<String>,
    #[serde(default)]
    block: bool,
    /// De aquí en adelante, aceptar sin preguntar lo que mande.
    #[serde(default)]
    always: bool,
}

fn answer_offer(on: &Session, id: &str, answer: Answer) {
    let Some(offer) = on.offers().into_iter().find(|o| o.transfer.id == id) else { return };
    if answer.always && offer.trusted {
        let _ = on.agent.shared.trust.update(&offer.peer_id, |t| t.auto_accept = true);
    }
    if answer.accept {
        offer.accept(on.offer_folder(id), answer.skip);
    } else {
        offer.decline(answer.block);
    }
    on.prune_offers();
}

async fn choose_offer_folder(on: &Session, page: &str, id: &str) {
    let title = on.t("¿Dónde lo guardo?", "Where should it go?");
    if let Some(folder) = on.host().choose_place(page, title, None).await {
        on.set_offer_folder(id, folder);
    }
}

fn dismiss(on: &Session, key: &str) {
    on.corner.remove(key);
    on.touch(Topic::Corner);
}

// ── Conectarse ──────────────────────────────────────────────────────────────────

/// A quién se encontró con un código o una dirección: se guarda aquí mientras la persona decide.
#[derive(Default)]
pub(crate) struct Found(Mutex<Option<Target>>);

async fn find(on: &Session, text: &str) -> Result<Value> {
    let by_code = Agent::target_for_code(text);
    let verified = by_code.is_some();
    let target = match by_code {
        Some(target) => Some(target),
        None => Agent::target_for_address(text).await,
    };
    let target = target.ok_or_else(|| failure("invalid"))?;
    let (target, id, hub) = if !verified && target.addr.port() == info::DEFAULT_TCP_PORT {
        on.agent.probe_both(target, info::HUB_PORT).await?
    } else {
        let (id, hub) = on.agent.probe(&target).await?;
        (target, id, hub)
    };
    if id == on.agent.shared.identity.device_id {
        return Err(failure("self"));
    }
    let peer = on.agent.shared.peers.find(&id);
    let name = peer.as_ref().map(|p| p.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| visuals::short_code(&id));
    let answer = json!({
        "id": id,
        "hub": hub,
        "name": name,
        "character": visuals::avatar(peer.as_ref().and_then(|p| p.avatar.as_deref()), &id),
        "color": visuals::color_hex(&id),
        "portrait": state::portrait_of(on, &id),
        "shortCode": visuals::short_code(&id),
        "symbols": visuals::symbols(&id),
        "trusted": on.agent.shared.trust.contains(&id),
        // El código lleva la huella de la clave; una dirección suelta no comprueba nada.
        "verified": verified,
    });
    *on.found.0.lock() = Some(Target { expected_id: Some(id), name, ..target });
    Ok(answer)
}

/// Manda lo que espera destino a quien se acaba de encontrar, sin emparejar.
fn send_to_found(on: &Arc<Session>, message: Option<String>) -> Result {
    let target = on.found.0.lock().clone().ok_or_else(|| failure(codes::UNREACHABLE))?;
    if let Some(what) = on.take_pending() {
        on.send_pending(vec![target.into()], what, message);
    }
    Ok(())
}

/// Pide conectarse con alguien. Vuelve cuando los dos respondieron. `keep`: lo pendiente sale solo al quedar conectados.
async fn pair(on: &Arc<Session>, peer: &str, keep: bool, message: Option<String>) -> PairingOutcome {
    let asked = Utc::now();
    on.enter_pairing(peer);
    if keep {
        on.sending.wait_for_pairing(peer, message);
    }
    if let Some(outcome) = on.agent.pairing.follow(peer).await {
        return outcome;
    }
    let known = on.found.0.lock().clone().filter(|t| t.expected_id.as_deref() == Some(peer));
    let target = match known {
        Some(target) => Some(target),
        None => on.agent.locate(peer, Duration::from_secs(2)).await,
    };
    match target {
        // Mientras se le buscaba, quizá se cerró la hoja.
        Some(target) if on.agent.pairing.expects(peer) => on.agent.pairing.dial(target.addr, Some(peer.to_owned()), asked).await,
        // O lo pidió la otra persona, y ya está.
        _ if on.agent.pairing.paired_since(peer, asked) => PairingOutcome::Paired,
        _ => PairingOutcome::Failed,
    }
}

fn pairing_window(on: &Session, open: bool) {
    if open {
        on.agent.open_pairing();
    } else {
        on.agent.close_pairing();
    }
    on.touch(Topic::Pairing);
}

// ── Compañeros y grupos ─────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ContactChange {
    /// Vacío: vuelve al nombre que se puso esa persona.
    name: Option<String>,
    favorite: Option<bool>,
    auto_accept: Option<bool>,
}

fn change_contact(on: &Session, peer: &str, change: ContactChange) -> Result {
    on.agent.shared.trust.update(peer, |t| {
        if let Some(name) = change.name {
            t.local_name = clean_alias(&name).filter(|n| *n != t.alias);
        }
        t.favorite = change.favorite.unwrap_or(t.favorite);
        t.auto_accept = change.auto_accept.unwrap_or(t.auto_accept);
    })?;
    on.touch(Topic::People);
    Ok(())
}

fn forget_contact(on: &Session, peer: &str, block: bool) -> Result {
    on.host().forgotten(peer);
    on.agent.forget_peer(peer)?;
    if block {
        on.agent.shared.block(peer);
    }
    on.touch(Topic::People);
    Ok(())
}

/// Crea o cambia un grupo; sin `id`, uno nuevo.
fn save_group(on: &Session, id: Option<String>, name: String, members: Vec<String>) -> Result {
    let mut done = false;
    on.agent.shared.update_settings(|s| {
        let all = s.contact_groups.get_or_insert_default();
        done = match &id {
            Some(id) => groups::edit(all, id, |g| (g.name, g.members) = (name, members)),
            None => groups::create(all, &name, members).is_some(),
        };
    });
    on.touch(Topic::People);
    if done { Ok(()) } else { Err(failure("group")) }
}

fn remove_group(on: &Session, id: &str) {
    on.agent.shared.update_settings(|s| s.contact_groups.get_or_insert_default().retain(|g| g.id != id));
    on.touch(Topic::People);
}

// ── Conversaciones ──────────────────────────────────────────────────────────────

/// Los últimos mensajes; con `before`, los anteriores a ese.
fn messages(on: &Session, peer: &str, before: Option<String>, most: usize) -> Value {
    let mut all = on.agent.chats.messages(peer);
    if let Some(at) = before.and_then(|id| all.iter().position(|m| m.id == id)) {
        all.truncate(at);
    }
    let start = all.len().saturating_sub(most);
    let shown: Vec<_> = all.drain(start..).map(|m| state::message(on, peer, m)).collect();
    json!({ "messages": shown, "more": start > 0, "linked": on.agent.links.is_linked(peer) })
}

async fn open_chat_file(on: &Arc<Session>, file: Option<PathBuf>, folder: bool, sure: bool) -> Result {
    let path = file.ok_or_else(|| failure(codes::GONE))?;
    if folder { reveal(on, path).await } else { open_file(on, path, sure).await }
}

/// Todas las fotos de una conversación, para pasar de una a otra.
async fn photos(on: &Arc<Session>, peer: String) -> Result<Vec<Value>> {
    let on = on.clone();
    let list = move || {
        let mut found = Vec::new();
        for message in on.agent.chats.messages(&peer) {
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
    apart(list).await
}

// ── Ajustes ─────────────────────────────────────────────────────────────────────

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SettingsChange {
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
    keep_connected: Option<bool>,
    copy_send_enabled: Option<bool>,
    copy_send_offer: Option<bool>,
    /// Vacío: preguntar cada vez.
    copy_send_target: Option<String>,
    auto_update: Option<bool>,
    welcome_done: Option<bool>,
    tutorial_done: Option<bool>,
    started_apart: Option<bool>,
}

fn change_settings(on: &Arc<Session>, c: SettingsChange) {
    on.change_settings(|s| {
        macro_rules! apply {
            ($($field:ident),*) => { $(if let Some(value) = c.$field { s.$field = value; })* };
        }
        if let Some(name) = c.name.as_deref().and_then(clean_alias) {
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
            keep_connected,
            copy_send_enabled,
            copy_send_offer,
            auto_update,
            welcome_done,
            tutorial_done,
            started_apart
        );
    });
}

async fn choose_portrait(on: &Arc<Session>, page: &str) -> Result<Option<Value>> {
    let title = on.t("Elige tu foto", "Choose your photo");
    let Some(path) = on.host().choose(page, title, Pick::Portrait).await.into_iter().next() else { return Ok(None) };
    let draft = apart(move || Draft::open(&path)).await?.map_err(|_| failure("image"))?;
    let view = json!({ "hash": draft.hash, "width": draft.width, "height": draft.height });
    *on.draft.lock() = Some(Arc::new(draft));
    Ok(Some(view))
}

async fn set_portrait(on: &Arc<Session>, square: Option<Square>) -> Result {
    let draft = on.draft.lock().clone();
    let chosen = match square {
        Some(square) => Some((draft.ok_or_else(|| failure(codes::GONE))?, square)),
        None => None,
    };
    let session = on.clone();
    apart(move || session.agent.set_portrait(chosen.as_ref().map(|(draft, square)| (&**draft, *square)))).await??;
    on.draft.lock().take();
    Ok(())
}

async fn choose_receive_folder(on: &Arc<Session>, page: &str) {
    let title = on.t("¿Dónde guardo lo que recibas?", "Where should received files go?");
    if let Some(folder) = on.host().choose_place(page, title, Some(on.settings().receive_folder)).await {
        on.change_settings(|s| s.receive_folder = folder);
    }
}

async fn open_receive_folder(on: &Arc<Session>) -> Result {
    let on = on.clone();
    let open = move || {
        let folder = on.settings().receive_folder;
        std::fs::create_dir_all(&folder)?;
        on.host().open(&folder)
    };
    Ok(apart(open).await??)
}

/// Una identidad nueva: los compañeros tendrán que volver a conectarse.
fn reset_identity(on: &Session) -> Result {
    on.agent.reset_identity()?;
    on.host().restart();
    Ok(())
}

// ── El servidor de la red ───────────────────────────────────────────────────────

async fn hub_leave(on: &Session) {
    on.agent.hub.leave().await;
    on.touch(Topic::Hubs);
}

/// Lo que hay en una carpeta de un almacén. `query`: los mismos filtros que en la página del servidor.
async fn store_items(on: &Session, hub: &str, store: &str, query: BTreeMap<String, Value>) -> Result<Value> {
    let address = on.agent.hub.address(hub)?;
    let text = |value: &Value| value.as_str().map_or_else(|| value.to_string(), str::to_owned);
    let query: Vec<_> = query
        .iter()
        .map(|(k, v)| (k, text(v)))
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{k}={}", encode_path(&v).replace('/', "%2F")))
        .collect();
    let path = format!("/api/stores/{}/items?{}", encode_path(store), query.join("&"));
    Ok(on.agent.hub.http.get_json(&address, &path).await?)
}

/// La página del servidor en el navegador, por ejemplo para administrarlo.
async fn open_hub_page(on: &Arc<Session>, hub: &str, admin: bool) -> Result {
    let address = on.agent.hub.address(hub)?;
    let (on, url) = (on.clone(), format!("http://{}/{}", address.addr, if admin { "admin" } else { "" }));
    Ok(apart(move || on.host().browse(&url)).await??)
}

/// Solo páginas web: un mensaje no puede abrir otra cosa.
async fn open_link(on: &Arc<Session>, url: String) -> Result {
    let web = url.parse::<http::Uri>().is_ok_and(|u| matches!(u.scheme_str(), Some("http" | "https")) && u.host().is_some());
    if !web {
        return Err(failure("invalid"));
    }
    let on = on.clone();
    Ok(apart(move || on.host().browse(&url)).await??)
}
