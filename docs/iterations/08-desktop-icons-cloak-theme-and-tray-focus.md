# 08｜桌面图标双状态独立保护、隐藏态 DWM 隐身、三态主题与托盘焦点防护

## 1. 元信息

- **锚定 Commit SHA**：`1d9bbaa`
- **对应版本**：v1.1.0
- **日期**：2026-12-13
- **涉及模块**：`crates/glidebar-core/src/{desktop_icons.rs,preferences.rs,state.rs}`、`crates/glidebar-app/src/{desktop_icons.rs,taskbar.rs,main.rs}`、`crates/glidebar-app/src/ui/`、`crates/glidebar-mod/src/controller.rs`、`glidebar.wh.cpp`

## 2. 需求背景与痛点

`v1.0.0` 上线后，在 Windows 11 24H2 实机日常使用中集中暴露出四个高频痛点：
1. **启停自动隐藏打乱桌面图标**：当屏幕工作区在「常驻任务栏（如 4K 175% 下 14 行）」与「自动隐藏任务栏（15 行）」之间切换时，Explorer 会自动重排桌面图标，导致用户手动整理的图标错位，且在启用 Wallpaper Engine 时桌面 `SHELLDLL_DefView` 挂在顶级 `WorkerW` 而非 `Progman` 下，传统查找方式直接失效。
2. **隐藏态底部残留 2px 白色横线**：在亮暗混搭主题或暗色最大化窗口场景下，原生自动隐藏任务栏即使收起至屏幕底边，仍会在底部边缘留下一条明显的 2px 浅色横线。
3. **缺少独立的外观主题切换**：部分用户偏好系统亮色但工具窗口暗色（或反之），原版仅能被动跟随系统主题，同时「应用更新」页需要承载更多通用设置项。
4. **托盘应用按 Esc 隐藏后任务栏自动弹起并卡住**：以微信 4.0（Qt）为代表的托盘常驻应用按 Esc 执行 `SW_HIDE` 隐藏自身时，Windows 会将焦点被动回落到 `Shell_TrayWnd` 触发 `WM_ACTIVATE (WA_ACTIVE)`，进而导致隐藏中的任务栏莫名弹起并卡在展开态。

## 3. 核心设计与关键取舍

- **桌面图标双状态独立记忆（按分辨率 + DPI 分桶）**：
  - 在 `data/desktop_icons.json` 中以 `<width>x<height>@<dpi>` 为桶键，分别持久化 `docked`（常驻态）与 `autohide`（自动隐藏态）两套坐标快照，支持用户在两种状态下各自微调布局互不覆盖；首次启用无 `autohide` 快照时自动回退采用 `docked` 布局。
  - **关键取舍（不破坏新增/删除、兼容网格对齐与 Wallpaper Engine）**：通过枚举顶级窗口兼容 `Progman` 与 Wallpaper Engine 的 `WorkerW` 宿主定位桌面 `SysListView32`；检测到 `LVS_AUTOARRANGE`（自动排列图标）开启时静默跳过绝不干扰用户设置；在 `ABM_SETSTATE` 后通过 `wait_for_work_area_stable()` 动态等待工作区稳定再恢复（避免硬编码 sleep 竞态）；恢复期间临时关闭 `WM_SETREDRAW` 与 `LVS_EX_SNAPTOGRID` 并按 `plan_restore` 仅对「快照中存在且坐标确实偏移」的图标调用 `LVM_SETITEMPOSITION32`，完整保留用户中途新增或删除的图标。
  - 异常崩溃/强杀重启的 `recover_from_unclean_exit` 同步接入 `restore_docked_snapshot`，确保任务栏与桌面图标一并复原。
- **隐藏静止态 `DWMWA_CLOAK` 彻底隐身**：
  - 任务栏完全进入隐藏静止态（`Phase::Hidden`）后，对 `Shell_TrayWnd` 设置 `DWMWA_CLOAK = TRUE`，令 DWM 彻底不合成那条 2px 残留边线；一旦准备展开、收到呼出事件、扩展重置或卸载前立即解除 Cloak，保证动画起手零黑帧、零延迟。
- **「设置」页重构与三态外观切换**：
  - 将导航标签「应用更新」更名为「设置」，顶部新增「外观」卡片，支持 `ThemeMode::{System, Light, Dark}` 持久化在 `data/settings.json` 并一键热切，同时实时更新 DWM 窗口深浅色与边框色；「恢复默认」显式保留用户已选的 `theme` 与 `automatic` 设置。
  - 重新收紧卡片间距，使一屏无滚动条完整容纳「外观、软件更新、Windhawk 便携运行时、项目仓库」四张卡片。
