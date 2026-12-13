// ==WindhawkMod==
// @id              glidebar
// @name            GlideBar
// @description     鼠标接近屏幕底部时滑出原生任务栏，支持在动画途中改变方向
// @version         1.1.0
// @author          GlideBar
// @license         GPL-3.0
// @include         explorer.exe
// @architecture    x86-64
// @compilerOptions -lole32 -loleaut32 -lruntimeobject -lshell32 -lcomctl32 -ldwmapi
// ==/WindhawkMod==

// SPDX-License-Identifier: GPL-3.0-only
// XAML 访问和任务栏接口参考 jinSeong-P 的 Taskbar Auto-Hide Motion
// 以及 m417z 的 Taskbar auto-hide fine tuning，来源和许可见 README.md。

// ==WindhawkModReadme==
/*
# GlideBar

适用于 Windows 11 24H2 x64 的主屏幕底部任务栏。
请在「设置 → 个性化 → 任务栏 → 任务栏行为」中启用「自动隐藏任务栏」。
GlideBar 保留 Windows 的工作区和任务栏交互，使用 Windows Composition 播放滑动动画。
*/
// ==/WindhawkModReadme==

// ==WindhawkModSettings==
/*
- edgePixels: 8
  $name: 底部触发区域高度（物理像素）
  $description: 范围 1 到 32。显示后整个任务栏都可以停留。
- showMs: 165
  $name: 完整滑入时间（毫秒）
  $description: 范围 60 到 500。
- hideMs: 145
  $name: 完整滑出时间（毫秒）
  $description: 范围 60 到 500。
- leaveMs: 28
  $name: 离开后等待时间（毫秒）
  $description: 范围 0 到 500。返回任务栏会取消等待。
- fullscreen: true
  $name: 允许在全屏窗口上方显示
  $description: 适用于一般无边框全屏窗口。独占全屏应用由系统管理。
- diagnostics: false
  $name: 启用诊断
  $description: 在任务栏窗口上公开动画阶段与计数，供本机集成测试读取。
*/
// ==/WindhawkModSettings==

#include <algorithm>
#include <cmath>

namespace glide {

// 位置 0 表示展开，1 表示隐藏。速度单位为每毫秒移动的任务栏高度。
struct Sample {
    double position;
    double velocity;
};

struct Motion {
    Sample start;
    double turn;
    double target;
    double brakeMs;
    double travelMs;
    double slope;

    static Motion To(Sample from, double target, double fullMs) {
        double brake = 0;
        double turn = from.position;
        if ((target - turn) * from.velocity < 0) {
            // 匀减速到零，再反向。制动距离限制在剩余空间内。
            const double room = from.velocity > 0 ? 1 - turn : turn;
            brake = std::min(22.0, 1.8 * room / std::abs(from.velocity));
            turn += 0.5 * brake * from.velocity;
        }
        const double distance = target - turn;
        double time = fullMs * std::sqrt(std::abs(distance));
        double slope = 0;
        if (brake == 0 && distance * from.velocity > 0) {
            time = std::min(time, 3.0 * distance / from.velocity);
            slope = time * from.velocity / distance;
        }
        return {from, turn, target, brake, time, slope};
    }

    double Duration() const { return brakeMs + travelMs; }

    Sample At(double ms) const {
        if (ms >= Duration()) return {target, 0};
        if (ms <= 0) return start;
        if (ms < brakeMs) {
            const double t = ms / brakeMs;
            return {start.position + start.velocity * ms * (1 - t / 2),
                    start.velocity * (1 - t)};
        }
        // 与 Composition 的三次 Bézier 控制点使用同一条曲线。
        const double t = (ms - brakeMs) / travelMs;
        const double p = t * t * (3 - 2*t) + slope*t*(1-t)*(1-t);
        const double v = 6*t*(1-t) + slope*(1-t)*(1-3*t);
        return {turn + (target - turn) * p, (target - turn) * v / travelMs};
    }
};

enum class Zone { Outside, Bar, Edge };

Zone PointerZone(int x, int y, int left, int right, int bottom, int height, int edge) {
    if (x < left || x >= right || y >= bottom || y < bottom - height)
        return Zone::Outside;
    return y >= bottom - edge ? Zone::Edge : Zone::Bar;
}

}  // namespace glide

#ifdef WH_MOD

#include <windhawk_utils.h>
#include <dwmapi.h>
#include <shellapi.h>
#include <atomic>
#include <chrono>
#include <string_view>
#undef GetCurrentTime
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Numerics.h>
#include <winrt/Windows.UI.Composition.h>
#include <winrt/Windows.UI.Xaml.h>
#include <winrt/Windows.UI.Xaml.Controls.h>
#include <winrt/Windows.UI.Xaml.Hosting.h>

