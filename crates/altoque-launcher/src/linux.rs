//! El arranque de los paquetes de Linux. La app va aparte, en una biblioteca: si al sistema le falta WebKitGTK se puede
//! decir, y arreglar con un botón, en vez de no abrir sin explicación. Importa sobre todo después de una actualización
//! automática, porque la 0.2.2 no lo necesitaba.

use std::ffi::{CStr, CString, c_int};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitCode, Stdio};

const LIBRARY: &str = "libaltoque_app.so";
const TITLE: &str = "Al Toque";

/// Ya se intentó instalar lo que falta: si aún así no abre, no se vuelve a ofrecer.
const TRIED: &str = "ALTOQUE_YA_SE_INTENTO";

/// Con qué se instala WebKitGTK en cada familia de sistemas. Con su ruta: se ejecuta como administrador, y no puede ser otro
/// programa que se llame igual.
const INSTALLERS: [(&str, &[&str]); 4] = [
    ("/usr/bin/apt-get", &["install", "-y", "libwebkit2gtk-4.1-0"]),
    ("/usr/bin/dnf", &["install", "-y", "webkit2gtk4.1"]),
    ("/usr/bin/pacman", &["-S", "--noconfirm", "--needed", "webkit2gtk-4.1"]),
    ("/usr/bin/zypper", &["--non-interactive", "install", "libwebkit2gtk-4_1-0"]),
];

pub fn main() -> ExitCode {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(error) => {
            eprintln!("{TITLE}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let problem = match load(&exe.with_file_name(LIBRARY)) {
        // SAFETY: es `altoque_main`, de la biblioteca que se publica junto a este programa.
        Ok(start) => return ExitCode::from(u8::try_from(unsafe { start() }).unwrap_or(1)),
        Err(problem) => problem,
    };
    eprintln!("{TITLE}: {problem}");
    if offer_to_install() {
        // Un proceso nuevo: el cargador de bibliotecas recuerda lo que no encontró.
        let error = Command::new(exe).args(std::env::args_os().skip(1)).env(TRIED, "1").exec();
        eprintln!("{TITLE}: {error}");
    }
    ExitCode::FAILURE
}

type Start = unsafe extern "C" fn() -> c_int;

fn load(library: &Path) -> Result<Start, String> {
    let path = CString::new(library.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    // SAFETY: las dos cadenas terminan en cero. La biblioteca no se descarga nunca, así que la función sigue siendo
    // válida, y su firma es la de `altoque_main`.
    unsafe {
        let handle = libc::dlopen(path.as_ptr(), libc::RTLD_NOW);
        let symbol = if handle.is_null() { handle } else { libc::dlsym(handle, c"altoque_main".as_ptr()) };
        if symbol.is_null() {
            let reason = libc::dlerror();
            return Err(if reason.is_null() { LIBRARY.into() } else { CStr::from_ptr(reason).to_string_lossy().into_owned() });
        }
        Ok(std::mem::transmute::<*mut libc::c_void, Start>(symbol))
    }
}

/// Explica qué falta y ofrece instalarlo. Cierto si quedó instalado.
fn offer_to_install() -> bool {
    let installer = INSTALLERS.iter().find(|(program, _)| Path::new(program).is_file());
    let command =
        installer.map(|(program, arguments)| format!("sudo {} {}", program.trim_start_matches("/usr/bin/"), arguments.join(" ")));
    let by_hand = match &command {
        Some(command) => format!(
            "{}\n\n{command}",
            t("Ábrelo después de ejecutar esto en una terminal:", "Open it again after running this in a terminal:")
        ),
        None => t("Instala WebKitGTK 4.1 y vuelve a abrirlo.", "Install WebKitGTK 4.1 and open it again.").into(),
    };
    let missing = t(
        "Para abrirse, Al Toque necesita WebKitGTK, un componente de tu sistema que no está instalado.",
        "To open, Al Toque needs WebKitGTK, a system component that isn't installed.",
    );
    let Some((program, arguments)) = installer.filter(|_| exists("pkexec") && std::env::var_os(TRIED).is_none()) else {
        tell(&format!("{missing}\n\n{by_hand}"));
        return false;
    };
    match ask(&format!("{missing}\n\n{}", t("¿Instalarlo ahora?", "Install it now?"))) {
        Some(true) => {}
        Some(false) => return false,
        // No hay con qué preguntar.
        None => {
            tell(&format!("{missing}\n\n{by_hand}"));
            return false;
        }
    }
    let waiting =
        busy(t("Instalando lo que falta. Al Toque se abrirá solo.", "Installing what's missing. Al Toque will open by itself."));
    let installed = Command::new("pkexec").arg(program).args(*arguments).status().is_ok_and(|s| s.success());
    if let Some(mut waiting) = waiting {
        let _ = waiting.kill();
        let _ = waiting.wait();
    }
    if !installed {
        tell(&format!("{}\n\n{by_hand}", t("No se pudo instalar.", "It couldn't be installed.")));
    }
    installed
}

/// Una pregunta de sí o no con lo que traiga el escritorio. `None` si no hay nada con qué hacerla.
fn ask(text: &str) -> Option<bool> {
    let (yes, no) = (t("Instalar", "Install"), t("Ahora no", "Not now"));
    let zenity = Command::new("zenity")
        .args([
            "--question", "--no-markup", "--width=420", "--title", TITLE, "--text", text, "--ok-label", yes, "--cancel-label", no,
        ])
        .status();
    let asked = zenity.or_else(|_| {
        Command::new("kdialog").args(["--title", TITLE, "--yes-label", yes, "--no-label", no, "--yesno", text]).status()
    });
    asked.ok().map(|status| status.success())
}

/// Un aviso con lo que traiga el escritorio, y siempre también en la terminal.
fn tell(text: &str) {
    eprintln!("{text}");
    let ways: [(&str, &[&str]); 3] = [
        ("zenity", &["--error", "--no-markup", "--width=460", "--title", TITLE, "--text", text]),
        ("kdialog", &["--title", TITLE, "--error", text]),
        ("notify-send", &["--app-name", TITLE, "--urgency", "critical", TITLE, text]),
    ];
    for (program, arguments) in ways {
        if Command::new(program).args(arguments).status().is_ok() {
            return;
        }
    }
}

/// Una barra que se mueve mientras se instala.
fn busy(text: &str) -> Option<Child> {
    Command::new("zenity")
        .args(["--progress", "--pulsate", "--no-cancel", "--width=420", "--title", TITLE, "--text", text])
        .stdin(Stdio::piped())
        .spawn()
        .ok()
}

fn exists(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

fn t<'a>(spanish: &'a str, english: &'a str) -> &'a str {
    let language = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()));
    if language.is_some_and(|l| l.starts_with("es")) { spanish } else { english }
}
