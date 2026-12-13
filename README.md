<div align="center">

# GlideBar

**让 Windows 11 原生任务栏丝滑滑出的超轻量工具 · 纯 Rust 原生开发 · 托盘常驻仅约 1～3 MB**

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

Windows 11 自带的「自动隐藏任务栏」经常反应迟钝、进出动画生硬，中途把鼠标移走更是会一顿一顿的，开关自动隐藏还容易把整理好的桌面图标打乱。**GlideBar** 直接接管原生任务栏的进出动画，不改任务栏样式、不装第三方 Dock，开箱即用：

- **丝滑进出，隐藏态彻底无痕** — 鼠标靠近屏幕底边顺滑升起，中途反手移开自然减速折返；收起隐藏时自动对任务栏启用 DWM 隐身，彻底消除底部 2px 白线，且默认开启 **游戏防误触模式**（全屏游戏/视频触底不误弹，仍可随时按 Win 键呼出）。
- **桌面图标双状态独立记忆，启停零错位** — 自动按屏幕分辨率与 DPI 分别记录任务栏常驻态和自动隐藏态的桌面图标布局（兼容 Wallpaper Engine），启用和停用任务栏都不会把桌面图标打乱。
- **纯 Rust 极致省内存，全程免打扰** — 屏蔽无关显卡驱动与输入法注入，关闭窗口缩入系统托盘后常驻内存仅 **约 1～3 MB**；支持「跟随系统 / 亮色 / 暗色」三态外观切换，默认隐藏底层组件托盘图标与右下角弹窗。
- **三档一键手感 + 实时微缩演练** — 内置「疾速 / 均衡 / 丝滑」三档预设，也支持像素级滑块微调；调参数时右侧微缩任务栏和物理轨迹曲线会实时联动演示一遍，手感好不好一眼看出来。
- **安全省心，系统更新和意外强杀都不怕** — 后台每 2 小时静默检查新版本，标题栏一键先看更新日志再确认升级；支持 **Windhawk 便携引擎免发版安全升级**（升级前静态预检接口，异常自动回滚）；即便被强杀或断电，下次打开也会自动恢复任务栏与桌面图标。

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
| **可调范围** | `1 ～ 32 像素` | `60 ～ 500 毫秒` | `60 ～ 500 毫秒` | `0 ～ 500 毫秒` | 默认开启「游戏防误触模式」（全屏防误弹，可随时按 Win 键呼出） |

<details>
<summary>查看「设置（外观、更新与便携运行时）」页面截图</summary>
<br />
<div align="center">
  <img src="docs/preview-updates.png" alt="GlideBar 设置与运行时管理页面" width="560" />
</div>
</details>

---

## 常见问题（FAQ）

**1. 关掉设置窗口后，GlideBar 去哪了？**
启用期间点右上角 `×` 只是把设置界面收进系统托盘并释放界面内存（后台常驻仅约 1～3 MB），任务栏动画继续生效。单击托盘图标或再次双击 `GlideBar.exe` 都能唤回窗口；如需彻底关闭并恢复任务栏与桌面图标，点界面右下角 **「退出 GlideBar」** 或右键托盘图标退出即可。

**2. 以后 Windows 更新后，内置引擎不兼容怎么办？**
切换到「设置」页，点击 **「检查运行时」** 即可独立升级内置便携版 Windhawk，无需干等 GlideBar 发新版。替换前会自动备份旧引擎并做静态导出符号预检，替换后还会执行启动健康自检——一旦不兼容或异常，立刻自动回滚到原先可用版本并给出明确原因。

**3. 如果被任务管理器强杀或意外断电，任务栏一直自动隐藏没恢复怎么办？**
不用手动翻系统设置。GlideBar 启用前会自动记录你原本的任务栏状态（`data/autohide_restore.json`）与桌面图标位置（`data/desktop_icons.json`），重新双击打开一次 `GlideBar.exe`，程序会自动清理本目录残留进程，并将任务栏自动隐藏与桌面图标布局一并恢复原状。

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
