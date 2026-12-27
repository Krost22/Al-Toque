//! Dos agentes de verdad enviándose archivos por TLS.

use std::collections::HashSet;
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use altoque_core::discovery::code;
use altoque_core::pairing::PairingOutcome;
use altoque_core::paths::AppPaths;
use altoque_core::protocol::messages::{Decision, DecisionResult, Hello, Offer, OfferFile, StreamOpen};
use altoque_core::protocol::{FrameType, PeerConnection, dial, tls};
use altoque_core::security::{DeviceIdentity, FilePermissions, base32};
use altoque_core::storage::{ReceiveMode, TrustedPeer};
use altoque_core::transfer::{Target, TransferState};
use altoque_core::{Agent, AgentOptions, Destination, codes};

use crate::comun::*;

fn no_partials(dir: &Path) -> bool {
    std::fs::read_dir(dir).unwrap().flatten().all(|e| {
        let path = e.path();
        if path.is_dir() { no_partials(&path) } else { !path.to_string_lossy().ends_with("altoque-part") }
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_un_desconocido_no_se_le_recibe() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    let info = a.send(target(&b), &[a.write("hola.txt", 10)]).await;
    assert_eq!((info.state(), info.details().error.as_deref()), (TransferState::Failed, Some(codes::POLICY)));
    assert!(b.seen().offers.is_empty());
    assert!(b.inbox_names().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn archivos_y_carpetas_llegan_enteros() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    b.accept_everyone();
    a.write("Proyecto/notas.txt", 4096);
    a.write("Proyecto/sub/datos.bin", 3_500_000);
    std::fs::create_dir(a.source().join("Proyecto/vacía")).unwrap();
    let solo = a.write("solo.txt", 0);
    let date = SystemTime::UNIX_EPOCH + Duration::from_secs(1_714_979_289);
    std::fs::File::options().write(true).open(&solo).unwrap().set_modified(date).unwrap();

    let info =
        a.agent.begin_send(target(&b), vec![a.source().join("Proyecto"), solo.clone()], Some("Aquí va el render final".into()));
    finished(&info).await;
    until("Andrés termina", || !b.seen().finished.is_empty()).await;
    let received = b.seen().finished[0].clone();
    let (sent, got) = (info.details(), received.details());
    assert_eq!((sent.state, sent.peer_name.as_str(), sent.peer_trusted), (TransferState::Completed, "Andrés", false));
    assert_eq!((got.state, got.peer_name.as_str()), (TransferState::Completed, "Laura"));
    assert_eq!(got.message.as_deref(), Some("Aquí va el render final"));
    assert!(!b.seen().offers[0].trusted);

    for file in ["Proyecto/notas.txt", "Proyecto/sub/datos.bin", "solo.txt"] {
        assert_same(&a.source().join(file), &b.inbox().join(file));
    }
    assert!(b.inbox().join("Proyecto/vacía").is_dir());
    assert_eq!(b.inbox().join("solo.txt").metadata().unwrap().modified().unwrap(), date);
    assert!(no_partials(&b.inbox()));
    if cfg!(windows) {
        assert!(std::fs::read_to_string(b.inbox().join("solo.txt:Zone.Identifier")).unwrap().contains("ZoneId=3"));
    }

    // Un segundo envío igual no pisa nada ni deja una copia "(1)": ese mismo contenido ya estaba.
    let again = a.send(target(&b), &[solo]).await;
    assert_eq!(again.state(), TransferState::Completed);
    assert_eq!(b.inbox_names(), ["Proyecto", "solo.txt"]);

    let in_history = |t: &TestAgent, direction: &str| {
        t.agent.shared.history.recent(10).iter().any(|h| h.direction == direction && h.result == "ok")
    };
    until("queda en el historial", || in_history(&a, "sent") && in_history(&b, "received")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn se_pueden_desmarcar_archivos_y_se_ve_el_avatar() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    a.agent.update_settings(|s| s.avatar = Some("gato".into()));
    b.agent.set_receive_mode(ReceiveMode::Everyone);
    b.on_offer(|o| {
        let program = o.plan.files.iter().find(|f| f.name() == "instalador.exe").unwrap();
        o.accept(None, HashSet::from([program.offer.file_id.clone()]))
    });
    let (notes, program) = (a.write("notas.txt", 6), a.write("instalador.exe", 2048));
    let info = a.send(target(&b), &[notes.clone(), program.clone()]).await;
    until("Andrés termina", || !b.seen().finished.is_empty()).await;
    assert_eq!(b.seen().offers[0].transfer.details().peer_avatar.as_deref(), Some("gato"));
    assert_eq!(info.state(), TransferState::Completed);
    assert_eq!(b.seen().finished[0].details().file_count, 1);
    assert_same(&notes, &b.inbox().join("notas.txt"));
    assert_eq!(b.inbox_names(), ["notas.txt"]);
    let sources: Vec<_> = [notes, program].iter().map(|p| p.to_string_lossy().into_owned()).collect();
    until("queda en el historial", || !a.agent.shared.history.recent(1).is_empty()).await;
    assert_eq!(a.agent.shared.history.recent(1)[0].paths.as_ref(), Some(&sources));
}

#[tokio::test(flavor = "multi_thread")]
async fn quien_recibe_puede_rechazar() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    b.agent.set_receive_mode(ReceiveMode::Everyone);
    b.on_offer(|o| o.decline(false));
    let info = a.send(target(&b), &[a.write("x.txt", 10)]).await;
    assert_eq!((info.state(), info.details().error.as_deref()), (TransferState::Declined, Some(codes::DECLINED)));
    assert!(b.inbox_names().is_empty());

    // Rechazar y bloquear: ya no puede ni conectarse.
    b.on_offer(|o| o.decline(true));
    a.send(target(&b), &[a.write("y.txt", 10)]).await;
    let blocked = a.send(target(&b), &[a.write("z.txt", 10)]).await;
    assert_eq!(blocked.details().error.as_deref(), Some(codes::POLICY));
    assert_eq!(b.seen().offers.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn emparejados_reciben_sin_preguntar_salvo_programas() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    a.agent.update_settings(|s| s.avatar = Some("pinguino".into()));
    b.agent.update_settings(|s| s.avatar = Some("rana".into()));
    pair(&a, &b).await;
    assert_eq!(a.seen().prompts[0].code, b.seen().prompts[0].code);
    let (at_a, at_b) = (a.agent.shared.trust.find(b.id()).unwrap(), b.agent.shared.trust.find(a.id()).unwrap());
    assert_eq!((at_a.alias.as_str(), at_a.avatar.as_deref()), ("Andrés", Some("rana")));
    assert_eq!((at_b.alias.as_str(), at_b.avatar.as_deref(), at_b.auto_accept), ("Laura", Some("pinguino"), true));
    assert!(!b.agent.pairing.is_window_open());

    b.on_offer(|o| {
        assert!(o.trusted);
        o.accept(None, HashSet::new())
    });
    let info = a.send(trusted(&b), &[a.write("render.mp4", 1_200_000)]).await;
    assert_eq!((info.state(), info.details().peer_trusted), (TransferState::Completed, true));
    assert_eq!(b.seen().offers.len(), 0);
    // Los programas siempre se confirman.
    assert_eq!(a.send(trusted(&b), &[a.write("instalador.exe", 2048)]).await.state(), TransferState::Completed);
    assert_eq!(b.seen().offers.len(), 1);
    // Si se apaga, vuelve a preguntar por todo.
    b.agent.shared.trust.update(a.id(), |p| p.auto_accept = false).unwrap();
    assert_eq!(a.send(trusted(&b), &[a.write("manual.txt", 100)]).await.state(), TransferState::Completed);
    assert_eq!(b.seen().offers.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn los_emparejados_de_antes_reciben_sin_preguntar_una_sola_vez() {
    let dir = tempfile::tempdir().unwrap();
    let open = || {
        let paths = AppPaths::create(dir.path(), false).unwrap();
        let options =
            AgentOptions { protector: Arc::new(FilePermissions), ipc: false, discovery_port: None, ..AgentOptions::new(paths) };
        Agent::new(options).unwrap()
    };
    let friend = DeviceIdentity::generate();
    // Un perfil de una versión anterior: compañero sin aceptación automática y sin la migración hecha.
    let agent = open();
    let peer = TrustedPeer {
        device_id: friend.device_id.clone(),
        public_key: friend.public_key.clone(),
        alias: "Andrés".into(),
        local_name: None,
        os: None,
        avatar: None,
        portrait: None,
        paired_at: chrono::Utc::now(),
        auto_accept: false,
        favorite: false,
    };
    agent.shared.trust.add_or_replace(peer).unwrap();
    agent.shared.settings.update(|s| s.auto_accept_migrated = false).unwrap();
    let agent = open();
    assert!(agent.shared.trust.find(&friend.device_id).unwrap().auto_accept);
    assert!(agent.shared.settings.current().auto_accept_migrated);
    // Si después lo apagan, se queda apagado.
    agent.shared.trust.update(&friend.device_id, |p| p.auto_accept = false).unwrap();
    assert!(!open().shared.trust.find(&friend.device_id).unwrap().auto_accept);
}

#[tokio::test(flavor = "multi_thread")]
async fn si_el_codigo_no_coincide_nadie_queda_conectado() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    assert_eq!(a.agent.pairing.pair_with(b.addr(), None).await, PairingOutcome::NotPairing);
    a.seen().confirm = Some(true);
    b.seen().confirm = Some(false);
    // A los tres fallos se bloquea un rato.
    for times in 1..=3 {
        b.agent.open_pairing();
        assert_eq!(a.agent.pairing.pair_with(b.addr(), None).await, PairingOutcome::RemoteRejected);
        until("en el de Andrés también termina", || b.seen().paired.len() == times).await;
        assert!(a.agent.shared.trust.all().is_empty() && b.agent.shared.trust.all().is_empty());
    }
    b.agent.open_pairing();
    assert_eq!(a.agent.pairing.pair_with(b.addr(), None).await, PairingOutcome::Locked);
}

#[tokio::test(flavor = "multi_thread")]
async fn se_nota_a_quien_suplanta_a_un_companero() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    b.accept_everyone();
    let real = DeviceIdentity::generate();
    let file = a.write("secreto.txt", 10);
    let error = async |target| a.send(target, std::slice::from_ref(&file)).await.details().error;
    // "PC de Andrés" debería tener otra clave: no se envía nada.
    assert_eq!(
        error(Target { pinned_key: Some(real.public_key.clone()), ..target(&b) }).await.as_deref(),
        Some(codes::IDENTITY_MISMATCH)
    );
    assert_eq!(
        error(Target { expected_id: Some(real.device_id.clone()), ..target(&b) }).await.as_deref(),
        Some(codes::IDENTITY_MISMATCH)
    );
    // Si la dirección salía de la caché, lo más probable es que la IP sea ahora de otro: no se acusa a nadie.
    let stale = Target {
        pinned_key: Some(real.public_key.clone()),
        expected_id: Some(real.device_id.clone()),
        from_cache: true,
        ..target(&b)
    };
    assert_eq!(error(stale).await.as_deref(), Some(codes::UNREACHABLE));
    assert!(b.inbox_names().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_un_companero_se_le_manda_por_su_identidad() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&a, &b).await;
    let send = |file: &str| a.agent.begin_send(Destination::Peer(b.id().into()), vec![a.write(file, 10)], None);
    introduce(&a, &b);
    let info = send("plano.pdf");
    // Aparece al instante, con su nombre, antes de saber dónde está.
    assert_eq!((info.details().peer_name.as_str(), info.details().peer_trusted), ("Andrés", true));
    until("llega", || info.is_finished()).await;
    assert_eq!(info.state(), TransferState::Completed);

    // Se apaga de verdad: si aquí solo se olvidara dónde está, él mismo volvería a aparecer.
    b.agent.shutdown().await;
    a.agent.shared.peers.on_bye(b.id());
    a.agent.shared.peer_cache.forget(b.id());
    let info = send("otro.pdf");
    until("no aparece", || info.is_finished()).await;
    assert_eq!(info.details().error.as_deref(), Some(codes::UNREACHABLE));
    // Queda en el historial con sus rutas, para reintentar.
    until("se anota", || a.agent.shared.history.recent(1).iter().any(|h| h.result == "failed" && h.paths.is_some())).await;
}

/// Su firewall la deja salir pero no deja que entren: se la ve, y no hay forma de entregarle nada.
#[tokio::test(flavor = "multi_thread")]
async fn si_se_le_ve_y_no_deja_entrar_se_dice() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&a, &b).await;
    let addr = b.addr();
    b.stop().await;
    announce(&a, b.id(), addr);
    let info = a.agent.begin_send(Destination::Peer(b.id().into()), vec![a.write("plano.pdf", 10)], None);
    until("no hay forma", || info.is_finished()).await;
    assert_eq!(info.details().error.as_deref(), Some(codes::BLOCKED));
}

/// En una red que no deja pasar los anuncios, uno escribió la dirección del otro. Desde ahí se mandan cosas en las dos
/// direcciones, y se reencuentran al volver a abrir la app.
#[tokio::test(flavor = "multi_thread")]
async fn sin_anuncios_los_dos_saben_donde_esta_el_otro() {
    let (mut a, mut b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair_unannounced(&a, &b).await;
    let online = |who: &TestAgent, other: &TestAgent| who.agent.shared.peers.resolve(other.id()) == Some((other.addr(), true));
    until("cada uno anota dónde está el otro", || online(&a, &b) && online(&b, &a)).await;
    let info = b.agent.begin_send(Destination::Peer(a.id().into()), vec![b.write("plano.pdf", 10)], None);
    until("le llega a quien marcó", || info.is_finished()).await;
    assert_eq!(info.state(), TransferState::Completed);

    a.restart(None).await;
    b.restart(None).await;
    linked(&a, &b).await;
    assert!(online(&a, &b) && online(&b, &a));
    // Con el enlace abierto no se le da por ausente, aunque nunca se anuncie.
    b.agent.shared.peers.sweep(|id| b.agent.links.is_linked(id));
    assert!(online(&b, &a));
}

#[tokio::test(flavor = "multi_thread")]
async fn en_red_publica_no_se_recibe_hasta_permitirlo() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::with("Andrés", true, false));
    b.accept_everyone();
    until("se pausa", || b.agent.shared.is_paused_by_network() && b.agent.server.port().is_none()).await;
    let port = b.agent.shared.settings.current().port();
    let closed = Target {
        addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, port),
        name: "Andrés".into(),
        expected_id: None,
        pinned_key: None,
        code: None,
        from_cache: false,
    };
    // El puerto se suelta un instante después de pausarse.
    until("se cierra", || TcpStream::connect(closed.addr).is_err()).await;
    assert_eq!(a.send(closed, &[a.write("x.txt", 10)]).await.details().error.as_deref(), Some(codes::UNREACHABLE));
    // "Recibir igual en esta red".
    b.agent.allow_public_network();
    assert!(!b.agent.shared.is_paused_by_network());
    assert_eq!(a.send(target(&b), &[a.write("y.txt", 10)]).await.state(), TransferState::Completed);
}

