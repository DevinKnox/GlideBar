//! GitHub Releases parsing, cryptographic package verification, and atomic
//! self-update installation with rollback on failure.

use crate::distribution::{ALLOWED_ASSET_HOST, APP_NAME, CURRENT_VERSION, FILES, PACKAGE_NAME, SemVer};
use crate::pe_version::read_pe_version_info;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zip::ZipArchive;

/// Maximum allowed size of `GlideBar-win-x64.zip` download (64 MiB).
pub const MAX_PACKAGE_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum allowed extracted total size of manifest files (128 MiB).
pub const MAX_EXTRACTED_BYTES: u64 = 128 * 1024 * 1024;
/// Maximum allowed GitHub Releases API JSON payload (2 MiB).
pub const MAX_API_BYTES: u64 = 2 * 1024 * 1024;
/// Background update check cadence: every 2 hours (7,200,000 ms).
pub const UPDATE_CHECK_INTERVAL_MS: u32 = 2 * 60 * 60 * 1000;

/// Three-state + hidden model for the titlebar right-side two-click upgrade pill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TitlebarUpgradeState {
    /// No newer release available — completely hidden from titlebar & UIA.
    Hidden,
    /// Newer release found, not yet downloaded (`↑ 升级 vX.Y.Z`). First click downloads.
    Available { tag: String },
    /// Async download in progress (`↓ 下载中…`). Non-interactive to prevent duplicate clicks.
    Downloading { tag: String },
    /// Package downloaded & verified (`安装 vX.Y.Z`). Second click stops, installs, and relaunches.
    ReadyToInstall { tag: String },
}

/// Action triggered by clicking the titlebar upgrade pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitlebarUpgradeAction {
    None,
    StartDownload,
    InstallAndRelaunch,
}

impl TitlebarUpgradeState {
    /// Pure derivation from release/download coordinator state.
    pub fn derive(available_tag: Option<&str>, downloading: bool, downloaded: bool) -> Self {
        let Some(tag) = available_tag else {
            return Self::Hidden;
        };
        if downloading {
            Self::Downloading {
                tag: tag.to_string(),
            }
        } else if downloaded {
            Self::ReadyToInstall {
                tag: tag.to_string(),
            }
        } else {
            Self::Available {
                tag: tag.to_string(),
            }
        }
    }

    /// Strict two-click action transition:
    /// - Click #1 (`Available`) -> `StartDownload`
    /// - During `Downloading` -> `None` (no duplicate downloads)
    /// - Click #2 (`ReadyToInstall`) -> `InstallAndRelaunch`
    pub const fn click_action(&self) -> TitlebarUpgradeAction {
        match self {
            Self::Available { .. } => TitlebarUpgradeAction::StartDownload,
            Self::ReadyToInstall { .. } => TitlebarUpgradeAction::InstallAndRelaunch,
            Self::Hidden | Self::Downloading { .. } => TitlebarUpgradeAction::None,
        }
    }

    pub const fn is_visible(&self) -> bool {
        !matches!(self, Self::Hidden)
    }

    pub const fn is_enabled(&self) -> bool {
        matches!(self, Self::Available { .. } | Self::ReadyToInstall { .. })
    }

    /// Display & UIA accessible label for the pill (rendered alongside its vector glyph).
    pub fn label(&self) -> String {
        match self {
            Self::Hidden => String::new(),
            Self::Available { tag } => format!("升级 {tag}"),
            Self::Downloading { .. } => "下载中…".to_string(),
            Self::ReadyToInstall { tag } => format!("安装 {tag}"),
        }
    }
}

