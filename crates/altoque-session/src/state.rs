//! Lo que ve la interfaz: una foto completa de cada tema. Cuando algo cambia se vuelve a mandar el tema entero, así una ventana
//! nunca se queda con la mitad de una noticia.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use altoque_core::chat::{ChatKind, ChatMessage, ChatSummary};
use altoque_core::discovery::PeerInfo;
use altoque_core::hub::HubView;
use altoque_core::info;
use altoque_core::security::visuals;
use altoque_core::storage::{ContactGroup, HistoryEntry, ReceiveMode};
use altoque_core::transfer::{Direction, IncomingOffer, TransferInfo, TransferSnapshot, kinds, lent};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::corner::Card;
use crate::people::Merge;
use crate::session::Session;
use crate::updates::UpdateView;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Topic {
    Me,
    People,
    Transfers,
    Offers,
    Pairing,
    Hubs,
    Recent,
    Pending,
    Corner,
    Update,
}

impl Topic {
    pub const ALL: [Self; 10] = [
        Self::Me,
        Self::People,
        Self::Transfers,
        Self::Offers,
        Self::Pairing,
        Self::Hubs,
        Self::Recent,
        Self::Pending,
        Self::Corner,
        Self::Update,
    ];
}

/// Cuántos envíos recientes se muestran sin entrar al historial.
const RECENT: usize = 12;
/// Una oferta de miles de archivos no se dibuja entera.
const LISTED: usize = 60;

pub fn read(session: &Arc<Session>, topic: Topic) -> Value {
    let value = match topic {
        Topic::Me => serde_json::to_value(me(session)),
        Topic::People => serde_json::to_value(people(session)),
        Topic::Transfers => serde_json::to_value(transfers(session)),
        Topic::Offers => serde_json::to_value(session.offers().iter().map(|o| offer(session, o)).collect::<Vec<_>>()),
        Topic::Pairing => serde_json::to_value(pairing(session)),
        Topic::Hubs => serde_json::to_value(session.agent.hub.views().into_iter().map(hub).collect::<Vec<_>>()),
        Topic::Recent => serde_json::to_value(recent(session, RECENT)),
        Topic::Pending => serde_json::to_value(session.pending_view()),
        Topic::Corner => serde_json::to_value::<Vec<Card>>(session.corner.cards()),
        Topic::Update => serde_json::to_value::<UpdateView>(session.updates.view(session)),
    };
    value.unwrap_or_default()
}

// ── Este equipo ─────────────────────────────────────────────────────────────────

fn mode_name(mode: ReceiveMode) -> &'static str {
    match mode {
        ReceiveMode::Nobody => "nobody",
        ReceiveMode::TrustedOnly => "contacts",
        ReceiveMode::Everyone => "everyone",
    }
}

pub fn parse_mode(name: &str) -> Option<ReceiveMode> {
    [ReceiveMode::Nobody, ReceiveMode::TrustedOnly, ReceiveMode::Everyone].into_iter().find(|m| mode_name(*m) == name)
}

/// La foto de perfil de un compañero. De los demás se ve el personaje.
pub fn portrait_of(session: &Session, id: &str) -> Option<String> {
    session.agent.shared.trust.find(id)?.portrait
}

