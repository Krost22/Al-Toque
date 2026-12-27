//! Actualizaciones: las de este servidor y las de los equipos unidos, que así se descargan una sola vez de internet.
//!
//! El servidor solo guarda y entrega los archivos publicados. Cada equipo comprueba por su cuenta, contra GitHub, que lo que
//! recibe es lo publicado: un servidor malicioso no puede colarle un programa.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use altoque_core::releases::{Asset, Release, Releases, platform};
use altoque_core::{info, log};
use axum::body::Body;
use axum::extract::{Path as UrlPath, Request, State};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use chrono::Timelike;
use http::header;
use parking_lot::Mutex;
use serde::Serialize;
use tokio::io::AsyncReadExt;
use tokio::sync::watch;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::Hub;
use crate::events::Signal;
use crate::failure::{Failure, Result};
use crate::web::auth::Device;

const FIRST_CHECK: Duration = Duration::from_secs(60);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
/// Cuánto tiene que llevar todo quieto para reiniciarse solo.
const CALM: Duration = Duration::from_secs(120);

/// Lo que muestra el panel.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateView {
    /// La última versión publicada, si es más nueva que esta.
    pub available: Option<String>,
    /// Este servidor se puede actualizar solo.
    pub can_install: bool,
    pub busy: bool,
    /// No se pudo consultar o descargar la última vez.
    pub failed: bool,
}

/// Cuánto lleva una descarga que otros están esperando.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Progress {
    Bytes(u64),
    Done,
    Failed,
}

#[derive(Default)]
struct Status {
    latest: Option<Release>,
    checked: Option<Instant>,
    busy: bool,
    failed: bool,
}

pub struct Updates {
    source: Releases,
    status: Mutex<Status>,
    fetching: Mutex<HashMap<String, watch::Receiver<Progress>>>,
    dir: PathBuf,
    /// El programa que se reemplaza al actualizar; `None` si no se administra solo.
    exe: Option<PathBuf>,
}

