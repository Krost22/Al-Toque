//! Las fotos de perfil: la de este equipo y las que mandan sus compañeros. Cada una se guarda con su huella por nombre.

use std::collections::HashSet;
use std::fs;
use std::io::{self, BufReader, Cursor};
use std::path::{Path, PathBuf};

use image::Limits;
use image::imageops::FilterType;
use parking_lot::{Mutex, MutexGuard};
use serde::Deserialize;

use crate::bus::Event;
use crate::security::sha256;
use crate::shared::Shared;
use crate::transfer::lent;
use crate::{secure_file, thumbs};

/// El lado de una foto. La más grande que se dibuja mide 88 puntos: alcanza hasta para las pantallas más finas.
const SIDE: u32 = 384;
/// Lo más que ocupa una al viajar.
pub const MAX_BYTES: usize = 256 << 10;
/// El lado mayor de la que se está encuadrando: de sobra para acercarla sin que pierda detalle.
const DRAFT_SIDE: u32 = 1600;
/// Lo más grande que se abre de otros.
const THEIR_SIDE: u32 = 1024;

pub struct Portraits {
    dir: PathBuf,
    /// Guardar una y borrar las que sobran, de a uno: si no, se borraría la que se está estrenando.
    turn: Mutex<()>,
}

/// La huella de una foto: también es el nombre de su archivo, así que no puede ser cualquier cosa.
pub fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn hash_of(bytes: &[u8]) -> String {
    hex::encode(sha256(bytes))
}

/// Una imagen recién elegida, que la persona todavía está encuadrando.
pub struct Draft {
    pub hash: String,
    pub width: u32,
    pub height: u32,
    pub jpeg: Vec<u8>,
}

/// La parte de una imagen que se queda, en sus píxeles.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Square {
    pub x: u32,
    pub y: u32,
    pub side: u32,
}

impl Draft {
    pub fn open(path: &Path) -> io::Result<Self> {
        let picture = thumbs::open(BufReader::new(lent::open(path)?), thumbs::roomy(), |p| {
            if p.width().max(p.height()) > DRAFT_SIDE { p.resize(DRAFT_SIDE, DRAFT_SIDE, FilterType::Triangle) } else { p }
        })?;
        let jpeg = thumbs::to_jpeg(&picture, 92)?;
        Ok(Self { hash: hash_of(&jpeg), width: picture.width(), height: picture.height(), jpeg })
    }
}

