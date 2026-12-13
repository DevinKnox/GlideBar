//! Windows desktop `SysListView32` icon snapshot capture and restoration.
//!
//! Protects manual desktop icon layouts across Windows `ABM_SETSTATE` work-area
//! transitions (e.g. 4K 175% DPI toggling between 14 rows docked and 15 rows
//! auto-hidden), including Wallpaper Engine setups where `SHELLDLL_DefView` is
//! hosted under a top-level `WorkerW` instead of `Progman`.

use glidebar_core::desktop_icons::{bucket_key, plan_restore, DesktopIconStore, IconPoint, WorkAreaRect};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::core::{w, BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, UpdateWindow, MONITORINFO,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};
use windows::Win32::UI::Controls::{
    LVIF_TEXT, LVITEMW, LVM_GETEXTENDEDLISTVIEWSTYLE, LVM_GETITEMCOUNT, LVM_GETITEMPOSITION,
    LVM_GETITEMSPACING, LVM_GETITEMTEXTW, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMPOSITION32,
    LVS_AUTOARRANGE, LVS_EX_SNAPTOGRID,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GetClassNameW, GetWindowLongPtrW, GetWindowThreadProcessId,
    SendMessageTimeoutW, GWL_STYLE, SMTO_ABORTIFHUNG, WM_SETREDRAW,
};

const MAX_ICON_COUNT: usize = 4096;
const MAX_NAME_CHARS: usize = 512;
const SEND_TIMEOUT_MS: u32 = 1500;

/// Returns the primary display's current physical work area rectangle.
pub fn primary_work_area() -> Option<WorkAreaRect> {
    let hmon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    if hmon.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { !GetMonitorInfoW(hmon, &mut info).as_bool() } {
        return None;
    }
    Some(WorkAreaRect {
        left: info.rcWork.left,
        top: info.rcWork.top,
        right: info.rcWork.right,
        bottom: info.rcWork.bottom,
    })
}

/// Waits until the primary monitor's work area finishes transitioning after an
/// `ABM_SETSTATE` call and settles so Explorer completes any automatic icon
/// reflow before we restore saved coordinates.
///
/// Returns `false` if cancelled early via `cancel`.
pub fn wait_for_work_area_stable(
    initial: Option<WorkAreaRect>,
    cancel: Option<&AtomicBool>,
) -> bool {
    let start = Instant::now();
    let max_wait = Duration::from_millis(1200);
    let unchanged_fallback = Duration::from_millis(650);
    let settle_after_change = Duration::from_millis(280);

    let mut last_seen = initial.or_else(primary_work_area);
    let mut changed_at: Option<Instant> = None;

    while start.elapsed() < max_wait {
        if let Some(flag) = cancel {
            if flag.load(Ordering::Acquire) {
                return false;
            }
        }

        let current = primary_work_area();
        if current != last_seen {
            last_seen = current;
            changed_at = Some(Instant::now());
        } else if let Some(ts) = changed_at {
            if ts.elapsed() >= settle_after_change {
                return true;
            }
        } else if start.elapsed() >= unchanged_fallback {
            return true;
        }

        std::thread::sleep(Duration::from_millis(40));
    }
    true
}

/// Captures the current desktop icon layout into the `docked` snapshot for the
/// current resolution+DPI bucket and atomically writes `data/desktop_icons.json`.
///
/// Silently no-ops if desktop auto-arrange is enabled or `explorer.exe` cannot
/// be accessed.
pub fn save_docked_snapshot(root: &Path) {
    let Some((bucket, snapshot)) = capture_current_snapshot() else {
        return;
    };
    let mut store = DesktopIconStore::load(root);
    store.update_docked(&bucket, snapshot);
    let _ = store.save(root);
}

/// Captures the current desktop icon layout into the `autohide` snapshot for the
/// current resolution+DPI bucket and atomically writes `data/desktop_icons.json`.
pub fn save_autohide_snapshot(root: &Path) {
    let Some((bucket, snapshot)) = capture_current_snapshot() else {
        return;
    };
    let mut store = DesktopIconStore::load(root);
    store.update_autohide(&bucket, snapshot);
    let _ = store.save(root);
}

