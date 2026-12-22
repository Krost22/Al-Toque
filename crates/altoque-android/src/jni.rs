//! El puente con `com.krostgames.altoque.Core`: cinco funciones que llama Java y una que se le llama a él.

use std::ffi::{CString, c_char, c_int};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, OnceLock};

use altoque_core::log;
use http::header;
use jni::errors::{Error, ThrowRuntimeExAndDefault};
use jni::objects::{JByteArray, JClass, JString};
use jni::refs::Global;
use jni::{EnvUnowned, JavaVM, jni_mangle, jni_sig, jni_str};
use serde_json::{Map, Value, json};
use tokio::runtime::Runtime;

use crate::phone::{Java, Phone, Start};

static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().thread_name("altoque").build();
    runtime.expect("Android no deja crear hilos")
});
static PHONE: OnceLock<Arc<Phone>> = OnceLock::new();

/// La clase `Core`. Se guarda al empezar: desde un hilo propio no se encuentran las clases de la app.
struct Core(Global<JClass<'static>>);

impl Java for Core {
    fn ask(&self, what: &str, with: &str) {
        let asked = JavaVM::singleton().and_then(|vm| {
            vm.attach_current_thread(|env| {
                let (what, with) = (env.new_string(what)?, env.new_string(with)?);
                let signature = jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V");
                env.call_static_method(&self.0, jni_str!("hear"), signature, &[(&what).into(), (&with).into()])?;
                Ok::<_, Error>(())
            })
        });
        if let Err(error) = asked {
            log::write(format!("Android no pudo hacer «{what}»: {error}"));
        }
    }
}

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

/// Copia el registro a logcat.
fn echo(line: &str) {
    const INFO: c_int = 4;
    if let Ok(line) = CString::new(line) {
        // SAFETY: son textos terminados en cero que solo se leen.
        unsafe { __android_log_write(INFO, c"AlToque".as_ptr(), line.as_ptr()) };
    }
}

/// Los ensayos le dicen a la app dónde buscar versiones: `adb shell setprop debug.altoque.versiones http://…`.
#[cfg(debug_assertions)]
fn rehearse() {
    /// Lo más largo que puede ser el valor de una propiedad de Android, con su cero al final.
    const LONGEST: usize = 92;
    unsafe extern "C" {
        fn __system_property_get(name: *const c_char, value: *mut c_char) -> c_int;
    }
    let mut value = [0; LONGEST];
    // SAFETY: el sistema escribe a lo sumo `LONGEST` bytes, siempre terminados en cero.
    let url = unsafe {
        __system_property_get(c"debug.altoque.versiones".as_ptr(), value.as_mut_ptr());
        std::ffi::CStr::from_ptr(value.as_ptr()).to_string_lossy()
    };
    if !url.is_empty() {
        // SAFETY: la app acaba de empezar y nadie más lee el entorno todavía.
        unsafe { std::env::set_var("ALTOQUE_VERSIONES", &*url) };
    }
}

/// Un pedido desde la página: la respuesta llega por `altoqueAnswer`. Con `id` 0 lo pide un aviso y nadie la espera.
fn invoke_later(id: i32, name: String, args: &str) {
    let Some(phone) = PHONE.get().cloned() else { return };
    let args = serde_json::from_str(args).unwrap_or(Value::Null);
    RUNTIME.spawn(async move {
        let result = phone.invoke(&name, args).await;
        if id != 0 {
            phone.answer(id, result);
        }
    });
}

/// Una respuesta en un solo arreglo de bytes: cuánto miden los datos, los datos en JSON y el contenido.
fn page_bytes(path: &str, range: Option<&str>) -> Option<Vec<u8>> {
    let response = RUNTIME.block_on(PHONE.get()?.page(path, range))?;
    let (head, body) = response.into_parts();
    if !head.status.is_success() {
        return None;
    }
    let text = |value: &http::HeaderValue| value.to_str().unwrap_or_default().to_owned();
    let kind = head.headers.get(header::CONTENT_TYPE).map(text).unwrap_or_default();
    let headers: Map<_, _> = head.headers.iter().map(|(name, value)| (name.to_string(), text(value).into())).collect();
    let about = json!({ "status": head.status.as_u16(), "type": kind, "headers": headers }).to_string();
    let mut all = Vec::with_capacity(4 + about.len() + body.len());
    all.extend_from_slice(&(about.len() as u32).to_be_bytes());
    all.extend_from_slice(about.as_bytes());
    all.extend_from_slice(&body);
    Some(all)
}

/// Un `panic!` aquí llega a Java como excepción.
#[jni_mangle("com.krostgames.altoque.Core")]
pub fn start<'l>(mut env: EnvUnowned<'l>, class: JClass<'l>, given: JString<'l>) {
    env.with_env(|env| -> jni::errors::Result<()> {
        log::set_echo(echo);
        std::panic::set_hook(Box::new(|info| log::write(format!("Fallo interno: {info}"))));
        #[cfg(debug_assertions)]
        rehearse();
        let given: Start = serde_json::from_str(&given.try_to_string(env)?).expect("Core.begin manda lo que hace falta");
        let core = Core(env.new_global_ref(class)?);
        let _runtime = RUNTIME.enter();
        let phone = Phone::start(given, core).unwrap_or_else(|error| panic!("no se pudieron abrir los datos: {error}"));
        let _ = PHONE.set(phone);
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[jni_mangle("com.krostgames.altoque.Core")]
pub fn invoke<'l>(mut env: EnvUnowned<'l>, _class: JClass<'l>, id: i32, name: JString<'l>, args: JString<'l>) {
    env.with_env(|env| -> jni::errors::Result<()> {
        invoke_later(id, name.try_to_string(env)?, &args.try_to_string(env)?);
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// `null` si no existe. `range` puede ser `null`.
#[jni_mangle("com.krostgames.altoque.Core")]
pub fn page<'l>(mut env: EnvUnowned<'l>, _class: JClass<'l>, path: JString<'l>, range: JString<'l>) -> JByteArray<'l> {
    env.with_env(|env| -> jni::errors::Result<_> {
        let path = path.try_to_string(env)?;
        let range = if range.is_null() { None } else { Some(range.try_to_string(env)?) };
        match page_bytes(&path, range.as_deref()) {
            Some(bytes) => env.byte_array_from_slice(&bytes),
            None => Ok(JByteArray::default()),
        }
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[jni_mangle("com.krostgames.altoque.Core")]
pub fn tell<'l>(mut env: EnvUnowned<'l>, _class: JClass<'l>, news: JString<'l>) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let news = serde_json::from_str(&news.try_to_string(env)?).expect("Core.say manda algo de News");
        if let Some(phone) = PHONE.get() {
            let _runtime = RUNTIME.enter();
            phone.tell(news);
        }
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// La autoprueba: el resultado queda en el registro y en `result`.
#[jni_mangle("com.krostgames.altoque.Core")]
pub fn check<'l>(mut env: EnvUnowned<'l>, _class: JClass<'l>, dir: JString<'l>, result: JString<'l>) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let (dir, result) = (PathBuf::from(dir.try_to_string(env)?), result.try_to_string(env)?);
        RUNTIME.spawn(async move {
            let said = crate::selftest::check(&dir).await;
            log::write(&said);
            let _ = fs::write(result, said);
        });
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
