//! El programa del servidor: corre en una ventana o instalado como servicio del sistema.

mod service;

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use altoque_core::paths::AppPaths;
use altoque_core::{info, log};
use altoque_server::{FORGET_FILE, Hub, NEW_IDENTITY_FILE, Options, SETUP_FILE};

const HELP: &str = "\
Al Toque, versión servidor

  altoque-servidor               correr en esta ventana
  altoque-servidor instalar      dejarlo siempre encendido, como servicio del sistema
  altoque-servidor desinstalar   quitar el servicio (los datos quedan)
  altoque-servidor clave         olvidar la contraseña del panel para poner otra
  altoque-servidor identidad     empezar con otra identidad si se perdió la suya

  --datos CARPETA   dónde guarda sus datos y los almacenes
  --puerto N        puerto en que atiende (45833)
  --solo-aqui       atender solo a este mismo equipo
  --version         mostrar la versión";

/// Lo que se pide al abrir el programa.
#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    command: Option<String>,
    data: Option<PathBuf>,
    port: Option<u16>,
    local_only: bool,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let (mut parsed, mut args) = (Args::default(), args);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--datos" => parsed.data = Some(args.next().ok_or("Falta la carpeta después de --datos.")?.into()),
            "--puerto" => {
                let port = args.next().and_then(|p| p.parse().ok()).filter(|p| *p > 0);
                parsed.port = Some(port.ok_or("Falta un puerto válido después de --puerto.")?);
            }
            "--solo-aqui" => parsed.local_only = true,
            "--version" | "-V" => parsed.command = Some("version".into()),
            "--ayuda" | "--help" | "-h" => parsed.command = Some("ayuda".into()),
            name if !name.starts_with('-') && parsed.command.is_none() => parsed.command = Some(name.to_owned()),
            other => return Err(format!("No conozco «{other}».")),
        }
    }
    Ok(parsed)
}

fn main() -> ExitCode {
    let args = match parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(problem) => return fail(&format!("{problem}\n\n{HELP}")),
    };
    let result = match args.command.as_deref() {
        Some("version") => {
            println!("{}", info::VERSION);
            return ExitCode::SUCCESS;
        }
        Some("ayuda") => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Some("instalar") => service::install(args.port),
        Some("desinstalar") => service::uninstall(),
        Some("clave") => forget_password(&args.data.unwrap_or_else(service::data_dir)),
        Some("identidad") => ask_new_identity(&args.data.unwrap_or_else(service::data_dir)),
        // Lo abre el sistema, no una persona.
        Some("servicio") => service::run(args.port),
        None if service::opened_by_double_click() => return welcome(),
        None => console(args.data.unwrap_or_else(own_data_dir), args.port, args.local_only),
        Some(other) => Err(format!("No conozco «{other}».\n\n{HELP}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => fail(&problem),
    }
}

fn fail(problem: &str) -> ExitCode {
    eprintln!("{problem}");
    ExitCode::FAILURE
}

/// Los datos cuando corre en una ventana, sin instalar.
fn own_data_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| ".".into()).join("AlToqueServidor")
}

/// Se abrió con doble clic: lo normal es querer instalarlo.
fn welcome() -> ExitCode {
    println!("\n  Al Toque Servidor {}\n", info::VERSION);
    println!("  [Enter]  Instalarlo: queda siempre encendido, también al reiniciar");
    println!("  [P]      Solo probarlo ahora, sin instalar nada\n");
    let result =
        if read_line().eq_ignore_ascii_case("p") { console(own_data_dir(), None, false) } else { service::install(None) };
    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => fail(&problem),
    };
    // Que la ventana no se cierre antes de poder leerla.
    println!("\n  [Enter] para cerrar");
    read_line();
    code
}

fn read_line() -> String {
    let mut line = String::new();
    let _ = std::io::stdout().flush();
    let _ = std::io::stdin().lock().read_line(&mut line);
    line.trim().to_owned()
}

/// Prepara y pone en marcha el servidor. Devuelve cuando hay que cerrar: `true` si es para volver a abrirse (se actualizó).
/// `alone`: nadie mira esta ventana. Si los datos no se dejan abrir, lo cuenta el panel y se sigue intentando.
async fn serve(
    data: &Path,
    port: Option<u16>,
    local_only: bool,
    alone: bool,
    ready: impl Fn(Option<&Arc<Hub>>),
    stop: impl Future<Output = ()>,
) -> Result<bool, String> {
    let paths = AppPaths::create(data, false).map_err(|e| format!("No se puede usar la carpeta {}: {e}", data.display()))?;
    // Al desarrollar no se cambia a sí mismo, salvo que se esté ensayando justo eso.
    let updates_itself = !cfg!(debug_assertions) || std::env::var_os("ALTOQUE_VERSIONES").is_some();
    let exe = std::env::current_exe().ok().filter(|_| updates_itself);
    let port = port.unwrap_or(info::HUB_PORT);
    let (mut stop, mut told) = (pin!(stop), String::new());
    let hub = loop {
        let problem = match Hub::new(Options { port, exe: exe.clone(), local_only, ..Options::new(paths.clone()) }) {
            Ok(hub) => break hub,
            Err(error) => error.to_string(),
        };
        if !alone {
            return Err(format!("No se pudo abrir el servidor.\n{problem}"));
        }
        if problem != told {
            log::write(format!("No se pudo abrir el servidor: {problem}"));
            told = problem;
        }
        ready(None);
        tokio::select! {
            () = &mut stop => return Ok(false),
            () = altoque_server::explain(port, local_only, &told) => {}
        }
    };
    hub.start()
        .map_err(|e| format!("No se puede atender en el puerto {port}: {e}\n¿Ya hay otro servidor de Al Toque abierto?"))?;
    ready(Some(&hub));
    let restart = tokio::select! {
        () = stop => false,
        () = hub.restart.notified() => true,
    };
    hub.shutdown().await;
    Ok(restart)
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| e.to_string())
}

