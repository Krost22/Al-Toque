//! Actualizaciones: una sola descarga para toda la red, y el propio servidor.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use altoque_core::releases::platform;
use altoque_core::security::sha256;
use altoque_core::{Error, codes};
use axum::Router;
use axum::extract::{Path, State};
use axum::routing::get;
use http_body_util::BodyExt;
use serde_json::json;

use crate::comun::*;
use crate::servidor::TestHub;
#[cfg(unix)]
use crate::servidor::cookie;

/// GitHub de mentira: una versión con esos archivos. Cuenta cuántas veces se descargó cada cosa.
struct GitHub {
    url: String,
    downloads: Arc<AtomicUsize>,
}

type Files = Arc<Vec<(String, Vec<u8>)>>;

async fn github(version: &str, files: Vec<(String, Vec<u8>)>, tampered: bool) -> GitHub {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let assets: Vec<_> = files
        .iter()
        .map(|(name, data)| {
            let digest = format!("sha256:{}", hex::encode(sha256(if tampered { b"otra cosa" } else { data })));
            json!({ "name": name, "browser_download_url": format!("{base}/files/{name}"), "size": data.len(), "digest": digest })
        })
        .collect();
    let release = json!({ "tag_name": format!("v{version}"), "assets": assets });
    let downloads = Arc::new(AtomicUsize::new(0));
    let file = async |State((files, count)): State<(Files, Arc<AtomicUsize>)>, Path(name): Path<String>| {
        count.fetch_add(1, Ordering::Relaxed);
        let data = files.iter().find(|(n, _)| *n == name).unwrap().1.clone();
        // En dos partes, para que se note si alguien lee mientras llega.
        let (first, rest) = data.split_at(data.len() / 2);
        let (first, rest) = (bytes::Bytes::copy_from_slice(first), bytes::Bytes::copy_from_slice(rest));
        let parts = futures_util::stream::unfold(Some((Some(first), rest)), async |state| match state? {
            (Some(first), rest) => Some((Ok::<_, std::io::Error>(first), Some((None, rest)))),
            (None, rest) => {
                tokio::time::sleep(Duration::from_millis(400)).await;
                Some((Ok(rest), None))
            }
        });
        axum::body::Body::from_stream(parts)
    };
    let router = Router::new()
        .route("/latest", get(async move || release.to_string()))
        .route("/files/{name}", get(file))
        .with_state((Arc::new(files), downloads.clone()));
    tokio::spawn(async move { axum::serve(listener, router).await });
    GitHub { url: format!("{base}/latest"), downloads }
}

#[tokio::test(flavor = "multi_thread")]
async fn reparte_una_sola_descarga_a_toda_la_red() {
    let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 241) as u8).collect();
    let name = "AlToque-9.0.0-win-x64-full.nupkg";
    let own = "AlToque-Servidor-win-x64.exe";
    let github = github("9.0.0", vec![(name.into(), data.clone()), (own.into(), b"servidor".to_vec())], false).await;
    let hub = TestHub::updating(&github.url, None);
    hub.hub.updates.check(&hub.hub).await;
    let (laura, andres, sofia) = (TestAgent::new("Laura"), TestAgent::new("Andrés"), TestAgent::new("Sofía"));
    hub.join(&laura).await;
    hub.join(&andres).await;
    hub.seen_by(&sofia).await;
    until("saben que hay versión nueva", || hub.view(&laura).unwrap().update.as_deref() == Some("9.0.0")).await;

    let fetch = async |agent: &TestAgent, name: &str| {
        let hub_addr = agent.agent.hub.address(hub.id())?;
        let response = agent.agent.hub.http.get(&hub_addr, &format!("/api/updates/{name}")).await?;
        Ok::<_, Error>(response.into_body().collect().await.map_err(|_| Error::Closed)?.to_bytes())
    };
    // Los dos a la vez, mientras todavía llega de internet; y otra vez, ya guardado.
    let (a, b) = tokio::join!(fetch(&laura, name), fetch(&andres, name));
    assert!(a.unwrap() == data && b.unwrap() == data);
    assert!(fetch(&laura, name).await.unwrap() == data);
    assert_eq!(github.downloads.load(Ordering::Relaxed), 1);
    // Solo a los equipos unidos, y solo lo que se reparte.
    let refused = |result: Result<_, Error>| result.map(|_: bytes::Bytes| ()).unwrap_err().to_code().to_string();
    assert_eq!(refused(fetch(&sofia, name).await), codes::POLICY);
    assert_eq!(refused(fetch(&laura, own).await), codes::GONE);
    assert_eq!(refused(fetch(&laura, "..%2Fequipo.key").await), codes::GONE);
}

