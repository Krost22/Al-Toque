//! Solicitud entrante que la interfaz muestra al usuario.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use tokio::sync::oneshot;

use super::{ReceivePlan, TransferInfo};

#[derive(Debug)]
pub(super) enum Answer {
    Accept { folder: Option<PathBuf>, skip: HashSet<String> },
    Decline { block: bool },
}

/// Se responde una sola vez; si el emisor se retira o vence el plazo, `is_open` pasa a ser falso.
pub struct IncomingOffer {
    pub transfer: Arc<TransferInfo>,
    pub plan: ReceivePlan,
    pub peer_id: String,
    pub trusted: bool,
    pub deadline: DateTime<Utc>,
    answer: Mutex<Option<oneshot::Sender<Answer>>>,
}

impl IncomingOffer {
    pub(super) fn new(
        transfer: Arc<TransferInfo>,
        plan: ReceivePlan,
        peer_id: String,
        trusted: bool,
        deadline: DateTime<Utc>,
    ) -> (Arc<Self>, oneshot::Receiver<Answer>) {
        let (tx, rx) = oneshot::channel();
        (Arc::new(Self { transfer, plan, peer_id, trusted, deadline, answer: Mutex::new(Some(tx)) }), rx)
    }

    pub fn is_open(&self) -> bool {
        self.answer.lock().is_some()
    }

    fn reply(&self, answer: Answer) -> bool {
        self.answer.lock().take().is_some_and(|tx| tx.send(answer).is_ok())
    }

    /// `folder`: otra carpeta de destino. `skip`: archivos que el usuario desmarcó.
    pub fn accept(&self, folder: Option<PathBuf>, skip: HashSet<String>) -> bool {
        self.reply(Answer::Accept { folder, skip })
    }

    pub fn decline(&self, block: bool) -> bool {
        self.reply(Answer::Decline { block })
    }

    pub(super) fn withdraw(&self) {
        self.answer.lock().take();
    }
}
