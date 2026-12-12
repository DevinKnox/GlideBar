//! Single-source-of-truth responsive layout, hit-testing, slider metadata,
//! and UI Automation control tree descriptors.

use glidebar_core::preferences::Preferences;
use glidebar_core::state::TaskbarSettings;

pub const DEFAULT_WINDOW_WIDTH: f32 = 860.0;
pub const DEFAULT_WINDOW_HEIGHT: f32 = 696.0;
pub const MIN_WINDOW_WIDTH: f32 = 740.0;
pub const MIN_WINDOW_HEIGHT: f32 = 520.0;
pub const SIDEBAR_WIDTH: f32 = 204.0;

/// Active navigation page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Motion,
    Updates,
}

/// Visual accent state of the taskbar status indicator dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Idle,
    Active,
    Busy,
    Error,
}

/// Logical DIP rectangle.
#[derive(Debug, Clone, Copy, Default)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectF {
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn xywh(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }

    #[inline]
    pub fn width(self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    #[inline]
    pub fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    #[inline]
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }

    #[inline]
    pub fn offset_y(self, dy: f32) -> Self {
        Self {
            left: self.left,
            top: self.top + dy,
            right: self.right,
            bottom: self.bottom + dy,
        }
    }

    #[inline]
    pub fn inset(self, dx: f32, dy: f32) -> Self {
        Self {
            left: self.left + dx,
            top: self.top + dy,
            right: self.right - dx,
            bottom: self.bottom - dy,
        }
    }
}

/// Every interactive and UIA-exposed control in GlideBar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum ControlId {
    MotionTab = 1,
    UpdatesTab = 2,
    Version = 3,
    Exit = 4,
    Status = 5,
    Hint = 6,
    Enabled = 7,
    Reset = 8,
    Edge = 9,
    EdgeReading = 10,
    Show = 11,
    ShowReading = 12,
    Hide = 13,
    HideReading = 14,
    Leave = 15,
    LeaveReading = 16,
    Fullscreen = 17,
    SaveState = 18,
    CurrentVersion = 19,
    UpdateState = 20,
    Check = 21,
    Install = 22,
    Automatic = 23,
    Releases = 24,
    RuntimeVersion = 25,
    RuntimeState = 26,
    RuntimeCheck = 27,
    RuntimeInstall = 28,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    RadioTab,
    Button,
    Switch,
    Slider,
    Text,
}

#[derive(Debug, Clone, Copy)]
pub struct SliderSpec {
    pub min: i32,
    pub max: i32,
    pub small_step: i32,
    pub large_step: i32,
    pub unit: &'static str,
    pub label: &'static str,
    pub tooltip: &'static str,
}

