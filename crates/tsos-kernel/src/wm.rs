#![allow(dead_code)]
//! Clean-room Multi-Window Manager & Focus State (Phase 8 — Traksha OS / TSOS).
//! Developed by Tattvashila Labs — clean-room `#![no_std]` Rust.

use core::sync::atomic::{AtomicU8, AtomicU32, Ordering};

pub const APP_COUNT: usize = 6;

#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AppId {
    Files = 0,
    Terminal = 1,
    System = 2,
    Settings = 3,
    Calc = 4,
    Notes = 5,
}

impl AppId {
    pub fn from_u8(v: u8) -> Self {
        match v % (APP_COUNT as u8) {
            0 => AppId::Files,
            1 => AppId::Terminal,
            2 => AppId::System,
            3 => AppId::Settings,
            4 => AppId::Calc,
            _ => AppId::Notes,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            AppId::Files => "Files",
            AppId::Terminal => "Terminal",
            AppId::System => "System",
            AppId::Settings => "Settings",
            AppId::Calc => "Calc",
            AppId::Notes => "Notes",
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
static WIN_SNAP: AtomicU8 = AtomicU8::new(1); // 0=Left, 1=Center, 2=Right

pub fn win_snap() -> u8 {
    WIN_SNAP.load(Ordering::Relaxed) % 3
}

pub fn cycle_win_snap() -> u8 {
    let next = (win_snap() + 1) % 3;
    WIN_SNAP.store(next, Ordering::Relaxed);
    next
}

pub fn active_app() -> AppId {
    AppId::from_u8(ACTIVE_APP.load(Ordering::Relaxed))
}

pub fn focus(app: AppId) {
    let prev = active_app();
    ACTIVE_APP.store(app as u8, Ordering::Release);
    OPEN_MASK.fetch_or(1 << (app as u8), Ordering::Release);
    let z = Z_COUNTER.fetch_add(1, Ordering::Relaxed);
    WIN_Z[app.index()].store(z, Ordering::Relaxed);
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
        AppId::Calc => (380, 360),
        AppId::Notes => (560, 360),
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
        b'6' => AppId::Calc,
        b'7' => AppId::Notes,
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
static mut TERM_IS_OUT: [bool; TERM_ROWS] = [false; TERM_ROWS];

pub fn push_term_line(line: &str) {
    let idx = (TERM_COUNT.fetch_add(1, Ordering::Relaxed) as usize) % TERM_ROWS;
    let bytes = line.as_bytes();
    let n = bytes.len().min(TERM_COLS);
    unsafe {
        TERM_HIST[idx] = [0u8; TERM_COLS];
        TERM_HIST[idx][..n].copy_from_slice(&bytes[..n]);
        TERM_LEN[idx] = n;
        TERM_IS_OUT[idx] = false;
    }
}

pub fn push_term_out(line: &str) {
    let idx = (TERM_COUNT.fetch_add(1, Ordering::Relaxed) as usize) % TERM_ROWS;
    let bytes = line.as_bytes();
    let n = bytes.len().min(TERM_COLS);
    unsafe {
        TERM_HIST[idx] = [0u8; TERM_COLS];
        TERM_HIST[idx][..n].copy_from_slice(&bytes[..n]);
        TERM_LEN[idx] = n;
        TERM_IS_OUT[idx] = true;
    }
}

pub fn term_is_output(slot: usize) -> bool {
    let total = TERM_COUNT.load(Ordering::Relaxed) as usize;
    let show = total.min(TERM_ROWS);
    if slot >= show {
        return false;
    }
    let idx = (total - show + slot) % TERM_ROWS;
    unsafe { TERM_IS_OUT[idx] }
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

static CURSOR_X: AtomicU32 = AtomicU32::new(620);
static CURSOR_Y: AtomicU32 = AtomicU32::new(340);
static CURSOR_INIT: AtomicU32 = AtomicU32::new(0);

pub fn init_cursor_if_unset(x: usize, y: usize, max_w: usize, max_h: usize) {
    if CURSOR_INIT.compare_exchange(0, 1, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
        set_cursor(x, y, max_w, max_h);
    }
}
static CLICK_COUNT: AtomicU32 = AtomicU32::new(0);

pub fn cursor_pos() -> (usize, usize) {
    (
        CURSOR_X.load(Ordering::Relaxed) as usize,
        CURSOR_Y.load(Ordering::Relaxed) as usize,
    )
}

pub fn set_cursor(x: usize, y: usize, max_w: usize, max_h: usize) {
    let cx = x.min(max_w.saturating_sub(20));
    let cy = y.min(max_h.saturating_sub(24));
    CURSOR_X.store(cx as u32, Ordering::Relaxed);
    CURSOR_Y.store(cy as u32, Ordering::Relaxed);
}

pub fn move_cursor(dx: isize, dy: isize, max_w: usize, max_h: usize) -> (usize, usize) {
    let (ox, oy) = cursor_pos();
    let nx = (ox as isize + dx).clamp(0, max_w.saturating_sub(20) as isize) as usize;
    let ny = (oy as isize + dy).clamp(0, max_h.saturating_sub(24) as isize) as usize;
    set_cursor(nx, ny, max_w, max_h);
    (nx, ny)
}

/// Returns which dock app icon sits under (x, y) for the centered 340x72 bottom dock.
pub fn dock_hit_test(x: usize, y: usize, cw: usize, h: usize) -> Option<AppId> {
    let dock_w = 468usize.min(cw.saturating_sub(32));
    let dock_h = 72usize;
    let dock_x = (cw.saturating_sub(dock_w)) / 2;
    let dock_y = h.saturating_sub(dock_h + 18);
    if x < dock_x || x >= dock_x + dock_w || y < dock_y || y >= dock_y + dock_h {
        return None;
    }
    let rel_x = x - dock_x;
    let step = (dock_w / APP_COUNT).max(1);
    let idx = (rel_x / step).min(APP_COUNT - 1);
    Some(AppId::from_u8(idx as u8))
}

pub fn click_at_cursor(cw: usize, h: usize) -> Option<AppId> {
    let (x, y) = cursor_pos();
    if let Some(app) = dock_hit_test(x, y, cw, h) {
        CLICK_COUNT.fetch_add(1, Ordering::Relaxed);
        focus(app);
        return Some(app);
    }
    None
}

pub fn click_count() -> u32 {
    CLICK_COUNT.load(Ordering::Relaxed)
}

pub fn pointer_self_test() -> bool {
    let (ox, oy) = cursor_pos();
    // Test centered dock hit-test at 1280x720 (dock_x=470..810, dock_y=630..702)
    let dock_w = 468usize;
    let dock_x = (1280 - dock_w) / 2;
    let step = (dock_w / APP_COUNT).max(1);
    let hit0 = dock_hit_test(dock_x + step * 0 + step / 2, 660, 1280, 720) == Some(AppId::Files);
    let hit1 = dock_hit_test(dock_x + step * 1 + step / 2, 660, 1280, 720) == Some(AppId::Terminal);
    let hit2 = dock_hit_test(dock_x + step * 2 + step / 2, 660, 1280, 720) == Some(AppId::System);
    let hit3 = dock_hit_test(dock_x + step * 3 + step / 2, 660, 1280, 720) == Some(AppId::Settings)
        && dock_hit_test(dock_x + step * 4 + step / 2, 660, 1280, 720) == Some(AppId::Calc)
        && dock_hit_test(dock_x + step * 5 + step / 2, 660, 1280, 720) == Some(AppId::Notes);
    let miss = dock_hit_test(100, 100, 1280, 720).is_none();
    set_cursor(600, 300, 1280, 720);
    let (mx, my) = move_cursor(25, -10, 1280, 720);
    let move_ok = mx == 625 && my == 290;
    set_cursor(ox, oy, 1280, 720);
    hit0 && hit1 && hit2 && hit3 && miss && move_ok
}

static FS_FILE_COUNT: AtomicU32 = AtomicU32::new(5);
static FS_READ_ONLY: AtomicU32 = AtomicU32::new(0);

pub fn sync_fs_ui(count: usize, read_only: bool) {
    FS_FILE_COUNT.store(count as u32, Ordering::Relaxed);
    FS_READ_ONLY.store(if read_only { 1 } else { 0 }, Ordering::Relaxed);
}

pub fn fs_ui_state() -> (u32, bool) {
    (
        FS_FILE_COUNT.load(Ordering::Relaxed),
        FS_READ_ONLY.load(Ordering::Relaxed) != 0,
    )
}

static NET_ONLINE: AtomicU32 = AtomicU32::new(0);

pub fn sync_net_ui(online: bool) {
    NET_ONLINE.store(if online { 1 } else { 0 }, Ordering::Relaxed);
}

pub fn net_online() -> bool {
    NET_ONLINE.load(Ordering::Relaxed) != 0
}

const TERM_LIVE_CAP: usize = 128;
static TERM_LIVE_LEN: AtomicU32 = AtomicU32::new(0);
static mut TERM_LIVE_BUF: [u8; TERM_LIVE_CAP] = [0u8; TERM_LIVE_CAP];

pub fn set_term_live(bytes: &[u8]) {
    let n = bytes.len().min(TERM_LIVE_CAP);
    unsafe {
        TERM_LIVE_BUF = [0u8; TERM_LIVE_CAP];
        TERM_LIVE_BUF[..n].copy_from_slice(&bytes[..n]);
    }
    TERM_LIVE_LEN.store(n as u32, Ordering::Relaxed);
}

pub fn clear_term_live() {
    TERM_LIVE_LEN.store(0, Ordering::Relaxed);
}

pub fn term_live() -> &'static str {
    let n = (TERM_LIVE_LEN.load(Ordering::Relaxed) as usize).min(TERM_LIVE_CAP);
    unsafe { core::str::from_utf8(&TERM_LIVE_BUF[..n]).unwrap_or("") }
}

const FS_ENTRY_ROWS: usize = 2;
const FS_ENTRY_COLS: usize = 26;
static FS_ENTRY_CNT: AtomicU32 = AtomicU32::new(0);
static mut FS_ENTRY_NAME: [[u8; FS_ENTRY_COLS]; FS_ENTRY_ROWS] = [[0u8; FS_ENTRY_COLS]; FS_ENTRY_ROWS];
static mut FS_ENTRY_LEN: [usize; FS_ENTRY_ROWS] = [0usize; FS_ENTRY_ROWS];
static mut FS_ENTRY_BYTES: [u32; FS_ENTRY_ROWS] = [0u32; FS_ENTRY_ROWS];

pub fn reset_fs_entries() {
    FS_ENTRY_CNT.store(0, Ordering::Relaxed);
}

pub fn push_fs_entry(name: &str, bytes: usize) {
    let idx = FS_ENTRY_CNT.load(Ordering::Relaxed) as usize;
    if idx >= FS_ENTRY_ROWS {
        return;
    }
    let nb = name.as_bytes();
    let n = nb.len().min(FS_ENTRY_COLS);
    unsafe {
        FS_ENTRY_NAME[idx] = [0u8; FS_ENTRY_COLS];
        FS_ENTRY_NAME[idx][..n].copy_from_slice(&nb[..n]);
        FS_ENTRY_LEN[idx] = n;
        FS_ENTRY_BYTES[idx] = bytes as u32;
    }
    FS_ENTRY_CNT.store((idx + 1) as u32, Ordering::Relaxed);
}

pub fn fs_entry(slot: usize) -> Option<(&'static str, u32)> {
    let cnt = FS_ENTRY_CNT.load(Ordering::Relaxed) as usize;
    if slot >= cnt || slot >= FS_ENTRY_ROWS {
        return None;
    }
    unsafe {
        let len = FS_ENTRY_LEN[slot];
        let s = core::str::from_utf8(&FS_ENTRY_NAME[slot][..len]).ok()?;
        Some((s, FS_ENTRY_BYTES[slot]))
    }
}

/// Top menu bar height and horizontal slot metrics (in framebuffer pixels).
pub const TOP_BAR_HEIGHT: usize = 28;
pub const MENU_SLOT_START_X: usize = 72;
pub const MENU_SLOT_WIDTH: usize = 74;
pub const TITLE_BAR_HEIGHT: usize = 28;

/// Axis-aligned pixel rectangle for deterministic WM bounds and hit-testing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct UiRect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl UiRect {
    pub const fn new(x: usize, y: usize, w: usize, h: usize) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(self) -> usize {
        self.x.saturating_add(self.w)
    }

    pub const fn bottom(self) -> usize {
        self.y.saturating_add(self.h)
    }

    pub const fn contains(self, px: usize, py: usize) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }

    pub fn clamp_point(self, px: usize, py: usize) -> (usize, usize) {
        let max_x = self.right().saturating_sub(1);
        let max_y = self.bottom().saturating_sub(1);
        (px.clamp(self.x, max_x), py.clamp(self.y, max_y))
    }
}

/// Logical desktop hit region resolved from a pointer click `(x, y)`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HitZone {
    MenuApp(AppId),
    DockApp(AppId),
    TitleBar(AppId),
    ClientArea(AppId),
    Desktop,
}

/// Hit-tests the 4 top menu bar app slots (`Files`, `Terminal`, `System`, `Settings`).
pub fn menu_bar_hit_test(x: usize, y: usize) -> Option<AppId> {
    if y >= TOP_BAR_HEIGHT || x < MENU_SLOT_START_X {
        return None;
    }
    let idx = (x - MENU_SLOT_START_X) / MENU_SLOT_WIDTH;
    if idx < APP_COUNT {
        Some(AppId::from_u8(idx as u8))
    } else {
        None
    }
}

/// Resolves click priority: Top Menu Bar -> Dock -> Active Window TitleBar -> Client -> Desktop.
pub fn classify_click(x: usize, y: usize, cw: usize, h: usize, win: UiRect) -> HitZone {
    if let Some(app) = menu_bar_hit_test(x, y) {
        return HitZone::MenuApp(app);
    }
    if let Some(app) = dock_hit_test(x, y, cw, h) {
        return HitZone::DockApp(app);
    }
    if win.contains(x, y) {
        let app = active_app();
        if y < win.y.saturating_add(TITLE_BAR_HEIGHT) {
            HitZone::TitleBar(app)
        } else {
            HitZone::ClientArea(app)
        }
    } else {
        HitZone::Desktop
    }
}

/// Self-test for WM UiRect bounds, clamping, top menu bar slots & HitZone click priority.
pub fn layout_self_test() -> bool {
    let win = UiRect::new(160, 96, 640, 420);
    let ok_rect = win.contains(160, 96)
        && !win.contains(800, 96)
        && win.clamp_point(50, 999) == (160, 515);

    let ok_menu = menu_bar_hit_test(MENU_SLOT_START_X + 10, 12) == Some(AppId::from_u8(0))
        && menu_bar_hit_test(MENU_SLOT_START_X + MENU_SLOT_WIDTH * 3 + 10, 12) == Some(AppId::from_u8(3))
        && menu_bar_hit_test(MENU_SLOT_START_X + MENU_SLOT_WIDTH * 4 + 10, 12) == Some(AppId::Calc)
        && menu_bar_hit_test(MENU_SLOT_START_X + MENU_SLOT_WIDTH * 5 + 10, 12) == Some(AppId::Notes)
        && menu_bar_hit_test(MENU_SLOT_START_X + MENU_SLOT_WIDTH * 6 + 10, 12).is_none()
        && menu_bar_hit_test(MENU_SLOT_START_X + 10, TOP_BAR_HEIGHT + 2).is_none();

    let cur = active_app();
    let ok_zone = classify_click(MENU_SLOT_START_X + 5, 10, 1024, 768, win) == HitZone::MenuApp(AppId::from_u8(0))
        && classify_click(200, 105, 1024, 768, win) == HitZone::TitleBar(cur)
        && classify_click(200, 200, 1024, 768, win) == HitZone::ClientArea(cur)
        && classify_click(10, 400, 1024, 768, win) == HitZone::Desktop;

    ok_rect && ok_menu && ok_zone
}

/// Token-bucket throttle limiting compositor redraw bursts on Embedded/Compute tiers.
#[derive(Clone, Copy)]
pub struct WmEventThrottle {
    bucket: tsos_identity::TokenBucket,
}

impl WmEventThrottle {
    pub const fn new(burst: u64, refill_per_tick: u64, start_tick: u64) -> Self {
        Self {
            bucket: tsos_identity::TokenBucket::new(burst, refill_per_tick, start_tick),
        }
    }

