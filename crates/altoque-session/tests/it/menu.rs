//! El menú del clic derecho: Windows abre el programa una vez por cada archivo elegido.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use altoque_core::ipc::Request;
use altoque_session::Topic;

use crate::Home;
use crate::comun::until;

impl Home {
    fn photos(&self, count: usize) -> Vec<PathBuf> {
        let photo = |i| {
            let path = self.dir.path().join(format!("foto {i:03}.jpg"));
            std::fs::write(&path, "x").unwrap();
            path
        };
        (0..count).map(photo).collect()
    }

    /// Lo que hace una copia del programa por cada archivo.
    fn ask(&self, photo: &Path, code: bool) {
        let request = Request { paths: Some(vec![photo.to_owned()]), pick: !code, code, ..Request::new("send") };
        assert!(self.session.agent.ask(request).ok);
    }

    fn waiting(&self) -> BTreeSet<PathBuf> {
        self.session.waiting_paths().into_iter().collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn una_seleccion_grande_llega_entera_por_despacio_que_venga() {
    let home = Home::new();
    let photos = home.photos(45);
    for (i, photo) in photos.iter().enumerate() {
        home.ask(photo, false);
        // Como un equipo ocupado: a tirones, y más de tres segundos en total.
        tokio::time::sleep(Duration::from_millis(if i % 10 == 9 { 500 } else { 90 })).await;
    }
    let all: BTreeSet<_> = photos.into_iter().collect();
    until("están todas", || home.waiting() == all).await;
    until("se midieron", || home.read(Topic::Pending)["files"] == 45).await;
    assert_eq!(home.read(Topic::Pending)["items"], 45);
    // Se vio algo antes de que terminaran de llegar.
    let shown = home.seen.shown.lock().clone();
    assert!((2..=6).contains(&shown.len()) && shown.iter().all(|route| route == "/"), "{shown:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn otra_seleccion_reemplaza_a_la_anterior() {
    let home = Home::new();
    let photos = home.photos(3);
    home.ask(&photos[0], false);
    until("la primera", || home.waiting() == BTreeSet::from([photos[0].clone()])).await;
    // Lo que tarda como mínimo una persona en volver al explorador y elegir otra cosa.
    tokio::time::sleep(Duration::from_millis(1600)).await;
    home.ask(&photos[1], false);
    until("la segunda", || home.waiting() == BTreeSet::from([photos[1].clone()])).await;
    // «Conectar por código» es otra cosa, aunque sea enseguida.
    home.ask(&photos[2], true);
    until("la tercera", || home.waiting() == BTreeSet::from([photos[2].clone()])).await;
    assert_eq!(*home.seen.shown.lock(), ["/", "/", "/conectar"]);
}