fn me(session: &Arc<Session>) -> Value {
    let shared = &session.agent.shared;
    let settings = shared.settings.current();
    let id = &shared.identity.device_id;
    let mut view = json!({
        "id": id,
        "shortCode": visuals::short_code(id),
        "symbols": visuals::symbols(id),
        "name": settings.alias,
        "avatar": visuals::avatar(settings.avatar.as_deref(), id),
        "color": visuals::color_hex(id),
        "portrait": settings.portrait,
        "mode": mode_name(shared.effective_mode()),
        "everyoneUntil": shared.everyone_until(),
        "noEveryone": shared.rules().no_everyone,
        "paused": shared.is_paused_by_network(),
        "tampered": shared.trust.was_tampered,
        "version": info::VERSION,
        "platform": info::os_name(),
        "portable": shared.paths.is_portable,
        "settings": {
            "language": settings.language,
            "animationMode": settings.animation_mode,
            "receiveFolder": settings.receive_folder,
            "folderKeepsOrigin": session.folder_keeps_origin(&settings.receive_folder),
            "conflictPolicy": settings.conflict_policy,
            "sounds": settings.sounds,
            "startWithSystem": settings.start_with_system,
            "shellIntegration": settings.shell_integration,
            "excludeVirtualAdapters": settings.exclude_virtual_adapters,
            "allowPublicNetworks": settings.allow_public_networks,
            "visibleNearby": settings.visible_nearby,
            "keepOnTop": settings.keep_on_top,
            "copySendEnabled": settings.copy_send_enabled,
            "copySendOffer": settings.copy_send_offer,
            "copySendTarget": settings.copy_send_target,
            "autoUpdate": settings.auto_update,
            "keepConnected": settings.keep_connected,
            "welcomeDone": settings.welcome_done,
            "tutorialDone": settings.tutorial_done,
            "startedApart": settings.started_apart,
            "pinned": settings.pinned_chats.unwrap_or_default().into_iter().map(|p| p.peer_id).collect::<Vec<_>>(),
        },
    });
    if let Some(view) = view.as_object_mut() {
        view.extend(session.host().extras());
    }
    view
}

// ── Personas ────────────────────────────────────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct People {
    list: Vec<Person>,
    groups: Vec<ContactGroup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    merge: Option<Merge>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Person {
    #[serde(flatten)]
    peer: PeerInfo,
    /// El personaje ya resuelto: el que eligió o el que le toca.
    character: String,
    color: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    portrait: Option<String>,
    short_code: String,
    /// El nombre que se puso esa persona, si aquí se la llama de otro modo.
    #[serde(skip_serializing_if = "Option::is_none")]
    own_name: Option<String>,
    unread: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    last: Option<Message>,
}

fn people(session: &Session) -> People {
    let shared = &session.agent.shared;
    let mut chats: HashMap<String, ChatSummary> =
        session.agent.chats.summaries().into_iter().map(|s| (s.peer_id.clone(), s)).collect();
    let person = |peer: PeerInfo| {
        let chat = chats.remove(&peer.device_id);
        let trusted = shared.trust.find(&peer.device_id);
        Person {
            character: visuals::avatar(peer.avatar.as_deref(), &peer.device_id).to_owned(),
            color: visuals::color_hex(&peer.device_id),
            portrait: trusted.as_ref().and_then(|t| t.portrait.clone()),
            short_code: visuals::short_code(&peer.device_id),
            own_name: trusted.filter(|t| t.local_name.is_some()).map(|t| t.alias),
            unread: chat.as_ref().map_or(0, |c| c.unread),
            last: chat.map(|c| message(session, &c.peer_id, c.last)),
            peer,
        }
    };
    let list = shared
        .peers
        .snapshot()
        .into_iter()
        .filter(|p| !p.hub && (p.trusted || !shared.is_blocked(&p.device_id)))
        .map(person)
        .collect();
    People { list, groups: shared.settings.read(|s| s.groups().to_vec()), merge: session.merge_offer() }
}

// ── Mensajes ────────────────────────────────────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    id: String,
    mine: bool,
    time: DateTime<Utc>,
    files: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    delivered: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    names: Vec<FileName>,
    file_count: i32,
    total_bytes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FileName {
    name: String,
    kind: &'static str,
    dangerous: bool,
    /// Se sabe dónde está: se puede abrir.
    here: bool,
    /// Es una foto que se puede mostrar, aunque sea de otra app.
    seen: bool,
}

/// Las rutas no salen de aquí: la interfaz pide «el archivo 2 de este mensaje».
pub fn message(session: &Session, peer: &str, m: ChatMessage) -> Message {
    let is_files = m.kind == ChatKind::Files;
    // Un envío que quedó a medias porque se cerró la app no sigue «en curso».
    let running = is_files && m.id.strip_prefix('t').is_some_and(|id| session.is_running(id));
    Message {
        mine: m.author != peer,
        result: m.result.map(|r| if r == "active" && !running { "cancelled".into() } else { r }),
        names: m
            .files
            .unwrap_or_default()
            .into_iter()
            .map(|f| {
                let kind = if f.folder { "folder" } else { kinds::categorize(&f.name).family() };
                FileName {
                    kind,
                    dangerous: kinds::is_dangerous(&f.name),
                    here: f.path.as_ref().is_some_and(|p| !lent::is_borrowed(Path::new(p))),
                    seen: f.path.is_some() && kind == "image",
                    name: f.name,
                }
            })
            .collect(),
        id: m.id,
        time: m.time,
        files: is_files,
        text: m.text,
        delivered: m.delivered,
        file_count: m.file_count,
        total_bytes: m.total_bytes,
    }
}

