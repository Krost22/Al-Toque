//! Sucesos del agente. La interfaz se suscribe; quien llega tarde pregunta el estado actual.

use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::broadcast;

use crate::chat::ChatMessage;
use crate::pairing::{PairingOutcome, PairingPrompt};
use crate::transfer::{IncomingOffer, TransferInfo};

/// Lo elegido en el menú del clic derecho.
#[derive(Clone)]
pub struct Picked {
    pub paths: Vec<PathBuf>,
    /// Es otra parte de la selección de hace un momento.
    pub more: bool,
}

#[derive(Clone)]
pub enum Event {
    /// Llega una oferta que el usuario tiene que aceptar o rechazar.
    Offer(Arc<IncomingOffer>),
    TransferStarted(Arc<TransferInfo>),
    /// Cambió el estado de un envío o una recepción (no el progreso).
    TransferChanged(Arc<TransferInfo>),
    TransferFinished(Arc<TransferInfo>),
    /// Hay un código que comparar.
    Pairing(Arc<PairingPrompt>),
    PairingFinished {
        device_id: String,
        outcome: PairingOutcome,
    },
    /// Se abrió o cerró la ventana de emparejamiento.
    PairingWindow,
    Peers,
    /// Un compañero quedó enlazado o perdió el enlace.
    Presence(String),
    /// Cambió la conversación con ese compañero; sin mensaje, cambió más de uno.
    Chat {
        peer: String,
        message: Option<ChatMessage>,
    },
    ReceiveMode,
    Network,
    Settings,
    History,
    /// Cambió algo del servidor de la red o de sus reglas.
    Hub,
    /// El menú contextual pidió elegir destino, o conectar por código, para estas rutas.
    Pick(Picked),
    PickCode(Picked),
    Show,
    Quit,
    /// Enviar lo copiado.
    ClipboardSend,
}

#[derive(Clone)]
pub struct Bus(broadcast::Sender<Event>);

impl Default for Bus {
    fn default() -> Self {
        Self(broadcast::channel(1024).0)
    }
}

impl Bus {
    pub fn emit(&self, event: Event) {
        let _ = self.0.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.0.subscribe()
    }

    pub fn has_listeners(&self) -> bool {
        self.0.receiver_count() > 0
    }
}
