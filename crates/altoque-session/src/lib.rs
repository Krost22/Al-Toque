//! La sesión de la versión personal: escucha al núcleo, decide qué se muestra y hace lo que piden las páginas (`ui/app`).
//!
//! No sabe quién dibuja esas páginas. En el escritorio son ventanas de Tauri (`altoque-app`) y en el teléfono una vista web
//! de Android (`altoque-android`): cada uno pone lo suyo con [`Host`].

pub mod commands;
mod corner;
mod host;
pub mod pages;
mod people;
mod places;
mod sending;
mod session;
mod state;
pub mod updates;

pub use corner::{Card, CopyView, Corner};
pub use host::{Host, Later, Pick, Sound};
pub use people::PromptView;
pub use session::Session;
pub use state::{Topic, parse_mode};
