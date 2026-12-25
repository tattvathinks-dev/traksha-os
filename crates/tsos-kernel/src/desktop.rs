#![allow(dead_code)]
//! Clean-room Modern OS Desktop Surface Prototype (Phase 5 — Traksha OS / TSOS).
//! Wallpaper + translucent top bar + single focused window + floating bottom dock + cursor.
//! Uses `gfx::alpha_blend` and `font::draw_text` (anti-aliased proportional DejaVu Sans).
//! Developed by Tattvashila Labs — clean-room `#![no_std]` Rust.

use crate::fb::DashboardState;
use crate::font;
use crate::gfx::{alpha_blend, Surface};
use core::sync::atomic::{AtomicUsize, Ordering as AOrd};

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
                b'X' => surf.put_pixel_alpha(px as usize, py as usize, 0x0F_17_2A, 255),
                b'#' => surf.put_pixel_alpha(px as usize, py as usize, 0xF8_FA_FC, 255),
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

    // 1. Calm twilight vertical gradient backdrop (skipped during flicker-free Kiosk redraw)
    let skip_bg = (KIOSK_SKIP_BACKDROP.load(AOrd::Acquire) && crate::vault::is_kiosk_active()) || APP_SKIP_BACKDROP.load(AOrd::Acquire);
    if !skip_bg {
    for y in 0..h {
        let t = y as u32;
        let hm = (h.max(1)) as u32;
        let r = 10 + (t * 14) / hm;
        let g = 16 + (t * 22) / hm;
        let b = 30 + (t * 36) / hm;
        let base = (r << 16) | (g << 8) | b;
        // Subtle soft warm horizon glow near lower-middle
        let dist = if y > h * 55 / 100 { y - h * 55 / 100 } else { h * 55 / 100 - y };
        let glow = if dist < h / 3 { ((h / 3 - dist) * 18 / (h / 3).max(1)) as u8 } else { 0 };
        let col = if glow > 0 { alpha_blend(base, 0x38_5A_94, glow) } else { base };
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
        let t = py as u32;
        let bg = ((10 + t / 10) << 16) | ((16 + t / 8) << 8) | (30 + t / 6);
        let row = py * cw;
        for px in 0..cw {
            bar.buf[row + px] = alpha_blend(bg, 0x0B_11_20, 210);
        }
    }
    bar.fill_rect_alpha(0, BAR_H - 1, cw, 1, 0x94_A3_B8, 36);
    fill_circle_aa(&mut bar, 20, 17, 6, 0xF5_9E_0B, 255);
    font::draw_text(&mut bar, 34, 8, "Traksha OS", 0xF8_FA_FC);
    if crate::vault::is_kiosk_active() {
        font::draw_text(&mut bar, 148, 8, "Exam Mode", 0x34_D3_99);
    } else {
        let menu_items = ["Files", "Terminal", "System", "Settings", "Calc", "Notes"];
        let menu_active = crate::wm::active_app().index();
        let mut mx = 148isize;
        for (mi, ml) in menu_items.iter().enumerate() {
            let col = if mi == menu_active { 0xF8_FA_FC } else { 0x64_74_8B };
            let mlw = font::measure_text(ml) as isize;
            font::draw_text(&mut bar, mx, 8, ml, col);
            if mi == menu_active {
                fill_round_rect_aa(&mut bar, mx, 27, mlw, 2, 1, 0x38_BD_F8, 235);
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

    let clk_x = (cw as isize) - clkw - 48;
    fill_round_rect_aa(&mut bar, clk_x - 10, 5, clkw + 20, 24, 7, 0x1E_29_3B, 210);
    font::draw_text(&mut bar, clk_x, 8, clk_str, 0xF8_FA_FC);

    if !crate::vault::is_kiosk_active() {
    let rx_bar = clk_x - rw - 28;
    font::draw_text(&mut bar, rx_bar, 8, status_right, 0xCB_D5_E1);

    let nx_bar = rx_bar - nw - 26;
    fill_round_rect_aa(&mut bar, nx_bar - 8, 6, nw + 16, 22, 7, if s.nvme_id_ok { 0x06_4E_3B } else { 0x33_41_55 }, 200);
    font::draw_text(&mut bar, nx_bar, 8, nv_txt, if s.nvme_id_ok { 0x34_D3_99 } else { 0x94_A3_B8 });

    let net_up = crate::wm::net_online();
    let net_txt = if net_up { "NET OK" } else { "NET --" };
    let net_w = font::measure_text(net_txt) as isize;
    let net_x = nx_bar - net_w - 28;
    fill_round_rect_aa(&mut bar, net_x - 8, 6, net_w + 16, 22, 7, if net_up { 0x06_4E_3B } else { 0x33_41_55 }, 200);
    font::draw_text(&mut bar, net_x, 8, net_txt, if net_up { 0x34_D3_99 } else { 0x94_A3_B8 });

    let v_locked = crate::vault::is_locked();
    let v_txt = if v_locked { "VAULT LOCK" } else { "VAULT OPEN" };
    let v_w = font::measure_text(v_txt) as isize;
    let v_x = net_x - v_w - 28;
    fill_round_rect_aa(&mut bar, v_x - 8, 6, v_w + 16, 22, 7, if v_locked { 0x78_35_0F } else { 0x33_41_55 }, 210);
    font::draw_text(&mut bar, v_x, 8, v_txt, if v_locked { 0xFB_BF_24 } else { 0x94_A3_B8 });

    let ro_on = crate::hal::STORAGE_READ_ONLY_ENFORCED;
    let ro_txt = if ro_on { "RO=ON" } else { "RO=OFF" };
    let ro_w = font::measure_text(ro_txt) as isize;
    let ro_x = v_x - ro_w - 28;
    fill_round_rect_aa(&mut bar, ro_x - 8, 6, ro_w + 16, 22, 7, if ro_on { 0x06_4E_3B } else { 0x7F_1D_1D }, 210);
    font::draw_text(&mut bar, ro_x, 8, ro_txt, if ro_on { 0x34_D3_99 } else { 0xFC_A5_A5 });
    }
    bar.dirty.include(0, 0, cw, BAR_H);
    bar.present_dirty(fb, w, h, stride);

    // 3. Focused Active Foreground Window
    let is_kiosk = crate::vault::is_kiosk_active();
    let win_w = if is_kiosk {
        cw.saturating_sub(32)
    } else {
        720usize.min(cw.saturating_sub(48))
    };
    let win_h = if is_kiosk {
        h.saturating_sub(56)
    } else {
        360usize.min(h.saturating_sub(160))
    };
    let (win_x, win_y, _, _) = desktop_win_rect(cw, h);

    // Band buffer with margin for soft drop shadow
    let pad = 20usize;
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
        // Soft drop shadow
        fill_round_rect_aa(&mut srf, lx + 2, ly + 8, win_w as isize, full_win_h as isize, 14, 0x02_06_17, 90);
        // Outer subtle border + translucent frosted dark body
        fill_round_rect_aa(&mut srf, lx - 1, ly - 1, win_w as isize + 2, full_win_h as isize + 2, 13, 0x94_A3_B8, 60);
        fill_round_rect_aa(&mut srf, lx, ly, win_w as isize, full_win_h as isize, 12, 0x11_18_27, 232);
        // Title bar hairline
        srf.fill_rect_alpha(lx.max(0) as usize, (ly + 40).max(0) as usize, if ly + 40 >= 0 && ly + 40 < sh as isize { win_w } else { 0 }, 1, 0x94_A3_B8, 35);
        // 3 calm window controls
        fill_circle_aa(&mut srf, lx + 22, ly + 20, 5, 0xEF_44_44, 210);
        fill_circle_aa(&mut srf, lx + 40, ly + 20, 5, 0xF5_9E_0B, 210);
        fill_circle_aa(&mut srf, lx + 58, ly + 20, 5, 0x22_C5_5E, 210);
        let active = crate::wm::active_app();
        // Window glass chrome: top rim + titlebar divider + footer divider
        fill_round_rect_aa(&mut srf, lx + 16, ly + 1, win_w as isize - 32, 1, 0, 0xFF_FF_FF, 38);
        fill_round_rect_aa(&mut srf, lx + 1, ly + 38, win_w as isize - 2, 1, 0, 0xFF_FF_FF, 18);
        fill_round_rect_aa(&mut srf, lx + 1, ly + win_h as isize - 38, win_w as isize - 2, 1, 0, 0xFF_FF_FF, 14);
        // Title
        let title_str = if is_kiosk { "Exam Vault Kiosk" } else { active.title() };
        let t_w = font::measure_text(title_str) as isize;
        font::draw_text(&mut srf, lx + (win_w as isize - t_w) / 2, ly + 11, title_str, 0xE2_E8_F0);
        let tx = lx + 32;
        let rx = lx + 196;
        let bar_x = lx + 360;
        let bar_w = (win_w as isize - 394).max(80);
                if crate::vault::is_kiosk_active() {
            let ex = crate::vault::exam_snapshot();
            let (q_text, opts) = crate::vault::EXAM_QUESTIONS[ex.q_idx];
            let sel = ex.answers[ex.q_idx];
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
            // 1. Modern full-width header bar (Status pill + Candidate ID + live IST clock)
            let hdr_bg = if ex.submitted { 0x06_4E_3B } else { 0x0F_17_2A };
            let hdr_col = if ex.submitted { 0x34_D3_99 } else { 0xFB_BF_24 };
            let hdr_txt = if ex.submitted {
                "EXAM VAULT  |  SUBMITTED & LOCKED"
            } else {
                "EXAM VAULT  |  LOCKED (RO=ON)"
            };
            fill_round_rect_aa(&mut srf, lx + 22, ly + 46, ww - 44, 38, 8, hdr_bg, 240);
            fill_round_rect_aa(&mut srf, lx + 22, ly + 83, ww - 44, 1, 0, hdr_col, 95);
            font::draw_text(&mut srf, lx + 38, ly + 56, hdr_txt, hdr_col);

            let kdt = crate::hal::x86_64::rtc::now_utc();
            let ktot_m = (kdt.hour as u16) * 60 + (kdt.minute as u16) + 330; // IST = UTC +05:30
            let kist_h = ((ktot_m / 60) % 24) as u8;
            let kist_m = (ktot_m % 60) as u8;
            let mut kclk = [b' '; 12];
            kclk[0] = b'I';
            kclk[1] = b'S';
            kclk[2] = b'T';
            kclk[3] = b' ';
            kclk[4] = b'0' + ((kist_h / 10) % 10);
            kclk[5] = b'0' + (kist_h % 10);
            kclk[6] = b':';
            kclk[7] = b'0' + ((kist_m / 10) % 10);
            kclk[8] = b'0' + (kist_m % 10);
            kclk[9] = b':';
            kclk[10] = b'0' + ((kdt.second / 10) % 10);
            kclk[11] = b'0' + (kdt.second % 10);
            let kclk_s = core::str::from_utf8(&kclk).unwrap_or("IST 00:00:00");
            let kclk_w = font::measure_text(kclk_s) as isize;
            let clk_pill_x = lx + ww - kclk_w - 54;
            fill_round_rect_aa(&mut srf, clk_pill_x, ly + 53, kclk_w + 20, 24, 6, 0x1E_29_3B, 235);
            font::draw_text(&mut srf, clk_pill_x + 10, ly + 56, kclk_s, 0x38_BD_F8);

            let now_sod = (kdt.hour as u32) * 3600 + (kdt.minute as u32) * 60 + (kdt.second as u32);
            let rem_s = crate::vault::remaining_secs(now_sod);
            let rm = rem_s / 60;
            let rs = rem_s % 60;
            let mut tmr_buf = [b' '; 10];
            tmr_buf[0] = b'0' + ((rm / 10) % 10) as u8;
            tmr_buf[1] = b'0' + (rm % 10) as u8;
            tmr_buf[2] = b':';
            tmr_buf[3] = b'0' + ((rs / 10) % 10) as u8;
            tmr_buf[4] = b'0' + (rs % 10) as u8;
            tmr_buf[5..10].copy_from_slice(b" LEFT");
            let tmr_txt = if ex.submitted { "TIME LOCK" } else { core::str::from_utf8(&tmr_buf).unwrap_or("00:00 LEFT") };
            let (tmr_bg, tmr_fg) = if ex.submitted {
                (0x06_4E_3B, 0x34_D3_99)
            } else if rem_s <= 15 {
                (0x7F_1D_1D, 0xFC_A5_A5)
            } else if rem_s <= 60 {
                (0x78_35_0F, 0xFB_BF_24)
            } else {
                (0x06_4E_3B, 0x34_D3_99)
            };
            let tmr_w = font::measure_text(tmr_txt) as isize;
            let tmr_x = clk_pill_x - tmr_w - 30;
            fill_round_rect_aa(&mut srf, tmr_x, ly + 53, tmr_w + 20, 24, 6, tmr_bg, 235);
            font::draw_text(&mut srf, tmr_x + 10, ly + 56, tmr_txt, tmr_fg);

            let id_w = font::measure_text(cid_s) as isize;
            let id_pill_x = tmr_x - id_w - 52;
            if id_pill_x > lx + 280 {
                fill_round_rect_aa(&mut srf, id_pill_x, ly + 53, id_w + 42, 24, 6, 0x1E_29_3B, 220);
                font::draw_text(&mut srf, id_pill_x + 10, ly + 56, "ID:", 0x94_A3_B8);
                font::draw_text(&mut srf, id_pill_x + 34, ly + 56, cid_s, 0xE2_E8_F0);
            }

            // Compute 2-column geometry
            let body_y = ly + 98;
            let body_h = (wh - 150).max(200);
            let side_w = if ww >= 760 { 256isize } else { 196isize };
            let gap = 16isize;
            let left_x = lx + 22;
            let left_w = (ww - 44 - side_w - gap).max(260);
            let side_x = left_x + left_w + gap;

            let q_total = crate::vault::EXAM_QUESTIONS.len();
            let mut answered = 0usize;
            for qi in 0..q_total {
                if ex.answers[qi] != 0 { answered += 1; }
            }

            // 2. Left Column: Receipt Card OR Question + Large A-D Option Cards
            fill_round_rect_aa(&mut srf, left_x, body_y, left_w, body_h, 12, 0x0F_17_2A, 225);
            fill_round_rect_aa(&mut srf, left_x, body_y, left_w, 1, 0, 0x33_41_55, 190);
            if ex.submitted {
                let r_dig = crate::vault::session_receipt(tsos_identity::VERSION);
                let mut r_hex = [b'0'; 64];
                crate::vault::format_hex(&r_dig, &mut r_hex);
                let r_32 = core::str::from_utf8(&r_hex[..32]).unwrap_or("00000000000000000000000000000000");

                fill_round_rect_aa(&mut srf, left_x + 20, body_y + 20, left_w - 40, 64, 10, 0x06_4E_3B, 240);
                fill_round_rect_aa(&mut srf, left_x + 20, body_y + 20, 6, 64, 3, 0x10_B9_81, 255);
                font::draw_text(&mut srf, left_x + 40, body_y + 32, "EXAM SUBMITTED", 0xF8_FA_FC);
                font::draw_text(&mut srf, left_x + 40, body_y + 54, "Session sealed with SHA-256 receipt", 0xA7_F3_D0);
                let rl_s = "RECEIPT LOCKED";
                let rl_w = font::measure_text(rl_s) as isize;
                fill_round_rect_aa(&mut srf, left_x + left_w - rl_w - 52, body_y + 40, rl_w + 22, 24, 6, 0x06_5F_46, 250);
                font::draw_text(&mut srf, left_x + left_w - rl_w - 41, body_y + 43, rl_s, 0xF8_FA_FC);

                let ry0 = body_y + 110;
                font::draw_text(&mut srf, left_x + 28, ry0, "CANDIDATE ID", 0x94_A3_B8);
                font::draw_text(&mut srf, left_x + 190, ry0, cid_s, 0xF8_FA_FC);
                font::draw_text(&mut srf, left_x + 28, ry0 + 36, "ANSWERED", 0x94_A3_B8);
                let mut ans_s = [b'0'; 3];
                ans_s[0] = b'0' + (answered as u8);
                ans_s[1] = b'/';
                ans_s[2] = b'0' + (q_total as u8);
                font::draw_text(&mut srf, left_x + 190, ry0 + 36, core::str::from_utf8(&ans_s).unwrap_or("0/3"), 0x34_D3_99);
                font::draw_text(&mut srf, left_x + 28, ry0 + 72, "TIMESTAMP", 0x94_A3_B8);
                font::draw_text(&mut srf, left_x + 190, ry0 + 72, kclk_s, 0xE2_E8_F0);
                font::draw_text(&mut srf, left_x + 28, ry0 + 108, "STORAGE GUARD", 0x94_A3_B8);
                font::draw_text(&mut srf, left_x + 190, ry0 + 108, "READ-ONLY (RO=ON)", 0x34_D3_99);

                fill_round_rect_aa(&mut srf, left_x + 20, ry0 + 144, left_w - 40, 48, 8, 0x02_06_17, 235);
                font::draw_text(&mut srf, left_x + 34, ry0 + 150, "SHA-256 RECEIPT HASH", 0x64_74_8B);
                font::draw_text(&mut srf, left_x + 34, ry0 + 170, r_32, 0x38_BD_F8);
            } else {
                let mut live_qbuf = [0u8; 256];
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

                let write_u = |mut v: usize, dst: &mut [u8], pos: &mut usize| {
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
                let mut qhdr = [0u8; 28];
                let mut hp = 0usize;
                for &b in b"QUESTION " { qhdr[hp] = b; hp += 1; }
                write_u(ex.q_idx + 1, &mut qhdr, &mut hp);
                for &b in b" OF " { qhdr[hp] = b; hp += 1; }
                write_u(q_total, &mut qhdr, &mut hp);
                let qhdr_s = core::str::from_utf8(&qhdr[..hp]).unwrap_or("QUESTION");
                font::draw_text(&mut srf, left_x + 24, body_y + 18, qhdr_s, 0x38_BD_F8);
                let src_lbl = if is_live_q { "LIVE PAPER" } else { "DEMO PAPER" };
                let src_col = if is_live_q { 0x34_D3_99 } else { 0x64_74_8B };
                let src_w = font::measure_text(src_lbl) as isize;
                font::draw_text(&mut srf, left_x + left_w - src_w - 28, body_y + 18, src_lbl, src_col);
                font::draw_text(&mut srf, left_x + 24, body_y + 46, eff_q, 0xF8_FA_FC);

                let opt_h = 46isize;
                let opt_gap = 12isize;
                for (i, opt) in eff_opts.iter().enumerate() {
                    let oy = body_y + 84 + (i as isize) * (opt_h + opt_gap);
                    let chosen = sel == (i as u8 + 1);
                    let bg = if chosen { 0x06_5F_46 } else { 0x1E_29_3B };
                    let bdr = if chosen { 0x34_D3_99 } else { 0x33_41_55 };
                    let fg = if chosen { 0xF8_FA_FC } else { 0xE2_E8_F0 };
                    let badge_bg = if chosen { 0x10_B9_81 } else { 0x0F_17_2A };
                    fill_round_rect_aa(&mut srf, left_x + 20, oy, left_w - 40, opt_h, 9, bdr, 180);
                    fill_round_rect_aa(&mut srf, left_x + 21, oy + 1, left_w - 42, opt_h - 2, 8, bg, 240);
                    fill_round_rect_aa(&mut srf, left_x + 32, oy + 9, 28, 28, 14, badge_bg, 245);
                    let let_s = match i { 0 => "A", 1 => "B", 2 => "C", _ => "D" };
                    font::draw_text(&mut srf, left_x + 42, oy + 14, let_s, 0xF8_FA_FC);
                    let opt_clean = if opt.len() > 3 && opt.as_bytes()[1] == b')' && opt.as_bytes()[2] == b' ' {
                        &opt[3..]
                    } else {
                        opt
                    };
                    font::draw_text(&mut srf, left_x + 74, oy + 14, opt_clean, fg);
                    if chosen {
                        let tag = "SELECTED";
                        let tw = font::measure_text(tag) as isize;
                        font::draw_text(&mut srf, left_x + left_w - tw - 36, oy + 14, tag, 0x34_D3_99);
                    }
                }
            }

            // 3. Right Sidebar: Question Palette + Progress + Legend + Submit button
            fill_round_rect_aa(&mut srf, side_x, body_y, side_w, body_h, 12, 0x0F_17_2A, 225);
            fill_round_rect_aa(&mut srf, side_x, body_y, side_w, 1, 0, 0x33_41_55, 190);
            font::draw_text(&mut srf, side_x + 18, body_y + 18, "QUESTION PALETTE", 0x94_A3_B8);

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
            let cta_y = body_y + body_h - 54;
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
            let tile_gap = 5isize;
            let row_gap = 5isize;
            let tile_h = if q_total <= 9 { 36isize } else { 28isize };
            let tile_w = ((side_w - 36 - tile_gap * (use_cols.saturating_sub(1) as isize)) / (use_cols as isize)).max(30);

            for local_i in 0..page_count {
                let qi = page_start + local_i;
                let col = local_i % use_cols;
                let row = local_i / use_cols;
                let qx = side_x + 18 + (col as isize) * (tile_w + tile_gap);
                let qy = body_y + 46 + (row as isize) * (tile_h + row_gap);
                let q_bg = if qi == ex.q_idx {
                    0x02_84_C7
                } else if ex.review[qi] {
                    0xD9_77_06
                } else if ex.answers[qi] != 0 {
                    0x05_96_69
                } else {
                    0x1E_29_3B
                };
                let mut lbuf = [0u8; 6];
                let mut lp = 0usize;
                if q_total <= 9 {
                    lbuf[lp] = b'Q';
                    lp += 1;
                }
                fmt_dec(qi + 1, &mut lbuf, &mut lp);
                let q_lbl = core::str::from_utf8(&lbuf[..lp]).unwrap_or("?");
                fill_round_rect_aa(&mut srf, qx, qy, tile_w, tile_h, 6, q_bg, 240);
                let qlw = font::measure_text(q_lbl) as isize;
                font::draw_text(&mut srf, qx + (tile_w - qlw) / 2, qy + (tile_h - 14) / 2, q_lbl, 0xF8_FA_FC);
            }

            let mut after_grid_y = body_y + 46 + (grid_rows as isize) * (tile_h + row_gap) + 4;
            if total_pages > 1 {
                let mut pg_buf = [0u8; 28];
                let mut gp = 0usize;
                for &b in b"PG " { pg_buf[gp] = b; gp += 1; }
                fmt_dec(cur_page + 1, &mut pg_buf, &mut gp);
                pg_buf[gp] = b'/'; gp += 1;
                fmt_dec(total_pages, &mut pg_buf, &mut gp);
                for &b in b"  (" { pg_buf[gp] = b; gp += 1; }
                fmt_dec(page_start + 1, &mut pg_buf, &mut gp);
                pg_buf[gp] = b'-'; gp += 1;
                fmt_dec(page_end, &mut pg_buf, &mut gp);
                pg_buf[gp] = b')'; gp += 1;
                let pg_s = core::str::from_utf8(&pg_buf[..gp]).unwrap_or("PG");
                font::draw_text(&mut srf, side_x + 18, after_grid_y, pg_s, 0x94_A3_B8);
                after_grid_y += 22;
            }

            let pby = after_grid_y + 8;
            let pb_w = side_w - 36;
            let pb_fill = (pb_w * (answered as isize)) / (q_total.max(1) as isize);
            fill_round_rect_aa(&mut srf, side_x + 18, pby, pb_w, 10, 5, 0x1E_29_3B, 235);
            if pb_fill > 0 {
                fill_round_rect_aa(&mut srf, side_x + 18, pby, pb_fill.max(10), 10, 5, 0x34_D3_99, 245);
            }
            let mut pbuf2 = [0u8; 28];
            let mut pp = 0usize;
            fmt_dec(answered, &mut pbuf2, &mut pp);
            for &b in b" / " { pbuf2[pp] = b; pp += 1; }
            fmt_dec(q_total, &mut pbuf2, &mut pp);
            for &b in b" ANSWERED" { pbuf2[pp] = b; pp += 1; }
            font::draw_text(&mut srf, side_x + 18, pby + 18, core::str::from_utf8(&pbuf2[..pp]).unwrap_or("0 / 0 ANSWERED"), 0xCB_D5_E1);

            let leg_y = pby + 48;
            let leg_items = [
                (0x05_96_69u32, "Answered"),
                (0x02_84_C7u32, "Current"),
                (0xD9_77_06u32, "Review (R)"),
                (0x1E_29_3Bu32, "Not Visited"),
            ];
            for (li, (col, lbl)) in leg_items.iter().enumerate() {
                let ly_row = leg_y + (li as isize) * 24;
                if ly_row + 18 < cta_y {
                    fill_round_rect_aa(&mut srf, side_x + 18, ly_row + 4, 10, 10, 5, *col, 240);
                    font::draw_text(&mut srf, side_x + 36, ly_row, lbl, 0x94_A3_B8);
                }
            }

            let sub_bg = if ex.submitted { 0x06_4E_3B } else { 0x05_96_69 };
            let sub_fg = if ex.submitted { 0x34_D3_99 } else { 0xF8_FA_FC };
            let sub_lbl = if ex.submitted { "RECEIPT LOCKED" } else { "SUBMIT EXAM" };
            fill_round_rect_aa(&mut srf, side_x + 18, cta_y, side_w - 36, 38, 8, sub_bg, 245);
            let slw = font::measure_text(sub_lbl) as isize;
            font::draw_text(&mut srf, side_x + 18 + (side_w - 36 - slw) / 2, cta_y + 10, sub_lbl, sub_fg);

            // 4. Clean bottom keyboard shortcut bar
            let ftr_txt = if ex.submitted {
                "Session locked — receipt verified. Reboot device to start a new exam session."
            } else {
                "[1-4/A-D] Ans  |  [R] Review  |  [P/N/Tab] Prev/Next  |  [S/Enter] Submit"
            };
            let (ftr_disp, ftr_col) = if ex.submitted {
                (ftr_txt, 0x6E_E7_B7)
            } else if is_submit_armed() {
                ("CONFIRM: Press [S/Enter] again to SUBMIT  |  Any other key to Cancel", 0xFB_BF_24)
            } else {
                (ftr_txt, 0x94_A3_B8)
            };
            font::draw_text(&mut srf, lx + 24, ly + wh - 29, ftr_disp, ftr_col);
        } else { match active {
            crate::wm::AppId::System => {
                font::draw_text(&mut srf, tx, ly + 62, "Traksha OS", 0xF8_FA_FC);
                font::draw_text(&mut srf, tx, ly + 86, "Exam Vault Ready  |  Protected Workstation", 0x34_D3_99);
                let pci_s = write_u32_buf(s.pci_count, &mut nb);
                let pci_fill = ((s.pci_count.min(64) as isize) * bar_w) / 64;
                font::draw_text(&mut srf, tx, ly + 128, "Hardware Found", 0xCB_D5_E1);
                font::draw_text(&mut srf, rx, ly + 128, pci_s, 0xE2_E8_F0);
                fill_round_rect_aa(&mut srf, bar_x, ly + 134, bar_w, 7, 3, 0x33_41_55, 190);
                fill_round_rect_aa(&mut srf, bar_x, ly + 134, pci_fill.max(12), 7, 3, 0x38_BD_F8, 235);

                font::draw_text(&mut srf, tx, ly + 158, "Disk Protection", 0xCB_D5_E1);
                font::draw_text(&mut srf, rx, ly + 158, if s.nvme_id_ok { "Locked Safe" } else { "Protected" }, if s.nvme_id_ok { 0x34_D3_99 } else { 0x94_A3_B8 });
                fill_round_rect_aa(&mut srf, bar_x, ly + 164, bar_w, 7, 3, 0x33_41_55, 190);
                if s.nvme_id_ok {
                    fill_round_rect_aa(&mut srf, bar_x, ly + 164, bar_w, 7, 3, 0x34_D3_99, 235);
                }

                let mut nb3 = [0u8; 16];
                let usb_s = write_u32_buf(s.usb_connected, &mut nb3);
                let usb_fill = ((s.usb_connected.min(16) as isize) * bar_w) / 16;
                font::draw_text(&mut srf, tx, ly + 188, "Connected USB", 0xCB_D5_E1);
                font::draw_text(&mut srf, rx, ly + 188, usb_s, 0xE2_E8_F0);
                fill_round_rect_aa(&mut srf, bar_x, ly + 194, bar_w, 7, 3, 0x33_41_55, 190);
                fill_round_rect_aa(&mut srf, bar_x, ly + 194, usb_fill.max(10), 7, 3, 0xF5_9E_0B, 235);

                font::draw_text(&mut srf, tx, ly + 218, "Integrity Check", 0xCB_D5_E1);
                font::draw_text(&mut srf, rx, ly + 218, if s.nist_ok && s.tsvm_ok == 3 { "Verified 3/3" } else { "Checking" }, 0x34_D3_99);
                let sec_fill = ((s.tsvm_ok.min(3) as isize) * bar_w) / 3;
                fill_round_rect_aa(&mut srf, bar_x, ly + 224, bar_w, 7, 3, 0x33_41_55, 190);
                fill_round_rect_aa(&mut srf, bar_x, ly + 224, sec_fill.max(10), 7, 3, 0x34_D3_99, 235);

                fill_round_rect_aa(&mut srf, tx - 8, ly + win_h as isize - 38, win_w as isize - 48, 26, 7, 0x06_4E_3B, 210);
                font::draw_text(&mut srf, tx + 6, ly + win_h as isize - 33, "Press 5 to Start Exam Vault  |  1-4 Switch Views", 0x6E_E7_B7);
            }
            crate::wm::AppId::Files => {
                font::draw_text(&mut srf, tx, ly + 62, "Vault Files", 0xF8_FA_FC);
                font::draw_text(&mut srf, tx, ly + 86, "Protected Local Storage  |  No Changes Saved to PC", 0x94_A3_B8);
                fill_round_rect_aa(&mut srf, tx - 8, ly + 114, win_w as isize - 48, 26, 6, 0x1E_29_3B, 210);
                font::draw_text(&mut srf, tx + 4, ly + 118, "VOLUME", 0x94_A3_B8);
                font::draw_text(&mut srf, tx + 168, ly + 118, "TYPE", 0x94_A3_B8);
                font::draw_text(&mut srf, tx + 274, ly + 118, "ACCESS", 0x94_A3_B8);
                font::draw_text(&mut srf, tx + 394, ly + 118, "TABLE", 0x94_A3_B8);

                fill_round_rect_aa(&mut srf, tx - 8, ly + 148, win_w as isize - 48, 36, 7, 0x1E_29_3B, 145);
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
                    font::draw_text(&mut srf, tx + 4, ly + 157, ename, 0xF8_FA_FC);
                    fill_round_rect_aa(&mut srf, tx + 164, ly + 155, 62, 22, 6, 0x02_84_C7, 210);
                    font::draw_text(&mut srf, tx + 172, ly + 157, "FILE", 0xF8_FA_FC);
                    font::draw_text(&mut srf, tx + 274, ly + 157, sz_s, 0x34_D3_99);
                    font::draw_text(&mut srf, tx + 394, ly + 157, "VFS Live", 0xCB_D5_E1);
                } else {
                    font::draw_text(&mut srf, tx + 4, ly + 157, "EFI System", 0xF8_FA_FC);
                    fill_round_rect_aa(&mut srf, tx + 164, ly + 155, 62, 22, 6, 0x02_84_C7, 210);
                    font::draw_text(&mut srf, tx + 174, ly + 157, "EFI", 0xF8_FA_FC);
                    font::draw_text(&mut srf, tx + 274, ly + 157, "Read-Only", 0x34_D3_99);
                    font::draw_text(&mut srf, tx + 394, ly + 157, "GPT LBA 2", 0xCB_D5_E1);
                }

                let (vfs_cnt, vfs_ro) = crate::wm::fs_ui_state();
                let (vfs_mode_txt, vfs_mode_col) = if vfs_ro {
                    ("RO GUARD", 0x34_D3_99)
                } else {
                    ("RW TEST", 0xF5_9E_0B)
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
                fill_round_rect_aa(&mut srf, tx - 8, ly + 192, win_w as isize - 48, 36, 7, 0x1E_29_3B, 145);
                font::draw_text(&mut srf, tx + 4, ly + 201, "Exam Session", 0xF8_FA_FC);
                fill_round_rect_aa(&mut srf, tx + 164, ly + 199, 62, 22, 6, 0x47_55_69, 220);
                font::draw_text(&mut srf, tx + 172, ly + 201, "VAULT", 0xE2_E8_F0);
                font::draw_text(&mut srf, tx + 274, ly + 201, vfs_mode_txt, vfs_mode_col);
                font::draw_text(&mut srf, tx + 394, ly + 201, fc_str, 0xCB_D5_E1);

                fill_round_rect_aa(&mut srf, tx - 8, ly + 236, win_w as isize - 48, 28, 6, 0x06_4E_3B, 140);
                let mut nbuf = [0u8; 16];
                let nch = write_u32_buf(crate::notes::char_count(), &mut nbuf);
                let nst = if crate::notes::is_saved() { "notes.txt SAVED" } else { "notes.txt EDIT" };
                font::draw_text(&mut srf, tx + 6, ly + 241, "PC Hard Drive Protected  |  ", 0x6E_E7_B7);
                font::draw_text(&mut srf, tx + 248, ly + 241, nst, 0xFB_BF_24);
                let nch_w = font::measure_text(nch) as isize;
                font::draw_text(&mut srf, tx + 388, ly + 241, nch, 0xE2_E8_F0);
                font::draw_text(&mut srf, tx + 388 + nch_w + 2, ly + 241, "B", 0x94_A3_B8);
                font::draw_text(&mut srf, tx, ly + win_h as isize - 29, "5 Exam  |  6 Calc  |  7 Notes  |  1-4 Switch Views", 0x64_74_8B);
            }
            crate::wm::AppId::Terminal => {
                if sy == 0 {
                    TERM_ROW_X.store(((bx as isize) + tx - 6).max(0) as usize, AOrd::Relaxed);
                    TERM_ROW_Y.store(((by as isize) + ly + 224).max(0) as usize, AOrd::Relaxed);
                    TERM_ROW_W.store((win_w.saturating_sub(52)).min(600), AOrd::Relaxed);
                    TERM_WIN_W.store(win_w, AOrd::Relaxed);
                }
                font::draw_text(&mut srf, tx, ly + 62, "Command Console", 0xF8_FA_FC);
                font::draw_text(&mut srf, tx, ly + 86, "Proctor Diagnostics & Network Tools", 0x94_A3_B8);
                fill_round_rect_aa(&mut srf, tx - 10, ly + 112, win_w as isize - 44, 152, 8, 0x02_06_17, 230);
                fill_round_rect_aa(&mut srf, tx - 10, ly + 112, win_w as isize - 44, 1, 0, 0x33_41_55, 200);
                if crate::wm::term_count() == 0 {
                    font::draw_text(&mut srf, tx + 6, ly + 124, "tsos> wm", 0x34_D3_99);
                    font::draw_text(&mut srf, tx + 6, ly + 148, "[WM] Focus + Z-Order + Cycle : PASS", 0xE2_E8_F0);
                    font::draw_text(&mut srf, tx + 6, ly + 174, "tsos> ipc", 0x34_D3_99);
                    font::draw_text(&mut srf, tx + 6, ly + 198, "[IPC] 8-Endpoint Mailboxes : PASS", 0xE2_E8_F0);
                } else {
                    for slot in 0..4usize {
                        if let Some(line) = crate::wm::term_recent(slot) {
                            let ry = ly + 124 + (slot as isize) * 24;
                            if crate::wm::term_is_output(slot) {
                                font::draw_text(&mut srf, tx + 10, ry, line, 0x93_C5_FD);
                            } else {
                                font::draw_text(&mut srf, tx + 6, ry, "tsos>", 0x34_D3_99);
                                font::draw_text(&mut srf, tx + 54, ry, line, 0xE2_E8_F0);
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
                font::draw_text(&mut srf, tx + 6, ly + 226, "tsos>", 0x38_BD_F8);
                if !live.is_empty() {
                    font::draw_text(&mut srf, tx + 56, ly + 226, live, 0xF8_FA_FC);
                }
                let cur_end = (tx + 58 + live_w).min(tx + win_w as isize - 62);
                fill_round_rect_aa(&mut srf, cur_end, ly + 229, 9, 15, 2, 0xF5_9E_0B, 240);
                font::draw_text(&mut srf, tx, ly + win_h as isize - 29, "Type 'help' for commands  |  Press 5 for Exam Vault", 0x64_74_8B);
            }
            crate::wm::AppId::Settings => {
                font::draw_text(&mut srf, tx, ly + 62, "Settings", 0xF8_FA_FC);
                font::draw_text(&mut srf, tx, ly + 86, "Workstation Safety & Exam Controls", 0x94_A3_B8);
                let tog_x = lx + win_w as isize - 82;
                let row_w = win_w as isize - 48;

                fill_round_rect_aa(&mut srf, tx - 8, ly + 116, row_w, 29, 6, 0x1E_29_3B, 175);
                font::draw_text(&mut srf, tx + 4, ly + 121, "Protect PC Hard Drive", 0xF8_FA_FC);
                fill_round_rect_aa(&mut srf, tog_x, ly + 121, 42, 20, 10, 0x10_B9_81, 240);
                fill_circle_aa(&mut srf, tog_x + 31, ly + 131, 7, 0xF8_FA_FC, 255);

                let (_, s_ro) = crate::wm::fs_ui_state();
                let s_net = crate::wm::net_online();
                fill_round_rect_aa(&mut srf, tx - 8, ly + 149, row_w, 29, 6, 0x1E_29_3B, 155);
                font::draw_text(&mut srf, tx + 4, ly + 154, "Lock Temporary Storage", 0xE2_E8_F0);
                fill_round_rect_aa(&mut srf, tog_x, ly + 154, 42, 20, 10, if s_ro { 0x10_B9_81 } else { 0x33_41_55 }, 240);
                fill_circle_aa(&mut srf, tog_x + if s_ro { 31 } else { 11 }, ly + 164, 7, 0xF8_FA_FC, 255);

                fill_round_rect_aa(&mut srf, tx - 8, ly + 182, row_w, 29, 6, 0x1E_29_3B, 155);
                font::draw_text(&mut srf, tx + 4, ly + 187, "Network Connection", 0xE2_E8_F0);
                fill_round_rect_aa(&mut srf, tog_x, ly + 187, 42, 20, 10, if s_net { 0x10_B9_81 } else { 0x33_41_55 }, 240);
                fill_circle_aa(&mut srf, tog_x + if s_net { 31 } else { 11 }, ly + 197, 7, 0xF8_FA_FC, 255);

                fill_round_rect_aa(&mut srf, tx - 8, ly + 215, row_w, 29, 6, 0x1E_29_3B, 130);
                font::draw_text(&mut srf, tx + 4, ly + 220, "Allow Disk Writes (Disabled)", 0x94_A3_B8);
                fill_round_rect_aa(&mut srf, tog_x, ly + 220, 42, 20, 10, 0x33_41_55, 220);
                fill_circle_aa(&mut srf, tog_x + 11, ly + 230, 7, 0xCB_D5_E1, 240);

                let s_vlock = crate::vault::is_locked();
                fill_round_rect_aa(&mut srf, tx - 8, ly + 248, row_w, 29, 6, 0x1E_29_3B, 155);
                font::draw_text(&mut srf, tx + 4, ly + 253, "Exam Vault USB Lock", 0xE2_E8_F0);
                fill_round_rect_aa(&mut srf, tog_x, ly + 253, 42, 20, 10, if s_vlock { 0xD9_77_06 } else { 0x33_41_55 }, 240);
                fill_circle_aa(&mut srf, tog_x + if s_vlock { 31 } else { 11 }, ly + 263, 7, 0xF8_FA_FC, 255);

                font::draw_text(&mut srf, tx, ly + win_h as isize - 29, "Traksha OS (TSOS) — Developed by Tattvashila Labs", 0x64_74_8B);
            }
            crate::wm::AppId::Calc => {
                font::draw_text(&mut srf, tx, ly + 56, "Calculator", 0xF8_FA_FC);
                let pad_x = lx + 24;
                let disp_w = win_w as isize - 48;
                fill_round_rect_aa(&mut srf, pad_x, ly + 84, disp_w, 52, 8, 0x02_06_17, 255);
                fill_round_rect_aa(&mut srf, pad_x, ly + 84, disp_w, 1, 0, 0x33_41_55, 220);
                let mut dbuf = [0u8; 24];
                let dtxt = crate::calc::format_display(&mut dbuf);
                let op_t = crate::calc::op_str();
                font::draw_text(&mut srf, pad_x + 12, ly + 98, op_t, 0xF5_9E_0B);
                let dw = font::measure_text(dtxt) as isize;
                font::draw_text(&mut srf, pad_x + disp_w - dw - 14, ly + 98, dtxt, 0x38_BD_F8);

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
                        let (bg, fg) = match *lbl {
                            "C" => (0x7F_1D_1D, 0xFC_A5_A5),
                            "=" => (0x06_4E_3B, 0x34_D3_99),
                            "+" | "-" | "*" | "/" => (0x78_35_0F, 0xFB_BF_24),
                            _ => (0x1E_29_3B, 0xF8_FA_FC),
                        };
                        fill_round_rect_aa(&mut srf, bx_btn, by_btn, btn_w, btn_h, 7, bg, 235);
                        let lw = font::measure_text(lbl) as isize;
                        font::draw_text(&mut srf, bx_btn + (btn_w - lw) / 2, by_btn + 9, lbl, fg);
                    }
                }
                font::draw_text(&mut srf, pad_x, ly + win_h as isize - 26, "Click/Keys: 0-9 + - * / = C  |  6 Calc", 0x64_74_8B);
            }
            crate::wm::AppId::Notes => {
                font::draw_text(&mut srf, tx, ly + 56, "Notes Editor", 0xF8_FA_FC);
                let saved = crate::notes::is_saved();
                let (badge_bg, badge_fg, badge_txt) = if saved {
                    (0x06_4E_3B, 0x34_D3_99, "SAVED")
                } else {
                    (0x78_35_0F, 0xFB_BF_24, "MODIFIED")
                };
                let bbw = 98isize;
                let bbx = lx + win_w as isize - bbw - 24;
                let cbx = bbx - 62 - 10;
                let b_tw = font::measure_text(badge_txt) as isize;
                let c_tw = font::measure_text("CLR") as isize;
                fill_round_rect_aa(&mut srf, cbx, ly + 52, 62, 22, 6, 0x7F_1D_1D, 235);
                font::draw_text(&mut srf, cbx + (62 - c_tw) / 2, ly + 55, "CLR", 0xFC_A5_A5);
                fill_round_rect_aa(&mut srf, bbx, ly + 52, bbw, 22, 6, badge_bg, 235);
                font::draw_text(&mut srf, bbx + (bbw - b_tw) / 2, ly + 55, badge_txt, badge_fg);

                let ed_x = lx + 24;
                let ed_y = ly + 84;
                let ed_w = win_w as isize - 48;
                let ed_h = win_h as isize - 122;
                fill_round_rect_aa(&mut srf, ed_x, ed_y, ed_w, ed_h, 8, 0x02_06_17, 255);
                fill_round_rect_aa(&mut srf, ed_x, ed_y, 38, ed_h, 8, 0x0F_17_2A, 220);

                let mut tbuf = [0u8; crate::notes::MAX_NOTES_BYTES];
                let tlen = crate::notes::copy_text(&mut tbuf);
                let max_lines = 10usize;
                let line_h = 21isize;
                if tlen == 0 {
                    font::draw_text(&mut srf, ed_x + 10, ed_y + 12, "1", 0x47_55_69);
                    font::draw_text(&mut srf, ed_x + 48, ed_y + 12, "Start typing your note..._", 0x64_74_8B);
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
                        font::draw_text(&mut srf, ed_x + 10, ed_y + 12 + (li as isize) * line_h, ln_s, 0x47_55_69);
                        let seg_end = end.min(start + 54);
                        if let Ok(s_line) = core::str::from_utf8(&tbuf[start..seg_end]) {
                            font::draw_text(&mut srf, ed_x + 48, ed_y + 12 + (li as isize) * line_h, s_line, 0xE2_E8_F0);
                        }
                        if end == tlen {
                            let cw_off = if seg_end > start {
                                font::measure_text(core::str::from_utf8(&tbuf[start..seg_end]).unwrap_or("")) as isize
                            } else {
                                0
                            };
                            font::draw_text(&mut srf, ed_x + 48 + cw_off, ed_y + 12 + (li as isize) * line_h, "_", 0x38_BD_F8);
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
                font::draw_text(&mut srf, ed_x, ly + win_h as isize - 26, "Ln", 0x64_74_8B);
                font::draw_text(&mut srf, ed_x + 26, ly + win_h as isize - 26, ln_t, 0x94_A3_B8);
                font::draw_text(&mut srf, ed_x + 64, ly + win_h as isize - 26, "Wd", 0x64_74_8B);
                font::draw_text(&mut srf, ed_x + 94, ly + win_h as isize - 26, wd_t, 0x94_A3_B8);
                font::draw_text(&mut srf, ed_x + 132, ly + win_h as isize - 26, "Ch", 0x64_74_8B);
                font::draw_text(&mut srf, ed_x + 160, ly + win_h as isize - 26, ch_t, 0x94_A3_B8);
                font::draw_text(&mut srf, ed_x + 216, ly + win_h as isize - 26, "Ctrl+S Save  |  Tab/Esc Switch", 0x64_74_8B);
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
    fill_round_rect_aa(&mut dk, 0, 0, dw as isize, dock_h as isize, 18, 0x0F_17_2A, 195);
    fill_round_rect_aa(&mut dk, 18, 1, dw as isize - 36, 1, 0, 0xFF_FF_FF, 30);
    let labels = ["Files", "Term", "Sys", "Set", "Calc", "Notes"];
    let colors = [
        0x38_BD_F8u32,
        0x34_D3_99u32,
        0xF5_9E_0Bu32,
        0x94_A3_B8u32,
        0xA7_8B_FAu32,
        0xFB_71_85u32,
    ];
    let step = (dw / crate::wm::APP_COUNT).max(1);
    crate::wm::init_cursor_if_unset(cw / 2 + 140, h / 2 + 25, cw, h);
    let (hx, hy) = crate::wm::cursor_pos();
    for i in 0..crate::wm::APP_COUNT {
        let ix = (i * step + (step.saturating_sub(30)) / 2) as isize;
        let is_act = i == crate::wm::active_app().index();
        let is_hov = crate::wm::dock_hit_test(hx, hy, cw, h).map(|a| a.index()) == Some(i);
        if is_act {
            fill_round_rect_aa(&mut dk, ix - 4, 6, 38, 38, 11, colors[i], 68);
        } else if is_hov {
            fill_round_rect_aa(&mut dk, ix - 3, 7, 36, 36, 10, 0xFF_FF_FF, 38);
        }
        fill_round_rect_aa(&mut dk, ix, 10, 30, 30, 8, colors[i], if is_act { 242 } else { 145 });
        match i {
            // Files: crisp Folder glyph
            0 => {
                fill_round_rect_aa(&mut dk, ix + 6, 17, 8, 4, 2, 0x0F_17_2A, 200);
                fill_round_rect_aa(&mut dk, ix + 6, 20, 18, 12, 2, 0x0F_17_2A, 215);
                fill_round_rect_aa(&mut dk, ix + 8, 22, 14, 2, 1, 0xE0_F2_FE, 190);
            }
            // Terminal: dark screen + >_ prompt bars
            1 => {
                fill_round_rect_aa(&mut dk, ix + 5, 16, 20, 18, 3, 0x02_06_17, 225);
                fill_round_rect_aa(&mut dk, ix + 9, 21, 5, 2, 1, 0x34_D3_99, 255);
                fill_round_rect_aa(&mut dk, ix + 11, 24, 5, 2, 1, 0x34_D3_99, 255);
                fill_round_rect_aa(&mut dk, ix + 15, 28, 6, 2, 1, 0xE2_E8_F0, 255);
            }
            // System: 3 ascending telemetry pulse bars
            2 => {
                fill_round_rect_aa(&mut dk, ix + 7, 26, 4, 6, 1, 0x0F_17_2A, 220);
                fill_round_rect_aa(&mut dk, ix + 13, 21, 4, 11, 1, 0x0F_17_2A, 230);
                fill_round_rect_aa(&mut dk, ix + 19, 17, 4, 15, 1, 0x0F_17_2A, 240);
            }
            // Settings: dual slider toggles
            3 => {
                fill_round_rect_aa(&mut dk, ix + 6, 20, 18, 2, 1, 0x0F_17_2A, 215);
                fill_circle_aa(&mut dk, ix + 19, 21, 3, 0xF8_FA_FC, 255);
                fill_round_rect_aa(&mut dk, ix + 6, 28, 18, 2, 1, 0x0F_17_2A, 215);
                fill_circle_aa(&mut dk, ix + 11, 29, 3, 0xF8_FA_FC, 255);
            }
            // Calc: mini OLED display + 2x2 keypad dots
            4 => {
                fill_round_rect_aa(&mut dk, ix + 6, 14, 18, 22, 3, 0x0F_17_2A, 225);
                fill_round_rect_aa(&mut dk, ix + 8, 17, 14, 5, 1, 0xE0_E7_FF, 220);
                fill_round_rect_aa(&mut dk, ix + 9, 25, 4, 3, 1, 0xC4_B5_FD, 240);
                fill_round_rect_aa(&mut dk, ix + 17, 25, 4, 3, 1, 0xFB_BF_24, 240);
                fill_round_rect_aa(&mut dk, ix + 9, 30, 4, 3, 1, 0xC4_B5_FD, 240);
                fill_round_rect_aa(&mut dk, ix + 17, 30, 4, 3, 1, 0x34_D3_99, 240);
            }
            // Notes: clean document sheet with ruled lines
            _ => {
                fill_round_rect_aa(&mut dk, ix + 7, 14, 16, 22, 3, 0x0F_17_2A, 220);
                fill_round_rect_aa(&mut dk, ix + 10, 19, 10, 2, 1, 0xFE_CD_D3, 240);
                fill_round_rect_aa(&mut dk, ix + 10, 24, 10, 2, 1, 0xFE_CD_D3, 215);
                fill_round_rect_aa(&mut dk, ix + 10, 29, 7, 2, 1, 0xFB_71_85, 240);
            }
        }
        let lw = font::measure_text(labels[i]) as isize;
        font::draw_text(&mut dk, (i * step) as isize + (step as isize - lw) / 2, 42, labels[i], 0xCB_D5_E1);
        if is_act {
            fill_circle_aa(&mut dk, (i * step + step / 2) as isize, 66, 2, 0xF5_9E_0B, 255);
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
    let win_w = cw.saturating_sub(32);
    let win_h = scr_h.saturating_sub(56);
    let win_x = 16usize;
    let win_y = 40usize;
    if cx < win_x || cy < win_y || cx >= win_x + win_w || cy >= win_y + win_h {
        return None;
    }
    let rx = (cx - win_x) as isize;
    let ry = (cy - win_y) as isize;
    let ww = win_w as isize;
    let wh = win_h as isize;
    let body_y = 98isize;
    let body_h = (wh - 150).max(200);
    let side_w = if ww >= 760 { 256isize } else { 196isize };
    let left_x = 22isize;
    let side_x = ww - 22 - side_w;
    let left_w = (side_x - left_x - 16).max(260);

    // 1. Left card: A-D option cards
    let opt_h = 46isize;
    let opt_gap = 12isize;
    if rx >= left_x + 20 && rx < left_x + left_w - 20 {
        for i in 0..4usize {
            let oy = body_y + 84 + (i as isize) * (opt_h + opt_gap);
            if ry >= oy && ry < oy + opt_h {
                return Some(KioskHit::Answer(i as u8 + 1));
            }
        }
    }

    // 2. Right sidebar: 5-column paginated QUESTION PALETTE grid
    let q_total = crate::vault::EXAM_QUESTIONS.len();
    let pal_cols = 5usize;
    let pal_per_page = pal_cols * 8;
    let total_pages = q_total.max(1).div_ceil(pal_per_page);
    let cur_page = (crate::vault::exam_snapshot().q_idx / pal_per_page).min(total_pages.saturating_sub(1));
    let page_start = cur_page * pal_per_page;
    let page_end = (page_start + pal_per_page).min(q_total);
    let page_count = page_end.saturating_sub(page_start);
    let use_cols = if q_total <= 4 { q_total.max(1) } else { pal_cols };
    let tile_gap = 5isize;
    let row_gap = 5isize;
    let tile_h = if q_total <= 9 { 36isize } else { 28isize };
    let tile_w = ((side_w - 36 - tile_gap * (use_cols.saturating_sub(1) as isize)) / (use_cols as isize)).max(30);
    for local_i in 0..page_count {
        let col = local_i % use_cols;
        let row = local_i / use_cols;
        let qx = side_x + 18 + (col as isize) * (tile_w + tile_gap);
        let qy = body_y + 46 + (row as isize) * (tile_h + row_gap);
        if rx >= qx && rx < qx + tile_w && ry >= qy && ry < qy + tile_h {
            return Some(KioskHit::Question(page_start + local_i));
        }
    }

    // 3. Right sidebar: SUBMIT EXAM button
    let cta_y = body_y + body_h - 54;
    if rx >= side_x + 18 && rx < side_x + side_w - 18 && ry >= cta_y && ry < cta_y + 38 {
        return Some(KioskHit::Submit);
    }
    None
}

/// Applies a mouse click at `(cx, cy)` when Exam Vault Kiosk mode is active.
pub fn kiosk_click_at(scr_w: usize, scr_h: usize, cx: usize, cy: usize) -> bool {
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
            let _ = crate::vault::submit_exam(tsos_identity::VERSION);
            true
        }
        None => false,
    }
}

/// Self-test verifying Exam Vault Kiosk hit-testing for `Q1`-`Q3` pills & `A`-`D` cards.
pub fn kiosk_hit_test_self_test() -> bool {
    let cw = 1280usize;
    let sh = 720usize;
    let wx = 16usize;
    let wy = 40usize;
    let ww = cw - 32;
    let wh = sh - 56;
    let body_y = 98usize;
    let body_h = wh - 150;
    let side_w = 256usize;
    let side_x = ww - 22 - side_w;
    let q_total = crate::vault::EXAM_QUESTIONS.len();
    let use_cols = if q_total <= 4 { q_total.max(1) } else { 5 };
    let tile_w = (side_w - 36 - 5 * (use_cols - 1)) / use_cols;
    let q1_x = wx + side_x + 18 + (tile_w + 5) + 10;
    let q1_y = wy + body_y + 46 + 12;
    let ans2_x = wx + 22 + 120;
    let ans2_y = wy + body_y + 84 + 58 + 20;
    let sub_x = wx + side_x + 18 + 60;
    let sub_y = wy + body_y + body_h - 54 + 18;
    kiosk_hit_test(cw, sh, q1_x, q1_y) == Some(KioskHit::Question(1))
        && kiosk_hit_test(cw, sh, ans2_x, ans2_y) == Some(KioskHit::Answer(2))
        && kiosk_hit_test(cw, sh, sub_x, sub_y) == Some(KioskHit::Submit)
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
        *px = 0x02_06_17;
    }
    let mut srf = Surface::new(dw, dh, &mut buf[..dw * dh]);
    let mut live = crate::wm::term_live();
    let max_live_w = (win_w as isize - 122).max(40);
    while !live.is_empty() && (font::measure_text(live) as isize) > max_live_w {
        live = &live[1..];
    }
    let live_w = font::measure_text(live) as isize;
    font::draw_text(&mut srf, 12, 2, "tsos>", 0x38_BD_F8);
    if !live.is_empty() {
        font::draw_text(&mut srf, 62, 2, live, 0xF8_FA_FC);
    }
    let cur_x = (64 + live_w).min((dw as isize) - 12).max(62);
    fill_round_rect_aa(&mut srf, cur_x, 5, 9, 15, 2, 0xF5_9E_0B, 240);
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
    let (wx_u, wy_u, ww, _wh_u) = desktop_win_rect(w, h);
    if ww < 400 || ww > MAX_W {
        return false;
    }
    let lx = wx_u as isize;
    let ly = wy_u as isize;
    let strip_y = (ly + 53).max(0) as usize;
    let strip_h = 24usize;
    if strip_y + strip_h > h || (lx as usize) + ww > w {
        return false;
    }
    let row_x = (lx + 24).max(0) as usize;
    let row_w = ww.saturating_sub(48).min(w.saturating_sub(row_x));
    if row_w == 0 || row_w > MAX_W {
        return false;
    }
    let strip_len = row_w * strip_h;
    let stride = pitch / 4;
    let buf = &mut *core::ptr::addr_of_mut!(BAND_BUF);
    for px in buf[..strip_len].iter_mut() {
        *px = 0x0F_17_2A;
    }
    let mut srf = Surface::new(row_w, strip_h, &mut buf[..strip_len]);
    let rx_off = row_x as isize;

    let hdr_txt = "EXAM VAULT  |  LOCKED (RO=ON)";
    font::draw_text(&mut srf, lx + 38 - rx_off, 3, hdr_txt, 0xFB_BF_24);

    let kdt = crate::hal::x86_64::rtc::now_utc();
    let ktot_m = (kdt.hour as u16) * 60 + (kdt.minute as u16) + 330;
    let kist_h = ((ktot_m / 60) % 24) as u8;
    let kist_m = (ktot_m % 60) as u8;
    let mut kclk = [b' '; 12];
    kclk[0] = b'I'; kclk[1] = b'S'; kclk[2] = b'T'; kclk[3] = b' ';
    kclk[4] = b'0' + ((kist_h / 10) % 10);
    kclk[5] = b'0' + (kist_h % 10);
    kclk[6] = b':';
    kclk[7] = b'0' + ((kist_m / 10) % 10);
    kclk[8] = b'0' + (kist_m % 10);
    kclk[9] = b':';
    kclk[10] = b'0' + ((kdt.second / 10) % 10);
    kclk[11] = b'0' + (kdt.second % 10);
    let kclk_s = core::str::from_utf8(&kclk).unwrap_or("IST 00:00:00");
    let kclk_w = font::measure_text(kclk_s) as isize;
    let clk_pill_x = lx + (ww as isize) - kclk_w - 54;
    fill_round_rect_aa(&mut srf, clk_pill_x - rx_off, 0, kclk_w + 20, 24, 6, 0x1E_29_3B, 235);
    font::draw_text(&mut srf, clk_pill_x + 10 - rx_off, 3, kclk_s, 0x38_BD_F8);

    let now_sod = (kdt.hour as u32) * 3600 + (kdt.minute as u32) * 60 + (kdt.second as u32);
    let rem_s = crate::vault::remaining_secs(now_sod);
    let rm = rem_s / 60;
    let rs = rem_s % 60;
    let mut tmr_buf = [b' '; 10];
    tmr_buf[0] = b'0' + ((rm / 10) % 10) as u8;
    tmr_buf[1] = b'0' + (rm % 10) as u8;
    tmr_buf[2] = b':';
    tmr_buf[3] = b'0' + ((rs / 10) % 10) as u8;
    tmr_buf[4] = b'0' + (rs % 10) as u8;
    tmr_buf[5..10].copy_from_slice(b" LEFT");
    let tmr_txt = core::str::from_utf8(&tmr_buf).unwrap_or("00:00 LEFT");
    let (tmr_bg, tmr_fg) = if rem_s <= 15 {
        (0x7F_1D_1D, 0xFC_A5_A5)
    } else if rem_s <= 60 {
        (0x78_35_0F, 0xFB_BF_24)
    } else {
        (0x06_4E_3B, 0x34_D3_99)
    };
    let tmr_w = font::measure_text(tmr_txt) as isize;
    let tmr_x = clk_pill_x - tmr_w - 30;
    fill_round_rect_aa(&mut srf, tmr_x - rx_off, 0, tmr_w + 20, 24, 6, tmr_bg, 235);
    font::draw_text(&mut srf, tmr_x + 10 - rx_off, 3, tmr_txt, tmr_fg);

    let mut cid_buf = [0u8; crate::vault::CAND_ID_CAP];
    let cid_len = crate::vault::get_candidate_id(&mut cid_buf);
    let cid_s = if cid_len > 0 {
        core::str::from_utf8(&cid_buf[..cid_len]).unwrap_or("UNSET")
    } else {
        "CAND-01"
    };
    let id_w = font::measure_text(cid_s) as isize;
    let id_pill_x = tmr_x - id_w - 52;
    if id_pill_x > lx + 280 {
        fill_round_rect_aa(&mut srf, id_pill_x - rx_off, 0, id_w + 42, 24, 6, 0x1E_29_3B, 220);
        font::draw_text(&mut srf, id_pill_x + 10 - rx_off, 3, "ID", 0x94_A3_B8);
        font::draw_text(&mut srf, id_pill_x + 32 - rx_off, 3, cid_s, 0xE2_E8_F0);
    }

    for row in 0..strip_h {
        let row_dst = fb_base.add((strip_y + row) * stride + row_x);
        let row_src = row * row_w;
        for px in 0..row_w {
            row_dst.add(px).write_volatile(buf[row_src + px]);
        }
    }
    true
}


/// Single source of truth for the active desktop window geometry (wx, wy, ww, wh).
pub fn desktop_win_rect(cw: usize, h: usize) -> (usize, usize, usize, usize) {
    let is_kiosk = crate::vault::is_kiosk_active();
    let win_w = if is_kiosk {
        cw.saturating_sub(32)
    } else {
        720usize.min(cw.saturating_sub(48))
    };
    let win_h = if is_kiosk {
        h.saturating_sub(56)
    } else {
        360usize.min(h.saturating_sub(160))
    };
    let win_x = if is_kiosk {
        16
    } else {
        match crate::wm::win_snap() {
            0 => 24,
            2 => cw.saturating_sub(win_w + 24),
            _ => (cw.saturating_sub(win_w)) / 2,
        }
    };
    let win_y = if is_kiosk {
        40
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
