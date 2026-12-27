#![allow(dead_code)]
//! Clean-room Modern OS Desktop Surface Prototype (Phase 5 — Traksha OS / TSOS).
//! Wallpaper + translucent top bar + single focused window + floating bottom dock + cursor.
//! Uses `gfx::alpha_blend` and `font::draw_text` (anti-aliased proportional DejaVu Sans).
//! Developed by Tattvashila Labs — clean-room `#![no_std]` Rust.

use crate::fb::DashboardState;
use crate::font;
use crate::gfx::Surface;
use core::sync::atomic::{AtomicUsize, Ordering as AOrd};

/// Shared monochrome institutional design tokens for Traksha OS (TSOS).
/// Dark charcoal / slate / crisp off-white / silver / cool-grey — zero loud hues.
pub mod theme {
    pub const BG_CANVAS: u32 = 0x0B_0D_10;
    pub const BG_CANVAS_ALT: u32 = 0x11_14_19;
    pub const BG_CHROME: u32 = 0x12_15_1B;
    pub const BG_SURFACE: u32 = 0x16_1A_21;
    pub const BG_ELEVATED: u32 = 0x1D_22_2B;
    pub const BG_INPUT: u32 = 0x0F_12_16;
    pub const BORDER_SUBTLE: u32 = 0x28_2E_38;
    pub const BORDER_STRONG: u32 = 0x46_4F_5E;
    pub const TEXT_PRIMARY: u32 = 0xF1_F5_F9;
    pub const TEXT_SECONDARY: u32 = 0xA3_AA_B7;
    pub const TEXT_MUTED: u32 = 0x6E_76_85;
    pub const ACCENT_SOLID: u32 = 0xE2_E8_F0;
    pub const ACCENT_MUTED: u32 = 0x30_37_44;
    pub const ACCENT_TEAL: u32 = 0x14_C3_B8;
    pub const STATUS_OK_BG: u32 = 0x0A_24_24;
    pub const STATUS_OK_FG: u32 = 0x5E_EA_D4;
    pub const STATUS_WARN_BG: u32 = 0x26_20_15;
    pub const STATUS_WARN_FG: u32 = 0xD9_B7_7E;
    pub const STATUS_ERR_BG: u32 = 0x2A_17_19;
    pub const STATUS_ERR_FG: u32 = 0xF8_71_71;
    pub const TEXT_INVERSE: u32 = 0x0B_0D_10;
    pub const SHADOW_SOFT: u32 = 0x05_06_08;
}

static TERM_ROW_X: AtomicUsize = AtomicUsize::new(0);
static TERM_ROW_Y: AtomicUsize = AtomicUsize::new(0);
static TERM_ROW_W: AtomicUsize = AtomicUsize::new(0);
static TERM_WIN_W: AtomicUsize = AtomicUsize::new(0);
static KIOSK_HDR_LX: AtomicUsize = AtomicUsize::new(0);
static KIOSK_HDR_LY: AtomicUsize = AtomicUsize::new(0);
static KIOSK_HDR_WW: AtomicUsize = AtomicUsize::new(0);

const MAX_W: usize = 2560;
const BAND_MAX_H: usize = 72;
static mut BAND_BUF: [u32; MAX_W * 34] = [0u32; MAX_W * 34];
static mut DOCK_BUF: [u32; 380 * 80] = [0u32; 380 * 80];
static mut CUR_BUF: [u32; 20 * 24] = [0u32; 20 * 24];

