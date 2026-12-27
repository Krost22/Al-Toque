//! Ajustes, sellados con HMAC.

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use super::{ContactGroup, folders, groups};
use crate::secure_file::{self, Stored};
use crate::security::Sealer;
use crate::security::keys::is_valid_device_id;
use crate::{info, paths::AppPaths, portraits, text};

/// Modo de recepción. "Todos durante 10 minutos" es temporal y no se guarda.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReceiveMode {
    /// No se anuncia ni acepta conexiones: el equipo es invisible.
    Nobody,
    /// Solo compañeros emparejados.
    TrustedOnly,
    /// Cualquiera, marcado como no verificado. Solo existe en memoria.
    Everyone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictPolicy {
    Rename,
    Replace,
    Skip,
}

/// Un chat fijado en la esquina: con quién, dónde (si se movió) y si quedó minimizado.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinnedChat {
    pub peer_id: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub x: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub y: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub height: Option<f64>,
    #[serde(default)]
    pub minimized: bool,
}

pub const MAX_PINNED: usize = 4;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub version: i32,
    /// Alias visible en la red. Nunca se usa el nombre de usuario del sistema.
    pub alias: String,
    /// Personaje elegido para el avatar; sin valor, el que corresponde a este equipo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    /// La huella de su foto de perfil, si puso una. Solo la ven sus compañeros; los demás ven el personaje.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub portrait: Option<String>,
    /// "system" sigue la preferencia del sistema; "full" o "reduced" la fuerzan.
    pub animation_mode: String,
    pub receive_folder: PathBuf,
    pub receive_mode: ReceiveMode,
    pub conflict_policy: ConflictPolicy,
    /// "auto", "es" o "en".
    pub language: String,
    pub reduce_motion: bool,
    pub sounds: bool,
    pub start_with_system: bool,
    pub shell_integration: bool,
    /// Puerto TCP preferido; si está ocupado se usa otro libre y se anuncia.
    pub tcp_port: i32,
    pub exclude_virtual_adapters: bool,
    /// Recibir también en redes marcadas como públicas.
    pub allow_public_networks: bool,
    /// Ya se pidió al firewall de Windows que permita Al Toque en redes públicas.
    pub public_firewall_rule_added: bool,
    pub welcome_done: bool,
    pub tutorial_done: bool,
    /// Ya se activó "recibir sin preguntar" para los compañeros emparejados antes de que fuera lo normal.
    pub auto_accept_migrated: bool,
    pub keep_on_top: bool,
    /// Ya se dijo dónde queda la app al esconder su ventana.
    pub hide_explained: bool,
    /// El historial de envíos ya se copió a los chats de cada compañero.
    pub chats_imported: bool,
    /// En redes privadas, los equipos cercanos ven el nombre y el avatar para poder pedir conectarse en un clic.
    pub visible_nearby: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned_chats: Option<Vec<PinnedChat>>,
    /// Teléfono: seguir conectado con la app cerrada.
    pub keep_connected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_groups: Option<Vec<ContactGroup>>,
    /// Ctrl+Alt+C manda lo que está en el portapapeles.
    pub copy_send_enabled: bool,
    /// Además del atajo, al copiar algo aparece unos segundos un botón para enviarlo.
    pub copy_send_offer: bool,
    /// A quién va lo copiado; vacío = preguntar cada vez.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_send_target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_height: Option<f64>,
    /// Descargar las versiones nuevas en segundo plano e instalarlas al cerrar o reiniciar.
    pub auto_update: bool,
    /// Versión que corrió la última vez, para celebrar una actualización.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_version: Option<String>,
    /// Los datos de siempre no se pudieron abrir y se empezó aparte (ver `profile.rs`): falta decírselo a la persona.
    pub started_apart: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            version: 1,
            alias: default_alias(),
            avatar: None,
            portrait: None,
            animation_mode: "system".into(),
            receive_folder: folders::default_receive_folder(),
            receive_mode: ReceiveMode::TrustedOnly,
            conflict_policy: ConflictPolicy::Rename,
            language: "auto".into(),
            reduce_motion: false,
            sounds: true,
            start_with_system: true,
            shell_integration: true,
            tcp_port: info::DEFAULT_TCP_PORT.into(),
            exclude_virtual_adapters: true,
            allow_public_networks: false,
            public_firewall_rule_added: false,
            welcome_done: false,
            tutorial_done: false,
            auto_accept_migrated: false,
            keep_on_top: false,
            hide_explained: false,
            chats_imported: false,
            visible_nearby: true,
            pinned_chats: None,
            keep_connected: false,
            contact_groups: None,
            copy_send_enabled: false,
            copy_send_offer: false,
            copy_send_target: None,
            panel_width: None,
            panel_height: None,
            auto_update: true,
            last_version: None,
            started_apart: false,
        }
    }
}

