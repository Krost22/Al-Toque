//! Lo que las páginas pueden pedir y solo existe en el escritorio. Lo demás lo hace la sesión.

use std::sync::Arc;

use altoque_core::codes;
use altoque_session::commands::{self, Result, apart, failure};
use altoque_session::routes;
use rfd::AsyncFileDialog;
use serde_json::Value;
use tauri::ipc::{Invoke, InvokeBody, InvokeError};
use tauri::{Manager, Wry};

use crate::app::App;
use crate::system;

pub fn handle(invoke: Invoke<Wry>) -> bool {
    let Invoke { message, resolver, .. } = invoke;
    let webview = message.webview();
    let (name, given) = (message.command().to_owned(), message.payload().clone());
    resolver.respond_async(async move {
        let given = if let InvokeBody::Json(given) = given { given } else { Value::Null };
        let app = webview.try_state::<Arc<App>>().map(|app| app.inner().clone());
        let app = app.ok_or_else(|| InvokeError::from(failure("starting")))?;
        serve(&app, webview.label(), &name, given).await.map_err(InvokeError::from)
    });
    true
}

/// Hace lo que pide la página de la ventana `page`.
#[allow(clippy::unit_arg)] // Cada pedido en su línea, devuelva algo o no.
async fn serve(app: &Arc<App>, page: &str, name: &str, given: Value) -> Result<Value> {
    let done = routes!(name, given.clone();
        // La página ya se dibujó: su ventana puede aparecer.
        ready() => Ok(app.page_ready(page)),
        fit(height: f64) => Ok(app.fit_corner(height)),
        reset_panel() => Ok(app.reset_panel()),
        close_window() => Ok(app.close_window(page)),
        // Lleva un rato sin que nadie la use, o vuelve a usarse.
        attended(on: bool) => Ok(app.attended(page, on)),
        // El panel escondido no tiene nada a medias: se puede soltar, y volverá en esa página.
        let_go(route: String) => Ok(app.release_panel(route)),
        pin(peer: String) => Ok(app.pin(&peer)),
        unpin(peer: String) => Ok(app.unpin(&peer)),
        collapse(peer: String, on: bool) => Ok(app.collapse_chat(&peer, on)),
        view_photo(peer: String, path: String) => Ok(app.open_viewer(&format!("/{peer}/{path}"))),
        save_photo(peer: String, message: String, index: usize) => save_photo(app, page, &peer, &message, index).await,
        send_copied(peer: String) => Ok(app.send_copied(&peer)),
        // De «¿lo envío?» a «¿a quién?».
        pick_copied() => Ok(app.show_copied("pick")),
        paste(peer: String) => paste(app, peer).await,
        allow_firewall() => allow_firewall(app).await,
        // Recibir en esta red pública hasta cerrar la app.
        allow_network() => Ok(allow_network(app)),
        quit() => Ok(app.quit()),
    );
    match done {
        Some(done) => done,
        None => commands::invoke(app, page, name, given).await,
    }
}

impl App {
    /// Un diálogo del sistema delante de la ventana que lo pide.
    pub fn dialog(&self, page: &str) -> AsyncFileDialog {
        let dialog = AsyncFileDialog::new();
        match self.handle.get_webview_window(page) {
            Some(window) => dialog.set_parent(&window),
            None => dialog,
        }
    }
}

async fn paste(app: &Arc<App>, peer: String) -> Result<bool> {
    let app = app.clone();
    apart(move || app.paste_into(&peer)).await
}

fn allow_network(app: &Arc<App>) {
    app.agent.allow_public_network();
    app.open_public_firewall();
}

async fn allow_firewall(app: &App) -> Result<bool> {
    let settings = app.settings();
    apart(move || system::request_firewall(settings.port(), settings.allow_public_networks)).await
}

/// Guarda una copia de una foto donde la persona elija.
async fn save_photo(app: &App, page: &str, peer: &str, message: &str, index: usize) -> Result {
    let path = app.chat_file(peer, message, index).filter(|p| p.is_file()).ok_or_else(|| failure(codes::GONE))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if let Some(target) = app.dialog(page).set_file_name(name).save_file().await {
        tokio::fs::copy(path, target.path()).await?;
    }
    Ok(())
}
