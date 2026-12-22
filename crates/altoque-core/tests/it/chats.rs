//! Conversaciones guardadas y sincronizadas entre dos equipos.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use altoque_core::Bus;
use altoque_core::chat::{ChatKind, ChatMessage, ChatStore};
use altoque_core::discovery::Presence;
use altoque_core::paths::AppPaths;
use altoque_core::protocol::messages::ChatWire;
use altoque_core::security::{FilePermissions, keys, random_bytes};
use altoque_core::transfer::TransferState;
use tempfile::tempdir;

use crate::comun::*;

fn new_id() -> String {
    keys::device_id(&random_bytes::<91>())
}

fn open(dir: &Path, me: &str) -> ChatStore {
    ChatStore::load(&AppPaths::create(dir, false).unwrap(), &FilePermissions, me, Bus::default()).unwrap()
}

fn wire(seq: i64, text: &str) -> ChatWire {
    ChatWire { id: hex::encode(random_bytes::<16>()), seq, time: chrono::Utc::now(), text: text.into() }
}

fn texts(messages: &[ChatMessage]) -> Vec<&str> {
    messages.iter().map(|m| m.text.as_deref().unwrap_or_default()).collect()
}

fn numbers(messages: &[ChatMessage]) -> Vec<i64> {
    messages.iter().map(|m| m.seq).collect()
}

#[test]
fn la_conversacion_sobrevive_al_reinicio_y_va_cifrada() {
    let (dir, me, peer) = (tempdir().unwrap(), new_id(), new_id());
    let store = open(dir.path(), &me);
    store.add_own(&peer, "hola, ¿me pasas el informe?").unwrap();
    assert!(store.add_remote(&peer, wire(1, "ahí va")).unwrap());
    let reopened = open(dir.path(), &me);
    assert_eq!(texts(&reopened.messages(&peer)), ["hola, ¿me pasas el informe?", "ahí va"]);
    assert_eq!(reopened.their_up_to(&peer), 1);
    // El número de orden sigue donde iba.
    assert_eq!(reopened.add_own(&peer, "gracias").unwrap().seq, 2);
    let raw = std::fs::read_to_string(dir.path().join(format!("chats/{peer}.log"))).unwrap();
    assert!(!raw.contains("informe"));
    assert!(reopened.add_own(&peer, " \u{7} \n").is_none(), "un mensaje vacío no se guarda");
}

#[test]
fn los_mensajes_no_se_duplican() {
    let (dir, peer) = (tempdir().unwrap(), new_id());
    let store = open(dir.path(), &new_id());
    let (first, second) = (wire(1, "uno"), wire(2, "dos"));
    assert!(store.add_remote(&peer, second).unwrap());
    assert_eq!(store.their_up_to(&peer), 0, "falta el 1");
    assert!(store.add_remote(&peer, first.clone()).unwrap());
    assert_eq!(store.their_up_to(&peer), 2);
    // Reenvíos tras una reconexión: mismo id o mismo número.
    assert!(!store.add_remote(&peer, first).unwrap());
    assert!(!store.add_remote(&peer, wire(2, "dos (otra vez)")).unwrap());
    assert_eq!((store.messages(&peer).len(), store.unread(&peer), store.total_unread()), (2, 2, 2));
    store.mark_read(&peer);
    assert_eq!(store.unread(&peer), 0);
    for bad in [ChatWire { id: "X".into(), ..wire(3, "a") }, wire(0, "a"), wire(3, "  "), wire(i64::MAX, "a")] {
        assert!(store.add_remote(&peer, bad).is_err());
    }
}

#[test]
fn un_reloj_adelantado_no_desordena_la_conversacion() {
    let (dir, peer) = (tempdir().unwrap(), new_id());
    let store = open(dir.path(), &new_id());
    store.add_own(&peer, "¿vienes?").unwrap();
    let ahead = ChatWire { time: chrono::Utc::now() + chrono::TimeDelta::minutes(3), ..wire(1, "voy") };
    assert!(store.add_remote(&peer, ahead).unwrap());
    store.add_own(&peer, "dale").unwrap();
    assert_eq!(texts(&store.messages(&peer)), ["¿vienes?", "voy", "dale"]);
}

