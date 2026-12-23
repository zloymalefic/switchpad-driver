#Requires -RunAsAdministrator
# SPDX-License-Identifier: GPL-3.0-or-later
# Removes the driver, its certificate and its settings. The controller goes back to the Windows driver.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
Assert-Disconnected
$removed = Remove-Package @(Get-Package)
Remove-Signature @(Get-Signature)
if (Test-Path $parameters) { Remove-Item $parameters -Recurse }
pnputil.exe /scan-devices | Out-Host
if (-not $removed) { throw (T 'Could not remove the driver package, see the messages above.' 'Пакет драйвера удалить не удалось, см. сообщения выше.') }
T 'SwitchPad is removed.' 'Драйвер SwitchPad удалён.'
