use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU64, Ordering};

static TICKS: AtomicU64 = AtomicU64::new(0);

extern "C" {
    fn irq0_stub();
}

global_asm!(
    ".globl irq0_stub",
    "irq0_stub:",
    "push rax",
    "push rcx",
    "push rdx",
    "push rsi",
    "push rdi",
    "push r8",
    "push r9",
    "push r10",
    "push r11",
    "call timer_tick_handler",
    "pop r11",
    "pop r10",
    "pop r9",
    "pop r8",
    "pop rdi",
    "pop rsi",
    "pop rdx",
    "pop rcx",
    "pop rax",
    "iretq",
);

#[no_mangle]
pub extern "C" fn timer_tick_handler() {
    TICKS.fetch_add(1, Ordering::Relaxed);
    unsafe {
        outb(0x20, 0x20); // Send EOI to Master PIC
    }
}

#[inline]
unsafe fn outb(port: u16, val: u8) {
    asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack, preserves_flags));
}

#[repr(C, packed)]
#[derive(Copy, Clone)]
struct IdtEntry {
    offset_low: u16,
    selector: u16,
    ist: u8,
    type_attr: u8,
    offset_mid: u16,
    offset_high: u32,
    zero: u32,
}

impl IdtEntry {
    const fn missing() -> Self {
        Self {
            offset_low: 0,
            selector: 0,
            ist: 0,
            type_attr: 0,
            offset_mid: 0,
            offset_high: 0,
            zero: 0,
        }
    }

    fn set_handler(&mut self, addr: usize, cs: u16) {
        self.offset_low = addr as u16;
        self.selector = cs;
        self.ist = 0;
        self.type_attr = 0x8E; // Present, Ring 0, 64-bit Interrupt Gate
        self.offset_mid = (addr >> 16) as u16;
        self.offset_high = (addr >> 32) as u32;
        self.zero = 0;
    }
}

#[repr(C, packed)]
struct IdtDescriptor {
    limit: u16,
    base: u64,
}

static mut IDT: [IdtEntry; 256] = [IdtEntry::missing(); 256];

pub fn init() {
    let cs: u16;
    unsafe {
        asm!("mov {:x}, cs", out(reg) cs, options(nomem, nostack, preserves_flags));
    }

    unsafe {
        let handler_addr = irq0_stub as *const () as usize;
        IDT[32].set_handler(handler_addr, cs);

        let idtr = IdtDescriptor {
            limit: (core::mem::size_of::<[IdtEntry; 256]>() - 1) as u16,
            base: core::ptr::addr_of!(IDT) as u64,
        };
        asm!("lidt [{}]", in(reg) &idtr, options(readonly, nostack, preserves_flags));

        // Remap 8259 PIC: Master -> 0x20 (32), Slave -> 0x28 (40)
        outb(0x20, 0x11);
        outb(0xA0, 0x11);
        outb(0x21, 0x20);
        outb(0xA1, 0x28);
        outb(0x21, 0x04);
        outb(0xA1, 0x02);
        outb(0x21, 0x01);
        outb(0xA1, 0x01);

        // Unmask ONLY IRQ0 (Timer) on Master PIC, mask all else
        outb(0x21, 0xFE);
        outb(0xA1, 0xFF);

        // Program PIT Channel 0 to ~100 Hz (1193182 / 11932 = 100 Hz)
        let divisor: u16 = 11932;
        outb(0x43, 0x36);
        outb(0x40, (divisor & 0xFF) as u8);
        outb(0x40, (divisor >> 8) as u8);

        asm!("sti", options(nomem, nostack));
    }
}

pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

/// Standard Intel 8253/8254 PIT input oscillator frequency (Hz).
pub const PIT_BASE_FREQ_HZ: u32 = 1_193_182;

/// Computes the 16-bit PIT channel-0 reload divisor for a target Hz (`19..=1_193_182`).
pub fn pit_divisor_for_hz(target_hz: u32) -> Option<u16> {
    if target_hz == 0 || target_hz > PIT_BASE_FREQ_HZ {
        return None;
    }
    let div = PIT_BASE_FREQ_HZ / target_hz;
    if div == 0 || div > (u16::MAX as u32) {
        return None;
    }
    Some(div as u16)
}

/// Estimates CPU TSC frequency (Hz) from a delta of TSC cycles over `window_ms`.
pub fn tsc_hz_from_pit_window(tsc_delta: u64, window_ms: u32) -> Option<u64> {
    if tsc_delta == 0 || window_ms == 0 {
        return None;
    }
    let hz = (tsc_delta as u128).checked_mul(1000u128)? / (window_ms as u128);
    if hz == 0 || hz > (u64::MAX as u128) {
        return None;
    }
    Some(hz as u64)
}

