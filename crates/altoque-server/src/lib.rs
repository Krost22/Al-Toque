//! Al Toque, versión servidor: almacenes de solo lectura para toda la red, y actividad y reglas para los equipos unidos.
//!
//! Los archivos que se mandan las personas no pasan por aquí: siguen yendo directo de un equipo a otro, cifrados.

pub mod activity;
pub mod config;
pub mod devices;
pub mod events;
pub mod failure;
pub mod store;
pub mod traffic;
pub mod updates;
pub mod web;

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use altoque_core::discovery::{Advert, DiscoveryHandler, DiscoveryService, Hint, code, network};
use altoque_core::hub::Rules;
use altoque_core::paths::AppPaths;
use altoque_core::protocol::messages::caps;
use altoque_core::protocol::{bind, tls};
use altoque_core::secure_file::Stored;
use altoque_core::security::{DeviceIdentity, SecretProtector, default_protector, visuals};
use altoque_core::{info, log, releases, secure_file};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_rustls::rustls::ServerConfig;
use tokio_util::sync::CancellationToken;

use crate::activity::ActivityLog;
use crate::config::{Config, Saved, StoreConfig};
use crate::devices::Devices;
use crate::events::{Events, Signal};
use crate::failure::{Failure, Result};
use crate::store::Stores;
use crate::traffic::Traffic;
use crate::updates::Updates;
use crate::web::auth::Auth;

pub const LOG_FILE: &str = "servidor.log";
pub const SETUP_FILE: &str = "codigo-inicial.txt";
/// Si aparece en la carpeta de datos, se olvida la contraseña: solo puede crearlo quien administra el sistema.
pub const FORGET_FILE: &str = "olvidar-clave";
/// Igual, para empezar con otra identidad cuando la suya se perdió.
pub const NEW_IDENTITY_FILE: &str = "identidad-nueva";
const HOUSEKEEPING: Duration = Duration::from_secs(600);
const TRY_AGAIN: Duration = Duration::from_secs(15);

pub struct Options {
    pub paths: AppPaths,
    pub protector: Arc<dyn SecretProtector>,
    pub port: u16,
    /// `None` para no anunciarse en la red (pruebas).
    pub discovery_port: Option<u16>,
    /// Atender solo a este mismo equipo, sin anunciarse: para probar, o detrás de otro programa que lo publica.
    pub local_only: bool,
    /// Dónde se consultan las versiones publicadas.
    pub releases: String,
    /// El programa que se reemplaza solo al actualizar, si se puede.
    pub exe: Option<PathBuf>,
}

impl Options {
    pub fn new(paths: AppPaths) -> Self {
        Self {
            paths,
            protector: default_protector(),
            port: info::HUB_PORT,
            discovery_port: Some(info::DISCOVERY_PORT),
            local_only: false,
            releases: releases::api(),
            exe: None,
        }
    }
}

pub struct Hub {
    pub paths: AppPaths,
    pub identity: DeviceIdentity,
    pub config: Saved<Config>,
    pub devices: Arc<Devices>,
    pub activity: ActivityLog,
    pub stores: Stores,
    pub auth: Auth,
    pub updates: Updates,
    pub traffic: Traffic,
    pub events: Events,
    pub stop: CancellationToken,
    /// El programa tiene que cerrarse (y el sistema lo vuelve a abrir): ya se instaló una versión nueva.
    pub restart: Notify,
    browser_tls: Arc<ServerConfig>,
    host_name: String,
    port: OnceLock<u16>,
    discovery: OnceLock<DiscoveryService>,
    options: (u16, Option<u16>, bool),
}

fn listen_on(port: u16, local_only: bool) -> io::Result<TcpListener> {
    if local_only || network::is_only_here() {
        return bind(Ipv4Addr::LOCALHOST.into(), port);
    }
    bind(Ipv6Addr::UNSPECIFIED.into(), port).or_else(|_| bind(Ipv4Addr::UNSPECIFIED.into(), port))
}

/// Los datos no se dejan abrir: en vez de quedar apagado sin que nadie sepa por qué, el panel lo cuenta hasta que se prueba otra vez.
pub async fn explain(port: u16, local_only: bool, problem: &str) {
    let telling = async {
        match listen_on(port, local_only) {
            Ok(listener) => web::explain(listener, problem).await,
            Err(_) => std::future::pending().await,
        }
    };
    let _ = tokio::time::timeout(TRY_AGAIN, telling).await;
}

/// Lo que queda libre en el disco de esa carpeta.
pub fn free_bytes(path: &Path) -> Option<u64> {
    fs4::available_space(path).ok()
}

