//! Equipos a los que no se puede llamar: su firewall deja salir, pero no entrar.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use altoque_core::codes;
use altoque_core::discovery::network;
use altoque_core::pairing::PairingOutcome;
use altoque_core::protocol::messages::{Hello, purposes};
use altoque_core::protocol::{FrameType, Listener, ListenerConfig, PeerConnection, tls};
use altoque_core::security::{DeviceIdentity, random_bytes};
use altoque_core::storage::ReceiveMode;
use altoque_core::transfer::TransferState;

use super::comun::*;

/// A Laura no se le puede llamar. Llamó ella a Andrés, y quedaron conectados.
async fn beside_a_wall() -> (TestAgent, TestAgent) {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    let closed = laura.wall_off();
    pair_unannounced(&laura, &andres).await;
    linked(&laura, &andres).await;
    assert_eq!(andres.agent.shared.peers.resolve(laura.id()), Some((closed, true)));
    (laura, andres)
}

/// Quien contesta en una dirección, y con qué lo saludan.
struct Door {
    identity: DeviceIdentity,
    addr: SocketAddrV4,
    greeted: Arc<Mutex<Vec<String>>>,
    _listener: Listener,
}

impl Door {
    fn open() -> Self {
        network::stay_here();
        let (identity, greeted) = (DeviceIdentity::generate(), Arc::<Mutex<Vec<String>>>::default());
        let heard = greeted.clone();
        let config = ListenerConfig {
            identity: identity.clone(),
            alpn: vec![tls::PEER_ALPN],
            allow_key: Arc::new(|_| true),
            allow_local: Arc::new(|_| true),
            handler: Arc::new(move |secured| {
                let heard = heard.clone();
                Box::pin(async move {
                    let frame = PeerConnection::new(secured).unwrap().read(LIMIT).await.unwrap();
                    heard.lock().unwrap().push(frame.parse::<Hello>().unwrap().purpose);
                })
            }),
        };
        let listener = Listener::start(own_port(), config).unwrap();
        Self { identity, addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, listener.port), greeted, _listener: listener }
    }

    fn calls(&self) -> usize {
        self.greeted.lock().unwrap().len()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn le_llegan_los_archivos() {
    let (laura, andres) = beside_a_wall().await;
    let files: Vec<_> = (0..6).map(|n| andres.write(&format!("foto {n}.jpg"), 200_000)).collect();
    let start = Instant::now();
    let info = andres.send(andres.agent.target_for_peer(laura.id()).unwrap(), &files).await;
    assert_eq!((info.state(), info.details().error), (TransferState::Completed, None));
    files.iter().for_each(|f| assert_same(f, &laura.inbox().join(f.file_name().unwrap())));
    // Una espera para saber que no contesta, y ninguna más: son cinco conexiones.
    assert!(start.elapsed() < Duration::from_secs(4), "tardó {:?}", start.elapsed());
    // Y en el otro sentido, como siempre.
    let back = laura.write("vuelta.txt", 10);
    assert_eq!(laura.send(trusted(&andres), &[back]).await.state(), TransferState::Completed);
}

/// Con archivos chicos, las primeras conexiones se lo llevan todo antes de que se abran las demás. Y ella, que ya lo tiene todo, no
/// vuelve a llamar.
#[tokio::test(flavor = "multi_thread")]
async fn le_llegan_tambien_los_chicos() {
    let (laura, andres) = beside_a_wall().await;
    for round in 0..10 {
        let notes: Vec<_> = (0..4).map(|n| andres.write(&format!("nota {round}-{n}.txt"), 10)).collect();
        let start = Instant::now();
        let info = andres.send(andres.agent.target_for_peer(laura.id()).unwrap(), &notes).await;
        assert_eq!((info.state(), info.details().error), (TransferState::Completed, None));
        assert!(start.elapsed() < Duration::from_secs(4), "tardó {:?}", start.elapsed());
    }
    assert_eq!(laura.inbox_names().len(), 40);
}

/// Un recado que se pierde deja a alguien esperando una llamada que no va a llegar, y se lleva la que pidió otro.
#[tokio::test(flavor = "multi_thread")]
async fn si_un_recado_se_pierde_nadie_se_queda_sin_su_llamada() {
    let (laura, andres) = beside_a_wall().await;
    let shared = andres.agent.shared.clone();
    // Este recado se lo da a quien no hace caso.
    let door = Door::open();
    let deaf = PeerConnection::connect(door.addr.into(), &shared.identity, Arc::new(|_| true)).await.unwrap();
    let (closed, _) = shared.peers.resolve(laura.id()).unwrap();
    let (waiting, id) = (shared.clone(), laura.id().to_owned());
    let lost = tokio::spawn(async move { waiting.reach(closed, Some(&id), Arc::new(|_| true), Some(&deaf)).await.is_ok() });
    until("espera su llamada", || shared.calls.expects(laura.id())).await;

    let start = Instant::now();
    let info = andres.send(andres.agent.target_for_peer(laura.id()).unwrap(), &[andres.write("nota.txt", 10)]).await;
    assert_eq!((info.state(), info.details().error), (TransferState::Completed, None));
    assert!(start.elapsed() < Duration::from_secs(5), "tardó {:?}", start.elapsed());
    assert!(lost.await.unwrap(), "la que se llevó era de verdad");
}

/// Al empezar todavía no hay cómo pedirle que llame, pero lo hay antes de dar el envío por perdido.
#[tokio::test(flavor = "multi_thread")]
async fn recien_llegada_tambien_recibe() {
    let (mut laura, andres) = beside_a_wall().await;
    let target = andres.agent.target_for_peer(laura.id()).unwrap();
    // Un firewall no contesta, ni para decir que no.
    let _silence = std::net::TcpListener::bind(target.addr).unwrap();
    laura.stop().await;
    until("se corta el enlace", || !andres.agent.links.is_linked(laura.id())).await;
    let note = andres.write("nota.txt", 10);
    let info = andres.agent.begin_send(target, vec![note.clone()], None);
    until("espera su llamada", || andres.agent.shared.calls.expects(laura.id())).await;
    laura.restart(None).await;
    laura.wall_off();
    finished(&info).await;
    assert_eq!((info.state(), info.details().error), (TransferState::Completed, None));
    assert_same(&note, &laura.inbox().join("nota.txt"));
}

/// Se corta a la mitad: vuelve a pedirle que llame, y sigue desde donde quedó.
#[tokio::test(flavor = "multi_thread")]
async fn un_corte_no_lo_deja_a_medias() {
    let (laura, andres) = beside_a_wall().await;
    *andres.agent.client.reconnect_delays.lock() = vec![Duration::from_millis(50); 10];
    *andres.agent.client.chunk_delay.lock() = Duration::from_millis(20);
    let video = andres.write("video.mp4", 40_000_000);
    let info = andres.agent.begin_send(andres.agent.target_for_peer(laura.id()).unwrap(), vec![video.clone()], None);
    until("va por la mitad", || info.transferred() > 10_000_000).await;
    laura.agent.server.drop_connections();
    finished(&info).await;
    assert_eq!((info.state(), info.details().error), (TransferState::Completed, None));
    assert!(andres.seen().states.contains(&TransferState::Reconnecting));
    assert_same(&video, &laura.inbox().join("video.mp4"));
}

/// Andrés la ve y toca «Conectar». Ella se entera cuando le contestan a su siguiente pregunta.
#[tokio::test(flavor = "multi_thread")]
async fn se_puede_conectar_con_ella() {
    let port = 47_300 + u16::from(random_bytes::<1>()[0]);
    let (laura, andres) = (TestAgent::on_air("Laura", port), TestAgent::on_air("Andrés", port));
    let closed = laura.wall_off();
    until("la ve", || andres.agent.shared.peers.find(laura.id()).is_some_and(|p| p.addr == Some(closed))).await;
    laura.seen().confirm = Some(true);
    andres.seen().confirm = Some(true);
    let asks = async {
        loop {
            laura.agent.query();
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    };
    let outcome = tokio::select! {
        outcome = andres.agent.pairing.pair_with(closed, Some(laura.id().into())) => outcome,
        () = asks => unreachable!(),
    };
    assert_eq!(outcome, PairingOutcome::Paired);
    until("los dos guardan la confianza", || laura.agent.shared.trust.contains(andres.id())).await;
    // Ella no lo pidió: le sale como una solicitud.
    assert!(laura.seen().prompts.iter().all(|p| p.is_request && !p.is_initiator));
    // Lo que se recuerda es dónde dice que escucha, no el puerto de paso con el que llamó.
    assert_eq!(andres.agent.shared.peers.resolve(laura.id()), Some((closed, true)));
    linked(&laura, &andres).await;
}

/// Quien no recibe de nadie no recibe tampoco por ahí.
#[tokio::test(flavor = "multi_thread")]
async fn quien_no_recibe_no_llama() {
    let (laura, andres) = beside_a_wall().await;
    laura.agent.set_receive_mode(ReceiveMode::Nobody);
    let info = andres.send(andres.agent.target_for_peer(laura.id()).unwrap(), &[andres.write("a.txt", 10)]).await;
    assert_eq!((info.state(), info.details().error.as_deref()), (TransferState::Failed, Some(codes::BLOCKED)));
    assert!(laura.inbox_names().is_empty());
}

/// Un anuncio lo escribe cualquiera: no sirve para hacer que alguien llame a donde no quiere, ni para llamar sin parar.
#[tokio::test(flavor = "multi_thread")]
async fn no_se_llama_a_cualquiera() {
    let (laura, stranger, liar) = (TestAgent::new("Laura"), Door::open(), Door::open());
    let ask = |id: &str, door: &Door| laura.agent.server.call_back(id, door.addr, true);
    // No recibe a desconocidos.
    ask(&stranger.identity.device_id, &stranger);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(stranger.calls(), 0);

    laura.accept_everyone();
    ask(&stranger.identity.device_id, &stranger);
    until("ahora sí llama", || stranger.calls() == 1).await;
    assert_eq!(stranger.greeted.lock().unwrap()[0], purposes::ANSWER);
    // Quien contesta ahí no es quien lo pidió.
    ask(&stranger.identity.device_id, &liar);
    laura.agent.shared.block(&stranger.identity.device_id);
    ask(&stranger.identity.device_id, &stranger);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!((stranger.calls(), liar.calls()), (1, 0));

    laura.agent.shared.unblock(&stranger.identity.device_id);
    (0..200).for_each(|_| ask(&stranger.identity.device_id, &stranger));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(stranger.calls() <= 30, "llamó {} veces", stranger.calls());
}

/// Llamar sin que lo hayan pedido no abre nada.
#[tokio::test(flavor = "multi_thread")]
async fn una_llamada_que_nadie_espera_se_corta() {
    let laura = TestAgent::new("Laura");
    laura.accept_everyone();
    let conn =
        PeerConnection::connect(laura.addr().into(), &DeviceIdentity::generate(), Arc::new(|_: &[u8]| true)).await.unwrap();
    conn.send(FrameType::Hello, &laura.agent.shared.hello(purposes::ANSWER)).await.unwrap();
    assert!(matches!(conn.read_or_end(Duration::from_secs(5)).await, Ok(None)));
}
