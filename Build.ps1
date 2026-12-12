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
$package = Join-Path $work 'windhawk_setup_offline.exe'
$sha256 = '4D93016570F982326EEBDFC9068E924FF21F6448534EA32672BB4C1D52A8193B'

if (Get-Process -Name windhawk -ErrorAction SilentlyContinue) {
    throw '请在 Windhawk 退出后编译预览程序。'
}
if (!(Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw '未找到 Rust 工具链（cargo）。请先安装 rustup 与 MSVC 生成工具。'
}
if (!(Test-Path -LiteralPath $package -PathType Leaf)) {
    throw '请将 Windhawk 1.7.3 官方离线包 windhawk_setup_offline.exe 放入项目的 work 目录。'
}
if ((Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash -ne $sha256) {
    throw 'Windhawk 离线包的 SHA-256 与官方发布记录不符。'
}
if (!(Test-Path -LiteralPath "$portable\windhawk.exe") -or !(Test-Path -LiteralPath "$engine\64\windhawk.dll")) {
    $sevenZip = $null
    $cmd7z = Get-Command 7z.exe -ErrorAction SilentlyContinue
    if ($cmd7z) {
        $sevenZip = $cmd7z.Source
    } else {
        foreach ($candidate in @(
            'C:\Program Files\7-Zip\7z.exe',
            'C:\Program Files (x86)\7-Zip\7z.exe'
        )) {
            if (Test-Path -LiteralPath $candidate -PathType Leaf) {
                $sevenZip = $candidate
                break
            }
        }
    }
    if (!$sevenZip) { throw '未找到 7z.exe，请先安装 7-Zip。' }
    & $sevenZip x $package "-o$portable" 'Engine\*' 'windhawk.exe' -y
    if ($LASTEXITCODE) { throw '无法提取 Windhawk 便携运行组件。' }
}

New-Item -ItemType Directory -Force -Path $mods | Out-Null

Push-Location -LiteralPath $PSScriptRoot
try {
    & cargo build --release -p glidebar-mod
    if ($LASTEXITCODE) { throw 'Rust 任务栏扩展（glidebar-mod）编译失败。' }
} finally {
    Pop-Location
}

$builtDll = Join-Path $PSScriptRoot 'target\release\glidebar.dll'
if (!(Test-Path -LiteralPath $builtDll -PathType Leaf)) {
    throw '未生成 target\release\glidebar.dll。'
}

Copy-Item -LiteralPath $builtDll -Destination "$mods\glidebar.dll" -Force
Copy-Item -LiteralPath "$PSScriptRoot\preview\windhawk.ini" -Destination $portable -Force
Copy-Item -LiteralPath "$PSScriptRoot\preview\engine.ini" -Destination $engine -Force
Copy-Item -LiteralPath "$PSScriptRoot\preview\application.ini" -Destination "$portable\AppData\settings.ini" -Force
Copy-Item -LiteralPath "$PSScriptRoot\preview\processes.ini" -Destination "$data\settings.ini" -Force
Copy-Item -LiteralPath "$PSScriptRoot\preview\glidebar.ini" -Destination "$data\Mods\glidebar.ini" -Force

if ($Diagnostics) {
    $iniPath = "$data\Mods\glidebar.ini"
    $content = Get-Content -LiteralPath $iniPath -Raw
    $updated = $content -replace '(?m)^diagnostics=.*$', 'diagnostics=1'
    if ($updated -eq $content -and $updated -notmatch '(?m)^diagnostics=1$') {
        $updated = $updated.TrimEnd() + "`r`ndiagnostics=1`r`n"
    }
    [IO.File]::WriteAllText($iniPath, $updated, [Text.UTF8Encoding]::new($false))
}

Write-Output "已编译 $mods\glidebar.dll"
& (Join-Path $PSScriptRoot 'Build-UI.ps1')
