//! La versión personal con un servidor en la red: unirse, ver y descargar de los almacenes, actividad y reglas.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use altoque_core::hub::Rules;
use altoque_core::hub::api::{JoinRequest, Membership, Profile};
use altoque_core::paths::AppPaths;
use altoque_core::security::{FilePermissions, base32};
use altoque_core::transfer::TransferState;
use altoque_core::{Agent, AgentOptions};
use altoque_server::activity::ActivityQuery;
use altoque_server::events::Signal;
use http::StatusCode;
use serde_json::json;

use crate::comun::*;
use crate::servidor::TestHub;

#[tokio::test(flavor = "multi_thread")]
async fn unirse_con_el_mismo_codigo_en_los_dos_lados() {
    let hub = TestHub::new();
    hub.store("Abierto", false, &["a.txt"]).await;
    hub.store("Interno", true, &["b.txt", "c.txt"]).await;
    let laura = TestAgent::new("Laura");
    hub.seen_by(&laura).await;
    let names = |agent: &TestAgent| hub.view(agent).unwrap().stores.into_iter().map(|s| s.name).collect::<Vec<_>>();
    assert_eq!(names(&laura), ["Abierto"]);
    assert_eq!(hub.view(&laura).unwrap().membership, Membership::Guest);

    let code = laura.agent.hub.join(hub.id()).await.unwrap();
    let waiting = hub.hub.devices.list();
    assert_eq!((waiting.len(), waiting[0].name.as_str(), waiting[0].code.as_deref()), (1, "Laura", Some(code.as_str())));
    assert_eq!(hub.view(&laura).unwrap().code, Some(code));
    // Mientras espera no ve nada más que antes.
    assert_eq!(names(&laura), ["Abierto"]);

    hub.hub.devices.accept(None).unwrap();
    until("la aceptaron", || hub.view(&laura).unwrap().membership == Membership::Member).await;
    assert_eq!(names(&laura), ["Abierto", "Interno"]);

    // Un cambio de nombre llega solo.
    laura.agent.update_settings(|s| s.alias = "Laura P.".into());
    until("el servidor ve el nombre nuevo", || hub.hub.devices.name_of(laura.id()).as_deref() == Some("Laura P.")).await;

    // Quien administra la quita: se entera al momento.
    hub.hub.devices.remove(laura.id()).unwrap();
    until("la quitaron", || hub.view(&laura).unwrap().membership == Membership::Guest).await;
    assert_eq!(names(&laura), ["Abierto"]);
}

/// Cada intento de unirse deja calcular un código: probando sin tope se daría con el que ve la persona a la que se suplanta.
#[tokio::test(flavor = "multi_thread")]
async fn no_se_puede_empezar_a_unirse_sin_fin() {
    let hub = TestHub::new();
    let request = || JoinRequest { commit: "00".repeat(32), profile: Profile::default() };
    let begun = (0..100).filter(|_| hub.hub.devices.begin_join(&base32::random_id(), request()).is_some()).count();
    assert_eq!(begun, 60);
}

