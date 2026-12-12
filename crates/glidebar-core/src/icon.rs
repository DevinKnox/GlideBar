//! Procedural high-resolution icon renderer and ICO/PNG encoder for GlideBar.
//!
//! Renders the bespoke "Luminous Gliding Dock" emblem using analytical signed
//! distance fields with 4x4 supersampling so every icon size from 16px (tray)
//! to 256px (Explorer / Start menu) is crisp and artifact-free.

/// Standard multi-resolution sizes embedded in the Windows PE `.ico` resource.
pub const ICO_SIZES: &[u32] = &[16, 20, 24, 32, 48, 64, 128, 256];

#[derive(Clone, Copy)]
struct Color {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

impl Color {
    const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    const fn hex(rgb: u32, a: f32) -> Self {
        Self {
            r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
            g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
            b: (rgb & 0xFF) as f32 / 255.0,
            a,
        }
    }

    fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    /// Porter-Duff source-over compositing in straight alpha.
    fn over(self, dst: Self) -> Self {
        let out_a = self.a + dst.a * (1.0 - self.a);
        if out_a <= 1e-6 {
            return Self::rgba(0.0, 0.0, 0.0, 0.0);
        }
        Self {
            r: (self.r * self.a + dst.r * dst.a * (1.0 - self.a)) / out_a,
            g: (self.g * self.a + dst.g * dst.a * (1.0 - self.a)) / out_a,
            b: (self.b * self.a + dst.b * dst.a * (1.0 - self.a)) / out_a,
            a: out_a,
        }
    }
}

/// Smoothstep helper.
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Signed distance to a rounded box centered at `(cx, cy)` with half-extents `(hx, hy)` and corner radius `r`.
fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hx - r);
    let qy = (py - cy).abs() - (hy - r);
    let out_d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let in_d = qx.max(qy).min(0.0);
    out_d + in_d - r
}

/// Signed distance to a line segment from `(ax, ay)` to `(bx, by)`.
fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay)).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}

/// Signed distance to a symmetric upward chevron with peak `(0.5, peak_y)`, wing spread `half_w`, drop `drop_h`, and stroke radius `r`.
fn sd_chevron(px: f32, py: f32, peak_y: f32, half_w: f32, drop_h: f32, radius: f32) -> f32 {
    let d_left = sd_segment(px, py, 0.5 - half_w, peak_y + drop_h, 0.5, peak_y);
    let d_right = sd_segment(px, py, 0.5, peak_y, 0.5 + half_w, peak_y + drop_h);
    d_left.min(d_right) - radius
}

