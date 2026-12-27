//! Las versiones nuevas: se buscan cada tanto, se descargan solas y se instalan cuando la persona quiere o al salir.
//!
//! El paquete se baja del servidor de la red si ya lo tiene, y si no de GitHub: en ambos casos se comprueba que sea el
//! publicado. Cómo se pone en su lugar depende del aparato: ver [`Installer`].

mod source;

use std::io;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use altoque_core::hub::api::Membership;
use altoque_core::releases::{self, Release, Releases};
use altoque_core::{info, log, security};
use parking_lot::Mutex;
use serde::Serialize;

use crate::session::Session;
use crate::state::Topic;
pub use source::Source;

const FIRST_CHECK: Duration = Duration::from_secs(90);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
/// Sin internet, o con GitHub saturado por tantos equipos de una misma red, se prueba antes.
const RETRY_EVERY: Duration = Duration::from_secs(45 * 60);
/// Cada cuánto se mira si ya toca: así un equipo que estuvo suspendido no espera seis horas más.
const LOOK_EVERY: Duration = Duration::from_secs(300);

/// Cómo se cambia esta copia por una más nueva.
pub trait Installer: Send + Sync {
    /// Descarga y comprueba una versión. Corre en un hilo que puede esperar.
    fn prepare(&self, source: Source) -> io::Result<Box<dyn Ready>>;
    /// Borra lo que quedó de la vez anterior.
    fn tidy(&self) {}
}

/// Una versión descargada y comprobada que falta poner en su lugar.
pub trait Ready: Send {
    /// `reopen` trae los argumentos con que se vuelve a abrir la app, si hay que hacerlo.
    fn install(self: Box<Self>, reopen: Option<Vec<&str>>) -> io::Result<()>;
}

/// Pone una versión en su lugar. Si no se puede, sigue la que había y queda anotado.
pub fn finish(ready: Box<dyn Ready>, reopen: Option<Vec<&str>>) {
    if let Err(error) = ready.install(reopen) {
        log::write(format!("No se pudo instalar la versión nueva: {error}"));
    }
}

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

#[derive(Default)]
struct State {
    step: Step,
    percent: u8,
    release: Option<Release>,
    ready: Option<Box<dyn Ready>>,
    checked: Option<SystemTime>,
    /// La última descarga no terminó: se prueba otra vez sin esperar a la próxima vuelta.
    stumbled: bool,
    just_updated: bool,
}

#[derive(Default)]
pub struct Updates {
    releases: Releases,
    installer: OnceLock<Option<Box<dyn Installer>>>,
    state: Mutex<State>,
    /// Buscar y descargar, de a uno.
    working: tokio::sync::Mutex<()>,
}

impl Updates {
    pub(crate) fn start(&self, on: &Arc<Session>) {
        self.welcome(on);
        let on = on.clone();
        on.clone().spawn(async move {
            tokio::time::sleep(FIRST_CHECK).await;
            if let Some(installer) = on.updates.installer(&on) {
                installer.tidy();
            }
            loop {
                if on.updates.is_due() {
                    on.updates.look(&on).await;
                }
                tokio::time::sleep(LOOK_EVERY).await;
            }
        });
    }

    /// La primera vez que corre una versión nueva, se cuenta en el panel.
    fn welcome(&self, on: &Session) {
        let last = on.agent.shared.settings.read(|s| s.last_version.clone());
        if last.as_deref() == Some(info::VERSION) {
            return;
        }
        on.agent.shared.update_settings(|s| s.last_version = Some(info::VERSION.into()));
        self.state.lock().just_updated = last.is_some_and(|last| releases::is_newer(info::VERSION, &last));
    }

    /// La persona ya leyó que se actualizó.
    pub(crate) fn seen(&self, on: &Session) {
        self.state.lock().just_updated = false;
        on.touch(Topic::Update);
    }

    fn installer(&self, on: &Session) -> Option<&dyn Installer> {
        self.installer.get_or_init(|| on.host().installer()).as_deref()
    }

    fn is_due(&self) -> bool {
        let state = self.state.lock();
        let wait = if state.step == Step::Failed || state.stumbled { RETRY_EVERY } else { CHECK_EVERY };
        state.ready.is_none() && state.checked.is_none_or(|at| at.elapsed().is_ok_and(|passed| passed >= wait))
    }

    pub fn ready_version(&self) -> Option<String> {
        let state = self.state.lock();
        state.release.as_ref().filter(|_| state.ready.is_some()).map(|r| r.version().to_owned())
    }

    pub(crate) fn view(&self, on: &Session) -> UpdateView {
        let by_hand = self.installer(on).is_none();
        let state = self.state.lock();
        UpdateView {
            state: state.step,
            version: state.release.as_ref().map(|r| r.version().to_owned()),
            percent: state.percent,
            by_hand,
            just_updated: state.just_updated,
        }
    }