/// En una ventana, hasta Ctrl+C.
fn console(data: PathBuf, port: Option<u16>, local_only: bool) -> Result<(), String> {
    // Ahora y no al final: después de actualizarse, Linux contesta con la ruta del programa viejo.
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    log::set_echo(|line| println!("  {line}"));
    let ready = |hub: Option<&Arc<Hub>>| {
        let Some(hub) = hub else { return };
        println!("\n  Panel en este equipo:  http://localhost:{}/admin", hub.port());
        for address in hub.addresses().iter().filter(|_| !local_only) {
            println!("  En la red:             {address}");
        }
        if hub.config.read(|c| c.password.is_none()) {
            println!("  Código para configurarlo desde otro equipo:  {}", hub.auth.setup_code);
            if std::io::stdout().is_terminal() {
                open_browser(&format!("http://localhost:{}/admin", hub.port()));
            }
        }
        println!("  Ctrl+C para cerrarlo.\n");
    };
    let alone = !std::io::stdout().is_terminal();
    let restart = runtime()?.block_on(serve(&data, port, local_only, alone, ready, quit_signal()))?;
    if restart { reopen(&exe) } else { Ok(()) }
}

async fn quit_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Abre la versión recién instalada con los mismos argumentos.
fn reopen(exe: &Path) -> Result<(), String> {
    let mut command = std::process::Command::new(exe);
    command.args(std::env::args_os().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec().to_string())
    }
    #[cfg(not(unix))]
    command.status().map(drop).map_err(|e| e.to_string())
}

fn open_browser(url: &str) {
    #[cfg(windows)]
    let mut command = {
        let mut command = std::process::Command::new(altoque_core::paths::windows_program("rundll32.exe"));
        command.arg("url.dll,FileProtocolHandler");
        command
    };
    #[cfg(not(windows))]
    let mut command = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
    let _ = command.arg(url).stderr(std::process::Stdio::null()).spawn();
}

/// Pide al servidor en marcha que olvide su contraseña; si está cerrado, la quita del archivo.
fn forget_password(data: &Path) -> Result<(), String> {
    let config = data.join("servidor.json");
    if !config.is_file() {
        return Err(format!("No hay un servidor en {}. Indica su carpeta con --datos.", data.display()));
    }
    let marker = data.join(FORGET_FILE);
    std::fs::write(&marker, "").map_err(|e| format!("Hace falta ser administrador del sistema: {e}"))?;
    let start = Instant::now();
    while marker.exists() {
        if start.elapsed() > Duration::from_secs(8) {
            // Nadie contesta: el servidor está cerrado.
            let saved =
                altoque_server::config::Saved::<altoque_server::config::Config>::load(config).map_err(|e| e.to_string())?;
            saved.update(|c| c.password = None).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(marker);
            println!("Contraseña olvidada. Al abrir el servidor, entra al panel y pon una nueva.");
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    println!("Contraseña olvidada. Entra al panel y pon una nueva.");
    if let Ok(code) = std::fs::read_to_string(data.join(SETUP_FILE)) {
        println!("Desde otro equipo hace falta este código: {code}");
    }
    Ok(())
}

/// La próxima vez que se abra, y solo si no puede recuperar la suya, el servidor empieza con otra identidad.
fn ask_new_identity(data: &Path) -> Result<(), String> {
    if !data.join("servidor.json").is_file() {
        return Err(format!("No hay un servidor en {}. Indica su carpeta con --datos.", data.display()));
    }
    std::fs::write(data.join(NEW_IDENTITY_FILE), "").map_err(|e| format!("Hace falta ser administrador del sistema: {e}"))?;
    println!(
        "Listo. Si la identidad del servidor no se puede recuperar, empezará con otra en unos segundos o la próxima vez que se abra."
    );
    println!("Los equipos unidos tendrán que unirse otra vez.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entiende_los_argumentos() {
        let args = |text: &str| parse(text.split_whitespace().map(Into::into));
        assert_eq!(args("").unwrap(), Args::default());
        let full = Args { command: Some("instalar".into()), data: Some("D:/datos".into()), port: Some(9000), local_only: true };
        assert_eq!(args("instalar --puerto 9000 --solo-aqui --datos D:/datos").unwrap(), full);
        for bad in ["--puerto", "--puerto 0", "--puerto x", "--datos", "--raro", "instalar otra"] {
            assert!(args(bad).is_err(), "{bad}");
        }
    }
}
