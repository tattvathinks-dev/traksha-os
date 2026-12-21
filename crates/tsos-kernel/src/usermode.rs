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

/// Standard ELF64 header constants for x86_64 Ring 3 usermode binaries.
pub const ELF64_MAGIC: [u8; 4] = [0x7F, b'E', b'L', b'F'];
pub const ELF64_CLASS_64: u8 = 2;
pub const ELF64_DATA_LE: u8 = 1;
pub const ELF64_TYPE_EXEC: u16 = 2;
pub const ELF64_TYPE_DYN: u16 = 3;
pub const ELF64_MACH_X86_64: u16 = 0x3E;
pub const ELF64_HDR_LEN: usize = 64;
/// Highest canonical lower-half virtual address permitted for Ring 3 entry points.
pub const USER_VA_MAX: u64 = 0x0000_7FFF_FFFF_FFFF;

/// Validated metadata extracted from a 64-byte ELF64 binary header.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Elf64Header {
    pub e_type: u16,
    pub e_machine: u16,
    pub entry: u64,
    pub phoff: u64,
    pub phnum: u16,
    pub phentsize: u16,
}

/// Strictly validates an ELF64 x86_64 executable header & blocks non-canonical/kernel entry VAs.
pub fn parse_elf64_header(buf: &[u8]) -> Option<Elf64Header> {
    if buf.len() < ELF64_HDR_LEN || buf[0..4] != ELF64_MAGIC {
        return None;
    }
    if buf[4] != ELF64_CLASS_64 || buf[5] != ELF64_DATA_LE {
        return None;
    }
    let e_type = u16::from_le_bytes([buf[16], buf[17]]);
    let e_machine = u16::from_le_bytes([buf[18], buf[19]]);
    if (e_type != ELF64_TYPE_EXEC && e_type != ELF64_TYPE_DYN) || e_machine != ELF64_MACH_X86_64 {
        return None;
    }
    let entry = u64::from_le_bytes([buf[24], buf[25], buf[26], buf[27], buf[28], buf[29], buf[30], buf[31]]);
    if entry == 0 || entry > USER_VA_MAX {
        return None;
    }
    let phoff = u64::from_le_bytes([buf[32], buf[33], buf[34], buf[35], buf[36], buf[37], buf[38], buf[39]]);
    let phentsize = u16::from_le_bytes([buf[54], buf[55]]);
    let phnum = u16::from_le_bytes([buf[56], buf[57]]);
    Some(Elf64Header { e_type, e_machine, entry, phoff, phnum, phentsize })
}

/// Self-test for ELF64 x86_64 header parsing, kernel-VA rejection & bad-magic/arch guards.
pub fn elf64_abi_self_test() -> bool {
    let mut hdr = [0u8; ELF64_HDR_LEN];
    hdr[0..4].copy_from_slice(&ELF64_MAGIC);
    hdr[4] = ELF64_CLASS_64;
    hdr[5] = ELF64_DATA_LE;
    hdr[6] = 1; // EI_VERSION = EV_CURRENT
    hdr[16..18].copy_from_slice(&ELF64_TYPE_EXEC.to_le_bytes());
    hdr[18..20].copy_from_slice(&ELF64_MACH_X86_64.to_le_bytes());
    hdr[24..32].copy_from_slice(&0x0000_0000_0040_1000u64.to_le_bytes());
    hdr[32..40].copy_from_slice(&64u64.to_le_bytes());
    hdr[54..56].copy_from_slice(&56u16.to_le_bytes());
    hdr[56..58].copy_from_slice(&2u16.to_le_bytes());

    let ok_valid = parse_elf64_header(&hdr)
        .map(|h| h.entry == 0x40_1000 && h.phoff == 64 && h.phnum == 2 && h.phentsize == 56)
        .unwrap_or(false);

    let mut kern_entry = hdr;
    kern_entry[24..32].copy_from_slice(&0xFFFF_8000_0010_0000u64.to_le_bytes());
    let ok_va_guard = parse_elf64_header(&kern_entry).is_none();

    let mut bad_arch = hdr;
    bad_arch[18..20].copy_from_slice(&0x00B7u16.to_le_bytes()); // AArch64 rejected on x86_64
    let ok_arch_guard = parse_elf64_header(&bad_arch).is_none();

    let mut bad_magic = hdr;
    bad_magic[0] = 0x00;
    let ok_magic = parse_elf64_header(&bad_magic).is_none()
        && parse_elf64_header(&hdr[..32]).is_none();

    ok_valid && ok_va_guard && ok_arch_guard && ok_magic
}

