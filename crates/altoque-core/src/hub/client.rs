//! La relación de este equipo con los servidores de Al Toque que hay en la red.
//!
//! Con cada servidor visible se mantiene una conexión abierta para enterarse de los cambios en sus almacenes. A uno solo se
//! puede estar unido: ese recibe la actividad de este equipo y sus reglas se cumplen aunque el servidor no responda.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddrV4;
use std::sync::{Arc, Weak};
use std::time::Duration;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::Rules;
use super::api::{self, HubEvent, HubInfo, JoinNonce, JoinRequest, Membership, Profile, StoreInfo, TransferReport};
use super::http::{EventStream, HubAddr, HubHttp};
use crate::bus::Event;
use crate::error::{Error, Result, codes};
use crate::pairing::compute_code;
use crate::security::{keys, random_bytes, sha256, visuals};
use crate::shared::Shared;
use crate::transfer::{TransferInfo, TransferState};
use crate::{info, log, secure_file, text};

const MAX_HUBS: usize = 4;
/// Informes que esperan a que vuelva el servidor.
const MAX_QUEUE: usize = 2000;
const PROGRESS_INTERVAL: Duration = Duration::from_secs(2);
/// El servidor manda una señal de vida cada 15 s.
const EVENTS_TIMEOUT: Duration = Duration::from_secs(45);
const RETRY: [u64; 5] = [1, 3, 8, 20, 30];

/// El servidor al que este equipo está unido (o pidió unirse). Se guarda sellado.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Saved {
    id: String,
    name: String,
    membership: Membership,
    /// El código que mostró este equipo al pedir unirse.
    code: String,
    since: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    addr: Option<SocketAddrV4>,
    rules: Rules,
}

/// Un servidor, para la interfaz.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubView {
    pub id: String,
    pub name: String,
    pub short_code: String,
    pub online: bool,
    pub membership: Membership,
    /// Este equipo puede administrarlo desde la app.
    pub admin: bool,
    /// Mientras espera: el código que quien administra tiene que ver igual.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub stores: Vec<StoreInfo>,
    pub rules: Rules,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update: Option<String>,
}

#[derive(Default)]
struct State {
    saved: Option<Saved>,
    /// Lo último que dijo cada servidor conectado.
    online: HashMap<String, HubInfo>,
    /// Con una tarea en marcha.
    running: HashSet<String>,
    /// Direcciones escritas a mano, para redes que bloquean el descubrimiento.
    manual: HashMap<String, SocketAddrV4>,
    queue: VecDeque<TransferReport>,
    active: Vec<Weak<TransferInfo>>,
}

pub struct HubClient {
    shared: Arc<Shared>,
    pub http: HubHttp,
    state: Mutex<State>,
    /// Hay informes por mandar, o cambió a qué servidor se está unido.
    flush: Notify,
    wake: Notify,
    stop: CancellationToken,
}

impl HubClient {
    pub fn new(shared: Arc<Shared>) -> Arc<Self> {
        let raw = secure_file::read_text(&shared.paths.hub_file());
        let saved: Option<Saved> = raw.and_then(|r| shared.sealer.unseal(&r)).and_then(|json| serde_json::from_str(&json).ok());
        let saved = saved.filter(|s| keys::is_valid_device_id(&s.id) && s.membership != Membership::Guest);
        if let Some(joined) = saved.as_ref().filter(|s| s.membership == Membership::Member) {
            shared.set_rules(joined.rules.clone());
        }
        Arc::new(Self {
            http: HubHttp::new(shared.identity.clone()),
            shared,
            state: Mutex::new(State { saved, ..State::default() }),
            flush: Notify::new(),
            wake: Notify::new(),
            stop: CancellationToken::new(),
        })
    }

    pub fn start(self: &Arc<Self>) {
        let this = self.clone();
        self.shared.runtime.spawn(self.stop.clone().run_until_cancelled_owned(async move {
            loop {
                this.spawn_missing();
                let _ = tokio::time::timeout(Duration::from_secs(3), this.wake.notified()).await;
            }
        }));
    }

    /// Se acaba de anunciar un servidor: no hace falta esperar a la siguiente revisión.
    pub fn notice(&self) {
        self.wake.notify_one();
    }

    pub fn shutdown(&self) {
        self.stop.cancel();
    }

    // ── Para la interfaz ────────────────────────────────────────────────────────