impl ControlId {
    pub const fn automation_id(self) -> &'static str {
        match self {
            Self::MotionTab => "MotionTab",
            Self::UpdatesTab => "UpdatesTab",
            Self::Version => "Version",
            Self::Exit => "Exit",
            Self::Status => "Status",
            Self::Hint => "Hint",
            Self::Enabled => "Enabled",
            Self::Reset => "Reset",
            Self::Edge => "Edge",
            Self::EdgeReading => "EdgeReading",
            Self::Show => "Show",
            Self::ShowReading => "ShowReading",
            Self::Hide => "Hide",
            Self::HideReading => "HideReading",
            Self::Leave => "Leave",
            Self::LeaveReading => "LeaveReading",
            Self::Fullscreen => "Fullscreen",
            Self::SaveState => "SaveState",
            Self::CurrentVersion => "CurrentVersion",
            Self::UpdateState => "UpdateState",
            Self::Check => "Check",
            Self::Install => "Install",
            Self::Automatic => "Automatic",
            Self::Releases => "Releases",
            Self::RuntimeVersion => "RuntimeVersion",
            Self::RuntimeState => "RuntimeState",
            Self::RuntimeCheck => "RuntimeCheck",
            Self::RuntimeInstall => "RuntimeInstall",
        }
    }

    pub const fn kind(self) -> ControlKind {
        match self {
            Self::MotionTab | Self::UpdatesTab => ControlKind::RadioTab,
            Self::Exit
            | Self::Reset
            | Self::Check
            | Self::Install
            | Self::Releases
            | Self::RuntimeCheck
            | Self::RuntimeInstall => ControlKind::Button,
            Self::Enabled | Self::Fullscreen | Self::Automatic => ControlKind::Switch,
            Self::Edge | Self::Show | Self::Hide | Self::Leave => ControlKind::Slider,
            Self::Version
            | Self::Status
            | Self::Hint
            | Self::EdgeReading
            | Self::ShowReading
            | Self::HideReading
            | Self::LeaveReading
            | Self::SaveState
            | Self::CurrentVersion
            | Self::UpdateState
            | Self::RuntimeVersion
            | Self::RuntimeState => ControlKind::Text,
        }
    }

    pub const fn is_interactive(self) -> bool {
        !matches!(self.kind(), ControlKind::Text)
    }

    pub const fn slider_spec(self) -> Option<SliderSpec> {
        match self {
            Self::Edge => Some(SliderSpec {
                min: TaskbarSettings::EDGE_MIN,
                max: TaskbarSettings::EDGE_MAX,
                small_step: 1,
                large_step: 4,
                unit: "像素",
                label: "底部触发距离",
                tooltip: "1 至 32 个物理像素",
            }),
            Self::Show => Some(SliderSpec {
                min: TaskbarSettings::SHOW_MIN,
                max: TaskbarSettings::SHOW_MAX,
                small_step: 1,
                large_step: 10,
                unit: "毫秒",
                label: "展开时间",
                tooltip: "60 至 500 毫秒",
            }),
            Self::Hide => Some(SliderSpec {
                min: TaskbarSettings::HIDE_MIN,
                max: TaskbarSettings::HIDE_MAX,
                small_step: 1,
                large_step: 10,
                unit: "毫秒",
                label: "收起时间",
                tooltip: "60 至 500 毫秒",
            }),
            Self::Leave => Some(SliderSpec {
                min: TaskbarSettings::LEAVE_MIN,
                max: TaskbarSettings::LEAVE_MAX,
                small_step: 1,
                large_step: 10,
                unit: "毫秒",
                label: "离开后等待",
                tooltip: "0 至 500 毫秒",
            }),
            _ => None,
        }
    }

    pub fn slider_value(self, prefs: &Preferences) -> Option<i32> {
        match self {
            Self::Edge => Some(prefs.edge),
            Self::Show => Some(prefs.show),
            Self::Hide => Some(prefs.hide),
            Self::Leave => Some(prefs.leave),
            _ => None,
        }
    }
}

/// Computed layout metrics in logical DIPs for the current client size and scroll offset.
#[derive(Debug, Clone)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub page: Page,
    pub install_visible: bool,
    pub runtime_install_visible: bool,
    pub scroll_y: f32,
    pub content_height: f32,
    pub max_scroll: f32,

    // Sidebar
    pub sidebar_rect: RectF,
    pub brand_icon_rect: RectF,
    pub brand_title_rect: RectF,
    pub brand_sub_rect: RectF,
    pub motion_tab_rect: RectF,
    pub updates_tab_rect: RectF,
    pub version_rect: RectF,
    pub exit_btn_rect: RectF,

    // Content viewport
    pub viewport_rect: RectF,
    pub page_title_rect: RectF,

    // Motion page cards & controls
    pub hero_card_rect: RectF,
    pub status_dot_center: (f32, f32),
    pub status_text_rect: RectF,
    pub hint_text_rect: RectF,
    pub enabled_switch_rect: RectF,

    pub preview_card_rect: RectF,

    pub section_title_rect: RectF,
    pub reset_btn_rect: RectF,

    pub sliders_card_rect: RectF,
    pub slider_rows: [SliderRowRects; 4],

    pub fullscreen_card_rect: RectF,
    pub fullscreen_title_rect: RectF,
    pub fullscreen_note_rect: RectF,
    pub fullscreen_switch_rect: RectF,
    pub save_state_rect: RectF,

    // Updates page cards & controls
    pub version_card_rect: RectF,
    pub current_version_rect: RectF,
    pub update_state_rect: RectF,
    pub check_btn_rect: RectF,
    pub install_btn_rect: RectF,

    pub runtime_card_rect: RectF,
    pub runtime_title_rect: RectF,
    pub runtime_version_rect: RectF,
    pub runtime_state_rect: RectF,
    pub runtime_check_btn_rect: RectF,
    pub runtime_install_btn_rect: RectF,

    pub auto_card_rect: RectF,
    pub auto_title_rect: RectF,
    pub auto_note_rect: RectF,
    pub auto_switch_rect: RectF,

    pub repo_card_rect: RectF,
    pub repo_title_rect: RectF,
    pub repo_note_rect: RectF,
    pub releases_btn_rect: RectF,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SliderRowRects {
    pub id: Option<ControlId>,
    pub row_rect: RectF,
    pub label_rect: RectF,
    pub track_hit_rect: RectF,
    pub track_line_rect: RectF,
    pub reading_rect: RectF,
}

