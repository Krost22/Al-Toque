//! Las tarjetas de la esquina: lo que pide una respuesta o acaba de pasar mientras la persona hace otra cosa.

use parking_lot::Mutex;
use serde::Serialize;

/// Cuántas líneas de una conversación caben en su tarjeta.
const LINES: usize = 3;

/// Lo copiado, listo para mandarse.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyView {
    /// "offer" (botón para enviarlo), "pick" (elegir a quién), "sent" o "empty".
    pub step: &'static str,
    /// "files", "text" o "picture".
    pub what: &'static str,
    pub preview: String,
    pub count: usize,
    /// A quién va, si ya se sabe.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    /// "offer:…", "pairing:…", "message:…", "transfer:…", "copy:" o "hidden:".
    pub key: String,
    pub kind: &'static str,
    pub id: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<String>,
    /// Cuántos mensajes llegaron, aunque no se muestren todos.
    pub count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    copy: Option<CopyView>,
}

impl Card {
    fn new(kind: &'static str, id: &str) -> Self {
        Self { key: format!("{kind}:{id}"), kind, id: id.to_owned(), lines: Vec::new(), count: 0, copy: None }
    }

    pub fn offer(id: &str) -> Self {
        Self::new("offer", id)
    }

    pub fn pairing(peer: &str) -> Self {
        Self::new("pairing", peer)
    }

    pub fn transfer(id: &str) -> Self {
        Self::new("transfer", id)
    }

    /// Dónde quedó la app al esconder su ventana.
    pub fn hidden() -> Self {
        Self::new("hidden", "")
    }

    pub fn copy(view: CopyView) -> Self {
        Self { copy: Some(view), ..Self::new("copy", "") }
    }
}

#[derive(Default)]
pub struct Corner(Mutex<Vec<Card>>);

impl Corner {
    pub fn cards(&self) -> Vec<Card> {
        self.0.lock().clone()
    }

    pub fn is_empty(&self) -> bool {
        self.0.lock().is_empty()
    }

    /// Pone una tarjeta, o cambia la que ya había de lo mismo sin moverla de lugar.
    pub fn put(&self, card: Card) {
        let mut cards = self.0.lock();
        match cards.iter_mut().find(|c| c.key == card.key) {
            Some(same) => *same = card,
            None => cards.push(card),
        }
    }

    /// Los mensajes de una misma persona se juntan en su tarjeta.
    pub fn add_message(&self, peer: &str, text: String) {
        let mut cards = self.0.lock();
        let fresh = Card::new("message", peer);
        let at = cards.iter().position(|c| c.key == fresh.key).unwrap_or_else(|| {
            cards.push(fresh);
            cards.len() - 1
        });
        let card = &mut cards[at];
        card.count += 1;
        card.lines.push(text);
        let extra = card.lines.len().saturating_sub(LINES);
        card.lines.drain(..extra);
    }

    pub fn remove(&self, key: &str) {
        self.retain(|k| k != key);
    }

    /// Verdadero si se fue alguna.
    pub fn retain(&self, keep: impl Fn(&str) -> bool) -> bool {
        let mut cards = self.0.lock();
        let before = cards.len();
        cards.retain(|c| keep(&c.key));
        cards.len() < before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_mensajes_de_alguien_comparten_tarjeta() {
        let corner = Corner::default();
        corner.put(Card::offer("a"));
        for text in ["uno", "dos", "tres", "cuatro"] {
            corner.add_message("ana", text.into());
        }
        corner.add_message("luis", "hola".into());
        let cards = corner.cards();
        assert_eq!(cards.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(), ["offer:a", "message:ana", "message:luis"]);
        assert_eq!((cards[1].count, cards[1].lines.join(" ")), (4, "dos tres cuatro".into()));
        corner.put(Card::offer("a"));
        corner.remove("message:ana");
        assert_eq!(corner.cards().len(), 2);
    }
}
