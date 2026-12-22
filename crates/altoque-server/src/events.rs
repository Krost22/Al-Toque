//! Avisos en vivo: a los equipos conectados y al panel.

use altoque_core::hub::api::HubEvent;
use serde::Serialize;
use tokio::sync::broadcast;

#[derive(Debug, Clone)]
pub enum Signal {
    /// Nombre, reglas o lista de almacenes: todos vuelven a preguntar.
    Hub,
    /// La situación de un equipo.
    Device(String),
    /// Cambió el contenido de un almacén.
    Store {
        id: String,
        members_only: bool,
    },
    /// Detener este envío en los dos equipos que participan.
    Stop {
        session: String,
        devices: Vec<String>,
    },
    /// Solo para el panel.
    Activity,
    Presence,
    Update,
}

/// Qué parte del panel hay que refrescar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "topic")]
pub enum Topic {
    Hub,
    Devices,
    Store { id: String },
    Activity,
}

impl Signal {
    /// Lo que le llega a un equipo, si le toca.
    pub fn for_device(&self, device: &str, member: bool) -> Option<HubEvent> {
        match self {
            Self::Hub => Some(HubEvent::Changed),
            Self::Device(id) => (id == device).then_some(HubEvent::Changed),
            Self::Store { id, members_only } => (member || !members_only).then(|| HubEvent::Store { id: id.clone() }),
            Self::Stop { session, devices } => {
                devices.iter().any(|d| d == device).then(|| HubEvent::Stop { session: session.clone() })
            }
            Self::Activity | Self::Presence | Self::Update => None,
        }
    }

    pub fn for_admin(&self) -> Topic {
        match self {
            Self::Hub | Self::Update => Topic::Hub,
            Self::Device(_) | Self::Presence => Topic::Devices,
            Self::Store { id, .. } => Topic::Store { id: id.clone() },
            Self::Stop { .. } | Self::Activity => Topic::Activity,
        }
    }
}

#[derive(Clone)]
pub struct Events(broadcast::Sender<Signal>);

impl Default for Events {
    fn default() -> Self {
        Self(broadcast::channel(256).0)
    }
}

impl Events {
    pub fn emit(&self, signal: Signal) {
        let _ = self.0.send(signal);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Signal> {
        self.0.subscribe()
    }
}