#[tokio::test(flavor = "multi_thread")]
async fn el_codigo_de_conexion_comprueba_la_huella() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    b.accept_everyone();
    let mut print = b.agent.shared.identity.fingerprint;
    let good = Agent::target_for_code(&code::create(b.addr(), &print)).unwrap();
    assert_eq!(a.send(good, &[a.write("c.txt", 10)]).await.state(), TransferState::Completed);
    print[0] ^= 0xFF;
    let bad = Agent::target_for_code(&code::create(b.addr(), &print)).unwrap();
    assert_eq!(a.send(bad, &[a.write("d.txt", 10)]).await.details().error.as_deref(), Some(codes::IDENTITY_MISMATCH));
}

#[tokio::test(flavor = "multi_thread")]
async fn muchos_archivos_chicos_y_uno_grande() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    b.accept_everyone();
    for i in 0..600 {
        a.write(&format!("Build/assets/f{i:04}.dat"), 1000 + i);
    }
    a.write("Build/juego.apk", 12_000_000);
    let info = a.send(target(&b), &[a.source().join("Build")]).await;
    assert_eq!((info.state(), info.files_done()), (TransferState::Completed, 601));
    assert_eq!(info.transferred(), info.details().total_bytes);
    assert_eq!(names_in(&b.inbox().join("Build/assets")).len(), 600);
    for file in ["Build/juego.apk", "Build/assets/f0000.dat", "Build/assets/f0599.dat"] {
        assert_same(&a.source().join(file), &b.inbox().join(file));
    }
}

