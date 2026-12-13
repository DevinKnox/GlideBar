//! Main Win32 settings window, event loop, interaction state, and background
//! worker coordination for GlideBar.

pub mod layout;
pub mod render;
pub mod theme;
pub mod uia;

use crate::runtime_update::{
    spawn_runtime_check, spawn_runtime_install, RuntimeCheckOutcome, RuntimeEvent,
    RuntimeInstallOutcome, WM_RUNTIME_EVENT,
};
use crate::taskbar::{StartError, StartProgress, TaskbarManager};
use crate::tray::{TrayIcon, CMD_TRAY_EXIT, CMD_TRAY_SHOW, WM_TRAY_ICON};
use crate::updates::{
    clear_staged_package, install_downloaded, spawn_check, UpdateEvent, UpdateOutcome,
    WM_UPDATE_EVENT,
};
use glidebar_core::distribution::{SemVer, RELEASES_PAGE};
use glidebar_core::preferences::{Preferences, ThemeMode};
use glidebar_core::runtime::{detect_installed_windhawk_version, RuntimeCandidate, RuntimeSource};
use glidebar_core::updater::{
    parse_release_notes, release_notes_plain_text, Release, ReleaseNoteBlock,
    TitlebarUpgradeAction, TitlebarUpgradeState, UPDATE_CHECK_INTERVAL_MS,
};
use layout::{
    ControlId, Layout, MotionPreset, Page, StatusTone, TitleBarButton, DEFAULT_WINDOW_HEIGHT,
    DEFAULT_WINDOW_WIDTH, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH,
};
use render::{RenderState, Renderer};
use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Instant;
use theme::Theme;
use uia::{handle_get_object, UiaAction, UiaSnapshot, WM_UIA_ACTION};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ScreenToClient, HDC,
    MONITORINFO, MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    GetProcessHeap, HeapCompact, SetProcessWorkingSetSizeEx, HEAP_FLAGS,
    SETPROCESSWORKINGSETSIZEEX_FLAGS,
};
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::Accessibility::UiaRootObjectId;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN,
    VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT,
    VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    KillTimer, LoadCursorW, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassExW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, HICON, HTBOTTOM,
    HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, IDC_ARROW, IDC_HAND, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, MINMAXINFO, MSG,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_MINIMIZE,
    SW_RESTORE, SW_SHOW, WM_APP, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_ENDSESSION,
    WM_ERASEBKGND, WM_GETMINMAXINFO, WM_GETOBJECT, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WM_QUERYENDSESSION,
    WM_SETCURSOR, WM_SETTINGCHANGE, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_EX_APPWINDOW,
    WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
};

pub const WM_SHOW_SIGNAL: u32 = WM_APP + 1;
const WM_TASKBAR_EVENT: u32 = WM_APP + 12;
const WM_EXIT_DONE: u32 = WM_APP + 13;

const TIMER_MONITOR: usize = 1;
const TIMER_SAVE: usize = 2;
const TIMER_SCHEDULE: usize = 3;
const TIMER_ANIM: usize = 4;
const TIMER_TRIM_MEMORY: usize = 5;

static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
static CURRENT_DPI: AtomicU32 = AtomicU32::new(96);
static UIA_SNAPSHOT: OnceLock<Arc<RwLock<UiaSnapshot>>> = OnceLock::new();

/// Win32 window operations that can synchronously re-enter `wnd_proc` and must
/// therefore always execute strictly AFTER releasing the `APP` `RefCell` borrow.
enum PendingWinOp {
    ShowWindow(HWND),
    HideWindow(HWND),
    MinimizeWindow(HWND),
    DestroyWindow(HWND),
    SetWindowPos(HWND, RECT),
    SetCapture(HWND),
    ReleaseCapture,
    TrayVisible(HWND, HICON, bool),
    TrimMemory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpState {
    Idle,
    /// Portable Windhawk startup / first-run symbol download is in flight;
    /// the main enable toggle remains clickable so the user can cancel anytime.
    Starting,
    /// User clicked the toggle during `Starting`; waiting for background cleanup
    /// (`windhawk.exe -exit -wait` + auto-hide restore) to finish.
    Cancelling,
    /// Stopping an active session.
    Stopping,
    /// Rolling back after cancellation raced with startup completing.
    StoppingAfterCancel,
}

enum TaskbarEvent {
    StartProgress(StartProgress),
    StartFinished(Result<(), StartError>),
    StopFinished(Result<(), String>),
}

enum ExitOutcome {
    Success,
    Failed(String),
}

struct AppState {
    hwnd: HWND,
    root: PathBuf,
    dpi: f32,
    theme: Theme,
    renderer: Option<Renderer>,
    tray: TrayIcon,
    taskbar: Arc<Mutex<TaskbarManager>>,
    uia_snapshot: Arc<RwLock<UiaSnapshot>>,

    prefs: Preferences,
    page: Page,
    scroll_y: f32,
    layout: Layout,

    // Status & feedback texts
    status_title: String,
    status_hint: String,
    status_tone: StatusTone,
    busy_progress: Option<u8>,
    save_state: String,
    update_state: String,
    runtime_version: SemVer,
    runtime_version_label: String,
    runtime_state: String,

    // Runtime flags
    op: OpState,
    quitting: bool,
    exit_after_start: bool,
    restart_after_exit: bool,
    save_pending: bool,
    window_visible: bool,
    enabled_checked: bool,

    // Cancellation & update state (verified package staged on disk, never held in RAM)
    startup_cancel: Option<Arc<AtomicBool>>,
    update_session: u64,
    update_cancel: Option<Arc<AtomicBool>>,
    check_in_flight: bool,
    update_downloading: bool,
    available_release: Option<Release>,
    staged_package_path: Option<PathBuf>,
    last_releases_etag: Option<String>,

    // Embedded modal release-notes dialog state
    update_dialog_open: bool,
    update_dialog_scroll_y: f32,
    update_dialog_max_scroll: f32,
    update_dialog_notes: Vec<ReleaseNoteBlock>,
    update_dialog_notes_plain: String,

    // Independent Windhawk portable runtime updater state (Plan C)
    runtime_session: u64,
    runtime_cancel: Option<Arc<AtomicBool>>,
    runtime_check_in_flight: bool,
    runtime_installing: bool,
    available_runtime: Option<RuntimeCandidate>,

    // Interaction & animation state
    hovered: Option<ControlId>,
    pressed: Option<ControlId>,
    hovered_title_btn: Option<TitleBarButton>,
    pressed_title_btn: Option<TitleBarButton>,
    focused: Option<ControlId>,
    dragging_slider: Option<ControlId>,
    tracking_mouse: bool,
    anim_enabled: f32,
    anim_fullscreen: f32,
    anim_automatic: f32,
    pulse_phase: f32,
    preview_demo_start: Option<Instant>,
    preview_demo_ms: Option<f64>,
    anim_timer_running: bool,
    pending_ops: Vec<PendingWinOp>,
}

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
    static RESTART_FLAG: RefCell<bool> = const { RefCell::new(false) };
}

fn trim_process_memory() {
    unsafe {
        if let Ok(heap) = GetProcessHeap() {
            let _ = HeapCompact(heap, HEAP_FLAGS(0));
        }
        let process = GetCurrentProcess();
        let _ = SetProcessWorkingSetSizeEx(
            process,
            usize::MAX,
            usize::MAX,
            SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
        );
        let _ = K32EmptyWorkingSet(process);
    }
}

