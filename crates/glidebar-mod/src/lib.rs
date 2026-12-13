//! GlideBar 1.1.0 — Pure-Rust Windows 11 Taskbar Windhawk Mod (`glidebar.dll`).
//!
//! Loaded exclusively into `explorer.exe` by Windhawk 1.7.3. Exports the exact
//! Windhawk mod lifecycle symbols (`InternalWhModPtr`, `Wh_ModInit`,
//! `Wh_ModAfterInit`, `Wh_ModBeforeUninit`, `Wh_ModSettingsChanged`).

#[cfg(windows)]
mod controller;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
mod windhawk;
#[cfg(windows)]
mod xaml;

#[cfg(windows)]
mod entrypoints {
    use crate::controller::{
        force_uncloak, init_settings, on_hide, on_message, on_slide, ATTACHED, CONTROL_MESSAGE,
        SETTINGS_MESSAGE, UNLOADING,
    };
    use crate::shell::{resolve_shell, set_prop_usize};
    use crate::windhawk::{init_api, wh_get_int_setting};
    use glidebar_core::state::{ModInitError, TaskbarSettings};
    use std::ffi::c_void;
    use std::sync::atomic::Ordering;
    use windows::core::{w, BOOL};
    use windows::Win32::Foundation::{HWND, LPARAM, TRUE, WPARAM};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetWindowThreadProcessId, RegisterWindowMessageW, RemovePropW, SendMessageW,
    };

    fn report_init_error(err: Option<ModInitError>) {
        unsafe {
            let Ok(primary) = FindWindowW(w!("Shell_TrayWnd"), None) else {
                return;
            };
            if primary.is_invalid() {
                return;
            }
            match err {
                Some(code) => set_prop_usize(primary, w!("GlideBar.LastError"), code as usize),
                None => {
                    let _ = RemovePropW(primary, w!("GlideBar.LastError"));
                }
            }
        }
    }

    #[export_name = "_Z10Wh_ModInitv"]
    pub extern "C" fn wh_mod_init() -> BOOL {
        report_init_error(None);
        if !init_api() {
            report_init_error(Some(ModInitError::WindhawkApiMissing));
            return BOOL(0);
        }
        UNLOADING.store(false, Ordering::Release);
        let settings = TaskbarSettings::clamped(
            wh_get_int_setting("edgePixels"),
            wh_get_int_setting("showMs"),
            wh_get_int_setting("hideMs"),
            wh_get_int_setting("leaveMs"),
            wh_get_int_setting("fullscreen") != 0,
            wh_get_int_setting("diagnostics") != 0,
        );
        unsafe {
            init_settings(settings);
        }
        let ctrl = unsafe { RegisterWindowMessageW(w!("GlideBar.Control.glidebar")) };
        let cfg = unsafe { RegisterWindowMessageW(w!("GlideBar.Settings.1")) };
        if ctrl == 0 || cfg == 0 {
            report_init_error(Some(ModInitError::WindowMessageFailed));
            return BOOL(0);
        }
        CONTROL_MESSAGE.store(ctrl, Ordering::Relaxed);
        SETTINGS_MESSAGE.store(cfg, Ordering::Relaxed);
        match unsafe { resolve_shell(on_message, on_hide, on_slide) } {
            Ok(()) => BOOL(1),
            Err(err) => {
                report_init_error(Some(err));
                BOOL(0)
            }
        }
    }

    #[export_name = "_Z15Wh_ModAfterInitv"]
    pub extern "C" fn wh_mod_after_init() {
        unsafe {
            let Ok(primary) = FindWindowW(w!("Shell_TrayWnd"), None) else {
                return;
            };
            if primary.is_invalid() {
                return;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(primary, Some(&mut pid));
            if pid == GetCurrentProcessId() {
                let ctrl = CONTROL_MESSAGE.load(Ordering::Relaxed);
                let _ = SendMessageW(primary, ctrl, Some(WPARAM(0)), Some(LPARAM(0)));
            }
        }
    }

    #[export_name = "_Z18Wh_ModBeforeUninitv"]
    pub extern "C" fn wh_mod_before_uninit() {
        UNLOADING.store(true, Ordering::Release);
        let raw = ATTACHED.load(Ordering::Acquire);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            let ctrl = CONTROL_MESSAGE.load(Ordering::Relaxed);
            unsafe {
                let _ = SendMessageW(hwnd, ctrl, Some(WPARAM(0)), Some(LPARAM(0)));
            }
            force_uncloak(hwnd);
        }
    }

    #[export_name = "_Z21Wh_ModSettingsChangedPi"]
    pub extern "C" fn wh_mod_settings_changed(reload: *mut BOOL) -> BOOL {
        if !reload.is_null() {
            unsafe {
                *reload = TRUE;
            }
        }
        TRUE
    }
}
