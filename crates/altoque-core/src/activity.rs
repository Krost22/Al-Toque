//! Envíos y recepciones en curso, y lo que queda anotado de cada uno: historial, chat con el compañero y, si este equipo
//! está unido a un servidor, su registro.

use std::sync::Arc;

use chrono::Utc;
use parking_lot::Mutex;

use crate::bus::Event;
use crate::chat::ChatStore;
use crate::error::codes;
use crate::hub::HubClient;
use crate::shared::Shared;
use crate::storage::{HistoryEntry, MAX_PATHS};
use crate::transfer::{Direction, TransferInfo, TransferState};

pub struct Activity {
    shared: Arc<Shared>,
    chats: Arc<ChatStore>,
    hub: Arc<HubClient>,
    active: Mutex<Vec<Arc<TransferInfo>>>,
}

impl Activity {
    pub fn new(shared: Arc<Shared>, chats: Arc<ChatStore>, hub: Arc<HubClient>) -> Self {
        Self { shared, chats, hub, active: Mutex::default() }
    }

    pub fn active(&self) -> Vec<Arc<TransferInfo>> {
        self.active.lock().clone()
    }

    pub fn find(&self, id: &str) -> Option<Arc<TransferInfo>> {
        self.active.lock().iter().find(|t| t.id == id).cloned()
    }

    pub fn started(&self, info: &Arc<TransferInfo>) {
        self.active.lock().push(info.clone());
        self.record_in_chat(info);
        self.hub.transfer_started(info);
        self.shared.bus.emit(Event::TransferStarted(info.clone()));
        self.shared.refresh.notify_one();
    }

    /// También para lo que nunca empezó (se rechazó una oferta): queda en el historial.
    pub fn finished(&self, info: &Arc<TransferInfo>) {
        self.active.lock().retain(|t| !Arc::ptr_eq(t, info));
        // El emisor se arrepintió antes de que alguien respondiera o le tocara su turno: no hubo nada que contar.
        let withdrawn = info.direction == Direction::Receive && {
            let d = info.details();
            d.state == TransferState::Declined && d.error.as_deref() == Some(codes::CANCELLED)
        };
        if !withdrawn {
            self.record_history(info);
            self.record_in_chat(info);
        }
        self.hub.transfer_finished(info);
        self.shared.bus.emit(Event::TransferFinished(info.clone()));
        self.shared.refresh.notify_one();
    }

    /// Todo lo que se manda o se recibe de un compañero de confianza queda también en su chat.
    fn record_in_chat(&self, info: &TransferInfo) {
        if let Some(peer) = info.details().peer_id.filter(|id| self.shared.trust.contains(id)) {
            self.chats.record_transfer(&peer, info);
        }
    }

    fn record_history(&self, info: &TransferInfo) {
        let d = info.details();
        let sent = info.direction == Direction::Send;
        let text = |p: &std::path::PathBuf| p.to_string_lossy().into_owned();
        self.shared.history.add(HistoryEntry {
            time: Utc::now(),
            direction: if sent { "sent" } else { "received" }.into(),
            peer_id: d.peer_id.unwrap_or_default(),
            peer_name: d.peer_name,
            file_count: i32::try_from(d.file_count).unwrap_or(i32::MAX),
            total_bytes: d.total_bytes,
            sample_names: vec![d.first_name],
            result: d.state.result().into(),
            folder: d.folder.as_ref().map(text),
            first_file: d.completed.first().filter(|_| d.completed.len() == 1).map(text),
            paths: (sent && d.sources.len() <= MAX_PATHS).then(|| d.sources.iter().map(text).collect()),
            avatar: d.peer_avatar,
            // Solo lo que la interfaz sabe contar: qué regla lo impidió, o qué archivos faltaron.
            detail: d.error_detail.filter(|detail| detail.starts_with('{')),
            error: if d.stopped_by_hub { Some(codes::STOPPED.into()) } else { d.error.map(String::from) },
        });
        self.shared.bus.emit(Event::History);
    }
}
