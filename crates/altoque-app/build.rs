fn main() {
    println!("cargo:rerun-if-env-changed=ALTOQUE_VERSION");
    // La versión que se publica, también en los datos que Windows muestra del programa.
    if let Ok(version) = std::env::var("ALTOQUE_VERSION") {
        // SAFETY: este programa acaba de empezar y tiene un solo hilo.
        unsafe { std::env::set_var("TAURI_CONFIG", format!(r#"{{"version":"{version}"}}"#)) };
    }
    tauri_build::build();
}
