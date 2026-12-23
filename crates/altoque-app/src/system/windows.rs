//! Windows.

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use altoque_core::releases::Releases;
use altoque_core::{info, ipc, log, paths};
use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL, COREWEBVIEW2_PROCESS_FAILED_KIND,
    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    ICoreWebView2_19,
};
use webview2_com::ProcessFailedEventHandler;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, PROPERTYKEY, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
use windows::Win32::Networking::NetworkListManager::{
    INetworkListManager, NLM_ENUM_NETWORK_CONNECTED, NLM_NETWORK_CATEGORY_PUBLIC, NetworkListManager,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile,
};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::DataExchange::{GetClipboardSequenceNumber, IsClipboardFormatAvailable, RegisterClipboardFormatW};
use windows::Win32::System::Memory::{HeapOptimizeResources, HeapSetInformation};
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::SystemServices::{HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, HEAP_OPTIMIZE_RESOURCES_INFORMATION};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, GetExitCodeProcess, INFINITE, ReleaseMutex, WaitForSingleObject,
};
use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    DestinationList, EnumerableObjectCollection, ICustomDestinationList, ILCreateFromPathW, ILFree, IShellLinkW,
    SEE_MASK_NOCLOSEPROCESS, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHELLEXECUTEINFOW, SHOpenFolderAndSelectItems,
    ShellExecuteExW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_TOPMOST, IsIconic, SW_HIDE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow,
};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, PWSTR, w};
use windows_registry::CURRENT_USER;

use super::{Care, Fallen, MenuPeer, Sound};

const MAX_MENU_PEERS: usize = 6;
const CLASSES: &str = r"Software\Classes";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NO_WINDOW: u32 = 0x0800_0000;
/// El instalador de WebView2: lo baja de Microsoft, sin pedir permisos de administrador.
const WEBVIEW2: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// COM en este hilo mientras vive. Cada uso va en su propio hilo o tarea bloqueante.
struct Com(bool);

impl Com {
    fn start() -> Self {
        // SAFETY: se empareja con CoUninitialize solo si se inició bien.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: lo inició `start` en este mismo hilo.
            unsafe { CoUninitialize() };
        }
    }
}

/// En un hilo propio: la interfaz ya tiene COM iniciado a su manera.
fn with_com<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        let run = || {
            let _com = Com::start();
            work()
        };
        scope.spawn(run).join().expect("el hilo de COM no falla")
    })
}

// ── Arranque ────────────────────────────────────────────────────────────────────

/// Una sola copia por usuario, también frente a las versiones 0.2.x: usan el mismo nombre.
pub struct Instance(HANDLE);

// SAFETY: el identificador de un mutex se puede cerrar desde cualquier hilo.
unsafe impl Send for Instance {}
// SAFETY: no se usa más que para cerrarlo.
unsafe impl Sync for Instance {}

