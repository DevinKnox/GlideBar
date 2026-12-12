#Requires -Version 5.1
[CmdletBinding()]
param([string]$Tag)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName System.IO.Compression.FileSystem
Add-Type -AssemblyName System.IO.Compression
$root = $PSScriptRoot
$app = [Reflection.Assembly]::Load([IO.File]::ReadAllBytes("$root\GlideBar.exe"))
$version = $app.GetName().Version.ToString(3)
if ($Tag -and $Tag -cne "v$version") { throw "标签 $Tag 与程序版本 v$version 不符。" }
if (!(Select-String -LiteralPath "$root\glidebar.wh.cpp" -Pattern "^// @version\s+$([regex]::Escape($version))$") -or
    !(Select-String -LiteralPath "$root\preview\mod.rsp" -SimpleMatch "L\`"$version\`"")) {
    throw '任务栏扩展和设置程序版本不一致。'
}
$files = [GlideBar.Distribution]::Files
$output = Join-Path $root "work\$([GlideBar.Distribution]::Package)"
$sources = [ordered]@{}
foreach ($name in $files) { $sources[$name] = Join-Path $root $name }
$sources['work/portable/AppData/Engine/Mods/glidebar.ini'] = "$root\preview\glidebar.ini"
$sources['work/portable/AppData/settings.ini'] = "$root\preview\application.ini"
$sources['work/portable/AppData/Engine/settings.ini'] = "$root\preview\processes.ini"
$sources['distribution/LICENSE'] = "$root\LICENSE"
$sources['distribution/README.md'] = "$root\README.md"
$sources['distribution/LLVM-LICENSE.txt'] = "$root\work\portable\Compiler\LICENSE.TXT"
$mingw = "$root\work\portable\Compiler\x86_64-w64-mingw32\share\mingw32"
foreach ($license in Get-ChildItem -LiteralPath $mingw -Filter 'COPYING*' -File) {
    $sources["distribution/$($license.Name)"] = $license.FullName
}
$stream = [IO.File]::Create($output)
try {
    $zip = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($entry in $sources.GetEnumerator()) {
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $entry.Value, $entry.Key)
        }
    } finally { $zip.Dispose() }
} finally { $stream.Dispose() }
Get-FileHash -LiteralPath $output -Algorithm SHA256
