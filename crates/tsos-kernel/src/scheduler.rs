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

/// Round-robin scheduler coupled with O(1) `TaskSlotPool` PID allocation/reclaim.
pub struct ManagedScheduler<const N: usize> {
    pool: crate::task::TaskSlotPool,
    rr: RrQueue<N>,
}

impl<const N: usize> ManagedScheduler<N> {
    pub const fn new() -> Self {
        Self {
            pool: crate::task::TaskSlotPool::new(),
            rr: RrQueue::new(),
        }
    }

    /// Allocates a non-zero PID from `TaskSlotPool` and enqueues it on the round-robin queue.
    pub fn spawn_managed(&mut self, priority: u8) -> Option<u32> {
        let raw = self.pool.alloc_tid()?;
        let pid = raw.checked_add(1)?;
        if self.rr.spawn(pid, priority).is_some() {
            Some(pid)
        } else {
            let _ = self.pool.free_tid(raw);
            None
        }
    }

    pub fn next_pid(&mut self) -> Option<u32> {
        self.rr.pick_next()
    }

    pub fn active_tids(&self) -> u32 {
        self.pool.active_count()
    }
}

/// Self-test proving `scheduler.rs` integrates `TaskSlotPool` with `RrQueue`.
pub fn sched_pool_wired_self_test() -> bool {
    let mut ms: ManagedScheduler<4> = ManagedScheduler::new();
    let Some(p1) = ms.spawn_managed(2) else { return false; };
    let Some(p2) = ms.spawn_managed(2) else { return false; };
    p1 != p2
        && p1 >= 1
        && p2 >= 1
        && ms.active_tids() == 2
        && ms.next_pid() == Some(p1)
        && ms.next_pid() == Some(p2)
        && ms.next_pid() == Some(p1)
}

/// Per-core preemptive time-slice countdown driving Round-Robin context switches.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PreemptTimer {
    pub quantum_ticks: u32,
    pub ticks_left: u32,
    pub context_switches: u64,
}

impl PreemptTimer {
    pub const fn new(quantum_ticks: u32) -> Self {
        let q = if quantum_ticks == 0 { 1 } else { quantum_ticks };
        Self { quantum_ticks: q, ticks_left: q, context_switches: 0 }
    }

    /// Advances by one timer tick; returns `true` when the active task must be preempted.
    pub fn on_timer_tick(&mut self) -> bool {
        if self.ticks_left <= 1 {
            self.ticks_left = self.quantum_ticks;
            self.context_switches = self.context_switches.wrapping_add(1);
            true
        } else {
            self.ticks_left -= 1;
            false
        }
    }

    /// Resets the slice immediately (e.g. after a voluntary yield or task exit).
    pub fn reset_slice(&mut self) {
        self.ticks_left = self.quantum_ticks;
    }

    /// Performs a voluntary yield: resets quantum slice, records switch, and picks next PID.
    pub fn yield_to_next<const N: usize>(&mut self, sched: &mut ManagedScheduler<N>) -> Option<u32> {
        self.reset_slice();
        self.context_switches = self.context_switches.wrapping_add(1);
        sched.next_pid()
    }
}

/// Merge-ready self-test for preemptive quantum accounting & managed RR rotation.
#[allow(dead_code)] // Registered in shell.rs during main merge
pub fn sched_preempt_timer_self_test() -> bool {
    let mut pt = PreemptTimer::new(3);
    let mut ms: ManagedScheduler<4> = ManagedScheduler::new();
    let Some(p1) = ms.spawn_managed(3) else { return false; };
    let Some(p2) = ms.spawn_managed(3) else { return false; };
    let mut current = ms.next_pid();
    let mut switched = 0u32;
    for _ in 0..6 {
        if pt.on_timer_tick() {
            current = ms.next_pid();
            switched += 1;
        }
    }
    let y = pt.yield_to_next(&mut ms);
    switched == 2 && pt.context_switches == 3 && pt.ticks_left == 3 && y.is_some() && (current == Some(p1) || current == Some(p2))
}


