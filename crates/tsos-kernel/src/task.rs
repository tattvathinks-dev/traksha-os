use core::arch::global_asm;
use core::fmt::Write;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::hal::x86_64::serial::SerialPort;

const MAX_TASKS: usize = 4;
const STACK_SIZE: usize = 16384;

#[repr(align(16))]
#[derive(Copy, Clone)]
#[allow(dead_code)]
struct TaskStack([u8; STACK_SIZE]);

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum TaskState {
    Unused,
    Ready,
    Running,
    Done,
}

impl TaskState {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskState::Unused => "UNUSED",
            TaskState::Ready => "READY",
            TaskState::Running => "RUNNING",
            TaskState::Done => "DONE",
        }
    }
}

#[derive(Copy, Clone)]
pub struct TaskMeta {
    pub id: usize,
    pub name: &'static str,
    pub state: TaskState,
    pub switches: u64,
}

static mut TASK_STACKS: [TaskStack; MAX_TASKS] = [TaskStack([0; STACK_SIZE]); MAX_TASKS];
static mut TASK_RSP: [u64; MAX_TASKS] = [0; MAX_TASKS];
static mut TASK_META: [TaskMeta; MAX_TASKS] = [
    TaskMeta { id: 0, name: "tsos-shell", state: TaskState::Running, switches: 1 },
    TaskMeta { id: 1, name: "worker-telemetry", state: TaskState::Unused, switches: 0 },
    TaskMeta { id: 2, name: "worker-compute", state: TaskState::Unused, switches: 0 },
    TaskMeta { id: 3, name: "idle-watchdog", state: TaskState::Unused, switches: 0 },
];

static TOTAL_SWITCHES: AtomicU64 = AtomicU64::new(0);
static mut CURRENT_TASK: usize = 0;

extern "C" {
    fn tsos_switch_context(old_rsp: *mut u64, new_rsp: u64);
}

global_asm!(
    ".globl tsos_switch_context",
    "tsos_switch_context:",
    "push rbp",
    "push rbx",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "mov [rdi], rsp",
    "mov rsp, rsi",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop rbx",
    "pop rbp",
    "ret",
);

fn yield_to(next: usize) {
    unsafe {
        let prev = CURRENT_TASK;
        if prev == next {
            return;
        }
        if TASK_META[prev].state == TaskState::Running {
            TASK_META[prev].state = TaskState::Ready;
        }
        TASK_META[next].state = TaskState::Running;
        TASK_META[next].switches += 1;
        CURRENT_TASK = next;
        TOTAL_SWITCHES.fetch_add(1, Ordering::Relaxed);

        let old_ptr = core::ptr::addr_of_mut!(TASK_RSP[prev]);
        let new_rsp = TASK_RSP[next];
        tsos_switch_context(old_ptr, new_rsp);
    }
}

extern "C" fn worker_telemetry_entry() -> ! {
    let mut serial = SerialPort;
    for step in 1..=3u32 {
        let _ = writeln!(serial, "[TASK-1]    worker-telemetry  step {}/3 -> yielding", step);
        yield_to(2);
    }
    unsafe { TASK_META[1].state = TaskState::Done; }
    loop {
        yield_to(0);
    }
}

extern "C" fn worker_compute_entry() -> ! {
    let mut serial = SerialPort;
    for step in 1..=3u32 {
        let _ = writeln!(serial, "[TASK-2]    worker-compute    step {}/3 -> yielding", step);
        yield_to(0);
    }
    unsafe { TASK_META[2].state = TaskState::Done; }
    loop {
        yield_to(0);
    }
}

fn init_task_stack(slot: usize, name: &'static str, entry: extern "C" fn() -> !) {
    unsafe {
        let stack_base = core::ptr::addr_of!(TASK_STACKS[slot]) as u64;
        let top = (stack_base + STACK_SIZE as u64) & !0x0F;
        let sp = (top - 56) as *mut u64;
        sp.add(6).write(entry as *const () as u64); // return RIP
        sp.add(5).write(0); // rbp
        sp.add(4).write(0); // rbx
        sp.add(3).write(0); // r12
        sp.add(2).write(0); // r13
        sp.add(1).write(0); // r14
        sp.add(0).write(0); // r15
        TASK_RSP[slot] = sp as u64;
        TASK_META[slot] = TaskMeta {
            id: slot,
            name,
            state: TaskState::Ready,
            switches: 0,
        };
    }
}

pub fn run_scheduler_demo() -> u64 {
    let start = TOTAL_SWITCHES.load(Ordering::Relaxed);
    init_task_stack(1, "worker-telemetry", worker_telemetry_entry);
    init_task_stack(2, "worker-compute", worker_compute_entry);

    for _ in 0..3 {
        yield_to(1);
    }
    unsafe {
        TASK_META[0].state = TaskState::Running;
        CURRENT_TASK = 0;
    }
    TOTAL_SWITCHES.load(Ordering::Relaxed).saturating_sub(start)
}

