//! Reglas que pone el servidor de la red. Las cumplen los propios equipos, en los dos extremos de cada envío: el servidor
//! no está en medio de los archivos, que siguen yendo directo y cifrados.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::transfer::{Category, kinds};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Rules {
    /// Solo entre equipos unidos al servidor.
    pub members_only: bool,
    /// Los equipos unidos (solo viaja cuando `members_only` está activo).
    #[serde(skip_serializing_if = "HashSet::is_empty")]
    pub members: HashSet<String>,
    /// Familias de archivos que no se pueden enviar ("program", "video"…).
    pub blocked_kinds: Vec<String>,
    /// Extensiones que no se pueden enviar, sin el punto.
    pub blocked_extensions: Vec<String>,
    /// Tamaño máximo de un envío, en bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<i64>,
    /// Nadie puede abrir la recepción a «Todos».
    pub no_everyone: bool,
}

/// Qué regla impide un envío.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "rule", content = "value")]
pub enum Broken {
    /// El otro equipo no está unido al servidor.
    NotMember,
    /// Ese tipo de archivo no se puede enviar (el nombre del archivo).
    Kind(String),
    /// El envío supera el tamaño máximo.
    Size(i64),
}

impl Rules {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn blocks_file(&self, name: &str) -> bool {
        self.blocked_extensions.contains(&kinds::extension(name)) || self.blocks_category(kinds::categorize(name))
    }

    fn blocks_category(&self, category: Category) -> bool {
        self.blocked_kinds.iter().any(|k| k == category.family())
    }

    pub fn check<'a>(&self, peer_id: &str, files: impl IntoIterator<Item = (&'a str, i64)>) -> Result<(), Broken> {
        if self.members_only && !self.members.contains(peer_id) {
            return Err(Broken::NotMember);
        }
        let mut total = 0i64;
        for (path, size) in files {
            let name = path.rsplit('/').next().unwrap_or(path);
            if self.blocks_file(name) {
                return Err(Broken::Kind(name.to_owned()));
            }
            total = total.saturating_add(size);
        }
        match self.max_bytes {
            Some(max) if total > max => Err(Broken::Size(max)),
            _ => Ok(()),
        }
    }

    /// Lo que llega de la red o del panel, con topes.
    pub fn normalize(&mut self) {
        let clean = |list: &mut Vec<String>, max: usize| {
            let mut seen = HashSet::new();
            for item in list.iter_mut() {
                *item = item.trim().trim_start_matches(['.', '*']).to_ascii_lowercase();
            }
            list.retain(|i| (1..=16).contains(&i.len()) && !i.contains(['/', '\\', '.', ' ']) && seen.insert(i.clone()));
            list.truncate(max);
        };
        clean(&mut self.blocked_kinds, 16);
        clean(&mut self.blocked_extensions, 200);
        self.max_bytes = self.max_bytes.filter(|m| *m > 0);
        if !self.members_only {
            self.members.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(change: impl FnOnce(&mut Rules)) -> Rules {
        let mut rules = Rules::default();
        change(&mut rules);
        rules.normalize();
        rules
    }

    #[test]
    fn sin_reglas_todo_pasa() {
        assert_eq!(Rules::default().check("x", [("a/virus.exe", i64::MAX), ("b.pdf", 5)]), Ok(()));
        assert!(Rules::default().is_empty());
    }

    #[test]
    fn tipos_bloqueados_por_familia_o_extension() {
        let r = rules(|r| {
            r.blocked_kinds = vec!["program".into()];
            r.blocked_extensions = vec![".MKV".into(), "*.torrent".into(), "a/b".into(), String::new()];
        });
        assert_eq!(r.blocked_extensions, ["mkv", "torrent"]);
        assert_eq!(r.check("x", [("ok.pdf", 1), ("dir/setup.exe", 1)]), Err(Broken::Kind("setup.exe".into())));
        assert_eq!(r.check("x", [("peli.MKV", 1)]), Err(Broken::Kind("peli.MKV".into())));
        // La carpeta puede llamarse como sea.
        assert_eq!(r.check("x", [("setup.exe/leeme.txt", 1)]), Ok(()));
    }

    #[test]
    fn tope_de_tamano_del_envio_completo() {
        let r = rules(|r| r.max_bytes = Some(100));
        assert_eq!(r.check("x", [("a", 60), ("b", 40)]), Ok(()));
        assert_eq!(r.check("x", [("a", 60), ("b", 41)]), Err(Broken::Size(100)));
        assert_eq!(r.check("x", [("a", i64::MAX), ("b", i64::MAX)]), Err(Broken::Size(100)));
    }

    #[test]
    fn solo_entre_unidos() {
        let r = rules(|r| {
            r.members_only = true;
            r.members = HashSet::from(["ana".to_owned()]);
        });
        assert_eq!(r.check("ana", []), Ok(()));
        assert_eq!(r.check("luis", []), Err(Broken::NotMember));
        // Sin la regla, la lista de miembros ni se guarda.
        assert!(rules(|r| r.members = HashSet::from(["ana".to_owned()])).members.is_empty());
    }
}
