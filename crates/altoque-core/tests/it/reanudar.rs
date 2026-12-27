//! Un envío entre compañeros sobrevive a un corte de red: sigue desde donde quedó, sin empezar de cero.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Duration;

use altoque_core::protocol::messages::{Offer, OfferFile};
use altoque_core::security::base32;
use altoque_core::storage::ConflictPolicy;
use altoque_core::transfer::names::Rules;
use altoque_core::transfer::{IncomingFile, ReceivePlan, Target, TransferState};
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};

use crate::comun::*;

const MIB: i64 = 1 << 20;

/// Una pausa por escritura: el envío dura lo suficiente como para cortarlo a mitad.
fn make_quick(sender: &TestAgent) {
    *sender.agent.client.chunk_delay.lock() = Duration::from_millis(15);
    *sender.agent.client.reconnect_delays.lock() = vec![Duration::from_millis(150); 12];
}

#[tokio::test(flavor = "multi_thread")]
async fn sigue_desde_donde_quedo_tras_un_corte() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    make_quick(&laura);
    let (big, small) = (laura.write("video.mp4", 40 << 20), laura.write("notas.txt", 3000));
    let info = laura.agent.begin_send(trusted(&andres), vec![big.clone(), small.clone()], None);
    until("va por la mitad", || info.transferred() > 12 * MIB).await;
    andres.agent.server.drop_connections();
    finished(&info).await;
    assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details());
    assert!(laura.seen().states.contains(&TransferState::Reconnecting));
    until("Andrés termina", || andres.seen().finished.len() == 1).await;
    assert_eq!(andres.seen().finished[0].state(), TransferState::Completed);
    assert!(andres.seen().states.contains(&TransferState::Reconnecting));
    // Llegó entero, una sola vez y sin temporales.
    assert_eq!(andres.inbox_names(), ["notas.txt", "video.mp4"]);
    assert_same(&big, &andres.inbox().join("video.mp4"));
    assert_same(&small, &andres.inbox().join("notas.txt"));
    assert_eq!((info.files_done(), info.transferred()), (2, info.details().total_bytes));
}

/// Justo después de aceptar, cuando se va a abrir la conexión de los datos.
#[tokio::test(flavor = "multi_thread")]
async fn aguanta_un_corte_antes_de_que_llegue_nada() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    make_quick(&laura);
    let (addr, behind) = (SocketAddrV4::new(Ipv4Addr::LOCALHOST, own_port()), andres.addr());
    let door = TcpListener::bind(addr).await.unwrap();
    tokio::spawn(async move {
        let mut turn = 0;
        loop {
            let (mut inside, _) = door.accept().await.unwrap();
            turn += 1;
            // La primera es la del acuerdo. A la segunda se le cuelga.
            if turn != 2 {
                let mut outside = TcpStream::connect(behind).await.unwrap();
                tokio::spawn(async move { drop(copy_bidirectional(&mut inside, &mut outside).await) });
            }
        }
    });
    let note = laura.write("nota.txt", 3000);
    let info = laura.agent.begin_send(Target { addr, ..trusted(&andres) }, vec![note.clone()], None);
    finished(&info).await;
    assert_eq!((info.state(), info.details().error), (TransferState::Completed, None));
    assert!(laura.seen().states.contains(&TransferState::Reconnecting));
    assert_same(&note, &andres.inbox().join("nota.txt"));
}

