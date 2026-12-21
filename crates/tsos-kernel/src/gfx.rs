#![allow(dead_code)]
//! Real Graphics Engine Core (Phase 5 — Traksha OS / TSOS).
//! Double-buffered ARGB surface, Porter-Duff alpha blending, and dirty-rect tracking.
//! Developed by Tattvashila Labs — clean-room `#![no_std]` Rust.

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct DirtyRect {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize, // exclusive
    pub y1: usize, // exclusive
}

impl DirtyRect {
    pub const fn empty() -> Self {
        Self { x0: 0, y0: 0, x1: 0, y1: 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    pub fn include(&mut self, x: usize, y: usize, w: usize, h: usize) {
        if w == 0 || h == 0 {
            return;
        }
        let nx1 = x.saturating_add(w);
        let ny1 = y.saturating_add(h);
        if self.is_empty() {
            self.x0 = x;
            self.y0 = y;
            self.x1 = nx1;
            self.y1 = ny1;
        } else {
            if x < self.x0 { self.x0 = x; }
            if y < self.y0 { self.y0 = y; }
            if nx1 > self.x1 { self.x1 = nx1; }
            if ny1 > self.y1 { self.y1 = ny1; }
        }
    }

    pub fn clear(&mut self) {
        *self = Self::empty();
    }

    pub fn area(&self) -> usize {
        if self.is_empty() { 0 } else { (self.x1 - self.x0) * (self.y1 - self.y0) }
    }
}

/// Fast integer Porter-Duff "source-over" alpha blend (0x00RRGGBB).
#[inline]
pub fn alpha_blend(dst: u32, src: u32, alpha: u8) -> u32 {
    if alpha == 0 {
        return dst;
    }
    if alpha == 255 {
        return src & 0x00FF_FFFF;
    }
    let a = alpha as u32;
    let inv = 255 - a;
    let dr = (dst >> 16) & 0xFF;
    let dg = (dst >> 8) & 0xFF;
    let db = dst & 0xFF;
    let sr = (src >> 16) & 0xFF;
    let sg = (src >> 8) & 0xFF;
    let sb = src & 0xFF;
    let r = (sr * a + dr * inv + 127) / 255;
    let g = (sg * a + dg * inv + 127) / 255;
    let b = (sb * a + db * inv + 127) / 255;
    (r << 16) | (g << 8) | b
}

/// Clipped RAM Back-Buffer Surface for flicker-free compositing.
pub struct Surface<'a> {
    pub width: usize,
    pub height: usize,
    pub buf: &'a mut [u32],
    pub dirty: DirtyRect,
}

impl<'a> Surface<'a> {
    pub fn new(width: usize, height: usize, buf: &'a mut [u32]) -> Self {
        Self { width, height, buf, dirty: DirtyRect::empty() }
    }

    #[inline]
    pub fn put_pixel_alpha(&mut self, x: usize, y: usize, color: u32, alpha: u8) {
        if x >= self.width || y >= self.height {
            return;
        }
        let idx = y * self.width + x;
        if idx >= self.buf.len() {
            return;
        }
        self.buf[idx] = alpha_blend(self.buf[idx], color, alpha);
        self.dirty.include(x, y, 1, 1);
    }

    pub fn fill_rect_alpha(&mut self, x: usize, y: usize, w: usize, h: usize, color: u32, alpha: u8) {
        if x >= self.width || y >= self.height || w == 0 || h == 0 {
            return;
        }
        let x1 = x.saturating_add(w).min(self.width);
        let y1 = y.saturating_add(h).min(self.height);
        for py in y..y1 {
            let row = py * self.width;
            for px in x..x1 {
                let idx = row + px;
                if idx < self.buf.len() {
                    self.buf[idx] = alpha_blend(self.buf[idx], color, alpha);
                }
            }
        }
        self.dirty.include(x, y, x1 - x, y1 - y);
    }

