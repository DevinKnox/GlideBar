# GlideBar — AI 项目导航、开发流程与测试规范（AGENTS.md）

> 面向 AI 编码代理的高密度导航与硬约束手册；各项需求的背景、取舍与实测边界请直接按表跳转 `docs/iterations/`。

## 1. 架构分工（3-Crate + 独立 Mod）

- **`crates/glidebar-core`**：纯 Rust 平台无关核心（物理动效、状态机与遮挡/焦点守卫、配置与桌面图标存储、PE 解析、自更新与运行时回滚），支持全平台 `cargo test -p glidebar-core`。
- **`crates/glidebar-mod`**：纯 Rust 64 位 `cdylib`（`glidebar.dll`），对接 Windhawk C ABI 与 `explorer.exe` 原生 XAML Composition 任务栏动效。
- **`crates/glidebar-app`**：纯 Rust 原生 Win32 + 软件 Direct2D 设置程序（`GlideBar.exe`），管理便携 Windhawk 生命周期、桌面图标双态保护、系统托盘、UIA 树与自动更新。
- **`glidebar.wh.cpp`**：面向已单独安装 Windhawk 用户的 C++ 源码分发版，任务栏核心行为须与 `crates/glidebar-mod` 同步维护。

## 2. 核心功能 → 代码模块与关键文件 → 对应迭代文档

| 核心功能 | 代码模块与关键文件 | 对应迭代文档 |
| :--- | :--- | :--- |
| 任务栏 Composition 动效与游戏防误触 | `crates/glidebar-core/src/{motion,state,preferences}.rs`、`crates/glidebar-mod/src/{xaml,shell,controller}.rs`、`glidebar.wh.cpp`、`preview/glidebar.ini` | `docs/iterations/01-initial-prototype-and-ci.md`、`02-pure-rust-rewrite-and-stability.md`、`11-v1.1.0-ux-polish-ime-disable-and-release.md` |
| `DWMWA_CLOAK` 隐藏态与托盘 Esc 被动焦点防护 | `crates/glidebar-core/src/state.rs`（`is_passive_tray_activate`、`is_valid_fallback_window`）、`crates/glidebar-mod/src/controller.rs`、`glidebar.wh.cpp` | `docs/iterations/08-desktop-icons-cloak-theme-and-tray-focus.md` |
| 桌面图标双态记忆与 Wallpaper Engine 兼容 | `crates/glidebar-core/src/desktop_icons.rs`（`DesktopIconStore`、`plan_restore`）、`crates/glidebar-app/src/{desktop_icons,taskbar}.rs`（`WorkerW`/`Progman` + `SysListView32`） | `docs/iterations/08-desktop-icons-cloak-theme-and-tray-focus.md` |
| 便携 Windhawk 生命周期与静默可取消启动 | `crates/glidebar-app/src/taskbar.rs`（`TaskbarManager`、`StartProgress`）、`preview/application.ini`（`HideTrayIcon=1`、`ModTasksDialogDelay=2147483647`） | `docs/iterations/02-pure-rust-rewrite-and-stability.md`、`03-silent-startup-and-cancellable-progress.md` |
| Windhawk 运行时安全升级与强杀自恢复 | `crates/glidebar-core/src/{runtime,pe_version,preferences}.rs`、`crates/glidebar-app/src/{runtime_update,taskbar,main}.rs`、`runtime-manifest.json`、`.github/workflows/windhawk-runtime.yml` | `docs/iterations/05-safe-windhawk-runtime-updater-and-crash-recovery.md` |
| 2 小时 ETag 静默更新、标题栏两段式升级与更新日志弹窗 | `crates/glidebar-core/src/updater.rs`（`TitlebarUpgradeState`、`parse_release_notes`）、`crates/glidebar-app/src/{http,updates}.rs`、`crates/glidebar-app/src/ui/{layout,mod,render,theme,uia}.rs` | `docs/iterations/09-silent-etag-auto-update-and-titlebar-pill.md`、`10-in-window-release-notes-modal.md` |
| 纯软件 Direct2D UI、三态主题、UIA、托盘内存裁剪与 IME 禁用 | `crates/glidebar-app/src/main.rs`（`disable_ime_and_tsf`）、`crates/glidebar-app/src/ui/{mod,layout,render,theme,uia}.rs`（`ID2D1DCRenderTarget`、`trim_process_memory`、`MOTION_PRESETS`） | `docs/iterations/04-software-d2d-and-tray-memory-trim.md`、`06-bento-ui-redesign-and-interactive-stage.md`、`08-desktop-icons-cloak-theme-and-tray-focus.md`、`11-v1.1.0-ux-polish-ime-disable-and-release.md` |
| 配置持久化与发布包白名单 / CI 发版 | `crates/glidebar-core/src/{preferences,distribution}.rs`、`Package.ps1`、`tests/Test-Package.ps1`、`.github/workflows/windows.yml`、`.github/scripts/generate_release_notes.py`、`CHANGELOG.md` | `docs/iterations/07-v1.0.0-release-pipeline-and-docs.md`、`11-v1.1.0-ux-polish-ime-disable-and-release.md` |

