//! Conectarse con alguien y lo que se sabe de cada compañero.

use std::sync::Arc;
use std::time::Duration;

use altoque_core::Destination;
use altoque_core::discovery::Presence;
use altoque_core::pairing::{PairingOutcome, PairingPrompt};
use altoque_core::security::visuals;
use altoque_core::storage::groups;
use parking_lot::Mutex;
use serde::Serialize;

use crate::corner::Card;
use crate::host::Sound;
use crate::session::Session;
use crate::state::{Topic, portrait_of};

/// Cuánto se ve el resultado antes de que la tarjeta se vaya.
const OUTCOME_SHOWN: Duration = Duration::from_secs(5);

struct Shown {
    prompt: Arc<PairingPrompt>,
    answered: bool,
    outcome: Option<PairingOutcome>,
}

/// Los códigos que se están comparando.
#[derive(Default)]
pub struct Prompts {
    shown: Mutex<Vec<Shown>>,
    merge: Mutex<Option<Merge>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptView {
    pub peer_id: String,
    pub name: String,
    character: String,
    pub color: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    portrait: Option<String>,
    pub code: String,
    pub initiator: bool,
    request: bool,
    /// Aquí ya se respondió: falta el otro lado.
    pub answered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<&'static str>,
}

/// Alguien recién conectado se llama igual que un compañero que ya no aparece: puede ser el mismo con el equipo reinstalado.
#[derive(Debug, Clone, Serialize)]
pub struct Merge {
    pub from: String,
    pub into: String,
    pub name: String,
}

pub fn outcome_name(outcome: PairingOutcome) -> &'static str {
    match outcome {
        PairingOutcome::Paired => "paired",
        PairingOutcome::Rejected => "rejected",
        PairingOutcome::RemoteRejected => "remoteRejected",
        PairingOutcome::Tampered => "tampered",
        PairingOutcome::Failed => "failed",
        PairingOutcome::Timeout => "timeout",
        PairingOutcome::Locked => "locked",
        PairingOutcome::NotPairing => "notPairing",
        PairingOutcome::Declined => "declined",
        PairingOutcome::Busy => "busy",
    }
}

impl Session {
    pub fn prompts(&self) -> Vec<PromptView> {
        let shown = self.prompts.shown.lock();
        shown
            .iter()
            .map(|s| PromptView {
                peer_id: s.prompt.peer_id.clone(),
                name: s.prompt.peer_name.clone(),
                character: visuals::avatar(s.prompt.peer_avatar.as_deref(), &s.prompt.peer_id).to_owned(),
                color: visuals::color_hex(&s.prompt.peer_id),
                portrait: portrait_of(self, &s.prompt.peer_id),
                code: s.prompt.code.clone(),
                initiator: s.prompt.is_initiator,
                request: s.prompt.is_request,
                answered: s.answered,
                outcome: s.outcome.map(outcome_name),
            })
            .collect()
    }

    /// Se abre la hoja para conectarse con esa persona. Lo de antes ya no cuenta, y si lo pidió ella, la hoja muestra su código.
    pub fn enter_pairing(&self, peer: &str) {
        self.prompts.shown.lock().retain(|s| s.prompt.peer_id != peer || s.outcome.is_none());
        self.corner.remove(&format!("pairing:{peer}"));
        self.touch(Topic::Pairing);
        self.touch(Topic::Corner);
    }

    /// Se cerró esa hoja. A la mitad es decir que no; si aquí ya se respondió, lo demás sigue solo.
    pub fn leave_pairing(&self, peer: &str) {
        self.agent.pairing.give_up(peer);
        let answered =
            self.prompts.shown.lock().iter().find(|s| s.prompt.peer_id == peer && s.outcome.is_none()).map(|s| s.answered);
        if answered != Some(true) {
            self.sending.take_waiting(peer);
        }
        if answered == Some(false) {
            self.answer_prompt(peer, false);
        }
    }

    pub fn on_prompt(self: &Arc<Self>, prompt: Arc<PairingPrompt>) {
        let (pairing, peer) = (&self.agent.pairing, prompt.peer_id.clone());
        // La hoja de «Conectar» muestra a quien se le pidió o, si todavía no se le pidió a nadie, a quien llegue.
        let in_sheet = if pairing.expects_someone() { pairing.expects(&peer) } else { !prompt.is_request };
        let mut shown = self.prompts.shown.lock();
        shown.retain(|s| s.prompt.peer_id != peer);
        shown.push(Shown { prompt, answered: false, outcome: None });
        drop(shown);
        self.touch(Topic::Pairing);
        if !in_sheet || !self.host().is_panel_focused() {
            self.corner.put(Card::pairing(&peer));
            self.touch(Topic::Corner);
        }
        self.play(Sound::Incoming);
    }

