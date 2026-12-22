//! La actividad de la red: quién envió qué, a quién, cuándo y cuánto pesa. La cuentan los propios equipos unidos, los dos
//! extremos de cada envío, y aquí se junta. Nunca pasa por aquí el contenido.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use altoque_core::hub::api::{MAX_NAMES, TransferReport};
use altoque_core::security::{base32, keys};
use altoque_core::transfer::{Direction, kinds};
use altoque_core::{secure_file, text};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::events::{Events, Signal};

const MAX_RECORDS: usize = 50_000;
const MAX_LIVE: usize = 2000;
/// Un envío en curso se informa cada 2 s. Si calla este rato, deja de mostrarse en vivo.
const LIVE_TIMEOUT: Duration = Duration::from_secs(12);
/// Y si nunca se supo cómo terminó, se anota así.
const LOST_AFTER: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Party {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Record {
    pub session: String,
    pub from: Party,
    pub to: Party,
    pub files: usize,
    pub bytes: i64,
    pub transferred: i64,
    pub names: Vec<String>,
    /// Familias de los archivos.
    pub kinds: BTreeSet<String>,
    /// active, ok, partial, declined, cancelled, failed o lost.
    pub result: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub started: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended: Option<DateTime<Utc>>,
    /// Quiénes lo contaron. Con uno solo, el otro extremo no está confirmado.
    pub told_by: BTreeSet<String>,
    /// Lo detuvo quien administra.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
    /// Es una descarga de un almacén.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub store: Option<String>,
}

struct Live {
    record: Record,
    at: Instant,
    /// Avance por segundo, para mostrar la velocidad.
    speed: f64,
}

#[derive(Default)]
struct State {
    /// Lo terminado, de lo más viejo a lo más nuevo.
    done: Vec<Record>,
    live: HashMap<String, Live>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ActivityQuery {
    pub q: String,
    pub device: String,
    pub kind: String,
    /// ok, failed (todo lo que no llegó) o store (descargas de almacenes).
    pub show: String,
    /// Solo los últimos días.
    pub days: u32,
    /// Solo desde este momento: «hoy» empieza a medianoche donde está quien mira.
    pub since: Option<DateTime<Utc>>,
    pub offset: usize,
    pub limit: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityPage {
    pub items: Vec<Record>,
    pub total: usize,
    pub bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveRecord {
    #[serde(flatten)]
    pub record: Record,
    pub speed: f64,
}

pub struct ActivityLog {
    path: PathBuf,
    state: Mutex<State>,
    events: Events,
}

impl ActivityLog {
    pub fn load(path: PathBuf, events: Events) -> Self {
        let mut done: Vec<Record> = fs::File::open(&path)
            .map(|file| {
                BufReader::new(file).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str(&l).ok()).collect()
            })
            .unwrap_or_default();
        // Una línea posterior de la misma sesión reemplaza a la anterior (llegó la versión del otro extremo).
        let mut last = HashMap::new();
        for (i, record) in done.iter().enumerate() {
            last.insert(record.session.clone(), i);
        }
        let mut index = 0;
        done.retain(|r| {
            index += 1;
            last.get(&r.session) == Some(&(index - 1))
        });
        Self { path, state: Mutex::new(State { done, live: HashMap::new() }), events }
    }

    // ── Lo que cuentan los equipos ──────────────────────────────────────────────

    /// `name_of` da el nombre con que se conoce a cada equipo unido.
    pub fn report(&self, reporter: &str, reports: Vec<TransferReport>, name_of: impl Fn(&str) -> Option<String>) {
        let mut finished = Vec::new();
        {
            let mut state = self.state.lock();
            for report in reports {
                if !base32::is_valid(&report.session, 26) {
                    continue;
                }
                finished.extend(merge(&mut state, reporter, report, &name_of));
            }
        }
        self.append(&finished);
        self.events.emit(Signal::Activity);
    }

    /// Una descarga de un almacén: la anota el propio servidor.
    pub fn downloaded(&self, store: &str, to: Party, names: Vec<String>, files: usize, bytes: i64) {
        let now = Utc::now();
        let record = Record {
            session: base32::random_id(),
            from: Party { id: None, name: store.to_owned() },
            to,
            files,
            bytes,
            transferred: bytes,
            kinds: families(&names),
            names: names.into_iter().take(MAX_NAMES).collect(),
            result: "ok".into(),
            started: now,
            ended: Some(now),
            store: Some(store.to_owned()),
            ..Record::default()
        };
        self.state.lock().done.push(record.clone());
        self.append(&[record]);
        self.events.emit(Signal::Activity);
    }

    fn append(&self, records: &[Record]) {
        if records.is_empty() {
            return;
        }
        let lines: String = records.iter().filter_map(|r| Some(serde_json::to_string(r).ok()? + "\n")).collect();
        let written = secure_file::private_options().create(true).append(true).open(&self.path);
        if let Err(error) = written.and_then(|mut file| file.write_all(lines.as_bytes())) {
            altoque_core::log::write(format!("No se pudo guardar la actividad: {error}"));
        }
    }

    // ── Consultas ───────────────────────────────────────────────────────────────

    /// Lo que se está enviando ahora mismo.
    pub fn live(&self) -> Vec<LiveRecord> {
        let state = self.state.lock();
        let mut list: Vec<_> = state
            .live
            .values()
            .filter(|l| l.at.elapsed() < LIVE_TIMEOUT)
            .map(|l| LiveRecord { record: l.record.clone(), speed: l.speed })
            .collect();
        list.sort_by_key(|l| l.record.started);
        list
    }

    /// Los equipos que participan en un envío en curso, que queda marcado como detenido.
    pub fn stop(&self, session: &str) -> Vec<String> {
        let mut state = self.state.lock();
        let Some(live) = state.live.get_mut(session) else { return Vec::new() };
        live.record.stopped = true;
        [&live.record.from.id, &live.record.to.id].into_iter().flatten().cloned().collect()
    }

    pub fn query(&self, query: &ActivityQuery) -> ActivityPage {
        let state = self.state.lock();
        let mut page = ActivityPage::default();
        let limit = if query.limit == 0 { 100 } else { query.limit.min(500) };
        for record in state.done.iter().rev().filter(|r| matches(r, query)) {
            if page.total >= query.offset && page.items.len() < limit {
                page.items.push(record.clone());
            }
            page.total += 1;
            page.bytes += record.transferred;
        }
        page
    }

    /// Todo lo que cumple el filtro, como hoja de cálculo.
    pub fn csv(&self, query: &ActivityQuery) -> String {
        // La marca del principio hace que Excel lea bien las tildes.
        let mut out = String::from("\u{feff}Fecha,De,Para,Archivos,Bytes,Resultado,Nombres\r\n");
        for r in self.state.lock().done.iter().rev().filter(|r| matches(r, query)) {
            let fields = [
                r.started.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                r.from.name.clone(),
                r.to.name.clone(),
                r.files.to_string(),
                r.transferred.to_string(),
                r.result.clone(),
                r.names.join("; "),
            ];
            out.push_str(&fields.map(|f| csv_field(&f)).join(","));
            out.push_str("\r\n");
        }
        out
    }

    // ── Mantenimiento ───────────────────────────────────────────────────────────

    /// Anota lo que quedó colgado y olvida lo que pasó del plazo.
    pub fn tidy(&self, keep_days: u32) {
        let mut lost = Vec::new();
        let limit = Utc::now() - chrono::Duration::days(keep_days.max(1).into());
        let shrunk = {
            let mut state = self.state.lock();
            let gone: Vec<_> = state.live.iter().filter(|(_, l)| l.at.elapsed() > LOST_AFTER).map(|(id, _)| id.clone()).collect();
            for id in gone {
                if let Some(mut live) = state.live.remove(&id) {
                    live.record.result = "lost".into();
                    live.record.ended = Some(Utc::now());
                    state.done.push(live.record.clone());
                    lost.push(live.record);
                }
            }
            let before = state.done.len();
            state.done.retain(|r| r.started >= limit);
            let excess = state.done.len().saturating_sub(MAX_RECORDS);
            state.done.drain(..excess);
            state.done.len() < before
        };
        if shrunk {
            self.rewrite();
        } else {
            self.append(&lost);
        }
    }

    pub fn clear(&self) {
        self.state.lock().done.clear();
        self.rewrite();
        self.events.emit(Signal::Activity);
    }

    fn rewrite(&self) {
        let lines: String = self.state.lock().done.iter().filter_map(|r| Some(serde_json::to_string(r).ok()? + "\n")).collect();
        if let Err(error) = secure_file::write(&self.path, lines.as_bytes()) {
            altoque_core::log::write(format!("No se pudo guardar la actividad: {error}"));
        }
    }
}

/// Junta lo que cuenta un extremo con lo que ya se sabía. Devuelve el registro si hay que guardarlo.
fn merge(state: &mut State, reporter: &str, report: TransferReport, name_of: &impl Fn(&str) -> Option<String>) -> Option<Record> {
    let session = report.session.clone();
    let peer_id = report.peer_id.filter(|id| keys::is_valid_device_id(id));
    let peer_name = peer_id.as_deref().and_then(name_of).or_else(|| text::clean_alias(&report.peer_name)).unwrap_or_default();
    let me = Party { id: Some(reporter.to_owned()), name: name_of(reporter).unwrap_or_default() };
    let peer = Party { id: peer_id, name: peer_name };
    let (from, to) = if report.direction == Direction::Send { (me, peer) } else { (peer, me) };

    let position = state.done.iter().rposition(|r| r.session == session);
    let known = position.map(|i| &state.done[i]).or_else(|| state.live.get(&session).map(|l| &l.record));
    // Solo los dos extremos hablan de un envío: a un tercero que diera el mismo número no se le cree.
    if known.is_some_and(|k| ![&k.from.id, &k.to.id].into_iter().flatten().any(|id| id == reporter)) {
        return None;
    }
    let names: Vec<_> = report.names.into_iter().take(MAX_NAMES).map(|n| n.chars().take(260).collect::<String>()).collect();
    let active = report.result == "active";
    let transferred = report.transferred.clamp(0, report.bytes.max(0));

    if let Some(i) = position {
        // Llegó la versión del otro extremo de algo ya terminado: queda confirmado por los dos.
        let record = &mut state.done[i];
        if active || !record.told_by.insert(reporter.to_owned()) {
            return None;
        }
        record.transferred = record.transferred.max(transferred);
        // Lo que dice quien recibe es lo que de verdad llegó.
        if report.direction == Direction::Receive {
            record.result = clean_result(&report.result);
            record.files = report.files;
        }
        return Some(record.clone());
    }

    let mut record = match state.live.get(&session) {
        Some(live) => live.record.clone(),
        None if state.live.len() >= MAX_LIVE && active => return None,
        None => Record { session: session.clone(), from, to, started: plausible(report.started), ..Record::default() },
    };
    record.told_by.insert(reporter.to_owned());
    record.files = report.files;
    record.bytes = report.bytes.max(0);
    record.kinds = families(&names);
    record.names = names;
    record.error = report.error.filter(|e| e.len() <= 32);
    if active {
        let now = Instant::now();
        let before = state.live.get(&session).map(|l| (l.record.transferred, l.at, l.speed));
        // Los dos extremos informan: cuenta el que va más adelante.
        record.transferred = transferred.max(before.map_or(0, |b| b.0));
        record.result = "active".into();
        let speed = before.map_or(0.0, |(bytes, at, speed)| {
            let seconds = now.duration_since(at).as_secs_f64();
            if seconds < 0.5 { speed } else { speed * 0.4 + (record.transferred - bytes) as f64 / seconds * 0.6 }
        });
        state.live.insert(session, Live { record, at: now, speed });
        return None;
    }
    state.live.remove(&session);
    record.transferred = transferred;
    record.result = clean_result(&report.result);
    record.ended = Some(report.ended.map_or_else(Utc::now, plausible));
    state.done.push(record.clone());
    Some(record)
}

fn clean_result(result: &str) -> String {
    let known = ["ok", "partial", "declined", "cancelled", "failed"];
    known.iter().find(|r| **r == result).copied().unwrap_or("failed").into()
}

/// La hora la pone el reloj del equipo, que puede estar mal: nunca en el futuro.
fn plausible(time: DateTime<Utc>) -> DateTime<Utc> {
    time.min(Utc::now())
}

fn families(names: &[String]) -> BTreeSet<String> {
    names.iter().map(|n| kinds::categorize(n).family().to_owned()).collect()
}

fn matches(record: &Record, query: &ActivityQuery) -> bool {
    let party = |id: &Option<String>| id.as_deref() == Some(query.device.as_str());
    (query.device.is_empty() || party(&record.from.id) || party(&record.to.id))
        && (query.kind.is_empty() || record.kinds.contains(&query.kind))
        && (query.days == 0 || record.started >= Utc::now() - chrono::Duration::days(query.days.into()))
        && query.since.is_none_or(|since| record.started >= since)
        && match query.show.as_str() {
            "ok" => record.result == "ok" && record.store.is_none(),
            "failed" => record.result != "ok",
            "store" => record.store.is_some(),
            _ => true,
        }
        && (query.q.trim().is_empty() || {
            let text = text::fold(&format!("{} {} {}", record.from.name, record.to.name, record.names.join(" ")));
            text::fold(&query.q).split_whitespace().all(|word| text.contains(word))
        })
}

/// Entre comillas si hace falta. Un texto que empieza como fórmula no se ejecuta al abrirlo en Excel.
fn csv_field(text: &str) -> String {
    let safe = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{text}") } else { text.to_owned() };
    if safe.contains(['"', ',', '\n', '\r', ';']) { format!("\"{}\"", safe.replace('"', "\"\"")) } else { safe }
}
