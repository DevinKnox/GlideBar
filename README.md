<div align="center">

# GlideBar

**让 Windows 11 原生任务栏丝滑滑出的超轻量工具 · 纯 Rust 原生开发 · 托盘常驻不到 1 MB**

[![Release](https://img.shields.io/github/v/release/DevinKnox/GlideBar?style=flat-square&label=Release&color=3B82F6)](https://github.com/DevinKnox/GlideBar/releases/latest)
[![Windows Build](https://img.shields.io/github/actions/workflow/status/DevinKnox/GlideBar/windows.yml?branch=master&style=flat-square&label=Windows%20CI)](https://github.com/DevinKnox/GlideBar/actions/workflows/windows.yml)
[![Platform](https://img.shields.io/badge/Platform-Windows%2011%20x64-0EA5E9?style=flat-square)](https://github.com/DevinKnox/GlideBar/releases/latest)
[![Language](https://img.shields.io/badge/Language-Rust-F97316?style=flat-square)](Cargo.toml)
[![License](https://img.shields.io/github/license/DevinKnox/GlideBar?style=flat-square&color=10B981)](LICENSE)

<br />

<img src="docs/preview-main.png" alt="GlideBar 主界面预览" width="560" />

</div>

---

## 为什么用 GlideBar？

Windows 11 自带的「自动隐藏任务栏」经常反应迟钝、进出动画生硬，中途把鼠标移走更是会一顿一顿的。**GlideBar** 直接接管原生任务栏的进出动画，不改任务栏样式、不装第三方 Dock，开箱即用：

- **丝滑进出，中途反手也跟手** — 鼠标靠近屏幕底边就顺滑升起，滑到一半移开鼠标会从当前速度和位置自然减速折返，彻底告别生硬卡顿。
- **绝不挤占窗口高度** — 任务栏直接在应用窗口上方平滑滑出，不会把你的浏览器、编辑器或无边框全屏窗口来回挤压重排。
- **纯 Rust 轻量省内存，全程免打扰** — 告别臃肿框架，关闭窗口自动缩入系统托盘后常驻内存 **不到 1 MB**（零显卡驱动占用）；默认隐藏底层组件托盘图标与右下角弹窗，安静干活不刷存在感。
- **三档一键手感 + 实时微缩演练** — 内置「疾速 / 均衡 / 丝滑」三档预设，也支持像素级滑块微调；调参数时右侧微缩任务栏和物理轨迹曲线会实时联动演示一遍，手感好不好一眼看出来。
- **安全省心，系统更新和意外强杀都不怕** — 支持应用内更新与 **Windhawk 便携引擎免发版安全升级**（升级前静态预检接口，异常自动回滚）；即便被任务管理器强杀或断电，下次打开也会自动恢复系统原来的任务栏设置。

---

## 3 步快速上手

1. **下载压缩包**：前往 [**Releases 页面**](https://github.com/DevinKnox/GlideBar/releases/latest) 下载最新的 `GlideBar-win-x64.zip`。
2. **解压到普通文件夹**：解压到任意有写入权限的本地目录（例如 `D:\Tools\GlideBar`，**请保持 `work/portable` 等目录结构完整**）。
3. **打开开关即可生效**：双击运行 `GlideBar.exe`，打开顶部开关就能立刻体验丝滑任务栏。

> **小贴士**：首次启用需要自动在后台下载约 7.6 MB 的当前系统任务栏调试符号（通常等待十几秒，期间可随时再点开关安全取消）；下载完成后，以后每次启用只需 **1～2 秒**。请确保 Windows 系统设置中的「动画效果」已开启。

---

## 手感参数与预设一览

在「任务栏」页可直接点选顶部三档微胶囊预设，也可以拖动滑块（或选中后用键盘方向键微调），所有修改自动保存并实时生效：

| 预设档位 | 底部触发距离 (`Edge`) | 展开时间 (`Show`) | 收起时间 (`Hide`) | 离开后等待 (`Leave`) | 适用风格 |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **疾速** | `6 像素` | `110 毫秒` | `95 毫秒` | `10 毫秒` | 干脆利落、即碰即出 |
| **均衡**（默认） | `8 像素` | `165 毫秒` | `145 毫秒` | `28 毫秒` | 兼顾跟手与防误触 |
| **丝滑** | `10 像素` | `260 毫秒` | `230 毫秒` | `60 毫秒` | 柔和舒缓、留白容错 |
| **可调范围** | `1 ～ 32 像素` | `60 ～ 500 毫秒` | `60 ～ 500 毫秒` | `0 ～ 500 毫秒` | 另支持「允许在全屏窗口上方显示」开关 |

<details>
<summary>查看「应用更新与便携运行时」页面截图</summary>
<br />
<div align="center">
  <img src="docs/preview-updates.png" alt="GlideBar 应用更新与运行时管理页面" width="560" />
</div>
</details>

---

## 常见问题（FAQ）

**1. 关掉设置窗口后，GlideBar 去哪了？**
启用期间点右上角 `×` 只是把设置界面收进系统托盘并释放界面内存（后台常驻不到 1 MB），任务栏动画继续生效。单击托盘图标或再次双击 `GlideBar.exe` 都能唤回窗口；如需彻底关闭并恢复任务栏设置，点界面右下角 **「退出 GlideBar」** 或右键托盘图标退出即可。

**2. 以后 Windows 更新后，内置引擎不兼容怎么办？**
切换到「应用更新」页，点击 **「检查运行时」** 即可独立升级内置便携版 Windhawk，无需干等 GlideBar 发新版。替换前会自动备份旧引擎并做静态导出符号预检，替换后还会执行启动健康自检——一旦不兼容或异常，立刻自动回滚到原先可用版本并给出明确原因。

**3. 如果被任务管理器强杀或意外断电，任务栏一直自动隐藏没恢复怎么办？**
不用手动翻系统设置。GlideBar 启用前会自动记录你原本的任务栏状态（`data/autohide_restore.json`），重新双击打开一次 `GlideBar.exe`，程序会自动清理本目录残留进程并将任务栏自动隐藏恢复原状。

**4. 我电脑上已经单独安装了 Windhawk，怎么用？**
GlideBar 独立版自带便携 Windhawk，与已运行的独立 Windhawk 不能同时启动。如果你已经常驻安装版 Windhawk，可以直接在 Windhawk 里点 **Create a New Mod**，把仓库根目录的 `glidebar.wh.cpp` 完整粘进去编译启用即可（开启系统「自动隐藏任务栏」与「动画效果」）。

---

## 开发者与源码构建

工作区采用 3-crate 纯 Rust 结构，无外部运行时依赖：

```text
crates/glidebar-core  # 平台无关核心：物理动效轨迹、状态与遮挡策略、配置、PE 预检、安全更新与回滚
crates/glidebar-mod   # 纯 Rust cdylib 任务栏扩展（glidebar.dll），对接 Windhawk C ABI 与 XAML Composition
crates/glidebar-app   # 纯 Rust 原生 Win32/Direct2D 设置程序（GlideBar.exe）、托盘、UIA 树与自动更新
```

<details>
<summary>展开查看本地源码构建、打包与测试命令</summary>

### 环境要求
- Windows 11 x64、PowerShell 5.1+、7-Zip、Rust 稳定版工具链（MSVC + Windows SDK）
- 下载 [Windhawk 1.7.3 官方离线包](https://github.com/ramensoftware/windhawk/releases/tag/v1.7.3) `windhawk_setup_offline.exe` 放入仓库 `work/` 目录

### 编译与运行
```powershell
.\Build.ps1          # 编译 glidebar.dll 与 GlideBar.exe
.\GlideBar.cmd       # 打开设置界面（支持 -Seconds 30 临时预览）
.\Build-UI.ps1       # 仅重编设置界面 GlideBar.exe
```

### 打包与测试
```powershell
cargo test --workspace    # 运行全部 Rust 核心单元测试
.\Package.ps1             # 生成 work/GlideBar-win-x64.zip 发布包
.\tests\Test-Package.ps1  # 校验发布包完整性、配置与占用回滚
.\tests\Test-Panel.ps1    # 通过 Windows UIA 自动化验证设置窗口（支持 -Desktop）
```

</details>

### 兼容范围、致谢与协议

- **兼容范围**：针对 **Windows 11 24H2 x64** 主屏幕底部原生任务栏开发与实机验证；独占全屏游戏与副屏任务栏暂不在验证范围内。
- **开源致谢**：XAML 与动画调用参考 jinSeong-P 的 [Taskbar Auto-Hide Motion](https://github.com/jinSeong-P/windhawk-floating-dock)（GPL-3.0）；原生任务栏接口参考 m417z 的 [Taskbar auto-hide fine tuning](https://windhawk.net/mods/taskbar-auto-hide-keyboard-only)（GPL-3.0）；扩展注入由 [Windhawk](https://github.com/ramensoftware/windhawk) 提供支持。
- **开源协议**：本项目基于 **GPL-3.0-only** 协议开源，详见 [LICENSE](LICENSE)。更新记录见 [CHANGELOG.md](CHANGELOG.md)。
