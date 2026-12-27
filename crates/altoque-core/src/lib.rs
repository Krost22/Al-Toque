//! Núcleo de Al Toque, sin interfaz: identidad, descubrimiento, transferencias y chats en la red local.
//!
//! Habla el mismo protocolo y lee los mismos datos que las versiones 0.2.x (escritas en C#): quien se actualiza conserva
//! su identidad, sus compañeros y sus chats.

mod activity;
mod agent;
pub mod bus;
mod calls;
pub mod chat;
pub mod discovery;
pub mod error;
pub mod hub;
pub mod info;
pub mod ipc;
pub mod log;
pub mod pairing;
pub mod paths;
pub mod portraits;
mod profile;
pub mod protocol;
pub mod releases;
pub mod secure_file;
pub mod security;
mod shared;
pub mod storage;
pub mod text;
pub mod thumbs;
pub mod transfer;

pub use activity::Activity;
pub use agent::{Agent, AgentOptions, Destination, PublicNetworkCheck};
pub use bus::{Bus, Event, Picked};
pub use error::{Error, Result, codes};
pub use shared::Shared;
