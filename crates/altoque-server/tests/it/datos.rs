//! Lo que pasa cuando los datos del servidor amanecen dañados: vuelven de su copia y, si no hay, se dice en vez de abrir como si
//! fuera otro servidor.

use std::path::Path;

use altoque_core::hub::api::Membership;
use altoque_server::{Hub, NEW_IDENTITY_FILE, explain};
use http::{Method, StatusCode};

use crate::comun::*;
use crate::servidor::{TestHub, options};

fn ruin(data: &Path, name: &str) {
    for file in [data.join(name), data.join("backup").join(name)] {
        std::fs::write(file, "basura").unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn lo_danado_vuelve_de_su_copia() {
    let mut hub = TestHub::new();
    hub.claim();
    let laura = TestAgent::new("Laura");
    hub.join(&laura).await;
    let (id, data) = (hub.id().to_owned(), hub.dir().join("datos"));
    for how in ["", "\0\0\0\0", "{\"a medias"] {
        hub.hub.shutdown().await;
        ["identity.bin", "servidor.json", "equipos.json", "sesiones.json"]
            .iter()
            .for_each(|name| std::fs::write(data.join(name), how).unwrap());
        hub.restart().await;
        assert_eq!(hub.id(), id);
        assert_eq!(hub.hub.config.read(|c| (c.name.clone(), c.password.is_some())), ("Oficina".into(), true));
        assert_eq!(hub.hub.devices.membership(laura.id()), Membership::Member);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sin_copia_no_abre_como_si_fuera_otro() {
    let mut hub = TestHub::new();
    hub.claim();
    let laura = TestAgent::new("Laura");
    hub.join(&laura).await;
    let (id, data) = (hub.id().to_owned(), hub.dir().join("datos"));
    hub.hub.shutdown().await;
    let refuses = || Hub::new(options(data.clone())).err().expect("no se abre").to_string();

    ruin(&data, "identity.bin");
    let problem = refuses();
    assert!(problem.contains("identity.bin") && problem.contains("altoque-servidor identidad"), "{problem}");
    std::fs::remove_file(data.join("identity.bin")).unwrap();
    std::fs::remove_file(data.join("backup/identity.bin")).unwrap();
    assert!(refuses().contains("identity.bin"));

    // Quien administra decide seguir con otra. Lo demás continúa.
    std::fs::write(data.join(NEW_IDENTITY_FILE), "").unwrap();
    hub.restart().await;
    assert_ne!(hub.id(), id);
    assert_eq!(hub.hub.config.read(|c| c.name.clone()), "Oficina");
    assert!(!data.join(NEW_IDENTITY_FILE).exists());
    let id = hub.id().to_owned();
    hub.restart().await;
    assert_eq!(hub.id(), id);

    hub.hub.shutdown().await;
    ruin(&data, "servidor.json");
    assert!(refuses().contains("servidor.json"), "sin contraseña quedaría a disposición del primero que entre");
    // Las sesiones no valen tanto: se vuelve a entrar y ya.
    std::fs::write(data.join("servidor.json"), "{}").unwrap();
    ruin(&data, "sesiones.json");
    assert!(Hub::new(options(data.clone())).is_ok());
}

/// En vez de quedar apagado sin decirlo, el panel cuenta por qué no se abrió.
#[tokio::test(flavor = "multi_thread")]
async fn el_panel_cuenta_por_que_no_se_abrio() {
    let hub = TestHub::new();
    let port = own_port();
    let telling = tokio::spawn(async move { explain(port, true, "«servidor.json» está dañado <b>").await });
    until("contesta", || std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()).await;
    for path in ["/", "/admin", "/api/hub"] {
        let reply = hub.request(Method::GET, &format!("http://127.0.0.1:{port}{path}"), &[], Vec::new());
        assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(reply.text().contains("«servidor.json» está dañado &lt;b>"), "{}", reply.text());
    }
    telling.abort();
}
