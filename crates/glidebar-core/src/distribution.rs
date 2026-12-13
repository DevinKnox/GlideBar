//! Release metadata, semantic versioning, and distribution file manifest.

use std::cmp::Ordering;
use std::fmt;

pub const APP_NAME: &str = "GlideBar";
pub const REPOSITORY: &str = "DevinKnox/GlideBar";
pub const RELEASES_PAGE: &str = "https://github.com/DevinKnox/GlideBar/releases";
pub const RELEASES_API: &str = "https://api.github.com/repos/DevinKnox/GlideBar/releases/latest";
pub const ALLOWED_ASSET_HOST: &str = "release-assets.githubusercontent.com";
pub const PACKAGE_NAME: &str = "GlideBar-win-x64.zip";

pub const CURRENT_VERSION: SemVer = SemVer::new(1, 1, 0);

/// Canonical list of runtime files shared by packaging and self-update replacement.
/// User settings (`data/settings.json`) and downloaded debug symbols (`Symbols/`) are preserved.
/// `GlideBar.exe` is intentionally placed last so it is renamed last on the running volume.
pub const FILES: &[&str] = &[
    "work/portable/windhawk.exe",
    "work/portable/windhawk.ini",
    "work/portable/AppData/settings.ini",
    "work/portable/AppData/Engine/settings.ini",
    "work/portable/Engine/$R1/engine.ini",
    "work/portable/Engine/$R1/32/msdia140_windhawk.dll",
    "work/portable/Engine/$R1/32/symsrv_windhawk.dll",
    "work/portable/Engine/$R1/32/symsrv.yes",
    "work/portable/Engine/$R1/32/windhawk.dll",
    "work/portable/Engine/$R1/64/msdia140_windhawk.dll",
    "work/portable/Engine/$R1/64/symsrv_windhawk.dll",
    "work/portable/Engine/$R1/64/symsrv.yes",
    "work/portable/Engine/$R1/64/windhawk.dll",
    "work/portable/AppData/Engine/Mods/64/glidebar.dll",
    "work/portable/AppData/Engine/Mods/glidebar.ini",
    "GlideBar.exe",
];

/// Strict `MAJOR.MINOR.PATCH` semantic version used for releases and PE verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SemVer {
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

impl SemVer {
    pub const fn new(major: u16, minor: u16, patch: u16) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// Parses a strict `MAJOR.MINOR.PATCH` string with no leading zeros or extra components.
    pub fn parse_strict(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let major_s = parts.next()?;
        let minor_s = parts.next()?;
        let patch_s = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        let major = parse_component(major_s)?;
        let minor = parse_component(minor_s)?;
        let patch = parse_component(patch_s)?;
        let v = Self::new(major, minor, patch);
        if v.to_string() != text {
            return None;
        }
        Some(v)
    }

    /// Parses a strict `vMAJOR.MINOR.PATCH` GitHub release tag.
    pub fn parse_tag(tag: &str) -> Option<Self> {
        let rest = tag.strip_prefix('v')?;
        Self::parse_strict(rest)
    }
}

fn parse_component(s: &str) -> Option<u16> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if s.len() > 1 && s.starts_with('0') {
        return None;
    }
    s.parse::<u16>().ok()
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch))
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_strict_tags_and_compares() {
        assert_eq!(SemVer::parse_tag("v1.0.0"), Some(SemVer::new(1, 0, 0)));
        assert_eq!(SemVer::parse_tag("v1.2.10"), Some(SemVer::new(1, 2, 10)));
        assert!(SemVer::parse_tag("1.0.0").is_none());
        assert!(SemVer::parse_tag("v1.0").is_none());
        assert!(SemVer::parse_tag("v1.0.0.0").is_none());
        assert!(SemVer::parse_tag("v01.0.0").is_none());
        assert!(SemVer::parse_tag("v1.0.0-beta").is_none());
        assert!(SemVer::new(1, 1, 1) > CURRENT_VERSION);
        assert!(CURRENT_VERSION > SemVer::new(1, 0, 0));
        assert_eq!(FILES.last().copied(), Some("GlideBar.exe"));
    }
}
