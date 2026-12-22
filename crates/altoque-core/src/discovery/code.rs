//! Código de conexión para redes que bloquean el multicast, por ejemplo `K7Q2-9XM4`.
//!
//! Codifica la IPv4 y unos bits de la huella, para detectar errores de tipeo; el puerto se añade si no es el
//! predeterminado. No es un mecanismo de seguridad: la identidad se verifica igual que siempre.

use std::net::{Ipv4Addr, SocketAddrV4};

use crate::info::DEFAULT_TCP_PORT;
use crate::security::base32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionCode {
    pub addr: SocketAddrV4,
    check: u32,
    check_bits: u32,
}

fn check_value(fingerprint: &[u8; 32], bits: u32) -> u32 {
    u32::from(u16::from_be_bytes([fingerprint[0], fingerprint[1]])) >> (16 - bits)
}

pub fn create(addr: SocketAddrV4, fingerprint: &[u8; 32]) -> String {
    let ip = u64::from(u32::from(*addr.ip()));
    let raw = if addr.port() == DEFAULT_TCP_PORT {
        base32::crockford_encode((ip << 8) | u64::from(check_value(fingerprint, 8)), 40)
    } else {
        base32::crockford_encode((ip << 28) | (u64::from(addr.port()) << 12) | u64::from(check_value(fingerprint, 12)), 60)
    };
    raw.as_bytes().chunks(4).map(|c| std::str::from_utf8(c).expect("alfabeto ASCII")).collect::<Vec<_>>().join("-")
}

impl ConnectionCode {
    pub fn parse(text: &str) -> Option<Self> {
        let (value, chars) = base32::crockford_decode(text.trim())?;
        let (ip, port, check, check_bits) = match chars {
            8 => (value >> 8, DEFAULT_TCP_PORT, value & 0xFF, 8),
            12 => (value >> 28, (value >> 12) as u16, value & 0xFFF, 12),
            _ => return None,
        };
        (port > 0).then(|| Self { addr: SocketAddrV4::new(Ipv4Addr::from(ip as u32), port), check: check as u32, check_bits })
    }

    /// ¿La huella del equipo al que nos conectamos coincide con la del código?
    pub fn matches(&self, fingerprint: &[u8; 32]) -> bool {
        check_value(fingerprint, self.check_bits) == self.check
    }
}