/// Runs `f` with exclusive access to `AppState` and flushes any re-entrant Win32
/// window operations strictly AFTER releasing the `RefCell` borrow.
fn with_app<R>(f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
    let mut deferred = Vec::new();
    let result = APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return None;
        };
        let app = guard.as_mut()?;
        let r = f(app);
        if !app.pending_ops.is_empty() {
            deferred = std::mem::take(&mut app.pending_ops);
        }
        Some(r)
    });
    for op in deferred {
        unsafe {
            match op {
                PendingWinOp::ShowWindow(hwnd) => {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(hwnd);
                }
                PendingWinOp::HideWindow(hwnd) => {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                PendingWinOp::MinimizeWindow(hwnd) => {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                }
                PendingWinOp::DestroyWindow(hwnd) => {
                    let _ = DestroyWindow(hwnd);
                }
                PendingWinOp::SetWindowPos(hwnd, r) => {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                PendingWinOp::SetCapture(hwnd) => {
                    SetCapture(hwnd);
                }
                PendingWinOp::ReleaseCapture => {
                    let _ = ReleaseCapture();
                }
                PendingWinOp::TrayVisible(hwnd, icon, show) => {
                    TrayIcon::apply_os_visible(hwnd, icon, show);
                }
                PendingWinOp::TrimMemory => {
                    trim_process_memory();
                }
            }
        }
    }
    result
}

/// Runs the main GlideBar settings GUI. Returns `Ok(true)` if the caller should
/// relaunch `GlideBar.exe` (after installing an update).
pub fn run_gui(
    root: PathBuf,
    prefs: Preferences,
    on_hwnd_ready: impl FnOnce(isize),
) -> Result<bool, String> {
    let hinst = unsafe { GetModuleHandleW(None).map_err(|e| format!("无法获取模块句柄：{e}"))? };
    let icon_big = load_app_icon(hinst, 32);
    let icon_small = load_app_icon(hinst, 16);

    let class_name = w!("GlideBarMainWindow");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinst.into(),
        hIcon: icon_big,
        hIconSm: icon_small,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe {
        if RegisterClassExW(&wc) == 0 {
            return Err("无法注册应用程序窗口类。".to_string());
        }
    }

    // Compute initial centered window rect respecting work area height
    let (win_x, win_y, win_w, win_h, init_dpi) = compute_initial_window_rect();
    let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_THICKFRAME;
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            class_name,
            w!("GlideBar"),
            style,
            win_x,
            win_y,
            win_w,
            win_h,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("无法创建设置窗口：{e}"))?
    };

    let dpi = unsafe {
        let d = GetDpiForWindow(hwnd);
        if d > 0 { d as f32 } else { init_dpi }
    };
    let theme = Theme::resolve(prefs.theme);
    theme.apply_window_chrome(hwnd);

    let renderer = Renderer::new().map_err(|e| format!("无法初始化图形渲染引擎：{e}"))?;
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
    }
    let dip_w = (client.right - client.left) as f32 * 96.0 / dpi;
    clear_staged_package(&root);
    let dip_h = (client.bottom - client.top) as f32 * 96.0 / dpi;
    let layout = Layout::compute(dip_w, dip_h, Page::Motion, false, false, false, false, 0.0);

    let status_title = "尚未启用".to_string();
    let status_hint = "启用后，鼠标靠近主屏幕底部即可呼出任务栏。".to_string();
    let save_state = "调整后自动保存。选中滑块后，可使用方向键微调。".to_string();
    let update_state = "尚未检查更新。".to_string();
    let runtime_version = detect_installed_windhawk_version(&root);
    let runtime_version_label = format!("Windhawk {runtime_version}");
    let runtime_state =
        "内置便携引擎，可在无需等待 GlideBar 发版时安全升级并自动预检与回滚。".to_string();

    let snapshot = Arc::new(RwLock::new(UiaSnapshot {
        hwnd_raw: hwnd.0 as isize,
        dpi,
        layout: layout.clone(),
        prefs: prefs.clone(),
        enabled_checked: false,
        enabled_interactive: true,
        motion_locked: false,
        check_enabled: true,
        runtime_check_enabled: true,
        runtime_install_enabled: false,
        window_disabled: false,
        status_title: status_title.clone(),
        status_hint: status_hint.clone(),
        save_state: save_state.clone(),
        update_state: update_state.clone(),
        runtime_version: runtime_version_label.clone(),
        runtime_state: runtime_state.clone(),
        titlebar_upgrade_state: TitlebarUpgradeState::Hidden,
        update_dialog_body: String::new(),
    }));

    let tray = TrayIcon::new(hwnd, if !icon_small.is_invalid() { icon_small } else { icon_big });
    TASKBAR_CREATED_MSG.store(tray.taskbar_created_message(), Ordering::Relaxed);
    CURRENT_DPI.store(dpi.round() as u32, Ordering::Relaxed);
    let _ = UIA_SNAPSHOT.set(Arc::clone(&snapshot));
    let taskbar = Arc::new(Mutex::new(TaskbarManager::new(&root)));
    let anim_fullscreen = if prefs.fullscreen { 1.0 } else { 0.0 };
    let anim_automatic = if prefs.automatic { 1.0 } else { 0.0 };

    let app = AppState {
        hwnd,
        root,
        dpi,
        theme,
        renderer: Some(renderer),
        tray,
        taskbar,
        uia_snapshot: snapshot,
        prefs,
        page: Page::Motion,
        scroll_y: 0.0,
        layout,
        status_title,
        status_hint,
        status_tone: StatusTone::Idle,
        busy_progress: None,
        save_state,
        update_state,
        runtime_version,
        runtime_version_label,
        runtime_state,
        op: OpState::Idle,
        quitting: false,
        exit_after_start: false,
        restart_after_exit: false,
        save_pending: false,
        window_visible: true,
        enabled_checked: false,
        startup_cancel: None,
        update_session: 0,
        update_cancel: None,
        check_in_flight: false,
        update_downloading: false,
        available_release: None,
        staged_package_path: None,
        last_releases_etag: None,
        update_dialog_open: false,
        update_dialog_scroll_y: 0.0,
        update_dialog_max_scroll: 0.0,
        update_dialog_notes: Vec::new(),
        update_dialog_notes_plain: String::new(),
        runtime_session: 0,
        runtime_cancel: None,
        runtime_check_in_flight: false,
        runtime_installing: false,
        available_runtime: None,
        hovered: None,
        pressed: None,
        hovered_title_btn: None,
        pressed_title_btn: None,
        focused: None,
        dragging_slider: None,
        tracking_mouse: false,
        anim_enabled: 0.0,
        anim_fullscreen,
        anim_automatic,
        pulse_phase: 0.0,
        preview_demo_start: None,
        preview_demo_ms: None,
        anim_timer_running: false,
        pending_ops: Vec::new(),
    };

    APP.with(|cell| {
        *cell.borrow_mut() = Some(app);
    });
    RESTART_FLAG.with(|f| *f.borrow_mut() = false);

    on_hwnd_ready(hwnd.0 as isize);

    unsafe {
        // Trigger WM_NCCALCSIZE immediately so borderless rounded Bento shell takes effect before first paint.
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }

    // Always run a lightweight silent check on launch and schedule every 2 hours
    // via Win32 SetTimer (zero resident threads). When `automatic` is off, this
    // only checks metadata without auto-downloading.
    with_app(|app| {
        app.start_schedule_timer();
        app.start_background_update_check();
    });

    // Standard Win32 message loop
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    APP.with(|cell| {
        *cell.borrow_mut() = None;
    });

    Ok(RESTART_FLAG.with(|f| *f.borrow()))
}

fn load_app_icon(hinst: windows::Win32::Foundation::HMODULE, size: i32) -> HICON {
    unsafe {
        LoadImageW(
            Some(hinst.into()),
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            size,
            size,
            LR_SHARED | LR_DEFAULTSIZE,
        )
        .map(|h| HICON(h.0))
        .unwrap_or_default()
    }
}

fn compute_initial_window_rect() -> (i32, i32, i32, i32, f32) {
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let dpi = 96.0f32;
    let has_mon = unsafe { GetMonitorInfoW(monitor, &mut info).as_bool() };
    let work = if has_mon {
        info.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        }
    };

    let sys_dpi = unsafe {
        let d = windows::Win32::UI::HiDpi::GetDpiForSystem();
        if d > 0 { d as f32 } else { dpi }
    };
    let scale = sys_dpi / 96.0;
    let target_w = (DEFAULT_WINDOW_WIDTH * scale).round() as i32;
    let target_h = (DEFAULT_WINDOW_HEIGHT * scale).round() as i32;
    let work_w = work.right - work.left;
    let work_h = work.bottom - work.top;
    let w = target_w.min(work_w - 16).max(640);
    let h = target_h.min(work_h - 12).max(500);
    let x = work.left + (work_w - w) / 2;
    let y = work.top + (work_h - h) / 2;
    (x.max(work.left), y.max(work.top), w, h, sys_dpi)
}

impl AppState {
    fn is_busy(&self) -> bool {
        self.op != OpState::Idle || self.runtime_installing
    }

    /// The primary enable switch stays clickable during `OpState::Starting` so
    /// users can cancel first-run symbol download / startup at any moment.
    fn enabled_interactive(&self) -> bool {
        !self.quitting
            && !self.runtime_installing
            && matches!(self.op, OpState::Idle | OpState::Starting)
    }

    fn runtime_check_enabled(&self) -> bool {
        !self.quitting
            && !self.runtime_check_in_flight
            && !self.runtime_installing
            && self.op == OpState::Idle
    }

    fn runtime_install_enabled(&self) -> bool {
        self.available_runtime.is_some() && self.runtime_check_enabled()
    }

    fn titlebar_upgrade_state(&self) -> TitlebarUpgradeState {
        TitlebarUpgradeState::derive(
            self.available_release.as_ref().map(|r| r.tag_name.as_str()),
            self.update_downloading,
            self.staged_package_path.is_some(),
        )
    }

    fn sync_uia(&self) {
        let upgrade_state = self.titlebar_upgrade_state();
        if let Ok(mut snap) = self.uia_snapshot.write() {
            snap.dpi = self.dpi;
            snap.layout = self.layout.clone();
            snap.prefs = self.prefs.clone();
            snap.enabled_checked = self.enabled_checked;
            snap.enabled_interactive = self.enabled_interactive();
            snap.motion_locked = self.is_busy();
            snap.check_enabled = !self.check_in_flight && !self.update_downloading;
            snap.runtime_check_enabled = self.runtime_check_enabled();
            snap.runtime_install_enabled = self.runtime_install_enabled();
            snap.window_disabled = self.quitting;
            snap.status_title = self.status_title.clone();
            snap.status_hint = self.status_hint.clone();
            snap.save_state = self.save_state.clone();
            snap.update_state = self.update_state.clone();
            snap.runtime_version = self.runtime_version_label.clone();
            snap.runtime_state = self.runtime_state.clone();
            snap.titlebar_upgrade_state = upgrade_state;
            snap.update_dialog_body = self.update_dialog_notes_plain.clone();
        }
    }

