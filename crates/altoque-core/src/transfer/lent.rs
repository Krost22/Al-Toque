//! Archivos que otra app presta ya abiertos, sin una ruta que se pueda volver a abrir: lo que se elige o se comparte en Android.
//!
//! En el disco queda uno hueco con su nombre, su tamaño y su fecha, que no ocupa nada: así se elige, se mide y se ofrece como
//! cualquier otro, y al mandarlo se lee el prestado. Copiarlo antes haría esperar, y un video no siempre cabe dos veces.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, SystemTime};

use parking_lot::Mutex;

use super::names;
use crate::security::base32;

/// Los huecos de las fotos enviadas se quedan mientras vivan sus miniaturas: con ellos se sabe cuál es cuál.
const KEEP: Duration = Duration::from_secs(60 * 24 * 3600);

static HOME: OnceLock<PathBuf> = OnceLock::new();
static LENT: LazyLock<Mutex<HashMap<PathBuf, Arc<File>>>> = LazyLock::new(Mutex::default);

/// Dónde van los huecos. Al empezar nada está prestado: de la vez anterior no queda ningún contenido.
pub fn start(home: PathBuf) {
    let old = SystemTime::now() - KEEP;
    for folder in fs::read_dir(&home).into_iter().flatten().flatten() {
        if folder.metadata().and_then(|m| m.modified()).is_ok_and(|m| m >= old) {
            give_back(&folder.path(), |_| true);
        } else {
            let _ = fs::remove_dir_all(folder.path());
        }
    }
    let _ = HOME.set(home);
}

/// Una carpeta nueva para lo que se elige de una vez.
pub fn new_folder() -> io::Result<PathBuf> {
    let folder = HOME.get().ok_or(io::ErrorKind::Unsupported)?.join(base32::random_id());
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// Deja `file` en `folder` con un nombre válido que no esté usado. Lo que no se puede leer desde cualquier punto (un archivo
/// que todavía está en la nube) sí se copia.
pub fn lend(folder: &Path, name: &str, mut file: File) -> io::Result<PathBuf> {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    let name = names::clean_component(name, names::WINDOWS_RULES).unwrap_or_else(|_| "archivo".to_owned());
    let mut path = folder.join(&name);
    let mut n = 1;
    while path.symlink_metadata().is_ok() {
        path = folder.join(names::numbered(&name, n, true));
        n += 1;
    }
    let mut stand_in = File::options().read(true).write(true).create_new(true).open(&path)?;
    let metadata = file.metadata()?;
    let is_open_anywhere = metadata.is_file() && file.stream_position().is_ok();
    if is_open_anywhere {
        stand_in.set_len(metadata.len())?;
    } else if let Err(error) = io::copy(&mut file, &mut stand_in) {
        drop(stand_in);
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    if let Ok(modified) = metadata.modified() {
        let _ = stand_in.set_modified(modified);
    }
    LENT.lock().insert(path.clone(), Arc::new(if is_open_anywhere { file } else { stand_in }));
    Ok(path)
}

/// Devuelve lo prestado que haya en `folder`. De lo que diga `keep` queda el hueco.
pub fn give_back(folder: &Path, keep: impl Fn(&Path) -> bool) {
    LENT.lock().retain(|path, _| !path.starts_with(folder));
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if !keep(&path) || hollow(&path).is_err() {
            let _ = fs::remove_file(path);
        }
    }
    // Solo se va si quedó vacía.
    let _ = fs::remove_dir(folder);
}

/// Le quita el contenido y le deja el tamaño y la fecha.
fn hollow(path: &Path) -> io::Result<()> {
    let file = File::options().write(true).open(path)?;
    let metadata = file.metadata()?;
    file.set_len(0)?;
    file.set_len(metadata.len())?;
    file.set_modified(metadata.modified()?)
}

/// ¿Es de otra app? Lo que hay en el disco no es su contenido.
pub fn is_borrowed(path: &Path) -> bool {
    HOME.get().is_some_and(|home| path.starts_with(home))
}

/// Era prestado y ya se devolvió: no se puede volver a mandar.
pub fn is_gone(path: &Path) -> bool {
    is_borrowed(path) && !LENT.lock().contains_key(path)
}

/// Un archivo abierto para mandarlo. Cada uno lleva su posición: lo prestado lo leen varios envíos a la vez.
pub struct Reader {
    file: Arc<File>,
    at: u64,
}

pub fn open(path: &Path) -> io::Result<Reader> {
    let lent = LENT.lock().get(path).cloned();
    let file = match lent {
        Some(file) => file,
        None if is_borrowed(path) => return Err(io::ErrorKind::NotFound.into()),
        None => Arc::new(File::open(path)?),
    };
    Ok(Reader { file, at: 0 })
}

impl Reader {
    pub fn modified(&self) -> Option<SystemTime> {
        self.file.metadata().ok()?.modified().ok()
    }
}

impl Read for Reader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        #[cfg(unix)]
        let read = std::os::unix::fs::FileExt::read_at(&*self.file, buffer, self.at)?;
        #[cfg(windows)]
        let read = std::os::windows::fs::FileExt::seek_read(&*self.file, buffer, self.at)?;
        self.at += read as u64;
        Ok(read)
    }
}

