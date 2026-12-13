//! Variant A — Compact single-column floating utility layout with centered
//! segmented navigation in the integrated top bar and a slim bottom footer bar.

use glidebar_core::preferences::Preferences;
use glidebar_core::state::TaskbarSettings;

pub const DEFAULT_WINDOW_WIDTH: f32 = 640.0;
pub const DEFAULT_WINDOW_HEIGHT: f32 = 672.0;
pub const MIN_WINDOW_WIDTH: f32 = 580.0;
pub const MIN_WINDOW_HEIGHT: f32 = 560.0;
pub const OUTER_GAP: f32 = 10.0;
pub const PANEL_GAP: f32 = 8.0;
pub const TITLEBAR_HEIGHT: f32 = 48.0;
pub const FOOTER_HEIGHT: f32 = 44.0;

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

/// Custom integrated top-bar window control buttons (minimize + close only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TitleBarButton {
    Minimize,
    Close,
}

/// One-click motion feel presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MotionPreset {
    pub id: ControlId,
    pub label: &'static str,
    pub edge: i32,
    pub show: i32,
    pub hide: i32,
    pub leave: i32,
}

pub const MOTION_PRESETS: [MotionPreset; 3] = [
    MotionPreset {
        id: ControlId::PresetFast,
        label: "疾速",
        edge: 6,
        show: 110,
        hide: 95,
        leave: 10,
    },
    MotionPreset {
        id: ControlId::PresetBalanced,
        label: "均衡",
        edge: 8,
        show: 165,
        hide: 145,
        leave: 28,
    },
    MotionPreset {
        id: ControlId::PresetSmooth,
        label: "丝滑",
        edge: 10,
        show: 260,
        hide: 230,
        leave: 60,
    },
];

impl MotionPreset {
    pub fn matches(&self, prefs: &Preferences) -> bool {
        prefs.edge == self.edge
            && prefs.show == self.show
            && prefs.hide == self.hide
            && prefs.leave == self.leave
    }

    pub fn by_id(id: ControlId) -> Option<Self> {
        MOTION_PRESETS.into_iter().find(|p| p.id == id)
    }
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
    PresetFast = 29,
    PresetBalanced = 30,
    PresetSmooth = 31,
    ThemeSystem = 32,
    ThemeLight = 33,
    ThemeDark = 34,
    TitlebarUpgrade = 35,
    UpdateDialogBody = 36,
    UpdateDialogConfirm = 37,
    UpdateDialogCancel = 38,
    UpdateDialogClose = 39,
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
            Self::PresetFast => "PresetFast",
            Self::PresetBalanced => "PresetBalanced",
            Self::PresetSmooth => "PresetSmooth",
            Self::ThemeSystem => "ThemeSystem",
            Self::ThemeLight => "ThemeLight",
            Self::ThemeDark => "ThemeDark",
            Self::TitlebarUpgrade => "TitlebarUpgrade",
            Self::UpdateDialogBody => "UpdateDialogBody",
            Self::UpdateDialogConfirm => "UpdateDialogConfirm",
            Self::UpdateDialogCancel => "UpdateDialogCancel",
            Self::UpdateDialogClose => "UpdateDialogClose",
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
            | Self::RuntimeInstall
            | Self::PresetFast
            | Self::PresetBalanced
            | Self::PresetSmooth
            | Self::ThemeSystem
            | Self::ThemeLight
            | Self::ThemeDark
            | Self::TitlebarUpgrade
            | Self::UpdateDialogConfirm
            | Self::UpdateDialogCancel
            | Self::UpdateDialogClose => ControlKind::Button,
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
            | Self::RuntimeState
            | Self::UpdateDialogBody => ControlKind::Text,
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

/// Computed layout metrics in logical DIPs for Variant A (compact single-column).
#[derive(Debug, Clone)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub page: Page,
    pub install_visible: bool,
    pub runtime_install_visible: bool,
    pub titlebar_upgrade_visible: bool,
    pub scroll_y: f32,
    pub content_height: f32,
    pub max_scroll: f32,