#[tokio::test(flavor = "multi_thread")]
async fn aguanta_varios_cortes_seguidos() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    make_quick(&laura);
    let big = laura.write("respaldo.zip", 48 << 20);
    let info = laura.agent.begin_send(trusted(&andres), vec![big.clone()], None);
    for mib in [8, 20, 34] {
        until("avanza", || info.transferred() > mib * MIB && info.state() == TransferState::Transferring).await;
        andres.agent.server.drop_connections();
    }
    finished(&info).await;
    assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details());
    assert_same(&big, &andres.inbox().join("respaldo.zip"));
    assert_eq!(andres.inbox_names().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn lo_que_se_cancela_no_vuelve_a_llegar() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    make_quick(&laura);
    let big = laura.write("video.mp4", 40 << 20);
    // Varias veces: el corte de los datos y el aviso llegan casi a la vez, y no siempre en el mismo orden.
    for turn in 0..8 {
        let info = laura.agent.begin_send(trusted(&andres), vec![big.clone()], None);
        until("empieza a llegar", || andres.seen().started.get(turn).is_some_and(|t| t.transferred() > 0)).await;
        let incoming = andres.seen().started[turn].clone();
        incoming.cancel.cancel();
        finished(&info).await;
        assert_eq!(info.state(), TransferState::Cancelled, "{:?}", info.details());
    }
    assert!(!laura.seen().states.contains(&TransferState::Reconnecting));
    assert_eq!(andres.seen().started.len(), 8);
    until("no queda nada a medias", || andres.inbox_names().is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelar_durante_un_corte_tambien_vale() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    make_quick(&laura);
    *laura.agent.client.reconnect_delays.lock() = vec![Duration::from_millis(700); 4];
    let info = laura.agent.begin_send(trusted(&andres), vec![laura.write("video.mp4", 40 << 20)], None);
    until("va por la mitad", || info.transferred() > 12 * MIB).await;
    let incoming = andres.seen().started[0].clone();
    andres.agent.server.drop_connections();
    until("Andrés nota el corte", || incoming.state() == TransferState::Reconnecting).await;
    // El aviso no puede llegar. Cuando Laura vuelve y quiere seguir, se le dice que no.
    incoming.cancel.cancel();
    finished(&info).await;
    assert_eq!(info.state(), TransferState::Cancelled, "{:?}", info.details());
    assert_eq!(andres.seen().started.len(), 1);
    until("no queda nada a medias", || andres.inbox_names().is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn si_el_emisor_no_vuelve_se_descarta_lo_recibido() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    make_quick(&laura);
    *laura.agent.client.reconnect_delays.lock() = vec![];
    andres.agent.server.set_park_timeout(Duration::from_secs(1));
    let info = laura.agent.begin_send(trusted(&andres), vec![laura.write("pesado.bin", 40 << 20)], None);
    until("va por la mitad", || info.transferred() > 8 * MIB).await;
    // Se corta la red y Laura no reintenta.
    andres.agent.server.drop_connections();
    until("queda en pausa", || andres.seen().started[0].state() == TransferState::Reconnecting).await;
    until("se da por perdido", || andres.seen().finished.len() == 1).await;
    assert_eq!(andres.seen().finished[0].state(), TransferState::Failed);
    until("se descarta lo recibido", || andres.inbox_names().is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelar_en_pausa_descarta_enseguida() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    make_quick(&laura);
    *laura.agent.client.reconnect_delays.lock() = vec![Duration::from_secs(30)];
    let info = laura.agent.begin_send(trusted(&andres), vec![laura.write("pesado.bin", 40 << 20)], None);
    until("va por la mitad", || info.transferred() > 8 * MIB).await;
    andres.agent.server.drop_connections();
    until("queda en pausa", || andres.seen().started[0].state() == TransferState::Reconnecting).await;
    andres.seen().started[0].cancel.cancel();
    until("termina", || andres.seen().finished.len() == 1).await;
    assert_eq!(andres.seen().finished[0].state(), TransferState::Cancelled);
    until("se descarta lo recibido", || andres.inbox_names().is_empty()).await;
    info.cancel.cancel();
    finished(&info).await;
    assert_eq!(info.state(), TransferState::Cancelled);
}

#[tokio::test(flavor = "multi_thread")]
async fn mandar_lo_mismo_otra_vez_no_hace_copias() {
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    let report = laura.write("informe.pdf", 200_000);
    laura.write("fotos/a.jpg", 50_000);
    laura.write("fotos/b.jpg", 60_000);
    let both = [report.clone(), laura.source().join("fotos")];
    for _ in 0..2 {
        assert_eq!(laura.send(trusted(&andres), &both).await.state(), TransferState::Completed);
        until("Andrés termina", || andres.agent.activity.active().is_empty()).await;
    }
    assert_eq!(andres.inbox_names(), ["fotos", "informe.pdf"]);
    assert_eq!(names_in(&andres.inbox().join("fotos")), ["a.jpg", "b.jpg"]);
    // Lo que se muestra y se abre es lo que hay, no el nombre que se había reservado.
    laura.send(trusted(&andres), &[laura.source().join("fotos")]).await;
    until("Andrés termina", || andres.seen().finished.len() == 3).await;
    let repeated = andres.seen().finished[2].details();
    assert_eq!((repeated.first_name.as_str(), repeated.folder), ("fotos", Some(andres.inbox().join("fotos"))));
    // Con el mismo nombre pero otro contenido, sí se guarda aparte.
    std::fs::write(&report, [7; 1234]).unwrap();
    assert_eq!(laura.send(trusted(&andres), &[report]).await.state(), TransferState::Completed);
    assert_eq!(andres.inbox_names(), ["fotos", "informe (1).pdf", "informe.pdf"]);
}

/// Como si a Andrés se le hubiera ido la luz a mitad de una recepción: el temporal queda en la carpeta.
fn leave_behind(who: &TestAgent, relative: &str) -> std::path::PathBuf {
    let path = who.inbox().join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, [0; 5000]).unwrap();
    // El antivirus de Windows abre un momento lo recién escrito, y parecería que alguien lo está usando.
    #[cfg(windows)]
    while std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::File::options().write(true), 0).open(&path).is_err() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    path
}

#[tokio::test(flavor = "multi_thread")]
async fn lo_que_dejo_un_cierre_brusco_no_estorba() {
    let (laura, mut andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    // El mismo archivo otra vez: llega con su nombre y el resto se va.
    leave_behind(&andres, "video.mp4.k3v9xq2m1a.altoque-part");
    let video = laura.write("video.mp4", 300_000);
    assert_eq!(laura.send(trusted(&andres), &[video]).await.state(), TransferState::Completed);
    assert_eq!(andres.inbox_names(), ["video.mp4"]);
    // Lo que alguien está escribiendo en este momento se respeta.
    let busy = andres.inbox().join("foto.jpg.k3v9xq2m1a.altoque-part");
    let writing = std::fs::File::options().write(true).create_new(true).open(&busy).unwrap();
    altoque_core::transfer::reserve(&writing);
    let photo = laura.write("foto.jpg", 20_000);
    assert_eq!(laura.send(trusted(&andres), &[photo]).await.state(), TransferState::Completed);
    assert_eq!(andres.inbox_names(), ["foto (1).jpg", "foto.jpg.k3v9xq2m1a.altoque-part", "video.mp4"]);
    // Al arrancar se limpia lo abandonado, también dentro de las carpetas. Solo eso.
    let inside = leave_behind(&andres, "Obra/planos/plano.dwg.zz81mq2m1a.altoque-part");
    let theirs = leave_behind(&andres, "Obra/planos/notas.part");
    andres.restart(None).await;
    until("se limpia", || !inside.exists()).await;
    assert!(theirs.exists() && busy.exists());
    drop(writing);
}

/// Un archivo se cierra antes de ponerle su nombre. Si justo entonces empieza a llegar otro, no es algo que quedó a medias.
#[test]
fn empezar_a_recibir_no_se_lleva_lo_que_acaba_de_llegar() {
    const EACH: usize = 60;
    let dir = tempfile::tempdir().unwrap();
    let receive = |path: String| {
        let file = OfferFile { file_id: "1".into(), path, size: 5, modified: None, created: None, mime: None, executable: false };
        let offer =
            Offer { session_id: base32::random_id(), files: vec![file], dirs: None, total_size: 5, message: None, resume: None };
        let policy = ConflictPolicy::Rename;
        let plan = ReceivePlan::build(&offer, dir.path(), policy, Rules::HERE)?;
        let mut file = IncomingFile::create(plan.files[0].clone(), &plan.root, policy, &offer.session_id[..10])?;
        file.write(b"hola!")?;
        file.keep("Laura")
    };
    let lost: Vec<_> = std::thread::scope(|threads| {
        let one_after_another = |who| (0..EACH).filter_map(|i| receive(format!("{who}-{i}.txt")).err()).collect::<Vec<_>>();
        let all: Vec<_> = (0..8).map(|who| threads.spawn(move || one_after_another(who))).collect();
        all.into_iter().flat_map(|one| one.join().unwrap()).collect()
    });
    assert!(lost.is_empty(), "se perdieron {} de {}: {:?}", lost.len(), 8 * EACH, lost[0]);
    assert_eq!(names_in(dir.path()).len(), 8 * EACH);
}
