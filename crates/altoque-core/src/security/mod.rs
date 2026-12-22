//! Identidad del equipo, protección de secretos y sellado de la configuración.

pub mod base32;
pub mod identity;
pub mod keys;
mod pkcs12;
pub mod protector;
pub mod sealer;
pub mod visuals;

pub use identity::DeviceIdentity;
pub use protector::{FilePermissions, SecretProtector, default_protector};
pub use sealer::Sealer;

/// Compara sin revelar por el tiempo dónde está la diferencia.
pub fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    use subtle::ConstantTimeEq;
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    rand::fill(&mut bytes[..]);
    bytes
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(data).into()
}