/// Evaluates the icon color at normalized coordinates `(x, y)` in `[0, 1]^2`.
fn sample_icon(x: f32, y: f32, size: u32) -> Color {
    let px_unit = 1.0 / size as f32;
    let aa = (px_unit * 0.75).max(0.0025);
    let small = size <= 24;

    // Outer squircle badge with generous shadow breathing room on larger sizes
    let cy = if small { 0.50 } else { 0.488 };
    let half = if small { 0.468 } else { 0.436 };
    let corner = if small { 0.21 } else { 0.215 };
    let d_badge = sd_rounded_box(x, y, 0.5, cy, half, half, corner);

    // Soft outer ambient shadow that fully decays to zero inside [0, 1]^2
    let mut dst = Color::rgba(0.0, 0.0, 0.0, 0.0);
    if !small {
        let d_shadow = sd_rounded_box(x, y, 0.5, cy + 0.022, half * 0.96, half * 0.96, corner);
        let shadow_alpha = (1.0 - smoothstep(-0.006, 0.044, d_shadow)) * 0.24;
        dst = Color::rgba(0.03, 0.07, 0.18, shadow_alpha).over(dst);
    }

    let badge_mask = 1.0 - smoothstep(-aa, aa, d_badge);
    if badge_mask <= 1e-5 {
        return dst;
    }

    // Deep atmospheric sapphire-to-cobalt gradient
    let diag = (x * 0.32 + y * 0.88).clamp(0.0, 1.0);
    let top_col = Color::hex(0x0B1736, 1.0);
    let mid_col = Color::hex(0x163E9E, 1.0);
    let bot_col = Color::hex(0x256DF4, 1.0);
    let mut bg = if diag < 0.54 {
        top_col.lerp(mid_col, diag / 0.54)
    } else {
        mid_col.lerp(bot_col, (diag - 0.54) / 0.46)
    };

    // Bottom horizon atmospheric cyan glow (evoking the screen edge light)
    let gx = (x - 0.50) * 1.12;
    let gy = (y - (cy + 0.34)) * 1.35;
    let g_dist = (gx * gx + gy * gy).sqrt();
    let glow = (1.0 - smoothstep(0.0, 0.65, g_dist)) * 0.44;
    bg = Color::hex(0x52DEFF, glow).over(bg);

    // Subtle upper-left glass highlight sheen
    let sx = (x - 0.28) * 1.25;
    let sy = (y - (cy - 0.33)) * 1.5;
    let sheen = (1.0 - smoothstep(0.0, 0.55, (sx * sx + sy * sy).sqrt())) * 0.14;
    bg = Color::rgba(0.76, 0.91, 1.0, sheen).over(bg);

    // Tactile top specular rim inside the badge
    let rim_band = (1.0 - smoothstep(0.0, 0.020, (-d_badge).max(0.0)))
        * (1.0 - smoothstep(0.04, 0.56, y));
    bg = Color::rgba(1.0, 1.0, 1.0, rim_band * 0.32).over(bg);

    // Subtle dark bottom inner rim for depth
    let bot_rim = (1.0 - smoothstep(0.0, 0.018, (-d_badge).max(0.0)))
        * smoothstep(0.60, 0.94, y);
    bg = Color::rgba(0.04, 0.10, 0.28, bot_rim * 0.26).over(bg);

    // --- Floating frosted taskbar pill ---
    let pill_y = if small { 0.74 } else { cy + 0.232 };
    let pill_hx = if small { 0.315 } else { 0.296 };
    let pill_hy = if small { 0.080 } else { 0.064 };
    let pill_r = pill_hy;

    // Pill shadow
    let d_pill_sh = sd_rounded_box(x, y, 0.5, pill_y + 0.024, pill_hx, pill_hy, pill_r);
    let pill_sh_a = (1.0 - smoothstep(-0.008, 0.044, d_pill_sh)) * 0.34;
    bg = Color::rgba(0.03, 0.09, 0.26, pill_sh_a).over(bg);

    // Pill fill (frosted ice-white vertical gradient)
    let d_pill = sd_rounded_box(x, y, 0.5, pill_y, pill_hx, pill_hy, pill_r);
    let pill_mask = 1.0 - smoothstep(-aa, aa, d_pill);
    if pill_mask > 1e-5 {
        let pt = ((y - (pill_y - pill_hy)) / (2.0 * pill_hy)).clamp(0.0, 1.0);
        let pill_col = Color::hex(0xFFFFFF, pill_mask).lerp(Color::hex(0xDCEEFF, pill_mask), pt);
        bg = pill_col.over(bg);

        // Micro app indicators inside the floating taskbar pill for medium/large sizes
        if size >= 32 {
            let dot_hy = pill_hy * 0.33;
            let d_center = sd_rounded_box(x, y, 0.50, pill_y, 0.060, dot_hy, dot_hy);
            let d_left = sd_rounded_box(x, y, 0.378, pill_y, 0.024, dot_hy, dot_hy);
            let d_right = sd_rounded_box(x, y, 0.622, pill_y, 0.024, dot_hy, dot_hy);

            let c_mask = (1.0 - smoothstep(-aa, aa, d_center)) * pill_mask;
            let s_mask = (1.0 - smoothstep(-aa, aa, d_left.min(d_right))) * pill_mask;
            if c_mask > 1e-5 {
                bg = Color::hex(0x2563EB, c_mask * 0.86).over(bg);
            }
            if s_mask > 1e-5 {
                bg = Color::hex(0x60A5FA, s_mask * 0.68).over(bg);
            }
        }
    }

    // --- Secondary kinetic motion-echo chevron (momentum trail) ---
    if size >= 24 {
        let echo_peak = cy - 0.048;
        let d_echo = sd_chevron(x, y, echo_peak, 0.132, 0.112, 0.022);
        let echo_mask = 1.0 - smoothstep(-aa, aa, d_echo);
        if echo_mask > 1e-5 {
            let fade = 1.0 - smoothstep(0.04, 0.15, (x - 0.5).abs()) * 0.45;
            bg = Color::hex(0xA8E6FF, echo_mask * 0.48 * fade).over(bg);
        }
    }

    // --- Primary luminous upward glide chevron ---
    let chev_peak = if small { 0.255 } else { cy - 0.222 };
    let chev_hw = if small { 0.215 } else { 0.194 };
    let chev_drop = if small { 0.195 } else { 0.170 };
    let chev_rad = if small { 0.052 } else { 0.038 };

    // Soft cyan-white outer aura behind primary chevron
    let d_chev_raw = sd_chevron(x, y, chev_peak, chev_hw, chev_drop, chev_rad);
    if !small {
        let chev_glow = (1.0 - smoothstep(0.0, 0.070, d_chev_raw.max(0.0))) * 0.30;
        bg = Color::hex(0x7DD3FC, chev_glow).over(bg);
    }

    let chev_mask = 1.0 - smoothstep(-aa, aa, d_chev_raw);
    if chev_mask > 1e-5 {
        let ct = ((y - chev_peak) / chev_drop).clamp(0.0, 1.0);
        let chev_col = Color::hex(0xFFFFFF, chev_mask).lerp(Color::hex(0xC2ECFF, chev_mask), ct * 0.72);
        bg = chev_col.over(bg);
    }

    bg.a = badge_mask;
    bg.over(dst)
}

