//! Lo que hay en un almacén, en memoria: así buscar y filtrar es inmediato aunque haya miles de archivos.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;

use altoque_core::hub::api::{SelectedFile, SortBy, StoreItem, StorePage, StoreQuery};
use altoque_core::info::PART_EXTENSION;
use altoque_core::transfer::{kinds, names};
use altoque_core::{text, thumbs};
use chrono::{DateTime, Utc};

const MAX_ENTRIES: usize = 200_000;
const MAX_DEPTH: usize = 64;
/// La papelera vive dentro de cada almacén (borrar y recuperar es solo mover) y nunca se muestra.
pub const TRASH_DIR: &str = ".altoque-papelera";

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub dir: bool,
    /// En una carpeta, lo que suman sus archivos.
    pub size: i64,
    pub files: usize,
    pub modified: DateTime<Utc>,
    pub added: DateTime<Utc>,
    pub kind: &'static str,
    /// La ruta sin tildes ni mayúsculas, para buscar y ordenar.
    key: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct Index {
    /// Por ruta relativa, con "/".
    pub entries: BTreeMap<String, Entry>,
    pub kinds: BTreeMap<String, usize>,
    pub files: usize,
    pub bytes: i64,
    pub updated: Option<DateTime<Utc>>,
}

/// Qué se admite en un almacén: familias ("image") o extensiones (".pdf"). Vacío = todo.
pub fn is_allowed(only: &[String], name: &str) -> bool {
    only.is_empty() || {
        let (family, extension) = (kinds::categorize(name).family(), format!(".{}", kinds::extension(name)));
        only.iter().any(|o| o == family || *o == extension)
    }
}

/// Lo que ponen los sistemas operativos por su cuenta, lo oculto y lo que está a medio subir.
fn is_noise(name: &str) -> bool {
    name.starts_with(['.', '~'])
        || name.ends_with(PART_EXTENSION)
        || ["desktop.ini", "thumbs.db", "$recycle.bin", "system volume information"].contains(&name.to_lowercase().as_str())
}

/// Recorre la carpeta. `added` dice cuándo apareció lo que ya se conocía; lo demás es nuevo desde `now`, o desde su fecha si
/// `first` (la primera vez que se mira la carpeta).
pub fn scan(root: &Path, only: &[String], added: &HashMap<String, DateTime<Utc>>, first: bool) -> Index {
    let now = Utc::now();
    let mut index = Index::default();
    let mut pending = vec![(root.to_path_buf(), String::new(), 0)];
    while let Some((dir, prefix, depth)) = pending.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let (Ok(name), Ok(meta)) = (entry.file_name().into_string(), entry.metadata()) else { continue };
            // Los enlaces no se siguen: podrían sacar a la luz cualquier carpeta del servidor.
            if is_noise(&name) || meta.is_symlink() || index.entries.len() >= MAX_ENTRIES {
                continue;
            }
            let path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            let dir = meta.is_dir();
            if dir && depth < MAX_DEPTH {
                pending.push((entry.path(), path.clone(), depth + 1));
            } else if dir || !is_allowed(only, &name) {
                continue;
            }
            let modified = meta.modified().map_or(now, DateTime::from);
            let entry = Entry {
                dir,
                size: if dir { 0 } else { meta.len() as i64 },
                files: 0,
                modified,
                added: added.get(&path).copied().unwrap_or(if first { modified.min(now) } else { now }),
                kind: if dir { "folder" } else { kinds::categorize(&name).family() },
                key: text::fold(&path),
            };
            index.entries.insert(path, entry);
        }
    }
    index.sum_up();
    index
}

