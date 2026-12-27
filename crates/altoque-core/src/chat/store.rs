//! Las conversaciones con cada compañero, una por identidad (deviceId): aunque cambie de red o de nombre es el mismo chat.
//!
//! Cada conversación es un registro de sucesos que solo crece, cifrado línea a línea con AES-GCM y una llave protegida por
//! el sistema; se escribe en disco antes de avisar a la interfaz, así nada se pierde al reiniciar.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit};
use base64::prelude::{BASE64_STANDARD, Engine as _};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::bus::{Bus, Event};
use crate::error::{Error, Result};
use crate::protocol::messages::ChatWire;
use crate::security::keys::is_valid_device_id;
use crate::security::{random_bytes, visuals};
use crate::storage::HistoryEntry;
use crate::transfer::{Direction, TransferInfo, TransferState};
use crate::{log, paths::AppPaths, secure_file};

pub const MAX_TEXT: usize = 8000;
const MAX_SEQ: i64 = 1_000_000_000_000;
const MAX_FILES_LISTED: usize = 20;
const NONCE: usize = 12;
const TAG: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatKind {
    #[default]
    Text,
    /// Un envío o una recepción de archivos con ese compañero (registro local, no se sincroniza).
    Files,
}

/// Un mensaje de una conversación. Los de texto llevan un id que pone el autor y un número de orden por autor: así se
/// sincronizan sin duplicarse. Los de archivos son registros locales de cada lado.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    /// deviceId de quien lo escribió o envió.
    pub author: String,
    /// Orden del autor en la conversación (1, 2, 3…); 0 en los registros de archivos.
    #[serde(default)]
    pub seq: i64,
    /// Cuándo lo escribió el autor (su reloj, acotado al recibir).
    #[serde(default)]
    pub time: DateTime<Utc>,
    /// Cuándo llegó a este equipo: sirve para contar los no leídos.
    #[serde(default)]
    pub received_at: DateTime<Utc>,
    #[serde(default)]
    pub kind: ChatKind,
    /// Texto del mensaje, o el que acompañaba al envío de archivos.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Mensaje propio que ya confirmó el otro equipo.
    #[serde(default)]
    pub delivered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<ChatFile>>,
    #[serde(default)]
    pub file_count: i32,
    #[serde(default)]
    pub total_bytes: i64,
    /// active, ok, partial, declined, cancelled o failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// Carpeta donde quedó lo recibido.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatFile {
    pub name: String,
    /// Ruta local: la de origen al enviar, la recibida al recibir.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Se envió una carpeta entera: cuenta como una cosa, aunque lleve muchos archivos.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub folder: bool,
}

impl ChatFile {
    fn at(path: &str) -> Self {
        Self { name: file_name(path), path: Some(path.to_owned()), folder: false }
    }

    fn lost(name: String) -> Self {
        Self { name, ..Self::default() }
    }
}

/// Resumen de una conversación para la lista.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSummary {
    pub peer_id: String,
    pub last: ChatMessage,
    pub unread: usize,
}

/// Una línea del registro de una conversación (se guarda cifrada).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", rename_all_fields = "camelCase")]
enum ChatEvent {
    Msg {
        msg: ChatMessage,
    },
    Delivered {
        up_to: i64,
    },
    Update {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        files: Option<Vec<ChatFile>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file_count: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        total_bytes: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
    },
    Read {
        at: DateTime<Utc>,
    },
    /// Los contadores sobreviven al borrado para no volver a recibir lo ya visto.
    Clear {
        #[serde(default)]
        my_seq: i64,
        #[serde(default)]
        their_up_to: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<DateTime<Utc>>,
    },
    /// Con id, ese mensaje cambió de número; sin id, los contadores saltaron.
    Seq {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        my_seq: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        up_to: Option<i64>,
    },
}

#[derive(Default)]
struct Conversation {
    /// Por hora del autor.
    messages: Vec<ChatMessage>,
    ids: HashSet<String>,
    my_seq: i64,
    /// Hasta qué número tengo los del compañero, sin huecos, y los que llegaron adelantados.
    their_up_to: i64,
    their_ahead: BTreeSet<i64>,
    delivered_up_to: i64,
    read_at: DateTime<Utc>,
}