    /// Al cerrarse «Conectar», quien quedara por atender pasa a la esquina: sin la hoja no se vería en ninguna parte.
    pub fn on_pairing_window(self: &Arc<Self>) {
        self.touch(Topic::Pairing);
        if self.agent.pairing.is_window_open() {
            return;
        }
        let session = self.clone();
        self.spawn(async move {
            // Cerrar la hoja también responde a quien se veía en ella.
            tokio::time::sleep(Duration::from_millis(300)).await;
            for shown in session.prompts.shown.lock().iter().filter(|s| !s.answered && s.outcome.is_none()) {
                let peer = &shown.prompt.peer_id;
                if !session.agent.pairing.expects(peer) {
                    session.corner.put(Card::pairing(peer));
                }
            }
            session.touch(Topic::Corner);
        });
    }

    pub fn answer_prompt(&self, peer: &str, matches: bool) {
        if let Some(shown) = self.prompts.shown.lock().iter_mut().find(|s| s.prompt.peer_id == peer) {
            shown.prompt.confirm(matches);
            shown.answered = true;
        }
        self.touch(Topic::Pairing);
    }

    pub fn on_pairing_finished(self: &Arc<Self>, peer: &str, outcome: PairingOutcome) {
        let ended = {
            let mut shown = self.prompts.shown.lock();
            let shown = shown.iter_mut().find(|s| s.prompt.peer_id == peer && s.outcome.is_none());
            shown.map(|s| {
                s.outcome = Some(outcome);
                s.prompt.clone()
            })
        };
        self.touch(Topic::Pairing);
        self.touch(Topic::People);
        if outcome == PairingOutcome::Paired {
            self.play(Sound::Success);
            self.look_for_twin(peer);
            // Lo que esperaba destino sale en cuanto quedan conectados.
            if let Some((what, message)) = self.sending.take_waiting(peer) {
                self.send_pending(vec![Destination::Peer(peer.to_owned())], what, message);
                self.clear_pending();
            }
        } else if !self.agent.pairing.expects(peer) {
            self.sending.take_waiting(peer);
        }
        let Some(ended) = ended else { return };
        let session = self.clone();
        self.spawn(async move {
            tokio::time::sleep(OUTCOME_SHOWN).await;
            let mut shown = session.prompts.shown.lock();
            shown.retain(|s| !Arc::ptr_eq(&s.prompt, &ended));
            // Si entretanto lo volvió a pedir, la tarjeta ya es de eso.
            if shown.iter().all(|s| s.prompt.peer_id != ended.peer_id) {
                session.corner.remove(&format!("pairing:{}", ended.peer_id));
            }
            drop(shown);
            session.touch(Topic::Pairing);
            session.touch(Topic::Corner);
        });
    }

    // ── La misma persona con otra identidad ─────────────────────────────────────

    fn look_for_twin(&self, id: &str) {
        let shared = &self.agent.shared;
        let Some(fresh) = shared.trust.find(id) else { return };
        let name = fresh.display_name().to_lowercase();
        let online = |id: &str| shared.peers.find(id).is_some_and(|p| p.presence == Presence::Online);
        let twin = shared
            .trust
            .all()
            .into_iter()
            .find(|t| t.device_id != id && t.display_name().to_lowercase() == name && !online(&t.device_id));
        *self.prompts.merge.lock() =
            twin.map(|t| Merge { from: t.device_id, into: id.to_owned(), name: fresh.display_name().to_owned() });
    }

    pub fn merge_offer(&self) -> Option<Merge> {
        self.prompts.merge.lock().clone()
    }

    /// Une las dos (chat, favorito, grupos) y quita la vieja, o deja de preguntar.
    pub fn answer_merge(self: &Arc<Self>, accept: bool) {
        let Some(merge) = self.prompts.merge.lock().take() else { return };
        self.touch(Topic::People);
        let shared = &self.agent.shared;
        let Some(old) = shared.trust.find(&merge.from).filter(|_| accept) else { return };
        self.agent.chats.merge(&merge.from, &merge.into);
        let _ = shared.trust.update(&merge.into, |t| {
            t.favorite |= old.favorite;
            t.auto_accept = old.auto_accept;
        });
        shared.update_settings(|s| {
            groups::replace_member(s.contact_groups.get_or_insert_default(), &merge.from, &merge.into);
            if s.copy_send_target.as_deref() == Some(&merge.from) {
                s.copy_send_target = Some(merge.into.clone());
            }
        });
        self.host().merged(&merge.from, &merge.into);
        let _ = self.agent.forget_peer(&merge.from);
    }
}
