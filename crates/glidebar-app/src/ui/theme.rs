//! Adaptive Windows 11 Light/Dark Glimpse-inspired neutral charcoal & porcelain
//! color system with Horizon Glow accents and DWM borderless rounded chrome.

use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWCP_ROUND, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWM_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

/// Complete theme palette for software Direct2D rendering.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub window_border_colorref: u32,
    /// Outer Bento gutter canvas (`#111216` in dark mode).
    pub canvas: D2D1_COLOR_F,
    /// Floating top bar / sidebar surface (`#1C1F25` in dark mode).
    pub shell_bg: D2D1_COLOR_F,
    /// Floating main content panel surface (`#1D2025` in dark mode).
    pub panel_bg: D2D1_COLOR_F,
    /// Subtle hairline border around floating shell containers.
    pub shell_border: D2D1_COLOR_F,
    /// Grouped settings card surface (`#212325` in dark mode).
    pub card_bg: D2D1_COLOR_F,
    /// Subtle 1px translucent card outline.
    pub card_border: D2D1_COLOR_F,
    /// Hairline horizontal divider inside grouped cards & footers.
    pub divider: D2D1_COLOR_F,
    /// Recessed segmented-switch well inside top bar.
    pub segment_bg: D2D1_COLOR_F,
    pub segment_border: D2D1_COLOR_F,
    pub text_primary: D2D1_COLOR_F,
    pub text_secondary: D2D1_COLOR_F,
    pub text_muted: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub accent_hover: D2D1_COLOR_F,
    pub accent_text: D2D1_COLOR_F,
    pub accent_secondary: D2D1_COLOR_F,
    /// Horizon Glow active bottom lightbar and subtle ambient wash.
    pub horizon_cyan: D2D1_COLOR_F,
    pub horizon_wash: D2D1_COLOR_F,
    pub horizon_idle: D2D1_COLOR_F,
    pub nav_hover: D2D1_COLOR_F,
    pub nav_active: D2D1_COLOR_F,
    pub nav_active_text: D2D1_COLOR_F,
    /// Subtle neutral capsule (version pill, runtime badge).
    pub pill_bg: D2D1_COLOR_F,
    pub pill_border: D2D1_COLOR_F,
    pub pill_text: D2D1_COLOR_F,
    /// Recessed micro-chip for slider numeric readings.
    pub chip_bg: D2D1_COLOR_F,
    pub chip_border: D2D1_COLOR_F,
    pub chip_text: D2D1_COLOR_F,
    /// Preset micro-pills in Motion header.
    pub preset_bg: D2D1_COLOR_F,
    pub preset_hover_bg: D2D1_COLOR_F,
    pub preset_active_bg: D2D1_COLOR_F,
    pub preset_active_border: D2D1_COLOR_F,
    pub preset_active_text: D2D1_COLOR_F,
    /// Low-noise ghost/outline secondary button.
    pub btn_bg: D2D1_COLOR_F,
    pub btn_hover_bg: D2D1_COLOR_F,
    pub btn_border: D2D1_COLOR_F,
    pub btn_hover_border: D2D1_COLOR_F,
    pub btn_text: D2D1_COLOR_F,
    /// Restrained mist-blue primary action button (install update / runtime).
    pub btn_primary_bg: D2D1_COLOR_F,
    pub btn_primary_hover_bg: D2D1_COLOR_F,
    pub btn_primary_border: D2D1_COLOR_F,
    pub btn_primary_text: D2D1_COLOR_F,
    /// Titlebar emerald-green two-click upgrade pill palette.
    pub upgrade_bg: D2D1_COLOR_F,
    pub upgrade_hover_bg: D2D1_COLOR_F,
    pub upgrade_border: D2D1_COLOR_F,
    pub upgrade_text: D2D1_COLOR_F,
    pub upgrade_ready_bg: D2D1_COLOR_F,
    pub upgrade_ready_hover_bg: D2D1_COLOR_F,
    pub upgrade_ready_border: D2D1_COLOR_F,
    /// Custom titlebar window control hover fills.
    pub title_btn_hover: D2D1_COLOR_F,
    pub title_close_hover: D2D1_COLOR_F,
    pub switch_off: D2D1_COLOR_F,
    pub switch_off_border: D2D1_COLOR_F,
    pub switch_knob: D2D1_COLOR_F,
    pub slider_track: D2D1_COLOR_F,
    pub slider_thumb_bg: D2D1_COLOR_F,
    pub slider_thumb_border: D2D1_COLOR_F,
    pub status_active: D2D1_COLOR_F,
    pub status_active_glow: D2D1_COLOR_F,
    pub status_idle: D2D1_COLOR_F,
    pub status_warn: D2D1_COLOR_F,
    pub status_error: D2D1_COLOR_F,
    pub curve_bg: D2D1_COLOR_F,
    pub curve_grid: D2D1_COLOR_F,
    pub curve_show_fill: D2D1_COLOR_F,
    pub curve_leave_fill: D2D1_COLOR_F,
    pub curve_hide_stroke: D2D1_COLOR_F,
    pub mini_taskbar_bg: D2D1_COLOR_F,
    pub mini_taskbar_border: D2D1_COLOR_F,
    pub focus_ring: D2D1_COLOR_F,
}

