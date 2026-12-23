# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the driver and an unsigned package in .\package. Does not change the system.
# -SelfTest: a test build in which selftest.ps1 presses the buttons. Never release it.
param([switch]$SelfTest)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$kit = "${env:ProgramFiles(x86)}\Windows Kits\10"
$bin = "$kit\bin\10.0.26100.0"
if (-not $env:LIBCLANG_PATH) { $env:LIBCLANG_PATH = "$env:ProgramFiles\LLVM\bin" }
function Invoke-Tool([string]$exe, [string[]]$arguments) {
    & $exe @arguments
    if ($LASTEXITCODE) { throw "$(Split-Path $exe -Leaf): exit code $LASTEXITCODE" }
}
$features = if ($SelfTest) { '--features', 'selftest' }
# The pinned version, always in the MSVC variant: the GNU one cannot build the driver.
$version = [regex]::Match((Get-Content rust-toolchain.toml -Raw), 'channel = "([^"]+)"').Groups[1].Value
Invoke-Tool "$env:USERPROFILE\.cargo\bin\rustup.exe" (@('run', '--install', "$version-x86_64-pc-windows-msvc", 'cargo', 'build', '--locked', '--release', '-p', 'switchpad', '--quiet') + $features)
$out = Join-Path $PSScriptRoot 'package'
if (-not (Test-Path $out)) { New-Item -ItemType Directory $out | Out-Null }
foreach ($name in 'switchpad.dll', 'switchpad.inf', 'switchpad.cat') {
    $file = Join-Path $out $name
    if (Test-Path $file) { Remove-Item $file }
}
Copy-Item target\x86_64-pc-windows-msvc\release\switchpad.dll $out
# wdk-build turns on the integrity check, which only accepts signatures that lead to Microsoft.
# A signed package catalog is enough for a user-mode driver.
$editbin = (Get-ChildItem "$env:ProgramFiles\Microsoft Visual Studio\*\*\VC\Tools\MSVC\*\bin\Hostx64\x64\editbin.exe", "${env:ProgramFiles(x86)}\Microsoft Visual Studio\*\*\VC\Tools\MSVC\*\bin\Hostx64\x64\editbin.exe" -ErrorAction SilentlyContinue | Select-Object -Last 1).FullName
if (-not $editbin) { throw 'editbin.exe not found. Install the C++ tools of Visual Studio.' }
Invoke-Tool $editbin @('/nologo', '/INTEGRITYCHECK:NO', '/RELEASE', "$out\switchpad.dll")
Copy-Item driver\switchpad.inx "$out\switchpad.inf"
Invoke-Tool "$bin\x64\stampinf.exe" @('-f', "$out\switchpad.inf", '-d', '*', '-a', 'amd64', '-u', '2.31.0', '-v', '*')
Invoke-Tool "$kit\Tools\10.0.26100.0\x64\infverif.exe" @('/v', '/u', "$out\switchpad.inf")
Invoke-Tool "$bin\x86\Inf2Cat.exe" @("/driver:$out", '/os:10_CO_X64,10_NI_X64,10_GE_X64', '/uselocaltime')
