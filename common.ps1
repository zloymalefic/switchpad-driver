# SPDX-License-Identifier: GPL-3.0-or-later
# Shared by install.ps1, uninstall.ps1 and layout.ps1. Does nothing on its own.
$subject = 'CN=SwitchPad Local Test'
$service = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\WUDF\Services\switchpad'
$parameters = "$service\Parameters"
$setting = 'ButtonsByPosition'
# The second ID is from versions up to 0.1.0-alpha.2.
$padIds = 'SWC\SwitchPad_Gamepad', 'SWC\VID_1209&PID_0001'

function Test-Pad($Device) { [bool]($Device.HardwareID | Where-Object { $_ -in $padIds }) }

function T($en, $ru) { if ((Get-UICulture).Name -like 'ru*') { $ru } else { $en } }

# While the controller is connected, Xbox services keep it open and Windows cannot replace the driver without a restart.
function Assert-Disconnected {
    if (Get-PnpDevice -PresentOnly | Where-Object { Test-Pad $_ }) {
        throw (T 'Switch the controller to X mode or turn it off first.' 'Сначала переключите геймпад в режим X или выключите его.')
    }
}

# The names under which Windows keeps our packages, such as oem7.inf.
function Get-Package {
    Get-ChildItem "$env:windir\INF\oem*.inf" |
        Where-Object { Select-String -LiteralPath $_.FullName -SimpleMatch 'switchpad.cat' -Quiet } |
        ForEach-Object Name
}

# Returns whether all of them are gone.
function Remove-Package([string[]]$Names) {
    $ok = $true
    foreach ($name in $Names) {
        pnputil.exe /delete-driver $name /uninstall /force | Out-Host
        if ($LASTEXITCODE -notin 0, 3010) { $ok = $false }
    }
    $ok
}

# Signs the catalog with a new certificate and trusts it. Returns its thumbprint.
# The private key is deleted at once, so nothing else can be signed with it.
function New-Signature([string]$Catalog) {
    $signtool = "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.0.26100.0\x64\signtool.exe"
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject `
        -CertStoreLocation Cert:\LocalMachine\My -KeyExportPolicy NonExportable `
        -NotAfter (Get-Date).AddYears(5)
    try {
        & $signtool sign /sm /s My /sha1 $cert.Thumbprint /fd SHA256 $Catalog | Out-Host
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
    $cert.Thumbprint
}

function Get-Signature {
    foreach ($store in 'Root', 'TrustedPublisher', 'My') {
        Get-ChildItem "Cert:\LocalMachine\$store" | Where-Object Subject -eq $subject | ForEach-Object Thumbprint
    }
}

function Remove-Signature([string[]]$Thumbprints) {
    foreach ($store in 'Root', 'TrustedPublisher', 'My') {
        Get-ChildItem "Cert:\LocalMachine\$store" |
            Where-Object { $_.Subject -eq $subject -and $_.Thumbprint -in $Thumbprints } | Remove-Item -Force
    }
}

function Get-Layout { (Get-ItemProperty $parameters -Name $setting -ErrorAction SilentlyContinue).$setting }

function Set-Layout([int]$Value) {
    if (-not (Test-Path $parameters)) { New-Item $parameters -Force | Out-Null }
    Set-ItemProperty $parameters -Name $setting -Value $Value -Type DWord
}
