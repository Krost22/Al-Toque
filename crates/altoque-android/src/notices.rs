//! Las tarjetas de la esquina, como avisos del teléfono mientras la app no está a la vista. Desde el propio aviso se responde,
//! se acepta o se abre lo que llegó.

use altoque_core::transfer::{Direction, TransferState, kinds};
use altoque_session::{Card, Session};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};

use crate::phone::Java;

/// Un botón del aviso: un pedido como los que hacen las páginas.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Action {
    label: &'static str,
    name: &'static str,
    args: Value,
    /// Lo que se escriba en el aviso va en `args.text`.
    reply: bool,
    /// Muestra algo: necesita la app delante.
    screen: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Notice {
    pub key: String,
    /// "mensajes", "solicitudes" o "recibidos" (lo que terminó): cada uno se silencia por separado en los ajustes de Android.
    channel: &'static str,
    pub title: String,
    text: String,
    lines: Vec<String>,
    /// La página que se abre al tocarlo.
    route: String,
    /// De quién es, para dibujar su inicial con su color.
    who: String,
    color: String,
    actions: Vec<Action>,
    /// Pide una respuesta: apartar el aviso no se la da, y la tarjeta sigue esperando en la app.
    waits: bool,
}

fn action(label: &'static str, name: &'static str, args: Value) -> Action {
    Action { label, name, args, reply: false, screen: false }
}

/// «21,4 MB», como en las páginas.
pub fn size(bytes: i64, spanish: bool) -> String {
    let (mut value, mut unit) = (bytes.max(0) as f64, 0);
    while value >= 1024.0 && unit < 4 {
        value /= 1024.0;
        unit += 1;
    }
    let number = format!("{value:.*}", usize::from(unit > 0 && value < 100.0));
    let number = number.strip_suffix(".0").unwrap_or(&number);
    format!("{} {}", if spanish { number.replace('.', ",") } else { number.to_owned() }, ["B", "KB", "MB", "GB", "TB"][unit])
}

fn what(session: &Session, first: &str, count: usize) -> String {
    if count == 1 { first.to_owned() } else { format!("{count} {}", session.t("archivos", "files")) }
}

fn offer(session: &Session, id: &str) -> Option<Notice> {
    let offer = session.offers().into_iter().find(|o| o.transfer.id == id)?;
    let (name, files) = (offer.transfer.details().peer_name, &offer.plan.files);
    let what = what(session, files.first().map_or("", |f| f.name()), files.len());
    // Decir que sí sin abrir la app, solo a lo que no tiene nada que mirar.
    let is_plain = offer.trusted && !files.iter().any(|f| f.dangerous || f.misleading);
    let answer = |accept: bool| json!({ "id": id, "answer": { "accept": accept } });
    let mut actions = vec![action(session.t("No", "No"), "answer_offer", answer(false))];
    if is_plain {
        actions.push(action(session.t("Recibir", "Receive"), "answer_offer", answer(true)));
    }
    Some(Notice {
        key: format!("offer:{id}"),
        channel: "solicitudes",
        title: format!("{name} {} {what}", session.t("te quiere enviar", "wants to send you")),
        text: size(offer.plan.total_bytes(), session.is_spanish()),
        lines: Vec::new(),
        route: String::new(),
        who: name,
        color: altoque_core::security::visuals::color_hex(&offer.peer_id),
        actions,
        waits: true,
    })
}

fn pairing(session: &Session, peer: &str) -> Option<Notice> {
    let prompt = session.prompts().into_iter().find(|p| p.peer_id == peer && !p.answered && p.outcome.is_none())?;
    let title = if prompt.initiator {
        format!("{} {}", session.t("Conectar con", "Connect with"), prompt.name)
    } else {
        format!("{} {}", prompt.name, session.t("quiere conectarse contigo", "wants to connect with you"))
    };
    Some(Notice {
        key: format!("pairing:{peer}"),
        channel: "solicitudes",
        title,
        text: format!("{} {}", session.t("Toca para comprobar que a los dos les sale", "Tap to check you both see"), prompt.code),
        lines: Vec::new(),
        route: String::new(),
        who: prompt.name,
        color: prompt.color,
        actions: Vec::new(),
        waits: true,
    })
}