impl Index {
    fn sum_up(&mut self) {
        let mut folders: HashMap<&str, (i64, usize)> = HashMap::new();
        for (path, entry) in self.entries.iter().filter(|(_, e)| !e.dir) {
            self.files += 1;
            self.bytes += entry.size;
            *self.kinds.entry(entry.kind.to_owned()).or_default() += 1;
            self.updated = self.updated.max(Some(entry.added));
            let mut rest = path.as_str();
            while let Some((parent, _)) = rest.rsplit_once('/') {
                let sum = folders.entry(parent).or_default();
                sum.0 += entry.size;
                sum.1 += 1;
                rest = parent;
            }
        }
        let folders: Vec<_> = folders.into_iter().map(|(path, sum)| (path.to_owned(), sum)).collect();
        for (path, (size, files)) in folders {
            if let Some(folder) = self.entries.get_mut(&path) {
                (folder.size, folder.files) = (size, files);
            }
        }
    }

    /// Lo que cuelga de una carpeta ("" es la raíz).
    fn under<'a>(&'a self, dir: &str) -> impl Iterator<Item = (&'a str, &'a Entry)> + use<'a> {
        let prefix = if dir.is_empty() { String::new() } else { format!("{dir}/") };
        let start = prefix.clone();
        self.entries.range(start..).take_while(move |(path, _)| path.starts_with(&prefix)).map(|(p, e)| (p.as_str(), e))
    }

    pub fn item(&self, path: &str, entry: &Entry, pinned: &BTreeSet<String>) -> StoreItem {
        StoreItem {
            path: path.to_owned(),
            name: path.rsplit('/').next().unwrap_or(path).to_owned(),
            dir: entry.dir,
            size: entry.size,
            files: entry.files,
            modified: entry.modified,
            added: entry.added,
            kind: entry.kind.to_owned(),
            pinned: pinned.contains(path),
            thumb: !entry.dir && thumbs::is_supported(path, entry.size),
        }
    }

    /// Con texto o familia se busca en todo lo que cuelga de la carpeta; sin ellos, solo lo que hay en ella.
    pub fn query(&self, query: &StoreQuery, pinned: &BTreeSet<String>) -> StorePage {
        let words: Vec<_> = text::fold(&query.q).split_whitespace().map(str::to_owned).collect();
        let deep = !words.is_empty() || !query.kind.is_empty();
        let skip = if query.path.is_empty() { 0 } else { query.path.len() + 1 };
        let mut page = StorePage::default();
        let mut found: Vec<_> = Vec::new();
        for (path, entry) in self.under(&query.path) {
            let relative = &path[skip..];
            if !words.is_empty() {
                // Se busca en la ruta desde la carpeta abierta: su propio nombre no cuenta.
                let key = &entry.key[entry.key.len().min(text::fold(&path[..skip]).len())..];
                if !words.iter().all(|w| key.contains(w.as_str())) {
                    continue;
                }
            }
            if !entry.dir {
                *page.kinds.entry(entry.kind.to_owned()).or_default() += 1;
            }
            let shown = if deep { query.kind.is_empty() || entry.kind == query.kind } else { !relative.contains('/') };
            if shown {
                found.push((path, entry));
            }
        }
        page.total = found.len();
        found.sort_by(|(pa, a), (pb, b)| {
            let order = match query.sort {
                SortBy::Name => natural(name_key(a), name_key(b)),
                SortBy::Date => a.added.cmp(&b.added),
                SortBy::Size => a.size.cmp(&b.size),
                SortBy::Kind => a.kind.cmp(b.kind),
            };
            let order = if query.desc { order.reverse() } else { order };
            // Lo fijado arriba y las carpetas antes que los archivos, se ordene como se ordene.
            (pinned.contains(*pb).cmp(&pinned.contains(*pa)))
                .then(b.dir.cmp(&a.dir))
                .then(order)
                .then_with(|| natural(name_key(a), name_key(b)))
                .then_with(|| pa.cmp(pb))
        });
        let limit = if query.limit == 0 { 200 } else { query.limit.min(500) };
        page.items = found.into_iter().skip(query.offset).take(limit).map(|(p, e)| self.item(p, e, pinned)).collect();
        page
    }

    /// Los archivos que hay en lo elegido, con la ruta con que se guardan: parte de lo elegido, no de la raíz del almacén.
    pub fn select(&self, paths: &[String]) -> Vec<SelectedFile> {
        let chosen: BTreeSet<_> = paths.iter().map(String::as_str).collect();
        let is_inside = |path: &str| path.match_indices('/').any(|(end, _)| chosen.contains(&path[..end]));
        let (mut files, mut taken) = (Vec::new(), HashMap::new());
        for &path in chosen.iter().filter(|path| !is_inside(path)) {
            let Some(entry) = self.entries.get(path) else { continue };
            let name = free_name(&mut taken, path.rsplit('/').next().unwrap_or(path), !entry.dir);
            let mut add = |file: &str, entry: &Entry| {
                let save = format!("{name}{}", &file[path.len()..]);
                files.push(SelectedFile { path: file.to_owned(), save, size: entry.size, modified: entry.modified });
            };
            if entry.dir {
                self.under(path).filter(|(_, e)| !e.dir).for_each(|(file, entry)| add(file, entry));
            } else {
                add(path, entry);
            }
        }
        files
    }
}

