#![allow(dead_code)]
//! Central hardware-agnostic Input Event Queue (Phase 4 — Traksha OS / TSOS).
//! Developed by Tattvashila Labs — clean-room `#![no_std]` Rust.

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const QUEUE_CAP: usize = 64;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum InputSource {
    Ps2,
    UsbHid,
    SelfTest,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub usage: u8,
    pub ascii: u8,
    pub pressed: bool,
    pub mods: u8,
    pub source: InputSource,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct MouseEvent {
    pub dx: i16,
    pub dy: i16,
    pub buttons: u8,
    pub source: InputSource,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum InputEvent {
    Key(KeyEvent),
    Mouse(MouseEvent),
}

const EMPTY_KEY: KeyEvent = KeyEvent {
    usage: 0,
    ascii: 0,
    pressed: false,
    mods: 0,
    source: InputSource::Ps2,
};

// Simple lock-free guard for single-producer/consumer kernel boot & poll loop.
static LOCK: AtomicBool = AtomicBool::new(false);
static HEAD: AtomicUsize = AtomicUsize::new(0);
static TAIL: AtomicUsize = AtomicUsize::new(0);
static TOTAL_PUSHED: AtomicUsize = AtomicUsize::new(0);
static mut RING: [InputEvent; QUEUE_CAP] = [InputEvent::Key(EMPTY_KEY); QUEUE_CAP];

#[inline]
fn lock() {
    while LOCK
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }
}

#[inline]
fn unlock() {
    LOCK.store(false, Ordering::Release);
}

pub fn push(ev: InputEvent) -> bool {
    lock();
    let head = HEAD.load(Ordering::Relaxed);
    let tail = TAIL.load(Ordering::Relaxed);
    let next = (head + 1) % QUEUE_CAP;
    let ok = if next != tail {
        unsafe {
            RING[head] = ev;
        }
        HEAD.store(next, Ordering::Relaxed);
        TOTAL_PUSHED.fetch_add(1, Ordering::Relaxed);
        true
    } else {
        false
    };
    unlock();
    ok
}

pub fn push_key(usage: u8, ascii: u8, pressed: bool, mods: u8, source: InputSource) -> bool {
    push(InputEvent::Key(KeyEvent {
        usage,
        ascii,
        pressed,
        mods,
        source,
    }))
}

pub fn push_mouse(dx: i16, dy: i16, buttons: u8, source: InputSource) -> bool {
    push(InputEvent::Mouse(MouseEvent {
        dx,
        dy,
        buttons,
        source,
    }))
}

pub fn pop() -> Option<InputEvent> {
    lock();
    let head = HEAD.load(Ordering::Relaxed);
    let tail = TAIL.load(Ordering::Relaxed);
    let ev = if head != tail {
        let item = unsafe { RING[tail] };
        TAIL.store((tail + 1) % QUEUE_CAP, Ordering::Relaxed);
        Some(item)
    } else {
        None
    };
    unlock();
    ev
}

pub fn stats() -> (usize, usize) {
    lock();
    let head = HEAD.load(Ordering::Relaxed);
    let tail = TAIL.load(Ordering::Relaxed);
    let queued = (head + QUEUE_CAP - tail) % QUEUE_CAP;
    let total = TOTAL_PUSHED.load(Ordering::Relaxed);
    unlock();
    (queued, total)
}

/// Clean-room USB HID Boot Protocol Keyboard usage ID -> ASCII mapper.
/// Reference: USB HID Usage Tables (Keyboard/Keypad Page 0x07).
pub fn hid_usage_to_ascii(usage: u8, shift: bool) -> u8 {
    match usage {
        0x04..=0x1D => {
            let base = b'a' + (usage - 0x04);
            if shift { base - 32 } else { base }
        }
        0x1E => if shift { b'!' } else { b'1' },
        0x1F => if shift { b'@' } else { b'2' },
        0x20 => if shift { b'#' } else { b'3' },
        0x21 => if shift { b'$' } else { b'4' },
        0x22 => if shift { b'%' } else { b'5' },
        0x23 => if shift { b'^' } else { b'6' },
        0x24 => if shift { b'&' } else { b'7' },
        0x25 => if shift { b'*' } else { b'8' },
        0x26 => if shift { b'(' } else { b'9' },
        0x27 => if shift { b')' } else { b'0' },
        0x28 => b'\n', // Enter
        0x29 => 0x1B,  // Esc
        0x2A => 0x08,  // Backspace
        0x2B => b'\t', // Tab
        0x2C => b' ',  // Space
        0x2D => if shift { b'_' } else { b'-' },
        0x2E => if shift { b'+' } else { b'=' },
        0x2F => if shift { b'{' } else { b'[' },
        0x30 => if shift { b'}' } else { b']' },
        0x31 => if shift { b'|' } else { b'\\' },
        0x33 => if shift { b':' } else { b';' },
        0x34 => if shift { b'"' } else { b'\'' },
        0x35 => if shift { b'~' } else { b'`' },
        0x36 => if shift { b'<' } else { b',' },
        0x37 => if shift { b'>' } else { b'.' },
        0x38 => if shift { b'?' } else { b'/' },
        _ => 0,
    }
}

/// Pure self-test verifying ring buffer push/pop and HID Boot keyboard decoding.
pub fn self_test() -> bool {
    let a_lo = hid_usage_to_ascii(0x04, false);
    let a_hi = hid_usage_to_ascii(0x04, true);
    let enter = hid_usage_to_ascii(0x28, false);
    if a_lo != b'a' || a_hi != b'A' || enter != b'\n' {
        return false;
    }
    if !push_key(0x04, a_hi, true, 0x02, InputSource::SelfTest) {
        return false;
    }
    match pop() {
        Some(InputEvent::Key(k)) => k.usage == 0x04 && k.ascii == b'A' && k.pressed,
        _ => false,
    }
}

/// Decode a standard USB HID Boot Protocol Mouse report (3+ bytes: buttons, dx, dy).
pub fn decode_boot_mouse_report(report: &[u8]) -> Option<MouseEvent> {
    if report.len() < 3 {
        return None;
    }
    Some(MouseEvent {
        buttons: report[0] & 0x07,
        dx: (report[1] as i8) as i16,
        dy: (report[2] as i8) as i16,
        source: InputSource::UsbHid,
    })
}

pub fn push_boot_mouse_report(report: &[u8]) -> bool {
    match decode_boot_mouse_report(report) {
        Some(m) => push_mouse(m.dx, m.dy, m.buttons, m.source),
        None => false,
    }
}

pub fn mouse_self_test() -> bool {
    // Left-click down (0x01), dx=+12 (0x0C), dy=-5 (0xFB)
    let sample = [0x01u8, 0x0Cu8, 0xFBu8];
    let ok_dec = match decode_boot_mouse_report(&sample) {
        Some(m) => m.buttons == 1 && m.dx == 12 && m.dy == -5,
        None => false,
    };
    let ok_short = decode_boot_mouse_report(&[0x00, 0x01]).is_none();
    let ok_push = push_boot_mouse_report(&sample);
    let ok_pop = match pop() {
        Some(InputEvent::Mouse(m)) => m.buttons == 1 && m.dx == 12 && m.dy == -5,
        _ => false,
    };
    ok_dec && ok_short && ok_push && ok_pop
}

/// Standard USB HID Boot Keyboard modifier bits & ErrorRollOver usage code.
pub const HID_MOD_LCTRL: u8 = 1 << 0;
pub const HID_MOD_LSHIFT: u8 = 1 << 1;
pub const HID_MOD_RSHIFT: u8 = 1 << 5;
pub const HID_ERR_ROLLOVER: u8 = 0x01;

/// Single key edge transition produced by diffing two 8-byte HID boot keyboard reports.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HidKeyTransition {
    pub usage: u8,
    pub ascii: u8,
    pub pressed: bool,
    pub mods: u8,
}

