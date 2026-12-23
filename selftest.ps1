# SPDX-License-Identifier: GPL-3.0-or-later
# For the test build (build.ps1 -SelfTest). Presses Home and the D-pad itself and counts
# how many screen pixels changed after each press. Never presses A.
param(
    # 0 as released, 1 continuous reports, 2 answers to state requests, 4 Xbox controller IDs. They add up.
    [int[]]$Variants = @(0, 1, 2, 4, 7),
    # Only check the connection, send nothing.
    [switch]$Check
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
[void][Windows.Gaming.UI.GameBar, Windows.Gaming.UI, ContentType = WindowsRuntime]
Add-Type -ReferencedAssemblies System.Drawing @'
using System;
using System.ComponentModel;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
public static class Pad {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern SafeFileHandle CreateFile(string name, uint access, uint share, IntPtr sa, uint mode, uint flags, IntPtr t);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool WriteFile(SafeFileHandle h, byte[] data, int len, out int done, IntPtr o);
    [DllImport("hid.dll")] static extern bool HidD_GetPreparsedData(SafeFileHandle h, out IntPtr p);
    [DllImport("hid.dll")] static extern bool HidD_FreePreparsedData(IntPtr p);
    [DllImport("hid.dll")] static extern int HidP_GetCaps(IntPtr p, ushort[] caps);
    [DllImport("hid.dll")] static extern int HidP_GetValueCaps(int type, byte[] caps, ref ushort count, IntPtr p);
    [DllImport("xinput1_4.dll", EntryPoint = "#108")] static extern uint CapsEx(uint one, uint user, uint flags, byte[] caps);
    [DllImport("xinput1_4.dll")] static extern uint XInputGetState(uint user, byte[] state);
    static SafeFileHandle Open(string path) {
        var h = CreateFile(path, 0xC0000000, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
        if (h.IsInvalid) throw new Win32Exception();
        return h;
    }
    public static string Describe(string path) {
        using (var h = Open(path)) {
            IntPtr p; if (!HidD_GetPreparsedData(h, out p)) throw new Win32Exception();
            var caps = new ushort[32]; HidP_GetCaps(p, caps);
            ushort n = 64; var v = new byte[72 * 64]; HidP_GetValueCaps(1, v, ref n, p); HidD_FreePreparsedData(p);
            var ids = ""; for (int i = 0; i < n; i++) ids += v[72 * i + 2].ToString("X2") + " ";
            return "output length " + caps[3] + ", output reports " + ids;
        }
    }
    public static void Send(string path, byte[] command) {
        var data = new byte[64]; data[0] = 0x82; data[1] = 0x53; data[2] = 0x50; data[3] = 0x54; data[4] = 0x21;
        command.CopyTo(data, 5);
        using (var h = Open(path)) { int done; if (!WriteFile(h, data, 64, out done, IntPtr.Zero)) throw new Win32Exception(); }
    }
    public static int Diff(Bitmap a, Bitmap b) {
        var r = new Rectangle(0, 0, a.Width, a.Height); int n = 0;
        var x = a.LockBits(r, ImageLockMode.ReadOnly, PixelFormat.Format32bppRgb); var y = b.LockBits(r, ImageLockMode.ReadOnly, PixelFormat.Format32bppRgb);
        var p = new int[a.Width]; var q = new int[a.Width];
        for (int i = 0; i < a.Height; i++) {
            Marshal.Copy(x.Scan0 + i * x.Stride, p, 0, a.Width); Marshal.Copy(y.Scan0 + i * y.Stride, q, 0, a.Width);
            for (int j = 0; j < a.Width; j++) if ((p[j] & 0xFFFFFF) != (q[j] & 0xFFFFFF)) n++;
        }
        a.UnlockBits(x); b.UnlockBits(y); return n;
    }
    public static string Ids() {
        var s = "";
        for (uint i = 0; i < 4; i++) { var c = new byte[64]; if (CapsEx(1, i, 0, c) == 0) s += string.Format("{0}={1:X4}:{2:X4} ", i, BitConverter.ToUInt16(c, 20), BitConverter.ToUInt16(c, 22)); }
        return s == "" ? "none" : s;
    }
    public static int Buttons() { int b = 0; for (uint i = 0; i < 4; i++) { var s = new byte[16]; if (XInputGetState(i, s) == 0) b |= BitConverter.ToUInt16(s, 4); } return b; }
}
'@
$id = (Get-PnpDevice -PresentOnly | Where-Object InstanceId -like 'HID\VID_057E&PID_2009\*').InstanceId
if (-not $id) { throw 'The controller is not connected in S mode.' }
$path = '\\?\' + ($id -replace '\\', '#') + '#{4d1e55b2-f16f-11cf-88cb-001111000030}'
"$([Pad]::Describe($path)); XInput: $([Pad]::Ids())"
if ($Check) { return }

function Write-Line($t) { "$(Get-Date -Format HH:mm:ss.fff) $t" }
function Send-Button([int[]]$b, [int]$ms = 120) { [Pad]::Send($path, [byte[]](@(1) + $b + @(($ms -band 255), ($ms -shr 8)))) }
$home1 = 0, 0x10, 0; $down = 0, 0, 1; $right = 0, 0, 4
function Test-Open { [Windows.Gaming.UI.GameBar]::IsInputRedirected }
function Wait-Open([bool]$want) { $end = (Get-Date).AddSeconds(4); while ((Test-Open) -ne $want -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 50 }; (Test-Open) -eq $want }
# How many pixels changed. The screenshots stay in memory and are never saved.
$area = [Windows.Forms.Screen]::PrimaryScreen.Bounds
function Get-Shot {
    $b = [Drawing.Bitmap]::new($area.Width, $area.Height); $g = [Drawing.Graphics]::FromImage($b)
    $g.CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size); $g.Dispose(); $b
}
$result = @()
try {
    foreach ($v in $Variants) {
        if (Test-Open) { throw 'Game Bar is already open.' }
        [Pad]::Send($path, [byte[]](2, $v))
        Start-Sleep -Seconds 4
        Write-Line "variant $v, XInput: $([Pad]::Ids())"
        # The driver answers: a press outside Game Bar must show up in XInput.
        Send-Button $right 300; Start-Sleep -Milliseconds 120
        $seen = [Pad]::Buttons() -band 8; Start-Sleep -Milliseconds 500
        Send-Button $home1
        $opened = Wait-Open $true; Start-Sleep -Milliseconds 1200
        $closed = $null; $noise = 0; $changes = @()
        if ($opened) {
            $old = Get-Shot; Start-Sleep -Milliseconds 600; $new = Get-Shot
            $noise = [Pad]::Diff($old, $new); $old.Dispose(); $old = $new
            foreach ($b in $right, $right, $right, $down, $down) {
                Send-Button $b; Start-Sleep -Milliseconds 600; $new = Get-Shot
                $changes += [Pad]::Diff($old, $new); $old.Dispose(); $old = $new
            }
            $old.Dispose()
            Send-Button $home1; $closed = Wait-Open $false; Start-Sleep -Milliseconds 500
        }
        $result += [pscustomobject]@{ Variant = $v; XInput = [bool]$seen; Opened = $opened; Noise = $noise; Changes = ($changes -join " "); Closed = $closed }
        if ($opened -and -not $closed) { throw 'Game Bar did not close.' }
    }
} finally {
    [Pad]::Send($path, [byte[]](2, 0))
    $result | Format-Table -AutoSize | Out-String
}
