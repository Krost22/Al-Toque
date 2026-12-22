//! Lo que ve la interfaz: una foto completa de cada tema. Cuando algo cambia se vuelve a mandar el tema entero, así una ventana
//! nunca se queda con la mitad de una noticia.

use std::collections::HashMap;
use std::path::Path;

use altoque_core::chat::{ChatKind, ChatMessage, ChatSummary};
use altoque_core::discovery::PeerInfo;
use altoque_core::hub::HubView;
use altoque_core::info;
use altoque_core::security::visuals;
use altoque_core::storage::{ContactGroup, HistoryEntry, ReceiveMode};
use altoque_core::transfer::{Direction, IncomingOffer, TransferInfo, TransferSnapshot, kinds};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::app::App;
use crate::corner::Card;
use crate::people::Merge;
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

pub fn read(app: &App, topic: Topic) -> Value {
    let value = match topic {
        Topic::Me => serde_json::to_value(me(app)),
        Topic::People => serde_json::to_value(people(app)),
        Topic::Transfers => serde_json::to_value(transfers(app)),
        Topic::Offers => serde_json::to_value(app.offers().iter().map(|o| offer(app, o)).collect::<Vec<_>>()),
        Topic::Pairing => serde_json::to_value(pairing(app)),
        Topic::Hubs => serde_json::to_value(app.agent.hub.views().into_iter().map(hub).collect::<Vec<_>>()),
        Topic::Recent => serde_json::to_value(recent(app, RECENT)),
        Topic::Pending => serde_json::to_value(app.pending_view()),
        Topic::Corner => serde_json::to_value::<Vec<Card>>(app.corner.cards()),
        Topic::Update => serde_json::to_value::<UpdateView>(app.updates.view()),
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

fn me(app: &App) -> Value {
    let shared = &app.agent.shared;
    let settings = shared.settings.current();
    let id = &shared.identity.device_id;
    json!({
        "id": id,
        "shortCode": visuals::short_code(id),
        "symbols": visuals::symbols(id),
        "name": settings.alias,
        "avatar": visuals::avatar(settings.avatar.as_deref(), id),
        "color": visuals::color_hex(id),
        "mode": mode_name(shared.effective_mode()),
        "everyoneUntil": shared.everyone_until(),
        "noEveryone": shared.rules().no_everyone,
        "paused": shared.is_paused_by_network(),
        "tampered": shared.trust.was_tampered,
        "version": info::VERSION,
        "platform": info::os_name(),
        "portable": shared.paths.is_portable,
        "shortcut": app.copying.view(),
        "settings": {
            "language": settings.language,
            "animationMode": settings.animation_mode,
            "receiveFolder": settings.receive_folder,
            "folderKeepsOrigin": app.folder_keeps_origin(&settings.receive_folder),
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
            "welcomeDone": settings.welcome_done,
            "tutorialDone": settings.tutorial_done,
            "pinned": settings.pinned_chats.unwrap_or_default().into_iter().map(|p| p.peer_id).collect::<Vec<_>>(),
        },
    })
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
    short_code: String,
    /// El nombre que se puso esa persona, si aquí se la llama de otro modo.
    #[serde(skip_serializing_if = "Option::is_none")]
    own_name: Option<String>,
    unread: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    last: Option<Message>,
}

fn people(app: &App) -> People {
    let shared = &app.agent.shared;
    let mut chats: HashMap<String, ChatSummary> =
        app.agent.chats.summaries().into_iter().map(|s| (s.peer_id.clone(), s)).collect();
    let person = |peer: PeerInfo| {
        let chat = chats.remove(&peer.device_id);
        let trusted = shared.trust.find(&peer.device_id);
        Person {
            character: visuals::avatar(peer.avatar.as_deref(), &peer.device_id).to_owned(),
            color: visuals::color_hex(&peer.device_id),
            short_code: visuals::short_code(&peer.device_id),
            own_name: trusted.filter(|t| t.local_name.is_some()).map(|t| t.alias),
            unread: chat.as_ref().map_or(0, |c| c.unread),
            last: chat.map(|c| message(app, &c.peer_id, c.last)),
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
    People { list, groups: shared.settings.read(|s| s.groups().to_vec()), merge: app.merge_offer() }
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
}

/// Las rutas no salen de aquí: la interfaz pide «el archivo 2 de este mensaje».
pub fn message(app: &App, peer: &str, m: ChatMessage) -> Message {
    let is_files = m.kind == ChatKind::Files;
    // Un envío que quedó a medias porque se cerró la app no sigue «en curso».
    let running = is_files && m.id.strip_prefix('t').is_some_and(|id| app.is_running(id));
    Message {
        mine: m.author != peer,
        result: m.result.map(|r| if r == "active" && !running { "cancelled".into() } else { r }),
        names: m
            .files
            .unwrap_or_default()
            .into_iter()
            .map(|f| FileName {
                kind: kinds::categorize(&f.name).family(),
                dangerous: kinds::is_dangerous(&f.name),
                here: f.path.is_some(),
                name: f.name,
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
    /// Los envíos de una misma acción a varias personas se muestran juntos.
    #[serde(skip_serializing_if = "Option::is_none")]
    batch: Option<String>,
    can_retry: bool,
    /// Hay algo que abrir.
    can_open: bool,
    /// Lo que se abriría puede ejecutar código.
    dangerous: bool,
}

pub fn transfer(app: &App, info: &TransferInfo) -> Transfer {
    let (snapshot, details) = (info.snapshot(), info.details());
    let id = details.peer_id.as_deref().unwrap_or_default();
    let received = info.direction == Direction::Receive && !details.completed.is_empty();
    Transfer {
        character: visuals::avatar(details.peer_avatar.as_deref(), id).to_owned(),
        color: (!id.is_empty()).then(|| visuals::color_hex(id)),
        batch: app.batch_of(&info.id),
        can_retry: info.direction == Direction::Send && !details.sources.is_empty() && !id.is_empty(),
        can_open: received && snapshot.finished,
        dangerous: received && details.completed.len() == 1 && kinds::is_dangerous(&details.completed[0].to_string_lossy()),
        snapshot,
    }
}

fn transfers(app: &App) -> Vec<Transfer> {
    app.shown().iter().map(|info| transfer(app, info)).collect()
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
    names: Vec<String>,
    file_count: i32,
    total_bytes: i64,
    result: String,
    error: Option<String>,
    error_detail: Option<String>,
    kind: &'static str,
    can_retry: bool,
    can_open: bool,
}

pub fn recent_id(entry: &HistoryEntry) -> String {
    entry.time.timestamp_nanos_opt().unwrap_or_default().to_string()
}

pub fn recent(app: &App, most: usize) -> Vec<Recent> {
    let shared = &app.agent.shared;
    let entries = shared.history.recent(most);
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
                peer_name: known.map_or_else(|| e.peer_name.clone(), |t| t.display_name().to_owned()),
                kind: e.sample_names.first().map_or("other", |n| kinds::categorize(n).family()),
                can_retry: mine && !e.peer_id.is_empty() && e.paths.as_ref().is_some_and(|p| !p.is_empty()),
                can_open: !mine
                    && matches!(e.result.as_str(), "ok" | "partial")
                    && e.first_file.as_ref().or(e.folder.as_ref()).is_some_and(|there| Path::new(there).exists()),
                time: e.time,
                peer_id: e.peer_id,
                names: e.sample_names,
                file_count: e.file_count,
                total_bytes: e.total_bytes,
                result: e.result,
                error: e.error,
                error_detail: e.broken_rule,
            }
        })
        .collect()
}

fn offer(app: &App, offer: &IncomingOffer) -> Value {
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
        "folder": app.offer_folder(&offer.transfer.id).unwrap_or_else(|| offer.plan.root.clone()),
    })
}

// ── Emparejar ───────────────────────────────────────────────────────────────────

fn pairing(app: &App) -> Value {
    json!({
        "windowClosesAt": app.agent.pairing.window_closes_at(),
        "locked": app.agent.pairing.is_locked(),
        "myCode": app.my_code(),
        "addresses": app.agent.my_addresses(),
        "prompts": app.prompts(),
    })
}

// ── Servidores ──────────────────────────────────────────────────────────────────

fn hub(view: HubView) -> Value {
    let color = visuals::color_hex(&view.id);
    let mut value = serde_json::to_value(view).unwrap_or_default();
    value["color"] = color.into();
    value
}
