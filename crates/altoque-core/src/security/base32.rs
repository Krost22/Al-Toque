//! Base32: minúsculas RFC 4648 para identificadores y Crockford para lo que la gente escribe a mano.

const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

pub fn encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len() * 8 / 5 + 1);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &b in data {
        buffer = (buffer << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            out.push(ALPHABET[(buffer >> (bits - 5)) as usize & 31] as char);
            bits -= 5;
        }
    }
    if bits > 0 {
        out.push(ALPHABET[(buffer << (5 - bits)) as usize & 31] as char);
    }
    out
}

pub fn is_valid(value: &str, expected_len: usize) -> bool {
    value.len() == expected_len && value.bytes().all(|b| ALPHABET.contains(&b))
}

/// Un identificador aleatorio de 128 bits (26 caracteres).
pub fn random_id() -> String {
    encode(&super::random_bytes::<16>())
}

pub fn crockford_encode(mut value: u64, bits: u32) -> String {
    let mut chars = vec![0u8; bits.div_ceil(5) as usize];
    for c in chars.iter_mut().rev() {
        *c = CROCKFORD[(value & 31) as usize];
        value >>= 5;
    }
    String::from_utf8(chars).expect("alfabeto ASCII")
}

/// Acepta minúsculas, separadores y confusiones típicas (O→0, I/L→1). Devuelve el valor y cuántos caracteres tenía.
pub fn crockford_decode(text: &str) -> Option<(u64, usize)> {
    let (mut value, mut count) = (0u64, 0);
    for raw in text.chars() {
        let c = match raw.to_ascii_uppercase() {
            '-' | ' ' | '_' => continue,
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        };
        let index = CROCKFORD.iter().position(|&x| x as char == c)?;
        if count >= 12 {
            return None;
        }
        value = (value << 5) | index as u64;
        count += 1;
    }
    (count > 0).then_some((value, count))
}
