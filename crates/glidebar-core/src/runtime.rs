//! Portable Windhawk runtime manifest, NSIS extraction, static PE export
//! preflight, atomic backup/rollback, and startup failure attribution.

use crate::distribution::{SemVer, REPOSITORY};
use crate::pe_version::{read_pe_exports, read_pe_version_info, PeArch};
use crate::state::ModInitError;
use nsis::NsisInstaller;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Baseline Windhawk portable runtime bundled with GlideBar 1.0.0.
pub const BASELINE_WINDHAWK_VERSION: SemVer = SemVer::new(1, 7, 3);

/// CI-verified runtime manifest hosted in this repository.
pub const RUNTIME_MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/DevinKnox/GlideBar/master/runtime-manifest.json";

/// Official upstream Windhawk latest stable release API.
pub const WINDHAWK_RELEASES_API: &str =
    "https://api.github.com/repos/ramensoftware/windhawk/releases/latest";

/// Official Windhawk releases page for human inspection.
pub const WINDHAWK_RELEASES_PAGE: &str = "https://github.com/ramensoftware/windhawk/releases";

/// Maximum manifest / upstream API JSON response size (256 KiB).
pub const MAX_RUNTIME_API_BYTES: u64 = 256 * 1024;

/// Maximum Windhawk installer download size (200 MiB).
pub const MAX_RUNTIME_INSTALLER_BYTES: u64 = 200 * 1024 * 1024;

/// Core 64-bit `windhawk.dll` exports dynamically resolved by `glidebar.dll`.
pub const REQUIRED_EXPORTS_64: &[&str] = &[
    "InternalWh_IsLogEnabled",
    "InternalWh_Log",
    "InternalWh_GetIntSetting",
    "InternalWh_HookSymbols",
    "InternalWh_Disasm",
];

/// Required per-architecture files under `Engine/<subdir>/`.
pub const REQUIRED_ENGINE_ARCH_FILES: &[&str] = &[
    "32/windhawk.dll",
    "32/msdia140_windhawk.dll",
    "32/symsrv_windhawk.dll",
    "32/symsrv.yes",
    "64/windhawk.dll",
    "64/msdia140_windhawk.dll",
    "64/symsrv_windhawk.dll",
    "64/symsrv.yes",
];

/// Portable Windhawk application configuration preserved across runtime upgrades.
pub const PORTABLE_APPLICATION_INI: &str = "[Settings]\r\n\
DisableUpdateCheck=1\r\n\
DontAutoShowToolkit=1\r\n\
DisableToolkitHotkey=1\r\n\
HideTrayIcon=1\r\n\
ModTasksDialogDelay=2147483647\r\n\
SafeMode=0\r\n";

/// Portable Windhawk engine process filter preserved across runtime upgrades.
pub const PORTABLE_PROCESSES_INI: &str = "[Settings]\r\n\
Include=explorer.exe\r\n\
Exclude=*\r\n\
InjectIntoCriticalProcesses=0\r\n\
InjectIntoIncompatiblePrograms=0\r\n\
InjectIntoGames=0\r\n";

/// Portable Windhawk engine storage redirect placed inside `Engine/<subdir>/engine.ini`.
pub const PORTABLE_ENGINE_INI: &str = "[Storage]\r\n\
Portable=1\r\n\
AppDataPath=..\\..\\AppData\\Engine\r\n";

pub fn portable_windhawk_ini(engine_subdir: &str) -> String {
    format!(
        "[Storage]\r\n\
Portable=1\r\n\
EnginePath=Engine\\{engine_subdir}\r\n\
CompilerPath=Compiler\r\n\
UIPath=UI\r\n\
AppDataPath=AppData\r\n"
    )
}

/// Top-level `runtime-manifest.json` schema maintained by GitHub Actions.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeManifest {
    pub schema_version: u32,
    pub windhawk: ManifestWindhawk,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestWindhawk {
    pub version: String,
    pub tag: String,
    #[serde(default)]
    pub installer_asset: String,
    #[serde(default)]
    pub installer_url: String,
    #[serde(default)]
    pub installer_size: u64,
    #[serde(default)]
    pub offline_installer_asset: String,
    #[serde(default)]
    pub offline_installer_url: String,
    #[serde(default)]
    pub offline_installer_size: u64,
    #[serde(default)]
    pub engine_subdir: String,
    #[serde(default)]
    pub verified_at: String,
    #[serde(default)]
    pub verified_by: String,
    #[serde(default)]
    pub required_exports_64: Vec<String>,
}

impl RuntimeManifest {
    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        let parsed: Self =
            serde_json::from_slice(bytes).map_err(|_| "无法解析运行时兼容清单。".to_string())?;
        if parsed.schema_version != 1 {
            return Err(format!(
                "不支持的运行时清单版本（schemaVersion={}）。",
                parsed.schema_version
            ));
        }
        let _ = parsed.version()?;
        let (url, _) = parsed.preferred_download()?;
        if !is_allowed_runtime_download_url(&url) {
            return Err("运行时清单中的下载地址不在官方信任域内。".to_string());
        }
        Ok(parsed)
    }

    pub fn version(&self) -> Result<SemVer, String> {
        SemVer::parse_strict(&self.windhawk.version)
            .or_else(|| SemVer::parse_tag(&self.windhawk.tag))
            .ok_or_else(|| "运行时清单中的版本号格式无效。".to_string())
    }

    /// Prefers the compact ~11 MB `windhawk_setup.exe` (which bundles the full
    /// `windhawk.exe` + `Engine/` binaries without the 131 MB Clang compiler),
    /// falling back to `windhawk_setup_offline.exe`.
    pub fn preferred_download(&self) -> Result<(String, u64), String> {
        if !self.windhawk.installer_url.is_empty() {
            return Ok((
                self.windhawk.installer_url.clone(),
                self.windhawk.installer_size,
            ));
        }
        if !self.windhawk.offline_installer_url.is_empty() {
            return Ok((
                self.windhawk.offline_installer_url.clone(),
                self.windhawk.offline_installer_size,
            ));
        }
        Err("运行时清单缺少可用的官方安装包下载地址。".to_string())
    }
}

