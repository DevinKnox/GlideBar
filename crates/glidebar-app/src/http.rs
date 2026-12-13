//! Native WinHTTP HTTPS client for GitHub Releases queries and verified
//! package downloads.
//!
//! Enforces:
//! - HTTPS only, no cookies, no automatic redirects
//! - Explicit redirect whitelist (`https://release-assets.githubusercontent.com`)
//! - Strict streaming byte limit & per-session cancellation/timeout
//! - Native Windows proxy & TLS root store integration

use glidebar_core::distribution::CURRENT_VERSION;
use glidebar_core::updater::{parse_loopback_test_url, validate_redirect_url};
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts, URL_COMPONENTS,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_DISABLE_COOKIES,
    WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
    WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_ETAG,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
};

struct HttpHandle(*mut c_void);

impl Drop for HttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

pub enum FetchError {
    Cancelled,
    TimedOut,
    Failed(String),
}

pub enum ApiFetchResult {
    NotModified,
    NotFound,
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
}

struct ParsedUrl {
    host: Vec<u16>,
    path: Vec<u16>,
    port: u16,
    secure: bool,
}

fn parse_url(url: &str, allow_loopback_http: bool) -> Result<ParsedUrl, FetchError> {
    let secure = if url.starts_with("https://") {
        true
    } else if allow_loopback_http && parse_loopback_test_url(url).is_some() {
        false
    } else {
        return Err(FetchError::Failed("仅支持 HTTPS 地址。".to_string()));
    };
    let wide: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    let mut host_buf = vec![0u16; 256];
    let mut path_buf = vec![0u16; 4096];
    let mut comps = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: windows::core::PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: host_buf.len() as u32,
        lpszUrlPath: windows::core::PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: path_buf.len() as u32,
        ..Default::default()
    };
    let ok = unsafe { WinHttpCrackUrl(&wide[..wide.len() - 1], 0, &mut comps) };
    if ok.is_err() || comps.dwHostNameLength == 0 {
        return Err(FetchError::Failed("无法解析下载地址。".to_string()));
    }
    host_buf.truncate(comps.dwHostNameLength as usize);
    host_buf.push(0);
    path_buf.truncate(comps.dwUrlPathLength as usize);
    if path_buf.is_empty() {
        path_buf.push('/' as u16);
    }
    path_buf.push(0);
    Ok(ParsedUrl {
        host: host_buf,
        path: path_buf,
        port: comps.nPort,
        secure,
    })
}

fn parse_https_url(url: &str) -> Result<ParsedUrl, FetchError> {
    parse_url(url, false)
}

/// Fetches the Releases API JSON with optional `If-None-Match` ETag validation.
///
/// Supports HTTP 304 (`ApiFetchResult::NotModified`), HTTP 404 (`NotFound`),
/// and HTTP 200 with optional response `ETag` header. Plain HTTP is ONLY allowed
/// when `allow_loopback_http` is true and the URL is strictly `http://127.0.0.1:<port>...`.
pub fn fetch_releases_api(
    url: &str,
    limit: u64,
    if_none_match: Option<&str>,
    allow_loopback_http: bool,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<ApiFetchResult, FetchError> {
    check_abort(cancel, deadline)?;
    let parsed = parse_url(url, allow_loopback_http)?;
    let agent: Vec<u16> = format!("GlideBar/{CURRENT_VERSION}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let access_type = if parsed.secure {
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    } else {
        // Bypass system proxies for local 127.0.0.1 mock servers.
        WINHTTP_ACCESS_TYPE_NO_PROXY
    };
    let session_raw = unsafe {
        WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            access_type,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if session_raw.is_null() {
        return Err(FetchError::Failed("无法初始化网络请求。".to_string()));
    }
    let session = HttpHandle(session_raw);
    let _ = unsafe { WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 30_000) };

    let conn_raw =
        unsafe { WinHttpConnect(session.0, PCWSTR(parsed.host.as_ptr()), parsed.port, 0) };
    if conn_raw.is_null() {
        return Err(FetchError::Failed("无法连接到更新服务器。".to_string()));
    }
    let conn = HttpHandle(conn_raw);

    let req_flags = if parsed.secure {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };
    let req_raw = unsafe {
        WinHttpOpenRequest(
            conn.0,
            w!("GET"),
            PCWSTR(parsed.path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            req_flags,
        )
    };
    if req_raw.is_null() {
        return Err(FetchError::Failed("无法创建网络请求。".to_string()));
    }
    let req = HttpHandle(req_raw);

    let disable_flags: u32 = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
    unsafe {
        let _ = WinHttpSetOption(
            Some(req.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disable_flags.to_ne_bytes()),
        );
    }

    let mut headers = String::from("Accept: application/vnd.github+json\r\n");
    if let Some(etag) = if_none_match {
        let clean = etag.trim();
        if !clean.is_empty() && !clean.contains('\r') && !clean.contains('\n') {
            headers.push_str("If-None-Match: ");
            headers.push_str(clean);
            headers.push_str("\r\n");
        }
    }
    let header_slice: Vec<u16> = headers.encode_utf16().collect();
    if unsafe { WinHttpSendRequest(req.0, Some(&header_slice), None, 0, 0, 0) }.is_err() {
        check_abort(cancel, deadline)?;
        return Err(FetchError::Failed("发送网络请求失败，请检查网络连接。".to_string()));
    }
    if unsafe { WinHttpReceiveResponse(req.0, ptr::null_mut()) }.is_err() {
        check_abort(cancel, deadline)?;
        return Err(FetchError::Failed("读取服务器响应失败，请稍后重试。".to_string()));
    }

    let mut status: u32 = 0;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    if unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut status_len,
            ptr::null_mut(),
        )
    }
    .is_err()
    {
        return Err(FetchError::Failed("无法读取 HTTP 状态码。".to_string()));
    }

    if status == 304 {
        return Ok(ApiFetchResult::NotModified);
    }
    if status == 404 {
        return Ok(ApiFetchResult::NotFound);
    }
    if status == 403 || status == 429 {
        return Err(FetchError::Failed(
            "GitHub 暂时限制了访问，请稍后重试。".to_string(),
        ));
    }
    if !(200..300).contains(&status) {
        return Err(FetchError::Failed(format!("GitHub 返回状态码 {status}。")));
    }

    let etag = query_header_string(req.0, WINHTTP_QUERY_ETAG)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let bytes = read_response_body(req.0, limit, cancel, deadline)?;
    Ok(ApiFetchResult::Body { bytes, etag })
}

