use core::fmt;
use core::sync::atomic::{AtomicPtr, Ordering};

#[repr(C)]
struct FramebufferRequest {
    id: [u64; 4],
    revision: u64,
    response: AtomicPtr<FramebufferResponse>,
}

#[repr(C)]
struct FramebufferResponse {
    revision: u64,
    framebuffer_count: u64,
    framebuffers: *const *const Framebuffer,
}

#[repr(C)]
struct Framebuffer {
    address: *mut u8,
    width: u64,
    height: u64,
    pitch: u64,
    bpp: u16,
}

#[used]
#[link_section = ".requests"]
static FB_REQUEST: FramebufferRequest = FramebufferRequest {
    id: [
        0xc7b1dd30df4c8b88,
        0x0a82e883a194f07b,
        0x9d5827dcd881dd75,
        0xa3148604f6fab11b,
    ],
    revision: 0,
    response: AtomicPtr::new(core::ptr::null_mut()),
};

// Clean-room 5x7 font (ASCII 0x20..=0x5F; lowercase maps to uppercase)
static FONT_5X7: [[u8; 7]; 64] = [
    [0x00,0x00,0x00,0x00,0x00,0x00,0x00], // ' '
    [0x04,0x04,0x04,0x04,0x04,0x00,0x04], // '!'
    [0x0A,0x0A,0x00,0x00,0x00,0x00,0x00], // '"'
    [0x0A,0x1F,0x0A,0x0A,0x1F,0x0A,0x00], // '#'
    [0x04,0x0F,0x14,0x0E,0x05,0x1E,0x04], // '$'
    [0x18,0x19,0x02,0x04,0x08,0x13,0x03], // '%'
    [0x08,0x14,0x14,0x08,0x15,0x12,0x0D], // '&'
    [0x04,0x04,0x08,0x00,0x00,0x00,0x00], // '''
    [0x02,0x04,0x08,0x08,0x08,0x04,0x02], // '('
    [0x08,0x04,0x02,0x02,0x02,0x04,0x08], // ')'
    [0x00,0x0A,0x04,0x1F,0x04,0x0A,0x00], // '*'
    [0x00,0x04,0x04,0x1F,0x04,0x04,0x00], // '+'
    [0x00,0x00,0x00,0x00,0x00,0x04,0x08], // ','
    [0x00,0x00,0x00,0x1F,0x00,0x00,0x00], // '-'
    [0x00,0x00,0x00,0x00,0x00,0x04,0x00], // '.'
    [0x01,0x02,0x02,0x04,0x08,0x08,0x10], // '/'
    [0x0E,0x11,0x13,0x15,0x19,0x11,0x0E], // '0'
    [0x04,0x0C,0x04,0x04,0x04,0x04,0x0E], // '1'
    [0x0E,0x11,0x01,0x06,0x08,0x10,0x1F], // '2'
    [0x1F,0x02,0x04,0x06,0x01,0x11,0x0E], // '3'
    [0x02,0x06,0x0A,0x12,0x1F,0x02,0x02], // '4'
    [0x1F,0x10,0x1E,0x01,0x01,0x11,0x0E], // '5'
    [0x06,0x08,0x10,0x1E,0x11,0x11,0x0E], // '6'
    [0x1F,0x01,0x02,0x04,0x08,0x08,0x08], // '7'
    [0x0E,0x11,0x11,0x0E,0x11,0x11,0x0E], // '8'
    [0x0E,0x11,0x11,0x0F,0x01,0x02,0x0C], // '9'
    [0x00,0x00,0x04,0x00,0x00,0x04,0x00], // ':'
    [0x00,0x00,0x04,0x00,0x00,0x04,0x08], // ';'
    [0x02,0x04,0x08,0x10,0x08,0x04,0x02], // '<'
    [0x00,0x00,0x1F,0x00,0x1F,0x00,0x00], // '='
    [0x08,0x04,0x02,0x01,0x02,0x04,0x08], // '>'
    [0x0E,0x11,0x01,0x06,0x04,0x00,0x04], // '?'
    [0x0E,0x11,0x17,0x15,0x17,0x10,0x0E], // '@'
    [0x0E,0x11,0x11,0x1F,0x11,0x11,0x11], // 'A'
    [0x1E,0x11,0x11,0x1E,0x11,0x11,0x1E], // 'B'
    [0x0E,0x11,0x10,0x10,0x10,0x11,0x0E], // 'C'
    [0x1E,0x11,0x11,0x11,0x11,0x11,0x1E], // 'D'
    [0x1F,0x10,0x10,0x1E,0x10,0x10,0x1F], // 'E'
    [0x1F,0x10,0x10,0x1E,0x10,0x10,0x10], // 'F'
    [0x0E,0x11,0x10,0x17,0x11,0x11,0x0F], // 'G'
    [0x11,0x11,0x11,0x1F,0x11,0x11,0x11], // 'H'
    [0x0E,0x04,0x04,0x04,0x04,0x04,0x0E], // 'I'
    [0x07,0x02,0x02,0x02,0x02,0x12,0x0C], // 'J'
    [0x11,0x12,0x14,0x18,0x14,0x12,0x11], // 'K'
    [0x10,0x10,0x10,0x10,0x10,0x10,0x1F], // 'L'
    [0x11,0x1B,0x15,0x15,0x11,0x11,0x11], // 'M'
    [0x11,0x19,0x15,0x13,0x11,0x11,0x11], // 'N'
    [0x0E,0x11,0x11,0x11,0x11,0x11,0x0E], // 'O'
    [0x1E,0x11,0x11,0x1E,0x10,0x10,0x10], // 'P'
    [0x0E,0x11,0x11,0x11,0x15,0x12,0x0D], // 'Q'
    [0x1E,0x11,0x11,0x1E,0x14,0x12,0x11], // 'R'
    [0x0E,0x11,0x10,0x0E,0x01,0x11,0x0E], // 'S'
    [0x1F,0x04,0x04,0x04,0x04,0x04,0x04], // 'T'
    [0x11,0x11,0x11,0x11,0x11,0x11,0x0E], // 'U'
    [0x11,0x11,0x11,0x11,0x11,0x0A,0x04], // 'V'
    [0x11,0x11,0x11,0x15,0x15,0x1B,0x11], // 'W'
    [0x11,0x11,0x0A,0x04,0x0A,0x11,0x11], // 'X'
    [0x11,0x11,0x0A,0x04,0x04,0x04,0x04], // 'Y'
    [0x1F,0x01,0x02,0x04,0x08,0x10,0x1F], // 'Z'
    [0x0E,0x08,0x08,0x08,0x08,0x08,0x0E], // '['
    [0x10,0x08,0x08,0x04,0x02,0x02,0x01], // '\'
    [0x0E,0x02,0x02,0x02,0x02,0x02,0x0E], // ']'
    [0x04,0x0A,0x11,0x00,0x00,0x00,0x00], // '^'
    [0x00,0x00,0x00,0x00,0x00,0x00,0x1F], // '_'
];