/// Official `ramensoftware/windhawk` latest stable release metadata.
#[derive(Debug, Clone, Deserialize)]
pub struct WindhawkRelease {
    pub tag_name: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<WindhawkAsset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WindhawkAsset {
    pub name: String,
    pub size: u64,
    pub browser_download_url: String,
}

impl WindhawkRelease {
    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        let rel: Self = serde_json::from_slice(bytes)
            .map_err(|_| "无法解析 Windhawk 官方发布信息。".to_string())?;
        if rel.draft || rel.prerelease {
            return Err("仅支持从 Windhawk 公开正式版升级运行时。".to_string());
        }
        let _ = rel.version()?;
        Ok(rel)
    }

    pub fn version(&self) -> Result<SemVer, String> {
        SemVer::parse_tag(&self.tag_name)
            .or_else(|| SemVer::parse_strict(&self.tag_name))
            .ok_or_else(|| "Windhawk 官方发布版本号格式无效。".to_string())
    }

    pub fn preferred_asset(&self) -> Result<&WindhawkAsset, String> {
        let pick = self
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("windhawk_setup.exe"))
            .or_else(|| {
                self.assets
                    .iter()
                    .find(|a| a.name.eq_ignore_ascii_case("windhawk_setup_offline.exe"))
            })
            .ok_or_else(|| "Windhawk 发布页未包含可用的官方安装包。".to_string())?;
        if pick.size == 0 || pick.size > MAX_RUNTIME_INSTALLER_BYTES {
            return Err("Windhawk 安装包大小异常。".to_string());
        }
        if !is_allowed_runtime_download_url(&pick.browser_download_url) {
            return Err("Windhawk 安装包地址不在官方信任域内。".to_string());
        }
        Ok(pick)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeSource {
    /// Verified by GlideBar's GitHub Actions workflow in `runtime-manifest.json`.
    VerifiedManifest,
    /// Discovered directly from `ramensoftware/windhawk` releases; still undergoes
    /// full local PE export preflight + backup + health probe rollback.
    UpstreamRelease,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCandidate {
    pub version: SemVer,
    pub tag: String,
    pub download_url: String,
    pub expected_size: u64,
    pub source: RuntimeSource,
}

/// Selects the best upgrade candidate strictly newer than `current`:
/// 1. Prefers the CI-verified `runtime-manifest.json` version when newer than `current`
///    (and at least as new as upstream, or when upstream wasn't fetched).
/// 2. Falls back to upstream `ramensoftware/windhawk` if the manifest doesn't cover
///    the newest release yet — local PE export preflight still guards installation.
pub fn select_runtime_candidate(
    current: SemVer,
    manifest: Option<&RuntimeManifest>,
    upstream: Option<&WindhawkRelease>,
) -> Option<RuntimeCandidate> {
    let manifest_cand = manifest.and_then(|m| {
        let ver = m.version().ok()?;
        let (url, size) = m.preferred_download().ok()?;
        if !is_allowed_runtime_download_url(&url) {
            return None;
        }
        Some(RuntimeCandidate {
            version: ver,
            tag: if m.windhawk.tag.is_empty() {
                format!("v{ver}")
            } else {
                m.windhawk.tag.clone()
            },
            download_url: url,
            expected_size: size,
            source: RuntimeSource::VerifiedManifest,
        })
    });

    let upstream_cand = upstream.and_then(|u| {
        let ver = u.version().ok()?;
        let asset = u.preferred_asset().ok()?;
        Some(RuntimeCandidate {
            version: ver,
            tag: u.tag_name.clone(),
            download_url: asset.browser_download_url.clone(),
            expected_size: asset.size,
            source: RuntimeSource::UpstreamRelease,
        })
    });

    match (manifest_cand, upstream_cand) {
        (Some(m), Some(u)) => {
            if m.version > current && m.version >= u.version {
                Some(m)
            } else if u.version > current && u.version > m.version {
                Some(u)
            } else if m.version > current {
                Some(m)
            } else {
                None
            }
        }
        (Some(m), None) if m.version > current => Some(m),
        (None, Some(u)) if u.version > current => Some(u),
        _ => None,
    }
}

/// Validates HTTPS download URLs against official GitHub hosts only.
pub fn is_allowed_runtime_download_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host_port = rest.split('/').next().unwrap_or("");
    let host = host_port.split(':').next().unwrap_or("");
    matches!(
        host.to_ascii_lowercase().as_str(),
        "github.com"
            | "api.github.com"
            | "raw.githubusercontent.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
    )
}

/// Detects the installed portable Windhawk version from `work/portable/windhawk.exe`
/// PE `VS_VERSION_INFO`, falling back to `BASELINE_WINDHAWK_VERSION`.
pub fn detect_installed_windhawk_version(root: &Path) -> SemVer {
    let exe = root.join("work").join("portable").join("windhawk.exe");
    if let Ok(bytes) = fs::read(&exe) {
        if let Ok(info) = read_pe_version_info(&bytes) {
            if info.file_version > SemVer::new(0, 0, 0) {
                return info.file_version;
            }
            if info.product_version > SemVer::new(0, 0, 0) {
                return info.product_version;
            }
        }
    }
    BASELINE_WINDHAWK_VERSION
}

/// Pure-Rust static extraction of `windhawk.exe` and `Engine/**` from an
/// official Windhawk NSIS installer (`windhawk_setup.exe` or
/// `windhawk_setup_offline.exe`) without executing the installer or requiring 7-Zip.
pub fn extract_windhawk_installer(installer_bytes: &[u8], staging_dir: &Path) -> Result<usize, String> {
    if staging_dir.exists() {
        fs::remove_dir_all(staging_dir).map_err(|e| format!("无法清理临时解包目录：{e}"))?;
    }
    fs::create_dir_all(staging_dir).map_err(|e| format!("无法创建临时解包目录：{e}"))?;

    let budget = if installer_bytes.len() > 50 * 1024 * 1024 {
        768 * 1024 * 1024
    } else {
        256 * 1024 * 1024
    };
    let installer = NsisInstaller::builder(installer_bytes)
        .max_decompressed_size(budget)
        .parse()
        .map_err(|e| format!("无法静态解析 Windhawk 安装包（NSIS 结构变更或文件损坏）：{e}"))?;

    let mut extracted = 0usize;
    for entry_res in installer.files() {
        let file = entry_res.map_err(|e| format!("读取 Windhawk 安装包文件项失败：{e}"))?;
        let dest = match file.dest_path() {
            Ok(p) => p.to_path(),
            Err(_) => continue,
        };
        let Some(rel) = normalize_runtime_nsis_path(&dest) else {
            continue;
        };
        let bytes = file
            .decompress()
            .map_err(|e| format!("解压 Windhawk 文件 {rel} 失败：{e}"))?;
        let out_path = staging_dir.join(&rel);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("无法创建目录：{e}"))?;
        }
        fs::write(&out_path, &bytes).map_err(|e| format!("写入文件 {rel} 失败：{e}"))?;
        extracted += 1;
    }

    if extracted == 0 {
        return Err("新版 Windhawk 安装包结构无法识别，未找到引擎核心文件，暂不兼容当前 GlideBar，需等待适配。".to_string());
    }
    Ok(extracted)
}