impl Instance {
    /// `wait`: cuánto esperar a que termine la copia anterior (al reiniciar).
    pub fn acquire(wait: Duration) -> Option<Self> {
        let name = wide(format!(r"Local\{}.Agent.{}", info::ID, ipc::instance_key()));
        // SAFETY: el nombre termina en cero y vive durante la llamada; el identificador se cierra al soltar la instancia.
        unsafe {
            let handle = CreateMutexW(None, false, PCWSTR(name.as_ptr())).ok()?;
            let result = WaitForSingleObject(handle, u32::try_from(wait.as_millis()).unwrap_or(INFINITE));
            if result == WAIT_OBJECT_0 || result == WAIT_ABANDONED {
                return Some(Self(handle));
            }
            let _ = CloseHandle(handle);
            None
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: es el identificador que devolvió CreateMutexW.
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

/// La app es de ventanas: para escribir en la consola que la llamó hay que engancharse a ella.
pub fn attach_console() {
    // SAFETY: sin punteros; si no hay consola, solo falla.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// WebView2 dibuja las ventanas. Windows 11 lo trae; a un Windows 10 sin actualizar le puede faltar, y se instala aquí.
pub fn ensure_webview() -> bool {
    if tauri::webview_version().is_ok() {
        return true;
    }
    let spanish = language().is_none_or(|l| l.starts_with("es"));
    let text = if spanish {
        "A este Windows le falta WebView2, un componente gratuito de Microsoft que Al Toque necesita para mostrarse.\n\n¿Instalarlo ahora?"
    } else {
        "This Windows is missing WebView2, a free Microsoft component that Al Toque needs to show its windows.\n\nInstall it now?"
    };
    let dialog = rfd::MessageDialog::new().set_title(info::NAME).set_description(text).set_buttons(rfd::MessageButtons::YesNo);
    if dialog.show() != rfd::MessageDialogResult::Yes {
        return false;
    }
    let installer = std::env::temp_dir().join("MicrosoftEdgeWebview2Setup.exe");
    let result = Releases::default()
        .save(WEBVIEW2, &installer)
        .and_then(|()| Command::new(&installer).args(["/silent", "/install"]).status().map(drop));
    let _ = std::fs::remove_file(&installer);
    let ready = tauri::webview_version().is_ok();
    if !ready {
        log::write(format!("No se pudo instalar WebView2: {result:?}"));
        // Que lo descargue la persona.
        let _ = open(OsStr::new(WEBVIEW2));
    }
    ready
}

/// Lo que hay que limpiar cuando el desinstalador quita la app. Los datos de la persona se quedan.
pub fn uninstalled() {
    if super::is_isolated() {
        return;
    }
    super::leave();
    // Lo que guarda WebView2 de las ventanas. Sus procesos tardan un momento en soltarlo.
    let Some(data) = std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("com.krostgames.altoque")) else {
        return;
    };
    for _ in 0..20 {
        if !data.exists() || std::fs::remove_dir_all(&data).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

// ── Red ─────────────────────────────────────────────────────────────────────────

/// ¿Todas las redes conectadas están marcadas como públicas?
pub fn is_public_network() -> bool {
    let query = || -> windows::core::Result<bool> {
        // SAFETY: interfaces COM usadas en el hilo que inició COM y liberadas al soltarse.
        unsafe {
            let manager: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
            let networks = manager.GetNetworks(NLM_ENUM_NETWORK_CONNECTED)?;
            let (mut total, mut public) = (0, 0);
            while total < 64 {
                let mut next = [None];
                networks.Next(&mut next, None)?;
                let [Some(network)] = next else { break };
                total += 1;
                public += i32::from(network.GetCategory()? == NLM_NETWORK_CATEGORY_PUBLIC);
            }
            Ok(total > 0 && public == total)
        }
    };
    with_com(|| query().unwrap_or(false))
}

/// Pide permiso de administrador una vez y agrega las reglas del firewall. Falso si la persona no lo autorizó.
pub fn request_firewall(public: bool) -> bool {
    let Some(exe) = super::exe() else { return false };
    let (verb, file) = (wide("runas"), wide(exe));
    let arguments = wide(if public { "firewall-setup public" } else { "firewall-setup" });
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: las cadenas viven durante la llamada y el proceso se cierra al terminar de esperarlo.
    unsafe {
        if ShellExecuteExW(&mut request).is_err() || request.hProcess.is_invalid() {
            return false;
        }
        let mut code = 1;
        let finished = WaitForSingleObject(request.hProcess, 30_000) == WAIT_OBJECT_0;
        let known = GetExitCodeProcess(request.hProcess, &mut code).is_ok();
        let _ = CloseHandle(request.hProcess);
        finished && known && code == 0
    }
}

/// Se ejecuta ya como administrador. Redes privadas y de dominio; las públicas solo si se pidió.
pub fn firewall_setup(public: bool) -> bool {
    let Some(exe) = super::exe() else { return false };
    let profiles = if public { "private,domain,public" } else { "private,domain" };
    let netsh = |arguments: String| {
        Command::new(paths::windows_program("netsh.exe"))
            .raw_arg(arguments)
            .creation_flags(NO_WINDOW)
            .status()
            .is_ok_and(|status| status.success())
    };
    // El de TCP puede ser cualquiera: si el suyo está ocupado, la app escucha en otro. La regla solo vale para este programa.
    [("TCP", "any".into()), ("UDP", info::DISCOVERY_PORT.to_string())].into_iter().fold(true, |ok, (protocol, port)| {
        let name = format!("name=\"{} ({protocol})\"", info::NAME);
        netsh(format!("advfirewall firewall delete rule {name}"));
        netsh(format!(
            "advfirewall firewall add rule {name} dir=in action=allow program=\"{}\" enable=yes profile={profiles} \
             protocol={protocol} localport={port}",
            exe.display()
        )) && ok
    })
}

// ── Menú del clic derecho, «Enviar a» e inicio con la sesión ────────────────────

fn send_to_link() -> Option<PathBuf> {
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from)?;
    Some(roaming.join(r"Microsoft\Windows\SendTo").join(format!("{}.lnk", info::NAME)))
}

/// Un verbo en cascada para archivos y carpetas, sin firma ni DLL, cuyo submenú lista a los compañeros. Se reescribe entero
/// cada vez que cambia la lista.
pub fn integrate(exe: &Path, peers: &[MenuPeer], spanish: bool) {
    let title = if spanish { "Enviar con Al Toque" } else { "Send with Al Toque" };
    let (path, icon) = (exe.display(), format!("{},0", exe.display()));
    let install = || -> windows_registry::Result<()> {
        let classes = CURRENT_USER.create(CLASSES)?;
        for target in ["*", "Directory"] {
            let verb = classes.create(format!(r"{target}\shell\{}", info::ID))?;
            verb.set_string("MUIVerb", title)?;
            verb.set_string("Icon", &icon)?;
            verb.set_string("ExtendedSubCommandsKey", "AlToque.Menu")?;
            verb.set_string("MultiSelectModel", "Player")?;
        }
        let _ = classes.remove_tree("AlToque.Menu");
        let menu = classes.create(r"AlToque.Menu\shell")?;
        // El orden sale del nombre de la clave: 01, 02… 98, 99.
        let add = |key: &str, label: &str, arguments: &str, icon: Option<&str>, separated: bool| {
            let item = menu.create(key)?;
            item.set_string("MUIVerb", label)?;
            item.set_string("MultiSelectModel", "Player")?;
            icon.map_or(Ok(()), |icon| item.set_string("Icon", icon))?;
            if separated {
                item.set_u32("CommandFlags", 0x20)?;
            }
            item.create("command")?.set_string("", format!("\"{path}\" {arguments} \"%1\""))
        };
        for (i, peer) in peers.iter().take(MAX_MENU_PEERS).enumerate() {
            add(&format!("{:02}", i + 1), &menu_label(&peer.name), &format!("send --to {}", peer.id), Some(&icon), false)?;
        }
        let choose = if spanish { "Elegir destino…" } else { "Choose destination…" };
        let code = if spanish { "Conectar por código…" } else { "Connect by code…" };
        add("98", choose, "send --pick", None, !peers.is_empty())?;
        add("99", code, "send --code", None, false)
    };
    if let Err(error) = install() {
        log::write(format!("No se pudo instalar el menú contextual: {error}"));
    }
    if let Some(link) = send_to_link()
        && let Err(error) = with_com(|| shortcut(&link, exe, "send --pick", title))
    {
        log::write(format!("No se pudo crear el acceso directo de «Enviar a»: {error}"));
    }
    associations_changed();
}

/// «&» es un acelerador y «@» al inicio indica un recurso: los dos se neutralizan.
fn menu_label(name: &str) -> String {
    let label = name.replace('&', "&&");
    if label.starts_with('@') { format!(" {label}") } else { label }
}

fn shortcut(link: &Path, exe: &Path, arguments: &str, description: &str) -> windows::core::Result<()> {
    // SAFETY: se llama dentro de `with_com`; las cadenas viven durante cada llamada.
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&HSTRING::from(exe))?;
        shell.SetArguments(&HSTRING::from(arguments))?;
        shell.SetDescription(&HSTRING::from(description))?;
        shell.SetIconLocation(&HSTRING::from(exe), 0)?;
        if let Some(dir) = exe.parent() {
            shell.SetWorkingDirectory(&HSTRING::from(dir))?;
        }
        shell.cast::<IPersistFile>()?.Save(&HSTRING::from(link), true)
    }
}

pub fn unintegrate() {
    if let Ok(classes) = CURRENT_USER.options().read().write().open(CLASSES) {
        for key in [r"*\shell\AlToque", r"Directory\shell\AlToque", "AlToque.Menu"] {
            let _ = classes.remove_tree(key);
        }
    }
    if let Some(link) = send_to_link() {
        let _ = std::fs::remove_file(link);
    }
    associations_changed();
}

fn associations_changed() {
    // SAFETY: este aviso no lleva datos.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

pub fn set_startup(exe: &Path, on: bool) {
    let result = CURRENT_USER.create(RUN).and_then(|run| {
        if on {
            run.set_string(info::ID, format!("\"{}\" --background", exe.display()))
        } else {
            let _ = run.remove_value(info::ID);
            Ok(())
        }
    });
    if let Err(error) = result {
        log::write(format!("No se pudo configurar el inicio automático: {error}"));
    }
}

/// Clic derecho en la barra de tareas › «Salir de Al Toque»: cerrar la ventana solo la esconde.
pub fn set_quit_task(exe: &Path, title: &str) {
    const TITLE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xF29F85E0_4FF9_1068_AB91_08002B27B3D9), pid: 2 };
    let install = || -> windows::core::Result<()> {
        // SAFETY: interfaces COM usadas en el hilo que inició COM; las cadenas viven durante cada llamada.
        unsafe {
            let list: ICustomDestinationList = CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
            let mut slots = 0;
            let _removed: IObjectArray = list.BeginList(&mut slots)?;
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(exe))?;
            link.SetArguments(w!("quit"))?;
            link.SetIconLocation(&HSTRING::from(exe), 0)?;
            let store: IPropertyStore = link.cast()?;
            store.SetValue(&TITLE, &PROPVARIANT::from(title))?;
            store.Commit()?;
            let tasks: IObjectCollection = CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
            tasks.AddObject(&link)?;
            list.AddUserTasks(&tasks.cast::<IObjectArray>()?)?;
            list.CommitList()
        }
    };
    if let Err(error) = with_com(install) {
        log::write(format!("No se pudo crear la lista de saltos: {error}"));
    }
}