#[allow(dead_code)]
#[derive(Copy, Clone)]
pub struct DashboardState {
    pub pci_count: usize,
    pub nvme_count: usize,
    pub nvme_id_ok: bool,
    pub xhci_count: usize,
    pub usb_connected: usize,
    pub has_wifi: bool,
    pub has_audio: bool,
    pub has_sd: bool,
    pub nist_ok: bool,
    pub tsvm_ok: usize,
    pub net_up: bool,
}


static LAST_DASH_VALID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static mut LAST_DASH: DashboardState = DashboardState {
    pci_count: 0, nvme_count: 0, nvme_id_ok: false, xhci_count: 0, usb_connected: 0,
    has_wifi: false, has_audio: false, has_sd: false, nist_ok: false, tsvm_ok: 0, net_up: false,
};

pub struct FbConsole {
    base: *mut u8,
    width: usize,
    height: usize,
    pitch: usize,
    bpp: u16,
    col: usize,
    row: usize,
    fg: u32,
    bg: u32,
    dashboard_active: bool,
}

#[allow(dead_code)]
impl FbConsole {
    pub fn init() -> Option<Self> {
        let resp_ptr = FB_REQUEST.response.load(Ordering::Acquire);
        if resp_ptr.is_null() {
            return None;
        }
        unsafe {
            let resp = &*resp_ptr;
            if resp.framebuffer_count == 0 || resp.framebuffers.is_null() {
                return None;
            }
            let fb = &*(*resp.framebuffers);
            if fb.address.is_null() || fb.bpp != 32 {
                return None;
            }
            let mut con = Self {
                base: fb.address,
                width: fb.width as usize,
                height: fb.height as usize,
                pitch: fb.pitch as usize,
                bpp: fb.bpp,
                col: 2,
                row: 5,
                fg: 0xE2E8F0,
                bg: 0x0B1020,
                dashboard_active: false,
            };
            con.clear();
            con.draw_header();
            Some(con)
        }
    }

