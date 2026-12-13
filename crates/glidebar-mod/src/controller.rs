//! Single-threaded `Shell_TrayWnd` interaction controller and Win32 hooks.
//!
//! All XAML, Composition, timer, and z-order state lives exclusively on the
//! `Shell_TrayWnd` UI thread. Includes the Bug 1 Alt+Tab / topmost overlay
//! occlusion fix (~64ms recheck while hovered + pre-raise topmost preservation).

use crate::shell::{
    auto_hide_enabled, call_native_hide, call_native_slide, call_native_wnd_proc, call_unhide,
    class_is, classify_window, covers_screen, find_interface, is_panel, query_geometry,
    set_prop_usize, taskbar_content, window_rect, SYMBOLS,
};
use crate::windhawk::wh_log;
use crate::xaml::TaskbarVisual;
use glidebar_core::motion::{pointer_zone, Motion, Sample, Zone};
use glidebar_core::state::{
    is_passive_tray_activate, is_valid_fallback_window, should_raise_above_occlusion,
    FallbackWindowCandidate, OcclusionCheck, PassiveActivateCheck, Phase, Rect, TaskbarSettings,
    TopmostRestore, OCCLUSION_RECHECK_MS, PASSIVE_HANDOFF_SUPPRESS_MS,
};
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::core::{w, BOOL};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAK, DWMWA_CLOAKED,
};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LWIN, VK_RWIN};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, EnumWindows, FindWindowExW, FindWindowW, GetAncestor,
    GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, KillTimer, PostMessageW, RemovePropW, SetForegroundWindow, SetPropW, SetTimer,
    SetWindowPos, SystemParametersInfoW, WindowFromPoint, GA_ROOT, GA_ROOTOWNER, GWL_EXSTYLE,
    HWND_MESSAGE, HWND_NOTOPMOST, HWND_TOPMOST, SPI_GETCLIENTAREAANIMATION, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    USER_TIMER_MINIMUM, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE, WM_APP, WM_CREATE,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_MOUSEMOVE, WM_NCDESTROY, WM_NCMOUSEMOVE,
    WM_SETTINGCHANGE, WM_TIMER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

const NATIVE_HIDE_TIMER: usize = 2;
const MOUSE_REVEAL: i32 = 15;
const WM_PASSIVE_HANDOFF: u32 = WM_APP + 1;

fn win_key_down() -> bool {
    unsafe { GetAsyncKeyState(VK_LWIN.0 as i32) < 0 || GetAsyncKeyState(VK_RWIN.0 as i32) < 0 }
}

/// Finds the topmost normal visible application window in Z-order to receive
/// handed-off focus after a tray app hides itself, falling back to `Progman`.
unsafe fn find_fallback_foreground_window(bar_hwnd: HWND) -> HWND {
    struct SearchCtx {
        bar_hwnd: HWND,
        found: HWND,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut SearchCtx);
        if hwnd.is_invalid() || hwnd == ctx.bar_hwnd {
            return BOOL(1);
        }
        let visible = IsWindowVisible(hwnd).as_bool();
        if !visible {
            return BOOL(1);
        }
        let iconic = IsIconic(hwnd).as_bool();
        let mut cloaked_val: u32 = 0;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked_val as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        );
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let is_tool_window = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
        let is_no_activate = (ex_style & WS_EX_NOACTIVATE.0) != 0;
        let is_shell_or_panel = is_panel(hwnd)
            || class_is(hwnd, "Shell_TrayWnd")
            || class_is(hwnd, "Shell_SecondaryTrayWnd")
            || class_is(hwnd, "Progman")
            || class_is(hwnd, "WorkerW");
        let non_empty_rect = window_rect(hwnd).is_some_and(|r| !r.is_empty());

        if is_valid_fallback_window(FallbackWindowCandidate {
            visible,
            iconic,
            cloaked: cloaked_val != 0,
            is_tool_window,
            is_no_activate,
            is_shell_or_panel,
            non_empty_rect,
        }) {
            ctx.found = hwnd;
            return BOOL(0);
        }
        BOOL(1)
    }

    let mut ctx = SearchCtx {
        bar_hwnd,
        found: HWND(ptr::null_mut()),
    };
    let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut SearchCtx as isize));
    if !ctx.found.is_invalid() {
        return ctx.found;
    }
    FindWindowW(w!("Progman"), None).unwrap_or(HWND(ptr::null_mut()))
}