    /// Blit only the dirty region to a linear 32-bpp framebuffer (pitch in pixels).
    pub unsafe fn present_dirty(&mut self, fb: *mut u32, fb_width: usize, fb_height: usize, fb_stride_px: usize) -> usize {
        if self.dirty.is_empty() {
            return 0;
        }
        let x0 = self.dirty.x0.min(self.width).min(fb_width);
        let y0 = self.dirty.y0.min(self.height).min(fb_height);
        let x1 = self.dirty.x1.min(self.width).min(fb_width);
        let y1 = self.dirty.y1.min(self.height).min(fb_height);
        let mut pixels = 0usize;
        for py in y0..y1 {
            let src_row = py * self.width;
            let dst_row = py * fb_stride_px;
            for px in x0..x1 {
                fb.add(dst_row + px).write_volatile(self.buf[src_row + px]);
                pixels += 1;
            }
        }
        self.dirty.clear();
        pixels
    }
}

/// Pure self-test validating alpha blending, bounds clipping, and dirty-rect tracking.
pub fn self_test() -> (bool, usize, u32) {
    let mid = alpha_blend(0x00_00_00, 0xFF_FF_FF, 128);
    let blend_ok = mid == 0x80_80_80
        && alpha_blend(0x11_22_33, 0xAA_BB_CC, 0) == 0x11_22_33
        && alpha_blend(0x11_22_33, 0xAA_BB_CC, 255) == 0xAA_BB_CC;

    let mut scratch = [0x00_10_20_30u32; 64 * 32];
    let mut surf = Surface::new(64, 32, &mut scratch);
    surf.fill_rect_alpha(10, 8, 12, 6, 0x00_F5_9E_0B, 128);
    // Out-of-bounds draw must safely clip
    surf.fill_rect_alpha(60, 28, 20, 20, 0x00_FF_FF_FF, 255);
    let area = surf.dirty.area();
    let ok = blend_ok && !surf.dirty.is_empty() && surf.dirty.x1 == 64 && surf.dirty.y1 == 32;
    (ok, area, mid)
}

/// Axis-aligned pixel rectangle for clipped compositing & dirty-region tracking.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct BlitRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Blends `fg` over `bg` RGB888 (`0x00RRGGBB`) using integer `alpha` (`0..=255`).
pub fn blend_rgb888(fg: u32, bg: u32, alpha: u8) -> u32 {
    if alpha == 0 {
        return bg & 0x00FF_FFFF;
    }
    if alpha == 255 {
        return fg & 0x00FF_FFFF;
    }
    let a = alpha as u32;
    let inv = 255u32 - a;
    let fr = (fg >> 16) & 0xFF;
    let fg_c = (fg >> 8) & 0xFF;
    let fb = fg & 0xFF;
    let br = (bg >> 16) & 0xFF;
    let bg_c = (bg >> 8) & 0xFF;
    let bb = bg & 0xFF;
    let r = (fr * a + br * inv + 127) / 255;
    let g = (fg_c * a + bg_c * inv + 127) / 255;
    let b = (fb * a + bb * inv + 127) / 255;
    (r << 16) | (g << 8) | b
}

/// Clips a signed blit rectangle safely against a `(fb_w, fb_h)` framebuffer.
pub fn clamp_blit_rect(x: i32, y: i32, w: u32, h: u32, fb_w: u32, fb_h: u32) -> Option<BlitRect> {
    if w == 0 || h == 0 || fb_w == 0 || fb_h == 0 {
        return None;
    }
    let x0 = x.max(0) as u64;
    let y0 = y.max(0) as u64;
    let x1 = (x as i64 + w as i64).clamp(0, fb_w as i64) as u64;
    let y1 = (y as i64 + h as i64).clamp(0, fb_h as i64) as u64;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(BlitRect {
        x: x0 as u32,
        y: y0 as u32,
        w: (x1 - x0) as u32,
        h: (y1 - y0) as u32,
    })
}

/// Computes the minimal bounding rectangle covering both dirty regions `a` and `b`.
pub fn damage_union(a: BlitRect, b: BlitRect) -> BlitRect {
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = a.x.saturating_add(a.w).max(b.x.saturating_add(b.w));
    let y1 = a.y.saturating_add(a.h).max(b.y.saturating_add(b.h));
    BlitRect {
        x: x0,
        y: y0,
        w: x1.saturating_sub(x0),
        h: y1.saturating_sub(y0),
    }
}

/// Self-test for RGB888 alpha blending, framebuffer blit clipping & damage-region union.
pub fn gfx_abi_self_test() -> bool {
    let ok_blend = blend_rgb888(0x00FF_0000, 0x0000_00FF, 0) == 0x0000_00FF
        && blend_rgb888(0x00FF_0000, 0x0000_00FF, 255) == 0x00FF_0000
        && blend_rgb888(0x00FF_0000, 0x0000_0000, 128) == 0x0080_0000;

    let ok_clip = clamp_blit_rect(-10, 5, 30, 20, 1280, 720)
        == Some(BlitRect { x: 0, y: 5, w: 20, h: 20 })
        && clamp_blit_rect(1270, 710, 50, 50, 1280, 720)
            == Some(BlitRect { x: 1270, y: 710, w: 10, h: 10 })
        && clamp_blit_rect(-50, 0, 20, 20, 1280, 720).is_none();

    let u = damage_union(
        BlitRect { x: 10, y: 20, w: 30, h: 40 },
        BlitRect { x: 25, y: 10, w: 50, h: 30 },
    );
    let ok_union = u == BlitRect { x: 10, y: 10, w: 65, h: 50 };

    ok_blend && ok_clip && ok_union
}

/// Computes a deterministic IEEE CRC-32 fingerprint for a compositor damage rectangle.
pub fn damage_rect_crc32(rect: BlitRect) -> u32 {
    let mut raw = [0u8; 16];
    raw[0..4].copy_from_slice(&(rect.x as i32).to_le_bytes());
    raw[4..8].copy_from_slice(&(rect.y as i32).to_le_bytes());
    raw[8..12].copy_from_slice(&(rect.w as u32).to_le_bytes());
    raw[12..16].copy_from_slice(&(rect.h as u32).to_le_bytes());
    tsos_identity::crc32_ieee(&raw)
}

/// Self-test proving `gfx.rs` fingerprints dirty rects deterministically via `tsos_identity::crc32_ieee`.
pub fn gfx_dirty_digest_self_test() -> bool {
    let r1 = BlitRect { x: 10, y: 20, w: 300, h: 120 };
    let r2 = BlitRect { x: 10, y: 20, w: 301, h: 120 };
    damage_rect_crc32(r1) == damage_rect_crc32(r1)
        && damage_rect_crc32(r1) != damage_rect_crc32(r2)
}


/// Alpha-blits a `src_w x src_h` RGB888 buffer onto `dst` at signed coordinates `(dst_x, dst_y)`
/// with strict clipping via `clamp_blit_rect` and `blend_rgb888`. Returns the damaged `BlitRect`.
pub fn blit_alpha_clipped(
    dst: &mut [u32],
    dst_w: u32,
    dst_h: u32,
    src: &[u32],
    src_w: u32,
    src_h: u32,
    dst_x: i32,
    dst_y: i32,
    alpha: u8,
) -> Option<BlitRect> {
    let dst_need = (dst_w as usize).checked_mul(dst_h as usize)?;
    let src_need = (src_w as usize).checked_mul(src_h as usize)?;
    if dst.len() < dst_need || src.len() < src_need {
        return None;
    }
    let clipped = clamp_blit_rect(dst_x, dst_y, src_w, src_h, dst_w, dst_h)?;
    let sx_off = (clipped.x as i32 - dst_x).max(0) as u32;
    let sy_off = (clipped.y as i32 - dst_y).max(0) as u32;

    for row in 0..clipped.h {
        let dy = (clipped.y + row) as usize;
        let sy = (sy_off + row) as usize;
        for col in 0..clipped.w {
            let dx = (clipped.x + col) as usize;
            let sx = (sx_off + col) as usize;
            let d_idx = dy * dst_w as usize + dx;
            let s_idx = sy * src_w as usize + sx;
            dst[d_idx] = blend_rgb888(src[s_idx], dst[d_idx], alpha);
        }
    }
    Some(clipped)
}

/// Live self-test verifying negative-origin clipping, alpha blending, and OOB rejection.
pub fn gfx_blit_clipped_self_test() -> bool {
    let mut dst = [0x0000_0000u32; 16]; // 4x4
    let src = [0x00FF_0000u32; 4];      // 2x2 red
    let Some(rect) = blit_alpha_clipped(&mut dst, 4, 4, &src, 2, 2, -1, -1, 255) else {
        return false;
    };
    let ok_rect = rect.x == 0 && rect.y == 0 && rect.w == 1 && rect.h == 1;
    let ok_px = dst[0] == 0x00FF_0000 && dst[1] == 0 && dst[4] == 0;
    let ok_oob = blit_alpha_clipped(&mut dst, 4, 4, &src, 2, 2, 10, 10, 255).is_none();
    ok_rect && ok_px && ok_oob
}


/// Renders a smooth integer-only horizontal RGB gradient (`0x00RRGGBB`) into `dst`
/// using `alpha_blend`, with zero floating-point math.
pub fn fill_gradient_row(dst: &mut [u32], c_start: u32, c_end: u32) {
    let n = dst.len();
    if n == 0 {
        return;
    }
    if n == 1 {
        dst[0] = c_start & 0x00FF_FFFF;
        return;
    }
    let last = n - 1;
    let mut i = 0;
    while i < n {
        let t = ((i * 255) / last) as u8;
        dst[i] = alpha_blend(c_start, c_end, t);
        i += 1;
    }
}

pub fn gfx_gradient_row_self_test() -> bool {
    let mut single = [0u32; 1];
    fill_gradient_row(&mut single, 0x00112233, 0x00DDEEFF);
    let mut row = [0u32; 5];
    fill_gradient_row(&mut row, 0x0000_0000, 0x00FF_FFFF);
    let mut empty: [u32; 0] = [];
    fill_gradient_row(&mut empty, 0, 0x00FF_FFFF);
    single[0] == 0x00112233
        && row[0] == 0x0000_0000
        && row[4] == 0x00FF_FFFF
        && row[2] > row[1]
        && row[3] > row[2]
}


/// Computes approximate ITU-R BT.601 luma (`0..=255`) for `0x00RRGGBB` using integer math.
pub fn gfx_rgb_luma_u8(rgb: u32) -> u8 {
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    ((77 * r + 150 * g + 29 * b) >> 8) as u8
}

pub fn gfx_luma_self_test() -> bool {
    gfx_rgb_luma_u8(0x0000_0000) == 0
        && gfx_rgb_luma_u8(0x00FF_FFFF) == 255
        && gfx_rgb_luma_u8(0x0000_FF00) > gfx_rgb_luma_u8(0x0000_00FF)
}


/// Packs 8-bit channels into a `0xAARRGGBB` pixel value.
pub fn gfx_pack_argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

pub fn gfx_pack_argb_self_test() -> bool {
    gfx_pack_argb(0xFF, 0x11, 0x22, 0x33) == 0xFF11_2233
        && gfx_pack_argb(0x00, 0x00, 0x00, 0x00) == 0x0000_0000
        && gfx_pack_argb(0x80, 0xFF, 0x00, 0xAA) == 0x80FF_00AA
}


/// Clamps a signed color channel component into the valid 8-bit range (`0..=255`).
pub fn gfx_clamp_channel_u8(val: i32) -> u8 {
    val.clamp(0, 255) as u8
}

pub fn gfx_channel_clamp_self_test() -> bool {
    gfx_clamp_channel_u8(-10) == 0
        && gfx_clamp_channel_u8(0) == 0
        && gfx_clamp_channel_u8(128) == 128
        && gfx_clamp_channel_u8(300) == 255
}


/// Extracts the 8-bit alpha channel from a packed `0xAARRGGBB` pixel.
pub fn gfx_unpack_alpha_u8(argb: u32) -> u8 {
    (argb >> 24) as u8
}

pub fn gfx_unpack_alpha_self_test() -> bool {
    gfx_unpack_alpha_u8(0xFF112233) == 0xFF
        && gfx_unpack_alpha_u8(0x80AABBCC) == 0x80
        && gfx_unpack_alpha_u8(0x00FFFFFF) == 0x00
}
