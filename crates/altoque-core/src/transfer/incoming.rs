//! Un archivo en recepción: se escribe como `.altoque-part`, se verifica su SHA-256 y solo entonces se renombra a su
//! nombre final, con la marca de origen ya aplicada. Las operaciones nunca siguen enlaces ni salen del destino.

use std::collections::{HashSet, VecDeque};
use std::fs::{self, File, FileTimes, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use chrono::Datelike;
use fs4::FileExt;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};

use super::plan::PlannedFile;
use super::{names, origin};
use crate::error::{Error, Result, codes};
use crate::info::PART_EXTENSION;
use crate::log;
use crate::protocol::messages::FileEnd;
use crate::security::same_bytes;
use crate::storage::ConflictPolicy;

/// Un renombrado final a la vez en todo el proceso: dos que terminan juntos con el mismo nombre no se pisan.
static FINALIZE: Mutex<()> = Mutex::new(());

/// Entre crear un temporal y reservarlo, nadie debe tomarlo por abandonado.
static CREATING: Mutex<()> = Mutex::new(());

/// Lo que este programa está recibiendo, por su etiqueta. Un archivo se cierra antes de ponerle su nombre, y cerrado parece
/// abandonado: otra recepción que empezara en ese instante lo borraría ya entero.
static ALIVE: Mutex<Vec<String>> = Mutex::new(Vec::new());

const SWEEP_LIMIT: usize = 20_000;

/// Mientras exista, los temporales con esa etiqueta son de alguien.
struct Alive(String);

impl Alive {
    fn new(tag: &str) -> Self {
        let tag = tag.to_ascii_lowercase();
        ALIVE.lock().push(tag.clone());
        Self(tag)
    }
}

impl Drop for Alive {
    fn drop(&mut self) {
        let mut alive = ALIVE.lock();
        if let Some(at) = alive.iter().position(|tag| *tag == self.0) {
            alive.swap_remove(at);
        }
    }
}

fn is_link(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_symlink())
}

/// Crea las carpetas intermedias comprobando cada nivel; falla si alguno es un enlace o un archivo.
pub fn ensure_directories(root: &Path, components: &[String]) -> Result<()> {
    fs::create_dir_all(root).map_err(Error::disk)?;
    let mut current = root.to_owned();
    for component in components {
        current.push(component);
        match current.symlink_metadata() {
            Ok(m) if m.is_symlink() => return Err(Error::with(codes::IO, "La ruta pasa por un enlace simbólico.")),
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(Error::with(codes::IO, "Ya existe un archivo con el nombre de una carpeta.")),
            Err(_) => match fs::create_dir(&current) {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(Error::disk(e)),
                _ => {}
            },
        }
    }
    Ok(())
}

fn partial_path(final_path: &Path, tag: &str) -> PathBuf {
    let name = final_path.file_name().unwrap_or_default().to_string_lossy();
    final_path.with_file_name(names::temporary(&name, &format!(".{tag}{PART_EXTENSION}")))
}

/// Marca un temporal como ocupado mientras siga abierto: así se distingue lo que alguien está escribiendo de lo que dejó
/// a medias un cierre brusco. En Windows basta con tenerlo abierto. La 0.2.2 los marca igual.
pub fn reserve(file: &File) {
    // Donde no se puede (algunas unidades de red) se sigue sin marca.
    #[cfg(unix)]
    let _ = file.try_lock();
    #[cfg(windows)]
    let _ = file;
}

fn create_temporary(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o644);
    create_reserved(&options, path)
}

/// Crea un temporal ya reservado. En dos pasos, `sweep` podría borrarlo justo antes de la marca.
pub fn create_reserved(options: &OpenOptions, path: &Path) -> io::Result<File> {
    let _creating = CREATING.lock();
    options.open(path).inspect(reserve)
}