    // 1. Top integrated floating rounded bar (brand | segmented tabs | upgrade pill | window controls)
    pub titlebar_rect: RectF,
    pub brand_icon_rect: RectF,
    pub brand_title_rect: RectF,
    pub version_rect: RectF,
    pub segment_pill_rect: RectF,
    pub motion_tab_rect: RectF,
    pub updates_tab_rect: RectF,
    pub titlebar_upgrade_rect: RectF,
    pub min_btn_rect: RectF,
    pub close_btn_rect: RectF,

    // 2. Main floating rounded panel + slim footer bar
    pub main_panel_rect: RectF,
    pub viewport_rect: RectF,
    pub footer_divider_y: f32,
    pub save_state_rect: RectF,
    pub exit_btn_rect: RectF,

    // Motion page grouped cards & controls
    pub hero_card_rect: RectF,
    pub status_dot_center: (f32, f32),
    pub status_text_rect: RectF,
    pub hint_text_rect: RectF,
    pub enabled_switch_rect: RectF,

    pub motion_card_rect: RectF,
    pub section_title_rect: RectF,
    pub preset_rects: [RectF; 3],
    pub reset_btn_rect: RectF,
    pub preview_box_rect: RectF,
    pub slider_rows: [SliderRowRects; 4],
    pub fullscreen_divider_y: f32,
    pub fullscreen_title_rect: RectF,
    pub fullscreen_note_rect: RectF,
    pub fullscreen_switch_rect: RectF,

    // Settings (Page::Updates) grouped cards & controls — 4 compact cards, 0 scrollbar at 640x672
    pub appearance_card_rect: RectF,
    pub appearance_header_rect: RectF,
    pub theme_title_rect: RectF,
    pub theme_note_rect: RectF,
    pub theme_segment_rect: RectF,
    pub theme_btn_rects: [RectF; 3],

    pub version_card_rect: RectF,
    pub updates_group_header_rect: RectF,
    pub current_version_rect: RectF,
    pub update_state_rect: RectF,
    pub check_btn_rect: RectF,
    pub install_btn_rect: RectF,
    pub auto_divider_y: f32,
    pub auto_title_rect: RectF,
    pub auto_note_rect: RectF,
    pub auto_switch_rect: RectF,

    pub runtime_card_rect: RectF,
    pub runtime_title_rect: RectF,
    pub runtime_version_rect: RectF,
    pub runtime_state_rect: RectF,
    pub runtime_check_btn_rect: RectF,
    pub runtime_install_btn_rect: RectF,

    pub repo_card_rect: RectF,
    pub repo_title_rect: RectF,
    pub repo_note_rect: RectF,
    pub releases_btn_rect: RectF,