/// Converts monotonic tick count to milliseconds at `tick_hz` (overflow-safe).
pub fn ticks_to_ms(ticks: u64, tick_hz: u32) -> Option<u64> {
    if tick_hz == 0 {
        return None;
    }
    let ms = (ticks as u128).checked_mul(1000u128)? / (tick_hz as u128);
    if ms > (u64::MAX as u128) {
        return None;
    }
    Some(ms as u64)
}

/// Converts a millisecond duration into TSC cycles at `tsc_hz`.
pub fn ms_to_tsc_delta(ms: u64, tsc_hz: u64) -> Option<u64> {
    if tsc_hz == 0 {
        return None;
    }
    let cyc = (ms as u128).checked_mul(tsc_hz as u128)? / 1000u128;
    if cyc > (u64::MAX as u128) {
        return None;
    }
    Some(cyc as u64)
}

/// Self-test for PIT divisor math, TSC calibration & overflow/zero-division guards.
pub fn timer_abi_self_test() -> bool {
    let ok_pit = pit_divisor_for_hz(100) == Some(11_931)
        && pit_divisor_for_hz(1000) == Some(1_193)
        && pit_divisor_for_hz(0).is_none()
        && pit_divisor_for_hz(18).is_none(); // divisor > 65535

    let ok_tsc = tsc_hz_from_pit_window(25_000_000, 10) == Some(2_500_000_000)
        && tsc_hz_from_pit_window(0, 10).is_none()
        && tsc_hz_from_pit_window(1000, 0).is_none();

    let ok_conv = ticks_to_ms(250, 100) == Some(2_500)
        && ticks_to_ms(5, 0).is_none()
        && ms_to_tsc_delta(20, 2_500_000_000) == Some(50_000_000)
        && ms_to_tsc_delta(20, 0).is_none();

    ok_pit && ok_tsc && ok_conv
}


/// Monotonic tick-based event gate backed by `tsos_identity::TokenBucket`.
#[derive(Clone, Copy)]
pub struct TimerRateGate(tsos_identity::TokenBucket);

impl TimerRateGate {
    pub const fn new(burst: u64, per_tick: u64, start: u64) -> Self {
        Self(tsos_identity::TokenBucket::new(burst, per_tick, start))
    }
    pub fn allow(&mut self, now_tick: u64) -> bool { self.0.try_take(1, now_tick) }
}

pub fn timer_bucket_wired_self_test() -> bool {
    let mut g = TimerRateGate::new(2, 1, 100);
    g.allow(100) && g.allow(100) && !g.allow(100) && g.allow(101)
}


#[derive(Clone, Copy)]
struct DeadlineSlot {
    active: bool,
    id: u32,
    due_tick: u64,
}

impl DeadlineSlot {
    const fn empty() -> Self {
        Self { active: false, id: 0, due_tick: 0 }
    }
}

/// Fixed-capacity, allocation-free kernel timer deadline queue.
pub struct DeadlineQueue<const N: usize> {
    slots: [DeadlineSlot; N],
    count: usize,
}

impl<const N: usize> DeadlineQueue<N> {
    pub const fn new() -> Self {
        Self { slots: [DeadlineSlot::empty(); N], count: 0 }
    }

    pub fn schedule(&mut self, id: u32, due_tick: u64) -> bool {
        if id == 0 {
            return false;
        }
        let mut free_idx = None;
        let mut i = 0;
        while i < N {
            if self.slots[i].active && self.slots[i].id == id {
                return false;
            }
            if !self.slots[i].active && free_idx.is_none() {
                free_idx = Some(i);
            }
            i += 1;
        }
        let Some(idx) = free_idx else { return false; };
        self.slots[idx] = DeadlineSlot { active: true, id, due_tick };
        self.count = self.count.saturating_add(1);
        true
    }

    pub fn poll_due(&mut self, now_tick: u64) -> Option<u32> {
        let mut best_idx: Option<usize> = None;
        let mut best_due = u64::MAX;
        let mut i = 0;
        while i < N {
            if self.slots[i].active && self.slots[i].due_tick <= now_tick && self.slots[i].due_tick <= best_due {
                best_due = self.slots[i].due_tick;
                best_idx = Some(i);
            }
            i += 1;
        }
        let idx = best_idx?;
        let id = self.slots[idx].id;
        self.slots[idx] = DeadlineSlot::empty();
        self.count = self.count.saturating_sub(1);
        Some(id)
    }