/// Restores the saved `autohide` layout (falling back to the just-captured
/// `docked` layout on first enable) after entering auto-hide mode.
pub fn restore_autohide_or_docked(root: &Path) {
    let Some(bucket) = current_bucket_key() else {
        return;
    };
    let store = DesktopIconStore::load(root);
    let Some(target) = store.target_for_autohide(&bucket) else {
        return;
    };
    restore_snapshot(target, false);
}

/// Restores the saved `docked` layout after leaving auto-hide mode (or recovering
/// from an unclean exit), clamping any extreme bottom-row icons into the docked
/// work area.
pub fn restore_docked_snapshot(root: &Path) {
    let Some(bucket) = current_bucket_key() else {
        return;
    };
    let store = DesktopIconStore::load(root);
    let Some(target) = store.target_for_docked(&bucket) else {
        return;
    };
    restore_snapshot(target, true);
}

fn current_bucket_key() -> Option<String> {
    let hmon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    if hmon.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { !GetMonitorInfoW(hmon, &mut info).as_bool() } {
        return None;
    }
    let width = info.rcMonitor.right - info.rcMonitor.left;
    let height = info.rcMonitor.bottom - info.rcMonitor.top;
    if width <= 0 || height <= 0 {
        return None;
    }
    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    let _ = unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
    Some(bucket_key(width, height, dpi_x))
}

/// Locates the desktop `SysListView32` by enumerating all top-level windows for
/// `Progman` or `WorkerW` hosting `SHELLDLL_DefView` (required for Wallpaper
/// Engine compatibility where `SHELLDLL_DefView` moves under `WorkerW`).
fn find_desktop_listview() -> Option<HWND> {
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let mut class_buf = [0u16; 64];
        let len = GetClassNameW(hwnd, &mut class_buf);
        if len <= 0 {
            return BOOL(1);
        }
        let class_name = String::from_utf16_lossy(&class_buf[..len as usize]);
        if class_name != "Progman" && class_name != "WorkerW" {
            return BOOL(1);
        }
        let Ok(def_view) = FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), None) else {
            return BOOL(1);
        };
        if def_view.is_invalid() {
            return BOOL(1);
        }
        let Ok(listview) = FindWindowExW(Some(def_view), None, w!("SysListView32"), None) else {
            return BOOL(1);
        };
        if listview.is_invalid() {
            return BOOL(1);
        }
        let out = lparam.0 as *mut isize;
        if !out.is_null() {
            *out = listview.0 as isize;
        }
        BOOL(0)
    }

    let mut found_raw: isize = 0;
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut found_raw as *mut isize as isize));
    }
    if found_raw == 0 {
        None
    } else {
        Some(HWND(found_raw as *mut c_void))
    }
}

fn is_auto_arrange_enabled(listview: HWND) -> bool {
    let style = unsafe { GetWindowLongPtrW(listview, GWL_STYLE) } as u32;
    (style & LVS_AUTOARRANGE) != 0
}

fn send_lv(listview: HWND, msg: u32, wp: usize, lp: isize) -> Option<usize> {
    let mut res: usize = 0;
    let ok = unsafe {
        SendMessageTimeoutW(
            listview,
            msg,
            WPARAM(wp),
            LPARAM(lp),
            SMTO_ABORTIFHUNG,
            SEND_TIMEOUT_MS,
            Some(&mut res),
        )
    };
    if ok.0 == 0 {
        None
    } else {
        Some(res)
    }
}

fn icon_cell_spacing(listview: HWND) -> (i32, i32) {
    if let Some(raw) = send_lv(listview, LVM_GETITEMSPACING, 0, 0) {
        let cx = (raw & 0xFFFF) as u16 as i32;
        let cy = ((raw >> 16) & 0xFFFF) as u16 as i32;
        if cx > 0 && cy > 0 {
            return (cx, cy);
        }
    }
    let hmon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    if !hmon.is_invalid() {
        let _ = unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
    }
    let fallback = ((75 * dpi_x.max(96)) / 96) as i32;
    (fallback, fallback)
}

/// RAII handle + remote buffer inside `explorer.exe` for safe cross-process
/// `SysListView32` messaging.
struct RemoteBuffer {
    process: HANDLE,
    ptr: *mut c_void,
}

