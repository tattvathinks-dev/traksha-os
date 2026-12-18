use core::arch::{asm, global_asm};
use core::fmt::Write;
use tsos_identity::ATTRIBUTION_BANNER;

use crate::discovery::HardwareProfile;
use crate::hal::x86_64::serial::SerialPort;
use crate::memory::AdaptiveMemoryManager;

const USER_CODE_VADDR: u64 = 0x0000_0000_0040_0000;
const USER_STACK_VADDR: u64 = 0x0000_0000_0040_1000;

#[repr(align(16))]
#[allow(dead_code)]
struct SyscallStack([u8; 16384]);

static mut SYSCALL_STACK: SyscallStack = SyscallStack([0; 16384]);

#[no_mangle]
static mut SAVED_KERNEL_RSP: u64 = 0;

#[no_mangle]
static mut SYSCALL_STACK_TOP: u64 = 0;

#[no_mangle]
static mut USER_SCRATCH_RSP: u64 = 0;

extern "C" {
    fn tsos_syscall_entry();
    fn tsos_enter_ring3(entry: u64, user_rsp: u64);
    fn tsos_exit_to_kernel() -> !;
}

global_asm!(
    ".globl tsos_enter_ring3",
    "tsos_enter_ring3:",
    "push rbx",
    "push rbp",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "mov [rip + SAVED_KERNEL_RSP], rsp",
    "push 0x1B",        // User SS (0x18 | 3)
    "push rsi",         // User RSP
    "push 0x202",       // User RFLAGS (IF=1)
    "push 0x23",        // User CS (0x20 | 3)
    "push rdi",         // User RIP
    "iretq",

    ".globl tsos_syscall_entry",
    "tsos_syscall_entry:",
    "mov [rip + USER_SCRATCH_RSP], rsp",
    "mov rsp, [rip + SYSCALL_STACK_TOP]",
    "push [rip + USER_SCRATCH_RSP]",
    "push rcx",         // User RIP
    "push r11",         // User RFLAGS
    "mov rdi, rax",     // arg0 = syscall number
    "call tsos_syscall_dispatch",
    "pop r11",
    "pop rcx",
    "pop rsp",
    "sysretq",

    ".globl tsos_exit_to_kernel",
    "tsos_exit_to_kernel:",
    "mov rsp, [rip + SAVED_KERNEL_RSP]",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop rbp",
    "pop rbx",
    "ret",
);

#[no_mangle]
pub extern "C" fn tsos_syscall_dispatch(num: u64) -> u64 {
    let mut serial = SerialPort;
    match num {
        1 => {
            let _ = writeln!(serial, "[RING3-SYSCALL] SYS_IDENTITY from CPL=3 -> {}", ATTRIBUTION_BANNER);
            0
        }
        crate::ipc::SYS_ABI_VERSION => 0x0001_0000,
        crate::ipc::SYS_INPUT_POLL => match crate::input::pop() {
            Some(crate::input::InputEvent::Key(k)) => k.ascii as u64,
            _ => 0,
        },
        crate::ipc::SYS_IPC_SEND => {
            if crate::ipc::send(1, 2, 0x0102, b"SYSCALL-PING") { 0 } else { 1 }
        }
        crate::ipc::SYS_IPC_RECV => match crate::ipc::recv(2) {
            Some(m) => m.len as u64,
            None => 0,
        },
        crate::ipc::SYS_EXIT => {
            let _ = writeln!(serial, "[RING3-SYSCALL] SYS_EXIT(0) from CPL=3 -> returning to Kernel Ring 0");
            unsafe { tsos_exit_to_kernel() }
        }
        _ => u64::MAX,
    }
}

unsafe fn wrmsr(msr: u32, val: u64) {
    let low = val as u32;
    let high = (val >> 32) as u32;
    asm!("wrmsr", in("ecx") msr, in("eax") low, in("edx") high, options(nomem, nostack));
}

unsafe fn rdmsr(msr: u32) -> u64 {
    let low: u32;
    let high: u32;
    asm!("rdmsr", in("ecx") msr, out("eax") low, out("edx") high, options(nomem, nostack));
    ((high as u64) << 32) | (low as u64)
}

pub fn init_syscalls() {
    unsafe {
        SYSCALL_STACK_TOP = core::ptr::addr_of!(SYSCALL_STACK) as u64 + 16384;
        let efer = rdmsr(0xC000_0080);
        wrmsr(0xC000_0080, efer | 1); // Enable SCE
        wrmsr(0xC000_0081, (0x0010u64 << 48) | (0x0008u64 << 32)); // STAR
        wrmsr(0xC000_0082, tsos_syscall_entry as *const () as u64); // LSTAR
        wrmsr(0xC000_0084, 0x200); // FMASK (clear IF)
    }
}

fn map_user_page(vaddr: u64, phys: u64, hhdm: u64, mem: &mut AdaptiveMemoryManager) -> bool {
    let cr3: u64;
    unsafe { asm!("mov {}, cr3", out(reg) cr3, options(nomem, nostack)) };
    let mut table_phys = cr3 & 0x000F_FFFF_FFFF_F000;

    let indices = [
        ((vaddr >> 39) & 0x1FF) as usize,
        ((vaddr >> 30) & 0x1FF) as usize,
        ((vaddr >> 21) & 0x1FF) as usize,
    ];

    for idx in indices {
        let table = (table_phys + hhdm) as *mut u64;
        unsafe {
            let entry = table.add(idx).read_volatile();
            if (entry & 1) == 0 {
                let new_frame = match mem.alloc_frame() {
                    Some(f) => f,
                    None => return false,
                };
                core::ptr::write_bytes((new_frame + hhdm) as *mut u8, 0, 4096);
                table.add(idx).write_volatile(new_frame | 0x07);
                table_phys = new_frame;
            } else {
                table.add(idx).write_volatile(entry | 0x04);
                table_phys = entry & 0x000F_FFFF_FFFF_F000;
            }
        }
    }

    let pt_idx = ((vaddr >> 12) & 0x1FF) as usize;
    let pt = (table_phys + hhdm) as *mut u64;
    unsafe {
        pt.add(pt_idx).write_volatile((phys & 0x000F_FFFF_FFFF_F000) | 0x07);
        asm!("invlpg [{}]", in(reg) vaddr, options(nostack, preserves_flags));
    }
    true
}

pub fn run_ring3_test(profile: &HardwareProfile, mem: &mut AdaptiveMemoryManager) -> bool {
    let code_phys = match mem.alloc_frame() {
        Some(f) => f,
        None => return false,
    };
    let stack_phys = match mem.alloc_frame() {
        Some(f) => f,
        None => return false,
    };

    if !map_user_page(USER_CODE_VADDR, code_phys, profile.hhdm_offset, mem)
        || !map_user_page(USER_STACK_VADDR, stack_phys, profile.hhdm_offset, mem)
    {
        return false;
    }

    // Ring 3 machine code:
    // mov eax, 1 (SYS_IDENTITY); syscall; mov eax, 60 (SYS_EXIT); syscall
    let user_code: [u8; 14] = [
        0xB8, 0x01, 0x00, 0x00, 0x00,
        0x0F, 0x05,
        0xB8, 0x3C, 0x00, 0x00, 0x00,
        0x0F, 0x05,
    ];

    unsafe {
        let code_dst = (code_phys + profile.hhdm_offset) as *mut u8;
        core::ptr::copy_nonoverlapping(user_code.as_ptr(), code_dst, user_code.len());
        tsos_enter_ring3(USER_CODE_VADDR, USER_STACK_VADDR + 4080);
    }
    true
}
