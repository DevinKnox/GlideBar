#Requires -Version 5.1
[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$projectRoot = $PSScriptRoot
$workDirectory = Join-Path $projectRoot 'work'
$uiDirectory = Join-Path $projectRoot 'ui'
$xamlFile = Join-Path $uiDirectory 'MainWindow.xaml'
$manifestFile = Join-Path $uiDirectory 'app.manifest'
$outputFile = Join-Path $workDirectory 'GlideBar.exe'
$destinationFile = Join-Path $projectRoot 'GlideBar.exe'

if (!(Test-Path -LiteralPath $uiDirectory -PathType Container)) {
    throw '项目缺少 ui 目录。'
}
if (!(Test-Path -LiteralPath $xamlFile -PathType Leaf)) {
    throw '项目缺少 ui\MainWindow.xaml。'
}
if (!(Test-Path -LiteralPath $manifestFile -PathType Leaf)) {
    throw '项目缺少 ui\app.manifest。'
}

$sourceFiles = @(
    Get-ChildItem -LiteralPath $uiDirectory -Filter '*.cs' -File |
        Sort-Object -Property FullName |
        Select-Object -ExpandProperty FullName
)
if ($sourceFiles.Count -eq 0) {
    throw 'ui 目录中没有 .cs 源文件。'
}

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (!(Test-Path -LiteralPath $vswhere -PathType Leaf)) {
    throw '无法找到 Visual Studio Installer 的 vswhere.exe。'
}

$compiler = @(
    & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.Roslyn.Compiler -find 'MSBuild\**\Bin\Roslyn\csc.exe'
)
if ($LASTEXITCODE -ne 0) {
    throw 'vswhere.exe 无法定位 Roslyn。'
}
if ($compiler.Count -ne 1 -or !(Test-Path -LiteralPath $compiler[0] -PathType Leaf)) {
    throw 'Visual Studio 或 Build Tools 中缺少 Roslyn csc.exe。'
}
$compiler = $compiler[0]

$frameworkDirectory = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319'
if (!(Test-Path -LiteralPath $frameworkDirectory -PathType Container)) {
    throw '无法找到 .NET Framework64 4.0.30319 运行时目录。'
}

$references = @(
    (Join-Path $frameworkDirectory 'mscorlib.dll'),
    (Join-Path $frameworkDirectory 'WPF\PresentationFramework.dll'),
    (Join-Path $frameworkDirectory 'WPF\PresentationCore.dll'),
    (Join-Path $frameworkDirectory 'WPF\WindowsBase.dll'),
    (Join-Path $frameworkDirectory 'System.Xaml.dll'),
    (Join-Path $frameworkDirectory 'System.Xml.dll'),
    (Join-Path $frameworkDirectory 'System.Core.dll'),
    (Join-Path $frameworkDirectory 'System.dll'),
    (Join-Path $frameworkDirectory 'System.Net.Http.dll'),
    (Join-Path $frameworkDirectory 'System.Runtime.Serialization.dll'),
    (Join-Path $frameworkDirectory 'System.Windows.Forms.dll'),
    (Join-Path $frameworkDirectory 'System.Drawing.dll'),
    (Join-Path $frameworkDirectory 'System.IO.Compression.dll'),
    (Join-Path $frameworkDirectory 'System.IO.Compression.FileSystem.dll'),
    (Join-Path $frameworkDirectory 'System.Security.dll')
)
$missingReferences = @(
    $references | Where-Object { !(Test-Path -LiteralPath $_ -PathType Leaf) }
)
if ($missingReferences.Count -gt 0) {
    throw "缺少系统程序集`n$($missingReferences -join "`n")"
}

New-Item -ItemType Directory -Force -Path $workDirectory | Out-Null

$arguments = @(
    '/noconfig',
    '/nologo',
    '/codepage:65001',
    '/nostdlib+',
    '/target:winexe',
    '/platform:x64',
    '/optimize+',
    '/utf8output',
    '/warnaserror+'
)
foreach ($reference in $references) {
    $arguments += "/reference:$reference"
}
$arguments += "/out:$outputFile"
$arguments += "/resource:$xamlFile,GlideBar.MainWindow.xaml"
$arguments += "/win32manifest:$manifestFile"
$arguments += $sourceFiles

$previousTemp = $env:TEMP
$previousTmp = $env:TMP
$env:TEMP = $workDirectory
$env:TMP = $workDirectory
try {
    Push-Location -LiteralPath $workDirectory
    try {
        & $compiler $arguments
        $compilerExitCode = $LASTEXITCODE
    } finally {
        Pop-Location
    }
} finally {
    $env:TEMP = $previousTemp
    $env:TMP = $previousTmp
}

if ($compilerExitCode -ne 0) {
    throw '界面编译失败。'
}
if (!(Test-Path -LiteralPath $outputFile -PathType Leaf)) {
    throw '界面编译器没有生成 GlideBar.exe。'
}

Move-Item -LiteralPath $outputFile -Destination $destinationFile -Force
Write-Output "已编译 $destinationFile"
