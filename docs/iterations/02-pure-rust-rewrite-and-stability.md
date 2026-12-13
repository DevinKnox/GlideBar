# 02｜纯 Rust 三 Crate 架构重构与主窗口重入稳定性修复

## 1. 元信息

- **锚定 Commit SHA**：`7fd5c61`（纯 Rust 重构核心、任务栏扩展与设置界面）、`befb649`（修复 `wnd_proc` `RefCell` 重入闪退与符号字符串终止符/诊断增强）
- **对应版本**：v1.0.0
- **日期**：2026-12-12
- **涉及模块**：`Cargo.toml`、`crates/glidebar-core`、`crates/glidebar-mod`、`crates/glidebar-app`、`Build.ps1`、`Build-UI.ps1`、`Package.ps1`、`tests/Test-Overlap.ps1`、`preview/application.ini`

## 2. 需求背景与痛点

初版原型存在三类结构性瓶颈：
1. **技术栈割裂**：扩展是 C++、界面是 C# WPF、打包校验散落在脚本里，核心状态机与版本校验逻辑无法复用，也难以编写高覆盖度的离线单元测试。
2. **运行时与内存负担**：WPF 进程常驻内存高、冷启动偏慢，并依赖宿主机的 .NET 运行时环境。
3. **重构落地后的真实缺陷**：纯 Rust Win32 `wnd_proc` 初版将整个 `AppState` 放入 `thread_local! RefCell`，但在消息处理内部直接调用 `ShowWindow` / `SetCapture` / `Shell_NotifyIconW` 等 Win32 API 时，Windows 会同步重入 `wnd_proc` 触发 `RefCell` 借用冲突（`BorrowMutError`）导致点击启用瞬间闪退；此外 `shell.rs` 传给 Windhawk 的宽字符串符号表缺少末尾 `\0` 终止符。

## 3. 核心设计与关键取舍

- **三 Crate 分层解耦**：
  - `glidebar-core`：完全平台无关的纯逻辑层（物理轨迹 `motion.rs`、任务栏状态与遮挡策略 `state.rs`、配置与恢复标记 `preferences.rs`、发布清单与严格 `SemVer` `distribution.rs`、纯 Rust PE 版本解析 `pe_version.rs`、自更新校验与事务回滚 `updater.rs`、矢量图标光栅化 `icon.rs`），支持在任意 OS 下运行 `cargo test`。
  - `glidebar-mod`：编译为原生 64 位 `cdylib`（`glidebar.dll`），直接实现 Windhawk C ABI（`Wh_ModInit`/`Wh_ModUninit` 等）并调用 WinRT XAML Composition API 与 `explorer.exe` 交互。
  - `glidebar-app`：原生 Win32 + Direct2D/DirectWrite 设置程序（`GlideBar.exe`），内置系统托盘、单实例互斥、WinHTTP 更新器与完整原生 Windows UI Automation（UIA）提供程序，彻底移除 C# WPF 与 `.NET` 依赖。
- **延后队列 `PendingWinOp` 根治 Win32 重入（`befb649`）**：引入 `with_app` + `PendingWinOp` 队列模式——在持有 `RefCell` 可变借用期间只更新内存状态并登记 `ShowWindow`/`HideWindow`/`SetCapture`/`ReleaseCapture`/`TrayVisible` 等操作，待借用释放后再统一向 OS 派发，彻底杜绝同步回调重入。
- **便携静默配置**：在 `preview/application.ini` 中加入 `HideTrayIcon=1`，隐藏底层便携 Windhawk 的多余托盘图标，只保留 GlideBar 自身托盘入口；同步新增 `tests/Test-Overlap.ps1` 验证 Alt+Tab 与全屏/置顶窗口层级遮挡恢复。

## 4. 主要改动文件与关键实现

- **`crates/glidebar-core/src/{motion,state,preferences,distribution,pe_version,updater,icon}.rs`**：
  - `Motion::to` / `Motion::at` / `Motion::travel_bezier_controls` 实现连续速度物理曲线；
  - `should_raise_above_occlusion` 与 `TopmostRestore` 精确处理置顶/全屏窗口层级恢复；
  - `read_pe_version_info` 与 `replace_package` 实现不依赖外部工具的纯 Rust 更新包验证与原子替换回滚；
  - `build_ico` 编译期通过 `crates/glidebar-app/build.rs` 生成多分辨率应用图标与 PE 版本资源。
- **`crates/glidebar-mod/src/{lib,windhawk,shell,xaml,controller}.rs`**：
  - 动态绑定 `windhawk.dll` 导出符号（`InternalWh_*`），在 `shell.rs` 修复 `WhSymbolString` 宽字符 `\0` 终止（`length = w.len() - 1`）；
  - `controller.rs` 接管 `Shell_TrayWnd` 子类化与阶段属性（`GlideBar.Phase`）上报。
- **`crates/glidebar-app/src/{main,taskbar,tray,http,updates}.rs` 与 `src/ui/{mod,layout,render,theme,uia}.rs`**：
  - 移除整个旧 `ui/` 目录；实现原生 Win32/D2D 设置窗体、托盘与 UIA 树；
  - `befb649` 增加 panic hook 与 `try_exit_code()` / 阶段码诊断文案，明确区分 Windhawk 提前退出码与扩展初始化超时阶段。

## 5. 验证与实测要点

- `cargo test --workspace` 覆盖运动轨迹、遮挡判定、配置读写、PE 解析与更新替换回滚。
- `tests/Test-Overlap.ps1` 验证普通窗口、全屏窗口与 Alt+Tab 切换后任务栏 Z 序恢复，不残留异常置顶。
- Windows 11 实机连续点击启用/停用、关闭缩入托盘再唤回，确认 `wnd_proc` 不再发生 `RefCell` 重入崩溃，且任务栏扩展能稳定到达就绪阶段（`phase >= 2`）。

## 6. 已知边界或后续演进

- 初版 Direct2D 渲染器仍使用默认硬件渲染目标，会拉入 D3D11/DXGI 与显卡用户态驱动 DLL；这在迭代 `04` 中通过纯软件 Direct2D DC 渲染彻底解决。
- 首次启用下载调试符号时，便携 Windhawk 仍会弹出右下角任务进度框且主开关锁死，将在下一迭代（`03`）重点优化。