/// Standard ELF64 Program Header constants & W^X permission flags.
pub const ELF_PT_LOAD: u32 = 1;
pub const ELF_PF_X: u32 = 1;
pub const ELF_PF_W: u32 = 2;
pub const ELF_PF_R: u32 = 4;
pub const ELF64_PHDR_LEN: usize = 56;

/// Validated loadable (`PT_LOAD`) ELF64 segment descriptor for Ring 3 isolation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Elf64Segment {
    pub vaddr: u64,
    pub offset: u64,
    pub filesz: u64,
    pub memsz: u64,
    pub flags: u32,
}

impl Elf64Segment {
    /// Returns true if the segment requests both Write and Execute (violates W^X).
    pub const fn is_wx_violation(&self) -> bool {
        (self.flags & ELF_PF_W) != 0 && (self.flags & ELF_PF_X) != 0
    }
}

/// Parses a 56-byte ELF64 `PT_LOAD` program header enforcing W^X & `USER_VA_MAX`.
pub fn parse_elf64_phdr(buf: &[u8]) -> Option<Elf64Segment> {
    if buf.len() < ELF64_PHDR_LEN {
        return None;
    }
    let p_type = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
    let flags = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
    if p_type != ELF_PT_LOAD {
        return None;
    }
    let offset = u64::from_le_bytes([buf[8], buf[9], buf[10], buf[11], buf[12], buf[13], buf[14], buf[15]]);
    let vaddr = u64::from_le_bytes([buf[16], buf[17], buf[18], buf[19], buf[20], buf[21], buf[22], buf[23]]);
    let filesz = u64::from_le_bytes([buf[32], buf[33], buf[34], buf[35], buf[36], buf[37], buf[38], buf[39]]);
    let memsz = u64::from_le_bytes([buf[40], buf[41], buf[42], buf[43], buf[44], buf[45], buf[46], buf[47]]);
    let seg = Elf64Segment { vaddr, offset, filesz, memsz, flags };
    if filesz > memsz || memsz == 0 || seg.is_wx_violation() {
        return None;
    }
    let end = vaddr.checked_add(memsz)?;
    if end > USER_VA_MAX {
        return None;
    }
    Some(seg)
}

/// Self-test for ELF64 `PT_LOAD` validation, W^X rejection & overflow guards.
pub fn elf64_phdr_self_test() -> bool {
    let make = |vaddr: u64, filesz: u64, memsz: u64, flags: u32| {
        let mut b = [0u8; ELF64_PHDR_LEN];
        b[0..4].copy_from_slice(&ELF_PT_LOAD.to_le_bytes());
        b[4..8].copy_from_slice(&flags.to_le_bytes());
        b[8..16].copy_from_slice(&0x1000u64.to_le_bytes());
        b[16..24].copy_from_slice(&vaddr.to_le_bytes());
        b[32..40].copy_from_slice(&filesz.to_le_bytes());
        b[40..48].copy_from_slice(&memsz.to_le_bytes());
        b
    };

    let ok_rx = parse_elf64_phdr(&make(0x40_1000, 4096, 4096, ELF_PF_R | ELF_PF_X))
        .map(|s| s.vaddr == 0x40_1000 && !s.is_wx_violation())
        .unwrap_or(false);
    let ok_rw = parse_elf64_phdr(&make(0x40_2000, 512, 4096, ELF_PF_R | ELF_PF_W)).is_some();
    let ok_wx = parse_elf64_phdr(&make(0x40_1000, 4096, 4096, ELF_PF_R | ELF_PF_W | ELF_PF_X)).is_none();
    let ok_ovf = parse_elf64_phdr(&make(USER_VA_MAX - 10, 16, 64, ELF_PF_R)).is_none();
    let ok_sz = parse_elf64_phdr(&make(0x40_1000, 8192, 4096, ELF_PF_R)).is_none();
    ok_rx && ok_rw && ok_wx && ok_ovf && ok_sz
}