impl Layout {
    pub fn compute(
        width: f32,
        height: f32,
        page: Page,
        install_visible: bool,
        runtime_install_visible: bool,
        scroll_y: f32,
    ) -> Self {
        let w = width.max(400.0);
        let h = height.max(320.0);

        let sidebar_rect = RectF::xywh(0.0, 0.0, SIDEBAR_WIDTH, h);
        let brand_icon_rect = RectF::xywh(22.0, 24.0, 38.0, 38.0);
        let brand_title_rect = RectF::xywh(70.0, 23.0, SIDEBAR_WIDTH - 80.0, 22.0);
        let brand_sub_rect = RectF::xywh(70.0, 45.0, SIDEBAR_WIDTH - 80.0, 16.0);

        let nav_x = 14.0;
        let nav_w = SIDEBAR_WIDTH - 28.0;
        let motion_tab_rect = RectF::xywh(nav_x, 88.0, nav_w, 42.0);
        let updates_tab_rect = RectF::xywh(nav_x, 136.0, nav_w, 42.0);

        let exit_btn_rect = RectF::xywh(16.0, h - 54.0, SIDEBAR_WIDTH - 32.0, 36.0);
        let version_rect = RectF::xywh(16.0, h - 80.0, SIDEBAR_WIDTH - 32.0, 18.0);

        let viewport_rect = RectF::xywh(SIDEBAR_WIDTH, 0.0, w - SIDEBAR_WIDTH, h);
        let pad_x = 30.0;
        let content_x = SIDEBAR_WIDTH + pad_x;
        let content_w = (w - SIDEBAR_WIDTH - pad_x * 2.0).max(280.0);

        // Compute raw content height for scroll clamping
        let raw_content_h = match page {
            Page::Motion => 628.0,
            Page::Updates => 560.0,
        };
        let max_scroll = (raw_content_h - h).max(0.0);
        let scroll = scroll_y.clamp(0.0, max_scroll);
        let dy = -scroll;

        let page_title_rect = RectF::xywh(content_x, 22.0 + dy, content_w, 32.0);

        // --- Motion Page ---
        let hero_card_rect = RectF::xywh(content_x, 66.0 + dy, content_w, 84.0);
        let enabled_switch_rect = RectF::xywh(
            hero_card_rect.right - 20.0 - 48.0,
            hero_card_rect.top + (84.0 - 26.0) * 0.5,
            48.0,
            26.0,
        );
        let status_dot_center = (hero_card_rect.left + 25.0, hero_card_rect.top + 26.0);
        let status_text_rect = RectF::xywh(
            hero_card_rect.left + 38.0,
            hero_card_rect.top + 15.0,
            enabled_switch_rect.left - hero_card_rect.left - 50.0,
            22.0,
        );
        let hint_text_rect = RectF::xywh(
            hero_card_rect.left + 20.0,
            hero_card_rect.top + 41.0,
            enabled_switch_rect.left - hero_card_rect.left - 32.0,
            36.0,
        );

        let preview_card_rect = RectF::xywh(content_x, 162.0 + dy, content_w, 78.0);

        let section_y = 254.0 + dy;
        let reset_btn_rect = RectF::xywh(content_x + content_w - 86.0, section_y, 86.0, 28.0);
        let section_title_rect = RectF::xywh(content_x + 2.0, section_y + 2.0, content_w - 100.0, 24.0);

        let sliders_card_rect = RectF::xywh(content_x, 292.0 + dy, content_w, 196.0);
        let row_h = 46.0;
        let slider_ids = [
            ControlId::Edge,
            ControlId::Show,
            ControlId::Hide,
            ControlId::Leave,
        ];
        let mut slider_rows = [SliderRowRects::default(); 4];
        for (i, sid) in slider_ids.iter().enumerate() {
            let ry = sliders_card_rect.top + 6.0 + (i as f32) * row_h;
            let row_rect = RectF::xywh(sliders_card_rect.left + 20.0, ry, content_w - 40.0, row_h);
            let label_rect = RectF::xywh(row_rect.left, ry, 108.0, row_h);
            let reading_w = 78.0;
            let reading_rect = RectF::xywh(row_rect.right - reading_w, ry + 10.0, reading_w, 26.0);
            let track_left = label_rect.right + 12.0;
            let track_right = reading_rect.left - 18.0;
            let track_hit_rect = RectF::new(track_left - 8.0, ry + 6.0, track_right + 8.0, ry + row_h - 6.0);
            let track_line_rect = RectF::new(track_left, ry + row_h * 0.5 - 2.5, track_right, ry + row_h * 0.5 + 2.5);
            slider_rows[i] = SliderRowRects {
                id: Some(*sid),
                row_rect,
                label_rect,
                track_hit_rect,
                track_line_rect,
                reading_rect,
            };
        }

        let fullscreen_card_rect = RectF::xywh(content_x, 500.0 + dy, content_w, 74.0);
        let fullscreen_switch_rect = RectF::xywh(
            fullscreen_card_rect.right - 20.0 - 48.0,
            fullscreen_card_rect.top + (74.0 - 26.0) * 0.5,
            48.0,
            26.0,
        );
        let fullscreen_title_rect = RectF::xywh(
            fullscreen_card_rect.left + 20.0,
            fullscreen_card_rect.top + 15.0,
            fullscreen_switch_rect.left - fullscreen_card_rect.left - 34.0,
            22.0,
        );
        let fullscreen_note_rect = RectF::xywh(
            fullscreen_card_rect.left + 20.0,
            fullscreen_card_rect.top + 41.0,
            fullscreen_switch_rect.left - fullscreen_card_rect.left - 34.0,
            22.0,
        );
        let save_state_rect = RectF::xywh(content_x + 2.0, 586.0 + dy, content_w - 4.0, 22.0);

        // --- Updates Page ---
        let version_card_rect = RectF::xywh(content_x, 64.0 + dy, content_w, 130.0);
        let current_version_rect = RectF::xywh(
            version_card_rect.left + 22.0,
            version_card_rect.top + 16.0,
            content_w - 44.0,
            24.0,
        );
        let update_state_rect = RectF::xywh(
            version_card_rect.left + 22.0,
            version_card_rect.top + 44.0,
            content_w - 44.0,
            32.0,
        );
        let check_btn_rect = RectF::xywh(
            version_card_rect.left + 22.0,
            version_card_rect.bottom - 48.0,
            106.0,
            32.0,
        );
        let install_btn_rect = RectF::xywh(
            check_btn_rect.right + 12.0,
            check_btn_rect.top,
            114.0,
            32.0,
        );

        // Windhawk portable runtime independent upgrade card
        let runtime_card_rect = RectF::xywh(content_x, 206.0 + dy, content_w, 142.0);
        let runtime_version_rect = RectF::xywh(
            runtime_card_rect.right - 22.0 - 118.0,
            runtime_card_rect.top + 15.0,
            118.0,
            24.0,
        );
        let runtime_title_rect = RectF::xywh(
            runtime_card_rect.left + 22.0,
            runtime_card_rect.top + 15.0,
            runtime_version_rect.left - runtime_card_rect.left - 32.0,
            24.0,
        );
        let runtime_state_rect = RectF::xywh(
            runtime_card_rect.left + 22.0,
            runtime_card_rect.top + 43.0,
            content_w - 44.0,
            42.0,
        );
        let runtime_check_btn_rect = RectF::xywh(
            runtime_card_rect.left + 22.0,
            runtime_card_rect.bottom - 48.0,
            112.0,
            32.0,
        );
        let runtime_install_btn_rect = RectF::xywh(
            runtime_check_btn_rect.right + 12.0,
            runtime_check_btn_rect.top,
            112.0,
            32.0,
        );

        let auto_card_rect = RectF::xywh(content_x, 360.0 + dy, content_w, 88.0);
        let auto_switch_rect = RectF::xywh(
            auto_card_rect.right - 22.0 - 48.0,
            auto_card_rect.top + (88.0 - 26.0) * 0.5,
            48.0,
            26.0,
        );
        let auto_title_rect = RectF::xywh(
            auto_card_rect.left + 22.0,
            auto_card_rect.top + 14.0,
            auto_switch_rect.left - auto_card_rect.left - 40.0,
            22.0,
        );
        let auto_note_rect = RectF::xywh(
            auto_card_rect.left + 22.0,
            auto_card_rect.top + 38.0,
            auto_switch_rect.left - auto_card_rect.left - 40.0,
            38.0,
        );

        let repo_card_rect = RectF::xywh(content_x, 460.0 + dy, content_w, 76.0);
        let releases_btn_rect = RectF::xywh(
            repo_card_rect.right - 22.0 - 116.0,
            repo_card_rect.top + (76.0 - 32.0) * 0.5,
            116.0,
            32.0,
        );
        let repo_title_rect = RectF::xywh(
            repo_card_rect.left + 22.0,
            repo_card_rect.top + 14.0,
            releases_btn_rect.left - repo_card_rect.left - 36.0,
            22.0,
        );
        let repo_note_rect = RectF::xywh(
            repo_card_rect.left + 22.0,
            repo_card_rect.top + 40.0,
            releases_btn_rect.left - repo_card_rect.left - 36.0,
            22.0,
        );

        Self {
            width: w,
            height: h,
            page,
            install_visible,
            runtime_install_visible,
            scroll_y: scroll,
            content_height: raw_content_h,
            max_scroll,
            sidebar_rect,
            brand_icon_rect,
            brand_title_rect,
            brand_sub_rect,
            motion_tab_rect,
            updates_tab_rect,
            version_rect,
            exit_btn_rect,
            viewport_rect,
            page_title_rect,
            hero_card_rect,
            status_dot_center,
            status_text_rect,
            hint_text_rect,
            enabled_switch_rect,
            preview_card_rect,
            section_title_rect,
            reset_btn_rect,
            sliders_card_rect,
            slider_rows,
            fullscreen_card_rect,
            fullscreen_title_rect,
            fullscreen_note_rect,
            fullscreen_switch_rect,
            save_state_rect,
            version_card_rect,
            current_version_rect,
            update_state_rect,
            check_btn_rect,
            install_btn_rect,
            runtime_card_rect,
            runtime_title_rect,
            runtime_version_rect,
            runtime_state_rect,
            runtime_check_btn_rect,
            runtime_install_btn_rect,
            auto_card_rect,
            auto_title_rect,
            auto_note_rect,
            auto_switch_rect,
            repo_card_rect,
            repo_title_rect,
            repo_note_rect,
            releases_btn_rect,
        }
    }

