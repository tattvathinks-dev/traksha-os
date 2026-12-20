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
