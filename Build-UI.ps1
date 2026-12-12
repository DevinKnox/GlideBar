#Requires -Version 5.1
[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$projectRoot = $PSScriptRoot
$builtExe = Join-Path $projectRoot 'target\release\GlideBar.exe'
$destinationFile = Join-Path $projectRoot 'GlideBar.exe'

if (!(Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw '未找到 Rust 工具链（cargo）。请先安装 rustup 与 Windows SDK。'
}

Push-Location -LiteralPath $projectRoot
try {
    & cargo build --release -p glidebar-app
    if ($LASTEXITCODE -ne 0) {
        throw 'Rust 设置界面（glidebar-app）编译失败。'
    }
} finally {
    Pop-Location
}

if (!(Test-Path -LiteralPath $builtExe -PathType Leaf)) {
    throw '界面编译器没有生成 target\release\GlideBar.exe。'
}

Copy-Item -LiteralPath $builtExe -Destination $destinationFile -Force
Write-Output "已编译 $destinationFile"
