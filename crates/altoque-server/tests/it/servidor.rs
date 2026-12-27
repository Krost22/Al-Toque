//! Un servidor con una carpeta temporal, y lo que haría un navegador con él.

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;

use altoque_core::discovery::network;
use altoque_core::hub::HubView;
use altoque_core::hub::api::Membership;
use altoque_core::paths::AppPaths;
use altoque_core::security::FilePermissions;
use altoque_server::config::StoreConfig;
use altoque_server::{Hub, Options};
use http::{HeaderMap, Method, StatusCode, header};
use serde_json::Value;
use tempfile::TempDir;
use tokio::net::{TcpListener, TcpSocket};

use crate::comun::{TestAgent, until};

pub struct TestHub {
    dir: TempDir,
    pub hub: Arc<Hub>,
    browser: ureq::Agent,
}

pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.text()))
    }

    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default()
    }
}

impl TestHub {
    pub fn new() -> Self {
        Self::with(None)
    }

    pub fn with(discovery_port: Option<u16>) -> Self {
        Self::open(|options| options.discovery_port = discovery_port)
    }

    /// Como con «--solo-aqui»: solo lo llaman desde este equipo, pero puede ser otro programa que lo publica en la red.
    pub fn published() -> Self {
        Self::open(|options| options.local_only = true)
    }

    /// Consulta las versiones en esa dirección y, si se da, reemplaza ese programa al actualizarse.
    pub fn updating(releases: &str, exe: Option<PathBuf>) -> Self {
        Self::open(|options| (options.releases, options.exe) = (releases.into(), exe))
    }

    fn open(change: impl FnOnce(&mut Options)) -> Self {
        network::stay_here();
        if std::env::var_os("ALTOQUE_REGISTRO").is_some() {
            altoque_core::log::set_echo(|line| eprintln!("{line}"));
        }
        let dir = tempfile::Builder::new().prefix("altoque-test-").tempdir().unwrap();
        let hub = open(dir.path().join("datos"), change);
        let browser = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .disable_verification(true)
                    .unversioned_rustls_crypto_provider(altoque_core::protocol::tls::provider())
                    .build(),
            )
            .build();
        Self { dir, hub, browser: browser.into() }
    }

    /// Lo cierra y lo vuelve a abrir con sus datos.
    pub async fn restart(&mut self) {
        self.hub.shutdown().await;
        self.hub = open(self.dir.path().join("datos"), |_| {});
    }

    pub fn dir(&self) -> PathBuf {
        self.dir.path().to_owned()
    }

    pub fn id(&self) -> &str {
        &self.hub.identity.device_id
    }

    // ── Almacenes ───────────────────────────────────────────────────────────────

    /// Un almacén con esos archivos. El contenido de cada uno es su propia ruta.
    pub async fn store(&self, name: &str, members_only: bool, files: &[&str]) -> String {
        let id = altoque_core::security::base32::random_id()[..10].to_owned();
        let root = self.hub.stores.dir.join(name);
        std::fs::create_dir_all(&root).unwrap();
        for file in files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file).unwrap();
        }
        let config =
            StoreConfig { id: id.clone(), name: name.into(), folder: name.into(), members_only, ..StoreConfig::default() };
        self.hub.change_stores(|stores| stores.push(config)).unwrap();
        self.until_files(&id, files.len()).await;
        id
    }

    pub fn root(&self, store: &str) -> PathBuf {
        self.hub.stores.find(store).unwrap().root.clone()
    }

    /// Con el tamaño que tienen: uno grande se ve desde que empieza a escribirse.
    pub async fn until_files(&self, store: &str, count: usize) {
        let store = self.hub.stores.find(store).unwrap();
        let size = |path: &str| std::fs::metadata(store.root.join(path)).map_or(-1, |m| m.len() as i64);
        let sees_all = || {
            let index = store.index();
            index.files == count && index.entries.iter().all(|(path, e)| e.dir || e.size == size(path))
        };
        until("el almacén ve sus archivos", sees_all).await;
    }

    // ── Equipos ─────────────────────────────────────────────────────────────────

    pub fn view(&self, agent: &TestAgent) -> Option<HubView> {
        agent.agent.hub.views().into_iter().find(|h| h.id == self.id())
    }

    pub async fn seen_by(&self, agent: &TestAgent) {
        let addr = std::net::SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.hub.port());
        agent.agent.hub.add_manual(self.id(), addr);
        until("ve el servidor", || self.view(agent).is_some_and(|v| v.online)).await;
    }

    pub async fn join(&self, agent: &TestAgent) {
        self.seen_by(agent).await;
        agent.agent.hub.join(self.id()).await.unwrap();
        self.hub.devices.accept(Some(agent.id())).unwrap();
        until("quedó unido", || self.view(agent).is_some_and(|v| v.membership == Membership::Member)).await;
    }

    // ── Navegador ───────────────────────────────────────────────────────────────

    /// Una puerta al servidor por la que todo parece venir de otro equipo: reenvía desde 127.0.0.2, sin salir de este. En
    /// macOS esa dirección no existe.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub async fn outside(&self) -> String {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let (door, hub) = (listener.local_addr().unwrap(), self.hub.port());
        tokio::spawn(async move {
            while let Ok((mut visitor, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let socket = TcpSocket::new_v4().unwrap();
                    socket.bind((Ipv4Addr::new(127, 0, 0, 2), 0).into()).unwrap();
                    let mut inside = socket.connect((Ipv4Addr::LOCALHOST, hub).into()).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut visitor, &mut inside).await;
                });
            }
        });
        door.to_string()
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.hub.port())
    }

    pub fn request(&self, method: Method, url: &str, headers: &[(&str, &str)], body: Vec<u8>) -> Reply {
        let mut request = http::Request::builder().method(method).uri(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        tokio::task::block_in_place(|| {
            let response = self.browser.run(request.body(body).unwrap()).unwrap();
            let (parts, mut body) = response.into_parts();
            let body = body.with_config().limit(1 << 30).read_to_vec().unwrap();
            Reply { status: parts.status, headers: parts.headers, body }
        })
    }

    pub fn get(&self, path: &str) -> Reply {
        self.request(Method::GET, &self.url(path), &[], Vec::new())
    }

    /// Configura el servidor desde el propio equipo. Devuelve la sesión de quien administra.
    pub fn claim(&self) -> Session<'_> {
        let json = br#"{"name":"Oficina","password":"una clave larga"}"#;
        let headers = [("x-altoque", "1"), ("content-type", "application/json")];
        let reply = self.request(Method::POST, &self.url("/api/admin/setup"), &headers, json.to_vec());
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
        Session { hub: self, cookie: cookie(&reply) }
    }
}

