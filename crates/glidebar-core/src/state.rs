//! Taskbar interaction state types, IPC settings encoding, and occlusion policy.
//!
//! Separated cleanly from Win32 / Explorer FFI so all state transitions,
//! bit-packed IPC protocols, and z-order occlusion policies are exhaustively
//! unit-tested independently of the Windows desktop.

/// Lifecycle phase of the GlideBar taskbar controller.
/// Numeric values are exposed via `GlideBar.Phase` window property and must remain stable.
#[repr(usize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Idle = 1,
    Hidden = 2,
    Showing = 3,
    Shown = 4,
    Hiding = 5,
}

impl Phase {
    pub fn from_raw(value: usize) -> Option<Self> {
        match value {
            1 => Some(Self::Idle),
            2 => Some(Self::Hidden),
            3 => Some(Self::Showing),
            4 => Some(Self::Shown),
            5 => Some(Self::Hiding),
            _ => None,
        }
    }

    #[inline]
    pub const fn is_running(self) -> bool {
        matches!(self, Self::Showing | Self::Hiding)
    }

    #[inline]
    pub const fn is_ready(self) -> bool {
        (self as usize) >= (Self::Hidden as usize)
    }
}

/// Structured initialization failure code written by `glidebar.dll` onto
/// `Shell_TrayWnd` (`GlideBar.LastError`) so `GlideBar.exe` can accurately
/// distinguish ABI mismatches, symbol download failures, and Windows
/// `taskbar.dll` internal layout changes.
#[repr(usize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModInitError {
    WindhawkApiMissing = 1,
    TaskbarDllLoadFailed = 2,
    SymbolResolveFailed = 3,
    TaskbarLayoutChanged = 4,
    WindowMessageFailed = 5,
}

impl ModInitError {
    pub fn from_raw(value: usize) -> Option<Self> {
        match value {
            1 => Some(Self::WindhawkApiMissing),
            2 => Some(Self::TaskbarDllLoadFailed),
            3 => Some(Self::SymbolResolveFailed),
            4 => Some(Self::TaskbarLayoutChanged),
            5 => Some(Self::WindowMessageFailed),
            _ => None,
        }
    }
}

/// Validated runtime parameters applied to the taskbar extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskbarSettings {
    pub edge: i32,
    pub show_ms: i32,
    pub hide_ms: i32,
    pub leave_ms: i32,
    pub fullscreen: bool,
    pub diagnostics: bool,
}

impl Default for TaskbarSettings {
    fn default() -> Self {
        Self {
            edge: 8,
            show_ms: 165,
            hide_ms: 145,
            leave_ms: 28,
            fullscreen: false,
            diagnostics: false,
        }
    }
}

impl TaskbarSettings {
    pub const EDGE_MIN: i32 = 1;
    pub const EDGE_MAX: i32 = 32;
    pub const SHOW_MIN: i32 = 60;
    pub const SHOW_MAX: i32 = 500;
    pub const HIDE_MIN: i32 = 60;
    pub const HIDE_MAX: i32 = 500;
    pub const LEAVE_MIN: i32 = 0;
    pub const LEAVE_MAX: i32 = 500;

    /// Clamps raw settings loaded from Windhawk INI storage into safe ranges.
    pub fn clamped(
        edge: i32,
        show_ms: i32,
        hide_ms: i32,
        leave_ms: i32,
        fullscreen: bool,
        diagnostics: bool,
    ) -> Self {
        Self {
            edge: edge.clamp(Self::EDGE_MIN, Self::EDGE_MAX),
            show_ms: show_ms.clamp(Self::SHOW_MIN, Self::SHOW_MAX),
            hide_ms: hide_ms.clamp(Self::HIDE_MIN, Self::HIDE_MAX),
            leave_ms: leave_ms.clamp(Self::LEAVE_MIN, Self::LEAVE_MAX),
            fullscreen,
            diagnostics,
        }
    }

