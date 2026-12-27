//! Descarga de un almacén. Se ve y se cancela como cualquier recepción, y sigue desde donde quedó si se corta la red.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http::{HeaderValue, Method, Request, StatusCode, header};
use http_body_util::Full;
use parking_lot::Mutex;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use tokio::task::{JoinSet, spawn_blocking};

use super::api::{self, SelectedFile, StoreSelection};
use super::client::HubClient;
use super::http::{HubAddr, next_chunk};
use crate::activity::Activity;
use crate::error::{Error, Result, codes};
use crate::protocol::messages::{Offer, OfferFile};
use crate::security::base32;
use crate::shared::Shared;
use crate::storage::ConflictPolicy;
use crate::transfer::names::Rules;
use crate::transfer::{Direction, IncomingFile, PlannedFile, ReceivePlan, TransferInfo, TransferState, missing_space};

const PARALLEL: usize = 4;
const RETRIES: [u64; 6] = [1, 2, 4, 8, 15, 30];
const CHUNK_TIMEOUT: Duration = Duration::from_secs(30);

/// Lo que se escapa en un componente de ruta.
const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

/// "Docs/año 1.pdf" → "Docs/a%C3%B1o%201.pdf"
pub fn encode_path(path: &str) -> String {
    path.split('/').map(|c| utf8_percent_encode(c, COMPONENT).to_string()).collect::<Vec<_>>().join("/")
}

struct Job {
    file: PlannedFile,
    source: String,
}

/// Lo que ya llegó de un archivo.
struct Partial {
    file: IncomingFile,
    /// La fecha que tenía en el servidor al empezar: si cambió, ya es otro.
    version: Option<HeaderValue>,
}

impl HubClient {
    /// Empieza a descargar lo elegido (archivos y carpetas) y devuelve su estado al instante.
    pub fn download(
        self: &Arc<Self>,
        shared: &Arc<Shared>,
        activity: &Arc<Activity>,
        hub_id: &str,
        store: &str,
        paths: Vec<String>,
    ) -> Arc<TransferInfo> {
        let name = self.views().into_iter().find(|h| h.id == hub_id).map(|h| h.name).unwrap_or_default();
        let info = TransferInfo::new(Direction::Receive, name, shared.bus.clone());
        info.edit(|d| {
            d.peer_id = Some(hub_id.to_owned());
            d.from_store = true;
            d.first_name = paths.first().and_then(|p| p.rsplit('/').next()).unwrap_or_default().to_owned();
            d.file_count = paths.len();
        });
        activity.started(&info);
        info.advance(TransferState::Connecting);
        let (this, shared, activity) = (self.clone(), shared.clone(), activity.clone());
        let (progress, hub_id, store) = (info.clone(), hub_id.to_owned(), store.to_owned());
        shared.runtime.clone().spawn(async move {
            let work = this.run_download(&shared, &progress, &hub_id, &store, paths);
            match progress.cancel.clone().run_until_cancelled(work).await.unwrap_or(Err(Error::Cancelled)) {
                Ok(()) => progress.finish(),
                Err(Error::Cancelled) => progress.set_state(TransferState::Cancelled, Some(codes::CANCELLED.into()), None),
                Err(error) => progress.set_state(TransferState::Failed, Some(error.to_code()), Some(error.to_string())),
            }
            activity.finished(&progress);
        });
        info
    }

    async fn run_download(
        self: &Arc<Self>,
        shared: &Shared,
        info: &Arc<TransferInfo>,
        hub_id: &str,
        store: &str,
        paths: Vec<String>,
    ) -> Result<()> {
        let hub = self.address(hub_id)?;
        let base = format!("{}/{}", api::PATH_STORES, encode_path(store));
        let selected: Vec<SelectedFile> = self.http.post_json(&hub, &format!("{base}/select"), &StoreSelection { paths }).await?;

        // Los nombres pasan por la misma criba que los de cualquier envío.
        let offer = Offer {
            session_id: base32::random_id(),
            files: selected
                .iter()
                .enumerate()
                .map(|(i, f)| OfferFile {
                    file_id: (i + 1).to_string(),
                    path: f.save.clone(),
                    size: f.size,
                    modified: Some(f.modified),
                    created: None,
                    mime: None,
                    executable: false,
                })
                .collect(),
            dirs: None,
            total_size: selected.iter().map(|f| f.size).sum(),
            message: None,
            resume: None,
        };
        let sources: HashMap<_, _> =
            offer.files.iter().zip(&selected).map(|(o, s)| (o.file_id.clone(), s.path.clone())).collect();
        let settings = shared.settings.current();
        let plan = ReceivePlan::build(&offer, &settings.receive_folder, settings.conflict_policy, Rules::HERE)?;
        if let Some(missing) = missing_space(&plan) {
            return Err(Error::with(codes::DISK_FULL, missing.to_string()));
        }
        info.edit(|d| {
            d.file_count = plan.accepted().count();
            d.total_bytes = plan.accepted_bytes();
            d.first_name = plan.first_name();
            d.folder = Some(plan.destination());
        });
        info.advance(TransferState::Transferring);

        let job = |file: &PlannedFile| Job {
            source: format!("{base}/raw/{}", encode_path(&sources[&file.offer.file_id])),
            file: file.clone(),
        };
        let queue = Arc::new(Mutex::new(plan.accepted().map(job).collect::<VecDeque<_>>()));
        let context = Arc::new(Context {
            client: self.clone(),
            info: info.clone(),
            hub_id: hub_id.to_owned(),
            root: plan.root.clone(),
            policy: settings.conflict_policy,
            tag: offer.session_id[..10].to_owned(),
        });
        let mut workers: JoinSet<Result<()>> = JoinSet::new();
        for _ in 0..PARALLEL.min(plan.files.len()) {
            let (context, queue) = (context.clone(), queue.clone());
            workers.spawn(async move {
                loop {
                    let Some(job) = queue.lock().pop_front() else { return Ok(()) };
                    context.fetch(job).await?;
                }
            });
        }
        while let Some(done) = workers.join_next().await {
            done.map_err(|e| Error::with(codes::IO, e.to_string()))??;
        }
        info.settle_names(&plan.root);
        Ok(())
    }
}