// ── Abrir y sonar ───────────────────────────────────────────────────────────────

/// Abre un archivo, una carpeta o una página con lo que tenga asociado el sistema.
pub fn open(target: &OsStr) -> io::Result<()> {
    let (verb, file) = (wide("open"), wide(target));
    with_com(|| {
        let mut request = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: las cadenas viven durante la llamada.
        unsafe { ShellExecuteExW(&mut request) }.map_err(io::Error::other)
    })
}

/// Muestra un archivo seleccionado en su carpeta, o abre la carpeta.
pub fn reveal(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        return open(path.as_os_str());
    }
    let name = wide(path);
    // SAFETY: la lista se libera después de usarla.
    with_com(|| unsafe {
        let item = ILCreateFromPathW(PCWSTR(name.as_ptr()));
        if item.is_null() {
            return Err(io::ErrorKind::NotFound.into());
        }
        let shown = SHOpenFolderAndSelectItems(item, None, 0).map_err(io::Error::other);
        ILFree(Some(item));
        shown
    })
}

pub fn play(sound: Sound) {
    let alias = match sound {
        Sound::Incoming => w!("Notification.Default"),
        Sound::Success => w!("SystemAsterisk"),
        Sound::Error => w!("SystemExclamation"),
    };
    // SAFETY: el alias es una constante terminada en cero.
    let _ = unsafe { PlaySoundW(alias, None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT) };
}