pub fn list_tasks<W: Write>(w: &mut W) {
    unsafe {
        for i in 0..MAX_TASKS {
            let m = TASK_META[i];
            if m.state != TaskState::Unused {
                let _ = writeln!(w, "  [{}] {:<18} state={:<7} switches={}", m.id, m.name, m.state.as_str(), m.switches);
            }
        }
    }
    let _ = writeln!(w, "  Total context switches: {}", TOTAL_SWITCHES.load(Ordering::Relaxed));
}

pub fn total_switches() -> u64 {
    TOTAL_SWITCHES.load(Ordering::Relaxed)
}

pub fn active_task_count() -> usize {
    let mut n = 0usize;
    unsafe {
        for i in 0..MAX_TASKS {
            if TASK_META[i].state != TaskState::Unused {
                n += 1;
            }
        }
    }
    n
}

/// Guarded downward-growing task stack geometry (`guard_end..stack_top`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct StackGuardBounds {
    pub guard_base: u64,
    pub guard_size: u64,
    pub stack_top: u64,
}

/// Aligns a downward-growing stack pointer to the System V AMD64 16-byte boundary.
pub fn align_stack_down_16(sp: u64) -> u64 {
    sp & !0x0Fu64
}

impl StackGuardBounds {
    pub const fn new(guard_base: u64, guard_size: u64, usable_size: u64) -> Option<Self> {
        if guard_size == 0 || usable_size == 0 {
            return None;
        }
        let usable_base = match guard_base.checked_add(guard_size) {
            Some(v) => v,
            None => return None,
        };
        let stack_top = match usable_base.checked_add(usable_size) {
            Some(v) => v,
            None => return None,
        };
        Some(Self { guard_base, guard_size, stack_top })
    }

    pub fn usable_base(&self) -> u64 {
        self.guard_base.saturating_add(self.guard_size)
    }

    /// Returns `true` if `sp` is strictly inside usable bounds and 16-byte aligned.
    pub fn is_sp_safe(&self, sp: u64) -> bool {
        sp >= self.usable_base() && sp <= self.stack_top && (sp & 0x0F) == 0
    }
}

/// Self-test for System V 16-byte stack alignment & guard-page overflow bounds checking.
pub fn task_abi_self_test() -> bool {
    let ok_align = align_stack_down_16(0x100F) == 0x1000
        && align_stack_down_16(0x2000) == 0x2000;

    let sb = match StackGuardBounds::new(0x4000_0000, 0x1000, 0x4000) {
        Some(s) => s,
        None => return false,
    };
    let ok_bounds = sb.usable_base() == 0x4000_1000
        && sb.stack_top == 0x4000_5000
        && sb.is_sp_safe(0x4000_5000)
        && sb.is_sp_safe(0x4000_1000)
        && !sb.is_sp_safe(0x4000_0FF0) // inside guard page!
        && !sb.is_sp_safe(0x4000_1008) // misaligned (not 16B)
        && !sb.is_sp_safe(0x4000_5010) // above stack top
        && StackGuardBounds::new(0, 0, 0x4000).is_none();

    ok_align && ok_bounds
}

/// O(1) 64-task ID pool backed by shared `tsos_identity::Bitmap64`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TaskSlotPool {
    slots: tsos_identity::Bitmap64,
}

impl TaskSlotPool {
    pub const fn new() -> Self {
        Self { slots: tsos_identity::Bitmap64::new() }
    }

    pub fn alloc_tid(&mut self) -> Option<u32> {
        self.slots.alloc_first_free()
    }

    pub fn free_tid(&mut self, tid: u32) -> bool {
        self.slots.clear(tid)
    }

    pub const fn active_count(&self) -> u32 {
        self.slots.used_count()
    }
}

/// Self-test proving `task.rs` delegates TID allocation to `tsos_identity::Bitmap64`.
pub fn task_bitmap_wired_self_test() -> bool {
    let mut pool = TaskSlotPool::new();
    let ok_a = pool.alloc_tid() == Some(0) && pool.alloc_tid() == Some(1) && pool.active_count() == 2;
    let ok_reuse = pool.free_tid(0) && pool.alloc_tid() == Some(0) && !pool.free_tid(64);
    ok_a && ok_reuse
}


/// x86_64 SysV ABI callee-saved context frame for safe kernel/task switching.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TaskContextFrame {
    pub rbx: u64,
    pub rbp: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub rsp: u64,
    pub rip: u64,
    pub rflags: u64,
}