    pub const fn width(&self) -> usize { self.width }
    pub const fn height(&self) -> usize { self.height }

    pub fn clear(&mut self) {
        self.fill_rect(0, 0, self.width, self.height, self.bg);
        self.col = 2;
        self.row = 5;
    }

    fn draw_header(&mut self) {
        self.fill_rect(0, 0, self.width, 48, 0x162038);
        self.fill_rect(0, 48, self.width, 3, 0xF59E0B);
        self.draw_str_at(20, 16, "TRAKSHA OS (TSOS) - DEVELOPED BY TATTVASHILA LABS", 0xF59E0B, 0x162038, 2);
    }

    fn fill_rect(&self, x: usize, y: usize, w: usize, h: usize, color: u32) {
        if self.bpp != 32 {
            return;
        }
        let max_y = core::cmp::min(y + h, self.height);
        let max_x = core::cmp::min(x + w, self.width);
        for py in y..max_y {
            let row_ptr = (self.base as usize + py * self.pitch) as *mut u32;
            for px in x..max_x {
                unsafe { row_ptr.add(px).write_volatile(color) };
            }
        }
    }

    fn draw_str_at(&self, mut x: usize, y: usize, s: &str, fg: u32, bg: u32, scale: usize) {
        for b in s.bytes() {
            self.draw_glyph(x, y, b, fg, bg, scale);
            x += 6 * scale;
        }
    }

    fn draw_glyph(&self, x: usize, y: usize, byte: u8, fg: u32, bg: u32, scale: usize) {
        let up = if byte >= b'a' && byte <= b'z' { byte - 32 } else { byte };
        let idx = if up >= 0x20 && up <= 0x5F { (up - 0x20) as usize } else { 0 };
        let glyph = FONT_5X7[idx];
        for (gy, &row_bits) in glyph.iter().enumerate() {
            for gx in 0..5 {
                let on = (row_bits >> (4 - gx)) & 1 == 1;
                let color = if on { fg } else { bg };
                self.fill_rect(x + gx * scale, y + gy * scale, scale, scale, color);
            }
        }
    }

