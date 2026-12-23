#Requires -RunAsAdministrator
# SPDX-License-Identifier: GPL-3.0-or-later
# Signs .\package with a new certificate of this PC and installs the driver.
# If that fails, the previous version is put back.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
$package = Join-Path $PSScriptRoot 'package'
$inf = Join-Path $package 'switchpad.inf'
$cat = Join-Path $package 'switchpad.cat'
foreach ($file in $inf, $cat, (Join-Path $package 'switchpad.dll')) {
    if (-not (Test-Path $file)) { throw (T "$file is missing. Run build.ps1 first." "Нет файла $file. Сначала запустите build.ps1.") }
}
if (Get-Process steam -ErrorAction SilentlyContinue) { throw (T 'Close Steam first.' 'Сначала закройте Steam.') }
Assert-Disconnected

$oldPackages = @(Get-Package)
$oldSignatures = @(Get-Signature)
$layout = Get-Layout
# The previous version goes first, so that Windows can give the new one the same INF name.
# When that name or the ID of the virtual gamepad changes, Windows was seen to create the
# gamepad only on the second connection.
$backup = Join-Path $env:TEMP "switchpad-$([guid]::NewGuid())"
try {
    foreach ($name in $oldPackages) {
        $copy = New-Item -ItemType Directory (Join-Path $backup $name)
        pnputil.exe /export-driver $name $copy.FullName | Out-Host
        if ($LASTEXITCODE) { throw (T 'Could not back up the previous version. Nothing was changed.' 'Не удалось сохранить копию прежней версии. Ничего не изменено.') }
    }
    try {
        [void](New-Signature $cat)
        if (-not (Remove-Package $oldPackages)) { throw (T 'Could not remove the previous version.' 'Не удалось удалить прежнюю версию.') }
        pnputil.exe /add-driver $inf /install | Out-Host
        $code = $LASTEXITCODE
        if ($code -notin 0, 259, 3010) { throw "pnputil: exit code $code" }
        if ($code -eq 3010) { T 'Windows asks for a restart.' 'Windows просит перезагрузку.' }
        # Windows creates the virtual gamepad itself while the controller is connected (AddComponent in switchpad.inx).
        if (Get-PnpDevice -PresentOnly | Where-Object InstanceId -like 'USB\VID_057E&PID_2009\*') {
            $end = (Get-Date).AddSeconds(20)
            do {
                Start-Sleep -Milliseconds 500
                $pad = Get-CimInstance Win32_PnPEntity -Filter "PNPClass='HIDClass'" | Where-Object { Test-Pad $_ }
            } until (($pad -and $pad.Status -eq 'OK') -or (Get-Date) -gt $end)
            if (-not $pad) { throw (T 'Windows did not create the virtual gamepad.' 'Windows не создала виртуальный геймпад.') }
            if ($pad.Status -ne 'OK') { throw (T "The virtual gamepad did not start: code $($pad.ConfigManagerErrorCode)" "Виртуальный геймпад не запустился: код $($pad.ConfigManagerErrorCode)") }
        }
        Remove-Signature $oldSignatures
    } catch {
        Write-Warning (T "Installation failed, undoing it: $_" "Установка не удалась, возвращаю как было: $_")
        [void](Remove-Package @(Get-Package))
        $restored = $true
        foreach ($name in $oldPackages) {
            pnputil.exe /add-driver (Join-Path $backup "$name\switchpad.inf") /install | Out-Host
            if ($LASTEXITCODE -notin 0, 259, 3010) { $restored = $false }
        }
        Remove-Signature @(Get-Signature | Where-Object { $_ -notin $oldSignatures })
        if (-not $restored) {
            Write-Warning (T "Could not put the previous version back. Its copy is in $backup" "Вернуть прежнюю версию не удалось. Её копия лежит в $backup")
            $backup = $null
        } elseif ($oldPackages) { T 'The previous version is installed again.' 'Прежняя версия установлена снова.' }
        throw
    } finally {
        # The settings belong to the driver and may go with its package.
        if ($null -ne $layout -and $null -eq (Get-Layout) -and (Get-Package)) { Set-Layout $layout }
    }
} finally {
    if ($backup -and (Test-Path $backup)) { Remove-Item $backup -Recurse }
}
T 'SwitchPad is installed. Connect the controller (8BitDo: S mode) and run buttons.ps1. If the gamepad is not found, reconnect it once.' 'Драйвер SwitchPad установлен. Подключите геймпад (8BitDo: режим S) и запустите buttons.ps1. Если геймпад не найден, переподключите его один раз.'
