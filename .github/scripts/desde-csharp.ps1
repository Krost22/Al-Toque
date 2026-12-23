# Lo que le pasa en Windows a quien ya tiene Al Toque: abre la 0.2.2 que se publicó (la última en C#), pulsa «Buscar actualizaciones»
# y «Reiniciar y actualizar», y acaba en la versión que se va a publicar, con sus datos. Una vez con la copia portable y otra con la
# instalada. La versión nueva la ofrece un GitHub de mentira.
#
#   desde-csharp.ps1 <carpeta de lo que se publicaría> <versión> <carpeta para las fotos>
#
# Instala la app, usa los datos de quien lo corre y hace que el equipo confíe un rato en un certificado: es para una máquina de usar
# y tirar, con permisos de administrador.
param([Parameter(Mandatory)] [string] $Published, [Parameter(Mandatory)] [string] $Version, [Parameter(Mandatory)] [string] $Shots)
$ErrorActionPreference = "Stop"
$old = "0.2.2"
$downloads = "https://github.com/Krost22/Al-Toque/releases/download/v$old"
$portable = @{ Name = "AlToque-$old-win-x64-portable.zip"; Hash = "F47D7D9C41F6B738658E2F81C92E6CD2FBCF64F0CD928DA852F7CDD3A7A3B5AD" }
$setup = @{ Name = "AlToque-win-x64-Setup.exe"; Hash = "A23CA1687BE881C9CA4705116C3807BEA50D9B8748A1495BD87F37307FD24B44" }
$appData = Join-Path $env:APPDATA "AlToque"
if (Test-Path $appData) { throw "Aquí ya se usa Al Toque ($appData): esto es para una máquina de usar y tirar" }

$work = (New-Item -ItemType Directory (Join-Path ([IO.Path]::GetTempPath()) "altoque-$(New-Guid)")).FullName
$Published = (Resolve-Path $Published).Path
$Shots = (New-Item -ItemType Directory -Force $Shots).FullName
$script:log = ""

function Wait-For([string] $What, [scriptblock] $Condition, [int] $Seconds = 90) {
    $end = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $end) {
        if ($found = & $Condition) { Write-Host "  $What"; return $found }
        Start-Sleep -Milliseconds 250
    }
    Save-Picture "fallo"
    if ($script:log -and (Test-Path $script:log)) { Get-Content $script:log -Encoding utf8 | Write-Host }
    Get-Content "$work\github.log" -ErrorAction Ignore | Write-Host
    throw "No pasó: $What"
}
function Get-Log([string] $Pattern) {
    if (Test-Path $script:log) { Select-String -LiteralPath $script:log -Pattern $Pattern -Encoding utf8 }
}
function Get-Old($File) {
    $path = Join-Path $work $File.Name
    Invoke-WebRequest "$downloads/$($File.Name)" -OutFile $path
    if ((Get-FileHash $path).Hash -ne $File.Hash) { throw "$($File.Name) no es el que se publicó" }
    $path
}

Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
function Save-Picture([string] $Name) {
    $area = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $picture = [System.Drawing.Bitmap]::new($area.Width, $area.Height)
    [System.Drawing.Graphics]::FromImage($picture).CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
    $picture.Save((Join-Path $Shots "$Name.png"))
}

# ── Las manos: encuentra las cosas por lo que dicen, como un lector de pantalla ──
function Find-Windows([int] $Process) {
    $its = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $Process)
    [System.Windows.Automation.AutomationElement]::RootElement.FindAll("Children", $its)
}
# Lo que se puede pulsar y lleva alguno de esos textos (en español o en inglés, según el equipo).
function Find-Button([int] $Process, [string[]] $Texts) {
    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    foreach ($window in Find-Windows $Process) {
        foreach ($text in $Texts) {
            $says = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty, $text)
            foreach ($found in $window.FindAll("Descendants", $says)) {
                # El texto puede ir dentro del botón.
                for ($element = $found; $element; $element = $walker.GetParent($element)) {
                    $press = $null
                    if ($element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref] $press)) {
                        if ($element.Current.IsEnabled) { return $press }
                        break
                    }
                }
            }
        }
    }
}
function Push-Button([int] $Process, [string[]] $Texts) {
    (Wait-For "se puede pulsar «$($Texts[0])»" { Find-Button $Process $Texts }).Invoke()
}

# ── El GitHub de mentira ──
$rsa = [System.Security.Cryptography.RSA]::Create(2048)
$request = [System.Security.Cryptography.X509Certificates.CertificateRequest]::new("CN=GitHub de mentira", $rsa,
    [System.Security.Cryptography.HashAlgorithmName]::SHA256, [System.Security.Cryptography.RSASignaturePadding]::Pkcs1)
