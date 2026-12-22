//! El programa «AlToque» de los paquetes de Linux.

#[cfg(target_os = "linux")]
mod linux;

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "linux")]
    return linux::main();
    // En Windows y macOS la app se abre sin intermediarios.
    #[cfg(not(target_os = "linux"))]
    std::process::ExitCode::FAILURE
}
