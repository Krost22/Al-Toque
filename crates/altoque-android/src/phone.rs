//! El teléfono, visto desde la sesión.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use altoque_core::paths::AppPaths;
use altoque_core::security::visuals;
use altoque_core::storage::{AppSettings, folders};
use altoque_core::text::clean_alias;
use altoque_core::transfer::{Direction, kinds, lent};
use altoque_core::{Agent, AgentOptions, log};
use altoque_session::commands;
use altoque_session::updates::{Installer, Ready, Source, finish};
use altoque_session::{Host, Later, Pick, Session, Sound, Topic, pages, routes};
use http::{Request, Response, header};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::notices::Notices;
use crate::outgoing::{Item, Outgoing};

/// Cómo se llama la única página, para la sesión.
const PAGE: &str = "panel";
/// Android descarta los avisos que cambian muchas veces por segundo.
const PROGRESS: Duration = Duration::from_secs(1);
/// Cuántas personas se ofrecen en el menú «Compartir» de las otras apps.
const TARGETS: usize = 4;

/// Lo que solo puede hacer Java.
pub trait Java: Send + Sync + 'static {
    /// Pide algo a `Core.hear`. `with` es JSON, o un texto a secas si no hace falta más.
    fn ask(&self, what: &str, with: &str);
}

/// Lo que hay que saber para empezar.
#[derive(Debug, Deserialize)]
pub struct Start {
    pub data: PathBuf,
    pub cache: PathBuf,
    /// Las descargas del teléfono, a la vista de las demás apps.
    pub downloads: PathBuf,
    /// Cómo se llama el teléfono en los ajustes de Android.
    pub device: String,
    /// El idioma del sistema: "es-PE".
    pub language: String,
}

/// Lo que va contando la parte de Java.
#[derive(Debug, Deserialize)]
#[serde(tag = "what", rename_all = "camelCase")]
pub enum News {
    /// Si la app está a la vista y si recibe los toques.
    Seen {
        open: bool,
        focused: bool,
    },
    /// Si hay una página cargada a la que avisar.
    Page {
        there: bool,
    },
    Language {
        tag: String,
    },
    /// Lo que se eligió: para enviar, o la foto de perfil.
    Picked {
        items: Vec<Item>,
        #[serde(default)]
        portrait: bool,
    },
    /// Otra app comparte algo. Con `peer`, para esa persona.
    Shared {
        items: Vec<Item>,
        text: Option<String>,
        peer: Option<String>,
    },
}

#[derive(Default)]
struct Working {
    percent: Option<u8>,
    /// Lo último que se le dijo al servicio: si se queda siempre, si hay algo en marcha y cuándo.
    told: Option<(bool, bool, Instant)>,
}

pub struct Phone {
    pub session: Arc<Session>,
    java: Box<dyn Java>,
    cache: PathBuf,
    outgoing: Outgoing,
    notices: Notices,
    language: Mutex<String>,
    /// Quien espera a que la persona elija algo.
    picking: Mutex<Option<oneshot::Sender<Vec<PathBuf>>>>,
    open: AtomicBool,
    focused: AtomicBool,
    has_page: AtomicBool,
    working: Mutex<Working>,
    targets: Mutex<Value>,
}

impl Phone {
    /// Abre los datos y se conecta a la red. Hay que llamarlo dentro del runtime de tokio.
    pub fn start(given: Start, java: impl Java) -> io::Result<Arc<Self>> {
        folders::set_downloads(given.downloads);
        lent::start(given.cache.join("outgoing"));
        let agent = Agent::new(AgentOptions { ipc: false, ..AgentOptions::new(AppPaths::create(given.data, false)?) })?;
        Self::with(agent, &given.device, given.language, given.cache, java)
    }

