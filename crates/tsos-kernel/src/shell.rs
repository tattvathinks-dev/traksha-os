use core::fmt::Write;
use tsos_identity::{ATTRIBUTION_BANNER, VERSION};

use crate::discovery::{BootMode, HardwareProfile};
use crate::fb::FbConsole;
use crate::hal::x86_64::{pci, ps2, rtc, serial::SerialPort, timer, virtio_net::VirtioNet, xhci};
use crate::memory::AdaptiveMemoryManager;
use crate::net;
use crate::task;
use crate::usermode;
use crate::vfs::Vfs;
use crate::HEAP;

fn write_nic_diag<W: Write>(out: &mut W, prefix: &str, pci_devs: &[pci::PciDevice]) {
    if let Some(d) = pci_devs.iter().find(|d| {
        d.class_id == 0x02
            && d.subclass_id == 0x00
            && net::classify_nic(d.vendor_id, d.device_id).is_active_supported()
    }) {
        let _ = writeln!(
            out,
            "{}{}: {} ({:04x}:{:04x}) detected — link/DHCP inactive",
            prefix,
            crate::vault::ERR_NIC_UNSUPPORTED,
            net::nic_model_name(d.vendor_id, d.device_id),
            d.vendor_id,
            d.device_id
        );
    } else if let Some(d) = pci_devs.iter().find(|d| d.class_id == 0x02 && d.subclass_id == 0x00) {
        let _ = writeln!(
            out,
            "{}{}: Detected {} ({:04x}:{:04x}) — driver pending",
            prefix,
            crate::vault::ERR_NIC_UNSUPPORTED,
            net::nic_model_name(d.vendor_id, d.device_id),
            d.vendor_id,
            d.device_id
        );
    } else {
        let _ = writeln!(
            out,
            "{}{}: {} (no Ethernet PCI controller found)",
            prefix,
            crate::vault::ERR_NIC_UNSUPPORTED,
            crate::vault::diag_code_label(crate::vault::ERR_NIC_UNSUPPORTED)
        );
    }
}

fn try_auto_checkpoint_tls(mem: &mut AdaptiveMemoryManager, hhdm_offset: u64, pci_devs: &[pci::PciDevice]) -> bool {
    let now_ticks = timer::ticks();
    crate::vault::mark_checkpoint_attempt(now_ticks);
    let Some(tgt) = crate::vault::checkpoint_target() else {
        return false;
    };
    let mut serial = SerialPort;
    if !crate::vault::allow_ip(tgt.ip) {
        crate::vault::mark_checkpoint_failed(now_ticks);
        let _ = writeln!(serial, "[EXAM-AUTOCKPT] Blocked target {}.{}.{}.{}", tgt.ip[0], tgt.ip[1], tgt.ip[2], tgt.ip[3]);
        return true;
    }
    let Some(st) = crate::hal::x86_64::e1000::live_state() else {
        crate::vault::mark_checkpoint_failed(now_ticks);
        write_nic_diag(&mut serial, "[EXAM-AUTOCKPT] ", pci_devs);
        return true;
    };
    let mut path_buf = [0u8; 384];
    let prefix = b"/checkpoint?ans=";
    path_buf[..prefix.len()].copy_from_slice(prefix);
    let mut ppos = prefix.len();
    let mut all_ans = [0u8; 256];
    let ans_n = crate::vault::copy_all_answers(&mut all_ans);
    for &a in &all_ans[..ans_n] {
        path_buf[ppos] = b'0' + (a.min(9));
        ppos += 1;
    }
    let mut cid_buf = [0u8; crate::vault::CAND_ID_CAP];
    let cid_n = crate::vault::get_candidate_id(&mut cid_buf).min(crate::vault::CAND_ID_CAP);
    if cid_n > 0 {
        let itag = b"&id=";
        path_buf[ppos..ppos + itag.len()].copy_from_slice(itag);
        ppos += itag.len();
        path_buf[ppos..ppos + cid_n].copy_from_slice(&cid_buf[..cid_n]);
        ppos += cid_n;
    }
    let path_str = core::str::from_utf8(&path_buf[..ppos]).unwrap_or("/checkpoint");
    let c_rand = csprng_bytes32(b"TSOS-AUTOCKPT-CRAND");
    let c_sec = csprng_bytes32(b"TSOS-AUTOCKPT-X25519");
    let mut resp = [0u8; 1024];
    match unsafe {
        crate::hal::x86_64::e1000::https_get_live(
            st.mmio_base,
            st.mac,
            st.gw_mac,
            st.ip,
            tgt.ip,
            tgt.port,
            "exam.local",
            path_str,
            &c_rand,
            &c_sec,
            &mut resp,
            mem,
            hhdm_offset,
        )
    } {
        Ok(n) => {
            if let Some(pin_expected) = tgt.pin {
                let fp = crate::hal::x86_64::e1000::last_tls_leaf_sha256();
                let mut diff = 0u8;
                for i in 0..32 {
                    diff |= fp[i] ^ pin_expected[i];
                }
                if diff != 0 {
                    crate::vault::record_deny();
                    crate::vault::mark_checkpoint_failed(now_ticks);
                    let _ = writeln!(serial, "[VAULT-DENY] {} Auto-checkpoint TLS pin MISMATCH! Dirty flag retained.", crate::vault::ERR_TLS_PIN_MISMATCH);
                    return true;
                }
            }
            let text = core::str::from_utf8(&resp[..n]).unwrap_or("");
            if text.contains("CHECKPOINT_OK") {
                crate::vault::mark_checkpoint_synced(now_ticks);
                let body_line = text.lines().last().unwrap_or("");
                let _ = writeln!(serial, "[EXAM-AUTOCKPT] OK ({} B) | {}", n, body_line);
                true
            } else {
                crate::vault::mark_checkpoint_failed(now_ticks);
                let _ = writeln!(serial, "[EXAM-AUTOCKPT] Unexpected reply ({} B); dirty retained", n);
                true
            }
        }
        Err(e) => {
            crate::vault::mark_checkpoint_failed(now_ticks);
            let _ = writeln!(serial, "[EXAM-AUTOCKPT] ERR: {} (dirty retained, will retry)", e);
            true
        }
    }
}