/// Canonical Traksha OS (TSOS) Ring-3 syscall numbers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SyscallId {
    Exit = 0,
    Read = 1,
    Write = 2,
    Yield = 3,
    IpcSend = 4,
    SysInfo = 5,
}

/// Decodes a raw syscall register number into a validated `SyscallId`.
pub fn decode_syscall_id(num: u64) -> Option<SyscallId> {
    match num {
        0 => Some(SyscallId::Exit),
        1 => Some(SyscallId::Read),
        2 => Some(SyscallId::Write),
        3 => Some(SyscallId::Yield),
        4 => Some(SyscallId::IpcSend),
        5 => Some(SyscallId::SysInfo),
        _ => None,
    }
}

/// Validates that a Ring-3 pointer slice `(ptr, len)` lies strictly inside user space
/// (non-null, no overflow, strictly below `USER_VA_MAX`).
pub fn is_user_buf_safe(ptr: u64, len: u64) -> bool {
    if ptr == 0 || len == 0 {
        return false;
    }
    let Some(end) = ptr.checked_add(len) else {
        return false;
    };
    end <= USER_VA_MAX
}

/// Self-test for Ring-3 syscall decoding & user-pointer kernel-isolation guards.
pub fn syscall_abi_self_test() -> bool {
    let ok_ids = decode_syscall_id(0) == Some(SyscallId::Exit)
        && decode_syscall_id(2) == Some(SyscallId::Write)
        && decode_syscall_id(5) == Some(SyscallId::SysInfo)
        && decode_syscall_id(99).is_none();

    let ok_ptr = is_user_buf_safe(0x0000_0000_0040_0000, 4096)
        && !is_user_buf_safe(0, 64)                              // null deref blocked
        && !is_user_buf_safe(0x0000_0000_0040_0000, 0)           // zero-len blocked
        && !is_user_buf_safe(0xFFFF_8000_0000_0000, 16)          // kernel VA spoof blocked
        && !is_user_buf_safe(u64::MAX - 8, 32);                  // wrap-around blocked

    ok_ids && ok_ptr
}

/// Enforces non-escalating capability checks on Ring-3 syscalls via `tsos_identity`.
pub const fn check_syscall_cap(held_caps: u64, required_cap: u64) -> bool {
    tsos_identity::cap_has_all(held_caps, required_cap)
}

/// Strictly attenuates a child process capability set via `tsos_identity::cap_attenuate`.
pub const fn attenuate_user_caps(parent: u64, child_req: u64) -> Option<u64> {
    tsos_identity::cap_attenuate(parent, child_req)
}

/// Self-test proving `usermode.rs` enforces capability isolation through `tsos_identity`.
pub fn syscall_cap_wired_self_test() -> bool {
    let parent = tsos_identity::TSOS_CAP_IPC_SEND | tsos_identity::TSOS_CAP_UI_DRAW;
    check_syscall_cap(parent, tsos_identity::TSOS_CAP_IPC_SEND)
        && !check_syscall_cap(parent, tsos_identity::TSOS_CAP_NET_TX)
        && attenuate_user_caps(parent, tsos_identity::TSOS_CAP_UI_DRAW) == Some(tsos_identity::TSOS_CAP_UI_DRAW)
        && attenuate_user_caps(parent, tsos_identity::TSOS_CAP_READ_STORAGE).is_none()
}