/// Lo que se elige al buscar puede llamarse igual en carpetas distintas: el segundo se guarda como «foto (2).jpg». `taken`: los
/// nombres que ya se usaron y hasta qué número llegó cada uno.
fn free_name(taken: &mut HashMap<String, usize>, name: &str, is_file: bool) -> String {
    // Se pueden guardar en Windows, que no distingue mayúsculas.
    let key = |name: &str| names::fold_case(name, true);
    let mut free = name.to_owned();
    while taken.contains_key(&key(&free)) {
        let last = taken.entry(key(name)).or_insert(1);
        *last += 1;
        free = names::numbered(name, *last, is_file);
    }
    taken.insert(key(&free), 1);
    free
}

fn name_key(entry: &Entry) -> &str {
    entry.key.rsplit('/').next().unwrap_or_default()
}

/// "foto 2" va antes que "foto 10".
fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a, b);
    loop {
        let digits = |s: &str| s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let (da, db) = (digits(a), digits(b));
        let order = if da > 0 && db > 0 {
            let (na, nb) = (a[..da].trim_start_matches('0'), b[..db].trim_start_matches('0'));
            let order = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            (a, b) = (&a[da..], &b[db..]);
            order
        } else {
            let (Some(ca), Some(cb)) = (a.chars().next(), b.chars().next()) else { return a.len().cmp(&b.len()) };
            (a, b) = (&a[ca.len_utf8()..], &b[cb.len_utf8()..]);
            ca.cmp(&cb)
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(files: &[&str]) -> (tempfile::TempDir, Index) {
        let dir = tempfile::tempdir().unwrap();
        for file in files {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, vec![0; file.len()]).unwrap();
        }
        let index = scan(dir.path(), &[], &HashMap::new(), true);
        (dir, index)
    }

    fn names(index: &Index, query: StoreQuery) -> Vec<String> {
        index.query(&StoreQuery { limit: 100, ..query }, &BTreeSet::new()).items.into_iter().map(|i| i.path).collect()
    }

    #[test]
    fn ordena_como_una_persona() {
        let (_dir, index) = index(&["foto 10.jpg", "foto 2.jpg", "Árbol.txt", "zeta.txt", "carpeta/x.txt"]);
        assert_eq!(names(&index, StoreQuery::default()), ["carpeta", "Árbol.txt", "foto 2.jpg", "foto 10.jpg", "zeta.txt"]);
        let largest = StoreQuery { sort: SortBy::Size, desc: true, ..StoreQuery::default() };
        assert_eq!(names(&index, largest)[..2], ["carpeta", "foto 10.jpg"]);
    }

    #[test]
    fn busca_sin_tildes_y_filtra_por_familia() {
        let (_dir, index) = index(&["Año 2026/Informe final.pdf", "Año 2026/fotos/día 1.jpg", "manual.pdf", "logo.png"]);
        let q = |q: &str, kind: &str, path: &str| StoreQuery {
            q: q.into(),
            kind: kind.into(),
            path: path.into(),
            ..StoreQuery::default()
        };
        assert_eq!(names(&index, q("dia", "", "")), ["Año 2026/fotos/día 1.jpg"]);
        assert_eq!(names(&index, q("ano informe", "", "")), ["Año 2026/Informe final.pdf"]);
        assert_eq!(names(&index, q("", "document", "")), ["Año 2026/Informe final.pdf", "manual.pdf"]);
        assert_eq!(names(&index, q("", "image", "Año 2026")), ["Año 2026/fotos/día 1.jpg"]);
        // El nombre de la carpeta abierta no cuenta como coincidencia.
        assert_eq!(names(&index, q("2026", "", "Año 2026")), Vec::<String>::new());
        let page = index.query(&StoreQuery { limit: 1, ..q("", "document", "") }, &BTreeSet::new());
        assert_eq!((page.total, page.items.len(), page.kinds["image"]), (2, 1, 2));
    }

    #[test]
    fn las_carpetas_suman_y_lo_oculto_no_se_ve() {
        let (_dir, index) =
            index(&["a/b/uno.bin", "a/dos.bin", ".oculto", "a/x.altoque-part", "Thumbs.db", ".altoque-papelera/1/borrado.txt"]);
        assert_eq!(index.entries.keys().collect::<Vec<_>>(), ["a", "a/b", "a/b/uno.bin", "a/dos.bin"]);
        assert_eq!((index.files, index.entries["a"].files, index.entries["a"].size), (2, 2, 11 + 9));
        assert_eq!(select(&index, &["a/b", "a/b/uno.bin", "no-existe"]), [("a/b/uno.bin".into(), "b/uno.bin".into())]);
    }

    fn select(index: &Index, paths: &[&str]) -> Vec<(String, String)> {
        let paths: Vec<_> = paths.iter().map(|p| (*p).to_owned()).collect();
        index.select(&paths).into_iter().map(|f| (f.path, f.save)).collect()
    }

    /// Al buscar se eligen juntos archivos de carpetas distintas.
    #[test]
    fn dos_con_el_mismo_nombre_no_se_pisan() {
        let (_dir, index) =
            index(&["2025/fotos/1.jpg", "2026/fotos/1.jpg", "a/plano.dwg", "b/PLANO.dwg", "c/plano.dwg", "d/plano (2).dwg"]);
        let saved = |paths: &[&str]| select(&index, paths).into_iter().map(|(_, save)| save).collect::<Vec<_>>();
        assert_eq!(saved(&["a/plano.dwg", "b/PLANO.dwg", "c/plano.dwg"]), ["plano.dwg", "PLANO (2).dwg", "plano (3).dwg"]);
        assert_eq!(
            saved(&["d/plano (2).dwg", "a/plano.dwg", "c/plano.dwg"]),
            ["plano.dwg", "plano (2).dwg", "plano (2) (2).dwg"]
        );
        // Dos carpetas distintas no se mezclan en una.
        assert_eq!(saved(&["2025/fotos", "2026/fotos"]), ["fotos/1.jpg", "fotos (2)/1.jpg"]);
        // Lo que ya va dentro de una carpeta elegida no va dos veces, se elija en el orden que sea.
        assert_eq!(saved(&["2025/fotos/1.jpg", "2025", "2025/fotos"]), ["2025/fotos/1.jpg"]);
    }

    /// Miles que se llaman igual, como los «desktop.ini» o «Sin título.pdf» de cada carpeta.
    #[test]
    fn miles_con_el_mismo_nombre() {
        let mut taken = HashMap::new();
        let names: BTreeSet<_> = (0..50_000).map(|_| free_name(&mut taken, "Sin título.pdf", true)).collect();
        assert!(names.len() == 50_000 && names.contains("Sin título (50000).pdf"));
    }

    #[test]
    fn solo_los_tipos_admitidos() {
        let only = ["image".to_owned(), ".pdf".to_owned()];
        assert!(is_allowed(&only, "foto.JPG") && is_allowed(&only, "a.pdf") && is_allowed(&[], "x.exe"));
        assert!(!is_allowed(&only, "a.docx") && !is_allowed(&only, "sin-extension"));
    }
}
