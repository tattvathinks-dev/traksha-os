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
