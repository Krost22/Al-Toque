//! Conectar en pocos clics: pedir conexión a un equipo cercano sin que abra «Emparejar».

use std::sync::Arc;
use std::time::Duration;

use altoque_core::discovery::Hint;
use altoque_core::pairing::PairingOutcome;
use altoque_core::protocol::messages::{PairCommit, purposes};
use altoque_core::protocol::{FrameType, PeerConnection};
use altoque_core::storage::ReceiveMode;

use crate::comun::*;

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
    // Sin interfaz para solicitudes, en «Nadie» u oculto: hay que abrir «Emparejar».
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
async fn tras_un_ahora_no_hay_que_esperar() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::with("Andrés", false, true));
    a.seen().confirm = Some(true);
    b.seen().confirm = Some(false);
    assert_eq!(a.agent.pairing.pair_with(b.addr(), None).await, PairingOutcome::RemoteRejected);
    // Insistir enseguida no vuelve a molestar a Andrés.
    assert_eq!(a.agent.pairing.pair_with(b.addr(), None).await, PairingOutcome::NotPairing);
    assert_eq!(b.seen().prompts.len(), 1);
    // Con «Emparejar» abierto a propósito, sí puede.
    b.agent.open_pairing();
    assert_eq!(a.agent.pairing.pair_with(b.addr(), None).await, PairingOutcome::RemoteRejected);
    assert_eq!(b.seen().prompts.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn solo_unas_pocas_solicitudes_por_minuto() {
    let b = TestAgent::with("Andrés", false, true);
    b.seen().confirm = Some(false);
    for i in 0..4 {
        let asker = TestAgent::new(&format!("Equipo {i}"));
        asker.seen().confirm = Some(true);
        asker.agent.pairing.pair_with(b.addr(), None).await;
    }
    assert_eq!(b.seen().prompts.len(), 3);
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

    let cafe = TestAgent::with("En el café", true, true);
    cafe.agent.update_settings(|s| s.allow_public_networks = true);
    until("nota la red pública", || cafe.agent.shared.is_public_network()).await;
    assert!(!cafe.agent.shared.is_visible_nearby());
    // Sin interfaz para avisos, se ve pero no acepta solicitudes.
    let phone = TestAgent::new("Teléfono");
    assert_eq!((phone.agent.shared.is_visible_nearby(), phone.agent.shared.accepts_requests()), (true, false));
}
