//! El teléfono contra otro equipo, sin Android: lo que haría Java lo hace la prueba.

use std::fs::{self, File};
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use altoque::{Item, Java, News, Phone};
use altoque_core::discovery::{Hint, network};
use altoque_core::pairing::PairingOutcome;
use altoque_core::paths::AppPaths;
use altoque_core::transfer::{Target, TransferState, lent};
use altoque_core::{Agent, AgentOptions, Event};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tempfile::TempDir;

/// Lo que se le pidió a Android, en orden.
#[derive(Clone, Default)]
struct Asked(Arc<Mutex<Vec<(String, String)>>>);

impl Java for Asked {
    fn ask(&self, what: &str, with: &str) {
        self.0.lock().push((what.to_owned(), with.to_owned()));
    }
}

impl Asked {
    /// Lo último que se pidió de eso.
    fn last(&self, what: &str) -> Option<Value> {
        let asked = self.0.lock();
        let (_, with) = asked.iter().rev().find(|(w, _)| w == what)?;
        Some(serde_json::from_str(with).unwrap_or_else(|_| with.as_str().into()))
    }
    fn ever(&self, what: &str, part: &str) -> bool {
        self.0.lock().iter().any(|(w, with)| w == what && with.contains(part))
    }
    fn count(&self, what: &str) -> usize {
        self.0.lock().iter().filter(|(w, _)| w == what).count()
    }
}

static HOME: LazyLock<TempDir> = LazyLock::new(|| {
    network::stay_here();
    let home = tempfile::tempdir().unwrap();
    lent::start(home.path().join("outgoing"));
    home
});

/// Un equipo que muestra los códigos y espera a que alguien responda.
fn quiet(dir: &Path, name: &str, port: i32) -> Arc<Agent> {
    let options = AgentOptions {
        ipc: false,
        discovery_port: None,
        is_public_network: Some(Arc::new(|| false)),
        ..AgentOptions::new(AppPaths::create(dir.join("datos"), false).unwrap())
    };
    let agent = Agent::new(options).unwrap();
    agent.update_settings(|s| {
        s.alias = name.to_owned();
        s.tcp_port = port;
        s.receive_folder = dir.join("recibido");
    });
    agent
}

fn agent(dir: &Path, name: &str, port: i32) -> Arc<Agent> {
    let agent = quiet(dir, name, port);
    let mut events = agent.shared.bus.subscribe();
    tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            if let Event::Pairing(prompt) = event {
                prompt.confirm(true);
            }
        }
    });
    agent
}

fn address(of: &Agent) -> SocketAddrV4 {
    SocketAddrV4::new(Ipv4Addr::LOCALHOST, of.server.port().unwrap())
}

fn introduce(who: &Agent, other: &Agent) {
    let device_id = other.shared.identity.device_id.clone();
    let caps = vec!["chat".into()];
    let hint = Hint { device_id, addr: address(other), alias: None, os: None, avatar: None, busy: false, pairing: false, caps };
    who.shared.peers.on_hint(hint);
}