/// El nombre de la máquina, legible: "DESKTOP-ABC123" pasa a "Desktop-abc123".
pub fn default_alias() -> String {
    let name = gethostname::gethostname().to_string_lossy().into_owned();
    let name = name.split('.').next().unwrap_or_default().trim();
    let mut chars = name.chars();
    match chars.next() {
        None => "Mi PC".into(),
        Some(first) => first.to_uppercase().chain(chars.flat_map(char::to_lowercase)).collect(),
    }
}

impl AppSettings {
    pub fn port(&self) -> u16 {
        self.tcp_port.try_into().unwrap_or(info::DEFAULT_TCP_PORT)
    }

    pub fn groups(&self) -> &[ContactGroup] {
        self.contact_groups.as_deref().unwrap_or_default()
    }

    pub fn normalize(&mut self) {
        self.alias = text::clean_alias(&self.alias).unwrap_or_else(default_alias);
        self.avatar = self.avatar.as_deref().and_then(text::clean_avatar);
        self.portrait = self.portrait.take().filter(|hash| portraits::is_hash(hash));
        if self.receive_folder.to_string_lossy().trim().is_empty() {
            self.receive_folder = folders::default_receive_folder();
        }
        if self.receive_mode == ReceiveMode::Everyone {
            self.receive_mode = ReceiveMode::TrustedOnly;
        }
        if !matches!(self.language.as_str(), "auto" | "es" | "en") {
            self.language = "auto".into();
        }
        if !(1024..=65535).contains(&self.tcp_port) {
            self.tcp_port = info::DEFAULT_TCP_PORT.into();
        }
        if let Some(pinned) = &mut self.pinned_chats {
            let mut seen = HashSet::new();
            pinned.retain(|p| is_valid_device_id(&p.peer_id) && seen.insert(p.peer_id.clone()));
            pinned.truncate(MAX_PINNED);
        }
        self.contact_groups = self.contact_groups.take().map(groups::normalize).filter(|g| !g.is_empty());
        let valid = |size: Option<f64>| size.is_some_and(|s| (300.0..=8000.0).contains(&s));
        if !valid(self.panel_width) || !valid(self.panel_height) {
            self.panel_width = None;
            self.panel_height = None;
        }
        self.copy_send_target = self.copy_send_target.take().filter(|id| is_valid_device_id(id));
    }
}

pub struct SettingsStore {
    path: PathBuf,
    sealer: Sealer,
    current: RwLock<AppSettings>,
    /// El archivo existía pero su sello no coincidía: se restablecieron los valores por defecto.
    pub was_tampered: bool,
    pub is_first_run: bool,
}

impl SettingsStore {
    pub fn load(paths: &AppPaths, sealer: Sealer) -> io::Result<Self> {
        let path = paths.settings_file();
        let (mut current, is_first_run, was_tampered) = match sealer.load::<AppSettings>(&path)? {
            Stored::Good(settings) => (settings, false, false),
            Stored::Missing => (AppSettings::default(), true, false),
            Stored::Damaged => (AppSettings::default(), false, true),
        };
        current.normalize();
        let store = Self { path, sealer, current: RwLock::new(current), was_tampered, is_first_run };
        if was_tampered {
            secure_file::set_aside(&store.path);
        }
        if is_first_run || was_tampered {
            store.save(&store.current.read())?;
        }
        Ok(store)
    }

    /// Copia de los ajustes actuales.
    pub fn current(&self) -> AppSettings {
        self.current.read().clone()
    }

    pub fn read<T>(&self, read: impl FnOnce(&AppSettings) -> T) -> T {
        read(&self.current.read())
    }

    pub fn update(&self, change: impl FnOnce(&mut AppSettings)) -> io::Result<()> {
        let mut current = self.current.write();
        let mut next = current.clone();
        change(&mut next);
        next.normalize();
        self.save(&next)?;
        *current = next;
        Ok(())
    }

    fn save(&self, settings: &AppSettings) -> io::Result<()> {
        self.sealer.save(&self.path, settings)
    }
}
