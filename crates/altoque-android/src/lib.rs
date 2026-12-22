//! Al Toque para teléfonos Android. La sesión y las páginas son las mismas del escritorio; aquí está lo que cambia sin ventanas:
//! los avisos, los archivos que prestan otras apps y el servicio que la mantiene despierta. Lo que solo puede hacer Java está
//! en `android/`.

#[cfg(target_os = "android")]
mod jni;
mod notices;
mod outgoing;
mod phone;
mod selftest;

pub use outgoing::Item;
pub use phone::{Java, News, Phone, Start};
pub use selftest::check;