    /// Blits a validated 1-bit MSB-first `TSOSTIL1` tile with transparent background and
    /// strict framebuffer/pitch clipping (no full-screen redraw, zero panics).
    #[allow(dead_code)]
    pub fn blit_tile_1bit(
        &self,
        dst_x: usize,
        dst_y: usize,
        tile: &tsos_core::tiles::TileRef<'_>,
        fg_color: u32,
    ) {
        if self.base.is_null() || self.bpp != 32 || dst_x >= self.width || dst_y >= self.height {
            return;
        }
        let draw_w = (tile.width as usize).min(self.width - dst_x);
        let draw_h = (tile.height as usize).min(self.height - dst_y);
        for ty in 0..draw_h {
            let py = dst_y + ty;
            let Some(row_off) = py.checked_mul(self.pitch) else {
                return;
            };
            let Some(row_addr) = (self.base as usize).checked_add(row_off) else {
                return;
            };
            for tx in 0..draw_w {
                if tile.pixel(tx as u16, ty as u16) {
                    let px = dst_x + tx;
                    let Some(col_off) = px.checked_mul(4) else {
                        return;
                    };
                    let Some(col_end) = col_off.checked_add(4) else {
                        return;
                    };
                    if col_end > self.pitch {
                        break;
                    }
                    unsafe {
                        ((row_addr + col_off) as *mut u32).write_volatile(fg_color);
                    }
                }
            }
        }
    }

    fn fill_round_rect(&self, x: usize, y: usize, w: usize, h: usize, r: usize, color: u32) {
        if w < r * 2 || h < r * 2 {
            self.fill_rect(x, y, w, h, color);
            return;
        }
        self.fill_rect(x + r, y, w - r * 2, h, color);
        self.fill_rect(x, y + r, r, h - r * 2, color);
        self.fill_rect(x + w - r, y + r, r, h - r * 2, color);
        let rr = (r * r) as isize;
        for dy in 0..r {
            for dx in 0..r {
                let ddx = (r - 1 - dx) as isize;
                let ddy = (r - 1 - dy) as isize;
                if ddx * ddx + ddy * ddy <= rr {
                    self.fill_rect(x + dx, y + dy, 1, 1, color);
                    self.fill_rect(x + w - 1 - dx, y + dy, 1, 1, color);
                    self.fill_rect(x + dx, y + h - 1 - dy, 1, 1, color);
                    self.fill_rect(x + w - 1 - dx, y + h - 1 - dy, 1, 1, color);
                }
            }
        }
    }

    fn draw_card(&self, x: usize, y: usize, w: usize, h: usize, accent: u32) {
        let border = 0x24324B;
        let surface = 0x131C31;
        self.fill_round_rect(x, y, w, h, 10, border);
        self.fill_round_rect(x + 1, y + 1, w.saturating_sub(2), h.saturating_sub(2), 9, surface);
        self.fill_rect(x + 12, y + 1, w.saturating_sub(24), 3, accent);
    }

    fn draw_badge(&self, x: usize, y: usize, label: &str, bg: u32, fg: u32, scale: usize) {
        let tw = label.len() * 6 * scale;
        let bw = tw + 20;
        let bh = 7 * scale + 12;
        self.fill_round_rect(x, y, bw, bh, 6, bg);
        self.draw_str_at(x + 10, y + 6, label, fg, bg, scale);
    }

    fn draw_bar(&self, x: usize, y: usize, w: usize, h: usize, pct: usize, fill: u32) {
        let track = 0x1E293B;
        self.fill_round_rect(x, y, w, h, h / 2, track);
        let fw = (w * pct.min(100)) / 100;
        if fw >= h {
            self.fill_round_rect(x, y, fw, h, h / 2, fill);
        }
    }

    fn draw_emblem(&self, cx: usize, cy: usize, size: usize) {
        // Native geometric Traksha diamond-shield mark in Sovereign Amber
        let amber = 0xF59E0B;
        let core = 0x0B1020;
        let light = 0xFDE68A;
        for dy in 0..=size {
            let span = size - dy;
            self.fill_rect(cx.saturating_sub(span), cy + dy, span * 2 + 1, 1, amber);
            self.fill_rect(cx.saturating_sub(span), cy.saturating_sub(dy), span * 2 + 1, 1, amber);
        }
        let inner = size * 55 / 100;
        for dy in 0..=inner {
            let span = inner - dy;
            self.fill_rect(cx.saturating_sub(span), cy + dy, span * 2 + 1, 1, core);
            self.fill_rect(cx.saturating_sub(span), cy.saturating_sub(dy), span * 2 + 1, 1, core);
        }
        let spark = (size * 22 / 100).max(2);
        self.fill_rect(cx.saturating_sub(spark), cy.saturating_sub(spark), spark * 2 + 1, spark * 2 + 1, light);
    }

