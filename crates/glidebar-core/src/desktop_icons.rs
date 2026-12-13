//! Dual-state desktop icon layout memory (`data/desktop_icons.json`).
//!
//! Persists independent `docked` (taskbar always visible) and `autohide`
//! (taskbar auto-hidden) icon coordinate snapshots bucketed by primary display
//! resolution and DPI scale (e.g. `"3840x2160@175"`).

use crate::preferences::atomic_replace;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Physical desktop icon coordinate inside the desktop `SysListView32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconPoint {
    pub x: i32,
    pub y: i32,
}

/// Physical pixel rectangle describing a display work area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkAreaRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Independent icon coordinate snapshots for one resolution + DPI bucket.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopBucket {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docked: Option<BTreeMap<String, IconPoint>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autohide: Option<BTreeMap<String, IconPoint>>,
}

/// Persistent store written to `<root>/data/desktop_icons.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopIconStore {
    #[serde(default)]
    pub buckets: BTreeMap<String, DesktopBucket>,
}

/// Formats a stable display bucket key such as `"3840x2160@175"`.
pub fn bucket_key(screen_width: i32, screen_height: i32, dpi: u32) -> String {
    let clamped_dpi = dpi.max(96) as u64;
    let dpi_pct = ((clamped_dpi * 100) + 48) / 96;
    format!("{screen_width}x{screen_height}@{dpi_pct}")
}

impl DesktopIconStore {
    /// Returns `<root>/data/desktop_icons.json`.
    pub fn path(root: &Path) -> PathBuf {
        root.join("data").join("desktop_icons.json")
    }

    /// Loads the store from disk, gracefully falling back to an empty store if
    /// missing or unreadable so desktop icon protection never blocks taskbar toggles.
    pub fn load(root: &Path) -> Self {
        let path = Self::path(root);
        let Ok(bytes) = fs::read(&path) else {
            return Self::default();
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return Self::default();
        };
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        serde_json::from_str::<Self>(text).unwrap_or_default()
    }

    /// Atomically persists the store to `<root>/data/desktop_icons.json`.
    pub fn save(&self, root: &Path) -> Result<(), String> {
        let path = Self::path(root);
        let dir = path
            .parent()
            .ok_or_else(|| "无法定位桌面图标快照目录。".to_string())?;
        fs::create_dir_all(dir).map_err(|e| format!("无法创建桌面图标快照目录：{e}"))?;

        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("无法序列化桌面图标快照：{e}"))?;
        let tmp = dir.join(format!("desktop_icons.{}.tmp", std::process::id()));
        {
            let mut file = fs::File::create(&tmp)
                .map_err(|e| format!("无法创建桌面图标快照临时文件：{e}"))?;
            file.write_all(json.as_bytes())
                .map_err(|e| format!("无法写入桌面图标快照：{e}"))?;
            let _ = file.sync_all();
        }
        atomic_replace(&tmp, &path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("无法保存桌面图标快照：{e}")
        })?;
        Ok(())
    }

    /// Records the desktop layout captured while the taskbar is docked.
    pub fn update_docked(&mut self, bucket: &str, snapshot: BTreeMap<String, IconPoint>) {
        if snapshot.is_empty() {
            return;
        }
        self.buckets.entry(bucket.to_string()).or_default().docked = Some(snapshot);
    }

    /// Records the desktop layout captured while the taskbar is auto-hidden.
    pub fn update_autohide(&mut self, bucket: &str, snapshot: BTreeMap<String, IconPoint>) {
        if snapshot.is_empty() {
            return;
        }
        self.buckets.entry(bucket.to_string()).or_default().autohide = Some(snapshot);
    }

    /// Returns the layout to restore after enabling auto-hide:
    /// prefers the bucket's saved `autohide` snapshot (preserving any manual
    /// rearrangements made while enabled), and falls back to `docked` on first enable.
    pub fn target_for_autohide(&self, bucket: &str) -> Option<&BTreeMap<String, IconPoint>> {
        let entry = self.buckets.get(bucket)?;
        if let Some(ref auto) = entry.autohide {
            if !auto.is_empty() {
                return Some(auto);
            }
        }
        entry.docked.as_ref().filter(|m| !m.is_empty())
    }

    /// Returns the layout to restore after returning to a docked taskbar.
    pub fn target_for_docked(&self, bucket: &str) -> Option<&BTreeMap<String, IconPoint>> {
        let entry = self.buckets.get(bucket)?;
        entry.docked.as_ref().filter(|m| !m.is_empty())
    }
}