#[tokio::test(flavor = "multi_thread")]
async fn lo_que_no_es_lo_publicado_no_se_reparte_ni_se_instala() {
    let exe = tempfile::tempdir().unwrap();
    let exe = exe.path().join("servidor.exe");
    std::fs::write(&exe, "viejo").unwrap();
    let name = "AlToque-9.0.0-linux-x64-portable.tar.gz";
    let github = github("9.0.0", vec![(name.into(), vec![1; 5000]), (own_name(), vec![2; 5000])], true).await;
    let hub = TestHub::updating(&github.url, Some(exe.clone()));
    update_now(&hub).await;
    assert_eq!(std::fs::read_to_string(&exe).unwrap(), "viejo");
    assert!(hub.hub.updates.view().failed);
    let laura = TestAgent::new("Laura");
    hub.join(&laura).await;
    let hub_addr = laura.agent.hub.address(hub.id()).unwrap();
    let body = async {
        let response = laura.agent.hub.http.get(&hub_addr, &format!("/api/updates/{name}")).await.ok()?;
        response.into_body().collect().await.ok()
    };
    assert!(body.await.is_none());
    assert_eq!(std::fs::read_dir(hub.dir().join("datos/actualizaciones")).unwrap().count(), 0);
}

fn own_name() -> String {
    format!("AlToque-Servidor-{}{}", platform(), if cfg!(windows) { ".exe" } else { "" })
}

#[tokio::test(flavor = "multi_thread")]
async fn se_actualiza_solo() {
    let new = std::fs::read(env!("CARGO_BIN_EXE_altoque-servidor")).unwrap();
    let github = github("9.0.0", vec![(own_name(), new.clone())], false).await;
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("altoque-servidor.exe");
    std::fs::write(&exe, "viejo").unwrap();
    let hub = TestHub::updating(&github.url, Some(exe.clone()));
    hub.hub.updates.check(&hub.hub).await;
    let view = hub.hub.updates.view();
    assert_eq!((view.available.as_deref(), view.can_install), (Some("9.0.0"), true));
    update_now(&hub).await;
    tokio::time::timeout(Duration::from_secs(5), hub.hub.restart.notified()).await.expect("pide reiniciarse");
    assert!(std::fs::read(&exe).unwrap() == new);
    assert_eq!(names_in(dir.path()), ["altoque-servidor.anterior.exe", "altoque-servidor.exe"]);
}

/// Lo que hace el botón del panel.
async fn update_now(hub: &TestHub) {
    hub.hub.updates.check(&hub.hub).await;
    hub.hub.updates.install(&hub.hub, || true).await;
}

/// Reiniciarse corta lo que alguien sube o baja con el navegador, y él no cuenta entre los conectados.
#[tokio::test(flavor = "multi_thread")]
async fn la_actualizacion_espera_a_que_no_haya_nada_en_camino() {
    use std::io::{Read, Write};
    const CALM: Duration = Duration::from_secs(2);
    let new = std::fs::read(env!("CARGO_BIN_EXE_altoque-servidor")).unwrap();
    let github = github("9.0.0", vec![(own_name(), new.clone())], false).await;
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("altoque-servidor.exe");
    std::fs::write(&exe, "viejo").unwrap();
    let hub = TestHub::updating(&github.url, Some(exe.clone()));
    let (cookie, store) = (hub.claim().cookie.clone(), hub.store("Videos", false, &[]).await);
    let is_old = || std::fs::read(&exe).unwrap() == b"viejo";

    // Una subida lenta desde el navegador.
    let port = hub.hub.port();
    let mut upload = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        upload,
        "PUT /api/admin/stores/{store}/files/video.mp4 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: {cookie}\r\nx-altoque: 1\r\n\
         Connection: close\r\nContent-Length: 400000\r\n\r\n"
    )
    .unwrap();
    for _ in 0..4 {
        upload.write_all(&[7; 100_000]).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        hub.hub.updates.keep_current(&hub.hub, CALM).await;
        assert!(is_old() && github.downloads.load(Ordering::Relaxed) == 0);
    }
    let mut answer = String::new();
    upload.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");

    // Ya se puede. Pero alguien baja algo mientras llega la versión nueva, tarde lo que tarde: queda lista para la próxima.
    tokio::time::sleep(CALM).await;
    let hub_too = hub.hub.clone();
    let updating = tokio::spawn(async move { hub_too.updates.keep_current(&hub_too, CALM).await });
    until("se descarga", || github.downloads.load(Ordering::Relaxed) == 1).await;
    while !updating.is_finished() {
        hub.hub.traffic.moved();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    updating.await.unwrap();
    let view = hub.hub.updates.view();
    assert_eq!((is_old(), view.can_install, view.busy, view.failed), (true, true, false, false));

    // A la siguiente, con todo quieto, se instala sin descargarla otra vez.
    tokio::time::sleep(CALM).await;
    hub.hub.updates.keep_current(&hub.hub, CALM).await;
    tokio::time::timeout(Duration::from_secs(5), hub.hub.restart.notified()).await.expect("pide reiniciarse");
    assert!(std::fs::read(&exe).unwrap() == new && github.downloads.load(Ordering::Relaxed) == 1);
}

