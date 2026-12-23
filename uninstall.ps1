#Requires -RunAsAdministrator
# SPDX-License-Identifier: GPL-3.0-or-later
# Removes the driver and its certificate. The controller goes back to the Windows driver.
$ErrorActionPreference = 'Stop'
function T($en, $ru) { if ((Get-UICulture).Name -like 'ru*') { $ru } else { $en } }
$devcon = "${env:ProgramFiles(x86)}\Windows Kits\10\Tools\10.0.26100.0\x64\devcon.exe"
$subject = 'CN=SwitchPad Local Test'

# While the controller is connected, Xbox services keep it open and Windows cannot replace the driver without a restart.
if (Get-PnpDevice -PresentOnly | Where-Object HardwareID -contains 'SWC\VID_1209&PID_0001') {
    throw (T 'Switch the controller to X mode or turn it off first.' 'Сначала переключите геймпад в режим X или выключите его.')
}

# Earlier versions used the ROOT names.
foreach ($id in 'SWC\VID_1209&PID_0001', 'ROOT\VID_1209&PID_0001', 'ROOT\VID_057E&PID_2009', 'ROOT\SWITCHPAD') { & $devcon remove $id | Out-Host }
$failed = $false
foreach ($inf in Get-ChildItem "$env:windir\INF\oem*.inf") {
    if (Select-String -LiteralPath $inf.FullName -SimpleMatch 'switchpad.cat' -Quiet) {
        pnputil.exe /delete-driver $inf.Name /uninstall /force | Out-Host
        if ($LASTEXITCODE -notin 0, 3010) { $failed = $true }
    }
}
foreach ($store in 'Root', 'TrustedPublisher', 'My') {
    Get-ChildItem "Cert:\LocalMachine\$store" | Where-Object Subject -eq $subject | Remove-Item -Force
}
pnputil.exe /scan-devices | Out-Host
if ($failed) { throw (T 'Could not remove the driver package, see the messages above.' 'Пакет драйвера удалить не удалось, см. сообщения выше.') }
T 'SwitchPad is removed.' 'Драйвер SwitchPad удалён.'
