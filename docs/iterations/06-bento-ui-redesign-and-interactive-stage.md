# 06｜Bento 无边框悬浮重构、Variant A 紧凑单栏与微缩演练舞台

## 1. 元信息

- **锚定 Commit SHA**：`b82bf97`（Glimpse 风格 Bento 悬浮壳体与无边框自定义顶栏重构）、`7bf9126`（Variant A 紧凑单栏、地平线微光、实时微缩任务栏演练与三档预设）
- **对应版本**：v1.0.0
- **日期**：2026-12-12
- **涉及模块**：`crates/glidebar-app/src/ui/{layout.rs,mod.rs,render.rs,theme.rs,uia.rs}`

## 2. 需求背景与痛点

纯 Rust 初版 UI 虽已脱离 WPF，但在视觉精致度与参数可理解性上仍有明显不足：
1. **传统标题栏 + 侧边栏偏笨重**：原生 Win32 标题栏在深浅色切换与高分屏上割裂感较强，且 `880x720` 的三栏 Bento 形态（`b82bf97`）对一个只有两页功能的小工具而言留白过多、桌面占地偏大。
2. **手感参数抽象难直观评估**：普通用户面对「触发距离 8px / 展开 165ms / 收起 145ms / 离开等待 28ms」四个数字，很难在不反复切回桌面试滑的情况下判断手感好不好，也缺乏一键切换典型手感的快捷入口。

## 3. 核心设计与关键取舍

- **两步演进：先建 Bento 视觉体系（`b82bf97`），再收敛为 Variant A 紧凑单栏（`7bf9126`）**：
  - `b82bf97` 确立了 Glimpse 风格的碳黑/瓷白中性色板、DWM 无边框圆角窗口（`DWMWCP_ROUND` + `DWMWA_BORDER_COLOR`）、自绘一体式顶栏（支持顶栏拖动与四边缩放命中测试）以及细腻的卡片层次与胶囊微芯片控件。
  - `7bf9126` 果断砍掉左侧 `214px` 侧边栏与最大化按钮，将窗口默认尺寸收紧为 `640x672`（最小 `580x560`）的单栏悬浮实用工具形态：顶部一体栏左侧展示品牌徽章与版本号、居中为两页分段切换胶囊、右侧仅保留最小化与关闭按钮；底部新增 `44px` 纤细底栏统一安放保存状态提示与退出操作。
- **「地平线微光」主控卡**：启用态在主控卡底边渲染天青色柔光渐变地平线与底部微光晕，以克制的视觉语言呼应「从屏幕底边唤出任务栏」的核心交互隐喻。
- **「动效曲线 + 会动的微缩任务栏」实时联动舞台**：
  - 左侧基于核心层真实 `Motion::to` 物理算法实时绘制轨迹曲线与天青滑行光点；
  - 右侧渲染微缩桌面底边与微缩任务栏模型，在拖动滑块或切换预设时实时按当前 `Show`/`Hide`/`Leave` 参数完整演练「展开 → 停留 → 收起」过程，所见即所得。
- **三档一键手感预设微胶囊**：内置 `MOTION_PRESETS` 三档预设，点击即自动写入并实时生效，且仅在四个参数完全匹配时高亮对应胶囊（手工微调任意滑块后自动取消高亮）：
  - **疾速**：`Edge 6px / Show 110ms / Hide 95ms / Leave 10ms`
  - **均衡**（默认）：`Edge 8px / Show 165ms / Hide 145ms / Leave 28ms`
  - **丝滑**：`Edge 10px / Show 260ms / Hide 230ms / Leave 60ms`

## 4. 主要改动文件与关键实现

- **`crates/glidebar-app/src/ui/theme.rs`**：建立完整的亮/暗色语义色板（`canvas`、`shell_bg`、`card_bg`、`card_active_tint`、`pill_*`、`chip_*`、`btn_primary_*` 等）及 DWM 边框/圆角/沉浸暗色属性同步辅助函数。
- **`crates/glidebar-app/src/ui/layout.rs`**：
  - 定义 `DEFAULT_WINDOW_WIDTH = 640.0`、`DEFAULT_WINDOW_HEIGHT = 672.0`、`TITLEBAR_HEIGHT = 48.0`、`FOOTER_HEIGHT = 44.0`；
  - 定义 `TitleBarButton { Minimize, Close }` 与 `MOTION_PRESETS` 常量及 `MotionPreset::matches()`；
  - 统一驱动渲染几何、鼠标命中测试与 UIA 边界框的单源布局计算。
- **`crates/glidebar-app/src/ui/render.rs`**：实现无边框顶栏、地平线微光卡片、实时物理曲线图与微缩任务栏同步动画舞台的纯软件 Direct2D 绘制。
- **`crates/glidebar-app/src/ui/mod.rs` & `uia.rs`**：
  - 处理自定义顶栏 `WM_NCHITTEST`（拖动与四边缩放）、分段导航切换、三档预设点击与实时演练动画驱动；
  - 将 `ControlId::PresetFast` / `PresetBalanced` / `PresetSmooth` 完整接入 Windows UIA 树与键盘导航，确保 `tests/Test-Panel.ps1` 自动化兼容。

## 5. 验证与实测要点

- 在 100% / 150% / 175% DPI 缩放下检查无边框圆角、顶栏拖动、四边缩放与最小尺寸约束，文字与 1px 描边清晰无模糊。
- 切换 Windows 系统深/浅主题，确认窗口色板与原生 DWM 边框同步自适应。
- 点击「疾速 / 均衡 / 丝滑」微胶囊及拖动 4 个滑块，观察左侧曲线与右侧微缩任务栏同步联动，并运行 `tests/Test-Panel.ps1` 验证全部 UIA 节点与交互链路。

## 6. 已知边界或后续演进

- 本阶段主题仅自动跟随系统，尚未提供应用内手动亮/暗切换；该能力在迭代 `08` 中作为「设置」页顶部「外观」三态切换卡片补齐。
- 本阶段标题栏右侧仅含最小化与关闭按钮；迭代 `09` 利用顶栏右侧剩余空间引入了低打扰的翡翠绿「↑ 升级 / ✓ 安装」两段式胶囊按钮。
