//! Saneamiento de rutas relativas recibidas. Rechaza todo lo que pueda escapar de la carpeta de destino; elimina los caracteres
//! que cambian la dirección del texto, que sirven para engañar, y lo señala con una advertencia. Lo que solo es un nombre que
//! este sistema no admite («Captura 10:30.png» en Windows) se arregla: por uno así no se pierde un envío.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use unicode_normalization::UnicodeNormalization;

use super::kinds::split_extension;
use crate::info::PART_EXTENSION;
use crate::security::sha256;
use crate::text::is_bidi_control;

const MAX_COMPONENT_BYTES: usize = 255;
pub const MAX_DEPTH: usize = 64;
const MAX_PATH_CHARS: usize = 4096;

const RESERVED: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
const FORBIDDEN: [char; 7] = [':', '<', '>', '"', '|', '?', '*'];

/// Lo que más mide una extensión que lo sea de verdad: tras el último punto de una frase no hay ninguna.
const MAX_EXTENSION: usize = 40;

/// Lo que ocupa la marca de los temporales («.<etiqueta>.altoque-part»).
pub const TEMPORARY_MARK: usize = 1 + 10 + PART_EXTENSION.len();

/// Qué nombres admite el equipo donde se va a guardar algo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    /// Las de Windows: sin `:<>"|?*`, sin punto ni espacio al final y sin nombres como CON.
    strict: bool,
    ignores_case: bool,
    /// Windows mide los nombres en letras de UTF-16; los demás, en bytes.
    in_letters: bool,
    longest: usize,
}

impl Rules {
    pub const WINDOWS: Self = Self { strict: true, ignores_case: true, in_letters: true, longest: 255 };
    /// El almacenamiento compartido tiene las restricciones de Windows, pero mide en bytes.
    pub const ANDROID: Self = Self { in_letters: false, ..Self::WINDOWS };
    pub const MACOS: Self = Self { strict: false, ..Self::ANDROID };
    pub const LINUX: Self = Self { ignores_case: false, ..Self::MACOS };

    pub const HERE: Self = if cfg!(windows) {
        Self::WINDOWS
    } else if cfg!(target_os = "android") {
        Self::ANDROID
    } else if cfg!(target_os = "macos") {
        Self::MACOS
    } else {
        Self::LINUX
    };

    /// Las de un equipo cuya versión no arregla los nombres. Mide en bytes en todos los sistemas, y no le cabe el temporal de
    /// uno que ocupe todo el largo.
    pub fn of_older(os: &str) -> Self {
        let rules = match os {
            "linux" => Self::LINUX,
            "macos" => Self::MACOS,
            _ => Self::ANDROID,
        };
        Self { longest: 255 - TEMPORARY_MARK, ..rules }
    }

    pub fn ignores_case(self) -> bool {
        self.ignores_case
    }

    fn length(self, text: &str) -> usize {
        if self.in_letters { text.encode_utf16().count() } else { text.len() }
    }

    /// El principio de `text`, hasta donde quepa.
    fn cut(self, text: &str, most: usize) -> &str {
        let mut left = most;
        let end = text.char_indices().find(|(_, c)| {
            let size = if self.in_letters { c.len_utf16() } else { c.len_utf8() };
            let fits = size <= left;
            left = left.saturating_sub(size);
            !fits
        });
        &text[..end.map_or(text.len(), |(at, _)| at)]
    }
}

/// ¿Este sistema no distingue mayúsculas en los nombres?
pub const IGNORES_CASE: bool = Rules::HERE.ignores_case;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanPath {
    pub components: Vec<String>,
    pub had_hidden: bool,
}

/// Exige una ruta relativa con "/" como separador que sirva en cualquier sistema: la de un almacén la abrirán todos. El error es el
/// motivo del rechazo.
pub fn validate(path: &str) -> Result<CleanPath, String> {
    if path.is_empty() {
        return Err("ruta vacía".into());
    }
    if path.encode_utf16().count() > MAX_PATH_CHARS {
        return Err("ruta demasiado larga".into());
    }
    let path: String = path.nfc().collect();
    if path.contains('\\') {
        return Err("separador no permitido".into());
    }
    if path.starts_with('/') {
        return Err("ruta absoluta".into());
    }
    let parts: Vec<_> = path.split('/').collect();
    if parts.len() > MAX_DEPTH {
        return Err("demasiados niveles de carpetas".into());
    }
    let components = parts.iter().map(|p| clean_component(p)).collect::<Result<Vec<_>, _>>()?;
    let had_hidden = path.chars().any(is_bidi_control);
    Ok(CleanPath { components, had_hidden })
}

