//! Envíos que no son de laboratorio: muchos a la vez, enormes, con nombres raros o con archivos que no se dejan leer. Y hacia
//! equipos con una versión anterior, que no saben hacer fila ni arreglar nombres.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use altoque_core::discovery::network;
use altoque_core::protocol::messages::{AcceptedFile, Decision, DecisionResult, Hello, Offer, OfferFile, Queued, caps};
use altoque_core::protocol::{FrameType, Listener, ListenerConfig, PeerConnection, tls};
use altoque_core::security::{DeviceIdentity, base32};
use altoque_core::storage::TrustedPeer;
use altoque_core::transfer::{Target, TransferState};
use altoque_core::{codes, ipc};

use crate::comun::*;

fn befriend(who: &TestAgent, identity: &DeviceIdentity) {
    let friend = TrustedPeer {
        device_id: identity.device_id.clone(),
        public_key: identity.public_key.clone(),
        alias: "Compañero".into(),
        local_name: None,
        os: None,
        avatar: None,
        portrait: None,
        paired_at: chrono::Utc::now(),
        auto_accept: true,
        favorite: false,
    };
    who.agent.shared.trust.add_or_replace(friend).unwrap();
}

/// Lo que responde a la enésima oferta.
type Answer = Arc<dyn Fn(usize) -> Reply + Send + Sync>;

