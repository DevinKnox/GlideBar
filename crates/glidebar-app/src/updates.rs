//! Asynchronous GitHub Releases update coordinator.
//!
//! Performs lightweight release metadata queries (with ETag/`If-None-Match`
//! support and optional `http://127.0.0.1:` loopback mock override via
//! `GLIDEBAR_TEST_RELEASES_URL`) and verified package downloads on short-lived
//! background threads. Verified packages are staged on disk (`data/staged_update.zip`)
//! so ~4 MB buffers are never held resident in RAM.

use crate::http::{
    fetch_package_bytes, fetch_releases_api, session_deadline, ApiFetchResult, FetchError,
};
use crate::taskbar::TaskbarManager;
use glidebar_core::distribution::{CURRENT_VERSION, RELEASES_API};
use glidebar_core::updater::{
    parse_loopback_test_url, replace_package, validate_install_release, verify_package, Release,
    MAX_API_BYTES,
};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_UPDATE_EVENT: u32 = WM_APP + 11;

/// Returns `<root>/data/staged_update.zip`.
pub fn staged_package_path(root: &Path) -> PathBuf {
    root.join("data").join("staged_update.zip")
}

/// Removes any leftover `data/staged_update.zip` (and temp file) from disk.
pub fn clear_staged_package(root: &Path) {
    let staged = staged_package_path(root);
    let _ = fs::remove_file(&staged);
    let tmp = root.join("data").join("staged_update.zip.tmp");
    let _ = fs::remove_file(&tmp);
}

fn write_staged_package(root: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).map_err(|e| format!("无法创建更新暂存目录：{e}"))?;
    let staged = staged_package_path(root);
    let tmp = data_dir.join("staged_update.zip.tmp");
    {
        let mut f = fs::File::create(&tmp).map_err(|e| format!("无法创建更新暂存文件：{e}"))?;
        f.write_all(bytes)
            .map_err(|e| format!("无法写入更新暂存文件：{e}"))?;
        let _ = f.sync_all();
    }
    let _ = fs::remove_file(&staged);
    fs::rename(&tmp, &staged).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("无法保存更新暂存文件：{e}")
    })?;
    Ok(staged)
}

pub enum UpdateEvent {
    Progress {
        session_id: u64,
        text: String,
    },
    DownloadStarted {
        session_id: u64,
        release: Release,
    },
    Finished {
        session_id: u64,
        silent: bool,
        outcome: UpdateOutcome,
    },
}

pub enum UpdateOutcome {
    NoRelease {
        etag: Option<String>,
    },
    UpToDate {
        time_hhmm: String,
        etag: Option<String>,
    },
    NotModified {
        time_hhmm: String,
    },
    AvailableOnly {
        release: Release,
        etag: Option<String>,
    },
    Downloaded {
        release: Release,
        staged_path: PathBuf,
        auto_install_now: bool,
        etag: Option<String>,
    },
    DownloadFailed {
        release: Release,
        error: String,
    },
    TimedOut {
        release: Option<Release>,
    },
    Failed(String),
    Cancelled,
}

/// Resolves the Releases API endpoint. Only allows overriding with a strictly
/// validated `http://127.0.0.1:<port>...` loopback URL via `GLIDEBAR_TEST_RELEASES_URL`;
/// any other value is ignored and falls back to the pinned GitHub Releases API.
fn resolve_releases_api() -> (String, Option<String>) {
    if let Ok(raw) = std::env::var("GLIDEBAR_TEST_RELEASES_URL") {
        if let Some(valid) = parse_loopback_test_url(&raw) {
            return (valid.to_string(), Some(valid.to_string()));
        }
    }
    (RELEASES_API.to_string(), None)
}