#[tokio::test(flavor = "multi_thread")]
async fn la_union_sobrevive_a_reiniciar_los_dos_lados() {
    let mut hub = TestHub::new();
    hub.hub.config.update(|c| c.rules = Rules { max_bytes: Some(500), ..Rules::default() }).unwrap();
    let mut laura = TestAgent::new("Laura");
    hub.join(&laura).await;
    until("llegan las reglas", || laura.agent.shared.rules().max_bytes == Some(500)).await;
    // Sin servidor a la vista, las reglas siguen valiendo.
    hub.hub.shutdown().await;
    laura.restart(None).await;
    let view = hub.view(&laura).unwrap();
    assert_eq!((view.membership, view.online), (Membership::Member, false));
    assert_eq!(laura.agent.shared.rules().max_bytes, Some(500));
    // El servidor vuelve con sus datos: la reconoce.
    hub.restart().await;
    hub.seen_by(&laura).await;
    assert!(hub.hub.devices.is_member(laura.id()));
    laura.agent.hub.leave().await;
    until("se fue", || !hub.hub.devices.is_member(laura.id())).await;
    assert!(laura.agent.shared.rules().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn descarga_archivos_y_carpetas_enteras() {
    let hub = TestHub::new();
    let store = hub
        .store("Materiales", false, &["Manual ñandú.pdf", "Fotos/2026/día 1.jpg", "Fotos/2026/día 2.jpg", "Fotos/x.png"])
        .await;
    let big: Vec<u8> = (0..30_000_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(hub.root(&store).join("video.mp4"), &big).unwrap();
    hub.until_files(&store, 5).await;
    let laura = TestAgent::new("Laura");
    hub.seen_by(&laura).await;
    let paths = ["Fotos", "Manual ñandú.pdf", "video.mp4"].map(Into::into).to_vec();
    let info = laura.agent.download(hub.id(), &store, paths);
    finished(&info).await;
    assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details());
    assert_eq!(info.files_done(), 5);
    let inbox = laura.inbox();
    assert_eq!(laura.inbox_names(), ["Fotos", "Manual ñandú.pdf", "video.mp4"]);
    assert_eq!(std::fs::read_to_string(inbox.join("Fotos/2026/día 2.jpg")).unwrap(), "Fotos/2026/día 2.jpg");
    assert!(std::fs::read(inbox.join("video.mp4")).unwrap() == big);
    // El servidor lo anotó, sin confundirlo con un envío entre personas.
    let log = hub.hub.activity.query(&ActivityQuery { show: "store".into(), limit: 10, ..ActivityQuery::default() });
    assert_eq!((log.total, log.items[0].files, log.items[0].store.as_deref()), (1, 5, Some("Materiales")));
}

#[tokio::test(flavor = "multi_thread")]
async fn una_descarga_cortada_sigue_desde_donde_quedo() {
    let hub = TestHub::new();
    let store = hub.store("Videos", false, &[]).await;
    let big: Vec<u8> = (0..60_000_000u32).map(|i| (i % 249) as u8).collect();
    std::fs::write(hub.root(&store).join("video.mp4"), &big).unwrap();
    hub.until_files(&store, 1).await;
    let (proxy, _) = cutting_proxy(hub.hub.port(), 20_000_000, false).await;
    let laura = TestAgent::new("Laura");
    laura.agent.hub.add_manual(hub.id(), std::net::SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, proxy));
    until("ve el servidor", || hub.view(&laura).is_some_and(|v| v.online)).await;
    let info = laura.agent.download(hub.id(), &store, vec!["video.mp4".into()]);
    finished(&info).await;
    assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details());
    assert!(laura.seen().states.contains(&TransferState::Reconnecting));
    assert_eq!(info.transferred(), big.len() as i64);
    assert!(std::fs::read(laura.inbox().join("video.mp4")).unwrap() == big);
    assert_eq!(laura.inbox_names(), ["video.mp4"]);
}

/// Mientras no hay red, quien administra cambia el archivo que se estaba bajando.
#[tokio::test(flavor = "multi_thread")]
async fn lo_que_cambia_a_mitad_de_una_descarga_no_se_mezcla() {
    const BIG: usize = 60_000_000;
    let replaced_by = async |new: Vec<u8>| {
        let hub = TestHub::new();
        let store = hub.store("Planos", false, &["notas.txt"]).await;
        let file = hub.root(&store).join("plano.dwg");
        std::fs::write(&file, vec![b'V'; BIG]).unwrap();
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
        hub.until_files(&store, 2).await;
        let (proxy, no_network) = cutting_proxy(hub.hub.port(), 20_000_000, true).await;
        let laura = TestAgent::new("Laura");
        laura.agent.hub.add_manual(hub.id(), std::net::SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, proxy));
        until("ve el servidor", || hub.view(&laura).is_some_and(|v| v.online)).await;
        let info = laura.agent.download(hub.id(), &store, vec!["plano.dwg".into(), "notas.txt".into()]);
        until("se corta", || info.state() == TransferState::Reconnecting).await;
        let temporary = file.with_extension("nuevo");
        std::fs::write(&temporary, new).unwrap();
        std::fs::rename(&temporary, &file).unwrap();
        no_network.store(false, Relaxed);
        finished(&info).await;
        (laura, info)
    };
    // Corregido, del mismo tamaño: llega entero el nuevo.
    let (laura, info) = replaced_by(vec![b'N'; BIG]).await;
    assert_eq!(
        (info.state(), info.transferred()),
        (TransferState::Completed, info.details().total_bytes),
        "{:?}",
        info.details()
    );
    assert!(std::fs::read(laura.inbox().join("plano.dwg")).unwrap() == vec![b'N'; BIG]);
    // De otro tamaño: no es lo que se eligió. Se cuenta como que falta, y lo demás llega.
    for size in [1000, BIG + 1] {
        let (laura, info) = replaced_by(vec![b'N'; size]).await;
        assert_eq!(laura.inbox_names(), ["notas.txt"]);
        assert_eq!((info.files_done(), info.transferred()), (1, info.details().total_bytes), "{:?}", info.details());
    }
}

