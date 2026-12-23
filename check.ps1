# SPDX-License-Identifier: GPL-3.0-or-later
# Read only: which devices Windows sees and whether input reaches XInput.
param([int]$Seconds = 10)
function T($en, $ru) { if ((Get-UICulture).Name -like 'ru*') { $ru } else { $en } }
Get-PnpDevice -PresentOnly | Where-Object { $_.InstanceId -match 'VID_057E&PID_2009' -or ($_.HardwareID -match 'SwitchPad_Gamepad|VID_1209&PID_0001') } |
    ForEach-Object {
        $p = Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName DEVPKEY_Device_ProblemCode, DEVPKEY_Device_DriverInfPath, DEVPKEY_Device_Stack
        [pscustomobject]@{
            Name = $_.FriendlyName; Status = $_.Status; Id = $_.InstanceId
            Problem = $p[0].Data; Inf = $p[1].Data; Stack = ($p[2].Data -join ' > ')
        }
    } | Format-List
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class XInput {
    [StructLayout(LayoutKind.Sequential)] public struct State {
        public uint Packet; public ushort Buttons; public byte LT, RT; public short LX, LY, RX, RY;
    }
    // Undocumented call that SDL uses too: 20 bytes of regular data, then VID and PID.
    [DllImport("xinput1_4.dll", EntryPoint = "#108")]
    public static extern uint CapabilitiesEx(uint one, uint user, uint flags, byte[] caps);
    [DllImport("xinput1_4.dll", EntryPoint = "#100")]
    public static extern uint GetState(uint user, out State state);
}
'@
foreach ($user in 0..3) {
    $caps = New-Object byte[] 64
    if ([XInput]::CapabilitiesEx(1, $user, 0, $caps) -eq 0) {
        'XInput {0}: VID {1:X4} PID {2:X4}' -f $user, [BitConverter]::ToUInt16($caps, 20), [BitConverter]::ToUInt16($caps, 22)
    }
}
T "Press buttons, $Seconds s..." "Нажимайте кнопки, $Seconds с..."
$last = @{}
$end = (Get-Date).AddSeconds($Seconds)
while ((Get-Date) -lt $end) {
    foreach ($user in 0..3) {
        $s = New-Object XInput+State
        if ([XInput]::GetState($user, [ref]$s) -eq 0 -and $last[$user] -ne $s.Buttons) {
            $last[$user] = $s.Buttons
            'XInput {0}: {1:X4}' -f $user, $s.Buttons
        }
    }
    Start-Sleep -Milliseconds 10
}