pub const fn rgb(hex: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xFF) as f32 / 255.0,
        g: ((hex >> 8) & 0xFF) as f32 / 255.0,
        b: (hex & 0xFF) as f32 / 255.0,
        a,
    }
}

/// Converts `0xRRGGBB` into Win32 `COLORREF` (`0x00BBGGRR`).
const fn colorref(hex: u32) -> u32 {
    let r = (hex >> 16) & 0xFF;
    let g = (hex >> 8) & 0xFF;
    let b = hex & 0xFF;
    (b << 16) | (g << 8) | r
}

impl Theme {
    /// Glimpse Neutral Porcelain — crisp light theme for Windows 11.
    pub const LIGHT: Self = Self {
        dark: false,
        window_border_colorref: colorref(0xCBD5E1),
        canvas: rgb(0xE8ECF2, 1.0),
        shell_bg: rgb(0xF7F8FA, 1.0),
        panel_bg: rgb(0xF8F9FB, 1.0),
        shell_border: rgb(0x0F172A, 0.08),
        card_bg: rgb(0xFFFFFF, 1.0),
        card_border: rgb(0x0F172A, 0.075),
        divider: rgb(0x0F172A, 0.065),
        segment_bg: rgb(0xECEFF4, 1.0),
        segment_border: rgb(0x0F172A, 0.07),
        text_primary: rgb(0x18181B, 1.0),
        text_secondary: rgb(0x52525B, 1.0),
        text_muted: rgb(0x71717A, 1.0),
        accent: rgb(0x2563EB, 1.0),
        accent_hover: rgb(0x1D4ED8, 1.0),
        accent_text: rgb(0x2563EB, 1.0),
        accent_secondary: rgb(0x0EA5E9, 1.0),
        horizon_cyan: rgb(0x0EA5E9, 0.92),
        horizon_wash: rgb(0x0EA5E9, 0.09),
        horizon_idle: rgb(0x0F172A, 0.08),
        nav_hover: rgb(0x0F172A, 0.045),
        nav_active: rgb(0xE5EFFD, 1.0),
        nav_active_text: rgb(0x2563EB, 1.0),
        pill_bg: rgb(0xECEFF4, 1.0),
        pill_border: rgb(0x0F172A, 0.07),
        pill_text: rgb(0x52525B, 1.0),
        chip_bg: rgb(0xF1F4F8, 1.0),
        chip_border: rgb(0x0F172A, 0.085),
        chip_text: rgb(0x18181B, 1.0),
        preset_bg: rgb(0xF1F4F8, 1.0),
        preset_hover_bg: rgb(0xE6ECF4, 1.0),
        preset_active_bg: rgb(0xE5EFFD, 1.0),
        preset_active_border: rgb(0x2563EB, 0.72),
        preset_active_text: rgb(0x1D4ED8, 1.0),
        btn_bg: rgb(0xFFFFFF, 0.85),
        btn_hover_bg: rgb(0xEEF2F7, 1.0),
        btn_border: rgb(0x0F172A, 0.11),
        btn_hover_border: rgb(0x0F172A, 0.22),
        btn_text: rgb(0x27272A, 1.0),
        btn_primary_bg: rgb(0xE5EFFD, 1.0),
        btn_primary_hover_bg: rgb(0xD8E8FC, 1.0),
        btn_primary_border: rgb(0x3B82F6, 0.90),
        btn_primary_text: rgb(0x1D4ED8, 1.0),
        upgrade_bg: rgb(0xE7F9F0, 1.0),
        upgrade_hover_bg: rgb(0xD3F4E4, 1.0),
        upgrade_border: rgb(0x10B981, 0.55),
        upgrade_text: rgb(0x047857, 1.0),
        upgrade_ready_bg: rgb(0xD1FAE5, 1.0),
        upgrade_ready_hover_bg: rgb(0xA7F3D0, 1.0),
        upgrade_ready_border: rgb(0x059669, 0.78),
        title_btn_hover: rgb(0x0F172A, 0.07),
        title_close_hover: rgb(0xDC2626, 0.92),
        switch_off: rgb(0xCBD5E1, 1.0),
        switch_off_border: rgb(0x0F172A, 0.08),
        switch_knob: rgb(0xFFFFFF, 1.0),
        slider_track: rgb(0xDFE5EE, 1.0),
        slider_thumb_bg: rgb(0xFFFFFF, 1.0),
        slider_thumb_border: rgb(0x2563EB, 1.0),
        status_active: rgb(0x10B981, 1.0),
        status_active_glow: rgb(0x10B981, 0.22),
        status_idle: rgb(0x94A3B8, 1.0),
        status_warn: rgb(0xD97706, 1.0),
        status_error: rgb(0xE11D48, 1.0),
        curve_bg: rgb(0xF4F6FA, 1.0),
        curve_grid: rgb(0x0F172A, 0.075),
        curve_show_fill: rgb(0x2563EB, 0.13),
        curve_leave_fill: rgb(0x0EA5E9, 0.11),
        curve_hide_stroke: rgb(0x6366F1, 0.90),
        mini_taskbar_bg: rgb(0xFFFFFF, 0.96),
        mini_taskbar_border: rgb(0x0F172A, 0.14),
        focus_ring: rgb(0x3B82F6, 0.85),
    };