impl Conversation {
    fn add(&mut self, me: &str, mut message: ChatMessage) {
        if !self.ids.insert(message.id.clone()) {
            return;
        }
        if message.kind == ChatKind::Text && message.seq > 0 {
            if message.author == me {
                self.my_seq = self.my_seq.max(message.seq);
                message.delivered |= message.seq <= self.delivered_up_to;
            } else if message.seq == self.their_up_to + 1 {
                self.their_up_to += 1;
                while self.their_ahead.remove(&(self.their_up_to + 1)) {
                    self.their_up_to += 1;
                }
            } else if message.seq > self.their_up_to {
                self.their_ahead.insert(message.seq);
            }
        }
        // Casi siempre va al final.
        let at = self.messages.iter().rposition(|m| m.time <= message.time).map_or(0, |i| i + 1);
        self.messages.insert(at, message);
    }

    fn find(&mut self, id: &str) -> Option<&mut ChatMessage> {
        self.ids.contains(id).then(|| self.messages.iter_mut().rev().find(|m| m.id == id)).flatten()
    }

    fn delivered(&mut self, me: &str, up_to: i64) {
        self.delivered_up_to = self.delivered_up_to.max(up_to);
        for m in self.messages.iter_mut().filter(|m| m.author == me && m.kind == ChatKind::Text) {
            m.delivered |= m.seq <= self.delivered_up_to;
        }
    }

    fn unread(&self, me: &str) -> usize {
        // Se recorre entera: con el reloj del compañero atrasado, lo nuevo puede quedar antes de lo ya leído.
        self.messages.iter().filter(|m| m.received_at > self.read_at && m.author != me).count()
    }

    fn apply(&mut self, me: &str, event: ChatEvent) {
        match event {
            ChatEvent::Msg { msg } if !msg.id.is_empty() => self.add(me, msg),
            ChatEvent::Msg { .. } => {}
            ChatEvent::Delivered { up_to } => self.delivered(me, up_to),
            ChatEvent::Update { id, result, files, file_count, total_bytes, folder } => {
                if let Some(m) = self.find(&id) {
                    m.result = result.or(m.result.take());
                    m.files = files.or(m.files.take());
                    m.file_count = file_count.unwrap_or(m.file_count);
                    m.total_bytes = total_bytes.unwrap_or(m.total_bytes);
                    m.folder = folder.or(m.folder.take());
                }
            }
            ChatEvent::Read { at } => self.read_at = self.read_at.max(at),
            ChatEvent::Seq { id: Some(id), my_seq, .. } => {
                if let Some(m) = self.find(&id) {
                    m.seq = my_seq;
                    m.delivered = false;
                }
            }
            ChatEvent::Seq { id: None, my_seq, up_to } => {
                self.my_seq = self.my_seq.max(my_seq);
                self.delivered_up_to = self.delivered_up_to.max(up_to.unwrap_or(0));
            }
            ChatEvent::Clear { my_seq, their_up_to, at } => {
                self.messages.clear();
                self.ids.clear();
                self.their_ahead.clear();
                self.my_seq = self.my_seq.max(my_seq);
                self.their_up_to = self.their_up_to.max(their_up_to);
                self.delivered_up_to = self.my_seq;
                self.read_at = self.read_at.max(at.unwrap_or_default());
            }
        }
    }
}

pub struct ChatStore {
    dir: PathBuf,
    cipher: Aes256Gcm,
    me: String,
    bus: Bus,
    conversations: Mutex<HashMap<String, Conversation>>,
}

impl ChatStore {
    pub fn load(paths: &AppPaths, key: &[u8; 32], my_id: &str, bus: Bus) -> io::Result<Self> {
        let store = Self {
            dir: paths.chat_dir(),
            cipher: Aes256Gcm::new_from_slice(key).map_err(io::Error::other)?,
            me: my_id.to_owned(),
            bus,
            conversations: Mutex::default(),
        };
        store.load_all();
        Ok(store)
    }