enum Reply {
    Decline(&'static str),
    /// Se corta sin contestar.
    Hang,
    /// «Estás en la fila», y se corta.
    QueueAndHang,
    /// Acepta la oferta, que tiene que ser de un archivo vacío.
    Accept,
}

/// Un receptor hecho a mano: con él se ve qué le llega a una versión que no anuncia lo nuevo, y se le hace contestar lo que sea.
struct Handmade {
    listener: Listener,
    identity: DeviceIdentity,
    offers: Arc<Mutex<Vec<Offer>>>,
}

impl Handmade {
    fn new(os: &'static str, caps: &'static [&'static str], answer: impl Fn(usize) -> Reply + Send + Sync + 'static) -> Self {
        network::stay_here();
        let identity = DeviceIdentity::generate();
        let offers = Arc::<Mutex<Vec<Offer>>>::default();
        let (heard, answer, count) = (offers.clone(), Arc::new(answer) as Answer, Arc::new(AtomicUsize::new(0)));
        let config = ListenerConfig {
            identity: identity.clone(),
            alpn: vec![tls::PEER_ALPN],
            allow_key: Arc::new(|_| true),
            allow_local: Arc::new(|_| true),
            handler: Arc::new(move |secured| {
                let (heard, answer, count) = (heard.clone(), answer.clone(), count.clone());
                Box::pin(async move {
                    let conn = PeerConnection::new(secured).unwrap();
                    let Ok(first) = conn.read(LIMIT).await else { return };
                    if first.kind == FrameType::StreamOpen {
                        // El archivo vacío: basta con decir que llegó.
                        conn.read(LIMIT).await.unwrap();
                        conn.send_bytes(FrameType::FileResult, br#"{"fileId":"1","ok":true}"#).await.unwrap();
                        let _ = conn.read_or_end(LIMIT).await;
                        return;
                    }
                    let caps = caps.iter().map(ToString::to_string).collect();
                    let hello = Hello {
                        v: 1,
                        purpose: "transfer".into(),
                        alias: "Compañero".into(),
                        os: os.into(),
                        app_version: "0.4.0".into(),
                        caps,
                    };
                    conn.send(FrameType::Hello, &hello).await.unwrap();
                    let Ok(frame) = conn.expect(LIMIT, &[FrameType::Offer]).await else { return };
                    let offer: Offer = frame.parse().unwrap();
                    let session_id = offer.session_id.clone();
                    heard.lock().unwrap().push(offer);
                    let decision = |result, reason: Option<&str>, files| Decision {
                        session_id: session_id.clone(),
                        result,
                        reason: reason.map(Into::into),
                        files,
                        missing_bytes: None,
                    };
                    match answer(count.fetch_add(1, Ordering::Relaxed)) {
                        Reply::Decline(code) => {
                            conn.send(FrameType::Decision, &decision(DecisionResult::Declined, Some(code), None)).await.unwrap();
                        }
                        Reply::Hang => {}
                        Reply::QueueAndHang => {
                            conn.send(FrameType::Queued, &Queued { session_id: session_id.clone() }).await.unwrap();
                        }
                        Reply::Accept => {
                            let token = base32::random_id();
                            let files = vec![AcceptedFile { file_id: "1".into(), token, offset: 0, done: None, failed: None }];
                            conn.send(FrameType::Decision, &decision(DecisionResult::Accepted, None, Some(files))).await.unwrap();
                            let _ = conn.read_or_end(LIMIT).await;
                        }
                    }
                    conn.close().await;
                })
            }),
        };
        let listener = Listener::start(own_port(), config).unwrap();
        Self { listener, identity, offers }
    }

    fn target(&self) -> Target {
        Target {
            addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.listener.port),
            name: "destino".into(),
            expected_id: Some(self.identity.device_id.clone()),
            pinned_key: Some(self.identity.public_key.clone()),
            code: None,
            from_cache: false,
        }
    }

    fn offers(&self) -> Vec<Offer> {
        self.offers.lock().unwrap().clone()
    }
}

/// Lo que anuncia la 0.4.0.
const OLDER: &[&str] = &["burst", "metadata", "message", "chat", "resume", "rules", "pairyields", "portrait"];

// ── La fila ─────────────────────────────────────────────────────────────────────

/// Más de los que caben en su fila: los que sobran hacen la suya aquí.
#[tokio::test(flavor = "multi_thread")]
async fn muchos_envios_a_la_vez_llegan_todos() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    *laura.agent.client.chunk_delay.lock() = Duration::from_millis(30);
    let paths: Vec<_> = (0..30).map(|i| laura.write(&format!("foto {i:02}.jpg"), 2 << 20)).collect();
    let sent: Vec<_> = paths.iter().map(|path| laura.agent.begin_send(trusted(&andres), vec![path.clone()], None)).collect();
    for info in &sent {
        finished(info).await;
        assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details());
    }
    assert_eq!(andres.inbox_names().len(), 30);
    paths.iter().for_each(|path| assert_same(path, &andres.inbox().join(path.file_name().unwrap())));
    assert!(laura.seen().states.contains(&TransferState::Queued));
    until("Andrés termina", || andres.seen().finished.len() == 30).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn se_puede_cancelar_desde_la_fila() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    *laura.agent.client.chunk_delay.lock() = Duration::from_millis(100);
    let big: Vec<_> = (0..3).map(|i| laura.write(&format!("video {i}.mp4"), 30 << 20)).collect();
    let first: Vec<_> = big.iter().map(|path| laura.agent.begin_send(trusted(&andres), vec![path.clone()], None)).collect();
    until("los tres van", || first.iter().all(|t| t.transferred() > 0)).await;
    let waiting = laura.agent.begin_send(trusted(&andres), vec![laura.write("tarde.txt", 10)], None);
    until("hace fila", || waiting.state() == TransferState::Queued).await;
    waiting.cancel.cancel();
    finished(&waiting).await;
    assert_eq!(waiting.state(), TransferState::Cancelled);
    for info in &first {
        finished(info).await;
        assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details());
    }
    until("Andrés termina", || andres.seen().finished.len() == 4).await;
    assert_eq!(andres.inbox_names(), ["video 0.mp4", "video 1.mp4", "video 2.mp4"]);
    // Se arrepintió antes de que le tocara: a Andrés no se le cuenta.
    assert_eq!(andres.agent.shared.history.recent(100).len(), 3);
}