/// Defensively clears `DWMWA_CLOAK` on a taskbar window so it can never remain
/// stuck invisible on detach, reset, or mod unload.
pub fn force_uncloak(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
    let val: u32 = 0;
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            &val as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

pub static UNLOADING: AtomicBool = AtomicBool::new(false);
pub static ATTACHED: AtomicIsize = AtomicIsize::new(0);
pub static CONTROL_MESSAGE: AtomicU32 = AtomicU32::new(0);
pub static SETTINGS_MESSAGE: AtomicU32 = AtomicU32::new(0);

struct ThreadCell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for ThreadCell<T> {}

impl<T> ThreadCell<T> {
    const fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }

    #[inline]
    #[allow(clippy::mut_from_ref)]
    unsafe fn get_mut(&self) -> &mut T {
        &mut *self.0.get()
    }
}

static SETTINGS: ThreadCell<TaskbarSettings> = ThreadCell::new(TaskbarSettings {
    edge: 8,
    show_ms: 165,
    hide_ms: 145,
    leave_ms: 28,
    fullscreen: true,
    diagnostics: false,
});

struct Controller {
    hwnd: HWND,
    host: *mut c_void,
    phase: Phase,
    screen: Rect,
    height: i32,
    topmost_restore: TopmostRestore,
    hovered: bool,
    committing: bool,
    ready: bool,
    cloaked: bool,
    departure: Option<Instant>,
    started: Option<Instant>,
    motion: Motion,
    visual: Option<TaskbarVisual>,
    travel: f32,
    starts: u32,
    reversals: u32,
    clock_window: HWND,
    next_refresh: Option<Instant>,
    next_occlusion_check: Option<Instant>,
    passive_suppress_until: Option<Instant>,
}

impl Controller {
    const fn empty() -> Self {
        Self {
            hwnd: HWND(ptr::null_mut()),
            host: ptr::null_mut(),
            phase: Phase::Idle,
            screen: Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            height: 0,
            topmost_restore: TopmostRestore::Untouched,
            hovered: false,
            committing: false,
            ready: false,
            cloaked: false,
            departure: None,
            started: None,
            motion: Motion {
                start: Sample {
                    position: 0.0,
                    velocity: 0.0,
                },
                turn: 0.0,
                target: 0.0,
                brake_ms: 0.0,
                travel_ms: 0.0,
                slope: 0.0,
            },
            visual: None,
            travel: 0.0,
            starts: 0,
            reversals: 0,
            clock_window: HWND(ptr::null_mut()),
            next_refresh: None,
            next_occlusion_check: None,
            passive_suppress_until: None,
        }
    }

    fn set_cloaked(&mut self, cloak: bool) {
        if self.hwnd.is_invalid() {
            self.cloaked = false;
            return;
        }
        if cloak != self.cloaked {
            let val: u32 = if cloak { 1 } else { 0 };
            unsafe {
                let _ = DwmSetWindowAttribute(
                    self.hwnd,
                    DWMWA_CLOAK,
                    &val as *const u32 as *const c_void,
                    std::mem::size_of::<u32>() as u32,
                );
            }
            self.cloaked = cloak;
        }
        if unsafe { SETTINGS.get_mut().diagnostics } {
            set_prop_usize(
                self.hwnd,
                w!("GlideBar.Cloaked"),
                if self.cloaked { 1 } else { 0 },
            );
        }
    }

