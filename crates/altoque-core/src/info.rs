//! Constantes de producto y de protocolo.

use std::net::Ipv4Addr;

pub const NAME: &str = "Al Toque";

/// Identificador sin espacios: carpetas, registro, tubería local.
pub const ID: &str = "AlToque";

/// Versión del protocolo, negociada por ALPN.
pub const PROTOCOL_VERSION: i32 = 1;
pub const ALPN: &[u8] = b"altoque/1";

/// Puerto TCP de sesiones por defecto (no registrado en IANA).
pub const DEFAULT_TCP_PORT: u16 = 45831;

/// Puerto TCP de la versión servidor: lo usan los equipos y también los navegadores.
pub const HUB_PORT: u16 = 45833;

/// Puerto UDP de descubrimiento (no registrado en IANA).
pub const DISCOVERY_PORT: u16 = 45832;

/// Grupo multicast de ámbito local (239.255.0.0/16).
pub const MULTICAST_GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 45, 83);

/// Extensión de los archivos a medio recibir.
pub const PART_EXTENSION: &str = ".altoque-part";

/// La publicación fija la versión con `ALTOQUE_VERSION`; en desarrollo, la del paquete.
pub const VERSION: &str = match option_env!("ALTOQUE_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

pub const fn os_name() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "android") {
        "android"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}
