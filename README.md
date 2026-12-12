# GlideBar

GlideBar 使用 Windows 11 原生任务栏，现已采用纯 Rust 重构。鼠标进入屏幕底部的触发区域时，任务栏向上滑出；鼠标可以在整条任务栏内移动，离开后任务栏自动收起；滑动途中改变方向时，动画从当前进度和速度平滑减速后反向继续。

## 使用方式

将 `GlideBar-win-x64.zip` 解压到有写入权限的目录，双击 **GlideBar.exe**，打开「任务栏」页面的开关。保留解压后的目录结构。首次启用需要 Windows 的「动画效果」，也可能需要从 Microsoft 下载与当前系统匹配的调试符号。

GlideBar 随附 Windhawk 1.7.3 便携运行组件（已通过 `HideTrayIcon=1` 隐藏便携版自身托盘图标），只在 `explorer.exe` 中加载纯 Rust 编译的任务栏扩展 `glidebar.dll`。已有 Windhawk 实例运行时，请通过下方的 Windhawk 编辑器方式使用扩展，或退出已有实例后启用独立程序。

- 启用时记录系统设置并打开任务栏自动隐藏。Windows 切换自动隐藏时会调整一次工作区，此后任务栏在应用上方滑动，保持应用高度、工作区和前台焦点不变。
- 启用期间关闭设置窗口会保留 GlideBar 托盘图标。单击图标或重新打开 **GlideBar.exe** 都可以返回设置窗口。
- 停用开关或选择「退出 GlideBar」会卸载扩展、关闭当前目录启动的便携组件并恢复原来的自动隐藏设置。再次启动程序时需要手动启用。
- 如果通过任务管理器强制结束了 GlideBar，请在程序目录下运行 `.\work\portable\windhawk.exe -exit -wait`（或在任务管理器中结束该路径对应的 `windhawk.exe`），再前往「设置 → 个性化 → 任务栏 → 任务栏行为」检查「自动隐藏任务栏」。

## 调整手感

在「任务栏」页面拖动滑块，或选中后用方向键逐个调整（顶部提供实时动效轨迹与底部触发区高度预览）。界面自动跟随 Windows 11 浅色 / 深色主题。设置自动保存到程序旁的 `data/settings.json`，运行期间直接生效。「恢复默认」只影响任务栏设置。

- 底部触发距离默认为 8 个物理像素，可调整到 1 至 32 个像素。
- 展开时间默认为 165 毫秒，收起时间默认为 145 毫秒，两项均可调整到 60 至 500 毫秒。
- 离开后默认等待 28 毫秒，可调整到 0 至 500 毫秒。等待期间返回任务栏会取消收起。
- 默认允许在无边框全屏窗口上方显示。关闭该开关后 GlideBar 会跳过此类窗口的主动呼出，Windows 自身的快捷键和交互仍由系统管理。

## 应用更新