    fn set_phase(&mut self, value: Phase) {
        self.phase = value;
        set_prop_usize(self.hwnd, w!("GlideBar.Phase"), value as usize);
        let diag = unsafe { SETTINGS.get_mut().diagnostics };
        if !diag {
            return;
        }
        set_prop_usize(self.hwnd, w!("GlideBar.Starts"), self.starts as usize);
        set_prop_usize(self.hwnd, w!("GlideBar.Reversals"), self.reversals as usize);
        set_prop_usize(
            self.hwnd,
            w!("GlideBar.Cloaked"),
            if self.cloaked { 1 } else { 0 },
        );
        wh_log(&format!(
            "阶段 {}，动画 {}，反向 {}，隐身 {}",
            value as usize,
            self.starts,
            self.reversals,
            if self.cloaked { 1 } else { 0 }
        ));
    }

    fn elapsed_ms(&self) -> f64 {
        self.started
            .map(|t| t.elapsed().as_secs_f64() * 1000.0)
            .unwrap_or(0.0)
    }

    fn lower(&mut self) {
        if self.topmost_restore.take_should_demote() {
            let _ = unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_NOTOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
                )
            };
        }
    }

    fn rest(&mut self, hidden: bool) {
        if !hidden {
            self.set_cloaked(false);
        }
        if let Some(vis) = self.visual.as_mut() {
            vis.rest(hidden);
        }
        self.committing = false;
        self.departure = None;
        if hidden {
            self.hovered = false;
            self.next_occlusion_check = None;
            self.lower();
            self.set_cloaked(true);
        }
        self.set_phase(if hidden { Phase::Hidden } else { Phase::Shown });
    }

    fn reset(&mut self) {
        // Always uncloak first and restore XAML translation & opacity cleanly.
        force_uncloak(self.hwnd);
        self.cloaked = false;
        self.visual = None;
        self.lower();
        self.hovered = false;
        self.committing = false;
        self.departure = None;
        self.next_occlusion_check = None;
        self.passive_suppress_until = None;
        self.set_phase(Phase::Idle);
    }

    unsafe fn bind(&mut self) -> bool {
        let Some(element) = taskbar_content(self.hwnd) else {
            return false;
        };
        if self.visual.as_ref().is_some_and(|v| v.matches(&element)) {
            return true;
        }
        self.reset();
        let Some(vis) = TaskbarVisual::bind(element) else {
            return false;
        };
        self.visual = Some(vis);
        true
    }

    fn animate(&mut self, hide: bool) {
        if !hide {
            self.set_cloaked(false);
        }
        if (hide && self.phase == Phase::Hiding) || (!hide && self.phase == Phase::Showing) {
            return;
        }
        let s = unsafe { *SETTINGS.get_mut() };
        let reverse = self.phase.is_running();
        let sample = if reverse {
            self.motion.at(self.elapsed_ms())
        } else {
            Sample {
                position: if hide { 0.0 } else { 1.0 },
                velocity: 0.0,
            }
        };
        let target = if hide { 1.0 } else { 0.0 };
        let full_ms = if hide { s.hide_ms } else { s.show_ms } as f64;
        self.motion = Motion::to(sample, target, full_ms);
        self.committing = false;
        self.departure = None;
        if reverse {
            self.reversals = self.reversals.wrapping_add(1);
        }
        if let Some(vis) = self.visual.as_mut() {
            self.started = Some(Instant::now());
            vis.play(&self.motion, sample, self.travel);
            self.starts = self.starts.wrapping_add(1);
            self.set_phase(if hide { Phase::Hiding } else { Phase::Showing });
        }
    }

    fn is_hidden(&self, rect: Rect) -> bool {
        self.screen.bottom - rect.top < self.height / 4
    }

    fn current_zone(&self, point: POINT) -> Zone {
        let edge = unsafe { SETTINGS.get_mut().edge };
        pointer_zone(
            point.x,
            point.y,
            self.screen.left,
            self.screen.right,
            self.screen.bottom,
            self.height,
            edge,
        )
    }

    unsafe fn over_panel(&self, point: POINT) -> bool {
        let hit = WindowFromPoint(point);
        if hit.is_invalid() {
            return false;
        }
        let under = GetAncestor(hit, GA_ROOT);
        if under.is_invalid() || under == self.hwnd {
            return false;
        }
        is_panel(under) || GetAncestor(under, GA_ROOTOWNER) == self.hwnd
    }

    unsafe fn pointer_is_outside(&self) -> bool {
        let mut point = POINT::default();
        GetCursorPos(&mut point).is_ok()
            && self.current_zone(point) == Zone::Outside
            && !self.over_panel(point)
    }

    unsafe fn passive_suppress_active(&mut self) -> bool {
        let Some(until) = self.passive_suppress_until else {
            return false;
        };
        if Instant::now() >= until || win_key_down() || !self.pointer_is_outside() {
            self.passive_suppress_until = None;
            return false;
        }
        self.phase == Phase::Hidden
    }

    /// Bug 1 fix: inspect the actual root window hit by `point` and whether it
    /// intersects `Shell_TrayWnd`, without rejecting `under != front` or blocking
    /// re-raises after the first raise. Preserves pre-raise topmost state.
    unsafe fn ensure_above_application(&mut self, point: POINT) {
        let front = GetForegroundWindow();
        let hit = WindowFromPoint(point);
        let under = if hit.is_invalid() {
            HWND(ptr::null_mut())
        } else {
            GetAncestor(hit, GA_ROOT)
        };
        let Some(bar_rect) = window_rect(self.hwnd) else {
            return;
        };
        let under_rect = window_rect(under);
        let allow_fullscreen = SETTINGS.get_mut().fullscreen;
        let check = OcclusionCheck {
            allow_fullscreen,
            front_kind: classify_window(front, self.hwnd),
            front_covers_screen: covers_screen(front, self.screen),
            under_kind: classify_window(under, self.hwnd),
            under_covers_screen: covers_screen(under, self.screen),
            under_intersects_taskbar: under_rect.is_some_and(|r| r.intersects(bar_rect)),
        };
        if !should_raise_above_occlusion(check) {
            return;
        }
        let ex_style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as usize;
        let was_topmost = (ex_style & (WS_EX_TOPMOST.0 as usize)) != 0;
        if SetWindowPos(
            self.hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
        )
        .is_ok()
        {
            self.topmost_restore.record_raise(was_topmost);
        }
    }

    unsafe fn refresh(&mut self) {
        let mut animations: i32 = 0;
        let anim_ok = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut animations as *mut i32 as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && animations != 0;

        let was_ready = self.ready;
        let geom = if auto_hide_enabled() && anim_ok {
            query_geometry(self.hwnd)
        } else {
            None
        };
        self.ready = geom.is_some();
        if was_ready != self.ready {
            SetTimer(
                Some(self.clock_window),
                1,
                if self.ready { USER_TIMER_MINIMUM } else { 500 },
                None,
            );
        }
        let Some(geom) = geom else {
            if self.phase != Phase::Idle {
                self.reset();
            }
            return;
        };
        self.screen = geom.screen;
        self.height = geom.height;
        self.travel = geom.travel;

        if self.phase == Phase::Idle {
            if let Ok(bridge) = FindWindowExW(
                Some(self.hwnd),
                None,
                w!("Windows.UI.Composition.DesktopWindowContentBridge"),
                None,
            ) {
                if !bridge.is_invalid()
                    && GetWindowThreadProcessId(bridge, None) != GetCurrentThreadId()
                {
                    return;
                }
            }
            if self.bind() {
                self.rest(self.is_hidden(geom.rect));
            }
        } else if !self.phase.is_running()
            && self.is_hidden(geom.rect) != (self.phase == Phase::Hidden)
        {
            self.rest(self.is_hidden(geom.rect));
        }
    }

    unsafe fn reveal(&mut self, point: POINT) {
        if self.phase != Phase::Hidden || self.host.is_null() {
            return;
        }
        let front = GetForegroundWindow();
        let fullscreen = covers_screen(front, self.screen);
        if fullscreen && !SETTINGS.get_mut().fullscreen {
            return;
        }
        self.hovered = true;
        self.set_cloaked(false);
        call_unhide(self.host, 0, MOUSE_REVEAL);
        if self.phase != Phase::Hidden {
            self.ensure_above_application(point);
            self.next_occlusion_check =
                Some(Instant::now() + Duration::from_millis(OCCLUSION_RECHECK_MS));
        } else {
            // System rejected unhide (e.g. exclusive fullscreen); stay cleanly cloaked.
            self.set_cloaked(true);
        }
    }

    unsafe fn tick(&mut self) {
        if !self.ready || self.phase == Phase::Idle {
            return;
        }
        let mut point = POINT::default();
        if GetCursorPos(&mut point).is_err() {
            return;
        }
        let zone = self.current_zone(point);
        if self.phase == Phase::Hidden {
            if zone == Zone::Edge {
                self.passive_suppress_until = None;
                self.reveal(point);
            }
            return;
        }

        let now = Instant::now();
        if zone != Zone::Outside || (self.phase == Phase::Hiding && self.over_panel(point)) {
            self.hovered = true;
            self.departure = None;
            if self.phase == Phase::Hiding {
                self.animate(false);
            }
            // Periodic ~64ms occlusion recheck while cursor remains inside the taskbar band.
            if zone != Zone::Outside
                && matches!(self.phase, Phase::Showing | Phase::Shown)
                && self.next_occlusion_check.is_none_or(|t| now >= t)
            {
                self.ensure_above_application(point);
                self.next_occlusion_check = Some(now + Duration::from_millis(OCCLUSION_RECHECK_MS));
            }
        } else if self.hovered && !self.over_panel(point) {
            self.hovered = false;
            self.departure = Some(now);
            self.next_occlusion_check = None;
            let leave_ms = SETTINGS.get_mut().leave_ms as u32;
            SetTimer(Some(self.hwnd), NATIVE_HIDE_TIMER, leave_ms, None);
        }

        if self.phase.is_running() && self.elapsed_ms() >= self.motion.duration() + 12.0 {
            if self.phase == Phase::Showing {
                if zone != Zone::Outside {
                    self.ensure_above_application(point);
                    self.next_occlusion_check =
                        Some(Instant::now() + Duration::from_millis(OCCLUSION_RECHECK_MS));
                }
                self.rest(false);
            } else if !self.committing {
                self.committing = true;
                SetTimer(Some(self.hwnd), NATIVE_HIDE_TIMER, USER_TIMER_MINIMUM, None);
            }
        }
    }
}

