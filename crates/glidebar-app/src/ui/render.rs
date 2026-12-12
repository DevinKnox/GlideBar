//! Software-rasterized Direct2D (`ID2D1DCRenderTarget`) + DirectWrite renderer
//! with an offscreen GDI DIBSection backbuffer for flicker-free presentation.
//!
//! Renders the Glimpse-inspired three-panel floating rounded Bento shell
//! (integrated borderless topbar, floating sidebar, floating content panel)
//! with neutral charcoal / porcelain surfaces, hairline 1px translucent borders,
//! vector icons, and live motion curve preview — all strictly in software mode
//! without loading D3D11/DXGI or GPU drivers.

use crate::ui::layout::{ControlId, Layout, Page, RectF, StatusTone, TitleBarButton};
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
    ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_LINE_JOIN_ROUND, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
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
    pub enabled_interactive: bool,
    pub motion_locked: bool,
    pub check_enabled: bool,
    pub runtime_check_enabled: bool,
    pub runtime_install_enabled: bool,
    pub window_disabled: bool,
    pub is_maximized: bool,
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
    Status,
    Sliders,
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
    _dwrite: IDWriteFactory,
    target: Option<ID2D1DCRenderTarget>,
    backbuffer: Option<BackBuffer>,
    brand_bitmap: Option<ID2D1Bitmap>,
    round_stroke: ID2D1StrokeStyle,

    // Cached typography formats
    font_brand: IDWriteTextFormat,
    font_pill: IDWriteTextFormat,
    font_nav: IDWriteTextFormat,
    font_nav_active: IDWriteTextFormat,
    font_page_title: IDWriteTextFormat,
    font_group_title: IDWriteTextFormat,
    font_item_title: IDWriteTextFormat,
    font_body: IDWriteTextFormat,
    font_note: IDWriteTextFormat,
    font_sidebar_hint: IDWriteTextFormat,
    font_caption: IDWriteTextFormat,
    font_btn: IDWriteTextFormat,
    font_btn_small: IDWriteTextFormat,
    font_chip: IDWriteTextFormat,
    font_badge: IDWriteTextFormat,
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
            15.0,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_pill = make_fmt(
            11.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_nav = make_fmt(
            13.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_nav_active = make_fmt(
            13.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_page_title = make_fmt(
            15.5,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_group_title = make_fmt(
            15.0,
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
            13.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_note = make_fmt(
            12.2,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            true,
        )?;
        let font_sidebar_hint = make_fmt(
            11.2,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            true,
        )?;
        let font_caption = make_fmt(
            11.2,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_btn = make_fmt(
            13.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_btn_small = make_fmt(
            12.2,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_chip = make_fmt(
            12.2,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        )?;
        let font_badge = make_fmt(
            10.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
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
            font_pill,
            font_nav,
            font_nav_active,
            font_page_title,
            font_group_title,
            font_item_title,
            font_body,
            font_note,
            font_sidebar_hint,
            font_caption,
            font_btn,
            font_btn_small,
            font_chip,
            font_badge,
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
            // Deep outer Bento gutter canvas
            rt.Clear(Some(&state.theme.canvas));

            self.draw_titlebar(&rt, state);
            self.draw_sidebar(&rt, state);
            self.draw_main_panel(&rt, state);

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

    // =========================================================================
    // 1. Floating Integrated Top Titlebar
    // =========================================================================

    unsafe fn draw_titlebar(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;

        self.draw_shell_panel(rt, lay.titlebar_rect, th.shell_bg, th.shell_border, 12.0);

        // Brand badge (rounded mist-blue tile framing our procedural icon)
        if let Ok(bg) = brush(rt, th.nav_active) {
            rt.FillRoundedRectangle(&rrect(lay.brand_icon_rect, 7.5), &bg);
        }
        if let Some(bmp) = self.brand_bitmap.as_ref() {
            rt.DrawBitmap(
                bmp,
                Some(&d2d_rect(lay.brand_icon_rect.inset(3.0, 3.0))),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }

        // App name
        self.draw_text(
            rt,
            "GlideBar",
            &self.font_brand,
            lay.brand_title_rect,
            th.text_primary,
        );

        // Subtle neutral grey version capsule (exposed as ControlId::Version)
        if let Ok(pbg) = brush(rt, th.pill_bg) {
            rt.FillRoundedRectangle(&rrect(lay.version_rect, 11.0), &pbg);
        }
        if let Ok(pbd) = brush(rt, th.pill_border) {
            rt.DrawRoundedRectangle(&rrect(lay.version_rect.inset(0.5, 0.5), 11.0), &pbd, 1.0, None);
        }
        let ver_text = format!("v{CURRENT_VERSION}");
        self.draw_text(rt, &ver_text, &self.font_pill, lay.version_rect, th.pill_text);

        // Right-aligned custom window control buttons
        for btn in [
            TitleBarButton::Minimize,
            TitleBarButton::Maximize,
            TitleBarButton::Close,
        ] {
            self.draw_titlebar_button(rt, st, btn, lay.titlebar_button_rect(btn));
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
                TitleBarButton::Maximize => {
                    if st.is_maximized {
                        // Compact restore-down dual-frame icon
                        let back = RectF::xywh(cx - 2.5, cy - 4.5, 7.0, 7.0);
                        let front = RectF::xywh(cx - 4.5, cy - 2.5, 7.0, 7.0);
                        rt.DrawRoundedRectangle(&rrect(back, 1.5), &b, 1.3, None);
                        if let Ok(mask) = brush(rt, th.shell_bg) {
                            rt.FillRoundedRectangle(&rrect(front, 1.5), &mask);
                        }
                        rt.DrawRoundedRectangle(&rrect(front, 1.5), &b, 1.3, None);
                    } else {
                        // Glimpse-style diagonal expand arrows
                        rt.DrawLine(
                            Vector2 { X: cx - 4.5, Y: cy + 4.5 },
                            Vector2 { X: cx + 4.5, Y: cy - 4.5 },
                            &b,
                            1.4,
                            Some(&self.round_stroke),
                        );
                        // Top-right arrowhead
                        rt.DrawLine(
                            Vector2 { X: cx + 0.5, Y: cy - 4.5 },
                            Vector2 { X: cx + 4.5, Y: cy - 4.5 },
                            &b,
                            1.4,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: cx + 4.5, Y: cy - 0.5 },
                            Vector2 { X: cx + 4.5, Y: cy - 4.5 },
                            &b,
                            1.4,
                            Some(&self.round_stroke),
                        );
                        // Bottom-left arrowhead
                        rt.DrawLine(
                            Vector2 { X: cx - 4.5, Y: cy + 0.5 },
                            Vector2 { X: cx - 4.5, Y: cy + 4.5 },
                            &b,
                            1.4,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: cx - 0.5, Y: cy + 4.5 },
                            Vector2 { X: cx - 4.5, Y: cy + 4.5 },
                            &b,
                            1.4,
                            Some(&self.round_stroke),
                        );
                    }
                }
                TitleBarButton::Close => {
                    rt.DrawLine(
                        Vector2 { X: cx - 4.5, Y: cy - 4.5 },
                        Vector2 { X: cx + 4.5, Y: cy + 4.5 },
                        &b,
                        1.5,
                        Some(&self.round_stroke),
                    );
                    rt.DrawLine(
                        Vector2 { X: cx + 4.5, Y: cy - 4.5 },
                        Vector2 { X: cx - 4.5, Y: cy + 4.5 },
                        &b,
                        1.5,
                        Some(&self.round_stroke),
                    );
                }
            }
        }
    }

    // =========================================================================
    // 2. Floating Left Sidebar Panel
    // =========================================================================

    unsafe fn draw_sidebar(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;

        self.draw_shell_panel(rt, lay.sidebar_rect, th.shell_bg, th.shell_border, 12.0);

        // Capsule navigation items (mist-blue fill when active, no harsh left vertical bar)
        self.draw_nav_tab(
            rt,
            st,
            ControlId::MotionTab,
            lay.motion_tab_rect,
            "任务栏",
            lay.page == Page::Motion,
            if st.taskbar_active { Some(("运行中", th.status_active)) } else { None },
            true,
        );
        self.draw_nav_tab(
            rt,
            st,
            ControlId::UpdatesTab,
            lay.updates_tab_rect,
            "应用更新",
            lay.page == Page::Updates,
            if st.has_update_badge { Some(("新", th.accent)) } else { None },
            false,
        );

        // Subtle footer tip + low-noise ghost Exit button
        self.draw_text(
            rt,
            "提示：启用后关闭窗口将自动最小化到系统托盘运行。",
            &self.font_sidebar_hint,
            lay.sidebar_hint_rect,
            th.text_muted,
        );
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

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_nav_tab(
        &self,
        rt: &ID2D1DCRenderTarget,
        st: &RenderState<'_>,
        id: ControlId,
        rect: RectF,
        label: &str,
        selected: bool,
        pill_badge: Option<(&str, D2D1_COLOR_F)>,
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

        let fg = if selected {
            th.nav_active_text
        } else if hovered {
            th.text_primary
        } else {
            th.text_secondary
        };

        let ix = rect.left + 21.0;
        let iy = rect.top + rect.height() * 0.5;
        if let Ok(icon_brush) = brush(rt, fg) {
            if is_motion_icon {
                // Minimal dock bar + smooth upward glide chevron
                let bar = RectF::xywh(ix - 6.5, iy + 2.2, 13.0, 3.0);
                rt.FillRoundedRectangle(&rrect(bar, 1.5), &icon_brush);
                rt.DrawLine(
                    Vector2 { X: ix - 4.5, Y: iy - 0.8 },
                    Vector2 { X: ix, Y: iy - 4.8 },
                    &icon_brush,
                    1.6,
                    Some(&self.round_stroke),
                );
                rt.DrawLine(
                    Vector2 { X: ix, Y: iy - 4.8 },
                    Vector2 { X: ix + 4.5, Y: iy - 0.8 },
                    &icon_brush,
                    1.6,
                    Some(&self.round_stroke),
                );
            } else {
                // Clean linear download / update icon matching Glimpse sidebar
                rt.DrawLine(
                    Vector2 { X: ix, Y: iy - 5.5 },
                    Vector2 { X: ix, Y: iy + 2.0 },
                    &icon_brush,
                    1.5,
                    Some(&self.round_stroke),
                );
                rt.DrawLine(
                    Vector2 { X: ix - 3.2, Y: iy - 0.8 },
                    Vector2 { X: ix, Y: iy + 2.4 },
                    &icon_brush,
                    1.5,
                    Some(&self.round_stroke),
                );
                rt.DrawLine(
                    Vector2 { X: ix + 3.2, Y: iy - 0.8 },
                    Vector2 { X: ix, Y: iy + 2.4 },
                    &icon_brush,
                    1.5,
                    Some(&self.round_stroke),
                );
                rt.DrawLine(
                    Vector2 { X: ix - 5.5, Y: iy + 5.2 },
                    Vector2 { X: ix + 5.5, Y: iy + 5.2 },
                    &icon_brush,
                    1.5,
                    Some(&self.round_stroke),
                );
            }
        }

        let right_reserve = if pill_badge.is_some() { 54.0 } else { 12.0 };
        let text_rect = RectF::new(rect.left + 38.0, rect.top, rect.right - right_reserve, rect.bottom);
        self.draw_text(
            rt,
            label,
            if selected { &self.font_nav_active } else { &self.font_nav },
            text_rect,
            if selected { th.nav_active_text } else { th.text_primary },
        );

        if let Some((badge_text, badge_col)) = pill_badge {
            let bw = if badge_text.chars().count() > 1 { 42.0 } else { 22.0 };
            let bh = 18.0;
            let brect = RectF::xywh(
                rect.right - 10.0 - bw,
                rect.top + (rect.height() - bh) * 0.5,
                bw,
                bh,
            );
            let bg_col = D2D1_COLOR_F {
                r: badge_col.r,
                g: badge_col.g,
                b: badge_col.b,
                a: if th.dark { 0.16 } else { 0.14 },
            };
            if let Ok(bb) = brush(rt, bg_col) {
                rt.FillRoundedRectangle(&rrect(brect, bh * 0.5), &bb);
            }
            self.draw_text(rt, badge_text, &self.font_badge, brect, badge_col);
        }

        if st.focused == Some(id) {
            self.draw_focus_ring(rt, rect, 9.0, th);
        }
    }

    // =========================================================================
    // 3. Floating Right Main Content Panel
    // =========================================================================

    unsafe fn draw_main_panel(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;

        self.draw_shell_panel(rt, lay.main_panel_rect, th.panel_bg, th.shell_border, 12.0);

        rt.PushAxisAlignedClip(&d2d_rect(lay.viewport_rect), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        match lay.page {
            Page::Motion => self.draw_motion_page(rt, st),
            Page::Updates => self.draw_updates_page(rt, st),
        }

        // Subtle slim scrollbar thumb inside main panel when scrolled
        if lay.max_scroll > 0.5 {
            let panel_h = lay.viewport_rect.height();
            let track_h = (panel_h - 24.0).max(40.0);
            let thumb_h = ((panel_h / lay.content_height) * track_h).clamp(28.0, track_h);
            let frac = (lay.scroll_y / lay.max_scroll).clamp(0.0, 1.0);
            let thumb_y = lay.viewport_rect.top + 12.0 + frac * (track_h - thumb_h);
            let bar_rect = RectF::xywh(lay.viewport_rect.right - 7.0, thumb_y, 3.5, thumb_h);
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
    }

    // =========================================================================
    // Motion Page
    // =========================================================================

    unsafe fn draw_motion_page(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;

        // Compact refined page heading
        self.draw_text(
            rt,
            "任务栏",
            &self.font_page_title,
            lay.page_title_rect,
            th.text_primary,
        );

        // --- Group Card 1: Taskbar Status & Enable Switch ---
        self.draw_card(rt, lay.hero_card_rect, th, st.status_tone == StatusTone::Active);
        self.draw_group_header(
            rt,
            th,
            GroupIcon::Status,
            lay.hero_card_rect.left + 24.0,
            lay.hero_header_rect.top + lay.hero_header_rect.height() * 0.5,
            lay.hero_header_rect,
            "任务栏运行状态",
        );

        let (dx, dy) = lay.status_dot_center;
        let dot_color = match st.status_tone {
            StatusTone::Active => th.status_active,
            StatusTone::Busy => th.status_warn,
            StatusTone::Error => th.status_error,
            StatusTone::Idle => th.status_idle,
        };
        if matches!(st.status_tone, StatusTone::Active | StatusTone::Busy) {
            let pulse = st.pulse_phase.sin() * 0.5 + 0.5;
            let glow_r = 7.0 + pulse * 3.0;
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

        self.draw_text(
            rt,
            st.status_title,
            &self.font_item_title,
            lay.status_text_rect,
            th.text_primary,
        );
        self.draw_text(
            rt,
            st.status_hint,
            &self.font_note,
            lay.hint_text_rect,
            th.text_secondary,
        );
        self.draw_switch(
            rt,
            st,
            ControlId::Enabled,
            lay.enabled_switch_rect,
            st.anim_enabled,
            st.enabled_interactive,
        );

        // Subtle progress bar along the bottom edge while starting/downloading symbols
        if st.status_tone == StatusTone::Busy {
            let bar_track = RectF::new(
                lay.hero_card_rect.left + 16.0,
                lay.hero_card_rect.bottom - 5.0,
                lay.hero_card_rect.right - 16.0,
                lay.hero_card_rect.bottom - 2.5,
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
                let seg_w = total_w * 0.28;
                let t = (st.pulse_phase * 0.5).sin() * 0.5 + 0.5;
                let left = bar_track.left + (total_w - seg_w) * t;
                RectF::new(left, bar_track.top, left + seg_w, bar_track.bottom)
            };
            if let Ok(fb) = brush(rt, th.status_warn) {
                rt.FillRoundedRectangle(&rrect(fill_rect, 1.25), &fb);
            }
        }

        // --- Group Card 2: Trigger & Motion (Preview + 4 Sliders + Fullscreen) ---
        self.draw_card(rt, lay.motion_card_rect, th, false);
        self.draw_group_header(
            rt,
            th,
            GroupIcon::Sliders,
            lay.motion_card_rect.left + 24.0,
            lay.section_title_rect.top + lay.section_title_rect.height() * 0.5,
            lay.section_title_rect,
            "触发与动效",
        );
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

        // Recessed live motion curve & bottom edge-trigger schematic
        self.draw_motion_preview(rt, st, lay.preview_box_rect);

        // 4 parameter slider rows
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

            // Recessed neutral micro-chip for numeric value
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

        // Integrated fullscreen toggle row inside the same grouped card
        self.draw_divider(
            rt,
            th,
            lay.motion_card_rect.left + 18.0,
            lay.motion_card_rect.right - 18.0,
            lay.fullscreen_divider_y,
        );
        self.draw_text(
            rt,
            "允许在全屏窗口上方显示",
            &self.font_item_title,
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

        // Save state footer note
        self.draw_text(rt, st.save_state, &self.font_note, lay.save_state_rect, th.text_muted);
    }

    unsafe fn draw_motion_preview(
        &self,
        rt: &ID2D1DCRenderTarget,
        st: &RenderState<'_>,
        area: RectF,
    ) {
        let th = &st.theme;
        let split_x = area.left + area.width() * 0.74;
        let graph = RectF::new(area.left, area.top, split_x - 10.0, area.bottom - 16.0);
        let edge_box = RectF::new(split_x + 2.0, area.top, area.right, area.bottom);

        // Recessed charcoal graph well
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
        let map_y = |pos: f64| gy_top + (pos as f32) * gh;

        let show_motion = Motion::to(Sample { position: 1.0, velocity: 0.0 }, 0.0, show_ms);
        let hide_motion = Motion::to(Sample { position: 0.0, velocity: 0.0 }, 1.0, hide_ms);

        if leave_ms > 0.0 {
            let lx0 = map_x(show_ms + hold_ms);
            let lx1 = map_x(show_ms + hold_ms + leave_ms);
            if let Ok(lb) = brush(rt, th.curve_leave_fill) {
                rt.FillRectangle(&d2d_rect(RectF::new(lx0, gy_top, lx1, gy_bot)), &lb);
            }
        }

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

        let cap_rect = RectF::new(area.left + 2.0, graph.bottom + 2.0, graph.right, area.bottom);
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
            rt.DrawRoundedRectangle(&rrect(edge_box.inset(0.5, 0.5), 8.0), &border, 1.0, None);
        }
        let edge_frac = (st.prefs.edge as f32 / 32.0).clamp(0.06, 1.0);
        let max_band_h = (edge_box.height() - 24.0).max(16.0);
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
                a: 0.24,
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
        let edge_lbl_rect = RectF::new(
            edge_box.left + 8.0,
            edge_box.top + 5.0,
            edge_box.right - 8.0,
            edge_box.top + 20.0,
        );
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
                rt.DrawGeometry(&geo, &b, 2.0, Some(&self.round_stroke));
            }
        }
    }

    // =========================================================================
    // Updates Page
    // =========================================================================

    unsafe fn draw_updates_page(&self, rt: &ID2D1DCRenderTarget, st: &RenderState<'_>) {
        let th = &st.theme;
        let lay = st.layout;

        self.draw_text(
            rt,
            "应用更新",
            &self.font_page_title,
            lay.page_title_rect,
            th.text_primary,
        );

        // --- Group Card 1: Software Updates (Version + Check/Install + Automatic) ---
        self.draw_card(rt, lay.version_card_rect, th, false);
        self.draw_group_header(
            rt,
            th,
            GroupIcon::Refresh,
            lay.version_card_rect.left + 24.0,
            lay.updates_group_header_rect.top + lay.updates_group_header_rect.height() * 0.5,
            lay.updates_group_header_rect,
            "软件更新",
        );

        let ver_title = format!("GlideBar  {CURRENT_VERSION}");
        self.draw_text(
            rt,
            &ver_title,
            &self.font_item_title,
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
            Some(ButtonIcon::Refresh),
            false,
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
                Some(ButtonIcon::Download),
                true,
                false,
                true,
            );
        }

        // Automatic update row inside the same grouped card
        self.draw_divider(
            rt,
            th,
            lay.version_card_rect.left + 18.0,
            lay.version_card_rect.right - 18.0,
            lay.auto_divider_y,
        );
        self.draw_text(
            rt,
            "自动更新",
            &self.font_item_title,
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

        // --- Group Card 2: Windhawk Portable Runtime (Plan C independent updater) ---
        self.draw_card(rt, lay.runtime_card_rect, th, false);
        self.draw_group_header(
            rt,
            th,
            GroupIcon::Runtime,
            lay.runtime_card_rect.left + 24.0,
            lay.runtime_title_rect.top + lay.runtime_title_rect.height() * 0.5,
            lay.runtime_title_rect,
            "Windhawk 便携运行时",
        );
        // Subtle grey version capsule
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
        self.draw_text(
            rt,
            st.runtime_version,
            &self.font_pill,
            lay.runtime_version_rect,
            th.pill_text,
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

        // --- Group Card 3: Release Repository (preserves exact handoff copy) ---
        self.draw_card(rt, lay.repo_card_rect, th, false);
        self.draw_group_header(
            rt,
            th,
            GroupIcon::Repo,
            lay.repo_card_rect.left + 24.0,
            lay.repo_title_rect.top + lay.repo_title_rect.height() * 0.5,
            lay.repo_title_rect,
            REPOSITORY,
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
            Some(ButtonIcon::External),
            false,
            false,
            true,
        );
    }

    // =========================================================================
    // Shared Surfaces, Group Headers & Vector Icons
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

    unsafe fn draw_card(
        &self,
        rt: &ID2D1DCRenderTarget,
        rect: RectF,
        th: &Theme,
        active_tint: bool,
    ) {
        if let Ok(bg) = brush(rt, th.card_bg) {
            rt.FillRoundedRectangle(&rrect(rect, 11.0), &bg);
        }
        if active_tint {
            if let Ok(tint) = brush(rt, th.card_active_tint) {
                rt.FillRoundedRectangle(&rrect(rect, 11.0), &tint);
            }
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
                GroupIcon::Status => {
                    // Clean linear power/activity badge
                    rt.DrawLine(
                        Vector2 { X: ix, Y: iy - 6.0 },
                        Vector2 { X: ix, Y: iy - 0.5 },
                        &b,
                        1.6,
                        Some(&self.round_stroke),
                    );
                    self.draw_open_arc(rt, &b, ix, iy + 0.5, 5.4, 3.2, -3.5, 1.6);
                }
                GroupIcon::Sliders => {
                    // Clean 2-track sliders glyph
                    rt.DrawLine(
                        Vector2 { X: ix - 6.0, Y: iy - 3.2 },
                        Vector2 { X: ix + 6.0, Y: iy - 3.2 },
                        &b,
                        1.5,
                        Some(&self.round_stroke),
                    );
                    rt.DrawLine(
                        Vector2 { X: ix - 6.0, Y: iy + 3.2 },
                        Vector2 { X: ix + 6.0, Y: iy + 3.2 },
                        &b,
                        1.5,
                        Some(&self.round_stroke),
                    );
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: ix - 2.0, Y: iy - 3.2 },
                            radiusX: 2.3,
                            radiusY: 2.3,
                        },
                        &b,
                    );
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: ix + 2.5, Y: iy + 3.2 },
                            radiusX: 2.3,
                            radiusY: 2.3,
                        },
                        &b,
                    );
                }
                GroupIcon::Refresh => {
                    self.draw_refresh_glyph(rt, &b, ix, iy, 5.6, 1.5);
                }
                GroupIcon::Runtime => {
                    // Compact engine / CPU module outline
                    let box_r = RectF::xywh(ix - 4.5, iy - 4.5, 9.0, 9.0);
                    rt.DrawRoundedRectangle(&rrect(box_r, 2.0), &b, 1.5, None);
                    for d in [-2.0f32, 2.0] {
                        rt.DrawLine(
                            Vector2 { X: ix + d, Y: iy - 7.0 },
                            Vector2 { X: ix + d, Y: iy - 4.8 },
                            &b,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + d, Y: iy + 4.8 },
                            Vector2 { X: ix + d, Y: iy + 7.0 },
                            &b,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 7.0, Y: iy + d },
                            Vector2 { X: ix - 4.8, Y: iy + d },
                            &b,
                            1.3,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + 4.8, Y: iy + d },
                            Vector2 { X: ix + 7.0, Y: iy + d },
                            &b,
                            1.3,
                            Some(&self.round_stroke),
                        );
                    }
                }
                GroupIcon::Repo => {
                    // Clean git-branch / package icon
                    let r = 2.0f32;
                    rt.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: ix - 3.2, Y: iy - 4.2 },
                            radiusX: r,
                            radiusY: r,
                        },
                        &b,
                        1.4,
                        None,
                    );
                    rt.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: ix - 3.2, Y: iy + 4.2 },
                            radiusX: r,
                            radiusY: r,
                        },
                        &b,
                        1.4,
                        None,
                    );
                    rt.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: ix + 3.4, Y: iy - 1.2 },
                            radiusX: r,
                            radiusY: r,
                        },
                        &b,
                        1.4,
                        None,
                    );
                    rt.DrawLine(
                        Vector2 { X: ix - 3.2, Y: iy - 2.0 },
                        Vector2 { X: ix - 3.2, Y: iy + 2.0 },
                        &b,
                        1.4,
                        Some(&self.round_stroke),
                    );
                    rt.DrawLine(
                        Vector2 { X: ix - 1.6, Y: iy + 2.8 },
                        Vector2 { X: ix + 2.2, Y: iy + 0.5 },
                        &b,
                        1.4,
                        Some(&self.round_stroke),
                    );
                }
            }
        }
        self.draw_text(rt, title, &self.font_group_title, title_rect, th.text_primary);
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_open_arc(
        &self,
        rt: &ID2D1DCRenderTarget,
        b: &ID2D1SolidColorBrush,
        cx: f32,
        cy: f32,
        r: f32,
        sx_off: f32,
        sy_off: f32,
        stroke_w: f32,
    ) {
        let Ok(geo) = self.d2d.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = geo.Open() else {
            return;
        };
        sink.BeginFigure(
            Vector2 {
                X: cx + sx_off,
                Y: cy + sy_off,
            },
            D2D1_FIGURE_BEGIN_HOLLOW,
        );
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: Vector2 {
                X: cx - sx_off,
                Y: cy + sy_off,
            },
            size: windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F {
                width: r,
                height: r,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: windows::Win32::Graphics::Direct2D::D2D1_ARC_SIZE_LARGE,
        });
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
        // Two symmetric curved arrows forming a crisp Glimpse refresh icon
        let draw_arc = |x0: f32, y0: f32, x1: f32, y1: f32| {
            if let Ok(geo) = self.d2d.CreatePathGeometry() {
                if let Ok(sink) = geo.Open() {
                    sink.BeginFigure(Vector2 { X: x0, Y: y0 }, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: Vector2 { X: x1, Y: y1 },
                        size: windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F {
                            width: r,
                            height: r,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        rt.DrawGeometry(&geo, b, stroke_w, Some(&self.round_stroke));
                    }
                }
            }
        };
        let d = r * 0.78;
        draw_arc(cx - d, cy - 1.2, cx + d, cy - 1.2);
        draw_arc(cx + d, cy + 1.2, cx - d, cy + 1.2);
        // Tiny arrowheads
        rt.DrawLine(
            Vector2 { X: cx + d, Y: cy - 1.2 },
            Vector2 { X: cx + d - 2.6, Y: cy - 1.5 },
            b,
            stroke_w,
            Some(&self.round_stroke),
        );
        rt.DrawLine(
            Vector2 { X: cx + d, Y: cy - 1.2 },
            Vector2 { X: cx + d - 0.2, Y: cy - 3.8 },
            b,
            stroke_w,
            Some(&self.round_stroke),
        );
        rt.DrawLine(
            Vector2 { X: cx - d, Y: cy + 1.2 },
            Vector2 { X: cx - d + 2.6, Y: cy + 1.5 },
            b,
            stroke_w,
            Some(&self.round_stroke),
        );
        rt.DrawLine(
            Vector2 { X: cx - d, Y: cy + 1.2 },
            Vector2 { X: cx - d + 0.2, Y: cy + 3.8 },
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

        let radius = if compact { 7.5 } else { 8.0 };
        if let Ok(fb) = brush(rt, fill) {
            rt.FillRoundedRectangle(&rrect(rect, radius), &fb);
        }
        if let Ok(bb) = brush(rt, border) {
            rt.DrawRoundedRectangle(&rrect(rect.inset(0.5, 0.5), radius), &bb, 1.0, None);
        }

        // Measure approximate visual text width for centered icon + label alignment
        let char_px = if compact { 12.2 } else { 13.0 };
        let text_w: f32 = label
            .chars()
            .map(|c| if c.is_ascii() { char_px * 0.56 } else { char_px })
            .sum();
        let icon_span = if icon.is_some() { 18.0 } else { 0.0 };
        let total_w = (icon_span + text_w).min(rect.width() - 12.0);
        let start_x = rect.left + (rect.width() - total_w) * 0.5;
        let cy = (rect.top + rect.bottom) * 0.5;

        if let Some(ic) = icon {
            let ix = start_x + 6.0;
            if let Ok(ib) = brush(rt, text_col) {
                match ic {
                    ButtonIcon::Refresh => {
                        self.draw_refresh_glyph(rt, &ib, ix, cy, 4.8, 1.35);
                    }
                    ButtonIcon::Reset => {
                        self.draw_open_arc(rt, &ib, ix, cy, 4.6, -2.5, -3.5, 1.35);
                        rt.DrawLine(
                            Vector2 { X: ix - 3.6, Y: cy - 3.8 },
                            Vector2 { X: ix - 4.4, Y: cy - 0.8 },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 3.6, Y: cy - 3.8 },
                            Vector2 { X: ix - 0.8, Y: cy - 3.8 },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                    }
                    ButtonIcon::External => {
                        let box_r = RectF::xywh(ix - 4.5, cy - 3.5, 7.5, 7.5);
                        rt.DrawRoundedRectangle(&rrect(box_r, 1.5), &ib, 1.3, None);
                        rt.DrawLine(
                            Vector2 { X: ix - 0.5, Y: cy + 0.5 },
                            Vector2 { X: ix + 4.8, Y: cy - 4.8 },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + 1.6, Y: cy - 4.8 },
                            Vector2 { X: ix + 4.8, Y: cy - 4.8 },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + 4.8, Y: cy - 1.6 },
                            Vector2 { X: ix + 4.8, Y: cy - 4.8 },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                    }
                    ButtonIcon::Exit => {
                        // Subtle door + arrow out icon
                        rt.DrawLine(
                            Vector2 { X: ix - 1.0, Y: cy - 4.5 },
                            Vector2 { X: ix - 4.5, Y: cy - 4.5 },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 4.5, Y: cy - 4.5 },
                            Vector2 { X: ix - 4.5, Y: cy + 4.5 },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 4.5, Y: cy + 4.5 },
                            Vector2 { X: ix - 1.0, Y: cy + 4.5 },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 1.0, Y: cy },
                            Vector2 { X: ix + 4.8, Y: cy },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + 2.4, Y: cy - 2.4 },
                            Vector2 { X: ix + 4.8, Y: cy },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + 2.4, Y: cy + 2.4 },
                            Vector2 { X: ix + 4.8, Y: cy },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                    }
                    ButtonIcon::Download => {
                        rt.DrawLine(
                            Vector2 { X: ix, Y: cy - 4.6 },
                            Vector2 { X: ix, Y: cy + 1.8 },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 2.8, Y: cy - 0.8 },
                            Vector2 { X: ix, Y: cy + 2.0 },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix + 2.8, Y: cy - 0.8 },
                            Vector2 { X: ix, Y: cy + 2.0 },
                            &ib,
                            1.35,
                            Some(&self.round_stroke),
                        );
                        rt.DrawLine(
                            Vector2 { X: ix - 4.5, Y: cy + 4.5 },
                            Vector2 { X: ix + 4.5, Y: cy + 4.5 },
                            &ib,
                            1.35,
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
        // Hairline border when switch is off for crisp contrast on charcoal card
        if t < 0.8 {
            let bd_col = D2D1_COLOR_F {
                a: th.switch_off_border.a * (1.0 - t) * alpha,
                ..th.switch_off_border
            };
            if let Ok(bd) = brush(rt, bd_col) {
                rt.DrawRoundedRectangle(&rrect(rect.inset(0.5, 0.5), radius), &bd, 1.0, None);
            }
        }

        // Plump pure-white Glimpse circular knob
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
            if let Ok(halo) = brush(
                rt,
                D2D1_COLOR_F {
                    a: 0.18,
                    ..th.accent
                },
            ) {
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
