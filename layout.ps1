# SPDX-License-Identifier: GPL-3.0-or-later
# Chooses what A, B, X and Y mean for XInput. Without a parameter it shows the current choice.
#   Label:    the button labelled A is Xbox A (default)
#   Position: the bottom button is Xbox A, as on an Xbox gamepad
param([ValidateSet('Label', 'Position')][string]$Layout)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
if ($Layout) {
    $me = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
    if (-not $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw (T 'Run this as administrator.' 'Запустите от имени администратора.') }
    if (-not (Test-Path $service)) { throw (T 'SwitchPad is not installed.' 'Драйвер SwitchPad не установлен.') }
    Set-Layout ([int]($Layout -eq 'Position'))
    T 'Saved. Reconnect the controller.' 'Сохранено. Переподключите геймпад.'
}
if (Get-Layout) { T 'Layout: by position' 'Раскладка: по месту' } else { T 'Layout: by label' 'Раскладка: по буквам' }