    fn invalidate(&self) {
        self.sync_uia();
        if self.window_visible {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    fn recompute_layout(&mut self) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let dip_w = (rc.right - rc.left) as f32 * 96.0 / self.dpi;
        let dip_h = (rc.bottom - rc.top) as f32 * 96.0 / self.dpi;
        let titlebar_upgrade_visible = self.titlebar_upgrade_state().is_visible();
        self.layout = Layout::compute(
            dip_w,
            dip_h,
            self.page,
            self.available_release.is_some() && !self.check_in_flight && !self.update_downloading,
            self.available_runtime.is_some()
                && !self.runtime_check_in_flight
                && !self.runtime_installing,
            titlebar_upgrade_visible,
            self.update_dialog_open,
            self.scroll_y,
        );
        self.scroll_y = self.layout.scroll_y;
        if self.update_dialog_open {
            if let Some(renderer) = self.renderer.as_ref() {
                self.update_dialog_max_scroll = renderer.measure_update_dialog_max_scroll(
                    self.layout.update_dialog_body_rect,
                    &self.update_dialog_notes,
                );
            }
            self.update_dialog_scroll_y = self
                .update_dialog_scroll_y
                .clamp(0.0, self.update_dialog_max_scroll);
        }
    }

    fn ensure_anim_timer(&mut self) {
        if !self.anim_timer_running {
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_ANIM, 16, None);
            }
            self.anim_timer_running = true;
        }
    }

    fn trigger_motion_preview(&mut self) {
        if self.window_visible && self.page == Page::Motion {
            self.preview_demo_start = Some(Instant::now());
            self.preview_demo_ms = Some(0.0);
            self.ensure_anim_timer();
        }
    }

    fn preview_demo_total_ms(&self) -> f64 {
        self.prefs.show as f64 + 180.0 + self.prefs.leave as f64 + self.prefs.hide as f64 + 140.0
    }

    fn step_animations(&mut self) {
        let target_en = if self.enabled_checked { 1.0 } else { 0.0 };
        let target_fs = if self.prefs.fullscreen { 1.0 } else { 0.0 };
        let target_au = if self.prefs.automatic { 1.0 } else { 0.0 };

        let speed = 0.24f32;
        let mut moving = false;
        for (cur, tgt) in [
            (&mut self.anim_enabled, target_en),
            (&mut self.anim_fullscreen, target_fs),
            (&mut self.anim_automatic, target_au),
        ] {
            let diff = tgt - *cur;
            if diff.abs() < 0.008 {
                *cur = tgt;
            } else {
                *cur += diff * speed;
                moving = true;
            }
        }

        if let Some(started) = self.preview_demo_start {
            if self.window_visible && self.page == Page::Motion {
                let elapsed = started.elapsed().as_secs_f64() * 1000.0;
                if elapsed < self.preview_demo_total_ms() {
                    self.preview_demo_ms = Some(elapsed);
                    moving = true;
                } else {
                    self.preview_demo_start = None;
                    self.preview_demo_ms = None;
                }
            } else {
                self.preview_demo_start = None;
                self.preview_demo_ms = None;
            }
        }

        if matches!(self.status_tone, StatusTone::Active | StatusTone::Busy)
            && self.window_visible
            && self.page == Page::Motion
        {
            let step = if self.status_tone == StatusTone::Busy {
                0.085
            } else {
                0.055
            };
            self.pulse_phase = (self.pulse_phase + step) % (std::f32::consts::TAU * 2.0);
            moving = true;
        }

        if !moving && self.anim_timer_running {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_ANIM);
            }
            self.anim_timer_running = false;
        }
        self.invalidate();
    }

    fn set_status(&mut self, title: &str, hint: &str, tone: StatusTone) {
        self.status_title = title.to_string();
        self.status_hint = hint.to_string();
        self.status_tone = tone;
        if tone != StatusTone::Busy {
            self.busy_progress = None;
        }
        if self.window_visible && matches!(tone, StatusTone::Active | StatusTone::Busy) {
            self.ensure_anim_timer();
        }
        self.invalidate();
    }

    fn taskbar_active(&self) -> bool {
        self.taskbar
            .lock()
            .map(|t| t.is_active())
            .unwrap_or(false)
    }

    fn update_tray_visibility(&mut self) {
        let visible = self.is_busy() || self.taskbar_active();
        if let Some(show) = self.tray.set_visible(visible) {
            self.pending_ops
                .push(PendingWinOp::TrayVisible(self.hwnd, self.tray.icon(), show));
        }
    }

    fn record_error(&self, msg: &str) {
        let data = self.root.join("data");
        let _ = std::fs::create_dir_all(&data);
        let _ = std::fs::write(data.join("last_error.log"), msg);
    }

    fn show_window(&mut self) {
        if self.quitting {
            return;
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_TRIM_MEMORY);
        }
        self.window_visible = true;
        self.pending_ops.push(PendingWinOp::ShowWindow(self.hwnd));
        if matches!(self.status_tone, StatusTone::Active | StatusTone::Busy) {
            self.ensure_anim_timer();
        }
        self.invalidate();
    }

    fn hide_window(&mut self) {
        self.window_visible = false;
        if self.update_dialog_open {
            self.update_dialog_open = false;
            self.update_dialog_scroll_y = 0.0;
            self.hovered = None;
            self.pressed = None;
            self.focused = None;
        }
        self.preview_demo_start = None;
        self.preview_demo_ms = None;
        if self.anim_timer_running {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_ANIM);
            }
            self.anim_timer_running = false;
        }
        // Release all Direct2D, DirectWrite, and offscreen DIBSection resources while in tray.
        self.renderer = None;
        self.pending_ops.push(PendingWinOp::HideWindow(self.hwnd));
        self.pending_ops.push(PendingWinOp::TrimMemory);
        // Perform a second working-set trim shortly after SW_HIDE to reclaim
        // pages released asynchronously by DWM/Win32 after hiding the window.
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_TRIM_MEMORY, 600, None);
        }
    }

    fn switch_page(&mut self, page: Page) {
        if self.page == page {
            return;
        }
        self.page = page;
        self.scroll_y = 0.0;
        self.hovered = None;
        self.dragging_slider = None;
        if page != Page::Motion {
            self.preview_demo_start = None;
            self.preview_demo_ms = None;
        }
        self.recompute_layout();
        if page == Page::Motion && matches!(self.status_tone, StatusTone::Active | StatusTone::Busy)
        {
            self.ensure_anim_timer();
        }
        self.invalidate();
    }

    fn schedule_motion_save(&mut self) {
        self.save_pending = true;
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_SAVE, 140, None);
        }
    }

    fn save_motion_now(&mut self) -> bool {
        if self.save_pending {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_SAVE);
            }
            self.save_pending = false;
        }
        let next = self.prefs.clone();
        match next.save_to(&self.root) {
            Ok(()) => {
                let mut running = false;
                let apply_res = if let Ok(mut tb) = self.taskbar.lock() {
                    running = tb.is_running();
                    if running {
                        tb.apply(&next)
                    } else {
                        Ok(())
                    }
                } else {
                    Ok(())
                };
                match apply_res {
                    Ok(()) => {
                        self.save_state = if running {
                            "设置已保存并生效。".to_string()
                        } else {
                            "设置已保存，启用后生效。".to_string()
                        };
                        self.invalidate();
                        true
                    }
                    Err(err) => {
                        self.save_state = err;
                        self.invalidate();
                        false
                    }
                }
            }
            Err(err) => {
                if let Ok(reloaded) = Preferences::load_from(&self.root) {
                    self.prefs = reloaded;
                }
                self.save_state = err;
                self.invalidate();
                false
            }
        }
    }

    fn set_slider_value(&mut self, id: ControlId, value: i32, immediate_save: bool) {
        if self.is_busy() || self.quitting {
            return;
        }
        let Some(spec) = id.slider_spec() else {
            return;
        };
        let clamped = value.clamp(spec.min, spec.max);
        let field = match id {
            ControlId::Edge => &mut self.prefs.edge,
            ControlId::Show => &mut self.prefs.show,
            ControlId::Hide => &mut self.prefs.hide,
            ControlId::Leave => &mut self.prefs.leave,
            _ => return,
        };
        if *field == clamped {
            return;
        }
        *field = clamped;
        self.trigger_motion_preview();
        if immediate_save {
            self.save_motion_now();
        } else {
            self.schedule_motion_save();
            self.invalidate();
        }
    }

    fn apply_motion_preset(&mut self, id: ControlId) {
        if self.is_busy() || self.quitting {
            return;
        }
        let Some(preset) = MotionPreset::by_id(id) else {
            return;
        };
        self.prefs.edge = preset.edge;
        self.prefs.show = preset.show;
        self.prefs.hide = preset.hide;
        self.prefs.leave = preset.leave;
        self.trigger_motion_preview();
        self.save_motion_now();
    }

    fn reset_motion_defaults(&mut self) {
        if self.is_busy() || self.quitting {
            return;
        }
        self.prefs = self.prefs.reset_taskbar_defaults();
        self.ensure_anim_timer();
        self.trigger_motion_preview();
        self.save_motion_now();
    }

    fn toggle_fullscreen(&mut self) {
        if self.is_busy() || self.quitting {
            return;
        }
        self.prefs.fullscreen = !self.prefs.fullscreen;
        self.ensure_anim_timer();
        self.save_motion_now();
    }

    /// Bug 3 fix: unified persistence path invoked identically by click, keyboard,
    /// and Windows UI Automation `IToggleProvider::Toggle()`.
    fn toggle_automatic(&mut self) {
        if self.quitting {
            return;
        }
        let prev = self.prefs.automatic;
        let mut next = self.prefs.clone();
        next.automatic = !prev;
        if let Err(err) = next.save_to(&self.root) {
            self.update_state = err;
            self.invalidate();
            return;
        }
        self.prefs = next;
        self.ensure_anim_timer();
        // Always keep the 2-hour Win32 timer active regardless of `automatic`.
        self.start_schedule_timer();
        if self.prefs.automatic {
            if self.available_release.is_some()
                && self.staged_package_path.is_none()
                && !self.check_in_flight
                && !self.update_downloading
            {
                self.start_download_for_available(false, false);
            } else if !self.check_in_flight && !self.update_downloading && self.staged_package_path.is_none() {
                self.start_update_check(false);
            } else {
                self.invalidate();
            }
        } else {
            if self.update_downloading {
                self.cancel_update_download_only();
            }
            if self.available_release.is_none() {
                self.update_state =
                    "自动更新已关闭，仍会每 2 小时检查新版本并可手动升级。".to_string();
            }
            self.recompute_layout();
            self.invalidate();
        }
    }

    fn spawn_stop_worker(&mut self, op: OpState, title: &str, hint: &str) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_MONITOR);
        }
        self.op = op;
        self.enabled_checked = false;
        self.busy_progress = None;
        self.ensure_anim_timer();
        self.update_tray_visibility();
        self.set_status(title, hint, StatusTone::Busy);

        let hwnd_raw = self.hwnd.0 as isize;
        let tb = Arc::clone(&self.taskbar);
        std::thread::spawn(move || {
            let outcome = match tb.lock() {
                Ok(mut guard) => guard.stop_blocking(),
                Err(_) => Err("内部状态锁定失败。".to_string()),
            };
            post_taskbar_event(hwnd_raw, TaskbarEvent::StopFinished(outcome));
        });
    }

    fn toggle_taskbar(&mut self) {
        if self.quitting {
            return;
        }
        // Allow cancelling an in-flight startup / symbol download at any moment
        // by clicking or toggling the primary switch again.
        if self.op == OpState::Starting {
            if let Some(cancel) = self.startup_cancel.as_ref() {
                cancel.store(true, Ordering::Release);
            }
            self.op = OpState::Cancelling;
            self.enabled_checked = false;
            self.busy_progress = None;
            self.ensure_anim_timer();
            self.set_status(
                "正在取消",
                "正在安全退出便携版组件并恢复 Windows 任务栏自动隐藏设置…",
                StatusTone::Busy,
            );
            return;
        }
        if self.op != OpState::Idle {
            return;
        }

        let enabling = !self.taskbar_active();
        if enabling {
            if self.save_pending && !self.save_motion_now() {
                self.enabled_checked = self.taskbar_active();
                self.update_tray_visibility();
                self.invalidate();
                return;
            }
            self.op = OpState::Starting;
            self.enabled_checked = true;
            self.busy_progress = None;
            self.ensure_anim_timer();
            self.update_tray_visibility();
            self.set_status(
                "正在启用",
                "正在准备任务栏扩展…点击右侧开关可随时取消。",
                StatusTone::Busy,
            );
            let hwnd_raw = self.hwnd.0 as isize;
            let tb = Arc::clone(&self.taskbar);
            let cancel = Arc::new(AtomicBool::new(false));
            self.startup_cancel = Some(Arc::clone(&cancel));
            let prefs = self.prefs.clone();
            std::thread::spawn(move || {
                let outcome = match tb.lock() {
                    Ok(mut guard) => guard.start_blocking(&prefs, &cancel, |progress| {
                        post_taskbar_event(hwnd_raw, TaskbarEvent::StartProgress(progress));
                    }),
                    Err(_) => Err(StartError::Failed("内部状态锁定失败。".to_string())),
                };
                post_taskbar_event(hwnd_raw, TaskbarEvent::StartFinished(outcome));
            });
        } else {
            if self.save_pending {
                let _ = self.save_motion_now();
            }
            self.spawn_stop_worker(
                OpState::Stopping,
                "正在停用",
                "正在恢复 Windows 任务栏设置。",
            );
        }
    }

    fn handle_taskbar_event(&mut self, ev: TaskbarEvent) {
        if let TaskbarEvent::StartProgress(progress) = ev {
            if self.op == OpState::Starting {
                self.busy_progress = progress.percent;
                self.set_status(&progress.title, &progress.hint, StatusTone::Busy);
            }
            return;
        }

        let prev_op = self.op;
        self.startup_cancel = None;

        // If the user clicked cancel right as startup finished, immediately roll back
        // instead of leaving GlideBar enabled against the user's intent.
        if prev_op == OpState::Cancelling {
            if let TaskbarEvent::StartFinished(Ok(())) = ev {
                self.spawn_stop_worker(
                    OpState::StoppingAfterCancel,
                    "正在取消",
                    "正在安全退出任务栏扩展并恢复 Windows 自动隐藏设置…",
                );
                return;
            }
        }

        match ev {
            TaskbarEvent::StartProgress(_) => unreachable!(),
            TaskbarEvent::StartFinished(Ok(())) => {
                self.set_status(
                    "已启用",
                    "关闭窗口后将继续在系统托盘运行。",
                    StatusTone::Active,
                );
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_MONITOR, 1000, None);
                }
            }
            TaskbarEvent::StartFinished(Err(StartError::Cancelled)) => {
                self.set_status("已取消", "已取消启用，任务栏设置已恢复。", StatusTone::Idle);
            }
            TaskbarEvent::StartFinished(Err(StartError::Failed(msg))) => {
                self.record_error(&msg);
                self.set_status("操作失败", &msg, StatusTone::Error);
                self.show_window();
            }
            TaskbarEvent::StopFinished(Ok(())) => {
                if prev_op == OpState::StoppingAfterCancel {
                    self.set_status("已取消", "已取消启用，任务栏设置已恢复。", StatusTone::Idle);
                } else {
                    self.set_status("已停用", "已恢复启用前的任务栏设置。", StatusTone::Idle);
                }
            }
            TaskbarEvent::StopFinished(Err(msg)) => {
                self.record_error(&msg);
                self.set_status("操作失败", &msg, StatusTone::Error);
                self.show_window();
            }
        }
        let active = self.taskbar_active();
        self.enabled_checked = active;
        self.op = OpState::Idle;
        self.busy_progress = None;
        self.ensure_anim_timer();
        self.update_tray_visibility();

        if self.exit_after_start {
            let relaunch = self.restart_after_exit;
            self.exit_after_start = false;
            self.begin_exit(relaunch);
        } else if !active && !self.window_visible {
            self.show_window();
        } else {
            self.invalidate();
        }
    }

    fn monitor_tick(&mut self) {
        if self.is_busy() || self.quitting {
            return;
        }
        let (running, refresh_res) = if let Ok(mut tb) = self.taskbar.lock() {
            if !tb.is_running() {
                (false, Ok(false))
            } else {
                (true, tb.refresh(&self.prefs))
            }
        } else {
            return;
        };
        if !running {
            self.toggle_taskbar();
            self.set_status("已停用", "便携版 Windhawk 已退出。", StatusTone::Idle);
            self.show_window();
            return;
        }
        match refresh_res {
            Ok(true) => {
                if self.status_tone != StatusTone::Active || self.status_title != "已启用" {
                    self.set_status(
                        "已启用",
                        "关闭窗口后将继续在系统托盘运行。",
                        StatusTone::Active,
                    );
                }
            }
            Ok(false) => {
                if self.status_tone != StatusTone::Busy || self.status_title != "等待任务栏就绪" {
                    self.set_status(
                        "等待任务栏就绪",
                        "请检查 Windows 动画效果和任务栏自动隐藏设置。",
                        StatusTone::Busy,
                    );
                }
            }
            Err(err) => self.set_status("参数未生效", &err, StatusTone::Error),
        }
    }

    fn start_schedule_timer(&self) {
        // 2 hours = 7_200_000 ms via Win32 SetTimer (zero resident polling threads).
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_SCHEDULE, UPDATE_CHECK_INTERVAL_MS, None);
        }
    }

    fn cancel_update_download_only(&mut self) {
        if let Some(cancel) = self.update_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.update_session = self.update_session.wrapping_add(1);
        self.check_in_flight = false;
        self.update_downloading = false;
        self.staged_package_path = None;
        clear_staged_package(&self.root);
        self.recompute_layout();
    }

    fn schedule_hidden_tray_trim(&mut self) {
        if !self.window_visible {
            // Never rebuild Direct2D renderer while hidden in tray; trim WinHTTP/Schannel
            // working set immediately and again after 600ms to stay < 1 MB.
            self.renderer = None;
            self.pending_ops.push(PendingWinOp::TrimMemory);
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_TRIM_MEMORY, 600, None);
            }
        }
    }

    /// Silent background check triggered on startup and every 2 hours by `TIMER_SCHEDULE`.
    /// Failures (offline / timeout / rate-limit) are silently ignored without overwriting UI state.
    fn start_background_update_check(&mut self) {
        if self.check_in_flight || self.update_downloading || self.quitting {
            return;
        }
        self.update_session = self.update_session.wrapping_add(1);
        let session_id = self.update_session;
        let cancel = Arc::new(AtomicBool::new(false));
        self.update_cancel = Some(Arc::clone(&cancel));
        self.check_in_flight = true;
        self.sync_uia();

        let should_download = self.prefs.automatic && self.staged_package_path.is_none();
        spawn_check(
            self.hwnd.0 as isize,
            self.root.clone(),
            session_id,
            None,
            self.available_release.clone(),
            self.last_releases_etag.clone(),
            should_download,
            false,
            true,
            cancel,
        );
    }

    /// Starts async download & verification for the already-discovered `available_release`.
    /// Used by Click #1 on the titlebar emerald upgrade pill (`auto_install_now = false`)
    /// and by the Settings page `更新并重启` button (`auto_install_now = true`).
    fn start_download_for_available(&mut self, install_after_download: bool, silent: bool) {
        if self.check_in_flight || self.update_downloading || self.quitting {
            return;
        }
        if install_after_download
            && self.staged_package_path.is_some()
            && self.available_release.is_some()
        {
            self.begin_exit(true);
            return;
        }
        let Some(release) = self.available_release.clone() else {
            return;
        };

        self.update_session = self.update_session.wrapping_add(1);
        let session_id = self.update_session;
        let cancel = Arc::new(AtomicBool::new(false));
        self.update_cancel = Some(Arc::clone(&cancel));
        self.check_in_flight = true;
        self.update_downloading = true;
        self.staged_package_path = None;
        clear_staged_package(&self.root);
        self.update_state = format!("正在下载并校验 {}…", release.tag_name);
        self.recompute_layout();
        self.invalidate();

        spawn_check(
            self.hwnd.0 as isize,
            self.root.clone(),
            session_id,
            Some(release),
            None,
            self.last_releases_etag.clone(),
            true,
            install_after_download,
            silent,
            cancel,
        );
    }

    fn open_update_dialog(&mut self) {
        let Some(ref release) = self.available_release else {
            return;
        };
        let blocks = parse_release_notes(&release.body);
        self.update_dialog_notes_plain = release_notes_plain_text(&blocks);
        self.update_dialog_notes = blocks;
        self.update_dialog_scroll_y = 0.0;
        self.update_dialog_max_scroll = 0.0;
        self.update_dialog_open = true;
        self.hovered = None;
        self.pressed = None;
        self.hovered_title_btn = None;
        self.pressed_title_btn = None;
        self.dragging_slider = None;
        self.focused = Some(ControlId::UpdateDialogConfirm);
        self.recompute_layout();
        self.invalidate();
    }

    fn close_update_dialog(&mut self) {
        if !self.update_dialog_open {
            return;
        }
        self.update_dialog_open = false;
        self.update_dialog_scroll_y = 0.0;
        self.update_dialog_max_scroll = 0.0;
        self.hovered = None;
        self.pressed = None;
        self.focused = None;
        self.recompute_layout();
        self.invalidate();
    }

    fn confirm_update_dialog(&mut self) {
        self.update_dialog_open = false;
        self.update_dialog_scroll_y = 0.0;
        self.update_dialog_max_scroll = 0.0;
        self.hovered = None;
        self.pressed = None;
        self.focused = None;
        self.start_download_for_available(false, false);
    }

    /// Two-step titlebar upgrade pill handler:
    /// - Click #1 (`Available`): open in-window release notes modal dialog to confirm download
    /// - Click #2 (`ReadyToInstall`): graceful stop + install + relaunch
    fn handle_titlebar_upgrade_click(&mut self) {
        if self.quitting {
            return;
        }
        match self.titlebar_upgrade_state().click_action() {
            TitlebarUpgradeAction::StartDownload => self.open_update_dialog(),
            TitlebarUpgradeAction::InstallAndRelaunch => self.begin_exit(true),
            TitlebarUpgradeAction::None => {}
        }
    }

    fn start_update_check(&mut self, install_after: bool) {
        if self.check_in_flight || self.update_downloading || self.quitting {
            return;
        }
        if install_after {
            if self.staged_package_path.is_some() && self.available_release.is_some() {
                self.begin_exit(true);
                return;
            }
            if self.available_release.is_some() {
                self.start_download_for_available(true, false);
                return;
            }
        } else {
            // Manual re-check: clear ETag so user always gets a fresh check.
            self.last_releases_etag = None;
        }

        self.update_session = self.update_session.wrapping_add(1);
        let session_id = self.update_session;
        let cancel = Arc::new(AtomicBool::new(false));
        self.update_cancel = Some(Arc::clone(&cancel));
        self.check_in_flight = true;
        self.recompute_layout();
        self.invalidate();

        spawn_check(
            self.hwnd.0 as isize,
            self.root.clone(),
            session_id,
            None,
            self.available_release.clone(),
            None,
            self.prefs.automatic,
            install_after,
            false,
            cancel,
        );
    }

    fn handle_update_event(&mut self, ev: UpdateEvent) {
        match ev {
            UpdateEvent::Progress { session_id, text } => {
                if session_id != self.update_session {
                    return;
                }
                self.update_state = text;
                self.invalidate();
            }
            UpdateEvent::DownloadStarted {
                session_id,
                release,
            } => {
                if session_id != self.update_session {
                    return;
                }
                self.available_release = Some(release);
                self.update_downloading = true;
                self.recompute_layout();
                self.invalidate();
            }
            UpdateEvent::Finished {
                session_id,
                silent,
                outcome,
            } => {
                if session_id != self.update_session {
                    return;
                }
                self.check_in_flight = false;
                self.update_downloading = false;
                self.update_cancel = None;
                let mut launch_install = false;
                match outcome {
                    UpdateOutcome::NoRelease { etag } => {
                        if let Some(e) = etag {
                            self.last_releases_etag = Some(e);
                        }
                        if !silent {
                            self.available_release = None;
                            self.staged_package_path = None;
                            clear_staged_package(&self.root);
                            self.update_state =
                                "尚未找到公开正式版，请稍后查看发布记录。".to_string();
                        }
                    }
                    UpdateOutcome::UpToDate { time_hhmm, etag } => {
                        if let Some(e) = etag {
                            self.last_releases_etag = Some(e);
                        }
                        self.available_release = None;
                        self.staged_package_path = None;
                        self.update_dialog_open = false;
                        clear_staged_package(&self.root);
                        if !silent || self.update_state == "尚未检查更新。" {
                            self.update_state = format!("当前已是最新版本。检查时间 {time_hhmm}");
                        }
                    }
                    UpdateOutcome::NotModified { time_hhmm } => {
                        if !silent {
                            if let Some(ref rel) = self.available_release {
                                if self.staged_package_path.is_some() {
                                    self.update_state = format!(
                                        "{} 已下载并通过校验，点击即可安装并重启。",
                                        rel.tag_name
                                    );
                                } else {
                                    self.update_state = format!("发现正式版 {}。", rel.tag_name);
                                }
                            } else {
                                self.update_state =
                                    format!("当前已是最新版本。检查时间 {time_hhmm}");
                            }
                        }
                    }
                    UpdateOutcome::AvailableOnly { release, etag } => {
                        if let Some(e) = etag {
                            self.last_releases_etag = Some(e);
                        }
                        let same_tag = self
                            .available_release
                            .as_ref()
                            .is_some_and(|cur| cur.tag_name == release.tag_name);
                        if !same_tag {
                            self.staged_package_path = None;
                            clear_staged_package(&self.root);
                        }
                        self.update_state = format!("发现正式版 {}。", release.tag_name);
                        self.available_release = Some(release);
                    }
                    UpdateOutcome::Downloaded {
                        release,
                        staged_path,
                        auto_install_now,
                        etag,
                    } => {
                        if let Some(e) = etag {
                            self.last_releases_etag = Some(e);
                        }
                        self.update_state = format!(
                            "{} 已下载并通过校验，点击即可安装并重启。",
                            release.tag_name
                        );
                        self.available_release = Some(release);
                        self.staged_package_path = Some(staged_path);
                        launch_install = auto_install_now;
                    }
                    UpdateOutcome::DownloadFailed { release, error } => {
                        // Keep `available_release` so the titlebar pill falls back to `↑ 升级 vX.Y.Z`.
                        self.available_release = Some(release);
                        self.staged_package_path = None;
                        clear_staged_package(&self.root);
                        if !silent {
                            self.update_state = format!("下载失败：{error}");
                        }
                    }
                    UpdateOutcome::TimedOut { release } => {
                        if let Some(rel) = release {
                            self.available_release = Some(rel);
                        }
                        if !silent {
                            self.update_state = "检查更新超时，请稍后重试。".to_string();
                        }
                    }
                    UpdateOutcome::Failed(err) => {
                        if !silent {
                            self.update_state = format!("更新失败。 {err}");
                        }
                    }
                    UpdateOutcome::Cancelled => {}
                }
                self.recompute_layout();
                self.invalidate();
                self.schedule_hidden_tray_trim();
                if launch_install {
                    self.begin_exit(true);
                }
            }
        }
    }

    fn cancel_runtime_check(&mut self) {
        if self.runtime_check_in_flight {
            if let Some(cancel) = self.runtime_cancel.take() {
                cancel.store(true, Ordering::Release);
            }
            self.runtime_session = self.runtime_session.wrapping_add(1);
            self.runtime_check_in_flight = false;
        }
    }

    fn start_runtime_check(&mut self) {
        if !self.runtime_check_enabled() {
            return;
        }
        self.runtime_version = detect_installed_windhawk_version(&self.root);
        self.runtime_version_label = format!("Windhawk {}", self.runtime_version);
        self.available_runtime = None;
        self.runtime_session = self.runtime_session.wrapping_add(1);
        let session_id = self.runtime_session;
        let cancel = Arc::new(AtomicBool::new(false));
        self.runtime_cancel = Some(Arc::clone(&cancel));
        self.runtime_check_in_flight = true;
        self.runtime_state = "正在检查 Windhawk 便携运行时更新…".to_string();
        self.recompute_layout();
        self.invalidate();

        spawn_runtime_check(
            self.hwnd.0 as isize,
            session_id,
            self.runtime_version,
            cancel,
        );
    }

    fn start_runtime_install(&mut self) {
        if !self.runtime_install_enabled() {
            return;
        }
        let Some(candidate) = self.available_runtime.clone() else {
            return;
        };
        if self.save_pending {
            let _ = self.save_motion_now();
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_MONITOR);
        }
        self.runtime_session = self.runtime_session.wrapping_add(1);
        let session_id = self.runtime_session;
        let cancel = Arc::new(AtomicBool::new(false));
        self.runtime_cancel = Some(Arc::clone(&cancel));
        self.runtime_installing = true;
        self.runtime_state = format!(
            "准备安全更新至 Windhawk {}（含备份、PE 导出表预检与自动回滚）…",
            candidate.tag
        );
        self.recompute_layout();
        self.update_tray_visibility();
        self.invalidate();

        spawn_runtime_install(
            self.hwnd.0 as isize,
            session_id,
            self.root.clone(),
            candidate,
            self.prefs.clone(),
            Arc::clone(&self.taskbar),
            cancel,
        );
    }

    fn handle_runtime_event(&mut self, ev: RuntimeEvent) {
        match ev {
            RuntimeEvent::Progress { session_id, text } => {
                if session_id != self.runtime_session {
                    return;
                }
                self.runtime_state = text;
                self.invalidate();
            }
            RuntimeEvent::CheckFinished {
                session_id,
                outcome,
            } => {
                if session_id != self.runtime_session {
                    return;
                }
                self.runtime_check_in_flight = false;
                self.runtime_cancel = None;
                match outcome {
                    RuntimeCheckOutcome::UpToDate {
                        current,
                        time_hhmm,
                        verified_by_ci,
                    } => {
                        self.available_runtime = None;
                        self.runtime_version = current;
                        self.runtime_version_label = format!("Windhawk {current}");
                        let tag = if verified_by_ci {
                            "（CI 已验证兼容）"
                        } else {
                            ""
                        };
                        self.runtime_state =
                            format!("当前便携运行时已是最新可用版本{tag}。检查时间 {time_hhmm}");
                    }
                    RuntimeCheckOutcome::Available { candidate } => {
                        let source_note = match candidate.source {
                            RuntimeSource::VerifiedManifest => {
                                "已通过仓库 CI 符号契约验证，点击即可安全更新。"
                            }
                            RuntimeSource::UpstreamRelease => {
                                "上游新正式版，安装前将自动执行 PE 导出表预检与失败回滚。"
                            }
                        };
                        self.runtime_state =
                            format!("发现 Windhawk {}：{source_note}", candidate.tag);
                        self.available_runtime = Some(candidate);
                    }
                    RuntimeCheckOutcome::Failed(err) => {
                        self.available_runtime = None;
                        self.runtime_state = format!("检查运行时失败：{err}");
                    }
                    RuntimeCheckOutcome::Cancelled => {}
                }
                self.recompute_layout();
                self.invalidate();
            }
            RuntimeEvent::InstallFinished {
                session_id,
                outcome,
            } => {
                if session_id != self.runtime_session {
                    return;
                }
                self.runtime_installing = false;
                self.runtime_cancel = None;
                self.runtime_version = detect_installed_windhawk_version(&self.root);
                self.runtime_version_label = format!("Windhawk {}", self.runtime_version);
                self.pending_ops.push(PendingWinOp::TrimMemory);

                match outcome {
                    RuntimeInstallOutcome::Updated {
                        version,
                        restored_active,
                    } => {
                        self.available_runtime = None;
                        self.runtime_version = version;
                        self.runtime_version_label = format!("Windhawk {version}");
                        self.runtime_state = format!(
                            "已安全更新至 Windhawk {version}，并通过启动健康自检。"
                        );
                        self.enabled_checked = restored_active;
                        if restored_active {
                            self.set_status(
                                "已启用",
                                "关闭窗口后将继续在系统托盘运行。",
                                StatusTone::Active,
                            );
                            unsafe {
                                SetTimer(Some(self.hwnd), TIMER_MONITOR, 1000, None);
                            }
                        }
                    }
                    RuntimeInstallOutcome::RejectedBeforeReplace { reason } => {
                        self.available_runtime = None;
                        self.record_error(&format!("[Windhawk Runtime Preflight Rejected] {reason}"));
                        self.runtime_state = reason;
                        if self.taskbar_active() {
                            unsafe {
                                SetTimer(Some(self.hwnd), TIMER_MONITOR, 1000, None);
                            }
                        }
                    }
                    RuntimeInstallOutcome::RolledBack {
                        reason,
                        restored_active,
                    } => {
                        self.available_runtime = None;
                        self.record_error(&format!("[Windhawk Runtime Rolled Back] {reason}"));
                        self.runtime_state = reason.clone();
                        self.enabled_checked = restored_active;
                        if restored_active {
                            self.set_status(
                                "已启用（已回滚运行时）",
                                &reason,
                                StatusTone::Active,
                            );
                            unsafe {
                                SetTimer(Some(self.hwnd), TIMER_MONITOR, 1000, None);
                            }
                        } else {
                            self.set_status("运行时更新已回滚", &reason, StatusTone::Error);
                        }
                    }
                    RuntimeInstallOutcome::Failed(reason) => {
                        self.record_error(&format!("[Windhawk Runtime Update Failed] {reason}"));
                        self.runtime_state = format!("更新失败：{reason}");
                        let active = self.taskbar_active();
                        self.enabled_checked = active;
                        if active {
                            unsafe {
                                SetTimer(Some(self.hwnd), TIMER_MONITOR, 1000, None);
                            }
                        }
                    }
                    RuntimeInstallOutcome::Cancelled => {
                        self.runtime_state = "已取消 Windhawk 运行时更新。".to_string();
                        if self.taskbar_active() {
                            unsafe {
                                SetTimer(Some(self.hwnd), TIMER_MONITOR, 1000, None);
                            }
                        }
                    }
                }

                self.ensure_anim_timer();
                self.recompute_layout();
                self.update_tray_visibility();

                if self.exit_after_start {
                    let relaunch = self.restart_after_exit;
                    self.exit_after_start = false;
                    self.begin_exit(relaunch);
                } else {
                    self.invalidate();
                }
            }
        }
    }

    fn open_releases_page(&self) {
        let wide: Vec<u16> = RELEASES_PAGE.encode_utf16().chain(Some(0)).collect();
        unsafe {
            ShellExecuteW(
                Some(self.hwnd),
                w!("open"),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOW,
            );
        }
    }

    fn begin_exit(&mut self, relaunch: bool) {
        if self.quitting {
            return;
        }
        self.restart_after_exit = relaunch;
        if self.is_busy() {
            self.exit_after_start = true;
            if self.op == OpState::Starting {
                if let Some(cancel) = self.startup_cancel.as_ref() {
                    cancel.store(true, Ordering::Release);
                }
                self.op = OpState::Cancelling;
                self.enabled_checked = false;
                self.busy_progress = None;
                self.set_status(
                    "正在退出",
                    "正在取消启用并恢复 Windows 任务栏设置…",
                    StatusTone::Busy,
                );
            } else if self.runtime_installing {
                if let Some(cancel) = self.runtime_cancel.as_ref() {
                    cancel.store(true, Ordering::Release);
                }
                self.runtime_state = "正在等待 Windhawk 运行时安全收尾后退出…".to_string();
                self.invalidate();
            }
            return;
        }
        self.quitting = true;
        self.exit_after_start = false;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_MONITOR);
            let _ = KillTimer(Some(self.hwnd), TIMER_SCHEDULE);
        }
        if self.save_pending {
            self.save_motion_now();
        }
        let release = self.available_release.clone();
        let staged = self.staged_package_path.clone();
        let should_install = self.prefs.automatic || relaunch;
        // Cancel any active check without deleting the already-staged file when installing.
        if let Some(cancel) = self.update_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.update_session = self.update_session.wrapping_add(1);
        self.check_in_flight = false;
        self.update_downloading = false;
        if !should_install {
            self.available_release = None;
            self.staged_package_path = None;
            clear_staged_package(&self.root);
        }
        self.cancel_runtime_check();
        self.invalidate();

        let hwnd_raw = self.hwnd.0 as isize;
        let root = self.root.clone();
        let tb = Arc::clone(&self.taskbar);
        std::thread::spawn(move || {
            let res: Result<(), String> = (|| {
                if let Ok(mut guard) = tb.lock() {
                    if guard.is_active() {
                        guard.stop_blocking()?;
                    }
                }
                if should_install {
                    if let (Some(rel), Some(staged_path)) = (release.as_ref(), staged.as_ref()) {
                        install_downloaded(&root, rel, staged_path)?;
                    }
                }
                Ok(())
            })();
            let outcome = match res {
                Ok(()) => ExitOutcome::Success,
                Err(e) => ExitOutcome::Failed(e),
            };
            let boxed = Box::into_raw(Box::new(outcome));
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut c_void)),
                    WM_EXIT_DONE,
                    WPARAM(0),
                    LPARAM(boxed as isize),
                );
            }
        });
    }

    fn handle_exit_done(&mut self, outcome: ExitOutcome) {
        match outcome {
            ExitOutcome::Success => {
                if let Some(show) = self.tray.set_visible(false) {
                    self.pending_ops
                        .push(PendingWinOp::TrayVisible(self.hwnd, self.tray.icon(), show));
                }
                RESTART_FLAG.with(|f| *f.borrow_mut() = self.restart_after_exit);
                self.pending_ops.push(PendingWinOp::DestroyWindow(self.hwnd));
            }
            ExitOutcome::Failed(err) => {
                self.quitting = false;
                self.restart_after_exit = false;
                let active = self.taskbar_active();
                self.enabled_checked = active;
                self.update_tray_visibility();
                self.start_schedule_timer();
                if active {
                    unsafe {
                        SetTimer(Some(self.hwnd), TIMER_MONITOR, 1000, None);
                    }
                }
                self.status_title = "退出未完成".to_string();
                self.status_hint = err.clone();
                self.status_tone = StatusTone::Error;
                self.update_state = err;
                self.show_window();
            }
        }
    }

    fn set_theme_mode(&mut self, mode: ThemeMode) {
        if self.quitting || self.prefs.theme == mode {
            return;
        }
        let mut next = self.prefs.clone();
        next.theme = mode;
        if let Err(err) = next.save_to(&self.root) {
            self.save_state = err;
            self.invalidate();
            return;
        }
        self.prefs = next;
        self.theme = Theme::resolve(mode);
        self.theme.apply_window_chrome(self.hwnd);
        self.invalidate();
    }

    fn activate_control(&mut self, id: ControlId) {
        if self.quitting {
            return;
        }
        match id {
            ControlId::MotionTab => self.switch_page(Page::Motion),
            ControlId::UpdatesTab => self.switch_page(Page::Updates),
            ControlId::TitlebarUpgrade => self.handle_titlebar_upgrade_click(),
            ControlId::UpdateDialogConfirm => self.confirm_update_dialog(),
            ControlId::UpdateDialogCancel | ControlId::UpdateDialogClose => {
                self.close_update_dialog()
            }
            ControlId::Exit => self.begin_exit(false),
            ControlId::Enabled => self.toggle_taskbar(),
            ControlId::PresetFast | ControlId::PresetBalanced | ControlId::PresetSmooth => {
                self.apply_motion_preset(id)
            }
            ControlId::Reset => self.reset_motion_defaults(),
            ControlId::Fullscreen => self.toggle_fullscreen(),
            ControlId::ThemeSystem => self.set_theme_mode(ThemeMode::System),
            ControlId::ThemeLight => self.set_theme_mode(ThemeMode::Light),
            ControlId::ThemeDark => self.set_theme_mode(ThemeMode::Dark),
            ControlId::Check => self.start_update_check(false),
            ControlId::Install => self.start_update_check(true),
            ControlId::Automatic => self.toggle_automatic(),
            ControlId::Releases => self.open_releases_page(),
            ControlId::RuntimeCheck => self.start_runtime_check(),
            ControlId::RuntimeInstall => self.start_runtime_install(),
            _ => {}
        }
    }

    fn handle_uia_action(&mut self, action: UiaAction) {
        match action {
            UiaAction::Invoke(id) => self.activate_control(id),
            UiaAction::Toggle(id) => self.activate_control(id),
            UiaAction::SelectTab(id) => self.activate_control(id),
            UiaAction::SetSlider(id, val) => {
                self.focused = Some(id);
                self.set_slider_value(id, val, true);
            }
            UiaAction::Focus(id) => {
                self.focused = Some(id);
                self.invalidate();
            }
        }
    }

    fn handle_key_down(&mut self, vk: u16) {
        if self.quitting {
            return;
        }
        if self.update_dialog_open && vk == VK_ESCAPE.0 {
            self.close_update_dialog();
            return;
        }
        if vk == VK_TAB.0 {
            let order = self.layout.focus_order();
            if order.is_empty() {
                return;
            }
            let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
            let next = match self.focused.and_then(|f| order.iter().position(|&c| c == f)) {
                Some(idx) if shift => order[(idx + order.len() - 1) % order.len()],
                Some(idx) => order[(idx + 1) % order.len()],
                None if shift => *order.last().unwrap(),
                None => order[0],
            };
            self.focused = Some(next);
            self.invalidate();
            return;
        }
        let Some(focused) = self.focused else {
            return;
        };
        if vk == VK_SPACE.0 || vk == VK_RETURN.0 {
            self.activate_control(focused);
            return;
        }
        if let Some(spec) = focused.slider_spec() {
            let cur = focused.slider_value(&self.prefs).unwrap_or(spec.min);
            let next = if vk == VK_LEFT.0 || vk == VK_DOWN.0 {
                Some(cur - spec.small_step)
            } else if vk == VK_RIGHT.0 || vk == VK_UP.0 {
                Some(cur + spec.small_step)
            } else if vk == VK_PRIOR.0 {
                Some(cur + spec.large_step)
            } else if vk == VK_NEXT.0 {
                Some(cur - spec.large_step)
            } else if vk == VK_HOME.0 {
                Some(spec.min)
            } else if vk == VK_END.0 {
                Some(spec.max)
            } else {
                None
            };
            if let Some(val) = next {
                self.set_slider_value(focused, val, false);
            }
        }
    }

    fn activate_titlebar_button(&mut self, btn: TitleBarButton) {
        match btn {
            TitleBarButton::Minimize => {
                self.pending_ops.push(PendingWinOp::MinimizeWindow(self.hwnd));
            }
            TitleBarButton::Close => {
                if self.quitting {
                    return;
                }
                if self.is_busy() || self.taskbar_active() {
                    self.hide_window();
                } else {
                    self.begin_exit(false);
                }
            }
        }
    }

    fn paint(&mut self, hdc: HDC) {
        if !self.window_visible {
            return;
        }
        let enabled_interactive = self.enabled_interactive();
        let motion_locked = self.is_busy();
        let runtime_check_enabled = self.runtime_check_enabled();
        let runtime_install_enabled = self.runtime_install_enabled();
        let taskbar_active = self.taskbar_active();
        let titlebar_upgrade_state = self.titlebar_upgrade_state();
        if self.renderer.is_none() {
            self.renderer = Renderer::new().ok();
        }
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        if self.update_dialog_open {
            self.update_dialog_max_scroll = renderer.measure_update_dialog_max_scroll(
                self.layout.update_dialog_body_rect,
                &self.update_dialog_notes,
            );
            self.update_dialog_scroll_y = self
                .update_dialog_scroll_y
                .clamp(0.0, self.update_dialog_max_scroll);
        }
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let pw = (rc.right - rc.left).max(1) as u32;
        let ph = (rc.bottom - rc.top).max(1) as u32;
        let update_dialog_tag = self
            .available_release
            .as_ref()
            .map(|r| r.tag_name.as_str())
            .unwrap_or("");
        let state = RenderState {
            theme: self.theme,
            layout: &self.layout,
            prefs: &self.prefs,
            status_title: &self.status_title,
            status_hint: &self.status_hint,
            status_tone: self.status_tone,
            busy_progress: self.busy_progress,
            save_state: &self.save_state,
            update_state: &self.update_state,
            runtime_version: &self.runtime_version_label,
            runtime_state: &self.runtime_state,
            taskbar_active,
            has_update_badge: self.available_release.is_some() || self.available_runtime.is_some(),
            titlebar_upgrade_state,
            update_dialog_tag,
            update_dialog_notes: &self.update_dialog_notes,
            update_dialog_scroll_y: self.update_dialog_scroll_y,
            update_dialog_max_scroll: self.update_dialog_max_scroll,
            enabled_interactive,
            motion_locked,
            check_enabled: !self.check_in_flight && !self.update_downloading,
            runtime_check_enabled,
            runtime_install_enabled,
            window_disabled: self.quitting,
            hovered: self.hovered,
            pressed: self.pressed,
            hovered_title_btn: self.hovered_title_btn,
            pressed_title_btn: self.pressed_title_btn,
            focused: self.focused,
            dragging_slider: self.dragging_slider,
            anim_enabled: self.anim_enabled,
            anim_fullscreen: self.anim_fullscreen,
            anim_automatic: self.anim_automatic,
            pulse_phase: self.pulse_phase,
            preview_demo_ms: self.preview_demo_ms,
        };
        renderer.paint(hdc, pw, ph, self.dpi, &state);
    }
}