/// Un solo nombre de archivo o carpeta.
pub fn clean_component(part: &str) -> Result<String, String> {
    if let Some(c) = part.chars().find(|c| c.is_control() || FORBIDDEN.contains(c)) {
        return Err(if c.is_control() { "caracteres de control".into() } else { format!("carácter no permitido «{c}»") });
    }
    let clean: String = part.chars().filter(|c| !is_bidi_control(*c)).collect();
    if clean.is_empty() {
        return Err("nombre vacío".into());
    }
    if clean == "." || clean == ".." {
        return Err("componente relativo".into());
    }
    if clean.len() > MAX_COMPONENT_BYTES {
        return Err("nombre demasiado largo".into());
    }
    if clean.to_lowercase().ends_with(PART_EXTENSION) {
        return Err("extensión reservada".into());
    }
    if clean.ends_with(['.', ' ']) {
        return Err("termina en punto o espacio".into());
    }
    if is_reserved(&clean) {
        return Err(format!("nombre reservado «{clean}»"));
    }
    Ok(clean)
}

/// El nombre más parecido que admite ese sistema. `None` si eso no es un nombre: vacío, «.» o «..».
pub fn repair_component(part: &str, rules: Rules) -> Option<String> {
    let fix =
        |c: char| if c.is_control() || matches!(c, '/' | '\\') || (rules.strict && FORBIDDEN.contains(&c)) { '_' } else { c };
    let mut name: String = part.nfc().filter(|c| !is_bidi_control(*c)).map(fix).collect();
    if part.is_empty() || name == "." || name == ".." {
        return None;
    }
    let trim = |name: &mut String| {
        if rules.strict {
            name.truncate(name.trim_end_matches(['.', ' ']).len());
        }
        if name.is_empty() {
            name.push('_');
        }
    };
    trim(&mut name);
    if rules.strict && is_reserved(&name) {
        name.insert(0, '_');
    }
    if name.to_lowercase().ends_with(PART_EXTENSION) {
        name.push('_');
    }
    if rules.length(&name) > rules.longest {
        // Sin tocar la extensión, que dice con qué se abre.
        let (stem, extension) = split(&name);
        name = format!("{}{extension}", rules.cut(stem, rules.longest - rules.length(extension)));
        trim(&mut name);
    }
    Some(name)
}

/// El nombre y su extensión, con el punto.
fn split(name: &str) -> (&str, &str) {
    let (stem, extension) = split_extension(name);
    let is_one = !stem.is_empty() && stem.len() < name.len() && extension.len() <= MAX_EXTENSION;
    name.split_at(if is_one { stem.len() } else { name.len() })
}

/// La ruta relativa más parecida que admite ese sistema. El error es el motivo del rechazo: solo lo que saldría de la carpeta o
/// no es una ruta.
pub fn repair(path: &str, rules: Rules) -> Result<CleanPath, &'static str> {
    if path.encode_utf16().count() > MAX_PATH_CHARS {
        return Err("ruta demasiado larga");
    }
    if path.split('/').count() > MAX_DEPTH {
        return Err("demasiados niveles de carpetas");
    }
    let components = path.split('/').map(|part| repair_component(part, rules)).collect::<Option<Vec<_>>>();
    let components = components.ok_or("ruta absoluta, vacía o con «..»")?;
    Ok(CleanPath { components, had_hidden: path.chars().any(is_bidi_control) })
}

