//! La sesión con un aparato de mentira: sin ventanas, se mira qué les contaría a las páginas.

#[allow(dead_code)]
#[path = "../../../altoque-core/tests/it/comun.rs"]
mod comun;
mod menu;
mod versiones;
mod vista;

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use altoque_core::security::FilePermissions;
use altoque_core::{Agent, AgentOptions, paths::AppPaths};
use altoque_session::updates::{Installer, Ready};
use altoque_session::{Host, Later, Pick, Session, Sound, Topic};
use parking_lot::Mutex;
use serde_json::Value;
use tempfile::TempDir;

/// Lo que vería la persona.
#[derive(Default)]
pub struct Seen {
    pub told: Mutex<Vec<BTreeSet<Topic>>>,
    pub shown: Mutex<Vec<String>>,
}

type NewInstaller = Box<dyn Fn() -> Box<dyn Installer> + Send + Sync>;

struct Nobody {
    seen: Arc<Seen>,
    installer: Option<NewInstaller>,
}

impl Host for Nobody {
    fn emit(&self, _event: &str, _value: Value) {}
    fn has_pages(&self) -> bool {
        false
    }
    fn is_panel_open(&self) -> bool {
        true
    }
    fn is_panel_focused(&self) -> bool {
        true
    }
    fn show_panel(&self, route: &str) {
        self.seen.shown.lock().push(route.into());
    }
    fn choose<'a>(&'a self, _page: &'a str, _title: &'a str, _what: Pick) -> Later<'a, Vec<PathBuf>> {
        Box::pin(async { Vec::new() })
    }
    fn choose_place<'a>(&'a self, _page: &'a str, _title: &'a str, _start: Option<PathBuf>) -> Later<'a, Option<PathBuf>> {
        Box::pin(async { None })
    }
    fn open(&self, _path: &Path) -> io::Result<()> {
        Ok(())
    }
    fn reveal(&self, _path: &Path) -> io::Result<()> {
        Ok(())
    }
    fn browse(&self, _url: &str) -> io::Result<()> {
        Ok(())
    }
    fn changed(&self, topics: &BTreeSet<Topic>) {
        self.seen.told.lock().push(topics.clone());
    }
    fn play(&self, _sound: Sound) {}
    fn language(&self) -> Option<String> {
        None
    }
    fn installer(&self) -> Option<Box<dyn Installer>> {
        self.installer.as_ref().map(|new| new())
    }
    fn install(&self, _ready: Box<dyn Ready>) {}
    fn restart(&self) {}
    fn quit(&self) {}
}

pub struct Home {
    pub session: Arc<Session>,
    pub seen: Arc<Seen>,
    pub dir: TempDir,
}

impl Home {
    fn new() -> Self {
        Self::with(None, |_| {})
    }

    fn with(installer: Option<NewInstaller>, before: impl FnOnce(&Agent)) -> Self {
        altoque_core::discovery::network::stay_here();
        let dir = tempfile::tempdir().unwrap();
        let options = AgentOptions {
            protector: Arc::new(FilePermissions),
            ipc: false,
            discovery_port: None,
            ..AgentOptions::new(AppPaths::create(dir.path().join("datos"), false).unwrap())
        };
        let agent = Agent::new(options).unwrap();
        before(&agent);
        let (session, seen) = (Session::new(agent), Arc::new(Seen::default()));
        session.start(Nobody { seen: seen.clone(), installer });
        Self { session, seen, dir }
    }

    pub fn read(&self, topic: Topic) -> Value {
        self.session.read(topic)
    }
}
