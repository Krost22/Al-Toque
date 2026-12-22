#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(all(target_os = "linux", feature = "launcher"))]
mod launcher;

fn main() -> std::process::ExitCode {
    // Los paquetes de Linux: la app va en una biblioteca junto a este programa.
    #[cfg(all(target_os = "linux", feature = "launcher"))]
    return launcher::main();
    #[cfg(not(all(target_os = "linux", feature = "launcher")))]
    altoque_app::main()
}
