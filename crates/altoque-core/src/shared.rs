//! Lo que comparten todas las partes del agente: identidad, almacenes de datos y políticas vigentes.

use std::collections::HashSet;
use std::io;
use std::net::SocketAddrV4;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use tokio::runtime::Handle;
use tokio::sync::Notify;

use crate::bus::{Bus, Event};
use crate::calls::Calls;
use crate::discovery::PeerDirectory;
use crate::hub::Rules;
use crate::paths::AppPaths;
use crate::portraits::Portraits;
use crate::profile::Profile;
use crate::protocol::messages::{Hello, caps};
use crate::security::{DeviceIdentity, Sealer, SecretProtector, visuals};
use crate::storage::{AppSettings, HistoryStore, PeerCache, ReceiveMode, SettingsStore, TrustStore};
use crate::{info, log};

pub const EVERYONE_DURATION: Duration = Duration::from_secs(600);

#[derive(Default)]
struct State {
    everyone_until: Option<DateTime<Utc>>,
    public_network: bool,
    /// Permitido recibir en la red pública actual hasta cerrar la app.
    public_allowed: bool,
    /// Bloqueados en esta ejecución ("rechazar y bloquear").
    blocked: HashSet<String>,
    rules: Rules,
}

pub struct Shared {
    pub paths: AppPaths,
    pub protector: Arc<dyn SecretProtector>,
    pub identity: DeviceIdentity,
    pub identity_was_created: bool,
    /// Sella los archivos de datos de este equipo.
    pub sealer: Sealer,
    pub(crate) chat_key: [u8; 32],
    pub settings: SettingsStore,
    pub trust: Arc<TrustStore>,
    pub history: HistoryStore,
    pub portraits: Portraits,
    pub peer_cache: Arc<PeerCache>,
    pub peers: PeerDirectory,
    /// Con quienes no se dejan llamar.
    pub calls: Calls,
    pub bus: Bus,
    pub runtime: Handle,
    /// Cambió algo que decide si se escucha y qué se anuncia; lo atiende el agente.
    pub refresh: Notify,
    /// La interfaz sabe mostrar solicitudes de conexión que llegan sin abrir «Emparejar».
    pub allow_pair_requests: bool,
    /// El puerto en el que se escucha ahora; 0 si no se escucha.
    listening: AtomicU16,
    state: Mutex<State>,
}

impl Shared {
    pub fn load(paths: AppPaths, protector: Arc<dyn SecretProtector>, allow_pair_requests: bool) -> io::Result<Arc<Self>> {
        let Profile { paths, identity, is_new, sealer, chat_key, is_apart } = Profile::open(paths, &*protector)?;
        let settings = SettingsStore::load(&paths, sealer.clone())?;
        if is_apart {
            settings.update(|s| s.started_apart = true)?;
        }
        let trust = Arc::new(TrustStore::load(&paths, sealer.clone())?);
        let peer_cache = Arc::new(PeerCache::load(&paths));
        let bus = Bus::default();
        Ok(Arc::new(Self {
            history: HistoryStore::load(&paths),
            portraits: Portraits::new(paths.portrait_dir()),
            peers: PeerDirectory::new(trust.clone(), peer_cache.clone(), bus.clone()),
            calls: Calls::default(),
            paths,
            protector,
            identity,
            identity_was_created: is_new,
            sealer,
            chat_key,
            settings,
            trust,
            peer_cache,
            bus,
            runtime: Handle::current(),
            refresh: Notify::new(),
            allow_pair_requests,
            listening: AtomicU16::new(0),
            state: Mutex::default(),
        }))
    }

    pub fn hello(&self, purpose: &str) -> Hello {
        self.settings.read(|s| Hello {
            v: info::PROTOCOL_VERSION,
            purpose: purpose.into(),
            alias: s.alias.clone(),
            os: info::os_name().into(),
            app_version: info::VERSION.into(),
            caps: caps::for_hello(s.avatar.as_deref(), self.listening(), Utc::now()),
        })
    }

    /// El puerto en el que se escucha ahora.
    pub fn listening(&self) -> Option<u16> {
        Some(self.listening.load(Ordering::Relaxed)).filter(|port| *port > 0)
    }

