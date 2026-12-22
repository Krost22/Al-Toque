//! Conversaciones con cada compañero y el enlace permanente que las sincroniza.

mod link;
mod store;

pub use link::LinkService;
pub use store::{ChatFile, ChatKind, ChatMessage, ChatStore, ChatSummary, clean};
