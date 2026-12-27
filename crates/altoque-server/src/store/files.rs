//! Cambios en la carpeta de un almacén. Solo los hace quien administra; borrar y reemplazar dejan lo anterior en la papelera.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use altoque_core::secure_file;
use altoque_core::transfer::{self, names};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::index::TRASH_DIR;
use crate::failure::{Failure, Result};

const TRASH_DAYS: i64 = 30;
const NOTE: &str = "info.json";

/// Qué hacer si ya hay algo con ese nombre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Conflict {
    /// No hacer nada y decirlo.
    #[default]
    Ask,
    Replace,
    Rename,
}

/// La ruta en disco de algo nuevo. Los nombres tienen que servir también en Windows: ahí se van a descargar.
pub fn locate(root: &Path, path: &str) -> Result<PathBuf> {
    let clean = names::validate(path).map_err(|e| Failure::bad("name", e))?;
    if clean.components.iter().any(|c| c.starts_with('.')) {
        return Err(Failure::bad("name", "Ese nombre empieza por punto."));
    }
    resolve(root, &clean.components.join("/"))
}

/// La ruta en disco de algo que ya está en el almacén.
pub fn resolve(root: &Path, path: &str) -> Result<PathBuf> {
    let components: Vec<String> = path.split('/').map(Into::into).collect();
    let target = names::combine(root, &components).ok_or_else(|| Failure::bad("name", "Ruta fuera del almacén."))?;
    // Ningún tramo puede ser un enlace que lleve a otra parte.
    for part in target.ancestors().take_while(|p| *p != root) {
        if part.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
            return Err(Failure::bad("name", "La ruta pasa por un enlace."));
        }
    }
    Ok(target)
}

/// ¿Hay ahí un archivo de ese tamaño y esa fecha? Una subida puede llegar entera y perderse la respuesta en un corte: al
/// repetirla, así se sabe que ya está. Hay discos que guardan la fecha de dos en dos segundos.
pub fn is_there(target: &Path, size: u64, modified: SystemTime) -> bool {
    let near = |at: SystemTime| at.duration_since(modified).unwrap_or_else(|e| e.duration()) <= Duration::from_secs(2);
    target.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() == size && m.modified().is_ok_and(near))
}

/// Deja `from` en `to` según lo que se haya elegido para los nombres repetidos. Devuelve dónde quedó.
pub fn place(root: &Path, from: &Path, to: &Path, conflict: Conflict) -> Result<PathBuf> {
    let mut target = to.to_owned();
    if to.symlink_metadata().is_ok() && !same_file(from, to) {
        match conflict {
            Conflict::Ask => {
                let same = from.symlink_metadata().is_ok_and(|m| m.modified().is_ok_and(|at| is_there(to, m.len(), at)));
                return Err(if same { Failure::already_there() } else { Failure::conflict() });
            }
            Conflict::Replace => drop(discard(root, to)?),
            Conflict::Rename => {
                let name = to.file_name().unwrap_or_default().to_string_lossy();
                let is_file = !from.is_dir();
                target = (1..10_000)
                    .map(|i| to.with_file_name(names::numbered(&name, i, is_file)))
                    .find(|p| p.symlink_metadata().is_err())
                    .ok_or_else(Failure::conflict)?;
            }
        }
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(from, &target)?;
    Ok(target)
}

/// En Windows y macOS, cambiar solo mayúsculas apunta al mismo archivo.
fn same_file(a: &Path, b: &Path) -> bool {
    names::IGNORES_CASE && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

// ── Papelera ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Discarded {
    #[serde(default)]
    pub id: String,
    /// Dónde estaba.
    pub path: String,
    pub dir: bool,
    pub size: i64,
    pub at: DateTime<Utc>,
}

fn size_of(path: &Path) -> i64 {
    let Ok(meta) = path.symlink_metadata() else { return 0 };
    if !meta.is_dir() {
        return meta.len() as i64;
    }
    fs::read_dir(path).into_iter().flatten().flatten().map(|e| size_of(&e.path())).sum()
}

/// Mueve algo a la papelera del almacén.
pub fn discard(root: &Path, target: &Path) -> Result<Discarded> {
    let meta = target.symlink_metadata().map_err(|_| Failure::gone())?;
    let relative = target.strip_prefix(root).map_err(|_| Failure::bad("name", "Ruta fuera del almacén."))?;
    let path = relative.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
    let id = format!("{}-{}", Utc::now().format("%Y%m%d%H%M%S"), hex::encode(rand::random::<[u8; 4]>()));
    let bin = root.join(TRASH_DIR).join(&id);
    fs::create_dir_all(&bin)?;
    hide(&root.join(TRASH_DIR));
    let note = Discarded { id, path, dir: meta.is_dir(), size: size_of(target), at: Utc::now() };
    secure_file::write(&bin.join(NOTE), &serde_json::to_vec(&note).map_err(io::Error::other)?)?;
    if let Err(error) = fs::rename(target, bin.join("contenido")) {
        let _ = fs::remove_dir_all(&bin);
        return Err(error.into());
    }
    Ok(note)
}

/// Que la papelera no estorbe a quien abre la carpeta con el explorador.
fn hide(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW};
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: la cadena termina en cero y vive durante la llamada.
        unsafe { SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_HIDDEN) };
    }
    #[cfg(not(windows))]
    let _ = path; // En los demás sistemas basta el punto del principio.
}