impl HidKeyTransition {
    pub const fn empty() -> Self {
        Self { usage: 0, ascii: 0, pressed: false, mods: 0 }
    }
}

/// Stateful 6KRO USB HID Boot Keyboard report decoder (`[mods, reserved, k0..k5]`).
#[derive(Clone, Copy)]
pub struct HidBootKbdState {
    pub prev_mods: u8,
    pub prev_keys: [u8; 6],
}

impl HidBootKbdState {
    pub const fn new() -> Self {
        Self { prev_mods: 0, prev_keys: [0u8; 6] }
    }

    /// Diffs `report` against previous state, writing key-up/key-down edges into `out`.
    pub fn decode_report(&mut self, report: &[u8; 8], out: &mut [HidKeyTransition]) -> usize {
        let keys = [report[2], report[3], report[4], report[5], report[6], report[7]];
        // Ignore USB HID ErrorRollOver (0x01) phantom reports without dropping active keys
        if keys.iter().any(|&k| k == HID_ERR_ROLLOVER) {
            return 0;
        }
        let mods = report[0];
        let prev_shift = (self.prev_mods & (HID_MOD_LSHIFT | HID_MOD_RSHIFT)) != 0;
        let curr_shift = (mods & (HID_MOD_LSHIFT | HID_MOD_RSHIFT)) != 0;
        let mut count = 0usize;

        for &pk in &self.prev_keys {
            if pk != 0 && !keys.iter().any(|&k| k == pk) && count < out.len() {
                out[count] = HidKeyTransition {
                    usage: pk,
                    ascii: hid_usage_to_ascii(pk, prev_shift),
                    pressed: false,
                    mods,
                };
                count += 1;
            }
        }
        for &ck in &keys {
            if ck != 0 && !self.prev_keys.iter().any(|&p| p == ck) && count < out.len() {
                out[count] = HidKeyTransition {
                    usage: ck,
                    ascii: hid_usage_to_ascii(ck, curr_shift),
                    pressed: true,
                    mods,
                };
                count += 1;
            }
        }
        self.prev_mods = mods;
        self.prev_keys = keys;
        count
    }
}

