//! Variant A — Software Direct2D (`ID2D1DCRenderTarget`) + DirectWrite renderer
//! for the compact single-column floating utility layout.
//!
//! Includes:
//! - Integrated floating top bar with centered segmented tab switcher & min/close buttons
//! - Compact "Horizon Glow" status control card (cyan bottom lightbar when active)
//! - Interactive live motion curve + animated mini taskbar stage driven by `Motion::to`
//! - One-click feel preset micro-pills (疾速 / 均衡 / 丝滑)
//! - Strictly vertically centered vector icons across all buttons and headers
//! - Pure software rasterization (zero D3D11/DXGI/GPU driver footprint)

use crate::ui::layout::{
    ControlId, Layout, Page, RectF, StatusTone, TitleBarButton, MOTION_PRESETS,
};
use crate::ui::theme::Theme;
use glidebar_core::distribution::{CURRENT_VERSION, REPOSITORY};
use glidebar_core::icon;
use glidebar_core::motion::{Motion, Sample};
use glidebar_core::preferences::{Preferences, ThemeMode};
use glidebar_core::updater::{ReleaseNoteBlock, TitlebarUpgradeState};
use std::ffi::c_void;
use std::ptr;
use windows::core::{w, Result};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory, ID2D1LinearGradientBrush,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_LINE_JOIN_ROUND, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};
use windows_numerics::Vector2;

/// Snapshot of dynamic UI state passed to the renderer on every paint.
pub struct RenderState<'a> {
    pub theme: Theme,
    pub layout: &'a Layout,
    pub prefs: &'a Preferences,
    pub status_title: &'a str,
    pub status_hint: &'a str,
    pub status_tone: StatusTone,
    pub busy_progress: Option<u8>,
    pub save_state: &'a str,
    pub update_state: &'a str,
    pub runtime_version: &'a str,
    pub runtime_state: &'a str,
    pub taskbar_active: bool,
    pub has_update_badge: bool,
    pub titlebar_upgrade_state: TitlebarUpgradeState,
    pub update_dialog_tag: &'a str,
    pub update_dialog_notes: &'a [ReleaseNoteBlock],
    pub update_dialog_scroll_y: f32,
    pub update_dialog_max_scroll: f32,
    pub enabled_interactive: bool,
    pub motion_locked: bool,
    pub check_enabled: bool,
    pub runtime_check_enabled: bool,
    pub runtime_install_enabled: bool,
    pub window_disabled: bool,
    pub hovered: Option<ControlId>,
    pub pressed: Option<ControlId>,
    pub hovered_title_btn: Option<TitleBarButton>,
    pub pressed_title_btn: Option<TitleBarButton>,
    pub focused: Option<ControlId>,
    pub dragging_slider: Option<ControlId>,
    pub anim_enabled: f32,
    pub anim_fullscreen: f32,
    pub anim_automatic: f32,
    pub pulse_phase: f32,
    pub preview_demo_ms: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ButtonIcon {
    Refresh,
    Reset,
    External,
    Exit,
    Download,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupIcon {
    Sliders,
    Appearance,
    Refresh,
    Runtime,
    Repo,
}

/// RAII 32bpp top-down BGRA offscreen backbuffer bound to `ID2D1DCRenderTarget`.
struct BackBuffer {
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    width: u32,
    height: u32,
}

impl BackBuffer {
    fn new(reference_dc: HDC, width: u32, height: u32) -> Option<Self> {
        let width = width.max(1);
        let height = height.max(1);
        unsafe {
            let mem_dc = CreateCompatibleDC(Some(reference_dc));
            if mem_dc.is_invalid() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32), // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = ptr::null_mut();
            let Ok(bitmap) =
                CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(mem_dc);
                return None;
            };
            if bitmap.is_invalid() {
                let _ = DeleteDC(mem_dc);
                return None;
            }
            let old_obj = SelectObject(mem_dc, HGDIOBJ(bitmap.0));
            Some(Self {
                mem_dc,
                bitmap,
                old_obj,
                width,
                height,
            })
        }
    }
}

impl Drop for BackBuffer {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() {
                if !self.old_obj.is_invalid() {
                    let _ = SelectObject(self.mem_dc, self.old_obj);
                }
                if !self.bitmap.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
                }
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }
}

pub struct Renderer {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    target: Option<ID2D1DCRenderTarget>,
    backbuffer: Option<BackBuffer>,
    brand_bitmap: Option<ID2D1Bitmap>,
    round_stroke: ID2D1StrokeStyle,

    // Cached typography formats
    font_brand: IDWriteTextFormat,
    font_pill: IDWriteTextFormat,
    font_seg: IDWriteTextFormat,
    font_seg_active: IDWriteTextFormat,
    font_group_title: IDWriteTextFormat,
    font_item_title: IDWriteTextFormat,
    font_body: IDWriteTextFormat,
    font_note: IDWriteTextFormat,
    font_footer: IDWriteTextFormat,
    font_caption: IDWriteTextFormat,
    font_btn: IDWriteTextFormat,
    font_btn_small: IDWriteTextFormat,
    font_chip: IDWriteTextFormat,
    font_preset: IDWriteTextFormat,
    font_dialog_heading: IDWriteTextFormat,
    font_dialog_body: IDWriteTextFormat,
}

impl Renderer {
    pub fn new() -> Result<Self> {
        let d2d: ID2D1Factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };

