//! Un agente de verdad con una carpeta temporal, sin descubrimiento ni canal local.

use std::net::{Ipv4Addr, SocketAddrV4, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use altoque_core::discovery::{Hint, network};
use altoque_core::pairing::{PairingOutcome, PairingPrompt};
use altoque_core::paths::AppPaths;
use altoque_core::security::FilePermissions;
use altoque_core::storage::{AppSettings, ReceiveMode};
use altoque_core::transfer::{IncomingOffer, Target, TransferInfo, TransferState};
use altoque_core::{Agent, AgentOptions, Event};
use tempfile::TempDir;

pub const LIMIT: Duration = Duration::from_secs(40);

type Reply = Box<dyn Fn(&IncomingOffer) -> bool + Send>;

/// Todo lo que avisó el agente, y cómo responde "el usuario".
#[derive(Default)]
pub struct Seen {
    pub prompts: Vec<Arc<PairingPrompt>>,
    pub paired: Vec<PairingOutcome>,
    pub offers: Vec<Arc<IncomingOffer>>,
    pub started: Vec<Arc<TransferInfo>>,
    pub finished: Vec<Arc<TransferInfo>>,
    pub states: Vec<TransferState>,
    pub confirm: Option<bool>,
    pub reply: Option<Reply>,
}

pub struct TestAgent {
    dir: TempDir,
    pub agent: Arc<Agent>,
    seen: Arc<Mutex<Seen>>,
    public_network: bool,
    pair_requests: bool,
    discovery_port: Option<u16>,
}

/// Un puerto que no usa ninguna otra prueba, tampoco las de otro proceso que corra a la vez: cada proceso reserva un tramo
/// ocupando su primer puerto.
pub fn own_port() -> u16 {
    const LENGTH: u16 = 500;
    static NEXT: AtomicU16 = AtomicU16::new(0);
    static BLOCK: LazyLock<(TcpListener, u16)> = LazyLock::new(|| {
        let reserve = |start| Some((TcpListener::bind((Ipv4Addr::LOCALHOST, start)).ok()?, start));
        (20_000..45_000).step_by(LENGTH.into()).find_map(reserve).expect("un tramo de puertos libre")
    });
    BLOCK.1 + 1 + NEXT.fetch_add(1, Ordering::Relaxed) % (LENGTH - 1)
}

impl TestAgent {
    pub fn new(alias: &str) -> Self {
        Self::with(alias, false, false)
    }

    /// `pair_requests`: muestra solicitudes de conexión sin abrir «Emparejar», como la app de escritorio.
    pub fn with(alias: &str, public_network: bool, pair_requests: bool) -> Self {
        Self::build(alias, public_network, pair_requests, None)
    }

    /// Como la app: se anuncia en la red y oye a los que usan ese mismo puerto.
    pub fn on_air(alias: &str, discovery_port: u16) -> Self {
        Self::build(alias, false, true, Some(discovery_port))
    }

    fn build(alias: &str, public_network: bool, pair_requests: bool, discovery_port: Option<u16>) -> Self {
        network::stay_here();
        if std::env::var_os("ALTOQUE_REGISTRO").is_some() {
            altoque_core::log::set_echo(|line| eprintln!("{line}"));
        }
        let dir = tempfile::Builder::new().prefix("altoque-test-").tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::create_dir_all(dir.path().join("inbox")).unwrap();
        let seen = Arc::default();
        let agent = open(dir.path(), public_network, pair_requests, discovery_port, &seen, |s| {
            s.alias = alias.into();
            s.welcome_done = true;
            s.tcp_port = own_port().into();
            s.receive_folder = dir.path().join("inbox");
        });
        Self { dir, agent, seen, public_network, pair_requests, discovery_port }
    }

    pub async fn stop(&self) {
        let port = self.agent.server.port();
        self.agent.shutdown().await;
        // Se suelta un instante después. En la app, al terminar el programa.
        if let Some(port) = port {
            until("suelta el puerto", || TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()).await;
        }
    }

    /// Cierra el agente y lo vuelve a abrir con sus mismos datos, como reiniciar la PC; si se quiere, en otro puerto.
    pub async fn restart(&mut self, port: Option<u16>) {
        self.stop().await;
        self.agent = open(self.dir.path(), self.public_network, self.pair_requests, self.discovery_port, &self.seen, |s| {
            if let Some(port) = port {
                s.tcp_port = port.into();
            }
        });
    }

    pub fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap()
    }

    pub fn id(&self) -> &str {
        &self.agent.shared.identity.device_id
    }

    pub fn addr(&self) -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.agent.server.port().expect("está escuchando"))
    }

    pub fn source(&self) -> PathBuf {
        self.dir.path().join("src")
    }

    pub fn inbox(&self) -> PathBuf {
        self.dir.path().join("inbox")
    }

    pub fn accept_everyone(&self) {
        self.agent.set_receive_mode(ReceiveMode::Everyone);
        self.on_offer(|o| o.accept(None, Default::default()));
    }

    /// Como si su firewall no dejara entrar a nadie: donde dice que escucha no contesta ninguno.
    pub fn wall_off(&self) -> SocketAddrV4 {
        let closed = own_port();
        self.agent.shared.set_listening(Some(closed));
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, closed)
    }

    pub fn on_offer(&self, reply: impl Fn(&IncomingOffer) -> bool + Send + 'static) {
        self.seen().reply = Some(Box::new(reply));
    }

    pub fn write(&self, relative: &str, size: usize) -> PathBuf {
        let path = self.source().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut data = vec![0; size];
        rand::fill(&mut data[..]);
        std::fs::write(&path, data).unwrap();
        path
    }

    pub fn inbox_names(&self) -> Vec<String> {
        names_in(&self.inbox())
    }

    pub async fn send(&self, target: Target, paths: &[PathBuf]) -> Arc<TransferInfo> {
        let info = self.agent.begin_send(target, paths.to_vec(), None);
        finished(&info).await;
        info
    }
}