/// Computes the exact `(listview_index, target_point)` writes needed to restore
/// a desktop layout safely:
///
/// - Only updates icons present in **both** `target` and `current_items`
///   (icons added since the snapshot stay untouched in place; deleted icons are ignored).
/// - Deduplicates repeated icon names so two identically named items are never stacked
///   onto the exact same coordinate.
/// - When `clamp_work_area` is provided (restoring `docked` state), clamps extreme
///   bottom-row coordinates that lie horizontally within the primary work area so
///   no icon falls underneath the docked taskbar, while leaving secondary-monitor
///   coordinates outside `[work_area.left, work_area.right)` untouched.
pub fn plan_restore(
    target: &BTreeMap<String, IconPoint>,
    current_items: &[(usize, String)],
    clamp_work_area: Option<WorkAreaRect>,
    icon_cell: (i32, i32),
) -> Vec<(usize, IconPoint)> {
    let cell_w = icon_cell.0.clamp(32, 400);
    let cell_h = icon_cell.1.clamp(32, 400);
    let mut matched_names: HashSet<&str> = HashSet::with_capacity(current_items.len());
    let mut plan = Vec::with_capacity(current_items.len());

    for (idx, name) in current_items {
        let Some(&saved) = target.get(name) else {
            continue;
        };
        if !matched_names.insert(name.as_str()) {
            continue;
        }
        let mut pt = saved;
        if let Some(wa) = clamp_work_area {
            pt = clamp_point_to_work_area(pt, wa, cell_w, cell_h);
        }
        plan.push((*idx, pt));
    }
    plan
}