## 3. 运行时关键数据文件

- `data/settings.json`：手感参数、自动更新开关与 `Theme` 三态主题（原子替换写盘）。
- `data/desktop_icons.json`：按 `<width>x<height>@<dpi>` 分桶的 `docked` / `autohide` 双态桌面图标快照。
- `data/autohide_restore.json`：启用期间原始任务栏自动隐藏恢复标记，支撑强杀/断电重启自恢复。
- `data/staged_update.zip`：下载并校验通过的暂存更新包，严禁常驻进程内存。
- `runtime-manifest.json`：由 `windhawk-runtime.yml` 每周静态验证并同步的 Windhawk 运行时清单。

## 4. 每次开发与迭代必做流程

### 阶段一：开发前
- 查第 2 节索引表与对应 `docs/iterations/NN-xxx.md`，确认历史设计意图、关键取舍与已知边界（例如 `DWMWA_CLOAK=1` 仅作用于 `Shell_TrayWnd`，不覆盖 Electron/Chromium 窗口自身 `WM_NCCALCSIZE` 非客户区白边），避免破坏既有契约。

### 阶段二：开发中（代码与工程硬约束）
- **`wnd_proc` 严禁 `RefCell` 重入**：`crates/glidebar-app/src/ui/mod.rs` 内凡可能触发同步回调的 Win32 API（`ShowWindow`、`HideWindow`、`SetCapture`、`ReleaseCapture`、`Shell_NotifyIconW`、`trim_process_memory` 等），一律在 `with_app` 内入队 `PendingWinOp`，释放借用后再派发。
- **`Fullscreen` 兼容语义**：UI「游戏防误触模式」与 `data/settings.json` 的 `Fullscreen` 及 `GlideBar.Settings.1` IPC 位呈取反关系（防误触开启 = `Fullscreen: false`，新装与恢复默认均为 `false`），严禁修改字段名或 IPC 协议位。
- **同步 `glidebar.wh.cpp`**：修改 `crates/glidebar-mod` 的动效、遮挡层级、`DWMWA_CLOAK` 或 `WM_ACTIVATE` 被动焦点防护时，必须同步维护根目录 `glidebar.wh.cpp`。
- **软件渲染、零多余注入与轻量文案**：
  - 坚持纯软件 `ID2D1DCRenderTarget`（禁止引入 D3D11/DXGI）与 `win_main` 最早期 `disable_ime_and_tsf()`；缩入托盘时销毁渲染器并双重裁剪工作集。
  - 全界面中文文案与提示语保持精简，**零多余末尾中文句号**。
  - 全部 `.ps1` 保留 UTF-8 BOM；调用 GUI 子系统 `GlideBar.exe` CLI 参数一律走 `.NET System.Diagnostics.Process` 同步捕获退出码与 UTF-8 输出。
- **发布包白名单隔离**：`Package.ps1` 与 `crates/glidebar-core/src/distribution.rs::FILES` 仅白名单打包 16 个运行时必需文件及 `distribution/LICENSE`、`distribution/README.md`；`docs/` 与 `AGENTS.md` **严禁**进入发布包白名单。

