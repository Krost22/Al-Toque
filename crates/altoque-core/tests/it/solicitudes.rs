//! Conectar en pocos clics: pedir conexión a un equipo cercano sin que abra «Conectar».

use std::net::{Ipv4Addr, SocketAddrV4, TcpListener};
use std::sync::Arc;
use std::time::Duration;

use altoque_core::discovery::Hint;
use altoque_core::pairing::{PairingOutcome, PairingPrompt};
use altoque_core::protocol::messages::{PairCommit, purposes};
use altoque_core::protocol::{FrameType, Listener, ListenerConfig, PeerConnection, tls};
use altoque_core::storage::ReceiveMode;
use chrono::Utc;
use tokio::task::JoinHandle;

use crate::comun::*;

/// Como la app de escritorio: muestra las solicitudes, y responde la persona, no la prueba.
fn person(alias: &str) -> TestAgent {
    TestAgent::with(alias, false, true)
}

fn ask(from: &TestAgent, to: &TestAgent) -> JoinHandle<PairingOutcome> {
    let (agent, addr, id) = (from.agent.clone(), to.addr(), to.id().to_owned());
    tokio::spawn(async move { agent.pairing.pair_with(addr, Some(id)).await })
}

/// Lo que cada una tiene delante, cuando las dos ven el mismo código.
async fn same_code(a: &TestAgent, b: &TestAgent) -> [Arc<PairingPrompt>; 2] {
    let last = || [a, b].map(|t| t.seen().prompts.last().cloned());
    let both = || if let [Some(a), Some(b)] = last() { Some([a, b]) } else { None };
    until("las dos ven el mismo código", || both().is_some_and(|[a, b]| a.code == b.code)).await;
    both().unwrap()
}

fn trust_each_other(a: &TestAgent, b: &TestAgent) -> bool {
    a.agent.shared.trust.contains(b.id()) && b.agent.shared.trust.contains(a.id())
}