/// Self-test for HID Boot Keyboard 6KRO press/hold/release diffing & ErrorRollOver guard.
pub fn kbd_self_test() -> bool {
    let mut state = HidBootKbdState::new();
    let mut edges = [HidKeyTransition::empty(); 12];

    // 1. Shift + 'a' (usage 0x04) -> pressed 'A'
    let r1 = [HID_MOD_LSHIFT, 0, 0x04, 0, 0, 0, 0, 0];
    let n1 = state.decode_report(&r1, &mut edges);
    let ok1 = n1 == 1 && edges[0].pressed && edges[0].ascii == b'A' && edges[0].usage == 0x04;

    // 2. Identical held report -> 0 duplicate edges
    let n2 = state.decode_report(&r1, &mut edges);
    let ok2 = n2 == 0;

    // 3. ErrorRollOver (0x01) -> ignored, active state preserved
    let r_err = [0, 0, HID_ERR_ROLLOVER, HID_ERR_ROLLOVER, HID_ERR_ROLLOVER, 0, 0, 0];
    let n3 = state.decode_report(&r_err, &mut edges);
    let ok3 = n3 == 0 && state.prev_keys[0] == 0x04;

    // 4. Release all keys -> released 'A'
    let r_rel = [0u8; 8];
    let n4 = state.decode_report(&r_rel, &mut edges);
    let ok4 = n4 == 1 && !edges[0].pressed && edges[0].ascii == b'A';

    let _ = HID_MOD_LCTRL;
    ok1 && ok2 && ok3 && ok4
}


/// Zero-alloc 64-key state bitmap backed by `tsos_identity::Bitmap64`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HidKeyBitmap(tsos_identity::Bitmap64);

impl HidKeyBitmap {
    pub const fn new() -> Self {
        Self(tsos_identity::Bitmap64::new())
    }
    pub fn press(&mut self, code: u32) -> bool { self.0.set(code) }
    pub fn release(&mut self, code: u32) -> bool { self.0.clear(code) }
    pub const fn is_down(&self, code: u32) -> bool { self.0.is_set(code) }
}

pub fn input_bitmap_wired_self_test() -> bool {
    let mut b = HidKeyBitmap::new();
    b.press(4) && b.is_down(4) && !b.is_down(5) && b.release(4) && !b.is_down(4) && !b.press(64)
}

/// Packs PS/2 button flags and enqueues a live mouse delta into the central input ring.
pub fn record_ps2_mouse_packet(dx: i16, dy: i16, left: bool, right: bool, middle: bool) -> bool {
    let mut buttons: u8 = 0;
    if left { buttons |= 0x01; }
    if right { buttons |= 0x02; }
    if middle { buttons |= 0x04; }
    push_mouse(dx, dy, buttons, InputSource::Ps2)
}


/// Coalesces consecutive relative mouse movement deltas with saturating `i16` math
/// while flushing immediately whenever button state changes.
pub struct MouseCoalescer {
    dx: i16,
    dy: i16,
    buttons: u8,
    has_motion: bool,
    coalesced: u32,
}

impl MouseCoalescer {
    pub const fn new() -> Self {
        Self { dx: 0, dy: 0, buttons: 0, has_motion: false, coalesced: 0 }
    }

    /// Feeds a mouse sample; returns a flushed `MouseEvent` immediately if buttons changed.
    pub fn push_sample(&mut self, dx: i16, dy: i16, buttons: u8, source: InputSource) -> Option<MouseEvent> {
        if buttons != self.buttons {
            let prev_dx = self.dx;
            let prev_dy = self.dy;
            self.dx = 0;
            self.dy = 0;
            self.has_motion = false;
            self.buttons = buttons;
            return Some(MouseEvent {
                dx: prev_dx.saturating_add(dx),
                dy: prev_dy.saturating_add(dy),
                buttons,
                source,
            });
        }
        if self.has_motion {
            self.coalesced = self.coalesced.saturating_add(1);
        }
        self.dx = self.dx.saturating_add(dx);
        self.dy = self.dy.saturating_add(dy);
        self.has_motion = true;
        None
    }

    pub fn flush(&mut self, source: InputSource) -> Option<MouseEvent> {
        if !self.has_motion {
            return None;
        }
        let ev = MouseEvent { dx: self.dx, dy: self.dy, buttons: self.buttons, source };
        self.dx = 0;
        self.dy = 0;
        self.has_motion = false;
        Some(ev)
    }

