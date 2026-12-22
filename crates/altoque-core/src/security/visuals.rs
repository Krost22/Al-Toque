//! Huella visual derivada del deviceId: un color estable y unos símbolos. Ayuda a notar a un impostor de un vistazo
//! ("Andrés siempre es naranja").

use super::sha256;

const SYMBOLS: [&str; 16] = ["●", "▲", "■", "◆", "★", "♥", "♣", "♠", "♪", "☀", "☾", "✚", "✿", "☂", "⚑", "✈"];

fn hash(device_id: &str) -> [u8; 32] {
    sha256(format!("altoque-visual:{device_id}").as_bytes())
}

/// Color `#RRGGBB` con luminosidad suficiente para texto blanco encima. Se saltan los tonos 225°–260° para que ningún
/// compañero se confunda con el índigo de la marca.
pub fn color_hex(device_id: &str) -> String {
    let h = hash(device_id);
    let mut hue = f64::from(((u32::from(h[0]) << 8) | u32::from(h[1])) % 325);
    if hue >= 225.0 {
        hue += 35.0;
    }
    let s = 0.55 + f64::from(h[2]) / 255.0 * 0.2;
    let l = 0.40 + f64::from(h[3]) / 255.0 * 0.08;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (hue / 60.0 % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match hue {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |v: f64| ((v + m) * 255.0).round_ties_even() as u8;
    format!("#{:02X}{:02X}{:02X}", byte(r), byte(g), byte(b))
}

/// Los personajes de los avatares, en el orden del selector.
pub const AVATARS: [&str; 24] = [
    "gato", "perro", "zorro", "oso", "polar", "panda", "conejo", "rana", "ballena", "medusa", "fantasma", "hongo", "cactus",
    "nube", "caracol", "tetera", "ajolote", "pinguino", "leon", "robot", "ninja", "piedra", "elefante", "tostada",
];

/// El avatar clásico: la inicial sobre el color de la identidad.
pub const INITIAL: &str = "inicial";

/// El personaje de un equipo: el que eligió o, si no eligió (o esta versión no conoce el suyo), uno fijo que sale de su id.
pub fn avatar<'a>(chosen: Option<&'a str>, device_id: &str) -> &'a str {
    chosen.filter(|c| *c == INITIAL || AVATARS.contains(c)).unwrap_or_else(|| {
        let h = sha256(format!("altoque-avatar:{device_id}").as_bytes());
        AVATARS[usize::from(u16::from_be_bytes([h[0], h[1]])) % AVATARS.len()]
    })
}

/// Cuatro símbolos, por ejemplo "★ ♪ ▲ ☂".
pub fn symbols(device_id: &str) -> String {
    let h = hash(device_id);
    (0..4).map(|i| SYMBOLS[usize::from(h[8 + i] & 15)]).collect::<Vec<_>>().join(" ")
}

/// Forma legible y corta del deviceId, por ejemplo "MZXW-6YTB".
pub fn short_code(device_id: &str) -> String {
    let upper = device_id.to_ascii_uppercase();
    match (upper.get(..4), upper.get(4..8)) {
        (Some(a), Some(b)) => format!("{a}-{b}"),
        _ => upper,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_avatar_de_quien_no_eligio_es_el_mismo_que_en_la_version_anterior() {
        // Calculados con la fórmula de la 0.2.2: SHA-256 de "altoque-avatar:" y el id, los dos primeros bytes, módulo 24.
        for id in ["mzxw6ytboi", "aaaaaaaa", "equipo-de-prueba"] {
            let h = sha256(format!("altoque-avatar:{id}").as_bytes());
            assert_eq!(avatar(None, id), AVATARS[(usize::from(h[0]) * 256 + usize::from(h[1])) % 24]);
        }
        assert_eq!(avatar(Some("rana"), "x"), "rana");
        assert_eq!(avatar(Some(INITIAL), "x"), INITIAL);
        // Uno de una versión futura: se muestra el de siempre, no un hueco.
        assert_eq!(avatar(Some("unicornio"), "x"), avatar(None, "x"));
    }
}