/// Normalizes an NSIS destination path and keeps only `windhawk.exe` and
/// `Engine/<subdir>/{32,64}/...` entries, rejecting traversal attempts.
fn normalize_runtime_nsis_path(raw: &str) -> Option<String> {
    let cleaned = raw.replace('\\', "/");
    let stripped = cleaned
        .strip_prefix("$INSTDIR/")
        .or_else(|| cleaned.strip_prefix("$instdir/"))
        .unwrap_or(&cleaned)
        .trim_start_matches('/');

    let path = Path::new(stripped);
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => parts.push(seg.to_str()?.to_string()),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if parts.is_empty() {
        return None;
    }

    if parts.len() == 1 && parts[0].eq_ignore_ascii_case("windhawk.exe") {
        return Some("windhawk.exe".to_string());
    }

    // Keep Engine/<subdir>/32/* and Engine/<subdir>/64/* (skip arm64/Compiler/UI).
    if parts.len() == 4
        && parts[0].eq_ignore_ascii_case("Engine")
        && (parts[2] == "32" || parts[2] == "64")
    {
        let subdir = if parts[1] == "_R1" {
            "$R1"
        } else {
            parts[1].as_str()
        };
        return Some(format!("Engine/{}/{}/{}", subdir, parts[2], parts[3]));
    }
    None
}

/// Result of statically preflight-checking an extracted Windhawk runtime directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedRuntime {
    pub staging_dir: PathBuf,
    pub engine_subdir: String,
    pub detected_version: Option<SemVer>,
    pub verified_exports: Vec<String>,
}

/// Detailed preflight failure reason before touching `work/portable`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimePreflightError {
    AbiIncompatible { missing_exports: Vec<String> },
    ArchMismatch { found: String },
    LayoutIncompatible { detail: String },
}

impl RuntimePreflightError {
    pub fn user_message(&self) -> String {
        match self {
            Self::AbiIncompatible { missing_exports } => format!(
                "新版 Windhawk 内部接口变更，暂不兼容当前 GlideBar，需等待适配（缺少导出符号：{}）。",
                missing_exports.join(", ")
            ),
            Self::ArchMismatch { found } => format!(
                "新版 Windhawk 内部接口变更，暂不兼容当前 GlideBar，需等待适配（64 位引擎架构异常：{found}）。"
            ),
            Self::LayoutIncompatible { detail } => format!(
                "新版 Windhawk 内部接口变更，暂不兼容当前 GlideBar，需等待适配（目录布局不识别：{detail}）。"
            ),
        }
    }
}