/// Una versión anterior no sabe hacer fila: dice que está ocupada. Se le vuelve a llamar hasta que pueda.
#[tokio::test(flavor = "multi_thread")]
async fn a_un_companero_ocupado_se_le_vuelve_a_llamar() {
    let laura = TestAgent::new("Laura");
    let busy = |n| match n {
        0 => Reply::Decline(codes::BUSY),
        1 => Reply::Decline(codes::RATE_LIMITED),
        _ => Reply::Accept,
    };
    let old = Handmade::new("windows", OLDER, busy);
    befriend(&laura, &old.identity);
    let info = laura.send(old.target(), &[laura.write("vacio.txt", 0)]).await;
    assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details());
    let offers = old.offers();
    assert_eq!(offers.len(), 3);
    assert!(offers.iter().all(|o| o.session_id == offers[0].session_id && o.resume.is_none()));
    assert!(laura.seen().states.contains(&TransferState::Queued));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_un_desconocido_ocupado_no_se_le_insiste() {
    let laura = TestAgent::new("Laura");
    let stranger = Handmade::new("windows", OLDER, |_| Reply::Decline(codes::BUSY));
    let info = laura.send(stranger.target(), &[laura.write("nota.txt", 5)]).await;
    assert_eq!((info.state(), info.details().error.as_deref()), (TransferState::Failed, Some(codes::BUSY)));
    assert_eq!(stranger.offers().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn si_se_corta_en_la_fila_se_vuelve_a_llamar() {
    let laura = TestAgent::new("Laura");
    *laura.agent.client.reconnect_delays.lock() = vec![Duration::from_millis(50); 5];
    let peer = Handmade::new("linux", &caps::LOCAL, |n| match n {
        0 | 1 => Reply::QueueAndHang,
        2 => Reply::Hang,
        _ => Reply::Accept,
    });
    befriend(&laura, &peer.identity);
    let info = laura.send(peer.target(), &[laura.write("vacio.txt", 0)]).await;
    assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details());
    assert_eq!(peer.offers().len(), 4);

    // Si no vuelve, no se espera para siempre.
    let gone = Handmade::new("linux", &caps::LOCAL, |n| if n == 0 { Reply::QueueAndHang } else { Reply::Hang });
    befriend(&laura, &gone.identity);
    let info = laura.send(gone.target(), &[laura.write("vacio.txt", 0)]).await;
    assert_eq!((info.state(), info.details().error.as_deref()), (TransferState::Failed, Some(codes::UNREACHABLE)));
    assert_eq!(gone.offers().len(), 6);
}

// ── Muchísimos archivos ─────────────────────────────────────────────────────────

/// Con más de unos quince mil, la respuesta con sus permisos no cabía en una trama.
#[tokio::test(flavor = "multi_thread")]
async fn una_carpeta_con_miles_de_archivos_llega_entera() {
    const FILES: usize = 16_500;
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    let folder = laura.source().join("Proyecto");
    for i in 0..FILES {
        if i % 1000 == 0 {
            std::fs::create_dir_all(folder.join(format!("{}", i / 1000))).unwrap();
        }
        std::fs::write(folder.join(format!("{}/{i}.txt", i / 1000)), []).unwrap();
    }
    let info = laura.agent.begin_send(trusted(&andres), vec![folder], None);
    until("sale la oferta", || info.is_finished() || info.state() == TransferState::Transferring).await;
    until("llega todo", || info.is_finished() || info.files_done() as usize > FILES - 100).await;
    finished(&info).await;
    assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details().error);
    assert_eq!(info.files_done() as usize, FILES);
    let arrived: usize = (0..=FILES / 1000).map(|i| names_in(&andres.inbox().join(format!("Proyecto/{i}"))).len()).sum();
    assert_eq!(arrived, FILES);
}

/// A una versión anterior no le caben: se dice antes de empezar, en vez de cortarse a la mitad.
#[tokio::test(flavor = "multi_thread")]
async fn a_una_version_anterior_no_le_caben_tantos() {
    let laura = TestAgent::new("Laura");
    let old = Handmade::new("windows", OLDER, |_| Reply::Decline(codes::DECLINED));
    befriend(&laura, &old.identity);
    let folder = laura.source().join("Proyecto");
    std::fs::create_dir_all(&folder).unwrap();
    (0..15_001).for_each(|i| std::fs::write(folder.join(i.to_string()), []).unwrap());
    let info = laura.send(old.target(), &[folder]).await;
    assert_eq!((info.state(), info.details().error.as_deref()), (TransferState::Failed, Some(codes::OUTDATED)));
    assert!(old.offers().is_empty());
}

// ── Nombres ─────────────────────────────────────────────────────────────────────

