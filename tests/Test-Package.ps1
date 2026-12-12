#Requires -Version 5.1
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName System.IO.Compression.FileSystem
$root = Split-Path $PSScriptRoot -Parent
$app = [Reflection.Assembly]::Load([IO.File]::ReadAllBytes("$root\GlideBar.exe"))
$updates = $app.GetType('GlideBar.Updates', $true)
$flags = [Reflection.BindingFlags]'Static,NonPublic'
$package = "$root\work\$([GlideBar.Distribution]::Package)"
$version = [version]$app.GetName().Version.ToString(3)
$bytes = [IO.File]::ReadAllBytes($package)
$asset = [Activator]::CreateInstance($app.GetType('GlideBar.Asset', $true))
$asset.Size = $bytes.LongLength
$asset.Digest = 'sha256:' + (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash
$verify = $updates.GetMethod('Verify', $flags)
$verify.Invoke($null, @($bytes, $asset))
$rejected = $false
try {
    $bytes[0] = $bytes[0] -bxor 1
    $verify.Invoke($null, @($bytes, $asset))
} catch [IO.InvalidDataException] {
    $rejected = $true
} finally {
    $bytes[0] = $bytes[0] -bxor 1
}
if (!$rejected) { throw '未拒绝损坏的文件。' }

$directory = [IO.Path]::Combine("$root\work", "package-" + [guid]::NewGuid().ToString('N'))
[IO.Compression.ZipFile]::ExtractToDirectory($package, $directory)
$ini = Join-Path $directory 'work\portable\AppData\Engine\Mods\glidebar.ini'
if ((Get-FileHash -LiteralPath $ini).Hash -ne (Get-FileHash "$root\preview\glidebar.ini").Hash) {
    throw '发布包未使用扩展的默认设置。'
}
$replace = $updates.GetMethod('ReplacePackage', $flags)
$locked = [IO.File]::OpenRead($ini)
try {
    $rejected = $false
    try { $replace.Invoke($null, @($directory, $bytes, $version)) }
    catch [IO.IOException] { $rejected = $true }
    if (!$rejected) { throw '文件占用时应当终止安装。' }
} finally { $locked.Dispose() }
foreach ($file in [GlideBar.Distribution]::Files) {
    if (!(Test-Path -LiteralPath (Join-Path $directory $file))) { throw "未恢复 $file" }
}
$replace.Invoke($null, @($directory, $bytes, $version))
foreach ($file in [GlideBar.Distribution]::Files) {
    $target = Join-Path $directory $file
    if (!(Test-Path -LiteralPath $target)) { throw "缺少 $file" }
}
if ((Get-FileHash "$directory\GlideBar.exe").Hash -ne (Get-FileHash "$root\GlideBar.exe").Hash) {
    throw '更新后程序与发布文件不同。'
}
Write-Output "GlideBar $version 发布包、SHA-256、文件占用恢复和安装文件检查通过。"