    pub fn allow_redraw(&mut self, now_tick: u64) -> bool {
        self.bucket.try_take(1, now_tick)
    }
}

/// Self-test proving `wm.rs` throttles redraw bursts via `tsos_identity::TokenBucket`.
pub fn wm_rate_wired_self_test() -> bool {
    let mut th = WmEventThrottle::new(2, 1, 50);
    th.allow_redraw(50) && th.allow_redraw(50) && !th.allow_redraw(50) && th.allow_redraw(51)
}

/// Live compositor redraw gate with drawn/dropped frame telemetry backed by `WmEventThrottle`.
#[derive(Clone, Copy)]
pub struct WmFrameGate {
    throttle: WmEventThrottle,
    pub drawn_frames: u64,
    pub dropped_frames: u64,
}

impl WmFrameGate {
    pub const fn new(burst: u64, refill_per_tick: u64, start_tick: u64) -> Self {
        Self {
            throttle: WmEventThrottle::new(burst, refill_per_tick, start_tick),
            drawn_frames: 0,
            dropped_frames: 0,
        }
    }

    pub fn try_acquire_frame(&mut self, now_tick: u64) -> bool {
        if self.throttle.allow_redraw(now_tick) {
            self.drawn_frames = self.drawn_frames.wrapping_add(1);
            true
        } else {
            self.dropped_frames = self.dropped_frames.wrapping_add(1);
            false
        }
    }
}

/// Self-test verifying compositor frame gating & telemetry counters.
pub fn wm_redraw_gate_self_test() -> bool {
    let mut gate = WmFrameGate::new(2, 1, 10);
    let ok1 = gate.try_acquire_frame(10);
    let ok2 = gate.try_acquire_frame(10);
    let drop1 = !gate.try_acquire_frame(10);
    let ok3 = gate.try_acquire_frame(11);
    ok1 && ok2 && drop1 && ok3 && gate.drawn_frames == 3 && gate.dropped_frames == 1
}


/// Axis-aligned pixel damage rectangle tracked for partial framebuffer redraws.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DirtyRect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

/// Coalesces multiple UI damage notifications into a single screen-clamped bounding box.
pub struct WmDirtyRectTracker {
    screen_w: usize,
    screen_h: usize,
    pending: Option<DirtyRect>,
    merges: u32,
}

impl WmDirtyRectTracker {
    pub const fn new(screen_w: usize, screen_h: usize) -> Self {
        Self { screen_w, screen_h, pending: None, merges: 0 }
    }

