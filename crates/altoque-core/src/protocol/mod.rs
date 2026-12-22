//! Lo que viaja entre equipos: tramas, mensajes y conexiones TLS mutuas con claves fijadas.

mod connection;
pub mod frames;
mod listener;
pub mod messages;
pub mod tls;

pub use connection::{PeerConnection, Secured, configure, dial};
pub use frames::{Frame, FrameReader, FrameType, FrameWriter};
pub use listener::{Listener, ListenerConfig, bind};
