//! Grupos de compañeros (equipo, sesión, familia…): listas locales de este equipo, que no se comparten. Sirven para
//! filtrar el panel y para enviar a todos de una vez.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::security::keys::is_valid_device_id;
use crate::text;

pub const MAX_GROUPS: usize = 30;
pub const MAX_MEMBERS: usize = 200;
pub const MAX_NAME: usize = 32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContactGroup {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub members: Vec<String>,
    /// Archivado no se muestra, pero se conserva.
    #[serde(default)]
    pub archived: bool,
}

pub fn clean_name(name: &str) -> Option<String> {
    text::clean_short(&name.replace('\n', " "), MAX_NAME)
}

/// Un id nuevo: 32 dígitos hexadecimales.
pub fn new_id() -> String {
    hex::encode(crate::security::random_bytes::<16>())
}

fn is_valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn clean_members(members: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    members.into_iter().filter(|m| is_valid_device_id(m) && seen.insert(m.clone())).take(MAX_MEMBERS).collect()
}

/// Crea un grupo con sus primeros miembros. `None` si el nombre no sirve o hay demasiados grupos.
pub fn create(groups: &mut Vec<ContactGroup>, name: &str, members: impl IntoIterator<Item = String>) -> Option<String> {
    let name = clean_name(name).filter(|_| groups.len() < MAX_GROUPS)?;
    let id = new_id();
    groups.push(ContactGroup { id: id.clone(), name, members: clean_members(members), archived: false });
    Some(id)
}

/// Cambia nombre, archivado o miembros de un grupo; un nombre vacío no cambia nada.
pub fn edit(groups: &mut [ContactGroup], id: &str, change: impl FnOnce(&mut ContactGroup)) -> bool {
    let Some(group) = groups.iter_mut().find(|g| g.id == id) else { return false };
    let previous = group.name.clone();
    change(group);
    group.name = clean_name(&group.name).unwrap_or(previous);
    group.members = clean_members(std::mem::take(&mut group.members));
    true
}

/// El mismo compañero con otra identidad (reinstaló): ocupa su lugar en cada grupo donde estaba.
pub fn replace_member(groups: &mut [ContactGroup], old: &str, new: &str) {
    for group in groups.iter_mut().filter(|g| g.members.iter().any(|m| m == old)) {
        let renamed = group.members.drain(..).map(|m| if m == old { new.to_owned() } else { m }).collect::<Vec<_>>();
        group.members = clean_members(renamed);
    }
}

/// Quita de todos los grupos a quien ya no es compañero.
pub fn prune(groups: &mut [ContactGroup], is_contact: impl Fn(&str) -> bool) {
    for group in groups {
        group.members.retain(|m| is_contact(m));
    }
}

/// Lo leído de disco, en orden: nombres limpios, ids y miembros válidos, sin repetidos y con topes.
pub fn normalize(groups: Vec<ContactGroup>) -> Vec<ContactGroup> {
    let mut seen = HashSet::new();
    groups
        .into_iter()
        .filter_map(|g| {
            let name = clean_name(&g.name)?;
            (is_valid_id(&g.id) && seen.insert(g.id.clone())).then(|| ContactGroup {
                name,
                members: clean_members(g.members),
                ..g
            })
        })
        .take(MAX_GROUPS)
        .collect()
}