/// Borra un temporal si nadie lo está escribiendo: se fue la luz o se cerró la app a la fuerza.
fn discard_abandoned(path: &Path) -> bool {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    let _creating = CREATING.lock();
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let is_alive = split_temporary(&name).is_some_and(|(_, tag)| ALIVE.lock().iter().any(|alive| alive == tag));
    let abandoned = !is_alive && !is_link(path) && options.open(path).is_ok_and(|file| cfg!(windows) || file.try_lock().is_ok());
    abandoned && fs::remove_file(path).is_ok()
}

/// El nombre final y la etiqueta de un temporal: "foto.jpg.<etiqueta>.altoque-part".
fn split_temporary(name: &str) -> Option<(&str, &str)> {
    let (name, tag) = name.strip_suffix(PART_EXTENSION)?.rsplit_once('.')?;
    (!tag.is_empty() && tag.len() <= 16 && tag.bytes().all(|b| b.is_ascii_alphanumeric())).then_some((name, tag))
}

/// Los nombres (en minúsculas) de lo que se está recibiendo ahora en una carpeta. De paso borra lo abandonado.
pub fn names_in_use(dir: &Path) -> HashSet<String> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let used = entries.filter_map(|entry| {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let (name, _) = split_temporary(&name)?;
        (!discard_abandoned(&entry.path())).then(|| name.to_owned())
    });
    used.collect()
}

/// Borra los temporales abandonados de una carpeta y de lo que hay dentro. Mira un número razonable de elementos: puede
/// que alguien haya elegido una carpeta enorme.
pub fn sweep(root: &Path) {
    let mut pending = VecDeque::from([root.to_owned()]);
    let mut left = SWEEP_LIMIT;
    while let Some(dir) = pending.pop_front() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if left == 0 {
                return;
            }
            left -= 1;
            // `file_type` no sigue enlaces.
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                pending.push_back(entry.path());
            } else if split_temporary(&entry.file_name().to_string_lossy()).is_some() && discard_abandoned(&entry.path()) {
                log::write("Se borró lo que quedó de una recepción a medias.");
            }
        }
    }
}

pub struct IncomingFile {
    plan: PlannedFile,
    root: PathBuf,
    policy: ConflictPolicy,
    partial: PathBuf,
    file: Option<File>,
    hash: Sha256,
    pub written: i64,
    /// Bytes escritos desde la última vez que se mandaron a disco.
    unsynced: usize,
    syncing: Option<JoinHandle<()>>,
    finished: bool,
    _alive: Alive,
}

/// Cada cuánto se manda a disco lo escrito, en segundo plano: en una memoria USB lenta, dejarlo todo para el final haría
/// esperar minutos después de llegar al 100 %.
const SYNC_EVERY: usize = 256 << 20;

impl IncomingFile {
    /// `tag` es parte del id de la sesión: cada recepción tiene su propio temporal, así dos personas que mandan a la vez
    /// un archivo con el mismo nombre no se pisan.
    pub fn create(plan: PlannedFile, root: &Path, policy: ConflictPolicy, tag: &str) -> Result<Self> {
        ensure_directories(root, &plan.components[..plan.components.len() - 1])?;
        let partial = partial_path(&plan.final_path, tag);
        if is_link(&partial) {
            return Err(Error::with(codes::IO, "Hay un enlace en lugar del archivo temporal."));
        }
        let alive = Alive::new(tag);
        // Restos de un intento anterior de esta misma sesión.
        let _ = fs::remove_file(&partial);
        let file = create_temporary(&partial).map_err(Error::disk)?;
        let size = plan.offer.size;
        let this = Self {
            plan,
            root: root.to_owned(),
            policy,
            partial,
            file: Some(file),
            hash: Sha256::new(),
            written: 0,
            unsynced: 0,
            syncing: None,
            finished: false,
            _alive: alive,
        };
        // Reservar el espacio avisa antes si no alcanza. Si el sistema de archivos no sabe reservar, no pasa nada.
        if size > 0
            && let Some(Err(error)) = this.file.as_ref().map(|f| FileExt::allocate(f, size as u64))
            && crate::error::is_disk_full(&error)
        {
            return Err(Error::disk(error));
        }
        Ok(this)
    }

