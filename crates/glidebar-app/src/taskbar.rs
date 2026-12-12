//! Portable Windhawk 1.7.3 lifecycle management, Windows taskbar auto-hide
//! preservation (`SHAppBarMessage`), and `GlideBar.Settings.1` IPC transport.

use glidebar_core::preferences::Preferences;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GetLastError, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetPropW, RegisterWindowMessageW, SendMessageTimeoutW, SMTO_ABORTIFHUNG,
    SMTO_ERRORONEXIT,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Manages the portable Windhawk runtime and Windows taskbar auto-hide state.
pub struct TaskbarManager {
    portable_dir: PathBuf,
    exe_path: PathBuf,
    mod_dll_path: PathBuf,
    configure_msg: u32,
    process: Option<Child>,
    restore_auto_hide_flag: bool,
    configured_receiver: isize,
}

impl TaskbarManager {
    pub fn new(root: &Path) -> Self {
        let portable_dir = root.join("work").join("portable");
        let exe_path = portable_dir.join("windhawk.exe");
        let mod_dll_path = portable_dir
            .join("AppData")
            .join("Engine")
            .join("Mods")
            .join("64")
            .join("glidebar.dll");
        let configure_msg = unsafe { RegisterWindowMessageW(w!("GlideBar.Settings.1")) };
        Self {
            portable_dir,
            exe_path,
            mod_dll_path,
            configure_msg,
            process: None,
            restore_auto_hide_flag: false,
            configured_receiver: 0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.process.is_some() || self.restore_auto_hide_flag
    }

    pub fn is_running(&mut self) -> bool {
        let Some(child) = self.process.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(None) => true,
            _ => false,
        }
    }

