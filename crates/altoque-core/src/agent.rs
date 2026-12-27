//! El agente residente: descubrimiento, servidor y cliente de transferencias, chats, políticas de recepción y peticiones
//! del CLI. La interfaz lo maneja con sus métodos y se entera de todo por el [`Bus`](crate::bus::Bus).

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

use chrono::Utc;
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use crate::activity::Activity;
use crate::bus::{Event, Picked};
use crate::chat::{ChatMessage, ChatStore, LinkService};
use crate::discovery::code::{self, ConnectionCode};
use crate::discovery::{Advert, DiscoveryHandler, DiscoveryService, Hint, Presence, network};
use crate::error::{Error, Result, codes};
use crate::hub::HubClient;
use crate::pairing::PairingService;
use crate::portraits::{Draft, Square};
use crate::protocol::messages::caps;
use crate::security::{DeviceIdentity, SecretProtector, default_protector, keys, visuals};
use crate::shared::{EVERYONE_DURATION, Shared};
use crate::storage::{AppSettings, ReceiveMode};
use crate::transfer::{
    Direction, MAX_FILES, Manifest, Relocate, Target, TransferClient, TransferInfo, TransferServer, TransferState, names,
};
use crate::{calls, info, ipc, log, paths::AppPaths, text};

/// Cuánto silencio hace falta para dar por terminada una selección. Si ya vino más de un archivo, más: abrir un programa por cada
/// uno puede ir a tirones.
const BATCH_WINDOW: Duration = Duration::from_millis(300);
const LONG_BATCH_WINDOW: Duration = Duration::from_millis(1200);
/// Nadie espera más que esto para ver algo: lo que siga llegando se suma.
const BATCH_MAX: Duration = Duration::from_secs(3);
/// Con destino ya elegido no hay nada que mostrar: conviene que salga todo junto.
const SENT_BATCH_MAX: Duration = Duration::from_secs(10);
/// Lo que llega tan seguido es de la misma selección: una persona no alcanza a hacer otra.
const SAME_SELECTION: Duration = Duration::from_millis(1500);
const NETWORK_POLL: Duration = Duration::from_secs(3);
const HOUSEKEEPING: Duration = Duration::from_secs(15);
/// Cuánto se busca en la red a un compañero que no se ve antes de dar el envío por fallido.
const LOCATE: Duration = Duration::from_millis(1500);

pub type PublicNetworkCheck = Arc<dyn Fn() -> bool + Send + Sync>;

pub struct AgentOptions {
    pub paths: AppPaths,
    pub protector: Arc<dyn SecretProtector>,
    /// Detección de red pública del sistema (en Windows, la categoría de la red).
    pub is_public_network: Option<PublicNetworkCheck>,
    pub ipc: bool,
    /// `None` para no usar el descubrimiento (pruebas).
    pub discovery_port: Option<u16>,
    /// La interfaz sabe mostrar solicitudes de conexión que llegan sin abrir «Emparejar».
    pub allow_pair_requests: bool,
}

impl AgentOptions {
    pub fn new(paths: AppPaths) -> Self {
        Self {
            paths,
            protector: default_protector(),
            is_public_network: None,
            ipc: true,
            discovery_port: Some(info::DISCOVERY_PORT),
            allow_pair_requests: true,
        }
    }
}

/// A quién se le manda.
pub enum Destination {
    /// Una dirección concreta: encontrada por código o por IP.
    Target(Target),
    /// Un equipo por su deviceId. Si no se sabe dónde está ahora, se pregunta en la red.
    Peer(String),
}