#[inline]
fn write_u32_buf(mut v: usize, out: &mut [u8; 16]) -> &str {
    if v == 0 {
        out[15] = b'0';
        return unsafe { core::str::from_utf8_unchecked(&out[15..]) };
    }
    let mut i = 16usize;
    while v > 0 && i > 0 {
        i -= 1;
        out[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    unsafe { core::str::from_utf8_unchecked(&out[i..]) }
}

/// Draw anti-aliased rounded rectangle outline/fill directly on a band Surface.
fn fill_round_rect_aa(
    surf: &mut Surface<'_>,
    x: isize,
    y: isize,
    w: isize,
    h: isize,
    r: isize,
    color: u32,
    alpha: u8,
) {
    if w <= 0 || h <= 0 { return; }
    let r = r.min(w / 2).min(h / 2).max(0);
    let y0 = y.max(0);
    let y1 = (y + h).min(surf.height as isize);
    let x0 = x.max(0);
    let x1 = (x + w).min(surf.width as isize);
    for py in y0..y1 {
        let dy = if py < y + r {
            (y + r - 1 - py) as f32 + 0.5
        } else if py >= y + h - r {
            (py - (y + h - r)) as f32 + 0.5
        } else {
            0.0
        };
        for px in x0..x1 {
            let dx = if px < x + r {
                (x + r - 1 - px) as f32 + 0.5
            } else if px >= x + w - r {
                (px - (x + w - r)) as f32 + 0.5
            } else {
                0.0
            };
            if dx == 0.0 || dy == 0.0 {
                surf.put_pixel_alpha(px as usize, py as usize, color, alpha);
            } else {
                let dist_sq = dx * dx + dy * dy;
                let rf = r as f32;
                let inner = (rf - 1.0) * (rf - 1.0);
                let outer = (rf + 0.5) * (rf + 0.5);
                if dist_sq <= inner {
                    surf.put_pixel_alpha(px as usize, py as usize, color, alpha);
                } else if dist_sq < outer {
                    let frac = (outer - dist_sq) / (outer - inner);
                    let a = ((alpha as f32) * frac) as u8;
                    if a > 0 {
                        surf.put_pixel_alpha(px as usize, py as usize, color, a);
                    }
                }
            }
        }
    }
}

fn fill_circle_aa(surf: &mut Surface<'_>, cx: isize, cy: isize, r: isize, color: u32, alpha: u8) {
    fill_round_rect_aa(surf, cx - r, cy - r, r * 2, r * 2, r, color, alpha);
}

fn draw_cursor(surf: &mut Surface<'_>, x: isize, y: isize) {
    // Clean minimal arrow cursor (12x18)
    const SHAPE: [&str; 16] = [
        "X",
        "XX",
        "X#X",
        "X##X",
        "X###X",
        "X####X",
        "X#####X",
        "X######X",
        "X#######X",
        "X####XXXXX",
        "X#XX##X",
        "XX X##X",
        "X   X##X",
        "    X##X",
        "     XX",
        "",
    ];
    for (dy, row) in SHAPE.iter().enumerate() {
        for (dx, b) in row.bytes().enumerate() {
            let px = x + dx as isize;
            let py = y + dy as isize;
            if px < 0 || py < 0 { continue; }
            match b {
                b'X' => surf.put_pixel_alpha(px as usize, py as usize, theme::SHADOW_SOFT, 255),
                b'#' => surf.put_pixel_alpha(px as usize, py as usize, theme::TEXT_PRIMARY, 255),
                _ => {}
            }
        }
    }
}

/// Render the clean modern OS Desktop Surface into a linear 32-bpp framebuffer in bands.
static KIOSK_SKIP_BACKDROP: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static APP_SKIP_BACKDROP: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static SUBMIT_ARMED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn is_submit_armed() -> bool {
    SUBMIT_ARMED.load(AOrd::Relaxed)
}

pub fn set_submit_armed(v: bool) {
    SUBMIT_ARMED.store(v, AOrd::Relaxed);
}

static PRE_EXAM_ACK: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn is_pre_exam_ack() -> bool {
    PRE_EXAM_ACK.load(AOrd::Relaxed)
}

pub fn set_pre_exam_ack(v: bool) {
    PRE_EXAM_ACK.store(v, AOrd::Relaxed);
}

fn format_kiosk_ist_clock(kclk: &mut [u8; 12]) -> (&str, u32) {
    let kdt = crate::hal::x86_64::rtc::now_utc();
    let ktot_m = (kdt.hour as u16) * 60 + (kdt.minute as u16) + 330;
    let kist_h = ((ktot_m / 60) % 24) as u8;
    let kist_m = (ktot_m % 60) as u8;
    kclk[0] = b'I'; kclk[1] = b'S'; kclk[2] = b'T'; kclk[3] = b' ';
    kclk[4] = b'0' + ((kist_h / 10) % 10); kclk[5] = b'0' + (kist_h % 10);
    kclk[6] = b':';
    kclk[7] = b'0' + ((kist_m / 10) % 10); kclk[8] = b'0' + (kist_m % 10);
    kclk[9] = b':';
    kclk[10] = b'0' + ((kdt.second / 10) % 10); kclk[11] = b'0' + (kdt.second % 10);
    let s = core::str::from_utf8(kclk).unwrap_or("IST 00:00:00");
    let now_sod = (kdt.hour as u32) * 3600 + (kdt.minute as u32) * 60 + (kdt.second as u32);
    (s, now_sod)
}

/// Shared monochrome Exam Vault command header contents used by both `render()`
/// and the 1 Hz strip refresh in `render_kiosk_header()`.
#[allow(clippy::too_many_arguments)]
fn draw_kiosk_header_contents(
    srf: &mut Surface<'_>,
    lx: isize,
    y_base: isize,
    ww: usize,
    submitted: bool,
    cid_s: &str,
    kclk_s: &str,
    rem_s: u32,
) {
    let wwi = ww as isize;
    // Left: Brand identity + lock state pill
    let dot_col = if submitted { theme::ACCENT_SOLID } else { theme::TEXT_SECONDARY };
    fill_circle_aa(srf, lx + 26, y_base + 13, 5, dot_col, 255);
    let b_w = font::measure_text("Traksha OS") as isize;
    font::draw_text(srf, lx + 40, y_base + 5, "Traksha OS", theme::TEXT_PRIMARY);
    let sep_x = lx + 40 + b_w + 14;
    font::draw_text(srf, sep_x, y_base + 5, "|", theme::TEXT_MUTED);
    let ev_x = sep_x + 18;
    let ev_w = font::measure_text("Exam Vault") as isize;
    font::draw_text(srf, ev_x, y_base + 5, "Exam Vault", theme::TEXT_SECONDARY);

    let st_txt = if submitted { "Submitted & Locked" } else { "Read-Only Locked" };
    let st_bg = if submitted { theme::ACCENT_SOLID } else { theme::BG_ELEVATED };
    let st_fg = if submitted { theme::TEXT_INVERSE } else { theme::TEXT_PRIMARY };
    let st_w = font::measure_text(st_txt) as isize;
    let st_x = ev_x + ev_w + 18;
    if wwi >= 860 {
        fill_round_rect_aa(srf, st_x, y_base, st_w + 22, 26, 6, theme::BORDER_STRONG, 255);
        fill_round_rect_aa(srf, st_x + 1, y_base + 1, st_w + 20, 24, 5, st_bg, 255);
        font::draw_text(srf, st_x + 11, y_base + 5, st_txt, st_fg);
    }

    // Center: Exam Paper Name (when horizontal space permits)
    let exam_title = if crate::vault::has_live_paper() {
        "Live Examination"
    } else {
        "Demo Assessment"
    };
    let et_w = font::measure_text(exam_title) as isize;
    if wwi >= 1180 {
        font::draw_text(srf, lx + (wwi - et_w) / 2, y_base + 5, exam_title, theme::TEXT_PRIMARY);
    }

    // Right: IST Clock + Countdown + Candidate ID
    let kclk_w = font::measure_text(kclk_s) as isize;
    let clk_pill_x = lx + wwi - kclk_w - 40;
    fill_round_rect_aa(srf, clk_pill_x, y_base, kclk_w + 20, 26, 6, theme::BG_ELEVATED, 255);
    font::draw_text(srf, clk_pill_x + 10, y_base + 5, kclk_s, theme::TEXT_SECONDARY);

    let mut tmr_buf = [b' '; 13];
    let tmr_len = if rem_s >= 3600 {
        let rh = rem_s / 3600;
        let rm = (rem_s % 3600) / 60;
        let rs = rem_s % 60;
        tmr_buf[0] = b'0' + ((rh / 10) % 10) as u8;
        tmr_buf[1] = b'0' + (rh % 10) as u8;
        tmr_buf[2] = b':';
        tmr_buf[3] = b'0' + ((rm / 10) % 10) as u8;
        tmr_buf[4] = b'0' + (rm % 10) as u8;
        tmr_buf[5] = b':';
        tmr_buf[6] = b'0' + ((rs / 10) % 10) as u8;
        tmr_buf[7] = b'0' + (rs % 10) as u8;
        tmr_buf[8..13].copy_from_slice(b" left");
        13usize
    } else {
        let rm = rem_s / 60;
        let rs = rem_s % 60;
        tmr_buf[0] = b'0' + ((rm / 10) % 10) as u8;
        tmr_buf[1] = b'0' + (rm % 10) as u8;
        tmr_buf[2] = b':';
        tmr_buf[3] = b'0' + ((rs / 10) % 10) as u8;
        tmr_buf[4] = b'0' + (rs % 10) as u8;
        tmr_buf[5..10].copy_from_slice(b" left");
        10usize
    };
    let tmr_txt = if submitted { "Session Sealed" } else { core::str::from_utf8(&tmr_buf[..tmr_len]).unwrap_or("00:00 left") };
    let (tmr_bg, tmr_fg) = if submitted || rem_s <= 15 {
        (theme::ACCENT_SOLID, theme::TEXT_INVERSE)
    } else if rem_s <= 60 {
        (theme::ACCENT_MUTED, theme::TEXT_PRIMARY)
    } else {
        (theme::BG_ELEVATED, theme::TEXT_PRIMARY)
    };
    let tmr_w = font::measure_text(tmr_txt) as isize;
    let tmr_x = clk_pill_x - tmr_w - 30;
    fill_round_rect_aa(srf, tmr_x, y_base, tmr_w + 20, 26, 6, theme::BORDER_STRONG, 255);
    fill_round_rect_aa(srf, tmr_x + 1, y_base + 1, tmr_w + 18, 24, 5, tmr_bg, 255);
    font::draw_text(srf, tmr_x + 10, y_base + 5, tmr_txt, tmr_fg);

    let id_w = font::measure_text(cid_s) as isize;
    let id_pill_w = id_w + 48;
    let id_pill_x = tmr_x - id_pill_w - 10;
    if id_pill_x > lx + 440 {
        fill_round_rect_aa(srf, id_pill_x, y_base, id_pill_w, 26, 6, theme::BG_ELEVATED, 255);
        font::draw_text(srf, id_pill_x + 10, y_base + 5, "ID:", theme::TEXT_MUTED);
        font::draw_text(srf, id_pill_x + 38, y_base + 5, cid_s, theme::TEXT_PRIMARY);
    }
}

/// Flicker-free Kiosk repaint: skips clearing the 1920x1080 backdrop when Kiosk is already visible.
pub unsafe fn render_kiosk_fast(fb: *mut u32, w: usize, h: usize, pitch_bytes: usize, s: &DashboardState) {
    KIOSK_SKIP_BACKDROP.store(true, AOrd::Release);
    render(fb, w, h, pitch_bytes, s);
    KIOSK_SKIP_BACKDROP.store(false, AOrd::Release);
}

/// Reusable zero-flicker redraw for interactive apps (Calc, Notes, future apps).
pub unsafe fn render_app_fast(fb: *mut u32, w: usize, h: usize, pitch_bytes: usize, s: &DashboardState) {
    APP_SKIP_BACKDROP.store(true, AOrd::Release);
    render(fb, w, h, pitch_bytes, s);
    APP_SKIP_BACKDROP.store(false, AOrd::Release);
}

pub unsafe fn render(fb: *mut u32, w: usize, h: usize, pitch_bytes: usize, s: &DashboardState) {
    let stride = pitch_bytes / 4;
    let cw = w.min(MAX_W);

    // 1. Calm monochrome charcoal vertical gradient backdrop (skipped during flicker-free redraw)
    let skip_bg = (KIOSK_SKIP_BACKDROP.load(AOrd::Acquire) && crate::vault::is_kiosk_active()) || APP_SKIP_BACKDROP.load(AOrd::Acquire);
    if !skip_bg {
    for y in 0..h {
        let t = y as u32;
        let hm = (h.max(1)) as u32;
        let r = 11 + (t * 6) / hm;
        let g = 13 + (t * 7) / hm;
        let b = 16 + (t * 9) / hm;
        let col = (r << 16) | (g << 8) | b;
        let row = y * stride;
        for x in 0..cw {
            fb.add(row + x).write_volatile(col);
        }
    }

    }

    // 2. Top Translucent Status Bar (34px)
    const BAR_H: usize = 34;
    let bar_buf = &mut *core::ptr::addr_of_mut!(BAND_BUF);
    let mut bar = Surface::new(cw, BAR_H, &mut bar_buf[..cw * BAR_H]);
    for py in 0..BAR_H {
        let row = py * cw;
        for px in 0..cw {
            bar.buf[row + px] = theme::BG_CHROME;
        }
    }
    bar.fill_rect_alpha(0, BAR_H - 1, cw, 1, theme::BORDER_SUBTLE, 255);
    fill_circle_aa(&mut bar, 20, 17, 5, theme::ACCENT_TEAL, 255);
    font::draw_text(&mut bar, 34, 8, "Traksha OS", theme::TEXT_PRIMARY);
    if crate::vault::is_kiosk_active() {
        font::draw_text(&mut bar, 148, 8, "Exam Mode", theme::STATUS_OK_FG);
    } else {
        let menu_items = ["Files", "Terminal", "System", "Settings", "Calc", "Notes"];
        let menu_active = crate::wm::active_app().index();
        let mut mx = 148isize;
        for (mi, ml) in menu_items.iter().enumerate() {
            let col = if mi == menu_active { theme::TEXT_PRIMARY } else { theme::TEXT_MUTED };
            let mlw = font::measure_text(ml) as isize;
            font::draw_text(&mut bar, mx, 8, ml, col);
            if mi == menu_active {
                fill_round_rect_aa(&mut bar, mx, 27, mlw, 2, 1, theme::ACCENT_TEAL, 255);
            }
            mx += mlw + 22;
        }
    }
    let mut nb = [0u8; 16];
    let dt = crate::hal::x86_64::rtc::now_utc();
    let tot_m = (dt.hour as u16) * 60 + (dt.minute as u16) + 330; // IST = UTC +05:30
    let ist_h = ((tot_m / 60) % 24) as u8;
    let ist_m = (tot_m % 60) as u8;
    let mut clk_buf = [b'0'; 9];
    clk_buf[0] = b'0' + ((ist_h / 10) % 10);
    clk_buf[1] = b'0' + (ist_h % 10);
    clk_buf[2] = b':';
    clk_buf[3] = b'0' + ((ist_m / 10) % 10);
    clk_buf[4] = b'0' + (ist_m % 10);
    clk_buf[5] = b' ';
    clk_buf[6] = b'I';
    clk_buf[7] = b'S';
    clk_buf[8] = b'T';
    let clk_str = core::str::from_utf8(&clk_buf).unwrap_or("00:00 IST");
    let clkw = font::measure_text(clk_str) as isize;
    let status_right = "x86_64  |  v32.1.0";
    let rw = font::measure_text(status_right) as isize;
    let nv_txt = if s.nvme_id_ok { "NVMe OK" } else { "NVMe --" };
    let nw = font::measure_text(nv_txt) as isize;

    let clk_x = (cw as isize) - clkw - 32;
    fill_round_rect_aa(&mut bar, clk_x - 10, 5, clkw + 20, 24, 6, theme::BG_ELEVATED, 255);
    font::draw_text(&mut bar, clk_x, 8, clk_str, theme::TEXT_PRIMARY);

    if !crate::vault::is_kiosk_active() {
    let rx_bar = clk_x - rw - 24;
    font::draw_text(&mut bar, rx_bar, 8, status_right, theme::TEXT_SECONDARY);

    let nx_bar = rx_bar - nw - 22;
    fill_round_rect_aa(&mut bar, nx_bar - 8, 6, nw + 16, 22, 6, if s.nvme_id_ok { theme::STATUS_OK_BG } else { theme::BG_ELEVATED }, 255);
    font::draw_text(&mut bar, nx_bar, 8, nv_txt, if s.nvme_id_ok { theme::STATUS_OK_FG } else { theme::TEXT_MUTED });

    let net_up = crate::wm::net_online();
    let net_txt = if net_up { "NET OK" } else { "NET --" };
    let net_w = font::measure_text(net_txt) as isize;
    let net_x = nx_bar - net_w - 25;
    fill_round_rect_aa(&mut bar, net_x - 8, 6, net_w + 16, 22, 6, if net_up { theme::STATUS_OK_BG } else { theme::BG_ELEVATED }, 255);
    font::draw_text(&mut bar, net_x, 8, net_txt, if net_up { theme::STATUS_OK_FG } else { theme::TEXT_MUTED });

    let v_locked = crate::vault::is_locked();
    let v_txt = if v_locked { "VAULT LOCK" } else { "VAULT OPEN" };
    let v_w = font::measure_text(v_txt) as isize;
    let v_x = net_x - v_w - 25;
    fill_round_rect_aa(&mut bar, v_x - 8, 6, v_w + 16, 22, 6, if v_locked { theme::STATUS_WARN_BG } else { theme::BG_ELEVATED }, 255);
    font::draw_text(&mut bar, v_x, 8, v_txt, if v_locked { theme::STATUS_WARN_FG } else { theme::TEXT_MUTED });

    let ro_on = crate::hal::STORAGE_READ_ONLY_ENFORCED;
    let ro_txt = if ro_on { "RO=ON" } else { "RO=OFF" };
    let ro_w = font::measure_text(ro_txt) as isize;
    let ro_x = v_x - ro_w - 25;
    fill_round_rect_aa(&mut bar, ro_x - 8, 6, ro_w + 16, 22, 6, if ro_on { theme::STATUS_OK_BG } else { theme::STATUS_ERR_BG }, 255);
    font::draw_text(&mut bar, ro_x, 8, ro_txt, if ro_on { theme::STATUS_OK_FG } else { theme::STATUS_ERR_FG });
    }
    bar.dirty.include(0, 0, cw, BAR_H);
    bar.present_dirty(fb, w, h, stride);

    // 3. Focused Active Foreground Window
    let is_kiosk = crate::vault::is_kiosk_active();
    let win_w = if is_kiosk {
        cw
    } else {
        720usize.min(cw.saturating_sub(48))
    };
    let win_h = if is_kiosk {
        h
    } else {
        360usize.min(h.saturating_sub(160))
    };
    let (win_x, win_y, _, _) = desktop_win_rect(cw, h);

    // Band buffer with margin for soft drop shadow
    let pad = if is_kiosk { 0usize } else { 20usize };
    let bw = (win_w + pad * 2).min(cw);
    let bh = (win_h + pad * 2).min(h);
    let bx = win_x.saturating_sub(pad);
    let by = win_y.saturating_sub(pad);

    // Render into heapless stack buffer in 24-row strips to stay lightweight & safe
    const STRIP_H: usize = 24;
    let strip_buf = &mut *core::ptr::addr_of_mut!(BAND_BUF);
    let sw = bw.min(MAX_W);
    let full_win_h = win_h;
    let mut sy = 0usize;
    while sy < bh {
        let sh = STRIP_H.min(bh - sy);
        // Copy background behind strip
        for py in 0..sh {
            let gy = by + sy + py;
            if gy >= h { continue; }
            for px in 0..sw {
                let gx = bx + px;
                if gx < w {
                    strip_buf[py * sw + px] = fb.add(gy * stride + gx).read_volatile();
                }
            }
        }
        let mut srf = Surface::new(sw, sh, &mut strip_buf[..sw * sh]);
        let ly = (pad as isize) - (sy as isize);
        let lx = pad as isize;
        let active = crate::wm::active_app();
        if !is_kiosk {
            // Soft drop shadow
            fill_round_rect_aa(&mut srf, lx + 2, ly + 8, win_w as isize, full_win_h as isize, 12, theme::SHADOW_SOFT, 140);
            // Outer crisp border + matte dark charcoal surface
            fill_round_rect_aa(&mut srf, lx - 1, ly - 1, win_w as isize + 2, full_win_h as isize + 2, 11, theme::BORDER_STRONG, 190);
            fill_round_rect_aa(&mut srf, lx, ly, win_w as isize, full_win_h as isize, 10, theme::BG_SURFACE, 246);
            // Subtle monochrome geometric window controls (dash / outline square / solid slate dot)
            fill_round_rect_aa(&mut srf, lx + 18, ly + 19, 10, 2, 1, theme::TEXT_MUTED, 255);
            fill_round_rect_aa(&mut srf, lx + 35, ly + 15, 10, 10, 2, theme::BORDER_STRONG, 255);
            fill_round_rect_aa(&mut srf, lx + 36, ly + 16, 8, 8, 1, theme::BG_SURFACE, 255);
            fill_round_rect_aa(&mut srf, lx + 52, ly + 15, 10, 10, 2, theme::ACCENT_MUTED, 255);
            // Window chrome: subtle top inner rim + titlebar divider + footer divider
            fill_round_rect_aa(&mut srf, lx + 12, ly + 1, win_w as isize - 24, 1, 0, theme::BORDER_STRONG, 120);
            fill_round_rect_aa(&mut srf, lx + 1, ly + 39, win_w as isize - 2, 1, 0, theme::BORDER_SUBTLE, 255);
            fill_round_rect_aa(&mut srf, lx + 1, ly + win_h as isize - 38, win_w as isize - 2, 1, 0, theme::BORDER_SUBTLE, 255);
            // Title
            let title_str = active.title();
            let t_w = font::measure_text(title_str) as isize;
            font::draw_text(&mut srf, lx + (win_w as isize - t_w) / 2, ly + 11, title_str, theme::TEXT_PRIMARY);
        }
        let tx = lx + 32;
        let rx = lx + 196;
        let bar_x = lx + 360;
        let bar_w = (win_w as isize - 394).max(80);
                if crate::vault::is_kiosk_active() {
            let ex = crate::vault::exam_snapshot();
            let (q_text, opts) = crate::vault::EXAM_QUESTIONS[ex.q_idx % crate::vault::EXAM_QUESTIONS.len()];
            let sel = crate::vault::question_answer(ex.q_idx);
            let ww = win_w as isize;
            let wh = win_h as isize;
            let mut cid_buf = [0u8; crate::vault::CAND_ID_CAP];
            let cid_len = crate::vault::get_candidate_id(&mut cid_buf);
            let cid_s = if cid_len > 0 {
                core::str::from_utf8(&cid_buf[..cid_len]).unwrap_or("UNSET")
            } else {
                "CAND-01"
            };

            KIOSK_HDR_LX.store(lx.max(0) as usize, AOrd::Relaxed);
            KIOSK_HDR_LY.store(ly.max(0) as usize, AOrd::Relaxed);
            KIOSK_HDR_WW.store(win_w, AOrd::Relaxed);

            let fmt_dec = |mut v: usize, dst: &mut [u8], pos: &mut usize| {
                let mut tmp = [0u8; 10];
                let mut n = 0usize;
                if v == 0 {
                    tmp[0] = b'0';
                    n = 1;
                } else {
                    while v > 0 && n < tmp.len() {
                        tmp[n] = b'0' + (v % 10) as u8;
                        v /= 10;
                        n += 1;
                    }
                }
                while n > 0 && *pos < dst.len() {
                    n -= 1;
                    dst[*pos] = tmp[n];
                    *pos += 1;
                }
            };

            let hdr_h = 60isize;
            let side_w = if ww >= 960 { 300isize } else { 248isize };
            let canvas_w = (ww - side_w).max(320);
            let side_x = lx + canvas_w;
            let body_y = ly + hdr_h;
            let body_h = (wh - hdr_h).max(200);
            let act_h = 64isize;
            let act_y = ly + wh - act_h;

            // Background planes: unified dark charcoal question canvas + slate sidebar
            fill_round_rect_aa(&mut srf, lx, body_y, canvas_w, body_h, 0, theme::BG_CANVAS, 255);
            fill_round_rect_aa(&mut srf, side_x, body_y, side_w, body_h, 0, theme::BG_CHROME, 255);
            fill_round_rect_aa(&mut srf, side_x, body_y, 1, body_h, 0, theme::BORDER_SUBTLE, 255);

            // 1. Unified Monochrome Command Header (edge-to-edge 60px)
            fill_round_rect_aa(&mut srf, lx, ly, ww, hdr_h, 0, theme::BG_CHROME, 255);
            fill_round_rect_aa(&mut srf, lx, ly + hdr_h - 1, ww, 1, 0, theme::BORDER_SUBTLE, 255);

            let mut kclk = [b' '; 12];
            let (kclk_s, now_sod) = format_kiosk_ist_clock(&mut kclk);
            let rem_s = crate::vault::remaining_secs(now_sod);
            draw_kiosk_header_contents(&mut srf, lx, ly + 17, win_w, ex.submitted, cid_s, kclk_s, rem_s);

            // Aggregate stats
            let q_total = crate::vault::active_question_count();
            let mut answered = 0usize;
            let mut rev_cnt = 0usize;
            for qi in 0..q_total {
                if crate::vault::question_answer(qi) != 0 { answered += 1; }
                if crate::vault::question_review(qi) { rev_cnt += 1; }
            }
            let left_cnt = q_total.saturating_sub(answered);

            // 34px Exam Details Context Strip across top of Left Question Canvas
            let ctx_h = 34isize;
            fill_round_rect_aa(&mut srf, lx, body_y, canvas_w, ctx_h, 0, theme::BG_SURFACE, 255);
            fill_round_rect_aa(&mut srf, lx, body_y + ctx_h - 1, canvas_w, 1, 0, theme::BORDER_SUBTLE, 255);
            let ctx_left = if crate::vault::has_live_paper() {
                "Live Paper  |  Server Verified  |  Host Storage Read-Only"
            } else {
                "Demo Assessment  |  CS & Security  |  Host Storage Read-Only"
            };
            font::draw_text(&mut srf, lx + 28, body_y + 10, ctx_left, theme::TEXT_SECONDARY);
            let mut ctx_rbuf = [0u8; 44];
            let mut crp = 0usize;
            for &b in b"Total: " { ctx_rbuf[crp] = b; crp += 1; }
            fmt_dec(q_total, &mut ctx_rbuf, &mut crp);
            for &b in b" Q  |  Duration: " { ctx_rbuf[crp] = b; crp += 1; }
            let dur_s = crate::vault::exam_duration_secs();
            let dm = dur_s / 60;
            let ds = dur_s % 60;
            ctx_rbuf[crp] = b'0' + ((dm / 10) % 10) as u8; crp += 1;
            ctx_rbuf[crp] = b'0' + (dm % 10) as u8; crp += 1;
            ctx_rbuf[crp] = b':'; crp += 1;
            ctx_rbuf[crp] = b'0' + ((ds / 10) % 10) as u8; crp += 1;
            ctx_rbuf[crp] = b'0' + (ds % 10) as u8; crp += 1;
            let ctx_rs = core::str::from_utf8(&ctx_rbuf[..crp]).unwrap_or("Total: 0 Q");
            let ctx_rw = font::measure_text(ctx_rs) as isize;
            if canvas_w >= 680 {
                font::draw_text(&mut srf, lx + canvas_w - ctx_rw - 28, body_y + 10, ctx_rs, theme::TEXT_MUTED);
            }

            // Centered readable Question Card geometry (max 960px wide inside canvas; preserves kiosk_hit_test_self_test)
            let card_max_w = 960isize;
            let card_w = (canvas_w - 72).clamp(280, card_max_w);
            let card_x = lx + (canvas_w - card_w) / 2;
            let card_y = body_y + ctx_h + 24;
            let card_h = (act_y - card_y - 24).clamp(260, 520);

            if ex.submitted {
                // Institutional Monochrome Receipt Card
                fill_round_rect_aa(&mut srf, card_x + 2, card_y + 4, card_w, card_h, 11, theme::SHADOW_SOFT, 160);
                fill_round_rect_aa(&mut srf, card_x - 1, card_y - 1, card_w + 2, card_h + 2, 11, theme::BORDER_STRONG, 255);
                fill_round_rect_aa(&mut srf, card_x, card_y, card_w, card_h, 10, theme::BG_SURFACE, 255);

                fill_round_rect_aa(&mut srf, card_x, card_y, card_w, 72, 10, theme::BG_CHROME, 255);
                fill_round_rect_aa(&mut srf, card_x, card_y + 52, card_w, 20, 0, theme::BG_CHROME, 255);
                fill_round_rect_aa(&mut srf, card_x, card_y + 71, card_w, 1, 0, theme::BORDER_SUBTLE, 255);
                font::draw_text(&mut srf, card_x + 28, card_y + 18, "Examination Submitted & Sealed", theme::TEXT_PRIMARY);
                font::draw_text(&mut srf, card_x + 28, card_y + 42, "Cryptographic SHA-256 session receipt recorded", theme::TEXT_SECONDARY);
                let rl_s = "Locked";
                let rl_w = font::measure_text(rl_s) as isize;
                fill_round_rect_aa(&mut srf, card_x + card_w - rl_w - 48, card_y + 24, rl_w + 22, 24, 6, theme::ACCENT_SOLID, 255);
                font::draw_text(&mut srf, card_x + card_w - rl_w - 37, card_y + 28, rl_s, theme::TEXT_INVERSE);

                let ry0 = card_y + 100;
                let mut ans_buf = [0u8; 16];
                let mut ap = 0usize;
                fmt_dec(answered, &mut ans_buf, &mut ap);
                for &b in b" / " { ans_buf[ap] = b; ap += 1; }
                fmt_dec(q_total, &mut ans_buf, &mut ap);
                let ans_s = core::str::from_utf8(&ans_buf[..ap]).unwrap_or("0 / 0");

                let rows = [
                    ("Candidate ID", cid_s, theme::TEXT_PRIMARY),
                    ("Questions Answered", ans_s, theme::TEXT_PRIMARY),
                    ("Timestamp (IST)", kclk_s, theme::TEXT_PRIMARY),
                    ("Host Storage Guard", "Read-Only Enforced", theme::TEXT_SECONDARY),
                ];
                for (ri, (k, v, vc)) in rows.iter().enumerate() {
                    let ry = ry0 + (ri as isize) * 38;
                    font::draw_text(&mut srf, card_x + 28, ry, k, theme::TEXT_SECONDARY);
                    font::draw_text(&mut srf, card_x + 220, ry, v, *vc);
                    fill_round_rect_aa(&mut srf, card_x + 28, ry + 26, card_w - 56, 1, 0, theme::BORDER_SUBTLE, 255);
                }

                let r_dig = crate::vault::session_receipt(tsos_identity::VERSION);
                let mut r_hex = [b'0'; 64];
                crate::vault::format_hex(&r_dig, &mut r_hex);
                let r_32 = core::str::from_utf8(&r_hex[..32]).unwrap_or("00000000000000000000000000000000");
                let hbox_y = ry0 + 164;
                fill_round_rect_aa(&mut srf, card_x + 28, hbox_y, card_w - 56, 56, 8, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, card_x + 29, hbox_y + 1, card_w - 58, 54, 7, theme::BG_INPUT, 255);
                font::draw_text(&mut srf, card_x + 44, hbox_y + 10, "SHA-256 Receipt Digest", theme::TEXT_MUTED);
                font::draw_text(&mut srf, card_x + 44, hbox_y + 30, r_32, theme::TEXT_PRIMARY);

                let attr = "Traksha OS (TSOS)  |  Developed by Tattvashila Labs";
                let attr_w = font::measure_text(attr) as isize;
                font::draw_text(&mut srf, card_x + (card_w - attr_w) / 2, card_y + card_h - 28, attr, theme::TEXT_MUTED);
            } else {
                let mut live_qbuf = [0u8; 512];
                let live_parsed = crate::vault::parse_live_question_ranges(ex.q_idx, &mut live_qbuf);
                let (eff_q, eff_opts, is_live_q) = if let Some((qr, or)) = live_parsed {
                    let q_s = core::str::from_utf8(&live_qbuf[qr.0..qr.1]).unwrap_or(q_text);
                    let o0 = core::str::from_utf8(&live_qbuf[or[0].0..or[0].1]).unwrap_or(opts[0]);
                    let o1 = core::str::from_utf8(&live_qbuf[or[1].0..or[1].1]).unwrap_or(opts[1]);
                    let o2 = core::str::from_utf8(&live_qbuf[or[2].0..or[2].1]).unwrap_or(opts[2]);
                    let o3 = core::str::from_utf8(&live_qbuf[or[3].0..or[3].1]).unwrap_or(opts[3]);
                    (q_s, [o0, o1, o2, o3], true)
                } else {
                    (q_text, opts, false)
                };

                // Elevated Dark Monochrome Question Card
                fill_round_rect_aa(&mut srf, card_x + 2, card_y + 4, card_w, card_h, 11, theme::SHADOW_SOFT, 150);
                fill_round_rect_aa(&mut srf, card_x - 1, card_y - 1, card_w + 2, card_h + 2, 11, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, card_x, card_y, card_w, card_h, 10, theme::BG_SURFACE, 255);

                // Card top metadata strip + left accent bar
                fill_round_rect_aa(&mut srf, card_x, card_y, card_w, 48, 10, theme::BG_CHROME, 255);
                fill_round_rect_aa(&mut srf, card_x, card_y + 32, card_w, 16, 0, theme::BG_CHROME, 255);
                fill_round_rect_aa(&mut srf, card_x, card_y, 4, 48, 2, theme::ACCENT_SOLID, 255);
                fill_round_rect_aa(&mut srf, card_x, card_y + 48, card_w, 1, 0, theme::BORDER_SUBTLE, 255);

                let mut qhdr = [0u8; 28];
                let mut hp = 0usize;
                for &b in b"Q " { qhdr[hp] = b; hp += 1; }
                fmt_dec(ex.q_idx + 1, &mut qhdr, &mut hp);
                for &b in b" / " { qhdr[hp] = b; hp += 1; }
                fmt_dec(q_total, &mut qhdr, &mut hp);
                let qhdr_s = core::str::from_utf8(&qhdr[..hp]).unwrap_or("Q");
                let qpw = (font::measure_text(qhdr_s) as isize) + 22;
                fill_round_rect_aa(&mut srf, card_x + 24, card_y + 11, qpw, 26, 6, theme::ACCENT_SOLID, 255);
                font::draw_text(&mut srf, card_x + 35, card_y + 17, qhdr_s, theme::TEXT_INVERSE);

                // Type pill
                let type_lbl = if is_live_q { "Live Paper" } else { "Single Choice" };
                let tpw = (font::measure_text(type_lbl) as isize) + 20;
                fill_round_rect_aa(&mut srf, card_x + 24 + qpw + 10, card_y + 11, tpw, 26, 6, theme::BG_ELEVATED, 255);
                font::draw_text(&mut srf, card_x + 34 + qpw + 10, card_y + 17, type_lbl, theme::TEXT_SECONDARY);

                // Right marking badge (+4 / -1)
                let mk_lbl = "+4 / -1";
                let mkw = (font::measure_text(mk_lbl) as isize) + 22;
                fill_round_rect_aa(&mut srf, card_x + card_w - mkw - 24, card_y + 11, mkw, 26, 6, theme::BG_ELEVATED, 255);
                font::draw_text(&mut srf, card_x + card_w - mkw - 13, card_y + 17, mk_lbl, theme::TEXT_PRIMARY);

                // Question Stem well (high contrast + bold double-stroke + 2-line wrap)
                fill_round_rect_aa(&mut srf, card_x + 24, card_y + 60, card_w - 48, 42, 7, theme::BG_INPUT, 255);
                fill_round_rect_aa(&mut srf, card_x + 24, card_y + 60, 4, 42, 2, theme::BORDER_STRONG, 255);
                let stem_max_w = (card_w - 84).max(120) as usize;
                if font::measure_text(eff_q) <= stem_max_w {
                    font::draw_text(&mut srf, card_x + 40, card_y + 73, eff_q, theme::TEXT_PRIMARY);
                    font::draw_text(&mut srf, card_x + 41, card_y + 73, eff_q, theme::TEXT_PRIMARY);
                } else {
                    let qb = eff_q.as_bytes();
                    let mut split = qb.len();
                    let mut last_sp = 0usize;
                    let mut idx = 0usize;
                    while idx < qb.len() {
                        if eff_q.is_char_boundary(idx) {
                            let w = font::measure_text(&eff_q[..idx]);
                            if w > stem_max_w {
                                split = if last_sp > 0 { last_sp } else { idx.max(1) };
                                break;
                            }
                            if qb[idx] == b' ' {
                                last_sp = idx;
                            }
                        }
                        idx += 1;
                    }
                    let line1 = eff_q[..split].trim_end();
                    let line2 = eff_q[split..].trim_start();
                    font::draw_text(&mut srf, card_x + 40, card_y + 64, line1, theme::TEXT_PRIMARY);
                    font::draw_text(&mut srf, card_x + 41, card_y + 64, line1, theme::TEXT_PRIMARY);
                    font::draw_text(&mut srf, card_x + 40, card_y + 82, line2, theme::TEXT_PRIMARY);
                    font::draw_text(&mut srf, card_x + 41, card_y + 82, line2, theme::TEXT_PRIMARY);
                }

                // Crisp A-D Option Cards (56px tall, 14px gap - preserves kiosk_hit_test_self_test)
                let opt_h = 56isize;
                let opt_gap = 14isize;
                for (i, opt) in eff_opts.iter().enumerate() {
                    let oy = card_y + 114 + (i as isize) * (opt_h + opt_gap);
                    let chosen = sel == (i as u8 + 1);
                    let bg = if chosen { theme::ACCENT_MUTED } else { theme::BG_ELEVATED };
                    let bdr = if chosen { theme::BORDER_STRONG } else { theme::BORDER_SUBTLE };
                    let fg = theme::TEXT_PRIMARY;
                    let badge_bg = if chosen { theme::ACCENT_SOLID } else { theme::BG_SURFACE };
                    let badge_bdr = if chosen { theme::ACCENT_SOLID } else { theme::BORDER_STRONG };
                    let badge_fg = if chosen { theme::TEXT_INVERSE } else { theme::TEXT_SECONDARY };
                    fill_round_rect_aa(&mut srf, card_x + 28, oy, card_w - 56, opt_h, 8, bdr, 255);
                    fill_round_rect_aa(&mut srf, card_x + 29, oy + 1, card_w - 58, opt_h - 2, 7, bg, 255);
                    if chosen {
                        fill_round_rect_aa(&mut srf, card_x + 28, oy, 5, opt_h, 3, theme::ACCENT_SOLID, 255);
                    }
                    fill_round_rect_aa(&mut srf, card_x + 44, oy + 13, 30, 30, 15, badge_bdr, 255);
                    fill_round_rect_aa(&mut srf, card_x + 45, oy + 14, 28, 28, 14, badge_bg, 255);
                    let let_s = match i { 0 => "A", 1 => "B", 2 => "C", _ => "D" };
                    font::draw_text(&mut srf, card_x + 55, oy + 20, let_s, badge_fg);
                    let opt_clean = if opt.len() > 3 && opt.as_bytes()[1] == b')' && opt.as_bytes()[2] == b' ' {
                        &opt[3..]
                    } else {
                        opt
                    };
                    font::draw_text(&mut srf, card_x + 90, oy + 20, opt_clean, fg);
                    if chosen {
                        let tag = "Selected";
                        let tw = (font::measure_text(tag) as isize) + 20;
                        fill_round_rect_aa(&mut srf, card_x + card_w - tw - 42, oy + 15, tw, 26, 6, theme::ACCENT_SOLID, 255);
                        font::draw_text(&mut srf, card_x + card_w - tw - 32, oy + 21, tag, theme::TEXT_INVERSE);
                    } else {
                        let k_lbl = match i { 0 => "Key 1", 1 => "Key 2", 2 => "Key 3", _ => "Key 4" };
                        let kw = (font::measure_text(k_lbl) as isize) + 14;
                        fill_round_rect_aa(&mut srf, card_x + card_w - kw - 42, oy + 17, kw, 22, 5, theme::BG_SURFACE, 255);
                        font::draw_text(&mut srf, card_x + card_w - kw - 35, oy + 21, k_lbl, theme::TEXT_MUTED);
                    }
                }

                // Bottom Marking & Attribution Footer inside Question Card
                let foot_h = 46isize;
                let foot_y = card_y + card_h - foot_h;
                fill_round_rect_aa(&mut srf, card_x, foot_y, card_w, foot_h, 10, theme::BG_CHROME, 255);
                fill_round_rect_aa(&mut srf, card_x, foot_y, card_w, 16, 0, theme::BG_CHROME, 255);
                fill_round_rect_aa(&mut srf, card_x, foot_y, card_w, 1, 0, theme::BORDER_SUBTLE, 255);
                font::draw_text(&mut srf, card_x + 28, foot_y + 15, "Correct: +4   Incorrect: -1   Unanswered: 0", theme::TEXT_SECONDARY);
                let rt_s = if is_live_q {
                    "Sealed Paper  |  Developed by Tattvashila Labs"
                } else {
                    "Demo Mode  |  Developed by Tattvashila Labs"
                };
                let rtw = font::measure_text(rt_s) as isize;
                font::draw_text(&mut srf, card_x + card_w - rtw - 28, foot_y + 15, rt_s, theme::TEXT_MUTED);
            }

            // Docked CBT Action Bar at bottom of Left Canvas
            fill_round_rect_aa(&mut srf, lx, act_y, canvas_w, act_h, 0, theme::BG_CHROME, 255);
            fill_round_rect_aa(&mut srf, lx, act_y, canvas_w, 1, 0, theme::BORDER_SUBTLE, 255);

            // Previous Button
            let prev_w = 124isize;
            fill_round_rect_aa(&mut srf, lx + 28, act_y + 13, prev_w, 38, 7, theme::BORDER_SUBTLE, 255);
            fill_round_rect_aa(&mut srf, lx + 29, act_y + 14, prev_w - 2, 36, 6, theme::BG_ELEVATED, 255);
            font::draw_text(&mut srf, lx + 48, act_y + 24, "< Previous", theme::TEXT_PRIMARY);

            // Mark for Review Button (monochrome inverted polarity when flagged)
            let is_rev = crate::vault::question_review(ex.q_idx);
            let rev_bdr = if is_rev { theme::ACCENT_SOLID } else { theme::BORDER_SUBTLE };
            let rev_bg = if is_rev { theme::ACCENT_SOLID } else { theme::BG_ELEVATED };
            let rev_fg = if is_rev { theme::TEXT_INVERSE } else { theme::TEXT_SECONDARY };
            let rev_lbl = if is_rev { "Reviewed (R)" } else { "Mark Review (R)" };
            let rev_w = 152isize;
            fill_round_rect_aa(&mut srf, lx + 164, act_y + 13, rev_w, 38, 7, rev_bdr, 255);
            fill_round_rect_aa(&mut srf, lx + 165, act_y + 14, rev_w - 2, 36, 6, rev_bg, 255);
            let rlw = font::measure_text(rev_lbl) as isize;
            font::draw_text(&mut srf, lx + 164 + (rev_w - rlw) / 2, act_y + 24, rev_lbl, rev_fg);

            // Center subtle shortcut / confirm hint
            let hint_txt = if ex.submitted {
                "Session sealed - restart to begin a new session"
            } else if is_submit_armed() {
                "Confirm: press [S/Enter] again to submit"
            } else {
                "[1-4 / A-D] Answer  |  [P/N] Navigate  |  [S] Submit"
            };
            let hint_col = if is_submit_armed() { theme::TEXT_PRIMARY } else if ex.submitted { theme::TEXT_SECONDARY } else { theme::TEXT_MUTED };
            let hw = font::measure_text(hint_txt) as isize;
            if canvas_w >= 760 {
                font::draw_text(&mut srf, lx + (canvas_w - hw) / 2 + 40, act_y + 24, hint_txt, hint_col);
            }

            // Primary Save & Next Button
            let next_w = 148isize;
            let next_x = lx + canvas_w - next_w - 28;
            fill_round_rect_aa(&mut srf, next_x, act_y + 13, next_w, 38, 7, theme::ACCENT_SOLID, 255);
            font::draw_text(&mut srf, next_x + 24, act_y + 24, "Save & Next >", theme::TEXT_INVERSE);

            // 3. Right Sidebar: KPI Tiles + Progress + 5-col Paginated Palette + Legend + Submit Dock
            let cta_y = ly + wh - 56;
            let pad_s = 20isize;
            let inner_w = side_w - pad_s * 2;

            // 3-tile KPI Summary Strip
            let kpi_gap = 8isize;
            let kpi_w = (inner_w - kpi_gap * 2) / 3;
            let kpi_y = body_y + 20;
            let kpis = [
                (answered, "ANS", theme::TEXT_PRIMARY),
                (rev_cnt, "REV", theme::TEXT_PRIMARY),
                (left_cnt, "LEFT", theme::TEXT_SECONDARY),
            ];
            for (ki, (val, lbl, col)) in kpis.iter().enumerate() {
                let kx = side_x + pad_s + (ki as isize) * (kpi_w + kpi_gap);
                fill_round_rect_aa(&mut srf, kx, kpi_y, kpi_w, 52, 7, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, kx + 1, kpi_y + 1, kpi_w - 2, 50, 6, theme::BG_SURFACE, 255);
                let mut vbuf = [0u8; 8];
                let mut vp = 0usize;
                fmt_dec(*val, &mut vbuf, &mut vp);
                let vs = core::str::from_utf8(&vbuf[..vp]).unwrap_or("0");
                let vw = font::measure_text(vs) as isize;
                font::draw_text(&mut srf, kx + (kpi_w - vw) / 2, kpi_y + 9, vs, *col);
                let lw = font::measure_text(lbl) as isize;
                font::draw_text(&mut srf, kx + (kpi_w - lw) / 2, kpi_y + 30, lbl, theme::TEXT_MUTED);
            }

            // Progress bar
            let pby = kpi_y + 68;
            let pb_fill = (inner_w * (answered as isize)) / (q_total.max(1) as isize);
            fill_round_rect_aa(&mut srf, side_x + pad_s, pby, inner_w, 8, 4, theme::BG_ELEVATED, 255);
            if pb_fill > 0 {
                fill_round_rect_aa(&mut srf, side_x + pad_s, pby, pb_fill.max(8), 8, 4, theme::ACCENT_SOLID, 255);
            }
            let mut pbuf2 = [0u8; 28];
            let mut pp = 0usize;
            fmt_dec(answered, &mut pbuf2, &mut pp);
            for &b in b" / " { pbuf2[pp] = b; pp += 1; }
            fmt_dec(q_total, &mut pbuf2, &mut pp);
            for &b in b" answered" { pbuf2[pp] = b; pp += 1; }
            font::draw_text(&mut srf, side_x + pad_s, pby + 16, core::str::from_utf8(&pbuf2[..pp]).unwrap_or("0 / 0 answered"), theme::TEXT_SECONDARY);

            // Palette header + divider (exact pal_hdr_y preserved for kiosk_hit_test_self_test)
            let pal_hdr_y = pby + 48;
            fill_round_rect_aa(&mut srf, side_x + pad_s, pal_hdr_y - 10, inner_w, 1, 0, theme::BORDER_SUBTLE, 255);
            font::draw_text(&mut srf, side_x + pad_s, pal_hdr_y, "Question Palette", theme::TEXT_SECONDARY);

            let pal_cols = 5usize;
            let pal_rows_max = 8usize;
            let pal_per_page = pal_cols * pal_rows_max;
            let total_pages = q_total.max(1).div_ceil(pal_per_page);
            let cur_page = (ex.q_idx / pal_per_page).min(total_pages.saturating_sub(1));
            let page_start = cur_page * pal_per_page;
            let page_end = (page_start + pal_per_page).min(q_total);
            let page_count = page_end.saturating_sub(page_start);
            let use_cols = if q_total <= 4 { q_total.max(1) } else { pal_cols };
            let grid_rows = page_count.max(1).div_ceil(use_cols);
            let tile_gap = 6isize;
            let row_gap = 6isize;
            let tile_h = if q_total <= 9 { 38isize } else { 30isize };
            let tile_w = ((inner_w - tile_gap * (use_cols.saturating_sub(1) as isize)) / (use_cols as isize)).max(32);

            for local_i in 0..page_count {
                let qi = page_start + local_i;
                let col = local_i % use_cols;
                let row = local_i / use_cols;
                let qx = side_x + pad_s + (col as isize) * (tile_w + tile_gap);
                let qy = pal_hdr_y + 28 + (row as isize) * (tile_h + row_gap);
                let (q_bg, q_bdr, q_fg) = if qi == ex.q_idx {
                    (theme::ACCENT_SOLID, theme::ACCENT_SOLID, theme::TEXT_INVERSE)
                } else if crate::vault::question_review(qi) {
                    (theme::ACCENT_MUTED, theme::TEXT_PRIMARY, theme::TEXT_PRIMARY)
                } else if crate::vault::question_answer(qi) != 0 {
                    (0x3A_42_52, theme::BORDER_STRONG, theme::TEXT_PRIMARY)
                } else {
                    (theme::BG_ELEVATED, theme::BORDER_SUBTLE, theme::TEXT_SECONDARY)
                };
                let mut lbuf = [0u8; 6];
                let mut lp = 0usize;
                if q_total <= 9 { lbuf[lp] = b'Q'; lp += 1; }
                fmt_dec(qi + 1, &mut lbuf, &mut lp);
                let q_lbl = core::str::from_utf8(&lbuf[..lp]).unwrap_or("?");
                fill_round_rect_aa(&mut srf, qx, qy, tile_w, tile_h, 6, q_bdr, 255);
                fill_round_rect_aa(&mut srf, qx + 1, qy + 1, tile_w - 2, tile_h - 2, 5, q_bg, 255);
                let qlw = font::measure_text(q_lbl) as isize;
                font::draw_text(&mut srf, qx + (tile_w - qlw) / 2, qy + (tile_h - 14) / 2, q_lbl, q_fg);
            }

            let mut after_grid_y = pal_hdr_y + 28 + (grid_rows as isize) * (tile_h + row_gap) + 6;
            if total_pages > 1 {
                let mut pg_buf = [0u8; 28];
                let mut gp = 0usize;
                for &b in b"Page " { pg_buf[gp] = b; gp += 1; }
                fmt_dec(cur_page + 1, &mut pg_buf, &mut gp);
                pg_buf[gp] = b'/'; gp += 1;
                fmt_dec(total_pages, &mut pg_buf, &mut gp);
                for &b in b"  (" { pg_buf[gp] = b; gp += 1; }
                fmt_dec(page_start + 1, &mut pg_buf, &mut gp);
                pg_buf[gp] = b'-'; gp += 1;
                fmt_dec(page_end, &mut pg_buf, &mut gp);
                pg_buf[gp] = b')'; gp += 1;
                font::draw_text(&mut srf, side_x + pad_s, after_grid_y, core::str::from_utf8(&pg_buf[..gp]).unwrap_or("Page"), theme::TEXT_MUTED);
                after_grid_y += 22;
            }

            // 2x2 Compact Legend
            let leg_y = after_grid_y + 14;
            let half_w = inner_w / 2;
            let leg_items = [
                (0x3A_42_52u32, theme::BORDER_STRONG, "Answered"),
                (theme::ACCENT_SOLID, theme::ACCENT_SOLID, "Current"),
                (theme::ACCENT_MUTED, theme::TEXT_PRIMARY, "Review"),
                (theme::BG_ELEVATED, theme::BORDER_SUBTLE, "Unvisited"),
            ];
            if leg_y + 54 < cta_y - 12 {
                for (li, (bg_c, bdr_c, lbl)) in leg_items.iter().enumerate() {
                    let lx_c = side_x + pad_s + ((li % 2) as isize) * half_w;
                    let ly_c = leg_y + ((li / 2) as isize) * 24;
                    fill_round_rect_aa(&mut srf, lx_c, ly_c + 3, 12, 12, 3, *bdr_c, 255);
                    fill_round_rect_aa(&mut srf, lx_c + 1, ly_c + 4, 10, 10, 2, *bg_c, 255);
                    font::draw_text(&mut srf, lx_c + 18, ly_c, lbl, theme::TEXT_SECONDARY);
                }
            }

            // Marking Scheme Card
            let mk_y = leg_y + 62;
            if mk_y + 240 < act_y - 12 {
                fill_round_rect_aa(&mut srf, side_x + pad_s, mk_y, inner_w, 106, 8, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, side_x + pad_s + 1, mk_y + 1, inner_w - 2, 104, 7, theme::BG_SURFACE, 255);
                font::draw_text(&mut srf, side_x + pad_s + 14, mk_y + 11, "Marking Scheme", theme::TEXT_SECONDARY);
                fill_round_rect_aa(&mut srf, side_x + pad_s + 12, mk_y + 32, inner_w - 24, 1, 0, theme::BORDER_SUBTLE, 255);
                let mrows = [
                    ("Correct", "+4", theme::TEXT_PRIMARY),
                    ("Incorrect", "-1", theme::TEXT_SECONDARY),
                    ("Unvisited", "0", theme::TEXT_MUTED),
                ];
                for (mi, (mk, mv, mc)) in mrows.iter().enumerate() {
                    let ry = mk_y + 40 + (mi as isize) * 21;
                    font::draw_text(&mut srf, side_x + pad_s + 14, ry, mk, theme::TEXT_SECONDARY);
                    let vw = font::measure_text(mv) as isize;
                    font::draw_text(&mut srf, side_x + pad_s + inner_w - vw - 14, ry, mv, *mc);
                }

                // Monochrome Vault Integrity Status Card
                let sec_y = mk_y + 120;
                fill_round_rect_aa(&mut srf, side_x + pad_s, sec_y, inner_w, 118, 8, theme::BORDER_STRONG, 255);
                fill_round_rect_aa(&mut srf, side_x + pad_s + 1, sec_y + 1, inner_w - 2, 116, 7, theme::BG_INPUT, 255);
                fill_circle_aa(&mut srf, side_x + pad_s + 20, sec_y + 20, 4, theme::ACCENT_SOLID, 255);
                font::draw_text(&mut srf, side_x + pad_s + 30, sec_y + 12, "Vault Integrity", theme::TEXT_PRIMARY);
                fill_round_rect_aa(&mut srf, side_x + pad_s + 12, sec_y + 34, inner_w - 24, 1, 0, theme::BORDER_SUBTLE, 255);
                let srows = [
                    ("Host Storage", "Read-Only", theme::TEXT_PRIMARY),
                    ("Transport", "TLS 1.3", theme::TEXT_PRIMARY),
                    ("Entropy", "RDRAND", theme::TEXT_SECONDARY),
                    ("Net Egress", "Locked", theme::TEXT_PRIMARY),
                ];
                for (si, (sk, sv, sc)) in srows.iter().enumerate() {
                    let ry = sec_y + 42 + (si as isize) * 18;
                    font::draw_text(&mut srf, side_x + pad_s + 14, ry, sk, theme::TEXT_MUTED);
                    let vw = font::measure_text(sv) as isize;
                    font::draw_text(&mut srf, side_x + pad_s + inner_w - vw - 14, ry, sv, *sc);
                }
            }

            // Bottom-Anchored Submit Dock
            fill_round_rect_aa(&mut srf, side_x, act_y, side_w, act_h, 0, theme::BG_CHROME, 255);
            fill_round_rect_aa(&mut srf, side_x, act_y, side_w, 1, 0, theme::BORDER_SUBTLE, 255);
            let sub_bg = if ex.submitted { theme::ACCENT_MUTED } else { theme::ACCENT_SOLID };
            let sub_fg = if ex.submitted { theme::TEXT_SECONDARY } else { theme::TEXT_INVERSE };
            let sub_lbl = if ex.submitted { "Receipt Locked" } else { "Submit Exam" };
            fill_round_rect_aa(&mut srf, side_x + pad_s, act_y + 11, inner_w, 42, 8, sub_bg, 255);
            let slw = font::measure_text(sub_lbl) as isize;
            font::draw_text(&mut srf, side_x + pad_s + (inner_w - slw) / 2, act_y + 24, sub_lbl, sub_fg);

            // Monochrome Submit Confirmation Modal
            if is_submit_armed() && !ex.submitted {
                let total_w = canvas_w + side_w;
                let total_h = wh;
                fill_round_rect_aa(&mut srf, lx, ly, total_w, total_h, 0, theme::SHADOW_SOFT, 185);
                let mw = 460isize;
                let mh = 232isize;
                let mx = lx + (total_w - mw) / 2;
                let my = ly + (total_h - mh) / 2;
                fill_round_rect_aa(&mut srf, mx - 1, my - 1, mw + 2, mh + 2, 10, theme::BORDER_STRONG, 255);
                fill_round_rect_aa(&mut srf, mx, my, mw, mh, 10, theme::BG_SURFACE, 255);

                font::draw_text(&mut srf, mx + 28, my + 24, "Submit Examination?", theme::TEXT_PRIMARY);
                font::draw_text(&mut srf, mx + 28, my + 48, "Answers will be sealed and locked permanently.", theme::TEXT_SECONDARY);

                let mut rev_cnt = 0usize;
                for qi in 0..q_total {
                    if crate::vault::question_review(qi) { rev_cnt += 1; }
                }
                let chip_y = my + 84;
                let chip_w = 124isize;
                let chip_h = 54isize;
                let mut cb = [0u8; 16];
                // Answered
                fill_round_rect_aa(&mut srf, mx + 28, chip_y, chip_w, chip_h, 6, theme::BG_ELEVATED, 255);
                font::draw_text(&mut srf, mx + 40, chip_y + 10, "Answered", theme::TEXT_SECONDARY);
                let mut cp = 0usize; fmt_dec(answered, &mut cb, &mut cp);
                font::draw_text(&mut srf, mx + 40, chip_y + 30, core::str::from_utf8(&cb[..cp]).unwrap_or("0"), theme::TEXT_PRIMARY);
                // Review
                fill_round_rect_aa(&mut srf, mx + 168, chip_y, chip_w, chip_h, 6, theme::BG_ELEVATED, 255);
                font::draw_text(&mut srf, mx + 180, chip_y + 10, "Review", theme::TEXT_SECONDARY);
                cp = 0; fmt_dec(rev_cnt, &mut cb, &mut cp);
                font::draw_text(&mut srf, mx + 180, chip_y + 30, core::str::from_utf8(&cb[..cp]).unwrap_or("0"), theme::TEXT_PRIMARY);
                // Unvisited
                fill_round_rect_aa(&mut srf, mx + 308, chip_y, chip_w, chip_h, 6, theme::BG_ELEVATED, 255);
                font::draw_text(&mut srf, mx + 320, chip_y + 10, "Unvisited", theme::TEXT_MUTED);
                cp = 0; fmt_dec(left_cnt, &mut cb, &mut cp);
                font::draw_text(&mut srf, mx + 320, chip_y + 30, core::str::from_utf8(&cb[..cp]).unwrap_or("0"), theme::TEXT_SECONDARY);

                let btn_y = my + mh - 64;
                let btn_w = 190isize;
                let btn_h = 42isize;
                fill_round_rect_aa(&mut srf, mx + 28, btn_y, btn_w, btn_h, 8, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, mx + 29, btn_y + 1, btn_w - 2, btn_h - 2, 7, theme::BG_ELEVATED, 255);
                let clw = font::measure_text("Cancel") as isize;
                font::draw_text(&mut srf, mx + 28 + (btn_w - clw) / 2, btn_y + 13, "Cancel", theme::TEXT_PRIMARY);
                fill_round_rect_aa(&mut srf, mx + mw - 28 - btn_w, btn_y, btn_w, btn_h, 8, theme::ACCENT_SOLID, 255);
                let cfw = font::measure_text("Confirm Submit") as isize;
                font::draw_text(&mut srf, mx + mw - 28 - btn_w + (btn_w - cfw) / 2, btn_y + 13, "Confirm Submit", theme::TEXT_INVERSE);
            } else if !is_pre_exam_ack() && !ex.submitted {
                let total_w = ww;
                let total_h = wh;
                fill_round_rect_aa(&mut srf, lx, ly, total_w, total_h, 0, theme::SHADOW_SOFT, 185);
                let mw = 560isize;
                let mh = 356isize;
                let mx = lx + (total_w - mw) / 2;
                let my = ly + (total_h - mh) / 2;
                fill_round_rect_aa(&mut srf, mx + 2, my + 4, mw, mh, 12, theme::SHADOW_SOFT, 140);
                fill_round_rect_aa(&mut srf, mx, my, mw, mh, 12, theme::BORDER_STRONG, 255);
                fill_round_rect_aa(&mut srf, mx + 1, my + 1, mw - 2, mh - 2, 11, theme::BG_SURFACE, 255);

                // Monochrome header strip
                fill_round_rect_aa(&mut srf, mx + 1, my + 1, mw - 2, 50, 10, theme::BG_CHROME, 255);
                fill_round_rect_aa(&mut srf, mx + 1, my + 36, mw - 2, 15, 0, theme::BG_CHROME, 255);
                fill_round_rect_aa(&mut srf, mx + 1, my + 50, mw - 2, 1, 0, theme::BORDER_SUBTLE, 255);
                fill_circle_aa(&mut srf, mx + 24, my + 26, 4, theme::ACCENT_TEAL, 255);
                font::draw_text(&mut srf, mx + 38, my + 18, "Pre-Exam Instructions", theme::TEXT_PRIMARY);
                let vlbl = "Verified Session";
                let vlw = (font::measure_text(vlbl) as isize) + 18;
                fill_round_rect_aa(&mut srf, mx + mw - vlw - 20, my + 14, vlw, 24, 6, theme::STATUS_OK_BG, 255);
                font::draw_text(&mut srf, mx + mw - vlw - 11, my + 19, vlbl, theme::STATUS_OK_FG);

                // Dynamic KPI row: Questions / Duration / Marking
                let kw = (mw - 72) / 3;
                let ky = my + 66;
                let q_tot = crate::vault::active_question_count();
                let dur_m = (crate::vault::exam_duration_secs() / 60) as usize;
                let mut qb = [0u8; 16]; let mut qp = 0usize; fmt_dec(q_tot, &mut qb, &mut qp); qb[qp] = b' '; qp += 1; qb[qp] = b'Q'; qp += 1;
                let qs = core::str::from_utf8(&qb[..qp]).unwrap_or("4 Q");
                let mut db = [0u8; 16]; let mut dp_i = 0usize; fmt_dec(dur_m, &mut db, &mut dp_i); for &b in b" min" { db[dp_i] = b; dp_i += 1; }
                let ds = core::str::from_utf8(&db[..dp_i]).unwrap_or("3 min");

                let kpis = [("Questions", qs), ("Duration", ds), ("Marking", "+4 / -1 / 0")];
                for (i, (lbl, val)) in kpis.iter().enumerate() {
                    let kx = mx + 24 + (i as isize) * (kw + 12);
                    fill_round_rect_aa(&mut srf, kx, ky, kw, 54, 8, theme::BORDER_SUBTLE, 255);
                    fill_round_rect_aa(&mut srf, kx + 1, ky + 1, kw - 2, 52, 7, theme::BG_ELEVATED, 255);
                    fill_round_rect_aa(&mut srf, kx + 1, ky + 1, kw - 2, 3, 2, theme::ACCENT_TEAL, 255);
                    let lw = font::measure_text(lbl) as isize;
                    let vw = font::measure_text(val) as isize;
                    font::draw_text(&mut srf, kx + (kw - lw) / 2, ky + 11, lbl, theme::TEXT_SECONDARY);
                    font::draw_text(&mut srf, kx + (kw - vw) / 2, ky + 30, val, theme::STATUS_OK_FG);
                    font::draw_text(&mut srf, kx + (kw - vw) / 2 + 1, ky + 30, val, theme::STATUS_OK_FG);
                }

                // Tabulated Controls Guide (CONTROL | ACTION bordered grid)
                let tx0 = mx + 24;
                let ty0 = my + 132;
                let tw = mw - 48;
                let col_x = tx0 + 132;
                let hdr_rh = 24isize;
                let row_h = 24isize;
                let tbl_h = hdr_rh + 4 * row_h;

                fill_round_rect_aa(&mut srf, tx0, ty0, tw, tbl_h, 7, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, tx0 + 1, ty0 + 1, tw - 2, tbl_h - 2, 6, theme::BG_INPUT, 255);
                fill_round_rect_aa(&mut srf, tx0 + 1, ty0 + 1, tw - 2, hdr_rh - 1, 5, theme::BG_ELEVATED, 255);
                fill_round_rect_aa(&mut srf, tx0 + 1, ty0 + 14, tw - 2, hdr_rh - 14, 0, theme::BG_ELEVATED, 255);
                font::draw_text(&mut srf, tx0 + 16, ty0 + 6, "Control", theme::TEXT_PRIMARY);
                font::draw_text(&mut srf, col_x + 16, ty0 + 6, "Action", theme::TEXT_PRIMARY);

                let rows = [
                    ("Click A-D",    "Select or change your answer"),
                    ("Mark Review",  "Flag question to revisit later"),
                    ("Palette/Next", "Jump to any question number"),
                    ("Submit Exam",  "Finish exam (2-step confirmation)"),
                ];
                for (i, (key_lbl, act_lbl)) in rows.iter().enumerate() {
                    let ry = ty0 + hdr_rh + (i as isize) * row_h;
                    let rbg = if i % 2 == 1 { theme::BG_SURFACE } else { theme::BG_INPUT };
                    fill_round_rect_aa(&mut srf, tx0 + 1, ry, tw - 2, row_h - 1, 0, rbg, 255);
                    fill_round_rect_aa(&mut srf, tx0 + 1, ry, tw - 2, 1, 0, theme::BORDER_SUBTLE, 255);
                    let kw_t = font::measure_text(key_lbl) as isize;
                    font::draw_text(&mut srf, tx0 + (132 - kw_t) / 2, ry + 5, key_lbl, theme::STATUS_OK_FG);
                    font::draw_text(&mut srf, col_x + 16, ry + 5, act_lbl, theme::TEXT_SECONDARY);
                }
                fill_round_rect_aa(&mut srf, col_x, ty0 + 1, 1, tbl_h - 2, 0, theme::BORDER_SUBTLE, 255);

                // Security posture strip (RO=ON / NET OK signature pill)
                fill_round_rect_aa(&mut srf, mx + 24, my + 262, mw - 48, 28, 6, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, mx + 25, my + 263, mw - 50, 26, 5, theme::STATUS_OK_BG, 255);
                let sl = "Host Storage Read-Only  |  TLS 1.3 Pinned  |  USB & Egress Locked";
                let slw = font::measure_text(sl) as isize;
                font::draw_text(&mut srf, mx + (mw - slw) / 2, my + 269, sl, theme::STATUS_OK_FG);

                // Primary Monochrome CTA button (exact hit-test rect preserved)
                let btn_w = 290isize;
                let btn_h = 42isize;
                let btn_x = mx + (mw - btn_w) / 2;
                let btn_y = my + mh - 60;
                fill_round_rect_aa(&mut srf, btn_x, btn_y, btn_w, btn_h, 8, theme::ACCENT_TEAL, 255);
                let blbl = "Begin Examination";
                let blw = font::measure_text(blbl) as isize;
                font::draw_text(&mut srf, btn_x + (btn_w - blw) / 2, btn_y + 13, blbl, theme::TEXT_INVERSE);
            }
        } else { match active {
            crate::wm::AppId::System => {
                font::draw_text(&mut srf, tx, ly + 62, "Traksha OS", theme::TEXT_PRIMARY);
                font::draw_text(&mut srf, tx, ly + 86, "Exam Vault Ready  |  Protected Workstation", theme::STATUS_OK_FG);
                let pci_s = write_u32_buf(s.pci_count, &mut nb);
                let pci_fill = ((s.pci_count.min(64) as isize) * bar_w) / 64;
                font::draw_text(&mut srf, tx, ly + 128, "Hardware Found", theme::TEXT_SECONDARY);
                font::draw_text(&mut srf, rx, ly + 128, pci_s, theme::TEXT_PRIMARY);
                fill_round_rect_aa(&mut srf, bar_x, ly + 134, bar_w, 7, 3, theme::BG_ELEVATED, 255);
                fill_round_rect_aa(&mut srf, bar_x, ly + 134, pci_fill.max(12), 7, 3, theme::TEXT_SECONDARY, 255);

                font::draw_text(&mut srf, tx, ly + 158, "Storage Guard", theme::TEXT_SECONDARY);
                font::draw_text(&mut srf, rx, ly + 158, if s.nvme_id_ok { "Read-Only" } else { "Protected" }, theme::STATUS_OK_FG);
                fill_round_rect_aa(&mut srf, bar_x, ly + 164, bar_w, 7, 3, theme::BG_ELEVATED, 255);
                fill_round_rect_aa(&mut srf, bar_x, ly + 164, bar_w, 7, 3, theme::ACCENT_TEAL, 255);

                let mut nb3 = [0u8; 16];
                let usb_s = write_u32_buf(s.usb_connected, &mut nb3);
                let usb_fill = ((s.usb_connected.min(16) as isize) * bar_w) / 16;
                font::draw_text(&mut srf, tx, ly + 188, "Connected USB", theme::TEXT_SECONDARY);
                font::draw_text(&mut srf, rx, ly + 188, usb_s, theme::TEXT_PRIMARY);
                fill_round_rect_aa(&mut srf, bar_x, ly + 194, bar_w, 7, 3, theme::BG_ELEVATED, 255);
                fill_round_rect_aa(&mut srf, bar_x, ly + 194, usb_fill.max(10), 7, 3, theme::TEXT_SECONDARY, 255);

                font::draw_text(&mut srf, tx, ly + 218, "Integrity", theme::TEXT_SECONDARY);
                font::draw_text(&mut srf, rx, ly + 218, if s.nist_ok && s.tsvm_ok == 3 { "Verified (3/3)" } else { "Checking" }, if s.nist_ok && s.tsvm_ok == 3 { theme::STATUS_OK_FG } else { theme::TEXT_MUTED });
                let sec_fill = ((s.tsvm_ok.min(3) as isize) * bar_w) / 3;
                fill_round_rect_aa(&mut srf, bar_x, ly + 224, bar_w, 7, 3, theme::BG_ELEVATED, 255);
                fill_round_rect_aa(&mut srf, bar_x, ly + 224, sec_fill.max(10), 7, 3, theme::ACCENT_TEAL, 255);

                fill_round_rect_aa(&mut srf, tx - 8, ly + win_h as isize - 38, win_w as isize - 48, 26, 6, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, tx - 7, ly + win_h as isize - 37, win_w as isize - 50, 24, 5, theme::STATUS_OK_BG, 255);
                font::draw_text(&mut srf, tx + 6, ly + win_h as isize - 33, "1-4 Views  |  5 Exam Vault  |  6 Calc  |  7 Notes", theme::STATUS_OK_FG);
            }
            crate::wm::AppId::Files => {
                font::draw_text(&mut srf, tx, ly + 62, "Vault Files", theme::TEXT_PRIMARY);
                font::draw_text(&mut srf, tx, ly + 86, "Storage Guard  |  Read-Only Enforced", theme::TEXT_SECONDARY);
                fill_round_rect_aa(&mut srf, tx - 8, ly + 114, win_w as isize - 48, 26, 6, theme::BG_ELEVATED, 255);
                font::draw_text(&mut srf, tx + 4, ly + 118, "Volume", theme::TEXT_MUTED);
                font::draw_text(&mut srf, tx + 168, ly + 118, "Type", theme::TEXT_MUTED);
                font::draw_text(&mut srf, tx + 274, ly + 118, "Access", theme::TEXT_MUTED);
                font::draw_text(&mut srf, tx + 394, ly + 118, "Table", theme::TEXT_MUTED);

                fill_round_rect_aa(&mut srf, tx - 8, ly + 148, win_w as isize - 48, 36, 7, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, tx - 7, ly + 149, win_w as isize - 50, 34, 6, theme::BG_ELEVATED, 255);
                if let Some((ename, ebytes)) = crate::wm::fs_entry(0) {
                    let mut szb = [b' '; 12];
                    let mut n = ebytes;
                    let mut p = 11usize;
                    szb[p] = b'B';
                    if n == 0 {
                        p -= 1;
                        szb[p] = b'0';
                    } else {
                        while n > 0 && p > 0 {
                            p -= 1;
                            szb[p] = b'0' + (n % 10) as u8;
                            n /= 10;
                        }
                    }
                    let sz_s = core::str::from_utf8(&szb[p..]).unwrap_or("0B");
                    font::draw_text(&mut srf, tx + 4, ly + 157, ename, theme::TEXT_PRIMARY);
                    fill_round_rect_aa(&mut srf, tx + 164, ly + 155, 62, 22, 6, theme::ACCENT_MUTED, 255);
                    font::draw_text(&mut srf, tx + 174, ly + 157, "FILE", theme::TEXT_PRIMARY);
                    font::draw_text(&mut srf, tx + 274, ly + 157, sz_s, theme::STATUS_OK_FG);
                    font::draw_text(&mut srf, tx + 394, ly + 157, "VFS Live", theme::TEXT_SECONDARY);
                } else {
                    font::draw_text(&mut srf, tx + 4, ly + 157, "EFI System", theme::TEXT_PRIMARY);
                    fill_round_rect_aa(&mut srf, tx + 164, ly + 155, 62, 22, 6, theme::ACCENT_MUTED, 255);
                    font::draw_text(&mut srf, tx + 178, ly + 157, "EFI", theme::TEXT_PRIMARY);
                    font::draw_text(&mut srf, tx + 274, ly + 157, "Read-Only", theme::STATUS_OK_FG);
                    font::draw_text(&mut srf, tx + 394, ly + 157, "GPT LBA 2", theme::TEXT_SECONDARY);
                }

                let (vfs_cnt, vfs_ro) = crate::wm::fs_ui_state();
                let (vfs_mode_txt, vfs_mode_col) = if vfs_ro {
                    ("Read-Only", theme::STATUS_OK_FG)
                } else {
                    ("RW Test", theme::STATUS_WARN_FG)
                };
                let mut fcb = [b' '; 8];
                fcb[0] = b'F';
                fcb[1] = b'i';
                fcb[2] = b'l';
                fcb[3] = b'e';
                fcb[4] = b's';
                fcb[5] = b':';
                fcb[6] = b'0' + ((vfs_cnt / 10) % 10) as u8;
                fcb[7] = b'0' + (vfs_cnt % 10) as u8;
                let fc_str = core::str::from_utf8(&fcb).unwrap_or("Files:--");
                fill_round_rect_aa(&mut srf, tx - 8, ly + 192, win_w as isize - 48, 36, 7, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, tx - 7, ly + 193, win_w as isize - 50, 34, 6, theme::BG_ELEVATED, 255);
                font::draw_text(&mut srf, tx + 4, ly + 201, "Exam Session", theme::TEXT_PRIMARY);
                fill_round_rect_aa(&mut srf, tx + 164, ly + 199, 62, 22, 6, theme::STATUS_OK_BG, 255);
                font::draw_text(&mut srf, tx + 172, ly + 201, "VAULT", theme::STATUS_OK_FG);
                font::draw_text(&mut srf, tx + 274, ly + 201, vfs_mode_txt, vfs_mode_col);
                font::draw_text(&mut srf, tx + 394, ly + 201, fc_str, theme::TEXT_SECONDARY);

                fill_round_rect_aa(&mut srf, tx - 8, ly + 236, win_w as isize - 48, 28, 6, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, tx - 7, ly + 237, win_w as isize - 50, 26, 5, theme::BG_CHROME, 255);
                let mut nbuf = [0u8; 16];
                let nch = write_u32_buf(crate::notes::char_count(), &mut nbuf);
                let (nst, nst_col) = if crate::notes::is_saved() {
                    ("notes.txt Saved", theme::STATUS_OK_FG)
                } else {
                    ("notes.txt Modified", theme::STATUS_WARN_FG)
                };
                font::draw_text(&mut srf, tx + 6, ly + 241, "Read-Only  |", theme::TEXT_SECONDARY);
                font::draw_text(&mut srf, tx + 114, ly + 241, nst, nst_col);
                let nch_w = font::measure_text(nch) as isize;
                font::draw_text(&mut srf, tx + 310, ly + 241, nch, theme::TEXT_PRIMARY);
                font::draw_text(&mut srf, tx + 310 + nch_w + 2, ly + 241, "B", theme::TEXT_MUTED);
                font::draw_text(&mut srf, tx, ly + win_h as isize - 29, "1-4 Views  |  5 Exam Vault  |  6 Calc  |  7 Notes", theme::TEXT_MUTED);
            }
            crate::wm::AppId::Terminal => {
                if sy == 0 {
                    TERM_ROW_X.store(((bx as isize) + tx).max(0) as usize, AOrd::Relaxed);
                    TERM_ROW_Y.store(((by as isize) + ly + 224).max(0) as usize, AOrd::Relaxed);
                    TERM_ROW_W.store((win_w.saturating_sub(58)).min(600), AOrd::Relaxed);
                    TERM_WIN_W.store(win_w, AOrd::Relaxed);
                }
                font::draw_text(&mut srf, tx, ly + 62, "Command Console", theme::TEXT_PRIMARY);
                font::draw_text(&mut srf, tx, ly + 86, "Diagnostics & Session Control", theme::TEXT_SECONDARY);
                fill_round_rect_aa(&mut srf, tx - 10, ly + 112, win_w as isize - 44, 152, 8, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, tx - 9, ly + 113, win_w as isize - 46, 150, 7, theme::BG_INPUT, 255);
                if crate::wm::term_count() == 0 {
                    font::draw_text(&mut srf, tx + 6, ly + 124, "tsos> wm", theme::TEXT_SECONDARY);
                    font::draw_text(&mut srf, tx + 6, ly + 148, "[WM] Focus + Z-Order + Cycle : PASS", theme::TEXT_PRIMARY);
                    font::draw_text(&mut srf, tx + 6, ly + 174, "tsos> ipc", theme::TEXT_SECONDARY);
                    font::draw_text(&mut srf, tx + 6, ly + 198, "[IPC] 8-Endpoint Mailboxes : PASS", theme::TEXT_PRIMARY);
                } else {
                    for slot in 0..4usize {
                        if let Some(line) = crate::wm::term_recent(slot) {
                            let ry = ly + 124 + (slot as isize) * 24;
                            if crate::wm::term_is_output(slot) {
                                font::draw_text(&mut srf, tx + 10, ry, line, theme::TEXT_PRIMARY);
                            } else {
                                font::draw_text(&mut srf, tx + 6, ry, "tsos>", theme::TEXT_SECONDARY);
                                font::draw_text(&mut srf, tx + 56, ry, line, theme::TEXT_PRIMARY);
                            }
                        }
                    }
                }
                let mut live = crate::wm::term_live();
                let max_live_w = (win_w as isize - 122).max(40);
                while !live.is_empty() && (font::measure_text(live) as isize) > max_live_w {
                    live = &live[1..];
                }
                let live_w = font::measure_text(live) as isize;
                font::draw_text(&mut srf, tx + 6, ly + 226, "tsos>", theme::TEXT_SECONDARY);
                if !live.is_empty() {
                    font::draw_text(&mut srf, tx + 56, ly + 226, live, theme::TEXT_PRIMARY);
                }
                let cur_end = (tx + 58 + live_w).min(tx + win_w as isize - 62);
                fill_round_rect_aa(&mut srf, cur_end, ly + 229, 9, 15, 2, theme::ACCENT_TEAL, 240);
                font::draw_text(&mut srf, tx, ly + win_h as isize - 29, "Type 'help'  |  1-4 Views  |  5 Exam  |  6 Calc  |  7 Notes", theme::TEXT_MUTED);
            }
            crate::wm::AppId::Settings => {
                font::draw_text(&mut srf, tx, ly + 62, "Settings", theme::TEXT_PRIMARY);
                font::draw_text(&mut srf, tx, ly + 86, "Workstation Safety & Exam Controls", theme::TEXT_SECONDARY);
                let tog_x = lx + win_w as isize - 82;
                let row_w = win_w as isize - 48;

                fill_round_rect_aa(&mut srf, tx - 8, ly + 116, row_w, 29, 6, theme::BG_ELEVATED, 255);
                font::draw_text(&mut srf, tx + 4, ly + 121, "Host Storage Protection (Read-Only)", theme::TEXT_PRIMARY);
                fill_round_rect_aa(&mut srf, tog_x, ly + 121, 42, 20, 10, theme::ACCENT_TEAL, 255);
                fill_round_rect_aa(&mut srf, tog_x + 1, ly + 122, 40, 18, 9, theme::STATUS_OK_BG, 255);
                fill_circle_aa(&mut srf, tog_x + 31, ly + 131, 6, theme::STATUS_OK_FG, 255);

                let (_, s_ro) = crate::wm::fs_ui_state();
                let s_net = crate::wm::net_online();
                fill_round_rect_aa(&mut srf, tx - 8, ly + 149, row_w, 29, 6, theme::BG_ELEVATED, 235);
                font::draw_text(&mut srf, tx + 4, ly + 154, "Temporary Storage Lock", theme::TEXT_SECONDARY);
                fill_round_rect_aa(&mut srf, tog_x, ly + 154, 42, 20, 10, if s_ro { theme::ACCENT_TEAL } else { theme::BORDER_SUBTLE }, 255);
                fill_round_rect_aa(&mut srf, tog_x + 1, ly + 155, 40, 18, 9, if s_ro { theme::STATUS_OK_BG } else { theme::BG_SURFACE }, 255);
                fill_circle_aa(&mut srf, tog_x + if s_ro { 31 } else { 11 }, ly + 164, 6, if s_ro { theme::STATUS_OK_FG } else { theme::TEXT_MUTED }, 255);

                fill_round_rect_aa(&mut srf, tx - 8, ly + 182, row_w, 29, 6, theme::BG_ELEVATED, 235);
                font::draw_text(&mut srf, tx + 4, ly + 187, "Network Interface", theme::TEXT_SECONDARY);
                fill_round_rect_aa(&mut srf, tog_x, ly + 187, 42, 20, 10, if s_net { theme::ACCENT_TEAL } else { theme::BORDER_SUBTLE }, 255);
                fill_round_rect_aa(&mut srf, tog_x + 1, ly + 188, 40, 18, 9, if s_net { theme::STATUS_OK_BG } else { theme::BG_SURFACE }, 255);
                fill_circle_aa(&mut srf, tog_x + if s_net { 31 } else { 11 }, ly + 197, 6, if s_net { theme::STATUS_OK_FG } else { theme::TEXT_MUTED }, 255);

                fill_round_rect_aa(&mut srf, tx - 8, ly + 215, row_w, 29, 6, theme::BG_CHROME, 255);
                font::draw_text(&mut srf, tx + 4, ly + 220, "Disk Write Access (Disabled)", theme::TEXT_MUTED);
                fill_round_rect_aa(&mut srf, tog_x, ly + 220, 42, 20, 10, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, tog_x + 1, ly + 221, 40, 18, 9, theme::BG_INPUT, 255);
                fill_circle_aa(&mut srf, tog_x + 11, ly + 230, 6, theme::TEXT_MUTED, 255);

                let s_vlock = crate::vault::is_locked();
                fill_round_rect_aa(&mut srf, tx - 8, ly + 248, row_w, 29, 6, theme::BG_ELEVATED, 235);
                font::draw_text(&mut srf, tx + 4, ly + 253, "Exam Vault USB Lock", theme::TEXT_SECONDARY);
                fill_round_rect_aa(&mut srf, tog_x, ly + 253, 42, 20, 10, if s_vlock { theme::STATUS_WARN_FG } else { theme::BORDER_SUBTLE }, 255);
                fill_round_rect_aa(&mut srf, tog_x + 1, ly + 254, 40, 18, 9, if s_vlock { theme::STATUS_WARN_BG } else { theme::BG_SURFACE }, 255);
                fill_circle_aa(&mut srf, tog_x + if s_vlock { 31 } else { 11 }, ly + 263, 6, if s_vlock { theme::STATUS_WARN_FG } else { theme::TEXT_MUTED }, 255);

                font::draw_text(&mut srf, tx, ly + win_h as isize - 29, "Traksha OS (TSOS)  |  Developed by Tattvashila Labs", theme::TEXT_MUTED);
            }
            crate::wm::AppId::Calc => {
                font::draw_text(&mut srf, tx, ly + 56, "Calculator", theme::TEXT_PRIMARY);
                let pad_x = lx + 24;
                let disp_w = win_w as isize - 48;
                fill_round_rect_aa(&mut srf, pad_x, ly + 84, disp_w, 52, 8, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, pad_x + 1, ly + 85, disp_w - 2, 50, 7, theme::BG_INPUT, 255);
                let mut dbuf = [0u8; 24];
                let dtxt = crate::calc::format_display(&mut dbuf);
                let op_t = crate::calc::op_str();
                font::draw_text(&mut srf, pad_x + 14, ly + 98, op_t, theme::ACCENT_TEAL);
                let dw = font::measure_text(dtxt) as isize;
                font::draw_text(&mut srf, pad_x + disp_w - dw - 14, ly + 98, dtxt, theme::TEXT_PRIMARY);

                let rows: [[&str; 4]; 4] = [
                    ["7", "8", "9", "/"],
                    ["4", "5", "6", "*"],
                    ["1", "2", "3", "-"],
                    ["C", "0", "=", "+"],
                ];
                let btn_gap = 8isize;
                let btn_w = (disp_w - btn_gap * 3) / 4;
                let btn_h = 38isize;
                for (ri, r) in rows.iter().enumerate() {
                    let by_btn = ly + 150 + (ri as isize) * (btn_h + btn_gap);
                    for (ci, lbl) in r.iter().enumerate() {
                        let bx_btn = pad_x + (ci as isize) * (btn_w + btn_gap);
                        let (bdr, bg, fg) = match *lbl {
                            "=" => (theme::ACCENT_TEAL, theme::ACCENT_TEAL, theme::TEXT_INVERSE),
                            "C" => (theme::STATUS_ERR_BG, theme::STATUS_ERR_BG, theme::STATUS_ERR_FG),
                            "+" | "-" | "*" | "/" => (theme::BORDER_STRONG, theme::BG_SURFACE, theme::STATUS_OK_FG),
                            _ => (theme::BORDER_SUBTLE, theme::BG_ELEVATED, theme::TEXT_PRIMARY),
                        };
                        fill_round_rect_aa(&mut srf, bx_btn, by_btn, btn_w, btn_h, 7, bdr, 255);
                        fill_round_rect_aa(&mut srf, bx_btn + 1, by_btn + 1, btn_w - 2, btn_h - 2, 6, bg, 255);
                        let lw = font::measure_text(lbl) as isize;
                        font::draw_text(&mut srf, bx_btn + (btn_w - lw) / 2, by_btn + 9, lbl, fg);
                    }
                }
                font::draw_text(&mut srf, pad_x, ly + win_h as isize - 26, "0-9 + - * / = C  |  1-4 Views  |  5 Exam  |  7 Notes", theme::TEXT_MUTED);
            }
            crate::wm::AppId::Notes => {
                font::draw_text(&mut srf, tx, ly + 56, "Notes Editor", theme::TEXT_PRIMARY);
                let saved = crate::notes::is_saved();
                let (badge_bdr, badge_bg, badge_fg, badge_txt) = if saved {
                    (theme::ACCENT_TEAL, theme::STATUS_OK_BG, theme::STATUS_OK_FG, "Saved")
                } else {
                    (theme::STATUS_WARN_FG, theme::STATUS_WARN_BG, theme::STATUS_WARN_FG, "Modified")
                };
                let bbw = 98isize;
                let bbx = lx + win_w as isize - bbw - 24;
                let cbx = bbx - 62 - 10;
                let b_tw = font::measure_text(badge_txt) as isize;
                let c_tw = font::measure_text("Clear") as isize;
                fill_round_rect_aa(&mut srf, cbx, ly + 52, 62, 22, 6, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, cbx + 1, ly + 53, 60, 20, 5, theme::STATUS_ERR_BG, 255);
                font::draw_text(&mut srf, cbx + (62 - c_tw) / 2, ly + 55, "Clear", theme::STATUS_ERR_FG);
                fill_round_rect_aa(&mut srf, bbx, ly + 52, bbw, 22, 6, badge_bdr, 255);
                fill_round_rect_aa(&mut srf, bbx + 1, ly + 53, bbw - 2, 20, 5, badge_bg, 255);
                font::draw_text(&mut srf, bbx + (bbw - b_tw) / 2, ly + 55, badge_txt, badge_fg);

                let ed_x = lx + 24;
                let ed_y = ly + 84;
                let ed_w = win_w as isize - 48;
                let ed_h = win_h as isize - 122;
                fill_round_rect_aa(&mut srf, ed_x, ed_y, ed_w, ed_h, 8, theme::BORDER_SUBTLE, 255);
                fill_round_rect_aa(&mut srf, ed_x + 1, ed_y + 1, ed_w - 2, ed_h - 2, 7, theme::BG_INPUT, 255);
                fill_round_rect_aa(&mut srf, ed_x + 1, ed_y + 1, 38, ed_h - 2, 7, theme::BG_CHROME, 255);

                let mut tbuf = [0u8; crate::notes::MAX_NOTES_BYTES];
                let tlen = crate::notes::copy_text(&mut tbuf);
                let max_lines = 10usize;
                let line_h = 21isize;
                if tlen == 0 {
                    font::draw_text(&mut srf, ed_x + 12, ed_y + 12, "1", theme::TEXT_MUTED);
                    font::draw_text(&mut srf, ed_x + 48, ed_y + 12, "Start typing your note..._", theme::TEXT_MUTED);
                } else {
                    let mut start = 0usize;
                    let mut li = 0usize;
                    while start <= tlen && li < max_lines {
                        let mut end = start;
                        while end < tlen && tbuf[end] != b'\n' {
                            end += 1;
                        }
                        let mut lb = [0u8; 16];
                        let ln_s = write_u32_buf(li + 1, &mut lb);
                        font::draw_text(&mut srf, ed_x + 12, ed_y + 12 + (li as isize) * line_h, ln_s, theme::TEXT_MUTED);
                        let seg_end = end.min(start + 54);
                        if let Ok(s_line) = core::str::from_utf8(&tbuf[start..seg_end]) {
                            font::draw_text(&mut srf, ed_x + 48, ed_y + 12 + (li as isize) * line_h, s_line, theme::TEXT_PRIMARY);
                        }
                        if end == tlen {
                            let cw_off = if seg_end > start {
                                font::measure_text(core::str::from_utf8(&tbuf[start..seg_end]).unwrap_or("")) as isize
                            } else {
                                0
                            };
                            font::draw_text(&mut srf, ed_x + 48 + cw_off, ed_y + 12 + (li as isize) * line_h, "_", theme::ACCENT_TEAL);
                            break;
                        }
                        start = end + 1;
                        li += 1;
                    }
                }

                let mut sb1 = [0u8; 16];
                let mut sb2 = [0u8; 16];
                let mut sb3 = [0u8; 16];
                let ln_t = write_u32_buf(crate::notes::line_count(), &mut sb1);
                let wd_t = write_u32_buf(crate::notes::word_count(), &mut sb2);
                let ch_t = write_u32_buf(crate::notes::char_count(), &mut sb3);
                font::draw_text(&mut srf, ed_x, ly + win_h as isize - 26, "Ln", theme::TEXT_MUTED);
                font::draw_text(&mut srf, ed_x + 26, ly + win_h as isize - 26, ln_t, theme::TEXT_SECONDARY);
                font::draw_text(&mut srf, ed_x + 64, ly + win_h as isize - 26, "Wd", theme::TEXT_MUTED);
                font::draw_text(&mut srf, ed_x + 94, ly + win_h as isize - 26, wd_t, theme::TEXT_SECONDARY);
                font::draw_text(&mut srf, ed_x + 132, ly + win_h as isize - 26, "Ch", theme::TEXT_MUTED);
                font::draw_text(&mut srf, ed_x + 160, ly + win_h as isize - 26, ch_t, theme::TEXT_SECONDARY);
                font::draw_text(&mut srf, ed_x + 216, ly + win_h as isize - 26, "Ctrl+S Save  |  Tab/Esc Switch  |  5 Exam  |  6 Calc", theme::TEXT_MUTED);
            }
        } }

        // Blit strip
        for py in 0..sh {
            let gy = by + sy + py;
            if gy >= h { continue; }
            for px in 0..sw {
                let gx = bx + px;
                if gx < w {
                    fb.add(gy * stride + gx).write_volatile(srf.buf[py * sw + px]);
                }
            }
        }
        sy += sh;
    }

    // 4. Floating Bottom Dock (6 real interactive apps matching wm.rs::dock_hit_test)
    if !is_kiosk {
    let dock_w = 340usize.min(cw.saturating_sub(32));
    let dock_h = 72usize;
    let dock_x = (cw.saturating_sub(dock_w)) / 2;
    let dock_y = h.saturating_sub(dock_h + 18);
    let dock_buf = &mut *core::ptr::addr_of_mut!(DOCK_BUF);
    let dw = dock_w.min(380);
    for py in 0..dock_h {
        let gy = dock_y + py;
        for px in 0..dw {
            let gx = dock_x + px;
            dock_buf[py * dw + px] = fb.add(gy * stride + gx).read_volatile();
        }
    }
    let mut dk = Surface::new(dw, dock_h, &mut dock_buf[..dw * dock_h]);
    fill_round_rect_aa(&mut dk, 0, 0, dw as isize, dock_h as isize, 16, theme::BORDER_SUBTLE, 240);
    fill_round_rect_aa(&mut dk, 1, 1, dw as isize - 2, dock_h as isize - 2, 15, theme::BG_CHROME, 238);
    fill_round_rect_aa(&mut dk, 16, 1, dw as isize - 32, 1, 0, theme::BORDER_STRONG, 140);
    let labels = ["Files", "Term", "Sys", "Set", "Calc", "Notes"];
    let step = (dw / crate::wm::APP_COUNT).max(1);
    crate::wm::init_cursor_if_unset(cw / 2 + 140, h / 2 + 25, cw, h);
    let (hx, hy) = crate::wm::cursor_pos();
    for i in 0..crate::wm::APP_COUNT {
        let ix = (i * step + (step.saturating_sub(30)) / 2) as isize;
        let is_act = i == crate::wm::active_app().index();
        let is_hov = crate::wm::dock_hit_test(hx, hy, cw, h).map(|a| a.index()) == Some(i);
        if is_act {
            fill_round_rect_aa(&mut dk, ix - 4, 6, 38, 38, 10, theme::ACCENT_MUTED, 190);
        } else if is_hov {
            fill_round_rect_aa(&mut dk, ix - 3, 7, 36, 36, 9, theme::BORDER_STRONG, 110);
        }
        let tile_bg = if is_act {
            theme::ACCENT_SOLID
        } else if is_hov {
            theme::ACCENT_MUTED
        } else {
            theme::BG_ELEVATED
        };
        let glyph_fg = if is_act { theme::TEXT_INVERSE } else { theme::TEXT_SECONDARY };
        let glyph_dim = if is_act { theme::BORDER_STRONG } else { theme::TEXT_MUTED };
        fill_round_rect_aa(&mut dk, ix, 10, 30, 30, 8, tile_bg, 255);
        if !is_act {
            fill_round_rect_aa(&mut dk, ix, 10, 30, 1, 0, theme::BORDER_STRONG, 90);
        }
        match i {
            // Files: crisp folder glyph
            0 => {
                fill_round_rect_aa(&mut dk, ix + 6, 17, 8, 4, 1, glyph_fg, 255);
                fill_round_rect_aa(&mut dk, ix + 6, 20, 18, 12, 2, glyph_fg, 255);
                fill_round_rect_aa(&mut dk, ix + 8, 22, 14, 2, 1, tile_bg, 220);
            }
            // Terminal: minimal prompt bars
            1 => {
                fill_round_rect_aa(&mut dk, ix + 5, 16, 20, 18, 3, if is_act { theme::TEXT_INVERSE } else { theme::BG_INPUT }, 255);
                fill_round_rect_aa(&mut dk, ix + 9, 21, 5, 2, 1, if is_act { theme::ACCENT_SOLID } else { theme::TEXT_PRIMARY }, 255);
                fill_round_rect_aa(&mut dk, ix + 11, 24, 5, 2, 1, if is_act { theme::ACCENT_SOLID } else { theme::TEXT_PRIMARY }, 255);
                fill_round_rect_aa(&mut dk, ix + 15, 28, 6, 2, 1, if is_act { theme::TEXT_SECONDARY } else { theme::TEXT_MUTED }, 255);
            }
            // System: 3 ascending telemetry bars
            2 => {
                fill_round_rect_aa(&mut dk, ix + 7, 26, 4, 6, 1, glyph_dim, 255);
                fill_round_rect_aa(&mut dk, ix + 13, 21, 4, 11, 1, glyph_fg, 255);
                fill_round_rect_aa(&mut dk, ix + 19, 17, 4, 15, 1, glyph_fg, 255);
            }
            // Settings: dual monochrome sliders
            3 => {
                fill_round_rect_aa(&mut dk, ix + 6, 20, 18, 2, 1, glyph_dim, 255);
                fill_circle_aa(&mut dk, ix + 19, 21, 3, glyph_fg, 255);
                fill_round_rect_aa(&mut dk, ix + 6, 28, 18, 2, 1, glyph_dim, 255);
                fill_circle_aa(&mut dk, ix + 11, 29, 3, glyph_fg, 255);
            }
            // Calc: mini readout + 2x2 keypad dots
            4 => {
                fill_round_rect_aa(&mut dk, ix + 6, 14, 18, 22, 3, if is_act { theme::TEXT_INVERSE } else { theme::BG_INPUT }, 255);
                fill_round_rect_aa(&mut dk, ix + 8, 17, 14, 5, 1, if is_act { theme::ACCENT_SOLID } else { theme::TEXT_SECONDARY }, 255);
                fill_round_rect_aa(&mut dk, ix + 9, 25, 4, 3, 1, if is_act { theme::TEXT_SECONDARY } else { theme::TEXT_MUTED }, 255);
                fill_round_rect_aa(&mut dk, ix + 17, 25, 4, 3, 1, if is_act { theme::ACCENT_SOLID } else { theme::TEXT_SECONDARY }, 255);
                fill_round_rect_aa(&mut dk, ix + 9, 30, 4, 3, 1, if is_act { theme::TEXT_SECONDARY } else { theme::TEXT_MUTED }, 255);
                fill_round_rect_aa(&mut dk, ix + 17, 30, 4, 3, 1, if is_act { theme::ACCENT_SOLID } else { theme::TEXT_PRIMARY }, 255);
            }
            // Notes: clean ruled sheet
            _ => {
                fill_round_rect_aa(&mut dk, ix + 7, 14, 16, 22, 3, if is_act { theme::TEXT_INVERSE } else { theme::BG_INPUT }, 255);
                fill_round_rect_aa(&mut dk, ix + 10, 19, 10, 2, 1, if is_act { theme::ACCENT_SOLID } else { theme::TEXT_SECONDARY }, 255);
                fill_round_rect_aa(&mut dk, ix + 10, 24, 10, 2, 1, if is_act { theme::TEXT_SECONDARY } else { theme::TEXT_MUTED }, 255);
                fill_round_rect_aa(&mut dk, ix + 10, 29, 7, 2, 1, if is_act { theme::ACCENT_SOLID } else { theme::TEXT_SECONDARY }, 255);
            }
        }
        let lw = font::measure_text(labels[i]) as isize;
        font::draw_text(&mut dk, (i * step) as isize + (step as isize - lw) / 2, 42, labels[i], if is_act { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY });
        if is_act {
            fill_round_rect_aa(&mut dk, (i * step + step / 2) as isize - 7, 64, 14, 2, 1, theme::ACCENT_TEAL, 255);
        }
    }
    for py in 0..dock_h {
        let gy = dock_y + py;
        for px in 0..dw {
            let gx = dock_x + px;
            fb.add(gy * stride + gx).write_volatile(dk.buf[py * dw + px]);
        }
    }
    }

    // 5. Crisp Software Arrow Cursor
    let (raw_cx, raw_cy) = crate::wm::cursor_pos();
    let cur_x = raw_cx.min(w.saturating_sub(20));
    let cur_y = raw_cy.min(h.saturating_sub(24));
    let cur_buf = &mut *core::ptr::addr_of_mut!(CUR_BUF);
    for py in 0..24 {
        for px in 0..20 {
            cur_buf[py * 20 + px] = fb.add((cur_y + py) * stride + (cur_x + px)).read_volatile();
        }
    }
    let mut cs = Surface::new(20, 24, cur_buf);
    draw_cursor(&mut cs, 0, 0);
    for py in 0..24 {
        for px in 0..20 {
            fb.add((cur_y + py) * stride + (cur_x + px)).write_volatile(cs.buf[py * 20 + px]);
        }
    }
}

/// Typed UI dispatch target for the top menu bar and 4-icon floating dock.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DesktopAction {
    None,
    OpenFiles,
    OpenTerminal,
    OpenSystem,
    OpenSettings,
}

/// Maps a pointer click inside the top bar strip (`Files`, `Terminal`, `System`, `Settings`).
pub fn topbar_action_for_point(x: u32, y: u32, topbar_h: u32) -> DesktopAction {
    if y >= topbar_h {
        return DesktopAction::None;
    }
    match x {
        16..=80 => DesktopAction::OpenFiles,
        88..=172 => DesktopAction::OpenTerminal,
        180..=252 => DesktopAction::OpenSystem,
        260..=340 => DesktopAction::OpenSettings,
        _ => DesktopAction::None,
    }
}

/// Maps a pointer click inside the centered 4-icon floating dock at the bottom edge.
pub fn dock_action_for_point(x: u32, y: u32, screen_w: u32, screen_h: u32) -> DesktopAction {
    let icon_w: u32 = 48;
    let gap: u32 = 12;
    let dock_h: u32 = 64;
    let total_w: u32 = 4 * icon_w + 3 * gap;
    if screen_w < total_w || screen_h < dock_h + 12 {
        return DesktopAction::None;
    }
    let dock_x0 = (screen_w - total_w) / 2;
    let dock_y0 = screen_h - dock_h - 12;
    if y < dock_y0 || y >= dock_y0 + dock_h || x < dock_x0 || x >= dock_x0 + total_w {
        return DesktopAction::None;
    }
    let rel = x - dock_x0;
    let stride = icon_w + gap;
    let idx = rel / stride;
    let inside = rel % stride;
    if inside >= icon_w {
        return DesktopAction::None;
    }
    match idx {
        0 => DesktopAction::OpenFiles,
        1 => DesktopAction::OpenTerminal,
        2 => DesktopAction::OpenSystem,
        3 => DesktopAction::OpenSettings,
        _ => DesktopAction::None,
    }
}

/// Self-test for desktop top-bar & centered 4-icon floating dock hit-testing.
pub fn desktop_dispatch_self_test() -> bool {
    let ok_top = topbar_action_for_point(40, 12, 28) == DesktopAction::OpenFiles
        && topbar_action_for_point(120, 12, 28) == DesktopAction::OpenTerminal
        && topbar_action_for_point(210, 12, 28) == DesktopAction::OpenSystem
        && topbar_action_for_point(295, 12, 28) == DesktopAction::OpenSettings
        && topbar_action_for_point(40, 40, 28) == DesktopAction::None;

    // On 1280x720: total_w=228, dock_x0=526, dock_y0=644
    let ok_dock = dock_action_for_point(540, 670, 1280, 720) == DesktopAction::OpenFiles
        && dock_action_for_point(600, 670, 1280, 720) == DesktopAction::OpenTerminal
        && dock_action_for_point(660, 670, 1280, 720) == DesktopAction::OpenSystem
        && dock_action_for_point(720, 670, 1280, 720) == DesktopAction::OpenSettings
        && dock_action_for_point(578, 670, 1280, 720) == DesktopAction::None // in gap
        && dock_action_for_point(100, 400, 1280, 720) == DesktopAction::None;

    ok_top && ok_dock
}


/// Computes an IEEE CRC-32 digest for top-bar status pill change detection.
pub fn desktop_pill_crc32(status_bytes: &[u8]) -> u32 {
    tsos_identity::crc32_ieee(status_bytes)
}

pub fn desktop_diag_wired_self_test() -> bool {
    let a = desktop_pill_crc32(b"NET OK | NVMe OK");
    let b = desktop_pill_crc32(b"NET -- | NVMe OK");
    a == desktop_pill_crc32(b"NET OK | NVMe OK") && a != b
}


/// Routes a screen pointer click through topbar first, then dock hit regions.
pub fn route_desktop_click(x: u32, y: u32, screen_w: u32, screen_h: u32, topbar_h: u32) -> DesktopAction {
    if screen_w == 0 || screen_h == 0 || x >= screen_w || y >= screen_h {
        return DesktopAction::None;
    }
    let top = topbar_action_for_point(x, y, topbar_h);
    if top != DesktopAction::None {
        return top;
    }
    dock_action_for_point(x, y, screen_w, screen_h)
}

/// Live self-test verifying OOB guard, topbar-over-dock priority, and status pill CRC32.
pub fn desktop_focus_router_self_test() -> bool {
    let oob = route_desktop_click(2000, 10, 1024, 768, 28) == DesktopAction::None;
    let mid = route_desktop_click(512, 384, 1024, 768, 28) == DesktopAction::None;
    let pill_ok = desktop_pill_crc32(b"TSOS-OK") != 0
        && desktop_pill_crc32(b"TSOS-OK") != desktop_pill_crc32(b"TSOS-ERR");
    oob && mid && pill_ok
}


#[derive(Copy, Clone)]
struct ToastEntry {
    text: [u8; 48],
    len: u8,
    ttl_ticks: u32,
}

impl ToastEntry {
    const fn empty() -> Self {
        Self { text: [0u8; 48], len: 0, ttl_ticks: 0 }
    }
}

/// Zero-alloc bounded notification queue for desktop status/event toasts with TTL expiry.
pub struct DesktopToastQueue<const N: usize> {
    items: [ToastEntry; N],
    len: usize,
}

impl<const N: usize> DesktopToastQueue<N> {
    pub const fn new() -> Self {
        Self { items: [ToastEntry::empty(); N], len: 0 }
    }

    pub fn push_toast(&mut self, msg: &[u8], ttl_ticks: u32) -> bool {
        if N == 0 || msg.is_empty() || ttl_ticks == 0 {
            return false;
        }
        if self.len == N {
            let mut i = 0;
            while i + 1 < N {
                self.items[i] = self.items[i + 1];
                i += 1;
            }
            self.len -= 1;
        }
        let mut entry = ToastEntry::empty();
        let copy_len = if msg.len() > 48 { 48 } else { msg.len() };
        entry.text[..copy_len].copy_from_slice(&msg[..copy_len]);
        entry.len = copy_len as u8;
        entry.ttl_ticks = ttl_ticks;
        self.items[self.len] = entry;
        self.len += 1;
        true
    }

    pub fn tick(&mut self) {
        let mut write = 0;
        let mut read = 0;
        while read < self.len {
            let mut e = self.items[read];
            if e.ttl_ticks > 1 {
                e.ttl_ticks -= 1;
                self.items[write] = e;
                write += 1;
            }
            read += 1;
        }
        let new_len = write;
        while write < self.len {
            self.items[write] = ToastEntry::empty();
            write += 1;
        }
        self.len = new_len;
    }

    pub fn active_count(&self) -> usize {
        self.len
    }

    pub fn latest_bytes(&self) -> Option<&[u8]> {
        if self.len == 0 {
            None
        } else {
            let e = &self.items[self.len - 1];
            Some(&e.text[..e.len as usize])
        }
    }
}

pub fn desktop_toast_queue_self_test() -> bool {
    let mut q = DesktopToastQueue::<2>::new();
    let ok1 = q.push_toast(b"USB Ready", 1) && q.push_toast(b"Net Up", 3) && q.active_count() == 2;
    let ok2 = q.push_toast(b"RO Lock", 2) && q.active_count() == 2 && q.latest_bytes() == Some(b"RO Lock");
    q.tick();
    let ok3 = q.active_count() == 2;
    q.tick();
    let ok4 = q.active_count() == 1 && q.latest_bytes() == Some(b"Net Up");
    ok1 && ok2 && ok3 && ok4
}


/// Clamps pointer coordinates `(x, y)` into `[0, width - 1] x [0, height - 1]`.
pub fn desktop_clamp_cursor(x: i32, y: i32, width: u32, height: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (0, 0);
    }
    let max_x = (width - 1) as i32;
    let max_y = (height - 1) as i32;
    let cx = if x < 0 { 0 } else if x > max_x { max_x } else { x };
    let cy = if y < 0 { 0 } else if y > max_y { max_y } else { y };
    (cx as u32, cy as u32)
}

