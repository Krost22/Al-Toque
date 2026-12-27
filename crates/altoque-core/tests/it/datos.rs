//! Los datos guardados no se pierden: ni porque un archivo no se deje leer un momento, ni porque se dañe, ni porque el sistema no
//! abra los secretos.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use altoque_core::discovery::network;
use altoque_core::paths::AppPaths;
use altoque_core::secure_file;
use altoque_core::security::{DeviceIdentity, FilePermissions, SecretProtector, keys, random_bytes};
use altoque_core::storage::TrustedPeer;
use altoque_core::{Agent, AgentOptions};
use tempfile::{TempDir, tempdir};

fn open_with(dir: &Path, protector: Arc<dyn SecretProtector>) -> io::Result<Arc<Agent>> {
    network::stay_here();
    Agent::new(AgentOptions { protector, ipc: false, discovery_port: None, ..AgentOptions::new(AppPaths::create(dir, false)?) })
}

fn open(dir: &Path) -> io::Result<Arc<Agent>> {
    open_with(dir, Arc::new(FilePermissions))
}

/// Un equipo con nombre, un compañero y una conversación. Devuelve su código de equipo y el del compañero.
fn furnish(agent: &Agent, name: &str) -> (String, String) {
    agent.update_settings(|s| s.alias = name.into());
    let friend = DeviceIdentity::generate();
    let peer = TrustedPeer {
        device_id: friend.device_id.clone(),
        public_key: friend.public_key,
        alias: "Laura".into(),
        local_name: None,
        os: None,
        avatar: None,
        portrait: None,
        paired_at: chrono::Utc::now(),
        auto_accept: true,
        favorite: false,
    };
    agent.shared.trust.add_or_replace(peer).unwrap();
    agent.chats.add_own(&friend.device_id, "¿me pasas el informe?").unwrap();
    (agent.shared.identity.device_id.clone(), friend.device_id)
}

/// Lo que se ve al abrir: quién es, cómo se llama y cuánto se dijo con quién.
type Seen = (String, String, Vec<(String, usize)>);

fn look(agent: &Agent) -> Seen {
    let friends = agent.shared.trust.all().into_iter().map(|p| (p.device_id.clone(), agent.chats.messages(&p.device_id).len()));
    (agent.shared.identity.device_id.clone(), agent.shared.settings.current().alias, friends.collect())
}

fn a_furnished_home() -> (TempDir, Seen) {
    let dir = tempdir().unwrap();
    let agent = open(dir.path()).unwrap();
    furnish(&agent, "Mi PC de siempre");
    let seen = look(&agent);
    assert_eq!((seen.1.as_str(), seen.2[0].1), ("Mi PC de siempre", 1));
    (dir, seen)
}

const PRECIOUS: [&str; 5] = ["identity.bin", "seal.key", "chat.key", "settings.json", "trust.json"];

