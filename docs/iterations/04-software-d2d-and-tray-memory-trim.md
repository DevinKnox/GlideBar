# 04｜纯软件 Direct2D DC 渲染切换与托盘隐藏态内存释放

## 1. 元信息

- **锚定 Commit SHA**：`6364eb0`
- **对应版本**：v1.0.0
- **日期**：2026-12-12
- **涉及模块**：`crates/glidebar-app/Cargo.toml`、`crates/glidebar-app/src/ui/mod.rs`、`crates/glidebar-app/src/ui/render.rs`

## 2. 需求背景与痛点

GlideBar 是一个绝大多数时间缩在系统托盘里静默工作的超轻量工具，但在 Windows 11 实机排查任务管理器与加载模块列表时发现：
1. **GPU 驱动栈带来沉重常驻开销**：使用默认 `ID2D1HwndRenderTarget`（硬件加速路径）会隐式拉入 `d3d11.dll`、`dxgi.dll` 及显卡厂商用户态驱动（如 NVIDIA 驱动 DLL），即便窗口已隐藏，常驻工作集与私有提交内存依然居高不下（可达数十 MB）。
2. **隐藏态未释放离屏与渲染资源**：窗口缩入托盘后，Direct2D 渲染目标、DirectWrite 字体格式对象与离屏缓冲仍常驻内存，且动画定时器与重绘逻辑未彻底休眠。

## 3. 核心设计与关键取舍

- **全面切换至纯软件 Direct2D DC 双缓冲渲染**：
  - 放弃 `ID2D1HwndRenderTarget`，改用 `ID2D1DCRenderTarget`（`D2D1_RENDER_TARGET_TYPE_SOFTWARE`）搭配 GDI 32 位 `DIBSection` 离屏内存 DC，绘制完成后一次性 `BitBlt` 到窗口 DC。
  - **关键取舍**：设置面板是低频、小尺寸矢量表单与轻量动画界面，CPU 软件光栅化在 60fps 下开销极低且零闪烁，却能彻底剥离 D3D11/DXGI 与 GPU 用户态驱动栈，从根源消灭显存与驱动 DLL 内存膨胀。
- **托盘隐藏态「销毁渲染器 + 双重延迟裁剪」策略**：
  - 调用 `hide_window()` 缩入托盘时，立即停止 `TIMER_ANIM`、将 `self.renderer` 置为 `None`（释放全部 Direct2D/DirectWrite/GDI DIBSection 资源），跳过隐藏期间所有 `InvalidateRect`。
  - 借用释放后立即通过 `PendingWinOp::TrimMemory` 执行一次 `HeapCompact` + `SetProcessWorkingSetSizeEx(..., usize::MAX, usize::MAX)` + `K32EmptyWorkingSet`，并启动 600ms 单次定时器 `TIMER_TRIM_MEMORY` 执行第二次裁剪，回收 `SW_HIDE` 后 Win32/DWM 异步释放的页面。
  - 再次唤回窗口时按需无损重建 `Renderer`，对用户完全透明。

## 4. 主要改动文件与关键实现

- **`crates/glidebar-app/Cargo.toml`**：新增 `Win32_System_Memory`、`Win32_System_ProcessStatus` 特性以调用堆压缩与工作集裁剪 API。
- **`crates/glidebar-app/src/ui/render.rs`**：重构 `Renderer`，移除 `HwndRenderTarget` 依赖，改为软件 `ID2D1DCRenderTarget` + GDI 兼容 DC / `CreateDIBSection` 双缓冲，并在窗口尺寸或 DPI 变化时按需重建 DIB 缓冲。
- **`crates/glidebar-app/src/ui/mod.rs`**：
  - 将 `AppState.renderer` 改为 `Option<Renderer>`；
  - 新增 `trim_process_memory()`、`PendingWinOp::TrimMemory` 与 `TIMER_TRIM_MEMORY`（600ms 延迟二次裁剪）；
  - `invalidate()` 与 `set_status()` 增加 `self.window_visible` 守卫，确保托盘隐藏态零无效重绘与零空转定时器。

## 5. 验证与实测要点

- 使用 Process Explorer / 任务管理器检查运行中的 `GlideBar.exe` 模块列表，确认不再加载 `d3d11.dll`、`dxgi.dll` 及显卡厂商用户态驱动 DLL。
- 启用后关闭设置窗体缩入系统托盘：刚进托盘裁剪瞬间工作集可降至亚兆级（约 0.3 MB）；经长期后台稳定运行实测，任务管理器显示常驻内存稳定维持在 **2.0～2.6 MB**（对应文档口径「约 1～3 MB」）。
- 反复执行「关闭进托盘 → 单击托盘唤回 → 拖动滑块 → 再进托盘」，确认界面无花屏、无句柄泄漏且唤回响应迅速。

## 6. 已知边界或后续演进

- 在移除 GPU 驱动栈后，Windows 第三方输入法（IME/TSF TIP DLL）的自动注入成为后台进程私有内存的另一大隐藏来源；这一问题已在迭代 `11`（`8a7b240`）通过启动最早期调用 `ImmDisableIME` / `ImmDisableTextFrameService` 彻底封堵。
- 后续迭代 `09` 进一步配合将待安装更新包暂存到磁盘文件 `data/staged_update.zip` 并在后台检查/下载结束后自动触发裁剪，保持长期托盘运行的内存稳定性。