/// La identidad del servidor. Si se perdió, los equipos unidos no reconocerían la nueva y nadie sabría por qué: decide quien
/// administra, con `altoque-servidor identidad`.
fn identity(paths: &AppPaths, protector: &dyn SecretProtector, devices: &Devices) -> io::Result<DeviceIdentity> {
    let (file, asked) = (paths.identity_file(), paths.config_dir.join(NEW_IDENTITY_FILE));
    let stored = DeviceIdentity::load(paths, protector)?;
    if let Stored::Good(identity) = stored {
        let _ = std::fs::remove_file(asked);
        return Ok(identity);
    }
    if !devices.is_empty() && !asked.exists() {
        let text = format!(
            "La identidad de este servidor («{}») está dañada o falta, y sin ella los equipos unidos no lo reconocerían. Recupérala \
             de una copia de la carpeta de datos o, si no tienes, empieza con otra («altoque-servidor identidad») y vuelve a unir \
             los equipos.",
            secure_file::name(&file)
        );
        return Err(io::Error::new(io::ErrorKind::InvalidData, text));
    }
    secure_file::set_aside(&file);
    let fresh = DeviceIdentity::generate();
    fresh.save(paths, protector)?;
    let _ = std::fs::remove_file(asked);
    log::write("El servidor empieza con una identidad nueva.");
    Ok(fresh)
}

impl Hub {
    /// Hay que llamarlo dentro del runtime de tokio.
    pub fn new(options: Options) -> io::Result<Arc<Self>> {
        let Options { paths, protector, port, discovery_port, local_only, releases, exe } = options;
        log::initialize(&paths.log_dir(), LOG_FILE);
        let events = Events::default();
        let devices = Arc::new(Devices::load(paths.config_dir.join("equipos.json"), events.clone())?);
        let identity = identity(&paths, &*protector, &devices)?;
        let config: Saved<Config> = Saved::load(paths.config_dir.join("servidor.json"))?;
        let hub = Arc::new(Self {
            browser_tls: tls::browser(&identity),
            devices,
            activity: ActivityLog::load(paths.config_dir.join("actividad.jsonl"), events.clone()),
            stores: Stores::new(&paths.config_dir, events.clone())?,
            auth: Auth::new(paths.config_dir.join("sesiones.json"))?,
            updates: Updates::new(&releases, paths.config_dir.join("actualizaciones"), exe),
            traffic: Traffic::default(),
            stop: CancellationToken::new(),
            restart: Notify::new(),
            host_name: gethostname::gethostname().to_string_lossy().to_lowercase(),
            port: OnceLock::new(),
            discovery: OnceLock::new(),
            options: (port, discovery_port, local_only),
            events,
            config,
            identity,
            paths,
        });
        hub.stores.sync(&hub.config.read(|c| c.stores.clone()));
        // Se olvidó la contraseña con el servidor cerrado: quien había entrado con ella ya no administra.
        if hub.config.read(|c| c.password.is_none()) {
            hub.auth.close_all();
        }
        log::write(format!(
            "{} Servidor {} · equipo {}",
            info::NAME,
            info::VERSION,
            visuals::short_code(&hub.identity.device_id)
        ));
        Ok(hub)
    }

    /// Empieza a atender. Falla si el puerto está ocupado: los equipos y los navegadores cuentan con que sea siempre el mismo.
    pub fn start(self: &Arc<Self>) -> io::Result<()> {
        let (port, discovery_port, local_only) = self.options;
        let listener = listen_on(port, local_only)?;
        let port = listener.local_addr()?.port();
        let _ = self.port.set(port);
        log::write(format!("Atendiendo en el puerto {port}."));
        tokio::spawn(self.stop.clone().run_until_cancelled_owned(web::listen(self.clone(), listener)));
        if let Some(udp) = discovery_port.filter(|_| !local_only) {
            match DiscoveryService::start(&self.identity.device_id, udp, Arc::new(Beacon(Arc::downgrade(self)))) {
                Ok(service) => drop(self.discovery.set(service)),
                Err(error) => log::write(format!("No se puede anunciar en la red: {error}")),
            }
        }
        self.offer_setup_code();
        let this = Arc::downgrade(self);
        tokio::spawn(self.stop.clone().run_until_cancelled_owned(background(this.clone())));
        tokio::spawn(self.stop.clone().run_until_cancelled_owned(Updates::watch(this)));
        Ok(())
    }

