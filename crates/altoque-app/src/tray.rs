//! El ícono de la bandeja: siempre dice si se puede recibir, y desde ahí se abre y se cierra la app.

use std::sync::{Arc, OnceLock};

use altoque_core::storage::ReceiveMode;
use altoque_session::parse_mode;
use parking_lot::Mutex;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Wry};

use crate::app::App;
use crate::rehearsal;

#[derive(Default)]
pub struct Tray {
    icon: OnceLock<TrayIcon>,
    /// Lo que muestra ahora: solo se rehace si cambia.
    shown: Mutex<Option<Look>>,
}

#[derive(Debug, Clone, PartialEq)]
struct Look {
    spanish: bool,
    mode: ReceiveMode,
    paused: bool,
    unread: usize,
    until: Option<String>,
    copy: bool,
    update: Option<String>,
}

fn picture(look: &Look) -> Image<'static> {
    let bytes: &[u8] = match (look.paused, look.mode) {
        (true, _) | (_, ReceiveMode::Nobody) => include_bytes!("../icons/tray-paused.png"),
        (_, ReceiveMode::Everyone) => include_bytes!("../icons/tray-everyone.png"),
        _ => include_bytes!("../icons/tray.png"),
    };
    Image::from_bytes(bytes).expect("ícono incluido en el programa")
}

impl Tray {
    pub fn install(&self, app: &Arc<App>) {
        if rehearsal::is_on() {
            return;
        }
        let (clicks, choices) = (app.clone(), app.clone());
        let look = Look::of(app);
        let built = TrayIconBuilder::with_id("altoque")
            .icon(picture(&look))
            .show_menu_on_left_click(false)
            .on_tray_icon_event(move |_, event| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                    clicks.toggle_panel();
                }
            })
            .on_menu_event(move |_, event| choices.on_tray_choice(event.id().as_ref()))
            .build(&app.handle);
        match built {
            Ok(icon) => {
                let _ = self.icon.set(icon);
                self.refresh(app);
            }
            // Hay escritorios de Linux sin bandeja: la app se abre desde su acceso directo.
            Err(error) => altoque_core::log::write(format!("Sin ícono en la bandeja: {error}")),
        }
    }

    /// Si se puede volver a abrir el panel desde ahí. En un ensayo no se pone el ícono, pero se hace como si estuviera.
    pub fn is_there(&self) -> bool {
        self.icon.get().is_some() || rehearsal::is_on()
    }

    pub fn refresh(&self, app: &Arc<App>) {
        let Some(icon) = self.icon.get() else { return };
        let look = Look::of(app);
        let previous = self.shown.lock().replace(look.clone());
        if previous.as_ref() == Some(&look) {
            return;
        }
        let _ = icon.set_icon(Some(picture(&look)));
        let _ = icon.set_tooltip(Some(look.tooltip()));
        // El contador no cambia el menú: rehacerlo lo cerraría si está abierto.
        let same_menu = previous.is_some_and(|p| Look { unread: look.unread, until: look.until.clone(), ..p } == look);
        if !same_menu && let Ok(menu) = look.menu(app) {
            let _ = icon.set_menu(Some(menu));
        }
    }
}

impl Look {
    fn of(app: &App) -> Self {
        let shared = &app.agent.shared;
        Self {
            spanish: app.is_spanish(),
            mode: shared.effective_mode(),
            paused: shared.is_paused_by_network(),
            unread: app.agent.chats.total_unread(),
            until: shared.everyone_until().map(|until| until.with_timezone(&chrono::Local).format("%H:%M").to_string()),
            copy: shared.settings.read(|s| s.copy_send_enabled),
            update: app.updates.ready_version(),
        }
    }

    fn t<'a>(&self, es: &'a str, en: &'a str) -> &'a str {
        if self.spanish { es } else { en }
    }

    fn tooltip(&self) -> String {
        let state = match (self.paused, self.mode, &self.until) {
            (true, ..) => self.t("en pausa: red pública", "paused: public network").to_owned(),
            (_, ReceiveMode::Nobody, _) => self.t("no recibes de nadie", "receiving from nobody").to_owned(),
            (_, ReceiveMode::Everyone, Some(until)) => {
                format!("{} {until}", self.t("recibes de todos hasta las", "receiving from everyone until"))
            }
            _ => self.t("listo para recibir", "ready to receive").to_owned(),
        };
        let unread = match self.unread {
            0 => String::new(),
            1 => self.t("\n1 mensaje sin leer", "\n1 unread message").to_owned(),
            n => format!("\n{n} {}", self.t("mensajes sin leer", "unread messages")),
        };
        format!("Al Toque: {state}{unread}")
    }

    fn menu(&self, app: &App) -> tauri::Result<Menu<Wry>> {
        let handle = &app.handle;
        let item = |id: &str, text: &str| MenuItem::with_id(handle, id, text, true, None::<&str>);
        let mode = |id: &str, text: &str, mode| CheckMenuItem::with_id(handle, id, text, true, self.mode == mode, None::<&str>);
        let menu = Menu::new(handle)?;
        if let Some(version) = &self.update {
            menu.append(&item("update", &format!("{} {version}", self.t("Reiniciar y pasar a la", "Restart and update to")))?)?;
            menu.append(&PredefinedMenuItem::separator(handle)?)?;
        }
        menu.append(&item("open", self.t("Abrir Al Toque", "Open Al Toque"))?)?;
        menu.append(&item("send", self.t("Enviar archivos…", "Send files…"))?)?;
        menu.append(&Submenu::with_items(
            handle,
            self.t("Me pueden enviar", "Who can send to me"),
            true,
            &[
                &mode("mode:contacts", self.t("Mis compañeros", "My contacts"), ReceiveMode::TrustedOnly)?,
                &mode("mode:everyone", self.t("Todos, por 10 minutos", "Everyone, for 10 minutes"), ReceiveMode::Everyone)?,
                &mode("mode:nobody", self.t("Nadie", "Nobody"), ReceiveMode::Nobody)?,
            ],
        )?)?;
        let copy = self.t("Enviar lo que copio con un atajo", "Send what I copy with a shortcut");
        menu.append(&CheckMenuItem::with_id(handle, "copy", copy, true, self.copy, None::<&str>)?)?;
        menu.append(&PredefinedMenuItem::separator(handle)?)?;
        menu.append(&item("quit", self.t("Salir", "Quit"))?)?;
        Ok(menu)
    }
}

impl App {
    fn on_tray_choice(self: &Arc<Self>, id: &str) {
        match id {
            "open" => self.show_panel(""),
            "send" => self.show_panel("/elegir"),
            "copy" => self.change_settings(|s| s.copy_send_enabled = !s.copy_send_enabled),
            // Con algo en marcha, el panel pregunta antes de cortarlo.
            "update" if self.is_busy() => self.show_panel(""),
            "update" => self.updates.install_now(self),
            "quit" => self.quit(),
            _ => {
                let Some(mode) = id.strip_prefix("mode:").and_then(parse_mode) else { return };
                if !self.agent.set_receive_mode(mode) {
                    // Una regla del servidor lo impide: se explica en el panel. El menú vuelve a decir la verdad.
                    self.tray.shown.lock().take();
                    self.tray.refresh(self);
                    self.show_panel("");
                    let _ = self.handle.emit("refused", "noEveryone");
                }
            }
        }
    }
}