/// Lifecycle state of a Ring-3 user-space process.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UserProcState {
    Empty,
    Ready,
    Running,
    Blocked,
    Exited,
}

/// Fixed-size Process Control Block (PCB) for isolated Ring-3 tasks.
#[derive(Clone, Copy)]
pub struct UserProc {
    pub pid: u32,
    pub parent_pid: u32,
    pub state: UserProcState,
    pub entry_rip: u64,
    pub user_rsp: u64,
    pub cr3_phys: u64,
    pub caps: u64,
    pub exit_code: i32,
}

impl UserProc {
    pub const fn empty() -> Self {
        Self {
            pid: 0,
            parent_pid: 0,
            state: UserProcState::Empty,
            entry_rip: 0,
            user_rsp: 0,
            cr3_phys: 0,
            caps: 0,
            exit_code: 0,
        }
    }
}

/// Allocation-free Ring-3 PCB table enforcing capability attenuation & user VA bounds.
pub struct UserProcTable<const N: usize> {
    slots: [UserProc; N],
    next_pid: u32,
}

impl<const N: usize> UserProcTable<N> {
    pub const fn new() -> Self {
        Self { slots: [UserProc::empty(); N], next_pid: 1 }
    }

    pub fn spawn_root(&mut self, entry_rip: u64, user_rsp: u64, cr3_phys: u64, caps: u64) -> Option<u32> {
        if !is_user_buf_safe(entry_rip, 1) || !is_user_buf_safe(user_rsp.saturating_sub(16), 16) || cr3_phys == 0 {
            return None;
        }
        let slot = self.slots.iter_mut().find(|s| s.state == UserProcState::Empty)?;
        let pid = self.next_pid;
        self.next_pid = self.next_pid.wrapping_add(1);
        *slot = UserProc { pid, parent_pid: 0, state: UserProcState::Ready, entry_rip, user_rsp, cr3_phys, caps, exit_code: 0 };
        Some(pid)
    }

    /// Spawns a child process strictly attenuating capabilities against its parent.
    pub fn spawn_child(&mut self, parent_pid: u32, entry_rip: u64, user_rsp: u64, cr3_phys: u64, req_caps: u64) -> Option<u32> {
        let parent_caps = self.slots.iter().find(|s| s.pid == parent_pid && s.state != UserProcState::Empty && s.state != UserProcState::Exited)?.caps;
        let child_caps = attenuate_user_caps(parent_caps, req_caps)?;
        if !is_user_buf_safe(entry_rip, 1) || !is_user_buf_safe(user_rsp.saturating_sub(16), 16) || cr3_phys == 0 {
            return None;
        }
        let slot = self.slots.iter_mut().find(|s| s.state == UserProcState::Empty)?;
        let pid = self.next_pid;
        self.next_pid = self.next_pid.wrapping_add(1);
        *slot = UserProc { pid, parent_pid, state: UserProcState::Ready, entry_rip, user_rsp, cr3_phys, caps: child_caps, exit_code: 0 };
        Some(pid)
    }

    pub fn exit_proc(&mut self, pid: u32, code: i32) -> bool {
        if let Some(s) = self.slots.iter_mut().find(|s| s.pid == pid && s.state != UserProcState::Empty) {
            s.state = UserProcState::Exited;
            s.exit_code = code;
            true
        } else {
            false
        }
    }

    pub fn mark_running(&mut self, pid: u32) -> bool {
        if let Some(s) = self.slots.iter_mut().find(|s| s.pid == pid && s.state == UserProcState::Ready) {
            s.state = UserProcState::Running;
            true
        } else {
            false
        }
    }