    /// Glimpse Neutral Charcoal — refined dark theme for Windows 11.
    pub const DARK: Self = Self {
        dark: true,
        window_border_colorref: colorref(0x282B33),
        canvas: rgb(0x111216, 1.0),
        shell_bg: rgb(0x1C1F25, 1.0),
        panel_bg: rgb(0x1D2025, 1.0),
        shell_border: rgb(0xFFFFFF, 0.06),
        card_bg: rgb(0x212325, 1.0),
        card_border: rgb(0xFFFFFF, 0.06),
        divider: rgb(0xFFFFFF, 0.06),
        segment_bg: rgb(0x14161A, 1.0),
        segment_border: rgb(0xFFFFFF, 0.06),
        text_primary: rgb(0xFAFAFA, 1.0),
        text_secondary: rgb(0xA3A3A3, 1.0),
        text_muted: rgb(0x767D89, 1.0),
        accent: rgb(0x3B82F6, 1.0),
        accent_hover: rgb(0x60A5FA, 1.0),
        accent_text: rgb(0x60A5FA, 1.0),
        accent_secondary: rgb(0x38BDF8, 1.0),
        horizon_cyan: rgb(0x38BDF8, 0.95),
        horizon_wash: rgb(0x38BDF8, 0.11),
        horizon_idle: rgb(0xFFFFFF, 0.06),
        nav_hover: rgb(0xFFFFFF, 0.045),
        nav_active: rgb(0x253857, 1.0),
        nav_active_text: rgb(0x60A5FA, 1.0),
        pill_bg: rgb(0x232426, 1.0),
        pill_border: rgb(0xFFFFFF, 0.06),
        pill_text: rgb(0xA3A3A3, 1.0),
        chip_bg: rgb(0x16171A, 1.0),
        chip_border: rgb(0xFFFFFF, 0.07),
        chip_text: rgb(0xE5E7EB, 1.0),
        preset_bg: rgb(0x181A1E, 1.0),
        preset_hover_bg: rgb(0x25282E, 1.0),
        preset_active_bg: rgb(0x253857, 1.0),
        preset_active_border: rgb(0x3B82F6, 0.85),
        preset_active_text: rgb(0x93C5FD, 1.0),
        btn_bg: rgb(0xFFFFFF, 0.025),
        btn_hover_bg: rgb(0xFFFFFF, 0.075),
        btn_border: rgb(0xFFFFFF, 0.08),
        btn_hover_border: rgb(0xFFFFFF, 0.16),
        btn_text: rgb(0xE4E4E7, 1.0),
        btn_primary_bg: rgb(0x253857, 1.0),
        btn_primary_hover_bg: rgb(0x2C446A, 1.0),
        btn_primary_border: rgb(0x3B82F6, 0.90),
        btn_primary_text: rgb(0x93C5FD, 1.0),
        upgrade_bg: rgb(0x14322A, 1.0),
        upgrade_hover_bg: rgb(0x1A4036, 1.0),
        upgrade_border: rgb(0x34D399, 0.62),
        upgrade_text: rgb(0x6EE7B7, 1.0),
        upgrade_ready_bg: rgb(0x143B30, 1.0),
        upgrade_ready_hover_bg: rgb(0x1B4D3F, 1.0),
        upgrade_ready_border: rgb(0x34D399, 0.85),
        title_btn_hover: rgb(0xFFFFFF, 0.08),
        title_close_hover: rgb(0xDC2626, 0.92),
        switch_off: rgb(0x2B2E33, 1.0),
        switch_off_border: rgb(0xFFFFFF, 0.08),
        switch_knob: rgb(0xFFFFFF, 1.0),
        slider_track: rgb(0x2B2E33, 1.0),
        slider_thumb_bg: rgb(0xFAFAFA, 1.0),
        slider_thumb_border: rgb(0x3B82F6, 1.0),
        status_active: rgb(0x34D399, 1.0),
        status_active_glow: rgb(0x34D399, 0.22),
        status_idle: rgb(0x6B7280, 1.0),
        status_warn: rgb(0xFBBF24, 1.0),
        status_error: rgb(0xFB7185, 1.0),
        curve_bg: rgb(0x16181C, 1.0),
        curve_grid: rgb(0xFFFFFF, 0.06),
        curve_show_fill: rgb(0x3B82F6, 0.15),
        curve_leave_fill: rgb(0x38BDF8, 0.12),
        curve_hide_stroke: rgb(0x818CF8, 0.92),
        mini_taskbar_bg: rgb(0x2A2E37, 0.96),
        mini_taskbar_border: rgb(0xFFFFFF, 0.14),
        focus_ring: rgb(0x60A5FA, 0.88),
    };

