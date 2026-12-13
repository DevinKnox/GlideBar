# 09｜2 小时静默 ETag 自动检查、磁盘暂存包与标题栏两段式升级胶囊

## 1. 元信息

- **锚定 Commit SHA**：`94a5c54`
- **对应版本**：v1.1.0
- **日期**：2026-12-13
- **涉及模块**：`crates/glidebar-core/src/updater.rs`、`crates/glidebar-app/src/{http.rs,updates.rs,main.rs}`、`crates/glidebar-app/src/ui/{layout.rs,mod.rs,render.rs,theme.rs,uia.rs}`

## 2. 需求背景与痛点

`v1.0.0` 虽然具备 24 小时检查更新与手动检查入口，但存在四方面体验与内存隐患：
1. **检查频率偏慢且无条件拉全量 JSON**：24 小时一次发现新版不及时，而直接缩短间隔又可能频繁消耗 GitHub API 匿名限额（60 次/小时）与流量。
2. **下载包常驻内存违背超轻量定位**：旧版 `UpdateOutcome::Downloaded` 将整个 `GlideBar-win-x64.zip`（约 3.9 MB）以 `Vec<u8>` 保存在 `AppState` 内存中，开启自动更新等待退出安装时，后台进程会多背约 4 MB 私有内存。
3. **关闭自动更新时发现新版本不够直观**：提示藏在「设置」页二级卡片内，平时只在「任务栏」页或刚唤回窗口时很难第一时间察觉有新版可升。
4. **缺少安全的本地回环自动化测试通道**：验证发现新版本、ETag 304、下载失败与两段式点击流程时，难以在不发布真 Release 的前提下做端到端本地联调。

## 3. 核心设计与关键取舍

- **每 2 小时 Win32 原生定时器 + ETag `304 Not Modified` 零负载检查**：
  - 将后台检查周期调整为每 2 小时一次（基于现有 `TIMER_SCHEDULE` 原生定时器，不常驻后台线程池）；每次检查启动短生命周期工作线程，在 WinHTTP 请求中携带上次保存的 `If-None-Match` ETag 头，命中 `304 Not Modified` 时直接结束且不计入 GitHub API 速率限额；线程结束即关闭全部 WinHTTP 句柄。
  - 后台静默检查失败或超时时严格静默免打扰（不弹窗、不标红污染状态栏），并在窗口处于托盘隐藏态时于检查/下载收尾自动触发工作集裁剪。
- **更新包落盘暂存 `data/staged_update.zip`，拒绝长期占内存**：
  - 下载并完成 SHA-256 完整性校验后，通过原子临时文件 `data/staged_update.zip.tmp` → 重命名为 `data/staged_update.zip` 落盘，随后立即释放字节缓冲区；待用户点击安装或正常退出安装时才重新读盘校验并覆盖替换，完成后自动 `clear_staged_package()`。
- **标题栏右侧两段式克制翡翠绿胶囊按钮**：
  - 在 `glidebar-core/src/updater.rs` 中将胶囊状态机抽象为纯枚举 `TitlebarUpgradeState`（`Hidden` / `Available` / `Downloading` / `ReadyToInstall`）与 `TitlebarUpgradeAction`：
    - 发现新版 → 标题栏右侧紧邻窗口控制按钮出现低饱和度翡翠绿胶囊 **「↑ 升级 vX.Y.Z」**；
    - 首次点击 → 触发下载（按钮切换为下载中状态，完整保留防重入会话 ID 管控）；
    - 下载并校验就绪 → 切换为 **「✓ 安装 vX.Y.Z」**；
    - 二次点击 → 执行校验覆盖替换并平滑重启。
  - 无论用户停留在「任务栏」还是「设置」页，均可随时一眼感知并完成两步升级，且不打断当前操作流。
- **严格受限的本地回环测试钩子**：新增 `parse_loopback_test_url`，仅在环境变量 `GLIDEBAR_TEST_RELEASES_URL` 严格匹配 `http://127.0.0.1:<port>...` 时才允许替换 Releases API 地址用于本机联调，任何非 loopback 地址一律忽略并回退到硬编码官方 GitHub API，避免引入 SSRF 或劫持面。

## 4. 主要改动文件与关键实现

- **`crates/glidebar-core/src/updater.rs`**：新增 `TitlebarUpgradeState`、`TitlebarUpgradeAction`、`derive()`、`label()`、`parse_loopback_test_url()`、`download_url_for()` 与状态机单元测试。
- **`crates/glidebar-app/src/http.rs`**：重构 `fetch_releases_api()` 支持 `If-None-Match` 请求头与 `ApiFetchResult::{NotModified, Ok { body, etag }}` 响应解析，强化重定向白名单与响应体上限校验。
- **`crates/glidebar-app/src/updates.rs`**：
  - 新增 `staged_package_path()`、`clear_staged_package()`、`write_staged_package()`；
  - 扩展 `UpdateEvent`（新增 `DownloadStarted`）与 `UpdateOutcome`（新增 `NotModified`、`DownloadFailed` 及磁盘路径 `staged_path`）；
  - `install_downloaded()` 改为从 `staged_path` 读取后重新调用 `validate_install_release` 与 `replace_package`。
- **`crates/glidebar-app/src/ui/{layout,mod,render,theme,uia}.rs`**：
  - 在 `theme.rs` 新增亮/暗两套克制翡翠绿升级胶囊色板（`upgrade_bg`、`upgrade_hover_bg`、`upgrade_border`、`upgrade_ready_border`、`upgrade_text`）；
  - 在标题栏右侧渲染胶囊并完整接入命中测试、UIA 节点、2 小时定时触发与隐藏态收尾内存裁剪。

## 5. 验证与实测要点

- `cargo test --workspace` 覆盖 `TitlebarUpgradeState` 全状态流转、`parse_loopback_test_url` 白名单校验、以及磁盘暂存包验证与替换。
- 通过本地 `127.0.0.1` mock HTTP 服务器配合 `GLIDEBAR_TEST_RELEASES_URL` 实测完整链路：
  1. 首次静默检查命中新版本并缓存 ETag，标题栏出现「↑ 升级 vX.Y.Z」；
  2. 第二次定时检查携带 `If-None-Match` 返回 `304 Not Modified`，无多余 JSON 解析与状态抖动；
  3. 下载完成后确认 `data/staged_update.zip` 落盘且进程后台内存无显著上涨，标题栏变为「✓ 安装 vX.Y.Z」；
  4. 模拟下载断网失败时静默/温和回退到可重试状态，不卡死按钮。

## 6. 已知边界或后续演进

- 在本提交中，首次点击「↑ 升级 vX.Y.Z」会直接开始下载新版，用户尚无法在下载前先预览该版本的具体更新内容；紧接着在迭代 `10`（`333b83f`）中补齐了内嵌 Direct2D 更新日志确认弹窗，将完整升级体验升级为「先看更新日志 → 确认后再下载 → 就绪一键安装」。