$names = [System.Security.Cryptography.X509Certificates.SubjectAlternativeNameBuilder]::new()
$names.AddDnsName("github.com")
$names.AddDnsName("api.github.com")
$request.CertificateExtensions.Add($names.Build())
$certificate = $request.CreateSelfSigned([DateTimeOffset]::Now.AddDays(-1), [DateTimeOffset]::Now.AddDays(1))
Set-Content "$work\certificado.pem" $certificate.ExportCertificatePem()
Set-Content "$work\llave.pem" $rsa.ExportPkcs8PrivateKeyPem()

# Abre la 0.2.2, la actualiza con sus botones y comprueba en qué queda. En la carpeta portable, además, que no quede nada de la vieja.
function Update-Copy([string] $Kind, [string] $Exe, [string] $Data, [string] $Folder) {
    Write-Host "Copia ${Kind}:"
    $script:log = Join-Path $Data "logs\altoque.log"
    $app = Start-Process $Exe -PassThru
    Wait-For "abre la $old" { Get-Log "Escuchando en el puerto" } | Out-Null

    # La primera vez da la bienvenida; al cerrarla aparece el panel.
    $welcome = Wait-For "da la bienvenida" { Find-Windows $app.Id | Select-Object -First 1 }
    $welcome.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    Push-Button $app.Id "Ajustes", "Settings"
    Push-Button $app.Id "Acerca de", "About"
    Push-Button $app.Id "Buscar actualizaciones", "Check for updates"
    $restart = "Reiniciar y actualizar", "Restart and update"
    Wait-For "encuentra la $Version y la descarga" { Find-Button $app.Id $restart } | Out-Null
    Save-Picture "$Kind-antes"
    # Se cierra mientras contesta: que se corte la respuesta no es un fallo.
    try { (Find-Button $app.Id $restart).Invoke() } catch { Write-Host "  ($($_.Exception.Message))" }
    Wait-For "se cierra la $old" { $app.HasExited } | Out-Null

    Wait-For "se abre sola la $Version" { Get-Log "Al Toque $([regex]::Escape($Version)) · equipo" } | Out-Null
    Wait-For "su panel se dibuja" { Get-Log "La interfaz está lista" } | Out-Null
    $opened = @(Get-Log "Al Toque (\S+) · equipo (.+?)( \(identidad nueva\))?$" | ForEach-Object { $_.Matches[0].Groups })
    $before, $after = @($opened | Where-Object Name -EQ 2 | ForEach-Object Value)[0, -1]
    if ($before -ne $after) { throw "Cambió la identidad: de $before a $after" }
    if (@(Get-Log "identidad nueva").Count -ne 1) { throw "La versión nueva se hizo otra identidad" }
    Write-Host "  es el mismo equipo: $after"
    Start-Sleep -Seconds 3
    Save-Picture "$Kind-despues"
    if ($Folder) {
        # Lo hace al minuto y medio de abrirse, para no estorbar al encender el equipo.
        Wait-For "borra lo que traía la $old" {
            -not (Get-ChildItem $Folder -File | Where-Object Name -NotIn "AlToque.exe", "portable.flag")
        } 150 | Out-Null
    }

    Start-Process $Exe -ArgumentList "quit" -Wait
    Wait-For "se cierra" { -not (Get-Process AlToque -ErrorAction Ignore) } | Out-Null
    if ((Get-Log "Fallo interno") -or (Get-Log "Se cayó")) { Get-Content $script:log -Encoding utf8 | Write-Host; throw "Algo falló por dentro" }
}

$trusted = [System.Security.Cryptography.X509Certificates.X509Store]::new("Root", "LocalMachine")
$trusted.Open("ReadWrite")
$github = $null
try {
    $zip, $installer = (Get-Old $portable), (Get-Old $setup)
    $trusted.Add($certificate)
    $server = Join-Path $PSScriptRoot "..\..\tests\github_falso.py"
    $github = Start-Process python -PassThru -NoNewWindow -RedirectStandardOutput "$work\github.log" -RedirectStandardError "$work\github.err" `
        -ArgumentList "-X", "utf8", "`"$server`"", "`"$work\certificado.pem`"", "`"$work\llave.pem`"", $Version, "`"$Published`""
    $line = Wait-For "el GitHub de mentira atiende" { Select-String "^puerto (\d+)" "$work\github.log" -ErrorAction Ignore }
    $env:HTTPS_PROXY = "http://127.0.0.1:$($line.Matches[0].Groups[1].Value)"

    $copy = Join-Path $work "Al Toque"
    Expand-Archive $zip $copy
    Update-Copy "portable" (Join-Path $copy "AlToque.exe") (Join-Path $copy "AlToque.data") $copy

    Start-Process $installer -ArgumentList "--silent" -Wait
    Update-Copy "instalada" (Join-Path $env:LOCALAPPDATA "AlToque\current\AlToque.exe") $appData
    Write-Host "De la $old a la ${Version}: bien las dos."
}
finally {
    if ($github) { Stop-Process $github -ErrorAction Ignore }
    $trusted.Remove($certificate)
    $trusted.Close()
}