/// **Safety Guard #2**: Statically inspects an extracted Windhawk directory's
/// layout, `windhawk.exe` PE header, and 64-bit `windhawk.dll` PE Export Table
/// before touching the live `work/portable` installation.
pub fn inspect_runtime_dir(dir: &Path) -> Result<VerifiedRuntime, RuntimePreflightError> {
    let exe_path = dir.join("windhawk.exe");
    let exe_bytes = fs::read(&exe_path).map_err(|_| RuntimePreflightError::LayoutIncompatible {
        detail: "缺少 windhawk.exe".to_string(),
    })?;
    if exe_bytes.len() < 64 || &exe_bytes[0..2] != b"MZ" {
        return Err(RuntimePreflightError::LayoutIncompatible {
            detail: "windhawk.exe 不是有效的可执行文件".to_string(),
        });
    }
    let detected_version = read_pe_version_info(&exe_bytes).ok().and_then(|v| {
        if v.file_version > SemVer::new(0, 0, 0) {
            Some(v.file_version)
        } else if v.product_version > SemVer::new(0, 0, 0) {
            Some(v.product_version)
        } else {
            None
        }
    });

    let engine_root = dir.join("Engine");
    let entries = fs::read_dir(&engine_root).map_err(|_| {
        RuntimePreflightError::LayoutIncompatible {
            detail: "缺少 Engine 引擎目录".to_string(),
        }
    })?;

    let mut matched_subdir: Option<String> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let has_64 = path.join("64").join("windhawk.dll").is_file();
        let has_32 = path.join("32").join("windhawk.dll").is_file();
        if has_64 && has_32 {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.contains("..") || name.contains('/') || name.contains('\\') {
                continue;
            }
            matched_subdir = Some(name);
            break;
        }
    }

    let Some(engine_subdir) = matched_subdir else {
        return Err(RuntimePreflightError::LayoutIncompatible {
            detail: "未在 Engine 目录下找到包含 32/64 位 windhawk.dll 的引擎子目录".to_string(),
        });
    };

    let engine_dir = engine_root.join(&engine_subdir);
    for rel in REQUIRED_ENGINE_ARCH_FILES {
        let p = engine_dir.join(rel);
        let Ok(meta) = fs::metadata(&p) else {
            return Err(RuntimePreflightError::LayoutIncompatible {
                detail: format!("缺少必要引擎文件 Engine/{engine_subdir}/{rel}"),
            });
        };
        if !meta.is_file() || meta.len() == 0 {
            return Err(RuntimePreflightError::LayoutIncompatible {
                detail: format!("引擎文件无效或为空：Engine/{engine_subdir}/{rel}"),
            });
        }
    }

    // Parse 64-bit windhawk.dll PE Export Table
    let dll64_path = engine_dir.join("64").join("windhawk.dll");
    let dll64_bytes =
        fs::read(&dll64_path).map_err(|_| RuntimePreflightError::LayoutIncompatible {
            detail: "无法读取 64 位 windhawk.dll".to_string(),
        })?;
    let export_info =
        read_pe_exports(&dll64_bytes).map_err(|detail| RuntimePreflightError::LayoutIncompatible {
            detail: format!("解析 64 位 windhawk.dll 导出表失败（{detail}）"),
        })?;
    if export_info.arch != PeArch::X64 {
        return Err(RuntimePreflightError::ArchMismatch {
            found: format!("{:?}", export_info.arch),
        });
    }

    let export_set: HashSet<&str> = export_info.exports.iter().map(String::as_str).collect();
    let missing: Vec<String> = REQUIRED_EXPORTS_64
        .iter()
        .filter(|&&sym| !export_set.contains(sym))
        .map(|&s| s.to_string())
        .collect();
    if !missing.is_empty() {
        return Err(RuntimePreflightError::AbiIncompatible {
            missing_exports: missing,
        });
    }

    Ok(VerifiedRuntime {
        staging_dir: dir.to_path_buf(),
        engine_subdir,
        detected_version,
        verified_exports: REQUIRED_EXPORTS_64.iter().map(|s| s.to_string()).collect(),
    })
}

/// **Safety Guard #1**: Atomically backs up the current portable Windhawk runtime
/// (`windhawk.exe`, `windhawk.ini`, `Engine/`) to `work/portable.bak` and installs
/// the preflight-verified new runtime while preserving:
/// - `work/portable/AppData/Engine/Symbols` (user symbol cache)
/// - `work/portable/AppData/Engine/Mods/64/glidebar.dll` & `glidebar.ini`
/// - `data/settings.json`
/// - Portable settings (`HideTrayIcon=1`, `ModTasksDialogDelay=2147483647`, etc.)
pub fn backup_and_replace_runtime(
    root: &Path,
    verified: &VerifiedRuntime,
) -> Result<PathBuf, String> {
    let work_dir = root.join("work");
    let portable_dir = work_dir.join("portable");
    let backup_dir = work_dir.join("portable.bak");

    if !portable_dir.is_dir() {
        return Err("未找到现有的便携版运行时目录 work/portable。".to_string());
    }

    // Prepare clean backup directory
    if backup_dir.exists() {
        fs::remove_dir_all(&backup_dir).map_err(|e| format!("无法清理旧运行时备份：{e}"))?;
    }
    fs::create_dir_all(&backup_dir).map_err(|e| format!("无法创建运行时备份目录：{e}"))?;

    // Back up current windhawk.exe, windhawk.ini, and Engine/
    let cur_exe = portable_dir.join("windhawk.exe");
    let cur_ini = portable_dir.join("windhawk.ini");
    let cur_engine = portable_dir.join("Engine");

    if cur_exe.is_file() {
        fs::copy(&cur_exe, backup_dir.join("windhawk.exe"))
            .map_err(|e| format!("备份 windhawk.exe 失败：{e}"))?;
    }
    if cur_ini.is_file() {
        fs::copy(&cur_ini, backup_dir.join("windhawk.ini"))
            .map_err(|e| format!("备份 windhawk.ini 失败：{e}"))?;
    }
    if cur_engine.is_dir() {
        copy_dir_recursive(&cur_engine, &backup_dir.join("Engine"))
            .map_err(|e| format!("备份旧版 Engine 目录失败：{e}"))?;
    }

    // Apply verified runtime files; if anything fails midway, automatically roll back.
    let apply_res: Result<(), String> = (|| {
        let staged_exe = verified.staging_dir.join("windhawk.exe");
        let staged_engine = verified
            .staging_dir
            .join("Engine")
            .join(&verified.engine_subdir);

        // Replace Engine directory cleanly so stale version subdirs do not linger
        if cur_engine.exists() {
            fs::remove_dir_all(&cur_engine).map_err(|e| format!("无法移除旧版 Engine 目录：{e}"))?;
        }
        let target_engine_subdir = cur_engine.join(&verified.engine_subdir);
        copy_dir_recursive(&staged_engine, &target_engine_subdir)
            .map_err(|e| format!("写入新版 Engine 目录失败：{e}"))?;

        // Write portable engine.ini inside Engine/<subdir>/
        fs::write(target_engine_subdir.join("engine.ini"), PORTABLE_ENGINE_INI)
            .map_err(|e| format!("写入便携版 engine.ini 失败：{e}"))?;

        // Replace windhawk.exe and windhawk.ini
        fs::copy(&staged_exe, &cur_exe)
            .map_err(|e| format!("替换 windhawk.exe 失败（可能仍被占用）：{e}"))?;
        fs::write(&cur_ini, portable_windhawk_ini(&verified.engine_subdir))
            .map_err(|e| format!("更新 windhawk.ini 失败：{e}"))?;

        // Ensure critical portable policies remain intact (HideTrayIcon=1, ModTasksDialogDelay=2147483647)
        let app_data = portable_dir.join("AppData");
        let engine_data = app_data.join("Engine");
        fs::create_dir_all(&engine_data).map_err(|e| format!("无法创建 AppData 目录：{e}"))?;
        fs::write(app_data.join("settings.ini"), PORTABLE_APPLICATION_INI)
            .map_err(|e| format!("写入便携版 settings.ini 失败：{e}"))?;
        fs::write(engine_data.join("settings.ini"), PORTABLE_PROCESSES_INI)
            .map_err(|e| format!("写入进程白名单 settings.ini 失败：{e}"))?;

        Ok(())
    })();

    if let Err(err) = apply_res {
        let _ = rollback_runtime(root);
        return Err(err);
    }

    Ok(backup_dir)
}

