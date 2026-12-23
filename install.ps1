#Requires -RunAsAdministrator
# SPDX-License-Identifier: GPL-3.0-or-later
# Signs .\package with a new certificate of this PC and installs the driver.
# The private key is deleted at once, so nothing else can be signed with it.
$ErrorActionPreference = 'Stop'
function T($en, $ru) { if ((Get-UICulture).Name -like 'ru*') { $ru } else { $en } }
$package = Join-Path $PSScriptRoot 'package'
$inf = Join-Path $package 'switchpad.inf'
$cat = Join-Path $package 'switchpad.cat'
$kit = "${env:ProgramFiles(x86)}\Windows Kits\10"
foreach ($file in $inf, $cat, (Join-Path $package 'switchpad.dll')) {
    if (-not (Test-Path $file)) { throw (T "$file is missing. Run build.ps1 first." "Нет файла $file. Сначала запустите build.ps1.") }
}
$running = Get-Process steam -ErrorAction SilentlyContinue
if ($running) { throw (T 'Close Steam first.' 'Сначала закройте Steam.') }

# The previous version, if any.
& "$PSScriptRoot\uninstall.ps1"
if (Get-PnpDevice -PresentOnly | Where-Object InstanceId -like 'ROOT\VID_1209&PID_0001\*') {
    throw (T 'The previous version is in use until a restart. Restart the PC and run install.ps1 again.' 'Прежняя версия занята и исчезнет после перезагрузки. Перезагрузите компьютер и запустите install.ps1 снова.')
}

try {
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=SwitchPad Local Test' `
        -CertStoreLocation Cert:\LocalMachine\My -KeyExportPolicy NonExportable `
        -NotAfter (Get-Date).AddYears(5)
    try {
        & "$kit\bin\10.0.26100.0\x64\signtool.exe" sign /sm /s My /sha1 $cert.Thumbprint /fd SHA256 $cat | Out-Host
        if ($LASTEXITCODE) { throw (T 'Could not sign the package.' 'Не удалось подписать пакет.') }
        $public = [Security.Cryptography.X509Certificates.X509Certificate2]::new($cert.RawData)
    } finally {
        Remove-Item "Cert:\LocalMachine\My\$($cert.Thumbprint)" -DeleteKey
    }
    foreach ($name in 'Root', 'TrustedPublisher') {
        $store = [Security.Cryptography.X509Certificates.X509Store]::new($name, 'LocalMachine')
        $store.Open('ReadWrite')
        $store.Add($public)
        $store.Close()
    }
    pnputil.exe /add-driver $inf /install | Out-Host
    if ($LASTEXITCODE -notin 0, 259, 3010) { throw "pnputil: exit code $LASTEXITCODE" }
    if ($LASTEXITCODE -eq 3010) { T 'Windows asks for a restart.' 'Windows просит перезагрузку.' }
    # Windows creates the virtual gamepad itself while the controller is connected (AddComponent in switchpad.inx).
    if (Get-PnpDevice -PresentOnly | Where-Object InstanceId -like 'USB\VID_057E&PID_2009\*') {
        $end = (Get-Date).AddSeconds(20)
        do {
            Start-Sleep -Milliseconds 500
            $pad = Get-CimInstance Win32_PnPEntity -Filter "PNPClass='HIDClass'" | Where-Object HardwareID -contains 'SWC\VID_1209&PID_0001'
        } until (($pad -and $pad.Status -eq 'OK') -or (Get-Date) -gt $end)
        if (-not $pad) { throw (T 'Windows did not create the virtual gamepad.' 'Windows не создала виртуальный геймпад.') }
        if ($pad.Status -ne 'OK') { throw (T "The virtual gamepad did not start: code $($pad.ConfigManagerErrorCode)" "Виртуальный геймпад не запустился: код $($pad.ConfigManagerErrorCode)") }
    }
} catch {
    Write-Warning (T "Installation failed, undoing it: $_" "Установка не удалась, возвращаю как было: $_")
    & "$PSScriptRoot\uninstall.ps1"
    throw
}
T 'SwitchPad is installed. Connect the controller (8BitDo: S mode) and run buttons.ps1.' 'Драйвер SwitchPad установлен. Подключите геймпад (8BitDo: режим S) и запустите buttons.ps1.'
