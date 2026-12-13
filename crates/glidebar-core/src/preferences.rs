//! Persistent user preferences stored in `data/settings.json`.
//!
//! Preserves exact PascalCase JSON field compatibility (`Edge`, `Show`, `Hide`,
//! `Leave`, `Fullscreen`, `Automatic`) with existing GlideBar 1.0.0 installations.

use crate::state::TaskbarSettings;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Interface appearance theme preference persisted in `data/settings.json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

/// User preferences persisted in `data/settings.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Preferences {
    #[serde(default = "default_edge")]
    pub edge: i32,
    #[serde(default = "default_show")]
    pub show: i32,
    #[serde(default = "default_hide")]
    pub hide: i32,
    #[serde(default = "default_leave")]
    pub leave: i32,
    #[serde(default = "default_fullscreen")]
    pub fullscreen: bool,
    #[serde(default)]
    pub automatic: bool,
    #[serde(default)]
    pub theme: ThemeMode,
}

const fn default_edge() -> i32 {
    8
}
const fn default_show() -> i32 {
    165
}
const fn default_hide() -> i32 {
    145
}
const fn default_leave() -> i32 {
    28
}
const fn default_fullscreen() -> bool {
    false
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            edge: default_edge(),
            show: default_show(),
            hide: default_hide(),
            leave: default_leave(),
            fullscreen: default_fullscreen(),
            automatic: false,
            theme: ThemeMode::System,
        }
    }
}

impl Preferences {
    /// Returns default taskbar motion parameters while preserving the current
    /// `automatic` update preference and `theme` appearance preference.
    pub fn reset_taskbar_defaults(&self) -> Self {
        Self {
            automatic: self.automatic,
            theme: self.theme,
            ..Self::default()
        }
    }

    /// Converts preferences into runtime [`TaskbarSettings`].
    pub fn to_taskbar_settings(&self, diagnostics: bool) -> TaskbarSettings {
        TaskbarSettings {
            edge: self.edge,
            show_ms: self.show,
            hide_ms: self.hide,
            leave_ms: self.leave,
            fullscreen: self.fullscreen,
            diagnostics,
        }
    }

    /// Validates all numeric parameter ranges.
    pub fn validate(&self) -> Result<(), String> {
        if !self.to_taskbar_settings(false).is_valid() {
            return Err("任务栏参数超出可用范围".to_string());
        }
        Ok(())
    }

    /// Returns the `data` directory path relative to `root`.
    pub fn data_dir(root: &Path) -> PathBuf {
        root.join("data")
    }

    /// Returns the `data/settings.json` path relative to `root`.
    pub fn settings_path(root: &Path) -> PathBuf {
        Self::data_dir(root).join("settings.json")
    }

    /// Loads preferences from `<root>/data/settings.json`, returning defaults if absent.
    pub fn load_from(root: &Path) -> Result<Self, String> {
        let path = Self::settings_path(root);
        let prefs = if path.exists() {
            let content =
                fs::read_to_string(&path).map_err(|e| format!("无法读取 data/settings.json：{e}"))?;
            serde_json::from_str::<Self>(&content)
                .map_err(|_| "无法读取 data/settings.json".to_string())?
        } else {
            Self::default()
        };
        prefs.validate()?;
        Ok(prefs)
    }

    /// Atomically saves preferences to `<root>/data/settings.json`.
    pub fn save_to(&self, root: &Path) -> Result<(), String> {
        self.validate()?;
        let data_dir = Self::data_dir(root);
        fs::create_dir_all(&data_dir).map_err(|e| format!("无法创建设置目录：{e}"))?;
        let target = Self::settings_path(root);
        let stage = data_dir.join("settings.json.new");

        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("无法序列化设置：{e}"))?;
        {
            let mut file =
                fs::File::create(&stage).map_err(|e| format!("无法写入设置文件：{e}"))?;
            file.write_all(json.as_bytes())
                .map_err(|e| format!("无法写入设置文件：{e}"))?;
            file.sync_all()
                .map_err(|e| format!("无法刷新设置文件：{e}"))?;
        }

        atomic_replace(&stage, &target).map_err(|e| format!("无法保存设置文件：{e}"))?;
        Ok(())
    }
}

#[cfg(windows)]
pub(crate) fn atomic_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    // MoveFileExW with MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH atomically replaces on NTFS.
    use std::os::windows::ffi::OsStrExt;
    extern "system" {
        fn MoveFileExW(
            lpExistingFileName: *const u16,
            lpNewFileName: *const u16,
            dwFlags: u32,
        ) -> i32;
    }
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    let src_w: Vec<u16> = src.as_os_str().encode_wide().chain(Some(0)).collect();
    let dst_w: Vec<u16> = dst.as_os_str().encode_wide().chain(Some(0)).collect();
    let ok = unsafe {
        MoveFileExW(
            src_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
pub(crate) fn atomic_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::rename(src, dst)
}

/// Persistent crash-recovery marker (`data/autohide_restore.json`) capturing
/// Windows' original taskbar auto-hide setting before GlideBar enables it.
///
/// If GlideBar is force-killed or crashes while enabled, the marker survives on
/// disk so the next launch (or re-enable/disable cycle) restores the user's true
/// original taskbar setting instead of mistaking `true` for the original state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoHideRestoreMarker {
    pub original_auto_hide: bool,
}

impl AutoHideRestoreMarker {
    pub fn path(root: &Path) -> PathBuf {
        root.join("data").join("autohide_restore.json")
    }

