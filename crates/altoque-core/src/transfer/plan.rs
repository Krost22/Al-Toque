//! Valida una oferta y decide dónde iría cada archivo.
//!
//! Toda la oferta se rechaza ante cualquier anomalía: identificadores repetidos, rutas maliciosas o tamaños
//! inconsistentes.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{MAX_FILES, incoming, kinds, names};
use crate::error::{Error, Result, codes};
use crate::hub::api::MAX_NAMES;
use crate::protocol::messages::{Offer, OfferFile};
use crate::security::base32;
use crate::storage::ConflictPolicy;
use crate::text;

const MAX_FILE_SIZE: i64 = 1 << 50;

#[derive(Debug, Clone)]
pub struct PlannedFile {
    pub offer: OfferFile,
    /// Ruta relativa ya saneada y, si hizo falta, renombrada.
    pub components: Vec<String>,
    pub final_path: PathBuf,
    /// Si hubo que renombrarlo porque el nombre estaba ocupado, la ruta que tenía antes: si ahí ya está exactamente el
    /// mismo contenido, no se guarda otra copia.
    pub wanted_path: Option<PathBuf>,
    pub dangerous: bool,
    /// Tenía caracteres ocultos o una doble extensión engañosa.
    pub misleading: bool,
    /// No se recibe: ya existe y la política es omitir, o el usuario lo desmarcó.
    pub skip: bool,
}

impl PlannedFile {
    pub fn name(&self) -> &str {
        self.components.last().map_or("", String::as_str)
    }

    pub fn display_path(&self) -> String {
        self.components.join("/")
    }
}

#[derive(Debug, Clone)]
pub struct ReceivePlan {
    pub root: PathBuf,
    pub files: Vec<PlannedFile>,
    pub dirs: Vec<Vec<String>>,
    pub message: Option<String>,
}

fn bad(detail: impl Into<String>) -> Error {
    Error::with(codes::BAD_MANIFEST, detail)
}

