//! Background coordinator for Windhawk portable runtime updates (Plan C).
//!
//! Implements the three safety layers:
//! 1. Atomic backup (`work/portable.bak`) preserving `Symbols`, `glidebar.dll`,
//!    `data/settings.json`, and portable settings (`HideTrayIcon=1`,
//!    `ModTasksDialogDelay=2147483647`).
//! 2. Pre-replace pure-Rust static extraction (NSIS) + PE Export Table & layout
//!    preflight verifying all `InternalWh_*` symbols before touching `work/portable`.
//! 3. Live startup health probe monitoring `explorer.exe` PID, `windhawk.exe`
//!    liveness, and `GlideBar.LastError`, with automatic rollback and exact
//!    failure attribution.

use crate::http::{fetch_runtime_bytes, session_deadline, FetchError};
use crate::taskbar::TaskbarManager;
use glidebar_core::distribution::SemVer;
use glidebar_core::preferences::Preferences;
use glidebar_core::runtime::{
    backup_and_replace_runtime, classify_startup_failure, cleanup_runtime_backup,
    detect_installed_windhawk_version, extract_windhawk_installer, inspect_runtime_dir,
    rollback_runtime, select_runtime_candidate, RuntimeCandidate, RuntimeManifest, RuntimeSource,
    WindhawkRelease, MAX_RUNTIME_API_BYTES, MAX_RUNTIME_INSTALLER_BYTES,
    RUNTIME_MANIFEST_URL, WINDHAWK_RELEASES_API,
};
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_RUNTIME_EVENT: u32 = WM_APP + 14;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub enum RuntimeEvent {
    Progress {
        session_id: u64,
        text: String,
    },
    CheckFinished {
        session_id: u64,
        outcome: RuntimeCheckOutcome,
    },
    InstallFinished {
        session_id: u64,
        outcome: RuntimeInstallOutcome,
    },
}

pub enum RuntimeCheckOutcome {
    UpToDate {
        current: SemVer,
        time_hhmm: String,
        verified_by_ci: bool,
    },
    Available {
        candidate: RuntimeCandidate,
    },
    Failed(String),
    Cancelled,
}

pub enum RuntimeInstallOutcome {
    Updated {
        version: SemVer,
        restored_active: bool,
    },
    RejectedBeforeReplace {
        reason: String,
    },
    RolledBack {
        reason: String,
        restored_active: bool,
    },
    Failed(String),
    Cancelled,
}

fn post_runtime(hwnd_raw: isize, ev: RuntimeEvent) {
    let boxed = Box::into_raw(Box::new(ev));
    unsafe {
        let _ = PostMessageW(
            Some(HWND(hwnd_raw as *mut c_void)),
            WM_RUNTIME_EVENT,
            WPARAM(0),
            LPARAM(boxed as isize),
        );
    }
}