    pub fn block_proc(&mut self, pid: u32) -> bool {
        if let Some(s) = self.slots.iter_mut().find(|s| s.pid == pid && s.state == UserProcState::Running) {
            s.state = UserProcState::Blocked;
            true
        } else {
            false
        }
    }

    pub fn wake_proc(&mut self, pid: u32) -> bool {
        if let Some(s) = self.slots.iter_mut().find(|s| s.pid == pid && s.state == UserProcState::Blocked) {
            s.state = UserProcState::Ready;
            true
        } else {
            false
        }
    }

    pub fn get_proc(&self, pid: u32) -> Option<UserProc> {
        self.slots.iter().copied().find(|s| s.pid == pid && s.state != UserProcState::Empty)
    }

    pub fn active_count(&self) -> usize {
        self.slots.iter().filter(|s| matches!(s.state, UserProcState::Ready | UserProcState::Running | UserProcState::Blocked)).count()
    }
}

/// Merge-ready self-test verifying Ring-3 PCB lifecycle, VA bounds, and cap attenuation.
#[allow(dead_code)] // Registered in shell.rs during main merge
pub fn user_proc_table_self_test() -> bool {
    let mut tbl: UserProcTable<4> = UserProcTable::new();
    let root_caps = tsos_identity::TSOS_CAP_IPC_SEND | tsos_identity::TSOS_CAP_UI_DRAW;
    let Some(root) = tbl.spawn_root(0x40_0000, 0x80_0000, 0x2000, root_caps) else { return false; };
    let block_escalate = tbl.spawn_child(root, 0x40_1000, 0x80_1000, 0x3000, tsos_identity::TSOS_CAP_NET_TX).is_none();
    let block_kern_va = tbl.spawn_child(root, 0xFFFF_8000_0000_0000, 0x80_1000, 0x3000, tsos_identity::TSOS_CAP_IPC_SEND).is_none();
    let Some(child) = tbl.spawn_child(root, 0x40_1000, 0x80_1000, 0x3000, tsos_identity::TSOS_CAP_IPC_SEND) else { return false; };
    let ok_active = tbl.active_count() == 2;
    let ok_exit = tbl.exit_proc(child, 0) && tbl.active_count() == 1;
    block_escalate && block_kern_va && ok_active && ok_exit
}

/// Planned ELF64 `PT_LOAD` mapping segment validated for Ring-3 address-space isolation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Elf64SegPlan {
    pub vaddr: u64,
    pub memsz: u64,
    pub writable: bool,
    pub executable: bool,
}

/// Validates a set of ELF64 load segments: strict W^X, user-VA bounds, and zero overlaps.
pub fn validate_elf64_load_plan(segs: &[Elf64SegPlan]) -> bool {
    if segs.is_empty() {
        return false;
    }
    let mut i = 0;
    while i < segs.len() {
        let a = segs[i];
        // Strict W^X: never map a page both writable and executable
        if (a.writable && a.executable) || !is_user_buf_safe(a.vaddr, a.memsz) {
            return false;
        }
        let Some(a_end) = a.vaddr.checked_add(a.memsz) else { return false; };
        let mut j = i + 1;
        while j < segs.len() {
            let b = segs[j];
            let Some(b_end) = b.vaddr.checked_add(b.memsz) else { return false; };
            if a.vaddr < b_end && b.vaddr < a_end {
                return false;
            }
            j += 1;
        }
        i += 1;
    }
    true
}