        let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 4.0,
            ..Default::default()
        };
        let round_stroke = unsafe { d2d.CreateStrokeStyle(&stroke_props, None)? };

        let make_fmt = |size: f32,
                        weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
                        align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
                        valign: windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT,
                        wrap: bool|
         -> Result<IDWriteTextFormat> {
            unsafe {
                let fmt = dwrite.CreateTextFormat(
                    w!("Microsoft YaHei UI"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("zh-CN"),
                )?;
                fmt.SetTextAlignment(align)?;
                fmt.SetParagraphAlignment(valign)?;
                fmt.SetWordWrapping(if wrap {
                    DWRITE_WORD_WRAPPING_WRAP
                } else {
                    DWRITE_WORD_WRAPPING_NO_WRAP
                })?;
                Ok(fmt)
            }
        };

        let font_brand = make_fmt(
            14.5,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_pill = make_fmt(
            11.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_seg = make_fmt(
            12.8,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_seg_active = make_fmt(
            12.8,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_group_title = make_fmt(
            14.5,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_item_title = make_fmt(
            14.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_body = make_fmt(
            13.2,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_note = make_fmt(
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            true,
        )?;
        let font_footer = make_fmt(
            11.8,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_caption = make_fmt(
            11.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_btn = make_fmt(
            12.8,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_btn_small = make_fmt(
            12.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_chip = make_fmt(
            12.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_preset = make_fmt(
            11.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;

        let font_dialog_heading = make_fmt(
            13.5,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            true,
        )?;
        let font_dialog_body = make_fmt(
            12.6,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            true,
        )?;

        Ok(Self {
            d2d,
            dwrite,
            target: None,
            backbuffer: None,
            brand_bitmap: None,
            round_stroke,
            font_brand,
            font_pill,
            font_seg,
            font_seg_active,
            font_group_title,
            font_item_title,
            font_body,
            font_note,
            font_footer,
            font_caption,
            font_btn,
            font_btn_small,
            font_chip,
            font_preset,
            font_dialog_heading,
            font_dialog_body,
        })
    }

    /// Precisely measures total DirectWrite wrapped height of `notes` inside
    /// `body_rect` and returns the scrollable overflow (`max_scroll`).
    pub fn measure_update_dialog_max_scroll(
        &self,
        body_rect: RectF,
        notes: &[ReleaseNoteBlock],
    ) -> f32 {
        let content_w = (body_rect.width() - 16.0).max(120.0);
        let mut y = 6.0f32;
        for (idx, block) in notes.iter().enumerate() {
            let (text, fmt, indent, gap_before, gap_after) = match block {
                ReleaseNoteBlock::Heading(s) => (
                    s.as_str(),
                    &self.font_dialog_heading,
                    0.0f32,
                    if idx == 0 { 0.0 } else { 10.0 },
                    5.0f32,
                ),
                ReleaseNoteBlock::Bullet(s) => (s.as_str(), &self.font_dialog_body, 14.0f32, 0.0, 5.0),
                ReleaseNoteBlock::Paragraph(s) => (s.as_str(), &self.font_dialog_body, 0.0f32, 0.0, 6.0),
            };
            y += gap_before;
            let h = self.measure_wrapped_height(text, fmt, (content_w - indent).max(80.0));
            y += h + gap_after;
        }
        let total_h = y + 6.0;
        (total_h - body_rect.height().max(40.0)).max(0.0)
    }

    fn measure_wrapped_height(&self, text: &str, fmt: &IDWriteTextFormat, max_w: f32) -> f32 {
        let wide: Vec<u16> = text.encode_utf16().collect();
        if wide.is_empty() {
            return 16.0;
        }
        unsafe {
            let Ok(layout) = self.dwrite.CreateTextLayout(&wide, fmt, max_w, 4096.0) else {
                return 20.0;
            };
            let mut metrics = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut metrics).is_ok() {
                metrics.height.max(16.0)
            } else {
                20.0
            }
        }
    }

    pub fn discard_resources(&mut self) {
        self.brand_bitmap = None;
        self.backbuffer = None;
        self.target = None;
    }

    pub fn resize(&mut self, pixel_w: u32, pixel_h: u32, dpi: f32) {
        if let Some(rt) = self.target.as_ref() {
            unsafe {
                rt.SetDpi(dpi, dpi);
            }
        }
        if let Some(bb) = self.backbuffer.as_ref() {
            if bb.width != pixel_w.max(1) || bb.height != pixel_h.max(1) {
                self.backbuffer = None;
            }
        }
    }

    fn ensure_target(&mut self, dpi: f32) -> Result<()> {
        if let Some(rt) = self.target.as_ref() {
            unsafe {
                rt.SetDpi(dpi, dpi);
            }
            return Ok(());
        }
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: dpi,
            dpiY: dpi,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let rt = unsafe { self.d2d.CreateDCRenderTarget(&rt_props)? };
        unsafe {
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
        }

        let icon_size = 128u32;
        let mut bgra = icon::render_rgba(icon_size);
        for px in bgra.chunks_exact_mut(4) {
            let a = px[3] as u32;
            let r = ((px[0] as u32 * a + 127) / 255) as u8;
            let g = ((px[1] as u32 * a + 127) / 255) as u8;
            let b = ((px[2] as u32 * a + 127) / 255) as u8;
            px[0] = b;
            px[1] = g;
            px[2] = r;
        }
        let bmp_props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let bitmap = unsafe {
            rt.CreateBitmap(
                D2D_SIZE_U {
                    width: icon_size,
                    height: icon_size,
                },
                Some(bgra.as_ptr() as *const c_void),
                icon_size * 4,
                &bmp_props,
            )?
        };
        self.brand_bitmap = Some(bitmap);
        self.target = Some(rt);
        Ok(())
    }

    fn ensure_backbuffer(&mut self, hdc: HDC, pixel_w: u32, pixel_h: u32) -> Option<HDC> {
        let w = pixel_w.max(1);
        let h = pixel_h.max(1);
        let recreate = self
            .backbuffer
            .as_ref()
            .is_none_or(|b| b.width != w || b.height != h);
        if recreate {
            self.backbuffer = BackBuffer::new(hdc, w, h);
        }
        self.backbuffer.as_ref().map(|b| b.mem_dc)
    }

    pub fn paint(
        &mut self,
        hdc: HDC,
        pixel_w: u32,
        pixel_h: u32,
        dpi: f32,
        state: &RenderState<'_>,
    ) {
        if hdc.is_invalid() {
            return;
        }
        if self.ensure_target(dpi).is_err() {
            return;
        }
        let Some(mem_dc) = self.ensure_backbuffer(hdc, pixel_w, pixel_h) else {
            return;
        };
        let Some(rt) = self.target.clone() else {
            return;
        };
        let sub_rect = RECT {
            left: 0,
            top: 0,
            right: pixel_w.max(1) as i32,
            bottom: pixel_h.max(1) as i32,
        };

        unsafe {
            if rt.BindDC(mem_dc, &sub_rect).is_err() {
                self.discard_resources();
                return;
            }
            rt.BeginDraw();
            rt.Clear(Some(&state.theme.canvas));

            self.draw_titlebar(&rt, state);
            self.draw_main_panel(&rt, state);

            if state.layout.update_dialog_open {
                self.draw_update_dialog(&rt, state);
            }

            if state.window_disabled {
                if let Ok(veil) = brush(
                    &rt,
                    D2D1_COLOR_F {
                        r: state.theme.canvas.r,
                        g: state.theme.canvas.g,
                        b: state.theme.canvas.b,
                        a: 0.45,
                    },
                ) {
                    rt.FillRectangle(
                        &d2d_rect(RectF::xywh(0.0, 0.0, state.layout.width, state.layout.height)),
                        &veil,
                    );
                }
            }

            if rt.EndDraw(None, None).is_err() {
                self.discard_resources();
                return;
            }
            let _ = BitBlt(
                hdc,
                0,
                0,
                sub_rect.right,
                sub_rect.bottom,
                Some(mem_dc),
                0,
                0,
                SRCCOPY,
            );
        }
    }

    unsafe fn draw_update_dialog(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;

        // 1. Full-window translucent backdrop scrim
        let scrim = if th.dark {
            D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.56,
            }
        } else {
            D2D1_COLOR_F {
                r: 15.0 / 255.0,
                g: 23.0 / 255.0,
                b: 42.0 / 255.0,
                a: 0.34,
            }
        };
        if let Ok(sb) = brush(rt, scrim) {
            rt.FillRectangle(&d2d_rect(RectF::xywh(0.0, 0.0, lay.width, lay.height)), &sb);
        }

        // 2. Soft elevation shadow + centered rounded modal surface
        let dlg = lay.update_dialog_rect;
        for (spread, alpha) in [(6.0f32, 0.14f32), (3.0, 0.18)] {
            let shadow_r = RectF::new(
                dlg.left - spread * 0.5,
                dlg.top + spread * 0.6,
                dlg.right + spread * 0.5,
                dlg.bottom + spread,
            );
            if let Ok(shb) = brush(
                rt,
                D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: if th.dark { alpha * 1.4 } else { alpha * 0.7 },
                },
            ) {
                rt.FillRoundedRectangle(&rrect(shadow_r, 15.0), &shb);
            }
        }
        let modal_border = if th.dark {
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.11,
            }
        } else {
            D2D1_COLOR_F {
                r: 15.0 / 255.0,
                g: 23.0 / 255.0,
                b: 42.0 / 255.0,
                a: 0.12,
            }
        };
        self.draw_shell_panel(rt, dlg, th.panel_bg, modal_border, 13.0);

        // 3. Header: 「发现新版本」 + emerald vX.Y.Z pill + top-right × button
        self.draw_text(
            rt,
            "发现新版本",
            &self.font_group_title,
            lay.update_dialog_title_rect,
            th.text_primary,
        );
        if !st.update_dialog_tag.is_empty() {
            let badge = lay.update_dialog_badge_rect;
            if let Ok(bg) = brush(rt, th.upgrade_bg) {
                rt.FillRoundedRectangle(&rrect(badge, 11.0), &bg);
            }
            if let Ok(bd) = brush(rt, th.upgrade_border) {
                rt.DrawRoundedRectangle(&rrect(badge.inset(0.5, 0.5), 11.0), &bd, 1.0, None);
            }
            self.draw_text(rt, st.update_dialog_tag, &self.font_pill, badge, th.upgrade_text);
        }

        // Top-right × close button
        let close_r = lay.update_dialog_close_rect;
        let close_hovered = st.hovered == Some(ControlId::UpdateDialogClose);
        let close_pressed = st.pressed == Some(ControlId::UpdateDialogClose);
        if close_hovered || close_pressed {
            let mut fill = th.title_btn_hover;
            if close_pressed {
                fill.a = (fill.a * 1.3).min(1.0);
            }
            if let Ok(cb) = brush(rt, fill) {
                rt.FillRoundedRectangle(&rrect(close_r, 7.0), &cb);
            }
        }
        let cx = (close_r.left + close_r.right) * 0.5;
        let cy = (close_r.top + close_r.bottom) * 0.5;
        if let Ok(xb) = brush(rt, if close_hovered { th.text_primary } else { th.text_secondary }) {
            rt.DrawLine(
                Vector2 { X: cx - 4.2, Y: cy - 4.2 },
                Vector2 { X: cx + 4.2, Y: cy + 4.2 },
                &xb,
                1.5,
                Some(&self.round_stroke),
            );
            rt.DrawLine(
                Vector2 { X: cx + 4.2, Y: cy - 4.2 },
                Vector2 { X: cx - 4.2, Y: cy + 4.2 },
                &xb,
                1.5,
                Some(&self.round_stroke),
            );
        }
        if st.focused == Some(ControlId::UpdateDialogClose) {
            self.draw_focus_ring(rt, close_r, 7.0, th);
        }

        self.draw_divider(
            rt,
            th,
            dlg.left + 16.0,
            dlg.right - 16.0,
            lay.update_dialog_header_divider_y,
        );

        // 4. Scrollable release notes body with thin scrollbar
        let body = lay.update_dialog_body_rect;
        let content_x = body.left + 4.0;
        let content_w = (body.width() - 16.0).max(120.0);
        rt.PushAxisAlignedClip(&d2d_rect(body), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        let mut y = body.top + 6.0 - st.update_dialog_scroll_y;
        let heading_brush = brush(rt, th.text_primary).ok();
        let body_brush = brush(rt, th.text_secondary).ok();
        let dot_brush = brush(rt, th.upgrade_border).ok();

        for (idx, block) in st.update_dialog_notes.iter().enumerate() {
            let (text, fmt, indent, gap_before, gap_after, is_heading, is_bullet) = match block {
                ReleaseNoteBlock::Heading(s) => (
                    s.as_str(),
                    &self.font_dialog_heading,
                    0.0f32,
                    if idx == 0 { 0.0 } else { 10.0 },
                    5.0f32,
                    true,
                    false,
                ),
                ReleaseNoteBlock::Bullet(s) => {
                    (s.as_str(), &self.font_dialog_body, 14.0f32, 0.0, 5.0, false, true)
                }
                ReleaseNoteBlock::Paragraph(s) => {
                    (s.as_str(), &self.font_dialog_body, 0.0f32, 0.0, 6.0, false, false)
                }
            };
            y += gap_before;
            let avail_w = (content_w - indent).max(80.0);
            let wide: Vec<u16> = text.encode_utf16().collect();
            let block_h = if let Ok(tl) = self.dwrite.CreateTextLayout(&wide, fmt, avail_w, 4096.0)
            {
                let mut metrics = DWRITE_TEXT_METRICS::default();
                let h = if tl.GetMetrics(&mut metrics).is_ok() {
                    metrics.height.max(16.0)
                } else {
                    20.0
                };
                if y + h >= body.top - 10.0 && y <= body.bottom + 10.0 {
                    if is_bullet {
                        if let Some(ref db) = dot_brush {
                            rt.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 {
                                        X: content_x + 4.5,
                                        Y: y + 8.5,
                                    },
                                    radiusX: 2.1,
                                    radiusY: 2.1,
                                },
                                db,
                            );
                        }
                    }
                    let text_brush = if is_heading {
                        heading_brush.as_ref()
                    } else {
                        body_brush.as_ref()
                    };
                    if let Some(tb) = text_brush {
                        rt.DrawTextLayout(
                            Vector2 {
                                X: content_x + indent,
                                Y: y,
                            },
                            &tl,
                            tb,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                }
                h
            } else {
                20.0
            };
            y += block_h + gap_after;
        }

        if st.update_dialog_max_scroll > 0.5 {
            let view_h = body.height().max(40.0);
            let total_h = view_h + st.update_dialog_max_scroll;
            let track_h = (view_h - 12.0).max(32.0);
            let thumb_h = ((view_h / total_h) * track_h).clamp(24.0, track_h);
            let frac = (st.update_dialog_scroll_y / st.update_dialog_max_scroll).clamp(0.0, 1.0);
            let thumb_y = body.top + 6.0 + frac * (track_h - thumb_h);
            let bar_r = RectF::xywh(body.right - 5.0, thumb_y, 3.5, thumb_h);
            if let Ok(sb) = brush(
                rt,
                D2D1_COLOR_F {
                    r: th.text_muted.r,
                    g: th.text_muted.g,
                    b: th.text_muted.b,
                    a: 0.42,
                },
            ) {
                rt.FillRoundedRectangle(&rrect(bar_r, 1.75), &sb);
            }
        }
        rt.PopAxisAlignedClip();

        // 5. Footer divider + right-aligned 「取消」 & emerald 「升级」 buttons
        self.draw_divider(
            rt,
            th,
            dlg.left + 16.0,
            dlg.right - 16.0,
            lay.update_dialog_footer_divider_y,
        );

        self.draw_button(
            rt,
            st,
            ControlId::UpdateDialogCancel,
            lay.update_dialog_cancel_rect,
            "取消",
            None,
            false,
            true,
            true,
        );

        // Restrained emerald confirm button 「升级」 matching titlebar upgrade pill
        let confirm_r = lay.update_dialog_confirm_rect;
        let hovered = st.hovered == Some(ControlId::UpdateDialogConfirm);
        let pressed = st.pressed == Some(ControlId::UpdateDialogConfirm);
        let alpha = if pressed { 0.80 } else { 1.0 };
        let base_fill = if hovered {
            th.upgrade_hover_bg
        } else {
            th.upgrade_bg
        };
        let fill = D2D1_COLOR_F {
            a: base_fill.a * alpha,
            ..base_fill
        };
        let base_border = if hovered {
            th.upgrade_ready_border
        } else {
            th.upgrade_border
        };
        let border = D2D1_COLOR_F {
            a: base_border.a * alpha,
            ..base_border
        };
        let text_col = D2D1_COLOR_F {
            a: th.upgrade_text.a * alpha,
            ..th.upgrade_text
        };
        if let Ok(fb) = brush(rt, fill) {
            rt.FillRoundedRectangle(&rrect(confirm_r, 7.0), &fb);
        }
        if let Ok(bb) = brush(rt, border) {
            rt.DrawRoundedRectangle(&rrect(confirm_r.inset(0.5, 0.5), 7.0), &bb, 1.0, None);
        }
        self.draw_text(rt, "升级", &self.font_chip, confirm_r, text_col);
        if st.focused == Some(ControlId::UpdateDialogConfirm) {
            self.draw_focus_ring(rt, confirm_r, 7.0, th);
        }
    }

    // =========================================================================
    // 1. Top Integrated Floating Bar (Brand | Centered Segmented Switcher | Min/Close)
    // =========================================================================

    unsafe fn draw_titlebar(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;

        self.draw_shell_panel(rt, lay.titlebar_rect, th.shell_bg, th.shell_border, 12.0);

        // Brand badge + title + version pill
        if let Ok(bg) = brush(rt, th.nav_active) {
            rt.FillRoundedRectangle(&rrect(lay.brand_icon_rect, 7.0), &bg);
        }
        if let Some(bmp) = self.brand_bitmap.as_ref() {
            rt.DrawBitmap(
                bmp,
                Some(&d2d_rect(lay.brand_icon_rect.inset(2.5, 2.5))),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        self.draw_text(rt, "GlideBar", &self.font_brand, lay.brand_title_rect, th.text_primary);

        if let Ok(pbg) = brush(rt, th.pill_bg) {
            rt.FillRoundedRectangle(&rrect(lay.version_rect, 10.0), &pbg);
        }
        if let Ok(pbd) = brush(rt, th.pill_border) {
            rt.DrawRoundedRectangle(&rrect(lay.version_rect.inset(0.5, 0.5), 10.0), &pbd, 1.0, None);
        }
        let ver_text = format!("v{CURRENT_VERSION}");
        self.draw_text(rt, &ver_text, &self.font_pill, lay.version_rect, th.pill_text);

        // Centered segmented switcher pill
        if let Ok(sbg) = brush(rt, th.segment_bg) {
            rt.FillRoundedRectangle(&rrect(lay.segment_pill_rect, 9.0), &sbg);
        }
        if let Ok(sbd) = brush(rt, th.segment_border) {
            rt.DrawRoundedRectangle(
                &rrect(lay.segment_pill_rect.inset(0.5, 0.5), 9.0),
                &sbd,
                1.0,
                None,
            );
        }

        self.draw_segment_tab(
            rt,
            st,
            ControlId::MotionTab,
            lay.motion_tab_rect,
            "任务栏",
            lay.page == Page::Motion,
            if st.taskbar_active { Some(th.status_active) } else { None },
        );
        self.draw_segment_tab(
            rt,
            st,
            ControlId::UpdatesTab,
            lay.updates_tab_rect,
            "设置",
            lay.page == Page::Updates,
            if st.has_update_badge { Some(th.accent) } else { None },
        );

        // Optional emerald-green two-click upgrade pill left of Minimize
        if lay.titlebar_upgrade_visible {
            self.draw_titlebar_upgrade_pill(rt, st);
        }

        // Minimize & Close controls only
        for btn in [TitleBarButton::Minimize, TitleBarButton::Close] {
            self.draw_titlebar_button(rt, st, btn, lay.titlebar_button_rect(btn));
        }
    }

    unsafe fn draw_titlebar_upgrade_pill(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let rect = st.layout.titlebar_upgrade_rect;
        let state = &st.titlebar_upgrade_state;
        if !state.is_visible() {
            return;
        }
        let enabled = state.is_enabled() && !st.window_disabled;
        let hovered = enabled && st.hovered == Some(ControlId::TitlebarUpgrade);
        let pressed = enabled && st.pressed == Some(ControlId::TitlebarUpgrade);

        let (mut fill, border, fg) = match state {
            TitlebarUpgradeState::Available { .. } => (
                if hovered { th.upgrade_hover_bg } else { th.upgrade_bg },
                th.upgrade_border,
                th.upgrade_text,
            ),
            TitlebarUpgradeState::Downloading { .. } => (
                th.pill_bg,
                th.pill_border,
                th.pill_text,
            ),
            TitlebarUpgradeState::ReadyToInstall { .. } => (
                if hovered {
                    th.upgrade_ready_hover_bg
                } else {
                    th.upgrade_ready_bg
                },
                th.upgrade_ready_border,
                th.upgrade_text,
            ),
            TitlebarUpgradeState::Hidden => return,
        };
        if pressed {
            fill.a *= 0.82;
        }

        let radius = rect.height() * 0.5;
        if let Ok(fb) = brush(rt, fill) {
            rt.FillRoundedRectangle(&rrect(rect, radius), &fb);
        }
        if let Ok(bb) = brush(rt, border) {
            let stroke_w = if matches!(state, TitlebarUpgradeState::ReadyToInstall { .. }) {
                1.2
            } else {
                1.0
            };
            rt.DrawRoundedRectangle(&rrect(rect.inset(0.5, 0.5), radius), &bb, stroke_w, None);
        }

        // Crisp vector glyph centered on the left side of the pill
        let ix = rect.left + 12.5;
        let cy = (rect.top + rect.bottom) * 0.5;
        if let Ok(ib) = brush(rt, fg) {
            match state {
                TitlebarUpgradeState::Available { .. } => {
                    // Up arrow ↑
                    rt.DrawLine(
                        Vector2 { X: ix, Y: cy + 3.8 },
                        Vector2 { X: ix, Y: cy - 3.6 },
                        &ib,
                        1.4,
                        Some(&self.round_stroke),
                    );
                    rt.DrawLine(
                        Vector2 { X: ix - 3.0, Y: cy - 0.8 },
                        Vector2 { X: ix, Y: cy - 3.8 },
                        &ib,
                        1.4,
                        Some(&self.round_stroke),
                    );
                    rt.DrawLine(
                        Vector2 { X: ix + 3.0, Y: cy - 0.8 },
                        Vector2 { X: ix, Y: cy - 3.8 },
                        &ib,
                        1.4,
                        Some(&self.round_stroke),
                    );
                }
                TitlebarUpgradeState::Downloading { .. } => {
                    // Down arrow ↓
                    rt.DrawLine(
                        Vector2 { X: ix, Y: cy - 3.6 },
                        Vector2 { X: ix, Y: cy + 3.6 },
                        &ib,
                        1.35,
                        Some(&self.round_stroke),
                    );
                    rt.DrawLine(
                        Vector2 { X: ix - 2.8, Y: cy + 0.8 },
                        Vector2 { X: ix, Y: cy + 3.7 },
                        &ib,
                        1.35,
                        Some(&self.round_stroke),
                    );
                    rt.DrawLine(
                        Vector2 { X: ix + 2.8, Y: cy + 0.8 },
                        Vector2 { X: ix, Y: cy + 3.7 },
                        &ib,
                        1.35,
                        Some(&self.round_stroke),
                    );
                }
                TitlebarUpgradeState::ReadyToInstall { .. } => {
                    // Crisp check mark ✓
                    rt.DrawLine(
                        Vector2 { X: ix - 3.5, Y: cy + 0.3 },
                        Vector2 { X: ix - 0.8, Y: cy + 3.0 },
                        &ib,
                        1.5,
                        Some(&self.round_stroke),
                    );
                    rt.DrawLine(
                        Vector2 { X: ix - 0.8, Y: cy + 3.0 },
                        Vector2 { X: ix + 3.8, Y: cy - 2.8 },
                        &ib,
                        1.5,
                        Some(&self.round_stroke),
                    );
                }
                TitlebarUpgradeState::Hidden => {}
            }
        }

        let label = state.label();
        let text_rect = RectF::new(rect.left + 17.0, rect.top, rect.right - 6.0, rect.bottom);
        self.draw_text(rt, &label, &self.font_preset, text_rect, fg);

        if enabled && st.focused == Some(ControlId::TitlebarUpgrade) {
            self.draw_focus_ring(rt, rect, radius, th);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_segment_tab(
        &self,
        rt: &ID2D1DCRenderTarget,
        st: &RenderState<'_>,
        id: ControlId,
        rect: RectF,
        label: &str,
        selected: bool,
        dot: Option<D2D1_COLOR_F>,
    ) {
        let th = &st.theme;
        let hovered = st.hovered == Some(id);
        let fill = if selected {
            Some(th.nav_active)
        } else if hovered {
            Some(th.nav_hover)
        } else {
            None
        };
        if let Some(col) = fill {
            if let Ok(b) = brush(rt, col) {
                rt.FillRoundedRectangle(&rrect(rect, 6.5), &b);
            }
        }
        let text_col = if selected {
            th.nav_active_text
        } else if hovered {
            th.text_primary
        } else {
            th.text_secondary
        };
        let text_rect = if dot.is_some() {
            RectF::new(rect.left, rect.top, rect.right - 8.0, rect.bottom)
        } else {
            rect
        };
        self.draw_text(
            rt,
            label,
            if selected { &self.font_seg_active } else { &self.font_seg },
            text_rect,
            text_col,
        );
        if let Some(dcol) = dot {
            if let Ok(db) = brush(rt, dcol) {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: rect.right - 11.0,
                            Y: (rect.top + rect.bottom) * 0.5,
                        },
                        radiusX: 2.8,
                        radiusY: 2.8,
                    },
                    &db,
                );
            }
        }
        if st.focused == Some(id) {
            self.draw_focus_ring(rt, rect, 6.5, th);
        }
    }

    unsafe fn draw_titlebar_button(
        &self,
        rt: &ID2D1DCRenderTarget,
        st: &RenderState<'_>,
        btn: TitleBarButton,
        rect: RectF,
    ) {
        let th = &st.theme;
        let hovered = st.hovered_title_btn == Some(btn);
        let pressed = st.pressed_title_btn == Some(btn);
        let is_close = btn == TitleBarButton::Close;

        if hovered || pressed {
            let mut fill = if is_close {
                th.title_close_hover
            } else {
                th.title_btn_hover
            };
            if pressed {
                fill.a = (fill.a * 1.25).min(1.0);
            }
            if let Ok(b) = brush(rt, fill) {
                rt.FillRoundedRectangle(&rrect(rect, 7.0), &b);
            }
        }

        let icon_col = if is_close && (hovered || pressed) {
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            }
        } else if hovered {
            th.text_primary
        } else {
            th.text_secondary
        };

        let cx = (rect.left + rect.right) * 0.5;
        let cy = (rect.top + rect.bottom) * 0.5;
        if let Ok(b) = brush(rt, icon_col) {
            match btn {
                TitleBarButton::Minimize => {
                    rt.DrawLine(
                        Vector2 { X: cx - 5.0, Y: cy },
                        Vector2 { X: cx + 5.0, Y: cy },
                        &b,
                        1.5,
                        Some(&self.round_stroke),
                    );
                }
                TitleBarButton::Close => {
                    rt.DrawLine(
                        Vector2 { X: cx - 4.3, Y: cy - 4.3 },
                        Vector2 { X: cx + 4.3, Y: cy + 4.3 },
                        &b,
                        1.5,
                        Some(&self.round_stroke),
                    );
                    rt.DrawLine(
                        Vector2 { X: cx + 4.3, Y: cy - 4.3 },
                        Vector2 { X: cx - 4.3, Y: cy + 4.3 },
                        &b,
                        1.5,
                        Some(&self.round_stroke),
                    );
                }
            }
        }
    }

    // =========================================================================
    // 2. Main Floating Panel + Slim Footer Bar
    // =========================================================================

    unsafe fn draw_main_panel(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;

        self.draw_shell_panel(rt, lay.main_panel_rect, th.panel_bg, th.shell_border, 12.0);

        // Scrollable card area
        rt.PushAxisAlignedClip(&d2d_rect(lay.viewport_rect), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        match lay.page {
            Page::Motion => self.draw_motion_page(rt, st),
            Page::Updates => self.draw_updates_page(rt, st),
        }

        if lay.max_scroll > 0.5 {
            let panel_h = lay.viewport_rect.height();
            let track_h = (panel_h - 20.0).max(40.0);
            let thumb_h = ((panel_h / lay.content_height) * track_h).clamp(28.0, track_h);
            let frac = (lay.scroll_y / lay.max_scroll).clamp(0.0, 1.0);
            let thumb_y = lay.viewport_rect.top + 10.0 + frac * (track_h - thumb_h);
            let bar_rect = RectF::xywh(lay.viewport_rect.right - 6.0, thumb_y, 3.5, thumb_h);
            if let Ok(b) = brush(
                rt,
                D2D1_COLOR_F {
                    r: th.text_muted.r,
                    g: th.text_muted.g,
                    b: th.text_muted.b,
                    a: 0.38,
                },
            ) {
                rt.FillRoundedRectangle(&rrect(bar_rect, 1.75), &b);
            }
        }
        rt.PopAxisAlignedClip();

        // Compact footer bar: left save/tray hint | right ghost Exit button
        self.draw_divider(
            rt,
            th,
            lay.main_panel_rect.left + 12.0,
            lay.main_panel_rect.right - 12.0,
            lay.footer_divider_y,
        );
        let footer_text = match lay.page {
            Page::Motion => st.save_state,
            Page::Updates => "启用后关闭窗口将自动缩入系统托盘低内存运行",
        };
        self.draw_text(rt, footer_text, &self.font_footer, lay.save_state_rect, th.text_muted);
        self.draw_button(
            rt,
            st,
            ControlId::Exit,
            lay.exit_btn_rect,
            "退出 GlideBar",
            Some(ButtonIcon::Exit),
            false,
            true,
            true,
        );
    }

    // =========================================================================
    // Motion Page
    // =========================================================================

    unsafe fn draw_motion_page(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;

        // 1. Compact "Horizon Glow" Status Control Card
        self.draw_horizon_hero_card(rt, st);

        // 2. Trigger & Motion Group Card (Feel Presets + Reset + Live Stage + 4 Sliders + Fullscreen)
        self.draw_card(rt, lay.motion_card_rect, th);
        self.draw_group_header(
            rt,
            th,
            GroupIcon::Sliders,
            lay.motion_card_rect.left + 22.0,
            lay.section_title_rect.top + lay.section_title_rect.height() * 0.5,
            lay.section_title_rect,
            "触发与动效",
        );

        // 3 One-click feel preset micro-pills
        for (i, preset) in MOTION_PRESETS.iter().enumerate() {
            self.draw_preset_pill(
                rt,
                st,
                preset.id,
                lay.preset_rects[i],
                preset.label,
                preset.matches(st.prefs),
                !st.motion_locked,
            );
        }

        self.draw_button(
            rt,
            st,
            ControlId::Reset,
            lay.reset_btn_rect,
            "恢复默认",
            Some(ButtonIcon::Reset),
            false,
            true,
            !st.motion_locked,
        );

        // Live Motion Curve + Animated Mini Taskbar Stage
        self.draw_motion_stage(rt, st, lay.preview_box_rect);

        // 4 Slider rows
        for (i, row) in lay.slider_rows.iter().enumerate() {
            let Some(sid) = row.id else { continue };
            let Some(spec) = sid.slider_spec() else { continue };
            let val = sid.slider_value(st.prefs).unwrap_or(spec.min);

            if i > 0 {
                self.draw_divider(rt, th, row.row_rect.left, row.row_rect.right, row.row_rect.top);
            }

            let label_col = if st.motion_locked {
                th.text_muted
            } else {
                th.text_primary
            };
            self.draw_text(rt, spec.label, &self.font_body, row.label_rect, label_col);
            self.draw_slider(rt, st, sid, row.track_line_rect, val, !st.motion_locked);

            let chip_bg = if st.motion_locked {
                D2D1_COLOR_F {
                    a: th.chip_bg.a * 0.6,
                    ..th.chip_bg
                }
            } else {
                th.chip_bg
            };
            if let Ok(cb) = brush(rt, chip_bg) {
                rt.FillRoundedRectangle(&rrect(row.reading_rect, 6.5), &cb);
            }
            if let Ok(cbd) = brush(rt, th.chip_border) {
                rt.DrawRoundedRectangle(&rrect(row.reading_rect.inset(0.5, 0.5), 6.5), &cbd, 1.0, None);
            }
            let reading = format!("{val} {}", spec.unit);
            let reading_col = if st.motion_locked {
                th.text_muted
            } else {
                th.chip_text
            };
            self.draw_text(rt, &reading, &self.font_chip, row.reading_rect, reading_col);
        }

        // Fullscreen option row inside same card
        self.draw_divider(
            rt,
            th,
            lay.motion_card_rect.left + 16.0,
            lay.motion_card_rect.right - 16.0,
            lay.fullscreen_divider_y,
        );
        self.draw_text(
            rt,
            "游戏防误触模式",
            &self.font_item_title,
            lay.fullscreen_title_rect,
            if st.motion_locked { th.text_muted } else { th.text_primary },
        );
        self.draw_text(
            rt,
            "全屏玩游戏或看视频时，鼠标移到底部不会误弹出任务栏（可随时按 Win 键呼出）",
            &self.font_note,
            lay.fullscreen_note_rect,
            th.text_secondary,
        );
        self.draw_switch(
            rt,
            st,
            ControlId::Fullscreen,
            lay.fullscreen_switch_rect,
            st.anim_fullscreen,
            !st.motion_locked,
        );
    }

    unsafe fn draw_horizon_hero_card(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;
        let card = lay.hero_card_rect;

        self.draw_card(rt, card, th);

        // Ambient bottom glow + cyan Horizon Glow line when active
        if st.status_tone == StatusTone::Active {
            let wash_rect = RectF::new(card.left + 6.0, card.bottom - 20.0, card.right - 6.0, card.bottom - 1.5);
            if let Ok(wash_brush) = make_linear_gradient(
                rt,
                Vector2 { X: card.left, Y: wash_rect.top },
                Vector2 { X: card.left, Y: wash_rect.bottom },
                &[
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: D2D1_COLOR_F { a: 0.0, ..th.horizon_wash },
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: th.horizon_wash,
                    },
                ],
            ) {
                rt.FillRoundedRectangle(&rrect(wash_rect, 8.0), &wash_brush);
            }

            let line_rect = RectF::new(
                card.left + 14.0,
                card.bottom - 2.6,
                card.right - 14.0,
                card.bottom - 0.8,
            );
            if let Ok(glow_brush) = make_linear_gradient(
                rt,
                Vector2 { X: line_rect.left, Y: line_rect.top },
                Vector2 { X: line_rect.right, Y: line_rect.top },
                &[
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: D2D1_COLOR_F { a: 0.0, ..th.horizon_cyan },
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.22,
                        color: D2D1_COLOR_F { a: 0.55, ..th.accent },
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.50,
                        color: th.horizon_cyan,
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.78,
                        color: D2D1_COLOR_F { a: 0.55, ..th.accent },
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: D2D1_COLOR_F { a: 0.0, ..th.horizon_cyan },
                    },
                ],
            ) {
                rt.FillRoundedRectangle(&rrect(line_rect, 1.0), &glow_brush);
            }
        } else if st.status_tone == StatusTone::Idle {
            // Unlit subtle neutral horizon groove when disabled
            let idle_line = RectF::new(
                card.left + 20.0,
                card.bottom - 2.0,
                card.right - 20.0,
                card.bottom - 1.0,
            );
            if let Ok(ib) = brush(rt, th.horizon_idle) {
                rt.FillRoundedRectangle(&rrect(idle_line, 0.5), &ib);
            }
        }

        // Status indicator dot + pulse glow
        let (dx, dy) = lay.status_dot_center;
        let dot_color = match st.status_tone {
            StatusTone::Active => th.status_active,
            StatusTone::Busy => th.status_warn,
            StatusTone::Error => th.status_error,
            StatusTone::Idle => th.status_idle,
        };
        if matches!(st.status_tone, StatusTone::Active | StatusTone::Busy) {
            let pulse = st.pulse_phase.sin() * 0.5 + 0.5;
            let glow_r = 6.8 + pulse * 2.8;
            let glow_col = if st.status_tone == StatusTone::Active {
                th.status_active_glow
            } else {
                D2D1_COLOR_F {
                    r: th.status_warn.r,
                    g: th.status_warn.g,
                    b: th.status_warn.b,
                    a: 0.14 + pulse * 0.18,
                }
            };
            if let Ok(glow_b) = brush(rt, glow_col) {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: dx, Y: dy },
                        radiusX: glow_r,
                        radiusY: glow_r,
                    },
                    &glow_b,
                );
            }
        }
        if let Ok(dot_b) = brush(rt, dot_color) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: dx, Y: dy },
                    radiusX: 4.2,
                    radiusY: 4.2,
                },
                &dot_b,
            );
        }

        self.draw_text(rt, st.status_title, &self.font_item_title, lay.status_text_rect, th.text_primary);
        self.draw_text(rt, st.status_hint, &self.font_note, lay.hint_text_rect, th.text_secondary);
        self.draw_switch(
            rt,
            st,
            ControlId::Enabled,
            lay.enabled_switch_rect,
            st.anim_enabled,
            st.enabled_interactive,
        );

        // Amber progress bar while starting / downloading symbols
        if st.status_tone == StatusTone::Busy {
            let bar_track = RectF::new(
                card.left + 16.0,
                card.bottom - 4.5,
                card.right - 16.0,
                card.bottom - 2.0,
            );
            let track_col = D2D1_COLOR_F {
                r: th.status_warn.r,
                g: th.status_warn.g,
                b: th.status_warn.b,
                a: 0.18,
            };
            if let Ok(tb) = brush(rt, track_col) {
                rt.FillRoundedRectangle(&rrect(bar_track, 1.25), &tb);
            }
            let total_w = bar_track.width().max(1.0);
            let fill_rect = if let Some(pct) = st.busy_progress {
                let frac = (pct.min(100) as f32 / 100.0).clamp(0.04, 1.0);
                RectF::new(bar_track.left, bar_track.top, bar_track.left + total_w * frac, bar_track.bottom)
            } else {
                let seg_w = total_w * 0.28;
                let t = (st.pulse_phase * 0.5).sin() * 0.5 + 0.5;
                let left = bar_track.left + (total_w - seg_w) * t;
                RectF::new(left, bar_track.top, left + seg_w, bar_track.bottom)
            };
            if let Ok(fb) = brush(rt, th.status_warn) {
                rt.FillRoundedRectangle(&rrect(fill_rect, 1.25), &fb);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_preset_pill(
        &self,
        rt: &ID2D1DCRenderTarget,
        st: &RenderState<'_>,
        id: ControlId,
        rect: RectF,
        label: &str,
        active: bool,
        enabled: bool,
    ) {
        let th = &st.theme;
        let hovered = enabled && st.hovered == Some(id);
        let alpha = if enabled { 1.0 } else { 0.42 };

        let fill = if active {
            th.preset_active_bg
        } else if hovered {
            th.preset_hover_bg
        } else {
            th.preset_bg
        };
        let border = if active {
            th.preset_active_border
        } else if hovered {
            th.btn_hover_border
        } else {
            th.btn_border
        };
        let text_col = if active {
            th.preset_active_text
        } else if hovered {
            th.text_primary
        } else {
            th.text_secondary
        };

        let radius = rect.height() * 0.5;
        if let Ok(fb) = brush(rt, D2D1_COLOR_F { a: fill.a * alpha, ..fill }) {
            rt.FillRoundedRectangle(&rrect(rect, radius), &fb);
        }
        if let Ok(bb) = brush(rt, D2D1_COLOR_F { a: border.a * alpha, ..border }) {
            rt.DrawRoundedRectangle(&rrect(rect.inset(0.5, 0.5), radius), &bb, 1.0, None);
        }
        self.draw_text(
            rt,
            label,
            &self.font_preset,
            rect,
            D2D1_COLOR_F { a: text_col.a * alpha, ..text_col },
        );
        if enabled && st.focused == Some(id) {
            self.draw_focus_ring(rt, rect, radius, th);
        }
    }

    /// Draws the synchronized Live Motion Curve (left) and Animated Mini Taskbar Stage (right).
    unsafe fn draw_motion_stage(
        &self,
        rt: &ID2D1DCRenderTarget,
        st: &RenderState<'_>,
        area: RectF,
    ) {
        let th = &st.theme;
        let split_x = area.left + area.width() * 0.67;
        let graph = RectF::new(area.left, area.top, split_x - 10.0, area.bottom - 16.0);
        let stage = RectF::new(split_x, area.top, area.right, area.bottom);

        // Recessed curve well
        if let Ok(bg) = brush(rt, th.curve_bg) {
            rt.FillRoundedRectangle(&rrect(graph, 8.0), &bg);
        }
        if let Ok(bd) = brush(rt, th.curve_grid) {
            rt.DrawRoundedRectangle(&rrect(graph.inset(0.5, 0.5), 8.0), &bd, 1.0, None);
            let mid_y = graph.top + graph.height() * 0.5;
            rt.DrawLine(
                Vector2 { X: graph.left + 8.0, Y: mid_y },
                Vector2 { X: graph.right - 8.0, Y: mid_y },
                &bd,
                1.0,
                None,
            );
        }

        let show_ms = st.prefs.show as f64;
        let hold_ms = 180.0;
        let leave_ms = st.prefs.leave as f64;
        let hide_ms = st.prefs.hide as f64;
        let curve_total_ms = (show_ms + hold_ms + leave_ms + hide_ms).max(1.0);

        let gx0 = graph.left + 10.0;
        let gx1 = graph.right - 10.0;
        let gw = (gx1 - gx0).max(20.0);
        let gy_bot = graph.bottom - 6.0;
        let gy_top = graph.top + 8.0;
        let gh = (gy_bot - gy_top).max(12.0);

        let map_x = |t_ms: f64| gx0 + ((t_ms / curve_total_ms) as f32) * gw;
        let map_y = |pos: f64| gy_top + (pos as f32) * gh;

        let show_motion = Motion::to(Sample { position: 1.0, velocity: 0.0 }, 0.0, show_ms);
        let hide_motion = Motion::to(Sample { position: 0.0, velocity: 0.0 }, 1.0, hide_ms);

        // Highlight leave-wait strip
        if leave_ms > 0.0 {
            let lx0 = map_x(show_ms + hold_ms);
            let lx1 = map_x(show_ms + hold_ms + leave_ms);
            if let Ok(lb) = brush(rt, th.curve_leave_fill) {
                rt.FillRectangle(&d2d_rect(RectF::new(lx0, gy_top, lx1, gy_bot)), &lb);
            }
        }

        // Filled curve body
        if let Ok(fill_geo) = self.d2d.CreatePathGeometry() {
            if let Ok(sink) = fill_geo.Open() {
                sink.BeginFigure(Vector2 { X: gx0, Y: gy_bot }, D2D1_FIGURE_BEGIN_FILLED);
                let steps = 28;
                for i in 0..=steps {
                    let t = show_ms * (i as f64) / (steps as f64);
                    let s = show_motion.at(t);
                    sink.AddLine(Vector2 { X: map_x(t), Y: map_y(s.position) });
                }
                sink.AddLine(Vector2 {
                    X: map_x(show_ms + hold_ms + leave_ms),
                    Y: gy_top,
                });
                for i in 1..=steps {
                    let t = hide_ms * (i as f64) / (steps as f64);
                    let s = hide_motion.at(t);
                    sink.AddLine(Vector2 {
                        X: map_x(show_ms + hold_ms + leave_ms + t),
                        Y: map_y(s.position),
                    });
                }
                sink.AddLine(Vector2 { X: gx1, Y: gy_bot });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    if let Ok(fb) = brush(rt, th.curve_show_fill) {
                        rt.FillGeometry(&fill_geo, &fb, None);
                    }
                }
            }
        }

        self.stroke_motion_segment(rt, &show_motion, 0.0, show_ms, &map_x, &map_y, th.accent);
        if let Ok(pb) = brush(rt, th.accent_secondary) {
            rt.DrawLine(
                Vector2 { X: map_x(show_ms), Y: gy_top },
                Vector2 {
                    X: map_x(show_ms + hold_ms + leave_ms),
                    Y: gy_top,
                },
                &pb,
                2.0,
                Some(&self.round_stroke),
            );
        }
        self.stroke_motion_segment(
            rt,
            &hide_motion,
            show_ms + hold_ms + leave_ms,
            hide_ms,
            &map_x,
            &map_y,
            th.curve_hide_stroke,
        );

        // Compute live physical position `pos` (0.0 = shown, 1.0 = hidden)
        let (dot_t, taskbar_pos, is_playing) = if let Some(elapsed) = st.preview_demo_ms {
            let t = elapsed.clamp(0.0, curve_total_ms);
            let pos = if t <= show_ms {
                show_motion.at(t).position
            } else if t <= show_ms + hold_ms + leave_ms {
                0.0
            } else {
                hide_motion.at(t - show_ms - hold_ms - leave_ms).position
            };
            (t, pos.clamp(0.0, 1.0), true)
        } else {
            // Static idle showcase: dot rests at plateau entry and mini taskbar rests shown
            (show_ms, 0.0, false)
        };

        // Glowing cyan tracer dot along the curve
        let dot_x = map_x(dot_t);
        let dot_y = map_y(taskbar_pos);
        if is_playing {
            if let Ok(guide) = brush(rt, D2D1_COLOR_F { a: 0.25, ..th.horizon_cyan }) {
                rt.DrawLine(
                    Vector2 { X: dot_x, Y: gy_top },
                    Vector2 { X: dot_x, Y: gy_bot },
                    &guide,
                    1.0,
                    None,
                );
            }
        }
        if let Ok(halo) = brush(
            rt,
            D2D1_COLOR_F {
                a: if is_playing { 0.32 } else { 0.20 },
                ..th.horizon_cyan
            },
        ) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: dot_x, Y: dot_y },
                    radiusX: if is_playing { 7.2 } else { 5.6 },
                    radiusY: if is_playing { 7.2 } else { 5.6 },
                },
                &halo,
            );
        }
        if let Ok(core) = brush(rt, th.horizon_cyan) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: dot_x, Y: dot_y },
                    radiusX: if is_playing { 3.4 } else { 2.8 },
                    radiusY: if is_playing { 3.4 } else { 2.8 },
                },
                &core,
            );
        }

        // Caption below curve
        let cap_rect = RectF::new(area.left + 2.0, graph.bottom + 2.0, graph.right, area.bottom);
        let summary = format!(
            "实时曲线 · 展开 {}ms · 等待 {}ms · 收起 {}ms",
            st.prefs.show, st.prefs.leave, st.prefs.hide
        );
        self.draw_text(rt, &summary, &self.font_caption, cap_rect, th.text_muted);

        // --- Right Side: Mini Desktop Bottom Edge + Animated Mini Taskbar Model ---
        if let Ok(bg) = brush(rt, th.curve_bg) {
            rt.FillRoundedRectangle(&rrect(stage, 8.0), &bg);
        }
        if let Ok(border) = brush(rt, th.curve_grid) {
            rt.DrawRoundedRectangle(&rrect(stage.inset(0.5, 0.5), 8.0), &border, 1.0, None);
        }

        // Top mini label showing current edge trigger pixels
        let edge_lbl_rect = RectF::new(
            stage.left + 9.0,
            stage.top + 5.0,
            stage.right - 8.0,
            stage.top + 20.0,
        );
        let edge_lbl = format!("底部触发 {} px", st.prefs.edge);
        self.draw_text(rt, &edge_lbl, &self.font_caption, edge_lbl_rect, th.accent_text);

        // Mini screen viewport inside stage (bottom edge where taskbar glides up/down)
        let screen_rect = RectF::new(
            stage.left + 8.0,
            stage.top + 23.0,
            stage.right - 8.0,
            stage.bottom - 7.0,
        );
        let screen_bg = if th.dark {
            D2D1_COLOR_F { r: 0.08, g: 0.09, b: 0.11, a: 1.0 }
        } else {
            D2D1_COLOR_F { r: 0.90, g: 0.93, b: 0.97, a: 1.0 }
        };
        if let Ok(sbg) = brush(rt, screen_bg) {
            rt.FillRoundedRectangle(&rrect(screen_rect, 5.0), &sbg);
        }

        rt.PushAxisAlignedClip(&d2d_rect(screen_rect), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        // Bottom hot-zone strip scaling proportionally with `prefs.edge` (1..=32 px)
        let edge_frac = (st.prefs.edge as f32 / 32.0).clamp(0.06, 1.0);
        let max_hot_h = (screen_rect.height() * 0.45).max(8.0);
        let hot_h = (edge_frac * max_hot_h).max(2.5);
        let hot_rect = RectF::new(
            screen_rect.left,
            screen_rect.bottom - hot_h,
            screen_rect.right,
            screen_rect.bottom,
        );
        if let Ok(hb) = brush(rt, D2D1_COLOR_F { a: 0.22, ..th.horizon_cyan }) {
            rt.FillRectangle(&d2d_rect(hot_rect), &hb);
        }
        if let Ok(hline) = brush(rt, th.horizon_cyan) {
            rt.DrawLine(
                Vector2 { X: screen_rect.left + 1.0, Y: hot_rect.top },
                Vector2 { X: screen_rect.right - 1.0, Y: hot_rect.top },
                &hline,
                1.2,
                None,
            );
        }

        // Animated mini Windows 11 taskbar sliding smoothly from screen bottom via `taskbar_pos`
        let bar_h = 15.0f32;
        let shown_top = screen_rect.bottom - bar_h - 1.0;
        let hidden_top = screen_rect.bottom + 2.0;
        let bar_top = shown_top + (hidden_top - shown_top) * (taskbar_pos as f32);
        let bar_rect = RectF::new(
            screen_rect.left + 3.0,
            bar_top,
            screen_rect.right - 3.0,
            bar_top + bar_h,
        );
        if let Ok(tbg) = brush(rt, th.mini_taskbar_bg) {
            rt.FillRoundedRectangle(&rrect(bar_rect, 3.5), &tbg);
        }
        if let Ok(tbd) = brush(rt, th.mini_taskbar_border) {
            rt.DrawRoundedRectangle(&rrect(bar_rect.inset(0.5, 0.5), 3.5), &tbd, 1.0, None);
        }

        // 4 centered miniature Win11 taskbar icon tiles inside the mini taskbar
        let tile = 6.0f32;
        let tile_gap = 4.0f32;
        let group_w = tile * 4.0 + tile_gap * 3.0;
        let gx = (bar_rect.left + bar_rect.right - group_w) * 0.5;
        let gy = bar_rect.top + (bar_h - tile) * 0.5;
        let tile_colors = [
            th.accent,
            D2D1_COLOR_F { a: 0.78, ..th.horizon_cyan },
            D2D1_COLOR_F { a: 0.55, ..th.text_secondary },
            D2D1_COLOR_F { a: 0.42, ..th.text_secondary },
        ];
        for (idx, col) in tile_colors.iter().enumerate() {
            let tx = gx + (idx as f32) * (tile + tile_gap);
            if let Ok(tb) = brush(rt, *col) {
                rt.FillRoundedRectangle(&rrect(RectF::xywh(tx, gy, tile, tile), 1.5), &tb);
            }
        }

        rt.PopAxisAlignedClip();

        if let Ok(sbd) = brush(rt, th.curve_grid) {
            rt.DrawRoundedRectangle(&rrect(screen_rect.inset(0.5, 0.5), 5.0), &sbd, 1.0, None);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn stroke_motion_segment(
        &self,
        rt: &ID2D1DCRenderTarget,
        motion: &Motion,
        t_offset: f64,
        duration: f64,
        map_x: &impl Fn(f64) -> f32,
        map_y: &impl Fn(f64) -> f32,
        color: D2D1_COLOR_F,
    ) {
        let Ok(geo) = self.d2d.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = geo.Open() else {
            return;
        };
        let steps = 28;
        let first = motion.at(0.0);
        sink.BeginFigure(
            Vector2 {
                X: map_x(t_offset),
                Y: map_y(first.position),
            },
            D2D1_FIGURE_BEGIN_HOLLOW,
        );
        for i in 1..=steps {
            let t = duration * (i as f64) / (steps as f64);
            let s = motion.at(t);
            sink.AddLine(Vector2 {
                X: map_x(t_offset + t),
                Y: map_y(s.position),
            });
        }
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        if sink.Close().is_ok() {
            if let Ok(b) = brush(rt, color) {
                rt.DrawGeometry(&geo, &b, 2.0, Some(&self.round_stroke));
            }
        }
    }

    // =========================================================================
    // Settings Page (Page::Updates) — Appearance + Updates + Runtime + Repo
    // =========================================================================

    unsafe fn draw_updates_page(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;

        // Group Card 1: 外观 (Appearance / Theme Switcher)
        self.draw_card(rt, lay.appearance_card_rect, th);
        self.draw_group_header(
            rt,
            th,
            GroupIcon::Appearance,
            lay.appearance_card_rect.left + 22.0,
            lay.appearance_header_rect.top + lay.appearance_header_rect.height() * 0.5,
            lay.appearance_header_rect,
            "外观",
        );
        self.draw_text(
            rt,
            "界面主题",
            &self.font_item_title,
            lay.theme_title_rect,
            th.text_primary,
        );
        self.draw_text(
            rt,
            "切换亮色、暗色或跟随 Windows 系统主题",
            &self.font_note,
            lay.theme_note_rect,
            th.text_secondary,
        );
        self.draw_theme_segment(rt, st);

        // Group Card 2: 软件更新
        self.draw_card(rt, lay.version_card_rect, th);
        self.draw_group_header(
            rt,
            th,
            GroupIcon::Refresh,
            lay.version_card_rect.left + 22.0,
            lay.updates_group_header_rect.top + lay.updates_group_header_rect.height() * 0.5,
            lay.updates_group_header_rect,
            "软件更新",
        );

        let ver_title = format!("GlideBar  {CURRENT_VERSION}");
        self.draw_text(rt, &ver_title, &self.font_item_title, lay.current_version_rect, th.text_primary);
        self.draw_text(rt, st.update_state, &self.font_note, lay.update_state_rect, th.text_secondary);
        self.draw_button(
            rt,
            st,
            ControlId::Check,
            lay.check_btn_rect,
            "检查更新",
            Some(ButtonIcon::Refresh),
            false,
            true,
            st.check_enabled,
        );
        if lay.install_visible {
            self.draw_button(
                rt,
                st,
                ControlId::Install,
                lay.install_btn_rect,
                "更新并重启",
                Some(ButtonIcon::Download),
                true,
                true,
                true,
            );
        }

        self.draw_divider(
            rt,
            th,
            lay.version_card_rect.left + 16.0,
            lay.version_card_rect.right - 16.0,
            lay.auto_divider_y,
        );
        self.draw_text(rt, "自动更新", &self.font_item_title, lay.auto_title_rect, th.text_primary);
        self.draw_text(
            rt,
            "每 2 小时检查一次，开启后自动下载正式版并在正常退出时安装",
            &self.font_note,
            lay.auto_note_rect,
            th.text_secondary,
        );
        self.draw_switch(
            rt,
            st,
            ControlId::Automatic,
            lay.auto_switch_rect,
            st.anim_automatic,
            true,
        );

        // Group Card 3: Windhawk 便携运行时
        self.draw_card(rt, lay.runtime_card_rect, th);
        self.draw_group_header(
            rt,
            th,
            GroupIcon::Runtime,
            lay.runtime_card_rect.left + 22.0,
            lay.runtime_title_rect.top + lay.runtime_title_rect.height() * 0.5,
            lay.runtime_title_rect,
            "Windhawk 便携运行时",
        );
        if let Ok(pbg) = brush(rt, th.pill_bg) {
            rt.FillRoundedRectangle(&rrect(lay.runtime_version_rect, 11.0), &pbg);
        }
        if let Ok(pbd) = brush(rt, th.pill_border) {
            rt.DrawRoundedRectangle(
                &rrect(lay.runtime_version_rect.inset(0.5, 0.5), 11.0),
                &pbd,
                1.0,
                None,
            );
        }
        self.draw_text(rt, st.runtime_version, &self.font_pill, lay.runtime_version_rect, th.pill_text);
        self.draw_text(rt, st.runtime_state, &self.font_note, lay.runtime_state_rect, th.text_secondary);
        self.draw_button(
            rt,
            st,
            ControlId::RuntimeCheck,
            lay.runtime_check_btn_rect,
            "检查运行时",
            Some(ButtonIcon::Refresh),
            false,
            true,
            st.runtime_check_enabled,
        );
        if lay.runtime_install_visible {
            self.draw_button(
                rt,
                st,
                ControlId::RuntimeInstall,
                lay.runtime_install_btn_rect,
                "更新运行时",
                Some(ButtonIcon::Download),
                true,
                true,
                st.runtime_install_enabled,
            );
        }

        // Group Card 4: Release Repository (preserves exact handoff copy)
        self.draw_card(rt, lay.repo_card_rect, th);
        self.draw_group_header(
            rt,
            th,
            GroupIcon::Repo,
            lay.repo_card_rect.left + 22.0,
            lay.repo_title_rect.top + lay.repo_title_rect.height() * 0.5,
            lay.repo_title_rect,
            REPOSITORY,
        );
        self.draw_text(
            rt,
            "从 GitHub Releases 获取正式版",
            &self.font_note,
            lay.repo_note_rect,
            th.text_secondary,
        );
        self.draw_button(
            rt,
            st,
            ControlId::Releases,
            lay.releases_btn_rect,
            "查看发布记录",
            Some(ButtonIcon::External),
            false,
            true,
            true,
        );
    }

    unsafe fn draw_theme_segment(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;
        let well = lay.theme_segment_rect;
        if let Ok(bg) = brush(rt, th.segment_bg) {
            rt.FillRoundedRectangle(&rrect(well, 8.5), &bg);
        }
        if let Ok(bd) = brush(rt, th.segment_border) {
            rt.DrawRoundedRectangle(&rrect(well.inset(0.5, 0.5), 8.5), &bd, 1.0, None);
        }

        let items = [
            (ControlId::ThemeSystem, ThemeMode::System, "跟随系统"),
            (ControlId::ThemeLight, ThemeMode::Light, "亮色"),
            (ControlId::ThemeDark, ThemeMode::Dark, "暗色"),
        ];

        for (i, (id, mode, label)) in items.iter().enumerate() {
            let rect = lay.theme_btn_rects[i];
            let selected = st.prefs.theme == *mode;
            let hovered = st.hovered == Some(*id);
            let fill = if selected {
                Some(th.nav_active)
            } else if hovered {
                Some(th.nav_hover)
            } else {
                None
            };
            if let Some(col) = fill {
                if let Ok(b) = brush(rt, col) {
                    rt.FillRoundedRectangle(&rrect(rect, 6.0), &b);
                }
            }
            if selected {
                if let Ok(sb) = brush(rt, th.preset_active_border) {
                    rt.DrawRoundedRectangle(&rrect(rect.inset(0.5, 0.5), 6.0), &sb, 0.9, None);
                }
            }

            let fg = if selected {
                th.nav_active_text
            } else if hovered {
                th.text_primary
            } else {
                th.text_secondary
            };

            let cy = (rect.top + rect.bottom) * 0.5;
            let ix = rect.left + 13.0;
            if let Ok(ib) = brush(rt, fg) {
                match mode {
                    ThemeMode::System => {
                        // Crisp miniature monitor icon
                        let mon = RectF::xywh(ix - 5.0, cy - 4.0, 10.0, 6.6);
                        rt.DrawRoundedRectangle(&rrect(mon, 1.3), &ib, 1.25, None);
                        rt.DrawLine(
                            Vector2 { X: ix, Y: cy + 2.6 },
                            Vector2 { X: ix, Y: cy + 4.5 },
                            &ib,
                            1.25,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 3.0, Y: cy + 4.6 },
                            Vector2 { X: ix + 3.0, Y: cy + 4.6 },
                            &ib,
                            1.25,
                            Some(&self.round_stroke),
                        );
                    }
                    ThemeMode::Light => {
                        // Crisp miniature sun icon (center circle + 8 short rays)
                        rt.DrawEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { X: ix, Y: cy },
                                radiusX: 2.3,
                                radiusY: 2.3,
                            },
                            &ib,
                            1.25,
                            None,
                        );
                        for k in 0..8 {
                            let angle = (k as f32) * std::f32::consts::FRAC_PI_4;
                            let ca = angle.cos();
                            let sa = angle.sin();
                            rt.DrawLine(
                                Vector2 { X: ix + ca * 3.8, Y: cy + sa * 3.8 },
                                Vector2 { X: ix + ca * 5.2, Y: cy + sa * 5.2 },
                                &ib,
                                1.15,
                                Some(&self.round_stroke),
                            );
                        }
                    }
                    ThemeMode::Dark => {
                        // Crisp miniature crescent moon icon
                        self.draw_crescent_moon(rt, &ib, ix, cy, 4.7, 1.25);
                    }
                }
            }

            let text_rect = RectF::new(rect.left + 17.0, rect.top, rect.right - 4.0, rect.bottom);
            self.draw_text(rt, label, &self.font_preset, text_rect, fg);

            if st.focused == Some(*id) {
                self.draw_focus_ring(rt, rect, 6.0, th);
            }
        }
    }

    unsafe fn draw_crescent_moon(
        &self,
        rt: &ID2D1DCRenderTarget,
        b: &ID2D1SolidColorBrush,
        cx: f32,
        cy: f32,
        r: f32,
        stroke_w: f32,
    ) {
        let Ok(geo) = self.d2d.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = geo.Open() else {
            return;
        };
        let tilt = (-24.0f32).to_radians();
        let half_open = 66.0f32.to_radians();
        let start_a = tilt - half_open;
        let sweep = -(std::f32::consts::TAU - 2.0 * half_open); // CCW around left/bottom
        let end_a = start_a + sweep;

        let outer_steps = 20;
        let sx = cx + r * start_a.cos();
        let sy = cy + r * start_a.sin();
        sink.BeginFigure(Vector2 { X: sx, Y: sy }, D2D1_FIGURE_BEGIN_HOLLOW);
        for i in 1..=outer_steps {
            let a = start_a + sweep * (i as f32 / outer_steps as f32);
            sink.AddLine(Vector2 {
                X: cx + r * a.cos(),
                Y: cy + r * a.sin(),
            });
        }

        // Exact symmetric inner circle offset along `tilt` so both arc endpoints meet with zero gap.
        let d = r * 0.72;
        let icx = cx + d * tilt.cos();
        let icy = cy + d * tilt.sin();
        let ex = cx + r * end_a.cos();
        let ey = cy + r * end_a.sin();
        let inner_r = (ex - icx).hypot(ey - icy);
        let ia_start = (ey - icy).atan2(ex - icx);
        let mut ia_end = (sy - icy).atan2(sx - icx);
        while ia_end < ia_start {
            ia_end += std::f32::consts::TAU;
        }
        let inner_steps = 14;
        for i in 1..=inner_steps {
            let a = ia_start + (ia_end - ia_start) * (i as f32 / inner_steps as f32);
            sink.AddLine(Vector2 {
                X: icx + inner_r * a.cos(),
                Y: icy + inner_r * a.sin(),
            });
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        if sink.Close().is_ok() {
            rt.DrawGeometry(&geo, b, stroke_w, Some(&self.round_stroke));
        }
    }

    // =========================================================================
    // Shared Surfaces, Group Headers & Strictly Centered Vector Icons
    // =========================================================================

    unsafe fn draw_shell_panel(
        &self,
        rt: &ID2D1DCRenderTarget,
        rect: RectF,
        fill: D2D1_COLOR_F,
        border: D2D1_COLOR_F,
        radius: f32,
    ) {
        if let Ok(bg) = brush(rt, fill) {
            rt.FillRoundedRectangle(&rrect(rect, radius), &bg);
        }
        if let Ok(bd) = brush(rt, border) {
            rt.DrawRoundedRectangle(&rrect(rect.inset(0.5, 0.5), radius), &bd, 1.0, None);
        }
    }

    unsafe fn draw_card(&self, rt: &ID2D1DCRenderTarget, rect: RectF, th: &Theme) {
        if let Ok(bg) = brush(rt, th.card_bg) {
            rt.FillRoundedRectangle(&rrect(rect, 11.0), &bg);
        }
        if let Ok(border) = brush(rt, th.card_border) {
            rt.DrawRoundedRectangle(&rrect(rect.inset(0.5, 0.5), 11.0), &border, 1.0, None);
        }
    }

    unsafe fn draw_divider(
        &self,
        rt: &ID2D1DCRenderTarget,
        th: &Theme,
        x0: f32,
        x1: f32,
        y: f32,
    ) {
        if let Ok(div) = brush(rt, th.divider) {
            rt.DrawLine(
                Vector2 { X: x0, Y: y },
                Vector2 { X: x1, Y: y },
                &div,
                1.0,
                None,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_group_header(
        &self,
        rt: &ID2D1DCRenderTarget,
        th: &Theme,
        icon: GroupIcon,
        ix: f32,
        iy: f32,
        title_rect: RectF,
        title: &str,
    ) {
        if let Ok(b) = brush(rt, th.accent_text) {
            match icon {
                GroupIcon::Sliders => {
                    rt.DrawLine(
                        Vector2 { X: ix - 5.8, Y: iy - 3.0 },
                        Vector2 { X: ix + 5.8, Y: iy - 3.0 },
                        &b,
                        1.5,
                        Some(&self.round_stroke),
                    );
                    rt.DrawLine(
                        Vector2 { X: ix - 5.8, Y: iy + 3.0 },
                        Vector2 { X: ix + 5.8, Y: iy + 3.0 },
                        &b,
                        1.5,
                        Some(&self.round_stroke),
                    );
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: ix - 2.0, Y: iy - 3.0 },
                            radiusX: 2.2,
                            radiusY: 2.2,
                        },
                        &b,
                    );
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: ix + 2.4, Y: iy + 3.0 },
                            radiusX: 2.2,
                            radiusY: 2.2,
                        },
                        &b,
                    );
                }
                GroupIcon::Appearance => {
                    // Contrast half-filled theme circle
                    let r = 5.4f32;
                    rt.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: ix, Y: iy },
                            radiusX: r,
                            radiusY: r,
                        },
                        &b,
                        1.45,
                        None,
                    );
                    if let Ok(geo) = self.d2d.CreatePathGeometry() {
                        if let Ok(sink) = geo.Open() {
                            let steps = 16;
                            sink.BeginFigure(
                                Vector2 { X: ix, Y: iy - r },
                                D2D1_FIGURE_BEGIN_FILLED,
                            );
                            for i in 1..=steps {
                                let a = (-90.0f32 + 180.0 * (i as f32 / steps as f32)).to_radians();
                                sink.AddLine(Vector2 {
                                    X: ix + r * a.cos(),
                                    Y: iy + r * a.sin(),
                                });
                            }
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                            if sink.Close().is_ok() {
                                rt.FillGeometry(&geo, &b, None);
                            }
                        }
                    }
                }
                GroupIcon::Refresh => {
                    self.draw_refresh_glyph(rt, &b, ix, iy, 5.4, 1.45);
                }
                GroupIcon::Runtime => {
                    let box_r = RectF::xywh(ix - 4.2, iy - 4.2, 8.4, 8.4);
                    rt.DrawRoundedRectangle(&rrect(box_r, 1.8), &b, 1.45, None);
                    for d in [-1.8f32, 1.8] {
                        rt.DrawLine(
                            Vector2 { X: ix + d, Y: iy - 6.6 },
                            Vector2 { X: ix + d, Y: iy - 4.5 },
                            &b,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + d, Y: iy + 4.5 },
                            Vector2 { X: ix + d, Y: iy + 6.6 },
                            &b,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 6.6, Y: iy + d },
                            Vector2 { X: ix - 4.5, Y: iy + d },
                            &b,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + 4.5, Y: iy + d },
                            Vector2 { X: ix + 6.6, Y: iy + d },
                            &b,
                            1.3,
                            Some(&self.round_stroke),
                        );
                    }
                }
                GroupIcon::Repo => {
                    let r = 1.9f32;
                    rt.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: ix - 3.0, Y: iy - 4.0 },
                            radiusX: r,
                            radiusY: r,
                        },
                        &b,
                        1.4,
                        None,
                    );
                    rt.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: ix - 3.0, Y: iy + 4.0 },
                            radiusX: r,
                            radiusY: r,
                        },
                        &b,
                        1.4,
                        None,
                    );
                    rt.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: ix + 3.2, Y: iy - 1.0 },
                            radiusX: r,
                            radiusY: r,
                        },
                        &b,
                        1.4,
                        None,
                    );
                    rt.DrawLine(
                        Vector2 { X: ix - 3.0, Y: iy - 1.9 },
                        Vector2 { X: ix - 3.0, Y: iy + 1.9 },
                        &b,
                        1.4,
                        Some(&self.round_stroke),
                    );
                    rt.DrawLine(
                        Vector2 { X: ix - 1.5, Y: iy + 2.6 },
                        Vector2 { X: ix + 2.0, Y: iy + 0.5 },
                        &b,
                        1.4,
                        Some(&self.round_stroke),
                    );
                }
            }
        }
        self.draw_text(rt, title, &self.font_group_title, title_rect, th.text_primary);
    }

    /// Draws an exact circular arc mathematically centered at `(cx, cy)` so
    /// vector icons never drift vertically off their text baseline.
    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_centered_arc(
        &self,
        rt: &ID2D1DCRenderTarget,
        b: &ID2D1SolidColorBrush,
        cx: f32,
        cy: f32,
        r: f32,
        start_deg: f32,
        sweep_deg: f32,
        stroke_w: f32,
    ) {
        let Ok(geo) = self.d2d.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = geo.Open() else {
            return;
        };
        let steps = 20;
        let a0 = start_deg.to_radians();
        sink.BeginFigure(
            Vector2 {
                X: cx + r * a0.cos(),
                Y: cy + r * a0.sin(),
            },
            D2D1_FIGURE_BEGIN_HOLLOW,
        );
        for i in 1..=steps {
            let deg = start_deg + sweep_deg * (i as f32 / steps as f32);
            let rad = deg.to_radians();
            sink.AddLine(Vector2 {
                X: cx + r * rad.cos(),
                Y: cy + r * rad.sin(),
            });
        }
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        if sink.Close().is_ok() {
            rt.DrawGeometry(&geo, b, stroke_w, Some(&self.round_stroke));
        }
    }

    unsafe fn draw_refresh_glyph(
        &self,
        rt: &ID2D1DCRenderTarget,
        b: &ID2D1SolidColorBrush,
        cx: f32,
        cy: f32,
        r: f32,
        stroke_w: f32,
    ) {
        // Two symmetric 135-degree arcs strictly centered on (cx, cy)
        self.draw_centered_arc(rt, b, cx, cy, r, -155.0, 130.0, stroke_w);
        self.draw_centered_arc(rt, b, cx, cy, r, 25.0, 130.0, stroke_w);
        // Top-right arrowhead at -25 deg
        let a1 = (-25.0f32).to_radians();
        let x1 = cx + r * a1.cos();
        let y1 = cy + r * a1.sin();
        rt.DrawLine(
            Vector2 { X: x1, Y: y1 },
            Vector2 { X: x1 - 2.6, Y: y1 - 0.3 },
            b,
            stroke_w,
            Some(&self.round_stroke),
        );
        rt.DrawLine(
            Vector2 { X: x1, Y: y1 },
            Vector2 { X: x1 - 0.3, Y: y1 - 2.6 },
            b,
            stroke_w,
            Some(&self.round_stroke),
        );
        // Bottom-left arrowhead at 155 deg
        let a2 = (155.0f32).to_radians();
        let x2 = cx + r * a2.cos();
        let y2 = cy + r * a2.sin();
        rt.DrawLine(
            Vector2 { X: x2, Y: y2 },
            Vector2 { X: x2 + 2.6, Y: y2 + 0.3 },
            b,
            stroke_w,
            Some(&self.round_stroke),
        );
        rt.DrawLine(
            Vector2 { X: x2, Y: y2 },
            Vector2 { X: x2 + 0.3, Y: y2 + 2.6 },
            b,
            stroke_w,
            Some(&self.round_stroke),
        );
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_button(
        &self,
        rt: &ID2D1DCRenderTarget,
        st: &RenderState<'_>,
        id: ControlId,
        rect: RectF,
        label: &str,
        icon: Option<ButtonIcon>,
        primary: bool,
        compact: bool,
        enabled: bool,
    ) {
        let th = &st.theme;
        let hovered = enabled && st.hovered == Some(id);
        let pressed = enabled && st.pressed == Some(id);
        let alpha = if !enabled {
            0.42
        } else if pressed {
            0.78
        } else {
            1.0
        };

        let fill = if primary {
            let base = if hovered {
                th.btn_primary_hover_bg
            } else {
                th.btn_primary_bg
            };
            D2D1_COLOR_F { a: base.a * alpha, ..base }
        } else {
            let base = if hovered { th.btn_hover_bg } else { th.btn_bg };
            D2D1_COLOR_F { a: base.a * alpha, ..base }
        };
        let border = if primary {
            D2D1_COLOR_F {
                a: th.btn_primary_border.a * alpha,
                ..th.btn_primary_border
            }
        } else if hovered {
            D2D1_COLOR_F {
                a: th.btn_hover_border.a * alpha,
                ..th.btn_hover_border
            }
        } else {
            D2D1_COLOR_F {
                a: th.btn_border.a * alpha,
                ..th.btn_border
            }
        };
        let text_col = if primary {
            D2D1_COLOR_F {
                a: th.btn_primary_text.a * alpha,
                ..th.btn_primary_text
            }
        } else if hovered {
            D2D1_COLOR_F {
                a: th.text_primary.a * alpha,
                ..th.text_primary
            }
        } else {
            D2D1_COLOR_F {
                a: th.btn_text.a * alpha,
                ..th.btn_text
            }
        };

        let radius = if compact { 7.0 } else { 8.0 };
        if let Ok(fb) = brush(rt, fill) {
            rt.FillRoundedRectangle(&rrect(rect, radius), &fb);
        }
        if let Ok(bb) = brush(rt, border) {
            rt.DrawRoundedRectangle(&rrect(rect.inset(0.5, 0.5), radius), &bb, 1.0, None);
        }

        let char_px = if compact { 12.0 } else { 12.8 };
        let text_w: f32 = label
            .chars()
            .map(|c| if c.is_ascii() { char_px * 0.56 } else { char_px })
            .sum();
        let icon_span = if icon.is_some() { 17.0 } else { 0.0 };
        let total_w = (icon_span + text_w).min(rect.width() - 10.0);
        let start_x = rect.left + (rect.width() - total_w) * 0.5;
        let cy = (rect.top + rect.bottom) * 0.5;

        if let Some(ic) = icon {
            let ix = start_x + 5.5;
            if let Ok(ib) = brush(rt, text_col) {
                match ic {
                    ButtonIcon::Refresh => {
                        self.draw_refresh_glyph(rt, &ib, ix, cy, 4.5, 1.35);
                    }
                    ButtonIcon::Reset => {
                        // Strictly centered counterclockwise reset arrow around (ix, cy)
                        let r = 4.5f32;
                        self.draw_centered_arc(rt, &ib, ix, cy, r, -135.0, 275.0, 1.35);
                        let tip_rad = (-135.0f32).to_radians();
                        let tx = ix + r * tip_rad.cos();
                        let ty = cy + r * tip_rad.sin();
                        rt.DrawLine(
                            Vector2 { X: tx, Y: ty },
                            Vector2 { X: tx + 2.8, Y: ty - 0.3 },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: tx, Y: ty },
                            Vector2 { X: tx + 0.3, Y: ty + 2.8 },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                    }
                    ButtonIcon::External => {
                        let box_r = RectF::xywh(ix - 4.2, cy - 3.2, 7.0, 7.0);
                        rt.DrawRoundedRectangle(&rrect(box_r, 1.4), &ib, 1.3, None);
                        rt.DrawLine(
                            Vector2 { X: ix - 0.4, Y: cy + 0.4 },
                            Vector2 { X: ix + 4.4, Y: cy - 4.4 },
                            &ib,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + 1.4, Y: cy - 4.4 },
                            Vector2 { X: ix + 4.4, Y: cy - 4.4 },
                            &ib,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + 4.4, Y: cy - 1.4 },
                            Vector2 { X: ix + 4.4, Y: cy - 4.4 },
                            &ib,
                            1.3,
                            Some(&self.round_stroke),
                        );
                    }
                    ButtonIcon::Exit => {
                        rt.DrawLine(
                            Vector2 { X: ix - 0.8, Y: cy - 4.2 },
                            Vector2 { X: ix - 4.2, Y: cy - 4.2 },
                            &ib,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 4.2, Y: cy - 4.2 },
                            Vector2 { X: ix - 4.2, Y: cy + 4.2 },
                            &ib,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 4.2, Y: cy + 4.2 },
                            Vector2 { X: ix - 0.8, Y: cy + 4.2 },
                            &ib,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 0.8, Y: cy },
                            Vector2 { X: ix + 4.4, Y: cy },
                            &ib,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + 2.2, Y: cy - 2.2 },
                            Vector2 { X: ix + 4.4, Y: cy },
                            &ib,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + 2.2, Y: cy + 2.2 },
                            Vector2 { X: ix + 4.4, Y: cy },
                            &ib,
                            1.3,
                            Some(&self.round_stroke),
                        );
                    }
                    ButtonIcon::Download => {
                        rt.DrawLine(
                            Vector2 { X: ix, Y: cy - 4.4 },
                            Vector2 { X: ix, Y: cy + 1.6 },
                            &ib,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 2.6, Y: cy - 0.8 },
                            Vector2 { X: ix, Y: cy + 1.8 },
                            &ib,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + 2.6, Y: cy - 0.8 },
                            Vector2 { X: ix, Y: cy + 1.8 },
                            &ib,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 4.2, Y: cy + 4.2 },
                            Vector2 { X: ix + 4.2, Y: cy + 4.2 },
                            &ib,
                            1.3,
                            Some(&self.round_stroke),
                        );
                    }
                }
            }
        }

        let label_rect = RectF::new(start_x + icon_span, rect.top, rect.right - 4.0, rect.bottom);
        self.draw_text(
            rt,
            label,
            if compact { &self.font_btn_small } else { &self.font_btn },
            label_rect,
            text_col,
        );
        if enabled && st.focused == Some(id) {
            self.draw_focus_ring(rt, rect, radius, th);
        }
    }

    unsafe fn draw_switch(
        &self,
        rt: &ID2D1DCRenderTarget,
        st: &RenderState<'_>,
        id: ControlId,
        rect: RectF,
        anim_t: f32,
        enabled: bool,
    ) {
        let th = &st.theme;
        let t = anim_t.clamp(0.0, 1.0);
        let hovered = enabled && st.hovered == Some(id);
        let alpha = if !enabled {
            0.45
        } else if hovered {
            0.94
        } else {
            1.0
        };

        let on_col = if hovered { th.accent_hover } else { th.accent };
        let track_col = lerp_color(th.switch_off, on_col, t);
        let track_col = D2D1_COLOR_F {
            a: track_col.a * alpha,
            ..track_col
        };
        let radius = rect.height() * 0.5;
        if let Ok(tb) = brush(rt, track_col) {
            rt.FillRoundedRectangle(&rrect(rect, radius), &tb);
        }
        if t < 0.8 {
            let bd_col = D2D1_COLOR_F {
                a: th.switch_off_border.a * (1.0 - t) * alpha,
                ..th.switch_off_border
            };
            if let Ok(bd) = brush(rt, bd_col) {
                rt.DrawRoundedRectangle(&rrect(rect.inset(0.5, 0.5), radius), &bd, 1.0, None);
            }
        }

        let knob_r = if hovered { 9.2 } else { 8.8 };
        let x_left = rect.left + radius;
        let x_right = rect.right - radius;
        let cx = x_left + (x_right - x_left) * t;
        let cy = rect.top + radius;

        if let Ok(sh) = brush(rt, D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.16 * alpha }) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy + 0.8 },
                    radiusX: knob_r,
                    radiusY: knob_r,
                },
                &sh,
            );
        }
        if let Ok(kb) = brush(rt, D2D1_COLOR_F { a: alpha, ..th.switch_knob }) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: knob_r,
                    radiusY: knob_r,
                },
                &kb,
            );
        }
        if enabled && st.focused == Some(id) {
            self.draw_focus_ring(rt, rect, radius, th);
        }
    }

    unsafe fn draw_slider(
        &self,
        rt: &ID2D1DCRenderTarget,
        st: &RenderState<'_>,
        id: ControlId,
        track: RectF,
        value: i32,
        enabled: bool,
    ) {
        let th = &st.theme;
        let alpha = if enabled { 1.0 } else { 0.42 };
        let frac = Layout::slider_fraction(id, value);
        let cy = (track.top + track.bottom) * 0.5;
        let thumb_x = track.left + track.width() * frac;

        if let Ok(bg) = brush(rt, D2D1_COLOR_F { a: th.slider_track.a * alpha, ..th.slider_track }) {
            rt.FillRoundedRectangle(&rrect(track, 2.0), &bg);
        }
        let active = RectF::new(track.left, track.top, thumb_x.max(track.left + 4.0), track.bottom);
        if let Ok(ab) = brush(rt, D2D1_COLOR_F { a: th.accent.a * alpha, ..th.accent }) {
            rt.FillRoundedRectangle(&rrect(active, 2.0), &ab);
        }

        let active_interact = enabled && (st.hovered == Some(id) || st.dragging_slider == Some(id));
        if active_interact {
            if let Ok(halo) = brush(rt, D2D1_COLOR_F { a: 0.18, ..th.accent }) {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: thumb_x, Y: cy },
                        radiusX: 12.5,
                        radiusY: 12.5,
                    },
                    &halo,
                );
            }
        }

        let outer_r = if st.dragging_slider == Some(id) {
            8.8
        } else if active_interact {
            8.4
        } else {
            7.8
        };
        if let Ok(tbg) = brush(rt, D2D1_COLOR_F { a: alpha, ..th.slider_thumb_bg }) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: thumb_x, Y: cy },
                    radiusX: outer_r,
                    radiusY: outer_r,
                },
                &tbg,
            );
        }
        if let Ok(tb) = brush(rt, D2D1_COLOR_F { a: alpha, ..th.slider_thumb_border }) {
            rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: thumb_x, Y: cy },
                    radiusX: outer_r,
                    radiusY: outer_r,
                },
                &tb,
                1.8,
                None,
            );
        }

        if enabled && st.focused == Some(id) {
            let focus_box = RectF::new(track.left - 8.0, cy - 13.0, track.right + 8.0, cy + 13.0);
            self.draw_focus_ring(rt, focus_box, 8.0, th);
        }
    }

    unsafe fn draw_focus_ring(
        &self,
        rt: &ID2D1DCRenderTarget,
        rect: RectF,
        radius: f32,
        th: &Theme,
    ) {
        if let Ok(b) = brush(rt, th.focus_ring) {
            let expanded = RectF::new(
                rect.left - 2.0,
                rect.top - 2.0,
                rect.right + 2.0,
                rect.bottom + 2.0,
            );
            rt.DrawRoundedRectangle(&rrect(expanded, radius + 2.0), &b, 1.5, None);
        }
    }

    unsafe fn draw_text(
        &self,
        rt: &ID2D1DCRenderTarget,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: RectF,
        color: D2D1_COLOR_F,
    ) {
        if text.is_empty() || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let Ok(b) = brush(rt, color) else {
            return;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        rt.DrawText(
            &wide,
            fmt,
            &d2d_rect(rect),
            &b,
            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

unsafe fn brush(rt: &ID2D1DCRenderTarget, color: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
    rt.CreateSolidColorBrush(&color, None)
}

unsafe fn make_linear_gradient(
    rt: &ID2D1DCRenderTarget,
    start: Vector2,
    end: Vector2,
    stops: &[D2D1_GRADIENT_STOP],
) -> Result<ID2D1LinearGradientBrush> {
    let collection = rt.CreateGradientStopCollection(stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: start,
        endPoint: end,
    };
    rt.CreateLinearGradientBrush(&props, None, &collection)
}

fn d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn rrect(r: RectF, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: d2d_rect(r),
        radiusX: radius,
        radiusY: radius,
    }
}

fn lerp_color(a: D2D1_COLOR_F, b: D2D1_COLOR_F, t: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}