    /// Lo mismo, con un agente ya preparado.
    pub fn with(agent: Arc<Agent>, device: &str, language: String, cache: PathBuf, java: impl Java) -> io::Result<Arc<Self>> {
        // El nombre del teléfono, hasta que la persona escriba el suyo en la bienvenida.
        if let Some(name) = clean_alias(device).filter(|_| !agent.shared.settings.read(|s| s.welcome_done)) {
            agent.update_settings(|s| s.alias = name);
        }
        let phone = Arc::new(Self {
            session: Session::new(agent),
            java: Box::new(java),
            cache,
            outgoing: Outgoing::default(),
            notices: Notices::default(),
            language: Mutex::new(language),
            picking: Mutex::default(),
            open: AtomicBool::new(false),
            focused: AtomicBool::new(false),
            has_page: AtomicBool::new(false),
            working: Mutex::default(),
            targets: Mutex::default(),
        });
        phone.session.start(Handle(phone.clone()));
        phone.work();
        phone.offer_targets();
        Ok(phone)
    }

    // ── Lo que piden las páginas ────────────────────────────────────────────────

    #[allow(clippy::unit_arg)] // Cada pedido en su línea, devuelva algo o no.
    pub async fn invoke(self: &Arc<Self>, name: &str, given: Value) -> commands::Result<Value> {
        let done = routes!(name, given.clone();
            ready() => Ok(log::write("La interfaz está lista.")),
            close_window() => Ok(self.java.ask("hide", "")),
        );
        match done {
            Some(done) => done,
            None => commands::invoke(&self.session, PAGE, name, given).await,
        }
    }

    /// Una página o lo que muestra. `path` es lo que va después del dominio.
    pub async fn page(&self, path: &str, range: Option<&str>) -> Option<Response<pages::Body>> {
        let mut request = Request::builder().uri(path);
        if let Some(range) = range {
            request = request.header(header::RANGE, range);
        }
        Some(pages::serve(Some(self.session.clone()), request.body(Vec::new()).ok()?).await)
    }

    // ── Lo que cuenta Java ──────────────────────────────────────────────────────

    pub fn tell(self: &Arc<Self>, news: News) {
        match news {
            News::Seen { open, focused } => self.seen(open, focused),
            News::Page { there } => self.has_page.store(there, Ordering::Relaxed),
            News::Language { tag } => {
                *self.language.lock() = tag;
                self.session.touch(Topic::Me);
            }
            News::Picked { items, portrait } => self.picked(items, portrait),
            News::Shared { items, text, peer } => self.shared(items, text, peer),
        }
    }

    fn seen(&self, open: bool, focused: bool) {
        self.focused.store(focused, Ordering::Relaxed);
        let turned = self.open.swap(open, Ordering::Relaxed) != open;
        if !open {
            // La página no siempre alcanza a decirlo antes de que Android la detenga.
            self.session.watch(PAGE, None);
        }
        self.session.panel_changed(turned, open, focused);
        if turned {
            self.notices.refresh(&self.session, open, &*self.java);
        }
    }

    fn picked(&self, items: Vec<Item>, portrait: bool) {
        let (waiting, paths) = (self.picking.lock().take(), self.outgoing.take_in(items));
        let left = match waiting {
            Some(waiting) => waiting.send(paths).err(),
            // Mientras se elegía, Android cerró la app para ahorrar memoria: queda pendiente de a quién. Una foto de perfil no era
            // para nadie: se vuelve a elegir.
            None => (!portrait).then_some(paths),
        };
        if let Some(paths) = left.filter(|paths| !paths.is_empty()) {
            self.session.set_pending(paths);
        }
    }

    fn shared(self: &Arc<Self>, items: Vec<Item>, text: Option<String>, peer: Option<String>) {
        let on = &self.session;
        let (is_text, paths) = (items.is_empty(), self.outgoing.take_in(items));
        // Muchas apps acompañan la foto con un texto suyo que nadie pidió mandar.
        let text = text.filter(|text| is_text && !text.trim().is_empty());
        // Android no dice si esa persona la eligió alguien en el menú «Compartir» o la puso la otra app por su cuenta: queda
        // elegida, y nada sale hasta que la persona lo confirme.
        let peer = peer.filter(|id| on.agent.shared.trust.contains(id));
        // Si no se pudo leer nada de lo que compartió, la app ya lo dijo.
        if text.is_some() || !paths.is_empty() {
            on.hold(paths, text, peer);
        }
        on.host().show_panel("/");
    }

    // ── Lo que se le dice a Android ─────────────────────────────────────────────

