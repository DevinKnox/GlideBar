//! Adaptive Windows 11 Light/Dark Fluent Craft color system and DWM chrome helpers.

use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWCP_ROUND, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWM_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

/// Complete theme palette for Direct2D rendering.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub caption_colorref: u32,
    pub canvas: D2D1_COLOR_F,
    pub sidebar: D2D1_COLOR_F,
    pub divider: D2D1_COLOR_F,
    pub card_bg: D2D1_COLOR_F,
    pub card_border: D2D1_COLOR_F,
    pub card_highlight: D2D1_COLOR_F,
    pub card_shadow: D2D1_COLOR_F,
    pub card_active_tint: D2D1_COLOR_F,
    pub text_primary: D2D1_COLOR_F,
    pub text_secondary: D2D1_COLOR_F,
    pub text_muted: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub accent_hover: D2D1_COLOR_F,
    pub accent_text: D2D1_COLOR_F,
    pub accent_secondary: D2D1_COLOR_F,
    pub nav_hover: D2D1_COLOR_F,
    pub nav_active: D2D1_COLOR_F,
    pub btn_bg: D2D1_COLOR_F,
    pub btn_hover_bg: D2D1_COLOR_F,
    pub btn_border: D2D1_COLOR_F,
    pub btn_text: D2D1_COLOR_F,
    pub switch_off: D2D1_COLOR_F,
    pub switch_knob: D2D1_COLOR_F,
    pub slider_track: D2D1_COLOR_F,
    pub slider_thumb_bg: D2D1_COLOR_F,
    pub slider_thumb_border: D2D1_COLOR_F,
    pub badge_bg: D2D1_COLOR_F,
    pub badge_text: D2D1_COLOR_F,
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
    /// Porcelain & Cobalt — calm, crisp light mode crafted for Windows 11.
    pub const LIGHT: Self = Self {
        dark: false,
        caption_colorref: colorref(0xF3F6FB),
        canvas: rgb(0xF3F6FB, 1.0),
        sidebar: rgb(0xFFFFFF, 1.0),
        divider: rgb(0xE3E9F3, 1.0),
        card_bg: rgb(0xFFFFFF, 1.0),
        card_border: rgb(0xE1E8F2, 1.0),
        card_highlight: rgb(0xFFFFFF, 0.90),
        card_shadow: rgb(0x0F1D3A, 0.045),
        card_active_tint: rgb(0x10B981, 0.055),
        text_primary: rgb(0x0F172A, 1.0),
        text_secondary: rgb(0x475569, 1.0),
        text_muted: rgb(0x64748B, 1.0),
        accent: rgb(0x2563EB, 1.0),
        accent_hover: rgb(0x1D4ED8, 1.0),
        accent_text: rgb(0x1E40AF, 1.0),
        accent_secondary: rgb(0x0EA5E9, 1.0),
        nav_hover: rgb(0xF1F5FB, 1.0),
        nav_active: rgb(0xEAF1FF, 1.0),
        btn_bg: rgb(0xFFFFFF, 1.0),
        btn_hover_bg: rgb(0xF8FAFF, 1.0),
        btn_border: rgb(0xCBD5E6, 1.0),
        btn_text: rgb(0x1E293B, 1.0),
        switch_off: rgb(0x94A3B8, 1.0),
        switch_knob: rgb(0xFFFFFF, 1.0),
        slider_track: rgb(0xDCE5F3, 1.0),
        slider_thumb_bg: rgb(0xFFFFFF, 1.0),
        slider_thumb_border: rgb(0xB8C7DE, 1.0),
        badge_bg: rgb(0xEEF4FF, 1.0),
        badge_text: rgb(0x1D4ED8, 1.0),
        status_active: rgb(0x10B981, 1.0),
        status_active_glow: rgb(0x10B981, 0.24),
        status_idle: rgb(0x8A99B0, 1.0),
        status_warn: rgb(0xD97706, 1.0),
        status_error: rgb(0xE11D48, 1.0),
        curve_bg: rgb(0xF8FAFE, 1.0),
        curve_grid: rgb(0xE5ECF6, 1.0),
        curve_show_fill: rgb(0x2563EB, 0.14),
        curve_leave_fill: rgb(0x0EA5E9, 0.12),
        curve_hide_stroke: rgb(0x6366F1, 0.92),
        focus_ring: rgb(0x3B82F6, 0.85),
    };

    /// Obsidian Glass & Electric Sky — refined dark mode for Windows 11.
    pub const DARK: Self = Self {
        dark: true,
        caption_colorref: colorref(0x111622),
        canvas: rgb(0x111622, 1.0),
        sidebar: rgb(0x161D2C, 1.0),
        divider: rgb(0x242F45, 1.0),
        card_bg: rgb(0x1A2234, 1.0),
        card_border: rgb(0x28354E, 1.0),
        card_highlight: rgb(0xFFFFFF, 0.045),
        card_shadow: rgb(0x000000, 0.24),
        card_active_tint: rgb(0x34D399, 0.07),
        text_primary: rgb(0xF1F5FB, 1.0),
        text_secondary: rgb(0x9BAAC2, 1.0),
        text_muted: rgb(0x7384A1, 1.0),
        accent: rgb(0x4F8BFF, 1.0),
        accent_hover: rgb(0x689DFF, 1.0),
        accent_text: rgb(0x93C5FD, 1.0),
        accent_secondary: rgb(0x38BDF8, 1.0),
        nav_hover: rgb(0x1F283D, 1.0),
        nav_active: rgb(0x203152, 1.0),
        btn_bg: rgb(0x212B40, 1.0),
        btn_hover_bg: rgb(0x29354F, 1.0),
        btn_border: rgb(0x334361, 1.0),
        btn_text: rgb(0xE2E8F0, 1.0),
        switch_off: rgb(0x475569, 1.0),
        switch_knob: rgb(0xF8FAFC, 1.0),
        slider_track: rgb(0x2B3852, 1.0),
        slider_thumb_bg: rgb(0x1E293B, 1.0),
        slider_thumb_border: rgb(0x475B80, 1.0),
        badge_bg: rgb(0x203254, 1.0),
        badge_text: rgb(0x93C5FD, 1.0),
        status_active: rgb(0x34D399, 1.0),
        status_active_glow: rgb(0x34D399, 0.24),
        status_idle: rgb(0x64748B, 1.0),
        status_warn: rgb(0xFBBF24, 1.0),
        status_error: rgb(0xFB7185, 1.0),
        curve_bg: rgb(0x141B2A, 1.0),
        curve_grid: rgb(0x243048, 1.0),
        curve_show_fill: rgb(0x4F8BFF, 0.18),
        curve_leave_fill: rgb(0x38BDF8, 0.14),
        curve_hide_stroke: rgb(0x818CF8, 0.95),
        focus_ring: rgb(0x60A5FA, 0.90),
    };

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

    /// Applies Windows 11 dark titlebar, rounded corners, and matched caption color.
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
            let caption = self.caption_colorref;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_CAPTION_COLOR,
                &caption as *const u32 as *const std::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
}