    fn draw_u32_str(&self, x: usize, y: usize, mut n: usize, fg: u32, bg: u32, scale: usize) {
        let mut buf = [b'0'; 12];
        let mut idx = 12;
        if n == 0 {
            self.draw_str_at(x, y, "0", fg, bg, scale);
            return;
        }
        while n > 0 && idx > 0 {
            idx -= 1;
            buf[idx] = b'0' + (n % 10) as u8;
            n /= 10;
        }
        if let Ok(s) = core::str::from_utf8(&buf[idx..]) {
            self.draw_str_at(x, y, s, fg, bg, scale);
        }
    }

    pub fn redraw_desktop(&mut self) -> bool {
        if !LAST_DASH_VALID.load(core::sync::atomic::Ordering::Acquire) {
            return false;
        }
        let snap = unsafe { LAST_DASH };
        self.render_dashboard(&snap);
        true
    }

    pub fn redraw_term_input(&mut self) -> bool {
        if !LAST_DASH_VALID.load(core::sync::atomic::Ordering::Acquire) {
            return false;
        }
        unsafe { crate::desktop::render_term_input(self.base as *mut u32, self.width, self.height, self.pitch) }
    }

    pub fn redraw_kiosk_header(&mut self) -> bool {
        if !LAST_DASH_VALID.load(core::sync::atomic::Ordering::Acquire) {
            return false;
        }
        unsafe { crate::desktop::render_kiosk_header(self.base as *mut u32, self.width, self.height, self.pitch) }
    }

    pub fn redraw_checkin_modal(&mut self) -> bool {
        if !LAST_DASH_VALID.load(core::sync::atomic::Ordering::Acquire) {
            return false;
        }
        unsafe { crate::desktop::render_checkin_modal(self.base as *mut u32, self.width, self.height, self.pitch) }
    }

    pub fn update_cursor_fast(&mut self) {
        let w = self.width();
        let h = self.height();
        let stride = self.pitch / 4;
        let fb_base = self.base;
        if fb_base.is_null() || w == 0 || h == 0 { return; }
        unsafe {
            crate::desktop::cursor_move_fast(fb_base as *mut u32, w, h, stride);
        }
    }

    pub fn redraw_kiosk_fast(&mut self) -> bool {
        if !LAST_DASH_VALID.load(core::sync::atomic::Ordering::Acquire) {
            return false;
        }
        if !crate::vault::is_kiosk_active() {
            return false;
        }
        let snap = unsafe { LAST_DASH };
        unsafe { crate::desktop::render_kiosk_fast(self.base as *mut u32, self.width, self.height, self.pitch, &snap) };
        true
    }

    pub fn redraw_app_fast(&mut self) -> bool {
        if !LAST_DASH_VALID.load(core::sync::atomic::Ordering::Acquire) {
            return false;
        }
                let snap = unsafe { LAST_DASH };
        unsafe { crate::desktop::render_app_fast(self.base as *mut u32, self.width, self.height, self.pitch, &snap) };
        true
    }

    pub fn render_dashboard(&mut self, s: &DashboardState) {
        unsafe { LAST_DASH = *s; }
        LAST_DASH_VALID.store(true, core::sync::atomic::Ordering::Release);
        crate::wm::mark_redrawn();
        self.dashboard_active = true;
        unsafe {
            crate::desktop::render(self.base as *mut u32, self.width, self.height, self.pitch, s);
        }
    }