fn is_valid_file_id(id: &str) -> bool {
    (1..=16).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

impl ReceivePlan {
    pub fn build(offer: &Offer, root: &Path, policy: ConflictPolicy, windows_rules: bool) -> Result<Self> {
        if !base32::is_valid(&offer.session_id, 26) {
            return Err(bad("identificador de sesión inválido"));
        }
        let offered_dirs = offer.dirs.as_deref().unwrap_or_default();
        if offer.files.len() > MAX_FILES || offered_dirs.len() > MAX_FILES {
            return Err(bad("demasiados archivos"));
        }
        if offer.files.is_empty() && offered_dirs.is_empty() {
            return Err(bad("oferta vacía"));
        }
        let validate = |path: &str| {
            names::validate(path, windows_rules).map_err(|e| {
                let preview: String = path.chars().filter(|c| !c.is_control()).take(80).collect();
                bad(format!("nombre no válido ({e}): {preview}"))
            })
        };

        let mut ids = HashSet::new();
        let mut total = 0i64;
        let mut files = Vec::with_capacity(offer.files.len());
        for file in &offer.files {
            if !is_valid_file_id(&file.file_id) || !ids.insert(&file.file_id) {
                return Err(bad("identificador de archivo repetido o inválido"));
            }
            if !(0..=MAX_FILE_SIZE).contains(&file.size) {
                return Err(bad("tamaño inválido"));
            }
            total = total.checked_add(file.size).ok_or_else(|| bad("tamaño inválido"))?;
            if file.mime.as_deref().is_some_and(|m| m.len() > 128) {
                return Err(bad("tipo MIME inválido"));
            }
            files.push((file, validate(&file.path)?));
        }
        if total != offer.total_size {
            return Err(bad("el tamaño total no coincide"));
        }
        let dirs = offered_dirs.iter().map(|d| validate(d).map(|c| c.components)).collect::<Result<Vec<_>>>()?;

        // Rutas únicas y sin conflictos entre archivo y carpeta ("a" como archivo y "a/b" a la vez).
        let ignore_case = windows_rules || names::IGNORES_CASE;
        let key = |parts: &[String]| names::fold_case(&parts.join("/"), ignore_case);
        let mut file_paths = HashSet::new();
        let mut dir_paths = HashSet::new();
        for (_, name) in &files {
            if !file_paths.insert(key(&name.components)) {
                return Err(bad("hay dos archivos con la misma ruta"));
            }
            dir_paths.extend((1..name.components.len()).map(|i| key(&name.components[..i])));
        }
        for dir in &dirs {
            dir_paths.extend((1..=dir.len()).map(|i| key(&dir[..i])));
        }
        if !file_paths.is_disjoint(&dir_paths) {
            return Err(bad("un archivo y una carpeta comparten nombre"));
        }

        let root = std::path::absolute(root).map_err(Error::disk)?;
        let combine = |parts: &[String]| names::combine(&root, parts).ok_or_else(|| bad("ruta fuera del destino"));
        let renames = if policy == ConflictPolicy::Rename {
            let tops = files.iter().map(|(_, n)| &n.components).chain(&dirs).map(|c| (c[0].as_str(), c.len() == 1));
            plan_renames(&root, tops, ignore_case)
        } else {
            HashMap::new()
        };
        let rename = |parts: &[String]| {
            let mut parts = parts.to_vec();
            if let Some(new) = renames.get(&names::fold_case(&parts[0], ignore_case)) {
                parts[0].clone_from(new);
            }
            parts
        };

        let planned = files
            .into_iter()
            .map(|(file, name)| {
                let components = rename(&name.components);
                let final_path = combine(&components)?;
                let last = components.last().map_or("", String::as_str);
                Ok(PlannedFile {
                    dangerous: kinds::is_dangerous(last),
                    misleading: name.had_hidden || kinds::has_misleading_extension(last),
                    skip: policy == ConflictPolicy::Skip && final_path.symlink_metadata().is_ok(),
                    wanted_path: if components == name.components { None } else { Some(combine(&name.components)?) },
                    offer: file.clone(),
                    final_path,
                    components,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let dirs: Vec<_> = dirs.iter().map(|d| rename(d)).collect();
        for dir in &dirs {
            combine(dir)?;
        }
        let message = offer.message.as_deref().and_then(|m| text::clean_short(m, text::MAX_MESSAGE));
        Ok(Self { root, files: planned, dirs, message })
    }

    /// Marca para no recibir los archivos que el usuario desmarcó.
    pub fn skip(&mut self, file_ids: &HashSet<String>) {
        for file in self.files.iter_mut().filter(|f| file_ids.contains(&f.offer.file_id)) {
            file.skip = true;
        }
    }

    pub fn accepted(&self) -> impl Iterator<Item = &PlannedFile> {
        self.files.iter().filter(|f| !f.skip)
    }

    pub fn accepted_bytes(&self) -> i64 {
        self.accepted().map(|f| f.offer.size).sum()
    }

    pub fn total_bytes(&self) -> i64 {
        self.files.iter().map(|f| f.offer.size).sum()
    }

    pub fn has_dangerous(&self) -> bool {
        self.files.iter().any(|f| f.dangerous)
    }

    /// Los primeros nombres, para el registro del servidor de la red.
    pub fn sample_names(&self) -> Vec<String> {
        self.files.iter().take(MAX_NAMES).map(PlannedFile::display_path).collect()
    }

    pub fn first_name(&self) -> String {
        self.files.first().map(|f| &f.components).or(self.dirs.first()).map(|c| c[0].clone()).unwrap_or_default()
    }

    /// Dónde queda lo recibido: la carpeta de primer nivel si todo va dentro de una sola; si no, la raíz.
    pub fn destination(&self) -> PathBuf {
        let mut tops = self.files.iter().map(|f| &f.components).chain(&self.dirs).map(|c| (c.len() > 1).then(|| &c[0]));
        match tops.next() {
            Some(Some(first)) if tops.all(|t| t == Some(first)) => self.root.join(first),
            _ => self.root.clone(),
        }
    }
}

/// Si "Proyecto" o "foto.jpg" ya existen en destino, el elemento de primer nivel pasa a "Proyecto (1)" o
/// "foto (1).jpg": un envío repetido nunca pisa nada.
fn plan_renames<'a>(root: &Path, tops: impl Iterator<Item = (&'a str, bool)>, ignore_case: bool) -> HashMap<String, String> {
    let fold = |name: &str| names::fold_case(name, ignore_case);
    let mut seen = HashSet::new();
    let tops: Vec<_> = tops.filter(|(name, _)| seen.insert(fold(name))).collect();
    let mut taken = seen;
    let receiving = incoming::names_in_use(root);
    let on_disk = |name: &str| root.join(name).symlink_metadata().is_ok() || receiving.contains(&name.to_lowercase());
    let mut renames = HashMap::new();
    for (name, is_file) in tops {
        if on_disk(name)
            && let Some(free) =
                (1..10_000).map(|i| names::numbered(name, i, is_file)).find(|c| !taken.contains(&fold(c)) && !on_disk(c))
        {
            taken.insert(fold(&free));
            renames.insert(fold(name), free);
        }
    }
    renames
}

/// Lo que falta para que quepa (con un margen), o `None` si cabe.
pub fn missing_space(plan: &ReceivePlan) -> Option<i64> {
    // La carpeta puede no existir todavía: se mira la más cercana que sí.
    let existing = plan.root.ancestors().find(|p| p.is_dir())?;
    let free = i64::try_from(fs4::available_space(existing).ok()?).unwrap_or(i64::MAX);
    let needed = plan.accepted_bytes().saturating_add(plan.accepted_bytes() / 20);
    (needed > free).then(|| needed - free)
}
