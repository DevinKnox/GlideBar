//! Asynchronous GitHub Releases update coordinator.
//!
//! Performs release metadata queries and package downloads on background
//! threads, reporting progress and completion back to the Win32 UI thread.

use crate::http::{fetch_bytes, session_deadline, FetchError};
use crate::taskbar::TaskbarManager;
use glidebar_core::distribution::{CURRENT_VERSION, RELEASES_API};
use glidebar_core::updater::{
    replace_package, validate_install_release, verify_package, Release, MAX_API_BYTES,
};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_UPDATE_EVENT: u32 = WM_APP + 11;

pub enum UpdateEvent {
    Progress {
        session_id: u64,
        text: String,
    },
    Finished {
        session_id: u64,
        outcome: UpdateOutcome,
    },
}

pub enum UpdateOutcome {
    NoRelease,
    UpToDate { time_hhmm: String },
    AvailableOnly { release: Release },
    Downloaded { release: Release, bytes: Vec<u8>, auto_install_now: bool },
    TimedOut,
    Failed(String),
    Cancelled,
}

/// Spawns a background thread to check GitHub Releases and optionally download
/// and SHA-256 verify `GlideBar-win-x64.zip`.
pub fn spawn_check(
    hwnd_raw: isize,
    session_id: u64,
    existing_release: Option<Release>,
    download_if_found: bool,
    install_after_download: bool,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let deadline = session_deadline();
        let post = |event: UpdateEvent| {
            let boxed = Box::into_raw(Box::new(event));
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut std::ffi::c_void)),
                    WM_UPDATE_EVENT,
                    WPARAM(0),
                    LPARAM(boxed as isize),
                );
            }
        };

        let release = if let Some(rel) = existing_release {
            rel
        } else {
            post(UpdateEvent::Progress {
                session_id,
                text: "正在检查 GitHub 正式版…".to_string(),
            });
            match fetch_bytes(RELEASES_API, MAX_API_BYTES, false, &cancel, deadline) {
                Ok(None) => {
                    post(UpdateEvent::Finished {
                        session_id,
                        outcome: UpdateOutcome::NoRelease,
                    });
                    return;
                }
                Ok(Some(bytes)) => match Release::from_json(&bytes) {
                    Ok(rel) => match rel.version() {
                        Ok(ver) if ver <= CURRENT_VERSION => {
                            post(UpdateEvent::Finished {
                                session_id,
                                outcome: UpdateOutcome::UpToDate {
                                    time_hhmm: local_hhmm(),
                                },
                            });
                            return;
                        }
                        Ok(_) => {
                            if let Err(e) = rel.package_asset() {
                                post(UpdateEvent::Finished {
                                    session_id,
                                    outcome: UpdateOutcome::Failed(e),
                                });
                                return;
                            }
                            rel
                        }
                        Err(e) => {
                            post(UpdateEvent::Finished {
                                session_id,
                                outcome: UpdateOutcome::Failed(e),
                            });
                            return;
                        }
                    },
                    Err(e) => {
                        post(UpdateEvent::Finished {
                            session_id,
                            outcome: UpdateOutcome::Failed(e),
                        });
                        return;
                    }
                },
                Err(FetchError::Cancelled) => {
                    post(UpdateEvent::Finished {
                        session_id,
                        outcome: UpdateOutcome::Cancelled,
                    });
                    return;
                }
                Err(FetchError::TimedOut) => {
                    post(UpdateEvent::Finished {
                        session_id,
                        outcome: UpdateOutcome::TimedOut,
                    });
                    return;
                }
                Err(FetchError::Failed(e)) => {
                    post(UpdateEvent::Finished {
                        session_id,
                        outcome: UpdateOutcome::Failed(e),
                    });
                    return;
                }
            }
        };

        if !download_if_found && !install_after_download {
            post(UpdateEvent::Finished {
                session_id,
                outcome: UpdateOutcome::AvailableOnly { release },
            });
            return;
        }

        if cancel.load(Ordering::Acquire) {
            post(UpdateEvent::Finished {
                session_id,
                outcome: UpdateOutcome::Cancelled,
            });
            return;
        }

        post(UpdateEvent::Progress {
            session_id,
            text: format!("正在下载并校验 {}…", release.tag_name),
        });

        let (url, asset_size) = match (release.download_url(), release.package_asset()) {
            (Ok(u), Ok(a)) => (u, a.size as u64),
            (Err(e), _) | (_, Err(e)) => {
                post(UpdateEvent::Finished {
                    session_id,
                    outcome: UpdateOutcome::Failed(e),
                });
                return;
            }
        };

        match fetch_bytes(&url, asset_size, true, &cancel, deadline) {
            Ok(Some(bytes)) => {
                let asset = match release.package_asset() {
                    Ok(a) => a,
                    Err(e) => {
                        post(UpdateEvent::Finished {
                            session_id,
                            outcome: UpdateOutcome::Failed(e),
                        });
                        return;
                    }
                };
                if let Err(e) = verify_package(&bytes, asset) {
                    post(UpdateEvent::Finished {
                        session_id,
                        outcome: UpdateOutcome::Failed(e),
                    });
                    return;
                }
                post(UpdateEvent::Finished {
                    session_id,
                    outcome: UpdateOutcome::Downloaded {
                        release,
                        bytes,
                        auto_install_now: install_after_download,
                    },
                });
            }
            Ok(None) => post(UpdateEvent::Finished {
                session_id,
                outcome: UpdateOutcome::Failed("发布包下载失败。".to_string()),
            }),
            Err(FetchError::Cancelled) => post(UpdateEvent::Finished {
                session_id,
                outcome: UpdateOutcome::Cancelled,
            }),
            Err(FetchError::TimedOut) => post(UpdateEvent::Finished {
                session_id,
                outcome: UpdateOutcome::TimedOut,
            }),
            Err(FetchError::Failed(e)) => post(UpdateEvent::Finished {
                session_id,
                outcome: UpdateOutcome::Failed(e),
            }),
        }
    });
}

/// Validates and installs a verified update package on exit.
pub fn install_downloaded(root: &Path, release: &Release, bytes: &[u8]) -> Result<(), String> {
    let expected = validate_install_release(release, bytes)?;
    if TaskbarManager::any_windhawk_running() {
        return Err("请退出 Windhawk 后更新。".to_string());
    }
    replace_package(root, bytes, expected)
}

fn local_hhmm() -> String {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}:{:02}", st.wHour, st.wMinute)
}
