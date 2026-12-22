//! Canal local entre el CLI (menú contextual, «Enviar a», segunda instancia) y el agente: una tubería con nombre en Windows
//! y un socket Unix en los demás. Solo el usuario actual puede usarla, y el cliente comprueba que el agente es suyo.
//!
//! Los nombres y mensajes son los de las versiones 0.2.x: una copia vieja y una nueva se reconocen.

use std::io;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::security::sha256;
use crate::{info, paths};

const MAX_MESSAGE: usize = 4 << 20;
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Request {
    /// "send", "show", "ping", "quit" o "clipboard".
    pub command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<PathBuf>>,
    /// deviceId o alias del destino.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    pub pick: bool,
    pub code: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl Request {
    pub fn new(command: &str) -> Self {
        Self { command: command.into(), ..Self::default() }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Response {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Response {
    pub fn ok() -> Self {
        Self { ok: true, ..Self::default() }
    }

    pub fn error(error: &str) -> Self {
        Self { error: Some(error.into()), ..Self::default() }
    }
}

/// Clave de instancia por usuario. Con `ALTOQUE_HOME` (desarrollo y pruebas) también depende de la carpeta de datos, para
/// poder correr dos agentes en el mismo equipo.
pub fn instance_key() -> String {
    let user = |name| std::env::var(name).unwrap_or_default();
    let mut key = if cfg!(windows) {
        format!("{}\\{}", user("USERDOMAIN"), user("USERNAME"))
    } else {
        format!("{}\\{}", gethostname::gethostname().to_string_lossy(), user("USER"))
    };
    if let Some(home) = paths::home_override() {
        key += &format!("|{}", home.display());
    }
    hex::encode(&sha256(key.as_bytes())[..6])
}

pub type Handler = Arc<dyn Fn(Request) -> Pin<Box<dyn Future<Output = Response> + Send>> + Send + Sync>;

async fn write_frame(stream: &mut (impl AsyncWrite + Unpin), payload: &[u8]) -> io::Result<()> {
    let length = u32::try_from(payload.len()).map_err(io::Error::other)?;
    stream.write_all(&length.to_be_bytes()).await?;
    stream.write_all(payload).await?;
    stream.flush().await
}

async fn read_frame(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let length = stream.read_u32().await? as usize;
    if length > MAX_MESSAGE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut payload = vec![0; length];
    stream.read_exact(&mut payload).await?;
    Ok(payload)
}

/// Manda una petición al agente de este usuario; `None` si no hay ninguno.
pub async fn send(request: &Request, wait: Duration) -> Option<Response> {
    let mut stream = timeout(wait, platform::connect()).await.ok()?.ok()?;
    let exchange = async {
        write_frame(&mut stream, &serde_json::to_vec(request)?).await?;
        serde_json::from_slice(&read_frame(&mut stream).await?).map_err(io::Error::other)
    };
    timeout(TIMEOUT, exchange).await.ok()?.ok()
}

async fn answer(mut stream: impl AsyncRead + AsyncWrite + Unpin, handler: Handler) {
    let exchange = async {
        if let Ok(request) = serde_json::from_slice(&read_frame(&mut stream).await?) {
            let response = handler(request).await;
            write_frame(&mut stream, &serde_json::to_vec(&response)?).await?;
        }
        io::Result::Ok(())
    };
    let _ = timeout(TIMEOUT, exchange).await;
}

pub struct Server(CancellationToken);

impl Server {
    /// Hay que llamarlo dentro del runtime de tokio.
    pub fn start(handler: Handler) -> io::Result<Self> {
        let stop = CancellationToken::new();
        tokio::spawn(stop.clone().run_until_cancelled_owned(platform::listen(handler)?));
        Ok(Self(stop))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

#[cfg(windows)]
mod platform {
    use std::os::windows::io::AsRawHandle;
    use std::ptr::null_mut;

    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions};
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_PIPE_BUSY, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SE_KERNEL_OBJECT,
    };
    use windows_sys::Win32::Security::{
        EqualSid, GetTokenInformation, OWNER_SECURITY_INFORMATION, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    use super::*;

    fn pipe_name() -> String {
        format!(r"\\.\pipe\{}-{}", info::ID, instance_key())
    }

    fn check(ok: i32) -> io::Result<()> {
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// Los datos del usuario del proceso; empiezan por un `TOKEN_USER` que apunta a su SID.
    fn token_user() -> io::Result<Vec<u64>> {
        // SAFETY: `token` se cierra siempre; el búfer tiene el tamaño que pidió el sistema y la alineación de un puntero.
        unsafe {
            let mut token: HANDLE = null_mut();
            check(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token))?;
            let mut length = 0;
            GetTokenInformation(token, TokenUser, null_mut(), 0, &mut length);
            let mut buffer = vec![0u64; (length as usize).div_ceil(8)];
            let result = check(GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), length, &mut length));
            CloseHandle(token);
            result.map(|()| buffer)
        }
    }

    fn sid_of(user: &[u64]) -> PSID {
        // SAFETY: el búfer lo llenó `token_user` y contiene un TOKEN_USER válido.
        unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    /// Un descriptor de seguridad que solo deja entrar al usuario actual, y del que es dueño.
    struct OwnerOnly(*mut core::ffi::c_void);

    // SAFETY: es memoria propia que solo se lee.
    unsafe impl Send for OwnerOnly {}

    impl OwnerOnly {
        fn new() -> io::Result<Self> {
            let user = token_user()?;
            // SAFETY: las cadenas terminan en cero y la memoria que devuelve el sistema se libera con LocalFree.
            unsafe {
                let mut text = null_mut();
                check(ConvertSidToStringSidW(sid_of(&user), &mut text))?;
                let length = (0..).take_while(|i| *text.add(*i) != 0).count();
                let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
                LocalFree(text.cast());
                let sddl: Vec<u16> = format!("O:{sid}D:P(A;;GA;;;{sid})").encode_utf16().chain([0]).collect();
                let mut descriptor = null_mut();
                check(ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut descriptor, null_mut()))?;
                Ok(Self(descriptor))
            }
        }

        fn create(&self) -> io::Result<NamedPipeServer> {
            let mut attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: self.0,
                bInheritHandle: 0,
            };
            // SAFETY: los atributos y el descriptor viven durante la llamada.
            unsafe { ServerOptions::new().create_with_security_attributes_raw(pipe_name(), (&raw mut attributes).cast()) }
        }
    }

    impl Drop for OwnerOnly {
        fn drop(&mut self) {
            // SAFETY: lo reservó ConvertStringSecurityDescriptorToSecurityDescriptorW.
            unsafe { LocalFree(self.0) };
        }
    }

    pub fn listen(handler: Handler) -> io::Result<impl Future<Output = ()> + Send> {
        let security = OwnerOnly::new()?;
        let mut pipe = security.create()?;
        Ok(async move {
            loop {
                let connected = pipe.connect().await;
                // La siguiente se crea antes de atender: una selección grande lanza muchos procesos del CLI a la vez.
                let next = loop {
                    match security.create() {
                        Ok(next) => break next,
                        Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
                    }
                };
                let current = std::mem::replace(&mut pipe, next);
                if connected.is_ok() {
                    tokio::spawn(answer(current, handler.clone()));
                }
            }
        })
    }

    pub async fn connect() -> io::Result<NamedPipeClient> {
        let client = loop {
            match ClientOptions::new().open(pipe_name()) {
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => tokio::time::sleep(Duration::from_millis(20)).await,
                other => break other?,
            }
        };
        if is_ours(&client)? { Ok(client) } else { Err(io::ErrorKind::PermissionDenied.into()) }
    }

    /// ¿La tubería es de este mismo usuario? Otro podría haber creado una con el mismo nombre para recibir las rutas.
    fn is_ours(client: &NamedPipeClient) -> io::Result<bool> {
        let user = token_user()?;
        // SAFETY: el descriptor que devuelve el sistema se libera después de comparar el dueño, que apunta dentro de él.
        unsafe {
            let (mut owner, mut descriptor) = (null_mut(), null_mut());
            let handle = client.as_raw_handle();
            let result = GetSecurityInfo(
                handle as _,
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            );
            if result != 0 {
                return Err(io::Error::from_raw_os_error(result as i32));
            }
            let same = EqualSid(owner, sid_of(&user)) != 0;
            LocalFree(descriptor);
            Ok(same)
        }
    }
}

#[cfg(unix)]
mod platform {
    use std::os::unix::fs::PermissionsExt;

    use tokio::net::{UnixListener, UnixStream};

    use super::*;

    /// Donde lo ponen las versiones anteriores (.NET emula ahí las tuberías con nombre).
    fn socket_path() -> PathBuf {
        std::env::temp_dir().join(format!("CoreFxPipe_{}-{}", info::ID, instance_key()))
    }

    fn is_ours(stream: &UnixStream) -> bool {
        use std::os::unix::fs::MetadataExt;
        // El dueño de la carpeta personal de este proceso, sin llamar a funciones del sistema a mano.
        let me =
            std::fs::metadata("/proc/self").or_else(|_| std::fs::metadata(dirs::home_dir().unwrap_or_default())).map(|m| m.uid());
        matches!((stream.peer_cred(), me), (Ok(peer), Ok(me)) if peer.uid() == me)
    }

    pub fn listen(handler: Handler) -> io::Result<impl Future<Output = ()> + Send> {
        let path = socket_path();
        // El socket de una ejecución que terminó mal estorba; si hay alguien escuchando, no se toca.
        if path.exists() && std::os::unix::net::UnixStream::connect(&path).is_err() {
            std::fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _)) if is_ours(&stream) => drop(tokio::spawn(answer(stream, handler.clone()))),
                    Ok(_) => {}
                    Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
                }
            }
        })
    }

    pub async fn connect() -> io::Result<UnixStream> {
        let stream = UnixStream::connect(socket_path()).await?;
        if is_ours(&stream) { Ok(stream) } else { Err(io::ErrorKind::PermissionDenied.into()) }
    }
}
