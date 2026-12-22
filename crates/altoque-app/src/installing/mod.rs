//! Cómo se cambia esta copia por una más nueva.
//!
//! Hay dos clases de copias. La que puso el instalador la cambia Velopack; la que alguien descomprimió (la carpeta portable,
//! o la .app de macOS) cambia sus propios archivos.

mod portable;

use std::io;
use std::path::Path;
use std::sync::mpsc::Sender;

use altoque_core::log;
use altoque_session::updates::{Installer, Ready, Source};
use velopack::bundle::Manifest;
use velopack::locator::VelopackLocatorConfig;
use velopack::sources::{NoneSource, UpdateSource};
use velopack::{Error, UpdateCheck, UpdateManager, VelopackApp, VelopackAsset, VelopackAssetFeed};

use crate::rehearsal;
#[cfg(windows)]
use crate::system;
use portable::Portable;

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

/// `None` si a esta copia la puso el sistema: hay que descargar la nueva a mano.
pub fn detect() -> Option<Box<dyn Installer>> {
    Way::detect().map(|way| Box::new(way) as Box<dyn Installer>)
}

impl Installer for Way {
    fn prepare(&self, source: Source) -> io::Result<Box<dyn Ready>> {
        match self {
            Self::Installer => {
                let manager = UpdateManager::new(Packages(source), None, own_locator()).map_err(io::Error::other)?;
                let UpdateCheck::UpdateAvailable(update) = manager.check_for_updates().map_err(io::Error::other)? else {
                    return Err(io::Error::other("no trae un instalador más nuevo para este sistema"));
                };
                manager.download_updates(&update, None).map_err(io::Error::other)?;
                Ok(Box::new(Package(manager, update.TargetFullRelease)))
            }
            Self::Folder(portable) => {
                let version = source.release.version();
                let asset = source.asset(&portable::package_name(version))?;
                portable.prepare(version, |target| source.save(asset, target))?;
                Ok(Box::new(portable.clone()))
            }
        }
    }

    fn tidy(&self) {
        if let Self::Folder(portable) = self {
            portable.tidy();
        }
    }
}

/// Un paquete descargado que cambiará Velopack.
struct Package(UpdateManager, VelopackAsset);

impl Ready for Package {
    fn install(self: Box<Self>, reopen: Option<Vec<&str>>) -> io::Result<()> {
        // Espera a que este programa termine y recién entonces cambia los archivos.
        let (restart, arguments) = (reopen.is_some(), reopen.unwrap_or_default());
        // Al salir no hace falta mostrar cómo avanza.
        let silent = !restart || rehearsal::is_on();
        self.0.wait_exit_then_apply_updates(self.1, silent, restart, arguments).map_err(io::Error::other)
    }
}

impl Ready for Portable {
    fn install(self: Box<Self>, reopen: Option<Vec<&str>>) -> io::Result<()> {
        let done = self.replace();
        // Si no se pudo, se vuelve a abrir la que había.
        reopen.map_or(Ok(()), |arguments| self.reopen(arguments)).and(done)
    }
}

/// De dónde saca Velopack los paquetes.
struct Packages(Source);

impl UpdateSource for Packages {
    fn get_release_feed(&self, channel: &str, _: &Manifest, _: &str) -> Result<VelopackAssetFeed, Error> {
        let text = self.0.releases.text(self.0.asset(&format!("releases.{channel}.json"))?)?;
        Ok(serde_json::from_str(&text)?)
    }

    fn download_release_entry(&self, asset: &VelopackAsset, target: &Path, _: Option<Sender<i16>>) -> Result<(), Error> {
        Ok(self.0.save(self.0.asset(&asset.FileName)?, target)?)
    }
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
    let result = match Way::detect() {
        Some(Way::Installer) => {
            let manager = UpdateManager::new(NoneSource {}, None, own_locator()).ok();
            let waiting = manager.and_then(|manager| manager.get_update_pending_restart().map(|asset| (manager, asset)));
            let Some((manager, asset)) = waiting else { return false };
            Box::new(Package(manager, asset)).install(Some(arguments))
        }
        // Si no se puede cambiar, se sigue abriendo esta misma.
        Some(Way::Folder(portable)) if portable.is_waiting() => portable.replace().and_then(|()| portable.reopen(arguments)),
        _ => return false,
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