    pub async fn shutdown(&self) {
        if let Some(discovery) = self.discovery.get() {
            discovery.stop();
        }
        self.stop.cancel();
        self.devices.flush();
        // Un momento para que las conexiones se cierren solas.
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    pub fn port(&self) -> u16 {
        self.port.get().copied().unwrap_or(self.options.0)
    }

    pub fn name(&self) -> String {
        let name = self.config.read(|c| c.name.clone());
        if name.is_empty() { "Al Toque".into() } else { name }
    }

    // ── Direcciones ─────────────────────────────────────────────────────────────

    /// Dónde se abre desde un navegador de la red.
    pub fn addresses(&self) -> Vec<String> {
        let mut list = network::addresses(true);
        list.sort_by_key(|a| (!a.is_private(), *a));
        list.dedup();
        // Las 169.254 son de adaptadores sin red: solo sirven si no hay otra.
        if list.iter().any(|a| !a.is_link_local()) {
            list.retain(|a| !a.is_link_local());
        }
        list.iter().map(|a| format!("http://{a}:{}", self.port())).collect()
    }

    /// Código para conectarse desde la app en redes que bloquean el descubrimiento.
    pub fn code(&self) -> Option<String> {
        let ip = network::primary_address(true)?;
        Some(code::create(SocketAddrV4::new(ip, self.port()), &self.identity.fingerprint))
    }

    /// ¿Es uno de los nombres de este servidor? Un nombre de internet que apunte a esta IP no lo es.
    pub fn is_own_host(&self, host: &str) -> bool {
        const PRIVATE: [&str; 9] = ["local", "lan", "home", "internal", "localdomain", "intranet", "corp", "private", "arpa"];
        let name = host
            .strip_prefix('[')
            .and_then(|h| h.split_once(']'))
            .map_or_else(|| host.rsplit_once(':').map_or(host, |(name, _)| name).to_lowercase(), |(ip, _)| ip.to_lowercase());
        name.parse::<std::net::IpAddr>().is_ok()
            || name == "localhost"
            || name == self.host_name
            || name.rsplit_once('.').is_some_and(|(_, zone)| PRIVATE.contains(&zone))
            || self.config.read(|c| c.hosts.iter().any(|h| h.eq_ignore_ascii_case(&name)))
    }

    /// ¿Quien llama está delante de este equipo? Con «--solo-aqui» no se sabe: pudo pasarle la llamada otro programa.
    pub fn is_beside(&self, ip: IpAddr) -> bool {
        network::is_this_computer(ip) && !self.options.2
    }

    fn setup_file(&self) -> PathBuf {
        self.paths.config_dir.join(SETUP_FILE)
    }

    /// Mientras no tenga contraseña, el código para configurarlo desde otro equipo queda a mano de quien administra.
    fn offer_setup_code(&self) {
        if self.config.read(|c| c.password.is_none()) {
            let _ = secure_file::write(&self.setup_file(), self.auth.setup_code.as_bytes());
        }
    }

    /// `altoque-servidor clave`: vuelve a pedir una contraseña nueva, sin tocar nada más.
    fn forget_password(&self) {
        if self.config.update(|c| c.password = None).is_ok() {
            self.auth.close_all();
            self.offer_setup_code();
            log::write("Se olvidó la contraseña del panel.");
        }
        let _ = std::fs::remove_file(self.paths.config_dir.join(FORGET_FILE));
    }

    pub fn forget_setup_code(&self) {
        let _ = std::fs::remove_file(self.setup_file());
    }

    // ── Reglas y equipos ────────────────────────────────────────────────────────

    /// Las reglas como se reparten: con la lista de unidos si solo se puede enviar entre ellos.
    pub fn rules(&self) -> Rules {
        let mut rules = self.config.read(|c| c.rules.clone());
        if rules.members_only {
            rules.members = self.devices.member_ids().into_iter().collect();
        }
        rules
    }

    /// Si solo se puede enviar entre unidos, todos necesitan la lista nueva.
    pub fn members_changed(&self) {
        if self.config.read(|c| c.rules.members_only) {
            self.events.emit(Signal::Hub);
        }
    }

    // ── Almacenes ───────────────────────────────────────────────────────────────

    pub fn change_stores(&self, change: impl FnOnce(&mut Vec<StoreConfig>)) -> Result<()> {
        let stores = self.config.update(|c| {
            change(&mut c.stores);
            c.stores.clone()
        })?;
        self.stores.sync(&stores);
        self.events.emit(Signal::Hub);
        Ok(())
    }

    /// Una carpeta del servidor que se quiere compartir tal como está.
    pub fn check_shared_folder(&self, folder: &str) -> Result<PathBuf> {
        let path = PathBuf::from(folder);
        let bad = |code| Err(Failure::bad(code, folder));
        if !path.is_absolute() || !path.is_dir() {
            return bad("folder");
        }
        let real = path.canonicalize()?;
        // Ni una unidad entera ni los datos del propio servidor, donde están sus claves.
        let data = self.paths.config_dir.canonicalize()?;
        if real.parent().is_none() || real.starts_with(&data) || data.starts_with(&real) || is_off_limits(&real) {
            return bad("folderUnsafe");
        }
        std::fs::read_dir(&path).map_err(|_| Failure::bad("denied", folder))?;
        Ok(path)
    }

    fn retired_dir(&self) -> PathBuf {
        self.paths.config_dir.join("almacenes-quitados")
    }

    /// Aparta la carpeta de un almacén que se quitó. Se borra sola al mes.
    pub fn retire_folder(&self, root: &Path) -> Result<()> {
        let stamp = chrono::Utc::now().format("%Y-%m-%d %H%M%S");
        let name = format!("{stamp} {}", root.file_name().unwrap_or_default().to_string_lossy());
        std::fs::create_dir_all(self.retired_dir())?;
        // En Windows, quien vigilaba la carpeta puede tardar un instante en soltarla.
        for attempt in 1.. {
            match std::fs::rename(root, self.retired_dir().join(&name)) {
                Ok(()) => break,
                Err(error) if attempt == 10 => return Err(error.into()),
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        Ok(())
    }

    pub fn free_bytes(&self) -> Option<u64> {
        free_bytes(&self.stores.dir)
    }

    fn tidy(&self) {
        self.activity.tidy(self.config.read(|c| c.keep_days));
        self.devices.flush();
        self.stores.tidy();
        let old = std::time::SystemTime::now() - Duration::from_secs(30 * 24 * 3600);
        for entry in std::fs::read_dir(self.retired_dir()).into_iter().flatten().flatten() {
            // El nombre empieza por la fecha en que se quitó.
            let name = entry.file_name().to_string_lossy().into_owned();
            let at = name.get(..17).and_then(|d| chrono::NaiveDateTime::parse_from_str(d, "%Y-%m-%d %H%M%S").ok());
            if at.is_some_and(|at| std::time::SystemTime::from(at.and_utc()) < old) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// Las carpetas donde poder dejar un archivo es poder ejecutarlo: las del sistema, la de este programa (que se cambia él mismo al
/// actualizarse) y las que cada cuenta lee al entrar. Quien administra los almacenes no tiene por qué administrar el equipo.
fn is_off_limits(real: &Path) -> bool {
    const SYSTEM: [&str; 13] = [
        "/bin", "/boot", "/dev", "/etc", "/lib", "/proc", "/run", "/sbin", "/sys", "/usr", "/Applications", "/Library", "/System",
    ];
    let home = dirs::home_dir();
    let own = |folder: &str| home.as_ref().map(|home| home.join(folder));
    let mut inside = vec![dirs::config_dir(), own(".ssh"), own(".local"), own("Library")];
    if cfg!(windows) {
        let programs = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"];
        inside.extend(programs.map(|name| std::env::var_os(name).map(PathBuf::from)));
    } else {
        inside.extend(SYSTEM.map(|folder| Some(folder.into())));
    }
    let known = |path: PathBuf| path.canonicalize().ok();
    let holds = [std::env::current_exe().ok(), home.clone()];
    inside.into_iter().flatten().filter_map(known).any(|folder| real.starts_with(folder))
        || holds.into_iter().flatten().filter_map(known).any(|path| path.starts_with(real))
}

async fn background(hub: Weak<Hub>) {
    let mut addresses = network::address_snapshot();
    let mut tidied = tokio::time::Instant::now() - HOUSEKEEPING;
    loop {
        {
            let Some(hub) = hub.upgrade() else { return };
            if hub.paths.config_dir.join(FORGET_FILE).exists() {
                hub.forget_password();
            }
            let now = network::address_snapshot();
            if now != addresses {
                addresses = now;
                if let Some(discovery) = hub.discovery.get() {
                    discovery.network_changed();
                }
                hub.events.emit(Signal::Presence);
            }
            if tidied.elapsed() >= HOUSEKEEPING {
                tidied = tokio::time::Instant::now();
                let _ = tokio::task::spawn_blocking(move || hub.tidy()).await;
            }
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

/// Se anuncia en la red como servidor. No le interesan los demás anuncios.
struct Beacon(Weak<Hub>);

impl DiscoveryHandler for Beacon {
    fn advert(&self) -> Option<Advert> {
        let hub = self.0.upgrade()?;
        // Sin nombre: las versiones anteriores lo mostrarían como una persona cercana. Lo dice al conectarse.
        Some(Advert { port: *hub.port.get()?, caps: vec![caps::HUB.into()], ..Advert::default() })
    }

    fn exclude_virtual(&self) -> bool {
        true
    }

    fn on_hint(&self, _: Hint) {}

    fn on_bye(&self, _: &str) {}

    fn looks_for_others(&self) -> bool {
        false
    }
}
