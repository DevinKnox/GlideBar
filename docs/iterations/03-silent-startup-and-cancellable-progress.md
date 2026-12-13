# 03｜抑制 Windhawk 任务弹窗与首次启用可取消实时进度反馈

## 1. 元信息

- **锚定 Commit SHA**：`33128ab`
- **对应版本**：v1.0.0
- **日期**：2026-12-12
- **涉及模块**：`preview/application.ini`、`crates/glidebar-app/src/taskbar.rs`、`crates/glidebar-app/src/ui/mod.rs`、`crates/glidebar-app/src/ui/render.rs`、`crates/glidebar-app/src/ui/uia.rs`

## 2. 需求背景与痛点

纯 Rust 版本在首次启用时暴露出明显的新手体验痛点：
1. **底层组件弹窗打扰**：便携版 Windhawk 在首次注入 `explorer.exe` 并从微软符号服务器下载约 7.6 MB 的调试符号时，会在桌面右下角弹出 Windhawk 原生「Mod Tasks」进度窗口，破坏 GlideBar「零打扰独立工具」的观感。
2. **启用等待期黑盒且不可中断**：首次下载符号通常耗时十几秒（网络较慢时更久），原实现超时仅 30 秒且主开关在启动过程中完全灰置不可点击，用户既不知道是否在下载符号，也无法中途取消并回滚系统自动隐藏设置。

## 3. 核心设计与关键取舍

- **配置层面彻底静默 Windhawk 弹窗**：在 `preview/application.ini` 中新增 `ModTasksDialogDelay=2147483647`（`INT_MAX` 毫秒，约 24.8 天），让 Windhawk 引擎永不自动弹出任务进度对话框，全部状态收口到 GlideBar 自身界面呈现。
- **不侵入底层引擎的非阻塞探测**：在 `TaskbarManager` 中轮询探测本地符号缓存目录（`AppData/Engine/Symbols` 与 `ModsWritable/glidebar/SymbolCache`）及 Windhawk 任务状态文件（`AppData/Engine/mod-task*`），区分「首次下载调试符号」与「常规 1～2 秒热启动」，将等待超时从 30 秒放宽至 60 秒，并每 250ms 通过 `StartProgress { title, hint, percent }` 回调向 UI 推送阶段提示、百分比与已耗时。
- **忙碌态保持主开关可交互以支持秒级取消**：取消「启动中禁用主开关」的旧设计，改为在 `Busy` 态允许再次点击主开关（或通过 UIA 触发）立即置位 `AtomicBool` 取消标志，以 80ms 粒度唤醒并终止便携 Windhawk，同时同步回滚 `SHAppBarMessage` 自动隐藏开关，确保 1 秒内干净退出。

## 4. 主要改动文件与关键实现

- **`preview/application.ini`**：增加 `ModTasksDialogDelay=2147483647`。
- **`crates/glidebar-app/src/taskbar.rs`**：
  - 新增 `has_symbol_cache()`、`probe_mod_task_status()` 与 `build_progress()`，识别符号下载进度与扩展就绪阶段；
  - 扩展 `TaskbarManager::start_blocking` 签名接收 `on_progress: impl FnMut(StartProgress)`，超时提升至 60s，支持 `sleep_cancellable` 细粒度取消与失败/取消后自动还原自动隐藏状态。
- **`crates/glidebar-app/src/ui/mod.rs` & `render.rs` & `uia.rs`**：
  - 在 `AppState` 中新增 `busy_progress` 状态与 `WM_TASKBAR_EVENT` 进度更新消息，渲染内联细进度条与动态提示语；
  - UIA 中 `enabled_interactive` 在启动阶段保持可操作，允许辅助工具与键盘在启用途中取消。

## 5. 验证与实测要点

- 清空本地 `work/portable/AppData/Engine/Symbols` 后首次点击启用：确认右下角不再出现 Windhawk 原生任务弹窗，GlideBar 顶部状态卡实时展示阶段提示、百分比进度条与计时反馈。
- 在符号下载中途再次点击主开关：确认 1 秒内中止启动、关闭便携进程并还原 Windows 原生「自动隐藏任务栏」状态，随后再次启用仍可正常成功。
- 符号缓存命中后二次启用：确认 1～2 秒内快速就绪。

## 6. 已知边界或后续演进

- 若用户网络完全无法访问微软符号服务器，仍会触发 60 秒超时并提示检查网络/符号下载；后续在迭代 `05` 中进一步补充了 `GlideBar.LastError` 精准错误归因与 `data/autohide_restore.json` 异常崩溃恢复机制。