#[test]
fn borrar_la_conversacion_no_la_deja_volver() {
    let (dir, me, peer) = (tempdir().unwrap(), new_id(), new_id());
    let store = open(dir.path(), &me);
    store.add_remote(&peer, wire(1, "viejo")).unwrap();
    store.add_own(&peer, "mío").unwrap();
    store.clear(&peer);
    assert!(store.messages(&peer).is_empty());
    let reopened = open(dir.path(), &me);
    assert!(reopened.messages(&peer).is_empty());
    // Si el compañero vuelve a mandar lo viejo, no reaparece; y mi numeración sigue.
    assert!(!reopened.add_remote(&peer, wire(1, "viejo")).unwrap());
    assert_eq!(reopened.add_own(&peer, "nuevo").unwrap().seq, 2);
}

#[test]
fn una_linea_rota_se_salta() {
    let (dir, me, peer) = (tempdir().unwrap(), new_id(), new_id());
    open(dir.path(), &me).add_own(&peer, "antes del corte").unwrap();
    let path = dir.path().join(format!("chats/{peer}.log"));
    std::fs::File::options().append(true).open(path).unwrap().write_all(b"dGVzdA==AAAA\n\xff\xfe\n").unwrap();
    assert_eq!(texts(&open(dir.path(), &me).messages(&peer)), ["antes del corte"]);
}

#[test]
fn si_pierdo_mi_registro_sigo_despues_de_lo_que_el_tiene() {
    let (dir, me, peer) = (tempdir().unwrap(), new_id(), new_id());
    let store = open(dir.path(), &me);
    // Se borró la carpeta: escribo "hola" con el número 1, pero él ya tiene mis mensajes hasta el 7.
    assert_eq!(store.add_own(&peer, "hola").unwrap().seq, 1);
    store.catch_up(&peer, 7).unwrap();
    assert_eq!(numbers(&store.own_after(&peer, 7)), [8]);
    assert_eq!(store.add_own(&peer, "¿sigues?").unwrap().seq, 9);
    let reopened = open(dir.path(), &me);
    assert_eq!(numbers(&reopened.own_after(&peer, 7)), [8, 9]);
    assert!(reopened.messages(&peer).iter().all(|m| !m.delivered));
    // Con la numeración al día no cambia nada.
    reopened.catch_up(&peer, 9).unwrap();
    assert_eq!(reopened.add_own(&peer, "listo").unwrap().seq, 10);
    assert!(reopened.catch_up(&peer, -1).is_err());
}

#[test]
fn tras_reinstalar_la_conversacion_vieja_se_une_a_la_nueva() {
    let (dir, me, before, after) = (tempdir().unwrap(), new_id(), new_id(), new_id());
    let store = open(dir.path(), &me);
    store.add_remote(&before, wire(1, "¿me mandas el plano?")).unwrap();
    store.add_own(&before, "ahí va").unwrap();
    store.add_own(&before, "¿llegó?").unwrap();
    store.mark_read(&before);
    store.merge(&before, &after);
    assert!(store.messages(&before).is_empty());
    assert_eq!(texts(&store.messages(&after)), ["¿me mandas el plano?", "ahí va", "¿llegó?"]);
    // La identidad nueva empieza su numeración de cero.
    assert!(store.add_remote(&after, wire(1, "reinstalé, ¿me reenvías?")).unwrap());
    assert_eq!(store.their_up_to(&after), 1);
    // Lo anterior no se le vuelve a mandar; lo nuevo, sí.
    assert!(store.own_after(&after, 0).is_empty());
    assert_eq!(store.add_own(&after, "claro").unwrap().seq, 1);
    assert_eq!(store.own_after(&after, 0).len(), 1);
    let reopened = open(dir.path(), &me);
    assert_eq!((reopened.messages(&after).len(), reopened.messages(&before).len()), (5, 0));
    assert!(!dir.path().join(format!("chats/{before}.log")).exists());
}

// ── Entre dos equipos ───────────────────────────────────────────────────────────

