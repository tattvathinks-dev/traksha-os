#![allow(dead_code)]
//! Clean-room Multi-Window Manager & Focus State (Phase 8 — Traksha OS / TSOS).
//! Developed by Tattvashila Labs — clean-room `#![no_std]` Rust.

use core::sync::atomic::{AtomicU8, AtomicU32, Ordering};

pub const APP_COUNT: usize = 4;

#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AppId {
    Files = 0,
    Terminal = 1,
    System = 2,
    Settings = 3,
}

impl AppId {
    pub fn from_u8(v: u8) -> Self {
        match v % (APP_COUNT as u8) {
            0 => AppId::Files,
            1 => AppId::Terminal,
            2 => AppId::System,
            _ => AppId::Settings,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            AppId::Files => "Files",
            AppId::Terminal => "Terminal",
            AppId::System => "System",
            AppId::Settings => "Settings",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct WindowRect {
    pub app: AppId,
    pub title: &'static str,
    pub focused: bool,
    pub z_order: u8,
    pub width: u32,
    pub height: u32,
}

static ACTIVE_APP: AtomicU8 = AtomicU8::new(AppId::System as u8);
static FOCUS_SEQ: AtomicU8 = AtomicU8::new(1);
static SWITCH_COUNT: AtomicU32 = AtomicU32::new(0);

pub fn active_app() -> AppId {
    AppId::from_u8(ACTIVE_APP.load(Ordering::Relaxed))
}

pub fn focus(app: AppId) {
    let prev = active_app();
    ACTIVE_APP.store(app as u8, Ordering::Release);
    FOCUS_SEQ.fetch_add(1, Ordering::Relaxed);
    if prev != app {
        SWITCH_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn cycle_next() -> AppId {
    let next = AppId::from_u8((active_app() as u8).wrapping_add(1));
    focus(next);
    next
}

pub fn switch_count() -> u32 {
    SWITCH_COUNT.load(Ordering::Relaxed)
}

pub fn window_for(app: AppId) -> WindowRect {
    let is_focused = active_app() == app;
    let z = if is_focused {
        0x80 | (FOCUS_SEQ.load(Ordering::Relaxed) & 0x7F)
    } else {
        app as u8
    };
    let (w, h) = match app {
        AppId::Files => (680, 360),
        AppId::Terminal => (720, 390),
        AppId::System => (660, 340),
        AppId::Settings => (640, 330),
    };
    WindowRect {
        app,
        title: app.title(),
        focused: is_focused,
        z_order: z,
        width: w,
        height: h,
    }
}

/// Deterministic boot/shell self-test for the Window Manager state machine.
pub fn self_test() -> bool {
    let orig = active_app();
    let orig_sw = SWITCH_COUNT.load(Ordering::Relaxed);

    focus(AppId::Files);
    let ok_files = active_app() == AppId::Files && window_for(AppId::Files).focused;

    let cycled = cycle_next();
    let ok_term = cycled == AppId::Terminal && !window_for(AppId::Files).focused;

    let ok_z = window_for(AppId::Terminal).z_order > window_for(AppId::Settings).z_order;

    focus(orig);
    SWITCH_COUNT.store(orig_sw, Ordering::Relaxed);

    ok_files && ok_term && ok_z
}

static REDRAW_COUNT: AtomicU32 = AtomicU32::new(0);

pub fn mark_redrawn() {
    REDRAW_COUNT.fetch_add(1, Ordering::Relaxed);
}

pub fn redraw_count() -> u32 {
    REDRAW_COUNT.load(Ordering::Relaxed)
}

/// Map keyboard ASCII hotkey ('1'..'4' or '\t') to a live window focus switch.
pub fn handle_hotkey(ascii: u8) -> Option<AppId> {
    let target = match ascii {
        b'1' => AppId::Files,
        b'2' => AppId::Terminal,
        b'3' => AppId::System,
        b'4' => AppId::Settings,
        b'\t' => return Some(cycle_next()),
        _ => return None,
    };
    focus(target);
    Some(target)
}

const TERM_ROWS: usize = 4;
const TERM_COLS: usize = 42;
static TERM_COUNT: AtomicU32 = AtomicU32::new(0);
static mut TERM_HIST: [[u8; TERM_COLS]; TERM_ROWS] = [[0u8; TERM_COLS]; TERM_ROWS];
static mut TERM_LEN: [usize; TERM_ROWS] = [0usize; TERM_ROWS];

pub fn push_term_line(line: &str) {
    let idx = (TERM_COUNT.fetch_add(1, Ordering::Relaxed) as usize) % TERM_ROWS;
    let bytes = line.as_bytes();
    let n = bytes.len().min(TERM_COLS);
    unsafe {
        TERM_HIST[idx] = [0u8; TERM_COLS];
        TERM_HIST[idx][..n].copy_from_slice(&bytes[..n]);
        TERM_LEN[idx] = n;
    }
}

pub fn term_count() -> u32 {
    TERM_COUNT.load(Ordering::Relaxed)
}

/// Returns up to 4 most recent commands (oldest first -> newest last).
pub fn term_recent(slot: usize) -> Option<&'static str> {
    let total = TERM_COUNT.load(Ordering::Relaxed) as usize;
    let show = total.min(TERM_ROWS);
    if slot >= show {
        return None;
    }
    let start = total - show;
    let idx = (start + slot) % TERM_ROWS;
    unsafe {
        let len = TERM_LEN[idx];
        core::str::from_utf8(&TERM_HIST[idx][..len]).ok()
    }
}
