//! Miniaturas de las imágenes, guardadas para no rehacerlas.

use std::fs;
use std::io::{self, BufRead, BufReader, Seek};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageReader, Limits};
use tokio::sync::Semaphore;

use crate::secure_file;
use crate::security::sha256;
use crate::transfer::{kinds, lent};

const MAX_BYTES: i64 = 80 << 20;
const KEEP: Duration = Duration::from_secs(60 * 24 * 3600);

/// Las imágenes que se saben abrir.
pub const EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp"];

pub fn is_supported(name: &str, size: i64) -> bool {
    size <= MAX_BYTES && EXTENSIONS.contains(&kinds::extension(name).as_str())
}

pub struct Thumbs {
    dir: PathBuf,
    /// El lado mayor, en píxeles.
    side: u32,
    /// Abrir fotos grandes gasta memoria y procesador: de a dos.
    turns: Semaphore,
}

impl Thumbs {
    pub fn new(dir: PathBuf, side: u32) -> Self {
        Self { dir, side, turns: Semaphore::new(2) }
    }

    /// El archivo con la miniatura; se crea la primera vez.
    pub async fn get(&self, source: &Path) -> io::Result<PathBuf> {
        let meta = fs::metadata(source)?;
        let version = format!("{}|{}|{:?}", source.display(), meta.len(), meta.modified()?);
        let thumb = self.dir.join(format!("{}.jpg", &hex::encode(sha256(version.as_bytes()))[..32]));
        if thumb.is_file() {
            return Ok(thumb);
        }
        let _turn = self.turns.acquire().await.map_err(io::Error::other)?;
        let (source, target, side) = (source.to_owned(), thumb.clone(), self.side);
        tokio::task::spawn_blocking(move || create(&source, &target, side)).await.map_err(io::Error::other)??;
        Ok(thumb)
    }

    /// Borra las que nadie pide hace tiempo (o de archivos que ya no están).
    pub fn tidy(&self) {
        let old = SystemTime::now() - KEEP;
        for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if entry.metadata().and_then(|m| m.modified()).is_ok_and(|m| m < old) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

fn create(source: &Path, target: &Path, side: u32) -> io::Result<()> {
    let picture = open(BufReader::new(lent::open(source)?), roomy(), |p| p.thumbnail(side, side))?;
    secure_file::write(target, &to_jpeg(&picture, 82)?)
}

/// Límites para lo que eligió la persona: caben las fotos más grandes que hace una cámara.
pub(crate) fn roomy() -> Limits {
    let mut limits = Limits::default();
    limits.max_alloc = Some(400 << 20);
    limits.max_image_width = Some(30_000);
    limits.max_image_height = Some(30_000);
    limits
}

/// Abre una imagen y la deja derecha. Los límites importan: una chica en disco puede ocupar gigas en memoria. `shrink` va antes
/// de enderezarla, que así cuesta menos.
pub(crate) fn open(
    source: impl BufRead + Seek,
    limits: Limits,
    shrink: impl FnOnce(DynamicImage) -> DynamicImage,
) -> io::Result<DynamicImage> {
    let mut reader = ImageReader::new(source).with_guessed_format()?;
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(io::Error::other)?;
    let orientation = decoder.orientation().map_err(io::Error::other)?;
    let mut picture = shrink(DynamicImage::from_decoder(decoder).map_err(io::Error::other)?);
    picture.apply_orientation(orientation);
    Ok(picture)
}

/// JPEG no tiene transparencia: lo transparente queda sobre blanco.
pub(crate) fn to_jpeg(picture: &DynamicImage, quality: u8) -> io::Result<Vec<u8>> {
    let rgba = picture.to_rgba8();
    let rgb = image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let blend = |c: u8| ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8;
        image::Rgb([blend(r), blend(g), blend(b)])
    });
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality)
        .write_image(&rgb, rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
        .map_err(io::Error::other)?;
    Ok(bytes)
}