/// Lo último que se borró va primero.
pub fn trash(root: &Path) -> Vec<Discarded> {
    let mut list: Vec<_> = fs::read_dir(root.join(TRASH_DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let note: Discarded = serde_json::from_slice(&fs::read(entry.path().join(NOTE)).ok()?).ok()?;
            Some(Discarded { id: entry.file_name().into_string().ok()?, ..note })
        })
        .collect();
    list.sort_by_key(|d| std::cmp::Reverse(d.at));
    list
}

fn find_discarded(root: &Path, id: &str) -> Result<Discarded> {
    trash(root).into_iter().find(|d| d.id == id).ok_or_else(Failure::gone)
}

/// Devuelve algo a su lugar; si ya hay otra cosa con ese nombre, queda al lado.
pub fn restore(root: &Path, id: &str) -> Result<()> {
    let note = find_discarded(root, id)?;
    let bin = root.join(TRASH_DIR).join(&note.id);
    place(root, &bin.join("contenido"), &locate(root, &note.path)?, Conflict::Rename)?;
    let _ = fs::remove_dir_all(bin);
    Ok(())
}

/// Borra para siempre algo de la papelera, o todo.
pub fn purge(root: &Path, id: Option<&str>) -> Result<()> {
    let bin = root.join(TRASH_DIR);
    match id {
        Some(id) => fs::remove_dir_all(bin.join(find_discarded(root, id)?.id))?,
        None if bin.is_dir() => fs::remove_dir_all(bin)?,
        None => {}
    }
    Ok(())
}

/// Lo borrado hace más de un mes se va solo.
pub fn tidy(root: &Path) {
    let limit = Utc::now() - chrono::Duration::days(TRASH_DAYS);
    for old in trash(root).iter().filter(|d| d.at < limit) {
        let _ = purge(root, Some(&old.id));
    }
}

// ── Subidas ─────────────────────────────────────────────────────────────────────

/// Un archivo que se está subiendo. Si no se termina, no deja nada.
pub struct Upload {
    partial: PathBuf,
    pub file: tokio::fs::File,
    done: bool,
}

impl Upload {
    pub async fn create(target: &Path) -> Result<Self> {
        let dir = target.parent().ok_or_else(|| Failure::bad("name", "Ruta sin carpeta."))?;
        tokio::fs::create_dir_all(dir).await?;
        let tag = hex::encode(rand::random::<[u8; 6]>());
        let partial = dir.join(format!(".{tag}{}", altoque_core::info::PART_EXTENSION));
        // Todo en un paso: la limpieza que corre al abrir el almacén no puede tomarlo por abandonado.
        let path = partial.clone();
        let create = move || transfer::create_reserved(fs::File::options().write(true).create_new(true), &path);
        let file = tokio::task::spawn_blocking(create).await.map_err(io::Error::other)??;
        Ok(Self { partial, file: file.into(), done: false })
    }

    /// Lo escribe en disco, le pone su fecha y lo deja con su nombre.
    pub async fn finish(
        mut self,
        root: PathBuf,
        target: PathBuf,
        modified: Option<SystemTime>,
        conflict: Conflict,
    ) -> Result<PathBuf> {
        let file = self.file.try_clone().await?.into_std().await;
        let partial = self.partial.clone();
        let placed = tokio::task::spawn_blocking(move || {
            if let Some(modified) = modified {
                let _ = file.set_modified(modified);
            }
            file.sync_all()?;
            drop(file);
            place(&root, &partial, &target, conflict)
        });
        let placed = placed.await.map_err(io::Error::other)??;
        self.done = true;
        Ok(placed)
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        if !self.done {
            let _ = fs::remove_file(&self.partial);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    /// Al abrir un almacén se borra lo que quedó a medias de otra vez, y puede coincidir con la primera subida.
    #[tokio::test(flavor = "multi_thread")]
    async fn limpiar_no_se_lleva_lo_que_se_esta_subiendo() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        let stop = AtomicBool::new(false);
        let failed = std::thread::scope(|threads| {
            for _ in 0..2 {
                threads.spawn(|| {
                    while !stop.load(Ordering::Relaxed) {
                        transfer::sweep(&root);
                    }
                });
            }
            let failed = tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(async {
                    let mut failed = Vec::new();
                    for i in 0..400 {
                        let target = root.join(format!("{i}.txt"));
                        let upload = Upload::create(&target).await.unwrap();
                        if upload.finish(root.clone(), target.clone(), None, Conflict::Ask).await.is_err() || !target.exists() {
                            failed.push(i);
                        }
                    }
                    failed
                })
            });
            stop.store(true, Ordering::Relaxed);
            failed
        });
        assert!(failed.is_empty(), "se perdieron {} de 400: {failed:?}", failed.len());
    }
}