static BAR: ThreadCell<Controller> = ThreadCell::new(Controller::empty());

pub unsafe fn init_settings(settings: TaskbarSettings) {
    *SETTINGS.get_mut() = settings;
}

fn attached_hwnd() -> HWND {
    HWND(ATTACHED.load(Ordering::Acquire) as *mut c_void)
}

unsafe fn active_thread() -> bool {
    let hwnd = attached_hwnd();
    !hwnd.is_invalid()
        && !UNLOADING.load(Ordering::Acquire)
        && GetWindowThreadProcessId(hwnd, None) == GetCurrentThreadId()
}

unsafe extern "system" fn on_clock(
    window: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
    _subclass_id: usize,
    _ref_data: usize,
) -> LRESULT {
    let unloading = UNLOADING.load(Ordering::Acquire);
    if message == SETTINGS_MESSAGE.load(Ordering::Relaxed) && !unloading {
        let diag = SETTINGS.get_mut().diagnostics;
        let Some(next) = TaskbarSettings::decode_ipc(wp.0, lp.0, diag) else {
            return LRESULT(0);
        };
        *SETTINGS.get_mut() = next;
        let bar = BAR.get_mut();
        if bar.departure.is_some() && !bar.committing {
            SetTimer(Some(bar.hwnd), NATIVE_HIDE_TIMER, USER_TIMER_MINIMUM, None);
        }
        return LRESULT(1);
    }

    if message == WM_PASSIVE_HANDOFF && !unloading {
        let bar = BAR.get_mut();
        if bar.ready
            && bar.phase == Phase::Hidden
            && GetForegroundWindow() == bar.hwnd
            && !win_key_down()
            && bar.pointer_is_outside()
        {
            let target = find_fallback_foreground_window(bar.hwnd);
            if !target.is_invalid() {
                let _ = SetForegroundWindow(target);
            }
        }
        return LRESULT(0);
    }

    if (message == WM_TIMER && wp.0 == 1) || message == WM_APP {
        if !unloading {
            let bar = BAR.get_mut();
            let now = Instant::now();
            if bar.next_refresh.is_none_or(|t| now >= t) {
                bar.next_refresh = Some(now + Duration::from_millis(500));
                bar.refresh();
            }
            bar.tick();
        }
        return LRESULT(0);
    }

    DefSubclassProc(window, message, wp, lp)
}

