//! El ícono y los datos que Windows muestra del programa.

fn main() {
    println!("cargo:rerun-if-changed=icon.ico");
    println!("cargo:rerun-if-env-changed=ALTOQUE_VERSION");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc") {
        // Se abre desde «Descargas», donde cualquiera pudo dejar una biblioteca que se llame como una de Windows: solo valen las
        // suyas.
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        // Un Windows Server recién instalado no trae la biblioteca de Visual C++.
        static_vcruntime::metabuild();
    }
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        describe();
    }
}

#[cfg(windows)]
fn describe() {
    use tauri_winres::{VersionInfo, WindowsResource};

    let version = std::env::var("ALTOQUE_VERSION").or_else(|_| std::env::var("CARGO_PKG_VERSION")).unwrap_or_default();
    // "0.3.1" → 0x0000_0003_0001_0000
    let number = version.split('.').chain(["0"; 4]).take(4).fold(0, |all, part| (all << 16) | part.parse().unwrap_or(0));
    let mut resource = WindowsResource::new();
    resource
        .set_icon("icon.ico")
        .set("ProductName", "Al Toque Servidor")
        .set("FileDescription", "Al Toque Servidor")
        .set("CompanyName", "KrostGames")
        .set("LegalCopyright", "© 2026 KrostGames • Eduardo Mogollon Salcedo")
        .set("FileVersion", &version)
        .set("ProductVersion", &version)
        .set_version_info(VersionInfo::FILEVERSION, number)
        .set_version_info(VersionInfo::PRODUCTVERSION, number);
    resource.compile().expect("el SDK de Windows debe traer rc.exe");
}
