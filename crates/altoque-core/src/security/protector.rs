//! Protege secretos en reposo con el almacén del sistema.

use std::io;
use std::path::Path;
use std::sync::Arc;

use zeroize::Zeroizing;

use crate::secure_file::{self, Stored};

/// Abre un secreto guardado. `Damaged`: está, pero aquí no se puede abrir.
pub(super) fn load<T>(
    path: &Path,
    protector: &dyn SecretProtector,
    decode: impl Fn(&[u8]) -> Option<T>,
) -> io::Result<Stored<T>> {
    secure_file::load(path, |stored| decode(&Zeroizing::new(protector.unprotect(stored)?)))
}

pub trait SecretProtector: Send + Sync {
    fn protect(&self, plain: &[u8]) -> io::Result<Vec<u8>>;

    /// `None` si el secreto no se puede recuperar (otro usuario, otro equipo).
    fn unprotect(&self, data: &[u8]) -> Option<Vec<u8>>;
}

pub fn default_protector() -> Arc<dyn SecretProtector> {
    #[cfg(windows)]
    return Arc::new(Dpapi);
    #[cfg(not(windows))]
    return Arc::new(FilePermissions);
}

/// macOS, Linux y Android: el secreto queda en un archivo 0600 dentro de una carpeta 0700.
pub struct FilePermissions;

const MAGIC: &[u8] = b"ATQ0";

impl SecretProtector for FilePermissions {
    fn protect(&self, plain: &[u8]) -> io::Result<Vec<u8>> {
        Ok([MAGIC, plain].concat())
    }

    fn unprotect(&self, data: &[u8]) -> Option<Vec<u8>> {
        data.strip_prefix(MAGIC).map(<[u8]>::to_vec)
    }
}

/// DPAPI de Windows, ligado a la cuenta del usuario actual.
#[cfg(windows)]
pub struct Dpapi;

#[cfg(windows)]
impl Dpapi {
    const ENTROPY: &[u8] = b"AlToque.secret.v1";

    fn call(input: &[u8], protect: bool) -> io::Result<Vec<u8>> {
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        };
        let blob = |data: &[u8]| CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
        let (data, entropy) = (blob(input), blob(Self::ENTROPY));
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        // SAFETY: los búferes de entrada viven toda la llamada y Windows no los modifica; `out` lo reserva Windows y se
        // libera más abajo con LocalFree, como pide su documentación.
        unsafe {
            let ok = if protect {
                CryptProtectData(
                    &data,
                    std::ptr::null(),
                    &entropy,
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            } else {
                CryptUnprotectData(
                    &data,
                    std::ptr::null_mut(),
                    &entropy,
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            let slice = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
            let result = slice.to_vec();
            zeroize::Zeroize::zeroize(slice);
            LocalFree(out.pbData.cast());
            Ok(result)
        }
    }
}

#[cfg(windows)]
impl SecretProtector for Dpapi {
    fn protect(&self, plain: &[u8]) -> io::Result<Vec<u8>> {
        Self::call(plain, true)
    }

    fn unprotect(&self, data: &[u8]) -> Option<Vec<u8>> {
        Self::call(data, false).ok()
    }
}