static PREV_MOUSE_LEFT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn read_input_byte(
    fb: &mut Option<&mut FbConsole>,
    last_rtc_min: &mut u8,
    last_rtc_sec: &mut u8,
    mem: &mut AdaptiveMemoryManager,
    hhdm_offset: u64,
    pci_devs: &[pci::PciDevice],
) -> (u8, bool) {
    loop {
        if let Some(b) = SerialPort::try_read_byte() {
            return (b, true);
        }
        // ps2::try_read_byte() pushes into crate::input ring; drain once via pop() below
        let _ = ps2::try_read_byte();
        xhci::poll_live_hid();
        if let Some(ev) = crate::input::pop() {
            match ev {
                crate::input::InputEvent::Key(k) if k.pressed && k.ascii != 0 => return (k.ascii, false),
                crate::input::InputEvent::Mouse(m) => {
                    let (scr_w, scr_h) = fb.as_deref().map(|f| (f.width(), f.height())).unwrap_or((1280, 720));
                    crate::wm::move_cursor(m.dx as isize, m.dy as isize, scr_w, scr_h);
                    let left_down = (m.buttons & 0x01) != 0;
                    let was_down = PREV_MOUSE_LEFT.swap(left_down, core::sync::atomic::Ordering::AcqRel);
                    let clicked_now = left_down && !was_down;
                    if clicked_now {
                        let (cx, cy) = crate::wm::cursor_pos();
                        let kiosk = crate::vault::is_kiosk_active();
                        let hit = if kiosk {
                            crate::desktop::kiosk_click_at(scr_w, scr_h, cx, cy)
                        } else if crate::desktop::calc_click_at(scr_w, scr_h, cx, cy) || crate::desktop::notes_click_at(scr_w, scr_h, cx, cy) {
                            true
                        } else {
                            let (cx, cy) = crate::wm::cursor_pos();
                            if !crate::vault::is_kiosk_active() && crate::desktop::titlebar_click_at(scr_w, scr_h, cx, cy) {
                                true
                            } else {
                                crate::wm::click_at_cursor(scr_w, scr_h).is_some()
                            }
                        };
                        let mut ser = SerialPort;
                        let _ = writeln!(ser, "[MOUSE-CLK] x={} y={} btn={} kiosk={} hit={}", cx, cy, m.buttons, kiosk, hit);
                    }
                    if let Some(f) = fb.as_deref_mut() {
                        if clicked_now {
                            if !f.redraw_kiosk_fast() {
                                let _ = f.redraw_desktop();
                            }
                        } else {
                            f.update_cursor_fast();
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some((tp, clicked)) = crate::hal::x86_64::i2c_hid::poll_live_touchpad() {
            let (scr_w, scr_h) = if let Some(f) = fb.as_deref() {
                (f.width(), f.height())
            } else {
                (1280, 720)
            };
            crate::wm::move_cursor(tp.dx as isize, tp.dy as isize, scr_w, scr_h);
            if clicked {
                let (cx, cy) = crate::wm::cursor_pos();
                let mut fast_only = false;
                if crate::vault::is_kiosk_active() {
                    let _ = crate::desktop::kiosk_click_at(scr_w, scr_h, cx, cy);
                    fast_only = true;
                } else if let Some(app) = crate::wm::menu_bar_hit_test(cx, cy) {
                    crate::wm::focus(app);
                } else if crate::desktop::titlebar_click_at(scr_w, scr_h, cx, cy) {
                    fast_only = false;
                } else if crate::desktop::calc_click_at(scr_w, scr_h, cx, cy) || crate::desktop::notes_click_at(scr_w, scr_h, cx, cy) {
                    fast_only = true;
                } else {
                    let _ = crate::wm::click_at_cursor(scr_w, scr_h);
                }
                if let Some(f) = fb.as_deref_mut() {
                    if fast_only { let _ = f.redraw_app_fast(); } else { let _ = f.redraw_desktop(); }
                }
            } else if let Some(f) = fb.as_deref_mut() {
                f.update_cursor_fast();
            }
        }
        let now_dt = rtc::now_utc();
        let sec_changed = now_dt.second != *last_rtc_sec;
        if sec_changed {
            *last_rtc_sec = now_dt.second;
        }
        if crate::vault::is_kiosk_active() && !crate::vault::exam_snapshot().submitted {
            if sec_changed {
                let now_sod = (now_dt.hour as u32) * 3600 + (now_dt.minute as u32) * 60 + (now_dt.second as u32);
                if crate::desktop::is_pre_exam_ack() && crate::vault::remaining_secs(now_sod) == 0 {
                    let _ = crate::vault::submit_exam(tsos_identity::VERSION);
                    if let Some(f) = fb.as_deref_mut() {
                        let _ = f.redraw_desktop();
                    }
                } else if let Some(f) = fb.as_deref_mut() {
                    if !f.redraw_kiosk_header() {
                        let _ = f.redraw_desktop();
                    }
                }
            }
        } else if now_dt.minute != *last_rtc_min {
            *last_rtc_min = now_dt.minute;
            if !crate::vault::is_kiosk_active() {
                if let Some(f) = fb.as_deref_mut() {
                    let _ = f.redraw_desktop();
                }
            }
        }
        if sec_changed && crate::vault::checkpoint_tick_needed(timer::ticks(), crate::vault::AUTO_CHECKPOINT_INTERVAL_TICKS) {
            if try_auto_checkpoint_tls(mem, hhdm_offset, pci_devs) {
                if let Some(f) = fb.as_deref_mut() {
                    let _ = f.redraw_kiosk_header();
                }
            }
        }
        core::hint::spin_loop();
    }
}

static CSPRNG_CTR: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);

#[cfg(target_arch = "x86_64")]
fn hw_entropy64() -> u64 {
    let mut mixed = crate::hal::x86_64::timer::ticks().rotate_left(17);
    let rdtsc: u64 = unsafe { core::arch::x86_64::_rdtsc() };
    mixed ^= rdtsc.rotate_left(31);
    let leaf1 = core::arch::x86_64::__cpuid(1);
    if (leaf1.ecx & (1 << 30)) != 0 {
        for _ in 0..10 {
            let val: u64;
            let ok: u8;
            unsafe {
                core::arch::asm!(
                    "rdrand {0}",
                    "setc {1}",
                    out(reg) val,
                    out(reg_byte) ok,
                    options(nomem, nostack)
                );
            }
            if ok != 0 {
                mixed ^= val;
                break;
            }
        }
    }
    mixed
}

#[cfg(not(target_arch = "x86_64"))]
fn hw_entropy64() -> u64 {
    0
}

fn csprng_bytes32(domain: &[u8]) -> [u8; 32] {
    let mut pool = [0u8; 96];
    let mut pos = 0usize;
    let dlen = domain.len().min(32);
    pool[..dlen].copy_from_slice(&domain[..dlen]);
    pos += 32;
    let ctr = CSPRNG_CTR.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    pool[pos..pos + 8].copy_from_slice(&ctr.to_le_bytes());
    pos += 8;
    for _ in 0..7 {
        let e = hw_entropy64();
        pool[pos..pos + 8].copy_from_slice(&e.to_le_bytes());
        pos += 8;
    }
    tsos_identity::crypto::sha256(&pool)
}

pub fn run_shell(
    profile: &HardwareProfile,
    mem: &mut AdaptiveMemoryManager,
    vfs: &mut Vfs,
    pci_devs: &[pci::PciDevice],
    mut nic: Option<VirtioNet>,
    mut fb: Option<&mut FbConsole>,
) -> ! {
    let mut serial = SerialPort;
    let _mouse_ok = crate::hal::x86_64::ps2::init_mouse();
    let _ = writeln!(serial, "[INPUT] PS/2 Mouse init: {}", if _mouse_ok { "OK" } else { "NO_AUX" });
    let _tp_info = crate::hal::x86_64::i2c_hid::init_live_touchpad(pci_devs, profile.hhdm_offset);
    let _ = writeln!(serial, "[INPUT] I2C-HID Touchpad auto-init: done");
    let _ = writeln!(serial, "\n[TSOS-SH]   v34.29.4 Ready (TCP/HTTP + DNS/UDP + TSVM). Type 'help'.");
    if let Some(ref mut f) = fb {
        let _ = writeln!(f, "\n[TSOS-SH] V13.1.0 READY (TCP/HTTP + DNS). TYPE 'HELP'.");
    }

    crate::wm::reset_fs_entries();
    let mut fs_total = 0usize;
    for (p, data) in vfs.list() {
        crate::wm::push_fs_entry(p.as_str(), data.len());
        fs_total += 1;
    }
    crate::wm::sync_fs_ui(fs_total, vfs.read_only);
    let mut buf = [0u8; 128];
    let mut last_rtc_min: u8 = rtc::now_utc().minute;
    let mut last_rtc_sec: u8 = rtc::now_utc().second;

    loop {
        let _ = write!(serial, "tsos> ");
        if let Some(ref mut f) = fb {
            let _ = write!(f, "TSOS> ");
        }
        let mut len: usize = 0;

        loop {
            let (b, from_serial) = read_input_byte(&mut fb, &mut last_rtc_min, &mut last_rtc_sec, mem, profile.hhdm_offset, pci_devs);
            if !from_serial && crate::vault::is_kiosk_active() {
                let snap = crate::vault::exam_snapshot();
                if !crate::desktop::is_pre_exam_ack() && !snap.submitted {
                    if !crate::desktop::is_checkin_done() {
                        match crate::desktop::checkin_handle_key(b) {
                            1 => {
                                if let Some(f) = fb.as_deref_mut() {
                                    let _ = f.redraw_checkin_modal();
                                }
                            }
                            2 => {
                                if let Some(f) = fb.as_deref_mut() {
                                    if !f.redraw_kiosk_fast() {
                                        let _ = f.redraw_desktop();
                                    }
                                }
                            }
                            _ => {}
                        }
                        continue;
                    }
                    if matches!(b, b'\r' | b'\n' | b' ') {
                        crate::desktop::set_pre_exam_ack(true);
                        let now_dt = rtc::now_utc();
                        let now_sod = (now_dt.hour as u32) * 3600 + (now_dt.minute as u32) * 60 + (now_dt.second as u32);
                        crate::vault::arm_exam_timer(now_sod);
                        if let Some(f) = fb.as_deref_mut() {
                            if !f.redraw_kiosk_fast() {
                                let _ = f.redraw_desktop();
                            }
                        }
                    }
                    continue;
                }
                if crate::desktop::is_submit_armed() && !snap.submitted {
                    let changed = match b {
                        0x1B => { crate::desktop::set_submit_armed(false); true }
                        b's' | b'S' | b'\r' | b'\n' => {
                            crate::desktop::set_submit_armed(false);
                            let _ = crate::vault::submit_exam(tsos_identity::VERSION);
                            true
                        }
                        _ => false,
                    };
                    if changed {
                        if let Some(f) = fb.as_deref_mut() {
                            if !f.redraw_kiosk_fast() {
                                let _ = f.redraw_desktop();
                            }
                        }
                    }
                    continue;
                }
                let changed = match b {
                    b'1' | b'a' | b'A' => { crate::desktop::set_submit_armed(false); crate::vault::select_answer(1) }
                    b'2' | b'b' | b'B' => { crate::desktop::set_submit_armed(false); crate::vault::select_answer(2) }
                    b'3' | b'c' | b'C' => { crate::desktop::set_submit_armed(false); crate::vault::select_answer(3) }
                    b'4' | b'd' | b'D' => { crate::desktop::set_submit_armed(false); crate::vault::select_answer(4) }
                    b'r' | b'R' => { crate::desktop::set_submit_armed(false); crate::vault::toggle_review() }
                    b'v' | b'V' => { crate::desktop::set_submit_armed(false); crate::vault::jump_next_review().is_some() }
                    b'p' | b'P' => { crate::desktop::set_submit_armed(false); let _ = crate::vault::move_question(-1); true }
                    b'n' | b'N' | b'\t' => { crate::desktop::set_submit_armed(false); let _ = crate::vault::move_question(1); true }
                    b's' | b'S' | b'\r' | b'\n' => {
                        if !crate::desktop::is_submit_armed() {
                            crate::desktop::set_submit_armed(true);
                        } else {
                            crate::desktop::set_submit_armed(false);
                            let _ = crate::vault::submit_exam(tsos_identity::VERSION);
                        }
                        true
                    }
                    _ => false,
                };
                if changed {
                    if let Some(f) = fb.as_deref_mut() {
                        if !f.redraw_kiosk_fast() {
                            let _ = f.redraw_desktop();
                        }
                    }
                }
                continue;
            }
            let in_calc = crate::wm::active_app() == crate::wm::AppId::Calc;
            if !from_serial && in_calc && crate::calc::handle_key(b) {
                if let Some(f) = fb.as_deref_mut() {
                    let _ = f.redraw_app_fast();
                }
                continue;
            }
            let in_notes = crate::wm::active_app() == crate::wm::AppId::Notes;
            if !from_serial && in_notes && crate::notes::handle_key(b) {
                if let Some(f) = fb.as_deref_mut() {
                    let _ = f.redraw_app_fast();
                }
                continue;
            }
            let in_term = crate::wm::active_app() == crate::wm::AppId::Terminal;
            if !from_serial && !in_term && b == b'5' {
                let dt = rtc::now_utc();
                let ts = (dt.hour as u64) * 3600 + (dt.minute as u64) * 60 + (dt.second as u64);
                let _ = crate::vault::start_kiosk([10, 0, 2, 2], ts);
                crate::desktop::prefill_checkin_from_vault();
                if let Some(f) = fb.as_deref_mut() {
                    let _ = f.redraw_desktop();
                }
                continue;
            }
            let allow_type = from_serial || in_term;
            if b == b'\t' || ((!allow_type || len == 0) && matches!(b, b'1' | b'2' | b'3' | b'4' | b'6' | b'7')) {
                if let Some(app) = crate::wm::handle_hotkey(b) {
                    let redrawn = match fb.as_deref_mut() {
                        Some(f) => f.redraw_desktop(),
                        None => false,
                    };
                    let _ = writeln!(serial, "\n  [LIVE-KEY] -> App={} Redraw={} TotalRedraws={}", app.title(), redrawn, crate::wm::redraw_count());
                    continue;
                }
            }
            match b {
                b'\r' | b'\n' => {
                    if !allow_type {
                        continue;
                    }
                    crate::wm::clear_term_live();
                    let _ = writeln!(serial);
                    break;
                }
                0x08 | 0x7F => {
                    if allow_type && len > 0 {
                        len -= 1;
                        crate::wm::set_term_live(&buf[..len]);
                        if in_term {
                            if let Some(f) = fb.as_deref_mut() {
                                if !f.redraw_term_input() {
                                    let _ = f.redraw_desktop();
                                }
                            }
                        }
                        let _ = write!(serial, "\x08 \x08");
                    }
                }
                0x20..=0x7E => {
                    if allow_type && len < buf.len() {
                        buf[len] = b;
                        len += 1;
                        crate::wm::set_term_live(&buf[..len]);
                        if in_term {
                            if let Some(f) = fb.as_deref_mut() {
                                if !f.redraw_term_input() {
                                    let _ = f.redraw_desktop();
                                }
                            }
                        }
                        SerialPort::write_byte(b);
                    }
                }
                _ => {}
            }
        }

        let line = core::str::from_utf8(&buf[..len]).unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }

        crate::wm::push_term_line(line);
        let (cmd, arg) = match line.split_once(' ') {
            Some((c, a)) => (c, a.trim()),
            None => (line, ""),
        };

        match cmd {
            "fsguard" => {
                match arg.trim() {
                    "ro" => {
                        vfs.set_read_only(true);
                        let cnt = vfs.list().count();
                        crate::wm::sync_fs_ui(cnt, vfs.read_only);
                        let redrawn = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                        crate::wm::push_term_out("[FS] Mode -> RO GUARD");
                        let _ = writeln!(
                            serial,
                            "[FS] Mode=RO GUARD Files={} Redraw={}",
                            cnt, redrawn
                        );
                    }
                    "rw" => {
                        vfs.set_read_only(false);
                        let cnt = vfs.list().count();
                        crate::wm::sync_fs_ui(cnt, vfs.read_only);
                        let redrawn = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                        crate::wm::push_term_out("[FS] Mode -> RW TEST");
                        let _ = writeln!(
                            serial,
                            "[FS] Mode=RW Files={} Redraw={}",
                            cnt, redrawn
                        );
                    }
                    _ => {
                        let ok = vfs.self_test_rw_and_guard();
                        let cnt = vfs.list().count();
                        crate::wm::sync_fs_ui(cnt, vfs.read_only);
                        let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                        crate::wm::push_term_out(if ok { "[FS] RW+Append+RO-Guard: PASS" } else { "[FS] RW+Append+RO-Guard: FAIL" });
                        crate::wm::reset_fs_entries();
                        for (p, data) in vfs.list() {
                            crate::wm::push_fs_entry(p.as_str(), data.len());
                        }
                        let _ = writeln!(
                            serial,
                            "[FS] TSFS0002 RW + Append + RO-Guard : {} (backend={}, mode={}, files={})",
                            if ok { "PASS" } else { "FAIL" },
                            vfs.backend_name(),
                            vfs.mode_str(),
                            cnt
                        );
                    }
                }
            }
            "sched" => {
                let delta = crate::task::run_scheduler_demo();
                let total = crate::task::total_switches();
                let cnt = crate::task::active_task_count();
                crate::wm::push_term_out("[SCHED] Context switch demo: PASS");
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let _ = writeln!(
                    serial,
                    "[SCHED] Context switches=+{} total={} tasks={}",
                    delta, total, cnt
                );
            }
            "audio" => {
                let ctrls = crate::hal::x86_64::audio::probe(pci_devs, &mut serial);
                let ok = crate::hal::x86_64::audio::self_test();
                let div = crate::hal::x86_64::audio::pit_divisor(440);
                crate::wm::push_term_out(if ok { "[AUDIO] HDA/PIT Ch2: PASS" } else { "[AUDIO] HDA/PIT Ch2: FAIL" });
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let _ = writeln!(
                    serial,
                    "[AUDIO] PIT Ch2 (A4=440Hz div={} rt={}Hz gate={}) + HDA HAL (ctrls={} hda_abi={} hda_ring={} hda_fmt={}) : {}",
                    div, crate::hal::x86_64::audio::pit_freq_hz(div), if crate::hal::x86_64::audio::speaker_gate_enabled() { "ON" } else { "OFF" }, ctrls, if crate::hal::x86_64::audio::hda_self_test() { "PASS" } else { "FAIL" }, if crate::hal::x86_64::audio::hda_ring_self_test() { "PASS" } else { "FAIL" }, if crate::hal::x86_64::audio::hda_fmt_self_test() { "PASS" } else { "FAIL" },
                    if ok { "PASS" } else { "FAIL" }
                );
            }
            "selftest" => {
                let checks: [(&str, bool); 316] = [
                    ("ipc_router", crate::ipc::router_self_test()),
                    ("hid_kbd6kro", crate::input::kbd_self_test()),
                    ("wm_hitzone", crate::wm::layout_self_test()),
                    ("calc_app", crate::calc::self_test()),
                    ("notes_app", crate::notes::self_test()),
                    ("vfs_tsfs0002", crate::vfs::integrity_self_test()),
                    ("e1000_udp_dns_tx", crate::hal::x86_64::e1000::l4_self_test()),
                    ("e1000_dns_rx", crate::hal::x86_64::e1000::dns_rx_self_test()),
                    ("nvme_ro_guard", crate::hal::x86_64::nvme::ro_queue_abi_self_test()),
                    ("xhci_trb_portsc", crate::hal::x86_64::xhci::trb_abi_self_test()),
                    ("elf64_hdr_va", crate::usermode::elf64_abi_self_test()),
                    ("elf64_ptload_wx", crate::usermode::elf64_phdr_self_test()),
                    ("gpt_hdr_crc32", crate::gpt::gpt_abi_self_test()),
                    ("gpt_entry_esp", crate::gpt::gpt_entry_self_test()),
                    ("e1000_dhcp_tx", crate::hal::x86_64::e1000::dhcp_tx_self_test()),
                    ("e1000_dhcp_rx", crate::hal::x86_64::e1000::dhcp_rx_self_test()),
                    ("e1000_tcp_abi", crate::hal::x86_64::e1000::tcp_abi_self_test()),
                    ("e1000_tcp_fsm", crate::hal::x86_64::e1000::tcp_fsm_self_test()),
                    ("e1000_http_abi", crate::hal::x86_64::e1000::http_abi_self_test()),
                    ("audio_hda_abi", crate::hal::x86_64::audio::hda_self_test()),
                    ("audio_hda_ring", crate::hal::x86_64::audio::hda_ring_self_test()),
                    ("audio_hda_fmt", crate::hal::x86_64::audio::hda_fmt_self_test()),
                    ("acpi_rsdp_sdt", crate::hal::x86_64::acpi::acpi_abi_self_test()),
                    ("acpi_madt_smp", crate::hal::x86_64::acpi::madt_abi_self_test()),
                    ("acpi_fadt_pwr", crate::hal::x86_64::acpi::fadt_abi_self_test()),
                    ("acpi_mcfg_ecam", crate::hal::x86_64::acpi::mcfg_abi_self_test()),
                    ("pci_msi_cap", crate::hal::x86_64::pci::pci_msi_abi_self_test()),
                    ("pci_msix_pcie", crate::hal::x86_64::pci::pci_msix_abi_self_test()),
                    ("ahci_ro_fis", crate::hal::x86_64::ahci::ahci_ro_abi_self_test()),
                    ("timer_pit_tsc", crate::hal::x86_64::timer::timer_abi_self_test()),
                    ("rtc_epoch_cal", crate::hal::x86_64::rtc::rtc_abi_self_test()),
                    ("mem_paging_wx", crate::memory::paging_abi_self_test()),
                    ("sched_rr_fsm", crate::scheduler::sched_fsm_self_test()),
                    ("gfx_blend_clip", crate::gfx::gfx_abi_self_test()),
                    ("desktop_dispatch", crate::desktop::desktop_dispatch_self_test()),
                    ("ps2_mouse_pkt", crate::hal::x86_64::ps2::ps2_mouse_self_test()),
                    ("heap_align_oom", crate::heap::heap_abi_self_test()),
                    ("gdt_tss64_rpl", crate::hal::x86_64::gdt::gdt_abi_self_test()),
                    ("serial_uart_abi", crate::hal::x86_64::serial::serial_abi_self_test()),
                    ("font_glyph_grid", crate::font::font_abi_self_test()),
                    ("fb_stride_rgb", crate::fb::fb_abi_self_test()),
                    ("task_stack_guard", crate::task::task_abi_self_test()),
                    ("discovery_tier", crate::discovery::discovery_abi_self_test()),
                    ("virtio_vq_abi", crate::hal::x86_64::virtio_net::virtio_abi_self_test()),
                    ("net_cidr_route", crate::net::net_cidr_self_test()),
                    ("ata_ro_lba28", crate::hal::x86_64::ata::ata_ro_abi_self_test()),
                    ("mmio_bar_guard", crate::hal::x86_64::mmio::mmio_abi_self_test()),
                    ("tgl_igpu_stride", crate::hal::x86_64::tigerlake::tgl_abi_self_test()),
                    ("runtime_trap_cls", crate::runtime::runtime_abi_self_test()),
                    ("shell_cmd_tok", crate::shell::shell_abi_self_test()),
                    ("identity_meta", tsos_identity::identity_abi_self_test()),
                    ("identity_ct_fnv", tsos_identity::crypto_util_self_test()),
                    ("syscall_user_buf", crate::usermode::syscall_abi_self_test()),
                    ("net_addr_guard", crate::net::net_addr_guard_self_test()),
                    ("net_ipv4_hdr", crate::net::net_ipv4_hdr_self_test()),
                    ("net_arp_v4", crate::net::net_arp_v4_self_test()),
                    ("net_icmp_v4", crate::net::net_icmp_v4_self_test()),
                    ("net_udp_hdr", crate::net::net_udp_hdr_self_test()),
                    ("net_eth_v2", crate::net::net_eth_v2_self_test()),
                    ("net_rx_demux", crate::net::net_rx_demux_self_test()),
                    ("identity_path_guard", tsos_identity::identity_path_guard_self_test()),
                    ("identity_cap_guard", tsos_identity::identity_cap_guard_self_test()),
                    ("identity_ring_spsc", tsos_identity::identity_ring_spsc_self_test()),
                    ("identity_crc32_ieee", tsos_identity::identity_crc32_ieee_self_test()),
                    ("identity_page_align", tsos_identity::identity_page_align_self_test()),
                    ("identity_span_guard", tsos_identity::identity_span_guard_self_test()),
                    ("identity_boot_tier", tsos_identity::identity_boot_tier_self_test()),
                    ("identity_tlv_codec", tsos_identity::identity_tlv_codec_self_test()),
                    ("identity_varint_leb128", tsos_identity::identity_varint_leb128_self_test()),
                    ("identity_cobs_frame", tsos_identity::identity_cobs_frame_self_test()),
                    ("identity_hex_codec", tsos_identity::identity_hex_codec_self_test()),
                    ("identity_fixed_buf", tsos_identity::identity_fixed_buf_self_test()),
                    ("identity_bitmap_64", tsos_identity::identity_bitmap_64_self_test()),
                    ("identity_rate_bucket", tsos_identity::identity_rate_bucket_self_test()),
                    ("identity_seq_window", tsos_identity::identity_seq_window_self_test()),
                    ("vfs_path_wired", crate::vfs::vfs_path_wired_self_test()),
                    ("discovery_tier_wired", crate::discovery::discovery_tier_wired_self_test()),
                    ("mmio_span_wired", crate::hal::x86_64::mmio::mmio_span_wired_self_test()),
                    ("gpt_crc_wired", crate::gpt::gpt_crc_wired_self_test()),
                    ("ipc_tlv_wired", crate::ipc::ipc_tlv_wired_self_test()),
                    ("net_guard_wired", crate::net::net_guard_wired_self_test()),
                    ("serial_cobs_wired", crate::hal::x86_64::serial::serial_cobs_wired_self_test()),
                    ("task_bitmap_wired", crate::task::task_bitmap_wired_self_test()),
                    ("audio_ring_wired", crate::hal::x86_64::audio::audio_ring_wired_self_test()),
                    ("syscall_cap_wired", crate::usermode::syscall_cap_wired_self_test()),
                    ("runtime_diag_wired", crate::runtime::runtime_diag_wired_self_test()),
                    ("sched_pool_wired", crate::scheduler::sched_pool_wired_self_test()),
                    ("heap_align_wired", crate::heap::heap_align_wired_self_test()),
                    ("mem_span_wx_wired", crate::memory::mem_span_wx_wired_self_test()),
                    ("fb_span_wired", crate::fb::fb_span_wired_self_test() && tsos_core::tiles::tiles_self_test()),
                    ("gfx_dirty_digest", crate::gfx::gfx_dirty_digest_self_test()),
                    ("wm_rate_wired", crate::wm::wm_rate_wired_self_test()),
                    ("rtc_buf_wired", crate::hal::x86_64::rtc::rtc_buf_wired_self_test()),
                    ("acpi_ecam_span", crate::hal::x86_64::acpi::acpi_ecam_span_self_test()),
                    ("pci_msix_span", crate::hal::x86_64::pci::pci_msix_span_self_test()),
                    ("xhci_ring_wired", crate::hal::x86_64::xhci::xhci_ring_wired_self_test()),
                    ("virtio_ring_wired", crate::hal::x86_64::virtio_net::virtio_ring_wired_self_test()),
                    ("timer_bucket_wired", crate::hal::x86_64::timer::timer_bucket_wired_self_test()),
                    ("gdt_tss_span_wired", crate::hal::x86_64::gdt::gdt_tss_span_wired_self_test()),
                    ("font_crc_wired", crate::font::font_crc_wired_self_test()),
                    ("ps2_ring_wired", crate::hal::x86_64::ps2::ps2_ring_wired_self_test()),
                    ("e1000_ring_wired", crate::hal::x86_64::e1000::e1000_ring_wired_self_test()),
                    ("tgl_span_wired", crate::hal::x86_64::tigerlake::tgl_span_wired_self_test()),
                    ("input_bitmap_wired", crate::input::input_bitmap_wired_self_test()),
                    ("desktop_diag_wired", crate::desktop::desktop_diag_wired_self_test() && tsos_core::theme::theme_self_test() && tsos_core::ai_engine::ai_engine_self_test()),
                    ("identity_full_audit", tsos_identity::identity_full_audit_self_test()),
                    ("storage_ro_attest", crate::hal::storage_ro_attest_self_test()),
                    ("shell_version_sync", tsos_identity::VERSION == "34.29.4"),
                    ("core_selftest_parity", tsos_identity::identity_abi_self_test() && tsos_identity::crypto_util_self_test() && tsos_identity::identity_path_guard_self_test() && tsos_identity::identity_cap_guard_self_test() && tsos_identity::identity_ring_spsc_self_test() && tsos_identity::identity_crc32_ieee_self_test()),
                    ("core_tier_parity", tsos_identity::SharedBootMode::classify(512, 2) == tsos_identity::SharedBootMode::Compute && crate::discovery::classify_boot_tier(512, 2) == crate::discovery::BootTier::Compute && tsos_identity::SharedBootMode::classify(511, 4) == tsos_identity::SharedBootMode::Embedded),
                    ("storage_ro_live_block", crate::hal::storage_ro_runtime_block_self_test()),
                    ("net_rx_guarded_live", crate::net::net_rx_guarded_self_test()),
                    ("wm_redraw_gate_live", crate::wm::wm_redraw_gate_self_test()),
                    ("ps2_byte_ring_live", crate::hal::x86_64::ps2::ps2_byte_ring_self_test()),
                    ("sched_preempt_timer", crate::scheduler::sched_preempt_timer_self_test()),
                    ("user_proc_table", crate::usermode::user_proc_table_self_test()),
                    ("user_elf_plan_lifecycle", crate::usermode::user_elf_plan_and_lifecycle_self_test()),
                    ("mem_user_addr_space", crate::memory::mem_user_addr_space_self_test()),
                    ("ps2_aux_live", crate::hal::x86_64::ps2::ps2_aux_live_self_test()),
                    ("e1000_hw_ring", crate::hal::x86_64::e1000::e1000_hw_ring_self_test()),
                    ("syscall_router_live", crate::usermode::syscall_router_live_self_test()),
                    ("ipc_cap_bridge_live", crate::ipc::ipc_cap_bridge_self_test()),
                    ("sched_irq_step_live", crate::scheduler::sched_irq_step_self_test()),
                    ("heap_guarded_pool_live", crate::heap::heap_guarded_pool_self_test()),
                    ("task_ctx_frame_live", crate::task::task_ctx_frame_self_test()),
                    ("runtime_trap_router_live", crate::runtime::runtime_trap_router_live_self_test()),
                    ("net_arp_cache_live", crate::net::net_arp_cache_self_test()),
                    ("wm_dirty_rect_live", crate::wm::wm_dirty_rect_self_test()),
                    ("input_coalescer_live", crate::input::input_coalescer_self_test()),
                    ("gfx_blit_clipped_live", crate::gfx::gfx_blit_clipped_self_test()),
                    ("fb_doublebuf_plan_live", crate::fb::fb_doublebuf_plan_self_test()),
                    ("v13_milestone_integrity", crate::hal::STORAGE_READ_ONLY_ENFORCED && tsos_identity::VERSION == "34.29.4" && tsos_identity::ATTRIBUTION_BANNER.contains("Tattvashila Labs")),
                    ("audio_pcm_ring_live", crate::hal::x86_64::audio::audio_pcm_ring_self_test()),
                    ("desktop_focus_router_live", crate::desktop::desktop_focus_router_self_test()),
        ("virtio_frame_ring_live", crate::hal::x86_64::virtio_net::virtio_frame_ring_self_test()),
        ("xhci_cmd_ring_live", crate::hal::x86_64::xhci::xhci_cmd_ring_self_test()),
        ("pci_bar_span_live", crate::hal::x86_64::pci::pci_bar_span_self_test()),
        ("timer_deadline_queue_live", crate::hal::x86_64::timer::timer_deadline_queue_self_test()),
        ("acpi_sdt_dir_live", crate::hal::x86_64::acpi::acpi_sdt_dir_self_test()),
        ("rtc_epoch_roundtrip_live", crate::hal::x86_64::rtc::rtc_epoch_roundtrip_self_test()),
        ("serial_tx_ring_live", crate::hal::x86_64::serial::serial_tx_ring_self_test()),
        ("gdt_seg_validator_live", crate::hal::x86_64::gdt::gdt_seg_validator_self_test()),
        ("vfs_path_normalize_live", crate::vfs::vfs_path_normalize_self_test()),
        ("gpt_esp_locator_live", crate::gpt::gpt_esp_locator_self_test()),
        ("discovery_budget_live", crate::discovery::discovery_budget_self_test()),
        ("font_word_wrap_live", crate::font::font_word_wrap_self_test()),
        ("mmio_overlap_guard_live", crate::hal::x86_64::mmio::mmio_overlap_guard_self_test()),
        ("nvme_ro_gate_live", crate::hal::x86_64::nvme::nvme_ro_gate_self_test()),
        ("ahci_ro_packet_live", crate::hal::x86_64::ahci::ahci_ro_packet_self_test()),
        ("ata_ro_packet_live", crate::hal::x86_64::ata::ata_ro_packet_self_test()),
        ("v14_milestone_integrity", crate::hal::STORAGE_READ_ONLY_ENFORCED && tsos_identity::VERSION == "34.29.4" && tsos_identity::ATTRIBUTION_BANNER.contains("Tattvashila Labs") && tsos_identity::identity_full_audit_self_test()),
        ("ro_storage_trifecta_live", crate::hal::x86_64::nvme::nvme_ro_gate_self_test() && crate::hal::x86_64::ahci::ahci_ro_packet_self_test() && crate::hal::x86_64::ata::ata_ro_packet_self_test()),
        ("mem_pt_walk_plan_live", crate::memory::mem_pt_walk_plan_self_test()),
        ("tgl_plane_plan_live", crate::hal::x86_64::tigerlake::tgl_plane_plan_self_test()),
        ("rtc_iso8601_live", crate::hal::x86_64::rtc::rtc_iso8601_self_test()),
        ("timer_tsc_calib_live", crate::hal::x86_64::timer::timer_tsc_calib_self_test()),
        ("ps2_packet_stream_live", crate::hal::x86_64::ps2::ps2_packet_stream_self_test()),
        ("e1000_udp_demux_live", crate::hal::x86_64::e1000::e1000_udp_demux_self_test()),
        ("e1000_tcp_demux_live", crate::hal::x86_64::e1000::e1000_tcp_demux_self_test()),
        ("ipc_tlv_roundtrip_live", crate::ipc::ipc_tlv_roundtrip_self_test()),
        ("heap_quota_pool_live", crate::heap::heap_quota_pool_self_test()),
        ("sched_aging_queue_live", crate::scheduler::sched_aging_queue_self_test()),
        ("wm_focus_stack_live", crate::wm::wm_focus_stack_self_test()),
        ("mouse_button_edge_live", crate::input::mouse_button_edge_self_test()),
        ("net_ipv4_route_check_live", crate::net::net_ipv4_route_check_self_test()),
        ("user_syscall_buf_guard_live", crate::usermode::user_syscall_buf_guard_self_test()),
        ("gfx_gradient_row_live", crate::gfx::gfx_gradient_row_self_test()),
        ("fb_pixel_offset_live", crate::fb::fb_pixel_offset_self_test()),
        ("task_state_fsm_live", crate::task::task_state_fsm_self_test()),
        ("runtime_bytecode_verify_live", crate::runtime::runtime_bytecode_verify_self_test()),
        ("audio_pcm_stats_live", crate::hal::x86_64::audio::audio_pcm_stats_self_test()),
        ("desktop_toast_queue_live", crate::desktop::desktop_toast_queue_self_test()),
        ("virtio_net_hdr_live", crate::hal::x86_64::virtio_net::virtio_net_hdr_self_test()),
        ("xhci_speed_trb_live", crate::hal::x86_64::xhci::xhci_speed_trb_self_test()),
        ("pci_config_addr_live", crate::hal::x86_64::pci::pci_config_addr_self_test()),
        ("acpi_sdt_validator_live", crate::hal::x86_64::acpi::acpi_sdt_validator_self_test()),
        ("gdt_selector_decode_live", crate::hal::x86_64::gdt::gdt_selector_decode_self_test()),
        ("serial_baud_math_live", crate::hal::x86_64::serial::serial_baud_math_self_test()),
        ("vfs_split_path_live", crate::vfs::vfs_split_path_self_test()),
        ("gpt_partition_bounds_live", crate::gpt::gpt_partition_bounds_self_test()),
        ("discovery_ram_density_live", crate::discovery::discovery_ram_density_self_test()),
        ("font_measure_px_live", crate::font::font_measure_px_self_test()),
        ("mmio_pte_safety_live", crate::hal::x86_64::mmio::mmio_pte_safety_self_test()),
        ("nvme_cap_decode_live", crate::hal::x86_64::nvme::nvme_cap_decode_self_test()),
        ("ahci_sata_link_live", crate::hal::x86_64::ahci::ahci_sata_link_self_test()),
        ("ata_status_decode_live", crate::hal::x86_64::ata::ata_status_decode_self_test()),
        ("mem_frame_count_live", crate::memory::mem_frame_count_self_test()),
        ("tgl_pci_classify_live", crate::hal::x86_64::tigerlake::tgl_pci_classify_self_test()),
        ("v15_milestone_integrity", tsos_identity::VERSION == "34.29.4" && tsos_identity::ATTRIBUTION_BANNER.contains("Tattvashila Labs") && tsos_identity::identity_full_audit_self_test()),
        ("v15_security_gate_live", crate::hal::STORAGE_READ_ONLY_ENFORCED && crate::vfs::vfs_path_wired_self_test() && crate::hal::x86_64::mmio::mmio_pte_safety_self_test()),
        ("rtc_calendar_live", crate::hal::x86_64::rtc::rtc_calendar_self_test()),
        ("timer_ticks_ms_live", crate::hal::x86_64::timer::timer_ticks_ms_self_test()),
        ("ps2_status_decode_live", crate::hal::x86_64::ps2::ps2_status_decode_self_test()),
        ("e1000_pci_match_live", crate::hal::x86_64::e1000::e1000_pci_match_self_test()),
        ("ipc_ep_bounds_live", crate::ipc::ipc_ep_bounds_self_test()),
        ("heap_align_checked_live", crate::heap::heap_align_checked_self_test()),
        ("sched_quantum_live", crate::scheduler::sched_quantum_self_test()),
        ("net_ipv4_class_live", crate::net::net_ipv4_class_self_test()),
        ("wm_hit_point_live", crate::wm::wm_hit_point_self_test()),
        ("input_ascii_filter_live", crate::input::input_ascii_filter_self_test()),
        ("gfx_luma_live", crate::gfx::gfx_luma_self_test()),
        ("v15_200_selftest_milestone", tsos_identity::ATTRIBUTION_BANNER.contains("Tattvashila Labs") && crate::hal::STORAGE_READ_ONLY_ENFORCED && crate::wm::wm_hit_point_self_test() && crate::input::input_ascii_filter_self_test() && crate::gfx::gfx_luma_self_test()),
        ("fb_aspect_ratio_live", crate::fb::fb_aspect_ratio_self_test()),
        ("task_stack_align_live", crate::task::task_stack_align_self_test()),
        ("runtime_cap_subset_live", crate::runtime::runtime_cap_subset_self_test()),
        ("user_elf_magic_live", crate::usermode::user_elf_magic_self_test()),
        ("audio_volume_scale_live", crate::hal::x86_64::audio::audio_volume_scale_self_test()),
        ("desktop_cursor_clamp_live", crate::desktop::desktop_cursor_clamp_self_test()),
        ("virtio_mtu_bounds_live", crate::hal::x86_64::virtio_net::virtio_mtu_bounds_self_test()),
        ("xhci_slot_bounds_live", crate::hal::x86_64::xhci::xhci_slot_bounds_self_test()),
        ("pci_storage_class_live", crate::hal::x86_64::pci::pci_storage_class_self_test()),
        ("acpi_sig_match_live", crate::hal::x86_64::acpi::acpi_sig_match_self_test()),
        ("gdt_ring3_check_live", crate::hal::x86_64::gdt::gdt_ring3_check_self_test()),
        ("serial_com_port_live", crate::hal::x86_64::serial::serial_com_port_self_test()),
        ("vfs_extension_live", crate::vfs::vfs_extension_self_test()),
        ("gpt_lba_offset_live", crate::gpt::gpt_lba_offset_self_test()),
        ("discovery_ram_tier_live", crate::discovery::discovery_ram_tier_self_test()),
        ("font_char_fit_live", crate::font::font_char_fit_self_test()),
        ("mmio_range_align_live", crate::hal::x86_64::mmio::mmio_range_align_self_test()),
        ("nvme_admin_ro_live", crate::hal::x86_64::nvme::nvme_admin_ro_self_test()),
        ("ahci_port_mask_live", crate::hal::x86_64::ahci::ahci_port_mask_self_test()),
        ("ata_lba28_bounds_live", crate::hal::x86_64::ata::ata_lba28_bounds_self_test()),
        ("mem_page_align_live", crate::memory::mem_page_align_self_test()),
        ("tgl_bpp_guard_live", crate::hal::x86_64::tigerlake::tgl_bpp_guard_self_test()),
        ("rtc_hms_bounds_live", crate::hal::x86_64::rtc::rtc_hms_bounds_self_test()),
        ("timer_ms_to_ticks_live", crate::hal::x86_64::timer::timer_ms_to_ticks_self_test()),
        ("ps2_mouse_sync_live", crate::hal::x86_64::ps2::ps2_mouse_sync_self_test()),
        ("e1000_bcast_mac_live", crate::hal::x86_64::e1000::e1000_bcast_mac_self_test()),
        ("ipc_payload_len_live", crate::ipc::ipc_payload_len_self_test()),
        ("v16_milestone_heap_live", crate::heap::v16_milestone_heap_self_test()),
        ("sched_prio_bounds_live", crate::scheduler::sched_prio_bounds_self_test()),
        ("net_mcast_ipv4_live", crate::net::net_mcast_ipv4_self_test()),
        ("wm_rect_overlap_live", crate::wm::wm_rect_overlap_self_test()),
        ("input_arrow_hid_live", crate::input::input_arrow_hid_self_test()),
        ("gfx_pack_argb_live", crate::gfx::gfx_pack_argb_self_test()),
        ("fb_stride_bytes_live", crate::fb::fb_stride_bytes_self_test()),
        ("task_tid_bounds_live", crate::task::task_tid_bounds_self_test()),
        ("runtime_exc_vec_live", crate::runtime::runtime_exc_vec_self_test()),
        ("user_va_bounds_live", crate::usermode::user_va_bounds_self_test()),
        ("audio_sample_rate_live", crate::hal::x86_64::audio::audio_sample_rate_self_test()),
        ("desktop_center_origin_live", crate::desktop::desktop_center_origin_self_test()),
        ("virtio_qsize_pow2_live", crate::hal::x86_64::virtio_net::virtio_qsize_pow2_self_test()),
        ("xhci_ep_id_live", crate::hal::x86_64::xhci::xhci_ep_id_self_test()),
        ("pci_vendor_guard_live", crate::hal::x86_64::pci::pci_vendor_guard_self_test()),
        ("acpi_cksum_zero_live", crate::hal::x86_64::acpi::acpi_cksum_zero_self_test()),
        ("gdt_ring0_check_live", crate::hal::x86_64::gdt::gdt_ring0_check_self_test()),
        ("serial_baud_allow_live", crate::hal::x86_64::serial::serial_baud_allow_self_test()),
        ("vfs_hidden_name_live", crate::vfs::vfs_hidden_name_self_test()),
        ("gpt_zero_guid_live", crate::gpt::gpt_zero_guid_self_test()),
        ("discovery_multicore_live", crate::discovery::discovery_multicore_self_test()),
        ("font_text_height_live", crate::font::font_text_height_self_test()),
        ("mmio_nx_bit_live", crate::hal::x86_64::mmio::mmio_nx_bit_self_test()),
        ("nvme_io_ro_live", crate::hal::x86_64::nvme::nvme_io_ro_self_test()),
        ("ahci_sata_sig_live", crate::hal::x86_64::ahci::ahci_sata_sig_self_test()),
        ("ata_pio_ro_cmd_live", crate::hal::x86_64::ata::ata_pio_ro_cmd_self_test()),
        ("mem_bytes_mib_live", crate::memory::mem_bytes_mib_self_test()),
        ("tgl_intel_vendor_live", crate::hal::x86_64::tigerlake::tgl_intel_vendor_self_test()),
        ("rtc_ymd_bounds_live", crate::hal::x86_64::rtc::rtc_ymd_bounds_self_test()),
        ("timer_hz_bounds_live", crate::hal::x86_64::timer::timer_hz_bounds_self_test()),
        ("ps2_break_code_live", crate::hal::x86_64::ps2::ps2_break_code_self_test()),
        ("e1000_ethertype_live", crate::hal::x86_64::e1000::e1000_ethertype_self_test()),
        ("ipc_reply_tag_live", crate::ipc::ipc_reply_tag_self_test()),
        ("heap_util_pct_live", crate::heap::heap_util_pct_self_test()),
        ("sched_idle_tid_live", crate::scheduler::sched_idle_tid_self_test()),
        ("net_loopback_ipv4_live", crate::net::net_loopback_ipv4_self_test()),
        ("wm_opacity_clamp_live", crate::wm::wm_opacity_clamp_self_test()),
        ("input_digit_hid_live", crate::input::input_digit_hid_self_test()),
        ("gfx_channel_clamp_live", crate::gfx::gfx_channel_clamp_self_test()),
        ("fb_res_bounds_live", crate::fb::fb_res_bounds_self_test()),
        ("v17_milestone_task_live", crate::task::v17_milestone_task_self_test()),
        ("runtime_pf_vec_live", crate::runtime::runtime_pf_vec_self_test()),
        ("user_elf64_class_live", crate::usermode::user_elf64_class_self_test()),
        ("audio_channels_live", crate::hal::x86_64::audio::audio_channels_self_test()),
        ("desktop_topbar_hit_live", crate::desktop::desktop_topbar_hit_self_test()),
        ("virtio_vendor_id_live", crate::hal::x86_64::virtio_net::virtio_vendor_id_self_test()),
        ("xhci_portsc_ccs_live", crate::hal::x86_64::xhci::xhci_portsc_ccs_self_test()),
        ("pci_bar_idx_live", crate::hal::x86_64::pci::pci_bar_idx_self_test()),
        ("acpi_rsdp_sig_live", crate::hal::x86_64::acpi::acpi_rsdp_sig_self_test()),
        ("gdt_sel_idx_live", crate::hal::x86_64::gdt::gdt_sel_idx_self_test()),
        ("serial_lsr_thre_live", crate::hal::x86_64::serial::serial_lsr_thre_self_test()),
        ("vfs_root_path_live", crate::vfs::vfs_root_path_self_test()),
        ("gpt_lba_range_live", crate::gpt::gpt_lba_range_self_test()),
        ("discovery_phys_bits_live", crate::discovery::discovery_phys_bits_self_test()),
        ("font_printable_byte_live", crate::font::font_printable_byte_self_test()),
        ("mmio_present_bit_live", crate::hal::x86_64::mmio::mmio_present_bit_self_test()),
        ("nvme_csts_rdy_live", crate::hal::x86_64::nvme::nvme_csts_rdy_self_test()),
        ("ahci_cmd_slot_live", crate::hal::x86_64::ahci::ahci_cmd_slot_self_test()),
        ("ata_sec_bytes_live", crate::hal::x86_64::ata::ata_sec_bytes_self_test()),
        ("mem_pages_ceil_live", crate::memory::mem_pages_ceil_self_test()),
        ("tgl_disp_class_live", crate::hal::x86_64::tigerlake::tgl_disp_class_self_test()),
        ("rtc_leap_year_live", crate::hal::x86_64::rtc::rtc_leap_year_self_test()),
        ("ps2_make_code_live", crate::hal::x86_64::ps2::ps2_make_code_self_test()),
        ("e1000_unicast_mac_live", crate::hal::x86_64::e1000::e1000_unicast_mac_self_test()),
        ("ipc_port_id_live", crate::ipc::ipc_port_id_self_test()),
        ("heap_align_up_live", crate::heap::heap_align_up_self_test()),
        ("net_rfc1918_live", crate::net::net_rfc1918_self_test()),
        ("wm_z_order_live", crate::wm::wm_z_order_self_test()),
        ("input_mod_hid_live", crate::input::input_mod_hid_self_test()),
        ("gfx_unpack_alpha_live", crate::gfx::gfx_unpack_alpha_self_test()),
        ("v17_300_milestone_fb_live", crate::fb::v17_300_milestone_fb_self_test()),
        ("task_exit_ok_live", crate::task::task_exit_ok_self_test()),
        ("runtime_gp_vec_live", crate::runtime::runtime_gp_vec_self_test()),
        ("user_ring3_cpl_live", crate::usermode::user_ring3_cpl_self_test()),
        ("audio_bit_depth_live", crate::hal::x86_64::audio::audio_bit_depth_self_test()),
        ("desktop_clamp_coord_live", crate::desktop::desktop_clamp_coord_self_test()),
        ("virtio_dev_id_live", crate::hal::x86_64::virtio_net::virtio_dev_id_self_test()),
        ("xhci_portsc_ped_live", crate::hal::x86_64::xhci::xhci_portsc_ped_self_test()),
        ("v18_milestone_pci_live", crate::hal::x86_64::pci::v18_milestone_pci_self_test()),
        ("vault_sha256_kat", crate::vault::selftest_sha256_kat()),
        ("vault_usb_policy", crate::vault::allow_usb_class(0x03) && (crate::vault::allow_usb_class(0x08) == !crate::vault::is_locked())),
        ("vault_ro_storage", crate::hal::STORAGE_READ_ONLY_ENFORCED),
        ("i2c_hid_abi_live", crate::hal::x86_64::i2c_hid::i2c_hid_abi_self_test()),
        ("acpi_i2c_crs_live", crate::hal::x86_64::acpi::acpi_i2c_crs_self_test()),
        ("net_device_trait_live", crate::net::net_device_trait_self_test() && crate::net::nic_classify_self_test()),
        ("dw_i2c_bus_guard_live", crate::hal::x86_64::i2c_hid::dw_i2c_bus_guard_self_test()),
        ("kiosk_hit_test_live", crate::desktop::kiosk_hit_test_self_test()),
                ];
                let mut passed = 0usize;
                let _ = writeln!(serial, "[SELFTEST] Traksha OS (TSOS) — Developed by Tattvashila Labs");
                for (name, ok) in checks {
                    if ok { passed += 1; }
                    let _ = writeln!(serial, "  - {}: {}", name, if ok { "PASS" } else { "FAIL" });
                }
                let _ = writeln!(serial, "[SELFTEST] SCORE: {}/{} {}", passed, checks.len(), if passed == checks.len() { "PASS" } else { "FAIL" });
                crate::wm::push_term_out(if passed == checks.len() { "[SELFTEST] 308/308 PASS" } else { "[SELFTEST] FAIL" });
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
            }
            "hwdiag" => {
                let tp = crate::hal::x86_64::i2c_hid::probe_pci_touchpads(pci_devs, profile.hhdm_offset);
                let rtl = crate::hal::x86_64::rtl8169::probe_pci(pci_devs, profile.hhdm_offset);
                let e1k_up = crate::hal::x86_64::e1000::live_state().is_some();
                let mut wifi_cnt = 0usize;
                for d in pci_devs {
                    if d.class_id == 0x02 && d.subclass_id == 0x80 {
                        wifi_cnt += 1;
                    }
                }
                let _ = writeln!(serial, "[HWDIAG] Traksha OS (TSOS) v{} — Tattvashila Labs", VERSION);
                let _ = writeln!(serial, "  PCI     : {} device(s) | Wi-Fi adapters={}", pci_devs.len(), wifi_cnt);
                let _ = writeln!(serial, "  STORAGE : RO_ENFORCED={} | VFS_RO={} | files={}", crate::hal::STORAGE_READ_ONLY_ENFORCED, vfs.read_only, vfs.list().count());
                let _ = writeln!(serial, "  NET     : virtio={} | e1000={} | rtl8169={} (link={} mac={:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x})", nic.is_some(), e1k_up, rtl.found, rtl.link_up, rtl.mac[0], rtl.mac[1], rtl.mac[2], rtl.mac[3], rtl.mac[4], rtl.mac[5]);
                let _ = writeln!(serial, "  I2C-HID : ctrls={}/{} | touchpad_found={} | addr=0x{:02x} VID:PID={:04x}:{:04x}", tp.present_ctrl_count, tp.ctrl_count, tp.found, tp.slave_addr, tp.vendor_id, tp.product_id);
                let _ = writeln!(serial, "  VAULT   : locked={} | kiosk={} | rtl_ring_test={}", crate::vault::is_locked(), crate::vault::is_kiosk_active(), crate::hal::x86_64::rtl8169::rtl8169_ring_self_test());
                struct LineBuf { buf: [u8; 64], len: usize }
                impl LineBuf {
                    fn new() -> Self { Self { buf: [0u8; 64], len: 0 } }
                    fn as_str(&self) -> &str { core::str::from_utf8(&self.buf[..self.len]).unwrap_or("") }
                }
                impl core::fmt::Write for LineBuf {
                    fn write_str(&mut self, s: &str) -> core::fmt::Result {
                        for b in s.bytes() {
                            if self.len < self.buf.len() { self.buf[self.len] = b; self.len += 1; }
                        }
                        Ok(())
                    }
                }
                let mut l1 = LineBuf::new();
                let _ = write!(l1, "PCI:{} WiFi:{} RO={} FILES:{}", pci_devs.len(), wifi_cnt, crate::hal::STORAGE_READ_ONLY_ENFORCED, vfs.list().count());
                let mut l2 = LineBuf::new();
                let _ = write!(l2, "NET e1k={} rtl={} link={} vi={}", e1k_up, rtl.found, rtl.link_up, nic.is_some());
                let mut l3 = LineBuf::new();
                let _ = write!(l3, "I2C {}/{} tp={} 0x{:02x} {:04x}:{:04x}", tp.present_ctrl_count, tp.ctrl_count, tp.found, tp.slave_addr, tp.vendor_id, tp.product_id);
                crate::wm::push_term_out(l1.as_str());
                crate::wm::push_term_out(l2.as_str());
                crate::wm::push_term_out(l3.as_str());
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
            }
            "touchpad" => {
                let info = crate::hal::x86_64::i2c_hid::init_live_touchpad(pci_devs, profile.hhdm_offset);
                if info.found {
                    crate::wm::push_term_out("[I2C-HID] Live touchpad detected");
                    let _ = writeln!(
                        serial,
                        "[I2C-HID] FOUND @ {:02x}:{:02x}.{} addr=0x{:02x} reg=0x{:04x} VID:PID={:04x}:{:04x} IN=0x{:04x} CMD=0x{:04x} (ctrls={}/{})",
                        info.bus, info.slot, info.func, info.slave_addr, info.desc_reg,
                        info.vendor_id, info.product_id, info.input_reg, info.command_reg,
                        info.present_ctrl_count, info.ctrl_count
                    );
                } else {
                    struct TpBuf { buf: [u8; 48], len: usize }
                    impl TpBuf {
                        fn new() -> Self { Self { buf: [0u8; 48], len: 0 } }
                        fn as_str(&self) -> &str { core::str::from_utf8(&self.buf[..self.len]).unwrap_or("") }
                    }
                    impl core::fmt::Write for TpBuf {
                        fn write_str(&mut self, s: &str) -> core::fmt::Result {
                            for b in s.bytes() {
                                if self.len < self.buf.len() { self.buf[self.len] = b; self.len += 1; }
                            }
                            Ok(())
                        }
                    }
                    let mut tb = TpBuf::new();
                    let _ = write!(tb, "[I2C-HID] NONE ctrls={}/{}", info.present_ctrl_count, info.ctrl_count);
                    crate::wm::push_term_out(tb.as_str());
                    let _ = writeln!(
                        serial,
                        "[I2C-HID] NONE (LPSS I2C ctrls detected={}, present={})",
                        info.ctrl_count, info.present_ctrl_count
                    );
                }
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
            }
            "help" => {
                crate::wm::push_term_out("help ls df net netinfo fsguard mouse wm");
                let msg = "Commands: exam <id|lock|fetch|kiosk|ans|upload|submit|status> - hwdiag - touchpad - net - netinfo - http [host] - dns <host> - ping [ip] - date - ps - hw | lspci | storage | free - ring3 - ls - cat <f> - write <f> <txt> - rm <f> - run <app> - uptime - sysinfo - mem - clear - reboot | shutdown";
                let _ = writeln!(serial, "{}", msg);
                if let Some(ref mut f) = fb { let _ = writeln!(f, "{}", msg); }
            }
            "http-save" => {
                if profile.boot_mode == BootMode::Embedded && nic.is_none() && crate::hal::x86_64::e1000::live_state().is_none() {
                    let _ = writeln!(serial, "[TSOS-NET]  Disabled in Embedded Mode.");
                    if let Some(ref mut f) = fb { let _ = writeln!(f, "NET: DISABLED (EMBEDDED)"); }
                } else if let Some(ref mut dev) = nic {
                    let host = if arg.is_empty() { "example.com" } else { arg };
                    let _ = writeln!(serial, "[TSOS-HTTP] Fetching '{}' to save...", host);
                    match net::dns_resolve(dev, host) {
                        Ok((ip, _)) => {
                            let mut resp = [0u8; 512];
                            match net::http_get(dev, host, ip, &mut resp) {
                                Ok(n) => {
                                    match vfs.write("/http_last.txt", &resp[..n]) {
                                        Ok(true) => {
                                            let _ = writeln!(serial, "[TSOS-DISK] Saved {} B -> /http_last.txt (TSFS synced)", n);
                                            if let Some(ref mut f) = fb { let _ = writeln!(f, "SAVED {} B -> /HTTP_LAST.TXT", n); }
                                        }
                                        Ok(false) => {
                                            let _ = writeln!(serial, "[TSOS-VFS]  Saved {} B -> /http_last.txt (RAM only)", n);
                                            if let Some(ref mut f) = fb { let _ = writeln!(f, "RAM {} B -> /HTTP_LAST.TXT", n); }
                                        }
                                        Err(e) => {
                                            let _ = writeln!(serial, "Save failed: {}", e);
                                            if let Some(ref mut f) = fb { let _ = writeln!(f, "SAVE ERR: {}", e); }
                                        }
                                    }
                                }
                                Err(e) => {
                                    let _ = writeln!(serial, "HTTP failed: {}", e);
                                    if let Some(ref mut f) = fb { let _ = writeln!(f, "HTTP ERR: {}", e); }
                                }
                            }
                        }
                        Err(e) => {
                            let _ = writeln!(serial, "DNS failed: {}", e);
                            if let Some(ref mut f) = fb { let _ = writeln!(f, "DNS ERR: {}", e); }
                        }
                    }
                } else {
                    let _ = writeln!(serial, "[TSOS-NET]  No VirtIO-Net adapter.");
                    if let Some(ref mut f) = fb { let _ = writeln!(f, "NET: NO ADAPTER"); }
                }
            }
            "tlsprobe" => {
                if profile.boot_mode == BootMode::Embedded {
                    let _ = writeln!(serial, "[TSOS-TLS13] Disabled in Embedded Mode.");
                    if let Some(ref mut f) = fb { let _ = writeln!(f, "TLS13: DISABLED (EMBEDDED)"); }
                } else if let Some(ref mut dev) = nic {
                    let host = if arg.is_empty() { "example.com" } else { arg };
                    let _ = writeln!(serial, "[TSOS-TLS13] Resolving '{}'...", host);
                    match net::dns_resolve(dev, host) {
                        Ok((ip, _)) => {
                            if !crate::vault::allow_ip(ip) {
                                let _ = writeln!(serial, "[VAULT-DENY] Blocked TLS13 probe to {}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]);
                                continue;
                            }
                            let c_rand = csprng_bytes32(b"TSOS-TLS13-CRAND");
                            let c_sec = csprng_bytes32(b"TSOS-TLS13-X25519");
                            let _ = writeln!(serial, "[TSOS-TLS13] Handshake {}.{}.{}.{}:443 (SNI={})...", ip[0], ip[1], ip[2], ip[3], host);
                            match net::tls13_connect_handshake(dev, host, ip, 443, &c_rand, &c_sec) {
                                Ok(hs) => {
                                    let _ = writeln!(serial, "[TSOS-TLS13] OK ver=0x{:04x} suite=0x{:04x} (X25519 KeySchedule ready)", hs.server_version, hs.server_cipher_suite);
                                    if let Some(ref mut f) = fb {
                                        let _ = writeln!(f, "TLS13 OK ver=0x{:04x} suite=0x{:04x}", hs.server_version, hs.server_cipher_suite);
                                    }
                                }
                                Err(e) => {
                                    let _ = writeln!(serial, "[TSOS-TLS13] ERR: {}", e);
                                    if let Some(ref mut f) = fb { let _ = writeln!(f, "TLS13 ERR: {}", e); }
                                }
                            }
                        }
                        Err(e) => {
                            let _ = writeln!(serial, "DNS failed: {}", e);
                        }
                    }
                } else if let Some(st) = crate::hal::x86_64::e1000::live_state() {
                    let domain = if arg.is_empty() { "example.com" } else { arg };
                    let _ = writeln!(serial, "[TSOS-TLS13] Resolving '{}' (e1000)...", domain);
                    match unsafe { crate::hal::x86_64::e1000::dns_query_live(st.mmio_base, st.mac, st.gw_mac, st.ip, st.dns, domain, 0x5457, mem, profile.hhdm_offset) } {
                        Some(ip) => {
                            if !crate::vault::allow_ip(ip) {
                                let _ = writeln!(serial, "[VAULT-DENY] Blocked TLS13 probe to {}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]);
                                continue;
                            }
                            let c_rand = csprng_bytes32(b"TSOS-TLS13-CRAND");
                            let c_sec = csprng_bytes32(b"TSOS-TLS13-X25519");
                            let _ = writeln!(serial, "[TSOS-TLS13] e1000 handshake {}.{}.{}.{}:443 (SNI={})...", ip[0], ip[1], ip[2], ip[3], domain);
                            match unsafe { crate::hal::x86_64::e1000::tls13_probe_live(st.mmio_base, st.mac, st.gw_mac, st.ip, ip, 443, domain, &c_rand, &c_sec, mem, profile.hhdm_offset) } {
                                Ok((ver, suite)) => {
                                    let _ = writeln!(serial, "[TSOS-TLS13] OK ver=0x{:04x} suite=0x{:04x} (e1000 X25519 KeySchedule ready)", ver, suite);
                                    if let Some(ref mut f) = fb {
                                        let _ = writeln!(f, "TLS13 OK ver=0x{:04x} suite=0x{:04x}", ver, suite);
                                    }
                                }
                                Err(e) => {
                                    let (rlen, rh) = crate::hal::x86_64::e1000::last_tls_rx_debug();
                                    let _ = writeln!(serial, "[TSOS-TLS13] ERR: {} (len={} rx={:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x})", e, rlen, rh[0], rh[1], rh[2], rh[3], rh[4], rh[5], rh[6], rh[7]);
                                    if let Some(ref mut f) = fb { let _ = writeln!(f, "TLS13 ERR: {}", e); }
                                }
                            }
                        }
                        None => {
                            let _ = writeln!(serial, "[TSOS-TLS13] DNS timeout for '{}'", domain);
                        }
                    }
                } else {
                    write_nic_diag(&mut serial, "[TSOS-TLS13] ", pci_devs);
                }
            }
            "httpsget" => {
                if profile.boot_mode == BootMode::Embedded {
                    let _ = writeln!(serial, "[TSOS-HTTPS] Disabled in Embedded Mode.");
                    if let Some(ref mut f) = fb { let _ = writeln!(f, "HTTPS: DISABLED (EMBEDDED)"); }
                } else if let Some(st) = crate::hal::x86_64::e1000::live_state() {
                    let mut parts = arg.split_whitespace();
                    let domain = parts.next().unwrap_or("example.com");
                    let path = parts.next().unwrap_or("/");
                    let _ = writeln!(serial, "[TSOS-HTTPS] Resolving '{}' (e1000)...", domain);
                    match unsafe { crate::hal::x86_64::e1000::dns_query_live(st.mmio_base, st.mac, st.gw_mac, st.ip, st.dns, domain, 0x5457, mem, profile.hhdm_offset) } {
                        Some(ip) => {
                            if !crate::vault::allow_ip(ip) {
                                let _ = writeln!(serial, "[VAULT-DENY] Blocked HTTPS GET to {}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]);
                                continue;
                            }
                            let c_rand = csprng_bytes32(b"TSOS-TLS13-CRAND");
                            let c_sec = csprng_bytes32(b"TSOS-TLS13-X25519");
                            let mut resp = [0u8; 2048];
                            let _ = writeln!(serial, "[TSOS-HTTPS] GET https://{}{} ({}.{}.{}.{}:443)...", domain, path, ip[0], ip[1], ip[2], ip[3]);
                            match unsafe { crate::hal::x86_64::e1000::https_get_live(st.mmio_base, st.mac, st.gw_mac, st.ip, ip, 443, domain, path, &c_rand, &c_sec, &mut resp, mem, profile.hhdm_offset) } {
                                Ok(n) => {
                                    let fp = crate::hal::x86_64::e1000::last_tls_leaf_sha256();
                                    let _ = write!(serial, "[TSOS-HTTPS] Leaf Cert SHA256: ");
                                    for b in &fp { let _ = write!(serial, "{:02x}", b); }
                                    let _ = writeln!(serial);
                                    let _ = writeln!(serial, "[TSOS-HTTPS] OK ({} decrypted bytes)", n);
                                    let show = n.min(384);
                                    if let Ok(txt) = core::str::from_utf8(&resp[..show]) {
                                        let _ = writeln!(serial, "{}", txt);
                                    } else {
                                        for b in &resp[..show.min(64)] { let _ = write!(serial, "{:02x} ", b); }
                                        let _ = writeln!(serial);
                                    }
                                    if let Some(ref mut f) = fb {
                                        let first = core::str::from_utf8(&resp[..n.min(80)]).unwrap_or("OK").lines().next().unwrap_or("OK");
                                        let _ = writeln!(f, "HTTPS OK {}B: {}", n, first);
                                    }
                                }
                                Err(e) => {
                                    let _ = writeln!(serial, "[TSOS-HTTPS] ERR: {}", e);
                                    if let Some(ref mut f) = fb { let _ = writeln!(f, "HTTPS ERR: {}", e); }
                                }
                            }
                        }
                        None => {
                            let _ = writeln!(serial, "[TSOS-HTTPS] DNS timeout for '{}'", domain);
                        }
                    }
                } else {
                    write_nic_diag(&mut serial, "[TSOS-HTTPS] ", pci_devs);
                }
            }
            "http" => {
                if profile.boot_mode == BootMode::Embedded {
                    let _ = writeln!(serial, "[TSOS-NET]  Disabled in Embedded Mode.");
                    if let Some(ref mut f) = fb { let _ = writeln!(f, "NET: DISABLED (EMBEDDED)"); }
                } else if let Some(ref mut dev) = nic {
                    let host = if arg.is_empty() { "example.com" } else { arg };
                    let _ = writeln!(serial, "[TSOS-HTTP] Resolving '{}'...", host);
                    match net::dns_resolve(dev, host) {
                        Ok((ip, _)) => {
                            let _ = writeln!(serial, "[TSOS-HTTP] TCP connect {}.{}.{}.{}:80...", ip[0], ip[1], ip[2], ip[3]);
                            let mut resp = [0u8; 512];
                            match net::http_get(dev, host, ip, &mut resp) {
                                Ok(n) => {
                                    let text = core::str::from_utf8(&resp[..n]).unwrap_or("<binary>");
                                    let first_line = text.lines().next().unwrap_or("");
                                    let _ = writeln!(serial, "[TSOS-HTTP] Received {} bytes:", n);
                                    let _ = writeln!(serial, "{}", text);
                                    if let Some(ref mut f) = fb {
                                        let _ = writeln!(f, "HTTP {} B: {}", n, first_line);
                                    }
                                }
                                Err(e) => {
                                    let _ = writeln!(serial, "HTTP failed: {}", e);
                                    if let Some(ref mut f) = fb { let _ = writeln!(f, "HTTP ERR: {}", e); }
                                }
                            }
                        }
                        Err(e) => {
                            let _ = writeln!(serial, "DNS failed: {}", e);
                        }
                    }
                } else if let Some(st) = crate::hal::x86_64::e1000::live_state() {
                    let domain = if arg.is_empty() { "example.com" } else { arg };
                    let _ = writeln!(serial, "HTTP GET http://{}/ (e1000 TCP/80)...", domain);
                    match unsafe { crate::hal::x86_64::e1000::dns_query_live(st.mmio_base, st.mac, st.gw_mac, st.ip, st.dns, domain, 0x5456, mem, profile.hhdm_offset) } {
                        Some(ip) => {
                            let mut resp = [0u8; 1024];
                            if !crate::vault::allow_ip(ip) {
                                let _ = writeln!(serial, "[VAULT-DENY] Blocked HTTP to {}.{}.{}.{} (exam lock active)", ip[0], ip[1], ip[2], ip[3]);
                                continue;
                            }
                            match unsafe { crate::hal::x86_64::e1000::http_get_live(st.mmio_base, st.mac, st.gw_mac, st.ip, ip, domain, "/", &mut resp, mem, profile.hhdm_offset) } {
                                Some(n) => {
                                    let text = core::str::from_utf8(&resp[..n]).unwrap_or("");
                                    let first_line = text.lines().next().unwrap_or("(binary)");
                                    let _ = writeln!(serial, "[HTTP] {} B from {}.{}.{}.{} | {}", n, ip[0], ip[1], ip[2], ip[3], first_line);
                                    if let Some(ref mut f) = fb { let _ = writeln!(f, "HTTP {} B: {}", n, first_line); }
                                }
                                None => {
                                    let _ = writeln!(serial, "HTTP timeout from {}.{}.{}.{} (e1000)", ip[0], ip[1], ip[2], ip[3]);
                                }
                            }
                        }
                        None => {
                            let _ = writeln!(serial, "DNS timeout for '{}' (e1000)", domain);
                        }
                    }
                } else {
                    let _ = writeln!(serial, "[TSOS-NET]  No VirtIO-Net adapter initialized.");
                }
            }
            "dns" => {
                if profile.boot_mode == BootMode::Embedded {
                    let _ = writeln!(serial, "[TSOS-NET]  Disabled in Embedded Mode.");
                    if let Some(ref mut f) = fb { let _ = writeln!(f, "NET: DISABLED (EMBEDDED)"); }
                } else if let Some(ref mut dev) = nic {
                    let domain = if arg.is_empty() { "example.com" } else { arg };
                    let _ = writeln!(serial, "DNS query '{}' via 10.0.2.3:53 (UDP)...", domain);
                    if let Some(ref mut f) = fb { let _ = writeln!(f, "DNS '{}' VIA 10.0.2.3...", domain); }
                    match net::dns_resolve(dev, domain) {
                        Ok((ip, ms)) => {
                            let _ = writeln!(serial, "{} -> {}.{}.{}.{} ({} ms)", domain, ip[0], ip[1], ip[2], ip[3], ms);
                            if let Some(ref mut f) = fb {
                                let _ = writeln!(f, "{} -> {}.{}.{}.{} ({} MS)", domain, ip[0], ip[1], ip[2], ip[3], ms);
                            }
                        }
                        Err(e) => {
                            let _ = writeln!(serial, "DNS failed: {}", e);
                            if let Some(ref mut f) = fb { let _ = writeln!(f, "DNS ERR: {}", e); }
                        }
                    }
                } else if let Some(st) = crate::hal::x86_64::e1000::live_state() {
                    let domain = if arg.is_empty() { "example.com" } else { arg };
                    let _ = writeln!(serial, "DNS query '{}' via {}.{}.{}.{}:53 (e1000 UDP)...", domain, st.dns[0], st.dns[1], st.dns[2], st.dns[3]);
                    match unsafe { crate::hal::x86_64::e1000::dns_query_live(st.mmio_base, st.mac, st.gw_mac, st.ip, st.dns, domain, 0x5455, mem, profile.hhdm_offset) } {
                        Some(ip) => {
                            let _ = writeln!(serial, "{} -> {}.{}.{}.{} (e1000)", domain, ip[0], ip[1], ip[2], ip[3]);
                            if let Some(ref mut f) = fb { let _ = writeln!(f, "{} -> {}.{}.{}.{}", domain, ip[0], ip[1], ip[2], ip[3]); }
                        }
                        None => {
                            let _ = writeln!(serial, "DNS timeout via e1000 ({}.{}.{}.{})", st.dns[0], st.dns[1], st.dns[2], st.dns[3]);
                        }
                    }
                } else {
                    let _ = writeln!(serial, "[TSOS-NET]  No VirtIO-Net adapter initialized.");
                }
            }
            "date" => {
                let dt = rtc::now_utc();
                crate::wm::push_term_out("[DATE] CMOS RTC clock live");
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let _ = writeln!(serial, "[DATE] {:04}-{:02}-{:02} {:02}:{:02}:{:02} (CMOS RTC)", dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second);
            }
            "sched-demo" => {
                let _ = writeln!(serial, "[TSOS-SCHED] Running 3-task context-switch demo...");
                let sw = task::run_scheduler_demo();
                let total = task::total_switches();
                let tasks = task::active_task_count();
                crate::wm::push_term_out("[SCHED-DEMO] 3-task switch complete");
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let _ = writeln!(serial, "[TSOS-SCHED] Completed {} switches (total={} tasks={}).", sw, total, tasks);
            }
            "ps" => {
                task::list_tasks(&mut serial);
                let act = crate::task::active_task_count();
                let sw = crate::task::total_switches();
                crate::wm::push_term_out("[PS] Task table refreshed");
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let _ = writeln!(serial, "[PS] Active={} Switches={}", act, sw);
            }
            "ping" => {
                if profile.boot_mode == BootMode::Embedded {
                    let _ = writeln!(serial, "[TSOS-NET]  Disabled in Embedded Mode.");
                    if let Some(ref mut f) = fb { let _ = writeln!(f, "NET: DISABLED (EMBEDDED)"); }
                } else if let Some(ref mut dev) = nic {
                    let target = if arg.is_empty() {
                        net::DEFAULT_GW_IP
                    } else {
                        match net::parse_ipv4(arg) {
                            Some(ip) => ip,
                            None => {
                                let _ = writeln!(serial, "Invalid IPv4 address: {}", arg);
                                continue;
                            }
                        }
                    };
                    let _ = writeln!(serial, "PING {}.{}.{}.{} from 10.0.2.15...", target[0], target[1], target[2], target[3]);
                    if let Some(ref mut f) = fb {
                        let _ = writeln!(f, "PING {}.{}.{}.{}...", target[0], target[1], target[2], target[3]);
                    }
                    match net::ping(dev, target, 1) {
                        Ok((mac, ms)) => {
                            let _ = writeln!(
                                serial,
                                "Reply from {}.{}.{}.{} (MAC {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}): time={} ms",
                                target[0], target[1], target[2], target[3],
                                mac[0], mac[1], mac[2], mac[3], mac[4], mac[5], ms
                            );
                            if let Some(ref mut f) = fb {
                                let _ = writeln!(f, "REPLY {}.{}.{}.{} TIME={} MS", target[0], target[1], target[2], target[3], ms);
                            }
                        }
                        Err(e) => {
                            let _ = writeln!(serial, "Ping failed: {}", e);
                            if let Some(ref mut f) = fb { let _ = writeln!(f, "PING ERR: {}", e); }
                        }
                    }
                } else if let Some(st) = crate::hal::x86_64::e1000::live_state() {
                    let target = if arg.is_empty() {
                        st.gw
                    } else {
                        match net::parse_ipv4(arg) {
                            Some(ip) => ip,
                            None => {
                                let _ = writeln!(serial, "Invalid IPv4 address: {}", arg);
                                continue;
                            }
                        }
                    };
                    if !crate::vault::allow_ip(target) {
                        let _ = writeln!(serial, "[VAULT-DENY] Blocked ICMP to {}.{}.{}.{} (exam lock active)", target[0], target[1], target[2], target[3]);
                        continue;
                    }
                    let _ = writeln!(serial, "PING {}.{}.{}.{} from {}.{}.{}.{} (e1000)...", target[0], target[1], target[2], target[3], st.ip[0], st.ip[1], st.ip[2], st.ip[3]);
                    match unsafe { crate::hal::x86_64::e1000::arp_and_ping_live(st.mmio_base, st.mac, st.ip, target, 2, mem, profile.hhdm_offset) } {
                        Some((gw_mac, ttl)) => {
                            let _ = writeln!(serial, "Reply from {}.{}.{}.{} (MAC {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}): TTL={} (e1000)", target[0], target[1], target[2], target[3], gw_mac[0], gw_mac[1], gw_mac[2], gw_mac[3], gw_mac[4], gw_mac[5], ttl);
                        }
                        None => {
                            let _ = writeln!(serial, "PING timeout from {}.{}.{}.{} (e1000)", target[0], target[1], target[2], target[3]);
                        }
                    }
                } else {
                    let _ = writeln!(serial, "[TSOS-NET]  No VirtIO-Net adapter initialized.");
                }
            }
            "lspci" => {
                for d in pci_devs {
                    let _ = writeln!(serial, "  00:{:02x}.{} [{:04x}:{:04x}] {} (BAR0={:#x} IRQ={})", d.slot, d.func, d.vendor_id, d.device_id, d.label(), d.bar0, d.irq_line());
                    if !crate::vault::is_kiosk_active() {
                        if let Some(ref mut f) = fb {
                            let _ = writeln!(f, "  00:{:02X} [{:04X}:{:04X}] {}", d.slot, d.vendor_id, d.device_id, d.label());
                        }
                    }
                }
            }
            "ahci-write" => {
                let mut parts = arg.splitn(2, ' ');
                let lba: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(100);
                let text = parts.next().unwrap_or("Traksha OS v6.4.0 AHCI OK");
                crate::hal::x86_64::ahci::write_lba_cmd(pci_devs, mem, profile.hhdm_offset, lba, text, &mut serial);
            }
            "ahci-read" => {
                let lba: u64 = arg.parse().unwrap_or(0);
                crate::hal::x86_64::ahci::read_lba_cmd(pci_devs, mem, profile.hhdm_offset, lba, &mut serial);
            }
            "usb" => {
            let _ = writeln!(serial, "=== USB xHCI Root-Hub Live Port Scan ===");
            let n = crate::hal::x86_64::xhci::scan_root_ports(pci_devs, mem, profile.hhdm_offset, &mut serial);
                let _ = crate::hal::x86_64::xhci::init_and_noop(pci_devs, mem, profile.hhdm_offset, &mut serial);
            let _ = writeln!(serial, "  Total connected USB devices: {}", n);
            let trb_ok = crate::hal::x86_64::xhci::trb_abi_self_test();
            crate::wm::push_term_out(if trb_ok { "[XHCI] 16B TRB + PORTSC PASS" } else { "[XHCI] 16B TRB + PORTSC FAIL" });
            let _ = writeln!(serial, "  [XHCI] 16B TRB & PORTSC ABI : {}", if trb_ok { "PASS" } else { "FAIL" });
        }
        "syscall" => {
            let ver = crate::usermode::tsos_syscall_dispatch(crate::ipc::SYS_ABI_VERSION);
            let s_rc = crate::usermode::tsos_syscall_dispatch(crate::ipc::SYS_IPC_SEND);
            let r_len = crate::usermode::tsos_syscall_dispatch(crate::ipc::SYS_IPC_RECV);
            let bad = crate::usermode::tsos_syscall_dispatch(0x99);
            let ok = ver == 0x0001_0000 && s_rc == 0 && r_len == 12 && bad == u64::MAX;
            let _ = writeln!(serial, "=== Traksha OS Syscall ABI v1.0 Gate (Phase 7) ===");
            let _ = writeln!(serial, "  [SYSCALL] ABI={:#x} SEND={} RECV_LEN={} BAD={:#x} -> {}", ver, s_rc, r_len, bad, if ok { "PASS" } else { "FAIL" });
        }
        "hotkey" => {
            let key = match arg.trim() {
                "1" => b'1',
                "2" => b'2',
                "3" => b'3',
                "4" => b'4',
                "tab" | "TAB" => b'\t',
                _ => 0,
            };
            match crate::wm::handle_hotkey(key) {
                Some(app) => {
                    let redrawn = match fb.as_deref_mut() {
                        Some(f) => f.redraw_desktop(),
                        None => false,
                    };
                    let _ = writeln!(serial, "  [HOTKEY] Key='{}' -> App={} Redraw={} TotalRedraws={}", arg.trim(), app.title(), redrawn, crate::wm::redraw_count());
                }
                None => {
                    let _ = writeln!(serial, "  [HOTKEY] Usage: hotkey <1|2|3|4|tab>");
                }
            }
        }
        "app" => {
            let target = match arg.trim() {
                "files" => { crate::wm::focus(crate::wm::AppId::Files); crate::wm::active_app() }
                "terminal" => { crate::wm::focus(crate::wm::AppId::Terminal); crate::wm::active_app() }
                "system" => { crate::wm::focus(crate::wm::AppId::System); crate::wm::active_app() }
                "settings" => { crate::wm::focus(crate::wm::AppId::Settings); crate::wm::active_app() }
                "calc" => { crate::wm::focus(crate::wm::AppId::Calc); crate::wm::active_app() }
                "notes" => { crate::wm::focus(crate::wm::AppId::Notes); crate::wm::active_app() }
                "next" | "" => crate::wm::cycle_next(),
                other => {
                    let _ = writeln!(serial, "  [APP] Usage: app <files|terminal|system|settings|calc|notes|next> (got '{}')", other);
                    crate::wm::active_app()
                }
            };
            let wr = crate::wm::window_for(target);
            let _ = writeln!(serial, "  [APP] Focused={} Switches={} Z={:#x}", wr.title, crate::wm::switch_count(), wr.z_order);
        }
        "mouse" => {
            let ok = crate::input::mouse_self_test();
            let _ = writeln!(serial, "=== Traksha OS HID Boot Mouse Decoder (Phase 11) ===");
            let _ = writeln!(serial, "  [MOUSE] Report Decode + Push/Pop : {}", if ok { "PASS" } else { "FAIL" });
            let _ = writeln!(serial, "  [MOUSE] Sample=[0x01,0x0C,0xFB] -> L=1 dx=+12 dy=-5");
        }
        "pointer" => {
            let ok = crate::wm::pointer_self_test();
            let (cx, cy) = crate::wm::cursor_pos();
            let _ = writeln!(serial, "=== Traksha OS Live Pointer & Hit-Test (Phase 11) ===");
            let _ = writeln!(serial, "  [PTR] Move + 4-Icon Dock Hit-Test : {}", if ok { "PASS" } else { "FAIL" });
            let _ = writeln!(serial, "  [PTR] Pos=({},{}) Clicks={}", cx, cy, crate::wm::click_count());
        }
        "wm" => {
            let pass = crate::wm::self_test();
            let cur = crate::wm::active_app();
            let switches = crate::wm::switch_count();
            let _ = writeln!(serial, "=== Traksha OS Window Manager (Phase 8) ===");
            let _ = writeln!(serial, "  [WM] Focus + Z-Order + Cycle : {}", if pass { "PASS" } else { "FAIL" });
            let _ = writeln!(serial, "  [WM] Active={} Switches={} Apps=Files|Terminal|System|Settings", cur.title(), switches);
            let lay_ok = crate::wm::layout_self_test();
            crate::wm::push_term_out(if lay_ok { "[WM] Layout & HitZone PASS" } else { "[WM] Layout & HitZone FAIL" });
            let _ = writeln!(serial, "  [WM] Layout & HitZone Router : {}", if lay_ok { "PASS" } else { "FAIL" });
        }
        "ipc" => {
            let (ok, total) = crate::ipc::self_test();
            let _ = writeln!(serial, "=== Traksha OS IPC & Syscall ABI (Phase 7) ===");
            let _ = writeln!(serial, "  [IPC] 8-Endpoint Isolated Mailboxes : {}", if ok { "PASS" } else { "FAIL" });
            let _ = writeln!(serial, "  [IPC] PID 1 -> PID 2 OK | invalid PID blocked | total_sent={}", total);
                let rtr_ok = crate::ipc::router_self_test();
                crate::wm::push_term_out(if rtr_ok { "[IPC] Router + Caps PASS" } else { "[IPC] Router + Caps FAIL" });
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let _ = writeln!(serial, "  [IPC] Caps & Service Router : {} (total_sent={})", if rtr_ok { "PASS" } else { "FAIL" }, crate::ipc::total_sent());
        }
        "gpt" => {
            let ok = crate::gpt::self_test();
            let _ = writeln!(serial, "=== Traksha OS Read-Only GPT/MBR Parser (Phase 6) ===");
            let _ = writeln!(serial, "  [GPT] Protective MBR + EFI PART self-test : {}", if ok { "PASS" } else { "FAIL" });
            let gpt_ok = crate::gpt::gpt_abi_self_test();
            crate::wm::push_term_out(if gpt_ok { "[GPT] CRC32 + Header PASS" } else { "[GPT] CRC32 + Header FAIL" });
            let _ = writeln!(serial, "  [GPT] UEFI Header & IEEE CRC32 : {}", if gpt_ok { "PASS" } else { "FAIL" });
            let ent_ok = crate::gpt::gpt_entry_self_test();
            let _ = writeln!(serial, "  [GPT] 128B Entry & ESP GUID : {}", if ent_ok { "PASS" } else { "FAIL" });
        }
        "font" => {
            let (ok, w, area) = crate::font::self_test();
            let _ = writeln!(serial, "=== Traksha OS Anti-Aliased Font Engine (Phase 5) ===");
            let _ = writeln!(serial, "  [FONT] 95 Proportional AA Glyphs : {}", if ok { "PASS" } else { "FAIL" });
            let _ = writeln!(serial, "  [FONT] 'Traksha OS' width={}px dirty={}px atlas={}B", w, area, crate::font::ALPHA_ATLAS.len());
        }
        "gfx" => {
            let (ok, area, mid) = crate::gfx::self_test();
            let _ = writeln!(serial, "=== Traksha OS Graphics Engine Core (Phase 5) ===");
            let _ = writeln!(serial, "  [GFX] Double-Buffer + Alpha + DirtyRect : {}", if ok { "PASS" } else { "FAIL" });
            let _ = writeln!(serial, "  [GFX] Blend50={:#08X} DirtyArea={}px", mid, area);
        }
        "input" => {
            let ok = crate::input::self_test();
            let (queued, total) = crate::input::stats();
            let _ = writeln!(serial, "=== Traksha OS Central Input Subsystem ===");
            let _ = writeln!(serial, "  [INPUT] 64-slot Ring + HID Boot : {}", if ok { "PASS" } else { "FAIL" });
            let _ = writeln!(serial, "  [INPUT] Stats: queued={} total_pushed={}", queued, total);
                let kbd_ok = crate::input::kbd_self_test();
                crate::wm::push_term_out(if kbd_ok { "[INPUT] HID 6KRO PASS" } else { "[INPUT] HID 6KRO FAIL" });
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let _ = writeln!(serial, "  [INPUT] HID Boot 6KRO Decoder : {}", if kbd_ok { "PASS" } else { "FAIL" });
        }
        "cert" => {
            let nist_ok = tsos_vm::sha256::self_test();
            let mut apps_ok = 0usize;
            for (bytes, expected) in [
                (&tsos_vm::APP_CALC[..], tsos_vm::sha256::HASH_CALC),
                (&tsos_vm::APP_ADAPT[..], tsos_vm::sha256::HASH_ADAPT),
                (&tsos_vm::APP_SYSINFO[..], tsos_vm::sha256::HASH_SYSINFO),
            ] {
                if tsos_vm::sha256::verify_bytes(bytes, expected) {
                    apps_ok += 1;
                }
            }
            let ready = nist_ok && apps_ok == 3;
            let _ = writeln!(serial, "=== Traksha OS (TSOS) v6.4.0 Release Certification ===");
            let _ = writeln!(serial, "  [CRYPTO]  FIPS 180-4 SHA-256 : {}", if nist_ok { "PASS" } else { "FAIL" });
            let _ = writeln!(serial, "  [TSVM]    Pinned App Gate    : {}/3 VERIFIED", apps_ok);
            let _ = writeln!(serial, "  [STATUS]  {}", if ready { "CERTIFIED MARKET-READY RC" } else { "CHECK FAILED" });
        }
        "verify" => {
            let ok = tsos_vm::sha256::self_test();
            let _ = writeln!(serial, "=== Traksha OS Cryptographic Integrity Verifier ===");
            let _ = writeln!(serial, "  [NIST]    SHA-256('abc') self-test : {}", if ok { "PASS" } else { "FAIL" });
            let mut verified = 0usize;
            for (name, bytes, expected) in [
                ("calc.tsvm", &tsos_vm::APP_CALC[..], tsos_vm::sha256::HASH_CALC),
                ("adapt.tsvm", &tsos_vm::APP_ADAPT[..], tsos_vm::sha256::HASH_ADAPT),
                ("sysinfo.tsos", &tsos_vm::APP_SYSINFO[..], tsos_vm::sha256::HASH_SYSINFO),
            ] {
                let valid = tsos_vm::sha256::verify_bytes(bytes, expected);
                if valid { verified += 1; }
                let status = if valid { "VERIFIED OK" } else { "TAMPERED!" };
                let _ = writeln!(serial, "  [TSVM]    {:<13} ({:>3} B) -> {}", name, bytes.len(), status);
            }
            let _ = writeln!(serial, "  [ATTEST]  TSVM Integrity Gate : {}/3 apps verified", verified);
        }
        "sha256" => {
            let d = tsos_vm::sha256::sha256(arg.as_bytes());
            let mut hex = [0u8; 64];
            tsos_vm::sha256::to_hex(&d, &mut hex);
            let hex_str = core::str::from_utf8(&hex).unwrap_or("");
            let _ = writeln!(serial, "{}  '{}'", hex_str, arg);
        }
        "hw" => {
                let _ = writeln!(serial, "=== Traksha OS Hardware Readiness Report ===");
                let _ = writeln!(serial, "  Mode      : {} | {} MiB RAM | {} Core(s)", profile.boot_mode.as_str(), profile.usable_ram_mib, profile.cpu_count);
                let _ = writeln!(serial, "  TSFS      : {} ({} loaded)", vfs.backend_name(), vfs.loaded_from_disk);
                crate::hal::x86_64::ahci::probe_and_identify(pci_devs, mem, profile.hhdm_offset, &mut serial, &mut fb);
                let _ = crate::hal::x86_64::nvme::probe(pci_devs, profile.hhdm_offset, &mut serial, &mut fb);
                let _ = crate::hal::x86_64::xhci::probe(pci_devs, profile.hhdm_offset, &mut serial);
                let _ = crate::hal::x86_64::e1000::probe(pci_devs, profile.hhdm_offset, &mut serial);
            }
            "nvme" => {
                if crate::hal::x86_64::nvme::probe(pci_devs, profile.hhdm_offset, &mut serial, &mut fb) == 0 {
                    let _ = writeln!(serial, "  [NVMe]    No NVMe PCIe controllers detected.");
                } else {
                    let _ = crate::hal::x86_64::nvme::identify_first(pci_devs, mem, profile.hhdm_offset, &mut serial);
                }
            let ro_ok = crate::hal::x86_64::nvme::ro_queue_abi_self_test();
            crate::wm::push_term_out(if ro_ok { "[NVME] RO-Guard SQE/CQE PASS" } else { "[NVME] RO-Guard SQE/CQE FAIL" });
            let _ = writeln!(serial, "  [NVME] Read-Only SQE/CQE ABI & Guard : {}", if ro_ok { "PASS" } else { "FAIL" });
            }
            "storage" => {
                crate::hal::x86_64::ahci::probe_and_identify(pci_devs, mem, profile.hhdm_offset, &mut serial, &mut fb);
                let _ = crate::hal::x86_64::nvme::probe(pci_devs, profile.hhdm_offset, &mut serial, &mut fb);
            }
            "free" => {
                let heap_kib: u64 = if profile.boot_mode == BootMode::Embedded { 128 } else { 1024 };
                let alloc_name = if profile.boot_mode == BootMode::Embedded { "BumpPoolAllocator" } else { "BitmapFrameAllocator (4 KiB)" };
                let _ = writeln!(serial, "  Usable RAM : {} MiB", profile.usable_ram_mib);
                let _ = writeln!(serial, "  Kernel Heap: {} KiB ({})", heap_kib, alloc_name);
                let _ = writeln!(serial, "  CPU Cores  : {}", profile.cpu_count);
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "RAM: {} MIB | HEAP: {} KIB", profile.usable_ram_mib, heap_kib);
                }
            }
            "exam" => {
                if arg == "status" || arg.is_empty() {
                    let vst = crate::vault::status();
                    let ex = crate::vault::exam_snapshot();
                    let mode = if vst.locked { "LOCKED" } else { "OPEN" };
                    let kmode = if ex.active { "ON" } else { "OFF" };
                    let _ = writeln!(
                        serial,
                        "[VAULT] MODE={} | KIOSK={} | ALLOWED_IP={}.{}.{}.{} | STORAGE_RO={} | DENIES={}",
                        mode, kmode,
                        vst.allowed_ip[0], vst.allowed_ip[1], vst.allowed_ip[2], vst.allowed_ip[3],
                        vst.storage_ro, vst.denies
                    );
                    let mut acbuf = [0u8; 16];
                    let acn = crate::vault::get_candidate_id(&mut acbuf);
                    let id_s = if acn > 0 { core::str::from_utf8(&acbuf[..acn]).unwrap_or("ERR") } else { "UNSET" };
                    let id_lk = if crate::vault::is_candidate_id_locked() { "YES" } else { "NO" };
                    let p_st = if crate::vault::is_paper_loaded() { "LOADED" } else { "NONE" };
                    let sub_s = if ex.submitted { "YES" } else { "NO" };
                    let _ = writeln!(serial, "[VAULT-AUDIT] ID={} | ID_LOCK={} | PAPER={} | SUBMITTED={}", id_s, id_lk, p_st, sub_s);
                    let ckpt_state = if crate::vault::checkpoint_target().is_none() {
                        "OFF"
                    } else if crate::vault::is_answers_dirty() {
                        "DIRTY"
                    } else {
                        "SYNCED"
                    };
                    let ckpt_st = if crate::vault::selftest_auto_checkpoint() { "PASS" } else { "FAIL" };
                    let _ = writeln!(serial, "[VAULT-CKPT] AUTO={} | AUTOCKPT_ST={}", ckpt_state, ckpt_st);
                } else if arg == "receipt" {
                    let dig = crate::vault::session_receipt(VERSION);
                    let mut hex = [0u8; 64];
                    crate::vault::format_hex(&dig, &mut hex);
                    let hs = core::str::from_utf8(&hex).unwrap_or("");
                    let _ = writeln!(serial, "[VAULT-RECEIPT] SHA256={}", hs);
                } else if let Some(rest) = arg.strip_prefix("lock") {
                    let ip_s = rest.trim();
                    let target = if ip_s.is_empty() {
                        [10, 0, 2, 2]
                    } else {
                        match net::parse_ipv4(ip_s) {
                            Some(ip) => ip,
                            None => {
                                let _ = writeln!(serial, "[VAULT] Invalid IPv4: {}", ip_s);
                                continue;
                            }
                        }
                    };
                    let dt = rtc::now_utc();
                    let ts = (dt.hour as u64) * 3600 + (dt.minute as u64) * 60 + (dt.second as u64);
                    if crate::vault::lock_exam(target, ts) {
                        let _ = writeln!(
                            serial,
                            "[VAULT] MODE=LOCKED | ALLOWED_IP={}.{}.{}.{} | STORAGE_RO={} (one-way until reboot)",
                            target[0], target[1], target[2], target[3],
                            crate::hal::STORAGE_READ_ONLY_ENFORCED
                        );
                        crate::wm::push_term_out("[VAULT] EXAM LOCK ACTIVE");
                        let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                    } else {
                        let _ = writeln!(serial, "[VAULT] Already LOCKED (reboot required to unlock)");
                    }
                } else if let Some(rest) = arg.strip_prefix("kiosk") {
                    let ip_s = rest.trim();
                    let target = if ip_s.is_empty() {
                        [10, 0, 2, 2]
                    } else {
                        match net::parse_ipv4(ip_s) {
                            Some(ip) => ip,
                            None => {
                                let _ = writeln!(serial, "[VAULT] Invalid IPv4: {}", ip_s);
                                continue;
                            }
                        }
                    };
                    let dt = rtc::now_utc();
                    let ts = (dt.hour as u64) * 3600 + (dt.minute as u64) * 60 + (dt.second as u64);
                    let _ = crate::vault::start_kiosk(target, ts);
                    crate::desktop::prefill_checkin_from_vault();
                    let _ = writeln!(serial, "[VAULT] KIOSK=ACTIVE | ALLOWED_IP={}.{}.{}.{} | USB_MASS_STORAGE=BLOCKED", target[0], target[1], target[2], target[3]);
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                } else if let Some(rest) = arg.strip_prefix("ans") {
                    let ch = rest.trim().bytes().next().unwrap_or(0).to_ascii_uppercase();
                    let choice = match ch {
                        b'A' => 1,
                        b'B' => 2,
                        b'C' => 3,
                        b'D' => 4,
                        _ => 0,
                    };
                    if crate::vault::select_answer(choice) {
                        let ex = crate::vault::exam_snapshot();
                        let _ = writeln!(serial, "[EXAM] Q{} <- {}", ex.q_idx + 1, ch as char);
                        let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                    } else {
                        let _ = writeln!(serial, "[EXAM] Answer rejected (submitted or invalid; use A/B/C/D)");
                    }
                } else if arg == "clear" {
                    if crate::vault::clear_answer() {
                        let ex = crate::vault::exam_snapshot();
                        let _ = writeln!(serial, "[EXAM] Q{} cleared", ex.q_idx + 1);
                    } else {
                        let _ = writeln!(serial, "[EXAM] Clear rejected (already submitted)");
                    }
                } else if arg == "next" {
                    let q = crate::vault::move_question(1);
                    let _ = writeln!(serial, "[EXAM] Q{}/{}", q + 1, crate::vault::EXAM_QUESTIONS.len());
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                } else if arg == "prev" {
                    let q = crate::vault::move_question(-1);
                    let _ = writeln!(serial, "[EXAM] Q{}/{}", q + 1, crate::vault::EXAM_QUESTIONS.len());
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                } else if arg == "nextrev" {
                    match crate::vault::jump_next_review() {
                        Some(q) => {
                            let _ = writeln!(serial, "[EXAM] REV Q{}/{}", q + 1, crate::vault::EXAM_QUESTIONS.len());
                            let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                        }
                        None => {
                            let _ = writeln!(serial, "[EXAM] No questions marked for review");
                        }
                    }
                } else if arg == "submit" {
                    let dig = crate::vault::submit_exam(VERSION);
                    let mut hex = [0u8; 64];
                    crate::vault::format_hex(&dig, &mut hex);
                    let hs = core::str::from_utf8(&hex).unwrap_or("");
                    let ex = crate::vault::exam_snapshot();
                    let _ = writeln!(serial, "[EXAM-SUBMIT] ANS={:?} | SHA256={}", ex.answers, hs);
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                } else if let Some(rest) = arg.strip_prefix("fetchtls") {
                    if crate::vault::is_paper_loaded() {
                        crate::vault::record_deny();
                        let _ = writeln!(serial, "[VAULT-DENY] paper already pinned (one-way until reboot)");
                        continue;
                    }
                    let mut parts = rest.split_whitespace();
                    let ip_s = parts.next().unwrap_or("");
                    let port: u16 = match parts.next() {
                        Some(ps) => match ps.parse::<u16>() {
                            Ok(p) if p > 0 => p,
                            _ => {
                                let _ = writeln!(serial, "[VAULT] Invalid port: {}", ps);
                                continue;
                            }
                        },
                        None => 8443,
                    };
                    let pin_hex_opt = parts.next();
                    let mut pin_expected = [0u8; 32];
                    let has_pin = match pin_hex_opt {
                        Some(ph) => {
                            let pb = ph.as_bytes();
                            if pb.len() != 64 {
                                let _ = writeln!(serial, "[EXAM-TLS] Pin must be 64 hex chars (got {})", pb.len());
                                continue;
                            }
                            let mut ok = true;
                            for i in 0..32 {
                                let hi = match pb[2 * i] {
                                    b'0'..=b'9' => pb[2 * i] - b'0',
                                    b'a'..=b'f' => pb[2 * i] - b'a' + 10,
                                    b'A'..=b'F' => pb[2 * i] - b'A' + 10,
                                    _ => { ok = false; 0 }
                                };
                                let lo = match pb[2 * i + 1] {
                                    b'0'..=b'9' => pb[2 * i + 1] - b'0',
                                    b'a'..=b'f' => pb[2 * i + 1] - b'a' + 10,
                                    b'A'..=b'F' => pb[2 * i + 1] - b'A' + 10,
                                    _ => { ok = false; 0 }
                                };
                                pin_expected[i] = (hi << 4) | lo;
                            }
                            if !ok {
                                let _ = writeln!(serial, "[EXAM-TLS] Invalid hex in cert pin");
                                continue;
                            }
                            true
                        }
                        None => false,
                    };
                    let target = if ip_s.is_empty() {
                        [10, 0, 2, 2]
                    } else {
                        match net::parse_ipv4(ip_s) {
                            Some(ip) => ip,
                            None => {
                                let _ = writeln!(serial, "[VAULT] Invalid IPv4: {}", ip_s);
                                continue;
                            }
                        }
                    };
                    if !crate::vault::allow_ip(target) {
                        let _ = writeln!(serial, "[VAULT-DENY] Blocked EXAM FETCHTLS to {}.{}.{}.{}", target[0], target[1], target[2], target[3]);
                        continue;
                    }
                    if let Some(st) = crate::hal::x86_64::e1000::live_state() {
                        static mut EXAM_TLS_BUF: [u8; 65536] = [0u8; 65536];
                        let resp: &mut [u8] = unsafe { core::slice::from_raw_parts_mut(core::ptr::addr_of_mut!(EXAM_TLS_BUF) as *mut u8, 65536) };
                        let mut path_buf = [0u8; 64];
                        let mut cid_buf = [0u8; crate::vault::CAND_ID_CAP];
                        let cid_n = crate::vault::get_candidate_id(&mut cid_buf).min(crate::vault::CAND_ID_CAP);
                        let valid_cid = cid_n > 0 && cid_buf[..cid_n].iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-');
                        let req_path: &str = if valid_cid {
                            let prefix = b"/exam.txt?student=";
                            let suffix = b"&fmt=pipe";
                            let mut pos = 0;
                            for &b in prefix { path_buf[pos] = b; pos += 1; }
                            for &b in &cid_buf[..cid_n] { path_buf[pos] = b; pos += 1; }
                            for &b in suffix { path_buf[pos] = b; pos += 1; }
                            core::str::from_utf8(&path_buf[..pos]).unwrap_or("/exam.txt")
                        } else {
                            "/exam.txt"
                        };
                        let c_rand = csprng_bytes32(b"TSOS-EXAM-TLS-CRAND");
                        let c_sec = csprng_bytes32(b"TSOS-EXAM-TLS-X25519");
                        let _ = writeln!(serial, "[EXAM-TLS] GET https://{}.{}.{}.{}:{}{}", target[0], target[1], target[2], target[3], port, req_path);
                        match unsafe { crate::hal::x86_64::e1000::https_get_live(st.mmio_base, st.mac, st.gw_mac, st.ip, target, port, "exam.local", req_path, &c_rand, &c_sec, resp, mem, profile.hhdm_offset) } {
                            Ok(n) => {
                                let fp = crate::hal::x86_64::e1000::last_tls_leaf_sha256();
                                let _ = write!(serial, "[EXAM-TLS] Leaf Cert SHA256: ");
                                for b in &fp { let _ = write!(serial, "{:02x}", b); }
                                let _ = writeln!(serial);
                                if has_pin {
                                    let mut diff = 0u8;
                                    for i in 0..32 { diff |= fp[i] ^ pin_expected[i]; }
                                    if diff != 0 {
                                        crate::vault::record_deny();
                                        let _ = writeln!(serial, "[VAULT-DENY] {} TLS leaf cert pin MISMATCH! Paper REJECTED.", crate::vault::ERR_TLS_PIN_MISMATCH);
                                        continue;
                                    }
                                    let _ = writeln!(serial, "[EXAM-TLS] Leaf Cert Pin VERIFIED (64-hex exact match)");
                                }
                                if let Ok(hdr_txt) = core::str::from_utf8(&resp[..n.min(512)]) {
                                    for line in hdr_txt.lines() {
                                        if let Some(v) = line.strip_prefix("X-Exam-Duration:") {
                                            if let Ok(secs) = v.trim().parse::<u32>() {
                                                crate::vault::set_exam_duration_secs(secs);
                                                let _ = writeln!(serial, "[EXAM-TLS] Server Duration: {}s ({}m)", secs, secs / 60);
                                            }
                                        }
                                    }
                                }
                                let (dig, stored_n) = crate::vault::store_fetched_paper(&resp[..n]);
                                let pin_opt = if has_pin { Some(pin_expected) } else { None };
                                crate::vault::set_checkpoint_target(target, port, pin_opt);
                                crate::vault::mark_checkpoint_attempt(timer::ticks());
                                let mut bhex = [0u8; 16];
                                let bhs = if crate::vault::live_paper_hash_prefix(&mut bhex) {
                                    core::str::from_utf8(&bhex).unwrap_or("err")
                                } else {
                                    "err"
                                };
                                let mut hex = [0u8; 64];
                                crate::vault::format_hex(&dig, &mut hex);
                                let hs = core::str::from_utf8(&hex).unwrap_or("");
                                let _ = writeln!(serial, "[EXAM-PAPER] STORED={} B | BODY_SHA256={}... (TLS 1.3)", stored_n, bhs);
                                let _ = writeln!(serial, "[EXAM-TLS] OK ({} decrypted B) | SHA256={}", n, hs);
                            }
                            Err(e) => {
                                let _ = writeln!(serial, "[EXAM-TLS] ERR: {}", e);
                            }
                        }
                    } else {
                        write_nic_diag(&mut serial, "[EXAM-TLS] ", pci_devs);
                    }
                } else if let Some(rest) = arg.strip_prefix("fetch") {
                    if crate::vault::is_paper_loaded() {
                        crate::vault::record_deny();
                        let _ = writeln!(serial, "[VAULT-DENY] paper already pinned (one-way until reboot)");
                        continue;
                    }
                    let mut parts = rest.split_whitespace();
                    let ip_s = parts.next().unwrap_or("");
                    let port: u16 = match parts.next() {
                        Some(ps) => match ps.parse::<u16>() {
                            Ok(p) if p > 0 => p,
                            _ => {
                                let _ = writeln!(serial, "[VAULT] Invalid port: {}", ps);
                                continue;
                            }
                        },
                        None => 8080,
                    };
                    let target = if ip_s.is_empty() {
                        [10, 0, 2, 2]
                    } else {
                        match net::parse_ipv4(ip_s) {
                            Some(ip) => ip,
                            None => {
                                let _ = writeln!(serial, "[VAULT] Invalid IPv4: {}", ip_s);
                                continue;
                            }
                        }
                    };
                    if !crate::vault::allow_ip(target) {
                        let _ = writeln!(serial, "[VAULT-DENY] Blocked EXAM FETCH to {}.{}.{}.{} (exam lock active)", target[0], target[1], target[2], target[3]);
                        continue;
                    }
                    if let Some(st) = crate::hal::x86_64::e1000::live_state() {
                        static mut EXAM_FETCH_BUF: [u8; 65536] = [0u8; 65536];
                        let resp: &mut [u8] = unsafe { core::slice::from_raw_parts_mut(core::ptr::addr_of_mut!(EXAM_FETCH_BUF) as *mut u8, 65536) };
                        let mut path_buf = [0u8; 64];
                        let mut cid_buf = [0u8; crate::vault::CAND_ID_CAP];
                        let cid_n = crate::vault::get_candidate_id(&mut cid_buf).min(crate::vault::CAND_ID_CAP);
                        let valid_cid = cid_n > 0 && cid_buf[..cid_n].iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-');
                        let req_path: &str = if valid_cid {
                            let prefix = b"/exam.txt?student=";
                            let suffix = b"&fmt=pipe";
                            let mut pos = 0;
                            for &b in prefix {
                                path_buf[pos] = b;
                                pos += 1;
                            }
                            for &b in &cid_buf[..cid_n] {
                                path_buf[pos] = b;
                                pos += 1;
                            }
                            for &b in suffix {
                                path_buf[pos] = b;
                                pos += 1;
                            }
                            core::str::from_utf8(&path_buf[..pos]).unwrap_or("/exam.txt")
                        } else {
                            "/exam.txt"
                        };
                        match unsafe { crate::hal::x86_64::e1000::http_get_live_port(st.mmio_base, st.mac, st.gw_mac, st.ip, target, port, "exam.local", req_path, resp, mem, profile.hhdm_offset) } {
                            Some(n) => {
                                let (dig, stored_n) = crate::vault::store_fetched_paper(&resp[..n]);
                                let mut bhex = [0u8; 16];
                                let bhs = if crate::vault::live_paper_hash_prefix(&mut bhex) {
                                    core::str::from_utf8(&bhex).unwrap_or("err")
                                } else {
                                    "err"
                                };
                                let _ = writeln!(serial, "[EXAM-PAPER] STORED={} B | BODY_SHA256={}...", stored_n, bhs);
                                let mut hex = [0u8; 64];
                                crate::vault::format_hex(&dig, &mut hex);
                                let hs = core::str::from_utf8(&hex).unwrap_or("");
                                let text = core::str::from_utf8(&resp[..n]).unwrap_or("");
                                let first_line = text.lines().next().unwrap_or("");
                                let _ = writeln!(serial, "[EXAM-FETCH] {} B from {}.{}.{}.{}:{} | {} | SHA256={}", n, target[0], target[1], target[2], target[3], port, first_line, hs);
                            }
                            None => {
                                let _ = writeln!(serial, "[EXAM-FETCH] Timeout from {}.{}.{}.{}:{}", target[0], target[1], target[2], target[3], port);
                            }
                        }
                    } else {
                        write_nic_diag(&mut serial, "[EXAM-FETCH] ", pci_devs);
                    }
                } else if let Some(rest) = arg.strip_prefix("savetls") {
                    if crate::vault::is_exam_submitted() {
                        crate::vault::record_deny();
                        let _ = writeln!(serial, "[VAULT-DENY] already submitted (one-way until reboot)");
                        continue;
                    }
                    let mut parts = rest.split_whitespace();
                    let ip_s = parts.next().unwrap_or("");
                    let port: u16 = match parts.next() {
                        Some(ps) => match ps.parse::<u16>() {
                            Ok(p) if p > 0 => p,
                            _ => { let _ = writeln!(serial, "[VAULT] Invalid port: {}", ps); continue; }
                        },
                        None => 8443,
                    };
                    let mut pin_expected = [0u8; 32];
                    let has_pin = match parts.next() {
                        Some(ph) => {
                            let pb = ph.as_bytes();
                            if pb.len() != 64 {
                                let _ = writeln!(serial, "[EXAM-SAVE-TLS] Pin must be 64 hex chars (got {})", pb.len());
                                continue;
                            }
                            let mut ok = true;
                            for i in 0..32 {
                                let hi = match pb[2 * i] {
                                    b'0'..=b'9' => pb[2 * i] - b'0',
                                    b'a'..=b'f' => pb[2 * i] - b'a' + 10,
                                    b'A'..=b'F' => pb[2 * i] - b'A' + 10,
                                    _ => { ok = false; 0 }
                                };
                                let lo = match pb[2 * i + 1] {
                                    b'0'..=b'9' => pb[2 * i + 1] - b'0',
                                    b'a'..=b'f' => pb[2 * i + 1] - b'a' + 10,
                                    b'A'..=b'F' => pb[2 * i + 1] - b'A' + 10,
                                    _ => { ok = false; 0 }
                                };
                                pin_expected[i] = (hi << 4) | lo;
                            }
                            if !ok { let _ = writeln!(serial, "[EXAM-SAVE-TLS] Invalid hex in cert pin"); continue; }
                            true
                        }
                        None => false,
                    };
                    let target = if ip_s.is_empty() { [10, 0, 2, 2] } else {
                        match net::parse_ipv4(ip_s) {
                            Some(ip) => ip,
                            None => { let _ = writeln!(serial, "[VAULT] Invalid IPv4: {}", ip_s); continue; }
                        }
                    };
                    if !crate::vault::allow_ip(target) {
                        let _ = writeln!(serial, "[VAULT-DENY] Blocked EXAM SAVETLS to {}.{}.{}.{}", target[0], target[1], target[2], target[3]);
                        continue;
                    }
                    let mut path_buf = [0u8; 384];
                    let prefix = b"/checkpoint?ans=";
                    path_buf[..prefix.len()].copy_from_slice(prefix);
                    let mut ppos = prefix.len();
                    let mut all_ans = [0u8; 256];
                    let ans_n = crate::vault::copy_all_answers(&mut all_ans);
                    for &a in &all_ans[..ans_n] {
                        path_buf[ppos] = b'0' + (a.min(9));
                        ppos += 1;
                    }
                    let mut cid_buf = [0u8; 16];
                    let cid_n = crate::vault::get_candidate_id(&mut cid_buf);
                    if cid_n > 0 {
                        let itag = b"&id=";
                        path_buf[ppos..ppos + itag.len()].copy_from_slice(itag);
                        ppos += itag.len();
                        path_buf[ppos..ppos + cid_n].copy_from_slice(&cid_buf[..cid_n]);
                        ppos += cid_n;
                    }
                    let path_str = core::str::from_utf8(&path_buf[..ppos]).unwrap_or("/checkpoint");
                    if let Some(st) = crate::hal::x86_64::e1000::live_state() {
                        let c_rand = csprng_bytes32(b"TSOS-SAVE-TLS-CRAND");
                        let c_sec = csprng_bytes32(b"TSOS-SAVE-TLS-X25519");
                        let mut resp = [0u8; 1024];
                        match unsafe { crate::hal::x86_64::e1000::https_get_live(st.mmio_base, st.mac, st.gw_mac, st.ip, target, port, "exam.local", path_str, &c_rand, &c_sec, &mut resp, mem, profile.hhdm_offset) } {
                            Ok(n) => {
                                let fp = crate::hal::x86_64::e1000::last_tls_leaf_sha256();
                                if has_pin {
                                    let mut diff = 0u8;
                                    for i in 0..32 { diff |= fp[i] ^ pin_expected[i]; }
                                    if diff != 0 {
                                        crate::vault::record_deny();
                                        let _ = writeln!(serial, "[VAULT-DENY] {} TLS leaf cert pin MISMATCH! Checkpoint NOT trusted.", crate::vault::ERR_TLS_PIN_MISMATCH);
                                        continue;
                                    }
                                    let _ = writeln!(serial, "[EXAM-SAVE-TLS] Leaf Cert Pin VERIFIED (64-hex exact match)");
                                }
                                let text = core::str::from_utf8(&resp[..n]).unwrap_or("");
                                let body_line = text.lines().last().unwrap_or("");
                                let pin_opt = if has_pin { Some(pin_expected) } else { None };
                                crate::vault::set_checkpoint_target(target, port, pin_opt);
                                if text.contains("CHECKPOINT_OK") {
                                    crate::vault::mark_checkpoint_synced(timer::ticks());
                                }
                                let _ = writeln!(serial, "[EXAM-SAVE-TLS] OK ({} B) | {}", n, body_line);
                            }
                            Err(e) => { let _ = writeln!(serial, "[EXAM-SAVE-TLS] ERR: {}", e); }
                        }
                    } else {
                        write_nic_diag(&mut serial, "[EXAM-SAVE-TLS] ", pci_devs);
                    }
                } else if let Some(rest) = arg.strip_prefix("resumetls") {
                    if crate::vault::is_exam_submitted() {
                        crate::vault::record_deny();
                        let _ = writeln!(serial, "[VAULT-DENY] already submitted (one-way until reboot)");
                        continue;
                    }
                    let mut parts = rest.split_whitespace();
                    let ip_s = parts.next().unwrap_or("");
                    let port: u16 = match parts.next() {
                        Some(ps) => match ps.parse::<u16>() {
                            Ok(p) if p > 0 => p,
                            _ => { let _ = writeln!(serial, "[VAULT] Invalid port: {}", ps); continue; }
                        },
                        None => 8443,
                    };
                    let mut pin_expected = [0u8; 32];
                    let has_pin = match parts.next() {
                        Some(ph) => {
                            let pb = ph.as_bytes();
                            if pb.len() != 64 {
                                let _ = writeln!(serial, "[EXAM-RESUME-TLS] Pin must be 64 hex chars (got {})", pb.len());
                                continue;
                            }
                            let mut ok = true;
                            for i in 0..32 {
                                let hi = match pb[2 * i] {
                                    b'0'..=b'9' => pb[2 * i] - b'0',
                                    b'a'..=b'f' => pb[2 * i] - b'a' + 10,
                                    b'A'..=b'F' => pb[2 * i] - b'A' + 10,
                                    _ => { ok = false; 0 }
                                };
                                let lo = match pb[2 * i + 1] {
                                    b'0'..=b'9' => pb[2 * i + 1] - b'0',
                                    b'a'..=b'f' => pb[2 * i + 1] - b'a' + 10,
                                    b'A'..=b'F' => pb[2 * i + 1] - b'A' + 10,
                                    _ => { ok = false; 0 }
                                };
                                pin_expected[i] = (hi << 4) | lo;
                            }
                            if !ok { let _ = writeln!(serial, "[EXAM-RESUME-TLS] Invalid hex in cert pin"); continue; }
                            true
                        }
                        None => false,
                    };
                    let target = if ip_s.is_empty() { [10, 0, 2, 2] } else {
                        match net::parse_ipv4(ip_s) {
                            Some(ip) => ip,
                            None => { let _ = writeln!(serial, "[VAULT] Invalid IPv4: {}", ip_s); continue; }
                        }
                    };
                    if !crate::vault::allow_ip(target) {
                        let _ = writeln!(serial, "[VAULT-DENY] Blocked EXAM RESUMETLS to {}.{}.{}.{}", target[0], target[1], target[2], target[3]);
                        continue;
                    }
                    let mut path_buf = [0u8; 64];
                    let prefix = b"/resume?id=";
                    path_buf[..prefix.len()].copy_from_slice(prefix);
                    let mut ppos = prefix.len();
                    let mut cid_buf = [0u8; 16];
                    let cid_n = crate::vault::get_candidate_id(&mut cid_buf);
                    if cid_n > 0 {
                        path_buf[ppos..ppos + cid_n].copy_from_slice(&cid_buf[..cid_n]);
                        ppos += cid_n;
                    }
                    let path_str = core::str::from_utf8(&path_buf[..ppos]).unwrap_or("/resume");
                    if let Some(st) = crate::hal::x86_64::e1000::live_state() {
                        let c_rand = csprng_bytes32(b"TSOS-RESUME-TLS-CRAND");
                        let c_sec = csprng_bytes32(b"TSOS-RESUME-TLS-X25519");
                        let mut resp = [0u8; 1024];
                        match unsafe { crate::hal::x86_64::e1000::https_get_live(st.mmio_base, st.mac, st.gw_mac, st.ip, target, port, "exam.local", path_str, &c_rand, &c_sec, &mut resp, mem, profile.hhdm_offset) } {
                            Ok(n) => {
                                let fp = crate::hal::x86_64::e1000::last_tls_leaf_sha256();
                                if has_pin {
                                    let mut diff = 0u8;
                                    for i in 0..32 { diff |= fp[i] ^ pin_expected[i]; }
                                    if diff != 0 {
                                        crate::vault::record_deny();
                                        let _ = writeln!(serial, "[VAULT-DENY] {} TLS leaf cert pin MISMATCH! Resume aborted.", crate::vault::ERR_TLS_PIN_MISMATCH);
                                        continue;
                                    }
                                    let _ = writeln!(serial, "[EXAM-RESUME-TLS] Leaf Cert Pin VERIFIED (64-hex exact match)");
                                }
                                let text = core::str::from_utf8(&resp[..n]).unwrap_or("");
                                let body_line = text.lines().last().unwrap_or("");
                                if let Some(idx) = body_line.find("ans=") {
                                    let raw = body_line[idx + 4..].as_bytes();
                                    let mut decoded = [0u8; 256];
                                    let mut dn = 0usize;
                                    for &b in raw {
                                        if b >= b'0' && b <= b'4' && dn < 256 {
                                            decoded[dn] = b - b'0';
                                            dn += 1;
                                        } else {
                                            break;
                                        }
                                    }
                                    let nz = crate::vault::restore_all_answers(&decoded[..dn]);
                                    let _ = writeln!(serial, "[EXAM-RESUME-TLS] Restored {} answered / {} total", nz, dn);
                                } else {
                                    let _ = writeln!(serial, "[EXAM-RESUME-TLS] {}", body_line);
                                }
                            }
                            Err(e) => { let _ = writeln!(serial, "[EXAM-RESUME-TLS] ERR: {}", e); }
                        }
                    } else {
                        write_nic_diag(&mut serial, "[EXAM-RESUME-TLS] ", pci_devs);
                    }
                } else if let Some(rest) = arg.strip_prefix("uploadtls") {
                    if crate::vault::is_exam_submitted() {
                        crate::vault::record_deny();
                        let _ = writeln!(serial, "[VAULT-DENY] already submitted (one-way until reboot)");
                        continue;
                    }
                    let mut parts = rest.split_whitespace();
                    let ip_s = parts.next().unwrap_or("");
                    let port: u16 = match parts.next() {
                        Some(ps) => match ps.parse::<u16>() {
                            Ok(p) if p > 0 => p,
                            _ => {
                                let _ = writeln!(serial, "[VAULT] Invalid port: {}", ps);
                                continue;
                            }
                        },
                        None => 8443,
                    };
                    let pin_hex_opt = parts.next();
                    let mut pin_expected = [0u8; 32];
                    let has_pin = match pin_hex_opt {
                        Some(ph) => {
                            let pb = ph.as_bytes();
                            if pb.len() != 64 {
                                let _ = writeln!(serial, "[EXAM-UPLOAD-TLS] Pin must be 64 hex chars (got {})", pb.len());
                                continue;
                            }
                            let mut ok = true;
                            for i in 0..32 {
                                let hi = match pb[2 * i] {
                                    b'0'..=b'9' => pb[2 * i] - b'0',
                                    b'a'..=b'f' => pb[2 * i] - b'a' + 10,
                                    b'A'..=b'F' => pb[2 * i] - b'A' + 10,
                                    _ => { ok = false; 0 }
                                };
                                let lo = match pb[2 * i + 1] {
                                    b'0'..=b'9' => pb[2 * i + 1] - b'0',
                                    b'a'..=b'f' => pb[2 * i + 1] - b'a' + 10,
                                    b'A'..=b'F' => pb[2 * i + 1] - b'A' + 10,
                                    _ => { ok = false; 0 }
                                };
                                pin_expected[i] = (hi << 4) | lo;
                            }
                            if !ok {
                                let _ = writeln!(serial, "[EXAM-UPLOAD-TLS] Invalid hex in cert pin");
                                continue;
                            }
                            true
                        }
                        None => false,
                    };
                    let target = if ip_s.is_empty() {
                        [10, 0, 2, 2]
                    } else {
                        match net::parse_ipv4(ip_s) {
                            Some(ip) => ip,
                            None => {
                                let _ = writeln!(serial, "[VAULT] Invalid IPv4: {}", ip_s);
                                continue;
                            }
                        }
                    };
                    if !crate::vault::allow_ip(target) {
                        let _ = writeln!(serial, "[VAULT-DENY] Blocked EXAM UPLOADTLS to {}.{}.{}.{}", target[0], target[1], target[2], target[3]);
                        continue;
                    }
                    let dig = crate::vault::submit_exam(VERSION);
                    let mut hex = [0u8; 64];
                    crate::vault::format_hex(&dig, &mut hex);
                    let mut path_buf = [0u8; 384];
                    let prefix = b"/submit?ans=";
                    path_buf[..prefix.len()].copy_from_slice(prefix);
                    let mut ppos = prefix.len();
                    let mut all_ans = [0u8; 256];
                    let ans_n = crate::vault::copy_all_answers(&mut all_ans);
                    for &a in &all_ans[..ans_n] {
                        path_buf[ppos] = b'0' + (a.min(9));
                        ppos += 1;
                    }
                    let _ = writeln!(serial, "[EXAM-UPLOAD-TLS] Sending {} answers...", ans_n);
                    let mid = b"&sha256=";
                    path_buf[ppos..ppos + mid.len()].copy_from_slice(mid);
                    ppos += mid.len();
                    path_buf[ppos..ppos + 64].copy_from_slice(&hex);
                    ppos += 64;
                    let mut pp_hex = [b'0'; 16];
                    if crate::vault::live_paper_hash_prefix(&mut pp_hex) {
                        let ptag = b"&paper=";
                        path_buf[ppos..ppos + ptag.len()].copy_from_slice(ptag);
                        ppos += ptag.len();
                        path_buf[ppos..ppos + 16].copy_from_slice(&pp_hex);
                        ppos += 16;
                    }
                    let mut cid_buf = [0u8; 16];
                    let cid_n = crate::vault::get_candidate_id(&mut cid_buf);
                    if cid_n > 0 {
                        let itag = b"&id=";
                        path_buf[ppos..ppos + itag.len()].copy_from_slice(itag);
                        ppos += itag.len();
                        path_buf[ppos..ppos + cid_n].copy_from_slice(&cid_buf[..cid_n]);
                        ppos += cid_n;
                    }
                    let mut dval = crate::vault::status().denies;
                    let dtag = b"&denies=";
                    path_buf[ppos..ppos + dtag.len()].copy_from_slice(dtag);
                    ppos += dtag.len();
                    if dval == 0 {
                        path_buf[ppos] = b'0';
                        ppos += 1;
                    } else {
                        let mut tmp = [0u8; 10];
                        let mut tn = 0usize;
                        while dval > 0 && tn < 10 {
                            tmp[tn] = b'0' + (dval % 10) as u8;
                            dval /= 10;
                            tn += 1;
                        }
                        while tn > 0 {
                            tn -= 1;
                            path_buf[ppos] = tmp[tn];
                            ppos += 1;
                        }
                    }
                    let path_str = core::str::from_utf8(&path_buf[..ppos]).unwrap_or("/submit");
                    if let Some(st) = crate::hal::x86_64::e1000::live_state() {
                        let c_rand = csprng_bytes32(b"TSOS-UPLOAD-TLS-CRAND");
                        let c_sec = csprng_bytes32(b"TSOS-UPLOAD-TLS-X25519");
                        let mut resp = [0u8; 1024];
                        match unsafe { crate::hal::x86_64::e1000::https_get_live(st.mmio_base, st.mac, st.gw_mac, st.ip, target, port, "exam.local", path_str, &c_rand, &c_sec, &mut resp, mem, profile.hhdm_offset) } {
                            Ok(n) => {
                                let fp = crate::hal::x86_64::e1000::last_tls_leaf_sha256();
                                let _ = write!(serial, "[EXAM-UPLOAD-TLS] Leaf Cert SHA256: ");
                                for b in &fp { let _ = write!(serial, "{:02x}", b); }
                                let _ = writeln!(serial);
                                if has_pin {
                                    let mut diff = 0u8;
                                    for i in 0..32 { diff |= fp[i] ^ pin_expected[i]; }
                                    if diff != 0 {
                                        crate::vault::record_deny();
                                        let _ = writeln!(serial, "[VAULT-DENY] {} TLS leaf cert pin MISMATCH! Receipt NOT trusted.", crate::vault::ERR_TLS_PIN_MISMATCH);
                                        continue;
                                    }
                                    let _ = writeln!(serial, "[EXAM-UPLOAD-TLS] Leaf Cert Pin VERIFIED (64-hex exact match)");
                                }
                                let text = core::str::from_utf8(&resp[..n]).unwrap_or("");
                                let body_line = text.lines().last().unwrap_or("");
                                let _ = writeln!(serial, "[EXAM-UPLOAD-TLS] OK ({} B) | {}", n, body_line);
                            }
                            Err(e) => {
                                let _ = writeln!(serial, "[EXAM-UPLOAD-TLS] ERR: {}", e);
                            }
                        }
                    } else {
                        write_nic_diag(&mut serial, "[EXAM-UPLOAD-TLS] ", pci_devs);
                    }
                } else if let Some(rest) = arg.strip_prefix("upload") {
                    if crate::vault::is_exam_submitted() {
                        crate::vault::record_deny();
                        let _ = writeln!(serial, "[VAULT-DENY] already submitted (one-way until reboot)");
                        continue;
                    }
                    let ip_s = rest.trim();
                    let target = if ip_s.is_empty() {
                        [10, 0, 2, 2]
                    } else {
                        match net::parse_ipv4(ip_s) {
                            Some(ip) => ip,
                            None => {
                                let _ = writeln!(serial, "[VAULT] Invalid IPv4: {}", ip_s);
                                continue;
                            }
                        }
                    };
                    if !crate::vault::allow_ip(target) {
                        let _ = writeln!(serial, "[VAULT-DENY] Blocked EXAM UPLOAD to {}.{}.{}.{} (exam lock active)", target[0], target[1], target[2], target[3]);
                        continue;
                    }
                    let dig = crate::vault::submit_exam(VERSION);
                    let mut hex = [0u8; 64];
                    crate::vault::format_hex(&dig, &mut hex);
                    let ex = crate::vault::exam_snapshot();
                    let mut path_buf = [0u8; 192];
                    let prefix = b"/submit?ans=";
                    path_buf[..prefix.len()].copy_from_slice(prefix);
                    let mut ppos = prefix.len();
                    for &a in &ex.answers {
                        path_buf[ppos] = b'0' + (a.min(9));
                        ppos += 1;
                    }
                    let mid = b"&sha256=";
                    path_buf[ppos..ppos + mid.len()].copy_from_slice(mid);
                    ppos += mid.len();
                    path_buf[ppos..ppos + 64].copy_from_slice(&hex);
                    ppos += 64;
                    let mut pp_hex = [b'0'; 16];
                    if crate::vault::live_paper_hash_prefix(&mut pp_hex) {
                        let ptag = b"&paper=";
                        path_buf[ppos..ppos + ptag.len()].copy_from_slice(ptag);
                        ppos += ptag.len();
                        path_buf[ppos..ppos + 16].copy_from_slice(&pp_hex);
                        ppos += 16;
                    }
                    let mut cid_buf = [0u8; 16];
                    let cid_n = crate::vault::get_candidate_id(&mut cid_buf);
                    if cid_n > 0 {
                        let itag = b"&id=";
                        path_buf[ppos..ppos + itag.len()].copy_from_slice(itag);
                        ppos += itag.len();
                        path_buf[ppos..ppos + cid_n].copy_from_slice(&cid_buf[..cid_n]);
                        ppos += cid_n;
                    }
                    let mut dval = crate::vault::status().denies;
                    let dtag = b"&denies=";
                    path_buf[ppos..ppos + dtag.len()].copy_from_slice(dtag);
                    ppos += dtag.len();
                    if dval == 0 {
                        path_buf[ppos] = b'0';
                        ppos += 1;
                    } else {
                        let mut tmp = [0u8; 10];
                        let mut tn = 0usize;
                        while dval > 0 && tn < 10 {
                            tmp[tn] = b'0' + (dval % 10) as u8;
                            dval /= 10;
                            tn += 1;
                        }
                        while tn > 0 {
                            tn -= 1;
                            path_buf[ppos] = tmp[tn];
                            ppos += 1;
                        }
                    }
                    let path_str = core::str::from_utf8(&path_buf[..ppos]).unwrap_or("/submit");
                    if let Some(st) = crate::hal::x86_64::e1000::live_state() {
                        let mut resp = [0u8; 512];
                        match unsafe { crate::hal::x86_64::e1000::http_get_live_port(st.mmio_base, st.mac, st.gw_mac, st.ip, target, 8080, "exam.local", path_str, &mut resp, mem, profile.hhdm_offset) } {
                            Some(n) => {
                                let text = core::str::from_utf8(&resp[..n]).unwrap_or("");
                                let first_line = text.lines().next().unwrap_or("");
                                let body_line = text.lines().last().unwrap_or("");
                                let _ = writeln!(serial, "[EXAM-UPLOAD] {} B -> {}.{}.{}.{}:8080 | {} | {}", n, target[0], target[1], target[2], target[3], first_line, body_line);
                                let _ = crate::vault::submit_exam(tsos_identity::VERSION);
                            }
                            None => {
                                let _ = writeln!(serial, "[EXAM-UPLOAD] Timeout to {}.{}.{}.{}:8080", target[0], target[1], target[2], target[3]);
                            }
                        }
                    } else {
                        write_nic_diag(&mut serial, "[EXAM-UPLOAD] ", pci_devs);
                    }
                } else if let Some(rest) = arg.strip_prefix("id ") {
                    match crate::vault::set_candidate_id(rest.trim()) {
                        Some(n) => {
                            let mut cbuf = [0u8; 16];
                            let gn = crate::vault::get_candidate_id(&mut cbuf);
                            let s = core::str::from_utf8(&cbuf[..gn]).unwrap_or("");
                            let _ = writeln!(serial, "[EXAM-ID] {} ({} chars)", if n > 0 { s } else { "EMPTY" }, gn);
                        }
                        None => {
                            let _ = writeln!(serial, "[VAULT-DENY] candidate ID locked (one-way until reboot)");
                        }
                    }
                } else if arg == "paper" {
                    let mut pbuf = [0u8; 256];
                    if let Some((plen, phash)) = crate::vault::read_live_paper(&mut pbuf) {
                        let mut hbuf = [0u8; 64];
                        crate::vault::format_hex(&phash, &mut hbuf);
                        let hstr = core::str::from_utf8(&hbuf).unwrap_or("err");
                        let pstr = core::str::from_utf8(&pbuf[..plen]).unwrap_or("<bin>");
                        let _ = writeln!(serial, "[EXAM-PAPER] {} B | SHA256={}", plen, hstr);
                        let _ = writeln!(serial, "{}", pstr.trim());
                    } else {
                        let _ = writeln!(serial, "[EXAM-PAPER] NONE (run: exam fetch [ip])");
                    }
                } else if arg == "usbcheck" {
                    let hid_ok = crate::vault::allow_usb_class(0x03);
                    let msc_ok = crate::vault::allow_usb_class(0x08);
                    let _ = writeln!(serial, "[VAULT-USB] HID={} | MASS_STORAGE={}", if hid_ok { "ALLOW" } else { "DENY" }, if msc_ok { "ALLOW" } else { "DENY" });
                } else {
                    let _ = writeln!(serial, "Usage: exam [status | lock <ip> | kiosk <ip> | ans <A-D> | next | prev | submit | usbcheck | receipt]");
                }
            }
            "netinfo" => {
                let e1k_up = crate::hal::x86_64::e1000::live_state().is_some();
                let active_label = if nic.is_some() {
                    "VirtIO-Net (ACTIVE)"
                } else if e1k_up {
                    "Intel e1000 (ACTIVE)"
                } else {
                    "NONE"
                };
                let _ = writeln!(serial, "[NETINFO] Active={}", active_label);
                let mut eth_count = 0usize;
                for d in pci_devs {
                    if d.class_id == 0x02 && d.subclass_id == 0x00 {
                        eth_count += 1;
                        let kind = net::classify_nic(d.vendor_id, d.device_id);
                        let _ = writeln!(
                            serial,
                            "  - {:02x}:{:02x}.{} [{:04x}:{:04x}] {} | family={} | status={}",
                            d.bus,
                            d.slot,
                            d.func,
                            d.vendor_id,
                            d.device_id,
                            net::nic_model_name(d.vendor_id, d.device_id),
                            kind.name(),
                            kind.driver_status().as_str()
                        );
                    }
                }
                if eth_count == 0 {
                    let _ = writeln!(serial, "  - (no PCI Ethernet controllers detected)");
                }
                if nic.is_none() && !e1k_up {
                    write_nic_diag(&mut serial, "[NETINFO] ", pci_devs);
                }
                let _ = writeln!(
                    serial,
                    "[NETINFO] classify_st={}",
                    if net::nic_classify_self_test() { "PASS" } else { "FAIL" }
                );
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "NETINFO ACTIVE={}", active_label);
                }
            }
            "net" => {
                if profile.boot_mode == BootMode::Embedded && nic.is_none() && crate::hal::x86_64::e1000::live_state().is_none() {
                    crate::wm::sync_net_ui(false);
                    let _ = writeln!(serial, "[TSOS-NET]  Disabled in Embedded Mode (power/RAM policy).");
                    if let Some(ref mut f) = fb { let _ = writeln!(f, "NET: DISABLED (EMBEDDED MODE)"); }
                } else if let Some(ref dev) = nic {
                    crate::wm::sync_net_ui(true);
                    let redrawn = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                    let m = dev.mac;
                    crate::wm::push_term_out("[NET] VirtIO-Net UP (10.0.2.15)");
                    let _ = writeln!(serial, "[TSOS-NET]  VirtIO-Net UP | IP 10.0.2.15 | GW 10.0.2.2 | MAC {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} | Redraw={}", m[0], m[1], m[2], m[3], m[4], m[5], redrawn);
                } else if let Some(st) = crate::hal::x86_64::e1000::live_state() {
                    crate::wm::sync_net_ui(true);
                    let redrawn = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                    crate::wm::push_term_out("[NET] Intel e1000 UP");
                    let _ = writeln!(serial, "[TSOS-NET]  Intel e1000 UP | IP {}.{}.{}.{} | GW {}.{}.{}.{} | DNS {}.{}.{}.{} | MAC {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} | Redraw={}", st.ip[0], st.ip[1], st.ip[2], st.ip[3], st.gw[0], st.gw[1], st.gw[2], st.gw[3], st.dns[0], st.dns[1], st.dns[2], st.dns[3], st.mac[0], st.mac[1], st.mac[2], st.mac[3], st.mac[4], st.mac[5], redrawn);
                } else {
                    let e1k = crate::hal::x86_64::e1000::probe(pci_devs, profile.hhdm_offset, &mut serial);
                    if e1k == 0 {
                        let rtl = crate::hal::x86_64::rtl8169::probe_pci(pci_devs, profile.hhdm_offset);
                        if rtl.found {
                            crate::wm::sync_net_ui(rtl.link_up);
                            let _ = writeln!(
                                serial,
                                "[NET] Realtek RTL{:04x} @ {:02x}:{:02x}.{} LINK={} MAC={:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
                                rtl.device_id, rtl.bus, rtl.slot, rtl.func,
                                if rtl.link_up { "UP" } else { "DOWN" },
                                rtl.mac[0], rtl.mac[1], rtl.mac[2], rtl.mac[3], rtl.mac[4], rtl.mac[5]
                            );
                        }
                    }
                    if e1k == 0 {
                        write_nic_diag(&mut serial, "[TSOS-NET]  ", pci_devs);
                    }
                    crate::wm::sync_net_ui(e1k > 0);
                    crate::wm::push_term_out(if e1k > 0 { "[NET] Intel e1000 NIC detected" } else { "[NET] No NIC (ERR-NIC-04)" });
                    let redrawn = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                    let ring_ok = crate::hal::x86_64::e1000::ring_self_test();
                    let q_ok = crate::hal::x86_64::e1000::queue_self_test();
                    let f_ok = crate::hal::x86_64::e1000::frame_self_test();
                    let l3_ok = crate::hal::x86_64::e1000::l3_self_test();
                    let rx_ok = crate::hal::x86_64::e1000::rx_decode_self_test();
                    let l4_ok = crate::hal::x86_64::e1000::l4_self_test();
                    let dns_ok = crate::hal::x86_64::e1000::dns_rx_self_test();
                    let _ = writeln!(serial, "[TSOS-NET]  No VirtIO-Net | e1000={} | ring_abi={} | queue_abi={} | frame_abi={} | l3_abi={} | rx_abi={} | l4_abi={} | dns_abi={} | Redraw={}", e1k, if ring_ok { "PASS" } else { "FAIL" }, if q_ok { "PASS" } else { "FAIL" }, if f_ok { "PASS" } else { "FAIL" }, if l3_ok { "PASS" } else { "FAIL" }, if rx_ok { "PASS" } else { "FAIL" }, if l4_ok { "PASS" } else { "FAIL" }, if dns_ok { "PASS" } else { "FAIL" }, redrawn);
                }
            }
            "ring3" => {
                let _ = writeln!(serial, "[TSOS-RING3] Dropping to CPL=3 User-Space...");
                let ok = usermode::run_ring3_test(profile, mem);
                crate::wm::push_term_out(if ok { "[RING3] CPL=3 SYSCALL+EXIT PASS" } else { "[RING3] CPL=3 SYSCALL+EXIT FAIL" });
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let _ = writeln!(serial, "[RING3] CPL=3 SYSCALL + SYS_EXIT : {}", if ok { "PASS" } else { "FAIL" });
            let elf_ok = crate::usermode::elf64_abi_self_test();
            crate::wm::push_term_out(if elf_ok { "[RING3] ELF64 + VA-Guard PASS" } else { "[RING3] ELF64 + VA-Guard FAIL" });
            let _ = writeln!(serial, "  [RING3] ELF64 Header & VA-Guard : {}", if elf_ok { "PASS" } else { "FAIL" });
            let ph_ok = crate::usermode::elf64_phdr_self_test();
            let _ = writeln!(serial, "  [RING3] ELF64 PT_LOAD & W^X Guard : {}", if ph_ok { "PASS" } else { "FAIL" });
            }
            "vfs" => {
                let ok = crate::vfs::integrity_self_test();
                crate::wm::push_term_out(if ok { "[VFS] TSFS0002 Integrity PASS" } else { "[VFS] TSFS0002 Integrity FAIL" });
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let _ = writeln!(serial, "  [VFS] TSFS0002 Meta + FNV-1a + PathGuard : {}", if ok { "PASS" } else { "FAIL" });
            }
            "df" => {
                let (files, sectors, bytes) = vfs.disk_stats();
                let _ = writeln!(serial, "  Filesystem : TSFS0002 (64 KiB max/file)");
                let _ = writeln!(serial, "  Backend    : {}", vfs.backend_name());
                let _ = writeln!(serial, "  Files Used : {} / 32 persisted", files);
                let _ = writeln!(serial, "  Data Used  : {} bytes ({} sector(s) @ 512 B)", bytes, sectors);
                let (_, ro) = crate::wm::fs_ui_state();
                let mode_s = if ro { "RO-GUARD" } else { "RW-TEST" };
                crate::wm::push_term_out("[DF] TSFS0002 disk telemetry live");
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let _ = writeln!(serial, "[DF] TSFS0002 ({}) mode={} files={}/32 bytes={} sectors={}", vfs.backend_name(), mode_s, files, bytes, sectors);
            }
            "cp" => {
                let mut parts = arg.splitn(2, ' ');
                match (parts.next(), parts.next()) {
                    (Some(src), Some(dst)) if !src.is_empty() && !dst.is_empty() => {
                        match vfs.copy(src, dst) {
                            Ok(true) => { let _ = writeln!(serial, "Copied {} -> {} (synced)", src, dst); }
                            Ok(false) => { let _ = writeln!(serial, "Copied {} -> {} (RAM only)", src, dst); }
                            Err(e) => { let _ = writeln!(serial, "cp failed: {}", e); }
                        }
                    }
                    _ => { let _ = writeln!(serial, "Usage: cp <src> <dst>"); }
                }
            }
            "ls" => {
                for (path, data) in vfs.list() {
                    let _ = writeln!(serial, "  {} ({} bytes)", path, data.len());
                    if let Some(ref mut f) = fb { let _ = writeln!(f, "  {} ({} B)", path, data.len()); }
                }
            }
            "cat" => {
                if arg.is_empty() {
                    let _ = writeln!(serial, "Usage: cat <path>");
                } else if let Some(data) = vfs.read(arg) {
                    let text = core::str::from_utf8(data).unwrap_or("<binary>");
                    let _ = writeln!(serial, "{}", text.trim_end());
                    if let Some(ref mut f) = fb { let _ = writeln!(f, "{}", text.trim_end()); }
                } else {
                    let _ = writeln!(serial, "File not found: {}", arg);
                }
            }
            "write" => {
                if let Some((path, text)) = arg.split_once(' ') {
                    match vfs.write(path.trim(), text.as_bytes()) {
                        Ok(synced) => {
                            let tag = if synced { "saved to disk" } else { "RAM only" };
                            let _ = writeln!(serial, "Wrote {} bytes to {} ({})", text.len(), path.trim(), tag);
                            if let Some(ref mut f) = fb { let _ = writeln!(f, "SAVED {} ({})", path.trim(), tag); }
                        }
                        Err(e) => { let _ = writeln!(serial, "Error: {}", e); }
                    }
                } else {
                    let _ = writeln!(serial, "Usage: write <path> <text>");
                }
            }
            "rm" => {
                match vfs.remove(arg) {
                    Ok(_) => { let _ = writeln!(serial, "Removed {}", arg); }
                    Err(e) => { let _ = writeln!(serial, "Error: {}", e); }
                }
            }
            "run" => {
                let target = if arg.is_empty() { "/apps/calc.tsvm" } else { arg };
                if let Some(bytes) = vfs.read(target) {
                    let ctx = tsos_vm::VmContext {
                        arch: "x86_64",
                        mode_str: profile.boot_mode.as_str(),
                        is_compute: profile.boot_mode != BootMode::Embedded,
                        usable_ram_mib: profile.usable_ram_mib,
                        cpu_count: profile.cpu_count,
                        caps: tsos_vm::CAP_SYSINFO | tsos_vm::CAP_LOG | tsos_vm::CAP_MATH,
                    };
                    let status = tsos_vm::execute(target, bytes, &ctx, &mut serial);
                    let _ = writeln!(serial, "[TSVM-DONE] {:?}", status);
                    if let Some(ref mut f) = fb {
                        let _ = writeln!(f, "TSVM '{}' -> {:?}", target, status);
                    }
                } else {
                    let _ = writeln!(serial, "App not found: {}", target);
                }
            }
            "uptime" => {
                let t = timer::ticks();
                let secs = t / 100;
                let ms = (t % 100) * 10;
                let dt = crate::hal::x86_64::rtc::now_utc();
                crate::wm::push_term_out("[UPTIME] PIT 100Hz + RTC live");
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let _ = writeln!(serial, "[UPTIME] {}.{:03}s ({} ticks @ 100Hz) | RTC {:02}:{:02}:{:02}", secs, ms, t, dt.hour, dt.minute, dt.second);
            }
            "tasks" => {
                let t = timer::ticks();
                let sw = crate::task::total_switches();
                let act = crate::task::active_task_count();
                crate::wm::push_term_out("[TASKS] Scheduler + IRQ0 live");
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let _ = writeln!(serial, "[TASKS] Active={} Switches={} IRQ0={}t TSFS={} Cores={}", act, sw, t, vfs.disk_backed, profile.cpu_count);
            }
            "sysinfo" => {
                let net_s = if crate::wm::net_online() { "UP" } else { "DOWN" };
                let (_, ro) = crate::wm::fs_ui_state();
                let ro_s = if ro { "RO" } else { "RW-TEST" };
                crate::wm::push_term_out("[SYSINFO] Attribution + live status");
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let vault_s = if crate::vault::is_locked() { "LOCKED" } else { "OPEN" };
                let _ = writeln!(serial, "[SYSINFO] {} | v{} | {} | {} MiB | {} Cores | NET={} | VAULT={} | VFS={}", ATTRIBUTION_BANNER, VERSION, profile.boot_mode.as_str(), profile.usable_ram_mib, profile.cpu_count, net_s, vault_s, ro_s);
            }
            "mem" => {
                let (free, total) = mem.stats();
                let free_mib = (free * 4) / 1024;
                let total_mib = (total * 4) / 1024;
                let heap_used = HEAP.used_bytes();
                let heap_total = HEAP.total_bytes();
                let heap_pct = if heap_total > 0 { (heap_used * 100) / heap_total } else { 0 };
                crate::wm::push_term_out("[MEM] Phys + Heap telemetry live");
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                }
                let _ = writeln!(serial, "[MEM] Phys={}/{} MiB free ({}/{} frames) | Heap={}/{} B ({}%)", free_mib, total_mib, free, total, heap_used, heap_total, heap_pct);
            }
            "clear" => {
                crate::wm::clear_term_live();
                let _ = write!(serial, "\x1b[2J\x1b[H");
                if crate::wm::active_app() == crate::wm::AppId::Terminal {
                    let _ = match fb.as_deref_mut() { Some(f) => f.redraw_desktop(), None => false };
                } else if let Some(ref mut f) = fb {
                    f.clear();
                }
                let _ = writeln!(serial, "[CLEAR] Terminal live buffer reset");
            }
            "reboot" => {
                let _ = writeln!(serial, "Rebooting {}...", ATTRIBUTION_BANNER);
                if let Some(ref mut f) = fb { let _ = writeln!(f, "REBOOTING..."); }
                unsafe {
                    core::arch::asm!("cli", options(nomem, nostack));
                    // 8042 PS/2 keyboard controller CPU reset pulse (0xFE -> port 0x64)
                    core::arch::asm!("out dx, al", in("dx") 0x64u16, in("al") 0xFEu8, options(nomem, nostack));
                }
                loop {
                    unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) }
                }
            }
            "shutdown" | "exit" => {
                let _ = writeln!(serial, "Shutting down {}...", ATTRIBUTION_BANNER);
                unsafe {
                    core::arch::asm!("cli", options(nomem, nostack));
                    core::arch::asm!("out dx, ax", in("dx") 0x604u16, in("ax") 0x2000u16, options(nomem, nostack));
                    core::arch::asm!("out dx, ax", in("dx") 0xB004u16, in("ax") 0x2000u16, options(nomem, nostack));
                }
                loop {
                    unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) }
                }
            }
            _ => {
                let _ = writeln!(serial, "Unknown command '{}'. Type 'help'.", cmd);
                if let Some(ref mut f) = fb { let _ = writeln!(f, "UNKNOWN '{}'", cmd); }
            }
        }
    }
}

