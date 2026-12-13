//! GlideBar 1.0.0 — Pure-Rust Windows 11 Native Taskbar Utility (`GlideBar.exe`).

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod desktop_icons;
#[cfg(windows)]
mod http;
#[cfg(windows)]
mod runtime_update;
#[cfg(windows)]
mod taskbar;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod updates;

use glidebar_core::distribution::{CURRENT_VERSION, FILES, PACKAGE_NAME, SemVer};
use glidebar_core::runtime::{
    extract_windhawk_installer, format_verify_json, inspect_runtime_dir,
};
use glidebar_core::updater::{replace_package, verify_package, Asset};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = handle_cli(&args) {
        return code;
    }

    #[cfg(windows)]
    {
        win_main()
    }

    #[cfg(not(windows))]
    {
        eprintln!("GlideBar GUI 仅支持在 Windows 11 x64 桌面环境运行");
        ExitCode::from(1)
    }
}

fn handle_cli(args: &[String]) -> Option<ExitCode> {
    let cmd = args.first()?.as_str();
    match cmd {
        "--print-manifest" => {
            let files_json: Vec<String> = FILES
                .iter()
                .map(|f| format!("\"{}\"", f.replace('\\', "\\\\").replace('"', "\\\"")))
                .collect();
            println!(
                "{{\"version\":\"{CURRENT_VERSION}\",\"package\":\"{PACKAGE_NAME}\",\"files\":[{}]}}",
                files_json.join(",")
            );
            Some(ExitCode::SUCCESS)
        }
        "--verify-package" => {
            if args.len() != 4 {
                eprintln!("用法: GlideBar.exe --verify-package <zip> <sha256:...> <size>");
                return Some(ExitCode::from(2));
            }
            let bytes = match std::fs::read(&args[1]) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("无法读取发布包：{e}");
                    return Some(ExitCode::from(1));
                }
            };
            let size: i64 = match args[3].parse() {
                Ok(v) => v,
                Err(_) => {
                    eprintln!("无效的文件大小参数");
                    return Some(ExitCode::from(2));
                }
            };
            let asset = Asset {
                name: PACKAGE_NAME.to_string(),
                size,
                digest: Some(args[2].clone()),
                browser_download_url: None,
            };
            match verify_package(&bytes, &asset) {
                Ok(()) => Some(ExitCode::SUCCESS),
                Err(e) => {
                    eprintln!("{e}");
                    Some(ExitCode::from(1))
                }
            }
        }
        "--replace-package" => {
            if args.len() != 4 {
                eprintln!("用法: GlideBar.exe --replace-package <root> <zip> <version>");
                return Some(ExitCode::from(2));
            }
            let root = PathBuf::from(&args[1]);
            let bytes = match std::fs::read(&args[2]) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("无法读取发布包：{e}");
                    return Some(ExitCode::from(1));
                }
            };
            let Some(expected) = SemVer::parse_strict(&args[3]) else {
                eprintln!("版本号格式必须为 主版本.次版本.修订号");
                return Some(ExitCode::from(2));
            };
            match replace_package(&root, &bytes, expected) {
                Ok(()) => Some(ExitCode::SUCCESS),
                Err(e) => {
                    eprintln!("{e}");
                    Some(ExitCode::from(1))
                }
            }
        }
        "--verify-runtime" => {
            if args.len() != 2 {
                eprintln!("用法: GlideBar.exe --verify-runtime <extracted_dir>");
                return Some(ExitCode::from(2));
            }
            let dir = PathBuf::from(&args[1]);
            match inspect_runtime_dir(&dir) {
                Ok(verified) => {
                    println!("{}", format_verify_json(&verified));
                    Some(ExitCode::SUCCESS)
                }
                Err(err) => {
                    eprintln!("{}", err.user_message());
                    Some(ExitCode::from(1))
                }
            }
        }
        "--extract-and-verify-runtime" => {
            if args.len() != 3 {
                eprintln!("用法: GlideBar.exe --extract-and-verify-runtime <installer.exe> <staging_dir>");
                return Some(ExitCode::from(2));
            }
            let bytes = match std::fs::read(&args[1]) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("无法读取 Windhawk 安装包：{e}");
                    return Some(ExitCode::from(1));
                }
            };
            let staging = PathBuf::from(&args[2]);
            if let Err(e) = extract_windhawk_installer(&bytes, &staging) {
                eprintln!("{e}");
                return Some(ExitCode::from(1));
            }
            match inspect_runtime_dir(&staging) {
                Ok(verified) => {
                    println!("{}", format_verify_json(&verified));
                    Some(ExitCode::SUCCESS)
                }
                Err(err) => {
                    eprintln!("{}", err.user_message());
                    Some(ExitCode::from(1))
                }
            }
        }
        _ => None,
    }
}

