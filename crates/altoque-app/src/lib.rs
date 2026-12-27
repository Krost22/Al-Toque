//! Al Toque, versión personal: el núcleo con una cara. Casi todo lo que se ve son páginas (`ui/app`); aquí está lo que esas
//! páginas pueden pedir y lo que solo puede hacer el programa: la bandeja, el menú del clic derecho, el portapapeles.

mod app;
mod cli;
mod commands;
mod copying;
mod installing;
mod rehearsal;
mod system;
mod tray;
mod windows;

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use altoque_core::discovery::network;
use altoque_core::ipc::Request;
use altoque_core::paths::AppPaths;
use altoque_core::storage::folders;
use altoque_core::{Agent, AgentOptions};
use altoque_session::pages;
use tauri::{Manager, RunEvent};

use crate::app::App;
use crate::cli::Action;

/// Cuánto se espera a que termine la copia anterior al reiniciar.
const HANDOVER: Duration = Duration::from_secs(10);

pub fn main() -> ExitCode {
    ExitCode::from(start())
}

/// La entrada cuando la app va en su propia biblioteca: así son los paquetes de Linux (ver `altoque-launcher`).
#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
pub extern "C" fn altoque_main() -> std::ffi::c_int {
    start().into()
}

/// Hace lo que se pida por la línea de comandos. Devuelve el código de salida.
fn start() -> u8 {
    let just_updated = installing::answer_installer();
    let arguments: Vec<_> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    match cli::parse(&arguments) {
        Action::Run { background, restart } => run(background, restart, just_updated),
        other => cli::execute(other),
    }
}

fn run(background: bool, restart: bool, just_updated: bool) -> u8 {
    let Some(_instance) = system::Instance::acquire(if restart { HANDOVER } else { Duration::ZERO }) else {
        // Ya está abierta: que se muestre.
        if !background {
            cli::deliver(&Request::new("show"), false);
        }
        return 0;
    };
    if installing::finish_pending(just_updated, if background { vec!["--background"] } else { vec![] }) {
        return 0;
    }
    if !system::ensure_webview() {
        return 1;
    }
    let agent = match open_agent() {
        Ok(agent) => agent,
        Err(error) => {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("Al Toque")
                .set_description(could_not_open(&error))
                .show();
            return 1;
        }
    };
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.on_web_content_process_terminate(|webview| {
        if let Some(app) = webview.try_state::<Arc<App>>() {
            app.recover(webview.label(), system::Fallen::Page);
        }
    });
    let built = builder
        .register_asynchronous_uri_scheme_protocol(windows::SCHEME, |context, request, responder| {
            let session = context.app_handle().try_state::<Arc<App>>().map(|app| app.session.clone());
            tauri::async_runtime::spawn(async move { responder.respond(pages::serve(session, request).await) });
        })
        .invoke_handler(commands::handle)
        .on_window_event(|window, event| {
            if let Some(app) = window.try_state::<Arc<App>>() {
                app.on_window_event(window, event);
            }
        })
        .setup(move |tauri| {
            let app = App::new(tauri.handle().clone(), agent);
            tauri.manage(app.clone());
            app.start(background);
            Ok(())
        })
        .build(tauri::generate_context!());
    let running = match built {
        Ok(running) => running,
        Err(error) => {
            altoque_core::log::write(format!("La interfaz no arrancó: {error}"));
            return 1;
        }
    };
    running.run(|handle, event| match event {
        // Sin ventanas abiertas se sigue recibiendo: solo se cierra desde «Salir».
        RunEvent::ExitRequested { api, code: None, .. } => api.prevent_exit(),
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => handle.state::<Arc<App>>().show_panel(""),
        _ => {
            let _ = handle;
        }
    });
    0
}

fn could_not_open(error: &std::io::Error) -> String {
    if system::language().is_none_or(|l| l.starts_with("es")) {
        format!(
            "No se pudo abrir Al Toque.\n\n{error}\n\nTus datos siguen ahí. Espera un momento y prueba otra vez; si sigue igual, reinicia el equipo."
        )
    } else {
        format!(
            "Al Toque couldn't open.\n\n{error}\n\nYour data is still there. Wait a moment and try again; if it keeps happening, restart the device."
        )
    }
}

fn open_agent() -> std::io::Result<Arc<Agent>> {
    if rehearsal::is_on() {
        network::stay_here();
    }
    let paths = AppPaths::resolve()?;
    if system::is_isolated() {
        folders::set_downloads(paths.config_dir.join("descargas"));
    }
    let mut options = AgentOptions::new(paths);
    if let Some(port) = rehearsal::port() {
        options.discovery_port = Some(port);
    }
    if !network::is_only_here() {
        options.is_public_network = Some(Arc::new(system::is_public_network));
    }
    tauri::async_runtime::block_on(async { Agent::new(options) })
}
