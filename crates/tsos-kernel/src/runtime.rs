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