    /// El servidor al que se está unido va primero.
    pub fn views(&self) -> Vec<HubView> {
        let state = self.state.lock();
        let saved = state.saved.as_ref();
        let mut ids: Vec<&String> = saved.map(|s| &s.id).into_iter().collect();
        let mut others: Vec<_> = state.online.iter().filter(|(id, _)| saved.is_none_or(|s| s.id != **id)).collect();
        others.sort_by_key(|(_, info)| info.name.to_lowercase());
        ids.extend(others.into_iter().map(|(id, _)| id));
        ids.into_iter()
            .map(|id| {
                let mine = saved.filter(|s| s.id == *id);
                let info = state.online.get(id);
                let membership = mine.map_or(Membership::Guest, |s| s.membership);
                HubView {
                    id: id.clone(),
                    name: info.map(|i| i.name.clone()).or_else(|| Some(mine?.name.clone())).unwrap_or_default(),
                    short_code: visuals::short_code(id),
                    online: info.is_some(),
                    membership,
                    admin: info.is_some_and(|i| i.admin),
                    code: mine.filter(|_| membership == Membership::Pending).map(|s| s.code.clone()),
                    stores: info.map(|i| i.stores.clone()).unwrap_or_default(),
                    rules: mine.map(|s| s.rules.clone()).unwrap_or_default(),
                    update: info.and_then(|i| i.update.clone()),
                }
            })
            .collect()
    }

    /// La dirección actual de un servidor conocido.
    pub fn address(&self, id: &str) -> Result<HubAddr> {
        let seen = self.shared.peers.resolve(id).filter(|(_, live)| *live).map(|(addr, _)| addr);
        let known = || {
            let state = self.state.lock();
            state.manual.get(id).copied().or_else(|| state.saved.as_ref().filter(|s| s.id == id)?.addr)
        };
        let addr = seen.or_else(known).ok_or_else(|| Error::code(codes::UNREACHABLE))?;
        Ok(HubAddr { id: id.to_owned(), addr })
    }

    /// Un servidor encontrado por su dirección, en una red que bloquea el descubrimiento.
    pub fn add_manual(self: &Arc<Self>, id: &str, addr: SocketAddrV4) {
        self.state.lock().manual.insert(id.to_owned(), addr);
        self.spawn_missing();
    }

    /// Pide unirse. Devuelve el código que quien administra tiene que ver igual antes de aceptar.
    pub async fn join(self: &Arc<Self>, id: &str) -> Result<String> {
        let hub = self.address(id)?;
        let own = random_bytes::<32>();
        let request = JoinRequest { commit: hex::encode(sha256(&own)), profile: self.profile() };
        let reply: JoinNonce = self.http.post_json(&hub, api::PATH_JOIN, &request).await?;
        let mut theirs = [0; 32];
        hex::decode_to_slice(&reply.nonce, &mut theirs).map_err(|_| Error::protocol("respuesta inválida del servidor"))?;
        let info: HubInfo = self.http.post_json(&hub, api::PATH_JOIN_REVEAL, &JoinNonce { nonce: hex::encode(own) }).await?;
        // La huella del servidor sale de su clave; el id ya se comprobó contra ella al conectar.
        let code = compute_code(&short_print(&self.shared.identity.device_id), &short_print(id), &own, &theirs);
        {
            let mut state = self.state.lock();
            state.saved = Some(Saved {
                id: id.to_owned(),
                name: clean_name(&info.name),
                membership: Membership::Pending,
                code: code.clone(),
                since: Utc::now(),
                addr: Some(hub.addr),
                rules: Rules::default(),
            });
            self.save(&state);
        }
        self.shared.set_rules(Rules::default());
        self.apply(id, info);
        Ok(code)
    }

    fn profile(&self) -> Profile {
        self.shared.settings.read(|s| Profile {
            alias: s.alias.clone(),
            os: info::os_name().into(),
            avatar: s.avatar.clone(),
            version: info::VERSION.into(),
        })
    }

    /// Deja el servidor (o retira la solicitud): sus reglas ya no se aplican y no recibe más actividad.
    pub async fn leave(self: &Arc<Self>) {
        let Some(saved) = self.state.lock().saved.take() else { return };
        self.save(&self.state.lock());
        self.shared.set_rules(Rules::default());
        if let Ok(hub) = self.address(&saved.id) {
            let _ = self.http.post(&hub, api::PATH_LEAVE, &()).await;
            if let Ok(info) = self.http.get_json(&hub, api::PATH_HUB).await {
                self.apply(&saved.id, info);
            }
        }
    }