// ── Envíos ──────────────────────────────────────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transfer {
    #[serde(flatten)]
    snapshot: TransferSnapshot,
    character: String,
    color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    portrait: Option<String>,
    /// Los envíos de una misma acción a varias personas se muestran juntos.
    #[serde(skip_serializing_if = "Option::is_none")]
    batch: Option<String>,
    can_retry: bool,
    /// Hay algo que abrir.
    can_open: bool,
    /// Lo que se abriría puede ejecutar código.
    dangerous: bool,
}

pub fn transfer(session: &Session, info: &TransferInfo) -> Transfer {
    let (snapshot, details) = (info.snapshot(), info.details());
    let id = details.peer_id.as_deref().unwrap_or_default();
    let received = info.direction == Direction::Receive && !details.completed.is_empty();
    Transfer {
        character: visuals::avatar(details.peer_avatar.as_deref(), id).to_owned(),
        color: (!id.is_empty()).then(|| visuals::color_hex(id)),
        portrait: portrait_of(session, id),
        batch: session.batch_of(&info.id),
        can_retry: info.direction == Direction::Send && !id.is_empty() && details.sources.iter().any(|p| !lent::is_gone(p)),
        can_open: received && snapshot.finished,
        dangerous: received && details.completed.len() == 1 && kinds::is_dangerous(&details.completed[0].to_string_lossy()),
        snapshot,
    }
}