    /// El servicio que evita que Android duerma la app: mientras pasan archivos, y siempre si se pidió «Mantener conectado».
    fn work(&self) {
        let on = &self.session;
        let keep = on.settings().keep_connected;
        let mut working = self.working.lock();
        let is_busy = working.percent.is_some();
        if working.told.is_some_and(|(k, b, at)| (k, b) == (keep, is_busy) && (!is_busy || at.elapsed() < PROGRESS)) {
            return;
        }
        working.told = Some((keep, is_busy, Instant::now()));
        let moving = if is_busy { on.agent.activity.active() } else { Vec::new() };
        let (title, text) = match moving.as_slice() {
            [] if is_busy => (on.t("Pasando archivos", "Transferring files").to_owned(), String::new()),
            [] => (
                on.t("Al Toque está conectado", "Al Toque is connected").to_owned(),
                on.t(
                    "Recibes mensajes y archivos aunque cierres la app.",
                    "You get messages and files even with the app closed.",
                )
                .to_owned(),
            ),
            [one] => {
                let (details, sends) = (one.details(), one.direction == Direction::Send);
                let title = if sends { on.t("Enviando a", "Sending to") } else { on.t("Recibiendo de", "Receiving from") };
                let count = format!("{} {}", details.file_count, on.t("archivos", "files"));
                (format!("{title} {}", details.peer_name), if details.file_count > 1 { count } else { details.first_name })
            }
            several => (format!("{} {}", on.t("Envíos en marcha:", "Transfers under way:"), several.len()), String::new()),
        };
        let view = json!({ "keep": keep, "busy": is_busy, "percent": working.percent, "title": title, "text": text });
        self.java.ask("work", &view.to_string());
    }

    /// Las personas que salen al compartir desde otra app: las favoritas y con quienes más se ha hablado últimamente.
    fn offer_targets(&self) {
        let shared = &self.session.agent.shared;
        let mut last: Vec<_> = self.session.agent.chats.summaries().into_iter().map(|s| (s.last.time, s.peer_id)).collect();
        last.sort_by(|a, b| b.cmp(a));
        let mut people = shared.trust.all();
        people.sort_by_key(|p| (!p.favorite, last.iter().position(|(_, id)| *id == p.device_id).unwrap_or(usize::MAX)));
        let view = |p: &altoque_core::storage::TrustedPeer| json!({ "id": p.device_id, "name": p.display_name(), "color": visuals::color_hex(&p.device_id) });
        let targets: Value = people.iter().take(TARGETS).map(view).collect();
        let mut known = self.targets.lock();
        if *known != targets {
            self.java.ask("people", &targets.to_string());
            *known = targets;
        }
    }

    fn run(&self, script: &str) {
        self.java.ask("page", script);
    }

    /// Contesta un pedido de la página.
    pub fn answer(&self, id: i32, result: commands::Result<Value>) {
        let (ok, value) = match result {
            Ok(value) => (true, value),
            Err(problem) => (false, json!(problem)),
        };
        self.run(&format!("window.altoqueAnswer?.({id},{ok},{value})"));
    }
}

/// La sesión tiene a su anfitrión y el anfitrión a la sesión: los dos duran lo que dure la app.
struct Handle(Arc<Phone>);