    pub fn set_listening(&self, port: Option<u16>) {
        self.listening.store(port.unwrap_or(0), Ordering::Relaxed);
    }

    // ── Políticas ────────────────────────────────────────────────────────────────

    /// Modo vigente, incluido "Todos" temporal.
    pub fn effective_mode(&self) -> ReceiveMode {
        if self.everyone_until().is_some() { ReceiveMode::Everyone } else { self.settings.read(|s| s.receive_mode) }
    }

    pub fn everyone_until(&self) -> Option<DateTime<Utc>> {
        self.state.lock().everyone_until.filter(|until| *until > Utc::now())
    }

    pub fn set_everyone_until(&self, until: Option<DateTime<Utc>>) {
        self.state.lock().everyone_until = until;
    }

    pub fn is_public_network(&self) -> bool {
        self.state.lock().public_network
    }

    /// Devuelve si cambió.
    pub fn set_public_network(&self, public: bool) -> bool {
        std::mem::replace(&mut self.state.lock().public_network, public) != public
    }

    pub fn allow_public_for_session(&self) {
        self.state.lock().public_allowed = true;
    }

    /// La recepción está en pausa porque la red es pública y no se permitió.
    pub fn is_paused_by_network(&self) -> bool {
        let state = self.state.lock();
        state.public_network && !state.public_allowed && !self.settings.read(|s| s.allow_public_networks)
    }

    /// Recibiendo, los equipos cercanos ven el nombre y el avatar (para pedir conectarse), salvo que se apague en Ajustes. En una
    /// red pública, solo si se permitió recibir en ella. Antes de elegir el nombre en la bienvenida nadie lo ve: sería el de la
    /// máquina.
    pub fn is_visible_nearby(&self) -> bool {
        self.settings.read(|s| s.visible_nearby && s.welcome_done)
            && self.effective_mode() != ReceiveMode::Nobody
            && !self.is_paused_by_network()
    }

    /// ¿Se le puede mostrar a este usuario una solicitud de conexión de ese equipo sin que haya abierto «Conectar»? La de un
    /// compañero, siempre que se reciba: si lo pide, es que perdió su lista.
    pub fn accepts_request_from(&self, device_id: &str) -> bool {
        let known = self.trust.contains(device_id) && self.effective_mode() != ReceiveMode::Nobody;
        self.allow_pair_requests && (known || self.is_visible_nearby()) && !self.is_blocked(device_id)
    }

    pub fn accepts_requests(&self) -> bool {
        self.allow_pair_requests && self.is_visible_nearby()
    }

    pub fn is_blocked(&self, device_id: &str) -> bool {
        self.state.lock().blocked.contains(device_id)
    }

    pub fn block(&self, device_id: &str) {
        self.state.lock().blocked.insert(device_id.to_owned());
        log::write(format!("Equipo bloqueado en esta sesión: {}", visuals::short_code(device_id)));
    }

    pub fn unblock(&self, device_id: &str) {
        self.state.lock().blocked.remove(device_id);
    }

    /// Reglas del servidor de la red al que está unido este equipo (sin servidor, todo permitido).
    pub fn rules(&self) -> Rules {
        self.state.lock().rules.clone()
    }

    pub fn set_rules(&self, rules: Rules) {
        self.state.lock().rules = rules;
        self.bus.emit(Event::Hub);
    }

    // ── Compañeros ───────────────────────────────────────────────────────────────

    /// La clave de ese equipo quedó comprobada por TLS.
    pub fn peer_verified(&self, device_id: &str, reachable_at: Option<SocketAddrV4>, hello: &Hello) {
        let avatar = hello.avatar();
        self.peers.mark_verified(device_id, reachable_at, hello);
        // El avatar de un compañero de confianza se recuerda para mostrarlo aunque no esté conectado.
        if avatar.is_some() && self.trust.find(device_id).is_some_and(|t| t.avatar != avatar) {
            let _ = self.trust.update(device_id, |t| t.avatar = avatar);
        }
    }

    pub fn update_settings(&self, change: impl FnOnce(&mut AppSettings)) {
        if let Err(error) = self.settings.update(change) {
            log::write(format!("No se pudieron guardar los ajustes: {error}"));
        }
        self.bus.emit(Event::Settings);
    }
}
