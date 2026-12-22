//! Al Toque, versión personal: el núcleo con una cara. Casi todo lo que se ve son páginas (`ui/app`); aquí está lo que esas
//! páginas pueden pedir y lo que solo puede hacer el programa: la bandeja, el menú del clic derecho, el portapapeles.

mod app;
mod cli;
mod commands;
mod copying;
mod corner;
mod pages;
mod people;
mod rehearsal;
mod sending;
mod state;
mod system;
mod tray;
mod updates;
mod windows;

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use altoque_core::discovery::network;
use altoque_core::ipc::Request;
use altoque_core::paths::AppPaths;
use altoque_core::storage::folders;
use altoque_core::{Agent, AgentOptions};
use tauri::{Manager, RunEvent};

use crate::app::App;
use crate::cli::Action;

/// Cuánto se espera a que termine la copia anterior al reiniciar.
const HANDOVER: Duration = Duration::from_secs(10);

pub fn main() -> ExitCode {
    let just_updated = updates::answer_installer();
    let arguments: Vec<_> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    match cli::parse(&arguments) {
        Action::Run { background, restart } => run(background, restart, just_updated),
        other => ExitCode::from(cli::execute(other)),
    }
}

fn run(background: bool, restart: bool, just_updated: bool) -> ExitCode {
    let Some(_instance) = system::Instance::acquire(if restart { HANDOVER } else { Duration::ZERO }) else {
        // Ya está abierta: que se muestre.
        if !background {
            cli::deliver(&Request::new("show"), false);
        }
        return ExitCode::SUCCESS;
    };
    if updates::finish_pending(just_updated, if background { vec!["--background"] } else { vec![] }) {
        return ExitCode::SUCCESS;
    }
    if !system::ensure_webview() {
        return ExitCode::FAILURE;
    }
    let agent = match open_agent() {
        Ok(agent) => agent,
        Err(error) => {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("Al Toque")
                .set_description(format!("No se pudo abrir Al Toque.\n\n{error}"))
                .show();
            return ExitCode::FAILURE;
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
        .register_asynchronous_uri_scheme_protocol(pages::SCHEME, |context, request, responder| {
            let app = context.app_handle().try_state::<Arc<App>>().map(|app| app.inner().clone());
            tauri::async_runtime::spawn(async move { responder.respond(pages::serve(app, request).await) });
        })
        .manage(commands::Found::default())
        .invoke_handler(tauri::generate_handler![
            commands::allow_firewall,
            commands::allow_network,
            commands::answer_merge,
            commands::answer_offer,
            commands::answer_pairing,
            commands::cancel,
            commands::change_contact,
            commands::change_settings,
            commands::check_update,
            commands::choose,
            commands::choose_offer_folder,
            commands::choose_receive_folder,
            commands::clear_chat,
            commands::clear_history,
            commands::close_window,
            commands::collapse,
            commands::dismiss,
            commands::find,
            commands::fit,
            commands::forget_contact,
            commands::forget_transfer,
            commands::history,
            commands::hub_join,
            commands::hub_leave,
            commands::install_update,
            commands::is_busy,
            commands::messages,
            commands::open_chat_file,
            commands::open_hub_page,
            commands::open_link,
            commands::open_receive_folder,
            commands::open_received,
            commands::pair,
            commands::pairing_window,
            commands::paste,
            commands::photos,
            commands::pick_copied,
            commands::pin,
            commands::quit,
            commands::read,
            commands::ready,
            commands::remove_group,
            commands::reset_identity,
            commands::reset_panel,
            commands::retry,
            commands::retry_recent,
            commands::reveal_recent,
            commands::save_group,
            commands::save_photo,
            commands::say,
            commands::send,
            commands::send_copied,
            commands::send_to_found,
            commands::set_mode,
            commands::set_pending,
            commands::show_panel,
            commands::store_download,
            commands::store_items,
            commands::unpin,
            commands::update_seen,
            commands::view_photo,
            commands::watch,
        ])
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
            return ExitCode::FAILURE;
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
    ExitCode::SUCCESS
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