    // Embedded Direct2D modal release-notes dialog
    pub update_dialog_open: bool,
    pub update_dialog_rect: RectF,
    pub update_dialog_title_rect: RectF,
    pub update_dialog_badge_rect: RectF,
    pub update_dialog_close_rect: RectF,
    pub update_dialog_header_divider_y: f32,
    pub update_dialog_body_rect: RectF,
    pub update_dialog_footer_divider_y: f32,
    pub update_dialog_cancel_rect: RectF,
    pub update_dialog_confirm_rect: RectF,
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
    #[allow(clippy::too_many_arguments)]
    pub fn compute(
        width: f32,
        height: f32,
        page: Page,
        install_visible: bool,
        runtime_install_visible: bool,
        titlebar_upgrade_visible: bool,
        update_dialog_open: bool,
        scroll_y: f32,
    ) -> Self {
        let w = width.max(480.0);
        let h = height.max(420.0);
        let gap = OUTER_GAP;

        // 1. Top integrated floating rounded bar
        let titlebar_rect = RectF::xywh(gap, gap, w - gap * 2.0, TITLEBAR_HEIGHT);
        let brand_icon_rect = RectF::xywh(titlebar_rect.left + 12.0, titlebar_rect.top + 11.0, 26.0, 26.0);
        let brand_title_rect = RectF::xywh(brand_icon_rect.right + 9.0, titlebar_rect.top + 11.0, 68.0, 26.0);
        let version_rect = RectF::xywh(brand_title_rect.right + 4.0, titlebar_rect.top + 14.0, 50.0, 20.0);

        // Right window controls: Minimize + Close only
        let win_btn_w = 32.0;
        let win_btn_h = 28.0;
        let win_btn_y = titlebar_rect.top + (TITLEBAR_HEIGHT - win_btn_h) * 0.5;
        let close_btn_rect = RectF::xywh(
            titlebar_rect.right - 10.0 - win_btn_w,
            win_btn_y,
            win_btn_w,
            win_btn_h,
        );
        let min_btn_rect = RectF::xywh(
            close_btn_rect.left - 4.0 - win_btn_w,
            win_btn_y,
            win_btn_w,
            win_btn_h,
        );

        // Centered segmented switcher pill inside top bar: [ 任务栏 | 设置 ]
        let seg_w = 168.0;
        let seg_h = 32.0;
        let ideal_seg_x = titlebar_rect.left + (titlebar_rect.width() - seg_w) * 0.5;
        let seg_x = ideal_seg_x
            .max(version_rect.right + 12.0)
            .min(min_btn_rect.left - 12.0 - seg_w);
        let seg_y = titlebar_rect.top + (TITLEBAR_HEIGHT - seg_h) * 0.5;
        let segment_pill_rect = RectF::xywh(seg_x, seg_y, seg_w, seg_h);
        let tab_inner_w = (seg_w - 8.0) * 0.5;
        let motion_tab_rect = RectF::xywh(seg_x + 3.0, seg_y + 3.0, tab_inner_w, seg_h - 6.0);
        let updates_tab_rect = RectF::xywh(motion_tab_rect.right + 2.0, seg_y + 3.0, tab_inner_w, seg_h - 6.0);

        // Optional emerald-green upgrade pill to the left of Minimize (leaving HTCAPTION drag room)
        let max_up_w = (min_btn_rect.left - segment_pill_rect.right - 22.0).max(0.0);
        let up_w = max_up_w.min(106.0);
        let up_h = 26.0;
        let titlebar_upgrade_rect = RectF::xywh(
            min_btn_rect.left - 8.0 - up_w,
            titlebar_rect.top + (TITLEBAR_HEIGHT - up_h) * 0.5,
            up_w,
            up_h,
        );

        // 2. Main floating rounded panel + integrated bottom footer bar
        let main_top = titlebar_rect.bottom + PANEL_GAP;
        let main_h = (h - main_top - gap).max(260.0);
        let main_panel_rect = RectF::xywh(gap, main_top, w - gap * 2.0, main_h);

        let footer_divider_y = main_panel_rect.bottom - FOOTER_HEIGHT;
        let footer_rect = RectF::new(
            main_panel_rect.left,
            footer_divider_y,
            main_panel_rect.right,
            main_panel_rect.bottom,
        );
        let exit_btn_rect = RectF::xywh(
            footer_rect.right - 16.0 - 114.0,
            footer_rect.top + (FOOTER_HEIGHT - 28.0) * 0.5,
            114.0,
            28.0,
        );
        let save_state_rect = RectF::new(
            footer_rect.left + 16.0,
            footer_rect.top + 12.0,
            exit_btn_rect.left - 12.0,
            footer_rect.bottom - 10.0,
        );

        let viewport_rect = RectF::new(
            main_panel_rect.left + 1.0,
            main_panel_rect.top + 1.0,
            main_panel_rect.right - 1.0,
            footer_divider_y - 1.0,
        );

        let pad_x = 16.0;
        let content_x = main_panel_rect.left + pad_x;
        let content_w = (main_panel_rect.width() - pad_x * 2.0).max(280.0);

        // Raw scrollable content height inside viewport_rect (both pages fit 640x672 with 0 scrollbar)
        let raw_content_h = match page {
            Page::Motion => 540.0,
            Page::Updates => 502.0,
        };
        let viewport_h = viewport_rect.height().max(120.0);
        let max_scroll = (raw_content_h - viewport_h).max(0.0);
        let scroll = scroll_y.clamp(0.0, max_scroll);
        let origin_y = viewport_rect.top - scroll;

        let switch_w = 44.0;
        let switch_h = 24.0;

        // =====================================================================
        // Motion Page — Compact Horizon Glow Control Card + Motion Stage & Sliders
        // =====================================================================
        let hero_card_rect = RectF::xywh(content_x, origin_y + 14.0, content_w, 76.0);
        let enabled_switch_rect = RectF::xywh(
            hero_card_rect.right - 18.0 - switch_w,
            hero_card_rect.top + (76.0 - switch_h) * 0.5,
            switch_w,
            switch_h,
        );
        let status_dot_center = (hero_card_rect.left + 23.0, hero_card_rect.top + 26.0);
        let status_text_rect = RectF::xywh(
            hero_card_rect.left + 36.0,
            hero_card_rect.top + 15.0,
            enabled_switch_rect.left - hero_card_rect.left - 48.0,
            22.0,
        );
        let hint_text_rect = RectF::xywh(
            hero_card_rect.left + 18.0,
            hero_card_rect.top + 40.0,
            enabled_switch_rect.left - hero_card_rect.left - 30.0,
            28.0,
        );

        // Motion Group Card
        let motion_card_rect = RectF::xywh(content_x, hero_card_rect.bottom + 12.0, content_w, 424.0);
        let reset_btn_rect = RectF::xywh(
            motion_card_rect.right - 16.0 - 88.0,
            motion_card_rect.top + 11.0,
            88.0,
            26.0,
        );
        let preset_w = 42.0;
        let preset_h = 24.0;
        let preset_gap = 4.0;
        let preset_y = motion_card_rect.top + 12.0;
        let p2 = RectF::xywh(reset_btn_rect.left - 8.0 - preset_w, preset_y, preset_w, preset_h);
        let p1 = RectF::xywh(p2.left - preset_gap - preset_w, preset_y, preset_w, preset_h);
        let p0 = RectF::xywh(p1.left - preset_gap - preset_w, preset_y, preset_w, preset_h);
        let preset_rects = [p0, p1, p2];

        let section_title_rect = RectF::xywh(
            motion_card_rect.left + 38.0,
            motion_card_rect.top + 13.0,
            (p0.left - motion_card_rect.left - 46.0).max(80.0),
            22.0,
        );

        // Live Motion Curve + Animated Mini Taskbar Stage
        let preview_box_rect = RectF::xywh(
            motion_card_rect.left + 16.0,
            motion_card_rect.top + 48.0,
            content_w - 32.0,
            86.0,
        );

        let row_h = 46.0;
        let sliders_top = preview_box_rect.bottom + 10.0;
        let slider_ids = [
            ControlId::Edge,
            ControlId::Show,
            ControlId::Hide,
            ControlId::Leave,
        ];
        let mut slider_rows = [SliderRowRects::default(); 4];
        for (i, sid) in slider_ids.iter().enumerate() {
            let ry = sliders_top + (i as f32) * row_h;
            let row_rect = RectF::xywh(motion_card_rect.left + 16.0, ry, content_w - 32.0, row_h);
            let label_rect = RectF::xywh(row_rect.left, ry, 102.0, row_h);
            let reading_w = 76.0;
            let reading_rect = RectF::xywh(row_rect.right - reading_w, ry + 10.0, reading_w, 26.0);
            let track_left = label_rect.right + 10.0;
            let track_right = reading_rect.left - 16.0;
            let track_hit_rect =
                RectF::new(track_left - 8.0, ry + 6.0, track_right + 8.0, ry + row_h - 6.0);
            let track_line_rect = RectF::new(
                track_left,
                ry + row_h * 0.5 - 2.0,
                track_right,
                ry + row_h * 0.5 + 2.0,
            );
            slider_rows[i] = SliderRowRects {
                id: Some(*sid),
                row_rect,
                label_rect,
                track_hit_rect,
                track_line_rect,
                reading_rect,
            };
        }

        let fullscreen_divider_y = sliders_top + row_h * 4.0 + 6.0;
        let fullscreen_switch_rect = RectF::xywh(
            motion_card_rect.right - 16.0 - switch_w,
            fullscreen_divider_y + 22.0,
            switch_w,
            switch_h,
        );
        let fullscreen_title_rect = RectF::xywh(
            motion_card_rect.left + 16.0,
            fullscreen_divider_y + 12.0,
            fullscreen_switch_rect.left - motion_card_rect.left - 30.0,
            22.0,
        );
        let fullscreen_note_rect = RectF::xywh(
            motion_card_rect.left + 16.0,
            fullscreen_divider_y + 36.0,
            fullscreen_switch_rect.left - motion_card_rect.left - 30.0,
            22.0,
        );

        // =====================================================================
        // Settings Page (Page::Updates) — 4 cohesive cards fitting 640x672 with 0 scrollbar
        // =====================================================================
        // Card 1: 外观 (Appearance / Theme Switcher)
        let appearance_card_rect = RectF::xywh(content_x, origin_y + 12.0, content_w, 98.0);
        let appearance_header_rect = RectF::xywh(
            appearance_card_rect.left + 38.0,
            appearance_card_rect.top + 12.0,
            content_w - 56.0,
            22.0,
        );
        let theme_seg_w = 232.0;
        let theme_seg_h = 32.0;
        let theme_segment_rect = RectF::xywh(
            appearance_card_rect.right - 16.0 - theme_seg_w,
            appearance_card_rect.top + 48.0,
            theme_seg_w,
            theme_seg_h,
        );
        let t_sys_w = 88.0;
        let t_sub_w = 67.0;
        let t_btn_y = theme_segment_rect.top + 3.0;
        let t_btn_h = theme_seg_h - 6.0;
        let t0 = RectF::xywh(theme_segment_rect.left + 3.0, t_btn_y, t_sys_w, t_btn_h);
        let t1 = RectF::xywh(t0.right + 2.0, t_btn_y, t_sub_w, t_btn_h);
        let t2 = RectF::xywh(t1.right + 2.0, t_btn_y, t_sub_w, t_btn_h);
        let theme_btn_rects = [t0, t1, t2];
        let theme_text_right = theme_segment_rect.left - 12.0;
        let theme_title_rect = RectF::new(
            appearance_card_rect.left + 16.0,
            appearance_card_rect.top + 43.0,
            theme_text_right,
            appearance_card_rect.top + 64.0,
        );
        let theme_note_rect = RectF::new(
            appearance_card_rect.left + 16.0,
            appearance_card_rect.top + 65.0,
            theme_text_right,
            appearance_card_rect.top + 86.0,
        );

        // Card 2: 软件更新 (Software Updates)
        let version_card_rect =
            RectF::xywh(content_x, appearance_card_rect.bottom + 10.0, content_w, 172.0);
        let updates_group_header_rect = RectF::xywh(
            version_card_rect.left + 38.0,
            version_card_rect.top + 12.0,
            content_w - 56.0,
            22.0,
        );
        let check_btn_w = 100.0;
        let install_btn_w = 104.0;
        let check_btn_rect = RectF::xywh(
            version_card_rect.right - 16.0 - check_btn_w,
            version_card_rect.top + 44.0,
            check_btn_w,
            28.0,
        );
        let install_btn_rect = RectF::xywh(
            check_btn_rect.left - 8.0 - install_btn_w,
            check_btn_rect.top,
            install_btn_w,
            28.0,
        );
        let ver_text_right = if install_visible {
            install_btn_rect.left - 12.0
        } else {
            check_btn_rect.left - 12.0
        };
        let current_version_rect = RectF::new(
            version_card_rect.left + 16.0,
            version_card_rect.top + 40.0,
            ver_text_right,
            version_card_rect.top + 61.0,
        );
        let update_state_rect = RectF::new(
            version_card_rect.left + 16.0,
            version_card_rect.top + 62.0,
            ver_text_right,
            version_card_rect.top + 94.0,
        );

        let auto_divider_y = version_card_rect.top + 100.0;
        let auto_switch_rect = RectF::xywh(
            version_card_rect.right - 16.0 - switch_w,
            auto_divider_y + 24.0,
            switch_w,
            switch_h,
        );
        let auto_title_rect = RectF::xywh(
            version_card_rect.left + 16.0,
            auto_divider_y + 10.0,
            auto_switch_rect.left - version_card_rect.left - 30.0,
            21.0,
        );
        let auto_note_rect = RectF::xywh(
            version_card_rect.left + 16.0,
            auto_divider_y + 32.0,
            auto_switch_rect.left - version_card_rect.left - 30.0,
            34.0,
        );

        // Card 3: Windhawk 便携运行时 (same-row right buttons to tighten height)
        let runtime_card_rect =
            RectF::xywh(content_x, version_card_rect.bottom + 10.0, content_w, 106.0);
        let runtime_version_rect = RectF::xywh(
            runtime_card_rect.right - 16.0 - 112.0,
            runtime_card_rect.top + 12.0,
            112.0,
            22.0,
        );
        let runtime_title_rect = RectF::xywh(
            runtime_card_rect.left + 38.0,
            runtime_card_rect.top + 12.0,
            runtime_version_rect.left - runtime_card_rect.left - 48.0,
            22.0,
        );
        let runtime_check_btn_rect = RectF::xywh(
            runtime_card_rect.right - 16.0 - 106.0,
            runtime_card_rect.top + 50.0,
            106.0,
            28.0,
        );
        let runtime_install_btn_rect = RectF::xywh(
            runtime_check_btn_rect.left - 8.0 - 104.0,
            runtime_check_btn_rect.top,
            104.0,
            28.0,
        );
        let runtime_state_right = if runtime_install_visible {
            runtime_install_btn_rect.left - 12.0
        } else {
            runtime_check_btn_rect.left - 12.0
        };
        let runtime_state_rect = RectF::new(
            runtime_card_rect.left + 16.0,
            runtime_card_rect.top + 42.0,
            runtime_state_right,
            runtime_card_rect.bottom - 10.0,
        );

        // Card 4: DevinKnox/GlideBar
        let repo_card_rect =
            RectF::xywh(content_x, runtime_card_rect.bottom + 10.0, content_w, 72.0);
        let releases_btn_rect = RectF::xywh(
            repo_card_rect.right - 16.0 - 118.0,
            repo_card_rect.top + (72.0 - 28.0) * 0.5,
            118.0,
            28.0,
        );
        let repo_title_rect = RectF::xywh(
            repo_card_rect.left + 38.0,
            repo_card_rect.top + 14.0,
            releases_btn_rect.left - repo_card_rect.left - 48.0,
            21.0,
        );
        let repo_note_rect = RectF::xywh(
            repo_card_rect.left + 16.0,
            repo_card_rect.top + 38.0,
            releases_btn_rect.left - repo_card_rect.left - 28.0,
            21.0,
        );

        // Embedded Direct2D modal release-notes dialog (centered over full window)
        let dlg_w = (w - 96.0).clamp(380.0, 492.0);
        let dlg_h = (h - 150.0).clamp(320.0, 446.0);
        let dlg_x = (w - dlg_w) * 0.5;
        let dlg_y = (h - dlg_h) * 0.5;
        let update_dialog_rect = RectF::xywh(dlg_x, dlg_y, dlg_w, dlg_h);
        let update_dialog_close_rect = RectF::xywh(
            update_dialog_rect.right - 14.0 - 28.0,
            update_dialog_rect.top + 13.0,
            28.0,
            28.0,
        );
        let update_dialog_title_rect = RectF::xywh(
            update_dialog_rect.left + 20.0,
            update_dialog_rect.top + 14.0,
            88.0,
            26.0,
        );
        let update_dialog_badge_rect = RectF::xywh(
            update_dialog_title_rect.right + 4.0,
            update_dialog_rect.top + 16.0,
            64.0,
            22.0,
        );
        let update_dialog_header_divider_y = update_dialog_rect.top + 54.0;
        let update_dialog_footer_divider_y = update_dialog_rect.bottom - 56.0;
        let update_dialog_body_rect = RectF::new(
            update_dialog_rect.left + 16.0,
            update_dialog_header_divider_y + 8.0,
            update_dialog_rect.right - 12.0,
            update_dialog_footer_divider_y - 8.0,
        );
        let update_dialog_confirm_rect = RectF::xywh(
            update_dialog_rect.right - 20.0 - 88.0,
            update_dialog_footer_divider_y + 13.0,
            88.0,
            30.0,
        );
        let update_dialog_cancel_rect = RectF::xywh(
            update_dialog_confirm_rect.left - 10.0 - 76.0,
            update_dialog_confirm_rect.top,
            76.0,
            30.0,
        );

        Self {
            width: w,
            height: h,
            page,
            install_visible,
            runtime_install_visible,
            titlebar_upgrade_visible: titlebar_upgrade_visible && titlebar_upgrade_rect.width() >= 64.0,
            scroll_y: scroll,
            content_height: raw_content_h,
            max_scroll,
            titlebar_rect,
            brand_icon_rect,
            brand_title_rect,
            version_rect,
            segment_pill_rect,
            motion_tab_rect,
            updates_tab_rect,
            titlebar_upgrade_rect,
            min_btn_rect,
            close_btn_rect,
            main_panel_rect,
            viewport_rect,
            footer_divider_y,
            save_state_rect,
            exit_btn_rect,
            hero_card_rect,
            status_dot_center,
            status_text_rect,
            hint_text_rect,
            enabled_switch_rect,
            motion_card_rect,
            section_title_rect,
            preset_rects,
            reset_btn_rect,
            preview_box_rect,
            slider_rows,
            fullscreen_divider_y,
            fullscreen_title_rect,
            fullscreen_note_rect,
            fullscreen_switch_rect,
            appearance_card_rect,
            appearance_header_rect,
            theme_title_rect,
            theme_note_rect,
            theme_segment_rect,
            theme_btn_rects,
            version_card_rect,
            updates_group_header_rect,
            current_version_rect,
            update_state_rect,
            check_btn_rect,
            install_btn_rect,
            auto_divider_y,
            auto_title_rect,
            auto_note_rect,
            auto_switch_rect,
            runtime_card_rect,
            runtime_title_rect,
            runtime_version_rect,
            runtime_state_rect,
            runtime_check_btn_rect,
            runtime_install_btn_rect,
            repo_card_rect,
            repo_title_rect,
            repo_note_rect,
            releases_btn_rect,
            update_dialog_open,
            update_dialog_rect,
            update_dialog_title_rect,
            update_dialog_badge_rect,
            update_dialog_close_rect,
            update_dialog_header_divider_y,
            update_dialog_body_rect,
            update_dialog_footer_divider_y,
            update_dialog_cancel_rect,
            update_dialog_confirm_rect,
        }
    }