    /// Returns the bounding rectangle in client DIPs for a given control.
    pub fn rect_of(&self, id: ControlId) -> Option<RectF> {
        match id {
            ControlId::MotionTab => Some(self.motion_tab_rect),
            ControlId::UpdatesTab => Some(self.updates_tab_rect),
            ControlId::Version => Some(self.version_rect),
            ControlId::Exit => Some(self.exit_btn_rect),
            ControlId::Status if self.page == Page::Motion => Some(self.status_text_rect),
            ControlId::Hint if self.page == Page::Motion => Some(self.hint_text_rect),
            ControlId::Enabled if self.page == Page::Motion => Some(self.enabled_switch_rect),
            ControlId::Reset if self.page == Page::Motion => Some(self.reset_btn_rect),
            ControlId::Edge if self.page == Page::Motion => Some(self.slider_rows[0].track_hit_rect),
            ControlId::EdgeReading if self.page == Page::Motion => Some(self.slider_rows[0].reading_rect),
            ControlId::Show if self.page == Page::Motion => Some(self.slider_rows[1].track_hit_rect),
            ControlId::ShowReading if self.page == Page::Motion => Some(self.slider_rows[1].reading_rect),
            ControlId::Hide if self.page == Page::Motion => Some(self.slider_rows[2].track_hit_rect),
            ControlId::HideReading if self.page == Page::Motion => Some(self.slider_rows[2].reading_rect),
            ControlId::Leave if self.page == Page::Motion => Some(self.slider_rows[3].track_hit_rect),
            ControlId::LeaveReading if self.page == Page::Motion => Some(self.slider_rows[3].reading_rect),
            ControlId::Fullscreen if self.page == Page::Motion => Some(self.fullscreen_switch_rect),
            ControlId::SaveState if self.page == Page::Motion => Some(self.save_state_rect),
            ControlId::CurrentVersion if self.page == Page::Updates => Some(self.current_version_rect),
            ControlId::UpdateState if self.page == Page::Updates => Some(self.update_state_rect),
            ControlId::Check if self.page == Page::Updates => Some(self.check_btn_rect),
            ControlId::Install if self.page == Page::Updates && self.install_visible => {
                Some(self.install_btn_rect)
            }
            ControlId::RuntimeVersion if self.page == Page::Updates => Some(self.runtime_version_rect),
            ControlId::RuntimeState if self.page == Page::Updates => Some(self.runtime_state_rect),
            ControlId::RuntimeCheck if self.page == Page::Updates => Some(self.runtime_check_btn_rect),
            ControlId::RuntimeInstall
                if self.page == Page::Updates && self.runtime_install_visible =>
            {
                Some(self.runtime_install_btn_rect)
            }
            ControlId::Automatic if self.page == Page::Updates => Some(self.auto_switch_rect),
            ControlId::Releases if self.page == Page::Updates => Some(self.releases_btn_rect),
            _ => None,
        }
    }