    fn save(&self, state: &State) {
        let path = self.shared.paths.hub_file();
        let written = match &state.saved {
            Some(saved) => serde_json::to_string(saved)
                .map_err(std::io::Error::other)
                .and_then(|json| secure_file::write(&path, self.shared.sealer.seal(json).as_bytes())),
            None => {
                std::fs::remove_file(&path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
            }
        };
        if let Err(error) = written {
            log::write(format!("No se pudo guardar el servidor: {error}"));
        }
    }

    // ── Conexión con cada servidor ──────────────────────────────────────────────

    fn spawn_missing(self: &Arc<Self>) {
        let visible = self.shared.peers.hubs().into_iter().map(|p| p.device_id);
        let mut state = self.state.lock();
        let known: Vec<_> = state.saved.iter().map(|s| s.id.clone()).chain(state.manual.keys().cloned()).chain(visible).collect();
        for id in known {
            if state.running.len() >= MAX_HUBS || !state.running.insert(id.clone()) {
                continue;
            }
            let this = self.clone();
            self.shared.runtime.spawn(self.stop.clone().run_until_cancelled_owned(async move {
                this.follow(&id).await;
                this.state.lock().running.remove(&id);
            }));
        }
    }

    /// Sigue a un servidor mientras esté en la red (al que se está unido, siempre).
    async fn follow(self: &Arc<Self>, id: &str) {
        let mut failures = 0;
        loop {
            let error = match self.session(id, &mut failures).await {
                Ok(()) => Error::Closed,
                Err(error) => error,
            };
            if self.state.lock().online.remove(id).is_some() {
                log::write(format!("Servidor {} desconectado: {error}", visuals::short_code(id)));
                self.shared.bus.emit(Event::Hub);
            }
            tokio::time::sleep(Duration::from_secs(RETRY[failures.min(RETRY.len() - 1)])).await;
            failures += 1;
            let state = self.state.lock();
            let mine = state.saved.as_ref().is_some_and(|s| s.id == id) || state.manual.contains_key(id);
            drop(state);
            if !mine && !self.shared.peers.hubs().iter().any(|p| p.device_id == id) {
                return;
            }
        }
    }

    async fn session(self: &Arc<Self>, id: &str, failures: &mut usize) -> Result<()> {
        let hub = self.address(id)?;
        let events = EventStream::new(self.http.get(&hub, api::PATH_EVENTS).await?);
        let info: HubInfo = self.http.get_json(&hub, api::PATH_HUB).await?;
        log::write(format!("Servidor {} conectado: {} almacenes.", visuals::short_code(id), info.stores.len()));
        *failures = 0;
        self.remember_address(id, hub.addr);
        self.apply(id, info);
        self.flush.notify_one();
        let mut progress = tokio::time::interval(PROGRESS_INTERVAL);
        let mut presented = None;
        let mut next = Box::pin(events.pull::<HubEvent>(EVENTS_TIMEOUT));
        loop {
            tokio::select! {
                (events, event) = &mut next => {
                    next = Box::pin(events.pull(EVENTS_TIMEOUT));
                    match event? {
                        HubEvent::Changed | HubEvent::Store { .. } => {
                            let info = self.http.get_json(&hub, api::PATH_HUB).await?;
                            self.apply(id, info);
                        }
                        HubEvent::Stop { session } => self.stop_transfer(id, &session),
                    }
                }
                () = self.flush.notified(), if self.is_member_of(id) => self.send_queue(&hub).await?,
                _ = progress.tick(), if self.is_member_of(id) => {
                    let profile = self.profile();
                    if presented.as_ref() != Some(&profile) {
                        self.http.post(&hub, api::PATH_PROFILE, &profile).await?;
                        presented = Some(profile);
                    }
                    let reports = self.active_reports();
                    if !reports.is_empty() {
                        self.http.post(&hub, api::PATH_ACTIVITY, &reports).await?;
                    }
                }
            }
        }
    }

    fn is_member_of(&self, id: &str) -> bool {
        self.state.lock().saved.as_ref().is_some_and(|s| s.id == id && s.membership == Membership::Member)
    }

    fn is_member(&self) -> bool {
        self.state.lock().saved.as_ref().is_some_and(|s| s.membership == Membership::Member)
    }

    fn remember_address(&self, id: &str, addr: SocketAddrV4) {
        let mut state = self.state.lock();
        if let Some(saved) = state.saved.as_mut().filter(|s| s.id == id && s.addr != Some(addr)) {
            saved.addr = Some(addr);
            self.save(&state);
        }
    }

    /// Lo que dijo el servidor: se guarda si es el de este equipo y se avisa a la interfaz.
    fn apply(self: &Arc<Self>, id: &str, mut info: HubInfo) {
        info.name = clean_name(&info.name);
        info.rules.normalize();
        info.stores.truncate(200);
        let mut rules = None;
        {
            let mut state = self.state.lock();
            if let Some(saved) = state.saved.as_mut().filter(|s| s.id == id) {
                let before = (saved.membership, saved.name.clone(), saved.rules.clone());
                saved.name.clone_from(&info.name);
                saved.membership = info.membership;
                saved.rules = if info.membership == Membership::Member { info.rules.clone() } else { Rules::default() };
                let after = (saved.membership, saved.name.clone(), saved.rules.clone());
                if before.2 != after.2 {
                    rules = Some(saved.rules.clone());
                }
                if before.0 != after.0 {
                    log::write(format!("Servidor {}: {:?} → {:?}", visuals::short_code(id), before.0, after.0));
                }
                // Quien administra quitó este equipo (o rechazó la solicitud).
                if saved.membership == Membership::Guest {
                    state.saved = None;
                }
                if before != after {
                    self.save(&state);
                }
            }
            state.online.insert(id.to_owned(), info);
        }
        if let Some(rules) = rules {
            self.shared.set_rules(rules);
            self.shared.refresh.notify_one();
        }
        self.flush.notify_one();
        self.shared.bus.emit(Event::Hub);
    }

    fn stop_transfer(&self, id: &str, session: &str) {
        if !self.is_member_of(id) {
            return;
        }
        let active: Vec<_> = self.state.lock().active.iter().filter_map(Weak::upgrade).collect();
        if let Some(info) = active.iter().find(|t| t.details().session == session) {
            log::write("El servidor detuvo un envío.");
            info.edit(|d| d.stopped_by_hub = true);
            info.cancel.cancel();
        }
    }

    // ── Actividad ───────────────────────────────────────────────────────────────

    pub fn transfer_started(&self, info: &Arc<TransferInfo>) {
        let mut state = self.state.lock();
        state.active.retain(|t| t.strong_count() > 0);
        state.active.push(Arc::downgrade(info));
    }

    pub fn transfer_finished(&self, info: &Arc<TransferInfo>) {
        self.state.lock().active.retain(|t| t.upgrade().is_some_and(|t| !Arc::ptr_eq(&t, info)));
        let Some(report) = report(info).filter(|_| self.is_member()) else { return };
        let mut state = self.state.lock();
        if state.queue.len() >= MAX_QUEUE {
            state.queue.pop_front();
        }
        state.queue.push_back(report);
        drop(state);
        self.flush.notify_one();
    }

    fn active_reports(&self) -> Vec<TransferReport> {
        let active: Vec<_> = self.state.lock().active.iter().filter_map(Weak::upgrade).collect();
        let moving = |t: &&Arc<TransferInfo>| {
            !matches!(t.state(), TransferState::Preparing | TransferState::Connecting) && !t.is_finished()
        };
        active.iter().filter(moving).filter_map(report).take(api::MAX_REPORTS).collect()
    }

    /// Lo terminado mientras el servidor no respondía sale cuando vuelve.
    async fn send_queue(&self, hub: &HubAddr) -> Result<()> {
        loop {
            let batch: Vec<_> = self.state.lock().queue.iter().take(api::MAX_REPORTS).cloned().collect();
            if batch.is_empty() {
                return Ok(());
            }
            self.http.post(hub, api::PATH_ACTIVITY, &batch).await?;
            self.state.lock().queue.drain(..batch.len());
        }
    }
}

/// Lo que se cuenta de un envío: quién, a quién, qué archivos (sus nombres), cuánto y cómo terminó. Nunca su contenido ni
/// los mensajes.
fn report(info: &Arc<TransferInfo>) -> Option<TransferReport> {
    let d = info.details();
    // Lo que se descarga de un almacén ya lo sabe el servidor.
    (!d.session.is_empty()).then(|| TransferReport {
        session: d.session,
        direction: info.direction,
        peer_id: d.peer_id,
        peer_name: d.peer_name,
        files: d.file_count,
        bytes: d.total_bytes,
        transferred: info.transferred(),
        names: d.names,
        result: d.state.result().into(),
        error: d.error.map(Into::into),
        started: info.started_at,
        ended: d.state.is_finished().then(Utc::now),
    })
}

fn clean_name(name: &str) -> String {
    text::clean_alias(name).unwrap_or_else(|| "Servidor".into())
}

/// En el código de unión cada lado se identifica con el SHA-256 de su deviceId: es lo que los dos conocen del otro.
pub(crate) fn short_print(device_id: &str) -> [u8; 32] {
    sha256(device_id.as_bytes())
}

/// El mismo código, calculado en el servidor.
pub fn join_code(client_id: &str, hub_id: &str, client_nonce: &[u8; 32], hub_nonce: &[u8; 32]) -> String {
    compute_code(&short_print(client_id), &short_print(hub_id), client_nonce, hub_nonce)
}
