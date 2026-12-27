//! Llegar a un equipo al que no se puede llamar.
//!
//! Sin permiso de un administrador, el firewall de Windows deja que un programa llame, pero no que lo llamen. A quien lo tiene así
//! se le pide que llame él: por el enlace de chat, por el canal de control de un envío o, si no hay ninguno, en la respuesta a lo
//! que anuncia, que es lo único que su firewall deja entrar. La conexión que abre empieza con un HELLO de propósito "answer", y
//! desde ahí sigue como si la hubiera abierto quien lo pidió.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddrV4;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::sync::oneshot;

use crate::error::{ConnectFailure, Error, Result};
use crate::protocol::messages::CallMe;
use crate::protocol::tls::AcceptKey;
use crate::protocol::{FrameType, PeerConnection};
use crate::shared::Shared;

/// Lo que se le da para contestar antes de pedirle, además, que llame él. Con el firewall cerrado no contesta nadie, ni para decir
/// que no.
const HEAD_START: Duration = Duration::from_millis(700);
/// Cada cuánto se repite el recado mientras no llame. Si uno se pierde (se cortó la red), quien lo mandó se queda con la llamada
/// que pidió otro. Una de más no molesta: si no la espera nadie, se cierra.
const ASK_AGAIN: Duration = Duration::from_millis(1500);
/// Quien acaba de volver a la red todavía no se anunció ni rehízo el enlace: cada cuánto se mira si ya hay cómo pedírselo.
const LOOK_AGAIN: Duration = Duration::from_millis(250);
/// Por una conexión abierta se entera en el acto.
pub(crate) const BY_CONNECTION: Duration = Duration::from_secs(6);
/// Si no, cuando le toque volver a preguntar quién está.
pub(crate) const BY_ANNOUNCE: Duration = Duration::from_secs(20);

type Call = oneshot::Sender<Arc<PeerConnection>>;
type Ask = Box<dyn Fn(&str, u16) -> Option<Duration> + Send + Sync>;
type Answer = Box<dyn Fn(&str, SocketAddrV4) + Send + Sync>;

#[derive(Default)]
pub struct Calls {
    /// Quién espera que lo llame cada equipo, por orden. Todas sus conexiones sirven para lo mismo: vale la primera que llegue.
    waiting: Mutex<HashMap<String, VecDeque<Call>>>,
    /// A quiénes hubo que pedírselo. La próxima vez se les pide de entrada.
    walled: Mutex<HashSet<String>>,
    /// Le pide a un equipo que llame a este puerto. Dice cuánto puede tardar, o `None` si no hay manera de pedírselo.
    ask: OnceLock<Ask>,
    /// Un compañero pidió que se le llame ahí.
    answer: OnceLock<Answer>,
}

impl Calls {
    /// Lo que hace falta de los demás servicios, que se crean después.
    pub(crate) fn connect(&self, ask: Ask, answer: Answer) {
        let _ = self.ask.set(ask);
        let _ = self.answer.set(answer);
    }

    /// Un compañero no llega a este equipo y pide que se le llame.
    pub(crate) fn asked_by(&self, peer: &str, addr: SocketAddrV4) {
        if let Some(answer) = self.answer.get() {
            answer(peer, addr);
        }
    }

    fn expect(&self, peer: &str) -> oneshot::Receiver<Arc<PeerConnection>> {
        let (call, answer) = oneshot::channel();
        let mut waiting = self.waiting.lock();
        waiting.retain(|_, line| {
            line.retain(|call| !call.is_closed());
            !line.is_empty()
        });
        waiting.entry(peer.to_owned()).or_default().push_back(call);
        answer
    }

    /// ¿Se le pidió a ese equipo que llame, y todavía se le espera?
    pub fn expects(&self, peer: &str) -> bool {
        self.waiting.lock().get(peer).is_some_and(|line| line.iter().any(|call| !call.is_closed()))
    }

