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
