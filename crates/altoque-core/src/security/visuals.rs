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