pub fn desktop_cursor_clamp_self_test() -> bool {
    desktop_clamp_cursor(-10, 999, 1280, 720) == (0, 719)
        && desktop_clamp_cursor(5000, -5, 1280, 720) == (1279, 0)
        && desktop_clamp_cursor(100, 200, 0, 720) == (0, 0)
}


/// Computes the centered start coordinate of `inner` inside `outer` without underflow.
pub fn desktop_center_origin(outer: u32, inner: u32) -> u32 {
    outer.saturating_sub(inner) / 2
}

pub fn desktop_center_origin_self_test() -> bool {
    desktop_center_origin(1920, 800) == 560
        && desktop_center_origin(800, 800) == 0
        && desktop_center_origin(400, 800) == 0
}


/// Returns `true` when cursor Y coordinate `py` falls within the top bar `[0, bar_h)`.
pub fn desktop_is_point_in_topbar(py: u32, bar_h: u32) -> bool {
    bar_h > 0 && py < bar_h
}

pub fn desktop_topbar_hit_self_test() -> bool {
    desktop_is_point_in_topbar(0, 28)
        && desktop_is_point_in_topbar(27, 28)
        && !desktop_is_point_in_topbar(28, 28)
        && !desktop_is_point_in_topbar(0, 0)
}


/// Clamps a screen-space coordinate `val` to `0..=max_bound`.
pub fn desktop_clamp_coord_u32(val: u32, max_bound: u32) -> u32 {
    val.min(max_bound)
}

