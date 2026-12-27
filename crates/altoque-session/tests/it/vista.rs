//! Lo que ven las páginas no espera al disco.

use std::path::Path;
use std::time::Duration;

use altoque_core::storage::HistoryEntry;
use altoque_session::Topic;
use serde_json::Value;

use crate::Home;
use crate::comun::until;

fn received(file: &Path) -> HistoryEntry {
    HistoryEntry {
        time: chrono::Utc::now(),
        direction: "received".into(),
        peer_id: String::new(),
        peer_name: "Laura".into(),
        file_count: 1,
        total_bytes: 1,
        sample_names: vec![file.file_name().unwrap().to_string_lossy().into_owned()],
        result: "ok".into(),
        folder: file.parent().map(|p| p.to_string_lossy().into_owned()),
        first_file: Some(file.to_string_lossy().into_owned()),
        ..HistoryEntry::default()
    }
}

fn can_open(home: &Home) -> Vec<(String, bool)> {
    let one = |e: &Value| (e["names"][0].as_str().unwrap().to_owned(), e["canOpen"].as_bool().unwrap());
    let mut list: Vec<_> = home.read(Topic::Recent).as_array().unwrap().iter().map(one).collect();
    list.sort();
    list
}

#[tokio::test(flavor = "multi_thread")]
async fn lo_reciente_dice_que_sigue_en_su_lugar() {
    let home = Home::new();
    let file = |name: &str| home.dir.path().join(name);
    std::fs::write(file("a.pdf"), "x").unwrap();
    for path in [file("a.pdf"), file("b.pdf"), file("no/existe/c.pdf")] {
        home.session.agent.shared.history.add(received(&path));
    }
    let news = || home.seen.told.lock().iter().filter(|topics| topics.contains(&Topic::Recent)).count();
    let before = news();
    let expected = |list: [(&str, bool); 3]| list.map(|(name, there)| (name.to_owned(), there)).to_vec();
    // La primera respuesta no espera a nadie: una carpeta de red apagada puede tardar segundos en decir que no está.
    assert_eq!(can_open(&home), expected([("a.pdf", true), ("b.pdf", true), ("c.pdf", true)]));
    until("se sabe qué falta", || can_open(&home) == expected([("a.pdf", true), ("b.pdf", false), ("c.pdf", false)])).await;
    until("las páginas se enteran", || news() > before).await;
    // Lo que vuelve o se borra se nota la próxima vez que se mira.
    std::fs::rename(file("a.pdf"), file("b.pdf")).unwrap();
    until("cambió", || can_open(&home) == expected([("a.pdf", false), ("b.pdf", true), ("c.pdf", false)])).await;
    // Y sin cambios nadie avisa de nada.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let before = news();
    can_open(&home);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(news(), before);
}