namespace {
namespace xaml = winrt::Windows::UI::Xaml;
namespace comp = winrt::Windows::UI::Composition;
using winrt::Windows::Foundation::Numerics::float3;
using Clock = std::chrono::steady_clock;
using glide::Zone;
using glide::Motion;
using glide::Sample;

struct Settings {
    int edge, showMs, hideMs, leaveMs;
    bool fullscreen, diagnostics;
} settings;

constexpr UINT_PTR nativeHideTimer = 2;
constexpr int mouseReveal = 15;
constexpr UINT passiveHandoffMessage = WM_APP + 1;
constexpr int passiveSuppressMs = 150;
UINT controlMessage;
UINT settingsMessage;
std::atomic<bool> unloading = false;
std::atomic<HWND> attached = nullptr;

using WndProcFn = LRESULT(WINAPI*)(void*, HWND, UINT, WPARAM, LPARAM, bool*);
using SlideFn = void(WINAPI*)(void*, HWND, const RECT*, HMONITOR, bool, bool);
using UnhideFn = void(WINAPI*)(void*, int, int);
using HideFn = void(WINAPI*)(void*);
using HostFn = void*(WINAPI*)(void*, void**);
using ReleaseFn = void(WINAPI*)(void*);
WndProcFn nativeWndProc;
SlideFn nativeSlide;
UnhideFn unhide;
HideFn nativeHide;
HostFn getHost;
ReleaseFn releaseHost;
void *trayInterface, *siteInterface, *frameHeight;
constexpr size_t elementOffset = 0x10;

void* FindInterface(void* object, void* table) {
    if (!object) return nullptr;
    auto slots = static_cast<void**>(object);
    for (int i = 0; i < 20; ++i) {
        if (slots[i] == table) return slots + i;
    }
    return nullptr;
}

// 共享指针由 taskbar.dll 创建，引用计数也必须交还给同一模块。
struct TaskbarHost {
    void* parts[2]{};
    ~TaskbarHost() {
        if (parts[1]) releaseHost(parts[1]);
    }
};

xaml::UIElement TaskbarContent(HWND bar) {
    HWND band = static_cast<HWND>(GetPropW(bar, L"TaskbandHWND"));
    if (!band) return nullptr;
    auto site = FindInterface(reinterpret_cast<void*>(GetWindowLongPtrW(band, 0)), siteInterface);
    if (!site) return nullptr;
    TaskbarHost host;
    getHost(site, host.parts);
    if (!host.parts[0]) return nullptr;
    auto source = *reinterpret_cast<IUnknown**>(
        static_cast<BYTE*>(host.parts[0]) + elementOffset);
    xaml::FrameworkElement frame{nullptr};
    if (!source || FAILED(source->QueryInterface(winrt::guid_of<xaml::FrameworkElement>(),
                                                winrt::put_abi(frame)))) return nullptr;
    auto root = frame.XamlRoot();
    return root ? root.Content() : nullptr;
}

bool ClassIs(HWND hwnd, std::wstring_view name) {
    wchar_t actual[96]{};
    return GetClassNameW(hwnd, actual, ARRAYSIZE(actual)) && name == actual;
}

bool AutoHideEnabled() {
    APPBARDATA data{};
    data.cbSize = sizeof(data);
    return SHAppBarMessage(ABM_GETSTATE, &data) & ABS_AUTOHIDE;
}

bool CoversScreen(HWND window, const RECT& screen) {
    RECT rect{};
    return window && !IsZoomed(window) && !ClassIs(window, L"Progman") &&
           !ClassIs(window, L"WorkerW") && GetWindowRect(window, &rect) &&
           rect.left <= screen.left && rect.right >= screen.right &&
           rect.top <= screen.top && rect.bottom >= screen.bottom;
}

bool IsTaskSwitcher(HWND window) {
    return ClassIs(window, L"XamlExplorerHostIslandWindow") ||
           ClassIs(window, L"MultitaskingViewFrame") ||
           ClassIs(window, L"TaskSwitcherWnd") ||
           ClassIs(window, L"TaskSwitcherOverlayWnd");
}

bool RectsIntersect(const RECT& a, const RECT& b) {
    return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
}

bool IsPanel(HWND window) {
    if (ClassIs(window, L"Windows.UI.Core.CoreWindow")) {
        DWORD pid{};
        GetWindowThreadProcessId(window, &pid);
        HANDLE process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if (!process) return false;
        wchar_t file[MAX_PATH]{};
        DWORD length = ARRAYSIZE(file);
        const BOOL found = QueryFullProcessImageNameW(process, 0, file, &length);
        CloseHandle(process);
        if (!found) return false;
        std::wstring_view path(file, length);
        return path.ends_with(L"\\ShellExperienceHost.exe") || path.ends_with(L"\\SearchHost.exe") ||
               path.ends_with(L"\\StartMenuExperienceHost.exe");
    }
    return ClassIs(window, L"TaskListThumbnailWnd") || ClassIs(window, L"#32768") ||
           ClassIs(window, L"TopLevelWindowForOverflowXamlIsland") ||
           ClassIs(window, L"NotifyIconOverflowWindow") ||
           ClassIs(window, L"ControlCenterWindow");
}

enum class Phase { Idle = 1, Hidden, Showing, Shown, Hiding };
enum class TopmostRestore { Untouched, RestoreNotTopmost, KeepTopmost };

// 仅在 Shell_TrayWnd 所在线程操作 XAML、计时器与交互状态。
struct Controller {
    HWND hwnd{};
    void* host{};
    Phase phase = Phase::Idle;
    RECT screen{};
    int height{};
    TopmostRestore topmostRestore = TopmostRestore::Untouched;
    bool hovered{};
    bool committing{};
    bool ready{};
    bool cloaked{};
    Clock::time_point departure{};
    Clock::time_point started{};
    Motion motion{};
    xaml::UIElement root{nullptr};
    comp::Compositor compositor{nullptr};
    comp::Vector3KeyFrameAnimation animation{nullptr};
    float3 base{};
    double opacity{};
    float travel{};
    unsigned starts{}, reversals{};