/// Al ofrecerlo a mano se puede mandar cualquier nombre, también los que este sistema no deja escribir.
#[tokio::test(flavor = "multi_thread")]
async fn un_nombre_que_aqui_no_vale_no_impide_recibir() {
    let andres = TestAgent::new("Andrés");
    andres.accept_everyone();
    let conn =
        PeerConnection::connect(andres.addr().into(), &DeviceIdentity::generate(), Arc::new(|_: &[u8]| true)).await.unwrap();
    let hello = Hello {
        v: 1,
        purpose: "transfer".into(),
        alias: "Laura".into(),
        os: "linux".into(),
        app_version: "0".into(),
        caps: vec![],
    };
    conn.send(FrameType::Hello, &hello).await.unwrap();
    conn.expect(LIMIT, &[FrameType::Hello]).await.unwrap();
    let file = |id: usize, path: &str| OfferFile {
        file_id: id.to_string(),
        path: path.into(),
        size: 0,
        modified: None,
        created: None,
        mime: None,
        executable: false,
    };
    let paths = ["línea\nrota.txt", "barra\\invertida.txt", "foto.jpg", "foto.jpg"];
    let files = paths.iter().enumerate().map(|(i, path)| file(i, path)).collect();
    let offer = Offer { session_id: base32::random_id(), files, dirs: None, total_size: 0, message: None, resume: None };
    conn.send(FrameType::Offer, &offer).await.unwrap();
    let decision: Decision = conn.expect(LIMIT, &[FrameType::Decision]).await.unwrap().parse().unwrap();
    assert_eq!((decision.result, decision.files.unwrap().len()), (DecisionResult::Accepted, 4));
    let names: Vec<_> = andres.seen().offers[0].plan.files.iter().map(|f| f.name().to_owned()).collect();
    assert_eq!(names, ["línea_rota.txt", "barra_invertida.txt", "foto.jpg", "foto (2).jpg"]);
}

/// Las versiones anteriores rechazan el envío entero por un solo nombre: se les manda ya arreglado, y al compañero de ahora, tal cual.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_una_version_anterior_se_le_mandan_los_nombres_arreglados() {
    let laura = TestAgent::new("Laura");
    let long = format!("{}.txt", "a".repeat(250));
    let names = ["Captura 10:30.png", "Captura 10?30.png", "CON.txt", "fin.", long.as_str()];
    let paths: Vec<_> = names.iter().map(|name| laura.write(&format!("Mis: cosas/{name}"), 1)).collect();
    let folder = paths[0].parent().unwrap().to_owned();
    std::fs::create_dir(folder.join("vacía ")).unwrap();
    let offered = async |os, caps| {
        let peer = Handmade::new(os, caps, |_| Reply::Decline(codes::DECLINED));
        befriend(&laura, &peer.identity);
        let info = laura.send(peer.target(), std::slice::from_ref(&folder)).await;
        assert_eq!(info.state(), TransferState::Declined, "{:?}", info.details());
        let offer = peer.offers().remove(0);
        let mut paths: Vec<_> = offer.files.into_iter().map(|f| f.path).chain(offer.dirs.unwrap()).collect();
        paths.sort();
        paths
    };
    let cut = format!("Mis_ cosas/{}.txt", "a".repeat(227));
    assert_eq!(
        offered("windows", OLDER).await,
        [
            "Mis_ cosas/Captura 10_30 (2).png",
            "Mis_ cosas/Captura 10_30.png",
            "Mis_ cosas/_CON.txt",
            cut.as_str(),
            "Mis_ cosas/fin",
            "Mis_ cosas/vacía"
        ]
    );
    let mut same: Vec<_> = names.iter().map(|name| format!("Mis: cosas/{name}")).chain(["Mis: cosas/vacía ".into()]).collect();
    same.sort();
    assert_eq!(offered("windows", &caps::LOCAL).await, same);
    // Uno con Linux los admite todos, salvo el que no deja lugar para su temporal.
    let at = same.iter().position(|path| path.ends_with(&long)).unwrap();
    same[at] = cut.replace("Mis_", "Mis:");
    assert_eq!(offered("linux", OLDER).await, same);
}

#[tokio::test(flavor = "multi_thread")]
async fn un_nombre_que_ocupa_todo_el_largo_llega_entero() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    // Al recibir, el temporal lleva además su marca. Los dos empiezan igual.
    let names = [format!("{}1.txt", "a".repeat(250)), format!("{}2.txt", "a".repeat(250))];
    let paths: Vec<_> = names.iter().map(|name| laura.write(name, 5000)).collect();
    let info = laura.send(trusted(&andres), &paths).await;
    assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details());
    paths.iter().zip(&names).for_each(|(path, name)| assert_same(path, &andres.inbox().join(name)));
}