/// Fetches a release package ZIP up to `limit` bytes, following up to 3 redirects
/// strictly to `https://release-assets.githubusercontent.com` (or loopback
/// `http://127.0.0.1:<port>` ONLY when `allow_loopback_http` is enabled).
pub fn fetch_package_bytes(
    initial_url: &str,
    limit: u64,
    allow_loopback_http: bool,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<Option<Vec<u8>>, FetchError> {
    let parsed_init = parse_url(initial_url, allow_loopback_http)?;
    let agent: Vec<u16> = format!("GlideBar/{CURRENT_VERSION}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let access_type = if parsed_init.secure {
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_NO_PROXY
    };
    let session_raw = unsafe {
        WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            access_type,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if session_raw.is_null() {
        return Err(FetchError::Failed("无法初始化网络请求。".to_string()));
    }
    let session = HttpHandle(session_raw);
    let _ = unsafe { WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 30_000) };

    let mut current_url = initial_url.to_string();
    for _ in 0..4 {
        check_abort(cancel, deadline)?;
        let parsed = parse_url(&current_url, allow_loopback_http)?;
        let conn_raw =
            unsafe { WinHttpConnect(session.0, PCWSTR(parsed.host.as_ptr()), parsed.port, 0) };
        if conn_raw.is_null() {
            return Err(FetchError::Failed("无法连接到 GitHub 服务器。".to_string()));
        }
        let conn = HttpHandle(conn_raw);

        let req_flags = if parsed.secure {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let req_raw = unsafe {
            WinHttpOpenRequest(
                conn.0,
                w!("GET"),
                PCWSTR(parsed.path.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                ptr::null(),
                req_flags,
            )
        };
        if req_raw.is_null() {
            return Err(FetchError::Failed("无法创建网络请求。".to_string()));
        }
        let req = HttpHandle(req_raw);

        // Disable cookies and automatic redirects so every redirect is explicitly validated.
        let disable_flags: u32 = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
        unsafe {
            let _ = WinHttpSetOption(
                Some(req.0),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&disable_flags.to_ne_bytes()),
            );
        }

        if unsafe { WinHttpSendRequest(req.0, None, None, 0, 0, 0) }.is_err() {
            check_abort(cancel, deadline)?;
            return Err(FetchError::Failed("发送网络请求失败，请检查网络连接。".to_string()));
        }
        if unsafe { WinHttpReceiveResponse(req.0, ptr::null_mut()) }.is_err() {
            check_abort(cancel, deadline)?;
            return Err(FetchError::Failed("读取服务器响应失败，请稍后重试。".to_string()));
        }

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if unsafe {
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut c_void),
                &mut status_len,
                ptr::null_mut(),
            )
        }
        .is_err()
        {
            return Err(FetchError::Failed("无法读取 HTTP 状态码。".to_string()));
        }

        if (300..400).contains(&status) {
            let loc = query_header_string(req.0, WINHTTP_QUERY_LOCATION)
                .ok_or_else(|| FetchError::Failed("更新包的下载地址不在允许范围内。".to_string()))?;
            let loopback_ok = allow_loopback_http && parse_loopback_test_url(&loc).is_some();
            if !loopback_ok {
                validate_redirect_url(&loc).map_err(FetchError::Failed)?;
            }
            current_url = loc;
            continue;
        }
        if status == 403 || status == 429 {
            return Err(FetchError::Failed(
                "GitHub 暂时限制了访问，请稍后重试。".to_string(),
            ));
        }
        if !(200..300).contains(&status) {
            return Err(FetchError::Failed(format!("GitHub 返回状态码 {status}。")));
        }

        let out = read_response_body(req.0, limit, cancel, deadline)?;
        return Ok(Some(out));
    }

    Err(FetchError::Failed("下载重定向次数过多。".to_string()))
}

