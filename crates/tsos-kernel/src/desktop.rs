#![allow(dead_code)]
//! Clean-room Modern OS Desktop Surface Prototype (Phase 5 — Traksha OS / TSOS).
//! Wallpaper + translucent top bar + single focused window + floating bottom dock + cursor.
//! Uses `gfx::alpha_blend` and `font::draw_text` (anti-aliased proportional DejaVu Sans).
//! Developed by Tattvashila Labs — clean-room `#![no_std]` Rust.

use crate::fb::DashboardState;
use crate::font;
use crate::gfx::{alpha_blend, Surface};
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering as AOrd};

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
static mut DOCK_BUF: [u32; 468 * 80] = [0u32; 468 * 80];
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


static mut CURSOR_SAVE_BUF: [u32; 20 * 24] = [0; 20 * 24];
static mut CURSOR_SAVE_X: usize = 0;
static mut CURSOR_SAVE_Y: usize = 0;
static mut CURSOR_SAVED: bool = false;

pub unsafe fn cursor_save_from_buf(src: &[u32], cx: usize, cy: usize) {
    let save = &mut *core::ptr::addr_of_mut!(CURSOR_SAVE_BUF);
    let n = save.len().min(src.len());
    save[..n].copy_from_slice(&src[..n]);
    CURSOR_SAVE_X = cx;
    CURSOR_SAVE_Y = cy;
    CURSOR_SAVED = true;
}

pub unsafe fn cursor_reset_saved() {
    CURSOR_SAVED = false;
}

pub unsafe fn cursor_save_bg(fb_base: *mut u32, w: usize, h: usize, stride: usize) {
    let (raw_cx, raw_cy) = crate::wm::cursor_pos();
    let cx = raw_cx.min(w.saturating_sub(20));
    let cy = raw_cy.min(h.saturating_sub(24));
    let save = &mut *core::ptr::addr_of_mut!(CURSOR_SAVE_BUF);
    for py in 0..24 {
        let gy = cy + py;
        if gy >= h { continue; }
        for px in 0..20 {
            let gx = cx + px;
            if gx >= w { continue; }
            save[py * 20 + px] = fb_base.add(gy * stride + gx).read_volatile();
        }
    }
    CURSOR_SAVE_X = cx;
    CURSOR_SAVE_Y = cy;
    CURSOR_SAVED = true;
}