    HWND clockWindow{};
    Clock::time_point nextRefresh{};
    Clock::time_point nextOcclusionCheck{};
    Clock::time_point passiveSuppressUntil{};

    static void ForceUncloak(HWND target) {
        if (!target) return;
        const BOOL val = FALSE;
        DwmSetWindowAttribute(target, DWMWA_CLOAK, &val, sizeof(val));
    }

    void SetCloaked(bool cloak) {
        if (!hwnd) {
            cloaked = false;
            return;
        }
        if (cloak != cloaked) {
            const BOOL val = cloak ? TRUE : FALSE;
            DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, &val, sizeof(val));
            cloaked = cloak;
        }
        if (settings.diagnostics) {
            SetPropW(hwnd, L"GlideBar.Cloaked",
                     reinterpret_cast<HANDLE>(static_cast<UINT_PTR>(cloaked ? 1 : 0)));
        }
    }

    void SetPhase(Phase value) {
        phase = value;
        SetPropW(hwnd, L"GlideBar.Phase", reinterpret_cast<HANDLE>(static_cast<UINT_PTR>(phase)));
        if (!settings.diagnostics) return;
        SetPropW(hwnd, L"GlideBar.Starts", reinterpret_cast<HANDLE>(static_cast<UINT_PTR>(starts)));
        SetPropW(hwnd, L"GlideBar.Reversals", reinterpret_cast<HANDLE>(static_cast<UINT_PTR>(reversals)));
        SetPropW(hwnd, L"GlideBar.Cloaked",
                 reinterpret_cast<HANDLE>(static_cast<UINT_PTR>(cloaked ? 1 : 0)));
        Wh_Log(L"阶段 %d，动画 %u，反向 %u，隐身 %d", static_cast<int>(value), starts, reversals,
               cloaked ? 1 : 0);
    }

    bool Running() const { return phase == Phase::Showing || phase == Phase::Hiding; }

    double Elapsed() const {
        return std::chrono::duration<double, std::milli>(Clock::now() - started).count();
    }

    void StopAnimation() {
        if (animation) {
            root.StopAnimation(animation);
            animation = nullptr;
        }
    }

    void Rest(bool hidden) {
        if (!hidden) SetCloaked(false);
        StopAnimation();
        if (root) {
            root.Translation(base);
            root.Opacity(hidden ? 0.0 : opacity);
        }
        committing = false;
        departure = {};
        if (hidden) {
            hovered = false;
            nextOcclusionCheck = {};
            Lower();
            SetCloaked(true);
        }
        SetPhase(hidden ? Phase::Hidden : Phase::Shown);
    }

