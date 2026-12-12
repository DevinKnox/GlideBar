#Requires -Version 5.1
[CmdletBinding()]
param([switch]$Diagnostics)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$work = Join-Path $PSScriptRoot 'work'
$portable = Join-Path $work 'portable'
$engine = Join-Path $portable 'Engine\$R1'
$data = Join-Path $portable 'AppData\Engine'
$mods = Join-Path $data 'Mods\64'
$compiler = Join-Path $portable 'Compiler\bin\clang++.exe'
$package = Join-Path $work 'windhawk_setup_offline.exe'
$sha256 = '4D93016570F982326EEBDFC9068E924FF21F6448534EA32672BB4C1D52A8193B'

if (Get-Process -Name windhawk -ErrorAction SilentlyContinue) {
    throw '请在 Windhawk 退出后编译预览程序。'
}
if (!(Test-Path -LiteralPath $package -PathType Leaf)) {
    throw '请将 Windhawk 1.7.3 官方离线包 windhawk_setup_offline.exe 放入项目的 work 目录。'
}
if ((Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash -ne $sha256) {
    throw 'Windhawk 离线包的 SHA-256 与官方发布记录不符。'
}
if (!(Test-Path -LiteralPath $compiler) -or !(Test-Path -LiteralPath "$portable\windhawk.exe")) {
    & 7z.exe x $package "-o$portable" 'Compiler\*' 'Engine\*' 'windhawk.exe' -y
    if ($LASTEXITCODE) { throw '无法提取 Windhawk 便携组件。' }
}

New-Item -ItemType Directory -Force -Path $mods | Out-Null
$beforeTemp, $beforeTmp = $env:TEMP, $env:TMP
try {
    $env:TEMP = $env:TMP = $work
    & $compiler "@$PSScriptRoot\preview\mod.rsp" "$engine\64\windhawk.lib" `
        "$PSScriptRoot\glidebar.wh.cpp" -o "$work\glidebar.dll"
    if ($LASTEXITCODE) { throw 'GlideBar 编译失败。' }
} finally {
    $env:TEMP, $env:TMP = $beforeTemp, $beforeTmp
}

$libs = Join-Path $portable 'Compiler\x86_64-w64-mingw32\bin'
Copy-Item -LiteralPath "$libs\libc++.dll" -Destination "$mods\libc++.whl"
Copy-Item -LiteralPath "$libs\libunwind.dll" -Destination "$mods\libunwind.whl"
Copy-Item -LiteralPath "$libs\windhawk-mod-shim.dll", "$work\glidebar.dll" -Destination $mods
Copy-Item -LiteralPath "$PSScriptRoot\preview\windhawk.ini" -Destination $portable
Copy-Item -LiteralPath "$PSScriptRoot\preview\engine.ini" -Destination $engine
Copy-Item -LiteralPath "$PSScriptRoot\preview\application.ini" -Destination "$portable\AppData\settings.ini"
Copy-Item -LiteralPath "$PSScriptRoot\preview\processes.ini" -Destination "$data\settings.ini"
Copy-Item -LiteralPath "$PSScriptRoot\preview\glidebar.ini" -Destination "$data\Mods\glidebar.ini"
if ($Diagnostics) {
    if (!('GlideBar.BuildOptions' -as [type])) {
        Add-Type -TypeDefinition @'
using System.Runtime.InteropServices;
namespace GlideBar {
    public static class BuildOptions {
        [DllImport("kernel32.dll", CharSet=CharSet.Unicode)]
        public static extern bool WritePrivateProfileString(string section, string key, string value, string file);
    }
}
'@
    }
    if (![GlideBar.BuildOptions]::WritePrivateProfileString('Settings', 'diagnostics', '1', "$data\Mods\glidebar.ini")) {
        throw '无法启用预览诊断。'
    }
}
Write-Output "已编译 $mods\glidebar.dll"
& (Join-Path $PSScriptRoot 'Build-UI.ps1')