fn message(session: &Session, card: Card) -> Option<Notice> {
    let peer = session.agent.shared.trust.find(&card.id)?;
    let reply = Action { reply: true, ..action(session.t("Responder", "Reply"), "say", json!({ "peer": card.id })) };
    Some(Notice {
        channel: "mensajes",
        title: peer.display_name().to_owned(),
        text: card.lines.last().cloned().unwrap_or_default(),
        lines: card.lines,
        route: format!("/chat/{}", card.id),
        who: peer.display_name().to_owned(),
        color: altoque_core::security::visuals::color_hex(&card.id),
        actions: vec![reply],
        waits: false,
        key: card.key,
    })
}

/// Solo lo que terminó: de lo que está en marcha ya avisa el servicio.
fn transfer(session: &Session, card: Card) -> Option<Notice> {
    let of_card = |id: &str| id == card.id || session.batch_of(id).as_deref() == Some(card.id.as_str());
    let ours: Vec<_> = session.shown().into_iter().filter(|t| of_card(&t.id)).collect();
    if ours.iter().any(|t| !t.is_finished()) {
        return None;
    }
    let is_bad = |state| matches!(state, TransferState::Failed | TransferState::PartiallyCompleted);
    // De un envío a varios, el que salió mal.
    let info = ours.iter().find(|t| is_bad(t.state())).or(ours.first())?;
    let (details, received) = (info.details(), info.direction == Direction::Receive);
    let (name, what) = (details.peer_name, what(session, &details.first_name, details.file_count));
    let (title, actions) = match info.state() {
        TransferState::Completed if received => {
            let is_program = matches!(details.completed.as_slice(), [one] if kinds::is_dangerous(&one.to_string_lossy()));
            let args = json!({ "id": info.id, "folder": false, "sure": false });
            let open = Action { screen: true, ..action(session.t("Abrir", "Open"), "open_received", args) };
            let title = format!("{name} {} {what}", session.t("te envió", "sent you"));
            (title, if is_program { Vec::new() } else { vec![open] })
        }
        state if is_bad(state) && received => {
            (format!("{} {what} {} {name}", session.t("No llegó", "Couldn't receive"), session.t("de", "from")), Vec::new())
        }
        state if is_bad(state) => {
            let retry = action(session.t("Reintentar", "Try again"), "retry", json!({ "id": info.id }));
            (format!("{} {what} {} {name}", session.t("No se pudo enviar", "Couldn't send"), session.t("a", "to")), vec![retry])
        }
        _ => return None,
    };
    let peer = details.peer_id.unwrap_or_default();
    Some(Notice {
        key: card.key,
        channel: "recibidos",
        title,
        text: size(details.total_bytes, session.is_spanish()),
        lines: Vec::new(),
        route: if session.agent.shared.trust.contains(&peer) { format!("/chat/{peer}") } else { String::new() },
        who: name,
        color: altoque_core::security::visuals::color_hex(&peer),
        actions,
        waits: false,
    })
}

fn notice(session: &Session, card: Card) -> Option<Notice> {
    match card.kind {
        "offer" => offer(session, &card.id),
        "pairing" => pairing(session, &card.id),
        "message" => message(session, card),
        "transfer" => transfer(session, card),
        _ => None,
    }
}

/// Los avisos puestos.
#[derive(Default)]
pub struct Notices(Mutex<Vec<Notice>>);

impl Notices {
    /// Los deja como están las tarjetas. Con la app a la vista ya se ven en la página.
    pub fn refresh(&self, session: &Session, is_open: bool, java: &dyn Java) {
        let mut put = self.0.lock();
        let cards = if is_open { Vec::new() } else { session.corner.cards() };
        let wanted: Vec<_> = cards.into_iter().filter_map(|card| notice(session, card)).collect();
        for old in put.iter().filter(|old| !wanted.iter().any(|n| n.key == old.key)) {
            java.ask("unnotice", &old.key);
        }
        for new in wanted.iter().filter(|new| !put.contains(new)) {
            java.ask("notice", &json!(new).to_string());
        }
        *put = wanted;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_pesos_se_leen_como_en_las_paginas() {
        let es = |bytes| size(bytes, true);
        assert_eq!((es(0), es(950), es(1536)), ("0 B".into(), "950 B".into(), "1,5 KB".into()));
        assert_eq!((es(21 << 20), es(1_610_612_736)), ("21 MB".into(), "1,5 GB".into()));
        assert_eq!(size(1536, false), "1.5 KB");
    }
}