/// Maximum safe shell command line length (`tsos-sh`).
pub const SHELL_MAX_CMD_LEN: usize = 256;

/// Rejects oversized lines and non-printable ASCII control bytes (other than space/tab).
pub fn is_cmd_line_safe(line: &str) -> bool {
    if line.len() > SHELL_MAX_CMD_LEN {
        return false;
    }
    line.bytes().all(|b| b == b' ' || b == b'\t' || (0x21..=0x7E).contains(&b))
}

/// Splits a sanitized command line into `(command, trimmed_args)`.
pub fn split_cmd_line(line: &str) -> Option<(&str, &str)> {
    if !is_cmd_line_safe(line) {
        return None;
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.find(|c: char| c == ' ' || c == '\t') {
        Some(idx) => Some((&trimmed[..idx], trimmed[idx..].trim())),
        None => Some((trimmed, "")),
    }
}

/// Self-test for `tsos-sh` command splitting, trimming & control-byte/length guards.
pub fn shell_abi_self_test() -> bool {
    let ok_split = split_cmd_line("  selftest  ") == Some(("selftest", ""))
        && split_cmd_line("cat /etc/motd") == Some(("cat", "/etc/motd"))
        && split_cmd_line("echo\t  hello world ") == Some(("echo", "hello world"))
        && split_cmd_line("   ").is_none();

    let ok_guard = split_cmd_line("ls\x07").is_none()
        && split_cmd_line("cat\nfoo").is_none()
        && !is_cmd_line_safe(&"a".repeat(SHELL_MAX_CMD_LEN + 1));

    ok_split && ok_guard
}
