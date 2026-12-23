fn main() {
    println!("cargo:rerun-if-env-changed=ALTOQUE_VERSION");
    // Se abre desde «Descargas», donde cualquiera pudo dejar una biblioteca que se llame como una de Windows: solo valen las suyas.
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    // La versión que se publica, también en los datos que Windows muestra del programa.
    if let Ok(version) = std::env::var("ALTOQUE_VERSION") {
        // SAFETY: este programa acaba de empezar y tiene un solo hilo.
        unsafe { std::env::set_var("TAURI_CONFIG", format!(r#"{{"version":"{version}"}}"#)) };
    }
    tauri_build::build();
}
