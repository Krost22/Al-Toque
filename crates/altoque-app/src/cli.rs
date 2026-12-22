//! Línea de comandos. El menú contextual y «Enviar a» ejecutan `AlToque send …`: entrega las rutas al agente por el canal
//! local y termina en milisegundos. Si el agente no está corriendo, lo arranca.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use altoque_core::info;
use altoque_core::ipc::{self, Request};

use crate::system;

const USAGE: &str = "Al Toque: envía archivos a otra PC de tu red con un clic derecho.

Uso:
  AlToque send --to <compañero> [--message \"texto\"] <rutas…>
  AlToque send --pick <rutas…>      Elegir destino en el panel
  AlToque send --code <rutas…>      Conectar por código o IP
  AlToque show                      Abrir el panel
  AlToque clipboard                 Enviar lo copiado (como Ctrl+Alt+C)
  AlToque quit                      Cerrar el agente
  AlToque unintegrate               Quitar el menú contextual y el inicio automático

<compañero> es el nombre que ves en el panel o su identificador.";

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Abrir la app. `restart`: la copia anterior está por cerrarse, se la espera.
    Run {
        background: bool,
        restart: bool,
    },
    /// Pedirle algo a la app que ya corre; si no corre, `start` dice si hay que abrirla.
    Ask {
        request: Request,
        start: bool,
    },
    Unintegrate,
    Firewall {
        port: u16,
        public: bool,
    },
    Print(String),
    Wrong(String),
}

pub fn parse(arguments: &[String]) -> Action {
    let has = |flag: &str| arguments.iter().any(|a| a == flag);
    let ask = |command: &str, start| Action::Ask { request: Request::new(command), start };
    match arguments.first().map(|a| a.to_lowercase()).as_deref() {
        Some("send") => parse_send(&arguments[1..]).unwrap_or_else(Action::Wrong),
        Some("show") => ask("show", true),
        Some("quit") => ask("quit", false),
        Some("clipboard") => ask("clipboard", false),
        Some("unintegrate") => Action::Unintegrate,
        Some("firewall-setup") => match arguments.get(1).and_then(|p| p.parse().ok()).filter(|p| *p > 0) {
            Some(port) => Action::Firewall { port, public: arguments.get(2).is_some_and(|a| a == "public") },
            None => Action::Wrong("Falta el puerto.".into()),
        },
        Some("--version") => {
            Action::Print(format!("{} {} (protocolo {})", info::NAME, info::VERSION, String::from_utf8_lossy(info::ALPN)))
        }
        Some("--help" | "-h" | "/?") => Action::Print(USAGE.into()),
        _ => Action::Run { background: has("--background"), restart: has("--restart") },
    }
}

fn parse_send(arguments: &[String]) -> Result<Action, String> {
    let mut request = Request::new("send");
    let (mut paths, mut only_paths) = (Vec::new(), false);
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        if !only_paths && argument.starts_with('-') {
            let missing = || format!("Falta un valor después de {argument}");
            match argument.as_str() {
                "--" => only_paths = true,
                "--to" => request.to = Some(rest.next().ok_or_else(missing)?.clone()),
                "--message" | "-m" => request.message = Some(rest.next().ok_or_else(missing)?.clone()),
                "--pick" => request.pick = true,
                "--code" => request.code = true,
                _ => return Err(format!("Opción desconocida: {argument}")),
            }
            continue;
        }
        // El agente tiene otra carpeta de trabajo: se mandan rutas absolutas.
        let path = Path::new(argument.trim().trim_matches('"'));
        paths.push(std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path)));
    }
    if paths.is_empty() {
        return Err("Faltan rutas.".into());
    }
    request.pick |= request.to.is_none() && !request.code;
    request.paths = Some(paths);
    Ok(Action::Ask { request, start: true })
}

/// Hace lo pedido y devuelve el código de salida.
pub fn execute(action: Action) -> u8 {
    match action {
        Action::Ask { request, start } => u8::from(!deliver(&request, start)),
        Action::Unintegrate => {
            system::unintegrate();
            if let Some(exe) = system::exe() {
                system::set_startup(&exe, false);
            }
            0
        }
        Action::Firewall { port, public } => u8::from(!system::firewall_setup(port, public)),
        Action::Print(text) => {
            print(&text);
            0
        }
        Action::Wrong(error) => {
            print(&format!("{error}\n\n{USAGE}"));
            2
        }
        Action::Run { .. } => unreachable!("abrir la app no es un comando"),
    }
}

/// Entrega la petición al agente; si no hay ninguno y `start`, lo arranca y espera a que atienda.
pub fn deliver(request: &Request, start: bool) -> bool {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    let Ok(runtime) = runtime else { return false };
    runtime.block_on(async {
        let mut response = ipc::send(request, Duration::from_millis(400)).await;
        if response.is_none() && start {
            start_agent();
            let deadline = Instant::now() + Duration::from_secs(10);
            while response.is_none() && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(50)).await;
                response = ipc::send(request, Duration::from_millis(500)).await;
            }
        }
        response.is_some_and(|r| r.ok)
    })
}

fn start_agent() {
    let Some(exe) = system::exe() else { return };
    let _ = Command::new(exe).arg("--background").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

fn print(text: &str) {
    system::attach_console();
    println!("{text}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(line: &str) -> Action {
        parse(&line.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn enviar_a_alguien() {
        let Action::Ask { request, start: true } = action("send --to Ana -m hola uno.txt -- --raro.txt") else { panic!() };
        assert_eq!(
            (request.command.as_str(), request.to.as_deref(), request.message.as_deref()),
            ("send", Some("Ana"), Some("hola"))
        );
        assert!(!request.pick && !request.code);
        let paths = request.paths.unwrap();
        assert!(paths.iter().all(|p| p.is_absolute()));
        assert!(paths[0].ends_with("uno.txt") && paths[1].ends_with("--raro.txt"));
    }

    #[test]
    fn sin_destino_se_elige_en_el_panel() {
        let pick = |line| matches!(action(line), Action::Ask { request, .. } if request.pick);
        assert!(pick("send a.txt") && pick("SEND --pick a.txt") && !pick("send --code a.txt"));
    }

    #[test]
    fn lo_mal_escrito_se_explica() {
        assert_eq!(action("send"), Action::Wrong("Faltan rutas.".into()));
        assert_eq!(action("send --nada a.txt"), Action::Wrong("Opción desconocida: --nada".into()));
        assert!(matches!(action("send --to"), Action::Wrong(_)) && matches!(action("firewall-setup x"), Action::Wrong(_)));
    }

    #[test]
    fn sin_comando_se_abre_la_app() {
        assert_eq!(action(""), Action::Run { background: false, restart: false });
        assert_eq!(action("--background --restart"), Action::Run { background: true, restart: true });
        assert!(matches!(action("quit"), Action::Ask { start: false, .. }) && matches!(action("--version"), Action::Print(_)));
        assert_eq!(action("firewall-setup 45831 public"), Action::Firewall { port: 45831, public: true });
    }
}