/// Lo normal cuando dos personas quedan en conectarse: cada una pulsa «Conectar» junto al nombre de la otra.
#[tokio::test(flavor = "multi_thread")]
async fn si_las_dos_lo_piden_a_la_vez_quedan_conectadas() {
    // Según a quién le toque el identificador menor, y con cuánta ventaja, se cruzan de un modo o de otro.
    for (i, lead) in [0, 0, 0, 1, 2, 5, 10, 20, 50, 200].into_iter().enumerate() {
        let (a, b) = (person("Laura"), person("Andrés"));
        let first = ask(&a, &b);
        tokio::time::sleep(Duration::from_millis(lead)).await;
        let second = ask(&b, &a);
        until("lo piden las dos", || a.agent.pairing.expects(b.id()) && b.agent.pairing.expects(a.id())).await;
        let [on_a, on_b] = same_code(&a, &b).await;
        // Miran el código un momento antes de responder: tiene que seguir siendo ese.
        tokio::time::sleep(Duration::from_millis(100)).await;
        on_a.confirm(true);
        on_b.confirm(true);
        assert_eq!((first.await.unwrap(), second.await.unwrap()), (PairingOutcome::Paired, PairingOutcome::Paired), "vuelta {i}");
        assert!(trust_each_other(&a, &b));
        assert!(!a.agent.pairing.expects_someone() && !b.agent.pairing.expects_someone());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pedirlo_a_quien_ya_lo_pidio_es_lo_mismo() {
    let (a, b) = (person("Laura"), person("Andrés"));
    let first = ask(&a, &b);
    let [on_a, on_b] = same_code(&a, &b).await;
    let second = ask(&b, &a);
    tokio::time::sleep(Duration::from_millis(200)).await;
    on_b.confirm(true);
    on_a.confirm(true);
    assert_eq!((first.await.unwrap(), second.await.unwrap()), (PairingOutcome::Paired, PairingOutcome::Paired));
    assert_eq!((a.seen().prompts.len(), b.seen().prompts.len()), (1, 1));
}

/// Un firewall calla la llamada en un sentido. Mientras se espera, la otra persona lo pide y lo confirman: no es que haya fallado.
#[tokio::test(flavor = "multi_thread")]
async fn si_se_conectan_mientras_se_marca_ya_estan_conectadas() {
    let (a, b) = (person("Laura"), person("Andrés"));
    let silent = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let (agent, id) = (a.agent.clone(), b.id().to_owned());
    let nobody = SocketAddrV4::new(Ipv4Addr::LOCALHOST, silent.local_addr().unwrap().port());
    let calling = tokio::spawn(async move { agent.pairing.pair_with(nobody, Some(id)).await });
    until("la espera", || a.agent.pairing.expects(b.id())).await;
    let asked = ask(&b, &a);
    let [on_a, on_b] = same_code(&a, &b).await;
    on_a.confirm(true);
    on_b.confirm(true);
    assert_eq!((calling.await.unwrap(), asked.await.unwrap()), (PairingOutcome::Paired, PairingOutcome::Paired));
    assert_eq!((a.seen().prompts.len(), b.seen().prompts.len()), (1, 1));
}

/// Lo pide y, mientras la app busca su equipo, la otra persona también lo pidió y ya está: no se les pregunta otra vez.
#[tokio::test(flavor = "multi_thread")]
async fn si_ya_se_conectaron_no_se_vuelve_a_preguntar() {
    let (a, b) = (person("Laura"), person("Andrés"));
    let since = Utc::now();
    assert_eq!(a.agent.pairing.follow(b.id()).await, None);
    let asked = ask(&b, &a);
    let [on_a, on_b] = same_code(&a, &b).await;
    on_a.confirm(true);
    on_b.confirm(true);
    assert_eq!(asked.await.unwrap(), PairingOutcome::Paired);
    assert_eq!(a.agent.pairing.dial(b.addr(), Some(b.id().into()), since).await, PairingOutcome::Paired);
    assert_eq!((a.seen().prompts.len(), b.seen().prompts.len()), (1, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn si_nadie_responde_se_puede_volver_a_pedir() {
    let (a, b) = (person("Laura"), person("Andrés"));
    b.agent.pairing.set_answer_time(Duration::from_millis(100));
    assert_eq!(ask(&a, &b).await.unwrap(), PairingOutcome::RemoteRejected);
    b.agent.pairing.set_answer_time(LIMIT);
    a.seen().confirm = Some(true);
    b.seen().confirm = Some(true);
    assert_eq!(ask(&a, &b).await.unwrap(), PairingOutcome::Paired);
    assert_eq!(b.seen().prompts.len(), 2);
}

/// Aunque se insista varias veces con quien no está delante: que no responda no es un «No», y su equipo sigue atendiendo.
#[tokio::test(flavor = "multi_thread")]
async fn insistir_con_quien_no_esta_no_lo_deja_sin_atender() {
    let (a, b) = (person("Laura"), person("Andrés"));
    // El tiempo se le acaba antes a quien pide, que avisa como si fuera un «No».
    a.agent.pairing.set_answer_time(Duration::from_millis(100));
    b.agent.pairing.set_answer_time(Duration::from_secs(1));
    for times in 1..=4 {
        assert_eq!(ask(&a, &b).await.unwrap(), PairingOutcome::Timeout);
        until("en el de Andrés también se acaba", || b.seen().paired.len() == times).await;
    }
    assert!(b.seen().paired.iter().all(|o| *o == PairingOutcome::Timeout) && !b.agent.pairing.is_locked());
}

/// Quien bloqueó a alguien y después se conecta con esa persona ya no la tiene bloqueada.
#[tokio::test(flavor = "multi_thread")]
async fn conectarse_quita_el_bloqueo() {
    let (a, b) = (person("Laura"), person("Andrés"));
    b.agent.shared.block(a.id());
    assert_eq!(ask(&a, &b).await.unwrap(), PairingOutcome::NotPairing);
    a.seen().confirm = Some(true);
    b.seen().confirm = Some(true);
    assert_eq!(ask(&b, &a).await.unwrap(), PairingOutcome::Paired);
    assert!(!b.agent.shared.is_blocked(a.id()));
}

/// Se cierra la hoja, o se corta la red, y se vuelve a pedir antes de que el otro lado se entere.
#[tokio::test(flavor = "multi_thread")]
async fn al_volver_a_pedirlo_vale_lo_ultimo() {
    let (a, b) = (person("Laura"), person("Andrés"));
    let lost = PeerConnection::connect(b.addr().into(), &a.agent.shared.identity, Arc::new(|_| true)).await.unwrap();
    lost.send(FrameType::Hello, &a.agent.shared.hello(purposes::PAIR)).await.unwrap();
    lost.expect(LIMIT, &[FrameType::Hello]).await.unwrap();
    let again = ask(&a, &b);
    let [on_a, on_b] = same_code(&a, &b).await;
    on_a.confirm(true);
    on_b.confirm(true);
    assert_eq!(again.await.unwrap(), PairingOutcome::Paired);
    assert_eq!(b.seen().prompts.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn se_atiende_a_varias_personas_a_la_vez() {
    let b = person("Andrés");
    let team = ["Laura", "Marta", "Luis"].map(person);
    let asked = team.each_ref().map(|t| ask(t, &b));
    until("a Andrés le salen las tres", || b.seen().prompts.len() == 3).await;
    until("todas ven su código", || team.iter().all(|t| !t.seen().prompts.is_empty())).await;
    let shown = b.seen().prompts.clone();
    shown.iter().for_each(|p| p.confirm(true));
    team.iter().for_each(|t| t.seen().prompts[0].confirm(true));
    for outcome in asked {
        assert_eq!(outcome.await.unwrap(), PairingOutcome::Paired);
    }
    until("todas confían", || team.iter().all(|t| trust_each_other(t, &b))).await;
}

/// Un compañero que perdió su lista (reinstaló, o borró a esta persona) puede volver aunque aquí no se vea a nadie nuevo.
#[tokio::test(flavor = "multi_thread")]
async fn quien_perdio_su_lista_puede_volver() {
    let (a, b) = (person("Laura"), person("Andrés"));
    pair(&a, &b).await;
    b.agent.update_settings(|s| s.visible_nearby = false);
    a.agent.forget_peer(b.id()).unwrap();
    assert!(!trust_each_other(&a, &b));
    assert_eq!(ask(&a, &b).await.unwrap(), PairingOutcome::Paired);
    until("vuelven a confiar", || trust_each_other(&a, &b)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn si_se_arrepiente_no_sigue() {
    let (a, b) = (person("Laura"), person("Andrés"));
    // Un equipo que contesta la llamada y se queda callado.
    let silent = {
        let config = ListenerConfig {
            identity: b.agent.shared.identity.clone(),
            alpn: vec![tls::PEER_ALPN],
            allow_key: Arc::new(|_| true),
            allow_local: Arc::new(|_| true),
            handler: Arc::new(|secured| {
                Box::pin(async move {
                    tokio::time::sleep(LIMIT).await;
                    drop(secured);
                })
            }),
        };
        Listener::start(own_port(), config).unwrap()
    };
    let agent = a.agent.clone();
    let (addr, id) = (SocketAddrV4::new(Ipv4Addr::LOCALHOST, silent.port), b.id().to_owned());
    let asking = tokio::spawn(async move { agent.pairing.pair_with(addr, Some(id)).await });
    until("lo espera", || a.agent.pairing.expects(b.id())).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    a.agent.pairing.give_up(b.id());
    assert_eq!(tokio::time::timeout(Duration::from_secs(5), asking).await.unwrap().unwrap(), PairingOutcome::Failed);
    assert!(!a.agent.pairing.expects(b.id()));
}

#[tokio::test(flavor = "multi_thread")]
async fn un_equipo_cercano_puede_pedir_conectarse() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::with("Andrés", false, true));
    a.seen().confirm = Some(true);
    b.seen().confirm = Some(true);
    assert!(!b.agent.pairing.is_window_open());
    assert_eq!(a.agent.pairing.pair_with(b.addr(), Some(b.id().into())).await, PairingOutcome::Paired);
    let shown = b.seen().prompts[0].clone();
    assert!(shown.is_request && !shown.is_initiator);
    assert_eq!(shown.peer_name, "Laura");
    until("los dos confían", || b.agent.shared.trust.contains(a.id()) && a.agent.shared.trust.contains(b.id())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn quien_no_acepta_solicitudes_no_las_ve() {
    let a = TestAgent::new("Laura");
    // Sin interfaz para solicitudes, en «Nadie» u oculto: hay que abrir «Conectar».
    let plain = TestAgent::new("Teléfono");
    assert_eq!(a.agent.pairing.pair_with(plain.addr(), None).await, PairingOutcome::NotPairing);
    let hidden = TestAgent::with("Oculto", false, true);
    let addr = hidden.addr();
    hidden.agent.set_receive_mode(ReceiveMode::Nobody);
    assert_ne!(a.agent.pairing.pair_with(addr, None).await, PairingOutcome::Paired);
    let discreet = TestAgent::with("Discreto", false, true);
    discreet.agent.update_settings(|s| s.visible_nearby = false);
    assert_eq!(a.agent.pairing.pair_with(discreet.addr(), None).await, PairingOutcome::NotPairing);
    assert!([&plain, &hidden, &discreet].iter().all(|t| t.seen().prompts.is_empty()));
}

#[tokio::test(flavor = "multi_thread")]
async fn tras_un_no_hay_que_esperar() {
    let (a, b) = (person("Laura"), person("Andrés"));
    a.seen().confirm = Some(true);
    b.seen().confirm = Some(false);
    assert_eq!(ask(&a, &b).await.unwrap(), PairingOutcome::RemoteRejected);
    // Insistir enseguida no vuelve a molestar a Andrés.
    assert_eq!(ask(&a, &b).await.unwrap(), PairingOutcome::Declined);
    assert_eq!(b.seen().prompts.len(), 1);
    // Con «Conectar» abierto a propósito, sí puede.
    b.agent.open_pairing();
    assert_eq!(ask(&a, &b).await.unwrap(), PairingOutcome::RemoteRejected);
    assert_eq!(b.seen().prompts.len(), 2);
    b.agent.close_pairing();
    // Laura se entera un instante antes de que él termine con eso.
    until("Andrés terminó", || b.seen().paired == [PairingOutcome::Rejected; 2]).await;
    // Y si Andrés cambia de idea, lo pide él.
    b.seen().confirm = Some(true);
    assert_eq!(ask(&b, &a).await.unwrap(), PairingOutcome::Paired);
}

#[tokio::test(flavor = "multi_thread")]
async fn hay_un_tope_de_solicitudes_por_minuto() {
    let (a, b) = (person("Laura"), person("Andrés"));
    b.agent.pairing.set_answer_time(Duration::ZERO);
    let mut outcomes = vec![];
    for _ in 0..21 {
        outcomes.push(ask(&a, &b).await.unwrap());
    }
    assert_eq!(outcomes.pop(), Some(PairingOutcome::Busy));
    assert!(outcomes.iter().all(|o| *o == PairingOutcome::RemoteRejected), "{outcomes:?}");
    // A quien Andrés busca no se le hace esperar.
    b.agent.pairing.set_answer_time(LIMIT);
    [&a, &b].iter().for_each(|t| t.seen().prompts.clear());
    let asked = ask(&b, &a);
    let [on_a, on_b] = same_code(&a, &b).await;
    on_a.confirm(true);
    on_b.confirm(true);
    assert_eq!(asked.await.unwrap(), PairingOutcome::Paired);
}

/// Quien se pone en medio puede calcular el código en cuanto ve el número del otro. Si pudiera irse sin mostrar el suyo cuantas
/// veces quisiera, acabaría dando con el que está viendo la persona a la que suplanta.
#[tokio::test(flavor = "multi_thread")]
async fn no_se_pueden_probar_codigos_hasta_dar_con_uno() {
    let (a, b) = (TestAgent::new("En medio"), TestAgent::new("Andrés"));
    b.agent.open_pairing();
    for _ in 0..3 {
        let conn = PeerConnection::connect(b.addr().into(), &a.agent.shared.identity, Arc::new(|_| true)).await.unwrap();
        conn.send(FrameType::Hello, &a.agent.shared.hello(purposes::PAIR)).await.unwrap();
        conn.expect(LIMIT, &[FrameType::Hello]).await.unwrap();
        conn.send(FrameType::PairCommit, &PairCommit { commit: "00".repeat(32) }).await.unwrap();
        conn.expect(LIMIT, &[FrameType::PairNonce]).await.unwrap();
        conn.abort();
        // De a uno: el siguiente encontraría ocupado al otro.
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    until("deja de emparejar", || b.agent.pairing.is_locked()).await;
    assert!(!b.agent.pairing.is_window_open() && b.seen().prompts.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn por_su_nombre_solo_se_encuentra_a_un_companero() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    let (id, addr) = (b.id().to_owned(), b.addr());
    let alias = Some("Andrés".to_owned());
    a.agent.shared.peers.on_hint(Hint {
        device_id: id.clone(),
        addr,
        alias,
        os: None,
        avatar: None,
        busy: false,
        pairing: false,
        caps: vec![],
    });
    assert!(a.agent.shared.peers.find(&id).is_some_and(|p| p.name == "Andrés"));
    assert_eq!(a.agent.resolve_id("andrés"), None);
    pair(&a, &b).await;
    assert_eq!(a.agent.resolve_id("andrés"), Some(id));
}

#[tokio::test(flavor = "multi_thread")]
async fn la_visibilidad_sigue_al_modo_la_red_y_el_ajuste() {
    let a = TestAgent::with("Laura", false, true);
    let shared = &a.agent.shared;
    let state = || (shared.is_visible_nearby(), shared.accepts_requests());
    assert_eq!(state(), (true, true));
    a.agent.update_settings(|s| s.visible_nearby = false);
    assert_eq!(state(), (false, false));
    a.agent.update_settings(|s| {
        s.visible_nearby = true;
        s.receive_mode = ReceiveMode::Nobody;
    });
    assert_eq!(state(), (false, false));
    // Antes de elegir el nombre en la bienvenida no se anuncia: sería el nombre de la máquina.
    a.agent.update_settings(|s| {
        s.receive_mode = ReceiveMode::TrustedOnly;
        s.welcome_done = false;
    });
    assert_eq!(state(), (false, false));

    // En una red pública, solo si se confía en ella.
    let cafe = TestAgent::with("En el café", true, true);
    until("nota la red pública", || cafe.agent.shared.is_public_network()).await;
    assert!(!cafe.agent.shared.is_visible_nearby());
    cafe.agent.allow_public_network();
    assert!(cafe.agent.shared.accepts_requests());
    // Sin interfaz para avisos, se ve pero no acepta solicitudes.
    let phone = TestAgent::new("Teléfono");
    assert_eq!((phone.agent.shared.is_visible_nearby(), phone.agent.shared.accepts_requests()), (true, false));
}
