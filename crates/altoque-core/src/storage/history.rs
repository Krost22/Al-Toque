//! Historial local en JSON Lines.

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::{log, paths::AppPaths, secure_file};

const MAX_ENTRIES: usize = 500;
pub const MAX_PATHS: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HistoryEntry {
    pub time: DateTime<Utc>,
    /// "sent" o "received".
    pub direction: String,
    pub peer_id: String,
    pub peer_name: String,
    pub file_count: i32,
    pub total_bytes: i64,
    pub sample_names: Vec<String>,
    /// "ok", "partial", "declined", "cancelled" o "failed".
    pub result: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_file: Option<String>,
    /// Rutas de origen de un envío, para "Reintentar".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    /// Por qué no llegó ("E_…").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Qué regla del servidor lo impidió, o qué archivos faltaron.
    #[serde(rename = "brokenRule", skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Default for HistoryEntry {
    fn default() -> Self {
        Self {
            time: DateTime::UNIX_EPOCH,
            direction: "sent".into(),
            peer_id: String::new(),
            peer_name: String::new(),
            file_count: 0,
            total_bytes: 0,
            sample_names: Vec::new(),
            result: "ok".into(),
            folder: None,
            first_file: None,
            paths: None,
            avatar: None,
            error: None,
            detail: None,
        }
    }
}

struct State {
    entries: VecDeque<HistoryEntry>,
    file_lines: usize,
}

pub struct HistoryStore {
    path: PathBuf,
    state: Mutex<State>,
}

impl HistoryStore {
    pub fn load(paths: &AppPaths) -> Self {
        // Si no se deja leer se sigue sin él: lo nuevo se añade detrás.
        let raw = secure_file::read(&paths.history_file()).unwrap_or_else(|error| {
            log::write(error.to_string());
            None
        });
        let raw = String::from_utf8_lossy(raw.as_deref().unwrap_or_default());
        let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
        let mut entries: VecDeque<_> = lines.iter().filter_map(|l| serde_json::from_str(l).ok()).collect();
        entries.drain(..entries.len().saturating_sub(MAX_ENTRIES));
        Self { path: paths.history_file(), state: Mutex::new(State { entries, file_lines: lines.len() }) }
    }

    /// Entradas de la más reciente a la más antigua.
    pub fn recent(&self, max: usize) -> Vec<HistoryEntry> {
        self.state.lock().entries.iter().rev().take(max).cloned().collect()
    }

    pub fn add(&self, entry: HistoryEntry) {
        let mut state = self.state.lock();
        let line = serde_json::to_string(&entry).unwrap_or_default();
        state.entries.push_back(entry);
        if state.entries.len() > MAX_ENTRIES {
            state.entries.pop_front();
        }
        let written = if state.file_lines >= MAX_ENTRIES * 2 {
            let all: String = state.entries.iter().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
            state.file_lines = state.entries.len();
            secure_file::write(&self.path, all.as_bytes())
        } else {
            state.file_lines += 1;
            secure_file::private_options()
                .create(true)
                .append(true)
                .open(&self.path)
                .and_then(|mut file| file.write_all(format!("{line}\n").as_bytes()))
        };
        if let Err(error) = written {
            log::write(format!("No se pudo guardar el historial: {error}"));
        }
    }

    pub fn clear(&self) {
        let mut state = self.state.lock();
        state.entries.clear();
        state.file_lines = 0;
        let _ = std::fs::remove_file(&self.path);
    }
}
