#Requires -Version 7.3
# 复现并验收故障一：三轮 Alt+Tab + 最大化背景窗口 + 中央小前台窗口 + 280x130 无边框置顶遮挡窗口。
param([ValidateRange(1, 32)][int]$EdgePixels = 8)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if (!('GlideBar.Tests.Exercise' -as [type])) { Add-Type -Path "$PSScriptRoot\Exercise.cs" }
$observe = Join-Path $PSScriptRoot 'Observe-Taskbar.ps1'
$baseline = & $observe | ConvertFrom-Json
if (!$baseline.state.autoHide.enabled) { throw '需要运行已启用诊断的 GlideBar 实例。' }

$native = [GlideBar.Observation.Native]
$barHandle = $native::FindWindow('Shell_TrayWnd', [NullString]::Value)
if (!$barHandle) { throw '未发现 Shell_TrayWnd 任务栏窗口。' }

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$previousDpi = $native::SetThreadDpiAwarenessContext([IntPtr]::new(-4))
if (!$previousDpi) { throw '无法切换到物理像素坐标。' }

$bg = $null
$fg = $null
$occluder = $null
try {
    $bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds

    # 最大化背景窗口，占据屏幕底部
    $bg = [Windows.Forms.Form]::new()
    $bg.Text = 'GlideBar Overlap Background'
    $bg.StartPosition = 'Manual'
    $bg.WindowState = 'Maximized'
    $bg.BackColor = [Drawing.Color]::FromArgb(26, 32, 46)
    $bg.Show()

    # 中央较小的前台窗口
    $fg = [Windows.Forms.Form]::new()
    $fg.Text = 'GlideBar Overlap Foreground'
    $fg.StartPosition = 'Manual'
    $fg.Size = [Drawing.Size]::new(520, 320)
    $fg.Location = [Drawing.Point]::new(
        $bounds.Left + [int](($bounds.Width - 520) / 2),
        $bounds.Top + [int](($bounds.Height - 320) / 2)
    )
    $fg.BackColor = [Drawing.Color]::FromArgb(39, 52, 78)
    $fg.Show()

    # 280x130 无边框置顶遮挡窗口（初始隐藏，在任务栏展开后于鼠标位置显现）
    $occluder = [Windows.Forms.Form]::new()
    $occluder.FormBorderStyle = 'None'
    $occluder.ShowInTaskbar = $false
    $occluder.TopMost = $true
    $occluder.StartPosition = 'Manual'
    $occluder.Size = [Drawing.Size]::new(280, 130)
    $occluder.BackColor = [Drawing.Color]::FromArgb(190, 56, 72)
    [void]$occluder.Handle

    $fg.Activate()
    [Windows.Forms.Application]::DoEvents()
    Start-Sleep -Milliseconds 350
    [Windows.Forms.Application]::DoEvents()

    [GlideBar.Tests.Exercise]::RunOverlap($barHandle, $bg.Handle, $fg.Handle, $occluder.Handle, $EdgePixels)
    Write-Output '三轮 Alt+Tab 与置顶窗口遮挡验证全部通过。'
} finally {
    if ($occluder) { $occluder.Close(); $occluder.Dispose() }
    if ($fg) { $fg.Close(); $fg.Dispose() }
    if ($bg) { $bg.Close(); $bg.Dispose() }
    [void]$native::SetThreadDpiAwarenessContext($previousDpi)
}
