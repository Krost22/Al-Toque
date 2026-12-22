//! De dónde salen los paquetes: del servidor de la red si ya lo tiene, que es rápido y no gasta internet, y si no de GitHub.

use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Duration;

use altoque_core::hub::api::Membership;
use altoque_core::hub::{HubAddr, encode_path, next_chunk};
use altoque_core::releases::{Asset, Release, Releases};
use altoque_core::{Agent, log};
use velopack::bundle::Manifest;
use velopack::sources::UpdateSource;
use velopack::{Error, VelopackAsset, VelopackAssetFeed};

const STALLED: Duration = Duration::from_secs(30);

pub struct Source {
    pub agent: Arc<Agent>,
    pub releases: Releases,
    pub release: Release,
    pub progress: Arc<dyn Fn(u8) + Send + Sync>,
}

impl Source {
    /// Deja en `target` ese archivo de la versión, comprobado contra lo publicado.
    pub fn save(&self, asset: &Asset, target: &Path) -> io::Result<()> {
        if self.save_from_hub(asset, target) {
            return Ok(());
        }
        self.releases.download(asset, target, |done| {
            self.tell(done, asset);
            true
        })
    }

    fn tell(&self, done: u64, asset: &Asset) {
        (self.progress)((done * 100 / asset.size.max(1)).min(100) as u8);
    }

    fn save_from_hub(&self, asset: &Asset, target: &Path) -> bool {
        let offers = |h: &altoque_core::hub::HubView| {
            h.online && h.membership == Membership::Member && h.update.as_deref() == Some(self.release.version())
        };
        let Some(hub) = self.agent.hub.views().into_iter().find(offers) else { return false };
        let Ok(address) = self.agent.hub.address(&hub.id) else { return false };
        // Este hilo es solo para esto: puede esperar.
        let copied = self.agent.shared.runtime.block_on(self.copy(&address, asset, target));
        let result = copied.and_then(|()| if asset.matches(target) { Ok(()) } else { Err(io::ErrorKind::InvalidData.into()) });
        match &result {
            Ok(()) => log::write(format!("{} llegó del servidor de la red.", asset.name)),
            Err(error) => {
                log::write(format!("El servidor no pudo dar {}: {error}. Se baja de internet.", asset.name));
                let _ = std::fs::remove_file(target);
            }
        }
        result.is_ok()
    }

    async fn copy(&self, hub: &HubAddr, asset: &Asset, target: &Path) -> io::Result<()> {
        let path = format!("/api/updates/{}", encode_path(&asset.name));
        let mut body = self.agent.hub.http.get(hub, &path).await.map_err(io::Error::other)?.into_body();
        let (mut file, mut done) = (std::fs::File::create(target)?, 0);
        while let Some(chunk) = next_chunk(&mut body, STALLED).await.map_err(io::Error::other)? {
            done += chunk.len() as u64;
            if done > asset.size {
                return Err(io::ErrorKind::InvalidData.into());
            }
            file.write_all(&chunk)?;
            self.tell(done, asset);
        }
        file.sync_all()
    }

    fn asset(&self, name: &str) -> Result<&Asset, Error> {
        self.release.asset(name).ok_or_else(|| Error::Other(format!("la versión no trae {name}")))
    }
}

/// La misma fuente, para el instalador.
impl UpdateSource for Source {
    fn get_release_feed(&self, channel: &str, _: &Manifest, _: &str) -> Result<VelopackAssetFeed, Error> {
        let text = self.releases.text(self.asset(&format!("releases.{channel}.json"))?)?;
        Ok(serde_json::from_str(&text)?)
    }

    fn download_release_entry(&self, asset: &VelopackAsset, target: &Path, _: Option<Sender<i16>>) -> Result<(), Error> {
        Ok(self.save(self.asset(&asset.FileName)?, target)?)
    }
}