struct Context {
    client: Arc<HubClient>,
    info: Arc<TransferInfo>,
    hub_id: String,
    root: PathBuf,
    policy: ConflictPolicy,
    tag: String,
}

impl Context {
    /// Descarga un archivo, reintentando los cortes. Solo un problema general (sin espacio, sin red) detiene el resto.
    async fn fetch(&self, job: Job) -> Result<()> {
        self.info.edit(|d| d.current_file = Some(job.file.name().to_owned()));
        let mut partial = None;
        let written = |partial: &Option<Partial>| partial.as_ref().map_or(0, |p| p.file.written);
        let mut failures = 0;
        loop {
            let before = written(&partial);
            match self.attempt(&job, &mut partial).await {
                Ok(()) => break,
                Err(error) if (error.is_connection_loss() || matches!(error, Error::Connect(_))) && failures < RETRIES.len() => {
                    if written(&partial) > before {
                        failures = 0;
                    }
                    self.info.advance(TransferState::Reconnecting);
                    tokio::time::sleep(Duration::from_secs(RETRIES[failures])).await;
                    failures += 1;
                }
                Err(error) => {
                    let code = error.to_code();
                    // Ese archivo ya no está o cambió: los demás siguen.
                    if matches!(code.as_ref(), codes::GONE | codes::SOURCE_CHANGED | codes::SKIPPED) {
                        self.info.add_bytes(job.file.offer.size - written(&partial));
                        self.info.file_lost(job.file.name(), code);
                        return Ok(());
                    }
                    return Err(error);
                }
            }
        }
        let file = partial.ok_or_else(|| Error::code(codes::IO))?.file;
        let sender = self.hub_id.clone();
        let saved = spawn_blocking(move || file.keep(&sender)).await.map_err(|e| Error::with(codes::IO, e.to_string()))??;
        self.info.file_done(Some(saved));
        Ok(())
    }

    async fn attempt(&self, job: &Job, partial: &mut Option<Partial>) -> Result<()> {
        let size = job.file.offer.size;
        let have = partial.as_ref().map_or(0, |p| p.file.written);
        let hub: HubAddr = self.client.address(&self.hub_id)?;
        let mut request = Request::builder().method(Method::GET).uri(&job.source).header(header::HOST, "altoque");
        if have > 0 {
            request = request.header(header::RANGE, format!("bytes={have}-"));
        }
        let request = request.body(Full::<Bytes>::default()).map_err(|e| Error::protocol(e.to_string()))?;
        let response = self.client.http.send(&hub, request).await?;
        let version = response.headers().get(header::LAST_MODIFIED).cloned();
        if have > 0 && partial.take_if(|p| p.version != version).is_some() {
            // Lo reemplazaron mientras no había red. No se puede seguir a partir de lo que llegó del otro.
            self.info.add_bytes(-have);
            return Box::pin(self.attempt(job, partial)).await;
        }
        // El tamaño total tiene que seguir siendo el elegido.
        let total = if have > 0 {
            let range = response.headers().get(header::CONTENT_RANGE).and_then(|v| v.to_str().ok()).unwrap_or_default();
            (response.status() == StatusCode::PARTIAL_CONTENT).then(|| range.rsplit('/').next()?.parse::<i64>().ok()).flatten()
        } else {
            response.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse().ok())
        };
        if total != Some(size) {
            return Err(Error::code(codes::SOURCE_CHANGED));
        }
        if self.info.state() == TransferState::Reconnecting {
            self.info.advance(TransferState::Transferring);
        }
        let mut writer = match partial.take() {
            Some(Partial { mut file, .. }) => file.rewind().map(|()| file)?,
            None => {
                let (planned, root, policy, tag) = (job.file.clone(), self.root.clone(), self.policy, self.tag.clone());
                spawn_blocking(move || IncomingFile::create(planned, &root, policy, &tag))
                    .await
                    .map_err(|e| Error::with(codes::IO, e.to_string()))??
            }
        };
        let mut body = response.into_body();
        let result = async {
            while writer.written < size {
                let chunk = next_chunk(&mut body, CHUNK_TIMEOUT).await?.ok_or(Error::Closed)?;
                if writer.written + chunk.len() as i64 > size {
                    return Err(Error::code(codes::SOURCE_CHANGED));
                }
                tokio::task::block_in_place(|| writer.write(&chunk))?;
                self.info.add_bytes(chunk.len() as i64);
            }
            Ok(())
        };
        let result = result.await;
        *partial = Some(Partial { file: writer, version });
        result
    }
}