### 阶段三：开发后
- 每次大功能或重要行为变更迭代，必须按时间顺序新增 `docs/iterations/NN-<slug>.md`（统一 6 段式并精确锚定 Commit SHA）。
- 同步更新 `docs/iterations/README.md` 总览时间线表格与本文件 `AGENTS.md` 映射索引表。

### 阶段四：发版前
- **全仓同步 6 处版本号**：`Cargo.toml`、`crates/glidebar-core/src/distribution.rs`、`crates/glidebar-app/app.manifest`、`crates/glidebar-mod/src/lib.rs`、`glidebar.wh.cpp`、`preview/glidebar.ini`（`Package.ps1 -Tag vX.Y.Z` 强校验）。
- **更新 `CHANGELOG.md` 并校验发布脚本**：按规范编写版本更新记录（**不手写 SHA-256 哈希串**，由 CI 自动生成），核验 `.github/scripts/generate_release_notes.py` 可准确抽取目标版本章节。
- **同步首页与实机截图**：凡涉及 UI、交互、功能或内存口径变化，发版前必同步更新 `README.md`（托盘内存保持实测长期稳态口径「约 1～3 MB」）与 `docs/preview-main.png`、`docs/preview-updates.png` 实机截图。
- **CI 与产物门禁**：确认 GitHub Actions Windows MSVC CI（单测、构建、打包、包校验）与 Tag 触发的 Release 产物及说明全绿。

## 5. 标准测试流程（三层验收）

### ① 单元测试与零告警编译
- 核心状态机、解析器与业务规则一律抽进 `glidebar-core` 补齐单元测试，避免把可纯测逻辑滞留在 Win32 回调中。
- 跨平台快速验证：`cargo test -p glidebar-core`；Windows 全量回归：`cargo test --workspace` 全绿。
- 执行 `.\Build.ps1`（或仅改 UI 时 `.\Build-UI.ps1`），确保全工作区 **0-warning** 编译通过。

### ② 打包与发布包自检
```powershell
.\Package.ps1              # 发版前带 -Tag vX.Y.Z 校验六处版本号一致
.\tests\Test-Package.ps1   # 覆盖 --print-manifest / --verify-package / --replace-package
```
- 核验 `--print-manifest` 白名单纯净（不含 `docs/` 与 `AGENTS.md`）、便携默认配置包含 `HideTrayIcon=1` 与 `ModTasksDialogDelay=2147483647`。
- 核验 `--verify-package` 拒绝首字节篡改包，以及 `--replace-package` 在文件占用时自动回滚、解锁后完整覆盖替换。

### ③ 本机 Windows 11 实机验收（涉及 UI / 交互 / 钩子 / 更新时）
- **UI 与无障碍**：运行 `.\tests\Test-Panel.ps1`，核验 UIA 控件树、三档预设与微缩任务栏演练、亮/暗/跟随系统三态主题热切，以及全界面零多余中文句号。
- **任务栏与桌面图标**：实测启停自动隐藏、中途反向动画、`DWMWA_CLOAK=1` 消除 `Shell_TrayWnd` 底部 2px 露出条、桌面图标双态保存与恢复（兼容 Wallpaper Engine `WorkerW` 与网格对齐）、微信等托盘应用按 Esc 不误弹任务栏，以及任务管理器强杀后重启自恢复（任务栏 + 常驻桌面图标）。
- **本地 Mock 升级闭环**：
  ```powershell
  $env:GLIDEBAR_TEST_RELEASES_URL = 'http://127.0.0.1:<port>/releases'
  ```
  跑通 ETag `304` 静默检查 → 标题栏「↑ 升级」→ 内嵌 Direct2D 更新日志确认弹窗（Markdown 清洗/滚动/快捷键）→ 异步落盘 `data/staged_update.zip` →「✓ 安装」覆盖重启。
- **内存与优雅退出核验**：前台展开态与后台托盘常驻态分开核验，确认进程未加载 D3D11/DXGI/显卡用户态驱动与第三方 IME TIP DLL（长期托盘稳态约 2.0～2.6 MB）；优雅退出后确认系统自动隐藏归零复原（`ABM=0` 零残留）且无残留便携 Windhawk 进程。