    /// Returns whether a control is currently visible inside the window bounds.
    pub fn is_onscreen(&self, id: ControlId) -> bool {
        let Some(r) = self.rect_of(id) else {
            return false;
        };
        r.width() > 0.0 && r.height() > 0.0 && r.bottom > 0.0 && r.top < self.height
    }

    /// Ordered list of all UIA controls currently mounted in the tree.
    pub fn visible_controls(&self) -> Vec<ControlId> {
        let mut list = vec![
            ControlId::MotionTab,
            ControlId::UpdatesTab,
            ControlId::Version,
            ControlId::Exit,
        ];
        match self.page {
            Page::Motion => {
                list.extend_from_slice(&[
                    ControlId::Status,
                    ControlId::Hint,
                    ControlId::Enabled,
                    ControlId::Reset,
                    ControlId::Edge,
                    ControlId::EdgeReading,
                    ControlId::Show,
                    ControlId::ShowReading,
                    ControlId::Hide,
                    ControlId::HideReading,
                    ControlId::Leave,
                    ControlId::LeaveReading,
                    ControlId::Fullscreen,
                    ControlId::SaveState,
                ]);
            }
            Page::Updates => {
                list.push(ControlId::CurrentVersion);
                list.push(ControlId::UpdateState);
                list.push(ControlId::Check);
                if self.install_visible {
                    list.push(ControlId::Install);
                }
                list.push(ControlId::RuntimeVersion);
                list.push(ControlId::RuntimeState);
                list.push(ControlId::RuntimeCheck);
                if self.runtime_install_visible {
                    list.push(ControlId::RuntimeInstall);
                }
                list.push(ControlId::Automatic);
                list.push(ControlId::Releases);
            }
        }
        list
    }

