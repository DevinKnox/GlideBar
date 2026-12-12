#Requires -Version 7.3
# 在已启用诊断的预览中运行。移动鼠标并验证真实任务栏，期间不发送点击。
param([switch]$Fullscreen, [ValidateRange(5,32)][int]$EdgePixels = 8)
$ErrorActionPreference = 'Stop'
if (!('GlideBar.Tests.Exercise' -as [type])) { Add-Type -Path "$PSScriptRoot\Exercise.cs" }
$path = Join-Path $PSScriptRoot 'Observe-Taskbar.ps1'
$baseline = & $path | ConvertFrom-Json
if (!$baseline.state.autoHide.enabled) { throw '需要运行已启用诊断的 GlideBar 预览。' }
$native = [GlideBar.Observation.Native]
$barHandle = $native::FindWindow('Shell_TrayWnd',[NullString]::Value)
if (!$barHandle) { throw '未发现任务栏' }
$job = $null
$window = $null
$previous = $native::SetThreadDpiAwarenessContext([IntPtr]::new(-4))
if (!$previous) { throw '无法切换到物理像素坐标。' }
try {
    if ($Fullscreen) {
        Add-Type -AssemblyName System.Windows.Forms
        $window = [Windows.Forms.Form]::new()
        $window.FormBorderStyle = 'None'
        $window.StartPosition = 'Manual'
        $window.Bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
        $window.BackColor = [Drawing.Color]::FromArgb(22,27,38)
        $label = [Windows.Forms.Label]::new()
        $label.Text = 'GlideBar 正在验证全屏任务栏，窗口将自动关闭'
        $label.ForeColor = [Drawing.Color]::White
        $label.Font = [Drawing.Font]::new('Microsoft YaHei UI',18)
        $label.Dock = 'Fill'
        $label.TextAlign = 'MiddleCenter'
        $window.Controls.Add($label)
        $window.Show()
        $window.Activate()
        [Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 400
        [Windows.Forms.Application]::DoEvents()
    }
    $front = [GlideBar.Tests.Exercise]::GetForegroundWindow()
    if ($window -and $window.Handle -ne $front) { throw '全屏窗口没有获得前台焦点' }
    & $path -Hwnd "$front" -EdgePixels $EdgePixels
    $job = Start-ThreadJob -ArgumentList $path,"$front",$EdgePixels -ScriptBlock {
        param($path,$front,$edge)
        & $path -DurationSeconds 4 -Hwnd $front -IntervalMilliseconds 8 -EdgePixels $edge
    }
    Start-Sleep -Milliseconds 500
    [GlideBar.Tests.Exercise]::Run($barHandle, $front, $EdgePixels)
    while ($window -and $job.State -eq 'Running') {
        [Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 12
    }
    Receive-Job -Job $job -Wait -AutoRemoveJob
    $job = $null
} finally {
    if ($window) { $window.Close(); $window.Dispose() }
    [void]$native::SetThreadDpiAwarenessContext($previous)
    if ($job) { $job | Stop-Job; $job | Remove-Job }
}