    fn load_all(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return };
        let mut conversations = self.conversations.lock();
        let mut is_patient = true;
        for path in entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "log")) {
            let Some(peer) = path.file_stem().and_then(|s| s.to_str()).filter(|id| is_valid_device_id(id)) else { continue };
            let raw =
                if is_patient { secure_file::read(&path) } else { std::fs::read(&path).map(Some) }.unwrap_or_else(|error| {
                    // Un chat que no se deja leer no impide abrir los demás, ni se espera otra vez por cada uno.
                    is_patient = false;
                    log::write(format!("Falta un chat: {error}"));
                    None
                });
            let conversation = conversations.entry(peer.to_owned()).or_default();
            // Una línea a medio escribir (corte de luz) o de otra llave se ignora.
            for event in String::from_utf8_lossy(&raw.unwrap_or_default()).lines().filter_map(|line| self.decrypt(peer, line)) {
                conversation.apply(&self.me, event);
            }
        }
    }

    fn changed(&self, peer: &str, message: Option<ChatMessage>) {
        self.bus.emit(Event::Chat { peer: peer.to_owned(), message });
    }

    // ── Lectura ─────────────────────────────────────────────────────────────────

    /// De la conversación con actividad más reciente a la más antigua.
    pub fn summaries(&self) -> Vec<ChatSummary> {
        let conversations = self.conversations.lock();
        let mut all: Vec<_> = conversations
            .iter()
            .filter_map(|(id, c)| {
                Some(ChatSummary { peer_id: id.clone(), last: c.messages.last()?.clone(), unread: c.unread(&self.me) })
            })
            .collect();
        all.sort_by_key(|s| std::cmp::Reverse(s.last.received_at));
        all
    }

    pub fn messages(&self, peer: &str) -> Vec<ChatMessage> {
        self.conversations.lock().get(peer).map(|c| c.messages.clone()).unwrap_or_default()
    }

    pub fn message(&self, peer: &str, id: &str) -> Option<ChatMessage> {
        self.conversations.lock().get(peer)?.messages.iter().rev().find(|m| m.id == id).cloned()
    }

    pub fn unread(&self, peer: &str) -> usize {
        self.conversations.lock().get(peer).map_or(0, |c| c.unread(&self.me))
    }

    pub fn total_unread(&self) -> usize {
        self.conversations.lock().values().map(|c| c.unread(&self.me)).sum()
    }

    /// Hasta qué número tengo los mensajes del compañero, sin huecos.
    pub fn their_up_to(&self, peer: &str) -> i64 {
        self.conversations.lock().get(peer).map_or(0, |c| c.their_up_to)
    }

    /// Mis mensajes de texto posteriores a ese número, en orden: lo que falta entregar.
    pub fn own_after(&self, peer: &str, seq: i64) -> Vec<ChatMessage> {
        let conversations = self.conversations.lock();
        let mine = |m: &&ChatMessage| m.author == self.me && m.kind == ChatKind::Text && m.seq > seq;
        let mut own: Vec<_> =
            conversations.get(peer).map(|c| c.messages.iter().filter(mine).cloned().collect()).unwrap_or_default();
        own.sort_by_key(|m| m.seq);
        own
    }

    // ── Escritura ───────────────────────────────────────────────────────────────

    /// `None` si el mensaje queda vacío.
    pub fn add_own(&self, peer: &str, text: &str) -> Option<ChatMessage> {
        let text = clean(text);
        if text.is_empty() || !is_valid_device_id(peer) {
            return None;
        }
        let now = Utc::now();
        let mut conversations = self.conversations.lock();
        let conversation = conversations.entry(peer.to_owned()).or_default();
        let message = ChatMessage {
            id: hex::encode(random_bytes::<16>()),
            author: self.me.clone(),
            seq: conversation.my_seq + 1,
            time: now,
            received_at: now,
            kind: ChatKind::Text,
            text: Some(text),
            delivered: false,
            files: None,
            file_count: 0,
            total_bytes: 0,
            result: None,
            folder: None,
        };
        conversation.add(&self.me, message.clone());
        // Escribir es haber visto la conversación.
        conversation.read_at = now;
        self.append(peer, &[ChatEvent::Msg { msg: message.clone() }, ChatEvent::Read { at: now }]);
        drop(conversations);
        self.changed(peer, Some(message.clone()));
        Some(message)
    }

    /// Guarda un mensaje del compañero. Falso si ya estaba (mismo id o mismo número): no se duplica.
    pub fn add_remote(&self, peer: &str, wire: ChatWire) -> Result<bool> {
        let valid_id = wire.id.len() == 32 && wire.id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        let text = clean(&wire.text);
        if !valid_id || !(1..=MAX_SEQ).contains(&wire.seq) || text.is_empty() || !is_valid_device_id(peer) {
            return Err(Error::protocol("mensaje de chat inválido"));
        }
        let mut conversations = self.conversations.lock();
        let conversation = conversations.entry(peer.to_owned()).or_default();
        if conversation.ids.contains(&wire.id)
            || wire.seq <= conversation.their_up_to
            || conversation.their_ahead.contains(&wire.seq)
        {
            return Ok(false);
        }
        let now = Utc::now();
        let message = ChatMessage {
            id: wire.id,
            author: peer.to_owned(),
            seq: wire.seq,
            // Un reloj adelantado no puede dejar el mensaje "en el futuro", debajo de los que vengan después.
            time: wire.time.min(now),
            received_at: now,
            kind: ChatKind::Text,
            text: Some(text),
            delivered: false,
            files: None,
            file_count: 0,
            total_bytes: 0,
            result: None,
            folder: None,
        };
        conversation.add(&self.me, message.clone());
        self.append(peer, &[ChatEvent::Msg { msg: message.clone() }]);
        drop(conversations);
        self.changed(peer, Some(message));
        Ok(true)
    }

    /// El compañero confirmó mis mensajes hasta ese número.
    pub fn mark_delivered(&self, peer: &str, up_to: i64) {
        {
            let mut conversations = self.conversations.lock();
            let Some(conversation) = conversations.get_mut(peer) else { return };
            let up_to = up_to.min(conversation.my_seq);
            if up_to <= conversation.delivered_up_to {
                return;
            }
            conversation.delivered(&self.me, up_to);
            self.append(peer, &[ChatEvent::Delivered { up_to }]);
        }
        self.changed(peer, None);
    }

    pub fn mark_read(&self, peer: &str) {
        {
            let mut conversations = self.conversations.lock();
            let Some(conversation) = conversations.get_mut(peer).filter(|c| c.unread(&self.me) > 0) else { return };
            let now = Utc::now();
            conversation.read_at = now;
            self.append(peer, &[ChatEvent::Read { at: now }]);
        }
        self.changed(peer, None);
    }

    /// Un envío o una recepción de archivos con ese compañero queda en su chat (y se actualiza al terminar).
    pub fn record_transfer(&self, peer: &str, info: &TransferInfo) {
        if !is_valid_device_id(peer) {
            return;
        }
        let details = info.details();
        let mine = info.direction == Direction::Send;
        let result = if details.state.is_finished() { details.state } else { TransferState::Transferring }.result();
        let mut paths: Vec<_> =
            if mine { &details.sources } else { &details.completed }.iter().map(|p| p.to_string_lossy()).collect();
        // En orden de nombre: los dos lados ven lo mismo, sin importar qué archivo terminó de llegar primero.
        paths.sort_by_cached_key(|p| file_name(p).to_lowercase());
        let mut files: Vec<_> = paths
            .iter()
            .take(MAX_FILES_LISTED)
            .map(|p| ChatFile { folder: mine && Path::new(&**p).is_dir(), ..ChatFile::at(p) })
            .collect();
        if files.is_empty() && !details.first_name.is_empty() {
            files.push(ChatFile::lost(details.first_name));
        }
        let id = format!("t{}", info.id);
        let folder = details.folder.map(|f| f.to_string_lossy().into_owned());
        let file_count = i32::try_from(details.file_count).unwrap_or(i32::MAX);

        let mut conversations = self.conversations.lock();
        let conversation = conversations.entry(peer.to_owned()).or_default();
        let message = if let Some(existing) = conversation.find(&id) {
            existing.result = Some(result.into());
            existing.files = Some(files.clone());
            existing.file_count = file_count;
            existing.total_bytes = details.total_bytes;
            existing.folder = folder.clone();
            existing.text = existing.text.take().or(details.message);
            let updated = existing.clone();
            let event = ChatEvent::Update {
                id,
                result: Some(result.into()),
                files: Some(files),
                file_count: Some(file_count),
                total_bytes: Some(details.total_bytes),
                folder,
            };
            self.append(peer, &[event]);
            updated
        } else {
            let message = ChatMessage {
                id,
                author: if mine { self.me.clone() } else { peer.to_owned() },
                seq: 0,
                time: info.started_at,
                received_at: Utc::now(),
                kind: ChatKind::Files,
                text: details.message,
                delivered: false,
                files: Some(files),
                file_count,
                total_bytes: details.total_bytes,
                result: Some(result.into()),
                folder,
            };
            conversation.add(&self.me, message.clone());
            self.append(peer, &[ChatEvent::Msg { msg: message.clone() }]);
            message
        };
        drop(conversations);
        self.changed(peer, Some(message));
    }

    /// Una sola vez: lo que ya estaba en el historial pasa al chat de cada compañero de confianza.
    pub fn import_history(&self, mut entries: Vec<HistoryEntry>, is_contact: impl Fn(&str) -> bool) {
        entries.sort_by_key(|e| e.time);
        let mut pending: HashMap<String, Vec<ChatEvent>> = HashMap::new();
        {
            let mut conversations = self.conversations.lock();
            for e in entries.into_iter().filter(|e| is_valid_device_id(&e.peer_id) && is_contact(&e.peer_id)) {
                let conversation = conversations.entry(e.peer_id.clone()).or_default();
                let sent = e.direction == "sent";
                let id = format!("h{:x}{}", ticks(e.time), if sent { "s" } else { "r" });
                if conversation.ids.contains(&id) {
                    continue;
                }
                let paths = e.paths.or_else(|| e.first_file.map(|f| vec![f])).unwrap_or_default();
                let files = if paths.is_empty() {
                    e.sample_names.into_iter().map(ChatFile::lost).collect()
                } else {
                    paths.iter().take(MAX_FILES_LISTED).map(|p| ChatFile::at(p)).collect()
                };
                let message = ChatMessage {
                    id,
                    author: if sent { self.me.clone() } else { e.peer_id.clone() },
                    seq: 0,
                    time: e.time,
                    received_at: e.time,
                    kind: ChatKind::Files,
                    text: None,
                    delivered: false,
                    files: Some(files),
                    file_count: e.file_count,
                    total_bytes: e.total_bytes,
                    result: Some(e.result),
                    folder: e.folder,
                };
                conversation.add(&self.me, message.clone());
                pending.entry(e.peer_id).or_default().push(ChatEvent::Msg { msg: message });
            }
            // Lo importado ya se había visto. Una escritura por conversación: son cientos de líneas.
            let now = Utc::now();
            for (peer, events) in &mut pending {
                conversations.entry(peer.clone()).or_default().read_at = now;
                events.push(ChatEvent::Read { at: now });
                self.append(peer, events);
            }
        }
        pending.keys().for_each(|peer| self.changed(peer, None));
    }

    /// El compañero dice que tiene mis mensajes hasta el N. Normalmente voy por N o más; si voy por menos, perdí mi registro
    /// (se borró la carpeta de chats, otra llave) y lo que escribí desde entonces lleva números que él ya vio: sigo desde el
    /// N y lo renumero, para que no lo descarte como repetido.
    pub fn catch_up(&self, peer: &str, have: i64) -> Result<()> {
        if !(0..=MAX_SEQ).contains(&have) || !is_valid_device_id(peer) {
            return Err(Error::protocol("número de chat inválido"));
        }
        {
            let mut conversations = self.conversations.lock();
            let conversation = conversations.entry(peer.to_owned()).or_default();
            if have <= conversation.my_seq {
                return Ok(());
            }
            let mut own: Vec<_> = conversation
                .messages
                .iter_mut()
                .filter(|m| m.author == self.me && m.kind == ChatKind::Text && m.seq > 0)
                .collect();
            own.sort_by_key(|m| m.seq);
            let mut next = have;
            let mut events = Vec::new();
            for m in own {
                next += 1;
                m.seq = next;
                m.delivered = false;
                events.push(ChatEvent::Seq { id: Some(m.id.clone()), my_seq: next, up_to: None });
            }
            conversation.my_seq = next;
            conversation.delivered_up_to = have;
            events.push(ChatEvent::Seq { id: None, my_seq: next, up_to: Some(have) });
            self.append(peer, &events);
        }
        log::write(format!("Chat con {}: la numeración sigue desde {have} (registro perdido).", visuals::short_code(peer)));
        self.changed(peer, None);
        Ok(())
    }

    /// Borra la conversación de este equipo. Los contadores se conservan: el compañero no vuelve a mandar lo ya recibido.
    pub fn clear(&self, peer: &str) {
        {
            let mut conversations = self.conversations.lock();
            let Some(conversation) = conversations.get_mut(peer) else { return };
            let their_up_to = conversation.their_up_to.max(conversation.their_ahead.last().copied().unwrap_or(0));
            let event = ChatEvent::Clear { my_seq: conversation.my_seq, their_up_to, at: Some(Utc::now()) };
            conversation.apply(&self.me, event.clone());
            let line = self.encrypt(peer, &event) + "\n";
            if let Err(error) = secure_file::write(&self.path_for(peer), line.as_bytes()) {
                log::write(format!("No se pudo borrar el chat: {error}"));
            }
        }
        self.changed(peer, None);
    }

    /// El compañero reinstaló Al Toque (tiene otra identidad) y el usuario confirmó que es el mismo equipo: la conversación
    /// anterior pasa a la nueva como historial y la vieja desaparece. Lo anterior no cuenta para la numeración nueva (el otro
    /// empieza de cero), ni se le vuelve a mandar.
    pub fn merge(&self, from: &str, into: &str) {
        if from == into || !is_valid_device_id(from) || !is_valid_device_id(into) {
            return;
        }
        {
            let mut conversations = self.conversations.lock();
            let Some(old) = conversations.remove(from) else { return };
            let target = conversations.entry(into.to_owned()).or_default();
            let mut events = Vec::new();
            for message in old.messages.into_iter().filter(|m| !target.ids.contains(&m.id)).collect::<Vec<_>>() {
                let copy = ChatMessage { seq: 0, ..message };
                target.add(&self.me, copy.clone());
                events.push(ChatEvent::Msg { msg: copy });
            }
            if old.read_at > target.read_at {
                target.read_at = old.read_at;
                events.push(ChatEvent::Read { at: old.read_at });
            }
            self.append(into, &events);
            let _ = std::fs::remove_file(self.path_for(from));
        }
        self.changed(from, None);
        self.changed(into, None);
    }

    // ── Disco ───────────────────────────────────────────────────────────────────

    fn path_for(&self, peer: &str) -> PathBuf {
        self.dir.join(format!("{peer}.log"))
    }

    fn append(&self, peer: &str, events: &[ChatEvent]) {
        // En renglón aparte, aunque un apagón dejara el último a medias: pegado a él, lo nuevo se perdería también.
        let text: String = std::iter::once("\n".into()).chain(events.iter().map(|e| self.encrypt(peer, e) + "\n")).collect();
        let write = || -> io::Result<()> {
            secure_file::ensure_private_dir(&self.dir)?;
            let mut file = secure_file::private_options().create(true).append(true).open(self.path_for(peer))?;
            file.write_all(text.as_bytes())?;
            file.sync_data()
        };
        if let Err(error) = write() {
            log::write(format!("No se pudo guardar el chat: {error}"));
        }
    }

    /// base64(nonce ‖ etiqueta ‖ cifrado). La conversación va como dato asociado: una línea no se puede mover a otro chat.
    fn encrypt(&self, peer: &str, event: &ChatEvent) -> String {
        let plain = serde_json::to_vec(event).expect("suceso serializable");
        let nonce = random_bytes::<NONCE>();
        let sealed =
            self.cipher.encrypt(&nonce.into(), Payload { msg: &plain, aad: peer.as_bytes() }).expect("cifrado en memoria");
        let (text, tag) = sealed.split_at(sealed.len() - TAG);
        BASE64_STANDARD.encode([&nonce, tag, text].concat())
    }

    fn decrypt(&self, peer: &str, line: &str) -> Option<ChatEvent> {
        let data = BASE64_STANDARD.decode(line.trim()).ok()?;
        let (nonce, rest) = data.split_first_chunk::<NONCE>()?;
        let (tag, text) = rest.split_first_chunk::<TAG>()?;
        let sealed = [text, tag].concat();
        let plain = self.cipher.decrypt(&(*nonce).into(), Payload { msg: &sealed, aad: peer.as_bytes() }).ok()?;
        serde_json::from_slice(&plain).ok()
    }
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned())
}

/// Los "ticks" de .NET: con ellos se formaron los identificadores del historial ya importado.
fn ticks(time: DateTime<Utc>) -> i64 {
    const UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;
    UNIX_EPOCH_TICKS + time.timestamp() * 10_000_000 + i64::from(time.timestamp_subsec_nanos() / 100)
}

/// Sin caracteres de control (salvo saltos de línea y tabuladores), sin espacios al final y con un largo máximo.
pub fn clean(text: &str) -> String {
    let mut length = 0;
    let mut clean: String = text
        .replace("\r\n", "\n")
        .chars()
        .filter(|c| matches!(c, '\n' | '\t') || !c.is_control())
        .take_while(|c| {
            length += c.len_utf16();
            length <= MAX_TEXT
        })
        .collect();
    clean.truncate(clean.trim_end().len());
    clean
}