/// Lo mismo con todas las de un envío: además, ningún archivo queda con la ruta de otro ni con la de una carpeta. Las carpetas
/// que queden iguales son una sola.
pub fn repair_all(files: &[&str], dirs: &[&str], rules: Rules) -> Result<(Vec<CleanPath>, Vec<Vec<String>>), String> {
    let fix = |path: &str| {
        repair(path, rules).map_err(|e| {
            let preview: String = path.chars().filter(|c| !c.is_control()).take(80).collect();
            format!("nombre no válido ({e}): {preview}")
        })
    };
    let mut files = files.iter().map(|f| fix(f)).collect::<Result<Vec<_>, _>>()?;
    let dirs = dirs.iter().map(|d| fix(d).map(|c| c.components)).collect::<Result<Vec<_>, _>>()?;

    let key = |parts: &[String]| fold_case(&parts.join("/"), rules.ignores_case);
    let mut folders = HashSet::new();
    let mut previous: &[String] = &[];
    for parts in files.iter().map(|f| &f.components[..f.components.len() - 1]).chain(dirs.iter().map(Vec::as_slice)) {
        // Los de una misma carpeta van seguidos.
        if parts != previous {
            folders.extend((1..=parts.len()).map(|i| key(&parts[..i])));
            previous = parts;
        }
    }
    let wanted: HashSet<_> = files.iter().map(|f| key(&f.components)).collect();
    if wanted.len() == files.len() && wanted.is_disjoint(&folders) {
        return Ok((files, dirs));
    }
    let mut used = HashSet::new();
    let mut numbers: HashMap<String, usize> = HashMap::new();
    for file in &mut files {
        let mine = key(&file.components);
        if !folders.contains(&mine) && used.insert(mine.clone()) {
            continue;
        }
        let name = file.components.pop().unwrap_or_default();
        let number = numbers.entry(mine).or_insert(1);
        loop {
            *number += 1;
            file.components.push(numbered_for(&name, *number, true, rules));
            let new = key(&file.components);
            // Tampoco el nombre que otro ya traía.
            if !folders.contains(&new) && !wanted.contains(&new) && used.insert(new) {
                break;
            }
            file.components.pop();
        }
    }
    Ok((files, dirs))
}

/// Con extensión o sin ella, Windows cree que «con.txt» es la consola.
fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end_matches(' ').to_uppercase();
    let port = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"));
    RESERVED.contains(&stem.as_str())
        || port.is_some_and(|n| matches!(n.chars().next(), Some('1'..='9' | '¹' | '²' | '³')) && n.chars().count() == 1)
}

/// Une los componentes a la raíz y comprueba que la ruta queda dentro de ella.
pub fn combine(root: &Path, components: &[String]) -> Option<PathBuf> {
    let root = std::path::absolute(root).ok()?;
    let joined = components.iter().fold(root.clone(), |path, c| path.join(c));
    let combined = std::path::absolute(joined).ok()?;
    is_inside(&root, &combined).then_some(combined)
}

pub fn is_inside(root: &Path, candidate: &Path) -> bool {
    let fold = |p: &Path| {
        std::path::absolute(p)
            .map(|p| if IGNORES_CASE { PathBuf::from(p.to_string_lossy().to_lowercase()) } else { p })
            .unwrap_or_default()
    };
    let (root, candidate) = (fold(root), fold(candidate));
    !candidate.components().any(|c| matches!(c, std::path::Component::ParentDir))
        && candidate != root
        && candidate.starts_with(&root)
}

/// "foto.jpg" → "foto (1).jpg". Los nombres que empiezan por punto no tienen extensión.
pub fn numbered(name: &str, n: usize, is_file: bool) -> String {
    numbered_for(name, n, is_file, Rules::HERE)
}

fn numbered_for(name: &str, n: usize, is_file: bool, rules: Rules) -> String {
    let (stem, extension) = if is_file { split(name) } else { (name, "") };
    let end = format!(" ({n}){extension}");
    format!("{}{end}", rules.cut(stem, rules.longest.saturating_sub(rules.length(&end))))
}

/// El nombre de un temporal: el final y `mark`. De uno larguísimo, el principio y una huella: dos que empiecen igual no se
/// confunden.
pub fn temporary(name: &str, mark: &str) -> String {
    let rules = Rules::HERE;
    if rules.length(name) + rules.length(mark) <= rules.longest {
        return format!("{name}{mark}");
    }
    let print = format!("~{}", &hex::encode(sha256(name.as_bytes()))[..12]);
    format!("{}{print}{mark}", rules.cut(name, rules.longest - print.len() - rules.length(mark)))
}

/// Clave para comparar nombres como lo hace el sistema de archivos.
pub fn fold_case(name: &str, ignore_case: bool) -> String {
    if ignore_case { name.to_lowercase() } else { name.to_owned() }
}