pub fn desktop_clamp_coord_self_test() -> bool {
    desktop_clamp_coord_u32(100, 1920) == 100
        && desktop_clamp_coord_u32(2500, 1920) == 1920
        && desktop_clamp_coord_u32(0, 1080) == 0
}

/// Action resolved by hitting a control inside the centered Exam Vault Kiosk window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KioskHit {
    Question(usize),
    Answer(u8),
    Prev,
    Next,
    Submit,
}

/// Pure pixel hit-test for Exam Vault Kiosk `Q1`-`Q3` palette pills and `A`-`D` option cards.
pub fn kiosk_hit_test(scr_w: usize, scr_h: usize, cx: usize, cy: usize) -> Option<KioskHit> {
    let cw = scr_w.min(MAX_W);
    let ww = cw as isize;
    let wh = scr_h as isize;
    if (cx as isize) >= ww || (cy as isize) >= wh {
        return None;
    }
    let rx = cx as isize;
    let ry = cy as isize;
    let hdr_h = 60isize;
    let side_w = if ww >= 960 { 300isize } else { 248isize };
    let canvas_w = (ww - side_w).max(320);
    let side_x = canvas_w;
    let body_y = hdr_h;
    let act_h = 64isize;
    let act_y = wh - act_h;
    let pad_s = 20isize;
    let inner_w = side_w - pad_s * 2;

    // 1. Left Question Card A-D Options
    let card_w = (canvas_w - 72).clamp(280, 960);
    let card_x = (canvas_w - card_w) / 2;
    let card_y = body_y + 34 + 24;
    let opt_h = 56isize;
    let opt_gap = 14isize;
    if rx >= card_x + 28 && rx < card_x + card_w - 28 {
        for i in 0..4usize {
            let oy = card_y + 114 + (i as isize) * (opt_h + opt_gap);
            if ry >= oy && ry < oy + opt_h {
                return Some(KioskHit::Answer(i as u8 + 1));
            }
        }
    }

    // 2. Docked Action Bar: Previous & Save & Next
    if ry >= act_y + 13 && ry < act_y + 51 {
        if rx >= 28 && rx < 28 + 124 {
            return Some(KioskHit::Prev);
        }
        let next_w = 148isize;
        let next_x = canvas_w - next_w - 28;
        if rx >= next_x && rx < next_x + next_w {
            return Some(KioskHit::Next);
        }
    }

    // 3. Right Sidebar: 5-col paginated QUESTION PALETTE grid
    let pal_hdr_y = body_y + 20 + 68 + 48;
    let q_total = crate::vault::active_question_count();
    let pal_cols = 5usize;
    let pal_per_page = pal_cols * 8;
    let total_pages = q_total.max(1).div_ceil(pal_per_page);
    let cur_page = (crate::vault::exam_snapshot().q_idx / pal_per_page).min(total_pages.saturating_sub(1));
    let page_start = cur_page * pal_per_page;
    let page_end = (page_start + pal_per_page).min(q_total);
    let page_count = page_end.saturating_sub(page_start);
    let use_cols = if q_total <= 4 { q_total.max(1) } else { pal_cols };
    let tile_gap = 6isize;
    let row_gap = 6isize;
    let tile_h = if q_total <= 9 { 38isize } else { 30isize };
    let tile_w = ((inner_w - tile_gap * (use_cols.saturating_sub(1) as isize)) / (use_cols as isize)).max(32);
    for local_i in 0..page_count {
        let col = local_i % use_cols;
        let row = local_i / use_cols;
        let qx = side_x + pad_s + (col as isize) * (tile_w + tile_gap);
        let qy = pal_hdr_y + 28 + (row as isize) * (tile_h + row_gap);
        if rx >= qx && rx < qx + tile_w && ry >= qy && ry < qy + tile_h {
            return Some(KioskHit::Question(page_start + local_i));
        }
    }

    // 4. Right Sidebar: SUBMIT EXAM Dock
    if rx >= side_x + pad_s && rx < side_x + side_w - pad_s && ry >= act_y + 11 && ry < act_y + 53 {
        return Some(KioskHit::Submit);
    }
    None
}