fn transfers(session: &Session) -> Vec<Transfer> {
    session.shown().iter().map(|info| transfer(session, info)).collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recent {
    /// El instante exacto identifica cada registro.
    id: String,
    time: DateTime<Utc>,
    mine: bool,
    peer_id: String,
    peer_name: String,
    character: String,
    color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    portrait: Option<String>,
    names: Vec<String>,
    /// Todo iba en una sola carpeta: se nombra ella, y no «Fotos y 119 más».
    one_folder: bool,
    file_count: i32,
    total_bytes: i64,
    result: String,
    error: Option<String>,
    error_detail: Option<String>,
    can_retry: bool,
    can_open: bool,
}

pub fn recent_id(entry: &HistoryEntry) -> String {
    entry.time.timestamp_nanos_opt().unwrap_or_default().to_string()
}

fn is_one_folder(entry: &HistoryEntry) -> bool {
    let first = entry.sample_names.first().map(String::as_str);
    entry.file_count > 1
        && match (&entry.paths, &entry.folder) {
            (Some(sources), _) => sources.len() == 1,
            (None, Some(folder)) => Path::new(folder).file_name().and_then(|n| n.to_str()) == first,
            (None, None) => false,
        }
}

/// Dónde quedó lo recibido.
fn arrived_at(entry: &HistoryEntry) -> Option<&String> {
    let arrived = entry.direction != "sent" && matches!(entry.result.as_str(), "ok" | "partial");
    entry.first_file.as_ref().or(entry.folder.as_ref()).filter(|_| arrived)
}

pub fn recent(session: &Arc<Session>, most: usize) -> Vec<Recent> {
    let shared = &session.agent.shared;
    let entries = shared.history.recent(most);
    let is_there = session.are_there(entries.iter().filter_map(arrived_at).map(PathBuf::from).collect());
    entries
        .into_iter()
        .map(|e| {
            let mine = e.direction == "sent";
            let known = shared.trust.find(&e.peer_id);
            Recent {
                id: recent_id(&e),
                mine,
                character: visuals::avatar(e.avatar.as_deref(), &e.peer_id).to_owned(),
                color: (!e.peer_id.is_empty()).then(|| visuals::color_hex(&e.peer_id)),
                peer_name: known.as_ref().map_or_else(|| e.peer_name.clone(), |t| t.display_name().to_owned()),
                portrait: known.and_then(|t| t.portrait),
                one_folder: is_one_folder(&e),
                can_retry: mine && !e.peer_id.is_empty() && e.paths.iter().flatten().any(|p| !lent::is_gone(Path::new(p))),
                can_open: arrived_at(&e).is_some_and(|path| is_there(Path::new(path))),
                time: e.time,
                peer_id: e.peer_id,
                names: e.sample_names,
                file_count: e.file_count,
                total_bytes: e.total_bytes,
                result: e.result,
                error: e.error,
                error_detail: e.detail,
            }
        })
        .collect()
}

fn offer(session: &Session, offer: &IncomingOffer) -> Value {
    let details = offer.transfer.details();
    let files: Vec<_> = offer
        .plan
        .files
        .iter()
        // Lo que pide atención, primero: que no quede escondido en «y 40 más».
        .filter(|f| f.dangerous || f.misleading)
        .chain(offer.plan.files.iter().filter(|f| !f.dangerous && !f.misleading))
        .take(LISTED)
        .map(|f| {
            json!({
                "id": f.offer.file_id,
                "name": f.display_path(),
                "size": f.offer.size,
                "kind": kinds::categorize(f.name()).family(),
                "dangerous": f.dangerous,
                "misleading": f.misleading,
                "exists": f.skip,
            })
        })
        .collect();
    json!({
        "id": offer.transfer.id,
        "peerId": offer.peer_id,
        "name": details.peer_name,
        "character": visuals::avatar(details.peer_avatar.as_deref(), &offer.peer_id),
        "color": visuals::color_hex(&offer.peer_id),
        "portrait": portrait_of(session, &offer.peer_id),
        "shortCode": visuals::short_code(&offer.peer_id),
        "trusted": offer.trusted,
        "deadline": offer.deadline,
        "message": offer.plan.message,
        "files": files,
        "fileCount": offer.plan.files.len(),
        "folderCount": offer.plan.dirs.len(),
        "totalBytes": offer.plan.total_bytes(),
        // Los programas vienen desmarcados: recibirlos es una decisión.
        "dangerousIds": offer.plan.files.iter().filter(|f| f.dangerous).map(|f| &f.offer.file_id).collect::<Vec<_>>(),
        "existingIds": offer.plan.files.iter().filter(|f| f.skip).map(|f| &f.offer.file_id).collect::<Vec<_>>(),
        "folder": session.offer_folder(&offer.transfer.id).unwrap_or_else(|| offer.plan.root.clone()),
    })
}

// ── Emparejar ───────────────────────────────────────────────────────────────────

fn pairing(session: &Session) -> Value {
    json!({
        "windowClosesAt": session.agent.pairing.window_closes_at(),
        "locked": session.agent.pairing.is_locked(),
        "myCode": session.my_code(),
        "addresses": session.agent.my_addresses(),
        "prompts": session.prompts(),
    })
}

// ── Servidores ──────────────────────────────────────────────────────────────────

fn hub(view: HubView) -> Value {
    let color = visuals::color_hex(&view.id);
    let mut value = serde_json::to_value(view).unwrap_or_default();
    value["color"] = color.into();
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn una_carpeta_se_nombra_ella_sola() {
        let entry = |file_count, paths: Option<&[&str]>, folder: Option<&str>| HistoryEntry {
            file_count,
            sample_names: vec!["Fotos".into()],
            paths: paths.map(|p| p.iter().map(|p| (*p).to_owned()).collect()),
            folder: folder.map(str::to_owned),
            ..HistoryEntry::default()
        };
        assert!(is_one_folder(&entry(120, Some(&["/casa/Fotos"]), None)));
        assert!(!is_one_folder(&entry(4, Some(&["/casa/Fotos", "/casa/informe.pdf"]), None)));
        assert!(is_one_folder(&entry(120, None, Some("/descargas/Al Toque/Fotos"))));
        assert!(!is_one_folder(&entry(4, None, Some("/descargas/Al Toque"))));
        assert!(!is_one_folder(&entry(1, Some(&["/casa/Fotos"]), None)));
    }
}
