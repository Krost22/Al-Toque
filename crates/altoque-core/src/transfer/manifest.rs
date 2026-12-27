//! Lista de lo que se va a enviar, construida a partir de rutas locales (archivos y carpetas).

use std::collections::{HashMap, HashSet};
use std::fs::{self, Metadata};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Datelike, Utc};
use tokio_util::sync::CancellationToken;

use super::info::lost_most;
use super::{MAX_FILES, kinds, names};
use crate::error::{Code, Error, Result, codes};
use crate::hub::api::MAX_NAMES;
use crate::info::PART_EXTENSION;
use crate::protocol::messages::{Offer, OfferFile};
use crate::security::base32;
use crate::text;

#[derive(Debug, Clone)]
pub struct OutgoingFile {
    pub id: String,
    pub local_path: PathBuf,
    pub relative_path: String,
    pub size: i64,
    pub modified: Option<SystemTime>,
}

impl OutgoingFile {
    pub fn name(&self) -> &str {
        self.relative_path.rsplit('/').next().unwrap_or(&self.relative_path)
    }
}

#[derive(Debug)]
pub struct Manifest {
    pub offer: Offer,
    pub files: HashMap<String, OutgoingFile>,
    /// Lo que se eligió y no se pudo leer: sin permiso, o ya no está. No va en la oferta, y al final se dice.
    pub unreadable: Vec<String>,
}

/// Lo que pone el sistema en los discos externos: no es de nadie, y no se deja leer.
const SYSTEM_FOLDERS: [&str; 8] = [
    "System Volume Information",
    "$RECYCLE.BIN",
    "lost+found",
    ".Spotlight-V100",
    ".Trashes",
    ".fseventsd",
    ".DocumentRevisions-V100",
    ".TemporaryItems",
];

#[derive(Default)]
struct Builder {
    files: Vec<OutgoingFile>,
    offered: Vec<OfferFile>,
    empty_dirs: Vec<String>,
    top_names: HashSet<String>,
    unreadable: Vec<String>,
}

impl Manifest {
    /// Recorre el disco: hay que llamarlo fuera del hilo de la interfaz.
    pub fn build(paths: &[PathBuf], message: Option<&str>, cancel: &CancellationToken) -> Result<Self> {
        let mut builder = Builder::default();
        let mut seen = HashSet::new();
        for path in paths {
            let full = std::path::absolute(path).map_err(Error::disk)?;
            if !seen.insert(names::fold_case(&full.to_string_lossy(), names::IGNORES_CASE)) {
                continue;
            }
            // Un disco entero ("D:\") no tiene nombre propio.
            let name = full.file_name().map_or_else(
                || full.to_string_lossy().chars().filter(|c| c.is_alphanumeric()).collect(),
                |n| n.to_string_lossy().into_owned(),
            );
            let name = if name.is_empty() { "Carpeta".to_owned() } else { name };
            match fs::metadata(&full) {
                Err(_) => builder.unreadable.push(name),
                Ok(metadata) if metadata.is_dir() => {
                    let name = builder.unique_top_name(&name, false);
                    builder.walk(&full, name, cancel)?;
                }
                Ok(metadata) => {
                    let name = builder.unique_top_name(&name, true);
                    builder.add_file(full, &metadata, name)?;
                }
            }
        }
        if builder.files.is_empty() && builder.empty_dirs.is_empty() {
            let lost: Vec<_> = builder.unreadable.into_iter().map(|name| (name, Code::Borrowed(codes::UNREADABLE))).collect();
            return Err(lost_most(&lost).map_or_else(
                || Error::with(codes::IO, "No hay nada que enviar."),
                |(code, detail)| Error::Transfer { code, detail: Some(detail) },
            ));
        }
        let offer = Offer {
            session_id: base32::random_id(),
            total_size: builder.offered.iter().map(|f| f.size).sum(),
            files: builder.offered,
            dirs: (!builder.empty_dirs.is_empty()).then_some(builder.empty_dirs),
            message: message.and_then(|m| text::clean_short(m, text::MAX_MESSAGE)),
            resume: None,
        };
        let files = builder.files.into_iter().map(|f| (f.id.clone(), f)).collect();
        Ok(Self { offer, files, unreadable: builder.unreadable })
    }

    /// Los primeros nombres, para el registro del servidor de la red.
    pub fn sample_names(&self) -> Vec<String> {
        self.offer.files.iter().take(MAX_NAMES).map(|f| f.path.clone()).collect()
    }