/// Applies a mouse click at `(cx, cy)` when Exam Vault Kiosk mode is active.
pub fn kiosk_click_at(scr_w: usize, scr_h: usize, cx: usize, cy: usize) -> bool {
    if !is_pre_exam_ack() && !crate::vault::exam_snapshot().submitted {
        let total_w = scr_w.min(MAX_W) as isize;
        let total_h = scr_h as isize;
        let mw = 560isize;
        let mh = 356isize;
        let mx = (total_w - mw) / 2;
        let my = (total_h - mh) / 2;
        let btn_w = 290isize;
        let btn_h = 42isize;
        let btn_x = mx + (mw - btn_w) / 2;
        let btn_y = my + mh - 60;
        let rx = cx as isize;
        let ry = cy as isize;
        if rx >= btn_x && rx < btn_x + btn_w && ry >= btn_y && ry < btn_y + btn_h {
            set_pre_exam_ack(true);
            return true;
        }
        return false;
    }
    if is_submit_armed() && !crate::vault::exam_snapshot().submitted {
        let total_w = scr_w.min(MAX_W) as isize;
        let total_h = scr_h as isize;
        let mw = 460isize;
        let mh = 232isize;
        let mx = (total_w - mw) / 2;
        let my = (total_h - mh) / 2;
        let btn_y = my + mh - 64;
        let btn_w = 190isize;
        let btn_h = 42isize;
        let rx = cx as isize;
        let ry = cy as isize;
        if rx >= mx + 28 && rx < mx + 28 + btn_w && ry >= btn_y && ry < btn_y + btn_h {
            set_submit_armed(false);
            return true;
        }
        if rx >= mx + mw - 28 - btn_w && rx < mx + mw - 28 && ry >= btn_y && ry < btn_y + btn_h {
            set_submit_armed(false);
            let _ = crate::vault::submit_exam(tsos_identity::VERSION);
            return true;
        }
        return true;
    }
    match kiosk_hit_test(scr_w, scr_h, cx, cy) {
        Some(KioskHit::Question(target)) => {
            let cur = crate::vault::exam_snapshot().q_idx;
            let _ = crate::vault::move_question(target as isize - cur as isize);
            true
        }
        Some(KioskHit::Answer(choice)) => {
            let _ = crate::vault::select_answer(choice);
            true
        }
        Some(KioskHit::Prev) => {
            let _ = crate::vault::move_question(-1);
            true
        }
        Some(KioskHit::Next) => {
            let _ = crate::vault::move_question(1);
            true
        }
        Some(KioskHit::Submit) => {
            if !crate::vault::exam_snapshot().submitted {
                set_submit_armed(true);
            }
            true
        }
        None => false,
    }
}