    /// Checks whether any `windhawk.exe` process is currently active on the system.
    pub fn any_windhawk_running() -> bool {
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return false;
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut found = false;
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                    if name.eq_ignore_ascii_case("windhawk.exe") {
                        found = true;
                        break;
                    }
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
            found
        }
    }

    fn shell_tray() -> HWND {
        unsafe { FindWindowW(w!("Shell_TrayWnd"), None).unwrap_or(HWND(std::ptr::null_mut())) }
    }

    fn phase(hwnd: HWND) -> usize {
        if hwnd.is_invalid() {
            return 0;
        }
        unsafe { GetPropW(hwnd, w!("GlideBar.Phase")).0 as usize }
    }

    fn settings_receiver(hwnd: HWND) -> HWND {
        if hwnd.is_invalid() {
            return HWND(std::ptr::null_mut());
        }
        HWND(unsafe { GetPropW(hwnd, w!("GlideBar.SettingsWindow")).0 })
    }

    fn appbar_state(enable: Option<bool>) -> Result<u32, String> {
        let hwnd = Self::shell_tray();
        if hwnd.is_invalid() {
            return Err("无法访问当前桌面的任务栏。".to_string());
        }
        let mut data = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            ..Default::default()
        };
        let current = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) } as u32;
        let Some(want) = enable else {
            return Ok(current);
        };
        let is_auto = (current & ABS_AUTOHIDE) != 0;
        if is_auto == want {
            return Ok(current);
        }
        let next = if want {
            current | ABS_AUTOHIDE
        } else {
            current & !ABS_AUTOHIDE
        };
        data.lParam = LPARAM(next as isize);
        unsafe {
            SHAppBarMessage(ABM_SETSTATE, &mut data);
        }
        let applied = Self::appbar_state(None)?;
        if ((applied & ABS_AUTOHIDE) != 0) != want {
            return Err("Windows 未应用任务栏自动隐藏设置。".to_string());
        }
        Ok(applied)
    }

    fn launch_portable(&self, args: &[&str]) -> Result<Child, String> {
        Command::new(&self.exe_path)
            .args(args)
            .current_dir(&self.portable_dir)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("无法启动便携版组件：{e}"))
    }

    /// Sends validated settings to the taskbar thread via `GlideBar.Settings.1`.
    pub fn apply(&mut self, values: &Preferences) -> Result<(), String> {
        values.validate()?;
        let (wp, lp) = values
            .to_taskbar_settings(false)
            .encode_ipc()
            .ok_or("任务栏参数超出可用范围。")?;
        let tray = Self::shell_tray();
        let receiver = Self::settings_receiver(tray);
        if !self.is_running()
            || Self::phase(tray) < 2
            || self.configure_msg == 0
            || receiver.is_invalid()
        {
            return Err("扩展尚未就绪，请检查系统动画和自动隐藏设置。".to_string());
        }
        let mut result: usize = 0;
        let sent = unsafe {
            SendMessageTimeoutW(
                receiver,
                self.configure_msg,
                WPARAM(wp),
                LPARAM(lp),
                SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
                1000,
                Some(&mut result),
            )
        };
        if sent.0 == 0 {
            let err = unsafe { GetLastError().0 };
            return Err(format!("任务栏未响应设置请求，Windows 错误码 {err}"));
        }
        if result != 1 {
            return Err("任务栏拒绝了这组设置。".to_string());
        }
        self.configured_receiver = receiver.0 as isize;
        Ok(())
    }

    /// Checks whether the taskbar extension is still ready and re-applies settings
    /// if Explorer recreated `Shell_TrayWnd` or its message receiver.
    pub fn refresh(&mut self, values: &Preferences) -> Result<bool, String> {
        let tray = Self::shell_tray();
        if Self::phase(tray) < 2 {
            self.configured_receiver = 0;
            return Ok(false);
        }
        let receiver = Self::settings_receiver(tray).0 as isize;
        if receiver != self.configured_receiver {
            self.apply(values)?;
        }
        Ok(true)
    }

    pub fn try_exit_code(&mut self) -> Option<i32> {
        let child = self.process.as_mut()?;
        match child.try_wait() {
            Ok(Some(status)) => Some(status.code().unwrap_or(-1)),
            _ => None,
        }
    }

    pub fn start_blocking(
        &mut self,
        values: &Preferences,
        cancel: &AtomicBool,
    ) -> Result<(), StartError> {
        if self.is_active() || Self::any_windhawk_running() || Self::phase(Self::shell_tray()) != 0 {
            return Err(StartError::Failed(
                "Windhawk 已在运行。请退出已有实例后启用 GlideBar。".to_string(),
            ));
        }
        if !self.exe_path.is_file() || !self.mod_dll_path.is_file() {
            return Err(StartError::Failed(
                "缺少便携组件，请重新解压完整发布包或运行 Build.ps1。".to_string(),
            ));
        }

        let result: Result<(), StartError> = (|| {
            let state = Self::appbar_state(None).map_err(StartError::Failed)?;
            self.restore_auto_hide_flag = (state & ABS_AUTOHIDE) == 0;
            if self.restore_auto_hide_flag {
                Self::appbar_state(Some(true)).map_err(StartError::Failed)?;
                sleep_cancellable(Duration::from_millis(650), cancel)?;
            }
            if cancel.load(Ordering::Acquire) {
                return Err(StartError::Cancelled);
            }
            if Self::any_windhawk_running() {
                return Err(StartError::Failed("已有 Windhawk 实例启动。".to_string()));
            }
            let child = self
                .launch_portable(&["-tray-only"])
                .map_err(StartError::Failed)?;
            self.process = Some(child);

            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let phase = Self::phase(Self::shell_tray());
                if phase >= 2 {
                    break;
                }
                if cancel.load(Ordering::Acquire) {
                    return Err(StartError::Cancelled);
                }
                if let Some(code) = self.try_exit_code() {
                    return Err(StartError::Failed(format!(
                        "便携版 Windhawk 已提前退出（退出码 {code}）。"
                    )));
                }
                if Instant::now() >= deadline {
                    return Err(StartError::Failed(format!(
                        "扩展未就绪（阶段 {phase}），请检查 Windows 动画效果、任务栏位置和调试符号下载。"
                    )));
                }
                sleep_cancellable(Duration::from_millis(100), cancel)?;
            }
            self.apply(values).map_err(StartError::Failed)?;
            Ok(())
        })();

        if result.is_err() {
            let _ = self.stop_blocking();
        }
        result
    }

    /// Restores Windows' auto-hide setting if GlideBar enabled it (also used on session ending).
    pub fn restore_auto_hide(&mut self) {
        if self.restore_auto_hide_flag {
            let _ = Self::appbar_state(Some(false));
            self.restore_auto_hide_flag = false;
        }
    }

    /// Cleanly stops our portable Windhawk instance and restores Windows auto-hide.
    ///
    /// Fixes Bug 2 pending recovery copy: never instructs the user to click the
    /// hidden Windhawk tray icon; instead gives actionable recovery instructions
    /// scoped strictly to this directory's portable `windhawk.exe`.
    pub fn stop_blocking(&mut self) -> Result<(), String> {
        let stop_res = (|| -> Result<(), String> {
            if self.is_running() {
                let mut exit_cmd = self.launch_portable(&["-exit", "-wait"])?;
                let helper_ok = wait_child_timeout(&mut exit_cmd, Duration::from_secs(10));
                let main_ok = match self.process.as_mut() {
                    Some(child) => wait_child_timeout(child, Duration::from_secs(3)),
                    None => true,
                };
                if !helper_ok || !main_ok {
                    return Err(format!(
                        "便携版 Windhawk 未能在时限内退出。请运行 \"{}\" -exit -wait，或在任务管理器中结束该路径对应的 windhawk.exe，然后到「设置 → 个性化 → 任务栏 → 任务栏行为」检查「自动隐藏任务栏」。",
                        self.exe_path.display()
                    ));
                }
            }
            self.process = None;
            self.configured_receiver = 0;
            Ok(())
        })();
        self.restore_auto_hide();
        stop_res
    }
}

pub enum StartError {
    Cancelled,
    Failed(String),
}

fn sleep_cancellable(duration: Duration, cancel: &AtomicBool) -> Result<(), StartError> {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        if cancel.load(Ordering::Acquire) {
            return Err(StartError::Cancelled);
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(rem.min(Duration::from_millis(25)));
    }
    Ok(())
}

fn wait_child_timeout(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) => {
                if Instant::now() >= deadline {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => return false,
        }
    }
}

/// Ensures our `Shell_TrayWnd` receiver handle is compared cleanly.
#[allow(dead_code)]
fn _hwnd_from_raw(raw: isize) -> HWND {
    HWND(raw as *mut c_void)
}