/// **Safety Guard #3 (rollback)**: Restores `work/portable` from `work/portable.bak`
/// without disturbing `Symbols`, `glidebar.dll`, or `data/settings.json`.
pub fn rollback_runtime(root: &Path) -> Result<(), String> {
    let work_dir = root.join("work");
    let portable_dir = work_dir.join("portable");
    let backup_dir = work_dir.join("portable.bak");
    if !backup_dir.is_dir() {
        return Err("未找到运行时备份目录 work/portable.bak，无法自动回滚。".to_string());
    }

    let bak_exe = backup_dir.join("windhawk.exe");
    let bak_ini = backup_dir.join("windhawk.ini");
    let bak_engine = backup_dir.join("Engine");

    let cur_engine = portable_dir.join("Engine");
    if cur_engine.exists() {
        fs::remove_dir_all(&cur_engine).map_err(|e| format!("回滚时无法清理新版 Engine：{e}"))?;
    }
    if bak_engine.is_dir() {
        copy_dir_recursive(&bak_engine, &cur_engine)
            .map_err(|e| format!("回滚恢复 Engine 目录失败：{e}"))?;
    }
    if bak_exe.is_file() {
        fs::copy(&bak_exe, portable_dir.join("windhawk.exe"))
            .map_err(|e| format!("回滚恢复 windhawk.exe 失败：{e}"))?;
    }
    if bak_ini.is_file() {
        fs::copy(&bak_ini, portable_dir.join("windhawk.ini"))
            .map_err(|e| format!("回滚恢复 windhawk.ini 失败：{e}"))?;
    }
    let _ = fs::remove_dir_all(&backup_dir);
    Ok(())
}

