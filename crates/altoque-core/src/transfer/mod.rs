//! Envío y recepción de archivos entre equipos.

mod client;
mod incoming;
mod info;
pub mod kinds;
pub mod lent;
mod manifest;
pub mod names;
mod offer;
pub mod origin;
mod plan;
mod server;
mod session;

pub use client::{Relocate, Target, TransferClient};
pub use incoming::{IncomingFile, create_reserved, reserve, sweep};
pub use info::{Details, Direction, TransferInfo, TransferSnapshot, TransferState};
pub use kinds::Category;
pub use manifest::{Manifest, OutgoingFile};
pub use offer::IncomingOffer;
pub use plan::{PlannedFile, ReceivePlan, missing_space};
pub use server::TransferServer;

/// Tope de archivos por envío.
pub const MAX_FILES: usize = 100_000;

/// El de los equipos que no anuncian [`MANY`](crate::protocol::messages::caps::MANY): la respuesta, con un permiso por archivo,
/// no les cabe en una trama.
const COMMON_FILES: usize = 15_000;
