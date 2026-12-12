#Requires -Version 5.1
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName System.IO.Compression.FileSystem

$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root 'GlideBar.exe'
$manifest = (& $exe --print-manifest) | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw '无法读取 GlideBar.exe 发布清单。' }

$version = [string]$manifest.version
$package = Join-Path $root "work\$($manifest.package)"
$bytes = [IO.File]::ReadAllBytes($package)
$digest = 'sha256:' + (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash

# 1. 验证正常发布包 SHA-256 与大小
& $exe --verify-package $package $digest $bytes.LongLength
if ($LASTEXITCODE -ne 0) { throw '合法发布包未通过校验。' }

# 2. 翻转首字节验证损坏包被拒绝
$corrupted = Join-Path $root ("work\corrupted-" + [guid]::NewGuid().ToString('N') + '.zip')
try {
    $bytes[0] = $bytes[0] -bxor 1
    [IO.File]::WriteAllBytes($corrupted, $bytes)
    $bytes[0] = $bytes[0] -bxor 1
    & $exe --verify-package $corrupted $digest $bytes.LongLength 2>$null
    if ($LASTEXITCODE -eq 0) { throw '未拒绝损坏的文件。' }
} finally {
    if (Test-Path -LiteralPath $corrupted) { Remove-Item -LiteralPath $corrupted -Force }
}

# 3. 解压检查默认配置与 HideTrayIcon=1
$directory = [IO.Path]::Combine("$root\work", "package-" + [guid]::NewGuid().ToString('N'))
[IO.Compression.ZipFile]::ExtractToDirectory($package, $directory)
$ini = Join-Path $directory 'work\portable\AppData\Engine\Mods\glidebar.ini'
if ((Get-FileHash -LiteralPath $ini).Hash -ne (Get-FileHash "$root\preview\glidebar.ini").Hash) {
    throw '发布包未使用扩展的默认设置。'
}
$appIni = Join-Path $directory 'work\portable\AppData\settings.ini'
if (!(Select-String -LiteralPath $appIni -Pattern '^HideTrayIcon=1$')) {
    throw '发布包未隐藏便携版 Windhawk 托盘图标。'
}

# 4. 文件占用时终止替换并完整回滚
$locked = [IO.File]::Open($ini, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
try {
    & $exe --replace-package $directory $package $version 2>$null
    if ($LASTEXITCODE -eq 0) { throw '文件占用时应当终止安装。' }
} finally {
    $locked.Dispose()
}
foreach ($file in $manifest.files) {
    if (!(Test-Path -LiteralPath (Join-Path $directory $file))) { throw "未恢复 $file" }
}

# 5. 解锁后正常替换并核对文件
& $exe --replace-package $directory $package $version
if ($LASTEXITCODE -ne 0) { throw '正常替换更新包失败。' }
foreach ($file in $manifest.files) {
    $target = Join-Path $directory $file
    if (!(Test-Path -LiteralPath $target)) { throw "缺少 $file" }
}
if ((Get-FileHash "$directory\GlideBar.exe").Hash -ne (Get-FileHash $exe).Hash) {
    throw '更新后程序与发布文件不同。'
}

Write-Output "GlideBar $version 发布包、SHA-256、HideTrayIcon、文件占用恢复和安装文件检查通过。"
