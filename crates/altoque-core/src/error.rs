//! Errores con un código conocido que la interfaz sabe explicar.

use std::borrow::Cow;
use std::io;

/// Código de error del protocolo ("E_…"). Es texto porque el otro lado puede mandar uno más nuevo que esta versión.
pub type Code = Cow<'static, str>;

pub mod codes {
    pub const DECLINED: &str = "E_DECLINED";
    pub const ACCEPT_TIMEOUT: &str = "E_ACCEPT_TIMEOUT";
    pub const UNREACHABLE: &str = "E_UNREACHABLE";
    pub const IDENTITY_MISMATCH: &str = "E_IDENTITY_MISMATCH";
    pub const POLICY: &str = "E_POLICY";
    pub const DISK_FULL: &str = "E_DISK_FULL";
    pub const HASH_MISMATCH: &str = "E_HASH_MISMATCH";
    pub const NETWORK_PUBLIC: &str = "E_NETWORK_PUBLIC";
    pub const BAD_MANIFEST: &str = "E_BAD_MANIFEST";
    pub const BUSY: &str = "E_BUSY";
    pub const RATE_LIMITED: &str = "E_RATE_LIMIT";
    pub const CANCELLED: &str = "E_CANCELLED";
    pub const PROTOCOL: &str = "E_PROTOCOL";
    pub const IO: &str = "E_IO";
    pub const SOURCE_CHANGED: &str = "E_SOURCE_CHANGED";
    pub const TOO_LARGE: &str = "E_TOO_LARGE";
    pub const NOT_PAIRING: &str = "E_NOT_PAIRING";
    pub const PAIRING_LOCKED: &str = "E_PAIRING_LOCKED";
    pub const TIMEOUT: &str = "E_TIMEOUT";
    pub const SKIPPED: &str = "E_SKIPPED";
    /// Está a la vista, pero no hay forma de entrar en su equipo: casi siempre es un firewall. Se anota aquí, no viaja.
    pub const BLOCKED: &str = "E_BLOCKED";
    /// Su versión es anterior y no admite tantos archivos en un envío. Se anota aquí, no viaja.
    pub const OUTDATED: &str = "E_OUTDATED";
    /// Algo de lo que se eligió no se pudo leer: sin permiso, o abierto en otro programa. Se anota aquí, no viaja.
    pub const UNREADABLE: &str = "E_UNREADABLE";

    /// Una regla del servidor de la red no permite ese envío.
    pub const RULES: &str = "E_RULES";
    /// Lo detuvo quien administra el servidor de la red. Viaja como motivo de una cancelación.
    pub const STOPPED: &str = "E_STOPPED";
    /// Eso ya no está en el servidor.
    pub const GONE: &str = "E_GONE";
}

/// Un código recibido de la red, si tiene la forma esperada.
pub fn known_code(code: String) -> Option<Code> {
    (code.len() <= 32 && code.starts_with("E_")).then_some(Cow::Owned(code))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectFailure {
    /// No hubo conexión TCP: equipo apagado, otra red o firewall.
    Unreachable,
    /// Hubo TCP pero el otro lado cortó el apretón de manos: su política no nos admite.
    Rejected,
    /// El otro lado presentó una clave distinta a la esperada.
    IdentityMismatch,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Violación del protocolo: la conexión se cierra sin más explicaciones.
    #[error("{0}")]
    Protocol(String),
    /// El otro lado cerró la conexión, o se cortó.
    #[error("la conexión se cerró")]
    Closed,
    #[error("el otro equipo dejó de responder")]
    Timeout,
    #[error("cancelado")]
    Cancelled,
    #[error("no se pudo conectar: {0:?}")]
    Connect(ConnectFailure),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("{code}{}", detail.as_deref().map(|d| format!(": {d}")).unwrap_or_default())]
    Transfer { code: Code, detail: Option<String> },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub fn protocol(message: impl Into<String>) -> Self {
        Self::Protocol(message.into())
    }

    pub fn code(code: &'static str) -> Self {
        Self::Transfer { code: Cow::Borrowed(code), detail: None }
    }

    pub fn with(code: &'static str, detail: impl Into<String>) -> Self {
        Self::Transfer { code: Cow::Borrowed(code), detail: Some(detail.into()) }
    }

    /// Un error de disco: distingue el disco lleno, que se explica aparte.
    pub fn disk(error: io::Error) -> Self {
        let code = if is_disk_full(&error) { codes::DISK_FULL } else { codes::IO };
        Self::with(code, error.to_string())
    }

    /// Un corte de la red o de la conexión (no un rechazo, una cancelación ni un error del protocolo).
    pub fn is_connection_loss(&self) -> bool {
        match self {
            Self::Closed | Self::Timeout | Self::Io(_) => true,
            Self::Transfer { code, .. } => matches!(code.as_ref(), codes::UNREACHABLE | codes::TIMEOUT),
            _ => false,
        }
    }

    /// El código con el que se cuenta este error al usuario.
    pub fn to_code(&self) -> Code {
        Cow::Borrowed(match self {
            Self::Transfer { code, .. } => return code.clone(),
            Self::Protocol(_) => codes::PROTOCOL,
            Self::Closed | Self::Io(_) => codes::UNREACHABLE,
            Self::Timeout => codes::TIMEOUT,
            Self::Cancelled => codes::CANCELLED,
            Self::Connect(ConnectFailure::Unreachable) => codes::UNREACHABLE,
            Self::Connect(ConnectFailure::Rejected) => codes::POLICY,
            Self::Connect(ConnectFailure::IdentityMismatch) => codes::IDENTITY_MISMATCH,
        })
    }
}

pub fn is_disk_full(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded)
        || (cfg!(windows) && matches!(error.raw_os_error(), Some(39 | 112)))
}