/// Una red que lleva al puerto dado y se corta, una sola vez, cuando ya pasaron `limit` bytes de bajada. Con `stays_down` no deja
/// pasar a nadie más hasta que se diga: lo que se haga entre tanto puede tardar lo que haga falta.
async fn cutting_proxy(port: u16, limit: usize, stays_down: bool) -> (u16, Arc<AtomicBool>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let own = listener.local_addr().unwrap().port();
    let (cut, down) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let no_network = down.clone();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            if down.load(Relaxed) {
                continue;
            }
            let (cut, down) = (cut.clone(), down.clone());
            tokio::spawn(async move {
                let server = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                let ((mut cr, mut cw), (mut sr, mut sw)) = (client.into_split(), server.into_split());
                let up = tokio::spawn(async move { tokio::io::copy(&mut cr, &mut sw).await });
                let (mut buffer, mut total) = (vec![0; 1 << 16], 0);
                while let Ok(n @ 1..) = sr.read(&mut buffer).await {
                    total += n;
                    if total > limit && !cut.swap(true, Relaxed) {
                        down.store(stays_down, Relaxed);
                        break;
                    }
                    // Tampoco por las conexiones que ya estaban abiertas.
                    if down.load(Relaxed) || cw.write_all(&buffer[..n]).await.is_err() {
                        break;
                    }
                }
                up.abort();
            });
        }
    });
    (own, no_network)
}