    pub fn write_byte(&mut self, byte: u8) {
        if self.dashboard_active || crate::vault::is_kiosk_active() {
            return;
        }
        let scale = 2;
        let char_w = 6 * scale;
        let char_h = 9 * scale;
        let max_cols = (self.width / char_w).saturating_sub(2);
        let max_rows = self.height / char_h;

        match byte {
            b'\n' => {
                self.col = 2;
                self.row += 1;
            }
            b'\r' => {}
            0x08 => {
                if self.col > 2 {
                    self.col -= 1;
                    self.draw_glyph(self.col * char_w, self.row * char_h, b' ', self.fg, self.bg, scale);
                }
            }
            _ => {
                self.draw_glyph(self.col * char_w, self.row * char_h, byte, self.fg, self.bg, scale);
                self.col += 1;
                if self.col >= max_cols {
                    self.col = 2;
                    self.row += 1;
                }
            }
        }

        if self.row >= max_rows {
            self.clear();
            self.draw_header();
        }
    }
}

impl fmt::Write for FbConsole {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            self.write_byte(b);
        }
        Ok(())
    }
}

/// Computes the checked byte offset of `(x, y)` inside a linear framebuffer.
pub fn fb_pixel_offset(x: u32, y: u32, width: u32, height: u32, pitch_bytes: u32, bpp: u8) -> Option<usize> {
    if x >= width || y >= height || bpp == 0 || bpp % 8 != 0 {
        return None;
    }
    let bytes_per_px = (bpp / 8) as usize;
    let row = (y as usize).checked_mul(pitch_bytes as usize)?;
    let col = (x as usize).checked_mul(bytes_per_px)?;
    if col.checked_add(bytes_per_px)? > (pitch_bytes as usize) {
        return None;
    }
    row.checked_add(col)
}

/// Packs `(r, g, b)` into a 32-bit linear framebuffer pixel according to `is_bgr`.
pub fn pack_pixel_32(r: u8, g: u8, b: u8, is_bgr: bool) -> u32 {
    if is_bgr {
        ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
    } else {
        ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
    }
}

/// Unpacks a 32-bit pixel back into `(r, g, b)` according to `is_bgr`.
pub fn unpack_rgb888(px: u32, is_bgr: bool) -> (u8, u8, u8) {
    let hi = ((px >> 16) & 0xFF) as u8;
    let mid = ((px >> 8) & 0xFF) as u8;
    let lo = (px & 0xFF) as u8;
    if is_bgr { (lo, mid, hi) } else { (hi, mid, lo) }
}

/// Self-test for framebuffer byte-offset bounds & RGB/BGR round-trip pixel packing.
pub fn fb_abi_self_test() -> bool {
    // 1280x720x32bpp with padded pitch=5248 bytes
    let ok_off = fb_pixel_offset(0, 0, 1280, 720, 5248, 32) == Some(0)
        && fb_pixel_offset(10, 2, 1280, 720, 5248, 32) == Some(2 * 5248 + 40)
        && fb_pixel_offset(1280, 0, 1280, 720, 5248, 32).is_none()
        && fb_pixel_offset(0, 720, 1280, 720, 5248, 32).is_none()
        && fb_pixel_offset(5, 0, 10, 10, 16, 32).is_none(); // column exceeds pitch

    let px_rgb = pack_pixel_32(0x12, 0x34, 0x56, false);
    let px_bgr = pack_pixel_32(0x12, 0x34, 0x56, true);
    let ok_pack = px_rgb == 0x0012_3456
        && px_bgr == 0x0056_3412
        && unpack_rgb888(px_rgb, false) == (0x12, 0x34, 0x56)
        && unpack_rgb888(px_bgr, true) == (0x12, 0x34, 0x56);

    ok_off && ok_pack
}

