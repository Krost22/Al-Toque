//! Las versiones nuevas: se buscan cada tanto, se descargan solas y se instalan al reiniciar o al salir.
//!
//! Hay dos clases de copias. La que puso el instalador la cambia Velopack; la que alguien descomprimió (la carpeta portable,
//! o la .app de macOS) cambia sus propios archivos. Las dos bajan el paquete del servidor de la red si ya lo tiene, y si no
//! de GitHub: en ambos casos se comprueba que sea el publicado.

mod portable;
mod source;

use std::ffi::OsStr;
use std::io;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use altoque_core::hub::api::Membership;
use altoque_core::releases::{self, Release, Releases};
use altoque_core::{info, log, security};
use parking_lot::Mutex;
use serde::Serialize;
use velopack::locator::VelopackLocatorConfig;
use velopack::sources::NoneSource;
use velopack::{UpdateCheck, UpdateManager, VelopackApp, VelopackAsset};

use crate::app::App;
use crate::state::Topic;
use crate::system;
use crate::windows::is_rehearsal;
use portable::Portable;
use source::Source;

const FIRST_CHECK: Duration = Duration::from_secs(90);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
/// Sin internet, o con GitHub saturado por tantos equipos de una misma red, se prueba antes.
const RETRY_EVERY: Duration = Duration::from_secs(45 * 60);
/// Cada cuánto se mira si ya toca: así un equipo que estuvo suspendido no espera seis horas más.
const LOOK_EVERY: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Step {
    #[default]
    Idle,
    Checking,
    Current,
    Available,
    Downloading,
    Ready,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateView {
    state: Step,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    /// Cuánto va de la descarga, de 0 a 100.
    percent: u8,
    /// Esta copia no se puede cambiar sola: el botón abre la página de descargas.
    by_hand: bool,
    /// Se acaba de estrenar esta versión y la persona todavía no lo vio.
    just_updated: bool,
}

/// Cómo se cambia esta copia por una más nueva.
enum Way {
    Installer,
    Folder(Portable),
}

impl Way {
    fn detect() -> Option<Self> {
        if UpdateManager::new(NoneSource {}, None, own_locator()).is_ok() {
            return Some(Self::Installer);
        }
        Portable::detect().map(Self::Folder)
    }
}

/// Una versión descargada y comprobada que falta poner en su lugar.
enum Ready {
    Installer(UpdateManager, Box<VelopackAsset>),
    Folder(Portable),
}

impl Ready {
    /// Con la app a punto de cerrarse. `reopen` trae los argumentos con que se vuelve a abrir, si hay que hacerlo.
    fn install(self, reopen: Option<Vec<&str>>) -> io::Result<()> {
        match self {
            Self::Installer(manager, asset) => {
                // Espera a que este programa termine y recién entonces cambia los archivos.
                let (restart, arguments) = (reopen.is_some(), reopen.unwrap_or_default());
                // Al salir no hace falta mostrar cómo avanza.
                let silent = !restart || is_rehearsal();
                manager.wait_exit_then_apply_updates(*asset, silent, restart, arguments).map_err(io::Error::other)
            }
            Self::Folder(portable) => {
                let done = portable.install();
                // Si no se pudo, se vuelve a abrir la que había.
                reopen.map_or(Ok(()), |arguments| portable.reopen(arguments)).and(done)
            }
        }
    }
}

#[derive(Default)]
struct State {
    step: Step,
    percent: u8,
    release: Option<Release>,
    ready: Option<Ready>,
    checked: Option<SystemTime>,
    just_updated: bool,
}

#[derive(Default)]
pub struct Updates {
    releases: Releases,
    way: OnceLock<Option<Way>>,
    state: Mutex<State>,
    /// Buscar y descargar, de a uno.
    working: tokio::sync::Mutex<()>,
}

impl Updates {
    pub fn start(&self, app: &Arc<App>) {
        self.welcome(app);
        let app = app.clone();
        app.clone().spawn(async move {
            tokio::time::sleep(FIRST_CHECK).await;
            if let Some(Way::Folder(portable)) = app.updates.way() {
                portable.tidy();
            }
            loop {
                if app.updates.is_due() {
                    app.updates.look(&app).await;
                }
                tokio::time::sleep(LOOK_EVERY).await;
            }
        });
    }

    /// La primera vez que corre una versión nueva, se cuenta en el panel.
    fn welcome(&self, app: &Arc<App>) {
        let last = app.agent.shared.settings.read(|s| s.last_version.clone());
        if last.as_deref() == Some(info::VERSION) {
            return;
        }
        app.agent.shared.update_settings(|s| s.last_version = Some(info::VERSION.into()));
        self.state.lock().just_updated = last.is_some_and(|last| releases::is_newer(info::VERSION, &last));
    }

    /// La persona ya leyó que se actualizó.
    pub fn seen(&self, app: &App) {
        self.state.lock().just_updated = false;
        app.touch(Topic::Update);
    }

    fn way(&self) -> Option<&Way> {
        self.way.get_or_init(Way::detect).as_ref()
    }

    fn is_due(&self) -> bool {
        let state = self.state.lock();
        let wait = if state.step == Step::Failed { RETRY_EVERY } else { CHECK_EVERY };
        state.ready.is_none() && state.checked.is_none_or(|at| at.elapsed().is_ok_and(|passed| passed >= wait))
    }

    pub fn ready_version(&self) -> Option<String> {
        let state = self.state.lock();
        state.release.as_ref().filter(|_| state.ready.is_some()).map(|r| r.version().to_owned())
    }

    pub fn view(&self) -> UpdateView {
        let by_hand = self.way().is_none();
        let state = self.state.lock();
        UpdateView {
            state: state.step,
            version: state.release.as_ref().map(|r| r.version().to_owned()),
            percent: state.percent,
            by_hand,
            just_updated: state.just_updated,
        }
    }

    fn set(&self, app: &App, step: Step) {
        let mut state = self.state.lock();
        (state.step, state.percent) = (step, 0);
        drop(state);
        app.touch(Topic::Update);
    }

    fn progress(&self, app: &App, percent: u8) {
        if std::mem::replace(&mut self.state.lock().percent, percent) != percent {
            app.touch(Topic::Update);
        }
    }

    // ── Buscar ──────────────────────────────────────────────────────────────────

    /// Busca ahora. No hace nada si ya se está buscando o si hay una versión lista.
    pub fn check(&self, app: &Arc<App>) {
        let app = app.clone();
        app.clone().spawn(async move { app.updates.look(&app).await });
    }

    /// El servidor de la red reparte una versión que este equipo no tiene: no hace falta esperar a la próxima vuelta. Cada
    /// equipo espera un rato distinto, para no preguntarle todos a la vez a GitHub.
    pub fn hub_changed(&self, app: &Arc<App>) {
        let offered = app.agent.hub.views().into_iter().filter(|h| h.membership == Membership::Member).find_map(|h| h.update);
        let Some(offered) = offered.filter(|v| releases::is_newer(v, info::VERSION)) else { return };
        {
            let mut state = self.state.lock();
            if state.release.as_ref().is_some_and(|r| !releases::is_newer(&offered, r.version())) {
                return;
            }
            // Una vez por versión, aunque el servidor avise de otras cosas.
            state.release = Some(Release::named(&offered));
        }
        let wait = Duration::from_secs(u64::from(security::random_bytes::<1>()[0]) * 2);
        let app = app.clone();
        app.clone().spawn(async move {
            tokio::time::sleep(wait).await;
            app.updates.look(&app).await;
        });
    }

    async fn look(&self, app: &Arc<App>) {
        let Ok(_working) = self.working.try_lock() else { return };
        if self.state.lock().ready.is_some() {
            return;
        }
        if self.find(app).await && self.way().is_some() && app.settings().auto_update {
            let _ = self.fetch(app).await;
        }
    }

    /// Pregunta cuál es la última versión publicada. Verdadero si es más nueva que esta.
    async fn find(&self, app: &Arc<App>) -> bool {
        self.set(app, Step::Checking);
        let releases = self.releases.clone();
        let found = in_background(move || releases.latest()).await;
        self.state.lock().checked = Some(SystemTime::now());
        let step = match found {
            Ok(release) => {
                let newer = release.filter(|r| r.is_newer_than(info::VERSION));
                let step = if newer.is_some() { Step::Available } else { Step::Current };
                self.state.lock().release = newer;
                step
            }
            Err(error) => {
                log::write(format!("No se pudo buscar una versión nueva: {error}"));
                Step::Failed
            }
        };
        self.set(app, step);
        step == Step::Available
    }

    /// Descarga la versión encontrada y la deja lista. Si algo falla, sigue disponible para intentarlo de nuevo.
    async fn fetch(&self, app: &Arc<App>) -> io::Result<()> {
        let Some(release) = self.state.lock().release.clone() else { return Ok(()) };
        self.set(app, Step::Downloading);
        let (version, telling) = (release.version().to_owned(), app.clone());
        let source = Source {
            agent: app.agent.clone(),
            releases: self.releases.clone(),
            release,
            progress: Arc::new(move |percent| telling.updates.progress(&telling, percent)),
        };
        let preparing = app.clone();
        let prepared = in_background(move || match preparing.updates.way() {
            Some(Way::Installer) => prepare_installer(source),
            Some(Way::Folder(portable)) => prepare_folder(&source, portable),
            None => Err(io::ErrorKind::Unsupported.into()),
        });
        match prepared.await {
            Ok(ready) => {
                log::write(format!("La versión {version} está lista para instalarse."));
                self.state.lock().ready = Some(ready);
                self.set(app, Step::Ready);
                Ok(())
            }
            Err(error) => {
                log::write(format!("No se pudo descargar la versión {version}: {error}"));
                self.set(app, Step::Available);
                Err(error)
            }
        }
    }

    // ── Instalar ────────────────────────────────────────────────────────────────

    /// Lo que hace el botón: si falta descargarla, la descarga; después cierra la app, la cambia y la vuelve a abrir. Si
    /// mientras tanto empezó un envío, queda lista y no se corta nada.
    pub async fn install(&self, app: &Arc<App>) -> io::Result<()> {
        if self.way().is_none() {
            return system::open(OsStr::new(releases::PAGE));
        }
        if self.state.lock().ready.is_none() {
            let _working = self.working.lock().await;
            // Se pregunta otra vez: lo que se sabía puede ser de hace horas.
            if self.state.lock().ready.is_none() && self.find(app).await {
                self.fetch(app).await?;
            }
            if app.is_busy() {
                return Ok(());
            }
        }
        let Some(ready) = self.state.lock().ready.take() else { return Ok(()) };
        let hidden = !app.is_panel_open();
        app.close(Some(Box::new(move || {
            let arguments = if hidden { vec!["--background"] } else { vec![] };
            finish(ready, Some(arguments));
        })));
        Ok(())
    }

    /// Al salir con una versión lista, se instala sin volver a abrir la app.
    pub fn install_on_exit(&self) {
        if let Some(ready) = self.state.lock().ready.take() {
            finish(ready, None);
        }
    }
}

fn finish(ready: Ready, reopen: Option<Vec<&str>>) {
    if let Err(error) = ready.install(reopen) {
        log::write(format!("No se pudo instalar la versión nueva: {error}"));
    }
}

fn prepare_installer(source: Source) -> io::Result<Ready> {
    let manager = UpdateManager::new(source, None, own_locator()).map_err(io::Error::other)?;
    let UpdateCheck::UpdateAvailable(update) = manager.check_for_updates().map_err(io::Error::other)? else {
        return Err(io::Error::other("no trae un instalador más nuevo para este sistema"));
    };
    manager.download_updates(&update, None).map_err(io::Error::other)?;
    Ok(Ready::Installer(manager, Box::new(update.TargetFullRelease)))
}

fn prepare_folder(source: &Source, portable: &Portable) -> io::Result<Ready> {
    let version = source.release.version();
    let asset = source.release.asset(&portable::package_name(version));
    let asset = asset.ok_or_else(|| io::Error::other("no trae un paquete para este sistema"))?;
    portable.prepare(version, |target| source.save(asset, target))?;
    Ok(Ready::Folder(portable.clone()))
}

async fn in_background<T: Send + 'static>(work: impl FnOnce() -> io::Result<T> + Send + 'static) -> io::Result<T> {
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|error| Err(io::Error::other(error)))
}