    pub const fn coalesced_count(&self) -> u32 { self.coalesced }
}

/// Live self-test verifying delta merging, saturating math, and button-edge flush.
pub fn input_coalescer_self_test() -> bool {
    let mut mc = MouseCoalescer::new();
    let src = InputSource::Ps2;
    let none1 = mc.push_sample(5, -3, 0, src).is_none();
    let none2 = mc.push_sample(10, 8, 0, src).is_none();
    let ok_click = mc.push_sample(2, 1, 1, src)
        == Some(MouseEvent { dx: 17, dy: 6, buttons: 1, source: src });
    let none3 = mc.push_sample(i16::MAX, -10, 1, src).is_none();
    let none4 = mc.push_sample(100, -5, 1, src).is_none();
    let ok_flush = mc.flush(src)
        == Some(MouseEvent { dx: i16::MAX, dy: -15, buttons: 1, source: src })
        && mc.flush(src).is_none()
        && mc.coalesced_count() == 2;
    none1 && none2 && ok_click && none3 && none4 && ok_flush
}


/// Edge detector for 3-bit mouse button state masks (bit0=L, bit1=R, bit2=M).
/// Returns `(pressed_mask, released_mask)` so UI clicks trigger once per transition.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct MouseButtonEdge {
    prev_buttons: u8,
}

impl MouseButtonEdge {
    pub const fn new() -> Self {
        Self { prev_buttons: 0 }
    }

    pub fn update(&mut self, raw_buttons: u8) -> (u8, u8) {
        let cur = raw_buttons & 0x07;
        let pressed = cur & !self.prev_buttons;
        let released = self.prev_buttons & !cur;
        self.prev_buttons = cur;
        (pressed, released)
    }

    pub fn current(&self) -> u8 {
        self.prev_buttons
    }
}

pub fn mouse_button_edge_self_test() -> bool {
    let mut e = MouseButtonEdge::new();
    let ok1 = e.update(0x01) == (0x01, 0x00);
    let ok2 = e.update(0x01) == (0x00, 0x00);
    let ok3 = e.update(0x03) == (0x02, 0x00);
    let ok4 = e.update(0x02) == (0x00, 0x01);
    let ok5 = e.update(0x00) == (0x00, 0x02);
    let ok6 = e.update(0xFF) == (0x07, 0x00) && e.current() == 0x07;
    ok1 && ok2 && ok3 && ok4 && ok5 && ok6
}


/// Returns `true` only for printable 7-bit ASCII bytes (`0x20..=0x7E`).
pub fn input_ascii_is_printable(b: u8) -> bool {
    b >= 0x20 && b <= 0x7E
}

pub fn input_ascii_filter_self_test() -> bool {
    input_ascii_is_printable(b' ')
        && input_ascii_is_printable(b'~')
        && !input_ascii_is_printable(0x00)
        && !input_ascii_is_printable(b'\n')
        && !input_ascii_is_printable(0x7F)
        && !input_ascii_is_printable(0x80)
}


/// Returns `true` for USB HID keyboard arrow key usages (`Right=0x4F..Up=0x52`).
pub fn input_is_arrow_hid_usage(usage: u8) -> bool {
    matches!(usage, 0x4F..=0x52)
}

pub fn input_arrow_hid_self_test() -> bool {
    input_is_arrow_hid_usage(0x4F)
        && input_is_arrow_hid_usage(0x50)
        && input_is_arrow_hid_usage(0x51)
        && input_is_arrow_hid_usage(0x52)
        && !input_is_arrow_hid_usage(0x4E)
        && !input_is_arrow_hid_usage(0x53)
}


/// Returns `true` for USB HID top-row digit key usages (`0x1E..=0x27`, i.e. `1`..`9`, `0`).
pub fn input_is_digit_hid_usage(usage: u8) -> bool {
    matches!(usage, 0x1E..=0x27)
}

pub fn input_digit_hid_self_test() -> bool {
    input_is_digit_hid_usage(0x1E)
        && input_is_digit_hid_usage(0x27)
        && !input_is_digit_hid_usage(0x1D)
        && !input_is_digit_hid_usage(0x28)
}


/// Returns `true` for USB HID modifier key usages (`0xE0..=0xE7`, Ctrl/Shift/Alt/GUI).
pub fn input_is_modifier_hid_usage(usage: u8) -> bool {
    matches!(usage, 0xE0..=0xE7)
}

pub fn input_mod_hid_self_test() -> bool {
    input_is_modifier_hid_usage(0xE0)
        && input_is_modifier_hid_usage(0xE7)
        && !input_is_modifier_hid_usage(0xDF)
        && !input_is_modifier_hid_usage(0xE8)
}