    pub fn mark(&mut self, x: usize, y: usize, w: usize, h: usize) {
        if w == 0 || h == 0 || x >= self.screen_w || y >= self.screen_h {
            return;
        }
        let x1 = x.saturating_add(w).min(self.screen_w);
        let y1 = y.saturating_add(h).min(self.screen_h);
        if x1 <= x || y1 <= y {
            return;
        }
        let next = DirtyRect { x, y, w: x1 - x, h: y1 - y };
        match self.pending {
            None => self.pending = Some(next),
            Some(cur) => {
                let nx0 = cur.x.min(next.x);
                let ny0 = cur.y.min(next.y);
                let nx1 = cur.x.saturating_add(cur.w).max(x1);
                let ny1 = cur.y.saturating_add(cur.h).max(y1);
                self.pending = Some(DirtyRect { x: nx0, y: ny0, w: nx1 - nx0, h: ny1 - ny0 });
                self.merges = self.merges.saturating_add(1);
            }
        }
    }

    pub fn take(&mut self) -> Option<DirtyRect> {
        let out = self.pending;
        self.pending = None;
        out
    }

    pub const fn merges(&self) -> u32 { self.merges }
}

/// Live self-test verifying clamping, union merging, and consume-on-take semantics.
pub fn wm_dirty_rect_self_test() -> bool {
    let mut tr = WmDirtyRectTracker::new(800, 600);
    tr.mark(900, 10, 20, 20); // out of bounds ignored
    if tr.take().is_some() { return false; }

    tr.mark(10, 20, 50, 30);
    tr.mark(40, 10, 800, 60); // clamped to screen_w=800
    let ok_merged = tr.merges() == 1
        && tr.take() == Some(DirtyRect { x: 10, y: 10, w: 790, h: 60 })
        && tr.take().is_none();
    ok_merged
}


/// Bounded, deduplicated window focus history stack so closing or switching windows
/// cleanly restores the previously focused `AppId`.
pub struct WmFocusStack<const N: usize> {
    items: [Option<AppId>; N],
    len: usize,
}

impl<const N: usize> WmFocusStack<N> {
    pub const fn new() -> Self {
        Self { items: [None; N], len: 0 }
    }