    /// Resolves a user-selected [`glidebar_core::preferences::ThemeMode`] into a concrete palette.
    pub fn resolve(mode: glidebar_core::preferences::ThemeMode) -> Self {
        match mode {
            glidebar_core::preferences::ThemeMode::System => Self::detect_system(),
            glidebar_core::preferences::ThemeMode::Light => Self::LIGHT,
            glidebar_core::preferences::ThemeMode::Dark => Self::DARK,
        }
    }

    /// Reads the current Windows 11 app light/dark preference.
    pub fn detect_system() -> Self {
        let mut value: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut value as *mut u32 as *mut std::ffi::c_void),
                Some(&mut size),
            )
        };
        if status.is_ok() && value == 0 {
            Self::DARK
        } else {
            Self::LIGHT
        }
    }

    /// Applies Windows 11 dark-mode hint, native rounded corners, and matched outer border.
    pub fn apply_window_chrome(&self, hwnd: HWND) {
        unsafe {
            let dark_val: i32 = if self.dark { 1 } else { 0 };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_val as *const i32 as *const std::ffi::c_void,
                std::mem::size_of::<i32>() as u32,
            );
            let corner: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner as *const DWM_WINDOW_CORNER_PREFERENCE as *const std::ffi::c_void,
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );
            let border = self.window_border_colorref;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &border as *const u32 as *const std::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
}
