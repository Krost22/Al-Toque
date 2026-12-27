//! Las versiones publicadas en GitHub: de ahí se actualizan la versión personal, la del servidor y Android.
//!
//! Todo es bloqueante: se llama desde un hilo aparte.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use ureq::tls::{RootCerts, TlsConfig};

use crate::info;
use crate::protocol::tls;

pub const PAGE: &str = "https://github.com/Krost22/Al-Toque/releases/latest";
pub const API: &str = "https://api.github.com/repos/Krost22/Al-Toque/releases/latest";

/// Cuánto se espera a que siga llegando algo. Un proxy o un antivirus a veces retienen una descarga sin cortarla nunca.
const SILENCE: Duration = Duration::from_secs(30);

/// Dónde se pregunta por la última versión. Al desarrollar se puede ensayar con otra dirección.
pub fn api() -> String {
    std::env::var("ALTOQUE_VERSIONES").ok().filter(|_| cfg!(debug_assertions)).unwrap_or_else(|| API.into())
}

/// Un archivo de una versión publicada.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Asset {
    pub name: String,
    #[serde(rename = "browser_download_url")]
    pub url: String,
    pub size: u64,
    /// "sha256:…", lo calcula GitHub al publicarlo.
    #[serde(default)]
    digest: Option<String>,
}

impl Asset {
    pub fn sha256(&self) -> Option<[u8; 32]> {
        let mut hash = [0; 32];
        hex::decode_to_slice(self.digest.as_deref()?.strip_prefix("sha256:")?, &mut hash).ok()?;
        Some(hash)
    }

    /// ¿Es exactamente el archivo publicado? Sin huella con que comparar, no.
    pub fn matches(&self, path: &Path) -> bool {
        let hash = || -> io::Result<[u8; 32]> {
            let (mut file, mut hasher, mut buffer) = (File::open(path)?, Sha256::new(), vec![0; 1 << 20]);
            loop {
                match file.read(&mut buffer)? {
                    0 => return Ok(hasher.finalize().into()),
                    read => hasher.update(&buffer[..read]),
                }
            }
        };
        std::fs::metadata(path).is_ok_and(|m| m.len() == self.size)
            && self.sha256().is_some_and(|expected| hash().is_ok_and(|actual| actual == expected))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Release {
    #[serde(rename = "tag_name")]
    tag: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

impl Release {
    /// Solo se sabe que existe: falta preguntar qué trae.
    pub fn named(version: &str) -> Self {
        Self { tag: version.to_owned(), assets: Vec::new() }
    }

    /// "0.3.0", sin la "v" de la etiqueta.
    pub fn version(&self) -> &str {
        self.tag.trim_start_matches(['v', 'V'])
    }

    pub fn is_newer_than(&self, current: &str) -> bool {
        is_newer(self.version(), current)
    }

    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name.eq_ignore_ascii_case(name))
    }
}

/// ¿`candidate` es posterior a `current`? Ignora sufijos como "-beta".
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let parse = |v: &str| {
        let numbers: Option<Vec<u32>> = v.split(['-', '+']).next()?.split('.').map(|n| n.parse().ok()).collect();
        numbers.filter(|n| n.len() == 3)
    };
    matches!((parse(candidate), parse(current)), (Some(a), Some(b)) if a > b)
}

/// "win-x64", "linux-arm64", "osx-arm64"…: así se llaman los paquetes de cada sistema.
pub fn platform() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "aarch64") => "win-arm64",
        ("windows", _) => "win-x64",
        ("macos", "aarch64") => "osx-arm64",
        ("macos", _) => "osx-x64",
        (_, "aarch64") => "linux-arm64",
        _ => "linux-x64",
    }
}

#[derive(Clone)]
pub struct Releases {
    api: String,
    http: ureq::Agent,
}

impl Default for Releases {
    fn default() -> Self {
        Self::new(&api())
    }
}

