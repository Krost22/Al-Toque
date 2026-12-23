//! Marca de origen de los archivos recibidos. En Windows es el flujo alternativo `Zone.Identifier` con `ZoneId=3`
//! (Internet), que activa SmartScreen y la Vista protegida de Office. En macOS, el atributo de cuarentena: Gatekeeper revisa los
//! programas antes de abrirlos.

use std::path::Path;

/// En un sistema de archivos sin flujos alternativos ni atributos (FAT32, exFAT) no se puede marcar: no es un error.
pub fn mark(path: &Path, sender_id: &str) {
    #[cfg(windows)]
    {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(stream, format!("[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=altoque://{sender_id}\r\n"));
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        // Qué es (una descarga), cuándo llegó y quién la trajo.
        let value = format!("0081;{now:08x};{} {};", crate::info::NAME, &sender_id[..sender_id.len().min(8)]);
        if let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) {
            // SAFETY: las cadenas terminan en cero, y el valor va con su tamaño.
            unsafe {
                libc::setxattr(path.as_ptr(), QUARANTINE.as_ptr(), value.as_ptr().cast(), value.len(), 0, libc::XATTR_NOFOLLOW)
            };
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = (path, sender_id);
}

#[cfg(target_os = "macos")]
const QUARANTINE: &std::ffi::CStr = c"com.apple.quarantine";

/// ¿El disco de esa carpeta guarda la marca? Las carpetas de red no siempre lo dicen: se supone que sí.
#[cfg(windows)]
pub fn is_supported(folder: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{GetVolumeInformationW, GetVolumePathNameW};

    const NAMED_STREAMS: u32 = 0x0004_0000;
    let path: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut volume = [0_u16; 1024];
    let mut flags = 0;
    // SAFETY: las cadenas terminan en cero y cada búfer va con su tamaño; lo que no interesa va nulo.
    let known = unsafe {
        GetVolumePathNameW(path.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) != 0
            && GetVolumeInformationW(
                volume.as_ptr(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut flags,
                std::ptr::null_mut(),
                0,
            ) != 0
    };
    !known || flags & NAMED_STREAMS != 0
}

#[cfg(not(windows))]
pub fn is_supported(_folder: &Path) -> bool {
    true
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn lo_recibido_queda_en_cuarentena() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("recibido.command");
        std::fs::write(&file, "x").unwrap();
        mark(&file, "abcdefghijk");
        let (path, mut value) = (std::ffi::CString::new(file.as_os_str().as_bytes()).unwrap(), [0u8; 128]);
        // SAFETY: las cadenas terminan en cero, y el búfer va con su tamaño.
        let length = unsafe { libc::getxattr(path.as_ptr(), QUARANTINE.as_ptr(), value.as_mut_ptr().cast(), 128, 0, 0) };
        let value = String::from_utf8_lossy(&value[..usize::try_from(length).unwrap()]).into_owned();
        assert!(value.starts_with("0081;") && value.ends_with(";Al Toque abcdefgh;"), "{value}");
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn la_marca_queda_donde_el_disco_la_admite() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("recibido.txt");
        std::fs::write(&file, "x").unwrap();
        mark(&file, "ana");
        let stream = std::fs::read_to_string(format!("{}:Zone.Identifier", file.display()));
        assert_eq!(is_supported(dir.path()), stream.is_ok());
        assert_eq!(is_supported(&dir.path().join("todavía/no/existe")), stream.is_ok());
    }
}