async fn linked(a: &TestAgent, b: &TestAgent) {
    until("quedan enlazados", || a.agent.links.is_linked(b.id()) && b.agent.links.is_linked(a.id())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn los_mensajes_llegan_en_los_dos_sentidos() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&a, &b).await;
    linked(&a, &b).await;
    let sent = a.agent.send_chat(b.id(), "¿Llegó?").unwrap();
    until("llega", || texts(&b.agent.chats.messages(a.id())) == ["¿Llegó?"]).await;
    until("se confirma", || a.agent.chats.messages(b.id()).iter().any(|m| m.id == sent.id && m.delivered)).await;
    b.agent.send_chat(a.id(), "¡Sí!").unwrap();
    until("vuelve la respuesta", || texts(&a.agent.chats.messages(b.id())) == ["¿Llegó?", "¡Sí!"]).await;
    assert_eq!(a.agent.chats.unread(b.id()), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn lo_escrito_con_el_otro_apagado_llega_cuando_vuelve() {
    let (mut a, mut b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&a, &b).await;
    linked(&a, &b).await;
    // Andrés apaga la PC; Laura escribe igual y también reinicia la suya.
    b.stop().await;
    a.agent.send_chat(b.id(), "uno").unwrap();
    a.agent.send_chat(b.id(), "dos").unwrap();
    a.restart(None).await;
    a.agent.send_chat(b.id(), "tres").unwrap();
    assert!(a.agent.chats.messages(b.id()).iter().all(|m| !m.delivered));
    b.restart(None).await;
    introduce(&a, &b);
    a.agent.links.kick(b.id());
    until("llegan los tres", || texts(&b.agent.chats.messages(a.id())) == ["uno", "dos", "tres"]).await;
    until("se confirman", || a.agent.chats.messages(b.id()).iter().all(|m| m.delivered)).await;
    // Otra reconexión no duplica nada.
    b.restart(None).await;
    introduce(&a, &b);
    a.agent.links.kick(b.id());
    linked(&a, &b).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(b.agent.chats.messages(a.id()).len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn un_solo_enlace_aunque_los_dos_marquen() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&a, &b).await;
    a.agent.links.kick(b.id());
    b.agent.links.kick(a.id());
    linked(&a, &b).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!((a.agent.links.count(), b.agent.links.count()), (1, 1));
    a.agent.send_chat(b.id(), "por un solo enlace").unwrap();
    b.agent.send_chat(a.id(), "de vuelta").unwrap();
    until("llegan los dos", || a.agent.chats.messages(b.id()).len() == 2 && b.agent.chats.messages(a.id()).len() == 2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn el_enlace_vuelve_si_el_companero_cambia_de_direccion() {
    let (a, mut b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&a, &b).await;
    linked(&a, &b).await;
    // Andrés cambia de red: vuelve con otra dirección (aquí, otro puerto).
    b.restart(Some(b.addr().port() + 7)).await;
    a.agent.send_chat(b.id(), "¿sigues ahí?").unwrap();
    until("se nota el corte", || !a.agent.links.is_linked(b.id())).await;
    introduce(&a, &b);
    a.agent.links.kick(b.id());
    until("llega", || !b.agent.chats.messages(a.id()).is_empty()).await;
    assert_eq!(texts(&b.agent.chats.messages(a.id())), ["¿sigues ahí?"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn quien_se_apaga_sin_despedirse_deja_de_verse() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&a, &b).await;
    linked(&a, &b).await;
    let online = || a.agent.shared.peers.find(b.id()).is_some_and(|p| p.presence == Presence::Online);
    assert!(online());
    // Sin descubrimiento no hay despedida: es como si se hubiera ido la luz.
    b.stop().await;
    until("se nota que ya no está", || !online()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn siguen_llegando_aunque_uno_pierda_sus_chats() {
    let (a, mut b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&a, &b).await;
    linked(&a, &b).await;
    b.agent.send_chat(a.id(), "uno").unwrap();
    b.agent.send_chat(a.id(), "dos").unwrap();
    until("llegan", || a.agent.chats.messages(b.id()).len() == 2).await;
    // Andrés borra su carpeta de chats y vuelve a escribir: su "tres" sale con el número 1.
    b.stop().await;
    std::fs::remove_dir_all(b.agent.shared.paths.chat_dir()).unwrap();
    b.restart(None).await;
    b.agent.send_chat(a.id(), "tres").unwrap();
    introduce(&a, &b);
    introduce(&b, &a);
    a.agent.links.kick(b.id());
    until("llega el tres", || a.agent.chats.messages(b.id()).len() == 3).await;
    until("se confirma", || b.agent.chats.messages(a.id()).iter().all(|m| m.delivered)).await;
    b.agent.send_chat(a.id(), "cuatro").unwrap();
    until("llega el cuatro", || a.agent.chats.messages(b.id()).len() == 4).await;
    assert_eq!(texts(&a.agent.chats.messages(b.id())), ["uno", "dos", "tres", "cuatro"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn dos_personas_mandan_el_mismo_nombre_a_la_vez() {
    let (laura, sofia, andres) = (TestAgent::new("Laura"), TestAgent::new("Sofía"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    pair(&sofia, &andres).await;
    // Mismo tamaño: terminan casi a la vez, también al renombrar el temporal a su nombre final.
    let (from_laura, from_sofia) = (laura.write("informe.pdf", 2_500_000), sofia.write("informe.pdf", 2_500_000));
    let first = laura.agent.begin_send(trusted(&andres), vec![from_laura.clone()], None);
    let second = sofia.agent.begin_send(trusted(&andres), vec![from_sofia.clone()], None);
    finished(&first).await;
    finished(&second).await;
    assert_eq!((first.state(), second.state()), (TransferState::Completed, TransferState::Completed));
    assert_eq!(andres.inbox_names(), ["informe (1).pdf", "informe.pdf"]);
    let read = |p: &Path| std::fs::read(p).unwrap();
    let mut received = [read(&andres.inbox().join("informe.pdf")), read(&andres.inbox().join("informe (1).pdf"))];
    let mut expected = [read(&from_laura), read(&from_sofia)];
    received.sort();
    expected.sort();
    assert!(received == expected, "uno pisó al otro");
}

#[tokio::test(flavor = "multi_thread")]
async fn los_archivos_quedan_en_los_dos_chats() {
    let (a, b) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&a, &b).await;
    let info = a.agent.begin_send(trusted(&b), vec![a.write("plano.pdf", 4000)], Some("el plano".into()));
    finished(&info).await;
    let done = |m: &ChatMessage| m.kind == ChatKind::Files && m.result.as_deref() == Some("ok");
    until("queda en el chat de Andrés", || b.agent.chats.messages(a.id()).iter().any(done)).await;
    until("queda en el chat de Laura", || a.agent.chats.messages(b.id()).iter().any(done)).await;
    let (sent, received) = (a.agent.chats.messages(b.id()), b.agent.chats.messages(a.id()));
    assert_eq!((sent.len(), received.len()), (1, 1));
    assert_eq!(sent[0].files.as_ref().unwrap()[0].name, "plano.pdf");
    assert_eq!((received[0].text.as_deref(), received[0].author.as_str()), (Some("el plano"), a.id()));
    assert!(Path::new(received[0].files.as_ref().unwrap()[0].path.as_ref().unwrap()).is_file());

    // Una carpeta es una sola cosa para quien la envía; quien la recibe tiene sus archivos a mano.
    a.write("Fotos/dos.jpg", 100);
    let folder = a.write("Fotos/uno.jpg", 100).parent().unwrap().to_path_buf();
    finished(&a.agent.begin_send(trusted(&b), vec![folder], None)).await;
    let last = |t: &TestAgent, peer: &str| t.agent.chats.messages(peer).into_iter().filter(done).nth(1);
    until("la carpeta queda en los dos", || last(&a, b.id()).is_some() && last(&b, a.id()).is_some()).await;
    let names = |m: Option<ChatMessage>| m.unwrap().files.unwrap().into_iter().map(|f| (f.name, f.folder)).collect::<Vec<_>>();
    assert_eq!(names(last(&a, b.id())), [("Fotos".to_owned(), true)]);
    assert_eq!(names(last(&b, a.id())), [("dos.jpg".to_owned(), false), ("uno.jpg".to_owned(), false)]);
}