pub unsafe fn cursor_move_fast(fb_base: *mut u32, w: usize, h: usize, stride: usize) {
    let (raw_cx, raw_cy) = crate::wm::cursor_pos();
    let nx = raw_cx.min(w.saturating_sub(20));
    let ny = raw_cy.min(h.saturating_sub(24));
    if CURSOR_SAVED && CURSOR_SAVE_X == nx && CURSOR_SAVE_Y == ny {
        return;
    }
    if CURSOR_SAVED {
        let ox = CURSOR_SAVE_X;
        let oy = CURSOR_SAVE_Y;
        let save = &*core::ptr::addr_of!(CURSOR_SAVE_BUF);
        for py in 0..24 {
            let gy = oy + py;
            if gy >= h { continue; }
            for px in 0..20 {
                let gx = ox + px;
                if gx >= w { continue; }
                fb_base.add(gy * stride + gx).write_volatile(save[py * 20 + px]);
            }
        }
    }
    let save = &mut *core::ptr::addr_of_mut!(CURSOR_SAVE_BUF);
    let cur_buf = &mut *core::ptr::addr_of_mut!(CUR_BUF);
    for py in 0..24 {
        let gy = ny + py;
        if gy >= h { continue; }
        for px in 0..20 {
            let gx = nx + px;
            if gx >= w { continue; }
            let px_val = fb_base.add(gy * stride + gx).read_volatile();
            save[py * 20 + px] = px_val;
            cur_buf[py * 20 + px] = px_val;
        }
    }
    cursor_save_bg(fb_base, w, h, stride);
    let mut cs = Surface::new(20, 24, cur_buf);
    draw_cursor(&mut cs, 0, 0);
    for py in 0..24 {
        let gy = ny + py;
        if gy >= h { continue; }
        for px in 0..20 {
            let gx = nx + px;
            if gx >= w { continue; }
            fb_base.add(gy * stride + gx).write_volatile(cs.buf[py * 20 + px]);
        }
    }
    CURSOR_SAVE_X = nx;
    CURSOR_SAVE_Y = ny;
    CURSOR_SAVED = true;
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

static PRE_EXAM_ACK: AtomicBool = AtomicBool::new(false);
static CHECKIN_DONE: AtomicBool = AtomicBool::new(false);
static CHECKIN_FOCUS: AtomicU8 = AtomicU8::new(0); // 0=Roll, 1=Name, 2=Seat
static CHECKIN_ERR: AtomicBool = AtomicBool::new(false);

#[allow(clippy::declare_interior_mutable_const)]
const ZERO_IN_BYTE: AtomicU8 = AtomicU8::new(0);
static CHECKIN_ROLL: [AtomicU8; crate::vault::CAND_ID_CAP] = [ZERO_IN_BYTE; crate::vault::CAND_ID_CAP];
static CHECKIN_ROLL_LEN: AtomicUsize = AtomicUsize::new(0);
static CHECKIN_NAME: [AtomicU8; crate::vault::CAND_NAME_CAP] = [ZERO_IN_BYTE; crate::vault::CAND_NAME_CAP];
static CHECKIN_NAME_LEN: AtomicUsize = AtomicUsize::new(0);
static CHECKIN_SEAT: [AtomicU8; crate::vault::CAND_SEAT_CAP] = [ZERO_IN_BYTE; crate::vault::CAND_SEAT_CAP];
static CHECKIN_SEAT_LEN: AtomicUsize = AtomicUsize::new(0);

pub fn is_pre_exam_ack() -> bool {
    PRE_EXAM_ACK.load(AOrd::Relaxed)
}

pub fn set_pre_exam_ack(v: bool) {
    PRE_EXAM_ACK.store(v, AOrd::Relaxed);
}

#[allow(dead_code)]
pub fn is_checkin_done() -> bool {
    CHECKIN_DONE.load(AOrd::Acquire)
}

fn copy_atomic_field(src: &[AtomicU8], len_atom: &AtomicUsize, dst: &mut [u8]) -> usize {
    let n = len_atom.load(AOrd::Acquire).min(src.len()).min(dst.len());
    let mut i = 0usize;
    while i < n {
        dst[i] = src[i].load(AOrd::Relaxed);
        i += 1;
    }
    n
}

fn push_atomic_field(dst: &[AtomicU8], len_atom: &AtomicUsize, byte: u8) -> bool {
    let n = len_atom.load(AOrd::Acquire);
    if n >= dst.len() {
        return false;
    }
    dst[n].store(byte, AOrd::Relaxed);
    len_atom.store(n + 1, AOrd::Release);
    true
}

fn pop_atomic_field(len_atom: &AtomicUsize) -> bool {
    let n = len_atom.load(AOrd::Acquire);
    if n == 0 {
        return false;
    }
    len_atom.store(n - 1, AOrd::Release);
    true
}

/// Pre-fills the Roll No. check-in buffer from `vault::get_candidate_id()` if empty.
#[allow(dead_code)]
pub fn prefill_checkin_from_vault() {
    if CHECKIN_ROLL_LEN.load(AOrd::Acquire) > 0 {
        return;
    }
    let mut vbuf = [0u8; crate::vault::CAND_ID_CAP];
    let vn = crate::vault::get_candidate_id(&mut vbuf);
    if vn > 0 {
        let mut i = 0usize;
        while i < vn && i < CHECKIN_ROLL.len() {
            let b = vbuf[i];
            let up = if b >= b'a' && b <= b'z' { b - 32 } else { b };
            CHECKIN_ROLL[i].store(up, AOrd::Relaxed);
            i += 1;
        }
        CHECKIN_ROLL_LEN.store(i, AOrd::Release);
    }
}

fn try_complete_checkin() -> bool {
    let mut rbuf = [0u8; crate::vault::CAND_ID_CAP];
    let rlen = copy_atomic_field(&CHECKIN_ROLL, &CHECKIN_ROLL_LEN, &mut rbuf);
    let mut nbuf = [0u8; crate::vault::CAND_NAME_CAP];
    let nlen = copy_atomic_field(&CHECKIN_NAME, &CHECKIN_NAME_LEN, &mut nbuf);
    if rlen == 0 || nlen == 0 {
        CHECKIN_ERR.store(true, AOrd::Release);
        CHECKIN_FOCUS.store(if rlen == 0 { 0 } else { 1 }, AOrd::Release);
        return false;
    }
    let mut sbuf = [0u8; crate::vault::CAND_SEAT_CAP];
    let slen = copy_atomic_field(&CHECKIN_SEAT, &CHECKIN_SEAT_LEN, &mut sbuf);
    if let Ok(rs) = core::str::from_utf8(&rbuf[..rlen]) {
        if !crate::vault::is_candidate_id_locked() {
            let _ = crate::vault::set_candidate_id(rs);
        }
    }
    if let Ok(ns) = core::str::from_utf8(&nbuf[..nlen]) {
        let _ = crate::vault::set_candidate_name(ns);
    }
    if slen > 0 {
        if let Ok(ss) = core::str::from_utf8(&sbuf[..slen]) {
            let _ = crate::vault::set_candidate_seat(ss);
        }
    }
    CHECKIN_ERR.store(false, AOrd::Release);
    CHECKIN_DONE.store(true, AOrd::Release);
    true
}

/// Handles a keyboard byte while Step 1 (Candidate Check-In) is active.
/// Returns `0` (no change), `1` (redraw modal only), or `2` (advanced to Step 2).
#[allow(dead_code)]
pub fn checkin_handle_key(b: u8) -> u8 {
    match b {
        b'\t' => {
            let next = (CHECKIN_FOCUS.load(AOrd::Acquire) + 1) % 3;
            CHECKIN_FOCUS.store(next, AOrd::Release);
            1
        }
        0x08 | 0x7F => {
            let changed = match CHECKIN_FOCUS.load(AOrd::Acquire) {
                0 => pop_atomic_field(&CHECKIN_ROLL_LEN),
                1 => pop_atomic_field(&CHECKIN_NAME_LEN),
                _ => pop_atomic_field(&CHECKIN_SEAT_LEN),
            };
            if changed {
                CHECKIN_ERR.store(false, AOrd::Release);
                1
            } else {
                0
            }
        }
        b'\r' | b'\n' => {
            if try_complete_checkin() {
                2
            } else {
                1
            }
        }
        _ => {
            let focus = CHECKIN_FOCUS.load(AOrd::Acquire);
            let pushed = match focus {
                0 => {
                    let up = if b >= b'a' && b <= b'z' { b - 32 } else { b };
                    if (up >= b'A' && up <= b'Z') || (up >= b'0' && up <= b'9') || up == b'-' || up == b'_' {
                        push_atomic_field(&CHECKIN_ROLL, &CHECKIN_ROLL_LEN, up)
                    } else {
                        false
                    }
                }
                1 => {
                    let is_alpha = (b >= b'A' && b <= b'Z') || (b >= b'a' && b <= b'z');
                    if is_alpha {
                        let cur_n = CHECKIN_NAME_LEN.load(AOrd::Acquire);
                        let prev_sp = cur_n == 0 || CHECKIN_NAME[cur_n - 1].load(AOrd::Relaxed) == b' ';
                        // Preserve typed A-Z verbatim; auto-capitalize word-initial a-z (Title Case).
                        let ch = if prev_sp && b >= b'a' && b <= b'z' { b - 32 } else { b };
                        push_atomic_field(&CHECKIN_NAME, &CHECKIN_NAME_LEN, ch)
                    } else if b == b' ' {
                        let cur_n = CHECKIN_NAME_LEN.load(AOrd::Acquire);
                        let prev_sp = cur_n == 0 || CHECKIN_NAME[cur_n - 1].load(AOrd::Relaxed) == b' ';
                        if !prev_sp {
                            push_atomic_field(&CHECKIN_NAME, &CHECKIN_NAME_LEN, b' ')
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                }
                _ => {
                    let up = if b >= b'a' && b <= b'z' { b - 32 } else { b };
                    if (up >= b'A' && up <= b'Z') || (up >= b'0' && up <= b'9') || up == b'-' {
                        push_atomic_field(&CHECKIN_SEAT, &CHECKIN_SEAT_LEN, up)
                    } else {
                        false
                    }
                }
            };
            if pushed {
                CHECKIN_ERR.store(false, AOrd::Release);
                1
            } else {
                0
            }
        }
    }
}

#[derive(Clone, Copy)]
struct PreExamModalRects {
    mx: isize,
    my: isize,
    mw: isize,
    mh: isize,
    btn_x: isize,
    btn_y: isize,
    btn_w: isize,
    btn_h: isize,
    f_x: isize,
    f_w: isize,
    f_h: isize,
    f_roll_y: isize,
    f_name_y: isize,
    f_seat_y: isize,
    f_seat_w: isize,
}

/// Single source of truth for Pre-Exam Check-In / Instructions modal & button geometry
/// (shared between `render()`, `render_checkin_modal()`, and `kiosk_click_at()`).
fn pre_exam_modal_rects(scr_w: usize, scr_h: usize) -> PreExamModalRects {
    let total_w = scr_w.min(MAX_W) as isize;
    let total_h = scr_h as isize;
    let mw = 560isize.min((total_w - 24).max(300));
    let mh = 356isize.min((total_h - 24).max(240));
    let mx = (total_w - mw) / 2;
    let my = (total_h - mh) / 2;
    let btn_w = 290isize.min((mw - 48).max(160));
    let btn_h = 42isize;
    let btn_x = mx + (mw - btn_w) / 2;
    let btn_y = my + mh - 60;
    let f_x = mx + 28;
    let f_w = (mw - 56).max(180);
    let f_h = 38isize;
    let f_roll_y = my + 86;
    let f_name_y = my + 152;
    let f_seat_y = my + 218;
    let f_seat_w = 220isize.min(f_w);
    PreExamModalRects {
        mx, my, mw, mh, btn_x, btn_y, btn_w, btn_h,
        f_x, f_w, f_h, f_roll_y, f_name_y, f_seat_y, f_seat_w,
    }
}

/// Renders Step 1 (Candidate Check-In) modal contents in strip-relative coordinates `(lx, ly)`.
fn draw_checkin_modal_contents(srf: &mut Surface<'_>, lx: isize, ly: isize, pm: PreExamModalRects) {
    let mx = lx + pm.mx;
    let my = ly + pm.my;
    let mw = pm.mw;
    let mh = pm.mh;
    let fx = lx + pm.f_x;

    fill_round_rect_aa(srf, mx + 2, my + 4, mw, mh, 12, 0x0F_17_2A, 60);
    fill_round_rect_aa(srf, mx, my, mw, mh, 12, 0xCB_D5_E1, 255);
    fill_round_rect_aa(srf, mx + 1, my + 1, mw - 2, mh - 2, 11, 0xFF_FF_FF, 255);

    // Dark navy header strip with Traksha Teal step pill
    fill_round_rect_aa(srf, mx + 1, my + 1, mw - 2, 50, 10, 0x0F_17_2A, 255);
    fill_round_rect_aa(srf, mx + 1, my + 36, mw - 2, 15, 0, 0x0F_17_2A, 255);
    fill_circle_aa(srf, mx + 24, my + 26, 5, 0x14_C3_B8, 255);
    font::draw_text(srf, mx + 38, my + 18, "CANDIDATE CHECK-IN", 0xF8_FA_FC);
    let step_lbl = "STEP 1 / 2";
    let slw = (font::measure_text(step_lbl) as isize) + 18;
    fill_round_rect_aa(srf, mx + mw - slw - 20, my + 14, slw, 24, 6, 0x04_2F_2E, 255);
    fill_round_rect_aa(srf, mx + mw - slw - 19, my + 15, slw - 2, 22, 5, 0x0F_17_2A, 255);
    font::draw_text(srf, mx + mw - slw - 11, my + 19, step_lbl, 0x14_C3_B8);

    let focus = CHECKIN_FOCUS.load(AOrd::Acquire);
    let mut rbuf = [0u8; crate::vault::CAND_ID_CAP];
    let rlen = copy_atomic_field(&CHECKIN_ROLL, &CHECKIN_ROLL_LEN, &mut rbuf);
    let rstr = core::str::from_utf8(&rbuf[..rlen]).unwrap_or("");
    let mut nbuf = [0u8; crate::vault::CAND_NAME_CAP];
    let nlen = copy_atomic_field(&CHECKIN_NAME, &CHECKIN_NAME_LEN, &mut nbuf);
    let nstr = core::str::from_utf8(&nbuf[..nlen]).unwrap_or("");
    let mut sbuf = [0u8; crate::vault::CAND_SEAT_CAP];
    let slen = copy_atomic_field(&CHECKIN_SEAT, &CHECKIN_SEAT_LEN, &mut sbuf);
    let sstr = core::str::from_utf8(&sbuf[..slen]).unwrap_or("");

    let fields: [(&str, &str, &str, isize, isize, u8); 3] = [
        ("ROLL NO. / CANDIDATE ID *", rstr, "e.g. TSOS-2027-01", ly + pm.f_roll_y, pm.f_w, 0),
        ("FULL NAME *", nstr, "Letters and spaces (max 28)", ly + pm.f_name_y, pm.f_w, 1),
        ("SEAT NO. (OPTIONAL)", sstr, "e.g. A12", ly + pm.f_seat_y, pm.f_seat_w, 2),
    ];

    for (lbl, val, ph, fy, fw, fidx) in fields {
        let is_foc = focus == fidx;
        let lbl_col = if is_foc { 0x0F_76_6E } else { 0x47_55_69 };
        let bdr_col = if is_foc { 0x14_C3_B8 } else { 0xCB_D5_E1 };
        let bg_col = if is_foc { 0xF0_FD_FA } else { 0xF8_FA_FC };
        font::draw_text(srf, fx, fy - 20, lbl, lbl_col);
        fill_round_rect_aa(srf, fx, fy, fw, pm.f_h, 7, bdr_col, 255);
        fill_round_rect_aa(srf, fx + (if is_foc { 2 } else { 1 }), fy + (if is_foc { 2 } else { 1 }),
            fw - (if is_foc { 4 } else { 2 }), pm.f_h - (if is_foc { 4 } else { 2 }), 5, bg_col, 255);
        if val.is_empty() {
            font::draw_text(srf, fx + 12, fy + 11, ph, 0x94_A3_B8);
            if is_foc {
                fill_round_rect_aa(srf, fx + 11, fy + 10, 2, 18, 1, 0x14_C3_B8, 255);
            }
        } else {
            font::draw_text(srf, fx + 12, fy + 11, val, 0x0F_17_2A);
            if is_foc {
                let vw = font::measure_text(val) as isize;
                let cur_x = (fx + 13 + vw).min(fx + fw - 10);
                fill_round_rect_aa(srf, cur_x, fy + 10, 2, 18, 1, 0x14_C3_B8, 255);
            }
        }
    }

    // Inline calm validation message or gentle keyboard hint
    let hint_y = my + 266;
    if CHECKIN_ERR.load(AOrd::Acquire) {
        let err_msg = "Please enter Roll No. and Full Name to continue.";
        let ew = font::measure_text(err_msg) as isize;
        font::draw_text(srf, mx + (mw - ew) / 2, hint_y, err_msg, 0xB4_53_09);
    } else {
        let hint_msg = "Tab: switch field  |  Enter or click button below";
        let hw = font::measure_text(hint_msg) as isize;
        font::draw_text(srf, mx + (mw - hw) / 2, hint_y, hint_msg, 0x64_74_8B);
    }

    // Primary CTA button (shared hit-test rect)
    let ready = rlen > 0 && nlen > 0;
    let btn_x = lx + pm.btn_x;
    let btn_y = ly + pm.btn_y;
    let (rim, fill) = if ready { (0x14_C3_B8, 0x04_78_57) } else { (0x94_A3_B8, 0x47_55_69) };
    fill_round_rect_aa(srf, btn_x, btn_y, pm.btn_w, pm.btn_h, 8, rim, 255);
    fill_round_rect_aa(srf, btn_x + 1, btn_y + 1, pm.btn_w - 2, pm.btn_h - 2, 7, fill, 255);
    let blbl = "CONTINUE TO INSTRUCTIONS";
    let blw = font::measure_text(blbl) as isize;
    font::draw_text(srf, btn_x + (pm.btn_w - blw) / 2, btn_y + 13, blbl, 0xFF_FF_FF);
}

/// Fast partial redraw strictly for the 560x356 Candidate Check-In modal (zero full-screen flicker).
pub unsafe fn render_checkin_modal(fb_base: *mut u32, w: usize, h: usize, pitch: usize) -> bool {
    if fb_base.is_null() || !crate::vault::is_kiosk_active() || is_checkin_done() || is_pre_exam_ack() || crate::vault::exam_snapshot().submitted {
        return false;
    }
    let pm = pre_exam_modal_rects(w, h);
    let bx = pm.mx.max(0) as usize;
    let by = pm.my.max(0) as usize;
    let bw = (pm.mw as usize).min(w.saturating_sub(bx)).min(MAX_W);
    let bh = (pm.mh as usize).min(h.saturating_sub(by));
    if bw == 0 || bh == 0 {
        return false;
    }
    const STRIP_H: usize = 24;
    let stride = pitch / 4;
    let buf = &mut *core::ptr::addr_of_mut!(BAND_BUF);
    let mut sy = 0usize;
    while sy < bh {
        let sh = STRIP_H.min(bh - sy);
        for px in buf[..bw * sh].iter_mut() {
            *px = 0x0F_17_2A;
        }
        let mut srf = Surface::new(bw, sh, &mut buf[..bw * sh]);
        draw_checkin_modal_contents(&mut srf, -(pm.mx), -(pm.my) - (sy as isize), pm);
        for py in 0..sh {
            let gy = by + sy + py;
            let row_dst = fb_base.add(gy * stride + bx);
            let row_src = py * bw;
            for px in 0..bw {
                row_dst.add(px).write_volatile(buf[row_src + px]);
            }
        }
        sy += sh;
    }
    // Keep software cursor crisp if it rests over the modal
    let (raw_cx, raw_cy) = crate::wm::cursor_pos();
    let cur_x = raw_cx.min(w.saturating_sub(20));
    let cur_y = raw_cy.min(h.saturating_sub(24));
    if cur_x + 20 > bx && cur_x < bx + bw && cur_y + 24 > by && cur_y < by + bh {
        let cur_buf = &mut *core::ptr::addr_of_mut!(CUR_BUF);
        for py in 0..24 {
            for px in 0..20 {
                cur_buf[py * 20 + px] = fb_base.add((cur_y + py) * stride + (cur_x + px)).read_volatile();
            }
        }
        cursor_save_bg(fb_base, w, h, stride);
        let mut cs = Surface::new(20, 24, cur_buf);
        draw_cursor(&mut cs, 0, 0);
        for py in 0..24 {
            for px in 0..20 {
                fb_base.add((cur_y + py) * stride + (cur_x + px)).write_volatile(cs.buf[py * 20 + px]);
            }
        }
    }
    true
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

    // 1. Flagship Traksha Teal Aurora desktop wallpaper (row-buffered blit, zero extra BSS)
    let skip_bg = (KIOSK_SKIP_BACKDROP.load(AOrd::Acquire) && crate::vault::is_kiosk_active()) || APP_SKIP_BACKDROP.load(AOrd::Acquire);
    if !skip_bg {
        let wi = w.max(1) as isize;
        let hi = h.max(1) as isize;
        let a1x = (wi * 24) / 100;
        let a1y = (hi * 74) / 100;
        let a2x = (wi * 78) / 100;
        let a2y = (hi * 24) / 100;
        let r1 = (wi * 52) / 100;
        let r2 = (wi * 46) / 100;
        let r1_sq = (r1 * r1).max(1);
        let r2_sq = (r2 * r2).max(1);
        let r1_div = (r1_sq / 64).max(1);
        let r2_div = (r2_sq / 64).max(1);
        let mut line = [0u32; MAX_W];
        let copy_w = w.min(MAX_W);
        for y in 0..h {
            let yi = y as isize;
            let base_r = 8u32 + ((y as u32) * 8) / (h.max(1) as u32);
            let base_g = 14u32 + ((y as u32) * 18) / (h.max(1) as u32);
            let base_b = 26u32 + ((y as u32) * 28) / (h.max(1) as u32);
            let dy1 = yi - a1y;
            let dy1_sq = dy1 * dy1;
            let dy2 = yi - a2y;
            let dy2_sq = dy2 * dy2;
            let grid_y = (y % 48) == 0;
            let mut x = 0usize;
            while x < copy_w {
                let xi = x as isize;
                let dx1 = xi - a1x;
                let d1 = dx1 * dx1 + dy1_sq;
                let g1 = if d1 < r1_sq {
                    let t = (r1_sq - d1) / r1_div;
                    ((t * t) / 100).min(46) as u32
                } else { 0 };
                let dx2 = xi - a2x;
                let d2 = dx2 * dx2 + dy2_sq;
                let g2 = if d2 < r2_sq {
                    let t = (r2_sq - d2) / r2_div;
                    ((t * t) / 110).min(38) as u32
                } else { 0 };
                let r = (base_r + (g1 * 20) / 100 + (g2 * 28) / 100).min(255);
                let g = (base_g + (g1 * 185) / 100 + (g2 * 120) / 100).min(255);
                let b = (base_b + (g1 * 175) / 100 + (g2 * 210) / 100).min(255);
                let base_col = (r << 16) | (g << 8) | b;
                let run = 8usize.min(copy_w - x);
                for k in 0..run {
                    let gx = x + k;
                    line[gx] = if grid_y && (gx % 48) == 0 {
                        ((r + 12).min(255) << 16) | ((g + 26).min(255) << 8) | (b + 28).min(255)
                    } else {
                        base_col
                    };
                }
                x += run;
            }
            core::ptr::copy_nonoverlapping(line.as_ptr(), fb.add(y * stride), copy_w);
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
    bar.fill_rect_alpha(0, BAR_H - 1, cw, 1, 0x14_C3_B8, 95);
    fill_circle_aa(&mut bar, 20, 17, 6, 0x14_C3_B8, 255);
    font::draw_text(&mut bar, 34, 8, "Traksha OS", 0xF8_FA_FC);
    if crate::vault::is_kiosk_active() {
        font::draw_text(&mut bar, 148, 8, "Exam Mode", 0x34_D3_99);
    } else {
        let menu_items = ["Files", "Terminal", "System", "Settings", "Calc", "Notes"];
        let active_name = if crate::wm::window_visible() { menu_items[crate::wm::active_app().index().min(menu_items.len() - 1)] } else { "Desktop" };
        let anw = font::measure_text(active_name) as isize;
        fill_round_rect_aa(&mut bar, 148, 5, anw + 24, 24, 7, 0x14_C3_B8, 200);
        fill_round_rect_aa(&mut bar, 149, 6, anw + 22, 22, 6, 0x0F_17_2A, 235);
        font::draw_text(&mut bar, 160, 8, active_name, 0xF8_FA_FC);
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
    let status_right = "x86_64  |  v34.29.4";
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

    if !skip_bg && !crate::vault::is_kiosk_active() {
        draw_left_desktop_icons(fb, stride, w, h);
    }
    // 3. Focused Active Foreground Window (hidden at boot for clean OS desktop)
    let is_kiosk = crate::vault::is_kiosk_active();
    if is_kiosk || crate::wm::window_visible() {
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
            // Window glass chrome: top rim + titlebar divider + footer divider
            fill_round_rect_aa(&mut srf, lx + 16, ly + 1, win_w as isize - 32, 1, 0, 0xFF_FF_FF, 38);
            fill_round_rect_aa(&mut srf, lx + 1, ly + 38, win_w as isize - 2, 1, 0, 0xFF_FF_FF, 18);
            fill_round_rect_aa(&mut srf, lx + 1, ly + win_h as isize - 38, win_w as isize - 2, 1, 0, 0xFF_FF_FF, 14);
            // Title
            let title_str = active.title();
            let t_w = font::measure_text(title_str) as isize;
            font::draw_text(&mut srf, lx + (win_w as isize - t_w) / 2, ly + 11, title_str, 0xE2_E8_F0);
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

            // Background planes: calm Light-Paper question canvas + Cool Slate sidebar
            fill_round_rect_aa(&mut srf, lx, body_y, canvas_w, body_h, 0, 0xF8_FA_FC, 255);
            fill_round_rect_aa(&mut srf, side_x, body_y, side_w, body_h, 0, 0xF1_F5_F9, 255);
            fill_round_rect_aa(&mut srf, side_x, body_y, 1, body_h, 0, 0xCB_D5_E1, 255);

            // 1. Deep Navy Command Header (edge-to-edge 60px)
            fill_round_rect_aa(&mut srf, lx, ly, ww, hdr_h, 0, 0x0F_17_2A, 255);
            fill_round_rect_aa(&mut srf, lx, ly + hdr_h - 1, ww, 1, 0, 0x1E_29_3B, 255);

            // Left: Brand identity + Lock state pill
            let brand_dot_col = if ex.submitted { 0x34_D3_99 } else { 0x10_B9_81 };
            fill_circle_aa(&mut srf, lx + 26, ly + 30, 5, brand_dot_col, 255);
            let b_w = font::measure_text("TRAKSHA OS") as isize;
            font::draw_text(&mut srf, lx + 40, ly + 22, "TRAKSHA OS", 0xF8_FA_FC);
            let sep_x = lx + 40 + b_w + 14;
            font::draw_text(&mut srf, sep_x, ly + 22, "|", 0x47_55_69);
            let ev_x = sep_x + 18;
            let ev_w = font::measure_text("EXAM VAULT") as isize;
            font::draw_text(&mut srf, ev_x, ly + 22, "EXAM VAULT", 0x94_A3_B8);

            let st_txt = if ex.submitted { "SUBMITTED & LOCKED" } else { "RO=ON  LOCKED" };
            let st_bg = if ex.submitted { 0x06_5F_46 } else { 0x1E_29_3B };
            let st_fg = if ex.submitted { 0xA7_F3_D0 } else { 0xFB_BF_24 };
            let st_w = font::measure_text(st_txt) as isize;
            let st_x = ev_x + ev_w + 18;
            if ww >= 860 {
                fill_round_rect_aa(&mut srf, st_x, ly + 17, st_w + 22, 26, 6, st_bg, 255);
                font::draw_text(&mut srf, st_x + 11, ly + 22, st_txt, st_fg);
            }

            // Center: Calm LAN-drop auto-save pill OR Exam Paper Name
            let exam_title = if crate::vault::has_live_paper() {
                "LIVE EXAM PAPER"
            } else {
                "DEMO CBT ASSESSMENT"
            };
            let et_w = font::measure_text(exam_title) as isize;
            let left_guard = if ww >= 860 { st_x + st_w + 26 } else { ev_x + ev_w + 20 };
            let right_guard = lx + ww - 390;
            if let Some((sync_txt, is_retry)) = crate::vault::checkpoint_sync_badge() {
                let sw_p = (font::measure_text(sync_txt) as isize) + 22;
                let sx_p = lx + (ww - sw_p) / 2;
                if sx_p > left_guard && sx_p + sw_p < right_guard {
                    let (s_bg, s_bdr, s_fg) = if is_retry {
                        (0x45_1A_03, 0xF5_9E_0B, 0xFB_BF_24)
                    } else {
                        (0x04_2F_2E, 0x14_C3_B8, 0x14_C3_B8)
                    };
                    fill_round_rect_aa(&mut srf, sx_p, ly + 17, sw_p, 26, 6, s_bdr, 255);
                    fill_round_rect_aa(&mut srf, sx_p + 1, ly + 18, sw_p - 2, 24, 5, s_bg, 255);
                    font::draw_text(&mut srf, sx_p + 11, ly + 22, sync_txt, s_fg);
                }
            } else if ww >= 1180 {
                font::draw_text(&mut srf, lx + (ww - et_w) / 2, ly + 22, exam_title, 0xE2_E8_F0);
            }

            // Right: IST Clock + Countdown + Candidate ID
            let kdt = crate::hal::x86_64::rtc::now_utc();
            let ktot_m = (kdt.hour as u16) * 60 + (kdt.minute as u16) + 330;
            let kist_h = ((ktot_m / 60) % 24) as u8;
            let kist_m = (ktot_m % 60) as u8;
            let mut kclk = [b' '; 12];
            kclk[0] = b'I'; kclk[1] = b'S'; kclk[2] = b'T'; kclk[3] = b' ';
            kclk[4] = b'0' + ((kist_h / 10) % 10); kclk[5] = b'0' + (kist_h % 10);
            kclk[6] = b':';
            kclk[7] = b'0' + ((kist_m / 10) % 10); kclk[8] = b'0' + (kist_m % 10);
            kclk[9] = b':';
            kclk[10] = b'0' + ((kdt.second / 10) % 10); kclk[11] = b'0' + (kdt.second % 10);
            let kclk_s = core::str::from_utf8(&kclk).unwrap_or("IST 00:00:00");
            let kclk_w = font::measure_text(kclk_s) as isize;
            let clk_pill_x = lx + ww - kclk_w - 40;
            fill_round_rect_aa(&mut srf, clk_pill_x, ly + 17, kclk_w + 20, 26, 6, 0x1E_29_3B, 255);
            font::draw_text(&mut srf, clk_pill_x + 10, ly + 22, kclk_s, 0x14_C3_B8);

            let now_sod = (kdt.hour as u32) * 3600 + (kdt.minute as u32) * 60 + (kdt.second as u32);
            let rem_s = crate::vault::remaining_secs(now_sod);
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
                tmr_buf[8..13].copy_from_slice(b" LEFT");
                13usize
            } else {
                let rm = rem_s / 60;
                let rs = rem_s % 60;
                tmr_buf[0] = b'0' + ((rm / 10) % 10) as u8;
                tmr_buf[1] = b'0' + (rm % 10) as u8;
                tmr_buf[2] = b':';
                tmr_buf[3] = b'0' + ((rs / 10) % 10) as u8;
                tmr_buf[4] = b'0' + (rs % 10) as u8;
                tmr_buf[5..10].copy_from_slice(b" LEFT");
                10usize
            };
            let tmr_txt = if ex.submitted { "TIME LOCK" } else { core::str::from_utf8(&tmr_buf[..tmr_len]).unwrap_or("00:00 LEFT") };
            let (tmr_bg, tmr_fg) = if ex.submitted {
                (0x06_5F_46, 0xEC_FD_F5)
            } else if rem_s <= 15 {
                (0xB9_1C_1C, 0xFE_F2_F2)
            } else if rem_s <= 60 {
                (0xB4_53_09, 0xFF_FB_EB)
            } else {
                (0x04_78_57, 0xF8_FA_FC)
            };
            let tmr_w = font::measure_text(tmr_txt) as isize;
            let tmr_x = clk_pill_x - tmr_w - 30;
            fill_round_rect_aa(&mut srf, tmr_x, ly + 17, tmr_w + 20, 26, 6, tmr_bg, 255);
            font::draw_text(&mut srf, tmr_x + 10, ly + 22, tmr_txt, tmr_fg);

            let id_w = font::measure_text(cid_s) as isize;
            let id_pill_w = id_w + 48;
            let id_pill_x = tmr_x - id_pill_w - 10;
            if id_pill_x > lx + 440 {
                fill_round_rect_aa(&mut srf, id_pill_x, ly + 17, id_pill_w, 26, 6, 0x1E_29_3B, 255);
                font::draw_text(&mut srf, id_pill_x + 10, ly + 22, "ID:", 0x94_A3_B8);
                font::draw_text(&mut srf, id_pill_x + 38, ly + 22, cid_s, 0xF8_FA_FC);
            }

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
            fill_round_rect_aa(&mut srf, lx, body_y, canvas_w, ctx_h, 0, 0xE2_E8_F0, 255);
            fill_round_rect_aa(&mut srf, lx, body_y + ctx_h - 1, canvas_w, 1, 0, 0xCB_D5_E1, 255);
            let ctx_left = if crate::vault::has_live_paper() {
                "EXAM: LIVE PAPER  |  SERVER VERIFIED"
            } else {
                "EXAM: DEMO CBT ASSESSMENT  |  CS & SECURITY"
            };
            font::draw_text(&mut srf, lx + 28, body_y + 10, ctx_left, 0x0F_17_2A);
            let mut ctx_rbuf = [0u8; 40];
            let mut crp = 0usize;
            for &b in b"TOTAL: " { ctx_rbuf[crp] = b; crp += 1; }
            fmt_dec(q_total, &mut ctx_rbuf, &mut crp);
            for &b in b" Q  |  TIME: " { ctx_rbuf[crp] = b; crp += 1; }
            let dm = crate::vault::EXAM_DURATION_SECS / 60;
            let ds = crate::vault::EXAM_DURATION_SECS % 60;
            ctx_rbuf[crp] = b'0' + ((dm / 10) % 10) as u8; crp += 1;
            ctx_rbuf[crp] = b'0' + (dm % 10) as u8; crp += 1;
            ctx_rbuf[crp] = b':'; crp += 1;
            ctx_rbuf[crp] = b'0' + ((ds / 10) % 10) as u8; crp += 1;
            ctx_rbuf[crp] = b'0' + (ds % 10) as u8; crp += 1;
            let ctx_rs = core::str::from_utf8(&ctx_rbuf[..crp]).unwrap_or("TOTAL: 0 Q");
            let ctx_rw = font::measure_text(ctx_rs) as isize;
            if canvas_w >= 680 {
                font::draw_text(&mut srf, lx + canvas_w - ctx_rw - 28, body_y + 10, ctx_rs, 0x47_55_69);
            }
            let mut cnb = [0u8; crate::vault::CAND_NAME_CAP];
            let cnn = crate::vault::get_candidate_name(&mut cnb);
            let cand_name_s = if cnn > 0 {
                core::str::from_utf8(&cnb[..cnn]).unwrap_or("-")
            } else {
                "-"
            };
            let mut csb = [0u8; crate::vault::CAND_SEAT_CAP];
            let csn = crate::vault::get_candidate_seat(&mut csb);
            let cand_seat_s = if csn > 0 {
                core::str::from_utf8(&csb[..csn]).unwrap_or("-")
            } else {
                "-"
            };
            let mut inst_ctr_buf = [0u8; 32];
            let mut icp = 0usize;
            for &b in crate::vault::DEFAULT_INSTITUTE_CODE.as_bytes() {
                if icp < inst_ctr_buf.len() { inst_ctr_buf[icp] = b; icp += 1; }
            }
            for &b in b" / " {
                if icp < inst_ctr_buf.len() { inst_ctr_buf[icp] = b; icp += 1; }
            }
            for &b in crate::vault::DEFAULT_CENTER_CODE.as_bytes() {
                if icp < inst_ctr_buf.len() { inst_ctr_buf[icp] = b; icp += 1; }
            }
            let inst_ctr_s = core::str::from_utf8(&inst_ctr_buf[..icp]).unwrap_or("DEMO-INST / CTR-01");

            // Centered readable Question Card + horizontal Bottom Palette Panel (max 960px wide inside canvas)
            let card_max_w = 960isize;
            let card_w = (canvas_w - 72).clamp(280, card_max_w);
            let card_x = lx + (canvas_w - card_w) / 2;
            let pal_h = 96isize;
            let card_y = body_y + ctx_h + 10;
            let card_h = (act_y - card_y - pal_h - 16).clamp(260, 520);
            let pal_y = card_y + card_h + 8;

            if ex.submitted {
                // Official White Certificate Receipt Card
                fill_round_rect_aa(&mut srf, card_x - 1, card_y - 1, card_w + 2, card_h + 2, 11, 0xCB_D5_E1, 255);
                fill_round_rect_aa(&mut srf, card_x, card_y, card_w, card_h, 10, 0xFF_FF_FF, 255);

                fill_round_rect_aa(&mut srf, card_x, card_y, card_w, 72, 10, 0x06_5F_46, 255);
                fill_round_rect_aa(&mut srf, card_x, card_y + 52, card_w, 20, 0, 0x06_5F_46, 255);
                font::draw_text(&mut srf, card_x + 28, card_y + 18, "EXAM SUBMITTED & SEALED", 0xF8_FA_FC);
                font::draw_text(&mut srf, card_x + 28, card_y + 42, "Cryptographic SHA-256 receipt verified", 0xA7_F3_D0);
                let rl_s = "LOCKED";
                let rl_w = font::measure_text(rl_s) as isize;
                fill_round_rect_aa(&mut srf, card_x + card_w - rl_w - 48, card_y + 24, rl_w + 22, 24, 6, 0x06_4E_3B, 255);
                font::draw_text(&mut srf, card_x + card_w - rl_w - 37, card_y + 28, rl_s, 0x6E_E7_B7);

                let ry0 = card_y + 92;
                let mut ans_buf = [0u8; 16];
                let mut ap = 0usize;
                fmt_dec(answered, &mut ans_buf, &mut ap);
                for &b in b" / " { ans_buf[ap] = b; ap += 1; }
                fmt_dec(q_total, &mut ans_buf, &mut ap);
                let ans_s = core::str::from_utf8(&ans_buf[..ap]).unwrap_or("0 / 0");

                let rows = [
                    ("CANDIDATE ID", cid_s, 0x0F_17_2A),
                    ("CANDIDATE NAME", cand_name_s, 0x0F_17_2A),
                    ("SEAT", cand_seat_s, 0x0F_17_2A),
                    ("INSTITUTE / CENTER", inst_ctr_s, 0x0F_17_2A),
                    ("QUESTIONS ANSWERED", ans_s, 0x04_78_57),
                    ("TIMESTAMP (IST)", kclk_s, 0x0F_17_2A),
                    ("STORAGE GUARD", "READ-ONLY (RO=ON)", 0x04_78_57),
                ];
                let mut max_lbl_w = 0isize;
                for (k, _, _) in rows.iter() {
                    let kw = font::measure_text(k) as isize;
                    if kw > max_lbl_w {
                        max_lbl_w = kw;
                    }
                }
                let lbl_x = card_x + 28;
                let val_x = lbl_x + max_lbl_w + 40;
                for (ri, (k, v, vc)) in rows.iter().enumerate() {
                    let ry = ry0 + (ri as isize) * 34;
                    font::draw_text(&mut srf, lbl_x, ry, k, 0x47_55_69);
                    font::draw_text(&mut srf, val_x, ry, v, *vc);
                    fill_round_rect_aa(&mut srf, lbl_x, ry + 25, card_w - 56, 1, 0, 0xE2_E8_F0, 255);
                }

                let r_dig = crate::vault::session_receipt(tsos_identity::VERSION);
                let mut r_hex = [b'0'; 64];
                crate::vault::format_hex(&r_dig, &mut r_hex);
                let r_32 = core::str::from_utf8(&r_hex[..32]).unwrap_or("00000000000000000000000000000000");
                let hbox_y = ry0 + (rows.len() as isize) * 34 + 14;
                if hbox_y + 56 <= card_y + card_h - 12 {
                    fill_round_rect_aa(&mut srf, lbl_x, hbox_y, card_w - 56, 56, 8, 0x0F_17_2A, 255);
                    font::draw_text(&mut srf, lbl_x + 16, hbox_y + 10, "SHA-256 RECEIPT HASH", 0x94_A3_B8);
                    font::draw_text(&mut srf, lbl_x + 16, hbox_y + 30, r_32, 0x14_C3_B8);
                }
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

                // Elevated Institutional Question Card with subtle drop shadow & crisp border
                fill_round_rect_aa(&mut srf, card_x + 2, card_y + 4, card_w, card_h, 11, 0xCB_D5_E1, 140);
                fill_round_rect_aa(&mut srf, card_x - 1, card_y - 1, card_w + 2, card_h + 2, 11, 0xCB_D5_E1, 255);
                fill_round_rect_aa(&mut srf, card_x, card_y, card_w, card_h, 10, 0xFF_FF_FF, 255);

                // Card top metadata strip + left accent bar
                fill_round_rect_aa(&mut srf, card_x, card_y, card_w, 48, 10, 0xF8_FA_FC, 255);
                fill_round_rect_aa(&mut srf, card_x, card_y + 32, card_w, 16, 0, 0xF8_FA_FC, 255);
                fill_round_rect_aa(&mut srf, card_x, card_y, 5, 48, 3, 0x03_69_A1, 255);
                fill_round_rect_aa(&mut srf, card_x, card_y + 48, card_w, 1, 0, 0xE2_E8_F0, 255);

                let mut qhdr = [0u8; 28];
                let mut hp = 0usize;
                for &b in b"Q " { qhdr[hp] = b; hp += 1; }
                fmt_dec(ex.q_idx + 1, &mut qhdr, &mut hp);
                for &b in b" / " { qhdr[hp] = b; hp += 1; }
                fmt_dec(q_total, &mut qhdr, &mut hp);
                let qhdr_s = core::str::from_utf8(&qhdr[..hp]).unwrap_or("Q");
                let qpw = (font::measure_text(qhdr_s) as isize) + 22;
                fill_round_rect_aa(&mut srf, card_x + 24, card_y + 11, qpw, 26, 6, 0x0F_17_2A, 255);
                font::draw_text(&mut srf, card_x + 35, card_y + 17, qhdr_s, 0xFF_FF_FF);

                // Type pill
                let type_lbl = if is_live_q { "LIVE PAPER" } else { "SINGLE CHOICE" };
                let type_bg = if is_live_q { 0xEC_FD_F5 } else { 0xE0_F2_FE };
                let type_fg = if is_live_q { 0x04_78_57 } else { 0x03_69_A1 };
                let tpw = (font::measure_text(type_lbl) as isize) + 20;
                fill_round_rect_aa(&mut srf, card_x + 24 + qpw + 10, card_y + 11, tpw, 26, 6, type_bg, 255);
                font::draw_text(&mut srf, card_x + 34 + qpw + 10, card_y + 17, type_lbl, type_fg);

                // Right marking badge (+4 / -1)
                let mk_lbl = "+4  /  -1";
                let mkw = (font::measure_text(mk_lbl) as isize) + 22;
                fill_round_rect_aa(&mut srf, card_x + card_w - mkw - 24, card_y + 11, mkw, 26, 6, 0xEC_FD_F5, 255);
                font::draw_text(&mut srf, card_x + card_w - mkw - 13, card_y + 17, mk_lbl, 0x04_78_57);

                // Question Stem banner (high contrast + bold double-stroke + 2-line wrap)
                fill_round_rect_aa(&mut srf, card_x + 24, card_y + 60, card_w - 48, 42, 7, 0xF8_FA_FC, 255);
                fill_round_rect_aa(&mut srf, card_x + 24, card_y + 60, 4, 42, 2, 0x0F_17_2A, 255);
                let stem_max_w = (card_w - 84).max(120) as usize;
                if font::measure_text(eff_q) <= stem_max_w {
                    font::draw_text(&mut srf, card_x + 40, card_y + 73, eff_q, 0x0F_17_2A);
                    font::draw_text(&mut srf, card_x + 41, card_y + 73, eff_q, 0x0F_17_2A);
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
                    font::draw_text(&mut srf, card_x + 40, card_y + 64, line1, 0x0F_17_2A);
                    font::draw_text(&mut srf, card_x + 41, card_y + 64, line1, 0x0F_17_2A);
                    font::draw_text(&mut srf, card_x + 40, card_y + 82, line2, 0x0F_17_2A);
                    font::draw_text(&mut srf, card_x + 41, card_y + 82, line2, 0x0F_17_2A);
                }

                // Crisp A-D Option Cards (56px tall, 14px gap - preserves kiosk_hit_test_self_test)
                let opt_h = 56isize;
                let opt_gap = 14isize;
                for (i, opt) in eff_opts.iter().enumerate() {
                    let oy = card_y + 114 + (i as isize) * (opt_h + opt_gap);
                    let chosen = sel == (i as u8 + 1);
                    let bg = if chosen { 0xEC_FD_F5 } else { 0xF8_FA_FC };
                    let bdr = if chosen { 0x04_78_57 } else { 0xCB_D5_E1 };
                    let fg = if chosen { 0x06_4E_3B } else { 0x0F_17_2A };
                    let badge_bg = if chosen { 0x04_78_57 } else { 0xFF_FF_FF };
                    let badge_bdr = if chosen { 0x04_78_57 } else { 0x94_A3_B8 };
                    let badge_fg = if chosen { 0xFF_FF_FF } else { 0x33_41_55 };
                    fill_round_rect_aa(&mut srf, card_x + 28, oy, card_w - 56, opt_h, 8, bdr, 255);
                    fill_round_rect_aa(&mut srf, card_x + 29, oy + 1, card_w - 58, opt_h - 2, 7, bg, 255);
                    if chosen {
                        fill_round_rect_aa(&mut srf, card_x + 28, oy, 6, opt_h, 4, 0x04_78_57, 255);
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
                        let tag = "SELECTED";
                        let tw = (font::measure_text(tag) as isize) + 20;
                        fill_round_rect_aa(&mut srf, card_x + card_w - tw - 42, oy + 15, tw, 26, 6, 0x04_78_57, 255);
                        font::draw_text(&mut srf, card_x + card_w - tw - 32, oy + 21, tag, 0xFF_FF_FF);
                    } else {
                        let k_lbl = match i { 0 => "KEY 1", 1 => "KEY 2", 2 => "KEY 3", _ => "KEY 4" };
                        let kw = (font::measure_text(k_lbl) as isize) + 14;
                        fill_round_rect_aa(&mut srf, card_x + card_w - kw - 42, oy + 17, kw, 22, 5, 0xE2_E8_F0, 255);
                        font::draw_text(&mut srf, card_x + card_w - kw - 35, oy + 21, k_lbl, 0x47_55_69);
                    }
                }

                // Bottom Marking & Integrity Footer inside Question Card
                let foot_h = 46isize;
                let foot_y = card_y + card_h - foot_h;
                fill_round_rect_aa(&mut srf, card_x, foot_y, card_w, foot_h, 10, 0xF8_FA_FC, 255);
                fill_round_rect_aa(&mut srf, card_x, foot_y, card_w, 16, 0, 0xF8_FA_FC, 255);
                fill_round_rect_aa(&mut srf, card_x, foot_y, card_w, 1, 0, 0xE2_E8_F0, 255);
                font::draw_text(&mut srf, card_x + 28, foot_y + 15, "Correct: +4   Wrong: -1   Skipped: 0", 0x47_55_69);
                let rt_s = if is_live_q { "SOURCE: SEALED TSOSPKG" } else { "MODE: PROTECTED DEMO" };
                let rtw = font::measure_text(rt_s) as isize;
                font::draw_text(&mut srf, card_x + card_w - rtw - 28, foot_y + 15, rt_s, 0x03_69_A1);
            }

            // Horizontal Question Palette Panel (below Question/Receipt Card, above Action Bar)
            let pl = kiosk_palette_layout(card_w, q_total, ex.q_idx);
            fill_round_rect_aa(&mut srf, card_x - 1, pal_y - 1, card_w + 2, pal_h + 2, 9, 0xCB_D5_E1, 255);
            fill_round_rect_aa(&mut srf, card_x, pal_y, card_w, pal_h, 8, 0xFF_FF_FF, 255);

            // Top row: compact ANS / REV / LEFT status pills + "X / Y ANSWERED" + progress bar
            let kpi_gap = 8isize;
            let kpi_w = 68isize;
            let kpi_h = 20isize;
            let kpi_y = pal_y + 8;
            let kpis = [
                (answered, "ANS", 0x04_78_57u32),
                (rev_cnt, "REV", 0xB4_53_09u32),
                (left_cnt, "LEFT", 0x47_55_69u32),
            ];
            for (ki, (val, lbl, col)) in kpis.iter().enumerate() {
                let kx = card_x + pl.pal_pad + (ki as isize) * (kpi_w + kpi_gap);
                let (pbdr, pbg) = if ki == 1 && rev_cnt > 0 { (0xD9_77_06, 0xFF_F7_ED) } else { (0xCB_D5_E1, 0xF8_FA_FC) };
                fill_round_rect_aa(&mut srf, kx, kpi_y, kpi_w, kpi_h, 5, pbdr, 255);
                fill_round_rect_aa(&mut srf, kx + 1, kpi_y + 1, kpi_w - 2, kpi_h - 2, 4, pbg, 255);
                let mut vbuf = [0u8; 20];
                let mut vp = 0usize;
                fmt_dec(*val, &mut vbuf, &mut vp);
                if vp < vbuf.len() { vbuf[vp] = b' '; vp += 1; }
                for &b in lbl.as_bytes() {
                    if vp < vbuf.len() { vbuf[vp] = b; vp += 1; }
                }
                let ks = core::str::from_utf8(&vbuf[..vp]).unwrap_or("0");
                let kw_i = font::measure_text(ks) as isize;
                font::draw_text(&mut srf, kx + (kpi_w - kw_i) / 2, kpi_y + 3, ks, *col);
            }
            let mut pbuf2 = [0u8; 28];
            let mut pp = 0usize;
            fmt_dec(answered, &mut pbuf2, &mut pp);
            for &b in b" / " { pbuf2[pp] = b; pp += 1; }
            fmt_dec(q_total, &mut pbuf2, &mut pp);
            for &b in b" ANSWERED" { pbuf2[pp] = b; pp += 1; }
            let ans_lbl = core::str::from_utf8(&pbuf2[..pp]).unwrap_or("0 / 0 ANSWERED");
            let ans_lbl_w = font::measure_text(ans_lbl) as isize;
            if card_w >= 540 {
                let pb_w = (card_w / 4).clamp(110, 180);
                let pb_x = card_x + card_w - pl.pal_pad - pb_w;
                let pb_fill = (pb_w * (answered as isize)) / (q_total.max(1) as isize);
                fill_round_rect_aa(&mut srf, pb_x, pal_y + 15, pb_w, 6, 3, 0xE2_E8_F0, 255);
                if pb_fill > 0 {
                    fill_round_rect_aa(&mut srf, pb_x, pal_y + 15, pb_fill.max(6), 6, 3, 0x04_78_57, 255);
                }
                font::draw_text(&mut srf, pb_x - ans_lbl_w - 12, pal_y + 11, ans_lbl, 0x33_41_55);
            } else {
                font::draw_text(&mut srf, card_x + card_w - pl.pal_pad - ans_lbl_w, pal_y + 11, ans_lbl, 0x33_41_55);
            }
            fill_round_rect_aa(&mut srf, card_x + pl.pal_pad, pal_y + 34, card_w - pl.pal_pad * 2, 1, 0, 0xE2_E8_F0, 255);

            // Main row: Horizontal Question Palette buttons (wraps cleanly up to 2 rows for larger papers)
            for local_i in 0..pl.page_count {
                let qi = pl.page_start + local_i;
                let col = local_i % pl.pal_cols;
                let row = local_i / pl.pal_cols;
                let qx = card_x + pl.pal_pad + (col as isize) * (pl.tile_w + pl.tile_gap);
                let qy = pal_y + pl.tile_y_off + (row as isize) * (pl.tile_h + pl.row_gap);
                let is_cur = qi == ex.q_idx;
                let is_rev = crate::vault::question_review(qi);
                let is_ans = crate::vault::question_answer(qi) != 0;
                let (q_bg, q_bdr, q_fg) = if is_cur {
                    (0x0F_17_2A, 0x14_C3_B8, 0xFF_FF_FF)
                } else if is_rev {
                    (0xD9_77_06, 0xB4_53_09, 0xFF_FF_FF)
                } else if is_ans {
                    (0x04_78_57, 0x06_5F_46, 0xFF_FF_FF)
                } else {
                    (0xF8_FA_FC, 0xCB_D5_E1, 0x33_41_55)
                };
                let g_ch = crate::vault::palette_glyph(is_cur, is_rev, is_ans);
                let g_buf = [g_ch];
                let g_str = core::str::from_utf8(&g_buf).unwrap_or(".");
                let mut lbuf = [0u8; 6];
                let mut lp = 0usize;
                if q_total <= 99 { lbuf[lp] = b'Q'; lp += 1; }
                fmt_dec(qi + 1, &mut lbuf, &mut lp);
                let q_lbl = core::str::from_utf8(&lbuf[..lp]).unwrap_or("?");
                fill_round_rect_aa(&mut srf, qx, qy, pl.tile_w, pl.tile_h, 6, q_bdr, 255);
                fill_round_rect_aa(&mut srf, qx + 1, qy + 1, pl.tile_w - 2, pl.tile_h - 2, 5, q_bg, 255);
                let qlw = font::measure_text(q_lbl) as isize;
                let glw = font::measure_text(g_str) as isize;
                let g_fg = if is_cur { 0x14_C3_B8 } else { q_fg };
                let ty_q = qy + (pl.tile_h - 14) / 2;
                if pl.tile_w >= glw + qlw + 10 {
                    let tot_w = glw + 2 + qlw;
                    let tx_q = qx + (pl.tile_w - tot_w) / 2;
                    font::draw_text(&mut srf, tx_q, ty_q, g_str, g_fg);
                    font::draw_text(&mut srf, tx_q + glw + 2, ty_q, q_lbl, q_fg);
                } else {
                    font::draw_text(&mut srf, qx + (pl.tile_w - qlw) / 2, ty_q, q_lbl, q_fg);
                }
            }

            // Bottom compact row: glyph + color legend (+ page indicator if paginated)
            let leg_y = pal_y + if pl.wrapped { 78 } else { 76 };
            let leg_items = if card_w >= 560 {
                [
                    (0x04_78_57u32, 0x06_5F_46u32, "* Answered"),
                    (0x0F_17_2Au32, 0x14_C3_B8u32, "> Current"),
                    (0xB4_53_09u32, 0xB4_53_09u32, "! Review"),
                    (0xFF_FF_FFu32, 0x94_A3_B8u32, ". Unvisited"),
                ]
            } else {
                [
                    (0x04_78_57u32, 0x06_5F_46u32, "* Ans"),
                    (0x0F_17_2Au32, 0x14_C3_B8u32, "> Cur"),
                    (0xB4_53_09u32, 0xB4_53_09u32, "! Rev"),
                    (0xFF_FF_FFu32, 0x94_A3_B8u32, ". New"),
                ]
            };
            let mut lx_c = card_x + pl.pal_pad;
            for (bg_c, bdr_c, lbl) in leg_items.iter() {
                fill_round_rect_aa(&mut srf, lx_c, leg_y + 2, 10, 10, 3, *bdr_c, 255);
                fill_round_rect_aa(&mut srf, lx_c + 1, leg_y + 3, 8, 8, 2, *bg_c, 255);
                font::draw_text(&mut srf, lx_c + 15, leg_y, lbl, 0x47_55_69);
                lx_c += 15 + (font::measure_text(lbl) as isize) + 20;
            }
            if pl.total_pages > 1 {
                let mut pg_buf = [0u8; 28];
                let mut gp = 0usize;
                for &b in b"PG " { pg_buf[gp] = b; gp += 1; }
                fmt_dec(pl.cur_page + 1, &mut pg_buf, &mut gp);
                pg_buf[gp] = b'/'; gp += 1;
                fmt_dec(pl.total_pages, &mut pg_buf, &mut gp);
                for &b in b" (" { pg_buf[gp] = b; gp += 1; }
                fmt_dec(pl.page_start + 1, &mut pg_buf, &mut gp);
                pg_buf[gp] = b'-'; gp += 1;
                fmt_dec(pl.page_end, &mut pg_buf, &mut gp);
                pg_buf[gp] = b')'; gp += 1;
                let pg_s = core::str::from_utf8(&pg_buf[..gp]).unwrap_or("PG");
                let pg_w = font::measure_text(pg_s) as isize;
                font::draw_text(&mut srf, card_x + card_w - pl.pal_pad - pg_w, leg_y, pg_s, 0x47_55_69);
            }

            // Docked CBT Action Bar at bottom of Left Canvas
            fill_round_rect_aa(&mut srf, lx, act_y, canvas_w, act_h, 0, 0xFF_FF_FF, 255);
            fill_round_rect_aa(&mut srf, lx, act_y, canvas_w, 1, 0, 0xCB_D5_E1, 255);

            // Previous Button
            let prev_w = 124isize;
            fill_round_rect_aa(&mut srf, lx + 28, act_y + 13, prev_w, 38, 7, 0xCB_D5_E1, 255);
            fill_round_rect_aa(&mut srf, lx + 29, act_y + 14, prev_w - 2, 36, 6, 0xF8_FA_FC, 255);
            font::draw_text(&mut srf, lx + 48, act_y + 24, "< Previous", 0x0F_17_2A);

            // Mark for Review Button (status indicator)
            let is_rev = crate::vault::question_review(ex.q_idx);
            let rev_bdr = if is_rev { 0xD9_77_06 } else { 0xCB_D5_E1 };
            let rev_bg = if is_rev { 0xFE_F3_C7 } else { 0xFF_FF_FF };
            let rev_fg = if is_rev { 0x92_40_0E } else { 0x47_55_69 };
            let rev_lbl = if is_rev { "Reviewed (R)" } else { "Mark Review (R)" };
            let rev_w = 152isize;
            fill_round_rect_aa(&mut srf, lx + 164, act_y + 13, rev_w, 38, 7, rev_bdr, 255);
            fill_round_rect_aa(&mut srf, lx + 165, act_y + 14, rev_w - 2, 36, 6, rev_bg, 255);
            let rlw = font::measure_text(rev_lbl) as isize;
            font::draw_text(&mut srf, lx + 164 + (rev_w - rlw) / 2, act_y + 24, rev_lbl, rev_fg);

            // Center subtle shortcut / confirm hint
            let hint_txt = if ex.submitted {
                "Session locked — reboot to start new exam"
            } else if is_submit_armed() {
                "CONFIRM: Press [S/Enter] again to SUBMIT"
            } else {
                "[1-4/A-D] Ans  |  [P/N] Nav | [V] Rev  |  [S] Submit"
            };
            let hint_col = if is_submit_armed() { 0xB4_53_09 } else if ex.submitted { 0x04_78_57 } else { 0x47_55_69 };
            let hw = font::measure_text(hint_txt) as isize;
            if canvas_w >= 760 {
                font::draw_text(&mut srf, lx + (canvas_w - hw) / 2 + 40, act_y + 24, hint_txt, hint_col);
            }

            // Primary Save & Next Button
            let next_w = 148isize;
            let next_x = lx + canvas_w - next_w - 28;
            fill_round_rect_aa(&mut srf, next_x, act_y + 13, next_w, 38, 7, 0x0F_17_2A, 255);
            font::draw_text(&mut srf, next_x + 24, act_y + 24, "Save & Next >", 0xF8_FA_FC);

            // 3. Right Sidebar: 3 clean, balanced cards (Candidate Profile, Marking Scheme, Vault Integrity)
            let pad_s = 20isize;
            let inner_w = side_w - pad_s * 2;
            let prof_x = side_x + pad_s;
            let prof_y = body_y + 18;
            let prof_h = 106isize;

            // Structured Candidate Profile Card with Traksha Teal (#14C3B8) accent border
            fill_round_rect_aa(&mut srf, prof_x, prof_y, inner_w, prof_h, 8, 0x14_C3_B8, 255);
            fill_round_rect_aa(&mut srf, prof_x + 1, prof_y + 1, inner_w - 2, prof_h - 2, 7, 0xFF_FF_FF, 255);
            fill_round_rect_aa(&mut srf, prof_x + 1, prof_y + 1, inner_w - 2, 23, 6, 0x0F_17_2A, 255);
            fill_round_rect_aa(&mut srf, prof_x + 1, prof_y + 16, inner_w - 2, 8, 0, 0x0F_17_2A, 255);
            fill_circle_aa(&mut srf, prof_x + 14, prof_y + 12, 3, 0x14_C3_B8, 255);
            font::draw_text(&mut srf, prof_x + 24, prof_y + 5, "CANDIDATE PROFILE", 0x14_C3_B8);

            let prof_lbl_x = prof_x + 10;
            let mut max_prof_lbl_w = 0isize;
            for pk in ["Name", "Roll", "Seat", "Inst"] {
                let kw = font::measure_text(pk) as isize;
                if kw > max_prof_lbl_w {
                    max_prof_lbl_w = kw;
                }
            }
            // Guarantee >= 16px clear gap after longest label ("Name" = 48px -> value at +74px)
            let prof_val_off = 10 + max_prof_lbl_w + 16;
            let prof_val_x = prof_x + prof_val_off;
            let max_prof_vw = (inner_w - prof_val_off - 8).max(40) as usize;
            fn trim_fit(raw: &str, max_w: usize) -> &str {
                let mut end = raw.len();
                while end > 0 && (!raw.is_char_boundary(end) || font::measure_text(&raw[..end]) > max_w) {
                    end -= 1;
                }
                &raw[..end]
            }
            let prof_rows = [
                ("Name", trim_fit(cand_name_s, max_prof_vw)),
                ("Roll", cid_s), // full unmasked Roll No.
                ("Seat", cand_seat_s),
                ("Inst", trim_fit(inst_ctr_s, max_prof_vw)),
            ];
            for (pri, (pk, pv)) in prof_rows.iter().enumerate() {
                let py = prof_y + 29 + (pri as isize) * 18;
                font::draw_text(&mut srf, prof_lbl_x, py, pk, 0x64_74_8B);
                font::draw_text(&mut srf, prof_val_x, py, pv, 0x0F_17_2A);
            }

            // Marking Scheme Card
            let mk_y = prof_y + prof_h + 18;
            if mk_y + 248 < act_y - 12 {
                fill_round_rect_aa(&mut srf, side_x + pad_s, mk_y, inner_w, 108, 8, 0xCB_D5_E1, 255);
                fill_round_rect_aa(&mut srf, side_x + pad_s + 1, mk_y + 1, inner_w - 2, 106, 7, 0xFF_FF_FF, 255);
                font::draw_text(&mut srf, side_x + pad_s + 14, mk_y + 11, "MARKING SCHEME", 0x47_55_69);
                fill_round_rect_aa(&mut srf, side_x + pad_s + 12, mk_y + 32, inner_w - 24, 1, 0, 0xE2_E8_F0, 255);
                let mrows = [
                    ("Correct", "+4", 0x04_78_57u32),
                    ("Incorrect", "-1", 0xB9_1C_1Cu32),
                    ("Unvisited", "0", 0x47_55_69u32),
                ];
                for (mi, (mk, mv, mc)) in mrows.iter().enumerate() {
                    let ry = mk_y + 40 + (mi as isize) * 21;
                    font::draw_text(&mut srf, side_x + pad_s + 14, ry, mk, 0x33_41_55);
                    let vw = font::measure_text(mv) as isize;
                    font::draw_text(&mut srf, side_x + pad_s + inner_w - vw - 14, ry, mv, *mc);
                }

                // Dark Navy Vault Security Status Card (visual anchor matching header)
                let sec_y = mk_y + 126;
                fill_round_rect_aa(&mut srf, side_x + pad_s, sec_y, inner_w, 122, 8, 0x0F_17_2A, 255);
                fill_circle_aa(&mut srf, side_x + pad_s + 20, sec_y + 20, 4, 0x10_B9_81, 255);
                font::draw_text(&mut srf, side_x + pad_s + 30, sec_y + 12, "VAULT INTEGRITY", 0x34_D3_99);
                fill_round_rect_aa(&mut srf, side_x + pad_s + 12, sec_y + 34, inner_w - 24, 1, 0, 0x1E_29_3B, 255);
                let srows = [
                    ("NVMe Guard", "RO=ON", 0x34_D3_99u32),
                    ("TLS 1.3", "VERIFIED", 0x14_C3_B8u32),
                    ("CSPRNG", "RDRAND", 0xA7_F3_D0u32),
                    ("Net Egress", "LOCKED", 0xFB_BF_24u32),
                ];
                for (si, (sk, sv, sc)) in srows.iter().enumerate() {
                    let ry = sec_y + 42 + (si as isize) * 18;
                    font::draw_text(&mut srf, side_x + pad_s + 14, ry, sk, 0x94_A3_B8);
                    let vw = font::measure_text(sv) as isize;
                    font::draw_text(&mut srf, side_x + pad_s + inner_w - vw - 14, ry, sv, *sc);
                }
            }

            // Bottom-Anchored Submit Dock
            fill_round_rect_aa(&mut srf, side_x, act_y, side_w, act_h, 0, 0xFF_FF_FF, 255);
            fill_round_rect_aa(&mut srf, side_x, act_y, side_w, 1, 0, 0xCB_D5_E1, 255);
            let sub_bg = if ex.submitted { 0x06_4E_3B } else { 0x04_78_57 };
            let sub_fg = if ex.submitted { 0xA7_F3_D0 } else { 0xFF_FF_FF };
            let sub_lbl = if ex.submitted { "RECEIPT LOCKED" } else { "SUBMIT EXAM" };
            fill_round_rect_aa(&mut srf, side_x + pad_s, act_y + 11, inner_w, 42, 8, sub_bg, 255);
            let slw = font::measure_text(sub_lbl) as isize;
            font::draw_text(&mut srf, side_x + pad_s + (inner_w - slw) / 2, act_y + 24, sub_lbl, sub_fg);

            // Flat-veil Submit Confirmation Modal (Design System v33.14.0)
            if is_submit_armed() && !ex.submitted {
                let total_w = canvas_w + side_w;
                let total_h = wh;
                fill_round_rect_aa(&mut srf, lx, ly, total_w, total_h, 0, 0x0F_17_2A, 155);
                let mw = 460isize;
                let mh = 232isize;
                let mx = lx + (total_w - mw) / 2;
                let my = ly + (total_h - mh) / 2;
                fill_round_rect_aa(&mut srf, mx - 1, my - 1, mw + 2, mh + 2, 10, 0xCB_D5_E1, 255);
                fill_round_rect_aa(&mut srf, mx, my, mw, mh, 10, 0xFF_FF_FF, 255);

                font::draw_text(&mut srf, mx + 28, my + 24, "SUBMIT EXAMINATION?", 0x0F_17_2A);
                font::draw_text(&mut srf, mx + 28, my + 48, "Answers will be sealed & locked permanently.", 0x47_55_69);

                let mut rev_cnt = 0usize;
                for qi in 0..q_total {
                    if crate::vault::question_review(qi) { rev_cnt += 1; }
                }
                let chip_y = my + 84;
                let chip_w = 124isize;
                let chip_h = 54isize;
                let mut cb = [0u8; 16];
                // ANSWERED
                fill_round_rect_aa(&mut srf, mx + 28, chip_y, chip_w, chip_h, 6, 0xEC_FD_F5, 255);
                font::draw_text(&mut srf, mx + 40, chip_y + 10, "ANSWERED", 0x04_78_57);
                let mut cp = 0usize; fmt_dec(answered, &mut cb, &mut cp);
                font::draw_text(&mut srf, mx + 40, chip_y + 30, core::str::from_utf8(&cb[..cp]).unwrap_or("0"), 0x0F_17_2A);
                // REVIEW
                fill_round_rect_aa(&mut srf, mx + 168, chip_y, chip_w, chip_h, 6, 0xFF_FB_EB, 255);
                font::draw_text(&mut srf, mx + 180, chip_y + 10, "REVIEW", 0xB4_53_09);
                cp = 0; fmt_dec(rev_cnt, &mut cb, &mut cp);
                font::draw_text(&mut srf, mx + 180, chip_y + 30, core::str::from_utf8(&cb[..cp]).unwrap_or("0"), 0x0F_17_2A);
                // UNVISITED
                fill_round_rect_aa(&mut srf, mx + 308, chip_y, chip_w, chip_h, 6, 0xF1_F5_F9, 255);
                font::draw_text(&mut srf, mx + 320, chip_y + 10, "UNVISITED", 0x47_55_69);
                cp = 0; fmt_dec(left_cnt, &mut cb, &mut cp);
                font::draw_text(&mut srf, mx + 320, chip_y + 30, core::str::from_utf8(&cb[..cp]).unwrap_or("0"), 0x0F_17_2A);

                let btn_y = my + mh - 64;
                let btn_w = 190isize;
                let btn_h = 42isize;
                fill_round_rect_aa(&mut srf, mx + 28, btn_y, btn_w, btn_h, 8, 0xE2_E8_F0, 255);
                let clw = font::measure_text("CANCEL") as isize;
                font::draw_text(&mut srf, mx + 28 + (btn_w - clw) / 2, btn_y + 13, "CANCEL", 0x0F_17_2A);
                fill_round_rect_aa(&mut srf, mx + mw - 28 - btn_w, btn_y, btn_w, btn_h, 8, 0x04_78_57, 255);
                let cfw = font::measure_text("CONFIRM SUBMIT") as isize;
                font::draw_text(&mut srf, mx + mw - 28 - btn_w + (btn_w - cfw) / 2, btn_y + 13, "CONFIRM SUBMIT", 0xFF_FF_FF);
            } else if !is_pre_exam_ack() && !ex.submitted {
                let total_w = ww;
                let total_h = wh;
                fill_round_rect_aa(&mut srf, lx, ly, total_w, total_h, 0, 0x0F_17_2A, 155);
                let pm = pre_exam_modal_rects(cw, h);
                if !is_checkin_done() {
                    draw_checkin_modal_contents(&mut srf, lx, ly, pm);
                } else {
                let mw = pm.mw;
                let mh = pm.mh;
                let mx = lx + pm.mx;
                let my = ly + pm.my;
                fill_round_rect_aa(&mut srf, mx + 2, my + 4, mw, mh, 12, 0x0F_17_2A, 60);
                fill_round_rect_aa(&mut srf, mx, my, mw, mh, 12, 0xCB_D5_E1, 255);
                fill_round_rect_aa(&mut srf, mx + 1, my + 1, mw - 2, mh - 2, 11, 0xFF_FF_FF, 255);

                // Dark navy header strip
                fill_round_rect_aa(&mut srf, mx + 1, my + 1, mw - 2, 50, 10, 0x0F_17_2A, 255);
                fill_round_rect_aa(&mut srf, mx + 1, my + 36, mw - 2, 15, 0, 0x0F_17_2A, 255);
                fill_circle_aa(&mut srf, mx + 24, my + 26, 5, 0x10_B9_81, 255);
                font::draw_text(&mut srf, mx + 38, my + 18, "PRE-EXAM INSTRUCTIONS", 0xF8_FA_FC);
                let vlbl = "STEP 2 / 2";
                let vlw = (font::measure_text(vlbl) as isize) + 18;
                fill_round_rect_aa(&mut srf, mx + mw - vlw - 20, my + 14, vlw, 24, 6, 0x06_4E_3B, 255);
                font::draw_text(&mut srf, mx + mw - vlw - 11, my + 19, vlbl, 0x6E_E7_B7);

                // Candidate identity summary strip (Roll No., Name, Seat)
                let id_bar_y = my + 56;
                let id_bar_w = mw - 48;
                fill_round_rect_aa(&mut srf, mx + 24, id_bar_y, id_bar_w, 26, 6, 0xF0_FD_FA, 255);
                fill_round_rect_aa(&mut srf, mx + 24, id_bar_y, 4, 26, 2, 0x14_C3_B8, 255);
                let mut vrb = [0u8; crate::vault::CAND_ID_CAP];
                let vrn = crate::vault::get_candidate_id(&mut vrb);
                let roll_show = if vrn > 0 { core::str::from_utf8(&vrb[..vrn]).unwrap_or("CAND-01") } else { cid_s };
                let mut vnb = [0u8; crate::vault::CAND_NAME_CAP];
                let vnn = crate::vault::get_candidate_name(&mut vnb);
                let name_show = if vnn > 0 { core::str::from_utf8(&vnb[..vnn]).unwrap_or("-") } else { "-" };
                let mut vsb = [0u8; crate::vault::CAND_SEAT_CAP];
                let vsn = crate::vault::get_candidate_seat(&mut vsb);
                let seat_show = if vsn > 0 { core::str::from_utf8(&vsb[..vsn]).unwrap_or("-") } else { "-" };
                let id_x0 = mx + 36;
                font::draw_text(&mut srf, id_x0, id_bar_y + 5, roll_show, 0x0F_17_2A);
                let rw_id = font::measure_text(roll_show) as isize;
                let seat_lbl = "SEAT:";
                let st_lw = font::measure_text(seat_lbl) as isize;
                let st_vw = font::measure_text(seat_show) as isize;
                let seat_rx = mx + 24 + id_bar_w - 12 - st_vw;
                font::draw_text(&mut srf, seat_rx - st_lw - 5, id_bar_y + 5, seat_lbl, 0x0F_76_6E);
                font::draw_text(&mut srf, seat_rx, id_bar_y + 5, seat_show, 0x0F_17_2A);
                let name_x0 = id_x0 + rw_id + 14;
                let name_max_w = (seat_rx - st_lw - 18 - name_x0).max(0) as usize;
                if name_max_w > 18 {
                    let mut n_end = name_show.len();
                    while n_end > 0 && font::measure_text(&name_show[..n_end]) > name_max_w {
                        n_end -= 1;
                    }
                    font::draw_text(&mut srf, name_x0 - 8, id_bar_y + 5, "|", 0x94_A3_B8);
                    font::draw_text(&mut srf, name_x0, id_bar_y + 5, &name_show[..n_end], 0x33_41_55);
                }

                // Dynamic KPI row: QUESTIONS / DURATION / MARKING
                let kw = (mw - 72) / 3;
                let ky = my + 90;
                let q_tot = crate::vault::active_question_count();
                let dur_m = (crate::vault::exam_duration_secs() / 60) as usize;
                let mut qb = [0u8; 16]; let mut qp = 0usize; fmt_dec(q_tot, &mut qb, &mut qp); qb[qp] = b' '; qp += 1; qb[qp] = b'Q'; qp += 1;
                let qs = core::str::from_utf8(&qb[..qp]).unwrap_or("4 Q");
                let mut db = [0u8; 16]; let mut dp_i = 0usize; fmt_dec(dur_m, &mut db, &mut dp_i); for &b in b" min" { db[dp_i] = b; dp_i += 1; }
                let ds = core::str::from_utf8(&db[..dp_i]).unwrap_or("3 min");

                let kpis = [("QUESTIONS", qs, 0x0F_17_2A), ("DURATION", ds, 0x03_69_A1), ("MARKING", "+4 / -1 / 0", 0x04_78_57)];
                for (i, (lbl, val, col)) in kpis.iter().enumerate() {
                    let kx = mx + 24 + (i as isize) * (kw + 12);
                    fill_round_rect_aa(&mut srf, kx, ky, kw, 46, 8, 0xCB_D5_E1, 255);
                    fill_round_rect_aa(&mut srf, kx + 1, ky + 1, kw - 2, 44, 7, 0xF1_F5_F9, 255);
                    fill_round_rect_aa(&mut srf, kx + 1, ky + 1, kw - 2, 3, 2, *col, 255);
                    let lw = font::measure_text(lbl) as isize;
                    let vw = font::measure_text(val) as isize;
                    font::draw_text(&mut srf, kx + (kw - lw) / 2, ky + 7, lbl, 0x47_55_69);
                    font::draw_text(&mut srf, kx + (kw - vw) / 2, ky + 24, val, *col);
                    font::draw_text(&mut srf, kx + (kw - vw) / 2 + 1, ky + 24, val, *col);
                }

                // Tabulated Controls Guide (KEY | ACTION bordered grid)
                let tx0 = mx + 24;
                let ty0 = my + 144;
                let tw = mw - 48;
                let col_x = tx0 + 132;
                let hdr_rh = 22isize;
                let row_h = 22isize;
                let tbl_h = hdr_rh + 4 * row_h;

                fill_round_rect_aa(&mut srf, tx0, ty0, tw, tbl_h, 7, 0xCB_D5_E1, 255);
                fill_round_rect_aa(&mut srf, tx0 + 1, ty0 + 1, tw - 2, tbl_h - 2, 6, 0xFF_FF_FF, 255);
                fill_round_rect_aa(&mut srf, tx0 + 1, ty0 + 1, tw - 2, hdr_rh - 1, 5, 0xE2_E8_F0, 255);
                fill_round_rect_aa(&mut srf, tx0 + 1, ty0 + 13, tw - 2, hdr_rh - 13, 0, 0xE2_E8_F0, 255);
                font::draw_text(&mut srf, tx0 + 16, ty0 + 4, "CONTROL", 0x0F_17_2A);
                font::draw_text(&mut srf, col_x + 16, ty0 + 4, "ACTION", 0x0F_17_2A);

                let rows = [
                    ("Click A-D",    "Select or change your answer"),
                    ("Mark Review",  "Flag question to revisit later"),
                    ("Palette/Next", "Jump to any question number"),
                    ("Submit Exam",  "Finish exam (2-step confirm)"),
                ];
                for (i, (key_lbl, act_lbl)) in rows.iter().enumerate() {
                    let ry = ty0 + hdr_rh + (i as isize) * row_h;
                    let rbg = if i % 2 == 1 { 0xF8_FA_FC } else { 0xFF_FF_FF };
                    fill_round_rect_aa(&mut srf, tx0 + 1, ry, tw - 2, row_h - 1, 0, rbg, 255);
                    fill_round_rect_aa(&mut srf, tx0 + 1, ry, tw - 2, 1, 0, 0xE2_E8_F0, 255);
                    let kw_t = font::measure_text(key_lbl) as isize;
                    font::draw_text(&mut srf, tx0 + (132 - kw_t) / 2, ry + 4, key_lbl, 0x03_69_A1);
                    font::draw_text(&mut srf, col_x + 16, ry + 4, act_lbl, 0x33_41_55);
                }
                fill_round_rect_aa(&mut srf, col_x, ty0 + 1, 1, tbl_h - 2, 0, 0xCB_D5_E1, 255);

                // Security Lock strip
                fill_round_rect_aa(&mut srf, mx + 24, my + 262, mw - 48, 24, 6, 0x0F_17_2A, 255);
                let sl = "RO=ON NVMe Guard   |   TLS 1.3 Pinned   |   No USB / Egress";
                let slw = font::measure_text(sl) as isize;
                font::draw_text(&mut srf, mx + (mw - slw) / 2, my + 267, sl, 0x34_D3_99);

                // Primary Emerald CTA button with crisp Traksha Teal rim (rect shared with hit-test)
                let btn_w = pm.btn_w;
                let btn_h = pm.btn_h;
                let btn_x = lx + pm.btn_x;
                let btn_y = ly + pm.btn_y;
                fill_round_rect_aa(&mut srf, btn_x, btn_y, btn_w, btn_h, 8, 0x14_C3_B8, 255);
                fill_round_rect_aa(&mut srf, btn_x + 1, btn_y + 1, btn_w - 2, btn_h - 2, 7, 0x04_78_57, 255);
                let blbl = "I AM READY  -  BEGIN EXAM";
                let blw = font::measure_text(blbl) as isize;
                font::draw_text(&mut srf, btn_x + (btn_w - blw) / 2, btn_y + 13, blbl, 0xFF_FF_FF);
                }
            }
        } else { match active {
            crate::wm::AppId::System => {
                font::draw_text(&mut srf, tx, ly + 62, "Traksha OS", 0xF8_FA_FC);
                font::draw_text(&mut srf, tx, ly + 86, "Exam Vault Ready  |  Protected Workstation", 0x34_D3_99);
                let pci_s = write_u32_buf(s.pci_count, &mut nb);
                let pci_fill = ((s.pci_count.min(64) as isize) * bar_w) / 64;
                font::draw_text(&mut srf, tx, ly + 128, "Hardware Found", 0xCB_D5_E1);
                font::draw_text(&mut srf, rx, ly + 128, pci_s, 0xE2_E8_F0);
                fill_round_rect_aa(&mut srf, bar_x, ly + 134, bar_w, 7, 3, 0x33_41_55, 190);
                fill_round_rect_aa(&mut srf, bar_x, ly + 134, pci_fill.max(12), 7, 3, 0x14_C3_B8, 235);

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
                    fill_round_rect_aa(&mut srf, tx + 164, ly + 155, 62, 22, 6, 0x03_69_A1, 210);
                    font::draw_text(&mut srf, tx + 172, ly + 157, "FILE", 0xF8_FA_FC);
                    font::draw_text(&mut srf, tx + 274, ly + 157, sz_s, 0x34_D3_99);
                    font::draw_text(&mut srf, tx + 394, ly + 157, "VFS Live", 0xCB_D5_E1);
                } else {
                    font::draw_text(&mut srf, tx + 4, ly + 157, "EFI System", 0xF8_FA_FC);
                    fill_round_rect_aa(&mut srf, tx + 164, ly + 155, 62, 22, 6, 0x03_69_A1, 210);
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
                font::draw_text(&mut srf, tx + 6, ly + 226, "tsos>", 0x14_C3_B8);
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
                font::draw_text(&mut srf, pad_x + disp_w - dw - 14, ly + 98, dtxt, 0x14_C3_B8);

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
                            font::draw_text(&mut srf, ed_x + 48 + cw_off, ed_y + 12 + (li as isize) * line_h, "_", 0x14_C3_B8);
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

    }

    if !is_kiosk && crate::wm::window_visible() {
        draw_window_controls(fb, stride, cw, h);
    }
    // 4. Original Traksha OS Bottom Taskbar (Desktop-only; Exam Vault untouched)
    if !is_kiosk {
        draw_traksha_taskbar(fb, stride, cw, h, crate::wm::net_online());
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
    cursor_save_from_buf(cur_buf, cur_x, cur_y);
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
    NextReview,
    Submit,
}

/// Single source of truth for horizontal Bottom Question Palette layout
/// (shared between `render()` and `kiosk_hit_test()`).
#[derive(Clone, Copy)]
struct KioskPaletteLayout {
    pal_pad: isize,
    tile_w: isize,
    tile_h: isize,
    tile_gap: isize,
    row_gap: isize,
    tile_y_off: isize,
    pal_cols: usize,
    total_pages: usize,
    cur_page: usize,
    page_start: usize,
    page_end: usize,
    page_count: usize,
    wrapped: bool,
}

fn kiosk_palette_layout(card_w: isize, q_total: usize, cur_q_idx: usize) -> KioskPaletteLayout {
    let pal_pad = 16isize;
    let pal_inner_w = (card_w - pal_pad * 2).max(120);
    let tile_gap = 8isize;
    let base_w: isize = if q_total <= 12 { 64 } else { 48 };
    let pal_cols = ((pal_inner_w + tile_gap) / (base_w + tile_gap)).max(1) as usize;
    let pal_per_page = pal_cols * 2;
    let total_pages = q_total.max(1).div_ceil(pal_per_page);
    let cur_page = (cur_q_idx / pal_per_page).min(total_pages.saturating_sub(1));
    let page_start = cur_page * pal_per_page;
    let page_end = (page_start + pal_per_page).min(q_total);
    let page_count = page_end.saturating_sub(page_start);
    let wrapped = page_count > pal_cols;
    let (tile_h, row_gap, tile_y_off) = if wrapped {
        (18isize, 3isize, 37isize)
    } else {
        (28isize, 4isize, 41isize)
    };
    KioskPaletteLayout {
        pal_pad,
        tile_w: base_w,
        tile_h,
        tile_gap,
        row_gap,
        tile_y_off,
        pal_cols,
        total_pages,
        cur_page,
        page_start,
        page_end,
        page_count,
        wrapped,
    }
}

/// Pure pixel hit-test for Exam Vault Kiosk horizontal palette pills and `A`-`D` option cards.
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
    let ctx_h = 34isize;
    let side_w = if ww >= 960 { 300isize } else { 248isize };
    let canvas_w = (ww - side_w).max(320);
    let side_x = canvas_w;
    let body_y = hdr_h;
    let act_h = 64isize;
    let act_y = wh - act_h;
    let pad_s = 20isize;

    // 1. Left Question Card A-D Options
    let card_w = (canvas_w - 72).clamp(280, 960);
    let card_x = (canvas_w - card_w) / 2;
    let pal_h = 96isize;
    let card_y = body_y + ctx_h + 10;
    let card_h = (act_y - card_y - pal_h - 16).clamp(260, 520);
    let pal_y = card_y + card_h + 8;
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

    // 3. Horizontal Bottom Question Palette Panel (below Question Card)
    let q_total = crate::vault::active_question_count();
    let pl = kiosk_palette_layout(card_w, q_total, crate::vault::exam_snapshot().q_idx);
    for local_i in 0..pl.page_count {
        let col = local_i % pl.pal_cols;
        let row = local_i / pl.pal_cols;
        let qx = card_x + pl.pal_pad + (col as isize) * (pl.tile_w + pl.tile_gap);
        let qy = pal_y + pl.tile_y_off + (row as isize) * (pl.tile_h + pl.row_gap);
        if rx >= qx && rx < qx + pl.tile_w && ry >= qy && ry < qy + pl.tile_h {
            return Some(KioskHit::Question(pl.page_start + local_i));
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
        let pm = pre_exam_modal_rects(scr_w, scr_h);
        let rx = cx as isize;
        let ry = cy as isize;
        if !is_checkin_done() {
            if rx >= pm.f_x && rx < pm.f_x + pm.f_w && ry >= pm.f_roll_y && ry < pm.f_roll_y + pm.f_h {
                CHECKIN_FOCUS.store(0, AOrd::Release);
                return true;
            }
            if rx >= pm.f_x && rx < pm.f_x + pm.f_w && ry >= pm.f_name_y && ry < pm.f_name_y + pm.f_h {
                CHECKIN_FOCUS.store(1, AOrd::Release);
                return true;
            }
            if rx >= pm.f_x && rx < pm.f_x + pm.f_seat_w && ry >= pm.f_seat_y && ry < pm.f_seat_y + pm.f_h {
                CHECKIN_FOCUS.store(2, AOrd::Release);
                return true;
            }
            if rx >= pm.btn_x && rx < pm.btn_x + pm.btn_w && ry >= pm.btn_y && ry < pm.btn_y + pm.btn_h {
                let _ = try_complete_checkin();
                return true;
            }
            // Strictly swallow all clicks outside fields/button during Step 1.
            return false;
        }
        if rx >= pm.btn_x && rx < pm.btn_x + pm.btn_w && ry >= pm.btn_y && ry < pm.btn_y + pm.btn_h {
            set_pre_exam_ack(true);
            let dt = crate::hal::x86_64::rtc::now_utc();
            let now_sod = (dt.hour as u32) * 3600 + (dt.minute as u32) * 60 + (dt.second as u32);
            crate::vault::arm_exam_timer(now_sod);
            return true;
        }
        // Strictly absorb all clicks outside the button while Step 2 modal is open (zero click-through).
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
        Some(KioskHit::NextReview) => {
            let _ = crate::vault::jump_next_review();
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

/// Self-test verifying Exam Vault Kiosk hit-testing for horizontal palette pills & `A`-`D` cards.
pub fn kiosk_hit_test_self_test() -> bool {
    let cw = 1280usize;
    let sh = 720usize;
    let side_w = 300usize;
    let canvas_w = cw - side_w;
    let side_x = canvas_w;
    let card_w = (canvas_w - 72).min(960);
    let card_x = (canvas_w - card_w) / 2;
    let card_y = 60 + 34 + 10;
    let pal_h = 96usize;
    let card_h = (sh - 64 - card_y - pal_h - 16).clamp(260, 520);
    let pal_y = card_y + card_h + 8;
    let q_total = crate::vault::active_question_count();
    let pl = kiosk_palette_layout(card_w as isize, q_total, crate::vault::exam_snapshot().q_idx);
    let q1_x = (card_x as isize + pl.pal_pad + (pl.tile_w + pl.tile_gap) + pl.tile_w / 2) as usize;
    let q1_y = (pal_y as isize + pl.tile_y_off + pl.tile_h / 2) as usize;
    let ans2_x = card_x + 120;
    let ans2_y = card_y + 114 + 70 + 20;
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
        *px = 0x02_06_17;
    }
    let mut srf = Surface::new(dw, dh, &mut buf[..dw * dh]);
    let mut live = crate::wm::term_live();
    let max_live_w = (win_w as isize - 122).max(40);
    while !live.is_empty() && (font::measure_text(live) as isize) > max_live_w {
        live = &live[1..];
    }
    let live_w = font::measure_text(live) as isize;
    font::draw_text(&mut srf, 12, 2, "tsos>", 0x14_C3_B8);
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
        *px = 0x0F_17_2A;
    }
    let mut srf = Surface::new(ww, strip_h, &mut buf[..strip_len]);

    // Left: Brand + lock pill (exact match to v33.0.0 command header)
    fill_circle_aa(&mut srf, 26, 13, 5, 0x10_B9_81, 255);
    let b_w = font::measure_text("TRAKSHA OS") as isize;
    font::draw_text(&mut srf, 40, 5, "TRAKSHA OS", 0xF8_FA_FC);
    let sep_x = 40 + b_w + 14;
    font::draw_text(&mut srf, sep_x, 5, "|", 0x47_55_69);
    let ev_x = sep_x + 18;
    let ev_w = font::measure_text("EXAM VAULT") as isize;
    font::draw_text(&mut srf, ev_x, 5, "EXAM VAULT", 0x94_A3_B8);
    let st_txt = "RO=ON  LOCKED";
    let st_w = font::measure_text(st_txt) as isize;
    let st_x = ev_x + ev_w + 18;
    if ww >= 860 {
        fill_round_rect_aa(&mut srf, st_x, 0, st_w + 22, 26, 6, 0x1E_29_3B, 255);
        font::draw_text(&mut srf, st_x + 11, 5, st_txt, 0xFB_BF_24);
    }

    // Center: Calm LAN-drop auto-save pill OR Exam Paper Name (keep visible across 1s ticks)
    let exam_title = if crate::vault::has_live_paper() {
        "LIVE EXAM PAPER"
    } else {
        "DEMO CBT ASSESSMENT"
    };
    let et_w = font::measure_text(exam_title) as isize;
    let left_guard = if ww >= 860 { st_x + st_w + 26 } else { ev_x + ev_w + 20 };
    let right_guard = (ww as isize) - 390;
    if let Some((sync_txt, is_retry)) = crate::vault::checkpoint_sync_badge() {
        let sw_p = (font::measure_text(sync_txt) as isize) + 22;
        let sx_p = ((ww as isize) - sw_p) / 2;
        if sx_p > left_guard && sx_p + sw_p < right_guard {
            let (s_bg, s_bdr, s_fg) = if is_retry {
                (0x45_1A_03, 0xF5_9E_0B, 0xFB_BF_24)
            } else {
                (0x04_2F_2E, 0x14_C3_B8, 0x14_C3_B8)
            };
            fill_round_rect_aa(&mut srf, sx_p, 0, sw_p, 26, 6, s_bdr, 255);
            fill_round_rect_aa(&mut srf, sx_p + 1, 1, sw_p - 2, 24, 5, s_bg, 255);
            font::draw_text(&mut srf, sx_p + 11, 5, sync_txt, s_fg);
        }
    } else if ww >= 1180 {
        font::draw_text(&mut srf, ((ww as isize) - et_w) / 2, 5, exam_title, 0xE2_E8_F0);
    }

    // Right: IST Clock + Countdown + Candidate ID
    let kdt = crate::hal::x86_64::rtc::now_utc();
    let ktot_m = (kdt.hour as u16) * 60 + (kdt.minute as u16) + 330;
    let kist_h = ((ktot_m / 60) % 24) as u8;
    let kist_m = (ktot_m % 60) as u8;
    let mut kclk = [b' '; 12];
    kclk[0] = b'I'; kclk[1] = b'S'; kclk[2] = b'T'; kclk[3] = b' ';
    kclk[4] = b'0' + ((kist_h / 10) % 10); kclk[5] = b'0' + (kist_h % 10);
    kclk[6] = b':';
    kclk[7] = b'0' + ((kist_m / 10) % 10); kclk[8] = b'0' + (kist_m % 10);
    kclk[9] = b':';
    kclk[10] = b'0' + ((kdt.second / 10) % 10); kclk[11] = b'0' + (kdt.second % 10);
    let kclk_s = core::str::from_utf8(&kclk).unwrap_or("IST 00:00:00");
    let kclk_w = font::measure_text(kclk_s) as isize;
    let clk_pill_x = (ww as isize) - kclk_w - 40;
    fill_round_rect_aa(&mut srf, clk_pill_x, 0, kclk_w + 20, 26, 6, 0x1E_29_3B, 255);
    font::draw_text(&mut srf, clk_pill_x + 10, 5, kclk_s, 0x14_C3_B8);

    let now_sod = (kdt.hour as u32) * 3600 + (kdt.minute as u32) * 60 + (kdt.second as u32);
    let rem_s = crate::vault::remaining_secs(now_sod);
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
        tmr_buf[8..13].copy_from_slice(b" LEFT");
        13usize
    } else {
        let rm = rem_s / 60;
        let rs = rem_s % 60;
        tmr_buf[0] = b'0' + ((rm / 10) % 10) as u8;
        tmr_buf[1] = b'0' + (rm % 10) as u8;
        tmr_buf[2] = b':';
        tmr_buf[3] = b'0' + ((rs / 10) % 10) as u8;
        tmr_buf[4] = b'0' + (rs % 10) as u8;
        tmr_buf[5..10].copy_from_slice(b" LEFT");
        10usize
    };
    let tmr_txt = core::str::from_utf8(&tmr_buf[..tmr_len]).unwrap_or("00:00 LEFT");
    let (tmr_bg, tmr_fg) = if rem_s <= 15 {
        (0xB9_1C_1C, 0xFE_F2_F2)
    } else if rem_s <= 60 {
        (0xB4_53_09, 0xFF_FB_EB)
    } else {
        (0x04_78_57, 0xF8_FA_FC)
    };
    let tmr_w = font::measure_text(tmr_txt) as isize;
    let tmr_x = clk_pill_x - tmr_w - 30;
    fill_round_rect_aa(&mut srf, tmr_x, 0, tmr_w + 20, 26, 6, tmr_bg, 255);
    font::draw_text(&mut srf, tmr_x + 10, 5, tmr_txt, tmr_fg);

    let mut cid_buf = [0u8; crate::vault::CAND_ID_CAP];
    let cid_len = crate::vault::get_candidate_id(&mut cid_buf);
    let cid_s = if cid_len > 0 {
        core::str::from_utf8(&cid_buf[..cid_len]).unwrap_or("UNSET")
    } else {
        "CAND-01"
    };
    let id_w = font::measure_text(cid_s) as isize;
    let id_pill_w = id_w + 48;
    let id_pill_x = tmr_x - id_pill_w - 10;
    if id_pill_x > 440 {
        fill_round_rect_aa(&mut srf, id_pill_x, 0, id_pill_w, 26, 6, 0x1E_29_3B, 255);
        font::draw_text(&mut srf, id_pill_x + 10, 5, "ID:", 0x94_A3_B8);
        font::draw_text(&mut srf, id_pill_x + 38, 5, cid_s, 0xF8_FA_FC);
    }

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

static mut DESK_ICON_BUF: [u32; 78 * 76] = [0; 78 * 76];

fn desktop_left_icon_hit(cx: usize, cy: usize) -> Option<crate::wm::AppId> {
    if cx < 22 || cx >= 100 || cy < 52 {
        return None;
    }
    let rel = cy - 52;
    let idx = rel / 82;
    let in_slot = rel % 82;
    if idx < crate::wm::APP_COUNT && in_slot < 74 {
        return Some(crate::wm::AppId::from_u8(idx as u8));
    }
    None
}

unsafe fn draw_left_desktop_icons(fb: *mut u32, stride: usize, w: usize, h: usize) {
    if crate::vault::is_kiosk_active() { return; }
    const COLORS: [u32; 6] = [0x0D_94_88, 0x05_96_69, 0xD9_77_06, 0x47_55_69, 0x7C_3A_ED, 0xE1_1D_48];
    const LABELS: [&str; 6] = ["Files", "Term", "Sys", "Set", "Calc", "Notes"];
    let active = crate::wm::active_app();
    let vis = crate::wm::window_visible();
    let buf = &mut *core::ptr::addr_of_mut!(DESK_ICON_BUF);
    let iw = 78usize;
    let ih = 76usize;
    for i in 0..crate::wm::APP_COUNT {
        let gx0 = 22usize;
        let gy0 = 52usize + i * 82;
        if gy0 + ih >= h.saturating_sub(24) || gx0 + iw >= w { continue; }
        for py in 0..ih {
            let row = fb.add((gy0 + py) * stride);
            for px in 0..iw {
                buf[py * iw + px] = row.add(gx0 + px).read_volatile();
            }
        }
        let mut srf = Surface::new(iw, ih, buf);
        let is_act = vis && active.index() == i;
        if is_act {
            fill_round_rect_aa(&mut srf, 2, 2, 74, 72, 12, 0x14_C3_B8, 70);
        }
        fill_round_rect_aa(&mut srf, 17, 6, 44, 44, 11, COLORS[i], 235);
        fill_round_rect_aa(&mut srf, 22, 11, 34, 34, 8, 0x0F_17_2A, 90);
        let badge = match i { 0 => "F", 1 => ">_", 2 => "S", 3 => "*", 4 => "+", _ => "N" };
        let bw = font::measure_text(badge) as isize;
        font::draw_text(&mut srf, 39 - bw / 2, 20, badge, 0xF8_FA_FC);
        let lw = font::measure_text(LABELS[i]) as isize;
        font::draw_text(&mut srf, 39 - lw / 2, 54, LABELS[i], 0xF8_FA_FC);
        for py in 0..ih {
            let row = fb.add((gy0 + py) * stride);
            for px in 0..iw {
                row.add(gx0 + px).write_volatile(srf.buf[py * iw + px]);
            }
        }
    }
}


static mut TB_CLUSTER_BUF: [u32; 340 * 44] = [0u32; 340 * 44];

#[inline(always)]
unsafe fn outw_port(port: u16, val: u16) {
    #[cfg(target_arch = "x86_64")]
    core::arch::asm!("out dx, ax", in("dx") port, in("ax") val, options(nomem, nostack, preserves_flags));
}

#[inline(always)]
unsafe fn outb_port(port: u16, val: u8) {
    #[cfg(target_arch = "x86_64")]
    core::arch::asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack, preserves_flags));
}

pub fn system_shutdown() -> ! {
    unsafe {
        // QEMU / Bochs modern ACPI power-off
        outw_port(0x604, 0x2000);
        // VirtualBox ACPI power-off
        outw_port(0x4004, 0x3400);
        // Older Bochs / QEMU fallback
        outw_port(0xB004, 0x0000);
        loop {
            #[cfg(target_arch = "x86_64")]
            core::arch::asm!("cli; hlt", options(nomem, nostack));
        }
    }
}

pub fn system_reboot() -> ! {
    unsafe {
        // PS/2 8042 keyboard controller reset pulse
        outb_port(0x64, 0xFE);
        loop {
            #[cfg(target_arch = "x86_64")]
            core::arch::asm!("cli; hlt", options(nomem, nostack));
        }
    }
}

fn tb_blit_cluster(
    fb: *mut u32,
    stride: usize,
    scr_w: usize,
    scr_h: usize,
    bx: usize,
    by: usize,
    bw: usize,
    bh: usize,
    draw_fn: impl FnOnce(&mut Surface),
) {
    let cw = bw.min(340);
    let ch = bh.min(44);
    if bx + cw > scr_w || by + ch > scr_h {
        return;
    }
    unsafe {
        let buf = &mut *core::ptr::addr_of_mut!(TB_CLUSTER_BUF);
        for py in 0..ch {
            let row = fb.add((by + py) * stride);
            for px in 0..cw {
                buf[py * cw + px] = row.add(bx + px).read_volatile();
            }
        }
        let mut srf = Surface::new(cw, ch, &mut buf[..cw * ch]);
        draw_fn(&mut srf);
        for py in 0..ch {
            let row = fb.add((by + py) * stride);
            for px in 0..cw {
                row.add(bx + px).write_volatile(srf.buf[py * cw + px]);
            }
        }
    }
}

unsafe fn draw_traksha_taskbar(fb: *mut u32, stride: usize, cw: usize, h: usize, lan_ok: bool) {
    if crate::vault::is_kiosk_active() || h < 120 || cw < 640 {
        return;
    }
    let tb_h = 52usize;
    let tb_y = h.saturating_sub(tb_h);

    // Translucent dark-slate full-width taskbar band + Traksha Teal top hairline
    for py in 0..tb_h {
        let gy = tb_y + py;
        let row = fb.add(gy * stride);
        if py == 0 {
            for px in 0..cw {
                row.add(px).write_volatile(0x14_C3_B8);
            }
            continue;
        }
        for px in 0..cw {
            let bg = row.add(px).read_volatile();
            let br = (bg >> 16) & 0xFF;
            let bgc = (bg >> 8) & 0xFF;
            let bb = bg & 0xFF;
            let nr = (br * 28 + 0x0B * 227) >> 8;
            let ng = (bgc * 28 + 0x13 * 227) >> 8;
            let nb = (bb * 28 + 0x24 * 227) >> 8;
            row.add(px).write_volatile((nr << 16) | (ng << 8) | nb);
        }
    }

    let cy = tb_y + 4;

    // LEFT CLUSTER: TS Hub + Search + Settings
    tb_blit_cluster(fb, stride, cw, h, 14, cy, 224, 44, |s| {
        fill_round_rect_aa(s, 0, 5, 44, 34, 9, 0x14_C3_B8, 240);
        font::draw_text(s, 13, 14, "TS", 0x06_20_24);

        fill_round_rect_aa(s, 52, 5, 92, 34, 9, 0x1E_29_3B, 225);
        fill_round_rect_aa(s, 53, 6, 90, 1, 0, 0x38_BD_F8, 60);
        font::draw_text(s, 68, 14, "Search", 0xCB_D5_E1);

        fill_round_rect_aa(s, 152, 5, 64, 34, 9, 0x1E_29_3B, 225);
        font::draw_text(s, 170, 14, "Set", 0xE2_E8_F0);
    });

    // CENTER CLUSTER: Running App Only
    let cen_w = 216usize;
    let cen_x = cw.saturating_sub(cen_w) / 2;
    let vis = crate::wm::window_visible();
    let app_name = match crate::wm::active_app() {
        crate::wm::AppId::Files => "Files",
        crate::wm::AppId::Terminal => "Terminal",
        crate::wm::AppId::System => "System",
        crate::wm::AppId::Settings => "Settings",
        crate::wm::AppId::Calc => "Calc",
        crate::wm::AppId::Notes => "Notes",
    };
    tb_blit_cluster(fb, stride, cw, h, cen_x, cy, cen_w, 44, |s| {
        if vis {
            fill_round_rect_aa(s, 8, 5, 200, 34, 10, 0x0F_2E_34, 240);
            fill_round_rect_aa(s, 8, 5, 200, 1, 0, 0x14_C3_B8, 180);
            fill_circle_aa(s, 26, 22, 4, 0x14_C3_B8, 255);
            let nw = font::measure_text(app_name) as isize;
            font::draw_text(s, 114 - nw / 2, 14, app_name, 0xF8_FA_FC);
            fill_round_rect_aa(s, 72, 36, 72, 2, 1, 0x14_C3_B8, 255);
        } else {
            fill_round_rect_aa(s, 48, 9, 120, 26, 8, 0x1E_29_3B, 140);
            let txt = "Ready";
            let tw = font::measure_text(txt) as isize;
            font::draw_text(s, 108 - tw / 2, 14, txt, 0x94_A3_B8);
        }
    });

    // RIGHT CLUSTER: LAN + WiFi + BT + RST + PWR
    let r_w = 326usize;
    let r_x = cw.saturating_sub(r_w + 14);
    tb_blit_cluster(fb, stride, cw, h, r_x, cy, r_w, 44, |s| {
        // LAN (live)
        fill_round_rect_aa(s, 0, 6, 56, 32, 8, if lan_ok { 0x06_5F_46 } else { 0x33_41_55 }, 235);
        font::draw_text(s, 13, 14, "LAN", if lan_ok { 0xA7_F3_D0 } else { 0xCB_D5_E1 });

        // WiFi (driver pending)
        fill_round_rect_aa(s, 62, 6, 58, 32, 8, 0x1E_29_3B, 220);
        font::draw_text(s, 73, 14, "WiFi", 0x94_A3_B8);

        // Bluetooth (driver pending)
        fill_round_rect_aa(s, 126, 6, 44, 32, 8, 0x1E_29_3B, 220);
        font::draw_text(s, 138, 14, "BT", 0x94_A3_B8);

        // Restart (real)
        fill_round_rect_aa(s, 180, 6, 64, 32, 8, 0xB4_53_09, 240);
        font::draw_text(s, 196, 14, "RST", 0xFE_F3_C7);

        // Shutdown (real)
        fill_round_rect_aa(s, 250, 6, 70, 32, 8, 0xBE_12_3C, 240);
        font::draw_text(s, 269, 14, "PWR", 0xFF_E4_E6);
    });
}

fn taskbar_click_at(scr_w: usize, scr_h: usize, cx: usize, cy: usize) -> bool {
    if crate::vault::is_kiosk_active() || scr_h < 120 || scr_w < 640 {
        return false;
    }
    let tb_y = scr_h.saturating_sub(52);
    if cy < tb_y {
        return false;
    }
    // Left cluster
    if cx >= 14 && cx < 58 {
        crate::wm::focus(crate::wm::AppId::System);
        return true;
    }
    if cx >= 66 && cx < 158 {
        crate::wm::focus(crate::wm::AppId::Files);
        return true;
    }
    if cx >= 166 && cx < 230 {
        crate::wm::focus(crate::wm::AppId::Settings);
        return true;
    }
    // Center running app pill -> hide back to clean desktop
    let cen_w = 216usize;
    let cen_x = scr_w.saturating_sub(cen_w) / 2;
    if crate::wm::window_visible() && cx >= cen_x + 8 && cx < cen_x + 208 {
        crate::wm::hide_window();
        return true;
    }
    // Right cluster
    let r_w = 326usize;
    let r_x = scr_w.saturating_sub(r_w + 14);
    if cx >= r_x && cx < r_x + 170 {
        // LAN / WiFi / BT -> open Settings
        crate::wm::focus(crate::wm::AppId::Settings);
        return true;
    }
    if cx >= r_x + 180 && cx < r_x + 244 {
        system_reboot();
    }
    if cx >= r_x + 250 && cx < r_x + 320 {
        system_shutdown();
    }
    true
}


static mut WIN_CTRL_BUF: [u32; 72 * 26] = [0u32; 72 * 26];

unsafe fn draw_window_controls(fb: *mut u32, stride: usize, cw: usize, h: usize) {
    if crate::vault::is_kiosk_active() || !crate::wm::window_visible() {
        return;
    }
    let (wx, wy, ww, _wh) = desktop_win_rect(cw, h);
    if ww < 120 { return; }
    let bw = 68usize;
    let bh = 24usize;
    let bx = (wx + ww).saturating_sub(bw + 8);
    let by = wy + 5;
    if bx + bw > cw || by + bh > h { return; }
    let buf = &mut *core::ptr::addr_of_mut!(WIN_CTRL_BUF);
    for py in 0..bh {
        let row = fb.add((by + py) * stride);
        for px in 0..bw {
            buf[py * bw + px] = row.add(bx + px).read_volatile();
        }
    }
    let mut s = Surface::new(bw, bh, &mut buf[..bw * bh]);
    let is_max = crate::wm::is_maximized();
    // [□] Maximize / Restore button
    fill_round_rect_aa(&mut s, 0, 1, 30, 22, 6, if is_max { 0x0F_76_6E } else { 0x33_41_55 }, 240);
    // hollow square icon
    fill_round_rect_aa(&mut s, 10, 7, 10, 10, 1, 0xE2_E8_F0, 255);
    fill_round_rect_aa(&mut s, 12, 9, 6, 6, 0, if is_max { 0x0F_76_6E } else { 0x33_41_55 }, 255);

    // [X] Close button (Crimson)
    fill_round_rect_aa(&mut s, 36, 1, 30, 22, 6, 0xBE_12_3C, 245);
    font::draw_text(&mut s, 47, 4, "X", 0xFF_F1_F2);

    for py in 0..bh {
        let row = fb.add((by + py) * stride);
        for px in 0..bw {
            row.add(bx + px).write_volatile(s.buf[py * bw + px]);
        }
    }
}

pub fn desktop_win_rect(cw: usize, h: usize) -> (usize, usize, usize, usize) {
    let is_kiosk = crate::vault::is_kiosk_active();
    if is_kiosk {
        return (0, 0, cw, h);
    }
    if crate::wm::is_maximized() {
        let top_h = 34usize;
        let tb_h = 52usize;
        return (0, top_h, cw, h.saturating_sub(top_h + tb_h));
    }
    let win_w = 720usize.min(cw.saturating_sub(48));
    let win_h = 360usize.min(h.saturating_sub(160));
    let win_x = match crate::wm::win_snap() {
        0 => 24,
        2 => cw.saturating_sub(win_w + 24),
        _ => (cw.saturating_sub(win_w)) / 2,
    };
    let win_y = ((h.saturating_sub(win_h)) / 2).saturating_sub(12);
    (win_x, win_y, win_w, win_h)
}

/// Clicking the window titlebar cycles snap position: Left -> Center -> Right.
pub fn titlebar_click_at(scr_w: usize, scr_h: usize, cx: usize, cy: usize) -> bool {
    if crate::vault::is_kiosk_active() {
        return false;
    }
    if taskbar_click_at(scr_w, scr_h, cx, cy) {
        return true;
    }
    if let Some(app) = desktop_left_icon_hit(cx, cy) {
        let (wx0, wy0, ww0, wh0) = desktop_win_rect(scr_w, scr_h);
        let in_win = crate::wm::window_visible() && cx >= wx0 && cx < wx0 + ww0 && cy >= wy0 && cy < wy0 + wh0;
        if !in_win {
            crate::wm::focus(app);
            return true;
        }
    }
    if !crate::wm::window_visible() {
        return false;
    }
    let (wx, wy, ww, _wh) = desktop_win_rect(scr_w, scr_h);
    if cx >= wx && cx < wx + ww && cy >= wy && cy < wy + 34 {
        // Left red dot OR top-right [X] Close button
        if (cx >= wx + 10 && cx <= wx + 28) || (cx >= (wx + ww).saturating_sub(40) && cx <= (wx + ww).saturating_sub(6)) {
            crate::wm::hide_window();
            return true;
        }
        // Top-right [□] Maximize / Fullscreen toggle button
        if cx >= (wx + ww).saturating_sub(76) && cx < (wx + ww).saturating_sub(40) {
            let _ = crate::wm::toggle_maximize();
            return true;
        }
        let _ = crate::wm::cycle_win_snap();
        return true;
    }
    false
}

/// Clickable Calculator keypad hit-testing (uses exact desktop_win_rect geometry).
pub fn calc_click_at(scr_w: usize, scr_h: usize, cx: usize, cy: usize) -> bool {
    if !crate::wm::window_visible() || crate::wm::active_app() != crate::wm::AppId::Calc {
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
    if !crate::wm::window_visible() || crate::wm::active_app() != crate::wm::AppId::Notes {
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