    /// Validates that every numeric parameter falls within the documented range.
    pub fn is_valid(&self) -> bool {
        (Self::EDGE_MIN..=Self::EDGE_MAX).contains(&self.edge)
            && (Self::SHOW_MIN..=Self::SHOW_MAX).contains(&self.show_ms)
            && (Self::HIDE_MIN..=Self::HIDE_MAX).contains(&self.hide_ms)
            && (Self::LEAVE_MIN..=Self::LEAVE_MAX).contains(&self.leave_ms)
    }

    /// Encodes settings into `(wparam, lparam)` for the `GlideBar.Settings.1` message.
    ///
    /// Layout:
    /// - `wp`: bits `0..8` = `edge`, bits `8..18` = `show_ms`, bit `18` = `fullscreen`
    /// - `lp`: bits `0..10` = `hide_ms`, bits `10..20` = `leave_ms`
    pub fn encode_ipc(&self) -> Option<(usize, isize)> {
        if !self.is_valid() {
            return None;
        }
        let wp = (self.edge as usize)
            | ((self.show_ms as usize) << 8)
            | if self.fullscreen { 1usize << 18 } else { 0 };
        let lp = (self.hide_ms as isize) | ((self.leave_ms as isize) << 10);
        Some((wp, lp))
    }

    /// Decodes `(wparam, lparam)` from a `GlideBar.Settings.1` IPC message while
    /// preserving the mod's current `diagnostics` flag.
    pub fn decode_ipc(wp: usize, lp: isize, diagnostics: bool) -> Option<Self> {
        if wp > 0x7_FFFF || !(0..=0xF_FFFF).contains(&lp) {
            return None;
        }
        let edge = (wp & 0xFF) as i32;
        let show_ms = ((wp >> 8) & 0x3FF) as i32;
        let hide_ms = (lp & 0x3FF) as i32;
        let leave_ms = ((lp >> 10) & 0x3FF) as i32;
        let fullscreen = (wp & (1usize << 18)) != 0;
        let candidate = Self {
            edge,
            show_ms,
            hide_ms,
            leave_ms,
            fullscreen,
            diagnostics,
        };
        candidate.is_valid().then_some(candidate)
    }
}

/// Simple integer rectangle matching Win32 `RECT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    #[inline]
    pub const fn width(self) -> i32 {
        self.right - self.left
    }

    #[inline]
    pub const fn height(self) -> i32 {
        self.bottom - self.top
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    /// Returns true if two half-open rectangles share a non-empty area.
    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.left < other.right
            && self.right > other.left
            && self.top < other.bottom
            && self.bottom > other.top
    }

    /// Returns true if `self` completely covers `screen`.
    #[inline]
    pub const fn covers(self, screen: Self) -> bool {
        !self.is_empty()
            && self.left <= screen.left
            && self.right >= screen.right
            && self.top <= screen.top
            && self.bottom >= screen.bottom
    }
}

/// Tracks whether GlideBar changed the taskbar's `WS_EX_TOPMOST` style during
/// the current reveal cycle so repeated z-order raises never forget the original state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TopmostRestore {
    /// GlideBar has not raised the taskbar during the current reveal cycle.
    #[default]
    Untouched,
    /// Taskbar was NOT topmost before GlideBar's first raise -> `lower()` must undo it.
    RestoreNotTopmost,
    /// Taskbar was ALREADY topmost before GlideBar's first raise -> `lower()` must keep it.
    KeepTopmost,
}

impl TopmostRestore {
    /// Records the pre-raise topmost state on the first raise of a reveal cycle.
    /// Subsequent re-raises preserve the initial record so GlideBar never loses
    /// track of its own topmost mutation.
    pub fn record_raise(&mut self, was_topmost_before_call: bool) {
        if *self == Self::Untouched {
            *self = if was_topmost_before_call {
                Self::KeepTopmost
            } else {
                Self::RestoreNotTopmost
            };
        }
    }

    /// Consumes the state when lowering/resetting, returning `true` iff GlideBar
    /// should call `SetWindowPos(HWND_NOTOPMOST)`.
    pub fn take_should_demote(&mut self) -> bool {
        let demote = *self == Self::RestoreNotTopmost;
        *self = Self::Untouched;
        demote
    }
}

/// Periodic occlusion re-check cadence while cursor stays over the taskbar (ms).
pub const OCCLUSION_RECHECK_MS: u64 = 64;