    void Lower() {
        const bool shouldDemote = topmostRestore == TopmostRestore::RestoreNotTopmost;
        topmostRestore = TopmostRestore::Untouched;
        if (!shouldDemote) return;
        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0,
                     SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER);
    }

    void Reset() {
        ForceUncloak(hwnd);
        cloaked = false;
        StopAnimation();
        if (root) {
            root.Translation(base);
            root.Opacity(opacity);
        }
        root = nullptr;
        compositor = nullptr;
        Lower();
        hovered = committing = false;
        departure = {};
        nextOcclusionCheck = {};
        passiveSuppressUntil = {};
        SetPhase(Phase::Idle);
    }

    bool Bind() {
        auto element = TaskbarContent(hwnd);
        if (!element) return false;
        if (element == root) return true;
        Reset();
        root = element;
        base = root.Translation();
        opacity = root.Opacity();
        compositor = xaml::Hosting::ElementCompositionPreview::GetElementVisual(
            xaml::Controls::Border()).Compositor();
        return true;
    }

    void Animate(bool hide) {
        if (!hide) SetCloaked(false);
        if ((hide && phase == Phase::Hiding) || (!hide && phase == Phase::Showing)) return;
        const bool reverse = Running();
        const auto sample = reverse ? motion.At(Elapsed()) : Sample{hide ? 0.0 : 1.0, 0};
        motion = Motion::To(sample, hide ? 1.0 : 0.0, hide ? settings.hideMs : settings.showMs);
        committing = false;
        departure = {};
        if (reverse) ++reversals;
        StopAnimation();
        const auto offset = [this](double p) {
            return float3{base.x, base.y + travel * static_cast<float>(p), base.z};
        };
        animation = compositor.CreateVector3KeyFrameAnimation();
        animation.Target(L"Translation");
        animation.InsertKeyFrame(0, offset(sample.position));
        if (motion.brakeMs > 0 && motion.travelMs > 0) {
            animation.InsertKeyFrame(static_cast<float>(motion.brakeMs / motion.Duration()),
                offset(motion.turn), compositor.CreateCubicBezierEasingFunction(
                    {1.f/3, 2.f/3}, {2.f/3, 1}));
        }
        animation.InsertKeyFrame(1, offset(motion.target),
            compositor.CreateCubicBezierEasingFunction(
                {1.f/3, static_cast<float>(motion.slope / 3)}, {2.f/3, 1}));
        animation.Duration(std::chrono::microseconds(
            std::max<long long>(1000, std::llround(motion.Duration() * 1000))));
        // 修改基础值让空闲的 XAML 树提交这次动画。
        auto initial = offset(sample.position);
        initial.y += 0.01f;
        root.Translation(initial);
        root.Opacity(opacity);
        started = Clock::now();
        root.StartAnimation(animation);
        ++starts;
        SetPhase(hide ? Phase::Hiding : Phase::Showing);
    }
};

Controller bar;

bool ActiveThread() {
    const HWND window = attached.load();
    return window && !unloading && GetWindowThreadProcessId(window, nullptr) == GetCurrentThreadId();
}

bool Geometry(RECT& rect) {
    MONITORINFO monitor{};
    monitor.cbSize = sizeof(monitor);
    if (!GetWindowRect(bar.hwnd, &rect) ||
        !GetMonitorInfoW(MonitorFromPoint({0, 0}, MONITOR_DEFAULTTOPRIMARY), &monitor))
        return false;
    bar.screen = monitor.rcMonitor;
    bar.height = rect.bottom - rect.top;
    if (bar.height <= 0 || bar.height >= bar.screen.bottom - bar.screen.top ||
        rect.left != bar.screen.left || rect.right != bar.screen.right ||
        rect.bottom < bar.screen.bottom || rect.top > bar.screen.bottom) return false;
    const UINT dpi = GetDpiForWindow(bar.hwnd);
    if (!dpi) return false;
    bar.travel = bar.height * 96.f / dpi;
    return true;
}

bool IsHidden(const RECT& rect) {
    return bar.screen.bottom - rect.top < bar.height / 4;
}

void Refresh() {
    RECT rect{};
    BOOL animations{};
    const bool wasReady = bar.ready;
    bar.ready = AutoHideEnabled() && Geometry(rect) &&
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &animations, 0) && animations;
    if (wasReady != bar.ready)
        SetTimer(bar.clockWindow, 1, bar.ready ? USER_TIMER_MINIMUM : 500, nullptr);
    if (!bar.ready) {
        if (bar.phase != Phase::Idle) bar.Reset();
        return;
    }
    if (bar.phase == Phase::Idle) {
        HWND bridge = FindWindowExW(bar.hwnd, nullptr,
            L"Windows.UI.Composition.DesktopWindowContentBridge", nullptr);
        if (bridge && GetWindowThreadProcessId(bridge, nullptr) != GetCurrentThreadId()) return;
        if (bar.Bind()) bar.Rest(IsHidden(rect));
    } else if (!bar.Running() && IsHidden(rect) != (bar.phase == Phase::Hidden)) {
        bar.Rest(IsHidden(rect));
    }
}