#[tokio::test(flavor = "multi_thread")]
async fn la_actividad_la_cuentan_los_dos_extremos() {
    let hub = TestHub::new();
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    hub.join(&laura).await;
    hub.join(&andres).await;
    pair(&laura, &andres).await;
    let file = laura.write("Contrato.pdf", 5000);
    let info = laura.send(trusted(&andres), &[file]).await;
    assert_eq!(info.state(), TransferState::Completed);
    let all = || hub.hub.activity.query(&ActivityQuery { limit: 10, ..ActivityQuery::default() });
    until("lo cuentan los dos", || all().items.first().is_some_and(|r| r.told_by.len() == 2)).await;
    let page = all();
    let record = &page.items[0];
    assert_eq!((page.total, page.bytes, record.names.as_slice()), (1, 5000, &["Contrato.pdf".to_owned()][..]));
    assert_eq!((record.from.name.as_str(), record.to.name.as_str(), record.result.as_str()), ("Laura", "Andrés", "ok"));
    let search = |q: &str| hub.hub.activity.query(&ActivityQuery { q: q.into(), limit: 10, ..ActivityQuery::default() }).total;
    assert_eq!((search("andres contrato"), search("andres factura")), (1, 0));
    assert!(hub.hub.activity.csv(&ActivityQuery::default()).contains("Laura,Andrés,1,5000,ok,Contrato.pdf"));
    // Desde una fecha, como la pide el panel.
    let session = hub.claim();
    let since = |hours: i64| {
        let at = (chrono::Utc::now() + chrono::Duration::hours(hours)).format("%Y-%m-%dT%H:%M:%S%.3fZ");
        session.get(&format!("/api/admin/activity?since={at}")).json()["total"].clone()
    };
    assert_eq!((since(-1), since(1)), (1.into(), 0.into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn dar_y_quitar_el_permiso_de_administrar_llega_al_equipo() {
    let hub = TestHub::new();
    let laura = TestAgent::new("Laura");
    hub.join(&laura).await;
    let session = hub.claim();
    for admin in [true, false] {
        session.done(&format!("/api/admin/devices/{}", laura.id()), &json!({ "admin": admin }));
        until("se entera", || hub.view(&laura).is_some_and(|v| v.admin == admin)).await;
    }
    let missing = session.post("/api/admin/devices/no-existe", &json!({ "admin": true }));
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn lo_que_paso_sin_servidor_se_cuenta_cuando_vuelve() {
    let mut hub = TestHub::new();
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    hub.join(&laura).await;
    pair(&laura, &andres).await;
    hub.hub.shutdown().await;
    until("nota que no está", || !hub.view(&laura).unwrap().online).await;
    laura.send(trusted(&andres), &[laura.write("mientras.txt", 10)]).await;
    hub.restart().await;
    hub.seen_by(&laura).await;
    until("llega el informe", || !hub.hub.activity.query(&ActivityQuery::default()).items.is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn quien_administra_detiene_un_envio() {
    let hub = TestHub::new();
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    hub.join(&laura).await;
    hub.join(&andres).await;
    pair(&laura, &andres).await;
    *laura.agent.client.chunk_delay.lock() = Duration::from_millis(40);
    let info = laura.agent.begin_send(trusted(&andres), vec![laura.write("video largo.mp4", 60 << 20)], None);
    until("se ve en vivo", || hub.hub.activity.live().iter().any(|l| l.record.transferred > 0)).await;
    let session = hub.hub.activity.live()[0].record.session.clone();
    let devices = hub.hub.activity.stop(&session);
    assert_eq!(devices.len(), 2);
    hub.hub.events.emit(Signal::Stop { session, devices });
    finished(&info).await;
    assert_eq!(info.state(), TransferState::Cancelled);
    assert!(info.details().stopped_by_hub);
    until("queda anotado", || {
        hub.hub
            .activity
            .query(&ActivityQuery { show: "failed".into(), limit: 1, ..Default::default() })
            .items
            .iter()
            .any(|r| r.stopped)
    })
    .await;
    assert!(hub.hub.activity.live().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn las_reglas_se_cumplen_en_los_dos_extremos() {
    let hub = TestHub::new();
    let (laura, andres, sofia) = (TestAgent::new("Laura"), TestAgent::new("Andrés"), TestAgent::new("Sofía"));
    hub.join(&laura).await;
    hub.join(&andres).await;
    pair(&laura, &andres).await;
    pair(&laura, &sofia).await;
    let set = async |rules: Rules| {
        hub.hub.config.update(|c| c.rules = rules).unwrap();
        hub.hub.events.emit(Signal::Hub);
        let expected = hub.hub.rules();
        until("llegan las reglas", || [&laura, &andres].iter().all(|a| a.agent.shared.rules() == expected)).await;
    };
    let send = async |from: &TestAgent, to: &TestAgent, file: &str| {
        let info = from.send(trusted(to), &[from.write(file, 100)]).await;
        (info.state(), info.details().error.map(|e| e.to_string()))
    };
    let refused = (TransferState::Failed, Some("E_RULES".to_owned()));
    let fine = (TransferState::Completed, None);

    set(Rules { blocked_kinds: vec!["program".into()], blocked_extensions: vec!["iso".into()], ..Rules::default() }).await;
    assert_eq!(send(&laura, &andres, "instalar.exe").await, refused);
    assert_eq!(send(&laura, &andres, "disco.ISO").await, refused);
    assert_eq!(send(&laura, &andres, "notas.txt").await, fine);
    // Sofía no está unida y no conoce la regla: la hace cumplir quien recibe.
    assert_eq!(send(&sofia, &laura, "virus.exe").await, refused);
    assert_eq!(laura.inbox_names(), Vec::<String>::new());

    set(Rules { members_only: true, ..Rules::default() }).await;
    assert_eq!(send(&laura, &andres, "entre-unidos.txt").await, fine);
    assert_eq!(send(&laura, &sofia, "afuera.txt").await, refused);
    assert_eq!(send(&sofia, &laura, "de-afuera.txt").await, refused);

    set(Rules::default()).await;
    assert_eq!(send(&laura, &sofia, "libre.txt").await, fine);
}

#[tokio::test(flavor = "multi_thread")]
async fn se_encuentran_solos_en_la_red() {
    let port = rand::random_range(20_000..45_000);
    let hub = TestHub::with(Some(port));
    let dir = tempfile::tempdir().unwrap();
    let agent = Agent::new(AgentOptions {
        protector: Arc::new(FilePermissions),
        ipc: false,
        discovery_port: Some(port),
        ..AgentOptions::new(AppPaths::create(dir.path(), false).unwrap())
    })
    .unwrap();
    agent.start();
    until("aparece solo", || agent.hub.views().iter().any(|h| h.id == hub.id() && h.online && h.name == "Al Toque")).await;
    // Y también escribiendo su dirección, si la red bloquea los anuncios.
    let target = Agent::target_for_address(&format!("127.0.0.1:{}", hub.hub.port())).await.unwrap();
    assert_eq!(agent.probe(&target).await.unwrap(), (hub.id().to_owned(), true));
    agent.shutdown().await;
}

/// Con la dirección sola, sin puerto: ahí puede haber una persona, un servidor o los dos.
#[tokio::test(flavor = "multi_thread")]
async fn por_la_direccion_se_llega_a_una_persona_o_a_un_servidor() {
    let hub = TestHub::new();
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::with("Andrés", false, true));
    let look = async |person: u16, server: u16| {
        let target = Agent::target_for_address(&format!("127.0.0.1:{person}")).await.unwrap();
        let found = laura.agent.probe_both(target, server).await;
        found.map(|(target, id, is_hub)| (target.addr.port(), id, is_hub))
    };
    let listen = || std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = |of: &std::net::TcpListener| of.local_addr().unwrap().port();
    let nobody = port(&listen());
    let server = (hub.hub.port(), hub.id().to_owned(), true);
    assert_eq!(look(nobody, server.0).await.unwrap(), server);
    // Donde no contesta nadie, pero tampoco se rechaza la llamada, no se espera a que se agote.
    let (silent, started) = (listen(), std::time::Instant::now());
    assert_eq!(look(port(&silent), server.0).await.unwrap(), server);
    assert!(started.elapsed() < Duration::from_secs(4));
    let person = (andres.addr().port(), andres.id().to_owned(), false);
    assert_eq!(look(person.0, server.0).await.unwrap(), person);
    assert_eq!(look(person.0, nobody).await.unwrap(), person);
    assert!(look(nobody, nobody).await.is_err());
}