/// Strictly validates a local loopback test override URL (`GLIDEBAR_TEST_RELEASES_URL`).
///
/// Only accepts `http://127.0.0.1:<port>...` with a valid non-zero TCP port and
/// no userinfo (`@`). Any non-loopback host or non-HTTP scheme is ignored.
pub fn parse_loopback_test_url(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("http://127.0.0.1:")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let port: u16 = authority.parse().ok()?;
    if port == 0 {
        return None;
    }
    Some(trimmed)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Asset {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: i64,
    pub digest: Option<String>,
    #[serde(default)]
    pub browser_download_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub draft: bool,
    pub prerelease: bool,
    pub assets: Vec<Asset>,
}

impl Release {
    /// Parses a GitHub Releases `/releases/latest` JSON payload.
    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        serde_json::from_slice(bytes).map_err(|_| "无法解析 GitHub 发布信息。".to_string())
    }

    /// Validates that this release is a non-draft, non-prerelease with strict `vX.Y.Z` tag.
    pub fn version(&self) -> Result<SemVer, String> {
        if self.draft || self.prerelease {
            return Err("GitHub 正式版的版本标签不符合 v主版本.次版本.修订号 格式。".to_string());
        }
        SemVer::parse_tag(&self.tag_name).ok_or_else(|| {
            "GitHub 正式版的版本标签不符合 v主版本.次版本.修订号 格式。".to_string()
        })
    }

    /// Returns the unique `GlideBar-win-x64.zip` asset after validating size and SHA-256 digest format.
    pub fn package_asset(&self) -> Result<&Asset, String> {
        let mut matches = self.assets.iter().filter(|a| a.name == PACKAGE_NAME);
        let asset = match (matches.next(), matches.next()) {
            (Some(a), None) => a,
            _ => return Err("发布包或 GitHub SHA-256 校验信息不可用。".to_string()),
        };
        if asset.size < 1 || asset.size as u64 > MAX_PACKAGE_BYTES {
            return Err("发布包或 GitHub SHA-256 校验信息不可用。".to_string());
        }
        let digest = asset
            .digest
            .as_deref()
            .ok_or("发布包或 GitHub SHA-256 校验信息不可用。")?;
        let hex = digest
            .strip_prefix("sha256:")
            .ok_or("发布包或 GitHub SHA-256 校验信息不可用。")?;
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("发布包或 GitHub SHA-256 校验信息不可用。".to_string());
        }
        Ok(asset)
    }

    /// Builds the official GitHub Releases download URL for the package asset.
    pub fn download_url(&self) -> Result<String, String> {
        self.download_url_for(None)
    }

    /// Builds the package download URL. In production (`loopback_test_api == None`),
    /// always returns the pinned official GitHub Releases HTTPS URL. When running
    /// against a validated local `http://127.0.0.1:<port>` mock API, allows a
    /// matching loopback `browser_download_url` (or derives `<origin>/download/<tag>/<pkg>`).
    pub fn download_url_for(&self, loopback_test_api: Option<&str>) -> Result<String, String> {
        let _ = self.version()?;
        let asset = self.package_asset()?;
        if let Some(api_url) = loopback_test_api.and_then(parse_loopback_test_url) {
            if let Some(custom) = asset
                .browser_download_url
                .as_deref()
                .and_then(parse_loopback_test_url)
            {
                return Ok(custom.to_string());
            }
            let rest = &api_url["http://".len()..];
            let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
            return Ok(format!(
                "http://{authority}/download/{}/{}",
                self.tag_name, PACKAGE_NAME
            ));
        }
        Ok(format!(
            "{}/download/{}/{}",
            crate::distribution::RELEASES_PAGE,
            self.tag_name,
            PACKAGE_NAME
        ))
    }
}

/// Validates that a redirect target URL during package download is strictly an HTTPS URL
/// on `release-assets.githubusercontent.com` using the default port and no userinfo.
pub fn validate_redirect_url(url: &str) -> Result<(), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or("更新包的下载地址不在允许范围内。")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err("更新包的下载地址不在允许范围内。".to_string());
    }
    let (host, port_ok) = match authority.split_once(':') {
        Some((h, port)) => (h, port == "443"),
        None => (authority, true),
    };
    if !port_ok || !host.eq_ignore_ascii_case(ALLOWED_ASSET_HOST) {
        return Err("更新包的下载地址不在允许范围内。".to_string());
    }
    Ok(())
}

