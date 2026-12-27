//! Dejar el servidor siempre encendido: servicio de Windows o de systemd, con una cuenta propia sin permisos de más.

#[cfg(target_os = "linux")]
pub use linux::{data_dir, install, uninstall};
#[cfg(not(any(windows, target_os = "linux")))]
pub use other::{data_dir, install, uninstall};
#[cfg(windows)]
pub use windows::{data_dir, install, opened_by_double_click, run, uninstall};

/// Solo Windows abre los servicios de una forma especial; en los demás es el mismo programa de siempre.
#[cfg(not(windows))]
pub fn run(port: Option<u16>) -> Result<(), String> {
    super::console(data_dir(), port, false)
}

#[cfg(not(windows))]
pub fn opened_by_double_click() -> bool {
    false
}

#[cfg(any(windows, target_os = "linux"))]
fn command(program: &str, args: &[&str]) -> Result<(), String> {
    #[cfg(windows)]
    let mut command = std::process::Command::new(altoque_core::paths::windows_program(&format!("{program}.exe")));
    #[cfg(not(windows))]
    let mut command = std::process::Command::new(program);
    let output = command.args(args).output().map_err(|e| format!("{program}: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let text = [output.stdout, output.stderr].concat();
    Err(format!("{program} {}: {}", args.join(" "), String::from_utf8_lossy(&text).trim()))
}

/// Espera a que el servicio atienda y cuenta cómo seguir.
#[cfg(any(windows, target_os = "linux"))]
fn wait_until_ready(port: u16) -> Result<(), String> {
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    Err(format!(
        "El servicio quedó instalado pero no responde en el puerto {port}. Mira su registro en {}.",
        data_dir().join("logs").display()
    ))
}

#[cfg(windows)]
mod windows {
    use std::ffi::{OsStr, OsString};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;
    use std::time::Duration;

    use altoque_core::info;
    use altoque_core::secure_file::insist;
    use windows_service::service::{
        ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept, ServiceErrorControl,
        ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState,
        ServiceStatus, ServiceType,
    };
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    use windows_service::{define_windows_service, service_dispatcher};
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        IsWellKnownSid, OWNER_SECURITY_INFORMATION, WinBuiltinAdministratorsSid, WinLocalSystemSid,
    };
    use windows_sys::Win32::System::Console::GetConsoleProcessList;
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, REG_SZ, RegDeleteTreeW, RegSetKeyValueW};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{IsUserAnAdmin, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};

    use super::{command, wait_until_ready};

    const NAME: &str = "AlToqueServidor";
    const TITLE: &str = "Al Toque Servidor";
    const ACCOUNT: &str = r"NT SERVICE\AlToqueServidor";
    const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\AlToqueServidor";

    fn known(variable: &str, fallback: &str) -> PathBuf {
        std::env::var_os(variable).map_or_else(|| fallback.into(), PathBuf::from)
    }

    fn program_dir() -> PathBuf {
        known("ProgramFiles", r"C:\Program Files").join(TITLE)
    }

    pub fn data_dir() -> PathBuf {
        known("ProgramData", r"C:\ProgramData").join(TITLE)
    }

    fn shortcut() -> PathBuf {
        known("ProgramData", r"C:\ProgramData").join(r"Microsoft\Windows\Start Menu\Programs").join(format!("{TITLE}.url"))
    }

    pub fn opened_by_double_click() -> bool {
        let mut processes = [0u32; 2];
        // SAFETY: el búfer tiene el tamaño que se declara. Si este programa es el único en la consola, la abrió él.
        unsafe { GetConsoleProcessList(processes.as_mut_ptr(), 2) == 1 }
    }

    fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
        text.as_ref().encode_wide().chain([0]).collect()
    }

    /// Vuelve a abrir este programa pidiendo permiso de administrador, y espera a que termine.
    fn elevate(args: &str) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let (verb, file, args) = (wide("runas"), wide(exe), wide(args));
        // SAFETY: las cadenas terminan en cero y viven durante la llamada; el proceso devuelto se cierra una sola vez.
        unsafe {
            let mut execute: SHELLEXECUTEINFOW = std::mem::zeroed();
            execute.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
            execute.fMask = SEE_MASK_NOCLOSEPROCESS;
            execute.lpVerb = verb.as_ptr();
            execute.lpFile = file.as_ptr();
            execute.lpParameters = args.as_ptr();
            execute.nShow = 1;
            if ShellExecuteExW(&raw mut execute) == 0 || execute.hProcess.is_null() {
                return Err("Hace falta permiso de administrador para instalarlo.".into());
            }
            WaitForSingleObject(execute.hProcess, INFINITE);
            let mut code = 1;
            GetExitCodeProcess(execute.hProcess, &raw mut code);
            CloseHandle(execute.hProcess);
            if code == 0 {
                Ok(())
            } else {
                Err("No se completó. Prueba desde una terminal de administrador para ver el motivo.".into())
            }
        }
    }

    fn is_admin() -> bool {
        // SAFETY: no recibe nada.
        unsafe { IsUserAnAdmin() != 0 }
    }

    pub fn install(port: Option<u16>) -> Result<(), String> {
        let chosen = port.unwrap_or(info::HUB_PORT);
        if !is_admin() {
            elevate(&port.map_or("instalar".into(), |p| format!("instalar --puerto {p}")))?;
            println!("\n  Listo. Panel: http://localhost:{chosen}/admin");
            super::super::open_browser(&format!("http://localhost:{chosen}/admin"));
            return Ok(());
        }
        let text = |e: windows_service::Error| match e {
            windows_service::Error::Winapi(e) => e.to_string(),
            e => e.to_string(),
        };
        let manager =
            ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)
                .map_err(text)?;
        stop(&manager);

        let exe = program_dir().join("altoque-servidor.exe");
        let own = std::env::current_exe().map_err(|e| e.to_string())?;
        std::fs::create_dir_all(program_dir()).map_err(|e| e.to_string())?;
        claim_data_dir()?;
        if own.canonicalize().ok() != exe.canonicalize().ok() {
            // Windows lo da por parado un momento antes de que se cierre del todo, y hasta entonces su archivo sigue ocupado.
            insist(&[200; 50], || std::fs::copy(&own, &exe)).map_err(|e| format!("No se pudo copiar el programa: {e}"))?;
        }

        let mut arguments: Vec<OsString> = vec!["servicio".into()];
        if let Some(port) = port {
            arguments.extend(["--puerto".into(), port.to_string().into()]);
        }
        let details = ServiceInfo {
            name: NAME.into(),
            display_name: TITLE.into(),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: exe.clone(),
            launch_arguments: arguments,
            dependencies: vec![],
            // Una cuenta que solo existe para este servicio.
            account_name: Some(ACCOUNT.into()),
            account_password: None,
        };
        let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START;
        let service = match manager.open_service(NAME, access) {
            Ok(service) => service.change_config(&details).map(|()| service),
            Err(_) => manager.create_service(&details, access),
        }
        .map_err(text)?;
        let _ = service.set_description("Almacenes, actividad y reglas de Al Toque para toda la red local.");
        // Al actualizarse solo, el programa termina y Windows lo vuelve a abrir.
        let again = |seconds| ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(seconds) };
        service
            .update_failure_actions(ServiceFailureActions {
                reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(3600)),
                reboot_msg: None,
                command: None,
                actions: Some(vec![again(1), again(5), again(30)]),
            })
            .map_err(text)?;

        // Los datos (claves, contraseña) solo los ven el servicio y los administradores. El programa puede reemplazarse a
        // sí mismo para actualizarse.
        for (dir, inherit) in [(data_dir(), "/inheritance:r"), (program_dir(), "/inheritance:e")] {
            let dir = dir.to_string_lossy().into_owned();
            command("icacls", &[&dir, "/setowner", "*S-1-5-32-544", "/q"])?;
            let grant = format!("{ACCOUNT}:(OI)(CI)M");
            command("icacls", &[&dir, inherit, "/grant:r", &grant, "*S-1-5-32-544:(OI)(CI)F", "*S-1-5-18:(OI)(CI)F", "/q"])?;
        }
        firewall(&exe, chosen);
        register(&exe, chosen);
        service.start(&[] as &[&OsStr]).map_err(text)?;
        wait_until_ready(chosen)
    }

    /// En ProgramData cualquiera puede crear carpetas, y el dueño de una manda en ella pase lo que pase con sus permisos. Si la de
    /// los datos ya estaba y la puso otro, no se usa.
    fn claim_data_dir() -> Result<(), String> {
        let dir = data_dir();
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => return Err(error.to_string()),
            Err(_) => {}
        }
        let is_link = dir.symlink_metadata().is_ok_and(|m| m.is_symlink());
        if !is_link && belongs_to_admins(&dir) {
            return Ok(());
        }
        Err(format!(
            "La carpeta {} ya existía y no la creó un administrador. Bórrala o cámbiale el nombre, y vuelve a instalar.",
            dir.display()
        ))
    }

    fn belongs_to_admins(dir: &Path) -> bool {
        let name = wide(dir);
        let (mut owner, mut descriptor) = (null_mut(), null_mut());
        // SAFETY: la cadena termina en cero. El dueño apunta dentro del descriptor, que se libera después de mirarlo.
        unsafe {
            let result = GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            );
            let theirs = result == 0
                && [WinBuiltinAdministratorsSid, WinLocalSystemSid].iter().any(|sid| IsWellKnownSid(owner, *sid) != 0);
            LocalFree(descriptor);
            theirs
        }
    }

    /// Deja pasar el puerto y los anuncios solo en redes privadas y de dominio.
    fn firewall(exe: &Path, port: u16) {
        forget_firewall();
        let (name, program, port) = (format!("name={TITLE}"), format!("program={}", exe.display()), format!("localport={port}"));
        let udp = format!("localport={}", info::DISCOVERY_PORT);
        for (protocol, port) in [("protocol=TCP", &port), ("protocol=UDP", &udp)] {
            let rule = ["advfirewall", "firewall", "add", "rule", &name, "dir=in", "action=allow", protocol, port, &program];
            if let Err(error) = command("netsh", &[&rule[..], &["profile=private,domain"]].concat()) {
                eprintln!("  El firewall no se pudo configurar: {error}");
            }
        }
    }

    fn forget_firewall() {
        let _ = command("netsh", &["advfirewall", "firewall", "delete", "rule", &format!("name={TITLE}")]);
    }

    /// Que aparezca en «Aplicaciones instaladas» y en el menú Inicio.
    fn register(exe: &Path, port: u16) {
        let values = [
            ("DisplayName", TITLE.to_owned()),
            ("DisplayVersion", info::VERSION.to_owned()),
            ("Publisher", "KrostGames".to_owned()),
            ("DisplayIcon", exe.display().to_string()),
            ("InstallLocation", program_dir().display().to_string()),
            ("UninstallString", format!("\"{}\" desinstalar", exe.display())),
        ];
        for (name, value) in values {
            let (key, name, value) = (wide(UNINSTALL_KEY), wide(name), wide(value));
            // SAFETY: las cadenas terminan en cero y el tamaño es el del búfer.
            unsafe {
                let bytes = (value.len() * 2) as u32;
                RegSetKeyValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), name.as_ptr(), REG_SZ, value.as_ptr().cast(), bytes);
            }
        }
        let _ = std::fs::write(
            shortcut(),
            format!("[InternetShortcut]\r\nURL=http://localhost:{port}/admin\r\nIconFile={}\r\nIconIndex=0\r\n", exe.display()),
        );
    }

    fn stop(manager: &ServiceManager) {
        let Ok(service) = manager.open_service(NAME, ServiceAccess::STOP | ServiceAccess::QUERY_STATUS) else { return };
        let _ = service.stop();
        for _ in 0..75 {
            if service.query_status().is_ok_and(|s| s.current_state == ServiceState::Stopped) {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    pub fn uninstall() -> Result<(), String> {
        if !is_admin() {
            return elevate("desinstalar");
        }
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).map_err(|e| e.to_string())?;
        stop(&manager);
        match manager.open_service(NAME, ServiceAccess::DELETE) {
            Ok(service) => service.delete().map_err(|e| e.to_string())?,
            Err(_) => println!("El servicio no estaba instalado."),
        }
        forget_firewall();
        let _ = std::fs::remove_file(shortcut());
        let key = wide(UNINSTALL_KEY);
        // SAFETY: la cadena termina en cero.
        unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, key.as_ptr()) };
        remove_program();
        println!("Servicio quitado. Los almacenes y los datos siguen en {}.", data_dir().display());
        Ok(())
    }

    /// Un programa abierto no se puede borrar a sí mismo: lo borra Windows al reiniciar. Lo hace por su nombre, así que antes se le
    /// cambia: si no, borraría también el que se vuelva a instalar mientras tanto.
    fn remove_program() {
        use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
        for entry in std::fs::read_dir(program_dir()).into_iter().flatten().flatten() {
            if std::fs::remove_file(entry.path()).is_err() {
                let aside = entry.path().with_extension(format!("{:08x}.old", rand::random::<u32>()));
                let path = wide(if std::fs::rename(entry.path(), &aside).is_ok() { aside } else { entry.path() });
                // SAFETY: la cadena termina en cero; sin destino, significa borrar.
                unsafe { MoveFileExW(path.as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
            }
        }
        if std::fs::remove_dir(program_dir()).is_err() {
            let path = wide(program_dir());
            // SAFETY: igual que arriba.
            unsafe { MoveFileExW(path.as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
        }
    }

    // ── Como servicio ───────────────────────────────────────────────────────────

    static PORT: OnceLock<Option<u16>> = OnceLock::new();

    define_windows_service!(entry_point, service_main);

    pub fn run(port: Option<u16>) -> Result<(), String> {
        let _ = PORT.set(port);
        service_dispatcher::start(NAME, entry_point)
            .map_err(|_| "«servicio» lo usa Windows. Para probarlo, ábrelo sin argumentos.".into())
    }

    fn service_main(_: Vec<OsString>) {
        let stop = std::sync::Arc::new(tokio::sync::Notify::new());
        let asked = stop.clone();
        let handler = move |control| match control {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                asked.notify_one();
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        };
        let Ok(status) = service_control_handler::register(NAME, handler) else { return };
        let tell = |state, accepted, code| {
            let _ = status.set_service_status(ServiceStatus {
                service_type: ServiceType::OWN_PROCESS,
                current_state: state,
                controls_accepted: accepted,
                exit_code: ServiceExitCode::Win32(code),
                checkpoint: 0,
                wait_hint: Duration::ZERO,
                process_id: None,
            });
        };
        tell(ServiceState::StartPending, ServiceControlAccept::empty(), 0);
        let running = |_: Option<&_>| tell(ServiceState::Running, ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN, 0);
        let port = PORT.get().copied().flatten();
        let result = super::super::runtime().and_then(|runtime| {
            runtime.block_on(super::super::serve(&data_dir(), port, false, true, running, async move { stop.notified().await }))
        });
        match result {
            Ok(false) => tell(ServiceState::Stopped, ServiceControlAccept::empty(), 0),
            // Terminar sin avisar cuenta como una caída, y Windows lo vuelve a abrir: ya es la versión nueva.
            Ok(true) => std::process::exit(1),
            Err(problem) => {
                altoque_core::log::write(problem);
                tell(ServiceState::Stopped, ServiceControlAccept::empty(), 1);
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::path::{Path, PathBuf};

    use altoque_core::info;

    use super::{command, wait_until_ready};

    const PROGRAM: &str = "/opt/altoque-servidor/altoque-servidor";
    const DATA: &str = "/var/lib/altoque-servidor";
    const UNIT: &str = "/etc/systemd/system/altoque-servidor.service";
    const USER: &str = "altoque";

    pub fn data_dir() -> PathBuf {
        DATA.into()
    }

    fn check_root() -> Result<(), String> {
        let output = std::process::Command::new("id").arg("-u").output().map_err(|e| e.to_string())?;
        if output.stdout.trim_ascii() == b"0" { Ok(()) } else { Err("Hace falta ser administrador: repítelo con sudo.".into()) }
    }

    pub fn install(port: Option<u16>) -> Result<(), String> {
        check_root()?;
        let _ = command("systemctl", &["stop", "altoque-servidor"]);
        if command("id", &[USER]).is_err() {
            command("useradd", &["--system", "--home-dir", DATA, "--shell", "/usr/sbin/nologin", USER])?;
        }
        std::fs::create_dir_all("/opt/altoque-servidor")
            .and_then(|()| std::fs::create_dir_all(DATA))
            .map_err(|e| e.to_string())?;
        let own = std::env::current_exe().map_err(|e| e.to_string())?;
        if own != Path::new(PROGRAM) {
            let _ = std::fs::remove_file(PROGRAM);
            std::fs::copy(&own, PROGRAM).map_err(|e| format!("No se pudo copiar el programa: {e}"))?;
        }
        command("chmod", &["755", PROGRAM])?;
        command("chmod", &["700", DATA])?;
        // El programa puede reemplazarse a sí mismo para actualizarse.
        command("chown", &["-R", &format!("{USER}:{USER}"), "/opt/altoque-servidor", DATA])?;
        let port_argument = port.map_or(String::new(), |p| format!(" --puerto {p}"));
        let unit = format!(
            "[Unit]\n\
             Description=Al Toque Servidor\n\
             After=network-online.target\n\
             Wants=network-online.target\n\n\
             [Service]\n\
             ExecStart={PROGRAM} servicio{port_argument}\n\
             User={USER}\n\
             Group={USER}\n\
             Restart=always\n\
             RestartSec=2\n\
             NoNewPrivileges=yes\n\
             CapabilityBoundingSet=\n\
             ProtectSystem=full\n\
             ProtectHome=read-only\n\
             PrivateTmp=yes\n\
             PrivateDevices=yes\n\
             ProtectClock=yes\n\
             ProtectHostname=yes\n\
             ProtectKernelTunables=yes\n\
             ProtectKernelModules=yes\n\
             ProtectKernelLogs=yes\n\
             ProtectControlGroups=yes\n\
             RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX AF_NETLINK\n\
             RestrictNamespaces=yes\n\
             RestrictRealtime=yes\n\
             RestrictSUIDSGID=yes\n\
             LockPersonality=yes\n\
             MemoryDenyWriteExecute=yes\n\
             SystemCallArchitectures=native\n\
             SystemCallFilter=@system-service\n\n\
             [Install]\n\
             WantedBy=multi-user.target\n"
        );
        std::fs::write(UNIT, unit).map_err(|e| e.to_string())?;
        command("systemctl", &["daemon-reload"])?;
        command("systemctl", &["enable", "--now", "altoque-servidor"])?;
        let port = port.unwrap_or(info::HUB_PORT);
        firewall(port);
        wait_until_ready(port)?;
        println!("Listo. Panel: http://localhost:{port}/admin");
        if let Ok(code) = std::fs::read_to_string(data_dir().join(crate::SETUP_FILE)) {
            println!("Para configurarlo desde otro equipo, abre http://<IP de este equipo>:{port}/admin con este código: {code}");
        }
        Ok(())
    }

    fn firewall(port: u16) {
        let (tcp, udp) = (format!("{port}/tcp"), format!("{}/udp", info::DISCOVERY_PORT));
        for port in [&tcp, &udp] {
            if command("sh", &["-c", "ufw status | grep -q 'Status: active'"]).is_ok() {
                let _ = command("ufw", &["allow", port]);
            }
            if command("firewall-cmd", &["--state"]).is_ok() {
                let _ = command("firewall-cmd", &["--permanent", &format!("--add-port={port}")]);
                let _ = command("firewall-cmd", &["--reload"]);
            }
        }
    }

    pub fn uninstall() -> Result<(), String> {
        check_root()?;
        let _ = command("systemctl", &["disable", "--now", "altoque-servidor"]);
        let _ = std::fs::remove_file(UNIT);
        let _ = command("systemctl", &["daemon-reload"]);
        let _ = std::fs::remove_dir_all("/opt/altoque-servidor");
        println!("Servicio quitado. Los almacenes y los datos siguen en {DATA}.");
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod other {
    use std::path::PathBuf;

    pub fn data_dir() -> PathBuf {
        super::super::own_data_dir()
    }

    pub fn install(_: Option<u16>) -> Result<(), String> {
        Err("En este sistema el servidor se abre en una ventana: altoque-servidor".into())
    }

    pub fn uninstall() -> Result<(), String> {
        install(None)
    }
}
