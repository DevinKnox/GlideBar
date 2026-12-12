//! Native Win32 system tray icon (`Shell_NotifyIconW`) with context menu and
//! `TaskbarCreated` Explorer-restart recovery.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION,
    NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, RegisterWindowMessageW,
    SetForegroundWindow, TrackPopupMenuEx, HICON, MF_STRING, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RIGHTBUTTON, WM_APP,
};

pub const WM_TRAY_ICON: u32 = WM_APP + 10;
pub const CMD_TRAY_SHOW: usize = 4001;
pub const CMD_TRAY_EXIT: usize = 4002;
const TRAY_UID: u32 = 1;

pub struct TrayIcon {
    hwnd: HWND,
    icon: HICON,
    visible: bool,
    taskbar_created_msg: u32,
}

impl TrayIcon {
    pub fn new(hwnd: HWND, icon: HICON) -> Self {
        let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        Self {
            hwnd,
            icon,
            visible: false,
            taskbar_created_msg,
        }
    }

    pub fn taskbar_created_message(&self) -> u32 {
        self.taskbar_created_msg
    }

    /// Updates desired tray visibility and returns `Some(show)` when the OS
    /// tray icon needs to be added or removed outside any `APP` borrow.
    pub fn set_visible(&mut self, show: bool) -> Option<bool> {
        if self.visible == show {
            return None;
        }
        self.visible = show;
        Some(show)
    }

    pub fn icon(&self) -> HICON {
        self.icon
    }

    /// Returns `true` if the tray icon should be re-added after Explorer restarts.
    pub fn should_restore_on_taskbar_created(&self) -> bool {
        self.visible
    }

    fn build_data(hwnd: HWND, icon: HICON) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_UID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_ICON,
            hIcon: icon,
            ..Default::default()
        };
        let tip = "GlideBar · 任务栏设置";
        for (dst, src) in data.szTip.iter_mut().zip(tip.encode_utf16()) {
            *dst = src;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        data
    }

    pub fn apply_os_visible(hwnd: HWND, icon: HICON, show: bool) {
        let data = Self::build_data(hwnd, icon);
        unsafe {
            if show {
                let _ = Shell_NotifyIconW(NIM_ADD, &data);
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
            } else {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            }
        }
    }

    /// Displays the native tray context menu at the cursor position without holding any app lock.
    pub fn show_context_menu_for(hwnd: HWND) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let _ = AppendMenuW(menu, MF_STRING, CMD_TRAY_SHOW, PCWSTR(w!("打开设置").as_ptr()));
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_TRAY_EXIT,
                PCWSTR(w!("退出 GlideBar").as_ptr()),
            );
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(hwnd);
            let _ = TrackPopupMenuEx(
                menu,
                (TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN).0,
                pt.x,
                pt.y,
                hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.visible {
            Self::apply_os_visible(self.hwnd, self.icon, false);
            self.visible = false;
        }
    }
}