    pub fn push_focus(&mut self, app: AppId) -> bool {
        if N == 0 {
            return false;
        }
        // Remove existing occurrence to keep entries unique and move `app` to top.
        let mut i = 0;
        while i < self.len {
            if self.items[i] == Some(app) {
                let mut j = i;
                while j + 1 < self.len {
                    self.items[j] = self.items[j + 1];
                    j += 1;
                }
                self.len -= 1;
                self.items[self.len] = None;
                break;
            }
            i += 1;
        }
        // Evict oldest entry when full so focus switching never stalls.
        if self.len == N {
            let mut j = 0;
            while j + 1 < self.len {
                self.items[j] = self.items[j + 1];
                j += 1;
            }
            self.len -= 1;
        }
        self.items[self.len] = Some(app);
        self.len += 1;
        true
    }

    pub fn pop_focus(&mut self) -> Option<AppId> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        self.items[self.len].take()
    }

    pub fn top(&self) -> Option<AppId> {
        if self.len == 0 {
            None
        } else {
            self.items[self.len - 1]
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }
}

pub fn wm_focus_stack_self_test() -> bool {
    let mut s = WmFocusStack::<3>::new();
    s.push_focus(AppId::Files)
        && s.push_focus(AppId::Terminal)
        && s.push_focus(AppId::System)
        && s.push_focus(AppId::Files)
        && s.len() == 3
        && s.top() == Some(AppId::Files)
        && s.pop_focus() == Some(AppId::Files)
        && s.pop_focus() == Some(AppId::System)
        && s.pop_focus() == Some(AppId::Terminal)
        && s.pop_focus().is_none()
}


/// Returns `true` when `(px, py)` lies inside half-open rectangle `[rx, rx+rw) x [ry, ry+rh)`.
pub fn wm_rect_contains_point(rx: u32, ry: u32, rw: u32, rh: u32, px: u32, py: u32) -> bool {
    if rw == 0 || rh == 0 {
        return false;
    }
    let x1 = rx.saturating_add(rw);
    let y1 = ry.saturating_add(rh);
    px >= rx && px < x1 && py >= ry && py < y1
}

pub fn wm_hit_point_self_test() -> bool {
    wm_rect_contains_point(10, 20, 100, 50, 10, 20)
        && wm_rect_contains_point(10, 20, 100, 50, 109, 69)
        && !wm_rect_contains_point(10, 20, 100, 50, 110, 20)
        && !wm_rect_contains_point(10, 20, 0, 50, 10, 20)
}


/// Returns `true` when half-open rectangles `[ax, ax+aw) x [ay, ay+ah)` and
/// `[bx, bx+bw) x [by, by+bh)` have a non-empty intersection.
pub fn wm_rects_intersect(
    ax: u32,
    ay: u32,
    aw: u32,
    ah: u32,
    bx: u32,
    by: u32,
    bw: u32,
    bh: u32,
) -> bool {
    if aw == 0 || ah == 0 || bw == 0 || bh == 0 {
        return false;
    }
    let ax1 = ax.saturating_add(aw);
    let ay1 = ay.saturating_add(ah);
    let bx1 = bx.saturating_add(bw);
    let by1 = by.saturating_add(bh);
    ax < bx1 && bx < ax1 && ay < by1 && by < ay1
}

pub fn wm_rect_overlap_self_test() -> bool {
    wm_rects_intersect(0, 0, 10, 10, 5, 5, 10, 10)
        && !wm_rects_intersect(0, 0, 10, 10, 10, 0, 10, 10)
        && !wm_rects_intersect(0, 0, 0, 10, 0, 0, 10, 10)
}


/// Clamps an opacity value into the valid 8-bit alpha range (`0..=255`).
pub fn wm_clamp_opacity_u8(val: u16) -> u8 {
    val.min(255) as u8
}

pub fn wm_opacity_clamp_self_test() -> bool {
    wm_clamp_opacity_u8(0) == 0
        && wm_clamp_opacity_u8(128) == 128
        && wm_clamp_opacity_u8(255) == 255
        && wm_clamp_opacity_u8(300) == 255
}


/// Returns `true` when window stacking `z` is within `0..=255`.
pub fn wm_is_valid_z_order(z: u16) -> bool {
    z <= 255
}

pub fn wm_z_order_self_test() -> bool {
    wm_is_valid_z_order(0)
        && wm_is_valid_z_order(255)
        && !wm_is_valid_z_order(256)
}


// --- v34.30.0 Multi-Window State (Desktop/Admin only; Exam Vault stays single fullscreen) ---
static OPEN_MASK: AtomicU8 = AtomicU8::new(1 << (AppId::System as u8));
static MAXIMIZED_MASK: AtomicU8 = AtomicU8::new(0);
static Z_COUNTER: AtomicU32 = AtomicU32::new(2);
static WIN_Z: [AtomicU32; APP_COUNT] = [
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(1),
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(0),
];
static WIN_X: [AtomicU32; APP_COUNT] = [
    AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0),
    AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0),
];
static WIN_Y: [AtomicU32; APP_COUNT] = [
    AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0),
    AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0),
];
static WIN_W: [AtomicU32; APP_COUNT] = [
    AtomicU32::new(680), AtomicU32::new(720), AtomicU32::new(660),
    AtomicU32::new(640), AtomicU32::new(380), AtomicU32::new(560),
];
static WIN_H: [AtomicU32; APP_COUNT] = [
    AtomicU32::new(360), AtomicU32::new(390), AtomicU32::new(340),
    AtomicU32::new(330), AtomicU32::new(360), AtomicU32::new(360),
];