/// Classification of a window observed during occlusion checking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKind {
    None,
    Taskbar,
    Desktop,
    SystemPanel,
    TaskSwitcher,
    Application,
}

/// Pure decision inputs for whether the taskbar is occluded and should be raised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OcclusionCheck {
    pub allow_fullscreen: bool,
    pub front_kind: WindowKind,
    pub front_covers_screen: bool,
    pub under_kind: WindowKind,
    pub under_covers_screen: bool,
    pub under_intersects_taskbar: bool,
}

/// Determines whether GlideBar should raise `Shell_TrayWnd` to `HWND_TOPMOST`
/// without stealing focus.
///
/// Key invariants (fixing Bug 1 — Alt+Tab & topmost popup occlusion):
/// - Does NOT require `under == front` (multi-window Alt+Tab where a centered foreground
///   window sits above a maximized background window or a topmost overlay sits over the bar).
/// - Does NOT block re-raising when already raised earlier in the same reveal cycle.
/// - Excludes desktop, taskbar itself, system panels/previews/popups, and Alt+Tab switcher.
/// - Respects the `fullscreen` preference for both foreground and hit-tested windows.
/// - Requires the occluding window's rectangle to intersect the taskbar rectangle.
pub fn should_raise_above_occlusion(input: OcclusionCheck) -> bool {
    if matches!(
        input.front_kind,
        WindowKind::SystemPanel | WindowKind::TaskSwitcher
    ) {
        return false;
    }
    if input.front_covers_screen && !input.allow_fullscreen {
        return false;
    }
    if input.under_kind != WindowKind::Application {
        return false;
    }
    if !input.under_intersects_taskbar {
        return false;
    }
    if input.under_covers_screen && !input.allow_fullscreen {
        return false;
    }
    true
}

/// Duration (ms) to suppress transient `on_slide(show=true)` uncloaking while
/// handing passive fallback focus from `Shell_TrayWnd` to the next normal window.
pub const PASSIVE_HANDOFF_SUPPRESS_MS: u64 = 150;

/// Inputs for detecting a passive focus fallback to `Shell_TrayWnd` when a
/// tray-resident app (e.g. WeChat 4.0 Qt) hides itself with `SW_HIDE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PassiveActivateCheck {
    pub ready: bool,
    pub phase: Phase,
    /// `LOWORD(wParam)` from `WM_ACTIVATE` (`WA_ACTIVE == 1`, `WA_CLICKACTIVE == 2`).
    pub activate_code: u16,
    /// `HIWORD(wParam) != 0` from `WM_ACTIVATE`.
    pub minimized: bool,
    /// True if either `VK_LWIN` or `VK_RWIN` is currently held down.
    pub win_key_down: bool,
    /// True if cursor is in `Zone::Outside` and not over a shell panel.
    pub pointer_outside: bool,
    /// True if `prev = HWND(lParam)` is null, hidden (`!IsWindowVisible`), or iconic (`IsIconic`).
    pub prev_window_gone: bool,
}

/// Enforces all five safety conditions before treating `WM_ACTIVATE` on
/// `Shell_TrayWnd` as a passive focus fallback that should be handed off.
pub fn is_passive_tray_activate(check: PassiveActivateCheck) -> bool {
    const WA_ACTIVE: u16 = 1;
    check.ready
        && check.phase == Phase::Hidden
        && check.activate_code == WA_ACTIVE
        && !check.minimized
        && !check.win_key_down
        && check.pointer_outside
        && check.prev_window_gone
}

/// Properties of a candidate top-level window when searching Z-order for a
/// safe foreground fallback target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FallbackWindowCandidate {
    pub visible: bool,
    pub iconic: bool,
    pub cloaked: bool,
    pub is_tool_window: bool,
    pub is_no_activate: bool,
    pub is_shell_or_panel: bool,
    pub non_empty_rect: bool,
}

