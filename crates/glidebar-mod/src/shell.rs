//! Windows 11 Explorer (`taskbar.dll`) symbol resolution, interface binding,
//! and window classification helpers.

use crate::windhawk::{wh_disasm, wh_hook_symbols, wh_log, WhSymbolHook, WhSymbolString};
use crate::xaml::XamlUiElement;
use glidebar_core::state::{Rect, WindowKind};
use std::ffi::c_void;
use std::ptr;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LRESULT, POINT, RECT, WPARAM, LPARAM};
use windows::Win32::Graphics::Gdi::{HMONITOR, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetPropW, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsZoomed, GA_ROOTOWNER,
};

pub type WndProcFn =
    unsafe extern "system" fn(*mut c_void, HWND, u32, WPARAM, LPARAM, *mut bool) -> LRESULT;
pub type SlideFn =
    unsafe extern "system" fn(*mut c_void, HWND, *const RECT, HMONITOR, bool, bool);
pub type UnhideFn = unsafe extern "system" fn(*mut c_void, i32, i32);
pub type HideFn = unsafe extern "system" fn(*mut c_void);
pub type HostFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> *mut c_void;
pub type ReleaseFn = unsafe extern "system" fn(*mut c_void);

const ELEMENT_OFFSET: usize = 0x10;

/// Resolved `taskbar.dll` symbols and original function trampolines.
pub struct ShellSymbols {
    pub tray_interface: *mut c_void,
    pub site_interface: *mut c_void,
    pub frame_height: *mut c_void,
    pub get_host: *mut c_void,
    pub release_host: *mut c_void,
    pub unhide: *mut c_void,
    pub native_wnd_proc: *mut c_void,
    pub native_hide: *mut c_void,
    pub native_slide: *mut c_void,
}

pub static mut SYMBOLS: ShellSymbols = ShellSymbols {
    tray_interface: ptr::null_mut(),
    site_interface: ptr::null_mut(),
    frame_height: ptr::null_mut(),
    get_host: ptr::null_mut(),
    release_host: ptr::null_mut(),
    unhide: ptr::null_mut(),
    native_wnd_proc: ptr::null_mut(),
    native_hide: ptr::null_mut(),
    native_slide: ptr::null_mut(),
};