/// Una forma de estropear un archivo.
type Ruin = (&'static str, fn(&Path));

#[tokio::test(flavor = "multi_thread")]
async fn lo_danado_o_borrado_vuelve_de_su_copia() {
    let (dir, usual) = a_furnished_home();
    let ruins: [Ruin; 5] = [
        ("vacío", |file| std::fs::write(file, []).unwrap()),
        ("ceros", |file| std::fs::write(file, vec![0; std::fs::metadata(file).unwrap().len() as usize]).unwrap()),
        ("cortado", |file| std::fs::write(file, &std::fs::read(file).unwrap()[..20]).unwrap()),
        ("basura", |file| std::fs::write(file, random_bytes::<300>()).unwrap()),
        ("borrado", |file| std::fs::remove_file(file).unwrap()),
    ];
    for name in PRECIOUS {
        for (how, ruin) in ruins {
            let file = dir.path().join(name);
            let before = std::fs::read(&file).unwrap();
            ruin(&file);
            let agent = open(dir.path()).unwrap();
            assert_eq!(look(&agent), usual, "{name} {how}");
            assert!(!agent.shared.trust.was_tampered && !agent.shared.settings.was_tampered);
            assert_eq!(std::fs::read(&file).unwrap(), before, "{name} {how}");
        }
    }
    // Todo junto: un disco que falló.
    PRECIOUS.iter().for_each(|name| std::fs::write(dir.path().join(name), "").unwrap());
    assert_eq!(look(&open(dir.path()).unwrap()), usual);
}

/// Lo que se cambia después también tiene copia, y lo que se borra a propósito no vuelve.
#[tokio::test(flavor = "multi_thread")]
async fn la_copia_va_al_dia() {
    let (dir, usual) = a_furnished_home();
    let (first, second) = (usual.2[0].0.clone(), {
        let agent = open(dir.path()).unwrap();
        furnish(&agent, "Otro nombre").1
    });
    std::fs::write(dir.path().join("trust.json"), "").unwrap();
    std::fs::write(dir.path().join("settings.json"), "").unwrap();
    let agent = open(dir.path()).unwrap();
    assert_eq!(agent.shared.settings.current().alias, "Otro nombre");
    assert!(agent.shared.trust.contains(&first) && agent.shared.trust.contains(&second));
    agent.shared.trust.remove(&first).unwrap();
    std::fs::remove_file(dir.path().join("trust.json")).unwrap();
    let agent = open(dir.path()).unwrap();
    assert!(!agent.shared.trust.contains(&first) && agent.shared.trust.contains(&second));

    let file = dir.path().join("algo.json");
    secure_file::save(&file, b"uno").unwrap();
    secure_file::remove(&file).unwrap();
    secure_file::remove(&file).unwrap();
    let read = |raw: &[u8]| Some(raw.to_vec());
    assert_eq!(secure_file::load(&file, read).unwrap(), secure_file::Stored::Missing);
}

/// Con el archivo y su copia cambiados por fuera, la lista se descarta por seguridad, pero queda a un lado.
#[tokio::test(flavor = "multi_thread")]
async fn lo_que_se_descarta_no_se_borra() {
    let (dir, usual) = a_furnished_home();
    for file in ["trust.json", "backup/trust.json"].map(|name| dir.path().join(name)) {
        let raw = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, raw.replace("Laura", "Mallory")).unwrap();
    }
    let agent = open(dir.path()).unwrap();
    assert!(agent.shared.trust.was_tampered && agent.shared.trust.all().is_empty());
    assert_eq!((look(&agent).0, look(&agent).1), (usual.0, usual.1));
    assert!(std::fs::read_to_string(dir.path().join("trust.json.damaged")).unwrap().contains("Mallory"));
}

/// Otro programa tiene ocupado un archivo.
fn hold(file: &Path) -> impl Sized + use<> {
    #[cfg(windows)]
    return std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::File::options().read(true), 0).open(file).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        struct Held(std::path::PathBuf);
        impl Drop for Held {
            fn drop(&mut self) {
                std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o600)).unwrap();
            }
        }
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o000)).unwrap();
        Held(file.to_owned())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_un_archivo_ocupado_se_le_espera() {
    let (dir, usual) = a_furnished_home();
    let chat = format!("chats/{}.log", usual.2[0].0);
    for name in PRECIOUS.into_iter().chain([chat.as_str()]) {
        let held = hold(&dir.path().join(name));
        let free = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            drop(held);
        });
        assert_eq!(look(&open(dir.path()).unwrap()), usual, "{name}");
        free.join().unwrap();
    }
}

/// Si no se libera, es mejor no abrir que empezar de cero encima.
#[tokio::test(flavor = "multi_thread")]
async fn lo_que_no_se_deja_leer_no_se_pisa() {
    let (dir, usual) = a_furnished_home();
    let file = dir.path().join("settings.json");
    let held = hold(&file);
    if std::fs::read(&file).is_ok() {
        // Quien administra el equipo lo lee todo.
        return;
    }
    let error = open(dir.path()).err().expect("no se abre").to_string();
    assert!(error.contains("settings.json"), "{error}");
    drop(held);
    assert_eq!(look(&open(dir.path()).unwrap()), usual);
}

