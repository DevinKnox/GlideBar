//! Software-rasterized Direct2D (`ID2D1DCRenderTarget`) + DirectWrite renderer
//! with an offscreen GDI DIBSection backbuffer for flicker-free presentation.
//!
//! Using `D2D1_RENDER_TARGET_TYPE_SOFTWARE` with `CreateDCRenderTarget` avoids
//! initializing D3D11/DXGI and pulling vendor GPU user-mode drivers into the
//! settings process, keeping memory low while preserving full Direct2D
//! anti-aliasing, ClearType text quality, PerMonitorV2 DPI sharpness, and
//! animations. All rendering resources can be dropped completely when hidden
//! to the system tray and recreated on demand.

use crate::ui::layout::{ControlId, Layout, Page, RectF, StatusTone};
use crate::ui::theme::Theme;
use glidebar_core::distribution::{CURRENT_VERSION, REPOSITORY};
use glidebar_core::icon;
use glidebar_core::motion::{Motion, Sample};
use glidebar_core::preferences::Preferences;
use std::ffi::c_void;
use std::ptr;
use windows::core::{w, Result};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
    D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_LINE_JOIN_ROUND, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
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
    pub has_update_badge: bool,
    pub enabled_interactive: bool,
    pub motion_locked: bool,
    pub check_enabled: bool,
    pub runtime_check_enabled: bool,
    pub runtime_install_enabled: bool,
    pub window_disabled: bool,
    pub hovered: Option<ControlId>,
    pub pressed: Option<ControlId>,
    pub focused: Option<ControlId>,
    pub dragging_slider: Option<ControlId>,
    pub anim_enabled: f32,
    pub anim_fullscreen: f32,
    pub anim_automatic: f32,
    pub pulse_phase: f32,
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
    _dwrite: IDWriteFactory,
    target: Option<ID2D1DCRenderTarget>,
    backbuffer: Option<BackBuffer>,
    brand_bitmap: Option<ID2D1Bitmap>,
    round_stroke: ID2D1StrokeStyle,

    // Cached typography formats
    font_brand: IDWriteTextFormat,
    font_brand_sub: IDWriteTextFormat,
    font_nav: IDWriteTextFormat,
    font_nav_active: IDWriteTextFormat,
    font_title: IDWriteTextFormat,
    font_section: IDWriteTextFormat,
    font_card_title: IDWriteTextFormat,
    font_body: IDWriteTextFormat,
    font_note: IDWriteTextFormat,
    font_note_center: IDWriteTextFormat,
    font_caption: IDWriteTextFormat,
    font_btn: IDWriteTextFormat,
    font_btn_small: IDWriteTextFormat,
    font_reading: IDWriteTextFormat,
    font_version_hero: IDWriteTextFormat,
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
            18.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_brand_sub = make_fmt(
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_nav = make_fmt(
            14.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_nav_active = make_fmt(
            14.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_title = make_fmt(
            24.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_section = make_fmt(
            15.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_card_title = make_fmt(
            14.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_body = make_fmt(
            13.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_note = make_fmt(
            12.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            true,
        )?;
        let font_note_center = make_fmt(
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_caption = make_fmt(
            11.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_btn = make_fmt(
            13.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_btn_small = make_fmt(
            12.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_reading = make_fmt(
            12.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_version_hero = make_fmt(
            17.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;

        Ok(Self {
            d2d,
            _dwrite: dwrite,
            target: None,
            backbuffer: None,
            brand_bitmap: None,
            round_stroke,
            font_brand,
            font_brand_sub,
            font_nav,
            font_nav_active,
            font_title,
            font_section,
            font_card_title,
            font_body,
            font_note,
            font_note_center,
            font_caption,
            font_btn,
            font_btn_small,
            font_reading,
            font_version_hero,
        })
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

        // Upload high-DPI procedural GlideBar icon bitmap (128x128 premultiplied BGRA).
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

            self.draw_sidebar(&rt, state);
            self.draw_viewport(&rt, state);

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

    unsafe fn draw_sidebar(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;

        if let Ok(bg) = brush(rt, th.sidebar) {
            rt.FillRectangle(&d2d_rect(lay.sidebar_rect), &bg);
        }
        if let Ok(div) = brush(rt, th.divider) {
            rt.DrawLine(
                Vector2 {
                    X: lay.sidebar_rect.right - 0.5,
                    Y: 0.0,
                },
                Vector2 {
                    X: lay.sidebar_rect.right - 0.5,
                    Y: lay.height,
                },
                &div,
                1.0,
                None,
            );
        }

        // Brand emblem + title
        if let Some(bmp) = self.brand_bitmap.as_ref() {
            rt.DrawBitmap(
                bmp,
                Some(&d2d_rect(lay.brand_icon_rect)),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        self.draw_text(rt, "GlideBar", &self.font_brand, lay.brand_title_rect, th.text_primary);
        self.draw_text(rt, "任务栏滑动", &self.font_brand_sub, lay.brand_sub_rect, th.text_muted);

        // Navigation items
        self.draw_nav_tab(
            rt,
            st,
            ControlId::MotionTab,
            lay.motion_tab_rect,
            "任务栏",
            lay.page == Page::Motion,
            false,
            true,
        );
        self.draw_nav_tab(
            rt,
            st,
            ControlId::UpdatesTab,
            lay.updates_tab_rect,
            "应用更新",
            lay.page == Page::Updates,
            st.has_update_badge,
            false,
        );

        // Footer version + Exit button
        let ver_text = format!("v{CURRENT_VERSION}");
        self.draw_text(
            rt,
            &ver_text,
            &self.font_note_center,
            lay.version_rect,
            th.text_muted,
        );
        self.draw_button(
            rt,
            st,
            ControlId::Exit,
            lay.exit_btn_rect,
            "退出 GlideBar",
            false,
            false,
            true,
        );
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_nav_tab(
        &self,
        rt: &ID2D1DCRenderTarget,
        st: &RenderState<'_>,
        id: ControlId,
        rect: RectF,
        label: &str,
        selected: bool,
        badge: bool,
        is_motion_icon: bool,
    ) {
        let th = &st.theme;
        let hovered = st.hovered == Some(id);
        let bg = if selected {
            Some(th.nav_active)
        } else if hovered {
            Some(th.nav_hover)
        } else {
            None
        };
        if let Some(col) = bg {
            if let Ok(b) = brush(rt, col) {
                rt.FillRoundedRectangle(&rrect(rect, 9.0), &b);
            }
        }
        // Windows 11 Fluent left pill accent bar on active tab
        if selected {
            if let Ok(accent) = brush(rt, th.accent) {
                let pill = RectF::xywh(rect.left + 3.0, rect.top + 10.0, 3.2, rect.height() - 20.0);
                rt.FillRoundedRectangle(&rrect(pill, 1.6), &accent);
            }
        }

        let fg = if selected { th.accent } else { th.text_secondary };
        let ix = rect.left + 24.0;
        let iy = rect.top + rect.height() * 0.5;
        if let Ok(icon_brush) = brush(rt, fg) {
            if is_motion_icon {
                // Minimal vector dock + upward glide glyph
                let bar = RectF::xywh(ix - 7.5, iy + 2.5, 15.0, 3.6);
                rt.FillRoundedRectangle(&rrect(bar, 1.8), &icon_brush);
                rt.DrawLine(
                    Vector2 { X: ix - 5.0, Y: iy - 0.5 },
                    Vector2 { X: ix, Y: iy - 5.2 },
                    &icon_brush,
                    1.8,
                    Some(&self.round_stroke),
                );
                rt.DrawLine(
                    Vector2 { X: ix, Y: iy - 5.2 },
                    Vector2 { X: ix + 5.0, Y: iy - 0.5 },
                    &icon_brush,
                    1.8,
                    Some(&self.round_stroke),
                );
            } else {
                // Minimal vector refresh/update emblem
                rt.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: ix, Y: iy },
                        radiusX: 6.2,
                        radiusY: 6.2,
                    },
                    &icon_brush,
                    1.7,
                    None,
                );
                // Small downward download chevron inside
                rt.DrawLine(
                    Vector2 { X: ix, Y: iy - 3.0 },
                    Vector2 { X: ix, Y: iy + 2.5 },
                    &icon_brush,
                    1.6,
                    Some(&self.round_stroke),
                );
                rt.DrawLine(
                    Vector2 { X: ix - 2.6, Y: iy + 0.3 },
                    Vector2 { X: ix, Y: iy + 2.8 },
                    &icon_brush,
                    1.6,
                    Some(&self.round_stroke),
                );
                rt.DrawLine(
                    Vector2 { X: ix + 2.6, Y: iy + 0.3 },
                    Vector2 { X: ix, Y: iy + 2.8 },
                    &icon_brush,
                    1.6,
                    Some(&self.round_stroke),
                );
            }
        }

        let text_rect = RectF::new(rect.left + 42.0, rect.top, rect.right - 14.0, rect.bottom);
        self.draw_text(
            rt,
            label,
            if selected { &self.font_nav_active } else { &self.font_nav },
            text_rect,
            if selected { th.accent } else { th.text_primary },
        );

        if badge {
            if let Ok(dot) = brush(rt, th.status_active) {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: rect.right - 14.0,
                            Y: rect.top + rect.height() * 0.5,
                        },
                        radiusX: 3.8,
                        radiusY: 3.8,
                    },
                    &dot,
                );
            }
        }

        if st.focused == Some(id) {
            self.draw_focus_ring(rt, rect, 9.0, th);
        }
    }

    unsafe fn draw_viewport(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let lay = st.layout;
        rt.PushAxisAlignedClip(&d2d_rect(lay.viewport_rect), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        match lay.page {
            Page::Motion => self.draw_motion_page(rt, st),
            Page::Updates => self.draw_updates_page(rt, st),
        }

        // Subtle scrollbar thumb when window is shorter than content
        if lay.max_scroll > 0.5 {
            let track_h = (lay.height - 24.0).max(40.0);
            let thumb_h = ((lay.height / lay.content_height) * track_h).clamp(28.0, track_h);
            let frac = (lay.scroll_y / lay.max_scroll).clamp(0.0, 1.0);
            let thumb_y = 12.0 + frac * (track_h - thumb_h);
            let bar_rect = RectF::xywh(lay.width - 8.0, thumb_y, 4.0, thumb_h);
            if let Ok(b) = brush(
                rt,
                D2D1_COLOR_F {
                    r: st.theme.text_muted.r,
                    g: st.theme.text_muted.g,
                    b: st.theme.text_muted.b,
                    a: 0.35,
                },
            ) {
                rt.FillRoundedRectangle(&rrect(bar_rect, 2.0), &b);
            }
        }

        rt.PopAxisAlignedClip();
    }

    unsafe fn draw_motion_page(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;

        self.draw_text(rt, "任务栏", &self.font_title, lay.page_title_rect, th.text_primary);

        // 1. Hero Enable Card
        self.draw_card(rt, lay.hero_card_rect, th, st.status_tone == StatusTone::Active);
        let (dx, dy) = lay.status_dot_center;
        let dot_color = match st.status_tone {
            StatusTone::Active => th.status_active,
            StatusTone::Busy => th.status_warn,
            StatusTone::Error => th.status_error,
            StatusTone::Idle => th.status_idle,
        };
        if matches!(st.status_tone, StatusTone::Active | StatusTone::Busy) {
            let pulse = st.pulse_phase.sin() * 0.5 + 0.5;
            let glow_r = 7.5 + pulse * 3.2;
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
                    radiusX: 4.5,
                    radiusY: 4.5,
                },
                &dot_b,
            );
        }
        self.draw_text(
            rt,
            st.status_title,
            &self.font_card_title,
            lay.status_text_rect,
            th.text_primary,
        );
        self.draw_text(rt, st.status_hint, &self.font_note, lay.hint_text_rect, th.text_secondary);
        self.draw_switch(
            rt,
            st,
            ControlId::Enabled,
            lay.enabled_switch_rect,
            st.anim_enabled,
            st.enabled_interactive,
        );

        // Subtle progress bar along the bottom edge of the hero card while starting/stopping
        if st.status_tone == StatusTone::Busy {
            let bar_track = RectF::new(
                lay.hero_card_rect.left + 14.0,
                lay.hero_card_rect.bottom - 4.5,
                lay.hero_card_rect.right - 14.0,
                lay.hero_card_rect.bottom - 2.0,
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
                RectF::new(
                    bar_track.left,
                    bar_track.top,
                    bar_track.left + total_w * frac,
                    bar_track.bottom,
                )
            } else {
                // Smooth ping-pong shimmer bar when percentage is indeterminate
                let seg_w = total_w * 0.28;
                let t = (st.pulse_phase * 0.5).sin() * 0.5 + 0.5;
                let left = bar_track.left + (total_w - seg_w) * t;
                RectF::new(left, bar_track.top, left + seg_w, bar_track.bottom)
            };
            if let Ok(fb) = brush(rt, th.status_warn) {
                rt.FillRoundedRectangle(&rrect(fill_rect, 1.25), &fb);
            }
        }

        // 2. Live Motion Curve & Edge Trigger Preview Card
        self.draw_motion_preview_card(rt, st);

        // 3. Section header + Reset button
        self.draw_text(
            rt,
            "触发与动画",
            &self.font_section,
            lay.section_title_rect,
            th.text_primary,
        );
        self.draw_button(
            rt,
            st,
            ControlId::Reset,
            lay.reset_btn_rect,
            "恢复默认",
            false,
            true,
            !st.motion_locked,
        );

        // 4. Sliders card
        self.draw_card(rt, lay.sliders_card_rect, th, false);
        for (i, row) in lay.slider_rows.iter().enumerate() {
            let Some(sid) = row.id else { continue };
            let Some(spec) = sid.slider_spec() else { continue };
            let val = sid.slider_value(st.prefs).unwrap_or(spec.min);

            if i > 0 {
                if let Ok(div) = brush(rt, th.divider) {
                    rt.DrawLine(
                        Vector2 {
                            X: row.row_rect.left,
                            Y: row.row_rect.top,
                        },
                        Vector2 {
                            X: row.row_rect.right,
                            Y: row.row_rect.top,
                        },
                        &div,
                        1.0,
                        None,
                    );
                }
            }

            let label_col = if st.motion_locked {
                th.text_muted
            } else {
                th.text_primary
            };
            self.draw_text(rt, spec.label, &self.font_body, row.label_rect, label_col);

            self.draw_slider(rt, st, sid, row.track_line_rect, val, !st.motion_locked);

            // Tabular reading badge
            let badge_bg = if st.motion_locked {
                D2D1_COLOR_F {
                    a: th.badge_bg.a * 0.5,
                    ..th.badge_bg
                }
            } else {
                th.badge_bg
            };
            if let Ok(bb) = brush(rt, badge_bg) {
                rt.FillRoundedRectangle(&rrect(row.reading_rect, 7.0), &bb);
            }
            let reading = format!("{val} {}", spec.unit);
            let reading_col = if st.motion_locked {
                th.text_muted
            } else {
                th.badge_text
            };
            self.draw_text(rt, &reading, &self.font_reading, row.reading_rect, reading_col);
        }

        // 5. Fullscreen option card
        self.draw_card(rt, lay.fullscreen_card_rect, th, false);
        self.draw_text(
            rt,
            "允许在全屏窗口上方显示",
            &self.font_card_title,
            lay.fullscreen_title_rect,
            if st.motion_locked { th.text_muted } else { th.text_primary },
        );
        self.draw_text(
            rt,
            "适用于无边框全屏窗口。展开时保持应用高度不变。",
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

        // 6. Save state footer note
        self.draw_text(rt, st.save_state, &self.font_note, lay.save_state_rect, th.text_muted);
    }

    unsafe fn draw_motion_preview_card(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let card = st.layout.preview_card_rect;
        self.draw_card(rt, card, th, false);

        let inner = card.inset(14.0, 10.0);
        let split_x = inner.left + inner.width() * 0.74;
        let graph = RectF::new(inner.left, inner.top, split_x - 10.0, inner.bottom - 16.0);
        let edge_box = RectF::new(split_x + 4.0, inner.top, inner.right, inner.bottom);

        // Subtle recessed graph canvas
        if let Ok(bg) = brush(rt, th.curve_bg) {
            rt.FillRoundedRectangle(&rrect(graph, 8.0), &bg);
        }
        if let Ok(grid) = brush(rt, th.curve_grid) {
            let mid_y = graph.top + graph.height() * 0.5;
            rt.DrawLine(
                Vector2 { X: graph.left + 8.0, Y: mid_y },
                Vector2 { X: graph.right - 8.0, Y: mid_y },
                &grid,
                1.0,
                None,
            );
        }

        // Compute real mathematical trajectory: Show -> Hold(80ms) + Leave -> Hide
        let show_ms = st.prefs.show as f64;
        let leave_ms = st.prefs.leave as f64;
        let hide_ms = st.prefs.hide as f64;
        let hold_ms = 70.0;
        let total_ms = (show_ms + hold_ms + leave_ms + hide_ms).max(1.0);

        let gx0 = graph.left + 10.0;
        let gx1 = graph.right - 10.0;
        let gw = (gx1 - gx0).max(20.0);
        let gy_bot = graph.bottom - 6.0;
        let gy_top = graph.top + 7.0;
        let gh = (gy_bot - gy_top).max(12.0);

        let map_x = |t_ms: f64| gx0 + ((t_ms / total_ms) as f32) * gw;
        let map_y = |pos: f64| gy_top + (pos as f32) * gh; // pos 0 = top (shown), pos 1 = bottom (hidden)

        let show_motion = Motion::to(Sample { position: 1.0, velocity: 0.0 }, 0.0, show_ms);
        let hide_motion = Motion::to(Sample { position: 0.0, velocity: 0.0 }, 1.0, hide_ms);

        // Highlight leave-wait window strip
        if leave_ms > 0.0 {
            let lx0 = map_x(show_ms + hold_ms);
            let lx1 = map_x(show_ms + hold_ms + leave_ms);
            if let Ok(lb) = brush(rt, th.curve_leave_fill) {
                rt.FillRectangle(&d2d_rect(RectF::new(lx0, gy_top, lx1, gy_bot)), &lb);
            }
        }

        // Build filled area geometry under full curve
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

        // Stroke show segment (vibrant accent)
        self.stroke_motion_segment(
            rt,
            &show_motion,
            0.0,
            show_ms,
            &map_x,
            &map_y,
            th.accent,
        );
        // Stroke plateau (hold + leave)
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
        // Stroke hide segment (indigo)
        self.stroke_motion_segment(
            rt,
            &hide_motion,
            show_ms + hold_ms + leave_ms,
            hide_ms,
            &map_x,
            &map_y,
            th.curve_hide_stroke,
        );

        // Micro summary under graph
        let cap_rect = RectF::new(inner.left + 2.0, graph.bottom + 2.0, graph.right, inner.bottom);
        let summary = format!(
            "实时曲线 · 展开 {}ms · 等待 {}ms · 收起 {}ms",
            st.prefs.show, st.prefs.leave, st.prefs.hide
        );
        self.draw_text(rt, &summary, &self.font_caption, cap_rect, th.text_muted);

        // Right edge-trigger mini screen schematic
        if let Ok(bg) = brush(rt, th.curve_bg) {
            rt.FillRoundedRectangle(&rrect(edge_box, 8.0), &bg);
        }
        if let Ok(border) = brush(rt, th.curve_grid) {
            rt.DrawRoundedRectangle(&rrect(edge_box, 8.0), &border, 1.0, None);
        }
        let edge_frac = (st.prefs.edge as f32 / 32.0).clamp(0.06, 1.0);
        let max_band_h = (edge_box.height() - 22.0).max(16.0);
        let band_h = (edge_frac * max_band_h).max(4.0);
        let band_rect = RectF::new(
            edge_box.left + 8.0,
            edge_box.bottom - 6.0 - band_h,
            edge_box.right - 8.0,
            edge_box.bottom - 6.0,
        );
        if let Ok(hb) = brush(
            rt,
            D2D1_COLOR_F {
                a: 0.28,
                ..th.accent
            },
        ) {
            rt.FillRoundedRectangle(&rrect(band_rect, 4.0), &hb);
        }
        if let Ok(line) = brush(rt, th.accent) {
            rt.DrawLine(
                Vector2 { X: band_rect.left + 2.0, Y: band_rect.top },
                Vector2 { X: band_rect.right - 2.0, Y: band_rect.top },
                &line,
                2.0,
                Some(&self.round_stroke),
            );
        }
        let edge_lbl_rect = RectF::new(edge_box.left + 8.0, edge_box.top + 4.0, edge_box.right - 8.0, edge_box.top + 20.0);
        let edge_lbl = format!("底部 {} px", st.prefs.edge);
        self.draw_text(rt, &edge_lbl, &self.font_caption, edge_lbl_rect, th.accent_text);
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
                rt.DrawGeometry(&geo, &b, 2.2, Some(&self.round_stroke));
            }
        }
    }

    unsafe fn draw_updates_page(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;

        self.draw_text(rt, "应用更新", &self.font_title, lay.page_title_rect, th.text_primary);

        // 1. Version & Check card
        self.draw_card(rt, lay.version_card_rect, th, false);
        let ver_title = format!("GlideBar  {CURRENT_VERSION}");
        self.draw_text(
            rt,
            &ver_title,
            &self.font_version_hero,
            lay.current_version_rect,
            th.text_primary,
        );
        self.draw_text(
            rt,
            st.update_state,
            &self.font_note,
            lay.update_state_rect,
            th.text_secondary,
        );
        self.draw_button(
            rt,
            st,
            ControlId::Check,
            lay.check_btn_rect,
            "检查更新",
            true,
            false,
            st.check_enabled,
        );
        if lay.install_visible {
            self.draw_button(
                rt,
                st,
                ControlId::Install,
                lay.install_btn_rect,
                "更新并重启",
                false,
                false,
                true,
            );
        }

        // 2. Windhawk Portable Runtime card (Plan C independent upgrade + 3 safety guards)
        self.draw_card(rt, lay.runtime_card_rect, th, false);
        self.draw_text(
            rt,
            "Windhawk 便携运行时",
            &self.font_card_title,
            lay.runtime_title_rect,
            th.text_primary,
        );
        if let Ok(bb) = brush(rt, th.badge_bg) {
            rt.FillRoundedRectangle(&rrect(lay.runtime_version_rect, 7.0), &bb);
        }
        self.draw_text(
            rt,
            st.runtime_version,
            &self.font_reading,
            lay.runtime_version_rect,
            th.badge_text,
        );
        self.draw_text(
            rt,
            st.runtime_state,
            &self.font_note,
            lay.runtime_state_rect,
            th.text_secondary,
        );
        self.draw_button(
            rt,
            st,
            ControlId::RuntimeCheck,
            lay.runtime_check_btn_rect,
            "检查运行时",
            false,
            false,
            st.runtime_check_enabled,
        );
        if lay.runtime_install_visible {
            self.draw_button(
                rt,
                st,
                ControlId::RuntimeInstall,
                lay.runtime_install_btn_rect,
                "更新运行时",
                true,
                false,
                st.runtime_install_enabled,
            );
        }

        // 3. Auto-update card
        self.draw_card(rt, lay.auto_card_rect, th, false);
        self.draw_text(
            rt,
            "自动更新",
            &self.font_card_title,
            lay.auto_title_rect,
            th.text_primary,
        );
        self.draw_text(
            rt,
            "启动时和运行期间每隔 24 小时检查一次。自动下载正式版，正常退出时安装。关闭后仍可手动检查更新。",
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

        // 3. Repository card — strictly preserves the exact handoff copy.
        self.draw_card(rt, lay.repo_card_rect, th, false);
        self.draw_text(
            rt,
            REPOSITORY,
            &self.font_card_title,
            lay.repo_title_rect,
            th.text_primary,
        );
        self.draw_text(
            rt,
            "从 GitHub Releases 获取正式版。",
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
            false,
            false,
            true,
        );
    }

    unsafe fn draw_card(
        &self,
        rt: &ID2D1DCRenderTarget,
        rect: RectF,
        th: &Theme,
        active_tint: bool,
    ) {
        // Subtle elevation shadow beneath card
        if let Ok(sh) = brush(rt, th.card_shadow) {
            rt.FillRoundedRectangle(&rrect(rect.offset_y(1.5), 12.0), &sh);
        }
        if let Ok(bg) = brush(rt, th.card_bg) {
            rt.FillRoundedRectangle(&rrect(rect, 12.0), &bg);
        }
        if active_tint {
            if let Ok(tint) = brush(rt, th.card_active_tint) {
                rt.FillRoundedRectangle(&rrect(rect, 12.0), &tint);
            }
        }
        if let Ok(border) = brush(rt, th.card_border) {
            rt.DrawRoundedRectangle(&rrect(rect.inset(0.5, 0.5), 12.0), &border, 1.0, None);
        }
        // Subtle top rim highlight for glass depth
        if let Ok(hi) = brush(rt, th.card_highlight) {
            rt.DrawLine(
                Vector2 {
                    X: rect.left + 14.0,
                    Y: rect.top + 1.0,
                },
                Vector2 {
                    X: rect.right - 14.0,
                    Y: rect.top + 1.0,
                },
                &hi,
                1.0,
                None,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_button(
        &self,
        rt: &ID2D1DCRenderTarget,
        st: &RenderState<'_>,
        id: ControlId,
        rect: RectF,
        label: &str,
        primary: bool,
        compact: bool,
        enabled: bool,
    ) {
        let th = &st.theme;
        let hovered = enabled && st.hovered == Some(id);
        let pressed = enabled && st.pressed == Some(id);
        let alpha = if !enabled {
            0.45
        } else if pressed {
            0.78
        } else {
            1.0
        };

        let fill = if primary {
            let base = if hovered { th.accent_hover } else { th.accent };
            D2D1_COLOR_F { a: base.a * alpha, ..base }
        } else {
            let base = if hovered { th.btn_hover_bg } else { th.btn_bg };
            D2D1_COLOR_F { a: base.a * alpha, ..base }
        };
        let border = if primary {
            fill
        } else if hovered {
            D2D1_COLOR_F { a: th.accent.a * alpha, ..th.accent }
        } else {
            D2D1_COLOR_F {
                a: th.btn_border.a * alpha,
                ..th.btn_border
            }
        };
        let text_col = if primary {
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: alpha,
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
        self.draw_text(
            rt,
            label,
            if compact { &self.font_btn_small } else { &self.font_btn },
            rect,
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
            0.90
        } else {
            1.0
        };

        let track_col = lerp_color(th.switch_off, th.accent, t);
        let track_col = D2D1_COLOR_F {
            a: track_col.a * alpha,
            ..track_col
        };
        let radius = rect.height() * 0.5;
        if let Ok(tb) = brush(rt, track_col) {
            rt.FillRoundedRectangle(&rrect(rect, radius), &tb);
        }

        // Tactile circular knob
        let knob_r = if hovered { 9.5 } else { 9.0 };
        let x_left = rect.left + 13.0;
        let x_right = rect.right - 13.0;
        let cx = x_left + (x_right - x_left) * t;
        let cy = rect.top + rect.height() * 0.5;

        if let Ok(sh) = brush(rt, D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.16 * alpha }) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy + 1.0 },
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
        let alpha = if enabled { 1.0 } else { 0.45 };
        let frac = Layout::slider_fraction(id, value);
        let cy = (track.top + track.bottom) * 0.5;
        let thumb_x = track.left + track.width() * frac;

        // Background track
        if let Ok(bg) = brush(rt, D2D1_COLOR_F { a: th.slider_track.a * alpha, ..th.slider_track }) {
            rt.FillRoundedRectangle(&rrect(track, 2.5), &bg);
        }
        // Active filled segment
        let active = RectF::new(track.left, track.top, thumb_x.max(track.left + 4.0), track.bottom);
        if let Ok(ab) = brush(rt, D2D1_COLOR_F { a: th.accent.a * alpha, ..th.accent }) {
            rt.FillRoundedRectangle(&rrect(active, 2.5), &ab);
        }

        let active_interact = enabled && (st.hovered == Some(id) || st.dragging_slider == Some(id));
        if active_interact {
            if let Ok(halo) = brush(
                rt,
                D2D1_COLOR_F {
                    a: 0.16,
                    ..th.accent
                },
            ) {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: thumb_x, Y: cy },
                        radiusX: 13.5,
                        radiusY: 13.5,
                    },
                    &halo,
                );
            }
        }

        // Outer thumb ring
        if let Ok(tbg) = brush(rt, D2D1_COLOR_F { a: alpha, ..th.slider_thumb_bg }) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: thumb_x, Y: cy },
                    radiusX: 9.2,
                    radiusY: 9.2,
                },
                &tbg,
            );
        }
        if let Ok(tb) = brush(rt, D2D1_COLOR_F { a: alpha, ..th.slider_thumb_border }) {
            rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: thumb_x, Y: cy },
                    radiusX: 9.2,
                    radiusY: 9.2,
                },
                &tb,
                1.2,
                None,
            );
        }

        // Inner accent grip dot
        let inner_r = if st.dragging_slider == Some(id) {
            5.8
        } else if active_interact {
            5.4
        } else {
            4.6
        };
        if let Ok(dot) = brush(rt, D2D1_COLOR_F { a: alpha, ..th.accent }) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: thumb_x, Y: cy },
                    radiusX: inner_r,
                    radiusY: inner_r,
                },
                &dot,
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
        format: &IDWriteTextFormat,
        rect: RectF,
        color: D2D1_COLOR_F,
    ) {
        let Ok(b) = brush(rt, color) else {
            return;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        rt.DrawText(
            &wide,
            format,
            &d2d_rect(rect),
            &b,
            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
    }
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

unsafe fn brush(rt: &ID2D1DCRenderTarget, color: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
    rt.CreateSolidColorBrush(&color, None)
}

fn lerp_color(a: D2D1_COLOR_F, b: D2D1_COLOR_F, t: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}