Zone CurrentZone(POINT point) {
    return glide::PointerZone(point.x, point.y, bar.screen.left, bar.screen.right,
                              bar.screen.bottom, bar.height, settings.edge);
}

bool OverPanel(POINT point) {
    HWND under = GetAncestor(WindowFromPoint(point), GA_ROOT);
    if (!under || under == bar.hwnd) return false;
    return IsPanel(under) || GetAncestor(under, GA_ROOTOWNER) == bar.hwnd;
}

bool WinKeyDown() {
    return GetAsyncKeyState(VK_LWIN) < 0 || GetAsyncKeyState(VK_RWIN) < 0;
}

bool PointerIsOutside() {
    POINT point{};
    return GetCursorPos(&point) && CurrentZone(point) == Zone::Outside && !OverPanel(point);
}

bool PassiveSuppressActive() {
    if (bar.passiveSuppressUntil == Clock::time_point{}) return false;
    if (Clock::now() >= bar.passiveSuppressUntil || WinKeyDown() || !PointerIsOutside()) {
        bar.passiveSuppressUntil = {};
        return false;
    }
    return bar.phase == Phase::Hidden;
}

HWND FindFallbackForegroundWindow(HWND barHwnd) {
    struct SearchCtx {
        HWND barHwnd;
        HWND found;
    } ctx{barHwnd, nullptr};
    EnumWindows(
        [](HWND hwnd, LPARAM lp) -> BOOL {
            auto* c = reinterpret_cast<SearchCtx*>(lp);
            if (!hwnd || hwnd == c->barHwnd || !IsWindowVisible(hwnd) || IsIconic(hwnd)) return TRUE;
            DWORD cloaked = 0;
            DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &cloaked, sizeof(cloaked));
            if (cloaked != 0) return TRUE;
            const LONG_PTR ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if ((ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)) != 0) return TRUE;
            if (IsPanel(hwnd) || ClassIs(hwnd, L"Shell_TrayWnd") ||
                ClassIs(hwnd, L"Shell_SecondaryTrayWnd") || ClassIs(hwnd, L"Progman") ||
                ClassIs(hwnd, L"WorkerW")) {
                return TRUE;
            }
            RECT rc{};
            if (!GetWindowRect(hwnd, &rc) || rc.right <= rc.left || rc.bottom <= rc.top) return TRUE;
            c->found = hwnd;
            return FALSE;
        },
        reinterpret_cast<LPARAM>(&ctx));
    if (ctx.found) return ctx.found;
    return FindWindowW(L"Progman", nullptr);
}