// ── Lo que no se deja leer ──────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn lo_que_ya_no_esta_no_impide_mandar_lo_demas_y_se_dice() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    let here = laura.write("informe.pdf", 3000);
    let gone = laura.source().join("borrado.pdf");
    let info = laura.send(trusted(&andres), &[gone.clone(), here]).await;
    let details = info.details();
    assert_eq!((info.state(), details.error.as_deref()), (TransferState::PartiallyCompleted, Some(codes::UNREADABLE)));
    assert_eq!(details.error_detail.as_deref(), Some(r#"{"count":1,"names":["borrado.pdf"]}"#));
    assert_eq!((info.files_done(), info.files_failed(), details.file_count), (1, 1, 2));
    assert_eq!(andres.inbox_names(), ["informe.pdf"]);
    let entry = laura.agent.shared.history.recent(100).remove(0);
    assert_eq!(
        (entry.result.as_str(), entry.error.as_deref(), entry.detail),
        ("partial", Some(codes::UNREADABLE), details.error_detail)
    );

    // Si no queda nada que mandar, también se dice qué no se encontró.
    let info = laura.send(trusted(&andres), &[gone]).await;
    assert_eq!((info.state(), info.details().error.as_deref()), (TransferState::Failed, Some(codes::UNREADABLE)));
}

/// Un archivo abierto en otro programa que no lo comparte, o sin permiso para leerlo.
#[tokio::test(flavor = "multi_thread")]
async fn lo_que_no_se_deja_leer_se_dice_cual_es() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    let folder = laura.write("Trabajo/bien.txt", 100).parent().unwrap().to_owned();
    let locked = laura.write("Trabajo/abierto.xlsx", 100);
    #[cfg(windows)]
    let _open = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::File::options().read(true), 0).open(&locked).unwrap();
    #[cfg(unix)]
    let private = {
        use std::os::unix::fs::PermissionsExt;
        let private = laura.write("Trabajo/privado/secreto.txt", 100).parent().unwrap().to_owned();
        for path in [&locked, &private] {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).unwrap();
        }
        if std::fs::File::open(&locked).is_ok() {
            // Quien administra el equipo lo lee todo.
            return;
        }
        private
    };
    let info = laura.send(trusted(&andres), &[folder]).await;
    #[cfg(unix)]
    std::fs::set_permissions(private, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let details = info.details();
    assert_eq!((info.state(), details.error.as_deref()), (TransferState::PartiallyCompleted, Some(codes::UNREADABLE)));
    let names = if cfg!(unix) {
        r#"{"count":2,"names":["Trabajo/privado","abierto.xlsx"]}"#
    } else {
        r#"{"count":1,"names":["abierto.xlsx"]}"#
    };
    assert_eq!(details.error_detail.as_deref(), Some(names));
    assert_eq!(names_in(&andres.inbox().join("Trabajo")), ["bien.txt"]);
}

/// Leer una tubería se quedaría esperando para siempre a que alguien escriba en ella.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn una_tuberia_no_deja_el_envio_colgado() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    let folder = laura.write("Trabajo/bien.txt", 100).parent().unwrap().to_owned();
    assert!(std::process::Command::new("mkfifo").arg(folder.join("tubo")).status().unwrap().success());
    let info = laura.send(trusted(&andres), &[folder]).await;
    assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details());
    assert_eq!(names_in(&andres.inbox().join("Trabajo")), ["bien.txt"]);
}

/// El menú del clic derecho abre el programa una vez por archivo: aunque la selección tarde en llegar, sale en un solo envío.
#[tokio::test(flavor = "multi_thread")]
async fn una_seleccion_grande_para_alguien_sale_junta() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    let photos: Vec<_> = (0..40).map(|i| laura.write(&format!("foto {i:02}.jpg"), 10)).collect();
    for photo in &photos {
        let request = ipc::Request { paths: Some(vec![photo.clone()]), to: Some("Andrés".into()), ..ipc::Request::new("send") };
        assert!(laura.agent.ask(request).ok);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    until("llegaron todas", || andres.inbox_names().len() == photos.len()).await;
    until("terminó", || laura.seen().finished.len() == 1).await;
    let seen = laura.seen();
    assert_eq!((seen.started.len(), seen.finished[0].details().file_count), (1, 40));
}
