//! Las fotos de perfil entre dos equipos.

use std::sync::Arc;
use std::time::Duration;

use altoque_core::portraits::{Draft, Square, hash_of};
use altoque_core::protocol::messages::{Ping, PortraitAsk, PortraitIs, caps, purposes};
use altoque_core::protocol::{Frame, FrameType, PeerConnection};

use crate::comun::*;

const RED: [u8; 3] = [210, 40, 40];
const BLUE: [u8; 3] = [40, 40, 210];

fn put(who: &TestAgent, color: [u8; 3]) {
    let path = who.source().join("yo.png");
    image::RgbImage::from_pixel(900, 500, image::Rgb(color)).save(&path).unwrap();
    who.agent.set_portrait(Some((&Draft::open(&path).unwrap(), Square { x: 200, y: 0, side: 500 }))).unwrap();
}

/// La foto de `other` que `who` tiene guardada.
fn known(who: &TestAgent, other: &TestAgent) -> Option<String> {
    who.agent.shared.trust.find(other.id())?.portrait
}

fn stored(who: &TestAgent) -> Vec<String> {
    names_in(&who.agent.shared.paths.portrait_dir())
}

fn looks(who: &TestAgent, hash: &str, color: [u8; 3]) -> bool {
    let picture = image::load_from_memory(&who.agent.shared.portraits.read(hash).unwrap()).unwrap().to_rgb8();
    let close = |p: &image::Rgb<u8>| p.0.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 12);
    (picture.width(), picture.height()) == (384, 384) && picture.pixels().all(close)
}

#[tokio::test(flavor = "multi_thread")]
async fn la_foto_llega_cambia_y_se_quita() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    // La tenía desde antes de conocerse.
    put(&a, RED);
    pair(&a, &b).await;
    until("llega la foto", || known(&b, &a).is_some()).await;
    let first = known(&b, &a).unwrap();
    assert_eq!(a.agent.shared.settings.read(|s| s.portrait.clone()).as_ref(), Some(&first));
    assert!(looks(&b, &first, RED));
    assert_eq!(known(&a, &b), None, "Andrés no puso ninguna");

    // La cambia mientras están enlazados: llega sola y la vieja no se queda.
    put(&a, BLUE);
    until("llega la nueva", || known(&b, &a).is_some_and(|now| now != first)).await;
    let second = known(&b, &a).unwrap();
    assert!(looks(&b, &second, BLUE));
    assert_eq!(stored(&b), [format!("{second}.jpg")]);

    a.agent.set_portrait(None).unwrap();
    until("vuelve su personaje", || known(&b, &a).is_none()).await;
    until("no queda ninguna", || stored(&a).is_empty() && stored(&b).is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn la_foto_sobrevive_al_reinicio_y_se_va_con_el_companero() {
    let (a, mut b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&a, &b).await;
    linked(&a, &b).await;
    put(&a, RED);
    until("llega la foto", || known(&b, &a).is_some()).await;
    let hash = known(&b, &a);
    b.restart(None).await;
    assert_eq!(known(&b, &a), hash);
    assert_eq!(stored(&b).len(), 1);

    // Si se perdió el archivo, se vuelve a pedir al enlazarse.
    b.stop().await;
    std::fs::remove_dir_all(b.agent.shared.paths.portrait_dir()).unwrap();
    b.restart(None).await;
    introduce(&a, &b);
    a.agent.links.kick(b.id());
    until("vuelve a llegar", || b.agent.shared.portraits.has(hash.as_ref().unwrap())).await;

    b.agent.forget_peer(a.id()).unwrap();
    assert!(stored(&b).is_empty());
}

/// Un enlace hecho a mano con la identidad de un compañero que se apagó.
struct Hand(PeerConnection);

impl Hand {
    async fn link(to: &TestAgent, as_who: &TestAgent, knows_portraits: bool) -> Self {
        let conn = PeerConnection::connect(to.addr().into(), &as_who.agent.shared.identity, Arc::new(|_| true)).await.unwrap();
        let mut hello = as_who.agent.shared.hello(purposes::LINK);
        hello.caps.retain(|c| knows_portraits || c != caps::PORTRAIT);
        conn.send(FrameType::Hello, &hello).await.unwrap();
        conn.expect(LIMIT, &[FrameType::Hello]).await.unwrap();
        conn.expect(LIMIT, &[FrameType::ChatSync]).await.unwrap();
        Self(conn)
    }

    /// Lo que mandó el otro hasta ahora, sabiendo que sigue ahí.
    async fn heard(&self) -> Vec<Frame> {
        self.0.send(FrameType::Ping, &Ping::default()).await.unwrap();
        let mut heard = Vec::new();
        loop {
            let frame = self.0.read(LIMIT).await.unwrap();
            if frame.kind == FrameType::Pong {
                return heard;
            }
            heard.push(frame);
        }
    }

    async fn claims(&self, hash: &str) {
        self.0.send(FrameType::PortraitIs, &PortraitIs { hash: Some(hash.into()) }).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn una_version_vieja_no_se_entera() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    put(&a, RED);
    pair(&a, &b).await;
    linked(&a, &b).await;
    b.stop().await;
    until("se nota que se fue", || !a.agent.links.is_linked(b.id())).await;
    let old = Hand::link(&a, &b, false).await;
    put(&a, BLUE);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(old.heard().await.is_empty(), "una trama que no conoce le cerraría el enlace");
}

#[tokio::test(flavor = "multi_thread")]
async fn una_foto_falsa_no_se_guarda_ni_corta_el_enlace() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&a, &b).await;
    linked(&a, &b).await;
    b.stop().await;
    until("se nota que se fue", || !a.agent.links.is_linked(b.id())).await;
    let hand = Hand::link(&a, &b, true).await;
    let asked = |frames: Vec<Frame>| {
        let asks = frames.into_iter().filter(|f| f.kind == FrameType::PortraitAsk);
        asks.map(|f| f.parse::<PortraitAsk>().unwrap().hash).collect::<Vec<_>>()
    };
    let program = b"MZ no soy una foto";
    // Sin haberla pedido, con un nombre que no es una huella, con otra huella y con la suya pero sin ser una imagen.
    hand.0.send_bytes(FrameType::Portrait, program).await.unwrap();
    hand.claims("../../identity.bin").await;
    assert!(asked(hand.heard().await).is_empty());
    hand.claims(&hash_of(b"otra cosa")).await;
    hand.0.send_bytes(FrameType::Portrait, program).await.unwrap();
    hand.claims(&hash_of(program)).await;
    hand.0.send_bytes(FrameType::Portrait, program).await.unwrap();
    assert_eq!(asked(hand.heard().await), [hash_of(b"otra cosa"), hash_of(program)]);
    assert_eq!(known(&a, &b), None);
    assert!(!a.agent.shared.portraits.has(&hash_of(program)));
    // Y no puede pedir lo que no es una foto de perfil.
    hand.0.send(FrameType::PortraitAsk, &PortraitAsk { hash: "../identity".into() }).await.unwrap();
    assert!(hand.heard().await.is_empty());
}