/// Quien pulsa «Instalar ahora» sin saber que hay algo en camino, se entera antes de cortarlo.
#[tokio::test(flavor = "multi_thread")]
async fn instalar_ahora_avisa_si_hay_algo_en_camino() {
    let new = std::fs::read(env!("CARGO_BIN_EXE_altoque-servidor")).unwrap();
    let github = github("9.0.0", vec![(own_name(), new.clone())], false).await;
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("altoque-servidor.exe");
    std::fs::write(&exe, "viejo").unwrap();
    let hub = TestHub::updating(&github.url, Some(exe.clone()));
    let (session, store) = (hub.claim(), hub.store("Videos", false, &["video.mp4"]).await);
    assert_eq!(hub.get(&format!("/api/stores/{store}/raw/video.mp4?download=true")).text(), "video.mp4");
    let refused = session.post("/api/admin/update", &json!({}));
    assert_eq!((refused.status, &refused.json()["error"]), (http::StatusCode::CONFLICT, &json!("inUse")));
    assert!(std::fs::read(&exe).unwrap() == b"viejo");
    assert_eq!(session.post("/api/admin/update", &json!({ "force": true })).status, http::StatusCode::OK);
    assert!(std::fs::read(&exe).unwrap() == new);
}

/// Con el programa de verdad: se cambia por la versión nueva y abre esa, no la que acaba de apartar.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn despues_de_actualizarse_abre_la_nueva() {
    // La «versión nueva» es un guion que anota con qué lo abrieron.
    let new = "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 9.0.0; else echo \"$@\" > \"$0.abierto\"; fi\n";
    let github = github("9.0.0", vec![(own_name(), new.into())], false).await;
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("altoque-servidor");
    std::fs::copy(env!("CARGO_BIN_EXE_altoque-servidor"), &exe).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let arguments =
        ["--datos", dir.path().join("datos").to_str().unwrap(), "--puerto", &port.to_string(), "--solo-aqui"].map(str::to_owned);
    let mut running = std::process::Command::new(&exe)
        .args(&arguments)
        .env("ALTOQUE_VERSIONES", &github.url)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    until("atiende", || std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()).await;

    let browser = TestHub::new();
    let ask = |path: &str, cookie: &str, body: &str| {
        let headers = [("x-altoque", "1"), ("content-type", "application/json"), ("cookie", cookie)];
        browser.request(http::Method::POST, &format!("http://127.0.0.1:{port}{path}"), &headers, body.into())
    };
    // Con «--solo-aqui» hace falta el código, que queda en la carpeta de los datos.
    let code = dir.path().join("datos").join(altoque_server::SETUP_FILE);
    until("deja el código", || code.is_file()).await;
    let code = std::fs::read_to_string(code).unwrap();
    let body = serde_json::json!({ "name": "Oficina", "password": "una clave larga", "code": code });
    let session = cookie(&ask("/api/admin/setup", "", &body.to_string()));
    ask("/api/admin/update", &session, "{}");
    let opened = dir.path().join("altoque-servidor.abierto");
    until("abre la nueva", || std::fs::read_to_string(&opened).is_ok_and(|said| said.trim() == arguments.join(" "))).await;
    assert!(running.wait().unwrap().success());
}