fn post_taskbar_event(hwnd_raw: isize, ev: TaskbarEvent) {
    let boxed = Box::into_raw(Box::new(ev));
    unsafe {
        let _ = PostMessageW(
            Some(HWND(hwnd_raw as *mut c_void)),
            WM_TASKBAR_EVENT,
            WPARAM(0),
            LPARAM(boxed as isize),
        );
    }
}

fn dip_point(lp: LPARAM, dpi: f32) -> (f32, f32) {
    let x = (lp.0 & 0xFFFF) as i16 as f32;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
    let scale = (dpi / 96.0).max(0.5);
    (x / scale, y / scale)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_GETOBJECT && lparam.0 as i32 == UiaRootObjectId {
        if let Some(snap) = UIA_SNAPSHOT.get() {
            return handle_get_object(hwnd, wparam, lparam, Arc::clone(snap));
        }
    }

    // Lock-free check for TaskbarCreated dynamic message (never borrows APP)
    let tc_msg = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
    if msg != 0 && msg == tc_msg {
        with_app(|app| {
            if app.tray.should_restore_on_taskbar_created() {
                app.pending_ops
                    .push(PendingWinOp::TrayVisible(app.hwnd, app.tray.icon(), true));
            }
        });
        return LRESULT(0);
    }

    match msg {
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let hit = with_app(|app| {
                let scale = (app.dpi / 96.0).max(0.5);
                let dx = pt.x as f32 / scale;
                let dy = pt.y as f32 / scale;
                let w = app.layout.width;
                let h = app.layout.height;

                let edge = 6.0f32;
                let left = dx < edge;
                let right = dx >= w - edge;
                let top = dy < edge;
                let bottom = dy >= h - edge;
                if top && left {
                    return HTTOPLEFT as isize;
                }
                if top && right {
                    return HTTOPRIGHT as isize;
                }
                if bottom && left {
                    return HTBOTTOMLEFT as isize;
                }
                if bottom && right {
                    return HTBOTTOMRIGHT as isize;
                }
                if top {
                    return HTTOP as isize;
                }
                if bottom {
                    return HTBOTTOM as isize;
                }
                if left {
                    return HTLEFT as isize;
                }
                if right {
                    return HTRIGHT as isize;
                }

                if app.layout.is_titlebar_drag_area(dx, dy) {
                    return HTCAPTION as isize;
                }
                HTCLIENT as isize
            });
            if let Some(code) = hit {
                return LRESULT(code);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            with_app(|app| app.paint(hdc));
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_SIZE => {
            let pw = (lparam.0 & 0xFFFF) as u32;
            let ph = ((lparam.0 >> 16) & 0xFFFF) as u32;
            with_app(|app| {
                if let Some(r) = app.renderer.as_mut() {
                    r.resize(pw, ph, app.dpi);
                }
                app.recompute_layout();
                app.invalidate();
            });
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let dpi = CURRENT_DPI.load(Ordering::Relaxed).max(96) as f32;
            let scale = dpi / 96.0;
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize.x = (MIN_WINDOW_WIDTH * scale).round() as i32;
            mmi.ptMinTrackSize.y = (MIN_WINDOW_HEIGHT * scale).round() as i32;
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as f32;
            let suggested = *(lparam.0 as *const RECT);
            with_app(|app| {
                if new_dpi > 0.0 {
                    app.dpi = new_dpi;
                    CURRENT_DPI.store(new_dpi.round() as u32, Ordering::Relaxed);
                }
                app.pending_ops
                    .push(PendingWinOp::SetWindowPos(hwnd, suggested));
                app.recompute_layout();
                app.invalidate();
            });
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            with_app(|app| {
                if app.prefs.theme == ThemeMode::System {
                    let next = Theme::detect_system();
                    if next.dark != app.theme.dark {
                        app.theme = next;
                        app.theme.apply_window_chrome(app.hwnd);
                        app.invalidate();
                    }
                }
            });
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let hit_client = (lparam.0 & 0xFFFF) as u32 == HTCLIENT;
            if hit_client {
                let hand = with_app(|a| {
                    a.dragging_slider.is_some()
                        || a.hovered_title_btn.is_some()
                        || a.hovered.is_some_and(|id| {
                            !a.quitting
                                && a.uia_snapshot
                                    .read()
                                    .is_ok_and(|s| s.is_control_enabled(id))
                        })
                })
                .unwrap_or(false);
                let cursor = LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW });
                if let Ok(cur) = cursor {
                    SetCursor(Some(cur));
                    return LRESULT(1);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEMOVE => {
            with_app(|app| {
                if !app.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    app.tracking_mouse = true;
                }
                let (dx, dy) = dip_point(lparam, app.dpi);
                if let Some(sid) = app.dragging_slider {
                    if let Some(val) = app.layout.slider_value_from_x(sid, dx) {
                        app.set_slider_value(sid, val, false);
                    }
                    return;
                }
                let next_title = app.layout.hit_test_titlebar_button(dx, dy);
                let next_hover = if next_title.is_some() {
                    None
                } else {
                    app.layout.hit_test_interactive(dx, dy)
                };
                if next_title != app.hovered_title_btn || next_hover != app.hovered {
                    app.hovered_title_btn = next_title;
                    app.hovered = next_hover;
                    app.invalidate();
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_app(|app| {
                app.tracking_mouse = false;
                if app.hovered.is_some() || app.hovered_title_btn.is_some() {
                    app.hovered = None;
                    app.hovered_title_btn = None;
                    app.invalidate();
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            with_app(|app| {
                let (dx, dy) = dip_point(lparam, app.dpi);
                if app.update_dialog_open && !app.layout.update_dialog_rect.contains(dx, dy) {
                    app.close_update_dialog();
                    return;
                }
                if let Some(tbtn) = app.layout.hit_test_titlebar_button(dx, dy) {
                    app.pressed_title_btn = Some(tbtn);
                    app.pending_ops.push(PendingWinOp::SetCapture(hwnd));
                    app.invalidate();
                    return;
                }
                if app.quitting {
                    return;
                }
                let hit = app.layout.hit_test_interactive(dx, dy);
                app.focused = hit;
                if let Some(id) = hit {
                    let enabled = app
                        .uia_snapshot
                        .read()
                        .is_ok_and(|s| s.is_control_enabled(id));
                    if !enabled {
                        return;
                    }
                    if id.slider_spec().is_some() {
                        app.dragging_slider = Some(id);
                        app.pending_ops.push(PendingWinOp::SetCapture(hwnd));
                        if let Some(val) = app.layout.slider_value_from_x(id, dx) {
                            app.set_slider_value(id, val, false);
                        }
                    } else {
                        app.pressed = Some(id);
                        app.pending_ops.push(PendingWinOp::SetCapture(hwnd));
                    }
                }
                app.invalidate();
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            with_app(|app| {
                app.pending_ops.push(PendingWinOp::ReleaseCapture);
                if let Some(tbtn) = app.pressed_title_btn.take() {
                    let (dx, dy) = dip_point(lparam, app.dpi);
                    if app.layout.hit_test_titlebar_button(dx, dy) == Some(tbtn) {
                        app.activate_titlebar_button(tbtn);
                    }
                    app.invalidate();
                    return;
                }
                if app.dragging_slider.take().is_some() {
                    app.invalidate();
                    return;
                }
                if let Some(pressed) = app.pressed.take() {
                    let (dx, dy) = dip_point(lparam, app.dpi);
                    if app.layout.hit_test_interactive(dx, dy) == Some(pressed) {
                        app.activate_control(pressed);
                    } else {
                        app.invalidate();
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            with_app(|app| {
                if app.update_dialog_open {
                    if app.update_dialog_max_scroll > 0.0 {
                        app.update_dialog_scroll_y = (app.update_dialog_scroll_y
                            - (delta / 120.0) * 36.0)
                            .clamp(0.0, app.update_dialog_max_scroll);
                        app.invalidate();
                    }
                    return;
                }
                if app.layout.max_scroll > 0.0 {
                    app.scroll_y = (app.scroll_y - (delta / 120.0) * 42.0)
                        .clamp(0.0, app.layout.max_scroll);
                    app.recompute_layout();
                    app.invalidate();
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            with_app(|app| app.handle_key_down(vk));
            LRESULT(0)
        }
        WM_TIMER => {
            with_app(|app| match wparam.0 {
                TIMER_MONITOR => app.monitor_tick(),
                TIMER_SAVE => {
                    app.save_motion_now();
                }
                TIMER_SCHEDULE => app.start_background_update_check(),
                TIMER_ANIM => app.step_animations(),
                TIMER_TRIM_MEMORY => {
                    let _ = KillTimer(Some(app.hwnd), TIMER_TRIM_MEMORY);
                    if !app.window_visible {
                        app.renderer = None;
                        app.pending_ops.push(PendingWinOp::TrimMemory);
                    }
                }
                _ => {}
            });
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            let event = (lparam.0 & 0xFFFF) as u32;
            if event == WM_LBUTTONUP || event == 0x0400 /* NIN_SELECT */ {
                with_app(|app| app.show_window());
            } else if event == windows::Win32::UI::WindowsAndMessaging::WM_RBUTTONUP
                || event == windows::Win32::UI::WindowsAndMessaging::WM_CONTEXTMENU
            {
                // Run the modal tray menu strictly outside any APP borrow so nested messages work.
                TrayIcon::show_context_menu_for(hwnd);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = wparam.0 & 0xFFFF;
            with_app(|app| {
                if cmd == CMD_TRAY_SHOW {
                    app.show_window();
                } else if cmd == CMD_TRAY_EXIT {
                    app.begin_exit(false);
                }
            });
            LRESULT(0)
        }
        WM_SHOW_SIGNAL => {
            with_app(|app| app.show_window());
            LRESULT(0)
        }
        WM_UIA_ACTION => {
            let raw = lparam.0 as *mut UiaAction;
            if !raw.is_null() {
                let action = *Box::from_raw(raw);
                with_app(|app| app.handle_uia_action(action));
            }
            LRESULT(0)
        }
        WM_TASKBAR_EVENT => {
            let raw = lparam.0 as *mut TaskbarEvent;
            if !raw.is_null() {
                let ev = *Box::from_raw(raw);
                with_app(|app| app.handle_taskbar_event(ev));
            }
            LRESULT(0)
        }
        WM_UPDATE_EVENT => {
            let raw = lparam.0 as *mut UpdateEvent;
            if !raw.is_null() {
                let ev = *Box::from_raw(raw);
                with_app(|app| app.handle_update_event(ev));
            }
            LRESULT(0)
        }
        WM_RUNTIME_EVENT => {
            let raw = lparam.0 as *mut RuntimeEvent;
            if !raw.is_null() {
                let ev = *Box::from_raw(raw);
                with_app(|app| app.handle_runtime_event(ev));
            }
            LRESULT(0)
        }
        WM_EXIT_DONE => {
            let raw = lparam.0 as *mut ExitOutcome;
            if !raw.is_null() {
                let outcome = *Box::from_raw(raw);
                with_app(|app| app.handle_exit_done(outcome));
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            with_app(|app| {
                if app.quitting {
                    return;
                }
                if app.is_busy() || app.taskbar_active() {
                    app.hide_window();
                } else {
                    app.begin_exit(false);
                }
            });
            LRESULT(0)
        }
        WM_QUERYENDSESSION => {
            with_app(|app| {
                if let Ok(mut tb) = app.taskbar.lock() {
                    tb.restore_auto_hide();
                }
            });
            LRESULT(1)
        }
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                with_app(|app| {
                    if let Ok(mut tb) = app.taskbar.lock() {
                        tb.restore_auto_hide();
                    }
                });
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
