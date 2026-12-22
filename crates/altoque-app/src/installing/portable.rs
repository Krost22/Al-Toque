//! Una copia que nadie instaló: la carpeta portable de Windows y Linux, o la .app de macOS.
//!
//! La versión nueva se descomprime junto a la app y, al cerrar o reiniciar, se cambian los archivos: los viejos quedan con
//! «.old» (Windows deja renombrar un programa abierto) y se borran más tarde. Si algo falla a medio camino se deshace, y la
//! versión anterior sigue funcionando.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use altoque_core::paths::PORTABLE_FLAG;
use altoque_core::{info, log, releases};

const STAGING: &str = ".altoque-update";
/// Está cuando la descarga quedó completa y comprobada; adentro dice qué versión es.
const MARK: &str = "lista";
const EXE: &str = if cfg!(windows) { "AlToque.exe" } else { "AlToque" };

/// Lo que traían las versiones anteriores a la 0.3 y esta ya no usa.
const OUTDATED: [&str; 5] =
    ["av_libglesv2.dll", "libHarfBuzzSharp.dll", "libSkiaSharp.dll", "libHarfBuzzSharp.so", "libSkiaSharp.so"];
/// Los archivos de la carpeta portable. Lo demás que haya ahí es de la persona.
const OURS: [&str; 4] = [EXE, "libaltoque_app.so", PORTABLE_FLAG, "altoque.png"];

#[derive(Debug, Clone)]
pub struct Portable {
    /// La carpeta, o la .app de macOS.
    target: PathBuf,
    staging: PathBuf,
}

/// "AlToque-0.3.0-win-x64-portable.zip"
pub fn package_name(version: &str) -> String {
    let ending = if cfg!(windows) {
        "-portable.zip"
    } else if cfg!(target_os = "macos") {
        ".zip"
    } else {
        "-portable.tar.gz"
    };
    format!("{}-{version}-{}{ending}", info::ID, releases::platform())
}

impl Portable {
    /// `None` si a esta copia la puso el sistema, si se está desarrollando o si no se puede escribir donde está.
    pub fn detect() -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        if cfg!(target_os = "macos") {
            // …/Al Toque.app/Contents/MacOS/AlToque
            let app = dir.parent()?.parent()?;
            return app.extension().is_some_and(|e| e == "app").then(|| Self::bundle(app)).flatten();
        }
        dir.join(PORTABLE_FLAG).is_file().then(|| Self::folder(dir)).flatten()
    }

    fn folder(dir: &Path) -> Option<Self> {
        is_writable(dir).then(|| Self { target: dir.to_owned(), staging: dir.join(STAGING) })
    }

    fn bundle(app: &Path) -> Option<Self> {
        let parent = app.parent()?;
        is_writable(parent).then(|| Self { target: app.to_owned(), staging: parent.join(STAGING) })
    }

    fn is_bundle(&self) -> bool {
        self.target.extension().is_some_and(|e| e == "app")
    }

    fn unpacked(&self) -> PathBuf {
        self.staging.join("nuevo")
    }

    /// Descarga la versión con `fetch`, la descomprime y prueba que arranque. Todavía no cambia nada.
    pub fn prepare(&self, version: &str, fetch: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
        self.clear();
        fs::create_dir_all(self.unpacked())?;
        let package = self.staging.join("paquete");
        fetch(&package)?;
        extract(&package, &self.unpacked())?;
        fs::remove_file(&package)?;
        let exe = program_in(&root_of(&self.unpacked())?);
        if !starts(&exe) {
            self.clear();
            return Err(io::Error::other("el programa nuevo no arranca en este sistema"));
        }
        fs::write(self.staging.join(MARK), version)
    }

    /// ¿Quedó una versión más nueva lista para instalar de la vez anterior?
    pub fn is_waiting(&self) -> bool {
        fs::read_to_string(self.staging.join(MARK)).is_ok_and(|version| releases::is_newer(version.trim(), info::VERSION))
    }

    /// Pone la versión preparada en lugar de la actual. Salga como salga, no queda nada pendiente.
    pub fn replace(&self) -> io::Result<()> {
        let done = root_of(&self.unpacked())
            .and_then(|new| if self.is_bundle() { swap_bundle(&new, &self.target) } else { swap_files(&new, &self.target) });
        self.clear();
        done
    }

    /// Abre la que haya quedado en su lugar, que espera a que esta termine de cerrarse.
    pub fn reopen(&self, arguments: Vec<&str>) -> io::Result<()> {
        let mut command = if self.is_bundle() {
            let mut open = Command::new("open");
            open.arg("-n").arg(&self.target).arg("--args");
            open
        } else {
            let mut program = Command::new(program_in(&self.target));
            program.current_dir(&self.target);
            program
        };
        command.arg("--restart").args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        Ok(())
    }

    fn clear(&self) {
        let _ = fs::remove_dir_all(&self.staging);
    }

    /// Lo que dejó la actualización anterior. Lo que siga en uso se borra la próxima vez.
    pub fn tidy(&self) {
        if !self.is_waiting() {
            self.clear();
        }
        if self.is_bundle() {
            let _ = fs::remove_dir_all(old(&self.target));
            return;
        }
        for name in OUTDATED {
            let _ = fs::remove_file(self.target.join(name));
        }
        for name in OURS.iter().chain(&OUTDATED) {
            let _ = fs::remove_file(old(&self.target.join(name)));
        }
    }
}