/// Resolves all required `taskbar.dll` symbols, installs the 3 `TrayUI` hooks,
/// and validates the known `TaskbarHost::FrameHeight` instruction layout.
pub unsafe fn resolve_shell(
    on_message: WndProcFn,
    on_hide: HideFn,
    on_slide: SlideFn,
) -> Result<(), glidebar_core::state::ModInitError> {
    use glidebar_core::state::ModInitError;
    let Ok(module) = LoadLibraryExW(w!("taskbar.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else {
        wh_log("无法加载 taskbar.dll");
        return Err(ModInitError::TaskbarDllLoadFailed);
    };

    let sym_names: [&str; 9] = [
        "const TrayUI::`vftable'{for `ITrayComponentHost'}",
        "const CTaskBand::`vftable'{for `ITaskListWndSite'}",
        "public: virtual class std::shared_ptr<class TaskbarHost> __cdecl CTaskBand::GetTaskbarHost(void)const ",
        "public: void __cdecl std::_Ref_count_base::_Decref(void)",
        "public: int __cdecl TaskbarHost::FrameHeight(void)const ",
        "public: virtual void __cdecl TrayUI::Unhide(enum TrayCommon::TrayUnhideFlags,enum TrayCommon::UnhideRequest)",
        "public: virtual __int64 __cdecl TrayUI::WndProc(struct HWND__ *,unsigned int,unsigned __int64,__int64,bool *)",
        "public: void __cdecl TrayUI::_Hide(void)",
        "public: virtual void __cdecl TrayUI::SlideWindow(struct HWND__ *,struct tagRECT const *,struct HMONITOR__ *,bool,bool)",
    ];

    let wide_bufs: Vec<Vec<u16>> = sym_names
        .iter()
        .map(|s| s.encode_utf16().chain(Some(0)).collect())
        .collect();
    let sym_structs: Vec<WhSymbolString> = wide_bufs
        .iter()
        .map(|w| WhSymbolString {
            string: w.as_ptr(),
            length: w.len() - 1,
        })
        .collect();

    let hooks = [
        WhSymbolHook {
            symbols: &sym_structs[0],
            symbols_count: 1,
            p_original_function: ptr::addr_of_mut!(SYMBOLS.tray_interface),
            hook_function: ptr::null_mut(),
            optional: false,
        },
        WhSymbolHook {
            symbols: &sym_structs[1],
            symbols_count: 1,
            p_original_function: ptr::addr_of_mut!(SYMBOLS.site_interface),
            hook_function: ptr::null_mut(),
            optional: false,
        },
        WhSymbolHook {
            symbols: &sym_structs[2],
            symbols_count: 1,
            p_original_function: ptr::addr_of_mut!(SYMBOLS.get_host),
            hook_function: ptr::null_mut(),
            optional: false,
        },
        WhSymbolHook {
            symbols: &sym_structs[3],
            symbols_count: 1,
            p_original_function: ptr::addr_of_mut!(SYMBOLS.release_host),
            hook_function: ptr::null_mut(),
            optional: false,
        },
        WhSymbolHook {
            symbols: &sym_structs[4],
            symbols_count: 1,
            p_original_function: ptr::addr_of_mut!(SYMBOLS.frame_height),
            hook_function: ptr::null_mut(),
            optional: false,
        },
        WhSymbolHook {
            symbols: &sym_structs[5],
            symbols_count: 1,
            p_original_function: ptr::addr_of_mut!(SYMBOLS.unhide),
            hook_function: ptr::null_mut(),
            optional: false,
        },
        WhSymbolHook {
            symbols: &sym_structs[6],
            symbols_count: 1,
            p_original_function: ptr::addr_of_mut!(SYMBOLS.native_wnd_proc),
            hook_function: on_message as *mut c_void,
            optional: false,
        },
        WhSymbolHook {
            symbols: &sym_structs[7],
            symbols_count: 1,
            p_original_function: ptr::addr_of_mut!(SYMBOLS.native_hide),
            hook_function: on_hide as *mut c_void,
            optional: false,
        },
        WhSymbolHook {
            symbols: &sym_structs[8],
            symbols_count: 1,
            p_original_function: ptr::addr_of_mut!(SYMBOLS.native_slide),
            hook_function: on_slide as *mut c_void,
            optional: false,
        },
    ];

    if !wh_hook_symbols(module, &hooks) {
        wh_log("无法找到任务栏接口");
        return Err(ModInitError::SymbolResolveFailed);
    }

    // Only accept the verified x64 TaskbarHost::FrameHeight layout (element at offset 0x10).
    let fh = SYMBOLS.frame_height;
    let Some(first) = wh_disasm(fh) else {
        return Err(ModInitError::TaskbarLayoutChanged);
    };
    let Some(second) = wh_disasm((fh as *mut u8).add(first.length) as *mut c_void) else {
        return Err(ModInitError::TaskbarLayoutChanged);
    };
    wh_log(&format!(
        "FrameHeight: {} / {}",
        first.as_str(),
        second.as_str()
    ));
    if second.as_str() == "add rcx, 0x10" {
        Ok(())
    } else {
        Err(ModInitError::TaskbarLayoutChanged)
    }
}

/// Scans the first 20 vtable slots of `object` for a matching COM/C++ vtable pointer.
pub unsafe fn find_interface(object: *mut c_void, table: *mut c_void) -> *mut c_void {
    if object.is_null() || table.is_null() {
        return ptr::null_mut();
    }
    let slots = object as *mut *mut c_void;
    for i in 0..20 {
        if *slots.add(i) == table {
            return slots.add(i) as *mut c_void;
        }
    }
    ptr::null_mut()
}

/// RAII guard for the `std::shared_ptr<TaskbarHost>` returned by `taskbar.dll`,
/// guaranteeing its reference count is returned to `taskbar.dll`'s `_Decref`.
struct TaskbarHostGuard {
    parts: [*mut c_void; 2],
}

impl Drop for TaskbarHostGuard {
    fn drop(&mut self) {
        if !self.parts[1].is_null() {
            unsafe {
                if !SYMBOLS.release_host.is_null() {
                    let decref: ReleaseFn = std::mem::transmute(SYMBOLS.release_host);
                    decref(self.parts[1]);
                }
            }
        }
    }
}

/// Retrieves the taskbar's root XAML `UIElement` via `CTaskBand::GetTaskbarHost`.
pub unsafe fn taskbar_content(bar: HWND) -> Option<XamlUiElement> {
    let prop = GetPropW(bar, w!("TaskbandHWND"));
    if prop.is_invalid() {
        return None;
    }
    let band = HWND(prop.0);
    let obj = GetWindowLongPtrW(band, windows::Win32::UI::WindowsAndMessaging::WINDOW_LONG_PTR_INDEX(0))
        as *mut c_void;
    let site = find_interface(obj, SYMBOLS.site_interface);
    if site.is_null() || SYMBOLS.get_host.is_null() {
        return None;
    }
    let mut host = TaskbarHostGuard {
        parts: [ptr::null_mut(); 2],
    };
    let get_host: HostFn = std::mem::transmute(SYMBOLS.get_host);
    get_host(site, host.parts.as_mut_ptr());
    if host.parts[0].is_null() {
        return None;
    }
    let source = *((host.parts[0] as *const u8).add(ELEMENT_OFFSET) as *const *mut c_void);
    if source.is_null() {
        return None;
    }
    XamlUiElement::from_framework_element_raw(source)
}

pub unsafe fn call_unhide(host: *mut c_void, flags: i32, request: i32) {
    if !SYMBOLS.unhide.is_null() && !host.is_null() {
        let f: UnhideFn = std::mem::transmute(SYMBOLS.unhide);
        f(host, flags, request);
    }
}

pub unsafe fn call_native_wnd_proc(
    self_ptr: *mut c_void,
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    handled: *mut bool,
) -> LRESULT {
    let f: WndProcFn = std::mem::transmute(SYMBOLS.native_wnd_proc);
    f(self_ptr, hwnd, msg, wp, lp, handled)
}

pub unsafe fn call_native_hide(self_ptr: *mut c_void) {
    let f: HideFn = std::mem::transmute(SYMBOLS.native_hide);
    f(self_ptr);
}

pub unsafe fn call_native_slide(
    self_ptr: *mut c_void,
    hwnd: HWND,
    dest: *const RECT,
    monitor: HMONITOR,
    show: bool,
    animate: bool,
) {
    let f: SlideFn = std::mem::transmute(SYMBOLS.native_slide);
    f(self_ptr, hwnd, dest, monitor, show, animate);
}

pub fn class_is(hwnd: HWND, expected: &str) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    let mut buf = [0u16; 96];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    if len == 0 {
        return false;
    }
    let expected_units = expected.encode_utf16();
    buf[..len].iter().copied().eq(expected_units)
}