/// Computes lowercase hex SHA-256 string prefixed with `sha256:`.
pub fn sha256_digest(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    let mut out = String::with_capacity(7 + 64);
    out.push_str("sha256:");
    for b in hash {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Verifies byte length and SHA-256 digest against the GitHub Release asset metadata.
pub fn verify_package(bytes: &[u8], asset: &Asset) -> Result<(), String> {
    let expected = asset
        .digest
        .as_deref()
        .ok_or("发布包或 GitHub SHA-256 校验信息不可用。")?;
    if bytes.len() as i64 != asset.size {
        return Err("更新包校验失败，已停止安装。".to_string());
    }
    let actual = sha256_digest(bytes);
    if !actual.eq_ignore_ascii_case(expected) {
        return Err("更新包校验失败，已停止安装。".to_string());
    }
    Ok(())
}

/// Validates release eligibility before replacement (must be strictly newer than `CURRENT_VERSION`).
pub fn validate_install_release(release: &Release, bytes: &[u8]) -> Result<SemVer, String> {
    let version = release.version()?;
    if version <= CURRENT_VERSION {
        return Err("只能安装较新的正式版。".to_string());
    }
    let asset = release.package_asset()?;
    verify_package(bytes, asset)?;
    Ok(version)
}

/// Generates a 32-hex-character unique staging folder suffix.
fn generate_hex_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let mut hasher = Sha256::new();
    hasher.update(nanos.to_le_bytes());
    hasher.update(pid.to_le_bytes());
    let addr = (&nanos as *const u128) as usize;
    hasher.update(addr.to_le_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(32);
    for b in &digest[..16] {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Extracts strictly the manifest files from `bytes`, verifies the extracted
/// `GlideBar.exe` PE product name and version, and atomically swaps files in `root`
/// with full rollback if any file move fails (e.g., locked by another process).
pub fn replace_package(root: &Path, bytes: &[u8], expected: SemVer) -> Result<(), String> {
    let data_dir = root.join("data");
    let stage = data_dir.join(format!("update-{}", generate_hex_id()));
    let backup = stage.join("previous");
    fs::create_dir_all(&stage).map_err(|e| format!("无法创建更新暂存目录：{e}"))?;

    let mut moved: Vec<(String, bool)> = Vec::new(); // (relative_path, had_existing_target)
    let result: Result<(), String> = (|| {
        // 1. Extract strictly the manifest files from the zip archive.
        let mut archive = ZipArchive::new(Cursor::new(bytes))
            .map_err(|_| "发布包损坏或不是有效的 ZIP 压缩包。".to_string())?;
        let mut total: u64 = 0;
        for &relative in FILES {
            let mut entry = archive
                .by_name(relative)
                .map_err(|_| "发布包缺少文件或超出大小限制。".to_string())?;
            total = total.saturating_add(entry.size());
            if total > MAX_EXTRACTED_BYTES {
                return Err("发布包缺少文件或超出大小限制。".to_string());
            }
            let out_path = stage.join(relative);
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("无法创建更新目录：{e}"))?;
            }
            let mut buf = Vec::with_capacity(entry.size().min(16 * 1024 * 1024) as usize);
            entry
                .by_ref()
                .take(MAX_EXTRACTED_BYTES + 1)
                .read_to_end(&mut buf)
                .map_err(|_| "无法解压发布包中的文件。".to_string())?;
            if buf.len() as u64 != entry.size() {
                return Err("发布包文件大小校验失败。".to_string());
            }
            fs::write(&out_path, &buf).map_err(|e| format!("无法写入暂存文件：{e}"))?;
        }

        // 2. Verify extracted GlideBar.exe PE identity and version.
        let exe_bytes = fs::read(stage.join("GlideBar.exe"))
            .map_err(|_| "发布包缺少 GlideBar.exe。".to_string())?;
        let pe = read_pe_version_info(&exe_bytes)
            .map_err(|_| "程序版本与 GitHub 发布标签不匹配。".to_string())?;
        let name_ok = pe.product_name.as_deref() == Some(APP_NAME)
            || pe.internal_name.as_deref() == Some(APP_NAME);
        if !name_ok || pe.file_version != expected {
            return Err("程序版本与 GitHub 发布标签不匹配。".to_string());
        }

        // 3. Same-volume rename swap; GlideBar.exe is last in FILES.
        for &relative in FILES {
            let target = root.join(relative);
            let old = backup.join(relative);
            let staged = stage.join(relative);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("无法创建目标目录：{e}"))?;
            }
            let had_existing = target.exists();
            if had_existing {
                if let Some(parent) = old.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("无法创建备份目录：{e}"))?;
                }
                fs::rename(&target, &old)
                    .map_err(|e| format!("无法替换文件 {relative}（可能正被占用）：{e}"))?;
            }
            moved.push((relative.to_string(), had_existing));
            if let Err(e) = fs::rename(&staged, &target) {
                return Err(format!("无法移动更新文件 {relative}：{e}"));
            }
        }
        Ok(())
    })();

    if let Err(err) = result {
        // Roll back every moved file in reverse order.
        let mut rollback_ok = true;
        while let Some((relative, had_existing)) = moved.pop() {
            let target = root.join(&relative);
            let staged = stage.join(&relative);
            let old = backup.join(&relative);
            if target.exists() {
                if fs::rename(&target, &staged).is_err() {
                    rollback_ok = false;
                    continue;
                }
            }
            if had_existing && old.exists() {
                if fs::rename(&old, &target).is_err() {
                    rollback_ok = false;
                }
            }
        }
        if rollback_ok {
            let _ = fs::remove_dir_all(&stage);
        }
        return Err(err);
    }

    // Keep backup until next startup because the old running GlideBar.exe may still be mapped.
    fs::write(stage.join("installed"), expected.to_string())
        .map_err(|e| format!("无法记录安装标记：{e}"))?;
    Ok(())
}