/// Como Windows: solo abre lo que guardó la misma cuenta, y a veces tarda un momento en poder.
struct Account {
    name: &'static [u8],
    failures: AtomicU32,
}

impl Account {
    fn new(name: &'static [u8], failures: u32) -> Arc<Self> {
        Arc::new(Self { name, failures: failures.into() })
    }
}

impl SecretProtector for Account {
    fn protect(&self, plain: &[u8]) -> io::Result<Vec<u8>> {
        Ok([self.name, plain].concat())
    }

    fn unprotect(&self, data: &[u8]) -> Option<Vec<u8>> {
        if self.failures.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_ok() {
            return None;
        }
        data.strip_prefix(self.name).map(<[u8]>::to_vec)
    }
}

/// La misma carpeta portable en dos computadoras, o la contraseña de Windows restablecida.
#[tokio::test(flavor = "multi_thread")]
async fn cada_cuenta_abre_lo_suyo_y_ninguna_pisa_a_la_otra() {
    let dir = tempdir().unwrap();
    let open_as = |name| open_with(dir.path(), Account::new(name, 0)).unwrap();
    let home = open_as(b"casa");
    furnish(&home, "PC de casa");
    let at_home = look(&home);

    let office = open_as(b"oficina");
    assert_ne!(look(&office).0, at_home.0);
    assert!(look(&office).2.is_empty());
    assert!(office.shared.settings.current().started_apart, "hay que decírselo a la persona");
    furnish(&office, "PC de la oficina");
    office.update_settings(|s| s.started_apart = false);
    let at_office = look(&office);

    for _ in 0..2 {
        let home = open_as(b"casa");
        assert_eq!(look(&home), at_home);
        assert!(!home.shared.settings.current().started_apart);
        let office = open_as(b"oficina");
        assert_eq!(look(&office), at_office);
        assert!(!office.shared.settings.current().started_apart);
    }
    // Una tercera también empieza aparte.
    assert!(look(&open_as(b"otra")).2.is_empty());
    assert_eq!(look(&open_as(b"casa")), at_home);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_los_secretos_se_les_da_un_momento() {
    let dir = tempdir().unwrap();
    let agent = open_with(dir.path(), Account::new(b"casa", 0)).unwrap();
    furnish(&agent, "PC de casa");
    let usual = look(&agent);
    // El archivo y su copia, dos veces seguidas.
    let agent = open_with(dir.path(), Account::new(b"casa", 4)).unwrap();
    assert_eq!(look(&agent), usual);
    assert!(!agent.shared.settings.current().started_apart);
    assert!(!dir.path().join("profile-2").exists());
}

/// Un apagón deja a medias el último renglón del chat (el que dice hasta dónde se leyó): lo que se escriba después no se puede
/// perder con él.
#[tokio::test(flavor = "multi_thread")]
async fn tras_un_apagon_a_media_escritura_no_se_pierde_lo_siguiente() {
    let (dir, usual) = a_furnished_home();
    let friend = usual.2[0].0.clone();
    assert!(keys::is_valid_device_id(&friend));
    open(dir.path()).unwrap().chats.add_own(&friend, "antes").unwrap();
    let log = dir.path().join(format!("chats/{friend}.log"));
    let raw = std::fs::read(&log).unwrap();
    std::fs::write(&log, &raw[..raw.len() - 20]).unwrap();
    open(dir.path()).unwrap().chats.add_own(&friend, "después").unwrap();
    let texts: Vec<_> = open(dir.path()).unwrap().chats.messages(&friend).into_iter().filter_map(|m| m.text).collect();
    assert_eq!(texts, ["¿me pasas el informe?", "antes", "después"]);
}
