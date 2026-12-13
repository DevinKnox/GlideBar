# 05｜Windhawk 便携运行时免发版安全升级、CI 清单同步与强杀自恢复

## 1. 元信息

- **锚定 Commit SHA**：`4565ffe`
- **对应版本**：v1.0.0
- **日期**：2026-12-12
- **涉及模块**：`crates/glidebar-core/src/{runtime.rs,pe_version.rs,preferences.rs,state.rs}`、`crates/glidebar-app/src/{runtime_update.rs,http.rs,taskbar.rs,main.rs}`、`crates/glidebar-app/src/ui/`、`crates/glidebar-mod/src/{lib.rs,shell.rs}`、`runtime-manifest.json`、`.github/workflows/windhawk-runtime.yml`

## 2. 需求背景与痛点

GlideBar 便携版内置了 Windhawk 引擎（基线 v1.7.3），在长期使用中面临两类高风险运维与可靠性痛点：
1. **Windows 更新引发底层引擎失效，但不想绑死主程序发版**：微软月度更新偶尔会改动 `explorer.exe` 内部结构，上游 Windhawk 通常很快发布修复版本；若每次都依赖 GlideBar 重新发版，响应慢且给用户带来全量覆盖成本；而若让客户端盲目拉取上游安装包覆盖，又极易因 Windhawk 内部 ABI 变动把本地环境破坏甚至拉崩 `explorer.exe`。
2. **意外强杀或断电后系统任务栏状态遗留**：GlideBar 启用期间会代管 Windows 原生「自动隐藏任务栏」开关；如果进程被任务管理器强杀或电脑断电，重启后任务栏停留在开启自动隐藏状态，而下次启动 GlideBar 还会误把「自动隐藏已开启」当成用户原始偏好，导致永远无法自动复原。

## 3. 核心设计与关键取舍

- **运行时安全升级「三道保险」机制**：
  1. **源端校验与静态预检**：优先拉取仓库内由 CI 每周自动校验并同步的 `runtime-manifest.json`（失败时可回退至上游 `ramensoftware/windhawk` 正式版 API）；下载安装包后直接在纯 Rust 内通过 `nsis` crate 静态解包，使用自研 `read_pe_exports` 解析 64 位 `windhawk.dll` 导出表，硬校验 `glidebar.dll` 所需的 5 个核心符号（`InternalWh_IsLogEnabled`、`InternalWh_Log`、`InternalWh_GetIntSetting`、`InternalWh_HookSymbols`、`InternalWh_Disasm`）及 `32/`、`64/` 引擎文件完整性，并保留便携配置（`PORTABLE_APPLICATION_INI` / `PORTABLE_PROCESSES_INI` / `PORTABLE_ENGINE_INI`）。
  2. **原子备份与替换**：升级前先停止当前便携运行时并将原目录原子备份，替换失败即刻还原，绝不留半成品目录。
  3. **启动健康探针与精准归因自动回滚**：替换完成后若原本处于启用态，执行启动健康自检——同时监控 `explorer.exe` PID 是否发生崩溃重启、便携 `windhawk.exe` 是否异常退出以及 `Shell_TrayWnd` 上的 `GlideBar.LastError` 属性（由 `glidebar-mod` 上报精确 `ModInitError` 枚举）；一旦失败立即自动回滚至备份版本，并通过 `classify_startup_failure` 给出可读归因。
- **CI 侧前置验证同源复用**：新增 `.github/workflows/windhawk-runtime.yml` 每周一自动查询上游稳定版，直接运行 `GlideBar.exe --verify-runtime <stage>`（与客户端同一套纯 Rust PE/布局预检代码）并额外核验官方 `windhawk_api_internal.h` 与 `windhawk_api.h` 契约，通过后自动更新并提交 `runtime-manifest.json`。
- **强杀自恢复标记 `data/autohide_restore.json`**：
  - 启用开启 `ABS_AUTOHIDE` 前持久化写入 `AutoHideRestoreMarker { original_auto_hide }`，正常停用复原后清除；
  - 每次程序启动最早期调用 `TaskbarManager::recover_from_unclean_exit(root)`，若发现残留标记文件，先清理本目录残留便携 `windhawk.exe`（`-exit -wait`），再恢复用户原始任务栏自动隐藏设置并删除标记。

## 4. 主要改动文件与关键实现

- **`crates/glidebar-core/src/runtime.rs`（新增 1128 行）**：实现 `RuntimeManifest`、`WindhawkRelease`、NSIS 解包提取、PE 导出表静态预检、便携 INI 重建、备份/替换/回滚事务以及 `classify_startup_failure`。
- **`crates/glidebar-core/src/pe_version.rs`**：新增 `PeArch`、`PeExportInfo`、`read_pe_exports()` 与单元测试辅助 `build_synthetic_pe_exports()`。
- **`crates/glidebar-core/src/preferences.rs`**：新增 `AutoHideRestoreMarker` 持久化读写与原子替换。
- **`crates/glidebar-core/src/state.rs` & `crates/glidebar-mod/src/{lib.rs,shell.rs}`**：新增 `ModInitError` 枚举并通过窗口属性 `GlideBar.LastError` 向主程序上报启动错误原因。
- **`crates/glidebar-app/src/{runtime_update.rs,http.rs,taskbar.rs,main.rs}`**：
  - `spawn_runtime_check` / `spawn_runtime_install` 异步执行运行时检查、下载、预检与健康探针回滚；
  - `main.rs` 新增 `--verify-runtime <dir>` CLI 入口供 CI 复用，并在 GUI 启动前执行 `recover_from_unclean_exit`。
- **`runtime-manifest.json` & `.github/workflows/windhawk-runtime.yml`**：托管校验清单与每周自动同步工作流。
- **`crates/glidebar-app/src/ui/{layout,mod,render,uia}.rs`**：在设置页新增「Windhawk 便携运行时」管理卡片与「检查运行时 / 更新运行时」按钮及 UIA 控件节点。

## 5. 验证与实测要点

- `cargo test --workspace` 覆盖合成 PE 导出表校验（缺失符号/架构不符拒绝）、备份替换回滚、崩溃恢复标记读写与启动失败归因逻辑。
- `GlideBar.exe --verify-runtime <dir>` 在 Ubuntu CI 与 Windows 本地均能输出结构化 JSON（包含 `engineSubdir` 与 `version`）。
- 实机模拟强杀场景：启用 GlideBar 后在任务管理器强制结束 `GlideBar.exe`，再次双击打开后自动退出残留便携进程并还原 Windows 任务栏原状。

## 6. 已知边界或后续演进

- 若上游 Windhawk 未来彻底移除或变更 `InternalWh_*` C ABI 签名，静态预检会安全拦截该次在线升级并阻止损坏本地环境，此时需等待 GlideBar 主程序同步适配 `glidebar-mod` 后发版。
- 迭代 `08` 在强杀自恢复流程中进一步接入了 `restore_docked_snapshot`，使异常强杀重启时连同常驻桌面图标布局一并还原。