fn read_response_body(
    req: *mut c_void,
    limit: u64,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<Vec<u8>, FetchError> {
    if let Some(cl_str) = query_header_string(req, WINHTTP_QUERY_CONTENT_LENGTH) {
        if let Ok(cl) = cl_str.trim().parse::<u64>() {
            if cl > limit {
                return Err(FetchError::Failed(
                    "GitHub 返回的文件超出大小限制。".to_string(),
                ));
            }
        }
    }

    let mut out = Vec::new();
    loop {
        check_abort(cancel, deadline)?;
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(req, &mut avail) }.is_err() {
            return Err(FetchError::Failed("下载数据中断，请稍后重试。".to_string()));
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(65536);
        if (out.len() as u64).saturating_add(to_read as u64) > limit {
            return Err(FetchError::Failed("下载内容超出大小限制。".to_string()));
        }
        let start = out.len();
        out.resize(start + to_read, 0);
        let mut read_bytes: u32 = 0;
        if unsafe {
            WinHttpReadData(
                req,
                out[start..].as_mut_ptr() as *mut c_void,
                to_read as u32,
                &mut read_bytes,
            )
        }
        .is_err()
        {
            return Err(FetchError::Failed("下载数据失败，请稍后重试。".to_string()));
        }
        out.truncate(start + read_bytes as usize);
        if read_bytes == 0 {
            break;
        }
    }
    Ok(out)
}

fn check_abort(cancel: &AtomicBool, deadline: Instant) -> Result<(), FetchError> {
    if cancel.load(Ordering::Acquire) {
        return Err(FetchError::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(FetchError::TimedOut);
    }
    Ok(())
}

fn query_header_string(req: *mut c_void, query: u32) -> Option<String> {
    let mut bytes_len: u32 = 0;
    let _ = unsafe {
        WinHttpQueryHeaders(
            req,
            query,
            PCWSTR::null(),
            None,
            &mut bytes_len,
            ptr::null_mut(),
        )
    };
    if bytes_len == 0 || bytes_len > 32768 {
        return None;
    }
    let mut buf = vec![0u16; (bytes_len as usize + 1) / 2];
    unsafe {
        WinHttpQueryHeaders(
            req,
            query,
            PCWSTR::null(),
            Some(buf.as_mut_ptr() as *mut c_void),
            &mut bytes_len,
            ptr::null_mut(),
        )
        .ok()?;
    }
    let chars = (bytes_len as usize) / 2;
    let slice = &buf[..chars.min(buf.len())];
    let trimmed = slice
        .iter()
        .position(|&c| c == 0)
        .map_or(slice, |i| &slice[..i]);
    Some(String::from_utf16_lossy(trimmed))
}

/// Default 2-minute deadline matching original GlideBar update session timeout.
pub fn session_deadline() -> Instant {
    Instant::now() + Duration::from_secs(120)
}

/// Fetches a Windhawk runtime manifest or official GitHub Release installer
/// over HTTPS with strict host allowlisting (`is_allowed_runtime_download_url`)
/// and optional `(downloaded_bytes, total_bytes)` progress callbacks.
pub fn fetch_runtime_bytes(
    initial_url: &str,
    limit: u64,
    allow_redirects: bool,
    cancel: &AtomicBool,
    deadline: Instant,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<Option<Vec<u8>>, FetchError> {
    use glidebar_core::runtime::is_allowed_runtime_download_url;

    if !is_allowed_runtime_download_url(initial_url) {
        return Err(FetchError::Failed("运行时下载地址不在官方信任域内。".to_string()));
    }
    let agent: Vec<u16> = format!("GlideBar/{CURRENT_VERSION}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let session_raw = unsafe {
        WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if session_raw.is_null() {
        return Err(FetchError::Failed("无法初始化网络请求。".to_string()));
    }
    let session = HttpHandle(session_raw);
    let _ = unsafe { WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 30_000) };

    let mut current_url = initial_url.to_string();
    for _ in 0..5 {
        check_abort(cancel, deadline)?;
        let parsed = parse_https_url(&current_url)?;
        let conn_raw =
            unsafe { WinHttpConnect(session.0, PCWSTR(parsed.host.as_ptr()), parsed.port, 0) };
        if conn_raw.is_null() {
            return Err(FetchError::Failed("无法连接到 GitHub 服务器。".to_string()));
        }
        let conn = HttpHandle(conn_raw);

        let req_raw = unsafe {
            WinHttpOpenRequest(
                conn.0,
                w!("GET"),
                PCWSTR(parsed.path.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        };
        if req_raw.is_null() {
            return Err(FetchError::Failed("无法创建网络请求。".to_string()));
        }
        let req = HttpHandle(req_raw);

        let disable_flags: u32 = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
        unsafe {
            let _ = WinHttpSetOption(
                Some(req.0),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&disable_flags.to_ne_bytes()),
            );
        }

        let headers = if !allow_redirects {
            "Accept: application/vnd.github+json\r\n"
        } else {
            ""
        };
        let header_slice: Vec<u16> = headers.encode_utf16().collect();
        let send_ok = unsafe {
            WinHttpSendRequest(
                req.0,
                if header_slice.is_empty() {
                    None
                } else {
                    Some(&header_slice)
                },
                None,
                0,
                0,
                0,
            )
        };
        if send_ok.is_err() {
            check_abort(cancel, deadline)?;
            return Err(FetchError::Failed("发送网络请求失败，请检查网络连接。".to_string()));
        }
        if unsafe { WinHttpReceiveResponse(req.0, ptr::null_mut()) }.is_err() {
            check_abort(cancel, deadline)?;
            return Err(FetchError::Failed("读取服务器响应失败，请稍后重试。".to_string()));
        }

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if unsafe {
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut c_void),
                &mut status_len,
                ptr::null_mut(),
            )
        }
        .is_err()
        {
            return Err(FetchError::Failed("无法读取 HTTP 状态码。".to_string()));
        }

        if status == 404 && !allow_redirects {
            return Ok(None);
        }
        if (300..400).contains(&status) && allow_redirects {
            let loc = query_header_string(req.0, WINHTTP_QUERY_LOCATION)
                .ok_or_else(|| FetchError::Failed("运行时安装包重定向地址缺失。".to_string()))?;
            if !is_allowed_runtime_download_url(&loc) {
                return Err(FetchError::Failed(
                    "运行时安装包重定向地址不在官方信任域内。".to_string(),
                ));
            }
            current_url = loc;
            continue;
        }
        if status == 403 || status == 429 {
            return Err(FetchError::Failed(
                "GitHub 暂时限制了访问，请稍后重试。".to_string(),
            ));
        }
        if !(200..300).contains(&status) {
            return Err(FetchError::Failed(format!("服务器返回状态码 {status}。")));
        }

        let total_len = query_header_string(req.0, WINHTTP_QUERY_CONTENT_LENGTH)
            .and_then(|s| s.trim().parse::<u64>().ok());
        if let Some(cl) = total_len {
            if cl > limit {
                return Err(FetchError::Failed("下载文件超出大小限制。".to_string()));
            }
        }

        let mut out = Vec::new();
        let mut last_tick = Instant::now() - Duration::from_secs(1);
        loop {
            check_abort(cancel, deadline)?;
            let mut avail: u32 = 0;
            if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) }.is_err() {
                return Err(FetchError::Failed("下载数据中断，请稍后重试。".to_string()));
            }
            if avail == 0 {
                break;
            }
            let to_read = (avail as usize).min(65536);
            if (out.len() as u64).saturating_add(to_read as u64) > limit {
                return Err(FetchError::Failed("下载内容超出大小限制。".to_string()));
            }
            let start = out.len();
            out.resize(start + to_read, 0);
            let mut read_bytes: u32 = 0;
            if unsafe {
                WinHttpReadData(
                    req.0,
                    out[start..].as_mut_ptr() as *mut c_void,
                    to_read as u32,
                    &mut read_bytes,
                )
            }
            .is_err()
            {
                return Err(FetchError::Failed("下载数据失败，请稍后重试。".to_string()));
            }
            out.truncate(start + read_bytes as usize);
            if read_bytes == 0 {
                break;
            }
            if last_tick.elapsed() >= Duration::from_millis(200) {
                last_tick = Instant::now();
                on_progress(out.len() as u64, total_len);
            }
        }
        on_progress(out.len() as u64, total_len);
        return Ok(Some(out));
    }

    Err(FetchError::Failed("下载重定向次数过多。".to_string()))
}