impl Releases {
    pub fn new(api: &str) -> Self {
        Self::with_patience(api, SILENCE)
    }

    pub fn with_patience(api: &str, silence: Duration) -> Self {
        // El verificador del sistema respeta los certificados que haya puesto la empresa. En Android necesitaría arrancarse
        // desde Java.
        let roots = if cfg!(target_os = "android") { RootCerts::WebPki } else { RootCerts::PlatformVerifier };
        let tls = TlsConfig::builder().root_certs(roots).unversioned_rustls_crypto_provider(tls::provider()).build();
        let http = ureq::Agent::config_builder()
            .user_agent(format!("AlToque/{}", info::VERSION))
            .tls_config(tls)
            // Tampoco si la dirección lleva a otra. Los ensayos preguntan a este mismo equipo, sin cifrar.
            .https_only(!cfg!(debug_assertions))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(silence))
            .timeout_per_read(Some(silence))
            .build();
        Self { api: api.to_owned(), http: http.into() }
    }

    /// La versión publicada más reciente; `None` si aún no hay ninguna.
    pub fn latest(&self) -> io::Result<Option<Release>> {
        let response = self.http.get(&self.api).header("accept", "application/vnd.github+json").call();
        let mut response = match response {
            Err(ureq::Error::StatusCode(404)) => return Ok(None),
            other => other.map_err(ureq::Error::into_io)?,
        };
        let text = response.body_mut().with_config().limit(4 << 20).read_to_string().map_err(ureq::Error::into_io)?;
        serde_json::from_str(&text).map(Some).map_err(io::Error::other)
    }

    /// Un archivo chico, como texto.
    pub fn text(&self, asset: &Asset) -> io::Result<String> {
        let mut response = self.http.get(&asset.url).call().map_err(ureq::Error::into_io)?;
        response.body_mut().with_config().limit(1 << 20).read_to_string().map_err(ureq::Error::into_io)
    }

    /// Guarda lo que haya en una dirección, sin nada con que compararlo.
    pub fn save(&self, url: &str, target: &Path) -> io::Result<()> {
        let mut response = self.http.get(url).call().map_err(ureq::Error::into_io)?;
        io::copy(&mut response.body_mut().as_reader(), &mut File::create(target)?).map(drop)
    }

    /// Descarga un archivo y comprueba que sea el publicado. `progress` recibe los bytes que lleva; si devuelve `false`, se
    /// abandona. Lo que no esté completo y verificado no queda en `target`.
    pub fn download(&self, asset: &Asset, target: &Path, mut progress: impl FnMut(u64) -> bool) -> io::Result<()> {
        let mut response = self.http.get(&asset.url).call().map_err(ureq::Error::into_io)?;
        let mut body = response.body_mut().with_config().limit(asset.size + 1).reader();
        let mut save = || -> io::Result<()> {
            let (mut file, mut buffer, mut done) = (File::create(target)?, vec![0; 1 << 17], 0);
            loop {
                let read = body.read(&mut buffer)?;
                if read == 0 {
                    return file.sync_all();
                }
                file.write_all(&buffer[..read])?;
                done += read as u64;
                if !progress(done) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
            }
        };
        let saved = save().and_then(|()| {
            let complete = asset.matches(target);
            if complete { Ok(()) } else { Err(io::Error::new(io::ErrorKind::InvalidData, "la descarga no es la publicada")) }
        });
        saved.inspect_err(|_| drop(std::fs::remove_file(target)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compara_versiones_por_numero() {
        assert!(is_newer("0.3.0", "0.2.2") && is_newer("0.10.0", "0.9.9") && is_newer("1.0.0", "0.99.0"));
        assert!(!is_newer("0.2.2", "0.2.2") && !is_newer("0.2.1", "0.2.2") && !is_newer("mala", "0.2.2"));
        assert!(is_newer("0.3.0-beta", "0.2.2") && !is_newer("0.3", "0.2.2"));
    }
}