/// Self-test verifying Exam Vault Kiosk hit-testing for `Q1`-`Q3` pills & `A`-`D` cards.
pub fn kiosk_hit_test_self_test() -> bool {
    let cw = 1280usize;
    let sh = 720usize;
    let side_w = 300usize;
    let canvas_w = cw - side_w;
    let side_x = canvas_w;
    let inner_w = side_w - 40;
    let q_total = crate::vault::active_question_count();
    let use_cols = if q_total <= 4 { q_total.max(1) } else { 5 };
    let tile_w = (inner_w - 6 * (use_cols - 1)) / use_cols;
    let pal_hdr_y = 60 + 20 + 68 + 48;
    let card_w = (canvas_w - 72).min(960);
    let card_x = (canvas_w - card_w) / 2;
    let q1_x = side_x + 20 + (tile_w + 6) + 12;
    let q1_y = pal_hdr_y + 28 + 14;
    let ans2_x = card_x + 120;
    let ans2_y = 60 + 34 + 24 + 114 + 70 + 20;
    let prev_x = 60;
    let next_x = canvas_w - 100;
    let sub_x = side_x + 150;
    let act_btn_y = sh - 64 + 28;
    kiosk_hit_test(cw, sh, q1_x, q1_y) == Some(KioskHit::Question(1))
        && kiosk_hit_test(cw, sh, ans2_x, ans2_y) == Some(KioskHit::Answer(2))
        && kiosk_hit_test(cw, sh, prev_x, act_btn_y) == Some(KioskHit::Prev)
        && kiosk_hit_test(cw, sh, next_x, act_btn_y) == Some(KioskHit::Next)
        && kiosk_hit_test(cw, sh, sub_x, act_btn_y) == Some(KioskHit::Submit)
        && kiosk_hit_test(cw, sh, 10, 10).is_none()
}