fn is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".altoque-probe-{}", std::process::id()));
    fs::write(&probe, "").and_then(|()| fs::remove_file(&probe)).is_ok()
}

/// "AlToque.exe" → "AlToque.exe.old"
fn old(path: &Path) -> PathBuf {
    let mut name = OsString::from(path.file_name().unwrap_or_default());
    name.push(".old");
    path.with_file_name(name)
}

fn program_in(root: &Path) -> PathBuf {
    if root.extension().is_some_and(|e| e == "app") { root.join("Contents").join("MacOS").join(EXE) } else { root.join(EXE) }
}

/// Los paquetes de Linux y macOS traen todo dentro de una carpeta; el de Windows, suelto.
fn root_of(unpacked: &Path) -> io::Result<PathBuf> {
    let entries: Vec<PathBuf> = fs::read_dir(unpacked)?.map(|e| e.map(|e| e.path())).collect::<io::Result<_>>()?;
    let root = match entries.as_slice() {
        [only] if only.is_dir() => only.clone(),
        _ => unpacked.to_owned(),
    };
    if program_in(&root).is_file() { Ok(root) } else { Err(io::Error::other("el paquete no trae Al Toque")) }
}

#[cfg(windows)]
fn extract(package: &Path, target: &Path) -> io::Result<()> {
    zip::ZipArchive::new(fs::File::open(package)?).and_then(|mut zip| zip.extract(target)).map_err(io::Error::other)
}

/// Con las herramientas del sistema, que conservan permisos, enlaces y la firma de la .app.
#[cfg(not(windows))]
fn extract(package: &Path, target: &Path) -> io::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        let mut ditto = Command::new("ditto");
        ditto.args(["-x", "-k"]).arg(package).arg(target);
        ditto
    } else {
        let mut tar = Command::new("tar");
        tar.arg("-xzf").arg(package).arg("-C").arg(target);
        tar
    };
    let output = command.stdin(Stdio::null()).output()?;
    if output.status.success() { Ok(()) } else { Err(io::Error::other(String::from_utf8_lossy(&output.stderr).into_owned())) }
}

/// ¿El programa corre en este equipo? A un Linux le puede faltar una biblioteca que la versión anterior no usaba.
fn starts(exe: &Path) -> bool {
    let quiet = Command::new(exe).arg("--version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let Ok(mut running) = quiet else { return false };
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match running.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = running.kill();
                return false;
            }
        }
    }
}

/// Cambiar un nombre puede fallar un instante si el antivirus está mirando el archivo recién descomprimido.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut left = 10;
    loop {
        match fs::rename(from, to) {
            Err(error) if left > 0 && cfg!(windows) && error.kind() != io::ErrorKind::NotFound => {
                left -= 1;
                std::thread::sleep(Duration::from_millis(200));
            }
            result => return result,
        }
    }
}