    pub fn titlebar_button_rect(&self, btn: TitleBarButton) -> RectF {
        match btn {
            TitleBarButton::Minimize => self.min_btn_rect,
            TitleBarButton::Close => self.close_btn_rect,
        }
    }

    pub fn hit_test_titlebar_button(&self, x: f32, y: f32) -> Option<TitleBarButton> {
        if self.update_dialog_open {
            return None;
        }
        for btn in [TitleBarButton::Minimize, TitleBarButton::Close] {
            if self.titlebar_button_rect(btn).contains(x, y) {
                return Some(btn);
            }
        }
        None
    }

    /// Returns true if `(x, y)` lies in the draggable caption area of the custom top bar.
    pub fn is_titlebar_drag_area(&self, x: f32, y: f32) -> bool {
        if self.update_dialog_open {
            return false;
        }
        self.titlebar_rect.contains(x, y)
            && !self.segment_pill_rect.contains(x, y)
            && !(self.titlebar_upgrade_visible && self.titlebar_upgrade_rect.contains(x, y))
            && self.hit_test_titlebar_button(x, y).is_none()
    }

    /// Returns the bounding rectangle in client DIPs for a given control.
    pub fn rect_of(&self, id: ControlId) -> Option<RectF> {
        if self.update_dialog_open {
            return match id {
                ControlId::UpdateDialogBody => Some(self.update_dialog_body_rect),
                ControlId::UpdateDialogCancel => Some(self.update_dialog_cancel_rect),
                ControlId::UpdateDialogConfirm => Some(self.update_dialog_confirm_rect),
                ControlId::UpdateDialogClose => Some(self.update_dialog_close_rect),
                _ => None,
            };
        }
        match id {
            ControlId::MotionTab => Some(self.motion_tab_rect),
            ControlId::UpdatesTab => Some(self.updates_tab_rect),
            ControlId::TitlebarUpgrade if self.titlebar_upgrade_visible => {
                Some(self.titlebar_upgrade_rect)
            }
            ControlId::Version => Some(self.version_rect),
            ControlId::Exit => Some(self.exit_btn_rect),
            ControlId::Status if self.page == Page::Motion => Some(self.status_text_rect),
            ControlId::Hint if self.page == Page::Motion => Some(self.hint_text_rect),
            ControlId::Enabled if self.page == Page::Motion => Some(self.enabled_switch_rect),
            ControlId::PresetFast if self.page == Page::Motion => Some(self.preset_rects[0]),
            ControlId::PresetBalanced if self.page == Page::Motion => Some(self.preset_rects[1]),
            ControlId::PresetSmooth if self.page == Page::Motion => Some(self.preset_rects[2]),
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
            ControlId::ThemeSystem if self.page == Page::Updates => Some(self.theme_btn_rects[0]),
            ControlId::ThemeLight if self.page == Page::Updates => Some(self.theme_btn_rects[1]),
            ControlId::ThemeDark if self.page == Page::Updates => Some(self.theme_btn_rects[2]),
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

    /// Returns whether a control is currently visible inside its container bounds.
    pub fn is_onscreen(&self, id: ControlId) -> bool {
        let Some(r) = self.rect_of(id) else {
            return false;
        };
        if matches!(
            id,
            ControlId::MotionTab
                | ControlId::UpdatesTab
                | ControlId::TitlebarUpgrade
                | ControlId::Version
                | ControlId::Exit
                | ControlId::SaveState
                | ControlId::UpdateDialogBody
                | ControlId::UpdateDialogConfirm
                | ControlId::UpdateDialogCancel
                | ControlId::UpdateDialogClose
        ) {
            return r.width() > 0.0 && r.height() > 0.0 && r.bottom > 0.0 && r.top < self.height;
        }
        r.width() > 0.0
            && r.height() > 0.0
            && r.bottom > self.viewport_rect.top
            && r.top < self.viewport_rect.bottom
    }

    /// Ordered list of all UIA controls currently mounted in the tree.
    pub fn visible_controls(&self) -> Vec<ControlId> {
        if self.update_dialog_open {
            return vec![
                ControlId::UpdateDialogBody,
                ControlId::UpdateDialogCancel,
                ControlId::UpdateDialogConfirm,
                ControlId::UpdateDialogClose,
            ];
        }
        let mut list = vec![
            ControlId::MotionTab,
            ControlId::UpdatesTab,
        ];
        if self.titlebar_upgrade_visible {
            list.push(ControlId::TitlebarUpgrade);
        }
        list.push(ControlId::Version);
        list.push(ControlId::Exit);
        match self.page {
            Page::Motion => {
                list.extend_from_slice(&[
                    ControlId::Status,
                    ControlId::Hint,
                    ControlId::Enabled,
                    ControlId::PresetFast,
                    ControlId::PresetBalanced,
                    ControlId::PresetSmooth,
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
                list.push(ControlId::ThemeSystem);
                list.push(ControlId::ThemeLight);
                list.push(ControlId::ThemeDark);
                list.push(ControlId::CurrentVersion);
                list.push(ControlId::UpdateState);
                list.push(ControlId::Check);
                if self.install_visible {
                    list.push(ControlId::Install);
                }
                list.push(ControlId::Automatic);
                list.push(ControlId::RuntimeVersion);
                list.push(ControlId::RuntimeState);
                list.push(ControlId::RuntimeCheck);
                if self.runtime_install_visible {
                    list.push(ControlId::RuntimeInstall);
                }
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
            if !self.is_onscreen(id) {
                continue;
            }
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
            if !self.is_onscreen(id) {
                continue;
            }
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
