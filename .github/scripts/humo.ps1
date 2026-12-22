# Prueba de humo en Windows: abre la app de verdad, comprueba que atiende, que dibuja su panel y que se integra con el
# Explorador; le saca una foto y la cierra desde la línea de comandos. Usa los datos y el registro de quien la corre.
#
#   humo.ps1 <programa> <foto.png>
param([Parameter(Mandatory)] [string] $Program, [Parameter(Mandatory)] [string] $Shot)
$ErrorActionPreference = "Stop"
$exe = (Resolve-Path $Program).Path
$log = Join-Path $env:APPDATA "AlToque\logs\altoque.log"
$menu = "HKCU:\Software\Classes\*\shell\AlToque"
$sendTo = Join-Path $env:APPDATA "Microsoft\Windows\SendTo\Al Toque.lnk"

function Wait-For([string] $What, [scriptblock] $Condition) {
    for ($i = 0; $i -lt 240; $i++) {
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 250
    }
    if (Test-Path $log) { Get-Content $log -Encoding utf8 | Write-Host }
    throw "No pasó: $What"
}
function Test-Log([string] $Text) { (Test-Path $log) -and (Select-String -LiteralPath $log -SimpleMatch $Text -Encoding utf8 -Quiet) }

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

$send = Start-Process $exe -ArgumentList "send", "--pick", "`"$((Resolve-Path README.md).Path)`"" -Wait -PassThru
if ($send.ExitCode -ne 0) { throw "El clic derecho no pudo hablar con la app ($($send.ExitCode))" }
Start-Process $exe -ArgumentList "quit" -Wait
if (-not $app.WaitForExit(20000)) { Stop-Process $app; throw "La app no se cerró" }
Start-Process $exe -ArgumentList "unintegrate" -Wait
if ((Test-Path -LiteralPath $menu) -or (Test-Path -LiteralPath $sendTo)) { throw "«unintegrate» no quitó el menú" }
Get-Content $log -Encoding utf8 | Write-Host
if ((Test-Log "Fallo interno") -or (Test-Log "Se cayó")) { throw "Algo falló por dentro" }
