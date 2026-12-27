//! Sesión de recepción. Solo admite datos en el estado correcto, con un token válido de un solo uso atado a la sesión y a
//! la clave del emisor. Cualquier anomalía la cierra.
//!
//! Con un compañero de confianza que sabe reanudar, un corte de red no la cierra: queda en pausa con lo recibido y el
//! emisor la retoma desde ahí.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::sync::OwnedSemaphorePermit;
use tokio_util::sync::CancellationToken;

use super::incoming::IncomingFile;
use super::plan::{PlannedFile, ReceivePlan};
use super::{TransferInfo, TransferState};
use crate::error::{Code, codes};
use crate::protocol::PeerConnection;
use crate::protocol::messages::{AcceptedFile, Offer, StreamOpen};
use crate::security::{base32, same_bytes};
use crate::storage::ConflictPolicy;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiveState {
    Offered,
    Accepted,
    Transferring,
    /// Se cortó la conexión a mitad: se espera a que el emisor la retome.
    Parked,
    Completed,
    Failed,
    Declined,
    Cancelled,
}

impl ReceiveState {
    fn is_over(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Declined | Self::Cancelled)
    }

    fn is_running(self) -> bool {
        matches!(self, Self::Accepted | Self::Transferring)
    }
}

struct Slot {
    file: PlannedFile,
    token: String,
    token_used: bool,
    done: bool,
    ok: bool,
    /// Lo recibido de este archivo antes de un corte, con su hash en curso.
    partial: Option<IncomingFile>,
    /// Un flujo de datos lo está recibiendo, o se está guardando.
    busy: bool,
}

struct State {
    phase: ReceiveState,
    plan: ReceivePlan,
    slots: HashMap<String, Slot>,
    /// Cuántos faltan por terminar.
    pending: usize,
    /// Su lugar entre lo que se recibe a la vez: se suelta al terminar o al quedar en pausa.
    place: Option<OwnedSemaphorePermit>,
    connections: Vec<Arc<PeerConnection>>,
    /// Se cancela al fallar o al quedar en pausa; al reanudar hay uno nuevo.
    attempt: CancellationToken,
    /// Se completa cuando otra conexión retoma la sesión.
    superseded: CancellationToken,
    /// Cuántas veces se retomó; cada canal de control atiende solo su turno.
    generation: u32,
    parked_since: Option<Instant>,
    last_activity: Instant,
    /// Tamaño del archivo que se muestra ahora; con varios flujos se muestra el más grande.
    shown_size: i64,
    control: Option<Arc<PeerConnection>>,
}

pub struct ReceiveSession {
    pub id: String,
    pub sender_key: Vec<u8>,
    pub info: Arc<TransferInfo>,
    pub policy: ConflictPolicy,
    pub trusted: bool,
    /// Un emisor de confianza que sabe reanudar: un corte deja la sesión en pausa en vez de cerrarla.
    pub can_park: bool,
    pub finished: CancellationToken,
    state: Mutex<State>,
    reported: AtomicBool,
}

/// El turno de un canal de control.
pub struct Turn {
    pub generation: u32,
    pub superseded: CancellationToken,
}