/// Deja pasar unas cuantas conexiones y ninguna más.
async fn narrow_door(to: SocketAddrV4, passes: usize) -> SocketAddrV4 {
    let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, own_port());
    let door = tokio::net::TcpListener::bind(addr).await.unwrap();
    tokio::spawn(async move {
        for _ in 0..passes {
            let (mut inside, _) = door.accept().await.unwrap();
            tokio::spawn(async move {
                let mut outside = tokio::net::TcpStream::connect(to).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut inside, &mut outside).await;
            });
        }
    });
    addr
}

/// La del acuerdo y otra para los datos. Las demás solo son para ir más rápido.
#[tokio::test(flavor = "multi_thread")]
async fn con_dos_conexiones_basta() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    b.accept_everyone();
    // Quien no recibe tampoco puede pedir que lo llamen.
    a.agent.set_receive_mode(ReceiveMode::Nobody);
    // Para que todavía quede qué mandar cuando se vea que la otra no se abre.
    *a.agent.client.chunk_delay.lock() = Duration::from_millis(100);
    let videos = [a.write("uno.mp4", 15_000_000), a.write("dos.mp4", 15_000_000)];
    let info = a.send(Target { addr: narrow_door(b.addr(), 2).await, ..target(&b) }, &videos).await;
    assert_eq!((info.state(), info.details().error), (TransferState::Completed, None));
    videos.iter().for_each(|video| assert_same(video, &b.inbox().join(video.file_name().unwrap())));
}