pub fn cookie(reply: &Reply) -> String {
    reply.header(header::SET_COOKIE.as_str()).split(';').next().unwrap().to_owned()
}

/// Un navegador con la sesión abierta.
pub struct Session<'a> {
    pub hub: &'a TestHub,
    pub cookie: String,
}

impl Session<'_> {
    pub fn call(&self, method: Method, path: &str, body: Vec<u8>) -> Reply {
        let headers = [("x-altoque", "1"), ("cookie", self.cookie.as_str()), ("content-type", "application/json")];
        self.hub.request(method, &self.hub.url(path), &headers, body)
    }

    pub fn get(&self, path: &str) -> Reply {
        self.call(Method::GET, path, Vec::new())
    }

    pub fn post(&self, path: &str, body: &Value) -> Reply {
        self.call(Method::POST, path, body.to_string().into_bytes())
    }

    /// Como `post`, y exige que salga bien.
    pub fn done(&self, path: &str, body: &Value) -> Reply {
        let reply = self.post(path, body);
        assert_eq!(reply.status, StatusCode::OK, "{path}: {}", reply.text());
        reply
    }

    pub fn upload(&self, store: &str, path: &str, query: &str, body: &[u8]) -> Reply {
        self.call(Method::PUT, &format!("/api/admin/stores/{store}/files/{path}?{query}"), body.to_vec())
    }
}

pub fn options(data: PathBuf) -> Options {
    Options {
        protector: Arc::new(FilePermissions),
        port: 0,
        discovery_port: None,
        // Ninguna prueba consulta internet.
        releases: "http://127.0.0.1:9/".into(),
        ..Options::new(AppPaths::create(data, false).unwrap())
    }
}

fn open(data: PathBuf, change: impl FnOnce(&mut Options)) -> Arc<Hub> {
    let mut options = options(data);
    change(&mut options);
    let hub = Hub::new(options).unwrap();
    hub.start().unwrap();
    hub
}