fn clamp_point_to_work_area(
    pt: IconPoint,
    wa: WorkAreaRect,
    cell_w: i32,
    cell_h: i32,
) -> IconPoint {
    // Only clamp icons whose horizontal coordinate falls inside this monitor's work area,
    // so multi-monitor icons placed on secondary displays are never pulled onto primary.
    if pt.x < wa.left || pt.x >= wa.right {
        return pt;
    }
    let max_x = (wa.right - cell_w).max(wa.left);
    let max_y = (wa.bottom - cell_h).max(wa.top);
    let mut out = pt;

    // Guard against icons overflowing the right edge of the primary work area.
    if out.x > max_x && out.x < wa.right {
        out.x = max_x;
    }

    // Clamp bottom-row icons that would extend below the docked taskbar work area.
    // Limit the vertical band to icons belonging to this monitor so vertically stacked
    // secondary displays below the primary monitor are not disrupted.
    if out.y > max_y && out.y <= wa.bottom + cell_h {
        out.y = max_y;
    } else if wa.top > 0 && out.y >= 0 && out.y < wa.top {
        // Also handle top-docked taskbar edge case.
        out.y = wa.top;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn bucket_key_formats_common_windows_scales() {
        assert_eq!(bucket_key(3840, 2160, 168), "3840x2160@175");
        assert_eq!(bucket_key(2560, 1440, 120), "2560x1440@125");
        assert_eq!(bucket_key(1920, 1080, 96), "1920x1080@100");
        assert_eq!(bucket_key(3840, 2160, 144), "3840x2160@150");
        assert_eq!(bucket_key(3840, 2160, 192), "3840x2160@200");
    }

    #[test]
    fn store_roundtrip_and_dual_state_fallback() {
        let dir = tempdir().unwrap();
        let bucket = bucket_key(3840, 2160, 168);

        let mut store = DesktopIconStore::load(dir.path());
        assert!(store.target_for_autohide(&bucket).is_none());
        assert!(store.target_for_docked(&bucket).is_none());

        let mut docked = BTreeMap::new();
        docked.insert("此电脑".to_string(), IconPoint { x: 25, y: 12 });
        docked.insert("回收站".to_string(), IconPoint { x: 25, y: 155 });
        store.update_docked(&bucket, docked.clone());
        store.save(dir.path()).unwrap();

        // Reload and verify first-enable fallback to docked snapshot.
        let mut reloaded = DesktopIconStore::load(dir.path());
        assert_eq!(reloaded.target_for_autohide(&bucket), Some(&docked));
        assert_eq!(reloaded.target_for_docked(&bucket), Some(&docked));

        // User rearranges icons while auto-hide is enabled -> saved in autohide snapshot.
        let mut autohide = BTreeMap::new();
        autohide.insert("此电脑".to_string(), IconPoint { x: 156, y: 12 });
        autohide.insert("回收站".to_string(), IconPoint { x: 25, y: 2004 });
        reloaded.update_autohide(&bucket, autohide.clone());
        reloaded.save(dir.path()).unwrap();

        let final_store = DesktopIconStore::load(dir.path());
        // Autohide target now returns autohide snapshot; docked target stays independent.
        assert_eq!(final_store.target_for_autohide(&bucket), Some(&autohide));
        assert_eq!(final_store.target_for_docked(&bucket), Some(&docked));
    }

    #[test]
    fn bucket_isolation_across_resolutions_and_dpis() {
        let mut store = DesktopIconStore::default();
        let b4k = bucket_key(3840, 2160, 168);
        let b1080 = bucket_key(1920, 1080, 96);

        let mut map4k = BTreeMap::new();
        map4k.insert("A".to_string(), IconPoint { x: 100, y: 200 });
        let mut map1080 = BTreeMap::new();
        map1080.insert("A".to_string(), IconPoint { x: 20, y: 40 });

        store.update_docked(&b4k, map4k.clone());
        store.update_docked(&b1080, map1080.clone());

        assert_eq!(store.target_for_docked(&b4k), Some(&map4k));
        assert_eq!(store.target_for_docked(&b1080), Some(&map1080));
    }

    #[test]
    fn plan_restore_preserves_new_icons_and_ignores_deleted() {
        let mut snapshot = BTreeMap::new();
        snapshot.insert("Keep".to_string(), IconPoint { x: 25, y: 12 });
        snapshot.insert("Deleted".to_string(), IconPoint { x: 25, y: 155 });

        let current = vec![
            (0, "Keep".to_string()),
            (1, "NewlyAdded.txt".to_string()),
        ];

        let plan = plan_restore(&snapshot, &current, None, (131, 143));
        assert_eq!(plan, vec![(0, IconPoint { x: 25, y: 12 })]);
    }

    #[test]
    fn plan_restore_clamps_bottom_row_into_docked_work_area_without_touching_secondary_monitor() {
        let wa = WorkAreaRect {
            left: 0,
            top: 0,
            right: 3840,
            bottom: 2076,
        };
        let mut snapshot = BTreeMap::new();
        // Normal row inside docked work area (1861 + 143 = 2004 <= 2076) -> unchanged
        snapshot.insert("Row14".to_string(), IconPoint { x: 25, y: 1861 });
        // Extreme 15th-row icon from autohide (2004 + 143 = 2147 > 2076) -> clamped to 2076 - 143 = 1933
        snapshot.insert("Row15".to_string(), IconPoint { x: 25, y: 2004 });
        // Icon on secondary monitor to the right (x = 4000 >= 3840) -> untouched
        snapshot.insert("SecondMonitor".to_string(), IconPoint { x: 4000, y: 2004 });
        // Icon on secondary monitor to the left (x = -1000 < 0) -> untouched
        snapshot.insert("LeftMonitor".to_string(), IconPoint { x: -1000, y: 2004 });

        let current = vec![
            (0, "Row14".to_string()),
            (1, "Row15".to_string()),
            (2, "SecondMonitor".to_string()),
            (3, "LeftMonitor".to_string()),
        ];

        let plan = plan_restore(&snapshot, &current, Some(wa), (131, 143));
        assert_eq!(
            plan,
            vec![
                (0, IconPoint { x: 25, y: 1861 }),
                (1, IconPoint { x: 25, y: 1933 }),
                (2, IconPoint { x: 4000, y: 2004 }),
                (3, IconPoint { x: -1000, y: 2004 }),
            ]
        );
    }
}