impl Seek for Reader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let (from, offset) = match to {
            SeekFrom::Start(at) => (at, 0),
            SeekFrom::Current(offset) => (self.at, offset),
            SeekFrom::End(offset) => (self.file.metadata()?.len(), offset),
        };
        self.at = from.checked_add_signed(offset).ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lo_prestado_se_lee_sin_copiarlo() {
        let dir = tempfile::tempdir().unwrap();
        let (theirs, home) = (dir.path().join("galeria"), dir.path().join("prestado"));
        fs::create_dir_all(&theirs).unwrap();
        fs::write(theirs.join("video.mp4"), b"0123456789").unwrap();
        let open_theirs = || File::open(theirs.join("video.mp4")).unwrap();
        let theirs_modified = open_theirs().metadata().unwrap().modified().unwrap();

        // Un contenido que quedó de la vez anterior, porque la app se cerró de golpe.
        fs::create_dir_all(home.join("antes")).unwrap();
        fs::write(home.join("antes/nube.jpg"), b"copiado").unwrap();
        start(home.clone());
        assert_eq!(fs::read(home.join("antes/nube.jpg")).unwrap(), [0; 7]);
        assert!(is_gone(&home.join("antes/nube.jpg")) && super::open(&home.join("antes/nube.jpg")).is_err());

        let ours = new_folder().unwrap();
        let first = lend(&ours, "../DCIM/Video.mp4", open_theirs()).unwrap();
        let second = lend(&ours, "Video.mp4", open_theirs()).unwrap();
        assert_eq!((first.clone(), second.clone()), (ours.join("Video.mp4"), ours.join("Video (1).mp4")));
        assert_eq!(lend(&ours, "..", open_theirs()).unwrap(), ours.join("archivo"));
        // Lo que se ve en el disco solo tiene el tamaño y la fecha.
        assert_eq!(fs::read(&first).unwrap(), [0; 10]);
        assert_eq!(first.metadata().unwrap().modified().unwrap(), theirs_modified);
        assert!(is_borrowed(&first) && !is_gone(&first) && !is_borrowed(&theirs));

        // Dos envíos a la vez, cada uno por donde va.
        let (mut one, mut two) = (super::open(&first).unwrap(), super::open(&first).unwrap());
        two.seek(SeekFrom::End(-4)).unwrap();
        let mut text = [0; 4];
        one.read_exact(&mut text).unwrap();
        assert_eq!(&text, b"0123");
        two.read_exact(&mut text).unwrap();
        assert_eq!(&text, b"6789");
        one.read_exact(&mut text).unwrap();
        assert_eq!(&text, b"4567");
        assert_eq!(two.read(&mut text).unwrap(), 0);
        drop((one, two));

        // Al devolverlo queda, si acaso, el hueco: nunca se manda en lugar del archivo.
        give_back(&ours, |path| path == first);
        assert!(super::open(&first).is_err() && is_gone(&first) && !second.exists());
        assert_eq!(first.metadata().unwrap().modified().unwrap(), theirs_modified);
        give_back(&ours, |_| false);
        assert!(!ours.exists());
    }
}
