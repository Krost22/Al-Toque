//! Limpieza de los textos cortos que viajan por la red.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

pub const MAX_ALIAS: usize = 40;
pub const MAX_MESSAGE: usize = 500;

/// Caracteres que cambian la dirección del texto: permiten disfrazar "exe.pdf".
pub fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}')
}

/// Caracteres de ancho cero o de formato que permiten nombres engañosos.
pub fn is_invisible_format(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}' | '\u{00AD}' | '\u{FFF9}'..='\u{FFFB}')
}

/// Sin controles ni caracteres bidireccionales y con un largo máximo (en unidades UTF-16, como lo cuentan las
/// versiones anteriores: los dos lados deben llegar al mismo resultado).
pub fn clean_short(text: &str, max: usize) -> Option<String> {
    let mut out = String::with_capacity(text.len().min(max * 4));
    let mut length = 0;
    for c in text.nfc() {
        if (c.is_control() && c != '\n') || is_bidi_control(c) || is_invisible_format(c) {
            continue;
        }
        if length + c.len_utf16() > max {
            break;
        }
        length += c.len_utf16();
        out.push(c);
    }
    let trimmed = out.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Para buscar sin que importen las mayúsculas ni las tildes.
pub fn fold(text: &str) -> String {
    text.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).collect()
}

pub fn clean_alias(alias: &str) -> Option<String> {
    clean_short(&alias.replace('\n', " "), MAX_ALIAS)
}

/// Id de avatar: de 2 a 16 letras ASCII minúsculas; cualquier otra cosa se descarta.
pub fn clean_avatar(avatar: &str) -> Option<String> {
    ((2..=16).contains(&avatar.len()) && avatar.bytes().all(|b| b.is_ascii_lowercase())).then(|| avatar.to_owned())
}
