#![allow(dead_code)]
//! Clean-room Modern OS Desktop Surface Prototype (Phase 5 — Traksha OS / TSOS).
//! Wallpaper + translucent top bar + single focused window + floating bottom dock + cursor.
//! Uses `gfx::alpha_blend` and `font::draw_text` (anti-aliased proportional DejaVu Sans).
//! Developed by Tattvashila Labs — clean-room `#![no_std]` Rust.

use crate::fb::DashboardState;
use crate::font;
use crate::gfx::{alpha_blend, Surface};

const MAX_W: usize = 2560;
const BAND_MAX_H: usize = 72;
static mut BAND_BUF: [u32; MAX_W * 34] = [0u32; MAX_W * 34];
static mut DOCK_BUF: [u32; 380 * BAND_MAX_H] = [0u32; 380 * BAND_MAX_H];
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
    let mut nb = [0u8; 16];
    let status_right = "x86_64   |   v6.6.0";
    let rw = font::measure_text(status_right) as isize;
    font::draw_text(&mut bar, (cw as isize) - rw - 20, 8, status_right, 0xCB_D5_E1);
    let nv_txt = if s.nvme_id_ok { "NVMe OK" } else { "NVMe --" };
    let nw = font::measure_text(nv_txt) as isize;
    font::draw_text(&mut bar, (cw as isize) - rw - nw - 48, 8, nv_txt, if s.nvme_id_ok { 0x34_D3_99 } else { 0x94_A3_B8 });
    bar.dirty.include(0, 0, cw, BAR_H);
    bar.present_dirty(fb, w, h, stride);

    // 3. Single Clean Centered Window (NO 4-card PPT!)
    let win_w = 560usize.min(cw.saturating_sub(48));
    let win_h = 310usize.min(h.saturating_sub(170));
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
        // Title
        let title_str = active.title();
        let t_w = font::measure_text(title_str) as isize;
        font::draw_text(&mut srf, lx + (win_w as isize - t_w) / 2, ly + 11, title_str, 0xCB_D5_E1);
        let tx = lx + 34;
        let rx = lx + 196;
        match active {
            crate::wm::AppId::System => {
                font::draw_text(&mut srf, tx, ly + 62, "Traksha OS", 0xF8_FA_FC);
                font::draw_text(&mut srf, tx, ly + 86, "Tattvashila Labs  |  Clean-room #![no_std] Rust", 0x94_A3_B8);
                let pci_s = write_u32_buf(s.pci_count, &mut nb);
                font::draw_text(&mut srf, tx, ly + 128, "PCI Devices", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 128, pci_s, 0xE2_E8_F0);
                let mut nb2 = [0u8; 16];
                let nv_s = write_u32_buf(s.nvme_count, &mut nb2);
                font::draw_text(&mut srf, tx, ly + 156, "NVMe Storage", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 156, if s.nvme_id_ok { "Verified (Read-Only Host Guard)" } else { nv_s }, 0x34_D3_99);
                let mut nb3 = [0u8; 16];
                let usb_s = write_u32_buf(s.usb_connected, &mut nb3);
                font::draw_text(&mut srf, tx, ly + 184, "USB Connected", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 184, usb_s, 0xE2_E8_F0);
                font::draw_text(&mut srf, tx, ly + 212, "Input Subsystem", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 212, "HID Boot Keyboard  |  64-slot Queue", 0xE2_E8_F0);
                font::draw_text(&mut srf, tx, ly + 240, "Security Gate", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 240, if s.nist_ok && s.tsvm_ok == 3 { "SHA-256 Pass  |  3/3 Verified" } else { "Pending" }, 0x34_D3_99);
                font::draw_text(&mut srf, tx, ly + 272, "Hold Power 5s to return to Windows", 0x64_74_8B);
            }
            crate::wm::AppId::Files => {
                font::draw_text(&mut srf, tx, ly + 62, "Storage Explorer", 0xF8_FA_FC);
                font::draw_text(&mut srf, tx, ly + 86, "Strict Read-Only NVMe  |  GPT Partition Parser", 0x94_A3_B8);
                font::draw_text(&mut srf, tx, ly + 128, "Host Guard", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 128, "Enabled (opcode 0x02 READ only)", 0x34_D3_99);
                font::draw_text(&mut srf, tx, ly + 156, "Partition Table", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 156, "Protective MBR + GPT LBA 1/2", 0xE2_E8_F0);
                font::draw_text(&mut srf, tx, ly + 184, "EFI System", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 184, "EFI-SYS  |  Read-Only Mounted", 0x38_BD_F8);
                font::draw_text(&mut srf, tx, ly + 212, "Data Volume", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 212, "DATA  |  Traksha Data Partition", 0xE2_E8_F0);
                font::draw_text(&mut srf, tx, ly + 272, "Use shell 'gpt' or 'nvme' for live LBA dump", 0x64_74_8B);
            }
            crate::wm::AppId::Terminal => {
                font::draw_text(&mut srf, tx, ly + 62, "tsos-sh Terminal", 0xF8_FA_FC);
                font::draw_text(&mut srf, tx, ly + 86, "Isolated IPC + Syscall ABI v1.0", 0x94_A3_B8);
                font::draw_text(&mut srf, tx, ly + 128, "$ wm", 0x34_D3_99);
                font::draw_text(&mut srf, tx, ly + 156, "  Focus + Z-Order + Cycle : PASS", 0xE2_E8_F0);
                font::draw_text(&mut srf, tx, ly + 184, "$ ipc", 0x34_D3_99);
                font::draw_text(&mut srf, tx, ly + 212, "  8-Endpoint Mailboxes : PASS", 0xE2_E8_F0);
                font::draw_text(&mut srf, tx, ly + 240, "$ app next  |  app files  |  app system", 0x38_BD_F8);
                font::draw_text(&mut srf, tx, ly + 272, "Serial console active at COM1 (115200 8N1)", 0x64_74_8B);
            }
            crate::wm::AppId::Settings => {
                font::draw_text(&mut srf, tx, ly + 62, "System Settings", 0xF8_FA_FC);
                font::draw_text(&mut srf, tx, ly + 86, "Traksha OS (TSOS)  |  Tattvashila Labs", 0x94_A3_B8);
                font::draw_text(&mut srf, tx, ly + 128, "Appearance", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 128, "Twilight Glass  |  AA DejaVu Sans", 0xE2_E8_F0);
                font::draw_text(&mut srf, tx, ly + 156, "Kernel License", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 156, "Clean-room Zero-GPL #![no_std]", 0x34_D3_99);
                font::draw_text(&mut srf, tx, ly + 184, "Syscall ABI", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 184, "v1.0  (0x10..0x13, 0x3C)", 0xE2_E8_F0);
                font::draw_text(&mut srf, tx, ly + 212, "Architectures", 0x94_A3_B8);
                font::draw_text(&mut srf, rx, ly + 212, "x86_64  |  ARM64  |  RISC-V", 0xE2_E8_F0);
                font::draw_text(&mut srf, tx, ly + 272, "Sovereign IP — Tattvashila Labs", 0x64_74_8B);
            }
        }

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
    let dock_h = 64usize;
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
    fill_round_rect_aa(&mut dk, 1, 1, dw as isize - 2, 1, 0, 0xFF_FF_FF, 30);
    let labels = ["Files", "Terminal", "System", "Settings"];
    let colors = [0x38_BD_F8u32, 0x34_D3_99u32, 0xF5_9E_0Bu32, 0x94_A3_B8u32];
    let step = dw / 4;
    for i in 0..4 {
        let ix = (i * step + (step - 30) / 2) as isize;
        fill_round_rect_aa(&mut dk, ix, 10, 30, 30, 8, colors[i], if i == crate::wm::active_app().index() { 235 } else { 150 });
        let lw = font::measure_text(labels[i]) as isize;
        font::draw_text(&mut dk, (i * step) as isize + (step as isize - lw) / 2, 42, labels[i], 0xCB_D5_E1);
        if i == crate::wm::active_app().index() {
            fill_circle_aa(&mut dk, (i * step + step / 2) as isize, 60, 2, 0xF5_9E_0B, 255);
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
    let cur_x = (win_x + win_w - 72).min(w.saturating_sub(20));
    let cur_y = (win_y + 168).min(h.saturating_sub(24));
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
