#Requires -Version 7.3
using namespace System.Windows.Automation
param([switch]$Desktop)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$project = Split-Path $PSScriptRoot -Parent
$work = Join-Path $project work
$env:TEMP = $env:TMP = $work
$testRoot = Join-Path $work ("panel-" + [guid]::NewGuid().ToString('N'))
if (Get-Process GlideBar,windhawk -ErrorAction SilentlyContinue) { throw '需要退出 GlideBar 和 Windhawk。' }
[IO.Compression.ZipFile]::ExtractToDirectory("$work\GlideBar-win-x64.zip", $testRoot)
$exe = Join-Path $testRoot 'GlideBar.exe'
$config = Join-Path $testRoot 'data\settings.json'
$engine = 'portable\AppData\Engine'
if ($Desktop) {
    Copy-Item -LiteralPath "$work\$engine\Mods\glidebar.ini" -Destination "$testRoot\work\$engine\Mods\glidebar.ini"
    Copy-Item -LiteralPath "$work\$engine\Symbols" -Destination "$testRoot\work\$engine" -Recurse
}
function Get-Control([string]$Name) {
    $condition = [PropertyCondition]::new([AutomationElement]::AutomationIdProperty, $Name)
    $element = $window.FindFirst([TreeScope]::Descendants, $condition)
    if (!$element) { throw "未找到 $Name 控件。" }
    return $element
}
function Invoke-Button([string]$Name) {
    (Get-Control $Name).GetCurrentPattern([InvokePattern]::Pattern).Invoke()
}
function Switch-Option([string]$Name) {
    (Get-Control $Name).GetCurrentPattern([TogglePattern]::Pattern).Toggle()
}
function Select-Page([string]$Name) {
    (Get-Control $Name).GetCurrentPattern([SelectionItemPattern]::Pattern).Select()
    Start-Sleep -Milliseconds 180
}
function Wait-Panel([scriptblock]$Condition, [string]$Message, [int]$Seconds = 8) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (!(& $Condition)) {
        if ($clock.Elapsed.TotalSeconds -gt $Seconds) { throw $Message }
        Start-Sleep -Milliseconds 80
    }
}
function Open-Panel {
    $script:process = Start-Process $exe -PassThru -WindowStyle Normal
    Wait-Panel {
        $process.Refresh()
        if ($process.HasExited) { throw "程序意外退出，退出码 $($process.ExitCode)" }
        if (!$process.MainWindowHandle -or $process.MainWindowTitle -ne 'GlideBar') { return $false }
        $script:window = [AutomationElement]::FromHandle($process.MainWindowHandle)
        $condition = [PropertyCondition]::new([AutomationElement]::AutomationIdProperty, 'SaveState')
        return $null -ne $window.FindFirst([TreeScope]::Descendants, $condition)
    } '没有找到设置窗口。'
    Start-Sleep -Milliseconds 120
    $controls = $window.FindAll([TreeScope]::Descendants,[Condition]::TrueCondition)
    $controls | ForEach-Object {
        $item = $_.Current
        if ($item.AutomationId -in @('Status','Edge','Show','Hide','Leave','Fullscreen','Exit','SaveState') -or
            ($item.ControlType -eq [ControlType]::Text -and $item.Name -match '\d+ (毫秒|像素)')) {
            if ($item.IsOffscreen -or $item.BoundingRectangle.Width -le 0) { throw "$($item.AutomationId) 未显示。" }
            Write-Output "$($item.AutomationId) $($item.Name) $($item.BoundingRectangle)"
        }
    }
}
function Close-Panel {
    Invoke-Button Exit
    if (!$process.WaitForExit(18000)) { throw '设置程序未按时退出。' }
    if ($process.ExitCode) { throw "设置程序退出码 $($process.ExitCode)" }
}
function Set-ParameterValue([string]$Name, [int]$Value) {
    (Get-Control $Name).GetCurrentPattern([RangeValuePattern]::Pattern).SetValue($Value)
}
function Read-Settings { Get-Content -Raw -LiteralPath $config | ConvertFrom-Json }