/// Merge-ready self-test exercising full PCB transitions & ELF64 W^X load plan checks.
#[allow(dead_code)] // Registered in shell.rs during main merge
pub fn user_elf_plan_and_lifecycle_self_test() -> bool {
    let mut tbl: UserProcTable<4> = UserProcTable::new();
    let caps = tsos_identity::TSOS_CAP_IPC_SEND;
    let Some(root) = tbl.spawn_root(0x40_0000, 0x80_0000, 0x2000, caps) else { return false; };
    let Some(child) = tbl.spawn_child(root, 0x40_2000, 0x80_2000, 0x3000, caps) else { return false; };
    let ok_run = tbl.mark_running(child) && tbl.block_proc(child) && tbl.wake_proc(child);
    let ok_meta = match tbl.get_proc(child) {
        Some(p) => p.parent_pid == root && p.entry_rip == 0x40_2000 && p.user_rsp == 0x80_2000 && p.cr3_phys == 0x3000,
        None => false,
    };
    let good_segs = [
        Elf64SegPlan { vaddr: 0x40_0000, memsz: 0x1000, writable: false, executable: true },
        Elf64SegPlan { vaddr: 0x60_0000, memsz: 0x2000, writable: true, executable: false },
    ];
    let bad_wx = [Elf64SegPlan { vaddr: 0x40_0000, memsz: 0x1000, writable: true, executable: true }];
    let bad_overlap = [
        Elf64SegPlan { vaddr: 0x40_0000, memsz: 0x2000, writable: false, executable: true },
        Elf64SegPlan { vaddr: 0x40_1000, memsz: 0x1000, writable: true, executable: false },
    ];
    ok_run && ok_meta && validate_elf64_load_plan(&good_segs) && !validate_elf64_load_plan(&bad_wx) && !validate_elf64_load_plan(&bad_overlap)
}


/// Syscall number for page-aligned user heap expansion (`UserAddrSpace::grow_heap`).
pub const SYS_BRK: u64 = 6;

/// Structured error codes returned by the capability-gated Ring-3 syscall router.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SyscallErr {
    BadNumber,
    BadPointer,
    PermissionDenied,
    NoProcess,
    OutOfMemory,
}

/// Unified capability-gated Ring-3 syscall router connecting `UserProcTable`,
/// `UserAddrSpace`, `PreemptTimer`, and `ManagedScheduler`.
pub fn dispatch_syscall_checked<const N: usize>(
    num: u64,
    arg0: u64,
    arg1: u64,
    caller_pid: u32,
    procs: &mut UserProcTable<N>,
    aspace: &mut crate::memory::UserAddrSpace,
    timer: &mut crate::scheduler::PreemptTimer,
    sched: &mut crate::scheduler::ManagedScheduler<N>,
) -> Result<u64, SyscallErr> {
    let proc = procs.get_proc(caller_pid).ok_or(SyscallErr::NoProcess)?;
    if proc.state == UserProcState::Exited {
        return Err(SyscallErr::NoProcess);
    }
    let caps = proc.caps;

    if num == SYS_BRK {
        return aspace.grow_heap(arg0).ok_or(SyscallErr::OutOfMemory);
    }

    let id = decode_syscall_id(num).ok_or(SyscallErr::BadNumber)?;
    match id {
        SyscallId::Exit => {
            if procs.exit_proc(caller_pid, arg0 as i32) {
                Ok(arg0)
            } else {
                Err(SyscallErr::NoProcess)
            }
        }
        SyscallId::Read => {
            if !is_user_buf_safe(arg0, arg1) {
                return Err(SyscallErr::BadPointer);
            }
            if !check_syscall_cap(caps, tsos_identity::TSOS_CAP_READ_STORAGE) {
                return Err(SyscallErr::PermissionDenied);
            }
            Ok(arg1)
        }
        SyscallId::Write => {
            if !is_user_buf_safe(arg0, arg1) {
                return Err(SyscallErr::BadPointer);
            }
            if !check_syscall_cap(caps, tsos_identity::TSOS_CAP_UI_DRAW) {
                return Err(SyscallErr::PermissionDenied);
            }
            Ok(arg1)
        }
        SyscallId::Yield => {
            let next = timer.yield_to_next(sched).unwrap_or(0);
            Ok(next as u64)
        }
        SyscallId::IpcSend => {
            if !is_user_buf_safe(arg0, arg1) {
                return Err(SyscallErr::BadPointer);
            }
            if !check_syscall_cap(caps, tsos_identity::TSOS_CAP_IPC_SEND) {
                return Err(SyscallErr::PermissionDenied);
            }
            Ok(0)
        }
        SyscallId::SysInfo => {
            if !is_user_buf_safe(arg0, arg1) {
                return Err(SyscallErr::BadPointer);
            }
            Ok(1)
        }
    }
}