    pub fn size(&self) -> i64 {
        self.plan.offer.size
    }

    pub fn write(&mut self, data: &[u8]) -> Result<()> {
        let file = self.file.as_mut().ok_or(Error::Closed)?;
        file.write_all(data).map_err(Error::disk)?;
        // Se cuenta (y entra al hash) solo lo que quedó escrito: si se corta a mitad, se retoma desde aquí.
        self.hash.update(data);
        self.written += data.len() as i64;
        self.unsynced += data.len();
        if self.unsynced >= SYNC_EVERY {
            self.unsynced = 0;
            if let Some(previous) = self.syncing.take() {
                let _ = previous.join();
            }
            self.syncing = file.try_clone().ok().map(|copy| std::thread::spawn(move || drop(copy.sync_data())));
        }
        Ok(())
    }

    /// Antes de seguir tras un corte: la posición vuelve al final de lo contado.
    pub fn rewind(&mut self) -> Result<()> {
        let written = self.written as u64;
        self.file.as_mut().ok_or(Error::Closed)?.seek(SeekFrom::Start(written)).map(drop).map_err(Error::disk)
    }

    /// Verifica tamaño y hash antes de guardarlo. Devuelve la ruta final.
    pub fn complete(self, end: &FileEnd, sender_id: &str) -> Result<PathBuf> {
        if end.size != self.size() {
            return Err(Error::with(codes::HASH_MISMATCH, "Tamaño distinto al declarado."));
        }
        let actual = hex::encode(self.hash.clone().finalize());
        if !same_bytes(actual.as_bytes(), end.sha256.to_ascii_lowercase().as_bytes()) {
            return Err(Error::with(codes::HASH_MISMATCH, "El hash no coincide."));
        }
        self.keep(sender_id)
    }

    /// Sincroniza a disco, marca el origen y renombra. Devuelve la ruta final.
    pub fn keep(mut self, sender_id: &str) -> Result<PathBuf> {
        if self.written != self.size() {
            return Err(Error::with(codes::HASH_MISMATCH, "Tamaño distinto al declarado."));
        }
        let actual = hex::encode(std::mem::take(&mut self.hash).finalize());
        let file = self.file.take().ok_or(Error::Closed)?;
        if let Some(syncing) = self.syncing.take() {
            let _ = syncing.join();
        }
        // La marca va antes que las fechas (escribirla cambia la de modificación), y las fechas antes de renombrar:
        // después, el antivirus puede tener el archivo abierto.
        origin::mark(&self.partial, sender_id);
        let _ = file.set_times(self.times());
        file.sync_all().map_err(Error::disk)?;
        drop(file);

        let _one_at_a_time = FINALIZE.lock();
        // Exactamente lo mismo ya está con ese nombre (se volvió a mandar, o un reintento): no se crea otra copia.
        if self.policy != ConflictPolicy::Replace {
            let candidates = self.plan.wanted_path.iter().chain([&self.plan.final_path]);
            if let Some(existing) = candidates.into_iter().find(|p| has_same_content(p, self.size(), &actual)).cloned() {
                return Ok(existing);
            }
        }
        let mut target = self.plan.final_path.clone();
        let exists = target.symlink_metadata();
        let replace = self.policy == ConflictPolicy::Replace && exists.as_ref().is_ok_and(|m| m.is_file());
        if exists.is_ok() && !replace {
            if self.policy == ConflictPolicy::Skip {
                return Err(Error::code(codes::SKIPPED));
            }
            // Apareció entre la aceptación y el final: se busca otro nombre libre.
            target = next_free_name(&target)?;
        }
        if !names::is_inside(&self.root, &target) {
            return Err(Error::with(codes::IO, "Ruta fuera del destino."));
        }
        move_with_retry(&self.partial, &target, replace)?;
        self.finished = true;
        Ok(target)
    }

