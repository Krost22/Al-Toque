//! Quién está en la red: anuncios UDP, interfaces locales, códigos de conexión y la lista de equipos.

pub mod code;
mod directory;
pub mod network;
mod packet;
mod service;

pub use directory::{PeerDirectory, PeerInfo, Presence};
pub use packet::Packet;
pub use service::{Advert, DiscoveryHandler, DiscoveryService, Hint};