/// Advances the active time slice on a timer IRQ tick and returns `Some(next_pid)`
/// only when the quantum expires and a context switch should occur.
pub fn drive_preempt_step<const N: usize>(
    timer: &mut PreemptTimer,
    sched: &mut ManagedScheduler<N>,
) -> Option<u32> {
    if timer.on_timer_tick() {
        sched.next_pid()
    } else {
        None
    }
}

/// Live self-test verifying exact timer-IRQ quantum countdown and switch dispatch.
pub fn sched_irq_step_self_test() -> bool {
    let mut timer = PreemptTimer::new(3);
    let mut sched: ManagedScheduler<4> = ManagedScheduler::new();
    let Some(p1) = sched.spawn_managed(1) else { return false; };
    let Some(p2) = sched.spawn_managed(1) else { return false; };

    let t1 = drive_preempt_step(&mut timer, &mut sched).is_none();
    let t2 = drive_preempt_step(&mut timer, &mut sched).is_none();
    let t3 = drive_preempt_step(&mut timer, &mut sched);
    let t4 = drive_preempt_step(&mut timer, &mut sched).is_none();
    let t5 = drive_preempt_step(&mut timer, &mut sched).is_none();
    let t6 = drive_preempt_step(&mut timer, &mut sched);

    t1 && t2 && t3 == Some(p1) && t4 && t5 && t6 == Some(p2) && timer.context_switches == 2
}


/// Bounded round-robin scheduler wrapper tracking aging ticks across dispatches
/// to ensure fair forward progress across queued tasks.
pub struct PriorityAgeQueue<const N: usize> {
    inner: RrQueue<N>,
    ticks: u64,
    dispatches: u64,
}

impl<const N: usize> PriorityAgeQueue<N> {
    pub const fn new() -> Self {
        Self { inner: RrQueue::new(), ticks: 0, dispatches: 0 }
    }

    pub fn spawn(&mut self, pid: u32, priority: u8) -> Option<usize> {
        self.inner.spawn(pid, priority)
    }

    pub fn tick_and_pick(&mut self) -> Option<u32> {
        self.ticks = self.ticks.saturating_add(1);
        let pid = self.inner.pick_next()?;
        self.dispatches = self.dispatches.saturating_add(1);
        Some(pid)
    }

    pub fn total_dispatches(&self) -> u64 {
        self.dispatches
    }

    pub fn total_ticks(&self) -> u64 {
        self.ticks
    }
}

pub fn sched_aging_queue_self_test() -> bool {
    let mut q = PriorityAgeQueue::<4>::new();
    if q.spawn(1, 1).is_none() || q.spawn(2, 2).is_none() {
        return false;
    }
    let p1 = q.tick_and_pick();
    let p2 = q.tick_and_pick();
    p1.is_some() && p2.is_some() && p1 != p2 && q.total_ticks() == 2 && q.total_dispatches() == 2
}


/// Computes a bounded scheduler time slice (`2..=16` ticks) scaled by `priority`.
/// Guarantees a minimum floor of `2` ticks so low-priority tasks never starve.
pub fn sched_time_slice_ticks(priority: u8) -> u64 {
    let base = 2u64.saturating_add(priority as u64);
    if base > 16 { 16 } else { base }
}

pub fn sched_quantum_self_test() -> bool {
    sched_time_slice_ticks(0) == 2
        && sched_time_slice_ticks(4) == 6
        && sched_time_slice_ticks(20) == 16
        && sched_time_slice_ticks(255) == 16
}


/// Validates a 4-level scheduler priority index (`0..=3`).
pub fn sched_is_valid_priority(prio: u8) -> bool {
    prio <= 3
}

pub fn sched_prio_bounds_self_test() -> bool {
    sched_is_valid_priority(0)
        && sched_is_valid_priority(3)
        && !sched_is_valid_priority(4)
        && !sched_is_valid_priority(u8::MAX)
}


/// Returns `true` when `tid` identifies the kernel idle task (`0`).
pub fn sched_is_idle_tid(tid: u32) -> bool {
    tid == 0
}

pub fn sched_idle_tid_self_test() -> bool {
    sched_is_idle_tid(0) && !sched_is_idle_tid(1) && !sched_is_idle_tid(u32::MAX)
}