/// Checks `runtime-manifest.json` (CI-verified baseline) first and also probes
/// `ramensoftware/windhawk` latest stable release when newer.
pub fn spawn_runtime_check(
    hwnd_raw: isize,
    session_id: u64,
    current: SemVer,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let deadline = session_deadline();
        post_runtime(
            hwnd_raw,
            RuntimeEvent::Progress {
                session_id,
                text: "正在查询兼容运行时清单与 Windhawk 正式版…".to_string(),
            },
        );

        let mut manifest: Option<RuntimeManifest> = None;
        let mut manifest_err: Option<String> = None;
        match fetch_runtime_bytes(
            RUNTIME_MANIFEST_URL,
            MAX_RUNTIME_API_BYTES,
            false,
            &cancel,
            deadline,
            |_, _| {},
        ) {
            Ok(Some(bytes)) => match RuntimeManifest::from_json(&bytes) {
                Ok(m) => manifest = Some(m),
                Err(e) => manifest_err = Some(e),
            },
            Ok(None) => {}
            Err(FetchError::Cancelled) => {
                post_runtime(
                    hwnd_raw,
                    RuntimeEvent::CheckFinished {
                        session_id,
                        outcome: RuntimeCheckOutcome::Cancelled,
                    },
                );
                return;
            }
            Err(FetchError::TimedOut) => {
                manifest_err = Some("查询兼容清单超时".to_string());
            }
            Err(FetchError::Failed(e)) => {
                manifest_err = Some(e);
            }
        }

        let mut upstream: Option<WindhawkRelease> = None;
        let mut upstream_err: Option<String> = None;
        match fetch_runtime_bytes(
            WINDHAWK_RELEASES_API,
            MAX_RUNTIME_API_BYTES,
            false,
            &cancel,
            deadline,
            |_, _| {},
        ) {
            Ok(Some(bytes)) => match WindhawkRelease::from_json(&bytes) {
                Ok(u) => upstream = Some(u),
                Err(e) => upstream_err = Some(e),
            },
            Ok(None) => {}
            Err(FetchError::Cancelled) => {
                post_runtime(
                    hwnd_raw,
                    RuntimeEvent::CheckFinished {
                        session_id,
                        outcome: RuntimeCheckOutcome::Cancelled,
                    },
                );
                return;
            }
            Err(FetchError::TimedOut) => {
                upstream_err = Some("查询 Windhawk 官方发布超时".to_string());
            }
            Err(FetchError::Failed(e)) => {
                upstream_err = Some(e);
            }
        }

        if manifest.is_none() && upstream.is_none() {
            let reason = upstream_err
                .or(manifest_err)
                .unwrap_or_else(|| "无法连接到 GitHub 检查 Windhawk 运行时。".to_string());
            post_runtime(
                hwnd_raw,
                RuntimeEvent::CheckFinished {
                    session_id,
                    outcome: RuntimeCheckOutcome::Failed(reason),
                },
            );
            return;
        }

        if let Some(candidate) =
            select_runtime_candidate(current, manifest.as_ref(), upstream.as_ref())
        {
            post_runtime(
                hwnd_raw,
                RuntimeEvent::CheckFinished {
                    session_id,
                    outcome: RuntimeCheckOutcome::Available { candidate },
                },
            );
        } else {
            let verified_by_ci = manifest
                .as_ref()
                .and_then(|m| m.version().ok())
                .is_some_and(|v| v == current);
            post_runtime(
                hwnd_raw,
                RuntimeEvent::CheckFinished {
                    session_id,
                    outcome: RuntimeCheckOutcome::UpToDate {
                        current,
                        time_hhmm: local_hhmm(),
                        verified_by_ci,
                    },
                },
            );
        }
    });
}

