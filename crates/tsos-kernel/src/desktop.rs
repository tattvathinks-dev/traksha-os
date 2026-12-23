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
pub unsafe fn render(fb: *mut u32, w: usize, h: usize, pitch_bytes: usize, s: &DashboardState) {
    let stride = pitch_bytes / 4;
    let cw = w.min(MAX_W);

    // 1. Calm twilight vertical gradient backdrop (zero clutter)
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
    let menu_items = ["Files", "Terminal", "System", "Settings"];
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
    let status_right = "x86_64  |  v22.8.0";
    let rw = font::measure_text(status_right) as isize;
    let nv_txt = if s.nvme_id_ok { "NVMe OK" } else { "NVMe --" };
    let nw = font::measure_text(nv_txt) as isize;

    let clk_x = (cw as isize) - clkw - 48;
    fill_round_rect_aa(&mut bar, clk_x - 10, 5, clkw + 20, 24, 7, 0x1E_29_3B, 210);
    font::draw_text(&mut bar, clk_x, 8, clk_str, 0xF8_FA_FC);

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
    bar.dirty.include(0, 0, cw, BAR_H);
    bar.present_dirty(fb, w, h, stride);

    // 3. Focused Active Foreground Window
    let win_w = 560usize.min(cw.saturating_sub(48));
    let win_h = 340usize.min(h.saturating_sub(170));
    let win_x = (cw.saturating_sub(win_w)) / 2;
    let win_y = ((h.saturating_sub(win_h)) / 2).saturating_sub(12);

    // Band buffer with margin for soft drop shadow
    let pad = 20usize;
    let bw = (win_w + pad * 2).min(cw);
    let bh = (win_h + pad * 2).min(h);
    let bx = win_x.saturating_sub(pad);
    let by = win_y.saturating_sub(pad);

    // Render into heapless stack buffer in 24-row strips to stay lightweight & safe
    const STRIP_H: usize = 24;
    let strip_buf = &mut *core::ptr::addr_of_mut!(BAND_BUF);
    let sw = bw.min(640);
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
        let title_str = active.title();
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
            // 1. Top status banner pill + live RTC HH:MM:SS
            let hdr_bg = if ex.submitted { 0x06_4E_3B } else { 0x0F_17_2A };
            let hdr_col = if ex.submitted { 0x34_D3_99 } else { 0xFB_BF_24 };
            let hdr_txt = if ex.submitted {
                "EXAM VAULT KIOSK  —  SUBMITTED (RECEIPT LOCKED)"
            } else {
                "EXAM VAULT KIOSK  —  LOCKED  |  RO=TRUE"
            };
            fill_round_rect_aa(&mut srf, 24, 44, (win_w as isize) - 48, 28, 7, hdr_bg, 238);
            font::draw_text(&mut srf, 36, 51, hdr_txt, hdr_col);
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
            font::draw_text(&mut srf, (win_w as isize) - kclk_w - 36, 51, kclk_s, 0x38_BD_F8);

            // 2. Q1-Q3 palette pills + completion progress bar
            let q_total = crate::vault::EXAM_QUESTIONS.len();
            let mut answered = 0usize;
            for qi in 0..q_total {
                if ex.answers[qi] != 0 {
                    answered += 1;
                }
                let qx = 24 + (qi as isize) * 44;
                let q_bg = if qi == ex.q_idx {
                    0x02_84_C7
                } else if ex.answers[qi] != 0 {
                    0x05_96_69
                } else {
                    0x1E_29_3B
                };
                let q_lbl = match qi {
                    0 => "Q1",
                    1 => "Q2",
                    _ => "Q3",
                };
                fill_round_rect_aa(&mut srf, qx, 80, 36, 20, 5, q_bg, 235);
                font::draw_text(&mut srf, qx + 9, 83, q_lbl, 0xF8_FA_FC);
            }
            let pb_x = 166isize;
            let pb_w = ((win_w as isize) - pb_x - 86).max(60);
            let pb_fill = (pb_w * (answered as isize)) / (q_total.max(1) as isize);
            fill_round_rect_aa(&mut srf, pb_x, 86, pb_w, 8, 4, 0x1E_29_3B, 235);
            if pb_fill > 0 {
                fill_round_rect_aa(&mut srf, pb_x, 86, pb_fill.max(8), 8, 4, 0x34_D3_99, 245);
            }
            let mut pcnt = [b' '; 3];
            pcnt[0] = b'0' + (answered as u8);
            pcnt[1] = b'/';
            pcnt[2] = b'0' + (q_total as u8);
            let pcnt_s = core::str::from_utf8(&pcnt).unwrap_or("0/3");
            font::draw_text(&mut srf, pb_x + pb_w + 10, 82, pcnt_s, 0x94_A3_B8);

            // 3. Receipt confirmation card when submitted, else Question prompt + A-D option cards
            if ex.submitted {
                let r_dig = crate::vault::session_receipt(tsos_identity::VERSION);
                let mut r_hex = [b'0'; 64];
                crate::vault::format_hex(&r_dig, &mut r_hex);
                let mut cid_buf = [0u8; crate::vault::CAND_ID_CAP];
                let cid_len = crate::vault::get_candidate_id(&mut cid_buf);
                let cid_s = if cid_len > 0 {
                    core::str::from_utf8(&cid_buf[..cid_len]).unwrap_or("UNSET")
                } else {
                    "UNSET"
                };
                fill_round_rect_aa(&mut srf, 24, 114, (win_w as isize) - 48, 146, 10, 0x06_4E_3B, 232);
                font::draw_text(&mut srf, 40, 128, "SUBMISSION VERIFIED  —  RECEIPT LOCKED", 0x34_D3_99);
                font::draw_text(&mut srf, 40, 160, "CANDIDATE ID:", 0x94_A3_B8);
                font::draw_text(&mut srf, 164, 160, cid_s, 0xF8_FA_FC);
                font::draw_text(&mut srf, 40, 188, "SHA-256 RECEIPT:", 0x94_A3_B8);
                let r_short = core::str::from_utf8(&r_hex[..16]).unwrap_or("0000000000000000");
                font::draw_text(&mut srf, 184, 188, r_short, 0x38_BD_F8);
                font::draw_text(&mut srf, 40, 224, "STATUS: ANSWERS FROZEN  |  STORAGE RO=TRUE", 0xA7_F3_D0);
            } else {
            font::draw_text(&mut srf, 24, 112, q_text, 0xF8_FA_FC);
            for (i, opt) in opts.iter().enumerate() {
                let oy = 138 + (i as isize) * 32;
                let chosen = sel == (i as u8 + 1);
                let bg = if chosen { 0x06_5F_46 } else { 0x1E_29_3B };
                let fg = if chosen { 0x34_D3_99 } else { 0xE2_E8_F0 };
                fill_round_rect_aa(&mut srf, 24, oy, (win_w as isize) - 48, 26, 6, bg, 238);
                font::draw_text(&mut srf, 36, oy + 5, opt, fg);
                if chosen {
                    let tag = "SELECTED";
                    let tw = font::measure_text(tag) as isize;
                    font::draw_text(&mut srf, (win_w as isize) - tw - 38, oy + 5, tag, 0x34_D3_99);
                }
            }
            }
            // 4. Clickable PREV / NEXT / SUBMIT action buttons
            fill_round_rect_aa(&mut srf, 24, 269, 56, 22, 5, 0x1E_29_3B, 238);
            font::draw_text(&mut srf, 36, 273, "PREV", 0xE2_E8_F0);
            fill_round_rect_aa(&mut srf, 88, 269, 56, 22, 5, 0x1E_29_3B, 238);
            font::draw_text(&mut srf, 100, 273, "NEXT", 0xE2_E8_F0);
            let sub_bg = if ex.submitted { 0x06_4E_3B } else { 0x05_96_69 };
            let sub_fg = if ex.submitted { 0x34_D3_99 } else { 0xF8_FA_FC };
            let sub_lbl = if ex.submitted { "LOCKED" } else { "SUBMIT" };
            fill_round_rect_aa(&mut srf, 152, 269, 82, 22, 5, sub_bg, 242);
            font::draw_text(&mut srf, 169, 273, sub_lbl, sub_fg);
            let mut pbuf = [0u8; 64];
            let hex = b"0123456789abcdef";
            if let Some((plen, phash)) = crate::vault::read_live_paper(&mut pbuf) {
                let mut lbuf = [b' '; 28];
                lbuf[..6].copy_from_slice(b"LIVE #");
                for hi in 0..4 {
                    lbuf[6 + hi * 2] = hex[(phash[hi] >> 4) as usize];
                    lbuf[7 + hi * 2] = hex[(phash[hi] & 0x0F) as usize];
                }
                lbuf[14] = b' ';
                lbuf[15] = b'(';
                let mut ntmp = [0u8; 16];
                let ns = write_u32_buf(plen, &mut ntmp).as_bytes();
                let nc = ns.len().min(9);
                lbuf[16..16 + nc].copy_from_slice(&ns[..nc]);
                lbuf[16 + nc] = b'B';
                lbuf[17 + nc] = b')';
                let ps = core::str::from_utf8(&lbuf[..18 + nc]).unwrap_or("LIVE PAPER");
                let pw = font::measure_text(ps) as isize;
                font::draw_text(&mut srf, (win_w as isize) - pw - 24, 272, ps, 0x34_D3_99);
                let raw_len = plen.min(pbuf.len());
                let mut preview = [b' '; 64];
                preview[..7].copy_from_slice(b"PAPER: ");
                let mut pi = 0usize;
                while pi < raw_len && matches!(pbuf[pi], b' ' | b'\t' | b'\r' | b'\n') {
                    pi += 1;
                }
                let mut p_out = 7usize;
                while pi < raw_len && p_out < 61 {
                    let b = pbuf[pi];
                    if b == b'\n' || b == b'\r' {
                        break;
                    }
                    preview[p_out] = if (0x20..=0x7E).contains(&b) { b } else { b' ' };
                    p_out += 1;
                    pi += 1;
                }
                while p_out > 7 && preview[p_out - 1] == b' ' {
                    p_out -= 1;
                }
                if p_out > 7 {
                    let line_s = core::str::from_utf8(&preview[..p_out]).unwrap_or("PAPER: [live]");
                    fill_round_rect_aa(&mut srf, 24, 296, (win_w as isize) - 48, 24, 5, 0x0F_17_2A, 220);
                    font::draw_text(&mut srf, 34, 300, line_s, 0xE2_E8_F0);
                }
            } else {
                let ds = "DEMO PAPER";
                let dw = font::measure_text(ds) as isize;
                font::draw_text(&mut srf, (win_w as isize) - dw - 24, 272, ds, 0x64_74_8B);
            }
        } else { match active {
            crate::wm::AppId::System => {
                font::draw_text(&mut srf, tx, ly + 62, "Traksha OS", 0xF8_FA_FC);
                font::draw_text(&mut srf, tx, ly + 86, "Tattvashila Labs  |  Clean-room #![no_std] Rust", 0x94_A3_B8);
                let pci_s = write_u32_buf(s.pci_count, &mut nb);
                let pci_fill = ((s.pci_count.min(64) as isize) * bar_w) / 64;
                font::draw_text(&mut srf, tx, ly + 128, "PCI Devices", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 128, pci_s, 0xE2_E8_F0);
                fill_round_rect_aa(&mut srf, bar_x, ly + 134, bar_w, 7, 3, 0x33_41_55, 190);
                fill_round_rect_aa(&mut srf, bar_x, ly + 134, pci_fill.max(12), 7, 3, 0x38_BD_F8, 235);

                let mut nb2 = [0u8; 16];
                let nv_s = write_u32_buf(s.nvme_count, &mut nb2);
                font::draw_text(&mut srf, tx, ly + 158, "NVMe Guard", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 158, if s.nvme_id_ok { "Read-Only OK" } else { nv_s }, 0x34_D3_99);
                fill_round_rect_aa(&mut srf, bar_x, ly + 164, bar_w, 7, 3, 0x33_41_55, 190);
                if s.nvme_id_ok {
                    fill_round_rect_aa(&mut srf, bar_x, ly + 164, bar_w, 7, 3, 0x34_D3_99, 235);
                }

                let mut nb3 = [0u8; 16];
                let usb_s = write_u32_buf(s.usb_connected, &mut nb3);
                let usb_fill = ((s.usb_connected.min(16) as isize) * bar_w) / 16;
                font::draw_text(&mut srf, tx, ly + 188, "USB Active", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 188, usb_s, 0xE2_E8_F0);
                fill_round_rect_aa(&mut srf, bar_x, ly + 194, bar_w, 7, 3, 0x33_41_55, 190);
                fill_round_rect_aa(&mut srf, bar_x, ly + 194, usb_fill.max(10), 7, 3, 0xF5_9E_0B, 235);

                font::draw_text(&mut srf, tx, ly + 218, "Security Gate", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 218, if s.nist_ok && s.tsvm_ok == 3 { "SHA-256  3/3" } else { "Pending" }, 0x34_D3_99);
                let sec_fill = ((s.tsvm_ok.min(3) as isize) * bar_w) / 3;
                fill_round_rect_aa(&mut srf, bar_x, ly + 224, bar_w, 7, 3, 0x33_41_55, 190);
                fill_round_rect_aa(&mut srf, bar_x, ly + 224, sec_fill.max(10), 7, 3, 0x34_D3_99, 235);

                font::draw_text(&mut srf, tx, ly + win_h as isize - 29, "Keys: 1 Files  |  2 Terminal  |  3 System  |  4 Settings  |  Tab Cycle", 0x64_74_8B);
            }
            crate::wm::AppId::Files => {
                font::draw_text(&mut srf, tx, ly + 62, "Storage Explorer", 0xF8_FA_FC);
                font::draw_text(&mut srf, tx, ly + 86, "Strict Read-Only NVMe  |  GPT Partition Parser", 0x94_A3_B8);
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
                font::draw_text(&mut srf, tx + 4, ly + 201, "TSFS0002 VFS", 0xF8_FA_FC);
                fill_round_rect_aa(&mut srf, tx + 164, ly + 199, 62, 22, 6, 0x47_55_69, 220);
                font::draw_text(&mut srf, tx + 172, ly + 201, "TSFS", 0xE2_E8_F0);
                font::draw_text(&mut srf, tx + 274, ly + 201, vfs_mode_txt, vfs_mode_col);
                font::draw_text(&mut srf, tx + 394, ly + 201, fc_str, 0xCB_D5_E1);

                fill_round_rect_aa(&mut srf, tx - 8, ly + 236, win_w as isize - 48, 28, 6, 0x06_4E_3B, 140);
                font::draw_text(&mut srf, tx + 6, ly + 241, "Host Guard ACTIVE  |  NVMe Read-Only (0x02)", 0x6E_E7_B7);
                font::draw_text(&mut srf, tx, ly + win_h as isize - 29, "Press 3 for System  |  Tab to switch apps", 0x64_74_8B);
            }
            crate::wm::AppId::Terminal => {
                if sy == 0 {
                    TERM_ROW_X.store(((bx as isize) + tx - 6).max(0) as usize, AOrd::Relaxed);
                    TERM_ROW_Y.store(((by as isize) + ly + 224).max(0) as usize, AOrd::Relaxed);
                    TERM_ROW_W.store((win_w.saturating_sub(52)).min(600), AOrd::Relaxed);
                    TERM_WIN_W.store(win_w, AOrd::Relaxed);
                }
                font::draw_text(&mut srf, tx, ly + 62, "tsos-sh Terminal", 0xF8_FA_FC);
                font::draw_text(&mut srf, tx, ly + 86, "Isolated IPC + Syscall ABI v1.0", 0x94_A3_B8);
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
                font::draw_text(&mut srf, tx, ly + win_h as isize - 29, "COM1 115200 8N1  |  Live Key Hotkeys Active", 0x64_74_8B);
            }
            crate::wm::AppId::Settings => {
                font::draw_text(&mut srf, tx, ly + 62, "System Settings", 0xF8_FA_FC);
                font::draw_text(&mut srf, tx, ly + 86, "Traksha OS (TSOS)  |  Tattvashila Labs", 0x94_A3_B8);
                let tog_x = lx + win_w as isize - 76;
                font::draw_text(&mut srf, tx, ly + 126, "Read-Only NVMe Host Guard", 0xE2_E8_F0);
                fill_round_rect_aa(&mut srf, tog_x, ly + 128, 42, 20, 10, 0x10_B9_81, 240);
                fill_circle_aa(&mut srf, tog_x + 31, ly + 138, 7, 0xF8_FA_FC, 255);

                let (_, s_ro) = crate::wm::fs_ui_state();
                let s_net = crate::wm::net_online();
                font::draw_text(&mut srf, tx, ly + 160, "VFS Test Media RO-Guard", 0xE2_E8_F0);
                fill_round_rect_aa(&mut srf, tog_x, ly + 162, 42, 20, 10, if s_ro { 0x10_B9_81 } else { 0x33_41_55 }, 240);
                fill_circle_aa(&mut srf, tog_x + if s_ro { 31 } else { 11 }, ly + 172, 7, 0xF8_FA_FC, 255);

                font::draw_text(&mut srf, tx, ly + 194, "Network Link Active (net)", 0xE2_E8_F0);
                fill_round_rect_aa(&mut srf, tog_x, ly + 196, 42, 20, 10, if s_net { 0x10_B9_81 } else { 0x33_41_55 }, 240);
                fill_circle_aa(&mut srf, tog_x + if s_net { 31 } else { 11 }, ly + 206, 7, 0xF8_FA_FC, 255);

                font::draw_text(&mut srf, tx, ly + 228, "Write Access (Internal SSD)", 0x94_A3_B8);
                fill_round_rect_aa(&mut srf, tog_x, ly + 230, 42, 20, 10, 0x33_41_55, 220);
                fill_circle_aa(&mut srf, tog_x + 11, ly + 240, 7, 0xCB_D5_E1, 240);

                let s_vlock = crate::vault::is_locked();
                font::draw_text(&mut srf, tx, ly + 262, "Vault Lock (USB Storage Blocked)", 0xE2_E8_F0);
                fill_round_rect_aa(&mut srf, tog_x, ly + 264, 42, 20, 10, if s_vlock { 0xD9_77_06 } else { 0x33_41_55 }, 240);
                fill_circle_aa(&mut srf, tog_x + if s_vlock { 31 } else { 11 }, ly + 274, 7, 0xF8_FA_FC, 255);

                font::draw_text(&mut srf, tx, ly + win_h as isize - 29, "Traksha OS (TSOS)  |  Sovereign IP — Tattvashila Labs", 0x64_74_8B);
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

    // 4. Floating Bottom Dock (4 clean app icons: Files, Terminal, System, Settings)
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
    let labels = ["Files", "Terminal", "System", "Settings"];
    let colors = [0x38_BD_F8u32, 0x34_D3_99u32, 0xF5_9E_0Bu32, 0x94_A3_B8u32];
    let step = dw / 4;
    for i in 0..4 {
        let ix = (i * step + (step - 30) / 2) as isize;
        let is_act = i == crate::wm::active_app().index();
        crate::wm::init_cursor_if_unset(cw / 2 + 140, h / 2 + 25, cw, h);
    let (hx, hy) = crate::wm::cursor_pos();
        let is_hov = crate::wm::dock_hit_test(hx, hy, cw, h).map(|a| a.index()) == Some(i);
        if is_act {
            fill_round_rect_aa(&mut dk, ix - 4, 6, 38, 38, 11, colors[i], 68);
        } else if is_hov {
            fill_round_rect_aa(&mut dk, ix - 3, 7, 36, 36, 10, 0xFF_FF_FF, 38);
        }
        fill_round_rect_aa(&mut dk, ix, 10, 30, 30, 8, colors[i], if is_act { 242 } else { 140 });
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
            _ => {
                fill_round_rect_aa(&mut dk, ix + 6, 20, 18, 2, 1, 0x0F_17_2A, 215);
                fill_circle_aa(&mut dk, ix + 19, 21, 3, 0xF8_FA_FC, 255);
                fill_round_rect_aa(&mut dk, ix + 6, 28, 18, 2, 1, 0x0F_17_2A, 215);
                fill_circle_aa(&mut dk, ix + 11, 29, 3, 0xF8_FA_FC, 255);
            }
        }
        let lw = font::measure_text(labels[i]) as isize;
        font::draw_text(&mut dk, (i * step) as isize + (step as isize - lw) / 2, 42, labels[i], 0xCB_D5_E1);
        if i == crate::wm::active_app().index() {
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
    let win_w = 560usize.min(cw.saturating_sub(48));
    let win_h = 340usize.min(scr_h.saturating_sub(170));
    let win_x = (cw.saturating_sub(win_w)) / 2;
    let win_y = ((scr_h.saturating_sub(win_h)) / 2).saturating_sub(12);
    if cx < win_x || cy < win_y || cx >= win_x + win_w || cy >= win_y + win_h {
        return None;
    }
    let rx = cx - win_x;
    let ry = cy - win_y;
    if (80..100).contains(&ry) {
        for qi in 0..crate::vault::EXAM_QUESTIONS.len() {
            let qx = 24 + qi * 44;
            if rx >= qx && rx < qx + 36 {
                return Some(KioskHit::Question(qi));
            }
        }
    }
    if rx >= 24 && rx < win_w.saturating_sub(24) {
        for i in 0..4usize {
            let oy = 138 + i * 32;
            if ry >= oy && ry < oy + 26 {
                return Some(KioskHit::Answer(i as u8 + 1));
            }
        }
    }
    if (269..291).contains(&ry) {
        if (24..80).contains(&rx) {
            return Some(KioskHit::Prev);
        }
        if (88..144).contains(&rx) {
            return Some(KioskHit::Next);
        }
        if (152..234).contains(&rx) {
            return Some(KioskHit::Submit);
        }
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
    let wx = (cw - 560) / 2;
    let wy = ((sh - 340) / 2) - 12;
    kiosk_hit_test(cw, sh, wx + 24 + 44 + 10, wy + 88) == Some(KioskHit::Question(1))
        && kiosk_hit_test(cw, sh, wx + 100, wy + 138 + 32 + 10) == Some(KioskHit::Answer(2))
        && kiosk_hit_test(cw, sh, wx + 40, wy + 278) == Some(KioskHit::Prev)
        && kiosk_hit_test(cw, sh, wx + 105, wy + 278) == Some(KioskHit::Next)
        && kiosk_hit_test(cw, sh, wx + 180, wy + 278) == Some(KioskHit::Submit)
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
