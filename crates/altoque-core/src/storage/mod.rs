//! Lo que Al Toque guarda en este equipo. Los formatos son los de las versiones 0.2.x.

pub mod folders;
pub mod groups;
mod history;
mod peer_cache;
mod settings;
mod trust;

pub use groups::ContactGroup;
pub use history::{HistoryEntry, HistoryStore, MAX_PATHS};
pub use peer_cache::{PeerCache, PeerCacheEntry};
pub use settings::{AppSettings, ConflictPolicy, MAX_PINNED, PinnedChat, ReceiveMode, SettingsStore};
pub use trust::{TrustStore, TrustedPeer};
