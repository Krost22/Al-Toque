//! Marca de origen de los archivos recibidos. En Windows es el flujo alternativo `Zone.Identifier` con `ZoneId=3`
//! (Internet), que activa SmartScreen y la Vista protegida de Office.

use std::path::Path;

/// En un sistema de archivos sin flujos alternativos (FAT32, exFAT) no se puede marcar: no es un error.
pub fn mark(path: &Path, sender_id: &str) {
    if cfg!(windows) {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(stream, format!("[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=altoque://{sender_id}\r\n"));
    }
}