/// Lo que se reparte: los paquetes con que se actualiza la versión personal en cada sistema.
fn is_shareable(asset: &Asset) -> bool {
    let name = &asset.name;
    asset.sha256().is_some()
        && !name.contains("Servidor")
        && ["-full.nupkg", "-portable.zip", "-portable.tar.gz", "-osx-arm64.zip", "-osx-x64.zip", "-android.apk"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

/// "AlToque-Servidor-win-x64.exe". No lleva la versión para que el enlace de descarga sea siempre el mismo.
fn own_asset(release: &Release) -> Option<&Asset> {
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    release.asset(&format!("AlToque-Servidor-{}{suffix}", platform()))
}

impl Updates {
    pub fn new(api: &str, dir: PathBuf, exe: Option<PathBuf>) -> Self {
        // Lo que dejó la actualización anterior.
        if let Some(exe) = &exe {
            let _ = std::fs::remove_file(beside(exe, "anterior"));
        }
        Self { source: Releases::new(api), status: Mutex::default(), fetching: Mutex::default(), dir, exe }
    }

    /// La versión que se reparte en la red.
    pub fn shared_version(&self) -> Option<String> {
        self.status.lock().latest.as_ref().map(|r| r.version().to_owned())
    }

    pub fn view(&self) -> UpdateView {
        let status = self.status.lock();
        let newer = status.latest.as_ref().filter(|r| r.is_newer_than(info::VERSION));
        UpdateView {
            available: newer.map(|r| r.version().to_owned()),
            can_install: self.exe.is_some() && newer.is_some_and(|r| own_asset(r).is_some()),
            busy: status.busy,
            failed: status.failed,
        }
    }

    pub async fn watch(hub: std::sync::Weak<Hub>) {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            let Some(hub) = hub.upgrade() else { return };
            hub.updates.keep_current(&hub, CALM).await;
            drop(hub);
            tokio::time::sleep(Duration::from_secs(600)).await;
        }
    }

    /// Consulta cada tanto e instala sola la versión nueva: de madrugada o sin nadie conectado, y sin nada en camino.
    pub async fn keep_current(&self, hub: &Hub, calm: Duration) {
        let (automatic, share) = hub.config.read(|c| (c.auto_update, c.share_updates));
        let due = self.status.lock().checked.is_none_or(|at| at.elapsed() >= CHECK_EVERY);
        if (automatic || share) && due {
            self.check(hub).await;
        }
        let good_time = || {
            let quiet = (2..6).contains(&chrono::Local::now().hour()) || hub.devices.online_count() == 0;
            quiet && hub.traffic.is_calm(calm)
        };
        if automatic && self.view().can_install && good_time() {
            self.install(hub, good_time).await;
        }
    }

    pub async fn check(&self, hub: &Hub) {
        let source = self.source.clone();
        let found = tokio::task::spawn_blocking(move || source.latest()).await.unwrap_or_else(|e| Err(io::Error::other(e)));
        {
            let mut status = self.status.lock();
            status.checked = Some(Instant::now());
            status.failed = found.is_err();
            match found {
                Ok(latest) => status.latest = latest,
                Err(error) => log::write(format!("No se pudo consultar la última versión: {error}")),
            }
        }
        self.forget_old();
        hub.events.emit(Signal::Hub);
    }

    /// Los paquetes de versiones anteriores ya no los pide nadie.
    fn forget_old(&self) {
        let status = self.status.lock();
        let Some(latest) = &status.latest else { return };
        for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if latest.asset(name.trim_end_matches(".parte")).is_none() {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    /// Descargarla puede llevar minutos: `still` dice si sigue siendo buen momento. Si no, queda lista para la próxima.
    pub async fn install(&self, hub: &Hub, still: impl Fn() -> bool) {
        let Some((asset, exe)) = ({
            let mut status = self.status.lock();
            let asset = status.latest.as_ref().and_then(own_asset).cloned().filter(|_| !status.busy);
            status.busy |= asset.is_some();
            asset.zip(self.exe.clone())
        }) else {
            return;
        };
        hub.events.emit(Signal::Update);
        let (source, target) = (self.source.clone(), exe.clone());
        let prepared = tokio::task::spawn_blocking(move || prepare(&source, &asset, &target)).await;
        let result = match prepared.unwrap_or_else(|e| Err(io::Error::other(e))) {
            Ok(()) if still() => replace(&exe).map(|()| true),
            ready => ready.map(|()| false),
        };
        {
            let mut status = self.status.lock();
            status.busy = false;
            status.failed = result.is_err();
        }
        match result {
            Ok(true) => {
                log::write("Versión nueva instalada: se reinicia.");
                hub.restart.notify_one();
            }
            Ok(false) => log::write("La versión nueva está lista: se instala cuando no haya nada en camino."),
            Err(error) => log::write(format!("No se pudo instalar la versión nueva: {error}")),
        }
        hub.events.emit(Signal::Update);
    }

    /// Un paquete para los equipos: el guardado, o el que se está descargando en este momento.
    fn fetch(&self, asset: &Asset) -> (PathBuf, watch::Receiver<Progress>) {
        let path = self.dir.join(&asset.name);
        let mut fetching = self.fetching.lock();
        if let Some(running) = fetching.get(&asset.name).filter(|r| !matches!(*r.borrow(), Progress::Failed)) {
            return (path, running.clone());
        }
        let (sender, receiver) = watch::channel(Progress::Bytes(0));
        fetching.insert(asset.name.clone(), receiver.clone());
        let (source, asset, target) = (self.source.clone(), asset.clone(), path.clone());
        tokio::task::spawn_blocking(move || {
            // De un arranque anterior.
            if asset.matches(&target) {
                sender.send_replace(Progress::Done);
                return;
            }
            let partial = part(&target);
            let ready = std::fs::create_dir_all(target.parent().unwrap_or(Path::new(".")));
            let result = ready
                .and_then(|()| {
                    source.download(&asset, &partial, |done| {
                        sender.send_replace(Progress::Bytes(done));
                        true
                    })
                })
                .and_then(|()| std::fs::rename(&partial, &target));
            if let Err(error) = &result {
                log::write(format!("No se pudo guardar {}: {error}", asset.name));
            }
            sender.send_replace(if result.is_ok() { Progress::Done } else { Progress::Failed });
        });
        (path, receiver)
    }
}

fn part(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_owned();
    name.push(".parte");
    target.with_file_name(name)
}

/// "altoque-servidor.exe" → "altoque-servidor.anterior.exe"
fn beside(exe: &Path, tag: &str) -> PathBuf {
    let extension = exe.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
    exe.with_file_name(format!("{}.{tag}{extension}", exe.file_stem().unwrap_or_default().to_string_lossy()))
}

/// Descarga el programa nuevo junto al actual, si no quedó de antes, y comprueba que arranca.
fn prepare(source: &Releases, asset: &Asset, exe: &Path) -> io::Result<()> {
    let new = beside(exe, "nuevo");
    if !asset.matches(&new) {
        source.download(asset, &new, |_| true)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
    }
    let output = std::process::Command::new(&new).arg("--version").output();
    let works = output.is_ok_and(|o| o.status.success() && !o.stdout.is_empty());
    if !works {
        let _ = std::fs::remove_file(&new);
        return Err(io::Error::other("el programa nuevo no arranca en este sistema"));
    }
    Ok(())
}

/// Lo pone en lugar del actual, que Windows deja renombrar en uso.
fn replace(exe: &Path) -> io::Result<()> {
    let (new, old) = (beside(exe, "nuevo"), beside(exe, "anterior"));
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old)?;
    std::fs::rename(&new, exe).inspect_err(|_| drop(std::fs::rename(&old, exe)))
}

/// `GET /api/updates/{name}`: si todavía se está descargando de internet, se entrega a medida que llega.
pub async fn serve(
    State(hub): State<Arc<Hub>>,
    Device(id): Device,
    UrlPath(name): UrlPath<String>,
    request: Request,
) -> Result<Response> {
    if !hub.devices.is_member(&id) || !hub.config.read(|c| c.share_updates) {
        return Err(Failure::forbidden());
    }
    let asset = hub.updates.status.lock().latest.as_ref().and_then(|r| r.asset(&name)).filter(|a| is_shareable(a)).cloned();
    let asset = asset.ok_or_else(Failure::gone)?;
    let (path, mut progress) = hub.updates.fetch(&asset);
    // El primer dato dice si ya estaba guardado.
    let first = *progress.wait_for(|p| *p != Progress::Bytes(0)).await.map_err(|_| Failure::gone())?;
    match first {
        Progress::Done => {
            let response = ServeFile::new(path).oneshot(request).await.expect("ServeFile no falla");
            Ok(response.map(|body| hub.traffic.count(Body::new(body))))
        }
        Progress::Failed => Err(Failure::gone()),
        Progress::Bytes(_) => {
            // Si acaba de terminar, ya tiene su nombre definitivo.
            let file = match tokio::fs::File::open(part(&path)).await {
                Err(error) if error.kind() == io::ErrorKind::NotFound => tokio::fs::File::open(&path).await?,
                opened => opened?,
            };
            let body = hub.traffic.count(Body::from_stream(follow(file, progress, asset.size)));
            Ok(([(header::CONTENT_LENGTH, asset.size.to_string())], body).into_response())
        }
    }
}

/// Lee un archivo que todavía está creciendo. El último byte se guarda hasta comprobar que todo es lo publicado: si no lo es,
/// a nadie le llega completo.
fn follow(
    file: tokio::fs::File,
    progress: watch::Receiver<Progress>,
    size: u64,
) -> impl futures_util::Stream<Item = io::Result<Bytes>> {
    futures_util::stream::try_unfold((file, progress, 0u64), move |(mut file, mut progress, sent)| async move {
        if sent >= size {
            return Ok(None);
        }
        let waiting = |p: &Progress| matches!(p, Progress::Bytes(n) if *n.min(&(size - 1)) <= sent);
        let available = match progress.wait_for(|p| !waiting(p)).await.map(|p| *p) {
            Ok(Progress::Done) => size,
            Ok(Progress::Bytes(n)) => n.min(size - 1),
            _ => return Err(io::Error::other("la descarga se interrumpió")),
        };
        let mut buffer = vec![0; (available - sent).min(1 << 16) as usize];
        let read = file.read(&mut buffer).await?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buffer.truncate(read);
        Ok(Some((Bytes::from(buffer), (file, progress, sent + read as u64))))
    })
}
