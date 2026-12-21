#![allow(dead_code)]
use core::fmt::Write;
use tsos_identity::{SysInfo, ATTRIBUTION_BANNER, VERSION};

use crate::discovery::HardwareProfile;
use crate::hal::x86_64::serial::SerialPort;

// Capability flags for Layer 3 Sandbox
pub const CAP_SYSINFO: u32 = 1 << 0;
pub const CAP_LOG: u32 = 1 << 1;

// Portable TSOS Bytecode Opcodes (hardware-agnostic)
#[repr(u8)]
#[derive(Copy, Clone)]
pub enum Op {
    QuerySysInfo = 0x01,
    PrintIdentity = 0x02,
    Halt = 0xFF,
}

pub struct UniversalApp<'a> {
    pub name: &'a str,
    pub capabilities: u32,
    pub bytecode: &'a [Op],
}

pub fn run_sandboxed_app(app: &UniversalApp, profile: &HardwareProfile) {
    let mut serial = SerialPort;
    let _ = writeln!(
        serial,
        "[TSOS-RT]   Launching Universal App '{}' (caps={:#x})",
        app.name, app.capabilities
    );

    let mut cached_info: Option<SysInfo> = None;

    for &op in app.bytecode {
        match op {
            Op::QuerySysInfo => {
                if (app.capabilities & CAP_SYSINFO) == 0 {
                    let _ = writeln!(serial, "[TSOS-RT]   DENIED: Missing CAP_SYSINFO");
                    return;
                }
                cached_info = Some(SysInfo {
                    attribution: ATTRIBUTION_BANNER,
                    version: VERSION,
                    arch: "x86_64",
                    mode: profile.boot_mode.as_str(),
                    usable_ram_mib: profile.usable_ram_mib,
                    cpu_count: profile.cpu_count,
                });
            }
            Op::PrintIdentity => {
                if (app.capabilities & CAP_LOG) == 0 {
                    let _ = writeln!(serial, "[TSOS-RT]   DENIED: Missing CAP_LOG");
                    return;
                }
                if let Some(ref info) = cached_info {
                    let _ = writeln!(serial, "[SYSINFO]   Identity : {}", info.attribution);
                    let _ = writeln!(
                        serial,
                        "[SYSINFO]   Platform : {} v{} | {} | {} MiB | {} Core(s)",
                        info.arch, info.version, info.mode, info.usable_ram_mib, info.cpu_count
                    );
                }
            }
            Op::Halt => {
                let _ = writeln!(serial, "[TSOS-RT]   App '{}' exited cleanly (code 0)", app.name);
                break;
            }
        }
    }
}

/// Classification of x86_64 interrupt/exception vectors (`0..=255`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TrapClass {
    DivideError,
    Breakpoint,
    InvalidOpcode,
    DoubleFault,
    GeneralProtection,
    PageFault,
    MachineCheck,
    CpuException,
    HardwareIrq,
}

/// Maps an x86_64 IDT vector number (`0..=255`) to its `TrapClass`.
pub fn classify_x86_vector(vec: u8) -> TrapClass {
    match vec {
        0 => TrapClass::DivideError,
        3 => TrapClass::Breakpoint,
        6 => TrapClass::InvalidOpcode,
        8 => TrapClass::DoubleFault,
        13 => TrapClass::GeneralProtection,
        14 => TrapClass::PageFault,
        18 => TrapClass::MachineCheck,
        0..=31 => TrapClass::CpuException,
        _ => TrapClass::HardwareIrq,
    }
}

/// Returns `true` for unrecoverable abort-class exceptions (`#DF`, `#MC`).
pub fn is_fault_fatal(class: TrapClass) -> bool {
    matches!(class, TrapClass::DoubleFault | TrapClass::MachineCheck)
}