$original = & "$PSScriptRoot\Observe-Taskbar.ps1" | ConvertFrom-Json
try {
    Open-Panel
    Set-ParameterValue Edge 19
    Set-ParameterValue Show 211
    Set-ParameterValue Hide 173
    Set-ParameterValue Leave 55
    Switch-Option Fullscreen
    Start-Sleep -Milliseconds 400
    $saved = Read-Settings
    if ($saved.Edge -ne 19 -or $saved.Show -ne 211 -or $saved.Hide -ne 173 -or $saved.Leave -ne 55 -or $saved.Fullscreen) {
        throw "任务栏设置保存失败。$(Get-Content -Raw $config)"
    }
    Select-Page UpdatesTab
    Switch-Option Automatic
    Wait-Panel { (Read-Settings).Automatic } '自动更新未开启。'
    Switch-Option Automatic
    Wait-Panel { !(Read-Settings).Automatic } '自动更新未关闭。'
    Invoke-Button Check
    Start-Sleep -Milliseconds 300
    Wait-Panel { (Get-Control Check).Current.IsEnabled } '查询 GitHub 超时。' 40
    $message = (Get-Control UpdateState).Current.Name
    Write-Output $message
    if ($message -notmatch '尚未找到公开正式版|当前已是最新版本|发现正式版') { throw '手动查询失败。' }
    function Invoke-GlideBarCli([string[]]$CliArgs) {
        $psi = [System.Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = $exe
        $psi.Arguments = ($CliArgs | ForEach-Object { '"' + ($_ -replace '"', '\"') + '"' }) -join ' '
        $psi.UseShellExecute = $false
        $psi.CreateNoWindow = $true
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
        $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
        $p = [System.Diagnostics.Process]::new()
        $p.StartInfo = $psi
        try {
            [void]$p.Start()
            $outTask = $p.StandardOutput.ReadToEndAsync()
            $errTask = $p.StandardError.ReadToEndAsync()
            $p.WaitForExit()
            [pscustomobject]@{ ExitCode = $p.ExitCode; StdOut = $outTask.GetAwaiter().GetResult(); StdErr = $errTask.GetAwaiter().GetResult() }
        } finally { $p.Dispose() }
    }
    $manifestRes = Invoke-GlideBarCli @('--print-manifest')
    if ($manifestRes.ExitCode -ne 0 -or [string]::IsNullOrWhiteSpace($manifestRes.StdOut)) {
        throw "无法读取发布清单：$($manifestRes.StdErr)"
    }
    $manifest = $manifestRes.StdOut | ConvertFrom-Json
    $replaceRes = Invoke-GlideBarCli @('--replace-package', $testRoot, "$work\GlideBar-win-x64.zip", "$($manifest.version)")
    if ($replaceRes.ExitCode -ne 0) {
        throw "窗口打开期间替换本地程序文件失败：$($replaceRes.StdErr)"
    }
    Write-Output '已在设置窗口打开时替换本地程序文件。'
    $window.GetCurrentPattern([WindowPattern]::Pattern).Close()
    if (!$process.WaitForExit(4000) -or $process.ExitCode) { throw '停用期间关闭窗口失败。' }
    $window = $null
    Open-Panel
    if ((Get-Control Edge).GetCurrentPattern([RangeValuePattern]::Pattern).Current.Value -ne 19 -or
        (Get-Control Fullscreen).GetCurrentPattern([TogglePattern]::Pattern).Current.ToggleState -ne 'Off') {
        throw '重新启动后未恢复设置。'
    }
    Select-Page UpdatesTab
    if ((Get-Control Automatic).GetCurrentPattern([TogglePattern]::Pattern).Current.ToggleState -ne 'Off') {
        throw '自动更新状态未保存。'
    }
    Select-Page MotionTab
    if ($Desktop) {
        Copy-Item -LiteralPath "$work\$engine\Mods\glidebar.ini" -Destination "$testRoot\work\$engine\Mods\glidebar.ini"
        Switch-Option Enabled
        Wait-Panel { (Get-Control Status).Current.Name -in @('已启用','操作失败') } '任务栏未启动。' 36
        if ((Get-Control Status).Current.Name -ne '已启用') { throw (Get-Control Hint).Current.Name }
        $instance = (Get-Process windhawk).Id
        $active = & "$PSScriptRoot\Observe-Taskbar.ps1" | ConvertFrom-Json
        Set-ParameterValue Edge 16
        Wait-Panel { (Get-Control SaveState).Current.Name -eq '设置已保存并生效。' } '应用参数失败。'
        $updated = & "$PSScriptRoot\Observe-Taskbar.ps1" | ConvertFrom-Json
        if ((Get-Process windhawk).Id -ne $instance -or !$updated.state.autoHide.enabled -or
            $active.state.workArea.height -ne $updated.state.workArea.height) { throw '调整参数时任务栏状态发生变化。' }
        & "$PSScriptRoot\Test-Desktop.ps1" -EdgePixels 16
        Invoke-Button Reset
        Wait-Panel { (Read-Settings).Edge -eq 8 } '重置触发区域失败。'
        & "$PSScriptRoot\Test-Desktop.ps1" -Fullscreen
        $window.GetCurrentPattern([WindowPattern]::Pattern).Close()
        Start-Sleep -Milliseconds 300
        if ($process.HasExited) { throw '窗口关闭后程序未保留。' }
        $second = Start-Process $exe -PassThru -WindowStyle Hidden
        if (!$second.WaitForExit(5000)) { throw '重复启动时未能定位原设置窗口。' }
        Wait-Panel { $process.Refresh(); $process.MainWindowHandle -ne 0 } '未恢复托盘窗口。'
        $window = [AutomationElement]::FromHandle($process.MainWindowHandle)
    } else {
        Invoke-Button Reset
        Start-Sleep -Milliseconds 300
    }
    $saved = Read-Settings
    if ($saved.Edge -ne 8 -or $saved.Show -ne 165 -or $saved.Hide -ne 145 -or $saved.Leave -ne 28 -or
        !$saved.Fullscreen -or $saved.Automatic) { throw '恢复默认值失败。' }
    Close-Panel
} finally {
    if ($process -and !$process.HasExited -and $window) { Close-Panel }
    Start-Sleep -Milliseconds 600
    $after = & "$PSScriptRoot\Observe-Taskbar.ps1" | ConvertFrom-Json
    if (Get-Process windhawk -ErrorAction SilentlyContinue) { throw '便携版仍在运行。' }
    if ($original.state.autoHide.enabled -ne $after.state.autoHide.enabled -or
        $original.state.workArea.height -ne $after.state.workArea.height -or
        $original.state.taskbar.handle -ne $after.state.taskbar.handle) { throw '原任务栏状态未恢复。' }
    Write-Output "已恢复任务栏，工作区高度 $($after.state.workArea.height)。"
}