/// Renders an `size x size` RGBA8888 bitmap with 4x4 stratified supersampling.
pub fn render_rgba(size: u32) -> Vec<u8> {
    let mut out = vec![0u8; (size * size * 4) as usize];
    let samples = 4u32;
    let inv_n = 1.0 / (samples * samples) as f32;
    let inv_size = 1.0 / size as f32;

    for py in 0..size {
        for px in 0..size {
            let mut pr = 0.0f32;
            let mut pg = 0.0f32;
            let mut pb = 0.0f32;
            let mut pa = 0.0f32;

            for sy in 0..samples {
                for sx in 0..samples {
                    let u = (px as f32 + (sx as f32 + 0.5) / samples as f32) * inv_size;
                    let v = (py as f32 + (sy as f32 + 0.5) / samples as f32) * inv_size;
                    let c = sample_icon(u, v, size);
                    // Accumulate in premultiplied alpha to avoid dark halos
                    pr += c.r * c.a;
                    pg += c.g * c.a;
                    pb += c.b * c.a;
                    pa += c.a;
                }
            }

            pa *= inv_n;
            let idx = ((py * size + px) * 4) as usize;
            if pa > 1e-5 {
                let r = (pr * inv_n / pa).clamp(0.0, 1.0);
                let g = (pg * inv_n / pa).clamp(0.0, 1.0);
                let b = (pb * inv_n / pa).clamp(0.0, 1.0);
                out[idx] = (r * 255.0 + 0.5) as u8;
                out[idx + 1] = (g * 255.0 + 0.5) as u8;
                out[idx + 2] = (b * 255.0 + 0.5) as u8;
                out[idx + 3] = (pa.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    }
    out
}

/// Encodes an RGBA8888 buffer into a valid PNG byte stream (dependency-free).
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    assert_eq!(rgba.len(), (width * height * 4) as usize);
    let mut raw = Vec::with_capacity(((width * 4 + 1) * height) as usize);
    for y in 0..height {
        raw.push(0); // Filter type 0 (None)
        let row_start = (y * width * 4) as usize;
        raw.extend_from_slice(&rgba[row_start..row_start + (width * 4) as usize]);
    }

    // Wrap raw scanlines in an RFC 1950 zlib stream using uncompressed DEFLATE blocks.
    let mut zlib = Vec::with_capacity(raw.len() + 64);
    zlib.push(0x78); // CMF: deflate, 32K window
    zlib.push(0x01); // FLG: check bits
    let mut offset = 0usize;
    while offset < raw.len() {
        let chunk_len = (raw.len() - offset).min(65535);
        let is_final = offset + chunk_len == raw.len();
        zlib.push(if is_final { 0x01 } else { 0x00 });
        let len = chunk_len as u16;
        let nlen = !len;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&nlen.to_le_bytes());
        zlib.extend_from_slice(&raw[offset..offset + chunk_len]);
        offset += chunk_len;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 128);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // color type RGBA
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    write_png_chunk(&mut png, *b"IHDR", &ihdr);
    write_png_chunk(&mut png, *b"IDAT", &zlib);
    write_png_chunk(&mut png, *b"IEND", &[]);
    png
}

fn write_png_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(&kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in bytes {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// Encodes an RGBA8888 image as a bottom-up 32bpp BMP DIB + 1bpp AND mask for classic ICO frames.
fn encode_ico_dib(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mask_stride = ((size + 31) / 32) * 4;
    let mask_bytes = (mask_stride * size) as usize;
    let pixel_bytes = (size * size * 4) as usize;
    let mut dib = Vec::with_capacity(40 + pixel_bytes + mask_bytes);

    // BITMAPINFOHEADER (40 bytes)
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&(size as i32).to_le_bytes());
    dib.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // XOR + AND height
    dib.extend_from_slice(&1u16.to_le_bytes()); // planes
    dib.extend_from_slice(&32u16.to_le_bytes()); // bpp
    dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    dib.extend_from_slice(&((pixel_bytes + mask_bytes) as u32).to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());

    // Bottom-up BGRA pixels
    for y in (0..size).rev() {
        for x in 0..size {
            let i = ((y * size + x) * 4) as usize;
            dib.push(rgba[i + 2]);
            dib.push(rgba[i + 1]);
            dib.push(rgba[i]);
            dib.push(rgba[i + 3]);
        }
    }

    // Bottom-up 1bpp AND mask (1 = transparent where alpha == 0)
    for y in (0..size).rev() {
        let mut row = vec![0u8; mask_stride as usize];
        for x in 0..size {
            let a = rgba[((y * size + x) * 4 + 3) as usize];
            if a == 0 {
                row[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        dib.extend_from_slice(&row);
    }
    dib
}

/// Builds a complete multi-resolution Windows `.ico` file containing all [`ICO_SIZES`].
pub fn build_ico() -> Vec<u8> {
    let frames: Vec<(u32, Vec<u8>)> = ICO_SIZES
        .iter()
        .map(|&size| {
            let rgba = render_rgba(size);
            let data = if size >= 256 {
                encode_png(size, size, &rgba)
            } else {
                encode_ico_dib(size, &rgba)
            };
            (size, data)
        })
        .collect();

    let count = frames.len() as u16;
    let header_size = 6 + 16 * frames.len();
    let total_size: usize = header_size + frames.iter().map(|(_, d)| d.len()).sum::<usize>();
    let mut ico = Vec::with_capacity(total_size);

    // ICONDIR
    ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
    ico.extend_from_slice(&count.to_le_bytes());

    let mut offset = header_size as u32;
    for (size, data) in &frames {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        ico.push(dim); // width
        ico.push(dim); // height
        ico.push(0); // color count
        ico.push(0); // reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bit count
        ico.extend_from_slice(&(data.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }

    for (_, data) in frames {
        ico.extend_from_slice(&data);
    }
    ico
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_ico_and_png() {
        let ico = build_ico();
        // ICONDIR header: reserved=0, type=1, count=ICO_SIZES.len()
        assert_eq!(&ico[0..4], &[0, 0, 1, 0]);
        assert_eq!(u16::from_le_bytes([ico[4], ico[5]]) as usize, ICO_SIZES.len());
        assert!(ico.len() > 20_000);

        let rgba = render_rgba(256);
        let png = encode_png(256, 256, &rgba);
        assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n");

        if let Ok(path) = std::env::var("GLIDEBAR_DUMP_ICON_PREVIEW") {
            // Render a 640x320 contact sheet with light (left) and dark (right) backgrounds
            // showing 256px, 48px, 32px, and 16px icons side by side.
            let w = 640u32;
            let h = 320u32;
            let mut sheet = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    if x < w / 2 {
                        sheet[i..i + 4].copy_from_slice(&[243, 246, 251, 255]);
                    } else {
                        sheet[i..i + 4].copy_from_slice(&[17, 22, 34, 255]);
                    }
                }
            }
            let mut blit = |src_size: u32, dx: u32, dy: u32| {
                let buf = render_rgba(src_size);
                for sy in 0..src_size {
                    for sx in 0..src_size {
                        let si = ((sy * src_size + sx) * 4) as usize;
                        let di = (((dy + sy) * w + (dx + sx)) * 4) as usize;
                        let sa = buf[si + 3] as f32 / 255.0;
                        for c in 0..3 {
                            let fg = buf[si + c] as f32;
                            let bg = sheet[di + c] as f32;
                            sheet[di + c] = (fg * sa + bg * (1.0 - sa) + 0.5) as u8;
                        }
                        sheet[di + 3] = 255;
                    }
                }
            };
            // Light side
            blit(192, 32, 32);
            blit(64, 240, 32);
            blit(48, 248, 112);
            blit(32, 256, 176);
            blit(16, 264, 224);
            // Dark side
            blit(192, 352, 32);
            blit(64, 560, 32);
            blit(48, 568, 112);
            blit(32, 576, 176);
            blit(16, 584, 224);

            let sheet_png = encode_png(w, h, &sheet);
            if let Some(parent) = std::path::Path::new(&path).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(&path, sheet_png).unwrap();
        }
    }
}