/// Disables legacy IME and Text Services Framework (TSF) injection for the
/// entire process before COM or UI initialization. GlideBar has no text input
/// fields, so blocking third-party IME TIP DLLs saves ~8-10 MB of working set.
#[cfg(windows)]
fn disable_ime_and_tsf() {
    use windows::core::{s, w};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    type ImmDisableFn = unsafe extern "system" fn(u32) -> i32;

    unsafe {
        let Ok(imm32) = LoadLibraryW(w!("imm32.dll")) else {
            return;
        };
        if let Some(proc) = GetProcAddress(imm32, s!("ImmDisableIME")) {
            let f: ImmDisableFn = std::mem::transmute(proc);
            let _ = f(u32::MAX);
        }
        if let Some(proc) = GetProcAddress(imm32, s!("ImmDisableTextFrameService")) {
            let f: ImmDisableFn = std::mem::transmute(proc);
            let _ = f(u32::MAX);
        }
    }
}

#[cfg(windows)]
fn win_main() -> ExitCode {
    use glidebar_core::preferences::Preferences;
    use glidebar_core::updater::{clear_previous, root_from_exe};
    use std::ffi::c_void;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, WAIT_OBJECT_0,
        WPARAM,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::Threading::{
        CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, PostMessageW, MB_ICONERROR, MB_OK,
    };

    disable_ime_and_tsf();

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    std::panic::set_hook(Box::new(move |info| {
        let msg = format!("GlideBar 发生内部异常：{info}");
        if let Some(dir) = exe_dir.as_ref() {
            let data = dir.join("data");
            let _ = std::fs::create_dir_all(&data);
            let _ = std::fs::write(data.join("crash.log"), &msg);
        }
        let wide: Vec<u16> = msg.encode_utf16().chain(Some(0)).collect();
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(wide.as_ptr()),
                w!("GlideBar"),
                MB_OK | MB_ICONERROR,
            );
        }
    }));

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let result = (|| -> Result<(), String> {
        let show_event = unsafe {
            CreateEventW(None, false, false, w!(r"Local\GlideBar.Show.1"))
                .map_err(|e| format!("无法创建单实例事件：{e}"))?
        };
        let already_running = unsafe { GetLastError() == ERROR_ALREADY_EXISTS };
        if already_running {
            unsafe {
                let _ = SetEvent(show_event);
                let _ = CloseHandle(show_event);
            }
            return Ok(());
        }

        let stop_event = unsafe {
            CreateEventW(None, true, false, None)
                .map_err(|e| format!("无法创建退出通知事件：{e}"))?
        };

        let exe_path = std::env::current_exe().map_err(|e| format!("无法定位程序路径：{e}"))?;
        let root = root_from_exe(&exe_path);
        clear_previous(&root);
        taskbar::TaskbarManager::recover_from_unclean_exit(&root);
        let prefs = Preferences::load_from(&root)?;

        let show_raw = show_event.0 as isize;
        let stop_raw = stop_event.0 as isize;
        let mut waiter: Option<std::thread::JoinHandle<()>> = None;

        let relaunch = ui::run_gui(root.clone(), prefs, |hwnd_raw| {
            waiter = Some(std::thread::spawn(move || {
                let handles = [
                    HANDLE(show_raw as *mut c_void),
                    HANDLE(stop_raw as *mut c_void),
                ];
                loop {
                    let wait = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                    if wait == WAIT_OBJECT_0 {
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(hwnd_raw as *mut c_void)),
                                ui::WM_SHOW_SIGNAL,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    } else {
                        break;
                    }
                }
            }));
        });

        unsafe {
            let _ = SetEvent(stop_event);
        }
        if let Some(handle) = waiter {
            let _ = handle.join();
        }
        unsafe {
            let _ = CloseHandle(stop_event);
            let _ = CloseHandle(show_event);
        }

        if relaunch? {
            let _ = std::process::Command::new(root.join("GlideBar.exe")).spawn();
        }
        Ok(())
    })();

    unsafe {
        CoUninitialize();
    }

    if let Err(err) = result {
        let text: Vec<u16> = err.encode_utf16().chain(Some(0)).collect();
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(text.as_ptr()),
                w!("GlideBar"),
                MB_OK | MB_ICONERROR,
            );
        }
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}
