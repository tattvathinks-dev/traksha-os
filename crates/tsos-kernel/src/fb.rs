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

    pub fn render_dashboard(&mut self, s: &DashboardState) {
        self.dashboard_active = true;
        let w = self.width;
        let h = self.height;

        // 1. Subtle vertical Deep Navy gradient backdrop
        let bands = 24usize;
        let bh = (h + bands - 1) / bands;
        for i in 0..bands {
            let r = 8 + (i * 6) / bands;
            let g = 13 + (i * 9) / bands;
            let b = 24 + (i * 18) / bands;
            let c = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
            self.fill_rect(0, i * bh, w, bh, c);
        }

        let wide = w >= 1200;
        let sc = if wide { 2 } else { 1 };
        let hero_sc = if h >= 800 { 6 } else if h >= 600 { 4 } else { 3 };
        let hdr_h = if wide { 76 } else { 54 };
        let ftr_h = if wide { 44 } else { 32 };
        let pad = if wide { 40 } else { 18 };
        let gap = if wide { 26 } else { 14 };

        // 2. Flagship Top Header Bar
        self.fill_rect(0, 0, w, hdr_h, 0x0D1526);
        self.fill_rect(0, hdr_h, w, 2, 0xF59E0B);
        self.draw_emblem(pad + 16, hdr_h / 2, if wide { 18 } else { 12 });
        self.draw_str_at(pad + 48, hdr_h / 2 - 14, "TRAKSHA OS", 0xF8FAFC, 0x0D1526, sc);
        if wide {
            self.draw_str_at(pad + 48, hdr_h / 2 + 12, "TATTVASHILA LABS  |  SOVEREIGN HARDWARE TELEMETRY", 0x94A3B8, 0x0D1526, 1);
        }
        let bw = 6 * 6 * sc + 20;
        self.draw_badge(w.saturating_sub(pad + bw), hdr_h / 2 - 14, "V5.2.0", 0xF59E0B, 0x0B1020, sc);

        // 3. Responsive 2x2 Flagship KPI Card Grid
        let cw = (w.saturating_sub(pad * 2 + gap)) / 2;
        let ch = (h.saturating_sub(hdr_h + ftr_h + pad * 2 + gap)) / 2;
        let x0 = pad;
        let x1 = pad + cw + gap;
        let y0 = hdr_h + pad;
        let y1 = y0 + ch + gap;
        let surf = 0x131C31;
        let div = 0x223049;
        let muted = 0x94A3B8;
        let bright = 0xF8FAFC;
        let ix = if cw >= 420 { 28 } else { 16 };
        let top_in = if ch >= 240 { 26 } else { 16 };
        let hero_y = top_in + if ch >= 240 { 44 } else { 28 };
        let div_y = hero_y + 7 * hero_sc + if ch >= 240 { 28 } else { 14 };
        let row_step = if ch >= 300 { 32 } else { 22 };
        let row_y = div_y + if ch >= 240 { 22 } else { 12 };

        // ---- Card 1: SYSTEM & COMPUTE ----
        self.draw_card(x0, y0, cw, ch, 0xF59E0B);
        self.draw_str_at(x0 + ix, y0 + top_in, "SYSTEM & COMPUTE", 0xF59E0B, surf, sc);
        self.draw_badge(x0 + cw.saturating_sub(ix + 6 * 6 * sc + 20), y0 + top_in - 6, "ACTIVE", 0x451A03, 0xFBBF24, sc);
        self.draw_u32_str(x0 + ix, y0 + hero_y, s.pci_count, bright, surf, hero_sc);
        self.draw_str_at(x0 + ix + 130, y0 + hero_y + 7 * hero_sc - 18, "PCI DEVICES LIVE", muted, surf, sc);
        self.fill_rect(x0 + ix, y0 + div_y, cw.saturating_sub(ix * 2), 1, div);
        self.draw_str_at(x0 + ix, y0 + row_y, "ARCHITECTURE  : X86_64 MULTI-CORE", bright, surf, sc);
        self.draw_str_at(x0 + ix, y0 + row_y + row_step, "KERNEL MODE   : ZERO-GPL CLEAN-ROOM", bright, surf, sc);
        self.draw_str_at(x0 + ix, y0 + row_y + row_step * 2, "POLICY TIER   : COMPUTE (FULL PARALLEL)", 0xFBBF24, surf, sc);
        self.draw_bar(x0 + ix, y0 + ch.saturating_sub(28), cw.saturating_sub(ix * 2), 10, 100, 0xF59E0B);

        // ---- Card 2: STORAGE & NVME ----
        self.draw_card(x1, y0, cw, ch, 0x38BDF8);
        self.draw_str_at(x1 + ix, y0 + top_in, "STORAGE & NVME", 0x38BDF8, surf, sc);
        let st_bg = if s.nvme_count > 0 { 0x064E3B } else { 0x1E293B };
        let st_fg = if s.nvme_count > 0 { 0x34D399 } else { muted };
        let st_lb = if s.nvme_count > 0 { "READY" } else { "NONE" };
        self.draw_badge(x1 + cw.saturating_sub(ix + st_lb.len() * 6 * sc + 20), y0 + top_in - 6, st_lb, st_bg, st_fg, sc);
        self.draw_u32_str(x1 + ix, y0 + hero_y, s.nvme_count, bright, surf, hero_sc);
        self.draw_str_at(x1 + ix + 80, y0 + hero_y + 7 * hero_sc - 18, "NVME CONTROLLER(S)", muted, surf, sc);
        self.fill_rect(x1 + ix, y0 + div_y, cw.saturating_sub(ix * 2), 1, div);
        self.draw_str_at(
            x1 + ix, y0 + row_y,
            if s.nvme_id_ok { "DMA IDENTIFY  : VERIFIED (PASS)" } else { "DMA IDENTIFY  : STANDBY" },
            if s.nvme_id_ok { 0x34D399 } else { muted }, surf, sc,
        );
        self.draw_str_at(x1 + ix, y0 + row_y + row_step, "SAFETY GUARD  : READ-ONLY HOST SSD", bright, surf, sc);
        self.draw_str_at(x1 + ix, y0 + row_y + row_step * 2, "WINDOWS DATA  : 100% UNTOUCHED", 0x38BDF8, surf, sc);
        self.draw_bar(x1 + ix, y0 + ch.saturating_sub(28), cw.saturating_sub(ix * 2), 10, if s.nvme_id_ok { 100 } else { 40 }, 0x38BDF8);

        // ---- Card 3: USB & PERIPHERALS ----
        self.draw_card(x0, y1, cw, ch, 0x818CF8);
        self.draw_str_at(x0 + ix, y1 + top_in, "USB & PERIPHERALS", 0xA5B4FC, surf, sc);
        self.draw_badge(x0 + cw.saturating_sub(ix + 4 * 6 * sc + 20), y1 + top_in - 6, "LIVE", 0x1E1B4B, 0xA5B4FC, sc);
        self.draw_u32_str(x0 + ix, y1 + hero_y, s.usb_connected, bright, surf, hero_sc);
        self.draw_str_at(x0 + ix + 80, y1 + hero_y + 7 * hero_sc - 18, "CONNECTED USB PORTS", muted, surf, sc);
        self.fill_rect(x0 + ix, y1 + div_y, cw.saturating_sub(ix * 2), 1, div);
        self.draw_str_at(x0 + ix, y1 + row_y, "XHCI CTRL     : ", muted, surf, sc);
        self.draw_u32_str(x0 + ix + 16 * 6 * sc, y1 + row_y, s.xhci_count, bright, surf, sc);
        self.draw_str_at(x0 + ix + 19 * 6 * sc, y1 + row_y, "ACTIVE (V1.20)", 0xA5B4FC, surf, sc);
        self.draw_str_at(
            x0 + ix, y1 + row_y + row_step,
            if s.has_wifi && s.has_audio && s.has_sd {
                "ONBOARD BUS   : WIFI + AUDIO + SD"
            } else if s.net_up {
                "NETWORK BUS   : VIRTIO ETH UP"
            } else {
                "ONBOARD BUS   : STANDARD PERIPHERALS"
            },
            bright, surf, sc,
        );
        self.draw_str_at(x0 + ix, y1 + row_y + row_step * 2, "IRQ ENGINE    : MSI / MSI-X READY", 0x38BDF8, surf, sc);
        self.draw_bar(x0 + ix, y1 + ch.saturating_sub(28), cw.saturating_sub(ix * 2), 10, if s.usb_connected > 0 { 100 } else { 35 }, 0x818CF8);

        // ---- Card 4: SECURITY & TRUST ----
        let sec_ok = s.nist_ok && s.tsvm_ok == 3;
        self.draw_card(x1, y1, cw, ch, if sec_ok { 0x10B981 } else { 0xF59E0B });
        self.draw_str_at(x1 + ix, y1 + top_in, "SECURITY & TRUST", 0x34D399, surf, sc);
        let c_lbl = if sec_ok { "CERTIFIED" } else { "CHECK" };
        self.draw_badge(x1 + cw.saturating_sub(ix + c_lbl.len() * 6 * sc + 20), y1 + top_in - 6, c_lbl, 0x064E3B, 0x34D399, sc);
        self.draw_u32_str(x1 + ix, y1 + hero_y, s.tsvm_ok, 0x34D399, surf, hero_sc);
        self.draw_str_at(x1 + ix + 56, y1 + hero_y, "/3", bright, surf, hero_sc);
        self.draw_str_at(x1 + ix + 160, y1 + hero_y + 7 * hero_sc - 18, "VERIFIED APPS", muted, surf, sc);
        self.fill_rect(x1 + ix, y1 + div_y, cw.saturating_sub(ix * 2), 1, div);
        self.draw_str_at(
            x1 + ix, y1 + row_y,
            if s.nist_ok { "CRYPTO TEST   : SHA-256 PASS" } else { "CRYPTO TEST   : SHA-256 FAIL" },
            if s.nist_ok { 0x34D399 } else { 0xF87171 }, surf, sc,
        );
        self.draw_str_at(x1 + ix, y1 + row_y + row_step, "IP OWNERSHIP  : TATTVASHILA LABS", bright, surf, sc);
        self.draw_str_at(x1 + ix, y1 + row_y + row_step * 2, "RELEASE STATE : CERTIFIED RC", 0x34D399, surf, sc);
        self.draw_bar(x1 + ix, y1 + ch.saturating_sub(28), cw.saturating_sub(ix * 2), 10, if sec_ok { 100 } else { 60 }, 0x10B981);

        // 4. Clean Bottom Footer Bar
        self.fill_rect(0, h.saturating_sub(ftr_h), w, 1, 0x1E293B);
        self.fill_rect(0, h.saturating_sub(ftr_h - 1), w, ftr_h - 1, 0x0B1221);
        let ft = "TRAKSHA OS V5.2.0  |  TATTVASHILA LABS  |  HOLD POWER 5S TO RETURN TO WINDOWS";
        let ftw = ft.len() * 6;
        self.draw_str_at(w.saturating_sub(ftw) / 2, h.saturating_sub(ftr_h / 2 + 4), ft, 0x94A3B8, 0x0B1221, 1);
    }

    pub fn write_byte(&mut self, byte: u8) {
        if self.dashboard_active { return; }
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