pub fn is_desktop(hwnd: HWND) -> bool {
    class_is(hwnd, "Progman") || class_is(hwnd, "WorkerW")
}

pub fn is_task_switcher(hwnd: HWND) -> bool {
    class_is(hwnd, "XamlExplorerHostIslandWindow")
        || class_is(hwnd, "MultitaskingViewFrame")
        || class_is(hwnd, "TaskSwitcherWnd")
        || class_is(hwnd, "TaskSwitcherOverlayWnd")
}

pub fn is_panel(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    if class_is(hwnd, "Windows.UI.Core.CoreWindow") {
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 {
            return false;
        }
        let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            return false;
        };
        let mut buf = [0u16; 260];
        let mut len = buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_FORMAT(0),
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok()
        };
        let _ = unsafe { CloseHandle(process) };
        if !ok {
            return false;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        return path.ends_with("\\ShellExperienceHost.exe")
            || path.ends_with("\\SearchHost.exe")
            || path.ends_with("\\StartMenuExperienceHost.exe");
    }
    class_is(hwnd, "TaskListThumbnailWnd")
        || class_is(hwnd, "#32768")
        || class_is(hwnd, "TopLevelWindowForOverflowXamlIsland")
        || class_is(hwnd, "NotifyIconOverflowWindow")
        || class_is(hwnd, "ControlCenterWindow")
}

pub fn classify_window(hwnd: HWND, taskbar: HWND) -> WindowKind {
    if hwnd.is_invalid() {
        return WindowKind::None;
    }
    if hwnd == taskbar {
        return WindowKind::Taskbar;
    }
    if is_desktop(hwnd) {
        return WindowKind::Desktop;
    }
    if is_task_switcher(hwnd) {
        return WindowKind::TaskSwitcher;
    }
    if is_panel(hwnd) || unsafe { GetAncestor(hwnd, GA_ROOTOWNER) } == taskbar {
        return WindowKind::SystemPanel;
    }
    WindowKind::Application
}

pub fn window_rect(hwnd: HWND) -> Option<Rect> {
    if hwnd.is_invalid() {
        return None;
    }
    let mut r = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() {
        Some(Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        })
    } else {
        None
    }
}

pub fn covers_screen(hwnd: HWND, screen: Rect) -> bool {
    if hwnd.is_invalid() || unsafe { IsZoomed(hwnd) }.as_bool() || is_desktop(hwnd) {
        return false;
    }
    window_rect(hwnd).is_some_and(|r| r.covers(screen))
}

pub fn auto_hide_enabled() -> bool {
    let mut data = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) };
    (state & ABS_AUTOHIDE as usize) != 0
}

pub struct BarGeometry {
    pub screen: Rect,
    pub rect: Rect,
    pub height: i32,
    pub travel: f32,
}

/// Validates and reads the primary monitor and bottom taskbar geometry.
pub fn query_geometry(bar_hwnd: HWND) -> Option<BarGeometry> {
    let rect = window_rect(bar_hwnd)?;
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    let screen = Rect {
        left: info.rcMonitor.left,
        top: info.rcMonitor.top,
        right: info.rcMonitor.right,
        bottom: info.rcMonitor.bottom,
    };
    let height = rect.height();
    if height <= 0
        || height >= screen.height()
        || rect.left != screen.left
        || rect.right != screen.right
        || rect.bottom < screen.bottom
        || rect.top > screen.bottom
    {
        return None;
    }
    let dpi = unsafe { GetDpiForWindow(bar_hwnd) };
    if dpi == 0 {
        return None;
    }
    let travel = (height as f32) * 96.0 / (dpi as f32);
    Some(BarGeometry {
        screen,
        rect,
        height,
        travel,
    })
}

pub fn set_prop_usize(hwnd: HWND, name: PCWSTR, value: usize) {
    let _ = unsafe {
        windows::Win32::UI::WindowsAndMessaging::SetPropW(
            hwnd,
            name,
            Some(windows::Win32::Foundation::HANDLE(value as *mut c_void)),
        )
    };
}