/// Self-test for x86_64 exception classification & fatal-abort guard.
pub fn runtime_abi_self_test() -> bool {
    classify_x86_vector(0) == TrapClass::DivideError
        && classify_x86_vector(3) == TrapClass::Breakpoint
        && classify_x86_vector(8) == TrapClass::DoubleFault
        && classify_x86_vector(13) == TrapClass::GeneralProtection
        && classify_x86_vector(14) == TrapClass::PageFault
        && classify_x86_vector(18) == TrapClass::MachineCheck
        && classify_x86_vector(32) == TrapClass::HardwareIrq
        && is_fault_fatal(TrapClass::DoubleFault)
        && is_fault_fatal(TrapClass::MachineCheck)
        && !is_fault_fatal(TrapClass::Breakpoint)
        && !is_fault_fatal(TrapClass::PageFault)
}

/// Formats a compact `#![no_std]` trap summary (`VEC=xx RIP=xxxxxxxxxxxxxxxx`) with zero heap allocation.
pub fn format_trap_hex(vector: u8, rip: u64, out: &mut tsos_identity::FixedBuf<48>) -> bool {
    out.clear();
    let mut vhex = [0u8; 2];
    let mut rhex = [0u8; 16];
    let Some(vn) = tsos_identity::hex_encode_lower(&[vector], &mut vhex) else { return false; };
    let Some(rn) = tsos_identity::hex_encode_lower(&rip.to_be_bytes(), &mut rhex) else { return false; };
    out.extend_from(b"VEC=")
        && out.extend_from(&vhex[..vn])
        && out.extend_from(b" RIP=")
        && out.extend_from(&rhex[..rn])
}

/// Self-test proving `runtime.rs` formats trap diagnostics using `tsos_identity::{FixedBuf,hex_encode_lower}`.
pub fn runtime_diag_wired_self_test() -> bool {
    let mut buf: tsos_identity::FixedBuf<48> = tsos_identity::FixedBuf::new();
    format_trap_hex(0x0E, 0xFFFF_8000_0010_2030, &mut buf)
        && buf.as_slice() == b"VEC=0e RIP=ffff800000102030"
}


/// Recovery/containment action selected for an x86_64 interrupt or CPU exception.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TrapAction {
    DeliverIrq(u8),
    Resume,
    KillUserProc { vector: u8, error_code: u64, fault_va: u64 },
    KernelPanic { vector: u8, error_code: u64, fault_va: u64 },
}

/// Classifies an x86_64 vector and privilege level (`cpl`) so Ring-3 faults terminate
/// only the offending process instead of panicking the entire kernel.
pub fn route_x86_trap(vector: u8, error_code: u64, fault_va: u64, cpl: u8) -> TrapAction {
    if vector >= 32 {
        return TrapAction::DeliverIrq(vector);
    }
    let class = classify_x86_vector(vector);
    if is_fault_fatal(class) {
        return TrapAction::KernelPanic { vector, error_code, fault_va };
    }
    if class == TrapClass::Breakpoint {
        return TrapAction::Resume;
    }
    if cpl < 3 {
        TrapAction::KernelPanic { vector, error_code, fault_va }
    } else {
        TrapAction::KillUserProc { vector, error_code, fault_va }
    }
}

/// Live self-test verifying Ring-3 fault containment vs. Ring-0 panic & IRQ routing.
pub fn runtime_trap_router_live_self_test() -> bool {
    let ok_irq = route_x86_trap(32, 0, 0, 0) == TrapAction::DeliverIrq(32);
    let ok_bp = route_x86_trap(3, 0, 0, 3) == TrapAction::Resume;
    let ok_u_pf = route_x86_trap(14, 0x4, 0x0040_1234, 3)
        == TrapAction::KillUserProc { vector: 14, error_code: 0x4, fault_va: 0x0040_1234 };
    let ok_k_pf = route_x86_trap(14, 0x2, 0xFFFF_8000_0000_0010, 0)
        == TrapAction::KernelPanic { vector: 14, error_code: 0x2, fault_va: 0xFFFF_8000_0000_0010 };
    let ok_df = route_x86_trap(8, 0, 0, 3)
        == TrapAction::KernelPanic { vector: 8, error_code: 0, fault_va: 0 };
    ok_irq && ok_bp && ok_u_pf && ok_k_pf && ok_df
}