impl RemoteBuffer {
    fn alloc_for_window(hwnd: HWND, size: usize) -> Option<Self> {
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 {
            return None;
        }
        let process = unsafe {
            OpenProcess(
                PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE,
                false,
                pid,
            )
            .ok()?
        };
        let ptr = unsafe {
            VirtualAllocEx(process, None, size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE)
        };
        if ptr.is_null() {
            unsafe {
                let _ = CloseHandle(process);
            }
            return None;
        }
        Some(Self { process, ptr })
    }

    fn write_bytes(&self, offset: usize, data: &[u8]) -> bool {
        let dst = (self.ptr as usize + offset) as *mut c_void;
        unsafe { WriteProcessMemory(self.process, dst, data.as_ptr() as *const c_void, data.len(), None).is_ok() }
    }

    fn read_bytes(&self, offset: usize, out: &mut [u8]) -> bool {
        let src = (self.ptr as usize + offset) as *const c_void;
        unsafe { ReadProcessMemory(self.process, src, out.as_mut_ptr() as *mut c_void, out.len(), None).is_ok() }
    }

    fn remote_addr(&self, offset: usize) -> usize {
        self.ptr as usize + offset
    }
}

impl Drop for RemoteBuffer {
    fn drop(&mut self) {
        unsafe {
            let _ = VirtualFreeEx(self.process, self.ptr, 0, MEM_RELEASE);
            let _ = CloseHandle(self.process);
        }
    }
}

struct CapturedItem {
    index: usize,
    name: String,
    pos: IconPoint,
}

fn capture_listview_items(listview: HWND) -> Option<Vec<CapturedItem>> {
    let count = send_lv(listview, LVM_GETITEMCOUNT, 0, 0)?;
    if count == 0 || count > MAX_ICON_COUNT {
        return Some(Vec::new());
    }

    let lvitem_size = std::mem::size_of::<LVITEMW>();
    let text_offset = (lvitem_size + 15) & !15;
    let text_bytes = MAX_NAME_CHARS * std::mem::size_of::<u16>();
    let point_offset = (text_offset + text_bytes + 15) & !15;
    let total_size = point_offset + std::mem::size_of::<POINT>();

    let remote = RemoteBuffer::alloc_for_window(listview, total_size)?;
    let mut name_buf = vec![0u16; MAX_NAME_CHARS];
    let zero_u16 = [0u8; 2];
    let mut items = Vec::with_capacity(count);

    for idx in 0..count {
        let _ = remote.write_bytes(text_offset, &zero_u16);

        let item = LVITEMW {
            mask: LVIF_TEXT,
            iItem: idx as i32,
            iSubItem: 0,
            pszText: PWSTR(remote.remote_addr(text_offset) as *mut u16),
            cchTextMax: MAX_NAME_CHARS as i32,
            ..Default::default()
        };
        let item_bytes = unsafe {
            std::slice::from_raw_parts(&item as *const LVITEMW as *const u8, lvitem_size)
        };
        if !remote.write_bytes(0, item_bytes) {
            continue;
        }
        let Some(_) = send_lv(listview, LVM_GETITEMTEXTW, idx, remote.remote_addr(0) as isize)
        else {
            continue;
        };

        let raw_text_bytes = unsafe {
            std::slice::from_raw_parts_mut(name_buf.as_mut_ptr() as *mut u8, text_bytes)
        };
        if !remote.read_bytes(text_offset, raw_text_bytes) {
            continue;
        }
        let nul = name_buf.iter().position(|&c| c == 0).unwrap_or(name_buf.len());
        if nul == 0 {
            continue;
        }
        let name = String::from_utf16_lossy(&name_buf[..nul]);

        let Some(pos_ok) = send_lv(
            listview,
            LVM_GETITEMPOSITION,
            idx,
            remote.remote_addr(point_offset) as isize,
        ) else {
            continue;
        };
        if pos_ok == 0 {
            continue;
        }
        let mut pt = POINT::default();
        let pt_bytes = unsafe {
            std::slice::from_raw_parts_mut(
                &mut pt as *mut POINT as *mut u8,
                std::mem::size_of::<POINT>(),
            )
        };
        if !remote.read_bytes(point_offset, pt_bytes) {
            continue;
        }

        items.push(CapturedItem {
            index: idx,
            name,
            pos: IconPoint { x: pt.x, y: pt.y },
        });
    }
    Some(items)
}