- **托盘焦点被动回落五重防误伤守卫 + 异步焦点移交**：
  - 在 `glidebar-core/src/state.rs` 中将拦截条件抽象为纯函数 `is_passive_tray_activate(PassiveActivateCheck)`，必须同时满足全部五重条件才判定为「被动回落」：① 扩展就绪且处于 `Phase::Hidden`；② `LOWORD(wParam) == WA_ACTIVE`（排除鼠标点击 `WA_CLICKACTIVE`）；③ 非最小化且未按住左/右 `Win` 键；④ 光标处于 `Zone::Outside` 且不在壳体面板上；⑤ 前一个窗口 `HWND(lParam)` 为空、不可见或已最小化。
  - 命中后不直接同步改焦点，而是置位 `PASSIVE_HANDOFF_SUPPRESS_MS`（150ms）短暂抑制误展开/解隐身，并异步投递 `WM_PASSIVE_HANDOFF` 将前台焦点平稳移交至 Z 序最顶层的合法普通可见窗口（通过 `is_valid_fallback_window` 过滤工具窗、无激活窗、隐藏/Cloaked 窗与壳体面板；无普通窗口时兜底移交 `Progman`），做到既彻底治愈微信 Esc 误弹，又零误伤鼠标点击任务栏、`Win` / `Win+T` / `Win+B` 快捷键。
  - `glidebar.wh.cpp` 同步跟进 DWM Cloak 与被动焦点回落防护，保持独立 Windhawk 版能力对齐。

## 4. 主要改动文件与关键实现

- **`crates/glidebar-core/src/desktop_icons.rs`（新增 320 行）**：实现 `DesktopIconStore`、`bucket_key`、`plan_restore`、`update_docked`/`update_autohide`/`target_for_autohide`/`target_for_docked` 与原子写盘（复用 `preferences::atomic_replace`）及完整单元测试。
- **`crates/glidebar-app/src/desktop_icons.rs`（新增 539 行）**：跨进程 `VirtualAllocEx` / `ReadProcessMemory` 读写 `explorer.exe` 桌面 `SysListView32` 图标名称与坐标，`wait_for_work_area_stable`、`save_docked_snapshot`、`save_autohide_snapshot`、`restore_autohide_or_docked`、`restore_docked_snapshot`。
- **`crates/glidebar-app/src/taskbar.rs`**：在启停 `ABM_SETSTATE` 前后及强杀自恢复流程编排桌面图标快照保存与恢复。
- **`crates/glidebar-core/src/preferences.rs` & `crates/glidebar-app/src/ui/{layout,mod,render,theme,uia}.rs`**：新增 `ThemeMode` 枚举、「设置」页三态外观切换按钮与四卡片紧凑排版及 UIA 节点。
- **`crates/glidebar-core/src/state.rs` & `crates/glidebar-mod/src/controller.rs` & `glidebar.wh.cpp`**：实现 `DWMWA_CLOAK` 隐藏态管理、`PassiveActivateCheck` / `FallbackWindowCandidate` 纯逻辑判定与 `WM_ACTIVATE` / `WM_PASSIVE_HANDOFF` 焦点移交。

## 5. 验证与实测要点

- `cargo test --workspace` 新增覆盖桌面图标分桶、增量恢复规划、五重被动焦点防护与主题持久化重置保留等单元测试。
- 实机开启 Wallpaper Engine + 4K 175% DPI，手动摆放多列桌面图标并切换启停、新增/删除图标以及任务管理器强杀重启，验证图标坐标零错位且网格对齐开关保持原状。
- 最大化暗色窗口下确认系统任务栏 `Shell_TrayWnd` 隐藏后底部 2px 露出条彻底消失，呼出时平滑无闪烁。
- 实机复现微信 4.0 按 Esc 缩入托盘，确认任务栏保持隐身不弹出，同时验证 `Win`、`Win+T`、`Win+B` 与底边鼠标划出全部正常。

## 6. 已知边界或后续演进

- **`DWMWA_CLOAK=1` 作用边界**：`DWMWA_CLOAK=1` 消除的是系统任务栏 `Shell_TrayWnd` 自身的 2px 露出条；而在 Windows 白天模式下自身暗色但未设 `DWMWA_USE_IMMERSIVE_DARK_MODE=1` 的 Electron/Chromium 窗口（如 Antigravity）底边仍可能露出其自身 `WM_NCCALCSIZE` 缩进产生的 2px 非客户区白边，不属任务栏控制范围。
- 桌面图标保护当前聚焦主显示器桌面列表，若用户主动开启了 Windows「自动排列图标」（`LVS_AUTOARRANGE`），程序会尊重系统规则不做强制坐标覆盖。
- 同一版本周期内紧接着在迭代 `09`、`10` 中将更新检查与升级交互进一步演进为 2 小时静默 ETag + 标题栏两段式升级胶囊 + 内嵌更新日志确认弹窗。