/// Pre-flight verifier for Layer-3 `UniversalApp` bytecode: ensures non-empty code,
/// required capability bits for every opcode, and explicit `Op::Halt` termination.
pub fn validate_sandbox_bytecode(app: &UniversalApp) -> Result<usize, &'static str> {
    if app.bytecode.is_empty() {
        return Err("EINVAL: empty bytecode");
    }
    let mut halted = false;
    for &op in app.bytecode {
        match op {
            Op::QuerySysInfo => {
                if (app.capabilities & CAP_SYSINFO) == 0 {
                    return Err("EACCES: missing CAP_SYSINFO");
                }
            }
            Op::PrintIdentity => {
                if (app.capabilities & CAP_LOG) == 0 {
                    return Err("EACCES: missing CAP_LOG");
                }
            }
            Op::Halt => {
                halted = true;
                break;
            }
        }
    }
    if !halted {
        return Err("EINVAL: missing Op::Halt terminator");
    }
    Ok(app.bytecode.len())
}

pub fn runtime_bytecode_verify_self_test() -> bool {
    let ok_app = UniversalApp {
        name: "sysinfo",
        capabilities: CAP_SYSINFO | CAP_LOG,
        bytecode: &[Op::QuerySysInfo, Op::PrintIdentity, Op::Halt],
    };
    let no_cap_app = UniversalApp {
        name: "denied",
        capabilities: CAP_SYSINFO,
        bytecode: &[Op::QuerySysInfo, Op::PrintIdentity, Op::Halt],
    };
    let no_halt_app = UniversalApp {
        name: "runaway",
        capabilities: CAP_SYSINFO,
        bytecode: &[Op::QuerySysInfo],
    };
    let empty_app = UniversalApp {
        name: "empty",
        capabilities: 0,
        bytecode: &[],
    };
    validate_sandbox_bytecode(&ok_app) == Ok(3)
        && validate_sandbox_bytecode(&no_cap_app).is_err()
        && validate_sandbox_bytecode(&no_halt_app).is_err()
        && validate_sandbox_bytecode(&empty_app).is_err()
}


/// Returns `true` when `child_caps` holds no privilege bits absent from `parent_caps`.
pub fn runtime_cap_subset_ok(parent_caps: u32, child_caps: u32) -> bool {
    (child_caps & !parent_caps) == 0
}

pub fn runtime_cap_subset_self_test() -> bool {
    runtime_cap_subset_ok(0b111, 0b011)
        && runtime_cap_subset_ok(0b111, 0b111)
        && runtime_cap_subset_ok(0b111, 0)
        && !runtime_cap_subset_ok(0b011, 0b100)
}


/// Returns `true` when `vec` is an architectural x86_64 CPU exception vector (`0..=31`).
pub fn runtime_is_user_exception_vector(vec: u8) -> bool {
    vec < 32
}

pub fn runtime_exc_vec_self_test() -> bool {
    runtime_is_user_exception_vector(0)
        && runtime_is_user_exception_vector(13)
        && runtime_is_user_exception_vector(14)
        && runtime_is_user_exception_vector(31)
        && !runtime_is_user_exception_vector(32)
        && !runtime_is_user_exception_vector(255)
}


/// Returns `true` when `vec` is the x86_64 Page Fault (`#PF`, vector `14`) exception.
pub fn runtime_is_page_fault_vector(vec: u8) -> bool {
    vec == 14
}

pub fn runtime_pf_vec_self_test() -> bool {
    runtime_is_page_fault_vector(14)
        && !runtime_is_page_fault_vector(13)
        && !runtime_is_page_fault_vector(0)
}


/// Returns `true` when `vec` is the x86_64 General Protection Fault (`#GP`, vector `13`).
pub fn runtime_is_gp_fault_vector(vec: u8) -> bool {
    vec == 13
}

pub fn runtime_gp_vec_self_test() -> bool {
    runtime_is_gp_fault_vector(13)
        && !runtime_is_gp_fault_vector(14)
        && !runtime_is_gp_fault_vector(0)
}
