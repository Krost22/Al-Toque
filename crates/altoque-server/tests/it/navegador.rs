//! El panel y los almacenes desde un navegador, y todo lo que no se puede hacer.

use std::io::Read;
use std::net::Ipv4Addr;
use std::time::Duration;

use altoque_core::hub::Rules;
use http::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::comun::until;
use crate::servidor::TestHub;

fn names(page: &Value) -> Vec<&str> {
    page["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn cualquiera_ve_lo_abierto_y_nada_mas() {
    let hub = TestHub::new();
    let open = hub.store("Abierto", false, &["Manual.pdf", "Fotos/a.jpg", "guía.txt", "página.html"]).await;
    let inner = hub.store("Interno", true, &["secreto.txt"]).await;
    let info = hub.get("/api/hub").json();
    assert_eq!(info["stores"].as_array().unwrap().len(), 1);
    assert_eq!(info["stores"][0]["name"], "Abierto");
    assert_eq!(names(&hub.get(&format!("/api/stores/{open}/items")).json()), ["Fotos", "guía.txt", "Manual.pdf", "página.html"]);
    assert_eq!(names(&hub.get(&format!("/api/stores/{open}/items?kind=image")).json()), ["a.jpg"]);

    let raw = hub.get(&format!("/api/stores/{open}/raw/gu%C3%ADa.txt"));
    assert_eq!((raw.status, raw.text()), (StatusCode::OK, "guía.txt".into()));
    // Una página guardada en el almacén se ve como texto: no corre con los permisos del panel.
    let page = hub.get(&format!("/api/stores/{open}/raw/p%C3%A1gina.html"));
    assert!(page.header("content-type").starts_with("text/plain"));
    assert!(page.header("content-security-policy").contains("sandbox"));
    assert_eq!(page.header("x-content-type-options"), "nosniff");
    let download = hub.get(&format!("/api/stores/{open}/raw/Manual.pdf?download=true"));
    assert!(download.header("content-disposition").starts_with("attachment; filename=\"Manual.pdf\""));
    let part =
        hub.request(Method::GET, &hub.url(&format!("/api/stores/{open}/raw/Manual.pdf")), &[("range", "bytes=2-4")], vec![]);
    assert_eq!((part.status, part.text()), (StatusCode::PARTIAL_CONTENT, "nua".into()));

    for path in ["items", "raw/secreto.txt", "raw/secreto.txt?download=true"] {
        assert_eq!(hub.get(&format!("/api/stores/{inner}/{path}")).status, StatusCode::NOT_FOUND, "{path}");
    }
    // Nada de fuera de la carpeta.
    for path in
        ["../Interno/secreto.txt", "..%2FInterno%2Fsecreto.txt", "%2e%2e%2fInterno%2fsecreto.txt", "Fotos%5Ca.jpg", "Fotos"]
    {
        assert_eq!(hub.get(&format!("/api/stores/{open}/raw/{path}")).status, StatusCode::NOT_FOUND, "{path}");
    }
    // Lo de los equipos no se puede desde un navegador, ni nada del panel sin entrar.
    assert_eq!(hub.request(Method::POST, &hub.url("/api/leave"), &[], vec![]).status, StatusCode::FORBIDDEN);
    for path in ["overview", "live", "activity", "activity.csv", "events", "log"] {
        assert_eq!(hub.get(&format!("/api/admin/{path}")).status, StatusCode::UNAUTHORIZED, "{path}");
    }
    let marked = [("x-altoque", "1"), ("content-type", "application/json")];
    let settings = hub.request(Method::POST, &hub.url("/api/admin/settings"), &marked, b"{}".to_vec());
    assert_eq!(settings.status, StatusCode::UNAUTHORIZED);
    // Y se puede cerrar del todo.
    hub.hub.config.update(|c| c.browser_access = false).unwrap();
    assert_eq!(hub.get("/api/hub").json()["error"], "browserOff");
}

// macOS solo trae 127.0.0.1: ahí no hay cómo hacerse pasar por otro equipo.
#[cfg(not(target_os = "macos"))]
#[tokio::test(flavor = "multi_thread")]
async fn la_primera_vez_desde_otro_equipo_hace_falta_el_codigo() {
    let hub = TestHub::new();
    let door = hub.outside().await;
    let (plain, secure) = (format!("http://{door}"), format!("https://{door}"));
    let marked = [("x-altoque", "1"), ("content-type", "application/json")];
    let setup = |base: &str, code: &str| {
        let body = json!({ "name": "Casa", "password": "una clave larga", "code": code });
        hub.request(Method::POST, &format!("{base}/api/admin/setup"), &marked, body.to_string().into_bytes())
    };
    let redirect = hub.request(Method::GET, &format!("{plain}/admin"), &[], vec![]);
    assert_eq!(
        (redirect.status, redirect.header("location")),
        (StatusCode::TEMPORARY_REDIRECT, format!("{secure}/admin").as_str())
    );
    let state = hub.request(Method::GET, &format!("{secure}/api/admin/state"), &[], vec![]).json();
    assert_eq!((state["configured"].as_bool(), state["needsCode"].as_bool()), (Some(false), Some(true)));

    let code = hub.hub.auth.setup_code.clone();
    assert_eq!(setup(&plain, &code).json()["error"], "insecure");
    assert_eq!(setup(&secure, "AAAA-AAAA").json()["error"], "code");
    let done = setup(&secure, &code.to_lowercase());
    assert_eq!(done.status, StatusCode::OK, "{}", done.text());
    assert!(done.header("set-cookie").contains("; Secure") && done.header("set-cookie").contains("HttpOnly"));
    assert_eq!(setup(&secure, &code).json()["error"], "configured");
    // La sesión vale por HTTPS; por HTTP desde la red, no.
    let cookie = crate::servidor::cookie(&done);
    let overview = |base: &str| hub.request(Method::GET, &format!("{base}/api/admin/overview"), &[("cookie", &cookie)], vec![]);
    assert_eq!(overview(&secure).json()["name"], "Casa");
    assert_eq!(overview(&plain).status, StatusCode::UNAUTHORIZED);
}

#[tokio::test(flavor = "multi_thread")]
async fn detras_de_otro_programa_tambien_hace_falta_el_codigo() {
    let hub = TestHub::published();
    let marked = [("x-altoque", "1"), ("content-type", "application/json")];
    let setup = |code: &str| {
        let body = json!({ "name": "Casa", "password": "una clave larga", "code": code });
        hub.request(Method::POST, &hub.url("/api/admin/setup"), &marked, body.to_string().into_bytes())
    };
    assert_eq!(hub.get("/api/admin/state").json()["needsCode"], true);
    assert_eq!(setup("").json()["error"], "code");
    assert_eq!(setup(&hub.hub.auth.setup_code).status, StatusCode::OK);
}

// Desde otro equipo, así que en macOS tampoco.
#[cfg(not(target_os = "macos"))]
#[tokio::test(flavor = "multi_thread")]
async fn probar_muchas_contrasenas_a_la_vez_tampoco_ayuda() {
    let hub = TestHub::new();
    hub.claim();
    let door = hub.outside().await;
    let login = |base: &str, password: &str| {
        let marked = [("x-altoque", "1"), ("content-type", "application/json")];
        let body = json!({ "password": password }).to_string().into_bytes();
        hub.request(Method::POST, &format!("{base}/api/admin/login"), &marked, body)
    };
    let away = format!("https://{door}");
    let said: Vec<_> = std::thread::scope(|all| {
        let tries: Vec<_> = (0..24).map(|_| all.spawn(|| login(&away, "otra cosa").json()["error"].to_string())).collect();
        tries.into_iter().map(|one| one.join().unwrap()).collect()
    });
    // Las cinco de siempre, y a lo sumo la que se estaba comprobando a la vez que la quinta.
    let tried = said.iter().filter(|error| *error == "\"password\"").count();
    assert!((5..=6).contains(&tried) && said.iter().filter(|error| *error == "\"wait\"").count() == 24 - tried, "{said:?}");
    // A quien está en el propio servidor no le afecta.
    assert_eq!(login(&hub.url(""), "una clave larga").status, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn adivinar_la_contrasena_se_vuelve_lento() {
    let hub = TestHub::new();
    let session = hub.claim();
    let marked = [("x-altoque", "1"), ("content-type", "application/json")];
    let login = |password: &str| {
        let body = json!({ "password": password }).to_string().into_bytes();
        hub.request(Method::POST, &hub.url("/api/admin/login"), &marked, body)
    };
    assert_eq!(login("una clave larga").status, StatusCode::OK);
    for _ in 0..5 {
        assert_eq!(login("otra cosa").json()["error"], "password");
    }
    let blocked = login("una clave larga");
    assert_eq!((blocked.status, blocked.json()["error"].as_str().unwrap()), (StatusCode::TOO_MANY_REQUESTS, "wait"));
    // La sesión abierta sigue; cambiar la contraseña cierra todas menos la nueva.
    assert_eq!(session.get("/api/admin/overview").status, StatusCode::OK);
    let out = session.done("/api/admin/logout", &json!({}));
    assert!(out.header("set-cookie").contains("Max-Age=0"));
    assert_eq!(session.get("/api/admin/overview").status, StatusCode::UNAUTHORIZED);
}

#[tokio::test(flavor = "multi_thread")]
async fn otra_pagina_no_puede_usar_la_sesion() {
    let hub = TestHub::new();
    let session = hub.claim();
    let own = format!("http://127.0.0.1:{}", hub.hub.port());
    let post = |headers: &[(&str, &str)]| {
        let mut all = vec![("cookie", session.cookie.as_str()), ("content-type", "application/json")];
        all.extend_from_slice(headers);
        hub.request(Method::POST, &hub.url("/api/admin/settings"), &all, b"{}".to_vec()).status
    };
    assert_eq!(post(&[("x-altoque", "1"), ("origin", &own)]), StatusCode::OK);
    assert_eq!(post(&[("origin", &own)]), StatusCode::FORBIDDEN);
    assert_eq!(post(&[("x-altoque", "1"), ("origin", "https://malo.example")]), StatusCode::FORBIDDEN);
    // Un dominio ajeno que apunta a esta IP.
    let host = |host: &str| hub.request(Method::GET, &hub.url("/api/hub"), &[("host", host)], vec![]).status;
    assert_eq!(host("malo.example:45833"), StatusCode::MISDIRECTED_REQUEST);
    for good in ["localhost:45833", "192.168.1.5:45833", "servidor.local", "[::1]:45833"] {
        assert_eq!(host(good), StatusCode::OK, "{good}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn subir_ordenar_y_borrar_desde_el_panel() {
    let hub = TestHub::new();
    let session = hub.claim();
    let created = session.done("/api/admin/stores", &json!({ "name": "Materiales: 2026/1", "description": "Para todos" })).json();
    let id = created["id"].as_str().unwrap().to_owned();
    let root = hub.root(&id);
    assert_eq!(root.file_name().unwrap(), "Materiales_ 2026_1");

    assert_eq!(session.upload(&id, "Gu%C3%ADas/uno.txt", "modified=1700000000000", b"uno").status, StatusCode::OK);
    assert_eq!(std::fs::read(root.join("Guías/uno.txt")).unwrap(), b"uno");
    let modified = std::fs::metadata(root.join("Guías/uno.txt")).unwrap().modified().unwrap();
    assert_eq!(modified.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis(), 1_700_000_000_000);
    // Repetido: pregunta, reemplaza (guardando lo anterior) o deja los dos.
    assert_eq!(session.upload(&id, "Gu%C3%ADas/uno.txt", "", b"dos").json()["error"], "exists");
    // Quien repite una subida porque se le cortó sabe que ya había llegado, y no se confunde con otro parecido.
    let again = |query: &str, body: &[u8]| session.upload(&id, "Gu%C3%ADas/uno.txt", query, body).json()["detail"].clone();
    assert_eq!(again("modified=1700000000000", b"uno"), "same");
    assert_eq!(again("modified=1700000000000", b"tres"), Value::Null);
    assert_eq!(again("modified=1700000009000", b"uno"), Value::Null);
    let check = json!({ "path": "Guías/uno.txt", "size": 3, "modified": 1_700_000_000_000_u64, "conflict": "ask" });
    let check = session.post(&format!("/api/admin/stores/{id}/check"), &check);
    assert_eq!((check.status, &check.json()["detail"]), (StatusCode::CONFLICT, &json!("same")));
    assert_eq!(session.upload(&id, "Gu%C3%ADas/uno.txt", "conflict=rename", b"dos").json()["name"], "uno (1).txt");
    assert_eq!(session.upload(&id, "Gu%C3%ADas/uno.txt", "conflict=replace", b"tres").status, StatusCode::OK);
    assert_eq!(std::fs::read(root.join("Guías/uno.txt")).unwrap(), b"tres");
    let trash = session.get(&format!("/api/admin/stores/{id}/trash")).json();
    assert_eq!((trash.as_array().unwrap().len(), trash[0]["path"].as_str().unwrap()), (1, "Guías/uno.txt"));
    for bad in ["..%2Ffuera.txt", ".oculto", "CON", "a%5C..%5C..%5Cb.txt"] {
        assert_eq!(session.upload(&id, bad, "", b"x").status, StatusCode::BAD_REQUEST, "{bad}");
    }
    hub.until_files(&id, 2).await;

    // Carpeta nueva, mover y cambiar de nombre. Lo fijado sigue fijado.
    let store = |action: &str| format!("/api/admin/stores/{id}/{action}");
    session.done(&store("folder"), &json!({ "path": "Archivo" }));
    session.done(&store("pin"), &json!({ "paths": ["Guías/uno.txt"], "pinned": true }));
    session.done(&store("move"), &json!({ "paths": ["Guías/uno.txt", "Guías/uno (1).txt"], "to": "Archivo" }));
    session.done(&store("move"), &json!({ "paths": ["Archivo/uno.txt"], "name": "principal.txt" }));
    let inside = session.get(&format!("/api/stores/{id}/items?path=Archivo")).json();
    assert_eq!(names(&inside), ["principal.txt", "uno (1).txt"]);
    assert_eq!(inside["items"][0]["pinned"], true);
    let bad = session.post(&store("move"), &json!({ "paths": ["Archivo"], "to": "Archivo" }));
    assert_eq!(bad.json()["error"], "inside");

    // Borrar, deshacer y vaciar.
    let gone = session.done(&store("delete"), &json!({ "paths": ["Archivo"] })).json();
    assert!(!root.join("Archivo").exists());
    assert_eq!(names(&session.get(&format!("/api/stores/{id}/items")).json()), ["Guías"]);
    session.done(&store(&format!("trash/{}", gone[0]["id"].as_str().unwrap())), &json!({}));
    assert_eq!(std::fs::read(root.join("Archivo/principal.txt")).unwrap(), b"tres");
    assert_eq!(session.call(Method::DELETE, &store("trash"), vec![]).status, StatusCode::OK);
    assert!(session.get(&store("trash")).json().as_array().unwrap().is_empty());

    // Solo ciertos tipos.
    session.done(&format!("/api/admin/stores/{id}"), &json!({ "only": ["image", ".pdf"] }));
    assert_eq!(session.upload(&id, "nota.txt", "", b"x").json()["error"], "kind");
    assert_eq!(session.upload(&id, "plano.pdf", "", b"x").status, StatusCode::OK);
    until("lo demás deja de verse", || hub.hub.stores.find(&id).unwrap().index().files == 1).await;

    // Quitar el almacén no destruye la carpeta: queda apartada.
    assert_eq!(session.call(Method::DELETE, &format!("/api/admin/stores/{id}"), vec![]).status, StatusCode::OK);
    assert!(!root.exists() && hub.hub.stores.all().is_empty());
    assert_eq!(std::fs::read_dir(hub.dir().join("datos/almacenes-quitados")).unwrap().count(), 1);
}

/// Una petición puede llegar a pedazos. Aunque se le diga que no, quien la manda tiene que poder leer por qué y seguir.
#[tokio::test(flavor = "multi_thread")]
async fn decir_que_no_no_corta_la_conexion() {
    let hub = TestHub::new();
    let session = hub.claim();
    let (id, port) = (hub.store("Planos", false, &["a.txt"]).await, hub.hub.port());
    let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
    // Porque ese archivo ya está, o porque no la manda el panel.
    for (sender, refusal) in [("x-altoque", "409"), ("x-otra", "403"), ("x-altoque", "409")] {
        let target = format!("PUT /api/admin/stores/{id}/files/a.txt?conflict=ask HTTP/1.1\r\nhost: localhost:{port}");
        let headers = format!("{sender}: 1\r\ncookie: {}\r\ncontent-length: 3", session.cookie);
        socket.write_all(format!("{target}\r\n{headers}\r\n\r\n").as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        socket.write_all(b"uno").await.unwrap();
        let mut reply = Vec::new();
        while !reply.ends_with(b"}") {
            assert!(socket.read_buf(&mut reply).await.unwrap() > 0, "se cortó: {}", String::from_utf8_lossy(&reply));
        }
        assert!(reply.starts_with(format!("HTTP/1.1 {refusal}").as_bytes()), "{}", String::from_utf8_lossy(&reply));
    }

    // Lo grande se pregunta antes de mandarlo.
    let check =
        |path: &str, size: u64| session.post(&format!("/api/admin/stores/{id}/check"), &json!({ "path": path, "size": size }));
    assert_eq!(check("b.txt", 5).status, StatusCode::OK);
    assert_eq!(check("a.txt", 5).json()["error"], "exists");
    assert_eq!(check("b.txt", 1 << 60).json()["error"], "diskFull");
    assert_eq!(check("../b.txt", 5).status, StatusCode::BAD_REQUEST);
    assert!(!hub.root(&id).join("b.txt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn las_subidas_que_corto_un_apagon_se_limpian() {
    let mut hub = TestHub::new();
    let id = hub.store("Planos", false, &["Obra/a.txt"]).await;
    let left = hub.root(&id).join("Obra/.0a1b2c3d4e5f.altoque-part");
    std::fs::write(&left, b"a medias").unwrap();
    hub.restart().await;
    until("se limpia", || !left.exists()).await;
    hub.until_files(&id, 1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn compartir_una_carpeta_que_ya_existe() {
    let hub = TestHub::new();
    let session = hub.claim();
    let folder = hub.dir().join("Compartida");
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    std::fs::write(folder.join("sub/a.txt"), "a").unwrap();
    let create = |path: &str| session.post("/api/admin/stores", &json!({ "name": "Compartida", "folder": path }));
    // Los datos del servidor (sus claves) nunca se pueden compartir, ni una carpeta que los contenga.
    let data = hub.dir().join("datos");
    for bad in [data.to_str().unwrap(), hub.dir().to_str().unwrap(), data.join("almacenes").to_str().unwrap()] {
        assert_eq!(create(bad).json()["error"], "folderUnsafe", "{bad}");
    }
    // Ni donde poder dejar un archivo sea poder ejecutarlo: la del programa, que se cambia solo, y las del sistema.
    let program = std::env::current_exe().unwrap();
    let system = if cfg!(windows) { std::env::var("SystemRoot").unwrap() + r"\System32" } else { "/usr/bin".into() };
    for bad in [program.parent().unwrap().to_str().unwrap(), &system] {
        assert_eq!(create(bad).json()["error"], "folderUnsafe", "{bad}");
    }
    assert_eq!(create("relativa").json()["error"], "folder");
    let id = create(folder.to_str().unwrap()).json()["id"].as_str().unwrap().to_owned();
    hub.until_files(&id, 1).await;
    // Lo que se copia con el explorador aparece solo.
    std::fs::write(folder.join("b.txt"), "b").unwrap();
    hub.until_files(&id, 2).await;
    assert_eq!(session.call(Method::DELETE, &format!("/api/admin/stores/{id}"), vec![]).status, StatusCode::OK);
    assert!(folder.join("sub/a.txt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn zip_y_miniaturas() {
    let hub = TestHub::new();
    let id = hub.store("Fotos", false, &["Viaje/día 1.txt", "Viaje/día 2.txt", "suelto.txt"]).await;
    let picture = image::RgbImage::from_fn(1200, 800, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 90]));
    picture.save(hub.root(&id).join("foto.png")).unwrap();
    hub.until_files(&id, 4).await;
    let form = [("content-type", "application/x-www-form-urlencoded")];
    let body = "paths=%5B%22Viaje%22%2C%22suelto.txt%22%5D".as_bytes().to_vec();
    let reply = hub.request(Method::POST, &hub.url(&format!("/api/stores/{id}/zip")), &form, body);
    assert!(reply.header("content-disposition").contains("Fotos.zip"));
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(reply.body)).unwrap();
    let mut inside: Vec<_> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
    inside.sort();
    assert_eq!(inside, ["Viaje/día 1.txt", "Viaje/día 2.txt", "suelto.txt"]);
    let mut text = String::new();
    zip.by_name("Viaje/día 2.txt").unwrap().read_to_string(&mut text).unwrap();
    assert_eq!(text, "Viaje/día 2.txt");

    // Dos con el mismo nombre en carpetas distintas: antes el ZIP se quedaba ahí, sin el segundo ni los siguientes.
    let repeated = hub.store("Planos", false, &["a/plano.dwg", "b/plano.dwg", "c/otro.dwg"]).await;
    let body = "paths=%5B%22a%2Fplano.dwg%22%2C%22b%2Fplano.dwg%22%2C%22c%2Fotro.dwg%22%5D".as_bytes().to_vec();
    let reply = hub.request(Method::POST, &hub.url(&format!("/api/stores/{repeated}/zip")), &form, body);
    let zip = zip::ZipArchive::new(std::io::Cursor::new(reply.body)).unwrap();
    let inside: Vec<_> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
    assert_eq!(inside, ["plano.dwg", "plano (2).dwg", "otro.dwg"]);

    let thumb = hub.get(&format!("/api/stores/{id}/thumb/foto.png"));
    assert_eq!((thumb.status, thumb.header("content-type")), (StatusCode::OK, "image/jpeg"));
    let small = image::load_from_memory(&thumb.body).unwrap();
    assert_eq!((small.width(), small.height()), (360, 240));
    assert_eq!(hub.get(&format!("/api/stores/{id}/thumb/suelto.txt")).status, StatusCode::NOT_FOUND);
}

/// El navegador sigue una descarga cortada desde donde quedó. Si mientras tanto cambiaron el archivo, tiene que empezar otra vez.
#[tokio::test(flavor = "multi_thread")]
async fn seguir_una_descarga_no_mezcla_dos_versiones() {
    let hub = TestHub::new();
    let id = hub.store("Fotos", false, &["plano.dwg"]).await;
    let (path, url) = (hub.root(&id).join("plano.dwg"), hub.url(&format!("/api/stores/{id}/raw/plano.dwg?download=true")));
    let first = hub.request(Method::GET, &url, &[], vec![]);
    let since = first.header("last-modified").to_owned();
    let resume = || hub.request(Method::GET, &url, &[("range", "bytes=4-"), ("if-range", &since)], vec![]);
    let rest = resume();
    assert_eq!((rest.status, rest.text().as_str()), (StatusCode::PARTIAL_CONTENT, "o.dwg"));
    std::fs::write(&path, "OTRO.dwgg").unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(10);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
    let whole = resume();
    assert_eq!((whole.status, whole.text().as_str()), (StatusCode::OK, "OTRO.dwgg"));
    assert_eq!(whole.header("content-length"), "9");
}

#[tokio::test(flavor = "multi_thread")]
async fn ajustes_y_reglas_quedan_guardados() {
    let mut hub = TestHub::new();
    let session = hub.claim();
    let rules =
        json!({ "blockedKinds": ["program"], "blockedExtensions": [".ISO", "../x"], "maxBytes": 1000, "membersOnly": true });
    session.done("/api/admin/settings", &json!({ "name": "Taller", "autoAccept": true, "rules": rules }));
    let cookie = session.cookie.clone();
    hub.restart().await;
    let config = hub.hub.config.read(Clone::clone);
    assert_eq!((config.name.as_str(), config.auto_accept, config.password.is_some()), ("Taller", true, true));
    let expected = Rules {
        members_only: true,
        blocked_kinds: vec!["program".into()],
        blocked_extensions: vec!["iso".into()],
        max_bytes: Some(1000),
        ..Rules::default()
    };
    assert_eq!(config.rules, expected);
    // Al reiniciarse (también lo hace para actualizarse) no hay que volver a entrar…
    let overview = |hub: &TestHub| hub.request(Method::GET, &hub.url("/api/admin/overview"), &[("cookie", &cookie)], vec![]);
    assert_eq!(overview(&hub).status, StatusCode::OK);
    // …salvo que mientras tanto se haya olvidado la contraseña.
    hub.hub.config.update(|c| c.password = None).unwrap();
    hub.restart().await;
    assert_eq!(overview(&hub).status, StatusCode::UNAUTHORIZED);
    assert_eq!(std::fs::read_to_string(hub.dir().join("datos/sesiones.json")).unwrap().trim(), "{}");
}

/// En el disco no queda nada con lo que se pueda entrar, y salir del panel vale para siempre.
#[tokio::test(flavor = "multi_thread")]
async fn las_sesiones_se_guardan_sin_la_ficha() {
    let mut hub = TestHub::new();
    let session = hub.claim();
    let cookie = session.cookie.clone();
    let token = cookie.split_once('=').unwrap().1.to_owned();
    let saved = std::fs::read_to_string(hub.dir().join("datos/sesiones.json")).unwrap();
    assert!(saved.len() > 64 && !saved.contains(&token), "{saved}");
    session.done("/api/admin/logout", &json!({}));
    hub.restart().await;
    let overview = hub.request(Method::GET, &hub.url("/api/admin/overview"), &[("cookie", &cookie)], vec![]);
    assert_eq!(overview.status, StatusCode::UNAUTHORIZED);
    // Un archivo dañado no impide abrir el servidor.
    std::fs::write(hub.dir().join("datos/sesiones.json"), "{ esto no es").unwrap();
    hub.restart().await;
}