void EnsureAboveApplication(POINT point) {
    HWND front = GetForegroundWindow();
    if (front && (IsPanel(front) || IsTaskSwitcher(front))) return;
    if (CoversScreen(front, bar.screen) && !settings.fullscreen) return;
    HWND under = GetAncestor(WindowFromPoint(point), GA_ROOT);
    if (!under || under == bar.hwnd || IsPanel(under) || IsTaskSwitcher(under) ||
        GetAncestor(under, GA_ROOTOWNER) == bar.hwnd ||
        ClassIs(under, L"Progman") || ClassIs(under, L"WorkerW")) return;
    if (CoversScreen(under, bar.screen) && !settings.fullscreen) return;
    RECT barRect{}, underRect{};
    if (!GetWindowRect(bar.hwnd, &barRect) || !GetWindowRect(under, &underRect) ||
        !RectsIntersect(barRect, underRect)) return;
    const bool topmost = (GetWindowLongPtrW(bar.hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
    if (SetWindowPos(bar.hwnd, HWND_TOPMOST, 0, 0, 0, 0,
        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER)) {
        if (bar.topmostRestore == TopmostRestore::Untouched) {
            bar.topmostRestore = topmost ? TopmostRestore::KeepTopmost
                                         : TopmostRestore::RestoreNotTopmost;
        }
    }
}

void Reveal(POINT point) {
    if (bar.phase != Phase::Hidden || !bar.host) return;
    HWND front = GetForegroundWindow();
    const bool fullscreen = CoversScreen(front, bar.screen);
    if (fullscreen && !settings.fullscreen) return;
    bar.hovered = true;
    bar.SetCloaked(false);
    unhide(bar.host, 0, mouseReveal);
    if (bar.phase != Phase::Hidden) {
        EnsureAboveApplication(point);
        bar.nextOcclusionCheck = Clock::now() + std::chrono::milliseconds(64);
    } else {
        bar.SetCloaked(true);
    }
}

void Tick() {
    if (!bar.ready || bar.phase == Phase::Idle) return;
    POINT point{};
    if (!GetCursorPos(&point)) return;
    const Zone zone = CurrentZone(point);
    if (bar.phase == Phase::Hidden) {
        if (zone == Zone::Edge) {
            bar.passiveSuppressUntil = {};
            Reveal(point);
        }
        return;
    }
    const auto now = Clock::now();
    if (zone != Zone::Outside || (bar.phase == Phase::Hiding && OverPanel(point))) {
        bar.hovered = true;
        bar.departure = {};
        if (bar.phase == Phase::Hiding) bar.Animate(false);
        if (zone != Zone::Outside &&
            (bar.phase == Phase::Showing || bar.phase == Phase::Shown) &&
            now >= bar.nextOcclusionCheck) {
            EnsureAboveApplication(point);
            bar.nextOcclusionCheck = now + std::chrono::milliseconds(64);
        }
    } else if (bar.hovered && !OverPanel(point)) {
        bar.hovered = false;
        bar.departure = now;
        bar.nextOcclusionCheck = {};
        // 直接预约 Explorer 的交互检查，等待期间返回任务栏会取消本次隐藏。
        SetTimer(bar.hwnd, nativeHideTimer, settings.leaveMs, nullptr);
    }
    if (bar.Running() && bar.Elapsed() >= bar.motion.Duration() + 12) {
        if (bar.phase == Phase::Showing) {
            if (zone != Zone::Outside) {
                EnsureAboveApplication(point);
                bar.nextOcclusionCheck = Clock::now() + std::chrono::milliseconds(64);
            }
            bar.Rest(false);
        } else if (!bar.committing) {
            bar.committing = true;
            SetTimer(bar.hwnd, nativeHideTimer, USER_TIMER_MINIMUM, nullptr);
        }
    }
}

// 让 Explorer 保持展开状态直到滑出动画结束。每次隐藏前都由它重新检查交互条件。
void WINAPI OnHide(void* self) {
    if (!ActiveThread() || !bar.ready || bar.phase == Phase::Idle ||
        bar.phase == Phase::Hidden || bar.committing) {
        nativeHide(self);
        return;
    }
    POINT point{};
    if (GetCursorPos(&point) && (CurrentZone(point) != Zone::Outside || OverPanel(point))) {
        bar.hovered = true;
        bar.departure = {};
        if (bar.phase == Phase::Hiding) bar.Animate(false);
        return;
    }
    if (bar.hovered) {
        bar.departure = Clock::now();
        bar.hovered = false;
    }
    if (bar.departure != Clock::time_point{}) {
        auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(
            Clock::now() - bar.departure).count();
        if (elapsed < settings.leaveMs) {
            SetTimer(bar.hwnd, nativeHideTimer, static_cast<UINT>(settings.leaveMs - elapsed), nullptr);
            return;
        }
    }
    bar.hovered = false;
    bar.Animate(true);
}

void WINAPI OnSlide(void* self, HWND hwnd, const RECT* dest, HMONITOR monitor, bool show, bool animate) {
    if (hwnd == attached.load() && show) {
        if (PassiveSuppressActive()) return;
        bar.SetCloaked(false);
    }
    if (hwnd != attached.load() || !ActiveThread() || !bar.ready || !dest || !bar.root) {
        nativeSlide(self, hwnd, dest, monitor, show, animate);
        return;
    }
    if (show) {
        if (bar.phase == Phase::Hidden || bar.phase == Phase::Hiding) bar.Animate(false);
    } else {
        bar.Rest(true);
    }
    nativeSlide(self, hwnd, dest, monitor, show, false);
}

LRESULT CALLBACK OnClock(HWND window, UINT message, WPARAM wp, LPARAM lp, UINT_PTR, DWORD_PTR) {
    if (message == settingsMessage && !unloading) {
        // 只接受两组数值，所有参数通过范围检查后在任务栏线程一起生效。
        const int edge = wp & 0xff;
        const int show = (wp >> 8) & 0x3ff;
        const int hide = lp & 0x3ff;
        const int leave = (lp >> 10) & 0x3ff;
        if (wp > 0x7ffff || lp < 0 || lp > 0xfffff ||
            edge < 1 || edge > 32 || show < 60 || show > 500 ||
            hide < 60 || hide > 500 || leave > 500) return 0;
        settings = {edge, show, hide, leave, (wp & (1u << 18)) != 0, settings.diagnostics};
        if (bar.departure != Clock::time_point{} && !bar.committing)
            SetTimer(bar.hwnd, nativeHideTimer, USER_TIMER_MINIMUM, nullptr);
        return 1;
    }
    if (message == passiveHandoffMessage && !unloading) {
        if (bar.ready && bar.phase == Phase::Hidden && GetForegroundWindow() == bar.hwnd &&
            !WinKeyDown() && PointerIsOutside()) {
            if (HWND target = FindFallbackForegroundWindow(bar.hwnd)) {
                SetForegroundWindow(target);
            }
        }
        return 0;
    }
    if ((message == WM_TIMER && wp == 1) || message == WM_APP) {
        if (!unloading) {
            if (Clock::now() >= bar.nextRefresh) {
                bar.nextRefresh = Clock::now() + std::chrono::milliseconds(500);
                Refresh();
            }
            Tick();
        }
        return 0;
    }
    return DefSubclassProc(window, message, wp, lp);
}

bool StartClock(HWND taskbar) {
    // 由独立消息窗口接收计时消息，销毁窗口即可释放计时器。
    HWND window = CreateWindowExW(0, L"STATIC", nullptr, 0, 0, 0, 0, 0,
                                  HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    if (!window) return false;
    if (!SetWindowSubclass(window, OnClock, 1, 0) ||
        !SetTimer(window, 1, 500, nullptr) ||
        !SetPropW(taskbar, L"GlideBar.SettingsWindow", window)) {
        DestroyWindow(window);
        return false;
    }
    bar.clockWindow = window;
    return true;
}

void Detach() {
    RemovePropW(bar.hwnd, L"GlideBar.SettingsWindow");
    KillTimer(bar.clockWindow, 1);
    RemoveWindowSubclass(bar.clockWindow, OnClock, 1);
    DestroyWindow(bar.clockWindow);
    bar.Reset();
    RemovePropW(bar.hwnd, L"GlideBar.Phase");
    RemovePropW(bar.hwnd, L"GlideBar.Starts");
    RemovePropW(bar.hwnd, L"GlideBar.Reversals");
    RemovePropW(bar.hwnd, L"GlideBar.Cloaked");
    attached = nullptr;
    bar = {};
}

LRESULT WINAPI OnMessage(void* self, HWND hwnd, UINT message, WPARAM wp, LPARAM lp, bool* handled) {
    if (message == controlMessage) {
        if (unloading) {
            if (hwnd == attached.load()) Detach();
        } else if (!attached.load() && ClassIs(hwnd, L"Shell_TrayWnd")) {
            auto host = FindInterface(self, trayInterface);
            if (host && StartClock(hwnd)) {
                bar.hwnd = hwnd;
                bar.host = host;
                attached = hwnd;
                Refresh();
            }
        }
        *handled = true;
        return 0;
    }
    if (message == WM_CREATE && !unloading && ClassIs(hwnd, L"Shell_TrayWnd"))
        PostMessageW(hwnd, controlMessage, 0, 0);
    if (hwnd != attached.load())
        return nativeWndProc(self, hwnd, message, wp, lp, handled);
    if (message == WM_NCDESTROY) {
        Detach();
    } else if (!unloading && message == WM_ACTIVATE) {
        const HWND prev = reinterpret_cast<HWND>(lp);
        const bool prevGone = !prev || !IsWindowVisible(prev) || IsIconic(prev);
        if (bar.ready && bar.phase == Phase::Hidden &&
            LOWORD(wp) == WA_ACTIVE && HIWORD(wp) == 0 &&
            !WinKeyDown() && PointerIsOutside() && prevGone) {
            bar.passiveSuppressUntil = Clock::now() + std::chrono::milliseconds(passiveSuppressMs);
            PostMessageW(bar.clockWindow, passiveHandoffMessage, 0, 0);
        }
    } else if (!unloading && (message == WM_SETTINGCHANGE || message == WM_DISPLAYCHANGE ||
                              message == WM_DPICHANGED)) {
        if (message != WM_SETTINGCHANGE) bar.Reset();
        bar.nextRefresh = {};
        PostMessageW(bar.clockWindow, WM_APP, 0, 0);
    } else if (!unloading && bar.ready) {
        if (message == WM_MOUSEMOVE || message == WM_NCMOUSEMOVE) Tick();
        if (message == WM_TIMER && wp == nativeHideTimer && bar.committing) {
            POINT point{};
            if (GetCursorPos(&point) && (CurrentZone(point) != Zone::Outside || OverPanel(point)))
                bar.Animate(false);
            LRESULT result = nativeWndProc(self, hwnd, message, wp, lp, handled);
            // 等待期间若新菜单阻止了隐藏，立即回到展开状态。
            if (bar.committing) {
                RECT rect{};
                if (GetWindowRect(hwnd, &rect) && IsHidden(rect)) bar.Rest(true);
                else bar.Animate(false);
            }
            return result;
        }
    }
    return nativeWndProc(self, hwnd, message, wp, lp, handled);
}

bool ResolveShell() {
    auto module = LoadLibraryExW(L"taskbar.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!module) return false;
    WindhawkUtils::SYMBOL_HOOK hooks[] = {
        {{LR"(const TrayUI::`vftable'{for `ITrayComponentHost'})"}, &trayInterface},
        {{LR"(const CTaskBand::`vftable'{for `ITaskListWndSite'})"}, &siteInterface},
        {{LR"(public: virtual class std::shared_ptr<class TaskbarHost> __cdecl CTaskBand::GetTaskbarHost(void)const )"}, &getHost},
        {{LR"(public: void __cdecl std::_Ref_count_base::_Decref(void))"}, &releaseHost},
        {{LR"(public: int __cdecl TaskbarHost::FrameHeight(void)const )"}, &frameHeight},
        {{LR"(public: virtual void __cdecl TrayUI::Unhide(enum TrayCommon::TrayUnhideFlags,enum TrayCommon::UnhideRequest))"}, &unhide},
        {{LR"(public: virtual __int64 __cdecl TrayUI::WndProc(struct HWND__ *,unsigned int,unsigned __int64,__int64,bool *))"}, &nativeWndProc, OnMessage},
        {{LR"(public: void __cdecl TrayUI::_Hide(void))"}, &nativeHide, OnHide},
        {{LR"(public: virtual void __cdecl TrayUI::SlideWindow(struct HWND__ *,struct tagRECT const *,struct HMONITOR__ *,bool,bool))"}, &nativeSlide, OnSlide},
    };
    if (!WindhawkUtils::HookSymbols(module, hooks, ARRAYSIZE(hooks))) {
        Wh_Log(L"无法找到任务栏接口");
        return false;
    }
    // 仅接受已知的 x64 FrameHeight 接口布局。系统更新改变布局时拒绝加载。
    WH_DISASM_RESULT first{}, second{};
    if (!Wh_Disasm(frameHeight, &first) ||
        !Wh_Disasm(static_cast<BYTE*>(frameHeight) + first.length, &second)) return false;
    Wh_Log(L"FrameHeight: %S / %S", first.text, second.text);
    return std::string_view(second.text) == "add rcx, 0x10";
}
}  // namespace

BOOL Wh_ModInit() {
    unloading = false;
    settings = {std::clamp(Wh_GetIntSetting(L"edgePixels"), 1, 32),
                std::clamp(Wh_GetIntSetting(L"showMs"), 60, 500),
                std::clamp(Wh_GetIntSetting(L"hideMs"), 60, 500),
                std::clamp(Wh_GetIntSetting(L"leaveMs"), 0, 500),
                Wh_GetIntSetting(L"fullscreen") != 0,
                Wh_GetIntSetting(L"diagnostics") != 0};
    controlMessage = RegisterWindowMessageW(L"GlideBar.Control." WH_MOD_ID);
    settingsMessage = RegisterWindowMessageW(L"GlideBar.Settings.1");
    return controlMessage && settingsMessage && ResolveShell();
}

void Wh_ModAfterInit() {
    HWND primary = FindWindowW(L"Shell_TrayWnd", nullptr);
    DWORD pid{};
    if (primary && GetWindowThreadProcessId(primary, &pid) && pid == GetCurrentProcessId())
        SendMessageW(primary, controlMessage, 0, 0);
}

void Wh_ModBeforeUninit() {
    unloading = true;
    if (auto hwnd = attached.load()) {
        SendMessageW(hwnd, controlMessage, 0, 0);
        Controller::ForceUncloak(hwnd);
    }
}

BOOL Wh_ModSettingsChanged(BOOL* reload) {
    *reload = TRUE;
    return TRUE;
}

#endif