/// Returns an overflow-safe `AddrSpan` covering a framebuffer of `height * pitch` bytes.
pub const fn fb_surface_span_safe(base: u64, height: u32, pitch: u32) -> Option<tsos_identity::AddrSpan> {
    if base == 0 {
        return None;
    }
    let Some(bytes) = (height as u64).checked_mul(pitch as u64) else {
        return None;
    };
    tsos_identity::AddrSpan::new(base, bytes)
}

/// Returns the ceiling 4 KiB page count required to map a `height * pitch` framebuffer.
pub const fn fb_page_count(height: u32, pitch: u32) -> Option<u64> {
    let Some(bytes) = (height as u64).checked_mul(pitch as u64) else {
        return None;
    };
    tsos_identity::page_count_u64(bytes)
}

/// Self-test proving `fb.rs` computes surface bounds & page counts via `tsos_identity`.
pub fn fb_span_wired_self_test() -> bool {
    fb_surface_span_safe(0xE000_0000, 720, 5120).is_some()
        && fb_surface_span_safe(0, 720, 5120).is_none()
        && fb_surface_span_safe(0xE000_0000, 0, 5120).is_none()
        && fb_page_count(1080, 7680) == Some(2025)
        && fb_page_count(1, 1) == Some(1)
}


/// Validated linear framebuffer geometry for safe, overflow-free double-buffered swaps.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FbDoubleBufPlan {
    pub width: u32,
    pub height: u32,
    pub pitch_bytes: u32,
    pub bpp: u8,
    pub total_bytes: usize,
}

impl FbDoubleBufPlan {
    pub fn new(width: u32, height: u32, pitch_bytes: u32, bpp: u8) -> Option<Self> {
        let bytes_per_px = match bpp {
            24 => 3u32,
            32 => 4u32,
            _ => return None,
        };
        if width == 0 || height == 0 {
            return None;
        }
        let min_pitch = width.checked_mul(bytes_per_px)?;
        if pitch_bytes < min_pitch {
            return None;
        }
        let total_bytes = (pitch_bytes as usize).checked_mul(height as usize)?;
        Some(Self { width, height, pitch_bytes, bpp, total_bytes })
    }

    /// Returns `(row_start, row_end)` byte offsets inside the framebuffer for a clipped span.
    pub fn row_span_bytes(&self, x: u32, y: u32, w: u32) -> Option<(usize, usize)> {
        if w == 0 || x >= self.width || y >= self.height {
            return None;
        }
        let end_x = x.checked_add(w)?.min(self.width);
        let bpp_bytes = (self.bpp / 8) as usize;
        let start = fb_pixel_offset(x, y, self.width, self.height, self.pitch_bytes, self.bpp)?;
        let span = (end_x - x) as usize;
        let bytes = span.checked_mul(bpp_bytes)?;
        let end = start.checked_add(bytes)?;
        if end <= self.total_bytes { Some((start, end)) } else { None }
    }
}

/// Live self-test verifying VRAM geometry validation, pitch padding, and span bounds.
pub fn fb_doublebuf_plan_self_test() -> bool {
    let deny_pitch = FbDoubleBufPlan::new(100, 100, 200, 32).is_none();
    let deny_bpp = FbDoubleBufPlan::new(100, 100, 400, 16).is_none();
    let Some(plan) = FbDoubleBufPlan::new(100, 50, 448, 32) else { return false; };
    let ok_tot = plan.total_bytes == 448 * 50;
    let ok_span = plan.row_span_bytes(10, 2, 20) == Some((2 * 448 + 40, 2 * 448 + 120));
    let deny_oob = plan.row_span_bytes(10, 50, 5).is_none();
    deny_pitch && deny_bpp && ok_tot && ok_span && deny_oob
}