unsafe fn start_clock(taskbar: HWND) -> bool {
    let hinst = GetModuleHandleW(None).ok().map(Into::into);
    let Ok(window) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("STATIC"),
        None,
        WINDOW_STYLE(0),
        0,
        0,
        0,
        0,
        Some(HWND_MESSAGE),
        None,
        hinst,
        None,
    ) else {
        return false;
    };
    if !SetWindowSubclass(window, Some(on_clock), 1, 0).as_bool()
        || SetTimer(Some(window), 1, 500, None) == 0
        || SetPropW(taskbar, w!("GlideBar.SettingsWindow"), Some(HANDLE(window.0))).is_err()
    {
        let _ = DestroyWindow(window);
        return false;
    }
    BAR.get_mut().clock_window = window;
    true
}

unsafe fn detach() {
    let bar = BAR.get_mut();
    let _ = RemovePropW(bar.hwnd, w!("GlideBar.SettingsWindow"));
    if !bar.clock_window.is_invalid() {
        let _ = KillTimer(Some(bar.clock_window), 1);
        let _ = RemoveWindowSubclass(bar.clock_window, Some(on_clock), 1);
        let _ = DestroyWindow(bar.clock_window);
    }
    bar.reset();
    let _ = RemovePropW(bar.hwnd, w!("GlideBar.Phase"));
    let _ = RemovePropW(bar.hwnd, w!("GlideBar.Starts"));
    let _ = RemovePropW(bar.hwnd, w!("GlideBar.Reversals"));
    let _ = RemovePropW(bar.hwnd, w!("GlideBar.Cloaked"));
    ATTACHED.store(0, Ordering::Release);
    *bar = Controller::empty();
}