// ── Al arrancar ─────────────────────────────────────────────────────────────────

/// Lo primero de todo: el instalador llama al programa para avisarle que lo acaba de poner o que lo va a quitar, y en esos
/// casos no se vuelve de aquí. Devuelve si se acaba de abrir después de una actualización.
pub fn answer_installer() -> bool {
    let mut updated = false;
    {
        // Nunca instalar aquí: también se pasa por este punto con cada clic derecho, con la app abierta y trabajando.
        let mut installer = VelopackApp::build().set_auto_apply_on_startup(false).on_restarted(|_| updated = true);
        if let Some(locator) = own_locator() {
            installer = installer.set_locator(locator);
        }
        #[cfg(windows)]
        {
            installer = installer.on_before_uninstall_fast_callback(|_| system::uninstalled());
        }
        installer.run();
    }
    updated
}

/// Si la PC se apagó con una versión lista, se instala antes de abrir. Verdadero si ya se encargó y hay que salir.
pub fn finish_pending(just_updated: bool, arguments: Vec<&str>) -> bool {
    // Se acaba de intentar: si aún queda algo pendiente es que no se pudo, y hay que abrir igual.
    if just_updated {
        return false;
    }
    let ready = match Way::detect() {
        Some(Way::Installer) => UpdateManager::new(NoneSource {}, None, own_locator())
            .ok()
            .and_then(|manager| manager.get_update_pending_restart().map(|asset| Ready::Installer(manager, Box::new(asset)))),
        Some(Way::Folder(portable)) => portable.is_waiting().then_some(Ready::Folder(portable)),
        None => None,
    };
    let result = match ready {
        None => return false,
        // Si no se puede cambiar, se sigue abriendo esta misma.
        Some(Ready::Folder(portable)) => portable.install().and_then(|()| portable.reopen(arguments)),
        Some(installer) => installer.install(Some(arguments)),
    };
    result.inspect_err(|error| log::write(format!("Quedó una versión sin instalar: {error}"))).is_ok()
}

/// Velopack guarda los paquetes de un AppImage en `/var/tmp`, donde cualquier otro usuario del equipo podría dejar uno
/// suyo: aquí van a la carpeta de la persona. En los demás sistemas encuentra solo lo que necesita.
fn own_locator() -> Option<VelopackLocatorConfig> {
    #[cfg(target_os = "linux")]
    {
        let image = std::env::var_os("APPIMAGE").map(std::path::PathBuf::from).filter(|p| p.is_file())?;
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        Some(VelopackLocatorConfig {
            RootAppDir: image,
            UpdateExePath: dir.join("UpdateNix"),
            PackagesDir: dirs::cache_dir()?.join("altoque").join("packages"),
            ManifestPath: dir.join("sq.version"),
            CurrentBinaryDir: dir.to_owned(),
            IsPortable: true,
        })
    }
    #[cfg(not(target_os = "linux"))]
    None
}
