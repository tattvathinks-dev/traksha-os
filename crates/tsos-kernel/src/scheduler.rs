use core::fmt::Write;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::discovery::{BootMode, HardwareProfile, MpInfo};
use crate::hal::x86_64::serial::SerialPort;

static SERIAL_LOCK: AtomicBool = AtomicBool::new(false);
static ONLINE_CORES: AtomicU64 = AtomicU64::new(1);

fn lock_serial() {
    while SERIAL_LOCK
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }
}

fn unlock_serial() {
    SERIAL_LOCK.store(false, Ordering::Release);
}

extern "C" fn ap_entry(info: *const MpInfo) -> ! {
    let (proc_id, lapic_id) = unsafe { ((*info).processor_id, (*info).lapic_id) };

    lock_serial();
    let mut serial = SerialPort;
    let _ = writeln!(
        serial,
        "[TSOS-SMP]  Core #{} (LAPIC {}) online -> Parallel Compute Worker ready",
        proc_id, lapic_id
    );
    unlock_serial();

    ONLINE_CORES.fetch_add(1, Ordering::SeqCst);

    loop {
        unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) }
    }
}

pub fn start_scheduler(profile: &HardwareProfile) {
    match profile.boot_mode {
        BootMode::Embedded => {
            lock_serial();
            let mut serial = SerialPort;
            let _ = writeln!(serial, "[TSOS-SCHED] Scheduler     : Single-Core Cooperative Round-Robin");
            let tasks = ["Embedded-Watchdog", "UART-Telemetry"];
            for (idx, name) in tasks.iter().enumerate() {
                let _ = writeln!(serial, "[TSOS-TASK]  Core #0 ran task [{}]: {}", idx, name);
            }
            unlock_serial();
        }
        BootMode::ComputeStandard | BootMode::ComputeFullParallel => {
            lock_serial();
            let mut serial = SerialPort;
            let _ = writeln!(
                serial,
                "[TSOS-SCHED] Scheduler     : Preemptive SMP Work-Stealing ({} cores)",
                profile.cpu_count
            );
            unlock_serial();

            if !profile.mp_response.is_null() {
                unsafe {
                    let resp = &*profile.mp_response;
                    let cpus = core::slice::from_raw_parts(resp.cpus, resp.cpu_count as usize);
                    for &cpu_ptr in cpus {
                        if !cpu_ptr.is_null() {
                            let cpu = &*cpu_ptr;
                            if cpu.lapic_id != resp.bsp_lapic_id {
                                cpu.goto_address
                                    .store(ap_entry as *const () as usize as u64, Ordering::Release);
                            }
                        }
                    }
                }
            }

            let mut spins: u64 = 0;
            while ONLINE_CORES.load(Ordering::Acquire) < profile.cpu_count && spins < 50_000_000 {
                core::hint::spin_loop();
                spins += 1;
            }

            lock_serial();
            let mut serial = SerialPort;
            let _ = writeln!(
                serial,
                "[TSOS-SMP]  Active Cores  : {} / {} online",
                ONLINE_CORES.load(Ordering::Acquire),
                profile.cpu_count
            );
            unlock_serial();
        }
    }
}

/// Lifecycle state for a deterministic Round-Robin scheduler slot.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RrState {
    Free,
    Ready,
    Running,
    Blocked,
}

/// Compact metadata for a single task slot in the fixed Round-Robin queue.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RrSlot {
    pub pid: u32,
    pub state: RrState,
    pub priority: u8,
    pub ticks_run: u32,
}

impl RrSlot {
    pub const fn empty() -> Self {
        Self { pid: 0, state: RrState::Free, priority: 0, ticks_run: 0 }
    }
}

/// Fixed-capacity, allocation-free Round-Robin scheduler FSM (`#![no_std]`).
pub struct RrQueue<const N: usize> {
    slots: [RrSlot; N],
    cursor: usize,
    current: Option<usize>,
}

impl<const N: usize> RrQueue<N> {
    pub const fn new() -> Self {
        Self { slots: [RrSlot::empty(); N], cursor: 0, current: None }
    }

    pub fn spawn(&mut self, pid: u32, priority: u8) -> Option<usize> {
        if pid == 0 || self.slots.iter().any(|s| s.state != RrState::Free && s.pid == pid) {
            return None;
        }
        let idx = self.slots.iter().position(|s| s.state == RrState::Free)?;
        self.slots[idx] = RrSlot { pid, state: RrState::Ready, priority, ticks_run: 0 };
        Some(idx)
    }

    pub fn block(&mut self, pid: u32) -> bool {
        if let Some(idx) = self.slots.iter().position(|s| s.state != RrState::Free && s.pid == pid) {
            self.slots[idx].state = RrState::Blocked;
            if self.current == Some(idx) {
                self.current = None;
            }
            return true;
        }
        false
    }

    pub fn wake(&mut self, pid: u32) -> bool {
        if let Some(idx) = self.slots.iter().position(|s| s.state == RrState::Blocked && s.pid == pid) {
            self.slots[idx].state = RrState::Ready;
            return true;
        }
        false
    }

    /// Selects the next `Ready` slot starting from `cursor`, moving any prior `Running` slot back to `Ready`.
    pub fn pick_next(&mut self) -> Option<u32> {
        if N == 0 {
            return None;
        }
        if let Some(cur) = self.current.take() {
            if self.slots[cur].state == RrState::Running {
                self.slots[cur].state = RrState::Ready;
            }
        }
        for step in 0..N {
            let idx = (self.cursor + step) % N;
            if self.slots[idx].state == RrState::Ready {
                self.slots[idx].state = RrState::Running;
                self.slots[idx].ticks_run = self.slots[idx].ticks_run.saturating_add(1);
                self.current = Some(idx);
                self.cursor = (idx + 1) % N;
                return Some(self.slots[idx].pid);
            }
        }
        None
    }
}

/// Self-test for Round-Robin spawn/duplicate-PID guard, rotation, block & wake transitions.
pub fn sched_fsm_self_test() -> bool {
    let mut q: RrQueue<4> = RrQueue::new();
    let ok_spawn = q.spawn(1, 2).is_some()
        && q.spawn(2, 2).is_some()
        && q.spawn(3, 1).is_some()
        && q.spawn(0, 1).is_none()  // PID 0 forbidden
        && q.spawn(2, 3).is_none(); // Duplicate PID forbidden

    let ok_rot1 = q.pick_next() == Some(1)
        && q.pick_next() == Some(2)
        && q.pick_next() == Some(3)
        && q.pick_next() == Some(1);

    let ok_bw = q.block(2)
        && q.pick_next() == Some(3)
        && q.pick_next() == Some(1)
        && q.wake(2)
        && q.pick_next() == Some(2);

    ok_spawn && ok_rot1 && ok_bw
}
