#Requires -Version 7.0

<#
.SYNOPSIS
只读观测 Windows 11 主屏幕、自动隐藏任务栏和指定顶层窗口。
.DESCRIPTION
默认输出一次真实系统快照。指定 DurationSeconds 后采样，只输出有意义的状态变化。
采样期间工作区边界、指定窗口高度或自动隐藏状态发生变化时立即失败。
.EXAMPLE
pwsh -File .\tests\Observe-Taskbar.ps1 -DurationSeconds 15 -EdgePixels 8 -Hwnd 0x00123456
#>

[CmdletBinding()]
param(
    [string]$Hwnd,
    [ValidateRange(0, 300)][double]$DurationSeconds = 0,
    [ValidateRange(8, 1000)][int]$IntervalMilliseconds = 16,
    [ValidateRange(1, 32)][int]$EdgePixels = 8
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not [double]::IsFinite($DurationSeconds)) { throw "DurationSeconds 必须是有限数值。" }

if ($null -eq ('GlideBar.Observation.Native' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace GlideBar.Observation {
[StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
[StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
[StructLayout(LayoutKind.Sequential)] public struct MONITORINFO { public uint cbSize; public RECT rcMonitor; public RECT rcWork; public uint dwFlags; }
[StructLayout(LayoutKind.Sequential)] public struct APPBARDATA {
    public uint cbSize; public IntPtr hWnd; public uint uCallbackMessage; public uint uEdge; public RECT rc; public IntPtr lParam;
}
public static class Native {
    public const uint MonitorDefaultToPrimary = 1;
    public const uint GetAncestorRoot = 2;
    public const uint AutoHide = 1;
    [DllImport("user32.dll", SetLastError = true)] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll", SetLastError = true)] public static extern IntPtr MonitorFromPoint(POINT point, uint flags);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool GetMonitorInfo(IntPtr monitor, ref MONITORINFO info);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern IntPtr FindWindow(string className, string windowName);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool GetWindowRect(IntPtr window, out RECT rect);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool GetCursorPos(out POINT point);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool IsWindow(IntPtr window);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll", SetLastError = true)] public static extern IntPtr GetAncestor(IntPtr window, uint flags);
    [DllImport("shell32.dll", SetLastError = true)] public static extern UIntPtr SHAppBarMessage(uint message, ref APPBARDATA data);
}
}
'@
}
function Stop-Win32Error([string]$Operation) {
    throw "$Operation，Win32 错误码为 $([Runtime.InteropServices.Marshal]::GetLastWin32Error())。"
}
function Convert-Hwnd([string]$Text) {
    $trimmed = $Text.Trim()
    $value = [uint64]0
    $style = if ($trimmed.StartsWith('0x', [StringComparison]::OrdinalIgnoreCase)) {
        $trimmed = $trimmed.Substring(2)
        [Globalization.NumberStyles]::AllowHexSpecifier
    } else { [Globalization.NumberStyles]::None }
    if (-not [uint64]::TryParse($trimmed, $style, $null, [ref]$value) -or
        $value -eq 0 -or $value -gt [int64]::MaxValue) {
        throw "Hwnd 必须为有效的非零窗口句柄。"
    }
    [IntPtr]::new([int64]$value)
}
function Convert-Rect([GlideBar.Observation.RECT]$Rect) {
    [ordered]@{
        left = $Rect.Left; top = $Rect.Top; right = $Rect.Right; bottom = $Rect.Bottom
        width = $Rect.Right - $Rect.Left; height = $Rect.Bottom - $Rect.Top
    }
}
function Test-InsideRect([GlideBar.Observation.POINT]$Point, [GlideBar.Observation.RECT]$Rect) {
    $Point.X -ge $Rect.Left -and $Point.X -lt $Rect.Right -and
        $Point.Y -ge $Rect.Top -and $Point.Y -lt $Rect.Bottom
}
function Write-Json([System.Collections.IDictionary]$Record) {
    Write-Output ($Record | ConvertTo-Json -Depth 8 -Compress)
}
function Get-Snapshot([System.Diagnostics.Stopwatch]$Clock, [IntPtr]$TargetWindow) {
    $previous = [GlideBar.Observation.Native]::SetThreadDpiAwarenessContext([IntPtr]::new(-4))
    if ($previous -eq [IntPtr]::Zero) { Stop-Win32Error '无法启用 PER_MONITOR_AWARE_V2' }
    try {
        Get-PhysicalSnapshot $Clock $TargetWindow
    } finally {
        [void][GlideBar.Observation.Native]::SetThreadDpiAwarenessContext($previous)
    }
}
function Get-PhysicalSnapshot([System.Diagnostics.Stopwatch]$Clock, [IntPtr]$TargetWindow) {
    $origin = [GlideBar.Observation.POINT]::new()
    $monitor = [GlideBar.Observation.Native]::MonitorFromPoint($origin, [GlideBar.Observation.Native]::MonitorDefaultToPrimary)
    if ($monitor -eq [IntPtr]::Zero) { Stop-Win32Error '无法取得主屏幕监视器' }
    $monitorInfo = [GlideBar.Observation.MONITORINFO]::new()
    $monitorInfo.cbSize = [Runtime.InteropServices.Marshal]::SizeOf($monitorInfo)
    if (-not [GlideBar.Observation.Native]::GetMonitorInfo($monitor, [ref]$monitorInfo)) {
        Stop-Win32Error '无法取得主屏幕边界与工作区'
    }

    $taskbar = [GlideBar.Observation.Native]::FindWindow('Shell_TrayWnd', [NullString]::Value)
    if ($taskbar -eq [IntPtr]::Zero -or -not [GlideBar.Observation.Native]::IsWindow($taskbar) -or
        -not [GlideBar.Observation.Native]::IsWindowVisible($taskbar)) {
        throw "无法观测真实 Shell_TrayWnd。"
    }
    $taskbarRect = [GlideBar.Observation.RECT]::new()
    if (-not [GlideBar.Observation.Native]::GetWindowRect($taskbar, [ref]$taskbarRect)) {
        Stop-Win32Error '无法读取 Shell_TrayWnd 矩形'
    }
    $taskbarWidth = $taskbarRect.Right - $taskbarRect.Left
    $taskbarHeight = $taskbarRect.Bottom - $taskbarRect.Top
    if ($taskbarWidth -le 0 -or $taskbarHeight -le 0) { throw "Shell_TrayWnd 返回了无效矩形。" }

    $left = [Math]::Max($taskbarRect.Left, $monitorInfo.rcMonitor.Left)
    $top = [Math]::Max($taskbarRect.Top, $monitorInfo.rcMonitor.Top)
    $right = [Math]::Min($taskbarRect.Right, $monitorInfo.rcMonitor.Right)
    $bottom = [Math]::Min($taskbarRect.Bottom, $monitorInfo.rcMonitor.Bottom)
    $visibleHeight = [Math]::Max(0, $bottom - $top)
    $visibleArea = [Math]::Max(0, $right - $left) * $visibleHeight
    $taskbarState = if ($visibleHeight -le 2) { 'Hidden' }
        elseif ($visibleArea -eq $taskbarWidth * $taskbarHeight) { 'Shown' }
        else { 'Moving' }

    $appBar = [GlideBar.Observation.APPBARDATA]::new()
    $appBar.cbSize = [uint32][Runtime.InteropServices.Marshal]::SizeOf($appBar)
    $flags = [GlideBar.Observation.Native]::SHAppBarMessage(4, [ref]$appBar).ToUInt64()
    $autoHide = ($flags -band [GlideBar.Observation.Native]::AutoHide) -ne 0

    $mouse = [GlideBar.Observation.POINT]::new()
    if (-not [GlideBar.Observation.Native]::GetCursorPos([ref]$mouse)) { Stop-Win32Error '无法读取鼠标位置' }
    $bounds = $monitorInfo.rcMonitor
    $inside = $mouse.X -ge $bounds.Left -and $mouse.X -lt $bounds.Right -and
        $mouse.Y -ge $bounds.Top -and $mouse.Y -lt $bounds.Bottom
    $zone = if (-not $inside) { 'OutsidePrimary' }
    elseif ($taskbarState -eq 'Shown' -and (Test-InsideRect $mouse $taskbarRect)) { 'Taskbar' }
    elseif ($mouse.Y -ge $bounds.Bottom - $EdgePixels) { 'BottomEdge' }
    else { 'Primary' }

    $target = $null
    if ($TargetWindow -ne [IntPtr]::Zero) {
        if (-not [GlideBar.Observation.Native]::IsWindow($TargetWindow) -or
            [GlideBar.Observation.Native]::GetAncestor($TargetWindow, [GlideBar.Observation.Native]::GetAncestorRoot) -ne $TargetWindow) {
            throw "Hwnd 必须指向存在的顶层窗口。"
        }
        if (-not [GlideBar.Observation.Native]::IsWindowVisible($TargetWindow)) {
            throw "Hwnd 指向的顶层窗口不可见。"
        }
        $targetRect = [GlideBar.Observation.RECT]::new()
        if (-not [GlideBar.Observation.Native]::GetWindowRect($TargetWindow, [ref]$targetRect)) {
            Stop-Win32Error '无法读取指定应用窗口矩形'
        }
        $target = [ordered]@{ handle = ('0x{0:X}' -f $TargetWindow.ToInt64()); rect = Convert-Rect $targetRect }
    }

    [ordered]@{
        elapsedMilliseconds = [Math]::Round($Clock.Elapsed.TotalMilliseconds, 1)
        primaryBounds = Convert-Rect $bounds
        workArea = Convert-Rect $monitorInfo.rcWork
        autoHide = [ordered]@{ enabled = $autoHide; stateFlags = $flags }
        taskbar = [ordered]@{ handle = ('0x{0:X}' -f $taskbar.ToInt64()); state = $taskbarState; rect = Convert-Rect $taskbarRect; visibleHeight = $visibleHeight }
        mouse = [ordered]@{ x = $mouse.X; y = $mouse.Y; zone = $zone; edgePixels = $EdgePixels }
        targetWindow = $target
    }
}
$targetWindow = if ([string]::IsNullOrWhiteSpace($Hwnd)) { [IntPtr]::Zero } else { Convert-Hwnd $Hwnd }
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$initial = Get-Snapshot $clock $targetWindow
Write-Json ([ordered]@{
    event = 'snapshot'; mode = if ($DurationSeconds -gt 0) { 'sample' } else { 'snapshotOnly' }; state = $initial
})
if ($DurationSeconds -eq 0) { return }
if (-not $initial.autoHide.enabled) { throw "系统任务栏自动隐藏未启用，无法采样完整过程。" }

$workArea = $initial.workArea
$targetHeight = if ($null -eq $initial.targetWindow) { $null } else { [int]$initial.targetWindow.rect.height }
$taskbarStates = [System.Collections.Generic.List[string]]::new()
$taskbarStates.Add([string]$initial.taskbar.state)
$lastTaskbarState = [string]$initial.taskbar.state
$lastMouseZone = [string]$initial.mouse.zone
$deadline = $DurationSeconds * 1000

do {
    $remaining = $deadline - $clock.Elapsed.TotalMilliseconds
    $delay = [int][Math]::Max(1, [Math]::Round([Math]::Min($IntervalMilliseconds, $remaining)))
    Start-Sleep -Milliseconds $delay
    $current = Get-Snapshot $clock $targetWindow
    if ($current.taskbar.handle -ne $initial.taskbar.handle) { throw '采样期间任务栏窗口发生变化。' }
    if (-not $current.autoHide.enabled) { throw "采样期间系统任务栏自动隐藏被关闭。" }
    foreach ($edge in 'left', 'top', 'right', 'bottom') {
        if ($current.workArea[$edge] -ne $workArea[$edge]) {
            throw "采样期间主屏幕工作区 $edge 边界发生变化。"
        }
    }
    if ($null -ne $targetHeight -and $current.targetWindow.rect.height -ne $targetHeight) {
        throw "采样期间指定应用窗口高度发生变化。"
    }

    $changes = [System.Collections.Generic.List[string]]::new()
    if ($current.taskbar.state -ne $lastTaskbarState) {
        $lastTaskbarState = [string]$current.taskbar.state
        $taskbarStates.Add($lastTaskbarState)
        $changes.Add('taskbarState')
    }
    if ($current.mouse.zone -ne $lastMouseZone) {
        $lastMouseZone = [string]$current.mouse.zone
        $changes.Add('mouseZone')
    }
    if ($changes.Count -gt 0) {
        Write-Json ([ordered]@{
            event = 'stateChange'; elapsedMilliseconds = $current.elapsedMilliseconds
            changes = $changes.ToArray(); taskbar = $current.taskbar; mouse = $current.mouse
        })
    }
} while ($clock.Elapsed.TotalMilliseconds -lt $deadline)

$sequence = 'Hidden', 'Shown', 'Hidden'
$step = 0
foreach ($state in $taskbarStates) {
    if ($state -eq $sequence[$step]) { $step++ }
    if ($step -eq $sequence.Count) { break }
}
if ($step -ne $sequence.Count) {
    Write-Json ([ordered]@{ event = 'result'; result = 'Failed'; taskbarStates = $taskbarStates.ToArray(); message = "观测窗口内没有出现任务栏隐藏、显示、隐藏的完整过程。" })
    throw "未观察到任务栏隐藏、显示、隐藏的完整过程，不能判定成功。"
}
$result = [ordered]@{ event = 'result'; result = 'Passed'; taskbarStates = $taskbarStates.ToArray(); workAreaStable = $true }
if ($null -ne $targetHeight) { $result['targetWindowHeightStable'] = $true }
Write-Json $result