async fn until(what: &str, condition: impl Fn() -> bool) {
    let started = Instant::now();
    while !condition() {
        assert!(started.elapsed() < Duration::from_secs(20), "no se cumplió a tiempo: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

struct Scene {
    phone: Arc<Phone>,
    asked: Asked,
    pc: Arc<Agent>,
    /// Los identificadores del teléfono y de la PC.
    me: String,
    them: String,
    dir: TempDir,
}

impl Scene {
    /// Un teléfono y una PC ya conectados.
    async fn new(port: i32) -> Self {
        let home = &*HOME;
        let dir = tempfile::tempdir_in(home.path()).unwrap();
        let (asked, pc) = (Asked::default(), agent(&dir.path().join("pc"), "PC", port));
        pc.start();
        let mine = agent(&dir.path().join("movil"), "", port + 1);
        let phone = Phone::with(mine, "Teléfono de Ana", "es-PE".into(), dir.path().join("cache"), asked.clone()).unwrap();
        let mine = &phone.session.agent;
        until("escuchan", || pc.server.port().is_some() && mine.server.port().is_some()).await;
        let (me, them) = (mine.shared.identity.device_id.clone(), pc.shared.identity.device_id.clone());
        pc.open_pairing();
        assert_eq!(mine.pairing.pair_with(address(&pc), Some(them.clone())).await, PairingOutcome::Paired);
        until("se guardan los dos", || pc.shared.trust.contains(&me)).await;
        introduce(mine, &pc);
        introduce(&pc, mine);
        phone.tell(News::Page { there: true });
        phone.tell(News::Seen { open: true, focused: true });
        Self { phone, asked, pc, me, them, dir }
    }

    async fn ask(&self, name: &str, given: Value) -> Value {
        self.phone.invoke(name, given).await.unwrap_or_else(|error| panic!("{name}: {error:?}"))
    }

    async fn topic(&self, name: &str) -> Value {
        self.ask("read", json!({ "topics": [name] })).await[0][1].take()
    }

    /// Un archivo de otra app, ya abierto.
    fn item(&self, name: &str, content: &[u8]) -> Item {
        let mut theirs = tempfile::NamedTempFile::new_in(self.dir.path()).unwrap();
        theirs.write_all(content).unwrap();
        Item::new(name, File::open(theirs.keep().unwrap().1).unwrap())
    }

    fn at_pc(&self, name: &str) -> PathBuf {
        self.dir.path().join("pc/recibido").join(name)
    }

    fn pc_heard(&self, text: &str) -> bool {
        self.pc.chats.messages(&self.me).iter().any(|m| m.text.as_deref() == Some(text))
    }

    fn to_phone(&self) -> Target {
        let mine = &self.phone.session.agent;
        Target {
            addr: address(mine),
            name: "móvil".into(),
            expected_id: Some(self.me.clone()),
            pinned_key: Some(mine.shared.identity.public_key.clone()),
            code: None,
            from_cache: false,
        }
    }
}

/// Una foto de verdad: el ícono de la app.
const PHOTO: &[u8] = include_bytes!("../../altoque-app/icons/icon.png");

#[tokio::test(flavor = "multi_thread")]
async fn se_eligen_fotos_y_llegan_sin_copiarlas() {
    let on = Scene::new(23_100).await;
    assert_eq!(on.topic("me").await["name"], "Teléfono de Ana");

    let choosing = {
        let (phone, them) = (on.phone.clone(), on.them.clone());
        tokio::spawn(async move { phone.invoke("choose", json!({ "what": "photos", "to": [them] })).await.unwrap() })
    };
    until("se abre la galería", || on.asked.last("pick").is_some_and(|p| p["photos"] == true)).await;
    on.phone
        .tell(News::Picked { items: vec![on.item("gato.png", PHOTO), on.item("gato.png", b"no es una foto")], portrait: false });
    assert_eq!(choosing.await.unwrap(), true);
    until("llegan las dos", || on.at_pc("gato (1).png").exists()).await;
    until("se anota", || !on.phone.session.shown().is_empty()).await;
    let sent = on.phone.session.shown().pop().unwrap();
    until("termina", || sent.is_finished()).await;
    assert_eq!(sent.state(), TransferState::Completed);
    assert_eq!(fs::read(on.at_pc("gato.png")).unwrap(), PHOTO);

    // Se devuelve enseguida, y en la conversación queda la miniatura de la que era una foto.
    let paths = sent.details().sources;
    until("se devuelve lo prestado", || paths.iter().all(|p| lent::is_gone(p)) && !paths[1].exists()).await;
    assert!(paths[0].exists());
    let page = on.ask("messages", json!({ "peer": on.them, "before": null, "most": 10 })).await;
    let message = page["messages"][0].clone();
    let index = message["names"].as_array().unwrap().iter().position(|f| f["name"] == "gato.png").unwrap();
    assert_eq!((&message["names"][index]["seen"], &message["names"][index]["here"]), (&json!(true), &json!(false)));
    let path = format!("/photo/{}/{}/{index}", on.them, message["id"].as_str().unwrap());
    for query in ["?thumb", ""] {
        let picture = on.phone.page(&format!("{path}{query}"), None).await.unwrap();
        assert_eq!((picture.status().as_u16(), picture.headers()["content-type"].to_str().unwrap()), (200, "image/jpeg"));
    }
    // Ya no se puede volver a mandar: ni se ofrece ni sale vacía.
    assert_eq!(on.topic("recent").await[0]["canRetry"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn se_pone_una_foto_de_perfil() {
    let on = Scene::new(23_900).await;
    let choose = async |item: Item| {
        let (phone, before) = (on.phone.clone(), on.asked.count("pick"));
        let choosing = tokio::spawn(async move { phone.invoke("choose_portrait", json!({})).await });
        until("se abre la galería", || on.asked.count("pick") > before).await;
        assert_eq!(on.asked.last("pick").unwrap()["portrait"], true);
        on.phone.tell(News::Picked { items: vec![item], portrait: true });
        choosing.await.unwrap()
    };
    let problem = choose(on.item("yo.heic", b"no se sabe abrir")).await.unwrap_err();
    assert_eq!(serde_json::to_value(problem).unwrap()["code"], "image");
    let draft = choose(on.item("yo.png", PHOTO)).await.unwrap();
    // Se puede ver antes de decidir qué parte queda.
    let shown = on.phone.page(&format!("/portrait/{}", draft["hash"].as_str().unwrap()), None).await.unwrap();
    assert_eq!((shown.status().as_u16(), shown.headers()["content-type"].to_str().unwrap()), (200, "image/jpeg"));
    on.ask("set_portrait", json!({ "square": { "x": 0, "y": 0, "side": draft["width"] } })).await;
    let mine = on.topic("me").await["portrait"].as_str().unwrap().to_owned();
    until("la ve su compañero", || on.pc.shared.trust.find(&on.me).unwrap().portrait.as_ref() == Some(&mine)).await;

    on.ask("set_portrait", json!({ "square": null })).await;
    assert_eq!(on.topic("me").await["portrait"], Value::Null);
    // Android cerró la app mientras se elegía: una foto de perfil no queda esperando a quién mandársela.
    on.phone.tell(News::Picked { items: vec![on.item("yo.png", PHOTO)], portrait: true });
    assert_eq!(on.topic("pending").await, Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn lo_compartido_llega_a_quien_se_elija() {
    let on = Scene::new(23_200).await;

    // Para alguien desde el menú «Compartir». Cualquier app puede decir quién: queda elegida, pero no sale hasta confirmarlo.
    let (peer, text) = (Some(on.them.clone()), Some("Mira esto".to_owned()));
    on.phone.tell(News::Shared { items: vec![on.item("plano.pdf", b"plano")], text, peer: peer.clone() });
    let waiting = on.topic("pending").await;
    assert_eq!((waiting["to"].as_str(), waiting["names"][0].as_str()), (Some(on.them.as_str()), Some("plano.pdf")));
    on.phone.tell(News::Shared { items: vec![], text: Some("https://ejemplo.pe/a".into()), peer });
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert!(!on.at_pc("plano.pdf").exists() && !on.pc_heard("https://ejemplo.pe/a"));
    on.ask("send", json!({ "to": [on.them] })).await;
    until("llega el enlace como mensaje", || on.pc_heard("https://ejemplo.pe/a")).await;
    assert!(!on.pc_heard("Mira esto"));
    // Quien no es compañero no queda elegido.
    on.phone.tell(News::Shared { items: vec![], text: Some("hola".into()), peer: Some("a".repeat(26)) });
    assert_eq!(on.topic("pending").await["to"], Value::Null);

    // Sin persona, espera a que se elija.
    on.phone.tell(News::Shared { items: vec![], text: Some("https://ejemplo.pe/b".into()), peer: None });
    assert_eq!(on.topic("pending").await["text"], "https://ejemplo.pe/b");
    on.ask("send", json!({ "to": [on.them] })).await;
    until("llega el otro enlace", || on.pc_heard("https://ejemplo.pe/b")).await;
    assert_eq!(on.topic("pending").await, Value::Null);

    // Android cerró la app mientras se elegía: lo elegido no se pierde.
    on.phone.tell(News::Picked { items: vec![on.item("medidas.txt", b"120 x 80")], portrait: false });
    until("se mide", || on.phone.session.pending_view().is_some()).await;
    assert_eq!(on.topic("pending").await["names"][0], "medidas.txt");
    on.ask("send", json!({ "to": [on.them] })).await;
    until("llega", || on.at_pc("medidas.txt").exists()).await;

    // Quien se quita ya no sale en el menú «Compartir».
    assert_eq!(on.asked.last("people").unwrap()[0]["name"], "PC");
    on.ask("forget_contact", json!({ "peer": on.them, "block": false })).await;
    until("deja de ofrecerse", || on.asked.last("people") == Some(json!([]))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn los_avisos_salen_solo_cuando_no_se_mira() {
    let on = Scene::new(23_300).await;
    on.phone.tell(News::Seen { open: false, focused: false });

    // Un mensaje, y se responde desde el aviso.
    on.pc.send_chat(&on.me, "¿Estás?");
    let written = || on.asked.last("notice").filter(|n| n["channel"] == "mensajes");
    until("avisa del mensaje", || written().is_some()).await;
    let notice = written().unwrap();
    assert_eq!((notice["title"].as_str(), notice["text"].as_str()), (Some("PC"), Some("¿Estás?")));
    assert_eq!(notice["route"], format!("/chat/{}", on.them));
    let reply = &notice["actions"][0];
    assert_eq!((reply["name"].as_str(), reply["reply"].as_bool()), (Some("say"), Some(true)));
    let mut args = reply["args"].clone();
    args["text"] = "Sí, dime".into();
    on.ask("say", args).await;
    until("llega la respuesta", || on.pc_heard("Sí, dime")).await;

    // Un archivo que hay que aceptar.
    on.phone.session.agent.shared.trust.update(&on.them, |p| p.auto_accept = false).unwrap();
    let file = on.dir.path().join("factura.pdf");
    fs::write(&file, vec![7; 1536]).unwrap();
    let sending = on.pc.begin_send(on.to_phone(), vec![file], None);
    let offered = || on.asked.last("notice").filter(|n| n["key"].as_str().unwrap().starts_with("offer:"));
    until("avisa de la solicitud", || offered().is_some()).await;
    let offer = offered().unwrap();
    assert_eq!((offer["title"].as_str(), offer["text"].as_str()), (Some("PC te quiere enviar factura.pdf"), Some("1,5 KB")));
    let accept = offer["actions"].as_array().unwrap().iter().find(|a| a["label"] == "Recibir").unwrap().clone();
    on.ask(accept["name"].as_str().unwrap(), accept["args"].clone()).await;
    until("termina", || sending.is_finished()).await;
    assert_eq!(sending.state(), TransferState::Completed);
    until("se quita la solicitud", || on.asked.last("unnotice") == Some(offer["key"].clone())).await;
    let arrived = || on.asked.last("notice").filter(|n| n["channel"] == "recibidos");
    until("avisa de que llegó", || arrived().is_some()).await;
    assert_eq!(arrived().unwrap()["title"], "PC te envió factura.pdf");
    let published = || on.asked.last("received").and_then(|files| files.as_array().map(Vec::len));
    until("sale en la galería", || published() == Some(1)).await;

    // Al abrir la app se quitan, y lo que pase después se ve en la página.
    on.phone.tell(News::Seen { open: true, focused: true });
    let notices = on.asked.count("notice");
    on.pc.send_chat(&on.me, "Listo");
    let shown = || on.phone.session.agent.chats.messages(&on.them).iter().any(|m| m.text.as_deref() == Some("Listo"));
    until("llega el mensaje", shown).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(on.asked.count("notice"), notices);
}

/// Se pidió conectarse y se pasó a otra app: el número que hay que comparar sale como aviso, y se va cuando ya no hace falta.
#[tokio::test(flavor = "multi_thread")]
async fn el_numero_por_comparar_avisa_si_no_se_mira() {
    let on = Scene::new(23_500).await;
    let luis = quiet(&on.dir.path().join("luis"), "Luis", 23_510);
    luis.start();
    until("Luis escucha", || luis.server.port().is_some()).await;
    luis.open_pairing();
    let mut events = luis.shared.bus.subscribe();
    on.phone.tell(News::Seen { open: false, focused: false });

    let (mine, addr, id) = (on.phone.session.agent.clone(), address(&luis), luis.shared.identity.device_id.clone());
    let asking = tokio::spawn(async move { mine.pairing.pair_with(addr, Some(id)).await });
    let prompt = loop {
        if let Event::Pairing(prompt) = events.recv().await.unwrap() {
            break prompt;
        }
    };
    let told = || on.asked.last("notice").filter(|n| n["title"] == "Conectar con Luis");
    until("avisa del número", || told().is_some()).await;
    let notice = told().unwrap();
    assert!(notice["text"].as_str().unwrap().ends_with(&prompt.code), "{notice}");
    prompt.confirm(true);
    assert_eq!(asking.await.unwrap(), PairingOutcome::Paired);
    until("se quita", || on.asked.last("unnotice") == Some(notice["key"].clone())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn el_servicio_dice_que_pasa() {
    let on = Scene::new(23_400).await;
    let work = || on.asked.last("work").unwrap();
    assert_eq!((&work()["keep"], &work()["busy"]), (&json!(false), &json!(false)));
    on.ask("change_settings", json!({ "change": { "keepConnected": true } })).await;
    assert_eq!((&work()["keep"], work()["title"].as_str()), (&json!(true), Some("Al Toque está conectado")));

    let file = on.dir.path().join("video.mp4");
    fs::write(&file, vec![1; 8 << 20]).unwrap();
    let sending = on.pc.begin_send(on.to_phone(), vec![file], None);
    until("lo cuenta", || on.asked.ever("work", "Recibiendo de PC")).await;
    until("termina", || sending.is_finished()).await;
    until("vuelve a la calma", || work()["busy"] == false).await;
    assert_eq!(work()["title"], "Al Toque está conectado");
}

#[tokio::test(flavor = "multi_thread")]
async fn la_autoprueba_dice_que_todo_va_bien() {
    let said = altoque::check(&HOME.path().join("autoprueba")).await;
    assert!(said.starts_with("ALTOQUE_SELFTEST OK "), "{said}");
}