/// Hook for `TrayUI::_Hide`. Keeps Explorer expanded until our glide-out animation finishes.
pub unsafe extern "system" fn on_hide(self_ptr: *mut c_void) {
    let bar = BAR.get_mut();
    if !active_thread()
        || !bar.ready
        || bar.phase == Phase::Idle
        || bar.phase == Phase::Hidden
        || bar.committing
    {
        call_native_hide(self_ptr);
        return;
    }
    let mut point = POINT::default();
    if GetCursorPos(&mut point).is_ok()
        && (bar.current_zone(point) != Zone::Outside || bar.over_panel(point))
    {
        bar.hovered = true;
        bar.departure = None;
        if bar.phase == Phase::Hiding {
            bar.animate(false);
        }
        return;
    }
    if bar.hovered {
        bar.departure = Some(Instant::now());
        bar.hovered = false;
    }
    if let Some(dep) = bar.departure {
        let elapsed = dep.elapsed().as_millis() as i64;
        let leave_ms = SETTINGS.get_mut().leave_ms as i64;
        if elapsed < leave_ms {
            SetTimer(
                Some(bar.hwnd),
                NATIVE_HIDE_TIMER,
                (leave_ms - elapsed) as u32,
                None,
            );
            return;
        }
    }
    bar.hovered = false;
    bar.animate(true);
}

/// Hook for `TrayUI::SlideWindow`. Drives Composition animation while suppressing native jump slide.
pub unsafe extern "system" fn on_slide(
    self_ptr: *mut c_void,
    hwnd: HWND,
    dest: *const RECT,
    monitor: HMONITOR,
    show: bool,
    animate: bool,
) {
    let bar = BAR.get_mut();
    if hwnd == attached_hwnd() && show {
        if bar.passive_suppress_active() {
            return;
        }
        bar.set_cloaked(false);
    }
    if hwnd != attached_hwnd() || !active_thread() || !bar.ready || dest.is_null() || bar.visual.is_none() {
        call_native_slide(self_ptr, hwnd, dest, monitor, show, animate);
        return;
    }
    if show {
        if bar.phase == Phase::Hidden || bar.phase == Phase::Hiding {
            bar.animate(false);
        }
    } else {
        bar.rest(true);
    }
    call_native_slide(self_ptr, hwnd, dest, monitor, show, false);
}