pub fn is_open(app: AppId) -> bool {
    (OPEN_MASK.load(Ordering::Relaxed) & (1 << (app as u8))) != 0
}

pub fn open_count() -> usize {
    OPEN_MASK.load(Ordering::Relaxed).count_ones() as usize
}

pub fn open_app(app: AppId) {
    OPEN_MASK.fetch_or(1 << (app as u8), Ordering::Release);
    focus(app);
}

pub fn close_app(app: AppId) {
    let bit = 1u8 << (app as u8);
    let mask = OPEN_MASK.fetch_and(!bit, Ordering::Release) & !bit;
    WIN_Z[app.index()].store(0, Ordering::Relaxed);
    if active_app() == app && mask != 0 {
        let mut best_app = AppId::System;
        let mut best_z = 0u32;
        for i in 0..APP_COUNT {
            let candidate = AppId::from_u8(i as u8);
            if (mask & (1 << (i as u8))) != 0 {
                let z = WIN_Z[i].load(Ordering::Relaxed);
                if z >= best_z {
                    best_z = z;
                    best_app = candidate;
                }
            }
        }
        ACTIVE_APP.store(best_app as u8, Ordering::Release);
    }
}

pub fn is_maximized(app: AppId) -> bool {
    (MAXIMIZED_MASK.load(Ordering::Relaxed) & (1 << (app as u8))) != 0
}

