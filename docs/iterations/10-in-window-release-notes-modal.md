# 10｜内嵌 Direct2D 更新日志确认弹窗与 Release Markdown 清洗解析

## 1. 元信息

- **锚定 Commit SHA**：`333b83f`
- **对应版本**：v1.1.0
- **日期**：2026-12-13
- **涉及模块**：`crates/glidebar-core/src/updater.rs`、`crates/glidebar-app/src/ui/{layout.rs,mod.rs,render.rs,uia.rs}`

## 2. 需求背景与痛点

迭代 `09` 上线标题栏「↑ 升级 vX.Y.Z」胶囊后，仍有两点用户决策体验缺口：
1. **盲升顾虑**：用户看到有新版时，往往希望先快速浏览「这个版本修了什么、改了什么」，再决定是否现在下载安装；直接点一下就开始下载显得唐突，而跳转到浏览器看 GitHub Releases 又会打断桌面操作流。
2. **GitHub Release 正文夹杂大量非日志噪声**：GlideBar 自动生成的 Release Notes 底部包含分隔线（`---`）以及「下载与使用」「产物信息（SHA-256 表格、校验命令）」等工程段落，且含 Markdown 加粗、行内代码、链接等原始符号，若原样塞进原生弹窗会极其杂乱难读。

## 3. 核心设计与关键取舍

- **内嵌软件 Direct2D 模态层而非新建系统弹窗 / WebView**：
  - 复用现有纯软件 Direct2D `Renderer`，在主窗口内覆盖半透明遮罩与居中圆角卡片，零额外窗口句柄、零浏览器内核依赖、自动适配当前亮/暗色主题，同时在主窗口关闭或缩入托盘时随渲染器一同彻底销毁，保持零后台内存开销。
  - **交互闭环设计**：
    - 当胶囊处于 `Available`（未下载）时，点击「↑ 升级 vX.Y.Z」改为先弹出更新日志确认弹窗；
    - 弹窗顶部显示目标版本号与关闭按钮，中部为可滚轮滚动的排版日志视图，底部提供「取消」与确认「升级」按钮，并支持 `Esc` 关闭、`Enter` 确认以及点击遮罩外侧取消；
    - 点击「升级」后关闭弹窗并触发异步下载，下载完成后胶囊变为「✓ 安装 vX.Y.Z」，再次点击即可直接覆盖安装重启。
- **纯 Rust 确定性 Markdown 清洗解析器（`parse_release_notes`）**：
  - 放在 `glidebar-core/src/updater.rs` 中，完全脱离 UI 渲染层并可独立做全面单元测试：
    - 遇到 Markdown 水平分隔线（`---`、`***`、`___`）或尾部的 `下载与使用`、`产物信息` 标题即自动截断，只保留面向用户的更新要点；
    - 将原始文本结构化解析为 `ReleaseNoteBlock::{Heading, Bullet, Paragraph}`；
    - 剥离行内 Markdown 语法（`**`、`__`、`` ` ``、`~~`、`[文本](链接)` → `文本`），跳过独立表格行；
    - 若某次 Release 正文为空，自动回退显示友好占位提示「暂无更新说明，可前往 GitHub Releases 查看详情」。
  - 同步提供 `release_notes_plain_text()` 将清洗后的结构化块拼接为纯文本暴露给 Windows UIA，保证屏幕阅读器与自动化脚本完整可读。

## 4. 主要改动文件与关键实现

- **`crates/glidebar-core/src/updater.rs`（+250 行）**：
  - 为 `Release` 结构体补齐 `#[serde(default)] pub body: String`；
  - 新增 `ReleaseNoteBlock`、`parse_release_notes()`、`release_notes_plain_text()`、行内 Markdown 清洗辅助函数及完整单元测试（覆盖标题/列表/截断分隔线/产物标题过滤/行内链接剥离/空正文兜底）。
- **`crates/glidebar-app/src/ui/layout.rs`**：计算居中弹窗卡片几何、可滚动正文裁切区、滚动条轨道及「取消 / 升级」按钮矩形，模态打开时接管命中测试防止误点底层控件。
- **`crates/glidebar-app/src/ui/mod.rs`**：维护弹窗开关态、解析缓存、滚轮滚动偏移与边界钳制，处理 `Esc` / `Enter` / 遮罩点击与确认后启动异步下载。
- **`crates/glidebar-app/src/ui/render.rs`（+377 行）**：实现半透明遮罩、卡片阴影/描边、基于 DirectWrite `IDWriteTextLayout` 的自适应换行排版与 `PushAxisAlignedClip` 滚动裁剪渲染（含细滚动条指示器）。
- **`crates/glidebar-app/src/ui/uia.rs`**：暴露弹窗正文与确认/取消按钮对应的 UIA 控件节点。

## 5. 验证与实测要点

- `cargo test --workspace` 覆盖 `parse_release_notes` 对真实 `generate_release_notes.py` 产物格式的解析，确认 `---` 以下的 SHA-256 与安装说明被完整裁剪，行内代码与加粗符号清洗干净。
- 搭配本地 mock Releases 服务实测长/短两类更新日志：验证弹窗文字换行无截断、滚轮上下滚动流畅且滚动条位置准确、底层页面不被穿透点击、亮暗色两套主题对比度清晰，点击「升级」后顺畅衔接下载与「✓ 安装」阶段。

## 6. 已知边界或后续演进

- 在迭代 `11`（`8a7b240`）中对弹窗内「升级」主按钮视觉风格做了进一步收敛，使其与标题栏克制翡翠绿胶囊色板（`upgrade_bg` / `upgrade_border` / `upgrade_text`）及文字居中对齐完全统一。
- 当前弹窗正文以只读清晰阅读为目标，不支持划词复制或点击内嵌超链接；如需完整校验值与原文，可前往「设置」页点击「项目仓库」或 GitHub Releases 查看。