/// Hook for `TrayUI::WndProc`. Handles attach/detach, DPI/display changes, and native hide commit.
pub unsafe extern "system" fn on_message(
    self_ptr: *mut c_void,
    hwnd: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
    handled: *mut bool,
) -> LRESULT {
    let unloading = UNLOADING.load(Ordering::Acquire);
    let ctrl_msg = CONTROL_MESSAGE.load(Ordering::Relaxed);
    if message == ctrl_msg && ctrl_msg != 0 {
        if unloading {
            if hwnd == attached_hwnd() {
                detach();
            }
        } else if attached_hwnd().is_invalid() && class_is(hwnd, "Shell_TrayWnd") {
            let host = find_interface(self_ptr, SYMBOLS.tray_interface);
            if !host.is_null() && start_clock(hwnd) {
                let bar = BAR.get_mut();
                bar.hwnd = hwnd;
                bar.host = host;
                ATTACHED.store(hwnd.0 as isize, Ordering::Release);
                bar.refresh();
            }
        }
        if !handled.is_null() {
            *handled = true;
        }
        return LRESULT(0);
    }

    if message == WM_CREATE && !unloading && class_is(hwnd, "Shell_TrayWnd") {
        let _ = PostMessageW(Some(hwnd), ctrl_msg, WPARAM(0), LPARAM(0));
    }

    if hwnd != attached_hwnd() {
        return call_native_wnd_proc(self_ptr, hwnd, message, wp, lp, handled);
    }

    let bar = BAR.get_mut();
    if message == WM_NCDESTROY {
        detach();
    } else if !unloading && message == WM_ACTIVATE {
        let activate_code = (wp.0 & 0xFFFF) as u16;
        let minimized = ((wp.0 >> 16) & 0xFFFF) != 0;
        let prev = HWND(lp.0 as *mut c_void);
        let prev_window_gone = prev.is_invalid()
            || !IsWindowVisible(prev).as_bool()
            || IsIconic(prev).as_bool();
        if is_passive_tray_activate(PassiveActivateCheck {
            ready: bar.ready,
            phase: bar.phase,
            activate_code,
            minimized,
            win_key_down: win_key_down(),
            pointer_outside: bar.pointer_is_outside(),
            prev_window_gone,
        }) {
            bar.passive_suppress_until =
                Some(Instant::now() + Duration::from_millis(PASSIVE_HANDOFF_SUPPRESS_MS));
            let _ = PostMessageW(Some(bar.clock_window), WM_PASSIVE_HANDOFF, WPARAM(0), LPARAM(0));
        }
    } else if !unloading
        && matches!(
            message,
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED
        )
    {
        if message != WM_SETTINGCHANGE {
            bar.reset();
        }
        bar.next_refresh = None;
        let _ = PostMessageW(Some(bar.clock_window), WM_APP, WPARAM(0), LPARAM(0));
    } else if !unloading && bar.ready {
        if message == WM_MOUSEMOVE || message == WM_NCMOUSEMOVE {
            bar.tick();
        }
        if message == WM_TIMER && wp.0 == NATIVE_HIDE_TIMER && bar.committing {
            let mut point = POINT::default();
            if GetCursorPos(&mut point).is_ok()
                && (bar.current_zone(point) != Zone::Outside || bar.over_panel(point))
            {
                bar.animate(false);
            }
            let result = call_native_wnd_proc(self_ptr, hwnd, message, wp, lp, handled);
            // If a newly opened system popup/menu prevented Explorer from hiding, expand back smoothly.
            if bar.committing {
                if window_rect(hwnd).is_some_and(|r| bar.is_hidden(r)) {
                    bar.rest(true);
                } else {
                    bar.animate(false);
                }
            }
            return result;
        }
    }

    call_native_wnd_proc(self_ptr, hwnd, message, wp, lp, handled)
}