/// Computes a bounds- and pitch-checked byte offset for pixel `(x, y)` inside a
/// linear framebuffer, rejecting invalid `bpp`, out-of-bounds coordinates, and overflow.
pub fn fb_pixel_offset_checked(
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    pitch: usize,
    bpp: u16,
) -> Option<usize> {
    if x >= width || y >= height || bpp == 0 || bpp > 64 || (bpp % 8) != 0 {
        return None;
    }
    let bytes_per_px = (bpp / 8) as usize;
    let x_bytes = x.checked_mul(bytes_per_px)?;
    let px_end = x_bytes.checked_add(bytes_per_px)?;
    if px_end > pitch {
        return None;
    }
    let row_off = y.checked_mul(pitch)?;
    row_off.checked_add(x_bytes)
}

pub fn fb_pixel_offset_self_test() -> bool {
    let ok = fb_pixel_offset_checked(10, 2, 1024, 768, 4096, 32) == Some(2 * 4096 + 40);
    let oob_x = fb_pixel_offset_checked(1024, 0, 1024, 768, 4096, 32).is_none();
    let oob_y = fb_pixel_offset_checked(0, 768, 1024, 768, 4096, 32).is_none();
    let bad_bpp = fb_pixel_offset_checked(0, 0, 1024, 768, 4096, 20).is_none();
    let bad_pitch = fb_pixel_offset_checked(10, 0, 1024, 768, 40, 32).is_none();
    ok && oob_x && oob_y && bad_bpp && bad_pitch
}


/// Returns the GCD-simplified display aspect ratio `(w, h)`, or `None` if either dimension is 0.
pub fn fb_aspect_ratio_simplified(width: u32, height: u32) -> Option<(u32, u32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let mut a = width;
    let mut b = height;
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    Some((width / a, height / a))
}

pub fn fb_aspect_ratio_self_test() -> bool {
    fb_aspect_ratio_simplified(1920, 1080) == Some((16, 9))
        && fb_aspect_ratio_simplified(1280, 720) == Some((16, 9))
        && fb_aspect_ratio_simplified(1024, 768) == Some((4, 3))
        && fb_aspect_ratio_simplified(0, 720).is_none()
}


/// Computes the byte stride for a scanline of `width` pixels at `bpp` (`16`, `24`, or `32`).
pub fn fb_stride_bytes_checked(width: u32, bpp: u32) -> Option<usize> {
    if !matches!(bpp, 16 | 24 | 32) {
        return None;
    }
    let bytes_per_px = (bpp / 8) as usize;
    (width as usize).checked_mul(bytes_per_px)
}

pub fn fb_stride_bytes_self_test() -> bool {
    fb_stride_bytes_checked(1920, 32) == Some(7680)
        && fb_stride_bytes_checked(1280, 24) == Some(3840)
        && fb_stride_bytes_checked(800, 16) == Some(1600)
        && fb_stride_bytes_checked(1920, 8).is_none()
        && fb_stride_bytes_checked(0, 32) == Some(0)
}


/// Validates practical framebuffer dimensions (`320..=7680` x `200..=4320`).
pub fn fb_is_valid_resolution(w: u32, h: u32) -> bool {
    (320..=7680).contains(&w) && (200..=4320).contains(&h)
}

pub fn fb_res_bounds_self_test() -> bool {
    fb_is_valid_resolution(800, 600)
        && fb_is_valid_resolution(1920, 1080)
        && !fb_is_valid_resolution(0, 600)
        && !fb_is_valid_resolution(100, 100)
        && !fb_is_valid_resolution(9000, 1080)
}


/// Returns `true` when framebuffer pixel depth is 32 bits per pixel.
pub fn fb_is_32bpp_depth(bpp: u16) -> bool {
    bpp == 32
}

pub fn v17_300_milestone_fb_self_test() -> bool {
    fb_is_32bpp_depth(32)
        && !fb_is_32bpp_depth(24)
        && !fb_is_32bpp_depth(16)
        && !fb_is_32bpp_depth(0)
        && crate::hal::STORAGE_READ_ONLY_ENFORCED
        && tsos_identity::ATTRIBUTION_BANNER.contains("Tattvashila Labs")
}