impl From<Target> for Destination {
    fn from(target: Target) -> Self {
        Self::Target(target)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum BatchKey {
    Pick,
    Code,
    To(String),
}

struct Batch {
    paths: Vec<PathBuf>,
    message: Option<String>,
    started: Instant,
    arrivals: u32,
    /// Sigue a otra que ya se entregó.
    more: bool,
}

/// Lo que va llegando del menú del clic derecho.
#[derive(Default)]
struct Batches {
    open: HashMap<BatchKey, Batch>,
    last: Option<(BatchKey, Instant)>,
}

pub struct Agent {
    pub shared: Arc<Shared>,
    pub chats: Arc<ChatStore>,
    pub links: Arc<LinkService>,
    pub pairing: Arc<PairingService>,
    pub hub: Arc<HubClient>,
    pub activity: Arc<Activity>,
    pub server: Arc<TransferServer>,
    pub client: TransferClient,
    is_public_network: Option<PublicNetworkCheck>,
    discovery_port: Option<u16>,
    use_ipc: bool,
    discovery: OnceLock<DiscoveryService>,
    ipc: Mutex<Option<ipc::Server>>,
    batches: Mutex<Batches>,
    stop: CancellationToken,
}

impl Agent {
    /// Hay que llamarlo dentro del runtime de tokio.
    pub fn new(options: AgentOptions) -> io::Result<Arc<Self>> {
        log::initialize(&options.paths.log_dir(), "altoque.log");
        let shared = Shared::load(options.paths, options.protector, options.allow_pair_requests)?;
        log::write(format!(
            "{} {} · equipo {}{}",
            info::NAME,
            info::VERSION,
            visuals::short_code(&shared.identity.device_id),
            if shared.identity_was_created { " (identidad nueva)" } else { "" }
        ));
        let chats = Arc::new(ChatStore::load(&shared.paths, &shared.chat_key, &shared.identity.device_id, shared.bus.clone())?);
        let links = LinkService::new(shared.clone(), chats.clone());
        let pairing = Arc::new(PairingService::new(shared.clone()));
        let hub = HubClient::new(shared.clone())?;
        let activity = Arc::new(Activity::new(shared.clone(), chats.clone(), hub.clone()));
        let server = TransferServer::new(shared.clone(), pairing.clone(), links.clone(), activity.clone());
        let agent = Arc::new(Self {
            client: TransferClient::new(shared.clone()),
            shared,
            chats,
            links,
            pairing,
            hub,
            activity,
            server,
            is_public_network: options.is_public_network,
            discovery_port: options.discovery_port,
            use_ipc: options.ipc,
            discovery: OnceLock::new(),
            ipc: Mutex::new(None),
            batches: Mutex::default(),
            stop: CancellationToken::new(),
        });
        let (asking, answering) = (Arc::downgrade(&agent), Arc::downgrade(&agent.server));
        agent.shared.calls.connect(
            Box::new(move |peer, port| asking.upgrade()?.ask_to_call(peer, port)),
            Box::new(move |peer, addr| {
                if let Some(server) = answering.upgrade() {
                    server.call_back(peer, addr, false);
                }
            }),
        );
        agent.migrate();
        Ok(agent)
    }

    /// Le pide a ese equipo que llame a este puerto. Devuelve cuánto puede tardar, o `None` si no hay manera de pedírselo.
    fn ask_to_call(&self, peer: &str, port: u16) -> Option<Duration> {
        if self.links.ask_to_call(peer, port) {
            return Some(calls::BY_CONNECTION);
        }
        let addr = self.shared.peers.can_call(peer)?;
        self.discovery.get()?.ask_to_call(peer, *addr.ip());
        Some(calls::BY_ANNOUNCE)
    }

    /// Una sola vez: "recibir sin preguntar" pasó a ser lo normal, y el historial pasó a los chats.
    fn migrate(&self) {
        let (auto_accept, imported) = self.shared.settings.read(|s| (s.auto_accept_migrated, s.chats_imported));
        if !auto_accept {
            for peer in self.shared.trust.all().iter().filter(|p| !p.auto_accept) {
                let _ = self.shared.trust.update(&peer.device_id, |p| p.auto_accept = true);
            }
        }
        if !imported {
            self.chats.import_history(self.shared.history.recent(usize::MAX), |id| self.shared.trust.contains(id));
        }
        if !auto_accept || !imported {
            self.shared.update_settings(|s| {
                s.auto_accept_migrated = true;
                s.chats_imported = true;
            });
        }
    }

    pub fn start(self: &Arc<Self>) {
        let _runtime = self.shared.runtime.enter();
        self.refresh();
        if let Some(port) = self.discovery_port {
            let handler = Arc::new(Radar(Arc::downgrade(self)));
            match DiscoveryService::start(&self.shared.identity.device_id, port, handler) {
                Ok(service) => drop(self.discovery.set(service)),
                Err(error) => log::write(format!("El descubrimiento no está disponible: {error}")),
            }
        }
        if self.use_ipc {
            let agent = Arc::downgrade(self);
            let handler: ipc::Handler = Arc::new(move |request| {
                let agent = agent.upgrade();
                Box::pin(async move { agent.map_or_else(|| ipc::Response::error("closing"), |a| a.ask(request)) })
            });
            match ipc::Server::start(handler) {
                Ok(server) => *self.ipc.lock() = Some(server),
                Err(error) => log::write(format!("El canal local no está disponible: {error}")),
            }
        }
        self.links.start();
        self.hub.start();
        let this = self.clone();
        self.shared.runtime.spawn(self.stop.clone().run_until_cancelled_owned(async move { this.background().await }));
    }

    async fn background(self: Arc<Self>) {
        let received = self.shared.settings.read(|s| s.receive_folder.clone());
        let shared = self.shared.clone();
        tokio::task::spawn_blocking(move || {
            shared.tidy_portraits();
            crate::transfer::sweep(&received);
        });
        self.check_public_network().await;
        let mut addresses = network::address_snapshot();
        let mut poll = tokio::time::interval(NETWORK_POLL);
        let mut cleaned = Instant::now();
        loop {
            tokio::select! {
                () = self.shared.refresh.notified() => self.refresh(),
                _ = poll.tick() => {
                    let now = tokio::task::spawn_blocking(network::address_snapshot).await.unwrap_or_default();
                    if now != addresses {
                        addresses = now;
                        log::write("Cambió la red.");
                        network::invalidate_cache();
                        if let Some(discovery) = self.discovery.get() {
                            discovery.network_changed();
                        }
                        self.check_public_network().await;
                        // Con otra dirección, los enlaces viejos quedan colgados: tienen que responder ya o se rehacen.
                        self.links.check_all();
                        self.shared.bus.emit(Event::Network);
                    }
                    if cleaned.elapsed() >= HOUSEKEEPING {
                        cleaned = Instant::now();
                        self.shared.peers.sweep(|id| self.links.is_linked(id));
                        self.check_public_network().await;
                        self.shared.peer_cache.save();
                    }
                }
            }
        }
    }

    /// Cancela lo que está en curso avisando al otro lado, y cierra.
    pub async fn shutdown(&self) {
        self.stop.cancel();
        self.ipc.lock().take();
        // Antes que nada, despedirse: quien ya no escucha tampoco se anuncia.
        if let Some(discovery) = self.discovery.get() {
            discovery.stop();
        }
        self.server.stop_listening();
        self.activity.active().iter().for_each(|t| t.cancel.cancel());
        let deadline = Instant::now() + Duration::from_secs(3);
        while !self.activity.active().is_empty() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        self.server.shutdown();
        self.hub.shutdown();
        self.links.shutdown().await;
        self.shared.peer_cache.save();
    }

    // ── Políticas de recepción ──────────────────────────────────────────────────

    /// Aplica lo que haya cambiado en los ajustes, el modo o la red: escuchar o no, y qué se anuncia.
    fn refresh(&self) {
        // Una regla del servidor puede prohibir «Todos».
        if self.shared.everyone_until().is_some() && self.shared.rules().no_everyone {
            self.shared.set_everyone_until(None);
            self.shared.bus.emit(Event::ReceiveMode);
        }
        let should_listen = !self.shared.is_paused_by_network()
            && (self.shared.effective_mode() != ReceiveMode::Nobody || self.pairing.is_window_open());
        if should_listen {
            self.server.listen(self.shared.settings.read(AppSettings::port));
        }
        // Quizá se está cerrando la app en este mismo momento.
        if !should_listen || self.stop.is_cancelled() {
            self.server.stop_listening();
        }
        self.announce();
    }

    fn announce(&self) {
        if let Some(discovery) = self.discovery.get() {
            discovery.announce_soon();
        }
    }

    pub fn update_settings(&self, change: impl FnOnce(&mut AppSettings)) {
        self.shared.update_settings(change);
        self.refresh();
    }

    /// "Todos" dura 10 minutos y vuelve solo al modo anterior. Falso si una regla del servidor lo impide.
    pub fn set_receive_mode(self: &Arc<Self>, mode: ReceiveMode) -> bool {
        if mode == ReceiveMode::Everyone {
            if self.shared.rules().no_everyone {
                return false;
            }
            let until = Utc::now() + EVERYONE_DURATION;
            self.shared.set_everyone_until(Some(until));
            let this = Arc::downgrade(self);
            self.shared.runtime.spawn(async move {
                tokio::time::sleep(EVERYONE_DURATION).await;
                // Si entretanto se cambió de modo o se volvió a activar, decide el último.
                if let Some(agent) = this.upgrade().filter(|a| a.shared.everyone_until().is_none_or(|u| u == until)) {
                    agent.shared.set_everyone_until(None);
                    agent.refresh();
                    agent.shared.bus.emit(Event::ReceiveMode);
                }
            });
            self.refresh();
        } else {
            self.shared.set_everyone_until(None);
            if mode == ReceiveMode::Nobody
                && let Some(discovery) = self.discovery.get()
            {
                discovery.say_goodbye();
            }
            self.update_settings(|s| s.receive_mode = mode);
        }
        self.shared.bus.emit(Event::ReceiveMode);
        true
    }

    pub fn open_pairing(&self) {
        self.pairing.open_window();
        self.refresh();
    }

    pub fn close_pairing(&self) {
        self.pairing.close_window();
        self.refresh();
    }

    /// Permite recibir en la red pública actual hasta cerrar la app.
    pub fn allow_public_network(&self) {
        log::write("Recepción permitida en red pública durante esta sesión.");
        self.shared.allow_public_for_session();
        self.refresh();
        self.shared.bus.emit(Event::Network);
    }

    async fn check_public_network(&self) {
        let Some(check) = self.is_public_network.clone() else { return };
        let Ok(public) = tokio::task::spawn_blocking(move || check()).await else { return };
        if self.shared.set_public_network(public) {
            log::write(if public { "Red pública: recepción en pausa." } else { "Red privada: recepción activa." });
            self.refresh();
            self.shared.bus.emit(Event::Network);
        }
    }

    fn advert(&self) -> Option<Advert> {
        let port = self.shared.listening().filter(|_| !self.shared.is_paused_by_network())?;
        let mode = self.shared.effective_mode();
        let pairing = self.pairing.is_window_open();
        if mode == ReceiveMode::Nobody && !pairing {
            return None;
        }
        let show = mode == ReceiveMode::Everyone || pairing || self.shared.is_visible_nearby();
        let (alias, avatar) = self.shared.settings.read(|s| (s.alias.clone(), s.avatar.clone()));
        let mut caps: Vec<_> = caps::LOCAL.iter().map(ToString::to_string).collect();
        if self.shared.accepts_requests() {
            caps.push(caps::PAIR_REQUEST.into());
        }
        Some(Advert {
            port,
            alias: show.then_some(alias),
            avatar: avatar.filter(|_| show),
            busy: self.server.has_active_sessions(),
            pairing,
            caps,
        })
    }

    // ── Destinos ────────────────────────────────────────────────────────────────

    /// Código de conexión de este equipo (por ejemplo "K7Q2-9XM4"), o `None` sin red.
    pub fn my_code(&self) -> Option<String> {
        let (exclude_virtual, preferred) = self.shared.settings.read(|s| (s.exclude_virtual_adapters, s.port()));
        let ip = network::primary_address(exclude_virtual)?;
        let port = self.server.port().unwrap_or(preferred);
        Some(code::create(SocketAddrV4::new(ip, port), &self.shared.identity.fingerprint))
    }

    pub fn my_addresses(&self) -> Vec<Ipv4Addr> {
        let exclude_virtual = self.shared.settings.read(|s| s.exclude_virtual_adapters);
        network::addresses(exclude_virtual)
    }

    /// Pregunta quién está, para no esperar al siguiente anuncio.
    pub fn query(&self) {
        if let Some(discovery) = self.discovery.get() {
            discovery.query();
        }
    }

    pub fn target_for_peer(&self, device_id: &str) -> Option<Target> {
        let (addr, live) = self.shared.peers.resolve(device_id)?;
        let trusted = self.shared.trust.find(device_id);
        let name =
            trusted.as_ref().map(|t| t.display_name().to_owned()).or_else(|| Some(self.shared.peers.find(device_id)?.name));
        Some(Target {
            addr,
            name: name.unwrap_or_else(|| visuals::short_code(device_id)),
            expected_id: Some(device_id.to_owned()),
            pinned_key: trusted.map(|t| t.public_key),
            code: None,
            from_cache: !live,
        })
    }

    /// Busca a un compañero por deviceId o por nombre; si no se conoce su dirección actual, pregunta en la red.
    pub async fn locate(&self, id_or_name: &str, wait: Duration) -> Option<Target> {
        let id = self.resolve_id(id_or_name)?;
        let online = || self.shared.peers.find(&id).is_some_and(|p| p.presence == Presence::Online);
        if !online() {
            // Solo caché o sin dirección: se consulta la red para no usar una IP vieja.
            self.query();
            let deadline = Instant::now() + wait;
            while !online() && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        self.target_for_peer(&id)
    }

    pub fn resolve_id(&self, id_or_name: &str) -> Option<String> {
        let text = id_or_name.trim();
        if keys::is_valid_device_id(text) {
            return Some(text.to_owned());
        }
        let name = text.to_lowercase();
        // Por su nombre, solo a un compañero: cualquiera de la red puede ponerse el de otro.
        self.shared.peers.snapshot().into_iter().find(|p| p.trusted && p.name.to_lowercase() == name).map(|p| p.device_id)
    }

    /// Destino a partir de "192.168.1.20", "192.168.1.20:45831" o un nombre de equipo.
    pub async fn target_for_address(text: &str) -> Option<Target> {
        let text = text.trim();
        let (host, port) = match text.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') => (host, port.parse().ok().filter(|p| *p > 0)?),
            _ => (text, info::DEFAULT_TCP_PORT),
        };
        if host.is_empty() {
            return None;
        }
        let ip = match host.parse::<Ipv4Addr>() {
            Ok(ip) => ip,
            Err(_) => tokio::net::lookup_host((host, port)).await.ok()?.find_map(|a| match a.ip() {
                IpAddr::V4(ip) => Some(ip),
                IpAddr::V6(_) => None,
            })?,
        };
        Some(Target {
            addr: SocketAddrV4::new(ip, port),
            name: host.to_owned(),
            expected_id: None,
            pinned_key: None,
            code: None,
            from_cache: false,
        })
    }

    pub fn target_for_code(text: &str) -> Option<Target> {
        let code = ConnectionCode::parse(text)?;
        let name = text.trim().to_uppercase();
        Some(Target { addr: code.addr, name, expected_id: None, pinned_key: None, code: Some(code), from_cache: false })
    }

    // ── Envíos ──────────────────────────────────────────────────────────────────

    /// Empieza un envío y devuelve su estado al instante: la interfaz no espera a la red.
    pub fn begin_send(
        self: &Arc<Self>,
        to: impl Into<Destination>,
        paths: Vec<PathBuf>,
        message: Option<String>,
    ) -> Arc<TransferInfo> {
        let to = to.into();
        let message = message.and_then(|m| text::clean_short(&m, text::MAX_MESSAGE));
        let id = match &to {
            Destination::Target(target) => target.expected_id.clone(),
            Destination::Peer(id) => Some(id.clone()),
        };
        let peer = id.as_ref().and_then(|id| self.shared.peers.find(id));
        let (name, trusted) = match &to {
            Destination::Target(target) => (target.name.clone(), target.pinned_key.is_some()),
            Destination::Peer(id) => {
                (peer.as_ref().map_or_else(|| visuals::short_code(id), |p| p.name.clone()), self.shared.trust.contains(id))
            }
        };
        let info = TransferInfo::new(Direction::Send, name, self.shared.bus.clone());
        info.edit(|d| {
            d.peer_id = id;
            d.peer_trusted = trusted;
            d.peer_avatar = peer.and_then(|p| p.avatar);
            d.first_name = paths.first().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy().into_owned();
            d.file_count = paths.len();
            d.sources = Arc::new(paths.clone());
            d.message.clone_from(&message);
        });
        self.activity.started(&info);
        let (this, progress) = (self.clone(), info.clone());
        self.shared.runtime.spawn(async move {
            let cancel = progress.cancel.clone();
            let building = tokio::task::spawn_blocking(move || Manifest::build(&paths, message.as_deref(), &cancel));
            let target = match to {
                Destination::Target(target) => Some(target),
                Destination::Peer(id) => this.locate(&id, LOCATE).await,
            };
            let built = building.await.unwrap_or_else(|e| Err(Error::with(codes::IO, e.to_string())));
            match built.and_then(|m| Ok((m, target.ok_or_else(|| Error::code(codes::UNREACHABLE))?))) {
                Ok((manifest, target)) => {
                    progress.edit(|d| {
                        d.session.clone_from(&manifest.offer.session_id);
                        d.names = manifest.sample_names();
                        d.file_count = manifest.offer.files.len() + manifest.unreadable.len();
                        d.total_bytes = manifest.offer.total_size;
                        d.first_name = manifest.first_name();
                    });
                    let relocate = this.relocate(&target, &progress);
                    this.client.send(target, Arc::new(manifest), progress.clone(), Some(relocate)).await;
                }
                Err(Error::Cancelled) => progress.set_state(TransferState::Cancelled, Some(codes::CANCELLED.into()), None),
                Err(Error::Transfer { code, detail }) => progress.set_state(TransferState::Failed, Some(code), detail),
                Err(error) => progress.set_state(TransferState::Failed, Some(error.to_code()), Some(error.to_string())),
            }
            this.activity.finished(&progress);
        });
        info
    }

    /// Tras un corte a mitad de un envío: la dirección actual del compañero (si cambió de red, la nueva). Se pregunta a la
    /// red y se espera un momento las respuestas.
    fn relocate(self: &Arc<Self>, target: &Target, info: &Arc<TransferInfo>) -> Relocate {
        let (this, target, info) = (self.clone(), target.clone(), info.clone());
        Arc::new(move || {
            let (this, target, info) = (this.clone(), target.clone(), info.clone());
            Box::pin(async move {
                let id = info.details().peer_id.or(target.expected_id)?;
                this.query();
                tokio::time::sleep(Duration::from_millis(600)).await;
                this.target_for_peer(&id).map(|located| Target { name: target.name, ..located })
            })
        })
    }

    /// Descarga archivos o carpetas de un almacén del servidor de la red.
    pub fn download(&self, hub: &str, store: &str, paths: Vec<String>) -> Arc<TransferInfo> {
        self.hub.download(&self.shared, &self.activity, hub, store, paths)
    }

    /// Escribe en el chat de ese compañero y lo entrega ya si está enlazado (si no, en cuanto se enlace).
    pub fn send_chat(&self, peer: &str, text: &str) -> Option<ChatMessage> {
        let message = self.chats.add_own(peer, text)?;
        self.links.push(peer);
        Some(message)
    }

    /// Pone como foto de perfil una parte de la imagen elegida, o la quita. Sus compañeros la ven enseguida. Trabaja con el disco.
    pub fn set_portrait(&self, chosen: Option<(&Draft, Square)>) -> io::Result<()> {
        self.shared.set_portrait(chosen)?;
        self.links.announce_portrait();
        Ok(())
    }

    // ── Compañeros ──────────────────────────────────────────────────────────────

    /// Deja de confiar en ese equipo. La conversación se conserva.
    pub fn forget_peer(&self, device_id: &str) -> io::Result<()> {
        self.shared.trust.remove(device_id)?;
        self.shared.tidy_portraits();
        self.shared.peer_cache.forget(device_id);
        self.links.drop_link(device_id);
        let is_contact = |id: &str| self.shared.trust.contains(id);
        if self.shared.settings.read(|s| s.groups().iter().any(|g| g.members.iter().any(|m| m == device_id))) {
            self.shared.update_settings(|s| {
                crate::storage::groups::prune(s.contact_groups.as_deref_mut().unwrap_or_default(), is_contact)
            });
        }
        self.shared.bus.emit(Event::Peers);
        Ok(())
    }

    /// Genera una identidad nueva, que vale al reiniciar. Los compañeros tendrán que volver a emparejarse.
    pub fn reset_identity(&self) -> io::Result<()> {
        DeviceIdentity::generate().save(&self.shared.paths, &*self.shared.protector)
    }

    // ── Peticiones del CLI ──────────────────────────────────────────────────────

    /// Lo que pide otra copia del programa.
    pub fn ask(self: &Arc<Self>, request: ipc::Request) -> ipc::Response {
        let event = match request.command.as_str() {
            "ping" => return ipc::Response::ok(),
            "show" => Event::Show,
            "quit" => Event::Quit,
            "clipboard" => Event::ClipboardSend,
            "send" => {
                let mut paths = request.paths.unwrap_or_default();
                paths.retain(|p| !p.as_os_str().is_empty());
                paths.truncate(MAX_FILES);
                if paths.is_empty() {
                    return ipc::Response::error("no-paths");
                }
                let to = request.to.filter(|_| !request.pick).and_then(|to| self.resolve_id(&to));
                let key = match to {
                    _ if request.code => BatchKey::Code,
                    Some(id) => BatchKey::To(id),
                    None => BatchKey::Pick,
                };
                self.batch(key, paths, request.message);
                return ipc::Response::ok();
            }
            _ => return ipc::Response::error("unknown-command"),
        };
        self.shared.bus.emit(event);
        ipc::Response::ok()
    }

    /// Con verbos del registro, Windows lanza una invocación por archivo seleccionado: las que llegan juntas se agrupan en un
    /// solo envío.
    fn batch(self: &Arc<Self>, key: BatchKey, paths: Vec<PathBuf>, message: Option<String>) {
        let (arrival, started) = {
            let mut batches = self.batches.lock();
            let now = Instant::now();
            let last = batches.last.replace((key.clone(), now));
            let more = last.is_some_and(|(last, at)| last == key && now - at < SAME_SELECTION);
            let batch = Batch { paths: Vec::new(), message, started: now, arrivals: 0, more };
            let batch = batches.open.entry(key.clone()).or_insert(batch);
            batch.paths.extend(paths);
            batch.arrivals += 1;
            (batch.arrivals, batch.started)
        };
        let window = if arrival == 1 { BATCH_WINDOW } else { LONG_BATCH_WINDOW };
        let most = if matches!(key, BatchKey::To(_)) { SENT_BATCH_MAX } else { BATCH_MAX };
        let this = self.clone();
        self.shared.runtime.spawn(async move {
            tokio::time::sleep(window.min(most.saturating_sub(started.elapsed()))).await;
            let batch = {
                let mut batches = this.batches.lock();
                // Solo entrega la última en llegar, o cualquiera si ya se esperó bastante.
                let ready = |b: &Batch| b.started == started && (b.arrivals == arrival || started.elapsed() >= most);
                if !batches.open.get(&key).is_some_and(ready) {
                    return;
                }
                batches.open.remove(&key)
            };
            if let Some(batch) = batch {
                this.deliver(key, batch).await;
            }
        });
    }

    async fn deliver(self: &Arc<Self>, key: BatchKey, batch: Batch) {
        let mut seen = HashSet::new();
        let mut paths = batch.paths;
        paths.retain(|p| seen.insert(names::fold_case(&p.to_string_lossy(), names::IGNORES_CASE)));
        let picked = |paths| Picked { paths, more: batch.more };
        let event = match key {
            BatchKey::Code => Event::PickCode(picked(paths)),
            BatchKey::Pick => Event::Pick(picked(paths)),
            BatchKey::To(id) => match self.locate(&id, Duration::from_secs(2)).await {
                Some(target) => return drop(self.begin_send(target, paths, batch.message)),
                // No sabemos dónde está: se ofrece elegir otro destino o conectar por código.
                None => Event::Pick(picked(paths)),
            },
        };
        self.shared.bus.emit(event);
    }

    /// Comprueba que hay un equipo en esa dirección y dice quién es (y si es un servidor de Al Toque).
    pub async fn probe(self: &Arc<Self>, target: &Target) -> Result<(String, bool)> {
        let (id, hello) = self.client.probe(target).await?;
        let is_hub = hello.has(caps::HUB);
        if is_hub {
            self.hub.add_manual(&id, target.addr);
        }
        Ok((id, is_hub))
    }

    /// Quién contesta en una dirección escrita sin puerto: una persona o, en `hub_port`, un servidor. Si están los dos, la persona.
    pub async fn probe_both(self: &Arc<Self>, person: Target, hub_port: u16) -> Result<(Target, String, bool)> {
        /// Donde no hay nadie, un firewall puede callarse varios segundos; quien tiene la app contesta enseguida.
        const PATIENCE: Duration = Duration::from_secs(1);
        let server = Target { addr: SocketAddrV4::new(*person.addr.ip(), hub_port), ..person.clone() };
        let ask = async |target: Target| self.probe(&target).await.map(|(id, is_hub)| (target, id, is_hub));
        let (person, server) = (ask(person), ask(server));
        tokio::pin!(person, server);
        tokio::select! {
            biased;
            found = &mut person => match found {
                Ok(found) => Ok(found),
                Err(nobody) => server.await.map_err(|_| nobody),
            },
            found = &mut server => match found {
                Ok(found) => Ok(tokio::time::timeout(PATIENCE, person).await.ok().and_then(Result::ok).unwrap_or(found)),
                Err(_) => person.await,
            },
        }
    }
}

/// Lo que el descubrimiento pregunta y avisa al agente.
struct Radar(Weak<Agent>);

impl DiscoveryHandler for Radar {
    fn advert(&self) -> Option<Advert> {
        self.0.upgrade()?.advert()
    }

    fn exclude_virtual(&self) -> bool {
        self.0.upgrade().is_none_or(|a| a.shared.settings.read(|s| s.exclude_virtual_adapters))
    }

    fn on_hint(&self, hint: Hint) {
        let Some(agent) = self.0.upgrade() else { return };
        let (id, addr) = (hint.device_id.clone(), hint.addr);
        let has = |cap: &str| hint.caps.iter().any(|c| c == cap);
        let (is_hub, wants_call) = (has(caps::HUB), has(caps::CALL_ME));
        agent.shared.peers.on_hint(hint);
        if wants_call {
            agent.server.call_back(&id, addr, true);
        }
        if is_hub {
            agent.hub.notice();
        } else if agent.shared.trust.contains(&id) && !agent.links.is_linked(&id) {
            // Un compañero que aparece (o cambió de dirección) se enlaza enseguida.
            agent.links.kick(&id);
        }
    }

    fn on_bye(&self, device_id: &str) {
        if let Some(agent) = self.0.upgrade() {
            agent.shared.peers.on_bye(device_id);
        }
    }

    fn awaits_call(&self, device_id: &str) -> bool {
        self.0.upgrade().is_some_and(|a| a.shared.calls.expects(device_id))
    }
}