pub fn toggle_maximize(app: AppId) -> bool {
    let bit = 1u8 << (app as u8);
    let prev = MAXIMIZED_MASK.fetch_xor(bit, Ordering::Release);
    (prev & bit) == 0
}

pub fn window_bounds(app: AppId) -> (usize, usize, usize, usize) {
    let idx = app.index();
    (
        WIN_X[idx].load(Ordering::Relaxed) as usize,
        WIN_Y[idx].load(Ordering::Relaxed) as usize,
        WIN_W[idx].load(Ordering::Relaxed) as usize,
        WIN_H[idx].load(Ordering::Relaxed) as usize,
    )
}

pub fn move_window(app: AppId, x: usize, y: usize, scr_w: usize, scr_h: usize) {
    let idx = app.index();
    let w = WIN_W[idx].load(Ordering::Relaxed) as usize;
    let h = WIN_H[idx].load(Ordering::Relaxed) as usize;
    let cx = x.min(scr_w.saturating_sub(w.min(scr_w)));
    let cy = y.clamp(36, scr_h.saturating_sub(h.min(scr_h)).max(36));
    WIN_X[idx].store(cx as u32, Ordering::Relaxed);
    WIN_Y[idx].store(cy as u32, Ordering::Relaxed);
}

pub fn resize_window(app: AppId, w: usize, h: usize, scr_w: usize, scr_h: usize) {
    let idx = app.index();
    let nw = w.clamp(320, scr_w.saturating_sub(24).max(320));
    let nh = h.clamp(220, scr_h.saturating_sub(120).max(220));
    WIN_W[idx].store(nw as u32, Ordering::Relaxed);
    WIN_H[idx].store(nh as u32, Ordering::Relaxed);
}

