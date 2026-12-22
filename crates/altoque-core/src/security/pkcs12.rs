//! Lee la clave de las identidades que crearon las versiones 0.2.x, guardadas como PKCS#12 sin contraseña.
//!
//! Solo interesa la clave: el certificado es un envoltorio que se vuelve a firmar. El archivo ya viene autenticado por
//! DPAPI o por los permisos de la carpeta, así que no se comprueba su MAC.

use cbc::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
use sha1::Digest;

const OID_DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01];
const OID_ENCRYPTED_DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x06];
const OID_KEY_BAG: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x0A, 0x01, 0x01];
const OID_SHROUDED_KEY_BAG: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x0A, 0x01, 0x02];
const OID_PBE_SHA1_3DES: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x01, 0x03];
const OID_PBES2: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x05, 0x0D];
const OID_HMAC_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02, 0x09];
const OID_AES256_CBC: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2A];
const OID_AES128_CBC: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x02];

const SEQUENCE: u8 = 0x30;
const INTEGER: u8 = 0x02;
const OCTETS: u8 = 0x04;
const OID: u8 = 0x06;
const CONTEXT_0: u8 = 0xA0;

/// Lector DER mínimo: longitudes definidas y nada más.
#[derive(Clone, Copy)]
struct Der<'a>(&'a [u8]);

impl<'a> Der<'a> {
    fn next(&mut self) -> Option<(u8, &'a [u8])> {
        let (&tag, rest) = self.0.split_first()?;
        let (&first, mut rest) = rest.split_first()?;
        let mut len = usize::from(first);
        if first >= 0x80 {
            let count = usize::from(first & 0x7F);
            if count == 0 || count > 4 {
                return None;
            }
            let (bytes, after) = rest.split_at_checked(count)?;
            len = bytes.iter().fold(0, |acc, &b| (acc << 8) | usize::from(b));
            rest = after;
        }
        let (content, after) = rest.split_at_checked(len)?;
        self.0 = after;
        Some((tag, content))
    }

    fn expect(&mut self, tag: u8) -> Option<&'a [u8]> {
        self.next().filter(|(t, _)| *t == tag).map(|(_, content)| content)
    }

    fn enter(&mut self, tag: u8) -> Option<Der<'a>> {
        self.expect(tag).map(Der)
    }

    fn number(&mut self) -> Option<u32> {
        let bytes = self.expect(INTEGER)?;
        (bytes.len() <= 5).then(|| bytes.iter().fold(0u64, |acc, &b| (acc << 8) | u64::from(b)))?.try_into().ok()
    }
}