fn open(
    dir: &Path,
    public_network: bool,
    allow_pair_requests: bool,
    discovery_port: Option<u16>,
    seen: &Arc<Mutex<Seen>>,
    configure: impl FnOnce(&mut AppSettings),
) -> Arc<Agent> {
    let agent = Agent::new(AgentOptions {
        protector: Arc::new(FilePermissions),
        is_public_network: Some(Arc::new(move || public_network)),
        ipc: false,
        discovery_port,
        allow_pair_requests,
        ..AgentOptions::new(AppPaths::create(dir.join("config"), false).unwrap())
    })
    .unwrap();
    agent.shared.settings.update(configure).unwrap();
    let mut events = agent.shared.bus.subscribe();
    let seen = seen.clone();
    tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            let mut seen = seen.lock().unwrap();
            match event {
                Event::Pairing(prompt) => {
                    if let Some(answer) = seen.confirm {
                        prompt.confirm(answer);
                    }
                    seen.prompts.push(prompt);
                }
                Event::PairingFinished { outcome, .. } => seen.paired.push(outcome),
                Event::Offer(offer) => {
                    if let Some(reply) = &seen.reply {
                        reply(&offer);
                    }
                    seen.offers.push(offer);
                }
                Event::TransferStarted(info) => seen.started.push(info),
                Event::TransferChanged(info) => seen.states.push(info.state()),
                Event::TransferFinished(info) => seen.finished.push(info),
                _ => {}
            }
        }
    });
    agent.start();
    agent
}

pub fn target(to: &TestAgent) -> Target {
    Target { addr: to.addr(), name: "destino".into(), expected_id: None, pinned_key: None, code: None, from_cache: false }
}

pub fn trusted(to: &TestAgent) -> Target {
    Target { pinned_key: Some(to.agent.shared.identity.public_key.clone()), expected_id: Some(to.id().into()), ..target(to) }
}

/// Como si no llegara a ninguno de los dos el anuncio del otro: solo se conocen por la conexión.
pub async fn pair_unannounced(a: &TestAgent, b: &TestAgent) {
    a.seen().confirm = Some(true);
    b.seen().confirm = Some(true);
    b.agent.open_pairing();
    let outcome = a.agent.pairing.pair_with(b.addr(), Some(b.id().into())).await;
    assert_eq!(outcome, PairingOutcome::Paired);
    until("los dos guardan la confianza", || b.agent.shared.trust.contains(a.id())).await;
}

pub async fn pair(a: &TestAgent, b: &TestAgent) {
    pair_unannounced(a, b).await;
    introduce(a, b);
    introduce(b, a);
}

pub async fn linked(a: &TestAgent, b: &TestAgent) {
    until("quedan enlazados", || a.agent.links.is_linked(b.id()) && b.agent.links.is_linked(a.id())).await;
}

/// Sin descubrimiento: cada uno se entera de dónde está el otro como si llegara su anuncio.
pub fn introduce(who: &TestAgent, other: &TestAgent) {
    announce(who, other.id(), other.addr());
}

pub fn announce(who: &TestAgent, id: &str, addr: SocketAddrV4) {
    who.agent.shared.peers.on_hint(Hint {
        device_id: id.into(),
        addr,
        alias: None,
        os: Some("linux".into()),
        avatar: None,
        busy: false,
        pairing: false,
        caps: vec!["chat".into()],
    });
}

pub async fn until(what: &str, condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < LIMIT, "no se cumplió a tiempo: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// En un equipo lento puede tardar; lo que no puede es dejar de avanzar.
pub async fn finished(info: &TransferInfo) {
    let so_far = || (info.state(), info.files_done(), info.transferred());
    let (mut last, mut since) = (so_far(), Instant::now());
    while !info.is_finished() {
        if so_far() != last {
            (last, since) = (so_far(), Instant::now());
        }
        assert!(since.elapsed() < LIMIT, "el envío dejó de avanzar: {last:?} de {} bytes", info.details().total_bytes);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

pub fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> =
        std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

pub fn assert_same(expected: &Path, actual: &Path) {
    let read = |p: &Path| std::fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    assert!(read(expected) == read(actual), "{} no llegó igual", actual.display());
}