    pub fn pending(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

pub fn timer_deadline_queue_self_test() -> bool {
    let mut q = DeadlineQueue::<3>::new();
    if !q.is_empty() || q.pending() != 0 || q.schedule(0, 10) {
        return false;
    }
    if !q.schedule(10, 50) || !q.schedule(20, 20) || q.schedule(20, 30) || !q.schedule(30, 80) {
        return false;
    }
    // Queue full
    if q.schedule(40, 10) || q.pending() != 3 || q.is_empty() {
        return false;
    }
    if q.poll_due(15).is_some() {
        return false;
    }
    // Earliest due first
    let ok = q.poll_due(60) == Some(20)
        && q.poll_due(60) == Some(10)
        && q.poll_due(60).is_none()
        && q.pending() == 1
        && q.poll_due(80) == Some(30)
        && q.is_empty();
    ok && ticks_to_ms(50, 100) == Some(500)
}


/// Validated PIT-assisted TSC calibration profile for sub-millisecond timing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TscCalibration {
    pub pit_divisor: u16,
    pub tsc_hz: u64,
    pub ticks_per_ms: u64,
}

/// Computes a coherent PIT divisor + TSC frequency + cycles-per-ms profile.
pub fn calibrate_tsc_window(tsc_delta: u64, window_ms: u32, target_pit_hz: u32) -> Option<TscCalibration> {
    let pit_divisor = pit_divisor_for_hz(target_pit_hz)?;
    let tsc_hz = tsc_hz_from_pit_window(tsc_delta, window_ms)?;
    if tsc_hz == 0 {
        return None;
    }
    let ticks_per_ms = ms_to_tsc_delta(1, tsc_hz)?;
    Some(TscCalibration { pit_divisor, tsc_hz, ticks_per_ms })
}

pub fn timer_tsc_calib_self_test() -> bool {
    let Some(cal) = calibrate_tsc_window(25_000_000, 10, 1000) else {
        return false;
    };
    let bad_zero_win = calibrate_tsc_window(25_000_000, 0, 1000).is_none();
    let bad_zero_hz = calibrate_tsc_window(25_000_000, 10, 0).is_none();
    cal.pit_divisor > 0
        && cal.tsc_hz == 2_500_000_000
        && cal.ticks_per_ms == 2_500_000
        && bad_zero_win
        && bad_zero_hz
}


/// Overflow-safe `u128` conversion from monotonic timer `ticks` at `hz` to milliseconds.
pub fn ticks_to_ms_u128(ticks: u64, hz: u32) -> Option<u64> {
    if hz == 0 {
        return None;
    }
    let ms = (ticks as u128) * 1000u128 / (hz as u128);
    if ms > u64::MAX as u128 {
        None
    } else {
        Some(ms as u64)
    }
}

pub fn timer_ticks_ms_self_test() -> bool {
    ticks_to_ms_u128(100, 100) == Some(1000)
        && ticks_to_ms_u128(25, 100) == Some(250)
        && ticks_to_ms_u128(10, 0).is_none()
        && ticks_to_ms_u128(u64::MAX, 1).is_none()
}


/// Converts `ms` milliseconds to timer ticks at `hz` using ceiling integer math via `u128`.
/// Returns `None` if `hz == 0` or the result overflows `u64`.
pub fn timer_ms_to_ticks_ceil(ms: u64, hz: u64) -> Option<u64> {
    if hz == 0 {
        return None;
    }
    let prod = (ms as u128).checked_mul(hz as u128)?;
    let ticks = prod.checked_add(999)? / 1000;
    u64::try_from(ticks).ok()
}

pub fn timer_ms_to_ticks_self_test() -> bool {
    timer_ms_to_ticks_ceil(0, 1000) == Some(0)
        && timer_ms_to_ticks_ceil(10, 100) == Some(1)
        && timer_ms_to_ticks_ceil(1, 100) == Some(1)
        && timer_ms_to_ticks_ceil(250, 1000) == Some(250)
        && timer_ms_to_ticks_ceil(10, 0).is_none()
}


/// Validates kernel timer tick frequency within `10..=10_000` Hz.
pub fn timer_ticks_per_second_valid(hz: u64) -> bool {
    (10..=10_000).contains(&hz)
}

pub fn timer_hz_bounds_self_test() -> bool {
    timer_ticks_per_second_valid(100)
        && timer_ticks_per_second_valid(1000)
        && timer_ticks_per_second_valid(10)
        && !timer_ticks_per_second_valid(0)
        && !timer_ticks_per_second_valid(100_000)
}