impl TaskContextFrame {
    /// Initializes a clean task frame aligned to 16 bytes inside `guard` with `IF=1` (`0x202`).
    pub fn init_for_entry(entry_rip: u64, guard: &StackGuardBounds) -> Option<Self> {
        if entry_rip == 0 {
            return None;
        }
        let sp = align_stack_down_16(guard.stack_top.saturating_sub(16));
        if !guard.is_sp_safe(sp) {
            return None;
        }
        Some(Self {
            rbx: 0,
            rbp: sp,
            r12: 0,
            r13: 0,
            r14: 0,
            r15: 0,
            rsp: sp,
            rip: entry_rip,
            rflags: 0x202,
        })
    }

    /// Validates non-null entry, 16-byte stack alignment, and guard-page bounds.
    pub fn is_valid(&self, guard: &StackGuardBounds) -> bool {
        self.rip != 0
            && (self.rsp & 0xF) == 0
            && guard.is_sp_safe(self.rsp)
            && (self.rflags & 0x2) != 0
    }
}

/// Live self-test verifying `TaskContextFrame` ABI alignment, guard bounds & RFLAGS.
pub fn task_ctx_frame_self_test() -> bool {
    let Some(guard) = StackGuardBounds::new(0x0010_0000, 0x1000, 0x4000) else {
        return false;
    };
    let deny_null = TaskContextFrame::init_for_entry(0, &guard).is_none();
    let Some(frame) = TaskContextFrame::init_for_entry(0xFFFF_8000_0020_1000, &guard) else {
        return false;
    };
    let ok_valid = frame.is_valid(&guard) && frame.rflags == 0x202 && (frame.rsp & 0xF) == 0;
    let mut bad = frame;
    bad.rsp = guard.guard_base + 0x10;
    let deny_guard = !bad.is_valid(&guard);
    deny_null && ok_valid && deny_guard
}


/// Validates legal cooperative task state transitions to prevent jumping directly
/// from `Unused` or `Done` into `Running`.
pub fn can_transition_task_state(from: TaskState, to: TaskState) -> bool {
    matches!(
        (from, to),
        (TaskState::Unused, TaskState::Ready)
            | (TaskState::Ready, TaskState::Running)
            | (TaskState::Running, TaskState::Ready)
            | (TaskState::Running, TaskState::Done)
            | (TaskState::Done, TaskState::Unused)
    )
}

pub fn task_state_fsm_self_test() -> bool {
    can_transition_task_state(TaskState::Unused, TaskState::Ready)
        && can_transition_task_state(TaskState::Ready, TaskState::Running)
        && can_transition_task_state(TaskState::Running, TaskState::Ready)
        && can_transition_task_state(TaskState::Running, TaskState::Done)
        && can_transition_task_state(TaskState::Done, TaskState::Unused)
        && !can_transition_task_state(TaskState::Unused, TaskState::Running)
        && !can_transition_task_state(TaskState::Done, TaskState::Ready)
}


/// Verifies a kernel task stack top is 16-byte aligned and in higher-half canonical space.
pub fn task_is_valid_stack_top(rsp: u64) -> bool {
    rsp >= 0xFFFF_8000_0000_0000 && (rsp & 0x0F) == 0
}

pub fn task_stack_align_self_test() -> bool {
    task_is_valid_stack_top(0xFFFF_8000_0020_4000)
        && !task_is_valid_stack_top(0xFFFF_8000_0020_4008)
        && !task_is_valid_stack_top(0x0000_0000_0040_0000)
        && !task_is_valid_stack_top(0)
}


/// Returns `true` when `tid` is a valid non-zero task ID strictly below `max_tids`.
pub fn task_is_valid_tid(tid: u32, max_tids: u32) -> bool {
    tid > 0 && tid < max_tids
}

pub fn task_tid_bounds_self_test() -> bool {
    task_is_valid_tid(1, 64)
        && task_is_valid_tid(63, 64)
        && !task_is_valid_tid(0, 64)
        && !task_is_valid_tid(64, 64)
        && !task_is_valid_tid(1, 0)
}


/// Returns `true` when `sp` is non-zero and 16-byte aligned per System V AMD64 ABI.
pub fn task_is_aligned_stack_16(sp: u64) -> bool {
    sp != 0 && (sp & 0x0F) == 0
}

pub fn v17_milestone_task_self_test() -> bool {
    task_is_aligned_stack_16(0xFFFF_8000_0010_0000)
        && !task_is_aligned_stack_16(0)
        && !task_is_aligned_stack_16(0x1008)
        && tsos_identity::identity_full_audit_self_test()
}


/// Returns `true` when task exit status indicates clean success (`0`).
pub fn task_is_success_exit_code(code: i32) -> bool {
    code == 0
}

pub fn task_exit_ok_self_test() -> bool {
    task_is_success_exit_code(0)
        && !task_is_success_exit_code(1)
        && !task_is_success_exit_code(-1)
}