/// Cleans up completed `data/update-<32hex>` backup directories from a prior update.
/// Skips symlinks/reparse points for safety.
pub fn clear_previous(root: &Path) {
    let data = root.join("data");
    let Ok(entries) = fs::read_dir(&data) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(hex) = name.strip_prefix("update-") else {
            continue;
        };
        if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        if !path.join("installed").is_file() {
            continue;
        }
        if is_reparse_or_symlink(&path) {
            continue;
        }
        let _ = fs::remove_dir_all(&path);
    }
}

fn is_reparse_or_symlink(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return true;
    };
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

/// Computes the install root directory from the executable path, defaulting to `.`.
pub fn root_from_exe(exe_path: &Path) -> PathBuf {
    exe_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe_version::build_synthetic_pe;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn make_test_zip(product: &str, version: SemVer) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            for &file in FILES {
                zip.start_file(file, opts).unwrap();
                if file == "GlideBar.exe" {
                    zip.write_all(&build_synthetic_pe(product, version)).unwrap();
                } else {
                    zip.write_all(format!("payload-for-{file}-v{version}").as_bytes())
                        .unwrap();
                }
            }
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn release_validation_and_redirect_policy() {
        assert!(validate_redirect_url(
            "https://release-assets.githubusercontent.com/github-production-release-asset/foo"
        )
        .is_ok());
        assert!(validate_redirect_url("https://release-assets.githubusercontent.com:443/x").is_ok());
        assert!(validate_redirect_url("http://release-assets.githubusercontent.com/x").is_err());
        assert!(validate_redirect_url("https://evil.example.com/x").is_err());
        assert!(validate_redirect_url("https://user@release-assets.githubusercontent.com/x").is_err());
        assert!(validate_redirect_url("https://release-assets.githubusercontent.com:8443/x").is_err());

        let json = br#"{
            "tag_name": "v1.0.1",
            "draft": false,
            "prerelease": false,
            "assets": [{
                "name": "GlideBar-win-x64.zip",
                "size": 1024,
                "digest": "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
            }]
        }"#;
        let rel = Release::from_json(json).unwrap();
        assert_eq!(rel.version().unwrap(), SemVer::new(1, 0, 1));
        assert_eq!(rel.package_asset().unwrap().size, 1024);
    }

    #[test]
    fn verify_and_replace_package_preserves_data_and_clears_previous() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        // Populate initial v1.0.0 installation + user settings + debug symbols
        for &file in FILES {
            let p = root.join(file);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&p, b"old-content").unwrap();
        }
        let user_settings = root.join("data/settings.json");
        fs::create_dir_all(user_settings.parent().unwrap()).unwrap();
        fs::write(&user_settings, br#"{"Edge":16}"#).unwrap();
        let symbols_file = root.join("work/portable/AppData/Engine/Symbols/taskbar.pdb");
        fs::create_dir_all(symbols_file.parent().unwrap()).unwrap();
        fs::write(&symbols_file, b"pdb-bytes").unwrap();

        let next_ver = SemVer::new(1, 0, 1);
        let zip_bytes = make_test_zip("GlideBar", next_ver);
        let asset = Asset {
            name: PACKAGE_NAME.to_string(),
            size: zip_bytes.len() as i64,
            digest: Some(sha256_digest(&zip_bytes)),
            browser_download_url: None,
        };

        // Valid verification passes; single flipped bit is rejected.
        verify_package(&zip_bytes, &asset).unwrap();
        let mut corrupted = zip_bytes.clone();
        corrupted[0] ^= 1;
        assert!(verify_package(&corrupted, &asset).is_err());

        // Mismatched version is rejected cleanly without touching files.
        assert!(replace_package(root, &zip_bytes, SemVer::new(1, 0, 2)).is_err());
        assert_eq!(fs::read(root.join("GlideBar.exe")).unwrap(), b"old-content");

        // Mismatched product name is rejected.
        let wrong_name = make_test_zip("OtherApp", next_ver);
        assert!(replace_package(root, &wrong_name, next_ver).is_err());

        // Valid replacement succeeds and preserves user settings & symbols.
        replace_package(root, &zip_bytes, next_ver).unwrap();
        assert_eq!(fs::read(&user_settings).unwrap(), br#"{"Edge":16}"#);
        assert_eq!(fs::read(&symbols_file).unwrap(), b"pdb-bytes");
        let installed_pe = read_pe_version_info(&fs::read(root.join("GlideBar.exe")).unwrap()).unwrap();
        assert_eq!(installed_pe.file_version, next_ver);

        // Next startup clears update-* folder.
        clear_previous(root);
        let leftovers: Vec<_> = fs::read_dir(root.join("data"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("update-"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn rollback_restores_all_files_on_mid_swap_failure() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        for &file in FILES {
            let p = root.join(file);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&p, format!("v1-{file}")).unwrap();
        }

        let next_ver = SemVer::new(1, 0, 1);
        let zip_bytes = make_test_zip("GlideBar", next_ver);

        // Test 1: missing entry in zip leaves every installed file completely untouched
        let mut incomplete = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut incomplete);
            let opts = SimpleFileOptions::default();
            zip.start_file(FILES[0], opts).unwrap();
            zip.write_all(b"partial").unwrap();
            zip.finish().unwrap();
        }
        assert!(replace_package(root, incomplete.get_ref(), next_ver).is_err());
        for &file in FILES {
            assert_eq!(fs::read_to_string(root.join(file)).unwrap(), format!("v1-{file}"));
        }

        // Test 2: mid-swap rename failure via non-writable Mods/64 directory (Unix)
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked_dir = root.join("work/portable/AppData/Engine/Mods/64");
            let orig_perm = fs::metadata(&locked_dir).unwrap().permissions();
            fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o555)).unwrap();
            let err = replace_package(root, &zip_bytes, next_ver);
            fs::set_permissions(&locked_dir, orig_perm).unwrap();
            assert!(err.is_err(), "expected mid-swap rename failure");
            // Every single file swapped BEFORE Mods/64/glidebar.dll must be restored to v1!
            for &file in FILES {
                assert_eq!(
                    fs::read_to_string(root.join(file)).unwrap(),
                    format!("v1-{file}"),
                    "file {file} was not rolled back"
                );
            }
            // Staging folder must also have been cleaned up after successful rollback.
            let data_dir = root.join("data");
            if data_dir.exists() {
                let leftovers: Vec<_> = fs::read_dir(&data_dir).unwrap().flatten().collect();
                assert!(leftovers.is_empty(), "leftover staging dirs: {leftovers:?}");
            }
        }
    }

    #[test]
    fn titlebar_upgrade_state_machine_enforces_two_click_flow() {
        // 0. No newer release -> Hidden, not visible, not enabled, click does nothing.
        let hidden = TitlebarUpgradeState::derive(None, false, false);
        assert_eq!(hidden, TitlebarUpgradeState::Hidden);
        assert!(!hidden.is_visible());
        assert!(!hidden.is_enabled());
        assert_eq!(hidden.click_action(), TitlebarUpgradeAction::None);
        assert_eq!(hidden.label(), "");

        // 1. Newer release discovered -> Available (`升级 v1.1.0`), Click #1 starts download.
        let avail = TitlebarUpgradeState::derive(Some("v1.1.0"), false, false);
        assert_eq!(
            avail,
            TitlebarUpgradeState::Available {
                tag: "v1.1.0".to_string()
            }
        );
        assert!(avail.is_visible());
        assert!(avail.is_enabled());
        assert_eq!(avail.click_action(), TitlebarUpgradeAction::StartDownload);
        assert_eq!(avail.label(), "升级 v1.1.0");

        // 2. Download in flight -> Downloading (`下载中…`), disabled to prevent duplicate clicks.
        let dl = TitlebarUpgradeState::derive(Some("v1.1.0"), true, false);
        assert_eq!(
            dl,
            TitlebarUpgradeState::Downloading {
                tag: "v1.1.0".to_string()
            }
        );
        assert!(dl.is_visible());
        assert!(!dl.is_enabled());
        assert_eq!(dl.click_action(), TitlebarUpgradeAction::None);
        assert_eq!(dl.label(), "下载中…");

        // 2b. Download failed -> downloading becomes false while release remains -> falls back to Available.
        let retry = TitlebarUpgradeState::derive(Some("v1.1.0"), false, false);
        assert_eq!(retry, avail);

        // 3. Download succeeded -> ReadyToInstall (`安装 v1.1.0`), Click #2 installs & relaunches.
        let ready = TitlebarUpgradeState::derive(Some("v1.1.0"), false, true);
        assert_eq!(
            ready,
            TitlebarUpgradeState::ReadyToInstall {
                tag: "v1.1.0".to_string()
            }
        );
        assert!(ready.is_visible());
        assert!(ready.is_enabled());
        assert_eq!(
            ready.click_action(),
            TitlebarUpgradeAction::InstallAndRelaunch
        );
        assert_eq!(ready.label(), "安装 v1.1.0");
    }

    #[test]
    fn loopback_test_url_only_accepts_127_0_0_1_http_with_valid_port() {
        assert_eq!(
            parse_loopback_test_url("http://127.0.0.1:18080/releases/latest"),
            Some("http://127.0.0.1:18080/releases/latest")
        );
        assert_eq!(
            parse_loopback_test_url("  http://127.0.0.1:8080/latest  "),
            Some("http://127.0.0.1:8080/latest")
        );
        // Reject non-loopback hosts, HTTPS, localhost, userinfo, and invalid ports
        assert!(parse_loopback_test_url("https://127.0.0.1:8080/latest").is_none());
        assert!(parse_loopback_test_url("http://localhost:8080/latest").is_none());
        assert!(parse_loopback_test_url("http://192.168.1.2:8080/latest").is_none());
        assert!(parse_loopback_test_url("https://evil.example/latest").is_none());
        assert!(parse_loopback_test_url("http://127.0.0.1:0/latest").is_none());
        assert!(parse_loopback_test_url("http://127.0.0.1:80@evil.com/latest").is_none());
        assert!(parse_loopback_test_url("http://127.0.0.1/latest").is_none());

        // Release::download_url_for honors loopback browser_download_url ONLY when test API is loopback
        let json = br#"{
            "tag_name": "v1.1.0",
            "draft": false,
            "prerelease": false,
            "assets": [{
                "name": "GlideBar-win-x64.zip",
                "size": 1024,
                "digest": "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "browser_download_url": "http://127.0.0.1:18080/pkg/GlideBar-win-x64.zip"
            }]
        }"#;
        let rel = Release::from_json(json).unwrap();
        // Production (no loopback override) ignores browser_download_url and uses pinned GitHub URL!
        assert_eq!(
            rel.download_url_for(None).unwrap(),
            "https://github.com/DevinKnox/GlideBar/releases/download/v1.1.0/GlideBar-win-x64.zip"
        );
        // Loopback test mode uses loopback browser_download_url
        assert_eq!(
            rel.download_url_for(Some("http://127.0.0.1:18080/releases/latest"))
                .unwrap(),
            "http://127.0.0.1:18080/pkg/GlideBar-win-x64.zip"
        );
    }
}
