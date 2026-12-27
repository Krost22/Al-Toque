//! Lo que se le responde a quien pide algo que no se puede: un código que la interfaz sabe explicar.

use std::io;

use altoque_core::error::is_disk_full;
use axum::Json;
use axum::response::{IntoResponse, Response};
use http::StatusCode;
use serde_json::json;

#[derive(Debug)]
pub struct Failure {
    pub status: StatusCode,
    pub code: &'static str,
    pub detail: Option<String>,
}

pub type Result<T, E = Failure> = std::result::Result<T, E>;

impl Failure {
    pub fn new(status: StatusCode, code: &'static str) -> Self {
        Self { status, code, detail: None }
    }

    pub fn bad(code: &'static str, detail: impl Into<String>) -> Self {
        Self { status: StatusCode::BAD_REQUEST, code, detail: Some(detail.into()) }
    }

    /// Eso ya no está (o quien pregunta no lo puede ver: para él es lo mismo).
    pub fn gone() -> Self {
        Self::new(StatusCode::NOT_FOUND, "gone")
    }

    /// Ya hay algo con ese nombre.
    pub fn conflict() -> Self {
        Self::new(StatusCode::CONFLICT, "exists")
    }

    /// Ya hay algo con ese nombre, y es lo mismo que se quería poner.
    pub fn already_there() -> Self {
        Self { detail: Some("same".into()), ..Self::conflict() }
    }

    pub fn forbidden() -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden")
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        let (status, code) = match error.kind() {
            _ if is_disk_full(&error) => (StatusCode::INSUFFICIENT_STORAGE, "diskFull"),
            io::ErrorKind::NotFound => (StatusCode::NOT_FOUND, "gone"),
            io::ErrorKind::AlreadyExists => (StatusCode::CONFLICT, "exists"),
            io::ErrorKind::PermissionDenied => (StatusCode::INTERNAL_SERVER_ERROR, "denied"),
            _ => (StatusCode::INTERNAL_SERVER_ERROR, "io"),
        };
        Self { status, code, detail: Some(error.to_string()) }
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        if self.status.is_server_error() {
            altoque_core::log::write(format!("Error: {} {}", self.code, self.detail.as_deref().unwrap_or_default()));
        }
        (self.status, Json(json!({ "error": self.code, "detail": self.detail }))).into_response()
    }
}