fn swap_bundle(new: &Path, target: &Path) -> io::Result<()> {
    let backup = old(target);
    let _ = fs::remove_dir_all(&backup);
    rename(target, &backup)?;
    rename(new, target).inspect_err(|_| drop(rename(&backup, target)))
}

fn swap_files(new: &Path, target: &Path) -> io::Result<()> {
    let (mut moved, mut result) = (Vec::new(), Ok(()));
    for entry in fs::read_dir(new)? {
        let from = entry?.path();
        let to = target.join(from.file_name().unwrap_or_default());
        let backup = to.exists().then(|| old(&to));
        result = (|| {
            if let Some(backup) = &backup {
                let _ = fs::remove_file(backup);
                rename(&to, backup)?;
            }
            moved.push((to.clone(), backup.clone()));
            rename(&from, &to)
        })();
        if result.is_err() {
            break;
        }
    }
    if result.is_err() {
        for (to, backup) in moved.iter().rev() {
            let _ = fs::remove_file(to);
            if let Some(backup) = backup
                && let Err(error) = rename(backup, to)
            {
                log::write(format!("No se pudo devolver {}: {error}", to.display()));
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, files: &[(&str, &str)]) {
        fs::create_dir_all(dir).unwrap();
        for (name, content) in files {
            fs::write(dir.join(name), content).unwrap();
        }
    }

    fn read(path: impl AsRef<Path>) -> String {
        fs::read_to_string(path).unwrap_or_default()
    }

    fn folder(name: &str) -> (PathBuf, Portable) {
        let dir = std::env::temp_dir().join(format!("altoque-portable-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        // Como la dejó la 0.2.2, con algo de la persona adentro.
        write(&dir, &[(EXE, "vieja"), (PORTABLE_FLAG, ""), (OUTDATED[0], "dll"), ("notas.old", "de la persona")]);
        let portable = Portable::folder(&dir).unwrap();
        (dir, portable)
    }

    #[test]
    fn cambia_los_archivos_y_despues_limpia_lo_que_sobra() {
        let (dir, portable) = folder("cambia");
        write(&portable.unpacked(), &[(EXE, "nueva"), (PORTABLE_FLAG, "")]);
        portable.replace().unwrap();
        assert_eq!((read(dir.join(EXE)), read(old(&dir.join(EXE)))), ("nueva".into(), "vieja".into()));
        assert!(!portable.staging.exists() && !portable.is_waiting());
        portable.tidy();
        assert!(!old(&dir.join(EXE)).exists() && !dir.join(OUTDATED[0]).exists() && dir.join(PORTABLE_FLAG).exists());
        assert_eq!(read(dir.join("notas.old")), "de la persona");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn si_algo_falla_a_medio_camino_queda_la_que_estaba() {
        let (dir, portable) = folder("falla");
        // Donde iría la copia de «zeta» hay una carpeta con cosas: ese cambio no se puede hacer.
        write(&dir, &[("zeta", "vieja")]);
        write(&dir.join("zeta.old"), &[("ocupada", "")]);
        write(&portable.unpacked(), &[(EXE, "nueva"), ("zeta", "nueva")]);
        assert!(portable.replace().is_err());
        assert_eq!((read(dir.join(EXE)), read(dir.join("zeta"))), ("vieja".into(), "vieja".into()));
        assert!(!portable.staging.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn un_paquete_sin_la_app_o_que_no_arranca_no_queda_listo() {
        let (dir, portable) = folder("raro");
        let prepared = portable.prepare("99.0.0", |package| fs::write(package, "esto no es un paquete"));
        assert!(prepared.is_err() && !portable.is_waiting());
        assert_eq!(read(dir.join(EXE)), "vieja");
        // Una versión anterior a esta tampoco espera su turno, aunque alguien la haya dejado ahí.
        write(&portable.staging, &[(MARK, "0.0.1")]);
        assert!(!portable.is_waiting());
        write(&portable.staging, &[(MARK, "99.0.0")]);
        assert!(portable.is_waiting());
        fs::remove_dir_all(dir).unwrap();
    }
}
