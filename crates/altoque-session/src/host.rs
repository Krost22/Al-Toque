//! Lo que cambia de un aparato a otro: ventanas, diálogos, sonidos y cómo se abren los archivos.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use altoque_core::storage::AppSettings;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::state::Topic;
use crate::updates::{Installer, Ready};

/// Algo que se sabrá más tarde.
pub type Later<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    Incoming,
    Success,
    Error,
}

/// Qué se va a elegir.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pick {
    Files,
    Folders,
    /// La galería del teléfono.
    Photos,
    /// Una sola imagen, para la foto de perfil.
    Portrait,
}

/// Quien aloja la sesión: la app de escritorio o la del teléfono. En los diálogos, `page` es la página que los pide (en el
/// escritorio, el nombre de su ventana).
pub trait Host: Send + Sync + 'static {
    // ── Las páginas ─────────────────────────────────────────────────────────────

    fn emit(&self, event: &str, value: Value);
    /// ¿Hay alguna página abierta a la que avisar?
    fn has_pages(&self) -> bool;
    fn is_panel_open(&self) -> bool;
    /// La persona lo está mirando.
    fn is_panel_focused(&self) -> bool;
    /// Muestra el panel. `route` es la página que se pide (vacía: donde estaba).
    fn show_panel(&self, route: &str);

    // ── Elegir y abrir ──────────────────────────────────────────────────────────

    /// Lo que se va a enviar, o la foto de perfil. Vacío si se cierra sin elegir.
    fn choose<'a>(&'a self, page: &'a str, title: &'a str, what: Pick) -> Later<'a, Vec<PathBuf>>;
    /// Una carpeta donde guardar algo.
    fn choose_place<'a>(&'a self, page: &'a str, title: &'a str, start: Option<PathBuf>) -> Later<'a, Option<PathBuf>>;
    /// Abre un archivo o una carpeta con el programa que le toque.
    fn open(&self, path: &Path) -> io::Result<()>;
    /// Muestra un archivo en su carpeta, o abre la carpeta.
    fn reveal(&self, path: &Path) -> io::Result<()>;
    fn browse(&self, url: &str) -> io::Result<()>;

    // ── Enterarse ───────────────────────────────────────────────────────────────

    /// Cambió algo de estos temas. Se llama antes de contárselo a las páginas.
    fn changed(&self, _topics: &BTreeSet<Topic>) {}
    fn settings_changed(&self, _before: &AppSettings, _after: &AppSettings) {}
    /// Cuánto va de todo lo que está en marcha, de 0 a 100. `None`: no hay nada.
    fn progress(&self, _percent: Option<u8>) {}
    fn received(&self, _files: &[PathBuf]) {}
    /// Dejó de ser compañero.
    fn forgotten(&self, _peer: &str) {}
    /// Eran la misma persona: lo de `from` pasa a `into`.
    fn merged(&self, _from: &str, _into: &str) {}
    fn play(&self, sound: Sound);
    /// El menú o el atajo piden mandar lo copiado.
    fn send_copied(&self) {}

    // ── El programa ─────────────────────────────────────────────────────────────

    /// El idioma del sistema: "es-PE".
    fn language(&self) -> Option<String>;
    /// Lo que la interfaz tiene que saber y solo existe en este aparato.
    fn extras(&self) -> Map<String, Value> {
        Map::new()
    }
    /// Cómo se cambia esta copia por una más nueva. `None`: hay que descargarla a mano.
    fn installer(&self) -> Option<Box<dyn Installer>>;
    /// Pone en su lugar una versión lista y vuelve a abrir la app.
    fn install(&self, ready: Box<dyn Ready>);
    /// Cierra la app y la vuelve a abrir.
    fn restart(&self);
    fn quit(&self);
}
