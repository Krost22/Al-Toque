//! La autoprueba: dos agentes en el mismo aparato se conectan, se mandan un archivo prestado y se escriben. Dice en unos segundos
//! si esta compilación funciona en él, sin tener otro equipo al lado.

use std::error::Error;
use std::fs::{self, File};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use altoque_core::discovery::{Hint, network};
use altoque_core::pairing::PairingOutcome;
use altoque_core::paths::AppPaths;
use altoque_core::security::random_bytes;
use altoque_core::transfer::{Target, TransferState, lent};
use altoque_core::{Agent, AgentOptions, Event};

const LIMIT: Duration = Duration::from_secs(60);
const SIZE: usize = 3 << 20;

type Outcome<T = ()> = Result<T, Box<dyn Error + Send + Sync>>;

/// Lo hace todo dentro de `dir` y cuenta cómo fue en una línea.
pub async fn check(dir: &Path) -> String {
    network::accept_loopback(true);
    let outcome = tokio::time::timeout(LIMIT, run(dir)).await;
    network::accept_loopback(false);
    match outcome {
        Ok(Ok(said)) => format!("ALTOQUE_SELFTEST OK {said}"),
        Ok(Err(why)) => format!("ALTOQUE_SELFTEST FAIL {why}"),
        Err(_) => "ALTOQUE_SELFTEST FAIL no terminó a tiempo".to_owned(),
    }
}

fn agent(dir: &Path, name: &str, port: i32) -> Outcome<Arc<Agent>> {
    let options = AgentOptions {
        ipc: false,
        discovery_port: None,
        is_public_network: Some(Arc::new(|| false)),
        ..AgentOptions::new(AppPaths::create(dir.join(name), false)?)
    };
    let agent = Agent::new(options)?;
    agent.update_settings(|s| {
        s.alias = name.to_owned();
        s.welcome_done = true;
        s.tcp_port = port;
        s.receive_folder = dir.join(name).join("recibido");
    });
    let mut events = agent.shared.bus.subscribe();
    tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            if let Event::Pairing(prompt) = event {
                prompt.confirm(true);
            }
        }
    });
    agent.start();
    Ok(agent)
}

fn address(of: &Agent) -> Outcome<SocketAddrV4> {
    Ok(SocketAddrV4::new(Ipv4Addr::LOCALHOST, of.server.port().ok_or("no pudo escuchar en la red")?))
}

/// Le dice a `who` dónde está `other`, como si hubiera oído su anuncio.
fn introduce(who: &Agent, other: &Agent) -> Outcome {
    who.shared.peers.on_hint(Hint {
        device_id: other.shared.identity.device_id.clone(),
        addr: address(other)?,
        alias: None,
        os: None,
        avatar: None,
        busy: false,
        pairing: false,
        caps: vec!["chat".into()],
    });
    Ok(())
}

async fn until(what: &str, condition: impl Fn() -> bool) -> Outcome {
    let started = Instant::now();
    while !condition() {
        if started.elapsed() > LIMIT / 3 {
            return Err(what.into());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    Ok(())
}

async fn run(dir: &Path) -> Outcome<String> {
    let _ = fs::remove_dir_all(dir);
    let (ana, luis) = (agent(dir, "Ana", 46_201)?, agent(dir, "Luis", 46_202)?);
    until("no pudieron escuchar en la red", || ana.server.port().is_some() && luis.server.port().is_some()).await?;
    let (ana_id, luis_id) = (ana.shared.identity.device_id.clone(), luis.shared.identity.device_id.clone());

    luis.open_pairing();
    let outcome = ana.pairing.pair_with(address(&luis)?, Some(luis_id.clone())).await;
    if outcome != PairingOutcome::Paired {
        return Err(format!("no se conectaron: {outcome:?}").into());
    }
    until("solo uno guardó al otro", || luis.shared.trust.contains(&ana_id)).await?;
    introduce(&ana, &luis)?;
    introduce(&luis, &ana)?;

    let content = random_bytes::<4096>().repeat(SIZE / 4096);
    let photo = dir.join("foto.jpg");
    fs::write(&photo, &content)?;
    let lent = lent::lend(&lent::new_folder()?, "foto.jpg", File::open(&photo)?)?;
    let target = Target {
        addr: address(&luis)?,
        name: "Luis".into(),
        expected_id: Some(luis_id.clone()),
        pinned_key: Some(luis.shared.identity.public_key.clone()),
        code: None,
        from_cache: false,
    };
    let started = Instant::now();
    let sending = ana.begin_send(target, vec![lent], None);
    until("el envío no terminó", || sending.is_finished()).await?;
    let took = started.elapsed();
    if sending.state() != TransferState::Completed {
        return Err(format!("el envío no llegó: {:?} {:?}", sending.state(), sending.details().error).into());
    }
    if fs::read(dir.join("Luis/recibido/foto.jpg"))? != content {
        return Err("lo que llegó no es igual".into());
    }

    ana.send_chat(&luis_id, "hola");
    let heard = || luis.chats.messages(&ana_id).iter().any(|m| m.text.as_deref() == Some("hola"));
    until("el mensaje no llegó", heard).await?;
    ana.shutdown().await;
    luis.shutdown().await;
    let _ = fs::remove_dir_all(dir);
    let nets: Vec<_> = network::interfaces(false).into_iter().map(|n| format!("{} {}/{}", n.name, n.address, n.mask)).collect();
    Ok(format!("conexión, 3 MB en {} ms y un mensaje; red: {}", took.as_millis(), nets.join(", ")))
}