#[tokio::test(flavor = "multi_thread")]
async fn sin_nadie_del_otro_lado_se_dice_claro() {
    let a = TestAgent::new("Laura");
    let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let nobody = Agent::target_for_address(&format!("127.0.0.1:{free}")).await.unwrap();
    assert_eq!(a.send(nobody, &[a.write("x.txt", 1)]).await.details().error.as_deref(), Some(codes::UNREACHABLE));
}

#[tokio::test(flavor = "multi_thread")]
async fn cualquiera_de_los_dos_puede_cancelar() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    b.accept_everyone();
    let big = a.source().join("grande.iso");
    std::fs::File::create(&big).unwrap().set_len(1 << 30).unwrap();
    for receiver_cancels in [true, false] {
        let count = b.seen().started.len();
        let info = a.agent.begin_send(target(&b), vec![big.clone()], None);
        until("empieza a llegar", || b.seen().started.get(count).is_some_and(|t| t.transferred() > 0)).await;
        let incoming = b.seen().started[count].clone();
        if receiver_cancels { &incoming } else { &info }.cancel.cancel();
        finished(&info).await;
        finished(&incoming).await;
        assert_eq!(
            (info.state(), incoming.state()),
            (TransferState::Cancelled, TransferState::Cancelled),
            "cancela quien recibe: {receiver_cancels}, {:?}",
            info.details()
        );
        until("no queda nada a medias", || b.inbox_names().is_empty()).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn un_archivo_que_se_acorta_o_falta_no_dana_a_los_demas() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    b.agent.set_receive_mode(ReceiveMode::Everyone);
    let (good, short, gone) = (a.write("bien.bin", 300_000), a.write("corto.bin", 3_000_000), a.write("borrado.bin", 5000));
    let (short2, gone2) = (short.clone(), gone.clone());
    // Entre la oferta y el envío, uno se acorta y otro desaparece.
    b.on_offer(move |o| {
        std::fs::File::options().write(true).open(&short2).unwrap().set_len(1_500_000).unwrap();
        std::fs::remove_file(&gone2).unwrap();
        o.accept(None, HashSet::new())
    });
    let info = a.send(target(&b), &[good.clone(), short, gone]).await;
    assert_eq!(info.state(), TransferState::PartiallyCompleted);
    assert_eq!((info.files_done(), info.files_failed()), (1, 2));
    assert_eq!(info.details().error.as_deref(), Some(codes::SOURCE_CHANGED));
    until("solo queda el bueno", || b.inbox_names() == ["bien.bin"]).await;
    assert_same(&good, &b.inbox().join("bien.bin"));
}