/// Returns true iff a top-level Z-order window is a valid normal application
/// window to receive handed-off foreground focus.
pub fn is_valid_fallback_window(c: FallbackWindowCandidate) -> bool {
    c.visible
        && !c.iconic
        && !c.cloaked
        && !c.is_tool_window
        && !c.is_no_activate
        && !c.is_shell_or_panel
        && c.non_empty_rect
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_roundtrip_all_boundaries() {
        for edge in [1, 8, 16, 32] {
            for show in [60, 165, 500] {
                for hide in [60, 145, 500] {
                    for leave in [0, 28, 500] {
                        for fullscreen in [false, true] {
                            let s = TaskbarSettings {
                                edge,
                                show_ms: show,
                                hide_ms: hide,
                                leave_ms: leave,
                                fullscreen,
                                diagnostics: true,
                            };
                            let (wp, lp) = s.encode_ipc().expect("valid settings");
                            let decoded =
                                TaskbarSettings::decode_ipc(wp, lp, true).expect("valid ipc");
                            assert_eq!(decoded, s);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn ipc_rejects_out_of_range_and_extra_bits() {
        assert!(TaskbarSettings::decode_ipc(0, 0, false).is_none());
        assert!(TaskbarSettings::decode_ipc(0x8_0000, 145, false).is_none());
        assert!(TaskbarSettings::decode_ipc(8 | (165 << 8), -1, false).is_none());
        assert!(TaskbarSettings::decode_ipc(8 | (165 << 8), 0x10_0000, false).is_none());
        assert!(TaskbarSettings::decode_ipc(33 | (165 << 8), 145, false).is_none());
        assert!(TaskbarSettings::decode_ipc(8 | (59 << 8), 145, false).is_none());
        assert!(TaskbarSettings::decode_ipc(8 | (165 << 8), 501, false).is_none());
    }

    #[test]
    fn topmost_restore_preserves_first_raise_state() {
        // Case 1: taskbar was NOT topmost initially, raised twice -> must demote on lower
        let mut restore = TopmostRestore::Untouched;
        restore.record_raise(false);
        assert_eq!(restore, TopmostRestore::RestoreNotTopmost);
        // Second raise observes WS_EX_TOPMOST == true (set by GlideBar itself)
        restore.record_raise(true);
        assert_eq!(restore, TopmostRestore::RestoreNotTopmost);
        assert!(restore.take_should_demote());
        assert_eq!(restore, TopmostRestore::Untouched);

        // Case 2: taskbar was ALREADY topmost initially -> must NOT demote on lower
        restore.record_raise(true);
        assert_eq!(restore, TopmostRestore::KeepTopmost);
        restore.record_raise(true);
        assert_eq!(restore, TopmostRestore::KeepTopmost);
        assert!(!restore.take_should_demote());
        assert_eq!(restore, TopmostRestore::Untouched);
    }

    #[test]
    fn occlusion_policy_handles_alttab_and_overlays() {
        // Foreground is small centered window, cursor hits maximized background or topmost overlay
        assert!(should_raise_above_occlusion(OcclusionCheck {
            allow_fullscreen: true,
            front_kind: WindowKind::Application,
            front_covers_screen: false,
            under_kind: WindowKind::Application,
            under_covers_screen: false,
            under_intersects_taskbar: true,
        }));

        // Foreground is Alt+Tab switcher -> must NOT raise above it
        assert!(!should_raise_above_occlusion(OcclusionCheck {
            allow_fullscreen: true,
            front_kind: WindowKind::TaskSwitcher,
            front_covers_screen: false,
            under_kind: WindowKind::Application,
            under_covers_screen: false,
            under_intersects_taskbar: true,
        }));

        // Cursor hits system panel / preview -> must NOT raise above it
        assert!(!should_raise_above_occlusion(OcclusionCheck {
            allow_fullscreen: true,
            front_kind: WindowKind::Application,
            front_covers_screen: false,
            under_kind: WindowKind::SystemPanel,
            under_covers_screen: false,
            under_intersects_taskbar: true,
        }));

        // Cursor hits desktop -> no raise needed
        assert!(!should_raise_above_occlusion(OcclusionCheck {
            allow_fullscreen: true,
            front_kind: WindowKind::Desktop,
            front_covers_screen: false,
            under_kind: WindowKind::Desktop,
            under_covers_screen: false,
            under_intersects_taskbar: true,
        }));

        // Fullscreen disabled and foreground covers screen -> must NOT raise
        assert!(!should_raise_above_occlusion(OcclusionCheck {
            allow_fullscreen: false,
            front_kind: WindowKind::Application,
            front_covers_screen: true,
            under_kind: WindowKind::Application,
            under_covers_screen: true,
            under_intersects_taskbar: true,
        }));

        // Non-intersecting window -> must NOT raise
        assert!(!should_raise_above_occlusion(OcclusionCheck {
            allow_fullscreen: true,
            front_kind: WindowKind::Application,
            front_covers_screen: false,
            under_kind: WindowKind::Application,
            under_covers_screen: false,
            under_intersects_taskbar: false,
        }));
    }

    #[test]
    fn passive_tray_activate_enforces_all_five_guards() {
        let valid = PassiveActivateCheck {
            ready: true,
            phase: Phase::Hidden,
            activate_code: 1, // WA_ACTIVE
            minimized: false,
            win_key_down: false,
            pointer_outside: true,
            prev_window_gone: true,
        };
        assert!(is_passive_tray_activate(valid));

        // Guard 1: must be ready and in Phase::Hidden
        assert!(!is_passive_tray_activate(PassiveActivateCheck {
            ready: false,
            ..valid
        }));
        assert!(!is_passive_tray_activate(PassiveActivateCheck {
            phase: Phase::Shown,
            ..valid
        }));
        assert!(!is_passive_tray_activate(PassiveActivateCheck {
            phase: Phase::Showing,
            ..valid
        }));
        assert!(!is_passive_tray_activate(PassiveActivateCheck {
            phase: Phase::Hiding,
            ..valid
        }));

        // Guard 2: must be WA_ACTIVE(1) and not minimized (excludes WA_CLICKACTIVE=2 & WA_INACTIVE=0)
        assert!(!is_passive_tray_activate(PassiveActivateCheck {
            activate_code: 2,
            ..valid
        }));
        assert!(!is_passive_tray_activate(PassiveActivateCheck {
            activate_code: 0,
            ..valid
        }));
        assert!(!is_passive_tray_activate(PassiveActivateCheck {
            minimized: true,
            ..valid
        }));

        // Guard 3: must not fire while Win key is pressed (Win / Win+T / Win+B)
        assert!(!is_passive_tray_activate(PassiveActivateCheck {
            win_key_down: true,
            ..valid
        }));

        // Guard 4: cursor must be outside taskbar band and not over a shell panel
        assert!(!is_passive_tray_activate(PassiveActivateCheck {
            pointer_outside: false,
            ..valid
        }));

        // Guard 5: previous active window must be gone (null / hidden / iconic)
        assert!(!is_passive_tray_activate(PassiveActivateCheck {
            prev_window_gone: false,
            ..valid
        }));
    }

    #[test]
    fn fallback_window_candidate_filters_non_app_windows() {
        let normal = FallbackWindowCandidate {
            visible: true,
            iconic: false,
            cloaked: false,
            is_tool_window: false,
            is_no_activate: false,
            is_shell_or_panel: false,
            non_empty_rect: true,
        };
        assert!(is_valid_fallback_window(normal));
        assert!(!is_valid_fallback_window(FallbackWindowCandidate {
            visible: false,
            ..normal
        }));
        assert!(!is_valid_fallback_window(FallbackWindowCandidate {
            iconic: true,
            ..normal
        }));
        assert!(!is_valid_fallback_window(FallbackWindowCandidate {
            cloaked: true,
            ..normal
        }));
        assert!(!is_valid_fallback_window(FallbackWindowCandidate {
            is_tool_window: true,
            ..normal
        }));
        assert!(!is_valid_fallback_window(FallbackWindowCandidate {
            is_no_activate: true,
            ..normal
        }));
        assert!(!is_valid_fallback_window(FallbackWindowCandidate {
            is_shell_or_panel: true,
            ..normal
        }));
        assert!(!is_valid_fallback_window(FallbackWindowCandidate {
            non_empty_rect: false,
            ..normal
        }));
    }
}