impl Portraits {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, turn: Mutex::default() }
    }

    fn file(&self, hash: &str) -> PathBuf {
        self.dir.join(format!("{hash}.jpg"))
    }

    pub fn read(&self, hash: &str) -> Option<Vec<u8>> {
        if is_hash(hash) { secure_file::read(&self.file(hash)) } else { None }
    }

    pub fn has(&self, hash: &str) -> bool {
        is_hash(hash) && self.file(hash).is_file()
    }

    /// Nunca se guardan los bytes que llegan: se abre la imagen y se vuelve a escribir. Así no queda nada que no sea la foto, ni
    /// dónde ni con qué cámara se tomó. Sin `square`, el cuadro del medio.
    fn redraw(bytes: &[u8], most: u32, square: Option<Square>) -> io::Result<Vec<u8>> {
        let mut limits = Limits::default();
        limits.max_alloc = Some(u64::from(most) * u64::from(most) * 8);
        limits.max_image_width = Some(most);
        limits.max_image_height = Some(most);
        let picture = thumbs::open(Cursor::new(bytes), limits, |p| {
            let (width, height) = (p.width(), p.height());
            let most = width.min(height);
            let middle = Square { x: (width - most) / 2, y: (height - most) / 2, side: most };
            let Square { x, y, side } = square.unwrap_or(middle);
            let side = side.clamp(1, most);
            let cut = p.crop_imm(x.min(width - side), y.min(height - side), side, side);
            if side > SIDE { cut.resize_exact(SIDE, SIDE, FilterType::Lanczos3) } else { cut }
        })?;
        for quality in [88, 70, 45] {
            let jpeg = thumbs::to_jpeg(&picture, quality)?;
            if jpeg.len() <= MAX_BYTES {
                return Ok(jpeg);
            }
        }
        Err(io::ErrorKind::FileTooLarge.into())
    }

    fn tidy(&self, used: &HashSet<String>, _turn: &MutexGuard<'_, ()>) {
        for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.strip_suffix(".jpg").is_none_or(|hash| !used.contains(hash)) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

impl Shared {
    /// Cambia la foto de este equipo. Sin ninguna, vuelve a ser su personaje.
    pub(crate) fn set_portrait(&self, chosen: Option<(&Draft, Square)>) -> io::Result<()> {
        let turn = self.portraits.turn.lock();
        let portrait = match chosen {
            Some((draft, square)) => {
                let jpeg = Portraits::redraw(&draft.jpeg, DRAFT_SIDE, Some(square))?;
                let hash = hash_of(&jpeg);
                secure_file::write(&self.portraits.file(&hash), &jpeg)?;
                Some(hash)
            }
            None => None,
        };
        self.update_settings(|s| s.portrait = portrait);
        self.drop_unused_portraits(&turn);
        Ok(())
    }

    /// Un compañero cambió la suya. `bytes` falta si la quitó, o si ya se tenía.
    pub(crate) fn set_portrait_of(&self, peer: &str, hash: Option<String>, bytes: Option<&[u8]>) -> io::Result<()> {
        let turn = self.portraits.turn.lock();
        if let (Some(hash), Some(bytes)) = (&hash, bytes) {
            secure_file::write(&self.portraits.file(hash), &Portraits::redraw(bytes, THEIR_SIDE, None)?)?;
        }
        if self.trust.find(peer).is_none_or(|t| t.portrait == hash) {
            return Ok(());
        }
        self.trust.update(peer, |t| t.portrait = hash)?;
        self.drop_unused_portraits(&turn);
        self.bus.emit(Event::Peers);
        Ok(())
    }

    /// Borra las que ya no son de nadie.
    pub fn tidy_portraits(&self) {
        self.drop_unused_portraits(&self.portraits.turn.lock());
    }

    fn drop_unused_portraits(&self, turn: &MutexGuard<'_, ()>) {
        let mine = self.settings.read(|s| s.portrait.clone());
        self.portraits.tidy(&self.trust.all().into_iter().filter_map(|t| t.portrait).chain(mine).collect(), turn);
    }
}

#[cfg(test)]
mod tests {
    use image::{DynamicImage, ImageFormat, Rgb, RgbImage};

    use super::*;

    /// La mitad izquierda roja y la derecha azul.
    fn picture(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        let drawn = RgbImage::from_fn(width, height, |x, _| if x < width / 2 { Rgb([220, 20, 20]) } else { Rgb([20, 20, 220]) });
        DynamicImage::from(drawn).write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    fn drawn(jpeg: &[u8]) -> RgbImage {
        image::load_from_memory_with_format(jpeg, ImageFormat::Jpeg).unwrap().to_rgb8()
    }

    #[test]
    fn queda_el_cuadro_elegido_y_nada_mas() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vacaciones.png");
        // Lo que venga detrás de la imagen no pasa.
        fs::write(&path, [picture(2400, 1200, ImageFormat::Png), b"<script>alert(1)</script>".to_vec()].concat()).unwrap();
        let draft = Draft::open(&path).unwrap();
        assert_eq!((draft.width, draft.height), (1600, 800));

        let cut = |square| drawn(&Portraits::redraw(&draft.jpeg, DRAFT_SIDE, square).unwrap());
        let left = cut(Some(Square { x: 0, y: 100, side: 600 }));
        assert_eq!((left.width(), left.height()), (SIDE, SIDE));
        assert!(left.pixels().all(|p| p[0] > 180 && p[2] < 70));
        // Uno que se sale se acomoda, y sin elegir es el del medio.
        assert!(cut(Some(Square { x: 9000, y: 9000, side: 500 })).pixels().all(|p| p[2] > 180));
        let middle = cut(None);
        assert!(middle.get_pixel(5, 5)[0] > 180 && middle.get_pixel(SIDE - 5, 5)[2] > 180);

        let jpeg = Portraits::redraw(&fs::read(&path).unwrap(), 2400, None).unwrap();
        assert!(jpeg.len() <= MAX_BYTES && !jpeg.windows(7).any(|w| w == b"<script"));
        // Una chica no se agranda.
        assert_eq!(drawn(&Portraits::redraw(&picture(90, 60, ImageFormat::Jpeg), DRAFT_SIDE, None).unwrap()).width(), 60);
    }

    #[test]
    fn lo_que_no_es_una_foto_o_es_enorme_no_se_abre() {
        assert!(Portraits::redraw(b"MZ un programa", THEIR_SIDE, None).is_err());
        assert!(Portraits::redraw(&picture(THEIR_SIDE + 1, 20, ImageFormat::Png), THEIR_SIDE, None).is_err());
    }

    #[test]
    fn el_nombre_no_puede_salir_de_la_carpeta() {
        assert!(is_hash(&hash_of(b"una foto")));
        assert!(!is_hash("../identity.bin") && !is_hash(&"A".repeat(64)));
        assert!(Portraits::new("/etc".into()).read("../etc/hostname").is_none());
    }
}