fn capture_current_snapshot() -> Option<(String, BTreeMap<String, IconPoint>)> {
    let listview = find_desktop_listview()?;
    if is_auto_arrange_enabled(listview) {
        return None;
    }
    let bucket = current_bucket_key()?;
    let items = capture_listview_items(listview)?;
    if items.is_empty() {
        return None;
    }
    let mut map = BTreeMap::new();
    for item in items {
        map.entry(item.name).or_insert(item.pos);
    }
    Some((bucket, map))
}

/// RAII guard ensuring `LVS_EX_SNAPTOGRID` and `WM_SETREDRAW(TRUE)` + redraw
/// are always restored even if an intermediate write fails.
struct ListViewWriteGuard {
    listview: HWND,
    had_snap_to_grid: bool,
}

impl ListViewWriteGuard {
    fn enter(listview: HWND) -> Self {
        let _ = send_lv(listview, WM_SETREDRAW, 0, 0);
        let ex_style = send_lv(listview, LVM_GETEXTENDEDLISTVIEWSTYLE, 0, 0).unwrap_or(0) as u32;
        let had_snap_to_grid = (ex_style & LVS_EX_SNAPTOGRID) != 0;
        if had_snap_to_grid {
            let _ = send_lv(
                listview,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                LVS_EX_SNAPTOGRID as usize,
                0,
            );
        }
        Self {
            listview,
            had_snap_to_grid,
        }
    }
}

impl Drop for ListViewWriteGuard {
    fn drop(&mut self) {
        if self.had_snap_to_grid {
            let _ = send_lv(
                self.listview,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                LVS_EX_SNAPTOGRID as usize,
                LVS_EX_SNAPTOGRID as isize,
            );
        }
        let _ = send_lv(self.listview, WM_SETREDRAW, 1, 0);
        unsafe {
            let _ = InvalidateRect(Some(self.listview), None, true);
            let _ = UpdateWindow(self.listview);
        }
    }
}

fn restore_snapshot(target: &BTreeMap<String, IconPoint>, clamp_to_work_area: bool) {
    let Some(listview) = find_desktop_listview() else {
        return;
    };
    if is_auto_arrange_enabled(listview) {
        return;
    }
    let Some(current_items) = capture_listview_items(listview) else {
        return;
    };
    if current_items.is_empty() {
        return;
    }

    let current_names: Vec<(usize, String)> = current_items
        .iter()
        .map(|it| (it.index, it.name.clone()))
        .collect();
    let current_positions: BTreeMap<usize, IconPoint> = current_items
        .iter()
        .map(|it| (it.index, it.pos))
        .collect();

    let clamp_wa = if clamp_to_work_area {
        primary_work_area()
    } else {
        None
    };
    let cell = icon_cell_spacing(listview);
    let plan = plan_restore(target, &current_names, clamp_wa, cell);

    // Skip work if every matched icon is already at its target coordinate.
    let moves: Vec<(usize, IconPoint)> = plan
        .into_iter()
        .filter(|(idx, pt)| current_positions.get(idx).copied() != Some(*pt))
        .collect();
    if moves.is_empty() {
        return;
    }

    let Some(remote) = RemoteBuffer::alloc_for_window(listview, std::mem::size_of::<POINT>())
    else {
        return;
    };

    let _guard = ListViewWriteGuard::enter(listview);
    for (idx, pt) in moves {
        let win_pt = POINT { x: pt.x, y: pt.y };
        let pt_bytes = unsafe {
            std::slice::from_raw_parts(
                &win_pt as *const POINT as *const u8,
                std::mem::size_of::<POINT>(),
            )
        };
        if remote.write_bytes(0, pt_bytes) {
            let _ = send_lv(
                listview,
                LVM_SETITEMPOSITION32,
                idx,
                remote.remote_addr(0) as isize,
            );
        }
    }
}
