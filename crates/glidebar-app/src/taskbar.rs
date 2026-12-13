//! Portable Windhawk 1.7.3 lifecycle management, Windows taskbar auto-hide
//! preservation (`SHAppBarMessage`), and `GlideBar.Settings.1` IPC transport.

use glidebar_core::preferences::{AutoHideRestoreMarker, Preferences};
use glidebar_core::runtime::{classify_startup_failure, StartupFailureContext};
use glidebar_core::state::ModInitError;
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
    FindWindowW, GetPropW, GetWindowThreadProcessId, RegisterWindowMessageW, RemovePropW,
    SendMessageTimeoutW, SMTO_ABORTIFHUNG, SMTO_ERRORONEXIT,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Manages the portable Windhawk runtime and Windows taskbar auto-hide state.
pub struct TaskbarManager {
    root: PathBuf,
    portable_dir: PathBuf,
    exe_path: PathBuf,
    mod_dll_path: PathBuf,
    configure_msg: u32,
    process: Option<Child>,
    restore_auto_hide_flag: bool,
    original_auto_hide: Option<bool>,
    autohide_session_ready: bool,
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
            root: root.to_path_buf(),
            portable_dir,
            exe_path,
            mod_dll_path,
            configure_msg,
            process: None,
            restore_auto_hide_flag: false,
            original_auto_hide: None,
            autohide_session_ready: false,
            configured_receiver: 0,
        }
    }

    /// Detects a leftover `data/autohide_restore.json` from a previous crash or
    /// task-manager kill, exits any lingering portable `windhawk.exe` from this
    /// directory, restores Windows' original auto-hide setting (and docked
    /// desktop icon layout when returning to docked mode), and deletes the
    /// marker once restoration succeeds.
    pub fn recover_from_unclean_exit(root: &Path) {
        let Some(marker) = AutoHideRestoreMarker::load(root) else {
            return;
        };
        let portable_dir = root.join("work").join("portable");
        let exe_path = portable_dir.join("windhawk.exe");
        if exe_path.is_file() && Self::any_windhawk_running() {
            if let Ok(mut cmd) = Command::new(&exe_path)
                .args(["-exit", "-wait"])
                .current_dir(&portable_dir)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
            {
                let _ = wait_child_timeout(&mut cmd, Duration::from_secs(5));
            }
        }
        let prev_work_area = if !marker.original_auto_hide {
            crate::desktop_icons::primary_work_area()
        } else {
            None
        };
        if Self::appbar_state(Some(marker.original_auto_hide)).is_ok() {
            if !marker.original_auto_hide {
                crate::desktop_icons::wait_for_work_area_stable(prev_work_area, None);
                crate::desktop_icons::restore_docked_snapshot(root);
            }
            AutoHideRestoreMarker::clear(root);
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

    pub fn shell_tray_explorer_pid() -> u32 {
        let hwnd = Self::shell_tray();
        if hwnd.is_invalid() {
            return 0;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        pid
    }

    fn mod_init_error(hwnd: HWND) -> Option<ModInitError> {
        if hwnd.is_invalid() {
            return None;
        }
        let raw = unsafe { GetPropW(hwnd, w!("GlideBar.LastError")).0 as usize };
        ModInitError::from_raw(raw)
    }

    fn clear_mod_init_error() {
        let hwnd = Self::shell_tray();
        if !hwnd.is_invalid() {
            unsafe {
                let _ = RemovePropW(hwnd, w!("GlideBar.LastError"));
            }
        }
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

    fn has_symbol_cache(&self) -> bool {
        let engine_data = self.portable_dir.join("AppData").join("Engine");
        let symbols_dir = engine_data.join("Symbols");
        if dir_has_any_file(&symbols_dir) {
            return true;
        }
        let cache_dir = engine_data
            .join("ModsWritable")
            .join("glidebar")
            .join("SymbolCache");
        dir_has_any_file(&cache_dir)
    }

    fn probe_mod_task_status(&self) -> Option<ModTaskProbe> {
        let engine_data = self.portable_dir.join("AppData").join("Engine");
        let mut best: Option<ModTaskProbe> = None;

        // Portable Windhawk stores mod tasks in AppData/Engine/mod-task/ (or mod-task.ini).
        let candidates = [
            engine_data.join("mod-task"),
            engine_data.join("mod-tasks"),
        ];
        for dir in &candidates {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    if let Some(parsed) = parse_mod_task_file(&path) {
                        best = Some(parsed);
                    }
                }
            }
        }
        if best.is_none() {
            let single = engine_data.join("mod-task.ini");
            if single.is_file() {
                best = parse_mod_task_file(&single);
            }
        }
        best
    }

    pub fn start_blocking(
        &mut self,
        values: &Preferences,
        cancel: &AtomicBool,
        on_progress: impl FnMut(StartProgress),
    ) -> Result<(), StartError> {
        match self.start_inner(values, cancel, false, on_progress) {
            Ok(()) => Ok(()),
            Err(InternalStartErr::Cancelled) => Err(StartError::Cancelled),
            Err(InternalStartErr::Context(ctx)) => {
                Err(StartError::Failed(classify_startup_failure(&ctx).summary))
            }
        }
    }

    /// **Safety Guard #3**: Launches the freshly replaced portable Windhawk
    /// runtime, monitors `explorer.exe` PID stability, `GlideBar.LastError`,
    /// `windhawk.exe` liveness, and holds an extra 800ms stability check after
    /// `Phase >= 2` before certifying the upgrade healthy.
    pub fn health_probe_after_upgrade(
        &mut self,
        values: &Preferences,
        cancel: &AtomicBool,
        on_progress: impl FnMut(StartProgress),
    ) -> Result<(), StartupFailureContext> {
        match self.start_inner(values, cancel, true, on_progress) {
            Ok(()) => Ok(()),
            Err(InternalStartErr::Cancelled) => Err(StartupFailureContext {
                raw_error: Some("运行时健康自检已取消。".to_string()),
                ..Default::default()
            }),
            Err(InternalStartErr::Context(ctx)) => Err(ctx),
        }
    }

    fn start_inner(
        &mut self,
        values: &Preferences,
        cancel: &AtomicBool,
        stability_probe: bool,
        mut on_progress: impl FnMut(StartProgress),
    ) -> Result<(), InternalStartErr> {
        if self.is_active() || Self::any_windhawk_running() || Self::phase(Self::shell_tray()) != 0 {
            return Err(InternalStartErr::raw(
                "Windhawk 已在运行。请退出已有实例后启用 GlideBar。",
            ));
        }
        if !self.exe_path.is_file() || !self.mod_dll_path.is_file() {
            return Err(InternalStartErr::raw(
                "缺少便携组件，请重新解压完整发布包或运行 Build.ps1。",
            ));
        }

        let started_at = Instant::now();
        let first_time = !self.has_symbol_cache();
        let explorer_pid_before = Self::shell_tray_explorer_pid();
        self.autohide_session_ready = false;
        Self::clear_mod_init_error();

        let result: Result<(), InternalStartErr> = (|| {
            let state = Self::appbar_state(None).map_err(InternalStartErr::raw)?;
            let current_is_auto = (state & ABS_AUTOHIDE) != 0;
            let marker = AutoHideRestoreMarker::record_if_missing(&self.root, current_is_auto)
                .map_err(InternalStartErr::raw)?;
            self.original_auto_hide = Some(marker.original_auto_hide);
            self.restore_auto_hide_flag = !marker.original_auto_hide;
            if !current_is_auto {
                on_progress(StartProgress {
                    title: "正在启用".to_string(),
                    hint: "正在备份桌面图标布局并开启自动隐藏…点击右侧开关可随时取消。".to_string(),
                    percent: None,
                });
                let prev_work_area = crate::desktop_icons::primary_work_area();
                crate::desktop_icons::save_docked_snapshot(&self.root);
                Self::appbar_state(Some(true)).map_err(InternalStartErr::raw)?;
                if !crate::desktop_icons::wait_for_work_area_stable(prev_work_area, Some(cancel)) {
                    return Err(InternalStartErr::Cancelled);
                }
                crate::desktop_icons::restore_autohide_or_docked(&self.root);
            }
            if cancel.load(Ordering::Acquire) {
                return Err(InternalStartErr::Cancelled);
            }
            if Self::any_windhawk_running() {
                return Err(InternalStartErr::raw("已有 Windhawk 实例启动。"));
            }
            on_progress(StartProgress {
                title: "正在启用".to_string(),
                hint: if first_time {
                    "首次启用正在启动扩展并准备下载调试符号…点击右侧开关可随时取消。".to_string()
                } else {
                    "正在启动任务栏扩展…点击右侧开关可随时取消。".to_string()
                },
                percent: None,
            });
            let child = self
                .launch_portable(&["-tray-only"])
                .map_err(InternalStartErr::raw)?;
            self.process = Some(child);

            let deadline = Instant::now() + Duration::from_secs(60);
            let mut last_report = Instant::now() - Duration::from_secs(1);
            let mut last_progress: Option<StartProgress> = None;

            loop {
                let tray = Self::shell_tray();
                let explorer_pid_now = Self::shell_tray_explorer_pid();
                if explorer_pid_before != 0
                    && (explorer_pid_now == 0 || explorer_pid_now != explorer_pid_before)
                {
                    return Err(InternalStartErr::Context(StartupFailureContext {
                        explorer_pid_before,
                        explorer_pid_after: explorer_pid_now,
                        phase: Self::phase(tray),
                        ..Default::default()
                    }));
                }

                let phase = Self::phase(tray);
                if phase >= 2 {
                    break;
                }
                if let Some(mod_err) = Self::mod_init_error(tray) {
                    return Err(InternalStartErr::Context(StartupFailureContext {
                        explorer_pid_before,
                        explorer_pid_after: explorer_pid_now,
                        mod_init_error: Some(mod_err),
                        phase,
                        ..Default::default()
                    }));
                }
                if cancel.load(Ordering::Acquire) {
                    return Err(InternalStartErr::Cancelled);
                }
                if let Some(code) = self.try_exit_code() {
                    return Err(InternalStartErr::Context(StartupFailureContext {
                        explorer_pid_before,
                        explorer_pid_after: explorer_pid_now,
                        mod_init_error: Self::mod_init_error(tray),
                        windhawk_exit_code: Some(code),
                        phase,
                        ..Default::default()
                    }));
                }
                if Instant::now() >= deadline {
                    return Err(InternalStartErr::Context(StartupFailureContext {
                        explorer_pid_before,
                        explorer_pid_after: explorer_pid_now,
                        mod_init_error: Self::mod_init_error(tray),
                        phase,
                        timed_out: true,
                        ..Default::default()
                    }));
                }

                if last_report.elapsed() >= Duration::from_millis(250) {
                    last_report = Instant::now();
                    let elapsed_secs = started_at.elapsed().as_secs();
                    let next = self.build_progress(phase, first_time, elapsed_secs);
                    if last_progress.as_ref() != Some(&next) {
                        on_progress(next.clone());
                        last_progress = Some(next);
                    }
                }

                sleep_cancellable(Duration::from_millis(80), cancel)
                    .map_err(|_| InternalStartErr::Cancelled)?;
            }

            if cancel.load(Ordering::Acquire) {
                return Err(InternalStartErr::Cancelled);
            }
            on_progress(StartProgress {
                title: "正在应用设置".to_string(),
                hint: "正在将滑动参数同步到任务栏…".to_string(),
                percent: Some(98),
            });
            self.apply(values).map_err(InternalStartErr::raw)?;

            // Post-upgrade stability window: verify explorer.exe did not crash/restart
            // and windhawk.exe + GlideBar.Phase stay healthy.
            if stability_probe {
                let probe_end = Instant::now() + Duration::from_millis(800);
                while Instant::now() < probe_end {
                    let tray = Self::shell_tray();
                    let explorer_pid_now = Self::shell_tray_explorer_pid();
                    if explorer_pid_before != 0
                        && (explorer_pid_now == 0 || explorer_pid_now != explorer_pid_before)
                    {
                        return Err(InternalStartErr::Context(StartupFailureContext {
                            explorer_pid_before,
                            explorer_pid_after: explorer_pid_now,
                            phase: Self::phase(tray),
                            ..Default::default()
                        }));
                    }
                    if let Some(code) = self.try_exit_code() {
                        return Err(InternalStartErr::Context(StartupFailureContext {
                            explorer_pid_before,
                            explorer_pid_after: explorer_pid_now,
                            windhawk_exit_code: Some(code),
                            phase: Self::phase(tray),
                            ..Default::default()
                        }));
                    }
                    if Self::phase(tray) < 2 {
                        return Err(InternalStartErr::Context(StartupFailureContext {
                            explorer_pid_before,
                            explorer_pid_after: explorer_pid_now,
                            mod_init_error: Self::mod_init_error(tray),
                            phase: Self::phase(tray),
                            raw_error: Some("任务栏扩展在自检窗口内掉线。".to_string()),
                            ..Default::default()
                        }));
                    }
                    std::thread::sleep(Duration::from_millis(80));
                }
            }
            self.autohide_session_ready = true;
            Ok(())
        })();

        if let Err(ref err) = result {
            if matches!(err, InternalStartErr::Cancelled) {
                on_progress(StartProgress {
                    title: "正在取消".to_string(),
                    hint: "正在安全退出任务栏扩展并恢复 Windows 自动隐藏设置…".to_string(),
                    percent: None,
                });
            }
            let _ = self.stop_blocking();
        }
        result
    }

    fn build_progress(&self, phase: usize, first_time: bool, elapsed_secs: u64) -> StartProgress {
        if let Some(probe) = self.probe_mod_task_status() {
            match probe.stage {
                ModTaskStage::LoadingSymbols => {
                    if let Some(pct) = probe.percent {
                        return StartProgress {
                            title: format!("正在下载调试符号 {pct}%"),
                            hint: format!(
                                "首次启用需下载 taskbar.dll 调试符号（已用 {elapsed_secs} 秒），后续启用仅需约 1～2 秒。点击右侧开关可随时取消。"
                            ),
                            percent: Some(pct),
                        };
                    }
                    return StartProgress {
                        title: "正在下载调试符号".to_string(),
                        hint: format!(
                            "首次启用正在获取 Windows 任务栏调试符号（已用 {elapsed_secs} 秒）…点击右侧开关可随时取消。"
                        ),
                        percent: None,
                    };
                }
                ModTaskStage::WaitingForSymbols => {
                    return StartProgress {
                        title: "正在等待调试符号".to_string(),
                        hint: format!(
                            "正在连接符号服务器获取任务栏调试信息（已用 {elapsed_secs} 秒）…点击右侧开关可随时取消。"
                        ),
                        percent: None,
                    };
                }
                ModTaskStage::Initializing => {
                    return StartProgress {
                        title: "正在初始化任务栏扩展".to_string(),
                        hint: format!(
                            "调试符号已就绪，正在挂载任务栏动画（已用 {elapsed_secs} 秒）…点击右侧开关可随时取消。"
                        ),
                        percent: Some(92),
                    };
                }
            }
        }

        if phase == 1 {
            return StartProgress {
                title: "正在初始化任务栏".to_string(),
                hint: format!(
                    "已连接任务栏进程，正在绑定动画层（已用 {elapsed_secs} 秒）…点击右侧开关可随时取消。"
                ),
                percent: Some(90),
            };
        }

        if first_time && elapsed_secs >= 2 {
            return StartProgress {
                title: "正在下载调试符号".to_string(),
                hint: format!(
                    "首次启用需下载约 7.6 MB 调试符号（已用 {elapsed_secs} 秒），完成后下次启用仅需约 1～2 秒。点击右侧开关可随时取消。"
                ),
                percent: None,
            };
        }

        StartProgress {
            title: "正在启用".to_string(),
            hint: if elapsed_secs >= 1 {
                format!("正在加载任务栏扩展（已用 {elapsed_secs} 秒）…点击右侧开关可随时取消。")
            } else {
                "正在加载任务栏扩展…点击右侧开关可随时取消。".to_string()
            },
            percent: None,
        }
    }

    /// Restores Windows' auto-hide setting to the user's recorded original state,
    /// saves the active auto-hide desktop icon layout (when a session was active),
    /// restores the docked desktop icon layout once the work area stabilizes, and
    /// clears `data/autohide_restore.json` once restored.
    pub fn restore_auto_hide(&mut self) {
        let original = self.original_auto_hide.or_else(|| {
            AutoHideRestoreMarker::load(&self.root).map(|m| m.original_auto_hide)
        });
        let was_ready = self.autohide_session_ready;
        self.autohide_session_ready = false;
        let Some(orig) = original else {
            self.restore_auto_hide_flag = false;
            return;
        };
        let restored = if !orig {
            if was_ready {
                crate::desktop_icons::save_autohide_snapshot(&self.root);
            }
            let prev_work_area = crate::desktop_icons::primary_work_area();
            if Self::appbar_state(Some(false)).is_ok() {
                crate::desktop_icons::wait_for_work_area_stable(prev_work_area, None);
                crate::desktop_icons::restore_docked_snapshot(&self.root);
                true
            } else {
                false
            }
        } else {
            true
        };
        self.restore_auto_hide_flag = false;
        self.original_auto_hide = None;
        if restored {
            AutoHideRestoreMarker::clear(&self.root);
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
                let mut stopped = false;
                // Retry once if the user cancelled immediately after launch while
                // portable windhawk.exe was still initializing its IPC window.
                for attempt in 0..2 {
                    if attempt > 0 {
                        std::thread::sleep(Duration::from_millis(250));
                        if !self.is_running() {
                            stopped = true;
                            break;
                        }
                    }
                    let mut exit_cmd = self.launch_portable(&["-exit", "-wait"])?;
                    let helper_ok = wait_child_timeout(&mut exit_cmd, Duration::from_secs(10));
                    let main_ok = match self.process.as_mut() {
                        Some(child) => wait_child_timeout(child, Duration::from_secs(3)),
                        None => true,
                    };
                    if helper_ok && main_ok {
                        stopped = true;
                        break;
                    }
                }
                if !stopped && self.is_running() {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartProgress {
    pub title: String,
    pub hint: String,
    pub percent: Option<u8>,
}

pub enum StartError {
    Cancelled,
    Failed(String),
}

enum InternalStartErr {
    Cancelled,
    Context(StartupFailureContext),
}

impl InternalStartErr {
    fn raw(msg: impl Into<String>) -> Self {
        Self::Context(StartupFailureContext {
            raw_error: Some(msg.into()),
            ..Default::default()
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModTaskStage {
    LoadingSymbols,
    WaitingForSymbols,
    Initializing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ModTaskProbe {
    stage: ModTaskStage,
    percent: Option<u8>,
}

fn dir_has_any_file(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            return true;
        }
        if path.is_dir() && dir_has_any_file(&path) {
            return true;
        }
    }
    false
}

fn decode_ini_text(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    // Heuristic for BOM-less UTF-16LE (common in Windows PrivateProfile INI files)
    if bytes.len() >= 4 && bytes.iter().skip(1).step_by(2).take(16).filter(|&&b| b == 0).count() >= 8 {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn parse_percent_in_line(text: &str) -> Option<u8> {
    let pct_idx = text.find('%')?;
    let prefix = &text[..pct_idx];
    let digits: String = prefix
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let val: u8 = digits.parse().ok()?;
    Some(val.min(100))
}

fn parse_mod_task_file(path: &Path) -> Option<ModTaskProbe> {
    let bytes = std::fs::read(path).ok()?;
    let text = decode_ini_text(&bytes);
    if text.contains("Loading symbols...") {
        return Some(ModTaskProbe {
            stage: ModTaskStage::LoadingSymbols,
            percent: parse_percent_in_line(&text),
        });
    }
    if text.contains("Waiting for symbols...") {
        return Some(ModTaskProbe {
            stage: ModTaskStage::WaitingForSymbols,
            percent: None,
        });
    }
    if text.contains("Initializing...") || text.contains("Loading...") {
        return Some(ModTaskProbe {
            stage: ModTaskStage::Initializing,
            percent: None,
        });
    }
    None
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
