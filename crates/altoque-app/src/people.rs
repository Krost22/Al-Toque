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

use crate::app::App;
use crate::corner::Card;
use crate::state::Topic;
use crate::system::Sound;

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
    peer_id: String,
    name: String,
    character: String,
    color: String,
    code: String,
    initiator: bool,
    request: bool,
    /// Aquí ya se respondió: falta el otro lado.
    answered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    outcome: Option<&'static str>,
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
    }
}

impl App {
    pub fn prompts(&self) -> Vec<PromptView> {
        let shown = self.prompts.shown.lock();
        shown
            .iter()
            .map(|s| PromptView {
                peer_id: s.prompt.peer_id.clone(),
                name: s.prompt.peer_name.clone(),
                character: visuals::avatar(s.prompt.peer_avatar.as_deref(), &s.prompt.peer_id).to_owned(),
                color: visuals::color_hex(&s.prompt.peer_id),
                code: s.prompt.code.clone(),
                initiator: s.prompt.is_initiator,
                request: s.prompt.is_request,
                answered: s.answered,
                outcome: s.outcome.map(outcome_name),
            })
            .collect()
    }

    pub fn on_prompt(self: &Arc<Self>, prompt: Arc<PairingPrompt>) {
        // Quien empezó, o quien tiene abierto «Conectar», ya está mirando el panel.
        if !prompt.is_initiator && (prompt.is_request || !self.is_panel_open()) {
            self.corner.put(Card::pairing(&prompt.peer_id));
            self.touch(Topic::Corner);
        }
        let mut shown = self.prompts.shown.lock();
        shown.retain(|s| s.prompt.peer_id != prompt.peer_id);
        shown.push(Shown { prompt, answered: false, outcome: None });
        drop(shown);
        self.touch(Topic::Pairing);
        self.play(Sound::Incoming);
    }

    pub fn answer_prompt(&self, peer: &str, matches: bool) {
        if let Some(shown) = self.prompts.shown.lock().iter_mut().find(|s| s.prompt.peer_id == peer) {
            shown.prompt.confirm(matches);
            shown.answered = true;
        }
        self.touch(Topic::Pairing);
    }

    pub fn on_pairing_finished(self: &Arc<Self>, peer: &str, outcome: PairingOutcome) {
        if let Some(shown) = self.prompts.shown.lock().iter_mut().find(|s| s.prompt.peer_id == peer) {
            shown.outcome = Some(outcome);
        }
        self.touch(Topic::Pairing);
        self.touch(Topic::People);
        let waiting = self.sending.take_waiting(peer);
        if outcome == PairingOutcome::Paired {
            self.play(Sound::Success);
            self.look_for_twin(peer);
            // Lo que esperaba destino sale en cuanto quedan conectados.
            if let Some((paths, message)) = waiting {
                self.send_to(vec![Destination::Peer(peer.to_owned())], paths, message);
            }
        }
        let (app, peer) = (self.clone(), peer.to_owned());
        self.spawn(async move {
            tokio::time::sleep(OUTCOME_SHOWN).await;
            app.prompts.shown.lock().retain(|s| s.prompt.peer_id != peer || s.outcome.is_none());
            app.corner.remove(&format!("pairing:{peer}"));
            app.touch(Topic::Pairing);
            app.touch(Topic::Corner);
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
        let was_pinned = self.is_pinned(&merge.from);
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
        self.unpin(&merge.from);
        let _ = self.agent.forget_peer(&merge.from);
        if was_pinned {
            self.pin(&merge.into);
        }
    }
}