    fn times(&self) -> FileTimes {
        let valid =
            |t: Option<chrono::DateTime<chrono::Utc>>| t.filter(|t| (1980..=2200).contains(&t.year())).map(SystemTime::from);
        let mut times = FileTimes::new();
        if let Some(modified) = valid(self.plan.offer.modified) {
            times = times.set_modified(modified);
        }
        #[cfg(windows)]
        if let Some(created) = valid(self.plan.offer.created) {
            times = std::os::windows::fs::FileTimesExt::set_created(times, created);
        }
        #[cfg(target_os = "macos")]
        if let Some(created) = valid(self.plan.offer.created) {
            times = std::os::macos::fs::FileTimesExt::set_created(times, created);
        }
        times
    }
}

impl Drop for IncomingFile {
    /// Descarta el temporal si no se completó.
    fn drop(&mut self) {
        self.file = None;
        if let Some(syncing) = self.syncing.take() {
            let _ = syncing.join();
        }
        if !self.finished {
            let _ = fs::remove_file(&self.partial);
        }
    }
}

fn has_same_content(path: &Path, size: i64, sha256: &str) -> bool {
    let check = || -> io::Result<bool> {
        let metadata = path.symlink_metadata()?;
        if !metadata.is_file() || metadata.len() != size as u64 {
            return Ok(false);
        }
        let mut file = File::open(path)?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 1 << 20];
        loop {
            match file.read(&mut buffer)? {
                0 => return Ok(hex::encode(hash.finalize()) == sha256),
                n => hash.update(&buffer[..n]),
            }
        }
    };
    check().unwrap_or(false)
}

fn next_free_name(path: &Path) -> Result<PathBuf> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    (1..10_000)
        .map(|i| path.with_file_name(names::numbered(&name, i, true)))
        .find(|p| p.symlink_metadata().is_err())
        .ok_or_else(|| Error::with(codes::IO, "No hay nombre libre."))
}

/// En Windows el antivirus suele abrir el archivo recién cerrado para analizarlo; mientras tanto el renombrado falla con
/// "archivo en uso". Se reintenta unas veces antes de darlo por perdido.
fn move_with_retry(from: &Path, to: &Path, replace: bool) -> Result<()> {
    for attempt in 1.. {
        let moved = if replace { fs::rename(from, to) } else { rename_new(from, to) };
        match moved {
            Ok(()) => return Ok(()),
            Err(e) if attempt == 6 || e.kind() == io::ErrorKind::AlreadyExists => return Err(Error::disk(e)),
            Err(_) => std::thread::sleep(Duration::from_millis(150 * attempt)),
        }
    }
    unreachable!("el bucle siempre termina con un resultado")
}

/// Renombra sin pisar nunca un archivo existente (`fs::rename` sí lo pisa).
#[cfg(windows)]
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |path: &Path| -> io::Result<Vec<u16>> {
        let path = std::path::absolute(path)?;
        // Con el prefijo no hay límite de 260 caracteres. Las rutas de red ya empiezan por dos barras.
        let prefix = if path.as_os_str().as_encoded_bytes().starts_with(br"\\") { "" } else { r"\\?\" };
        Ok(prefix.encode_utf16().chain(path.as_os_str().encode_wide()).chain([0]).collect())
    };
    let (from, to) = (wide(from)?, wide(to)?);
    // SAFETY: las dos cadenas terminan en cero y viven durante la llamada.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Renombra sin pisar nunca un archivo existente (`fs::rename` sí lo pisa).
#[cfg(not(windows))]
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    // Crear un segundo nombre falla si ya existe; donde no se puede (FAT, Android) queda la comprobación previa.
    match fs::hard_link(from, to) {
        Ok(()) => fs::remove_file(from),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        Err(_) if to.symlink_metadata().is_ok() => Err(io::ErrorKind::AlreadyExists.into()),
        Err(_) => fs::rename(from, to),
    }
}
