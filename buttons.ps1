# SPDX-License-Identifier: GPL-3.0-or-later
# Read only: a guided check of every button. Works in the S and X modes.
param([string]$Out = '', [int]$StepSeconds = 12)
[Console]::OutputEncoding = [Text.Encoding]::UTF8
function T($en, $ru) { if ((Get-UICulture).Name -like 'ru*') { $ru } else { $en } }
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Btn {
    [DllImport("xinput1_4.dll", EntryPoint = "#108")] public static extern uint Caps(uint one, uint user, uint flags, byte[] caps);
    [DllImport("xinput1_4.dll", EntryPoint = "#100")] public static extern uint Get(uint user, byte[] state);
}
'@
$slot = $null; $caps = New-Object byte[] 64; $s = New-Object byte[] 16
foreach ($i in 0..3) { if ([Btn]::Caps(1, $i, 0, $caps) -eq 0) { $slot = $i; break } }
if ($null -eq $slot) { T 'No controller found. Connect it and run this again.' 'Геймпад не найден. Подключите его и запустите снова.'; return }
$switch = [BitConverter]::ToUInt16($caps, 20) -eq 0x057E
$directions = @(@('up', 'вверх'), @('down', 'вниз'), @('left', 'влево'), @('right', 'вправо'))
$names = [ordered]@{ 'Menu' = 16; 'View' = 32; 'LB' = 256; 'RB' = 512; 'Xbox' = 1024; 'A' = 0x1000; 'B' = 0x2000; 'X' = 0x4000; 'Y' = 0x8000; 'LT' = 0x10000; 'RT' = 0x20000 }
$leftClick = T 'left stick click' 'левый стик, нажать как кнопку'; $names[$leftClick] = 64
$rightClick = T 'right stick click' 'правый стик, нажать как кнопку'; $names[$rightClick] = 128
$moves = @()
foreach ($part in @((T 'D-pad' 'крестовина'), 1), @((T 'left stick' 'левый стик'), 0x100000), @((T 'right stick' 'правый стик'), 0x1000000)) {
    $bit = $part[1]
    foreach ($d in $directions) { $name = "$($part[0]) $(T $d[0] $d[1])"; $names[$name] = $bit; $moves += $name; $bit *= 2 }
}
function Get-Pad {
    if ([Btn]::Get($slot, $s) -ne 0) { return 0 }
    $v = [int][BitConverter]::ToUInt16($s, 4)
    if ($s[6] -gt 100) { $v = $v -bor 0x10000 }; if ($s[7] -gt 100) { $v = $v -bor 0x20000 }
    $bit = 0x100000
    foreach ($o in 8, 12) {
        $x = [BitConverter]::ToInt16($s, $o); $y = [BitConverter]::ToInt16($s, $o + 2)
        foreach ($on in ($y -gt 20000), ($y -lt -20000), ($x -lt -20000), ($x -gt 20000)) { if ($on) { $v = $v -bor $bit }; $bit = $bit * 2 }
    }
    $v
}
function Get-Names([int]$v) { $n = @($names.Keys | Where-Object { $v -band $names[$_] }); if ($n) { $n -join ' + ' } else { T 'nothing' 'ничего' } }
# In S mode the labels match Xbox, in X mode the controller itself sends buttons by position.
$a, $b, $x, $y = if ($switch) { 0x1000, 0x2000, 0x4000, 0x8000 } else { 0x2000, 0x1000, 0x8000, 0x4000 }
$steps = @(@('A', $a), @('B', $b), @('X', $x), @('Y', $y), @('L', 256), @('R', 512), @('ZL', 0x10000), @('ZR', 0x20000),
    @((T 'minus (-)' 'минус (−)'), 32), @((T 'plus (+)' 'плюс (+)'), 16), @($leftClick, 64), @($rightClick, 128))
foreach ($n in $moves) { $steps += , @($n, $names[$n]) }
$steps += , @((T 'L and R together' 'L и R вместе'), 768); $steps += , @((T 'ZL and ZR together' 'ZL и ZR вместе'), 0x30000)
$steps += , @((T 'minus and plus together, briefly' 'минус и плюс вместе, коротко'), 48)
$mode = if ($switch) { 'S' } else { 'X' }
$result = @("$(Get-Date -Format HH:mm:ss) $(T 'mode' 'режим') $mode")
T "Mode $mode. Press what is shown and release it. If there is no such button, wait $StepSeconds seconds." "Режим $mode. Нажимайте то, что написано, и отпускайте. Нет такой кнопки: просто подождите $StepSeconds секунд."
$i = 0
$bad = 0
foreach ($step in $steps) {
    $i++; while (Get-Pad) { Start-Sleep -Milliseconds 5 }
    Write-Host "`n[$i/$($steps.Count)] $($step[0])" -ForegroundColor Cyan
    $end = (Get-Date).AddSeconds($StepSeconds); $seen = 0
    while ((Get-Date) -lt $end) { $v = Get-Pad; $seen = $seen -bor $v; if ($seen -and -not $v) { break }; Start-Sleep -Milliseconds 5 }
    # Tilting a stick may touch the next direction, which is not an error.
    $ok = if ($step[1] -ge 0x100000) { ($seen -band $step[1]) -and -not ($seen -band 0xFFFFF) } else { $seen -eq $step[1] }
    if (-not $ok) { $bad++ }
    $line = "$(if ($ok) { T 'ok' 'верно' } elseif ($seen) { T 'WRONG' 'НЕВЕРНО' } else { T 'NO PRESS' 'НЕТ НАЖАТИЯ' }): $($step[0]) -> $(Get-Names $seen)"
    Write-Host $line -ForegroundColor $(if ($ok) { 'Green' } else { 'Yellow' }); $result += $line
}
$result += T "result: $($steps.Count - $bad) of $($steps.Count) correct" "итог: верно $($steps.Count - $bad) из $($steps.Count)"
if ($Out) { $result | Out-File $Out -Encoding utf8 }
Write-Host "`n$($result[-1])" -ForegroundColor White