// ── Emisores maliciosos ─────────────────────────────────────────────────────────

async fn raw_offer(identity: &DeviceIdentity, to: &TestAgent, session: &str, path: &str) -> (PeerConnection, Decision) {
    let conn = PeerConnection::connect(to.addr().into(), identity, Arc::new(|_: &[u8]| true)).await.unwrap();
    let hello = Hello {
        v: 1,
        purpose: "transfer".into(),
        alias: "Atacante".into(),
        os: "linux".into(),
        app_version: "0".into(),
        caps: vec![],
    };
    conn.send(FrameType::Hello, &hello).await.unwrap();
    conn.expect(LIMIT, &[FrameType::Hello]).await.unwrap();
    let file = OfferFile {
        file_id: "1".into(),
        path: path.into(),
        size: 4,
        modified: None,
        created: None,
        mime: None,
        executable: false,
    };
    let offer = Offer { session_id: session.into(), files: vec![file], dirs: None, total_size: 4, message: None, resume: None };
    conn.send(FrameType::Offer, &offer).await.unwrap();
    let decision = conn.expect(LIMIT, &[FrameType::Decision]).await.unwrap().parse().unwrap();
    (conn, decision)
}

async fn send_data(identity: &DeviceIdentity, to: &TestAgent, session: &str, token: &str, data: &[u8]) -> PeerConnection {
    let conn = PeerConnection::connect(to.addr().into(), identity, Arc::new(|_: &[u8]| true)).await.unwrap();
    let open = StreamOpen { session_id: session.into(), file_id: "1".into(), token: token.into(), offset: 0 };
    conn.send(FrameType::StreamOpen, &open).await.unwrap();
    let frame = [&(data.len() as u32).to_be_bytes()[..], &[FrameType::Chunk as u8], data].concat();
    let mut writer = conn.writer.lock().await;
    let _ = writer.write(&frame).await;
    let _ = writer.flush().await;
    drop(writer);
    conn
}