/// Live end-to-end self-test for the capability-gated Ring-3 syscall router.
pub fn syscall_router_live_self_test() -> bool {
    let mut procs: UserProcTable<4> = UserProcTable::new();
    let mut sched: crate::scheduler::ManagedScheduler<4> = crate::scheduler::ManagedScheduler::new();
    let mut timer = crate::scheduler::PreemptTimer::new(4);
    let mut aspace = crate::memory::UserAddrSpace::new(
        0x0020_0000,
        0x0040_0000,
        0x2000,
        0x0060_0000,
        0x0060_4000,
        0x0080_0000,
    );

    let root_caps = tsos_identity::TSOS_CAP_UI_DRAW | tsos_identity::TSOS_CAP_IPC_SEND;
    let Some(pid1) = procs.spawn_root(0x0040_0000, 0x0080_0000, 0x0020_0000, root_caps) else { return false; };
    let Some(pid2) = procs.spawn_child(pid1, 0x0040_0000, 0x0080_0000, 0x0020_0000, tsos_identity::TSOS_CAP_UI_DRAW) else { return false; };
    let Some(_) = sched.spawn_managed(1) else { return false; };
    let Some(_) = sched.spawn_managed(1) else { return false; };

    let ok_write = dispatch_syscall_checked(2, 0x0040_0000, 64, pid1, &mut procs, &mut aspace, &mut timer, &mut sched) == Ok(64);
    let ok_deny_read = dispatch_syscall_checked(1, 0x0040_0000, 64, pid1, &mut procs, &mut aspace, &mut timer, &mut sched) == Err(SyscallErr::PermissionDenied);
    let ok_deny_child_ipc = dispatch_syscall_checked(4, 0x0040_0000, 16, pid2, &mut procs, &mut aspace, &mut timer, &mut sched) == Err(SyscallErr::PermissionDenied);
    let ok_bad_ptr = dispatch_syscall_checked(2, 0xFFFF_8000_0000_0000, 16, pid1, &mut procs, &mut aspace, &mut timer, &mut sched) == Err(SyscallErr::BadPointer);
    let ok_bad_num = dispatch_syscall_checked(99, 0, 0, pid1, &mut procs, &mut aspace, &mut timer, &mut sched) == Err(SyscallErr::BadNumber);
    let ok_brk = dispatch_syscall_checked(SYS_BRK, 0x2000, 0, pid1, &mut procs, &mut aspace, &mut timer, &mut sched) == Ok(0x0060_0000);
    let ok_brk_bad = dispatch_syscall_checked(SYS_BRK, 0x123, 0, pid1, &mut procs, &mut aspace, &mut timer, &mut sched) == Err(SyscallErr::OutOfMemory);
    let ok_yield = matches!(dispatch_syscall_checked(3, 0, 0, pid1, &mut procs, &mut aspace, &mut timer, &mut sched), Ok(p) if p > 0) && timer.context_switches == 1;
    let ok_exit = dispatch_syscall_checked(0, 0, 0, pid2, &mut procs, &mut aspace, &mut timer, &mut sched) == Ok(0)
        && dispatch_syscall_checked(2, 0x0040_0000, 8, pid2, &mut procs, &mut aspace, &mut timer, &mut sched) == Err(SyscallErr::NoProcess);

    ok_write && ok_deny_read && ok_deny_child_ipc && ok_bad_ptr && ok_bad_num && ok_brk && ok_brk_bad && ok_yield && ok_exit
}