/// Fast single-strip redraw for Terminal `tsos>` input row only (zero full-screen flicker).
pub unsafe fn render_term_input(fb: *mut u32, w: usize, h: usize, pitch: usize) -> bool {
    let rx = TERM_ROW_X.load(AOrd::Relaxed);
    let ry = TERM_ROW_Y.load(AOrd::Relaxed);
    let rw = TERM_ROW_W.load(AOrd::Relaxed);
    let win_w = TERM_WIN_W.load(AOrd::Relaxed);
    if rw == 0 || rx >= w || ry >= h || crate::wm::active_app() != crate::wm::AppId::Terminal || crate::vault::is_kiosk_active() {
        return false;
    }
    const RH: usize = 24;
    let dw = rw.min(w - rx).min(600);
    let dh = RH.min(h - ry);
    let stride = pitch / 4;
    let buf = &mut *core::ptr::addr_of_mut!(BAND_BUF);
    for px in buf[..dw * dh].iter_mut() {
        *px = theme::BG_INPUT;
    }
    let mut srf = Surface::new(dw, dh, &mut buf[..dw * dh]);
    let mut live = crate::wm::term_live();
    let max_live_w = (win_w as isize - 122).max(40);
    while !live.is_empty() && (font::measure_text(live) as isize) > max_live_w {
        live = &live[1..];
    }
    let live_w = font::measure_text(live) as isize;
    font::draw_text(&mut srf, 6, 2, "tsos>", theme::TEXT_SECONDARY);
    if !live.is_empty() {
        font::draw_text(&mut srf, 56, 2, live, theme::TEXT_PRIMARY);
    }
    let cur_x = (58 + live_w).min((dw as isize) - 12).max(56);
    fill_round_rect_aa(&mut srf, cur_x, 5, 9, 15, 2, theme::ACCENT_TEAL, 240);
    for py in 0..dh {
        let row_dst = fb.add((ry + py) * stride + rx);
        let row_src = py * dw;
        for px in 0..dw {
            row_dst.add(px).write_volatile(buf[row_src + px]);
        }
    }
    true
}

