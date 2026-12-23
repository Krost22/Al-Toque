//! La versión en Rust frente a la 0.2.2 en C# (`tests/legado`): en una red habrá equipos sin actualizar, y al actualizarse
//! cada uno sigue con la carpeta de datos que ya tenía.
//!
//! `ALTOQUE_LEGADO=<ruta de legado.exe> cargo test -- --ignored legado::`

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use altoque_core::chat::ChatKind;
use altoque_core::pairing::PairingOutcome;
use altoque_core::paths::AppPaths;
use altoque_core::storage::ReceiveMode;
use altoque_core::transfer::{Target, TransferState};
use altoque_core::{Agent, AgentOptions};
use rand::RngExt;
use serde_json::Value;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};

use crate::comun::*;

struct Legacy {
    _child: Child,
    stdin: ChildStdin,
    events: Arc<Mutex<Vec<Value>>>,
    id: String,
    port: u16,
}

impl Legacy {
    async fn start(home: &Path, alias: Option<&str>) -> Self {
        let exe = std::env::var("ALTOQUE_LEGADO").expect("ALTOQUE_LEGADO apunta al agente en C#");
        let port = rand::rng().random_range(46_000..60_000);
        let mut child = Command::new(exe)
            .arg(home)
            .arg(port.to_string())
            .args(alias)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let events: Arc<Mutex<Vec<Value>>> = Arc::default();
        let sink = events.clone();
        tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                sink.lock().unwrap().push(serde_json::from_str(&line).unwrap_or(Value::String(line)));
            }
        });
        let mut this = Self { stdin: child.stdin.take().unwrap(), _child: child, events, id: String::new(), port };
        let ready = this.wait("ready").await;
        this.id = ready["id"].as_str().unwrap().into();
        this.port = ready["port"].as_u64().unwrap() as u16;
        this
    }

    async fn order(&mut self, parts: &[&str]) {
        self.stdin.write_all(format!("{}\n", parts.join("\t")).as_bytes()).await.unwrap();
        self.stdin.flush().await.unwrap();
    }

    fn find(&self, event: &str, matches: impl Fn(&Value) -> bool) -> Option<Value> {
        self.events.lock().unwrap().iter().find(|e| e["ev"] == event && matches(&e["data"])).map(|e| e["data"].clone())
    }

    /// Espera un suceso y lo quita de la lista, para poder esperar el siguiente igual.
    async fn wait(&self, event: &str) -> Value {
        until(&format!("{event} de C#; hubo {:?}", self.events), || self.find(event, |_| true).is_some()).await;
        let mut events = self.events.lock().unwrap();
        let index = events.iter().position(|e| e["ev"] == event).unwrap();
        events.remove(index)["data"].take()
    }

    fn target(&self) -> Target {
        Target {
            addr: format!("127.0.0.1:{}", self.port).parse().unwrap(),
            name: "C#".into(),
            expected_id: Some(self.id.clone()),
            pinned_key: None,
            code: None,
            from_cache: false,
        }
    }

    async fn quit(mut self) {
        self.order(&["quit"]).await;
        self.wait("bye").await;
        let _ = self._child.wait().await;
    }
}

fn home() -> TempDir {
    tempfile::Builder::new().prefix("altoque-legado-").tempdir().unwrap()
}

async fn paired(rust: &TestAgent, legacy: &mut Legacy) {
    rust.seen().confirm = Some(true);
    legacy.order(&["window"]).await;
    legacy.wait("window").await;
    let target = legacy.target();
    assert_eq!(rust.agent.pairing.pair_with(target.addr, target.expected_id).await, PairingOutcome::Paired);
    let shown = legacy.wait("prompt").await;
    assert_eq!(shown["code"], rust.seen().prompts[0].code.as_str());
    assert_eq!(shown["peer"], "Rust");
}