    /// Ordered list of keyboard-focusable controls on the active page.
    pub fn focus_order(&self) -> Vec<ControlId> {
        self.visible_controls()
            .into_iter()
            .filter(|id| id.is_interactive())
            .collect()
    }

    /// Hit-tests interactive controls at client DIP `(x, y)`.
    pub fn hit_test_interactive(&self, x: f32, y: f32) -> Option<ControlId> {
        for id in self.focus_order() {
            if let Some(rect) = self.rect_of(id) {
                if rect.contains(x, y) {
                    return Some(id);
                }
            }
        }
        None
    }

    /// Hit-tests any UIA-exposed control at client DIP `(x, y)`.
    pub fn hit_test_any(&self, x: f32, y: f32) -> Option<ControlId> {
        for id in self.visible_controls() {
            if let Some(rect) = self.rect_of(id) {
                if rect.contains(x, y) {
                    return Some(id);
                }
            }
        }
        None
    }

    /// Maps a client DIP `x` coordinate onto the integer slider value for `id`.
    pub fn slider_value_from_x(&self, id: ControlId, x: f32) -> Option<i32> {
        let spec = id.slider_spec()?;
        let row = self.slider_rows.iter().find(|r| r.id == Some(id))?;
        let w = row.track_line_rect.width().max(1.0);
        let t = ((x - row.track_line_rect.left) / w).clamp(0.0, 1.0);
        let val = spec.min as f32 + t * (spec.max - spec.min) as f32;
        Some(val.round() as i32)
    }

    /// Returns the normalized `[0, 1]` position of `value` on slider `id`.
    pub fn slider_fraction(id: ControlId, value: i32) -> f32 {
        let Some(spec) = id.slider_spec() else {
            return 0.0;
        };
        let span = (spec.max - spec.min).max(1) as f32;
        ((value - spec.min) as f32 / span).clamp(0.0, 1.0)
    }
}