    fn set(&self, on: &Session, step: Step) {
        let mut state = self.state.lock();
        (state.step, state.percent) = (step, 0);
        drop(state);
        on.touch(Topic::Update);
    }

    fn progress(&self, on: &Session, percent: u8) {
        if std::mem::replace(&mut self.state.lock().percent, percent) != percent {
            on.touch(Topic::Update);
        }
    }

    // ── Buscar ──────────────────────────────────────────────────────────────────

    /// Busca ahora. No hace nada si ya se está buscando o si hay una versión lista.
    pub fn check(&self, on: &Arc<Session>) {
        let on = on.clone();
        on.clone().spawn(async move { on.updates.look(&on).await });
    }

    /// El servidor de la red reparte una versión que este equipo no tiene: no hace falta esperar a la próxima vuelta. Cada
    /// equipo espera un rato distinto, para no preguntarle todos a la vez a GitHub.
    pub(crate) fn hub_changed(&self, on: &Arc<Session>) {
        let offered = on.agent.hub.views().into_iter().filter(|h| h.membership == Membership::Member).find_map(|h| h.update);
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
        let on = on.clone();
        on.clone().spawn(async move {
            tokio::time::sleep(wait).await;
            on.updates.look(&on).await;
        });
    }

    async fn look(&self, on: &Arc<Session>) {
        let Ok(_working) = self.working.try_lock() else { return };
        if self.state.lock().ready.is_some() {
            return;
        }
        if self.find(on).await && self.installer(on).is_some() && on.settings().auto_update {
            let _ = self.fetch(on).await;
        }
    }

    /// Pregunta cuál es la última versión publicada. Verdadero si es más nueva que esta.
    async fn find(&self, on: &Session) -> bool {
        self.set(on, Step::Checking);
        let releases = self.releases.clone();
        let found = in_background(move || releases.latest()).await;
        {
            let mut state = self.state.lock();
            (state.checked, state.stumbled) = (Some(SystemTime::now()), false);
        }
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
        self.set(on, step);
        step == Step::Available
    }

    /// Descarga la versión encontrada y la deja lista. Si algo falla, sigue disponible para intentarlo de nuevo.
    async fn fetch(&self, on: &Arc<Session>) -> io::Result<()> {
        let Some(release) = self.state.lock().release.clone() else { return Ok(()) };
        self.set(on, Step::Downloading);
        let (version, telling, preparing) = (release.version().to_owned(), on.clone(), on.clone());
        let source = Source {
            agent: on.agent.clone(),
            releases: self.releases.clone(),
            release,
            progress: Arc::new(move |percent| telling.updates.progress(&telling, percent)),
        };
        let prepared = in_background(move || match preparing.updates.installer(&preparing) {
            Some(installer) => installer.prepare(source),
            None => Err(io::ErrorKind::Unsupported.into()),
        });
        match prepared.await {
            Ok(ready) => {
                log::write(format!("La versión {version} está lista para instalarse."));
                self.keep(on, ready);
                Ok(())
            }
            Err(error) => {
                log::write(format!("No se pudo descargar la versión {version}: {error}"));
                self.state.lock().stumbled = true;
                self.set(on, Step::Available);
                Err(error)
            }
        }
    }

    // ── Instalar ────────────────────────────────────────────────────────────────

    /// Una versión lista espera a que la persona quiera instalarla.
    pub fn keep(&self, on: &Session, ready: Box<dyn Ready>) {
        self.state.lock().ready = Some(ready);
        self.set(on, Step::Ready);
    }

    /// Lo que hace el botón: si falta descargarla, la descarga; después la instala. Si mientras tanto empezó un envío, queda
    /// lista y no se corta nada.
    pub(crate) async fn install(&self, on: &Arc<Session>) -> io::Result<()> {
        if self.installer(on).is_none() {
            return on.host().browse(releases::PAGE);
        }
        if self.state.lock().ready.is_none() {
            let _working = self.working.lock().await;
            // Se pregunta otra vez: lo que se sabía puede ser de hace horas.
            if self.state.lock().ready.is_none() && self.find(on).await {
                self.fetch(on).await?;
            }
            if on.is_busy() {
                return Ok(());
            }
        }
        let ready = self.state.lock().ready.take();
        if let Some(ready) = ready {
            on.host().install(ready);
        }
        Ok(())
    }

    /// Lo mismo, sin esperar a que termine: lo pide un menú.
    pub fn install_now(&self, on: &Arc<Session>) {
        let on = on.clone();
        on.clone().spawn(async move { drop(on.updates.install(&on).await) });
    }

    /// Al salir con una versión lista, se instala sin volver a abrir la app.
    pub fn install_on_exit(&self) {
        if let Some(ready) = self.state.lock().ready.take() {
            finish(ready, None);
        }
    }
}

async fn in_background<T: Send + 'static>(work: impl FnOnce() -> io::Result<T> + Send + 'static) -> io::Result<T> {
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|error| Err(io::Error::other(error)))
}
