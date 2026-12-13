# GlideBar 需求迭代文档索引

本目录用于按时间顺序沉淀 **GlideBar** 从初版原型至今的每一次核心需求迭代，以「每次提交的大功能点」作为锚点，完整记录需求背景、核心设计、关键取舍、改动落点、实测验证与已知边界，确保每一项行为变更都有据可查、可追溯至精确的 Git Commit 与版本标签。

---

## 迭代总览时间线

| 编号 | 文档 | 锚定 Commit SHA | 对应版本 | 日期 | 核心迭代主题 |
| :---: | :--- | :--- | :---: | :---: | :--- |
| `01` | [01-initial-prototype-and-ci.md](01-initial-prototype-and-ci.md) | `1fbd48c`, `df70a27` | v1.0.0 前身 | 2026-12-12 | 初版原型：Windhawk C++ 扩展、C# WPF 设置界面、GitHub 更新与 Windows CI |
| `02` | [02-pure-rust-rewrite-and-stability.md](02-pure-rust-rewrite-and-stability.md) | `7fd5c61`, `befb649` | v1.0.0 | 2026-12-12 | 纯 Rust 三 Crate 架构重构（核心/扩展/界面）与 `wnd_proc` 重入崩溃修复 |
| `03` | [03-silent-startup-and-cancellable-progress.md](03-silent-startup-and-cancellable-progress.md) | `33128ab` | v1.0.0 | 2026-12-12 | 抑制 Windhawk 任务进度弹窗与首次启用可取消实时进度反馈 |
| `04` | [04-software-d2d-and-tray-memory-trim.md](04-software-d2d-and-tray-memory-trim.md) | `6364eb0` | v1.0.0 | 2026-12-12 | 切换纯软件 Direct2D DC 渲染与托盘隐藏态内存释放裁剪 |
| `05` | [05-safe-windhawk-runtime-updater-and-crash-recovery.md](05-safe-windhawk-runtime-updater-and-crash-recovery.md) | `4565ffe` | v1.0.0 | 2026-12-12 | Windhawk 便携运行时免发版安全升级、CI 清单同步与强杀自恢复 |
| `06` | [06-bento-ui-redesign-and-interactive-stage.md](06-bento-ui-redesign-and-interactive-stage.md) | `b82bf97`, `7bf9126` | v1.0.0 | 2026-12-12 | Bento 悬浮无边框重构、Variant A 紧凑单栏、地平线微光、微缩任务栏演练与三档预设 |
| `07` | [07-v1.0.0-release-pipeline-and-docs.md](07-v1.0.0-release-pipeline-and-docs.md) | `8eeeaad`, `99e102e`, `035a4e3` (`v1.0.0`), `d070dcb` | `v1.0.0` | 2026-12-12 | PowerShell 5.1/GUI 子系统 CI 硬化、中文自动发布说明流水线与 `v1.0.0` 文档截图体系 |
| `08` | [08-desktop-icons-cloak-theme-and-tray-focus.md](08-desktop-icons-cloak-theme-and-tray-focus.md) | `1d9bbaa` | v1.1.0 | 2026-12-13 | 桌面图标双状态独立保护、隐藏态 DWM 隐身、三态主题切换与托盘焦点被动回落防护 |
| `09` | [09-silent-etag-auto-update-and-titlebar-pill.md](09-silent-etag-auto-update-and-titlebar-pill.md) | `94a5c54` | v1.1.0 | 2026-12-13 | 2 小时静默 ETag 自动检查、磁盘暂存更新包与标题栏两段式翡翠绿升级胶囊 |
| `10` | [10-in-window-release-notes-modal.md](10-in-window-release-notes-modal.md) | `333b83f` | v1.1.0 | 2026-12-13 | 内嵌 Direct2D 更新日志确认弹窗与 GitHub Release Markdown 清洗解析 |
| `11` | [11-v1.1.0-ux-polish-ime-disable-and-release.md](11-v1.1.0-ux-polish-ime-disable-and-release.md) | `72edd61`, `8a7b240`, `4704917` (`v1.1.0`), `d41264a` | `v1.1.0` | 2026-12-13 | 游戏防误触模式重塑、文案精简、启动早期禁用 IME/TSF 与 `v1.1.0` 正式发版 |

> **历史覆盖校验**：自 `1fbd48c` 至 `d41264a` 共 20 次提交（含 `v1.0.0`、`v1.1.0` 两个正式版本标签）已全部归档并精确锚定至上述 11 篇迭代文档。

---

## 维护规范（强制执行）

1. **后续每次需求迭代必须同步新增对应锚点文档**：
   - 凡涉及新功能、核心交互调整、渲染/内存架构优化、CI/发布机制变更或重要缺陷修复，均须按顺序在 `docs/iterations/` 下新增 `NN-<slug>.md` 并同步更新本页总览时间线表格与根目录 `AGENTS.md` 索引表。
   - 若某次大功能伴随紧邻的修补提交（`fix` / `polish` / `chore`），应合并归入同一篇锚点文档并在「元信息」中列出全部关联 Commit SHA；独立大功能则各自成篇，严禁遗漏锚点。
2. **涉及 UI / 功能变更发版前必须同步更新 README 与预览图**：
   - 每次正式发版前，除同步更新 `CHANGELOG.md`、版本号清单及新增迭代文档外，凡涉及界面布局、交互文案、参数预设或核心能力口径变化，必须同步更新根目录 `README.md` 与 `docs/preview-main.png`、`docs/preview-updates.png` 实机截图，确保仓库首页与实际发布二进制严格一致。
3. **统一 6 段式文档结构**：
   - 每篇迭代文档须保持统一、干货、可追溯的中文结构：
     1. **元信息**（锚定 Commit SHA / 对应版本 / 日期 / 涉及模块）
     2. **需求背景与痛点**
     3. **核心设计与关键取舍**
     4. **主要改动文件与关键实现**
     5. **验证与实测要点**
     6. **已知边界或后续演进**
4. **发布包清单隔离确认**：
   - `Package.ps1` 与 `crates/glidebar-core/src/distribution.rs` 中的 `FILES` 均采用严格白名单机制，仅打包 16 个运行时必需文件及 `distribution/LICENSE`、`distribution/README.md`。
   - `docs/`（包括本目录 `docs/iterations/` 与预览截图 `docs/preview-*.png`）以及根目录 `AGENTS.md` 均**不会**进入 `GlideBar-win-x64.zip` 发布包清单，也不会影响自更新校验与体积。