    /// Llamó. Falso si ya no lo espera nadie.
    pub(crate) fn arrived(&self, mut conn: Arc<PeerConnection>) -> bool {
        let peer = conn.remote_id.clone();
        let mut waiting = self.waiting.lock();
        let Some(line) = waiting.get_mut(&peer) else { return false };
        while let Some(call) = line.pop_front() {
            match call.send(conn) {
                Ok(()) => return true,
                Err(back) => conn = back,
            }
        }
        false
    }

    fn is_walled(&self, peer: &str) -> bool {
        self.walled.lock().contains(peer)
    }

    fn remember(&self, peer: &str, walled: bool) {
        let mut all = self.walled.lock();
        if walled {
            all.insert(peer.to_owned());
        } else {
            all.remove(peer);
        }
    }
}

impl Shared {
    /// Abre una conexión con un equipo. Si no contesta y se sabe quién es, se le pide además que llame él, y vale la primera que
    /// salga. `through`: una conexión abierta con él que entienda el recado.
    pub async fn reach(
        &self,
        addr: SocketAddrV4,
        peer: Option<&str>,
        accept: AcceptKey,
        through: Option<&PeerConnection>,
    ) -> Result<Arc<PeerConnection>> {
        let direct = PeerConnection::connect(addr.into(), &self.identity, accept.clone());
        let Some(peer) = peer else { return direct.await.map(Arc::new) };
        let trying = AtomicBool::new(true);
        let called = async {
            if !self.calls.is_walled(peer) {
                tokio::time::sleep(HEAD_START).await;
            }
            self.called_by(peer, through, &trying).await.filter(|conn| accept(&conn.remote_key))
        };
        tokio::pin!(direct, called);
        let (mut failure, mut no_call) = (None, false);
        loop {
            tokio::select! {
                biased;
                conn = &mut direct, if failure.is_none() => match conn {
                    Err(error @ Error::Connect(ConnectFailure::Unreachable)) => {
                        trying.store(false, Ordering::Relaxed);
                        failure = Some(error);
                    }
                    conn => {
                        self.calls.remember(peer, false);
                        return conn.map(Arc::new);
                    }
                },
                conn = &mut called, if !no_call => match conn {
                    Some(conn) => {
                        self.calls.remember(peer, true);
                        return Ok(conn);
                    }
                    None => no_call = true,
                },
                else => return Err(failure.unwrap_or(Error::Connect(ConnectFailure::Unreachable))),
            }
        }
    }

    /// Le pide a ese equipo que llame, y espera la conexión. `trying`: también se le está llamando a él.
    async fn called_by(&self, peer: &str, through: Option<&PeerConnection>, trying: &AtomicBool) -> Option<Arc<PeerConnection>> {
        // Si aquí no se escucha, no tiene a dónde.
        let port = self.listening()?;
        let (mut call, since) = (self.calls.expect(peer), Instant::now());
        let mut patience = None;
        loop {
            // Si ya no hay cómo pedírselo, todavía puede llegar por el recado de antes.
            patience = self.ask_to_call(peer, port, through).await.or(patience);
            let (pause, left) = match patience {
                Some(patience) => (ASK_AGAIN, patience.saturating_sub(since.elapsed())),
                None if trying.load(Ordering::Relaxed) => (LOOK_AGAIN, Duration::MAX),
                None => return None,
            };
            match tokio::time::timeout(left.min(pause), &mut call).await {
                Ok(conn) => return conn.ok(),
                Err(_) if left <= pause => return None,
                Err(_) => {}
            }
        }
    }

    /// Dice cuánto puede tardar en llamar, o `None` si no hay manera de pedírselo.
    async fn ask_to_call(&self, peer: &str, port: u16, through: Option<&PeerConnection>) -> Option<Duration> {
        let Some(conn) = through else { return self.calls.ask.get()?(peer, port) };
        conn.send(FrameType::CallMe, &CallMe { port }).await.ok().map(|()| BY_CONNECTION)
    }
}