/// Spawns a short-lived background thread to check GitHub Releases (with ETag)
/// and optionally download, SHA-256 verify, and stage `GlideBar-win-x64.zip`
/// to `data/staged_update.zip`. All WinHTTP handles close immediately on exit.
#[allow(clippy::too_many_arguments)]
pub fn spawn_check(
    hwnd_raw: isize,
    root: PathBuf,
    session_id: u64,
    existing_release: Option<Release>,
    cached_release_for_etag: Option<Release>,
    if_none_match: Option<String>,
    download_if_found: bool,
    install_after_download: bool,
    silent: bool,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let deadline = session_deadline();
        let (api_url, loopback_override) = resolve_releases_api();
        let allow_loopback = loopback_override.is_some();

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

        let mut latest_etag = if_none_match.clone();
        let release = if let Some(rel) = existing_release {
            rel
        } else {
            if !silent {
                post(UpdateEvent::Progress {
                    session_id,
                    text: "正在检查 GitHub 正式版…".to_string(),
                });
            }
            match fetch_releases_api(
                &api_url,
                MAX_API_BYTES,
                if_none_match.as_deref(),
                allow_loopback,
                &cancel,
                deadline,
            ) {
                Ok(ApiFetchResult::NotModified) => {
                    if let Some(cached_rel) = cached_release_for_etag {
                        if download_if_found || install_after_download {
                            cached_rel
                        } else {
                            post(UpdateEvent::Finished {
                                session_id,
                                silent,
                                outcome: UpdateOutcome::NotModified {
                                    time_hhmm: local_hhmm(),
                                },
                            });
                            return;
                        }
                    } else {
                        post(UpdateEvent::Finished {
                            session_id,
                            silent,
                            outcome: UpdateOutcome::NotModified {
                                time_hhmm: local_hhmm(),
                            },
                        });
                        return;
                    }
                }
                Ok(ApiFetchResult::NotFound) => {
                    post(UpdateEvent::Finished {
                        session_id,
                        silent,
                        outcome: UpdateOutcome::NoRelease { etag: None },
                    });
                    return;
                }
                Ok(ApiFetchResult::Body { bytes, etag }) => {
                    latest_etag = etag.or(latest_etag);
                    match Release::from_json(&bytes) {
                        Ok(rel) => match rel.version() {
                            Ok(ver) if ver <= CURRENT_VERSION => {
                                post(UpdateEvent::Finished {
                                    session_id,
                                    silent,
                                    outcome: UpdateOutcome::UpToDate {
                                        time_hhmm: local_hhmm(),
                                        etag: latest_etag,
                                    },
                                });
                                return;
                            }
                            Ok(_) => {
                                if let Err(e) = rel.package_asset() {
                                    post(UpdateEvent::Finished {
                                        session_id,
                                        silent,
                                        outcome: UpdateOutcome::Failed(e),
                                    });
                                    return;
                                }
                                rel
                            }
                            Err(e) => {
                                post(UpdateEvent::Finished {
                                    session_id,
                                    silent,
                                    outcome: UpdateOutcome::Failed(e),
                                });
                                return;
                            }
                        },
                        Err(e) => {
                            post(UpdateEvent::Finished {
                                session_id,
                                silent,
                                outcome: UpdateOutcome::Failed(e),
                            });
                            return;
                        }
                    }
                }
                Err(FetchError::Cancelled) => {
                    post(UpdateEvent::Finished {
                        session_id,
                        silent,
                        outcome: UpdateOutcome::Cancelled,
                    });
                    return;
                }
                Err(FetchError::TimedOut) => {
                    post(UpdateEvent::Finished {
                        session_id,
                        silent,
                        outcome: UpdateOutcome::TimedOut { release: None },
                    });
                    return;
                }
                Err(FetchError::Failed(e)) => {
                    post(UpdateEvent::Finished {
                        session_id,
                        silent,
                        outcome: UpdateOutcome::Failed(e),
                    });
                    return;
                }
            }
        };

        if !download_if_found && !install_after_download {
            post(UpdateEvent::Finished {
                session_id,
                silent,
                outcome: UpdateOutcome::AvailableOnly {
                    release,
                    etag: latest_etag,
                },
            });
            return;
        }

        if cancel.load(Ordering::Acquire) {
            post(UpdateEvent::Finished {
                session_id,
                silent,
                outcome: UpdateOutcome::Cancelled,
            });
            return;
        }

        post(UpdateEvent::DownloadStarted {
            session_id,
            release: release.clone(),
        });
        post(UpdateEvent::Progress {
            session_id,
            text: format!("正在下载并校验 {}…", release.tag_name),
        });

        let (url, asset_size) = match (
            release.download_url_for(loopback_override.as_deref()),
            release.package_asset(),
        ) {
            (Ok(u), Ok(a)) => (u, a.size as u64),
            (Err(e), _) | (_, Err(e)) => {
                post(UpdateEvent::Finished {
                    session_id,
                    silent,
                    outcome: UpdateOutcome::DownloadFailed { release, error: e },
                });
                return;
            }
        };

        match fetch_package_bytes(&url, asset_size, allow_loopback, &cancel, deadline) {
            Ok(Some(bytes)) => {
                let asset = match release.package_asset() {
                    Ok(a) => a,
                    Err(e) => {
                        post(UpdateEvent::Finished {
                            session_id,
                            silent,
                            outcome: UpdateOutcome::DownloadFailed { release, error: e },
                        });
                        return;
                    }
                };
                if let Err(e) = verify_package(&bytes, asset) {
                    post(UpdateEvent::Finished {
                        session_id,
                        silent,
                        outcome: UpdateOutcome::DownloadFailed { release, error: e },
                    });
                    return;
                }
                let staged_path = match write_staged_package(&root, &bytes) {
                    Ok(p) => p,
                    Err(e) => {
                        post(UpdateEvent::Finished {
                            session_id,
                            silent,
                            outcome: UpdateOutcome::DownloadFailed { release, error: e },
                        });
                        return;
                    }
                };
                drop(bytes);
                post(UpdateEvent::Finished {
                    session_id,
                    silent,
                    outcome: UpdateOutcome::Downloaded {
                        release,
                        staged_path,
                        auto_install_now: install_after_download,
                        etag: latest_etag,
                    },
                });
            }
            Ok(None) => post(UpdateEvent::Finished {
                session_id,
                silent,
                outcome: UpdateOutcome::DownloadFailed {
                    release,
                    error: "发布包下载失败。".to_string(),
                },
            }),
            Err(FetchError::Cancelled) => post(UpdateEvent::Finished {
                session_id,
                silent,
                outcome: UpdateOutcome::Cancelled,
            }),
            Err(FetchError::TimedOut) => post(UpdateEvent::Finished {
                session_id,
                silent,
                outcome: UpdateOutcome::TimedOut {
                    release: Some(release),
                },
            }),
            Err(FetchError::Failed(e)) => post(UpdateEvent::Finished {
                session_id,
                silent,
                outcome: UpdateOutcome::DownloadFailed { release, error: e },
            }),
        }
    });
}

/// Reads the staged zip from disk, validates it against the release metadata,
/// atomically replaces files, and removes `data/staged_update.zip`.
pub fn install_downloaded(root: &Path, release: &Release, staged_path: &Path) -> Result<(), String> {
    let bytes = fs::read(staged_path)
        .map_err(|e| format!("无法读取已下载的更新暂存包：{e}"))?;
    let expected = validate_install_release(release, &bytes)?;
    if TaskbarManager::any_windhawk_running() {
        return Err("请退出 Windhawk 后更新。".to_string());
    }
    let res = replace_package(root, &bytes, expected);
    if res.is_ok() {
        clear_staged_package(root);
    }
    res
}

fn local_hhmm() -> String {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}:{:02}", st.wHour, st.wMinute)
}