// ── Portapapeles ────────────────────────────────────────────────────────────────

/// Cambia cada vez que alguien copia algo.
pub fn clipboard_count() -> Option<u64> {
    // SAFETY: sin parámetros.
    Some(unsafe { GetClipboardSequenceNumber() }.into())
}

/// ¿Quien lo copió pidió que no se vigile? Lo hacen los gestores de contraseñas.
pub fn clipboard_is_private() -> bool {
    [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("CanIncludeInClipboardHistory"), w!("Clipboard Viewer Ignore")]
        .into_iter()
        // SAFETY: nombres constantes terminados en cero.
        .any(|name| unsafe { IsClipboardFormatAvailable(RegisterClipboardFormatW(name)) }.is_ok())
}

// ── Ventanas ────────────────────────────────────────────────────────────────────

fn handle(window: &WebviewWindow) -> Option<HWND> {
    window.hwnd().ok()
}

/// Muestra la ventana encima de todo, sin activarla: quien está escribiendo en otro programa sigue escribiendo ahí. Una
/// minimizada vuelve a donde estaba.
pub fn show_quietly(window: &WebviewWindow, position: PhysicalPosition<i32>, size: PhysicalSize<u32>) {
    let Some(hwnd) = handle(window) else { return };
    // SAFETY: la ventana es nuestra y existe.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            return;
        }
        let (width, height) = (size.width as i32, size.height as i32);
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), position.x, position.y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