impl Deref for Handle {
    type Target = Arc<Phone>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Host for Handle {
    fn emit(&self, event: &str, value: Value) {
        if self.has_pages() {
            self.run(&format!("window.altoqueEvent?.({},{value})", json!(event)));
        }
    }
    fn has_pages(&self) -> bool {
        self.has_page.load(Ordering::Relaxed)
    }
    fn is_panel_open(&self) -> bool {
        self.open.load(Ordering::Relaxed)
    }
    fn is_panel_focused(&self) -> bool {
        self.focused.load(Ordering::Relaxed)
    }
    fn show_panel(&self, route: &str) {
        self.emit("go", route.into());
    }

    fn choose<'a>(&'a self, _page: &'a str, title: &'a str, what: Pick) -> Later<'a, Vec<PathBuf>> {
        Box::pin(async move {
            let (answer, chosen) = oneshot::channel();
            // Si había otro diálogo abierto, el que lo esperaba se entera de que no se eligió nada.
            *self.picking.lock() = Some(answer);
            let portrait = what == Pick::Portrait;
            let ask = json!({ "photos": portrait || what == Pick::Photos, "portrait": portrait, "title": title });
            self.java.ask("pick", &ask.to_string());
            chosen.await.unwrap_or_default()
        })
    }
    /// En el teléfono todo se guarda en Descargas.
    fn choose_place<'a>(&'a self, _page: &'a str, _title: &'a str, _start: Option<PathBuf>) -> Later<'a, Option<PathBuf>> {
        Box::pin(async { None })
    }
    fn open(&self, path: &Path) -> io::Result<()> {
        if lent::is_borrowed(path) {
            return Err(io::ErrorKind::NotFound.into());
        }
        if path.is_dir() {
            return self.reveal(path);
        }
        let mime = kinds::guess_mime(&path.to_string_lossy()).unwrap_or("application/octet-stream");
        self.java.ask("open", &json!({ "path": path, "mime": mime }).to_string());
        Ok(())
    }
    fn reveal(&self, path: &Path) -> io::Result<()> {
        let folder = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        self.java.ask("reveal", &folder.to_string_lossy());
        Ok(())
    }
    fn browse(&self, url: &str) -> io::Result<()> {
        self.java.ask("browse", url);
        Ok(())
    }

    fn changed(&self, topics: &BTreeSet<Topic>) {
        let any = |of: &[Topic]| of.iter().any(|topic| topics.contains(topic));
        if any(&[Topic::Corner, Topic::Offers, Topic::Pairing]) && !self.is_panel_open() {
            self.notices.refresh(&self.session, false, &*self.java);
        }
        if any(&[Topic::Transfers, Topic::Pending]) {
            self.outgoing.tidy(&self.session);
        }
        if topics.contains(&Topic::People) {
            self.offer_targets();
        }
    }
    fn settings_changed(&self, before: &AppSettings, after: &AppSettings) {
        if before.keep_connected != after.keep_connected {
            self.work();
        }
    }
    fn progress(&self, percent: Option<u8>) {
        self.working.lock().percent = percent;
        self.work();
    }
    /// Para que salgan en la galería y en las otras apps.
    fn received(&self, files: &[PathBuf]) {
        self.java.ask("received", &json!(files).to_string());
    }
    /// Los avisos de Android ya traen el suyo.
    fn play(&self, _sound: Sound) {}

    fn language(&self) -> Option<String> {
        Some(self.language.lock().clone())
    }
    fn installer(&self) -> Option<Box<dyn Installer>> {
        Some(Box::new(Packages(self.0.clone())))
    }
    fn install(&self, ready: Box<dyn Ready>) {
        finish(ready, None);
    }
    fn restart(&self) {
        self.java.ask("restart", "");
    }
    fn quit(&self) {
        self.java.ask("hide", "");
    }
}

// ── Versiones nuevas ────────────────────────────────────────────────────────────

struct Packages(Arc<Phone>);

impl Packages {
    fn folder(&self) -> PathBuf {
        self.0.cache.join("update")
    }
}

impl Installer for Packages {
    fn prepare(&self, source: Source) -> io::Result<Box<dyn Ready>> {
        let asset = source.asset(&format!("AlToque-{}-android.apk", source.release.version()))?;
        let path = self.folder().join(&asset.name);
        fs::create_dir_all(self.folder())?;
        if !asset.matches(&path) {
            source.save(asset, &path)?;
        }
        Ok(Box::new(Package { phone: self.0.clone(), path }))
    }
    fn tidy(&self) {
        let _ = fs::remove_dir_all(self.folder());
    }
}

struct Package {
    phone: Arc<Phone>,
    path: PathBuf,
}

impl Ready for Package {
    /// Android pregunta antes de cambiar la app y la cierra él. Si la persona dice que no, la versión sigue lista.
    fn install(self: Box<Self>, _reopen: Option<Vec<&str>>) -> io::Result<()> {
        let phone = self.phone.clone();
        phone.java.ask("install", &self.path.to_string_lossy());
        phone.session.updates.keep(&phone.session, self);
        Ok(())
    }
}