/// Validates both syscall capability authorization and canonical Ring-3 buffer bounds
/// (`addr + len <= 0x0000_8000_0000_0000`, non-null, non-zero, non-wrapping).
pub fn validate_user_syscall_buf(
    addr: u64,
    len: u64,
    held_caps: u64,
    required_cap: u64,
) -> Result<(), &'static str> {
    if !check_syscall_cap(held_caps, required_cap) {
        return Err("EACCES: missing required capability");
    }
    if !is_user_buf_safe(addr, len) {
        return Err("EFAULT: invalid user buffer");
    }
    let end = addr.checked_add(len).ok_or("EFAULT: address overflow")?;
    if end > 0x0000_8000_0000_0000 {
        return Err("EFAULT: crosses kernel VA boundary");
    }
    Ok(())
}

pub fn user_syscall_buf_guard_self_test() -> bool {
    let cap = tsos_identity::TSOS_CAP_IPC_SEND;
    let ok = validate_user_syscall_buf(USER_CODE_VADDR, 256, cap, cap).is_ok();
    let no_cap = validate_user_syscall_buf(USER_CODE_VADDR, 256, 0, cap).is_err();
    let kern_va = validate_user_syscall_buf(0xFFFF_8000_0000_0000, 16, cap, cap).is_err();
    let cross = validate_user_syscall_buf(0x0000_7FFF_FFFF_F000, 0x2000, cap, cap).is_err();
    let zero_len = validate_user_syscall_buf(USER_CODE_VADDR, 0, cap, cap).is_err();
    ok && no_cap && kern_va && cross && zero_len
}


/// Validates the 4-byte ELF magic (`\x7FELF`), 64-bit class (`2`), and little-endian encoding (`1`).
pub fn user_elf_has_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 6
        && bytes[0] == 0x7F
        && bytes[1] == b'E'
        && bytes[2] == b'L'
        && bytes[3] == b'F'
        && bytes[4] == 2
        && bytes[5] == 1
}

pub fn user_elf_magic_self_test() -> bool {
    user_elf_has_magic(&[0x7F, b'E', b'L', b'F', 2, 1])
        && !user_elf_has_magic(&[0x7F, b'E', b'L', b'F', 1, 1])
        && !user_elf_has_magic(&[0x7F, b'E', b'L', b'F', 2, 2])
        && !user_elf_has_magic(&[0x7F, b'E', b'L'])
}


/// Returns `true` when `va` is a non-null lower-half canonical user virtual address
/// above the 4 KiB guard page (`0x1000..0x0000_8000_0000_0000`).
pub fn user_is_canonical_user_va(va: u64) -> bool {
    va >= 0x1000 && va < 0x0000_8000_0000_0000
}

pub fn user_va_bounds_self_test() -> bool {
    user_is_canonical_user_va(0x40_0000)
        && user_is_canonical_user_va(0x0000_7FFF_FFFF_F000)
        && !user_is_canonical_user_va(0x0)
        && !user_is_canonical_user_va(0x0FFF)
        && !user_is_canonical_user_va(0xFFFF_8000_0000_0000)
}


/// Returns `true` when an ELF `EI_CLASS` byte denotes 64-bit (`ELFCLASS64 = 2`).
pub fn user_is_elf64_class(ei_class: u8) -> bool {
    ei_class == 2
}

pub fn user_elf64_class_self_test() -> bool {
    user_is_elf64_class(2)
        && !user_is_elf64_class(1)
        && !user_is_elf64_class(0)
}


/// Returns `true` when segment selector `cs` encodes Ring-3 privilege (`RPL == 3`).
pub fn user_is_ring3_cpl(cs: u16) -> bool {
    (cs & 0b11) == 3
}

pub fn user_ring3_cpl_self_test() -> bool {
    user_is_ring3_cpl(0x1B)
        && user_is_ring3_cpl(0x23)
        && !user_is_ring3_cpl(0x08)
        && !user_is_ring3_cpl(0x10)
}
