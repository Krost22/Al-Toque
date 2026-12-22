//! Las versiones nuevas.

use std::sync::Arc;

use parking_lot::Mutex;
use serde::Serialize;

use crate::app::App;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateView {
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
}

#[derive(Default)]
pub struct Updates(Mutex<UpdateView>);

impl Updates {
    pub fn start(&self, _app: &Arc<App>) {}
    pub fn check(&self, _app: &Arc<App>, _asked: bool) {}
    pub fn hub_changed(&self, _app: &Arc<App>) {}
    pub fn install(&self, _app: &Arc<App>) {}
    pub fn install_on_exit(&self, _app: &Arc<App>) {}
    pub fn ready_version(&self) -> Option<String> {
        self.0.lock().version.clone()
    }
    pub fn view(&self) -> UpdateView {
        self.0.lock().clone()
    }
}