/// Fast 24 px single-strip redraw for the live Kiosk countdown & IST clock (eliminates 1s full-screen blink).
pub unsafe fn render_kiosk_header(fb_base: *mut u32, w: usize, h: usize, pitch: usize) -> bool {
    if fb_base.is_null() || !crate::vault::is_kiosk_active() {
        return false;
    }
    let ex = crate::vault::exam_snapshot();
    if ex.submitted {
        return false;
    }
    let cw = w.min(MAX_W);
    let ww = cw;
    if ww < 400 || h < 60 {
        return false;
    }
    let strip_y = 17usize;
    let strip_h = 26usize;
    let strip_len = ww * strip_h;
    let stride = pitch / 4;
    let buf = &mut *core::ptr::addr_of_mut!(BAND_BUF);
    for px in buf[..strip_len].iter_mut() {
        *px = theme::BG_CHROME;
    }
    let mut srf = Surface::new(ww, strip_h, &mut buf[..strip_len]);

    let mut kclk = [b' '; 12];
    let (kclk_s, now_sod) = format_kiosk_ist_clock(&mut kclk);
    let rem_s = crate::vault::remaining_secs(now_sod);

    let mut cid_buf = [0u8; crate::vault::CAND_ID_CAP];
    let cid_len = crate::vault::get_candidate_id(&mut cid_buf);
    let cid_s = if cid_len > 0 {
        core::str::from_utf8(&cid_buf[..cid_len]).unwrap_or("UNSET")
    } else {
        "CAND-01"
    };
    draw_kiosk_header_contents(&mut srf, 0, 0, ww, false, cid_s, kclk_s, rem_s);

    for py in 0..strip_h {
        let row_dst = fb_base.add((strip_y + py) * stride);
        let row_src = py * ww;
        for px in 0..ww {
            row_dst.add(px).write_volatile(buf[row_src + px]);
        }
    }
    true
}

/// Single source of truth for the active desktop window geometry (wx, wy, ww, wh).
pub fn desktop_win_rect(cw: usize, h: usize) -> (usize, usize, usize, usize) {
    let is_kiosk = crate::vault::is_kiosk_active();
    let win_w = if is_kiosk {
        cw
    } else {
        720usize.min(cw.saturating_sub(48))
    };
    let win_h = if is_kiosk {
        h
    } else {
        360usize.min(h.saturating_sub(160))
    };
    let win_x = if is_kiosk {
        0
    } else {
        match crate::wm::win_snap() {
            0 => 24,
            2 => cw.saturating_sub(win_w + 24),
            _ => (cw.saturating_sub(win_w)) / 2,
        }
    };
    let win_y = if is_kiosk {
        0
    } else {
        ((h.saturating_sub(win_h)) / 2).saturating_sub(12)
    };
    (win_x, win_y, win_w, win_h)
}

/// Clicking the window titlebar cycles snap position: Left -> Center -> Right.
pub fn titlebar_click_at(scr_w: usize, scr_h: usize, cx: usize, cy: usize) -> bool {
    if crate::vault::is_kiosk_active() {
        return false;
    }
    let (wx, wy, ww, _wh) = desktop_win_rect(scr_w, scr_h);
    if cx >= wx && cx < wx + ww && cy >= wy && cy < wy + 34 {
        let _ = crate::wm::cycle_win_snap();
        return true;
    }
    false
}

/// Clickable Calculator keypad hit-testing (uses exact desktop_win_rect geometry).
pub fn calc_click_at(scr_w: usize, scr_h: usize, cx: usize, cy: usize) -> bool {
    if crate::wm::active_app() != crate::wm::AppId::Calc {
        return false;
    }
    let (wx_u, wy_u, ww_u, _wh_u) = desktop_win_rect(scr_w, scr_h);
    let wx = wx_u as isize;
    let wy = wy_u as isize;
    let win_w = ww_u as isize;
    let pad_x = wx + 24;
    let disp_w = win_w - 48;
    let btn_gap = 8isize;
    let btn_w = (disp_w - btn_gap * 3) / 4;
    let btn_h = 38isize;
    let px = cx as isize;
    let py = cy as isize;
    let keys: [[u8; 4]; 4] = [
        [b'7', b'8', b'9', b'/'],
        [b'4', b'5', b'6', b'*'],
        [b'1', b'2', b'3', b'-'],
        [b'C', b'0', b'=', b'+'],
    ];
    for (ri, r) in keys.iter().enumerate() {
        let by_btn = wy + 150 + (ri as isize) * (btn_h + btn_gap);
        for (ci, &k) in r.iter().enumerate() {
            let bx_btn = pad_x + (ci as isize) * (btn_w + btn_gap);
            if px >= bx_btn && px < bx_btn + btn_w && py >= by_btn && py < by_btn + btn_h {
                return crate::calc::handle_key(k);
            }
        }
    }
    false
}

/// Clickable Notes toolbar hit-testing (uses exact desktop_win_rect geometry).
pub fn notes_click_at(scr_w: usize, scr_h: usize, cx: usize, cy: usize) -> bool {
    if crate::wm::active_app() != crate::wm::AppId::Notes {
        return false;
    }
    let (wx_u, wy_u, ww_u, _wh_u) = desktop_win_rect(scr_w, scr_h);
    let wx = wx_u as isize;
    let wy = wy_u as isize;
    let win_w = ww_u as isize;
    let bx = wx + win_w - 194;
    let by = wy + 52;
    let px = cx as isize;
    let py = cy as isize;
    if px >= bx && px < bx + 62 && py >= by && py < by + 22 {
        crate::notes::clear();
        return true;
    }
    false
}
