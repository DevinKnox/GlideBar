# 01｜初版原型：任务栏动效扩展、WPF 设置界面与 CI 骨架

## 1. 元信息

- **锚定 Commit SHA**：`1fbd48c`（核心实现）、`df70a27`（更新 GitHub Actions 版本）
- **对应版本**：v1.0.0 演进前身（纯 Rust 重构前原型）
- **日期**：2026-12-12
- **涉及模块**：`glidebar.wh.cpp`、`ui/`（旧 C# WPF 设置程序）、`Build.ps1`、`Build-UI.ps1`、`Package.ps1`、`Preview.ps1`、`preview/`、`tests/`、`.github/workflows/windows.yml`

## 2. 需求背景与痛点

Windows 11 原生「自动隐藏任务栏」存在两个直观痛点：
1. 触发与进出动画生硬呆滞，鼠标在展开/收起中途反向移出时缺乏连续速度衔接，观感卡顿。
2. 现有开源 Windhawk 任务栏动画 Mod 依赖用户手动安装并配置 Windhawk 本体，普通用户上手门槛高，且缺少图形化实时调参界面与自动更新通道。

本阶段目标是跑通端到端最小可用闭环：直接通过 Windhawk 注入 `explorer.exe` 接管原生任务栏 XAML Composition 动画，同时提供独立便携包装、图形化设置面板与 GitHub Releases 校验/更新机制。

## 3. 核心设计与关键取舍

- **动效底层选择原生 XAML Composition 而非第三方 Dock**：在 `glidebar.wh.cpp` 中通过 Windhawk Hook `explorer.exe` 内的任务栏滑动回调，借助 WinRT Composition `Vector3KeyFrameAnimation` 驱动原生任务栏平移，保留 Windows 11 原生外观、托盘、通知中心与右键菜单。
- **连续可逆物理轨迹**：设计三阶时间-位移-速度模型（后续演进为 `Motion::to`），在动画中途反向时承接当前位置与瞬时速度，消除折返跳变；提供 `Edge`（触发距离）、`Show`（展开时间）、`Hide`（收起时间）、`Leave`（离开延迟）与全屏遮挡开关。
- **便携式封装策略**：通过 `preview/*.ini` 将 Windhawk 配置为 `Portable=1` 且 `Include=explorer.exe` / `Exclude=*` 白名单注入模式，避免误注入游戏或无关进程；使用自定义窗口消息 `GlideBar.Settings.1` 实现设置界面向任务栏扩展的零重启参数热更新。
- **原型阶段权衡**：首版 UI 采用 Windows 自带 C#/.NET Framework WPF（`ui/`）快速验证交互、单实例与 GitHub Releases 更新链路；尽管开发速度快，但带来了较高进程内存占用与运行时环境耦合，为紧随其后的纯 Rust 重构埋下明确演进方向。

## 4. 主要改动文件与关键实现

- **`glidebar.wh.cpp`**：初版 Windhawk C++ 任务栏扩展，实现任务栏窗口子类化、符号挂钩、XAML Composition 平移动画、遮挡处理与设置热更新。
- **`ui/Program.cs`、`ui/MainWindow.xaml`、`ui/Taskbar.cs`、`ui/Preferences.cs`、`ui/Updates.cs`、`ui/Distribution.cs`**：初版设置界面，负责启停便携 Windhawk、保存/恢复系统 `SHAppBarMessage` 自动隐藏状态、持久化参数、拉取 GitHub Releases 并执行文件替换。
- **`preview/windhawk.ini`、`preview/application.ini`、`preview/engine.ini`、`preview/processes.ini`、`preview/glidebar.ini`**：便携版 Windhawk 配置模板，限定仅注入 `explorer.exe` 并禁用 Windhawk 自身更新检查与工具包快捷键。
- **`Build.ps1`、`Build-UI.ps1`、`Package.ps1`、`Preview.ps1`、`GlideBar.cmd`**：本地构建、预览与打包为 `work/GlideBar-win-x64.zip` 的脚本工具链。
- **`tests/motion.cpp`、`tests/Exercise.cs`、`tests/Observe-Taskbar.ps1`、`tests/Test-Desktop.ps1`、`tests/Test-Package.ps1`、`tests/Test-Panel.ps1`**：运动轨迹单元测试、打包完整性测试与 Windows UIA 面板验证脚本。
- **`.github/workflows/windows.yml`**（含 `df70a27` 升级 Actions 引用）：自动化编译、打包与上传 Windows 产物的 GitHub Actions 流水线。

## 5. 验证与实测要点

- 运行 `tests/motion.cpp` 验证动效起止位置与中途反向连续性。
- 运行 `Build.ps1`、`Package.ps1` 与 `tests/Test-Package.ps1`，确认便携包结构、SHA-256 校验与文件占用回滚逻辑通过。
- 在 Windows 11 实机通过 `Preview.ps1` / `GlideBar.cmd` 验证主屏底部任务栏的滑入滑出、停用后系统自动隐藏状态还原，以及 UIA 面板自动化脚本 `tests/Test-Panel.ps1`。

## 6. 已知边界或后续演进

- C# WPF 设置界面在常驻托盘时内存占用偏高且依赖系统 .NET 运行时，同时 `glidebar.wh.cpp` 缺乏与主程序共享的跨平台纯逻辑单元测试体系——下一迭代（`02`）立即实施了彻底的纯 Rust 三 Crate 重构。
- `glidebar.wh.cpp` 仍作为独立安装版 Windhawk 用户的源码分发版本保留，并在后续迭代中与 `crates/glidebar-mod` 保持行为同步。