「检查更新」查询 [GitHub Releases](https://github.com/DevinKnox/GlideBar/releases) 上的最新公开正式版，有新版时可以选择「更新并重启」。自动更新默认关闭。开启时立即检查，此后每次启动及连续运行每隔 24 小时检查一次。发现新版会自动下载，正常退出时安装。关闭开关会取消当前下载和等待安装的更新，仍可手动检查。

程序只接受指定仓库中名为 `GlideBar-win-x64.zip` 的发布附件。安装前核对 GitHub 提供的 SHA-256、文件大小、包内 PE 程序名及版本号。更新只替换运行文件，保留用户设置和调试符号。文件占用导致替换失败时逐个恢复原文件。

## 架构划分（Rust 工作区）

- `crates/glidebar-core`：平台无关核心库，封装运动轨迹计算（`motion`）、交互状态与窗口遮挡策略（`state`）、偏好设置持久化（`preferences`）、发布清单（`distribution`）、PE 版本资源解析（`pe_version`）、安全更新与回滚安装（`updater`）及多分辨率矢量图标渲染（`icon`）。
- `crates/glidebar-mod`：纯 Rust `cdylib` 任务栏扩展（`glidebar.dll`），对接 Windhawk 1.7.3 C ABI、`taskbar.dll` 符号与 `FrameHeight` 指令布局校验、WinRT XAML / Windows Composition 动画以及窗口遮挡定期复查与置顶状态恢复。
- `crates/glidebar-app`：纯 Rust 原生 Windows 11 设置程序（`GlideBar.exe`），使用 Direct2D / DirectWrite / DWM 深浅自适应界面、原生 Windows UI Automation 提供程序树、系统托盘、`SHAppBarMessage` 生命周期管理及 WinHTTP 自动更新。

## Windhawk 编辑器

如果系统已独立安装 Windhawk，也可以在 Windhawk 中选择 **Create a New Mod**，将根目录 `glidebar.wh.cpp` 完整内容复制到编辑器，选择 **Compile Mod**。开启 Windows 的「自动隐藏任务栏」和「动画效果」，通过扩展设置调整参数。单独使用扩展时，由用户管理系统自动隐藏选项。

## 从源码构建

需要 Windows 11 x64、PowerShell 5.1 或更新版本、7-Zip 以及 Rust 稳定版工具链（含 MSVC 与 Windows SDK）。将 [Windhawk 1.7.3 官方发布页](https://github.com/ramensoftware/windhawk/releases/tag/v1.7.3) 的 `windhawk_setup_offline.exe` 放入 `work` 目录。

```powershell
.\Build.ps1
.\GlideBar.cmd
```

`Build.ps1` 核对离线包的 SHA-256，提取 Windhawk 运行组件，使用 Cargo 编译 `glidebar-mod` 生成 `work/portable/AppData/Engine/Mods/64/glidebar.dll`，并调用 `Build-UI.ps1` 编译 `glidebar-app` 生成根目录的 `GlideBar.exe`。单独编译设置界面可执行 `.\Build-UI.ps1`。双击 `GlideBar.cmd` 打开界面，执行 `.\GlideBar.cmd -Seconds 30` 则使用 `preview/glidebar.ini` 中的参数预览 30 秒。

## 持续集成与发布

推送到 `master` 或向该分支提交 Pull Request 时，GitHub Actions 会运行 Rust 单元测试、编译扩展与界面程序并验证发布包。只有推送与程序版本一致的 `v主版本.次版本.修订号` 标签时才会创建正式版。版本信息统一位于 `Cargo.toml`、`crates/glidebar-core/src/distribution.rs`、`glidebar.wh.cpp` 和 `preview/glidebar.ini`。

在 Windows PowerShell 中执行以下命令可以生成并验证本地发布包。打包使用 `GlideBar.exe --print-manifest` 输出的权威文件清单，用户配置、调试符号和离线安装包不会进入发布包。

```powershell
.\Package.ps1
.\tests\Test-Package.ps1
```

## 验证

运行核心单元测试（覆盖 8 组边界用例、808 次反向、3232 次二次反向、IPC 编解码、遮挡策略、配置持久化、PE 校验、更新回滚与多分辨率图标生成）：

```powershell
cargo test --workspace
```

在 PowerShell 7.3 或更新版本中执行 `.\tests\Observe-Taskbar.ps1` 可以只读查看工作区、任务栏矩形和鼠标位置。增加 `-DurationSeconds 10` 可观测完整的隐藏、显示和再次隐藏过程，增加 `-Hwnd` 可同时检查指定应用的高度。窗口矩形反映任务栏所在位置，动画帧率和视觉流畅度需要单独测量。

在 PowerShell 7.3 或更新版本中执行 `.\tests\Test-Panel.ps1`，通过 Windows UI Automation 操作发布包中的真实设置窗口，检查保存、重新启动、恢复默认和 GitHub 查询。测试使用 `work` 下的独立目录。

验证真实桌面交互与 Alt+Tab 窗口遮挡恢复时，执行 `.\Build.ps1 -Diagnostics` 和 `.\Package.ps1`。在已取得调试符号的机器上执行 `.\tests\Test-Panel.ps1 -Desktop`；在已启用的实例上执行 `.\tests\Test-Overlap.ps1` 复现三轮 Alt+Tab 与 280 × 130 置顶遮挡检查。完成后应用退出并恢复任务栏设置。使用 `.\Build.ps1` 恢复常规构建。

## 兼容范围与许可

针对 Windows 11 24H2 x64 的主屏幕底部任务栏开发。Windows Composition 负责 XAML 平移动画，Explorer 负责窗口预览、菜单和任务栏的原生隐藏条件。扩展依赖 `taskbar.dll` 的内部接口，Windows 更新后接口可能变化。独占全屏游戏和副屏任务栏不在本机验证范围内。

采用 GPL-3.0-only，见 [LICENSE](LICENSE)。XAML 访问和动画调用参考 jinSeong-P 的 [Taskbar Auto-Hide Motion](https://github.com/jinSeong-P/windhawk-floating-dock) 1.0.9。原生任务栏接口参考 m417z 的 [Taskbar auto-hide fine tuning](https://windhawk.net/mods/taskbar-auto-hide-keyboard-only)。两个上游项目均采用 GPL-3.0。