    pub fn load(root: &Path) -> Option<Self> {
        let path = Self::path(root);
        let bytes = fs::read(path).ok()?;
        let text = std::str::from_utf8(&bytes).ok()?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        serde_json::from_str::<Self>(text).ok()
    }

    /// Records `current_auto_hide` atomically ONLY when no valid marker file
    /// exists yet. If a marker already exists on disk (for instance after a
    /// crash or task-manager kill), its recorded `original_auto_hide` is
    /// preserved and never overwritten with the current `true` state.
    pub fn record_if_missing(root: &Path, current_auto_hide: bool) -> Result<Self, String> {
        if let Some(existing) = Self::load(root) {
            return Ok(existing);
        }
        let path = Self::path(root);
        let dir = path
            .parent()
            .ok_or_else(|| "无法定位任务栏恢复标记目录".to_string())?;
        fs::create_dir_all(dir)
            .map_err(|e| format!("无法创建任务栏恢复标记目录：{e}"))?;

        let marker = Self {
            original_auto_hide: current_auto_hide,
        };
        let payload = serde_json::to_vec(&marker)
            .map_err(|e| format!("无法序列化任务栏恢复标记：{e}"))?;

        let tmp = dir.join(format!("autohide_restore.{}.tmp", std::process::id()));
        {
            let mut file = fs::File::create(&tmp)
                .map_err(|e| format!("无法写入任务栏恢复标记临时文件：{e}"))?;
            file.write_all(&payload)
                .map_err(|e| format!("无法写入任务栏恢复标记：{e}"))?;
            let _ = file.sync_all();
        }
        atomic_replace(&tmp, &path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("无法保存任务栏恢复标记：{e}")
        })?;
        Ok(marker)
    }

    pub fn clear(root: &Path) {
        let _ = fs::remove_file(Self::path(root));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn json_compatibility_with_csharp_schema() {
        let legacy = r#"{"Automatic":true,"Edge":19,"Fullscreen":false,"Hide":173,"Leave":55,"Show":211}"#;
        let parsed: Preferences = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.edge, 19);
        assert_eq!(parsed.show, 211);
        assert_eq!(parsed.hide, 173);
        assert_eq!(parsed.leave, 55);
        assert!(!parsed.fullscreen);
        assert!(parsed.automatic);
        assert_eq!(parsed.theme, ThemeMode::System);

        let serialized = serde_json::to_string(&parsed).unwrap();
        assert!(serialized.contains("\"Edge\":19"));
        assert!(serialized.contains("\"Show\":211"));
        assert!(serialized.contains("\"Hide\":173"));
        assert!(serialized.contains("\"Leave\":55"));
        assert!(serialized.contains("\"Fullscreen\":false"));
        assert!(serialized.contains("\"Automatic\":true"));
        assert!(serialized.contains("\"Theme\":\"System\""));
    }

    #[test]
    fn save_load_and_reset_preserves_automatic_and_theme() {
        let dir = tempdir().unwrap();
        let initial = Preferences::load_from(dir.path()).unwrap();
        assert_eq!(initial, Preferences::default());

        let updated = Preferences {
            edge: 16,
            show: 200,
            hide: 180,
            leave: 40,
            fullscreen: true,
            automatic: true,
            theme: ThemeMode::Dark,
        };
        updated.save_to(dir.path()).unwrap();

        let reloaded = Preferences::load_from(dir.path()).unwrap();
        assert_eq!(reloaded, updated);

        let reset = reloaded.reset_taskbar_defaults();
        assert_eq!(reset.edge, 8);
        assert_eq!(reset.show, 165);
        assert_eq!(reset.hide, 145);
        assert_eq!(reset.leave, 28);
        assert!(!reset.fullscreen); // Default: game anti-misclick mode ON (fullscreen = false)
        assert!(reset.automatic); // Automatic update toggle is preserved!
        assert_eq!(reset.theme, ThemeMode::Dark); // Appearance theme is preserved!
    }

    #[test]
    fn rejects_invalid_preferences() {
        let mut p = Preferences::default();
        p.edge = 0;
        assert!(p.validate().is_err());
        p.edge = 33;
        assert!(p.validate().is_err());
        p.edge = 8;
        p.show = 59;
        assert!(p.validate().is_err());
        p.show = 165;
        p.leave = -1;
        assert!(p.validate().is_err());
    }

    #[test]
    fn autohide_restore_marker_preserves_original_and_clears() {
        let dir = tempdir().unwrap();
        assert_eq!(AutoHideRestoreMarker::load(dir.path()), None);

        // First enable records original_auto_hide = false
        let first = AutoHideRestoreMarker::record_if_missing(dir.path(), false).unwrap();
        assert!(!first.original_auto_hide);
        assert!(AutoHideRestoreMarker::path(dir.path()).is_file());

        // Simulated force-kill & restart while OS auto-hide is still true:
        // must preserve original_auto_hide = false and never overwrite with true.
        let second = AutoHideRestoreMarker::record_if_missing(dir.path(), true).unwrap();
        assert!(!second.original_auto_hide);
        assert_eq!(
            AutoHideRestoreMarker::load(dir.path()),
            Some(AutoHideRestoreMarker {
                original_auto_hide: false
            })
        );

        // Clean disable / recovery removes the marker file.
        AutoHideRestoreMarker::clear(dir.path());
        assert_eq!(AutoHideRestoreMarker::load(dir.path()), None);
        assert!(!AutoHideRestoreMarker::path(dir.path()).exists());
    }
}
