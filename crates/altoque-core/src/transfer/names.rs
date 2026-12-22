//! Saneamiento de rutas relativas recibidas. Rechaza todo lo que pueda escapar de la carpeta de destino o engañar al
//! usuario; elimina los caracteres que cambian la dirección del texto y lo señala con una advertencia.

use std::path::{Path, PathBuf};

use unicode_normalization::UnicodeNormalization;

use super::kinds::split_extension;
use crate::info::PART_EXTENSION;
use crate::text::is_bidi_control;

const MAX_COMPONENT_BYTES: usize = 255;
pub const MAX_DEPTH: usize = 64;
const MAX_PATH_CHARS: usize = 4096;

const RESERVED: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];

/// En Android el almacenamiento compartido tiene las mismas restricciones de nombres que Windows.
pub const WINDOWS_RULES: bool = cfg!(any(windows, target_os = "android"));

/// ¿Este sistema no distingue mayúsculas en los nombres?
pub const IGNORES_CASE: bool = cfg!(any(windows, target_os = "macos", target_os = "android"));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanPath {
    pub components: Vec<String>,
    pub had_hidden: bool,
}

/// Valida una ruta relativa con "/" como separador. El error es el motivo del rechazo.
pub fn validate(path: &str, windows_rules: bool) -> Result<CleanPath, String> {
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
    let components = parts.iter().map(|p| clean_component(p, windows_rules)).collect::<Result<Vec<_>, _>>()?;
    let had_hidden = path.chars().any(is_bidi_control);
    Ok(CleanPath { components, had_hidden })
}

/// Un solo nombre de archivo o carpeta.
pub fn clean_component(part: &str, windows_rules: bool) -> Result<String, String> {
    if let Some(c) =
        part.chars().find(|c| c.is_control() || (windows_rules && matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*')))
    {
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
    if windows_rules {
        if clean.ends_with(['.', ' ']) {
            return Err("termina en punto o espacio".into());
        }
        if is_reserved(clean.split('.').next().unwrap_or_default().trim_end_matches(' ')) {
            return Err(format!("nombre reservado «{clean}»"));
        }
    }
    Ok(clean)
}

fn is_reserved(stem: &str) -> bool {
    let stem = stem.to_uppercase();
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
    match split_extension(name) {
        (stem, ext) if is_file && !stem.is_empty() && name.contains('.') => format!("{stem} ({n}).{ext}"),
        _ => format!("{name} ({n})"),
    }
}

/// Clave para comparar nombres como lo hace el sistema de archivos.
pub fn fold_case(name: &str, ignore_case: bool) -> String {
    if ignore_case { name.to_lowercase() } else { name.to_owned() }
}
