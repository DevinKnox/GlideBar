#Requires -Version 5.1
[CmdletBinding()]
param([string]$Tag)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName System.IO.Compression.FileSystem
Add-Type -AssemblyName System.IO.Compression

function Invoke-GlideBarCli {
    param(
        [Parameter(Mandatory)][string]$FilePath,
        [Parameter(Mandatory)][string[]]$Arguments
    )
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $FilePath
    $psi.Arguments = ($Arguments | ForEach-Object { '"' + ($_ -replace '"', '\"') + '"' }) -join ' '
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8

    $proc = [System.Diagnostics.Process]::new()
    $proc.StartInfo = $psi
    try {
        [void]$proc.Start()
        $stdoutTask = $proc.StandardOutput.ReadToEndAsync()
        $stderrTask = $proc.StandardError.ReadToEndAsync()
        $proc.WaitForExit()
        [pscustomobject]@{
            ExitCode = $proc.ExitCode
            StdOut   = $stdoutTask.GetAwaiter().GetResult()
            StdErr   = $stderrTask.GetAwaiter().GetResult()
        }
    } finally {
        $proc.Dispose()
    }
}

$root = $PSScriptRoot
$exe = Join-Path $root 'GlideBar.exe'
if (!(Test-Path -LiteralPath $exe -PathType Leaf)) {
    throw '缺少 GlideBar.exe，请先运行 Build.ps1。'
}

$manifestRes = Invoke-GlideBarCli -FilePath $exe -Arguments @('--print-manifest')
if ($manifestRes.ExitCode -ne 0 -or [string]::IsNullOrWhiteSpace($manifestRes.StdOut)) {
    throw "无法从 GlideBar.exe 读取发布清单（ExitCode=$($manifestRes.ExitCode)）：$($manifestRes.StdErr)"
}
$manifest = $manifestRes.StdOut | ConvertFrom-Json
$version = [string]$manifest.version
$verInfo = (Get-Item -LiteralPath $exe).VersionInfo
$peVersion = "$($verInfo.FileMajorPart).$($verInfo.FileMinorPart).$($verInfo.FileBuildPart)"
if ($verInfo.ProductName -cne 'GlideBar' -or $peVersion -cne $version) {
    throw "PE 版本资源（$($verInfo.ProductName) $peVersion）与内部版本 $version 不一致。"
}
if ($Tag -and $Tag -cne "v$version") { throw "标签 $Tag 与程序版本 v$version 不符。" }

if (!(Select-String -LiteralPath "$root\Cargo.toml" -Pattern "^version\s*=\s*`"$([regex]::Escape($version))`"$") -or
    !(Select-String -LiteralPath "$root\glidebar.wh.cpp" -Pattern "^// @version\s+$([regex]::Escape($version))$") -or
    !(Select-String -LiteralPath "$root\preview\glidebar.ini" -Pattern "^Version=$([regex]::Escape($version))$")) {
    throw 'Cargo 工作区、任务栏扩展和设置程序版本不一致。'
}

$output = Join-Path $root "work\$($manifest.package)"
$sources = [ordered]@{}
foreach ($name in $manifest.files) { $sources[$name] = Join-Path $root $name }
$sources['work/portable/AppData/Engine/Mods/glidebar.ini'] = "$root\preview\glidebar.ini"
$sources['work/portable/AppData/settings.ini'] = "$root\preview\application.ini"
$sources['work/portable/AppData/Engine/settings.ini'] = "$root\preview\processes.ini"
$sources['distribution/LICENSE'] = "$root\LICENSE"
$sources['distribution/README.md'] = "$root\README.md"

foreach ($entry in $sources.GetEnumerator()) {
    if (!(Test-Path -LiteralPath $entry.Value -PathType Leaf)) {
        throw "缺少打包文件：$($entry.Value)"
    }
}

New-Item -ItemType Directory -Force -Path (Split-Path $output -Parent) | Out-Null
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
