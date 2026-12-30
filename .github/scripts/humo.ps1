# Prueba de humo en Windows: abre la app de verdad, comprueba que atiende, que dibuja su panel y que se integra con el
# Explorador; le saca una foto, la esconde para ver que deja libres la barra de tareas y la memoria, la vuelve a abrir y la
# cierra desde la línea de comandos. Al final se permite en el firewall, para lo que hace falta un administrador. Usa los datos y
# el registro de quien la corre.
#
#   humo.ps1 <programa> <foto.png>
param([Parameter(Mandatory)] [string] $Program, [Parameter(Mandatory)] [string] $Shot)
$ErrorActionPreference = "Stop"
$exe = (Resolve-Path $Program).Path
$log = Join-Path $env:APPDATA "AlToque\logs\altoque.log"
$menu = "HKCU:\Software\Classes\*\shell\AlToque"
$sendTo = Join-Path $env:APPDATA "Microsoft\Windows\SendTo\Al Toque.lnk"

function Wait-For([string] $What, [scriptblock] $Condition) {
    $end = (Get-Date).AddSeconds(90)
    while ((Get-Date) -lt $end) {
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 250
    }
    if (Test-Path $log) { Get-Content $log -Encoding utf8 | Write-Host }
    throw "No pasó: $What"
}
function Test-Log([string] $Text) { (Test-Path $log) -and (Select-String -LiteralPath $log -SimpleMatch $Text -Encoding utf8 -Quiet) }

Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class Windows {
    delegate bool Each(IntPtr window, IntPtr with);
    [DllImport("user32.dll")] static extern bool EnumWindows(Each each, IntPtr with);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr window, StringBuilder text, int size);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, int[] box);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr window, uint message, IntPtr one, IntPtr two);
    // El panel que se ve ahora de ese proceso: mide más de 400 de alto, y las tarjetas de la esquina menos.
    public static IntPtr Panel(uint process) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((window, _) => {
            uint owner; GetWindowThreadProcessId(window, out owner);
            var text = new StringBuilder(64); GetWindowTextW(window, text, 64);
            var box = new int[4]; GetWindowRect(window, box);
            if (owner == process && text.ToString() == "Al Toque" && IsWindowVisible(window) && box[3] - box[1] > 400) found = window;
            return true;
        }, IntPtr.Zero);
        return found;
    }
    // Lo mismo que hace la barra de tareas al tocar el botón de una ventana abierta.
    public static void Minimize(IntPtr window) { PostMessageW(window, 0x0112, (IntPtr)0xF020, IntPtr.Zero); }
}
'@
# Lo que enseña el Administrador de tareas, con los procesos del visor web.
function Get-Megabytes([int] $Root) {
    $all = Get-CimInstance Win32_Process
    $ids = @($Root)
    do {
        $children = @($all | Where-Object { $ids -contains $_.ParentProcessId -and $ids -notcontains $_.ProcessId } | ForEach-Object ProcessId)
        $ids += $children
    } while ($children.Count)
    $sizes = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $ids -contains $_.IDProcess }
    [pscustomobject]@{ Megabytes = [math]::Round(($sizes | Measure-Object WorkingSetPrivate -Sum).Sum / 1MB); Processes = $ids.Count }
}

$app = Start-Process $exe -PassThru
Wait-For "la app atiende" { Test-Log "Escuchando en el puerto" }
Wait-For "el panel se dibuja" { Test-Log "La interfaz está lista" }
Wait-For "el menú del clic derecho" { (Test-Path -LiteralPath $menu) -and (Test-Path -LiteralPath "HKCU:\Software\Classes\AlToque.Menu\shell\98\command") }
Wait-For "«Enviar a»" { Test-Path -LiteralPath $sendTo }
Start-Sleep -Seconds 3

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$area = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$picture = [System.Drawing.Bitmap]::new($area.Width, $area.Height)
[System.Drawing.Graphics]::FromImage($picture).CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
$picture.Save((Join-Path $PWD $Shot))

$open = Get-Megabytes $app.Id
Write-Host "Abierta: $($open.Megabytes) MB en $($open.Processes) procesos."
$panel = [Windows]::Panel($app.Id)
if ($panel -eq [IntPtr]::Zero) { throw "El panel no está a la vista" }
[Windows]::Minimize($panel)
Wait-For "minimizada desaparece de la barra de tareas" { [Windows]::Panel($app.Id) -eq [IntPtr]::Zero }
Wait-For "escondida suelta el visor web" { (Get-Megabytes $app.Id).Processes -eq 1 }
Start-Sleep -Seconds 8
$hidden = Get-Megabytes $app.Id
Write-Host "Escondida: $($hidden.Megabytes) MB en $($hidden.Processes) procesos."
if ($app.HasExited -or $hidden.Megabytes -gt 25) { throw "Escondida debía seguir viva y ligera" }
Start-Process $exe -ArgumentList "show" -Wait
Wait-For "vuelve a la vista" { [Windows]::Panel($app.Id) -ne [IntPtr]::Zero }

$send = Start-Process $exe -ArgumentList "send", "--pick", "`"$((Resolve-Path README.md).Path)`"" -Wait -PassThru
if ($send.ExitCode -ne 0) { throw "El clic derecho no pudo hablar con la app ($($send.ExitCode))" }
Start-Process $exe -ArgumentList "quit" -Wait
if (-not $app.WaitForExit(20000)) { Stop-Process $app; throw "La app no se cerró" }
Start-Process $exe -ArgumentList "unintegrate" -Wait
if ((Test-Path -LiteralPath $menu) -or (Test-Path -LiteralPath $sendTo)) { throw "«unintegrate» no quitó el menú" }

# Cerrar el aviso del firewall deja a Windows bloqueando el programa, y eso puede más que un permiso: «Permitir» tiene que poder con
# ello, también en las redes públicas.
New-NetFirewallRule -DisplayName "altoque.exe" -Direction Inbound -Action Block -Program $exe.ToLower() -Profile Public -Protocol TCP | Out-Null
$allow = Start-Process $exe -ArgumentList "firewall-setup" -Wait -PassThru
$rules = @(Get-NetFirewallApplicationFilter | Where-Object Program -eq $exe | Get-NetFirewallRule)
$rules | Format-Table DisplayName, Action, Profile, Enabled | Out-String | Write-Host
$rules | Remove-NetFirewallRule
if ($allow.ExitCode -ne 0 -or $rules.Count -ne 2 -or ($rules | Where-Object { $_.Action -ne "Allow" -or $_.Profile -ne "Any" })) {
    throw "«Permitir» no dejó pasar a la app"
}

Get-Content $log -Encoding utf8 | Write-Host
if ((Test-Log "Fallo interno") -or (Test-Log "Se cayó")) { throw "Algo falló por dentro" }
