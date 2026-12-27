# Instala el servidor como servicio de Windows en este equipo, comprueba que atiende, que vuelve solo si se cae y que conserva
# lo suyo, y lo quita. Hace falta ser administrador.
#
#   servicio.ps1 <programa>
param([Parameter(Mandatory)] [string] $Program)
$ErrorActionPreference = "Stop"
$url = "http://localhost:45833"
$installed = "$env:ProgramFiles\Al Toque Servidor\altoque-servidor.exe"
$data = "$env:ProgramData\Al Toque Servidor"

function Invoke-Server([string] $Exe, [string] $Order) {
    & $Exe $Order | Write-Host
    if ($LASTEXITCODE -ne 0) { throw "«$Order» terminó con $LASTEXITCODE" }
}
# El servidor contesta y todavía se llama como se le puso.
function Assert-Name([string] $Name) {
    for ($i = 0; $i -lt 60; $i++) {
        try { $said = Invoke-RestMethod "$url/api/hub" -TimeoutSec 2 } catch { Start-Sleep -Milliseconds 500; continue }
        if ($said.name -ne $Name) { throw "Contestó «$($said.name)» y no «$Name»" }
        return
    }
    Get-ChildItem "$data\logs" -ErrorAction SilentlyContinue | Get-Content -Encoding utf8 | Write-Host
    throw "El servicio no atiende"
}
function Set-Up([string] $Name) {
    $body = @{ name = $Name; password = "una clave larga" } | ConvertTo-Json
    Invoke-RestMethod "$url/api/admin/setup" -Method Post -Headers @{ "x-altoque" = "1" } -ContentType "application/json" -Body $body | Out-Null
}

$program = (Resolve-Path $Program).Path
Invoke-Server $program "instalar"
$service = Get-CimInstance Win32_Service -Filter "Name='AlToqueServidor'"
if ($service.State -ne "Running" -or $service.StartMode -ne "Auto") { throw "Quedó en $($service.State), $($service.StartMode)" }
if ($service.StartName -ne "NT SERVICE\AlToqueServidor") { throw "Debe correr con su propia cuenta, no con $($service.StartName)" }
Assert-Name "Al Toque"
if (-not (Get-NetFirewallRule -DisplayName "Al Toque Servidor")) { throw "Faltan las reglas del firewall" }
Set-Up "Taller"
Assert-Name "Taller"

Stop-Process -Id $service.ProcessId -Force
Start-Sleep -Seconds 3
Assert-Name "Taller"
# Instalar otra vez encima es como se repara.
Invoke-Server $program "instalar"
Assert-Name "Taller"
# Con la contraseña puesta nadie más lo configura; al olvidarla, sí.
$twice = $true
try { Set-Up "Otro" } catch { $twice = $false }
if ($twice) { throw "Se dejó configurar dos veces" }
Invoke-Server $installed "clave"
Set-Up "Oficina"
Assert-Name "Oficina"

Invoke-Server $installed "desinstalar"
if (Get-Service AlToqueServidor -ErrorAction SilentlyContinue) { throw "El servicio sigue" }
if (Get-NetFirewallRule -DisplayName "Al Toque Servidor" -ErrorAction SilentlyContinue) { throw "Quedaron reglas del firewall" }
if ((Get-Content "$data\servidor.json" -Raw) -notmatch "Oficina") { throw "Se perdieron los datos" }
# Un programa abierto lo borra Windows al reiniciar, y lo hace por su nombre: no puede ser el del que se instale mientras tanto.
$session = Get-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager"
if ($session.PendingFileRenameOperations -contains "\??\$installed") { throw "Al reiniciar se borraría el que se vuelva a instalar" }
Write-Host "El servicio se instala, se levanta solo, conserva lo suyo y se quita sin borrar los datos."
