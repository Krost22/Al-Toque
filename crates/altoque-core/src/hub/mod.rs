//! El servidor de la red ("versión servidor"), visto desde la versión personal: unirse, avisar la actividad, cumplir sus
//! reglas y consultar sus almacenes. Los tipos de `api` los comparte con el programa del servidor.

pub mod api;
mod client;
mod download;
mod http;
mod rules;

pub use client::{HubClient, HubView, join_code};
pub use download::encode_path;
pub use http::{HubAddr, HubHttp, next_chunk};
pub use rules::{Broken, Rules};