async fn introduce_both(rust: &TestAgent, legacy: &mut Legacy) {
    rust.agent.shared.peers.on_hint(altoque_core::discovery::Hint {
        device_id: legacy.id.clone(),
        addr: legacy.target().addr,
        alias: None,
        os: None,
        avatar: None,
        busy: false,
        pairing: false,
        caps: vec!["chat".into()],
    });
    let port = rust.addr().port().to_string();
    legacy.order(&["hint", &port, rust.id()]).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita el agente en C#"]
async fn legado_se_empareja_en_los_dos_sentidos() {
    let (rust, dir) = (TestAgent::new("Rust"), home());
    let mut legacy = Legacy::start(dir.path(), Some("Laura (C#)")).await;
    paired(&rust, &mut legacy).await;
    let friend = rust.agent.shared.trust.find(&legacy.id).unwrap();
    assert_eq!((friend.alias.as_str(), friend.avatar.as_deref()), ("Laura (C#)", Some("rana")));

    // Ahora empieza C#.
    let other = TestAgent::new("Otro");
    other.seen().confirm = Some(true);
    other.agent.open_pairing();
    legacy.order(&["pair", &other.addr().port().to_string(), other.id()]).await;
    assert_eq!(legacy.wait("paired").await, "Paired");
    let shown = legacy.wait("prompt").await;
    assert_eq!(shown["code"], other.seen().prompts[0].code.as_str());
    until("Rust guarda la confianza", || other.agent.shared.trust.contains(&legacy.id)).await;
}

/// Las dos personas pulsan «Conectar», y se cruzan dos códigos. La 0.2.2 no sabe dejar el suyo: cede quien está al día, y las dos
/// acaban mirando el mismo.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita el agente en C#"]
async fn legado_si_las_dos_lo_piden_a_la_vez_quedan_conectadas() {
    for lead in [0, 0, 5, 20, 300] {
        let (rust, dir) = (TestAgent::with("Rust", false, true), home());
        let mut legacy = Legacy::start(dir.path(), Some("Laura (C#)")).await;
        legacy.order(&["hold"]).await;
        let (agent, target) = (rust.agent.clone(), legacy.target());
        let asking = tokio::spawn(async move { agent.pairing.pair_with(target.addr, target.expected_id).await });
        tokio::time::sleep(Duration::from_millis(lead)).await;
        legacy.order(&["pair", &rust.addr().port().to_string(), rust.id()]).await;
        let same = || {
            let here = rust.seen().prompts.last().map(|p| p.code.clone());
            let there = legacy.events.lock().unwrap().iter().rfind(|e| e["ev"] == "prompt").map(|e| e["data"]["code"].clone());
            here.zip(there).is_some_and(|(here, there)| there == here.as_str())
        };
        // Que sea el que queda, no uno que coincide de paso.
        let mut steady = 0;
        while steady < 10 {
            until("las dos ven el mismo código", same).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            steady = if same() { steady + 1 } else { 0 };
        }
        let prompt = rust.seen().prompts.last().cloned().unwrap();
        prompt.confirm(true);
        legacy.order(&["confirm"]).await;
        assert_eq!(asking.await.unwrap(), PairingOutcome::Paired, "con {lead} ms de ventaja");
        assert_eq!(legacy.wait("paired").await, "Paired");
        assert!(rust.agent.shared.trust.contains(&legacy.id));
        legacy.quit().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita el agente en C#"]
async fn legado_envia_y_recibe_entero() {
    let (rust, dir) = (TestAgent::new("Rust"), home());
    let mut legacy = Legacy::start(dir.path(), Some("Laura (C#)")).await;
    paired(&rust, &mut legacy).await;
    for i in 0..300 {
        rust.write(&format!("Proyecto/sub/f{i:03}.dat"), 100 + i * 7);
    }
    rust.write("Proyecto/grande.bin", 9_000_000);
    let empty = rust.write("vacío.txt", 0);
    std::fs::create_dir(rust.source().join("Proyecto/vacía")).unwrap();
    let project = rust.source().join("Proyecto");
    let compare = |from: &Path, to: &Path| {
        for file in ["Proyecto/grande.bin", "Proyecto/sub/f000.dat", "Proyecto/sub/f299.dat", "vacío.txt"] {
            assert_same(&from.join(file), &to.join(file));
        }
        assert_eq!(names_in(&to.join("Proyecto/sub")).len(), 300);
        assert!(to.join("Proyecto/vacía").is_dir());
        assert_eq!(names_in(to), ["Proyecto", "vacío.txt"]);
    };

    // Rust → C#.
    let info = rust.agent.begin_send(legacy.target(), vec![project.clone(), empty.clone()], Some("hola desde Rust".into()));
    finished(&info).await;
    assert_eq!((info.state(), info.files_done()), (TransferState::Completed, 302), "{:?}", info.details());
    assert_eq!(legacy.wait("finished").await["state"], "Completed");
    compare(&rust.source(), &dir.path().join("inbox"));

    // C# → Rust.
    let paths = [project, empty].map(|p| p.to_string_lossy().into_owned()).join("|");
    legacy.order(&["send", &rust.addr().port().to_string(), rust.id(), &paths]).await;
    assert_eq!(legacy.wait("finished").await["state"], "Completed");
    until("Rust termina", || rust.seen().finished.len() == 2).await;
    let received = rust.seen().finished[1].details();
    assert_eq!((received.state, received.message.as_deref()), (TransferState::Completed, Some("hola desde C#")));
    compare(&rust.source(), &rust.inbox());

    // Sin confianza, el rechazo se entiende igual en los dos lados.
    let stranger = TestAgent::new("Desconocido");
    legacy.order(&["send", &stranger.addr().port().to_string(), stranger.id(), &paths]).await;
    assert_eq!(legacy.wait("finished").await["error"], "E_POLICY");
    let info = stranger.agent.begin_send(legacy.target(), vec![rust.source().join("vacío.txt")], None);
    finished(&info).await;
    assert_eq!(info.details().error.as_deref(), Some("E_POLICY"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita el agente en C#"]
async fn legado_retoma_tras_un_corte() {
    let (rust, dir) = (TestAgent::new("Rust"), home());
    let mut legacy = Legacy::start(dir.path(), Some("Laura (C#)")).await;
    paired(&rust, &mut legacy).await;
    let big = rust.write("video.mp4", 40 << 20);

    // Rust envía y C# corta la red a mitad.
    *rust.agent.client.chunk_delay.lock() = Duration::from_millis(15);
    *rust.agent.client.reconnect_delays.lock() = vec![Duration::from_millis(150); 12];
    let info = rust.agent.begin_send(legacy.target(), vec![big.clone()], None);
    until("va por la mitad", || info.transferred() > 12 << 20).await;
    legacy.order(&["drop"]).await;
    finished(&info).await;
    assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details());
    assert!(rust.seen().states.contains(&TransferState::Reconnecting));
    assert_same(&big, &dir.path().join("inbox/video.mp4"));
    legacy.wait("finished").await;

    // C# envía y Rust corta.
    legacy.order(&["slow", "15"]).await;
    let count = rust.seen().started.len();
    legacy.order(&["send", &rust.addr().port().to_string(), rust.id(), &big.to_string_lossy()]).await;
    until("va por la mitad", || rust.seen().started.get(count).is_some_and(|t| t.transferred() > 12 << 20)).await;
    rust.agent.server.drop_connections();
    let sent = legacy.wait("finished").await;
    assert_eq!(sent["state"], "Completed", "{sent}");
    assert_same(&big, &rust.inbox().join("video.mp4"));
    assert_eq!(rust.inbox_names(), ["video.mp4"]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita el agente en C#"]
async fn legado_conversa() {
    let (rust, dir) = (TestAgent::new("Rust"), home());
    let mut legacy = Legacy::start(dir.path(), Some("Laura (C#)")).await;
    paired(&rust, &mut legacy).await;
    introduce_both(&rust, &mut legacy).await;
    until("quedan enlazados", || rust.agent.links.is_linked(&legacy.id)).await;
    let sent = rust.agent.send_chat(&legacy.id, "¿Llegó? 👋").unwrap();
    until("se confirma", || rust.agent.chats.messages(&legacy.id).iter().any(|m| m.id == sent.id && m.delivered)).await;
    legacy.order(&["chat", rust.id(), "¡Sí!"]).await;
    until("vuelve la respuesta", || rust.agent.chats.messages(&legacy.id).len() == 2).await;
    legacy.order(&["chats", rust.id()]).await;
    let chats = legacy.wait("chats").await;
    assert_eq!((&chats[0]["Text"], &chats[1]["Text"]), (&"¿Llegó? 👋".into(), &"¡Sí!".into()), "{chats}");

    // Lo escrito con C# apagado llega cuando vuelve, y al revés.
    legacy.quit().await;
    until("se nota el corte", || !rust.agent.links.is_linked(&rust.agent.shared.trust.all()[0].device_id)).await;
    let id = rust.agent.shared.trust.all()[0].device_id.clone();
    rust.agent.send_chat(&id, "para luego").unwrap();
    let mut legacy = Legacy::start(dir.path(), None).await;
    assert_eq!(legacy.id, id);
    introduce_both(&rust, &mut legacy).await;
    until("llega lo pendiente", || {
        rust.agent.chats.messages(&id).iter().any(|m| m.text.as_deref() == Some("para luego") && m.delivered)
    })
    .await;
    legacy.order(&["chat", rust.id(), "recibido"]).await;
    until("responde", || rust.agent.chats.messages(&id).len() == 4).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita el agente en C#"]
async fn legado_actualizado_conserva_todo() {
    let (friend, dir) = (TestAgent::new("Rust"), home());
    let mut legacy = Legacy::start(dir.path(), Some("Laura")).await;
    paired(&friend, &mut legacy).await;
    introduce_both(&friend, &mut legacy).await;
    until("quedan enlazados", || friend.agent.links.is_linked(&legacy.id)).await;
    legacy.order(&["group", "Oficina", friend.id()]).await;
    legacy.order(&["chat", friend.id(), "antes de actualizar"]).await;
    until("llega", || friend.agent.chats.messages(&legacy.id).len() == 1).await;
    let info = friend.agent.begin_send(legacy.target(), vec![friend.write("plano.pdf", 4000)], None);
    finished(&info).await;
    legacy.wait("finished").await;
    let id = legacy.id.clone();
    legacy.quit().await;

    // Misma carpeta, ahora con la versión en Rust.
    let open = || {
        let options = AgentOptions {
            ipc: false,
            discovery_port: None,
            ..AgentOptions::new(AppPaths::create(dir.path().join("config"), false).unwrap())
        };
        Agent::new(options).unwrap()
    };
    let updated = open();
    let settings = updated.shared.settings.current();
    assert_eq!(updated.shared.identity.device_id, id);
    assert_eq!((settings.alias.as_str(), settings.avatar.as_deref(), settings.welcome_done), ("Laura", Some("rana"), true));
    assert_eq!(settings.receive_mode, ReceiveMode::TrustedOnly);
    assert_eq!(PathBuf::from(&settings.receive_folder), dir.path().join("inbox"));
    assert_eq!(
        (settings.groups()[0].name.as_str(), &settings.groups()[0].members[..]),
        ("Oficina", &[friend.id().to_owned()][..])
    );
    assert!(!updated.shared.settings.was_tampered && !updated.shared.trust.was_tampered);
    assert_eq!(updated.shared.trust.find(friend.id()).unwrap().alias, "Rust");
    let messages = updated.chats.messages(friend.id());
    assert_eq!(messages[0].text.as_deref(), Some("antes de actualizar"));
    assert_eq!((messages[1].kind, messages[1].result.as_deref()), (ChatKind::Files, Some("ok")));
    assert_eq!(updated.shared.history.recent(10).len(), 1);

    // Y sigue conectado sin volver a emparejar: escribe, envía y recibe.
    updated.start();
    until("escucha", || updated.server.port().is_some()).await;
    let addr = format!("127.0.0.1:{}", updated.server.port().unwrap());
    let info = friend.agent.begin_send(
        Target { addr: addr.parse().unwrap(), ..trusted_id(&id) },
        vec![friend.write("nuevo.pdf", 5000)],
        None,
    );
    finished(&info).await;
    assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details());
    updated.send_chat(friend.id(), "ya con la nueva").unwrap();
    updated.shared.trust.update(friend.id(), |t| t.local_name = Some("Mi amigo".into())).unwrap();
    updated.shared.settings.update(|s| s.alias = "Laura nueva".into()).unwrap();
    updated.shutdown().await;

    // Si alguien vuelve a la versión anterior, tampoco pierde nada.
    let mut legacy = Legacy::start(dir.path(), None).await;
    assert_eq!(legacy.id, id);
    legacy.order(&["chats", friend.id()]).await;
    let chats = legacy.wait("chats").await;
    let texts: Vec<_> = chats.as_array().unwrap().iter().filter_map(|m| m["Text"].as_str()).collect();
    assert_eq!(texts, ["antes de actualizar", "ya con la nueva"], "{chats}");
    assert_eq!(chats.as_array().unwrap().len(), 4, "{chats}");
    legacy.quit().await;
    let again = Legacy::start_raw(dir.path()).await;
    assert_eq!(again["alias"], "Laura nueva");
    assert_eq!(
        (&again["created"], &again["trusted"][0]["DeviceId"], &again["groups"][0]["Name"]),
        (&false.into(), &friend.id().into(), &"Oficina".into())
    );
    assert_eq!(again["history"], 2);
}

fn trusted_id(id: &str) -> Target {
    Target {
        addr: "127.0.0.1:1".parse().unwrap(),
        name: "actualizado".into(),
        expected_id: Some(id.into()),
        pinned_key: None,
        code: None,
        from_cache: false,
    }
}

impl Legacy {
    /// Lo que dice al arrancar.
    async fn start_raw(home: &Path) -> Value {
        let exe = std::env::var("ALTOQUE_LEGADO").unwrap();
        let mut child =
            Command::new(exe).arg(home).arg("0").stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn().unwrap();
        let line = BufReader::new(child.stdout.take().unwrap()).lines().next_line().await.unwrap().unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["data"].take()
    }
}
