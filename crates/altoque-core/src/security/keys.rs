//! Cómo se identifica a un compañero a partir de su clave pública.

use super::{base32, sha256};

/// Longitud del deviceId: 128 bits en base32 sin relleno.
pub const DEVICE_ID_LEN: usize = 26;

/// SubjectPublicKeyInfo de una clave ECDSA P-256 hasta el punto, que va sin comprimir.
const P256_PREFIX: [u8; 27] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03,
    0x01, 0x07, 0x03, 0x42, 0x00, 0x04,
];

/// Solo se admiten claves ECDSA P-256: reduce la superficie de ataque.
pub fn is_acceptable(spki: &[u8]) -> bool {
    spki.len() == 91 && spki.starts_with(&P256_PREFIX)
}

pub fn spki_from_point(point: &[u8]) -> Vec<u8> {
    [&P256_PREFIX[..26], point].concat()
}

pub fn device_id(spki: &[u8]) -> String {
    base32::encode(&sha256(spki)[..16])
}

pub fn is_valid_device_id(id: &str) -> bool {
    base32::is_valid(id, DEVICE_ID_LEN)
}