#[tokio::test(flavor = "multi_thread")]
async fn una_ruta_maliciosa_se_rechaza_sin_preguntar() {
    let b = TestAgent::new("Andrés");
    b.accept_everyone();
    let (_conn, decision) = raw_offer(&DeviceIdentity::generate(), &b, &base32::random_id(), "../../Inicio/malo.exe").await;
    assert_eq!((decision.result, decision.reason.as_deref()), (DecisionResult::Declined, Some(codes::BAD_MANIFEST)));
    assert!(b.seen().offers.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn sin_el_token_correcto_no_se_escribe_nada() {
    let b = TestAgent::new("Andrés");
    b.accept_everyone();
    let (sender, thief, session) = (DeviceIdentity::generate(), DeviceIdentity::generate(), base32::random_id());
    let (_control, decision) = raw_offer(&sender, &b, &session, "a.txt").await;
    assert_eq!(decision.result, DecisionResult::Accepted);
    let token = &decision.files.unwrap()[0].token;
    // Otra clave con el token robado: se corta sin responder, y la sesión del dueño sigue.
    let stolen = send_data(&thief, &b, &session, token, b"MALO").await;
    assert!(matches!(stolen.read_or_end(LIMIT).await, Ok(None) | Err(_)));
    assert!(b.seen().finished.is_empty());
    // El emisor legítimo con un token falso: la sesión se cierra.
    let _data = send_data(&sender, &b, &session, &base32::encode(&[0; 16]), b"MALO").await;
    until("la sesión se cierra", || !b.seen().finished.is_empty()).await;
    let info = b.seen().finished[0].clone();
    assert_eq!((info.state(), info.details().error.as_deref()), (TransferState::Failed, Some(codes::PROTOCOL)));
    assert!(b.inbox_names().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn mas_bytes_de_los_declarados_cierran_la_sesion() {
    let b = TestAgent::new("Andrés");
    b.accept_everyone();
    let (sender, session) = (DeviceIdentity::generate(), base32::random_id());
    let (_control, decision) = raw_offer(&sender, &b, &session, "a.txt").await;
    let _data = send_data(&sender, &b, &session, &decision.files.unwrap()[0].token, b"12345678").await;
    until("la sesión se cierra", || !b.seen().finished.is_empty()).await;
    assert_eq!(b.seen().finished[0].state(), TransferState::Failed);
    assert!(b.inbox_names().is_empty());
}

/// Un teléfono con la app dormida: su sistema acepta la conexión, pero nadie contesta. No es que no quiera recibir.
#[tokio::test(flavor = "multi_thread")]
async fn quien_acepta_y_calla_no_responde() {
    let asleep = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let accept = Arc::new(|_: &[u8]| true);
    let result = dial(asleep.local_addr().unwrap(), &DeviceIdentity::generate(), tls::PEER_ALPN, accept).await;
    assert_eq!(result.err().unwrap().to_code(), codes::UNREACHABLE);
}