/// Executes the full three-layer safe upgrade of the bundled portable Windhawk
/// runtime on a background thread.
pub fn spawn_runtime_install(
    hwnd_raw: isize,
    session_id: u64,
    root: PathBuf,
    candidate: RuntimeCandidate,
    prefs: Preferences,
    taskbar: Arc<Mutex<TaskbarManager>>,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(240);
        let progress = |text: String| {
            post_runtime(hwnd_raw, RuntimeEvent::Progress { session_id, text });
        };

        let source_tag = match candidate.source {
            RuntimeSource::VerifiedManifest => "（已通过 CI 清单验证）",
            RuntimeSource::UpstreamRelease => "（来自上游正式版，将执行本地接口预检）",
        };
        progress(format!("正在下载 Windhawk {} {source_tag}…", candidate.tag));

        let installer_bytes = match fetch_runtime_bytes(
            &candidate.download_url,
            MAX_RUNTIME_INSTALLER_BYTES,
            true,
            &cancel,
            deadline,
            |done, total| {
                let mb = done as f64 / (1024.0 * 1024.0);
                if let Some(t) = total.filter(|&v| v > 0) {
                    let pct = ((done.saturating_mul(100)) / t).min(100);
                    let total_mb = t as f64 / (1024.0 * 1024.0);
                    progress(format!(
                        "正在下载 Windhawk {}（{pct}% · {mb:.1}/{total_mb:.1} MB）…",
                        candidate.tag
                    ));
                } else {
                    progress(format!("正在下载 Windhawk {}（{mb:.1} MB）…", candidate.tag));
                }
            },
        ) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                post_runtime(
                    hwnd_raw,
                    RuntimeEvent::InstallFinished {
                        session_id,
                        outcome: RuntimeInstallOutcome::Failed("下载 Windhawk 安装包失败。".to_string()),
                    },
                );
                return;
            }
            Err(FetchError::Cancelled) => {
                post_runtime(
                    hwnd_raw,
                    RuntimeEvent::InstallFinished {
                        session_id,
                        outcome: RuntimeInstallOutcome::Cancelled,
                    },
                );
                return;
            }
            Err(FetchError::TimedOut) => {
                post_runtime(
                    hwnd_raw,
                    RuntimeEvent::InstallFinished {
                        session_id,
                        outcome: RuntimeInstallOutcome::Failed("下载 Windhawk 安装包超时，请稍后重试。".to_string()),
                    },
                );
                return;
            }
            Err(FetchError::Failed(e)) => {
                post_runtime(
                    hwnd_raw,
                    RuntimeEvent::InstallFinished {
                        session_id,
                        outcome: RuntimeInstallOutcome::Failed(e),
                    },
                );
                return;
            }
        };

        if cancel.load(Ordering::Acquire) {
            post_runtime(
                hwnd_raw,
                RuntimeEvent::InstallFinished {
                    session_id,
                    outcome: RuntimeInstallOutcome::Cancelled,
                },
            );
            return;
        }

        // Guard #2a: Static extraction into work/runtime-staging without running the installer
        progress("正在静态提取新版引擎并预检 PE 导出表…".to_string());
        let staging_dir = root.join("work").join("runtime-staging");
        if let Err(nsis_err) = extract_windhawk_installer(&installer_bytes, &staging_dir) {
            // Optional fallback: if local 7z.exe exists, try static extraction via 7z
            if try_extract_with_7z(&installer_bytes, &staging_dir).is_err() {
                let _ = std::fs::remove_dir_all(&staging_dir);
                post_runtime(
                    hwnd_raw,
                    RuntimeEvent::InstallFinished {
                        session_id,
                        outcome: RuntimeInstallOutcome::RejectedBeforeReplace {
                            reason: nsis_err,
                        },
                    },
                );
                return;
            }
        }
        // Release raw installer memory immediately after staging
        drop(installer_bytes);

        // Guard #2b: Pure-Rust PE export table & layout static preflight before touching work/portable
        let verified = match inspect_runtime_dir(&staging_dir) {
            Ok(v) => v,
            Err(preflight_err) => {
                let _ = std::fs::remove_dir_all(&staging_dir);
                post_runtime(
                    hwnd_raw,
                    RuntimeEvent::InstallFinished {
                        session_id,
                        outcome: RuntimeInstallOutcome::RejectedBeforeReplace {
                            reason: preflight_err.user_message(),
                        },
                    },
                );
                return;
            }
        };

        if cancel.load(Ordering::Acquire) {
            let _ = std::fs::remove_dir_all(&staging_dir);
            post_runtime(
                hwnd_raw,
                RuntimeEvent::InstallFinished {
                    session_id,
                    outcome: RuntimeInstallOutcome::Cancelled,
                },
            );
            return;
        }

        // Guard #1 & #3: Lock TaskbarManager, cleanly stop if active, backup & replace, run live health probe
        let Ok(mut tb) = taskbar.lock() else {
            let _ = std::fs::remove_dir_all(&staging_dir);
            post_runtime(
                hwnd_raw,
                RuntimeEvent::InstallFinished {
                    session_id,
                    outcome: RuntimeInstallOutcome::Failed("无法锁定任务栏管理器。".to_string()),
                },
            );
            return;
        };

        let was_active = tb.is_active();
        if was_active {
            progress("正在安全停用当前便携版 Windhawk…".to_string());
            if let Err(e) = tb.stop_blocking() {
                let _ = std::fs::remove_dir_all(&staging_dir);
                post_runtime(
                    hwnd_raw,
                    RuntimeEvent::InstallFinished {
                        session_id,
                        outcome: RuntimeInstallOutcome::Failed(format!("停用旧版 Windhawk 失败：{e}")),
                    },
                );
                return;
            }
        } else if TaskbarManager::any_windhawk_running() {
            let _ = std::fs::remove_dir_all(&staging_dir);
            post_runtime(
                hwnd_raw,
                RuntimeEvent::InstallFinished {
                    session_id,
                    outcome: RuntimeInstallOutcome::Failed(
                        "检测到系统中有其他 Windhawk 实例正在运行，请退出后再更新运行时。".to_string(),
                    ),
                },
            );
            return;
        }

        progress("预检通过，正在备份旧引擎并替换为新版…".to_string());
        if let Err(e) = backup_and_replace_runtime(&root, &verified) {
            let _ = std::fs::remove_dir_all(&staging_dir);
            post_runtime(
                hwnd_raw,
                RuntimeEvent::InstallFinished {
                    session_id,
                    outcome: RuntimeInstallOutcome::Failed(format!("替换运行时失败（已保持旧版）：{e}")),
                },
            );
            return;
        }

        // Guard #3: Live health probe monitoring explorer.exe PID, windhawk.exe liveness, and GlideBar.LastError
        progress(format!(
            "正在对 Windhawk {} 执行启动健康自检…",
            candidate.tag
        ));
        let probe_cancel = AtomicBool::new(false);
        let probe_res = tb.health_probe_after_upgrade(&prefs, &probe_cancel, |p| {
            progress(format!("健康自检：{}", p.title));
        });

        match probe_res {
            Ok(()) => {
                // Health probe passed! Keep active if user was previously enabled, else stop cleanly.
                let mut restored_active = was_active;
                if !was_active {
                    progress("健康自检通过，正在恢复未启用状态…".to_string());
                    if tb.stop_blocking().is_err() {
                        restored_active = tb.is_active();
                    }
                }
                cleanup_runtime_backup(&root);
                let final_ver = detect_installed_windhawk_version(&root);
                post_runtime(
                    hwnd_raw,
                    RuntimeEvent::InstallFinished {
                        session_id,
                        outcome: RuntimeInstallOutcome::Updated {
                            version: final_ver,
                            restored_active,
                        },
                    },
                );
            }
            Err(mut failure_ctx) => {
                progress("健康自检未通过，正在自动回滚到先前可用的 Windhawk 运行时…".to_string());
                let _ = tb.stop_blocking();
                // Wait briefly for Explorer to finish releasing DLL handles before rollback
                std::thread::sleep(Duration::from_millis(350));
                let rollback_ok = rollback_runtime(&root).is_ok();
                let _ = std::fs::remove_dir_all(&staging_dir);
                failure_ctx.rolled_back = rollback_ok;
                let diagnosis = classify_startup_failure(&failure_ctx);

                // If user was active before upgrade and rollback succeeded, restore active session
                let mut restored_active = false;
                if was_active && rollback_ok {
                    let retry_cancel = AtomicBool::new(false);
                    if tb.start_blocking(&prefs, &retry_cancel, |_| {}).is_ok() {
                        restored_active = true;
                    }
                }

                post_runtime(
                    hwnd_raw,
                    RuntimeEvent::InstallFinished {
                        session_id,
                        outcome: RuntimeInstallOutcome::RolledBack {
                            reason: diagnosis.summary,
                            restored_active,
                        },
                    },
                );
            }
        }
    });
}

fn try_extract_with_7z(installer_bytes: &[u8], staging_dir: &Path) -> Result<(), String> {
    let candidates = [
        PathBuf::from("7z.exe"),
        PathBuf::from(r"C:\Program Files\7-Zip\7z.exe"),
        PathBuf::from(r"C:\Program Files (x86)\7-Zip\7z.exe"),
    ];
    let exe = candidates
        .into_iter()
        .find(|p| p.components().count() == 1 || p.is_file())
        .ok_or_else(|| "未找到 7z.exe".to_string())?;
    let tmp_installer = staging_dir.with_extension("exe.tmp");
    std::fs::write(&tmp_installer, installer_bytes).map_err(|e| e.to_string())?;
    let out_arg = format!("-o{}", staging_dir.display());
    let status = Command::new(exe)
        .args([
            "x",
            &tmp_installer.to_string_lossy(),
            &out_arg,
            "windhawk.exe",
            "Engine/*",
            "-y",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    let _ = std::fs::remove_file(&tmp_installer);
    match status {
        Ok(s) if s.success() => Ok(()),
        _ => Err("7z 解压失败".to_string()),
    }
}

fn local_hhmm() -> String {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}:{:02}", st.wHour, st.wMinute)
}