pub fn hide_quietly(window: &WebviewWindow) {
    if let Some(hwnd) = handle(window) {
        // SAFETY: la ventana es nuestra y existe.
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
}

/// Esquinas redondeadas del sistema en ventanas sin marco (Windows 11; en Windows 10 no hace nada).
pub fn round_corners(window: &WebviewWindow) {
    let Some(hwnd) = handle(window) else { return };
    let round = DWMWCP_ROUND;
    // SAFETY: el valor vive durante la llamada y el tamaño es el suyo.
    let _ = unsafe {
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const round).cast(), size_of_val(&round) as u32)
    };
}

/// Lo que no se ve no se dibuja, y lo que nadie usa no ocupa memoria de más. Al visor de Windows hay que decírselo: con la
/// ventana minimizada seguiría animando la página.
pub fn rest(window: &WebviewWindow, care: impl Fn() -> Care + Send + 'static) {
    let _ = window.with_webview(move |webview| {
        let (controller, care) = (webview.controller(), care());
        let level = match care {
            Care::Used => COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
            Care::Idle | Care::Unseen => COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        };
        // SAFETY: tauri llama en el hilo de la interfaz, el único que puede usar el visor.
        unsafe {
            let _ = controller.SetIsVisible(care != Care::Unseen);
            // En un visor viejo no existe, y no pasa nada.
            let _ = controller
                .CoreWebView2()
                .and_then(|web| web.cast::<ICoreWebView2_19>())
                .and_then(|web| web.SetMemoryUsageTargetLevel(level));
        }
    });
}

/// Le devuelve al sistema la memoria que quedó libre o que no se va a usar en un rato.
pub fn trim() {
    let give_back = HEAP_OPTIMIZE_RESOURCES_INFORMATION { Version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, Flags: 0 };
    // SAFETY: son ajustes de este proceso; lo que haga falta después vuelve solo.
    unsafe {
        let _ = HeapSetInformation(None, HeapOptimizeResources, Some((&raw const give_back).cast()), size_of_val(&give_back));
        let _ = EmptyWorkingSet(GetCurrentProcess());
    }
}

/// Avisa si se cae el visor web de esa ventana.
pub fn watch_webview(window: &WebviewWindow, fallen: impl Fn(Fallen) + Send + 'static) {
    let _ = window.with_webview(move |webview| {
        let handler = ProcessFailedEventHandler::create(Box::new(move |_, details| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(details) = details {
                // SAFETY: el sistema escribe el valor durante la llamada.
                unsafe { details.ProcessFailedKind(&mut kind)? };
            }
            match kind {
                COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => fallen(Fallen::Whole),
                COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => fallen(Fallen::Page),
                // De los demás se recupera solo.
                _ => {}
            }
            Ok(())
        }));
        // SAFETY: tauri llama en el hilo de la interfaz, el único que puede usar el visor.
        let watched = unsafe { webview.controller().CoreWebView2().and_then(|w| w.add_ProcessFailed(&handler, &mut 0)) };
        if let Err(error) = watched {
            log::write(format!("No se podrá saber si se cae el visor web: {error}"));
        }
    });
}

/// El idioma de Windows, por ejemplo "es-PE".
pub fn language() -> Option<String> {
    let mut buffer = [0; 85];
    // SAFETY: el búfer tiene el tamaño máximo que documenta el sistema.
    let length = unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(&mut buffer) };
    let text = PWSTR(buffer.as_mut_ptr());
    // SAFETY: si `length` es positivo, el sistema dejó una cadena terminada en cero.
    (length > 0).then(|| unsafe { text.to_string() }.ok()).flatten()
}