/// Returns currently open apps sorted back-to-front by Z-order.
pub fn open_apps_sorted_z(out: &mut [AppId; APP_COUNT]) -> usize {
    let mask = OPEN_MASK.load(Ordering::Acquire);
    let mut n = 0usize;
    for i in 0..APP_COUNT {
        if (mask & (1 << (i as u8))) != 0 {
            out[n] = AppId::from_u8(i as u8);
            n += 1;
        }
    }
    // Simple insertion sort (max 6 items, zero alloc)
    for i in 1..n {
        let key = out[i];
        let key_z = WIN_Z[key.index()].load(Ordering::Relaxed);
        let mut j = i;
        while j > 0 && WIN_Z[out[j - 1].index()].load(Ordering::Relaxed) > key_z {
            out[j] = out[j - 1];
            j -= 1;
        }
        out[j] = key;
    }
    n
}

pub fn multi_window_self_test() -> bool {
    let orig_mask = OPEN_MASK.load(Ordering::Relaxed);
    let orig_active = ACTIVE_APP.load(Ordering::Relaxed);
    let orig_max = MAXIMIZED_MASK.load(Ordering::Relaxed);
    open_app(AppId::Files);
    open_app(AppId::Calc);
    let ok_multi = is_open(AppId::Files) && is_open(AppId::Calc) && open_count() >= 2;
    let mut z_order = [AppId::Files; APP_COUNT];
    let n = open_apps_sorted_z(&mut z_order);
    let ok_z = n >= 2 && z_order[n - 1] == AppId::Calc;
    move_window(AppId::Calc, 120, 90, 1280, 720);
    resize_window(AppId::Calc, 200, 100, 1280, 720); // clamps to 320x220
    let (bx, by, bw, bh) = window_bounds(AppId::Calc);
    let ok_geom = bx == 120 && by == 90 && bw == 320 && bh == 220;
    let m1 = toggle_maximize(AppId::Calc);
    let m2 = toggle_maximize(AppId::Calc);
    let ok_max = m1 && !m2;
    close_app(AppId::Calc);
    let ok_close = !is_open(AppId::Calc);
    // Restore original state cleanly
    OPEN_MASK.store(orig_mask, Ordering::Relaxed);
    ACTIVE_APP.store(orig_active, Ordering::Relaxed);
    MAXIMIZED_MASK.store(orig_max, Ordering::Relaxed);
    WIN_X[AppId::Calc.index()].store(0, Ordering::Relaxed);
    WIN_Y[AppId::Calc.index()].store(0, Ordering::Relaxed);
    WIN_W[AppId::Calc.index()].store(380, Ordering::Relaxed);
    WIN_H[AppId::Calc.index()].store(360, Ordering::Relaxed);
    ok_multi && ok_z && ok_geom && ok_max && ok_close
}