impl ReceiveSession {
    pub fn new(
        id: String,
        sender_key: Vec<u8>,
        info: Arc<TransferInfo>,
        plan: ReceivePlan,
        policy: ConflictPolicy,
        trusted: bool,
        can_park: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            id,
            sender_key,
            info,
            policy,
            trusted,
            can_park,
            finished: CancellationToken::new(),
            state: Mutex::new(State {
                phase: ReceiveState::Offered,
                plan,
                slots: HashMap::new(),
                pending: 0,
                place: None,
                connections: Vec::new(),
                attempt: CancellationToken::new(),
                superseded: CancellationToken::new(),
                generation: 0,
                parked_since: None,
                last_activity: Instant::now(),
                shown_size: -1,
                control: None,
            }),
            reported: AtomicBool::new(false),
        })
    }

    pub fn phase(&self) -> ReceiveState {
        self.state.lock().phase
    }

    pub fn is_active(&self) -> bool {
        !self.phase().is_over()
    }

    pub fn is_sender(&self, key: &[u8]) -> bool {
        same_bytes(&self.sender_key, key)
    }

    pub fn plan(&self) -> ReceivePlan {
        self.state.lock().plan.clone()
    }

    pub fn root(&self) -> PathBuf {
        self.state.lock().plan.root.clone()
    }

    /// Todavía no empezó: espera la respuesta del usuario o su turno.
    pub fn is_waiting(&self) -> bool {
        self.phase() == ReceiveState::Offered
    }

    /// Ocupa un lugar mientras siga recibiendo.
    pub fn hold(&self, place: Option<OwnedSemaphorePermit>) {
        let mut s = self.state.lock();
        if s.phase.is_running() {
            s.place = place;
        }
    }

    pub fn attempt(&self) -> CancellationToken {
        self.state.lock().attempt.clone()
    }

    pub fn touch(&self) {
        self.state.lock().last_activity = Instant::now();
    }

    /// Que el final se informe una sola vez.
    pub fn mark_reported(&self) -> bool {
        !self.reported.swap(true, Ordering::Relaxed)
    }

    /// Lleva mucho sin recibir nada (guardar un archivo grande en un disco lento no cuenta).
    pub fn is_idle(&self, limit: Duration) -> bool {
        let s = self.state.lock();
        s.phase.is_running() && s.last_activity.elapsed() > limit && !s.slots.values().any(|slot| slot.busy)
    }

    pub fn is_parked_longer_than(&self, limit: Duration) -> bool {
        let s = self.state.lock();
        s.phase == ReceiveState::Parked && s.parked_since.is_some_and(|since| since.elapsed() > limit)
    }

    /// Un canal de control empieza a atender la sesión.
    pub fn take_turn(&self, control: Arc<PeerConnection>) -> Turn {
        let mut s = self.state.lock();
        s.control = Some(control);
        Turn { generation: s.generation, superseded: s.superseded.clone() }
    }

    pub fn is_turn(&self, turn: &Turn) -> bool {
        self.state.lock().generation == turn.generation
    }

    pub fn control(&self) -> Option<Arc<PeerConnection>> {
        self.state.lock().control.clone()
    }

    /// Acepta: crea los tokens. Devuelve lo que viaja en DECISION, o `None` si ya no esperaba respuesta.
    pub fn accept(&self, plan: ReceivePlan) -> Option<Vec<AcceptedFile>> {
        let mut s = self.state.lock();
        if s.phase != ReceiveState::Offered {
            return None;
        }
        let mut accepted = Vec::new();
        for file in plan.accepted() {
            let token = base32::random_id();
            let id = file.offer.file_id.clone();
            accepted.push(AcceptedFile { file_id: id.clone(), token: token.clone(), offset: 0, done: None, failed: None });
            s.slots.insert(
                id,
                Slot { file: file.clone(), token, token_used: false, done: false, ok: false, partial: None, busy: false },
            );
        }
        s.plan = plan;
        s.pending = s.slots.len();
        s.phase = ReceiveState::Accepted;
        s.last_activity = Instant::now();
        Some(accepted)
    }

    /// ¿La oferta de reanudación describe exactamente estos archivos?
    pub fn matches(&self, offer: &Offer) -> bool {
        let s = self.state.lock();
        let mine: HashMap<_, _> = s.plan.files.iter().map(|f| (&f.offer.file_id, &f.offer)).collect();
        offer.files.len() == mine.len()
            && offer.files.iter().all(|f| mine.get(&f.file_id).is_some_and(|m| m.path == f.path && m.size == f.size))
    }

    /// Valida un STREAM_OPEN: emisor, estado, archivo aceptado, token sin usar y offset igual a lo que ya se tiene. El token
    /// queda consumido aunque la transferencia falle después.
    pub fn open_stream(&self, open: &StreamOpen, key: &[u8]) -> Option<(PlannedFile, Option<IncomingFile>)> {
        if !self.is_sender(key) {
            return None;
        }
        let mut guard = self.state.lock();
        let s = &mut *guard;
        let slot = s.slots.get_mut(&open.file_id).filter(|_| s.phase.is_running())?;
        let have = slot.partial.as_ref().map_or(0, |p| p.written);
        if slot.token_used
            || slot.done
            || slot.busy
            || open.offset != have
            || !same_bytes(open.token.as_bytes(), slot.token.as_bytes())
        {
            return None;
        }
        slot.token_used = true;
        slot.busy = true;
        s.phase = ReceiveState::Transferring;
        s.last_activity = Instant::now();
        if slot.file.offer.size >= s.shown_size {
            s.shown_size = slot.file.offer.size;
            let name = slot.file.name().to_owned();
            self.info.edit(|d| d.current_file = Some(name));
        }
        Some((slot.file.clone(), slot.partial.take()))
    }

    /// Se cortó el flujo a mitad de un archivo: lo recibido se guarda para retomarlo, si la sesión todavía lo admite.
    pub fn stash(&self, file_id: &str, file: Option<IncomingFile>) {
        let mut s = self.state.lock();
        let keep = self.can_park && !s.phase.is_over();
        let leftover = match s.slots.get_mut(file_id) {
            Some(slot) => {
                slot.busy = false;
                if keep && !slot.done { std::mem::replace(&mut slot.partial, file) } else { file }
            }
            None => file,
        };
        drop(s);
        // Descartarlo borra su temporal: fuera del candado.
        drop(leftover);
    }

    pub fn mark_done(&self, file_id: &str, result: Result<PathBuf, Code>) {
        let (name, all_done) = {
            let mut s = self.state.lock();
            s.last_activity = Instant::now();
            let Some(slot) = s.slots.get_mut(file_id).filter(|slot| !slot.done) else { return };
            slot.done = true;
            slot.busy = false;
            slot.ok = result.is_ok();
            let name = slot.file.name().to_owned();
            if slot.file.offer.size >= s.shown_size {
                s.shown_size = -1;
            }
            s.pending -= 1;
            (name, s.pending == 0)
        };
        match result {
            Ok(path) => self.info.file_done(Some(path)),
            Err(why) => self.info.file_lost(name, why),
        }
        if all_done {
            self.complete();
        }
    }

    /// Falso si la sesión ya no admite conexiones.
    pub fn add_connection(&self, conn: &Arc<PeerConnection>) -> bool {
        let mut s = self.state.lock();
        let open = !s.phase.is_over() && s.phase != ReceiveState::Parked;
        if open {
            s.connections.push(conn.clone());
        }
        open
    }

    pub fn remove_connection(&self, conn: &Arc<PeerConnection>) {
        self.state.lock().connections.retain(|c| !Arc::ptr_eq(c, conn));
    }

    pub fn decline(&self, code: &'static str) {
        {
            let mut s = self.state.lock();
            if s.phase != ReceiveState::Offered {
                return;
            }
            s.phase = ReceiveState::Declined;
        }
        self.info.set_state(TransferState::Declined, Some(Code::Borrowed(code)), None);
        self.finished.cancel();
    }

    /// Si no hubo archivos que transferir (todo omitido o solo carpetas), termina al aceptar.
    pub fn complete_if_nothing_pending(&self) {
        if self.state.lock().pending == 0 {
            self.complete();
        }
    }

    fn complete(&self) {
        {
            let mut s = self.state.lock();
            if !s.phase.is_running() {
                return;
            }
            s.phase = ReceiveState::Completed;
            s.place = None;
        }
        self.info.finish();
        self.finished.cancel();
    }

    /// Se cortó la conexión con el emisor: si sabe reanudar, la sesión queda en pausa. Devuelve falso si no se puede
    /// pausar (entonces hay que cerrarla). Con `turn`, solo si no la retomó otra conexión mientras tanto.
    pub fn park(&self, turn: Option<&Turn>) -> bool {
        let connections = {
            let mut s = self.state.lock();
            if turn.is_some_and(|t| t.generation != s.generation) {
                return true;
            }
            if !self.can_park || !s.phase.is_running() {
                return s.phase == ReceiveState::Parked;
            }
            s.phase = ReceiveState::Parked;
            s.place = None;
            s.parked_since = Some(Instant::now());
            s.attempt.cancel();
            std::mem::take(&mut s.connections)
        };
        connections.iter().for_each(|c| c.abort());
        self.info.advance(TransferState::Reconnecting);
        true
    }

    /// Espera a que los flujos que estaban recibiendo guarden lo suyo (tras pausar).
    pub async fn wait_for_receivers(&self) {
        for _ in 0..250 {
            if !self.state.lock().slots.values().any(|slot| slot.busy) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// El emisor volvió con la misma sesión: tokens nuevos para lo que falta y, de cada archivo, desde dónde seguir. Lo ya
    /// terminado va marcado para no reenviarlo.
    pub fn resume(&self) -> Option<Vec<AcceptedFile>> {
        let files = {
            let mut s = self.state.lock();
            if s.phase != ReceiveState::Parked {
                return None;
            }
            s.attempt = CancellationToken::new();
            std::mem::replace(&mut s.superseded, CancellationToken::new()).cancel();
            s.generation += 1;
            s.phase = ReceiveState::Accepted;
            s.parked_since = None;
            s.last_activity = Instant::now();
            s.slots
                .iter_mut()
                .map(|(id, slot)| {
                    slot.token = base32::random_id();
                    slot.token_used = false;
                    AcceptedFile {
                        file_id: id.clone(),
                        token: slot.token.clone(),
                        offset: if slot.done { 0 } else { slot.partial.as_ref().map_or(0, |p| p.written) },
                        done: slot.done.then_some(true),
                        failed: (slot.done && !slot.ok).then_some(true),
                    }
                })
                .collect()
        };
        self.info.advance(TransferState::Transferring);
        Some(files)
    }

    /// Corta la sesión: cierra todas sus conexiones y descarta los temporales.
    pub fn fail(&self, code: impl Into<Code>, detail: Option<String>) {
        let (mut code, mut detail) = (code.into(), detail);
        // Se canceló aquí: el emisor corta en cuanto se entera, y ese corte puede notarse antes de que esto quede anotado.
        if code == codes::UNREACHABLE && self.info.cancel.is_cancelled() {
            (code, detail) = (Code::Borrowed(codes::CANCELLED), None);
        }
        let cancelled = code == codes::CANCELLED;
        let (connections, partials) = {
            let mut s = self.state.lock();
            if s.phase.is_over() {
                return;
            }
            s.phase = if cancelled { ReceiveState::Cancelled } else { ReceiveState::Failed };
            s.place = None;
            s.attempt.cancel();
            let partials: Vec<_> = s.slots.values_mut().filter_map(|slot| slot.partial.take()).collect();
            (std::mem::take(&mut s.connections), partials)
        };
        connections.iter().for_each(|c| c.abort());
        drop(partials);
        self.info.set_state(if cancelled { TransferState::Cancelled } else { TransferState::Failed }, Some(code), detail);
        self.finished.cancel();
    }

    /// Solo para pruebas: corta sus conexiones sin cambiar el estado, como un cambio de red.
    pub fn drop_connections(&self) {
        let s = self.state.lock();
        s.connections.iter().chain(&s.control).for_each(|c| c.abort());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::Bus;
    use crate::transfer::Direction;

    /// Al cancelar aquí se le avisa al emisor, y su corte puede notarse antes de que esto quede anotado.
    #[test]
    fn el_corte_que_sigue_a_cancelar_no_es_un_fallo() {
        let cut = |cancelled: bool| {
            let info = TransferInfo::new(Direction::Receive, "Laura", Bus::default());
            let plan = ReceivePlan { root: "/".into(), files: vec![], dirs: vec![], message: None };
            let session = ReceiveSession::new("s".into(), vec![], info.clone(), plan, ConflictPolicy::Rename, true, false);
            if cancelled {
                info.cancel.cancel();
            }
            session.fail(codes::UNREACHABLE, None);
            (session.phase(), info.state(), info.details().error.unwrap())
        };
        assert_eq!(cut(true), (ReceiveState::Cancelled, TransferState::Cancelled, Code::Borrowed(codes::CANCELLED)));
        assert_eq!(cut(false), (ReceiveState::Failed, TransferState::Failed, Code::Borrowed(codes::UNREACHABLE)));
    }
}