    /// Nombre a mostrar: el primer elemento de primer nivel.
    pub fn first_name(&self) -> String {
        let first = self.offer.files.first().map(|f| &f.path).or_else(|| self.offer.dirs.as_ref()?.first());
        first.and_then(|p| p.split('/').next()).unwrap_or_default().to_owned()
    }
}

impl Builder {
    fn unique_top_name(&mut self, name: &str, is_file: bool) -> String {
        let mut candidate = name.to_owned();
        let mut n = 2;
        while !self.top_names.insert(candidate.to_lowercase()) {
            candidate = names::numbered(name, n, is_file);
            n += 1;
        }
        candidate
    }

    fn add_file(&mut self, path: PathBuf, metadata: &Metadata, relative: String) -> Result<()> {
        if self.files.len() >= MAX_FILES {
            return Err(Error::with(
                codes::TOO_LARGE,
                format!("Son más de {MAX_FILES} archivos. Comprime la carpeta y envía el .zip."),
            ));
        }
        // Lo que está a medio recibir, y lo que no es un archivo: leer una tubería se quedaría esperando para siempre.
        if relative.to_lowercase().ends_with(PART_EXTENSION) || (cfg!(unix) && !metadata.is_file()) {
            return Ok(());
        }
        let id = (self.files.len() + 1).to_string();
        let size = i64::try_from(metadata.len()).map_err(|_| Error::code(codes::TOO_LARGE))?;
        self.offered.push(OfferFile {
            file_id: id.clone(),
            size,
            modified: metadata.modified().ok().and_then(to_time),
            created: metadata.created().ok().and_then(to_time),
            mime: kinds::guess_mime(&relative).map(Into::into),
            executable: kinds::is_dangerous(&relative),
            path: relative.clone(),
        });
        self.files.push(OutgoingFile { id, local_path: path, relative_path: relative, size, modified: metadata.modified().ok() });
        Ok(())
    }

    fn walk(&mut self, root: &Path, root_name: String, cancel: &CancellationToken) -> Result<()> {
        let mut pending = vec![(root.to_owned(), root_name, 1)];
        while let Some((dir, relative, depth)) = pending.pop() {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if depth > names::MAX_DEPTH - 1 {
                return Err(Error::with(codes::TOO_LARGE, "La carpeta tiene demasiados niveles."));
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                if !dir.file_name().is_some_and(|name| SYSTEM_FOLDERS.iter().any(|system| name == *system)) {
                    self.unreadable.push(relative);
                }
                continue;
            };
            let mut is_empty = true;
            for entry in entries {
                is_empty = false;
                let Ok(entry) = entry else {
                    self.unreadable.push(relative.clone());
                    break;
                };
                let child = format!("{relative}/{}", entry.file_name().to_string_lossy());
                let metadata = match entry.metadata() {
                    Ok(metadata) => metadata,
                    // Lo borraron mientras tanto.
                    Err(error) if error.kind() == ErrorKind::NotFound => continue,
                    Err(_) => {
                        self.unreadable.push(child);
                        continue;
                    }
                };
                // Los enlaces se omiten: evita bucles y salir de la carpeta.
                if metadata.is_symlink() || is_reparse_link(&metadata) {
                    continue;
                }
                if metadata.is_dir() {
                    pending.push((entry.path(), child, depth + 1));
                } else {
                    self.add_file(entry.path(), &metadata, child)?;
                }
            }
            if is_empty {
                self.empty_dirs.push(relative);
            }
        }
        Ok(())
    }
}

/// Las uniones de Windows ("junctions") no son enlaces simbólicos, pero también salen de la carpeta. Los archivos de
/// OneDrive son puntos de análisis y sí se envían.
fn is_reparse_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const DIRECTORY_REPARSE_POINT: u32 = 0x410;
        const RECALL: u32 = 0x0040_0000 | 0x0004_0000;
        let attributes = metadata.file_attributes();
        attributes & DIRECTORY_REPARSE_POINT == DIRECTORY_REPARSE_POINT && attributes & RECALL == 0 && !metadata.is_dir()
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

fn to_time(time: SystemTime) -> Option<DateTime<Utc>> {
    Some(DateTime::<Utc>::from(time)).filter(|t| (1980..=2200).contains(&t.year()))
}
