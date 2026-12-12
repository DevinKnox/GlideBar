#Requires -Version 5.1
[CmdletBinding()]
param([ValidateRange(0, 86400)][int]$Seconds = 0)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$portable = Join-Path $PSScriptRoot 'work\portable'
$exe = Join-Path $portable 'windhawk.exe'
$dll = Join-Path $portable 'AppData\Engine\Mods\64\glidebar.dll'
if (Get-Process -Name windhawk -ErrorAction SilentlyContinue) {
    throw 'Windhawk 正在运行。请通过现有 Windhawk 加载 GlideBar，或退出后使用独立预览。'
}

$needsBuild = !(Test-Path -LiteralPath $dll)
if (!$needsBuild) {
    $dllTime = (Get-Item -LiteralPath $dll).LastWriteTimeUtc
    $latestSrc = Get-ChildItem -Path "$PSScriptRoot\crates\glidebar-core\src", "$PSScriptRoot\crates\glidebar-mod\src" -Filter '*.rs' -File -Recurse |
        Sort-Object LastWriteTimeUtc -Descending |
        Select-Object -First 1
    if ($latestSrc -and $latestSrc.LastWriteTimeUtc -gt $dllTime) {
        $needsBuild = $true
    }
}
if ($needsBuild) {
    & "$PSScriptRoot\Build.ps1"
}
if (!(Test-Path -LiteralPath $exe) -or !(Test-Path -LiteralPath "$portable\windhawk.ini")) {
    throw '便携目录缺少启动文件，请运行 Build.ps1。'
}

if (!('GlideBar.Preview' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace GlideBar {
    public static class Preview {
        [StructLayout(LayoutKind.Sequential)]
        struct AppBarData {
            public int size;
            public IntPtr window;
            public uint callback, edge;
            public int left, top, right, bottom;
            public IntPtr value;
        }
        [DllImport("user32.dll", CharSet=CharSet.Unicode)]
        static extern IntPtr FindWindow(string name, string title);
        [DllImport("user32.dll", CharSet=CharSet.Unicode)]
        static extern IntPtr GetProp(IntPtr window, string name);
        [DllImport("shell32.dll")]
        static extern UIntPtr SHAppBarMessage(uint message, ref AppBarData data);
        static IntPtr Taskbar() {
            var h = FindWindow("Shell_TrayWnd", null);
            if (h == IntPtr.Zero) throw new InvalidOperationException("无法访问当前桌面的任务栏。");
            return h;
        }
        public static int Phase() { return GetProp(Taskbar(), "GlideBar.Phase").ToInt32(); }
        public static int State() {
            var d = new AppBarData { size = Marshal.SizeOf(typeof(AppBarData)), window = Taskbar() };
            return (int)SHAppBarMessage(4, ref d).ToUInt32();
        }
        public static void Change(int state) {
            var d = new AppBarData { size = Marshal.SizeOf(typeof(AppBarData)), window = Taskbar(), value = new IntPtr(state) };
            SHAppBarMessage(10, ref d);
            if (State() != state) throw new InvalidOperationException("系统未应用任务栏设置。");
        }
    }
}
'@
}

$before = [GlideBar.Preview]::State()
if ([GlideBar.Preview]::Phase()) { throw 'GlideBar 已经在当前桌面运行。' }
$process = $null
try {
    if (($before -band 1) -eq 0) {
        [GlideBar.Preview]::Change($before -bor 1)
        Start-Sleep -Milliseconds 650
    }
    $process = Start-Process -FilePath $exe -ArgumentList '-tray-only' -WorkingDirectory $portable -WindowStyle Hidden -PassThru
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    while ([GlideBar.Preview]::Phase() -lt 2) {
        if ($process.HasExited) { throw '便携版 Windhawk 已退出。' }
        if ([DateTime]::UtcNow -ge $deadline) {
            throw 'GlideBar 无法启动。请检查系统动画、主屏幕任务栏位置、调试符号下载及 Windows 版本。'
        }
        Start-Sleep -Milliseconds 100
    }
    Write-Host 'GlideBar 正在运行。将鼠标移至屏幕底部即可显示任务栏。'
    if ($Seconds -gt 0) {
        [void]$process.WaitForExit($Seconds * 1000)
    } else {
        Write-Host '返回此窗口按 Enter 退出预览并恢复任务栏设置。'
        while (!$process.HasExited) {
            if ([Console]::KeyAvailable -and [Console]::ReadKey($true).Key -eq 'Enter') { break }
            Start-Sleep -Milliseconds 100
        }
    }
} finally {
    try {
        if ($null -ne $process -and !$process.HasExited) {
            $exit = Start-Process -FilePath $exe -ArgumentList '-exit','-wait' -WorkingDirectory $portable -WindowStyle Hidden -PassThru
            if (!$exit.WaitForExit(10000) -or !$process.WaitForExit(3000)) {
                throw "便携版 Windhawk 未能在时限内退出。请运行 `"$exe`" -exit -wait，或在任务管理器中结束该路径对应的 windhawk.exe。"
            }
        }
    } finally {
        if ([GlideBar.Preview]::State() -ne $before) { [GlideBar.Preview]::Change($before) }
    }
}
Write-Host '预览已结束，任务栏设置已经恢复。'