/// El escalar de la clave privada P-256, si el archivo trae una.
pub fn p256_scalar(pfx: &[u8]) -> Option<[u8; 32]> {
    let mut pfx = Der(pfx).enter(SEQUENCE)?;
    pfx.number()?;
    let mut auth_safe = pfx.enter(SEQUENCE)?;
    if auth_safe.expect(OID)? != OID_DATA {
        return None;
    }
    let mut parts = Der(auth_safe.enter(CONTEXT_0)?.expect(OCTETS)?).enter(SEQUENCE)?;
    while let Some(mut part) = parts.enter(SEQUENCE) {
        let kind = part.expect(OID)?;
        let mut content = part.enter(CONTEXT_0)?;
        let found = if kind == OID_DATA {
            scalar_in_bags(content.expect(OCTETS)?)
        } else if kind == OID_ENCRYPTED_DATA {
            decrypt_safe(content).and_then(|safe| scalar_in_bags(&safe))
        } else {
            None
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

fn decrypt_safe(mut content: Der) -> Option<Vec<u8>> {
    let mut data = content.enter(SEQUENCE)?;
    data.number()?;
    let mut info = data.enter(SEQUENCE)?;
    info.expect(OID)?;
    let algorithm = info.enter(SEQUENCE)?;
    let (_, cipher_text) = info.next()?;
    decrypt(algorithm, cipher_text, |plain| Der(plain).enter(SEQUENCE).is_some())
}

fn scalar_in_bags(safe: &[u8]) -> Option<[u8; 32]> {
    let mut bags = Der(safe).enter(SEQUENCE)?;
    while let Some(mut bag) = bags.enter(SEQUENCE) {
        let kind = bag.expect(OID)?;
        let value = bag.expect(CONTEXT_0)?;
        if kind == OID_KEY_BAG {
            return scalar_in_pkcs8(value);
        }
        if kind == OID_SHROUDED_KEY_BAG {
            let mut encrypted = Der(value).enter(SEQUENCE)?;
            let algorithm = encrypted.enter(SEQUENCE)?;
            let plain = decrypt(algorithm, encrypted.expect(OCTETS)?, |plain| scalar_in_pkcs8(plain).is_some())?;
            return scalar_in_pkcs8(&plain);
        }
    }
    None
}

fn scalar_in_pkcs8(pkcs8: &[u8]) -> Option<[u8; 32]> {
    let mut info = Der(pkcs8).enter(SEQUENCE)?;
    info.number()?;
    info.enter(SEQUENCE)?;
    let mut key = Der(info.expect(OCTETS)?).enter(SEQUENCE)?;
    key.number()?;
    key.expect(OCTETS)?.try_into().ok()
}

/// Descifra probando las dos formas de "sin contraseña" que existen: ningún byte y una cadena vacía terminada en cero.
fn decrypt(mut algorithm: Der, cipher_text: &[u8], is_valid: impl Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
    let oid = algorithm.expect(OID)?;
    let params = algorithm.enter(SEQUENCE)?;
    let attempts: Vec<Option<Vec<u8>>> = if oid == OID_PBE_SHA1_3DES {
        [&[][..], &[0, 0][..]].into_iter().map(|password| pbe_3des(params, password, cipher_text)).collect()
    } else if oid == OID_PBES2 {
        vec![pbes2(params, cipher_text)]
    } else {
        return None;
    };
    attempts.into_iter().flatten().find(|plain| is_valid(plain))
}

fn pbe_3des(mut params: Der, password: &[u8], cipher_text: &[u8]) -> Option<Vec<u8>> {
    let salt = params.expect(OCTETS)?;
    let iterations = params.number()?;
    let key = kdf(password, salt, 1, iterations, 24);
    let iv = kdf(password, salt, 2, iterations, 8);
    cbc::Decryptor::<des::TdesEde3>::new_from_slices(&key, &iv).ok()?.decrypt_padded_vec::<Pkcs7>(cipher_text).ok()
}

fn pbes2(mut params: Der, cipher_text: &[u8]) -> Option<Vec<u8>> {
    let mut derivation = params.enter(SEQUENCE)?;
    derivation.expect(OID)?;
    let mut derivation = derivation.enter(SEQUENCE)?;
    let salt = derivation.expect(OCTETS)?;
    let iterations = derivation.number()?;
    let mut sha256 = false;
    while let Some((tag, content)) = derivation.next() {
        if tag == SEQUENCE {
            sha256 = Der(content).expect(OID)? == OID_HMAC_SHA256;
        }
    }
    let mut scheme = params.enter(SEQUENCE)?;
    let cipher = scheme.expect(OID)?;
    let iv = scheme.expect(OCTETS)?;
    let mut key = [0u8; 32];
    if sha256 {
        pbkdf2::pbkdf2_hmac::<sha2::Sha256>(b"", salt, iterations, &mut key);
    } else {
        pbkdf2::pbkdf2_hmac::<sha1::Sha1>(b"", salt, iterations, &mut key);
    }
    if cipher == OID_AES256_CBC {
        cbc::Decryptor::<aes::Aes256>::new_from_slices(&key, iv).ok()?.decrypt_padded_vec::<Pkcs7>(cipher_text).ok()
    } else if cipher == OID_AES128_CBC {
        cbc::Decryptor::<aes::Aes128>::new_from_slices(&key[..16], iv).ok()?.decrypt_padded_vec::<Pkcs7>(cipher_text).ok()
    } else {
        None
    }
}

/// Derivación de claves de PKCS#12 con SHA-1 (RFC 7292, apéndice B.2).
fn kdf(password: &[u8], salt: &[u8], id: u8, iterations: u32, len: usize) -> Vec<u8> {
    const BLOCK: usize = 64;
    let fill = |data: &[u8]| -> Vec<u8> { data.iter().copied().cycle().take(data.len().div_ceil(BLOCK) * BLOCK).collect() };
    let mut input = [fill(salt), fill(password)].concat();
    let mut out = Vec::with_capacity(len + 20);
    while out.len() < len {
        let mut a = sha1::Sha1::new_with_prefix([id; BLOCK]).chain_update(&input).finalize();
        for _ in 1..iterations {
            a = sha1::Sha1::digest(a);
        }
        out.extend_from_slice(&a);
        for chunk in input.chunks_mut(BLOCK) {
            let mut carry = 1u16;
            for (k, byte) in chunk.iter_mut().enumerate().rev() {
                let sum = u16::from(*byte) + u16::from(a[k % 20]) + carry;
                *byte = sum as u8;
                carry = sum >> 8;
            }
        }
    }
    out.truncate(len);
    out
}