/// Cleans up `work/portable.bak` and temporary staging directories once a runtime
/// upgrade passes the live health probe.
pub fn cleanup_runtime_backup(root: &Path) {
    let work_dir = root.join("work");
    let _ = fs::remove_dir_all(work_dir.join("portable.bak"));
    let _ = fs::remove_dir_all(work_dir.join("runtime-staging"));
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

/// Inputs collected during a live startup / health probe for precise attribution.
#[derive(Debug, Clone, Default)]
pub struct StartupFailureContext {
    pub explorer_pid_before: u32,
    pub explorer_pid_after: u32,
    pub mod_init_error: Option<ModInitError>,
    pub windhawk_exit_code: Option<i32>,
    pub phase: usize,
    pub timed_out: bool,
    pub raw_error: Option<String>,
    pub rolled_back: bool,
}

/// Precise, user-actionable diagnosis of why enabling or runtime health-probing failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartupDiagnosisKind {
    ExplorerCrashedDuringInjection,
    WindhawkAbiIncompatible,
    TaskbarLayoutChanged,
    SymbolDownloadFailed,
    WindhawkExitedEarly,
    StartupTimeout,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupDiagnosis {
    pub kind: StartupDiagnosisKind,
    pub summary: String,
}

/// Classifies a startup or post-upgrade health-probe failure into an exact,
/// human-readable attribution instead of a generic black-box error.
pub fn classify_startup_failure(ctx: &StartupFailureContext) -> StartupDiagnosis {
    let rb = if ctx.rolled_back {
        "，已自动回滚到先前可用的 Windhawk 运行时。"
    } else {
        "。"
    };

    // 1. Explorer crashed / restarted during injection
    if ctx.explorer_pid_before != 0
        && (ctx.explorer_pid_after == 0 || ctx.explorer_pid_after != ctx.explorer_pid_before)
    {
        return StartupDiagnosis {
            kind: StartupDiagnosisKind::ExplorerCrashedDuringInjection,
            summary: format!("资源管理器（explorer.exe）在注入期异常重启{rb}"),
        };
    }

    // 2. Structured mod init error reported directly by glidebar.dll
    if let Some(code) = ctx.mod_init_error {
        return match code {
            ModInitError::WindhawkApiMissing => StartupDiagnosis {
                kind: StartupDiagnosisKind::WindhawkAbiIncompatible,
                summary: format!(
                    "Windhawk 内部接口/ABI 不兼容（未能解析 InternalWh_* 导出符号）{rb}"
                ),
            },
            ModInitError::TaskbarLayoutChanged => StartupDiagnosis {
                kind: StartupDiagnosisKind::TaskbarLayoutChanged,
                summary: format!(
                    "Windows taskbar.dll 内部布局已变更，需更新 GlideBar 适配当前系统版本{rb}"
                ),
            },
            ModInitError::SymbolResolveFailed => StartupDiagnosis {
                kind: StartupDiagnosisKind::SymbolDownloadFailed,
                summary: format!(
                    "任务栏调试符号下载或符号匹配失败，请检查网络或等待 Windows 符号服务器同步{rb}"
                ),
            },
            ModInitError::TaskbarDllLoadFailed | ModInitError::WindowMessageFailed => {
                StartupDiagnosis {
                    kind: StartupDiagnosisKind::Other,
                    summary: format!("任务栏扩展初始化失败（无法访问 taskbar.dll 或消息通道）{rb}"),
                }
            }
        };
    }

    // 3. Windhawk exited prematurely
    if let Some(exit_code) = ctx.windhawk_exit_code {
        return StartupDiagnosis {
            kind: StartupDiagnosisKind::WindhawkExitedEarly,
            summary: format!(
                "便携版 Windhawk 异常退出（退出码 {exit_code}），可能是新版运行时接口不兼容{rb}"
            ),
        };
    }

    // 4. Timeout waiting for Phase >= 2
    if ctx.timed_out {
        return if ctx.phase == 0 {
            StartupDiagnosis {
                kind: StartupDiagnosisKind::SymbolDownloadFailed,
                summary: format!(
                    "扩展握手超时（阶段 0），可能因调试符号下载失败或 Windhawk 未能完成注入{rb}"
                ),
            }
        } else {
            StartupDiagnosis {
                kind: StartupDiagnosisKind::StartupTimeout,
                summary: format!(
                    "扩展未就绪（阶段 {}），请检查 Windows 动画效果、任务栏自动隐藏设置或系统兼容性{rb}",
                    ctx.phase
                ),
            }
        };
    }

    StartupDiagnosis {
        kind: StartupDiagnosisKind::Other,
        summary: match ctx.raw_error.as_deref() {
            Some(msg) if !msg.is_empty() => {
                if ctx.rolled_back && !msg.contains("回滚") {
                    format!("{msg}（已自动回滚到先前可用的 Windhawk 运行时）")
                } else {
                    msg.to_string()
                }
            }
            _ => format!("任务栏扩展握手失败{rb}"),
        },
    }
}

/// Formats a compact JSON summary for `--verify-runtime <dir>` used by CI.
pub fn format_verify_json(verified: &VerifiedRuntime) -> String {
    let ver = verified
        .detected_version
        .map(|v| v.to_string())
        .unwrap_or_else(|| "unknown".to_string());
    let exports: Vec<String> = verified
        .verified_exports
        .iter()
        .map(|s| format!("\"{s}\""))
        .collect();
    format!(
        "{{\"repository\":\"{REPOSITORY}\",\"version\":\"{ver}\",\"engineSubdir\":\"{}\",\"verifiedExports\":[{}]}}",
        verified.engine_subdir.replace('\\', "\\\\").replace('"', "\\\""),
        exports.join(",")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe_version::{build_synthetic_pe, build_synthetic_pe_exports};
    use tempfile::TempDir;

    fn make_runtime_tree(dir: &Path, subdir: &str, version: SemVer, exports_64: &[&str], arch64: PeArch) {
        fs::write(dir.join("windhawk.exe"), build_synthetic_pe("Windhawk", version)).unwrap();
        let eng = dir.join("Engine").join(subdir);
        fs::create_dir_all(eng.join("32")).unwrap();
        fs::create_dir_all(eng.join("64")).unwrap();
        for rel in REQUIRED_ENGINE_ARCH_FILES {
            let p = eng.join(rel);
            if *rel == "64/windhawk.dll" {
                fs::write(p, build_synthetic_pe_exports(arch64, exports_64)).unwrap();
            } else {
                fs::write(p, b"stub-binary").unwrap();
            }
        }
    }

    #[test]
    fn parses_manifest_and_selects_candidate_priority() {
        let manifest_json = br#"{
          "schemaVersion": 1,
          "windhawk": {
            "version": "1.7.4",
            "tag": "v1.7.4",
            "installerAsset": "windhawk_setup.exe",
            "installerUrl": "https://github.com/ramensoftware/windhawk/releases/download/v1.7.4/windhawk_setup.exe",
            "installerSize": 12000000,
            "engineSubdir": "$R1",
            "verifiedAt": "2026-12-12T00:00:00Z",
            "verifiedBy": "github-actions"
          }
        }"#;
        let manifest = RuntimeManifest::from_json(manifest_json).unwrap();
        assert_eq!(manifest.version().unwrap(), SemVer::new(1, 7, 4));

        let upstream_same_json = br#"{
          "tag_name": "v1.7.4",
          "draft": false,
          "prerelease": false,
          "assets": [{
            "name": "windhawk_setup.exe",
            "size": 12000000,
            "browser_download_url": "https://github.com/ramensoftware/windhawk/releases/download/v1.7.4/windhawk_setup.exe"
          }]
        }"#;
        let upstream_same = WindhawkRelease::from_json(upstream_same_json).unwrap();

        // Prefers CI-verified manifest when same or newer
        let c1 = select_runtime_candidate(
            SemVer::new(1, 7, 3),
            Some(&manifest),
            Some(&upstream_same),
        )
        .unwrap();
        assert_eq!(c1.source, RuntimeSource::VerifiedManifest);
        assert_eq!(c1.version, SemVer::new(1, 7, 4));

        // Falls back to upstream when upstream is newer than manifest
        let upstream_newer_json = br#"{
          "tag_name": "v1.8.0",
          "draft": false,
          "prerelease": false,
          "assets": [{
            "name": "windhawk_setup.exe",
            "size": 13000000,
            "browser_download_url": "https://github.com/ramensoftware/windhawk/releases/download/v1.8.0/windhawk_setup.exe"
          }]
        }"#;
        let upstream_newer = WindhawkRelease::from_json(upstream_newer_json).unwrap();
        let c2 = select_runtime_candidate(
            SemVer::new(1, 7, 3),
            Some(&manifest),
            Some(&upstream_newer),
        )
        .unwrap();
        assert_eq!(c2.source, RuntimeSource::UpstreamRelease);
        assert_eq!(c2.version, SemVer::new(1, 8, 0));

        // Rejects prereleases
        let pre_json = br#"{"tag_name":"v2.0.0","draft":false,"prerelease":true,"assets":[]}"#;
        assert!(WindhawkRelease::from_json(pre_json).is_err());

        // Rejects untrusted download domains in manifest
        let bad_host = br#"{
          "schemaVersion": 1,
          "windhawk": {
            "version": "1.7.5",
            "tag": "v1.7.5",
            "installerUrl": "https://evil.example.com/windhawk_setup.exe",
            "installerSize": 100
          }
        }"#;
        assert!(RuntimeManifest::from_json(bad_host).is_err());
    }

    #[test]
    fn preflight_accepts_valid_and_rejects_missing_exports_or_bad_layout() {
        let tmp = TempDir::new().unwrap();
        let good = tmp.path().join("good");
        fs::create_dir_all(&good).unwrap();
        make_runtime_tree(&good, "1.8.0", SemVer::new(1, 8, 0), REQUIRED_EXPORTS_64, PeArch::X64);
        let ok = inspect_runtime_dir(&good).unwrap();
        assert_eq!(ok.engine_subdir, "1.8.0");
        assert_eq!(ok.detected_version, Some(SemVer::new(1, 8, 0)));

        // Missing InternalWh_HookSymbols => rejected with clear ABI message
        let bad_abi = tmp.path().join("bad_abi");
        fs::create_dir_all(&bad_abi).unwrap();
        make_runtime_tree(
            &bad_abi,
            "$R1",
            SemVer::new(2, 0, 0),
            &["InternalWh_IsLogEnabled", "InternalWh_Log"],
            PeArch::X64,
        );
        let err = inspect_runtime_dir(&bad_abi).unwrap_err();
        match &err {
            RuntimePreflightError::AbiIncompatible { missing_exports } => {
                assert!(missing_exports.iter().any(|s| s == "InternalWh_HookSymbols"));
                assert!(missing_exports.iter().any(|s| s == "InternalWh_Disasm"));
            }
            other => panic!("expected AbiIncompatible, got {other:?}"),
        }
        assert!(err.user_message().contains("新版 Windhawk 内部接口变更"));

        // Wrong architecture (32-bit DLL placed in 64/ directory)
        let bad_arch = tmp.path().join("bad_arch");
        fs::create_dir_all(&bad_arch).unwrap();
        make_runtime_tree(&bad_arch, "$R1", SemVer::new(1, 8, 0), REQUIRED_EXPORTS_64, PeArch::X86);
        let err_arch = inspect_runtime_dir(&bad_arch).unwrap_err();
        assert!(matches!(err_arch, RuntimePreflightError::ArchMismatch { .. }));

        // Missing 32/symsrv_windhawk.dll => layout error
        let bad_layout = tmp.path().join("bad_layout");
        fs::create_dir_all(&bad_layout).unwrap();
        make_runtime_tree(&bad_layout, "$R1", SemVer::new(1, 8, 0), REQUIRED_EXPORTS_64, PeArch::X64);
        fs::remove_file(bad_layout.join("Engine/$R1/32/symsrv_windhawk.dll")).unwrap();
        let err_layout = inspect_runtime_dir(&bad_layout).unwrap_err();
        assert!(matches!(err_layout, RuntimePreflightError::LayoutIncompatible { .. }));
    }

    #[test]
    fn backup_replace_and_rollback_preserves_user_cache_and_portable_settings() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();

        // Set up initial 1.7.3 portable installation + user data + Symbols + glidebar.dll
        let portable = root.join("work/portable");
        fs::create_dir_all(&portable).unwrap();
        make_runtime_tree(&portable, "$R1", SemVer::new(1, 7, 3), REQUIRED_EXPORTS_64, PeArch::X64);
        fs::write(portable.join("windhawk.ini"), portable_windhawk_ini("$R1")).unwrap();
        fs::create_dir_all(portable.join("AppData/Engine/Symbols/taskbar.pdb")).unwrap();
        fs::write(portable.join("AppData/Engine/Symbols/taskbar.pdb/cache.bin"), b"symbol-cache").unwrap();
        fs::create_dir_all(portable.join("AppData/Engine/Mods/64")).unwrap();
        fs::write(portable.join("AppData/Engine/Mods/64/glidebar.dll"), b"glidebar-mod-v1").unwrap();
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(root.join("data/settings.json"), br#"{"Edge":12}"#).unwrap();

        // Prepare staged 1.8.0 runtime with new engine subdir name
        let staging = root.join("work/runtime-staging");
        fs::create_dir_all(&staging).unwrap();
        make_runtime_tree(&staging, "1.8.0", SemVer::new(1, 8, 0), REQUIRED_EXPORTS_64, PeArch::X64);
        let verified = inspect_runtime_dir(&staging).unwrap();

        let bak = backup_and_replace_runtime(root, &verified).unwrap();
        assert!(bak.is_dir());
        assert_eq!(detect_installed_windhawk_version(root), SemVer::new(1, 8, 0));

        // Verify portable config policies & user data preserved
        let app_ini = fs::read_to_string(portable.join("AppData/settings.ini")).unwrap();
        assert!(app_ini.contains("HideTrayIcon=1"));
        assert!(app_ini.contains("ModTasksDialogDelay=2147483647"));
        let wh_ini = fs::read_to_string(portable.join("windhawk.ini")).unwrap();
        assert!(wh_ini.contains("EnginePath=Engine\\1.8.0"));
        assert_eq!(
            fs::read(portable.join("AppData/Engine/Symbols/taskbar.pdb/cache.bin")).unwrap(),
            b"symbol-cache"
        );
        assert_eq!(
            fs::read(portable.join("AppData/Engine/Mods/64/glidebar.dll")).unwrap(),
            b"glidebar-mod-v1"
        );
        assert_eq!(fs::read(root.join("data/settings.json")).unwrap(), br#"{"Edge":12}"#);

        // Simulate failed health probe => rollback to 1.7.3
        rollback_runtime(root).unwrap();
        assert_eq!(detect_installed_windhawk_version(root), SemVer::new(1, 7, 3));
        assert!(portable.join("Engine/$R1/64/windhawk.dll").is_file());
        assert!(!portable.join("Engine/1.8.0").exists());
        assert!(!root.join("work/portable.bak").exists());
        // User symbols, mod, and settings still intact after rollback
        assert_eq!(
            fs::read(portable.join("AppData/Engine/Symbols/taskbar.pdb/cache.bin")).unwrap(),
            b"symbol-cache"
        );
        assert_eq!(
            fs::read(portable.join("AppData/Engine/Mods/64/glidebar.dll")).unwrap(),
            b"glidebar-mod-v1"
        );
        assert_eq!(fs::read(root.join("data/settings.json")).unwrap(), br#"{"Edge":12}"#);
    }

    #[test]
    fn classifies_startup_failures_accurately() {
        // 1. Explorer crashed / PID changed
        let d1 = classify_startup_failure(&StartupFailureContext {
            explorer_pid_before: 4000,
            explorer_pid_after: 5120,
            rolled_back: true,
            ..Default::default()
        });
        assert_eq!(d1.kind, StartupDiagnosisKind::ExplorerCrashedDuringInjection);
        assert!(d1.summary.contains("explorer.exe"));
        assert!(d1.summary.contains("已自动回滚"));

        // 2. Windhawk ABI mismatch
        let d2 = classify_startup_failure(&StartupFailureContext {
            explorer_pid_before: 4000,
            explorer_pid_after: 4000,
            mod_init_error: Some(ModInitError::WindhawkApiMissing),
            rolled_back: true,
            ..Default::default()
        });
        assert_eq!(d2.kind, StartupDiagnosisKind::WindhawkAbiIncompatible);
        assert!(d2.summary.contains("ABI 不兼容"));

        // 3. Windows taskbar.dll internal layout changed
        let d3 = classify_startup_failure(&StartupFailureContext {
            explorer_pid_before: 4000,
            explorer_pid_after: 4000,
            mod_init_error: Some(ModInitError::TaskbarLayoutChanged),
            rolled_back: false,
            ..Default::default()
        });
        assert_eq!(d3.kind, StartupDiagnosisKind::TaskbarLayoutChanged);
        assert!(d3.summary.contains("taskbar.dll"));

        // 4. Symbol download failed
        let d4 = classify_startup_failure(&StartupFailureContext {
            explorer_pid_before: 4000,
            explorer_pid_after: 4000,
            mod_init_error: Some(ModInitError::SymbolResolveFailed),
            rolled_back: false,
            ..Default::default()
        });
        assert_eq!(d4.kind, StartupDiagnosisKind::SymbolDownloadFailed);
        assert!(d4.summary.contains("调试符号"));

        // 5. Windhawk exited prematurely
        let d5 = classify_startup_failure(&StartupFailureContext {
            explorer_pid_before: 4000,
            explorer_pid_after: 4000,
            windhawk_exit_code: Some(1),
            rolled_back: true,
            ..Default::default()
        });
        assert_eq!(d5.kind, StartupDiagnosisKind::WindhawkExitedEarly);
        assert!(d5.summary.contains("退出码 1"));
    }

    #[test]
    fn verifies_real_bundled_windhawk_if_present() {
        let portable = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("work/portable");
        if portable.join("Engine/$R1/64/windhawk.dll").is_file() {
            let v = inspect_runtime_dir(&portable).expect("bundled Windhawk 1.7.3 must pass preflight");
            assert_eq!(v.engine_subdir, "$R1");
            assert_eq!(v.verified_exports.len(), REQUIRED_EXPORTS_64.len());
        }
    }
}
