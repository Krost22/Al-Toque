//! Los archivos de datos: se escriben de forma atómica y solo los puede leer su dueño. De los que no se pueden perder se guarda
//! además una copia, que se recupera sola si el archivo se daña o desaparece.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::log;

/// Un antivirus o una copia de seguridad pueden tener ocupado un archivo un momento: cuánto se espera entre intento e intento.
const WHILE_READING: [u64; 7] = [50, 100, 200, 400, 800, 1500, 2000];
const WHILE_WRITING: [u64; 5] = [20, 60, 150, 300, 500];

pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// Opciones de un archivo que solo puede leer su dueño.
pub fn private_options() -> OpenOptions {
    #[allow(unused_mut)]
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// Escribe en un temporal y lo renombra: nunca deja un archivo a medias.
pub fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "ruta sin carpeta"))?;
    ensure_private_dir(dir)?;
    let tmp = dir.join(format!(".{}.{}.tmp", name(path), hex::encode(rand::random::<[u8; 4]>())));
    let result = (|| {
        let mut file = private_options().write(true).create_new(true).open(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        insist(&WHILE_WRITING, || fs::rename(&tmp, path))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Repite lo que falla, y espera esos milisegundos entre intento e intento. Que algo no exista es definitivo.
pub fn insist<T>(waits: &[u64], mut work: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut waits = waits.iter();
    loop {
        match work() {
            Err(error) if error.kind() != io::ErrorKind::NotFound => match waits.next() {
                Some(wait) => std::thread::sleep(Duration::from_millis(*wait)),
                None => return Err(error),
            },
            done => return done,
        }
    }
}

/// El contenido, o `None` si el archivo no existe. Que no se deje leer es otra cosa: tomarlo por vacío sería perder lo que tiene.
pub fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match insist(&WHILE_READING, || fs::read(path)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io::Error::new(error.kind(), format!("No se pudo leer «{}»: {error}", name(path)))),
    }
}

/// Cómo se encontró un archivo de datos.
#[derive(Debug, PartialEq, Eq)]
pub enum Stored<T> {
    Good(T),
    Missing,
    /// Está, pero no se entiende. Su copia, tampoco.
    Damaged,
}

/// Lo que hay está dañado.
#[derive(Debug)]
pub struct IsDamaged;

impl<T> Stored<T> {
    pub fn or_missing(self) -> Result<Option<T>, IsDamaged> {
        match self {
            Self::Good(value) => Ok(Some(value)),
            Self::Missing => Ok(None),
            Self::Damaged => Err(IsDamaged),
        }
    }
}

/// Lee con `open`, que da `None` si no entiende lo que hay. Si el archivo está dañado o ya no está, vuelve su copia.
pub fn load<T>(path: &Path, open: impl Fn(&[u8]) -> Option<T>) -> io::Result<Stored<T>> {
    let stored = read(path)?;
    if let Some(raw) = &stored
        && let Some(value) = open(raw)
    {
        // Lo guardado por una versión anterior no tiene copia.
        if fs::read(copy_of(path)).ok().as_ref() != Some(raw) {
            let _ = write(&copy_of(path), raw);
        }
        return Ok(Stored::Good(value));
    }
    let Some(copy) = read(&copy_of(path))? else {
        return Ok(if stored.is_some() { Stored::Damaged } else { Stored::Missing });
    };
    let Some(value) = open(&copy) else { return Ok(Stored::Damaged) };
    log::write(format!("«{}» estaba dañado o faltaba: se recuperó su copia.", name(path)));
    if stored.is_some() {
        set_aside(path);
    }
    write(path, &copy)?;
    Ok(Stored::Good(value))
}

/// Guarda algo que no se puede perder: con copia.
pub fn save(path: &Path, data: &[u8]) -> io::Result<()> {
    write(path, data)?;
    if let Err(error) = write(&copy_of(path), data) {
        log::write(format!("No se pudo guardar una copia de los datos: {error}"));
    }
    Ok(())
}

/// Borra el archivo y su copia. Si ya no estaba, también vale.
pub fn remove(path: &Path) -> io::Result<()> {
    [&copy_of(path), path].into_iter().try_for_each(|file| match insist(&WHILE_WRITING, || fs::remove_file(file)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    })
}

/// Lo que no se entiende se quita de en medio sin borrarlo.
pub fn set_aside(path: &Path) {
    let mut aside = path.as_os_str().to_owned();
    aside.push(".damaged");
    let _ = fs::rename(path, aside);
}

pub fn name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or_default().to_string_lossy()
}

fn copy_of(path: &Path) -> PathBuf {
    path.with_file_name("backup").join(path.file_name().unwrap_or_default())
}
