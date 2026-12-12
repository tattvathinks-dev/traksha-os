use core::fmt::Write;
use tsos_identity::{ATTRIBUTION_BANNER, VERSION};

use crate::discovery::HardwareProfile;
use crate::fb::FbConsole;
use crate::hal::x86_64::serial::SerialPort;
use crate::memory::AdaptiveMemoryManager;

pub fn run_shell(profile: &HardwareProfile, mem: &mut AdaptiveMemoryManager, mut fb: Option<&mut FbConsole>) -> ! {
    let mut serial = SerialPort;
    let _ = writeln!(serial, "\n[TSOS-SH]   Interactive Shell ready. Type 'help' for commands.");
    if let Some(ref mut f) = fb {
        let _ = writeln!(f, "\n[TSOS-SH] INTERACTIVE SHELL READY. TYPE 'HELP' IN TERMINAL.");
    }

    let mut buf = [0u8; 128];

    loop {
        let _ = write!(serial, "tsos> ");
        if let Some(ref mut f) = fb {
            let _ = write!(f, "TSOS> ");
        }
        let mut len: usize = 0;

        loop {
            let b = SerialPort::read_byte();
            match b {
                b'\r' | b'\n' => {
                    let _ = writeln!(serial);
                    if let Some(ref mut f) = fb {
                        let _ = writeln!(f);
                    }
                    break;
                }
                0x08 | 0x7F => {
                    if len > 0 {
                        len -= 1;
                        let _ = write!(serial, "\x08 \x08");
                        if let Some(ref mut f) = fb {
                            f.write_byte(0x08);
                        }
                    }
                }
                0x20..=0x7E => {
                    if len < buf.len() {
                        buf[len] = b;
                        len += 1;
                        SerialPort::write_byte(b);
                        if let Some(ref mut f) = fb {
                            f.write_byte(b);
                        }
                    }
                }
                _ => {}
            }
        }

        let cmd = core::str::from_utf8(&buf[..len]).unwrap_or("").trim();
        if cmd.is_empty() {
            continue;
        }

        match cmd {
            "help" => {
                let msg = "Commands: sysinfo | mem | alloc | cores | clear | shutdown";
                let _ = writeln!(serial, "{}", msg);
                if let Some(ref mut f) = fb { let _ = writeln!(f, "{}", msg); }
            }
            "sysinfo" => {
                let _ = writeln!(serial, "Identity   : {}", ATTRIBUTION_BANNER);
                let _ = writeln!(serial, "Version    : {} | Arch: x86_64", VERSION);
                let _ = writeln!(serial, "Policy     : {}", profile.boot_mode.as_str());
                let _ = writeln!(serial, "Hardware   : {} MiB RAM | {} Core(s) | {}", profile.usable_ram_mib, profile.cpu_count, profile.power_state);
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "IDENTITY : {}", ATTRIBUTION_BANNER);
                    let _ = writeln!(f, "POLICY   : {} ({} MIB, {} CORES)", profile.boot_mode.as_str(), profile.usable_ram_mib, profile.cpu_count);
                }
            }
            "mem" => {
                let (free, total) = mem.stats();
                let _ = writeln!(serial, "Allocator  : {} ({} / {} frames free)", mem.allocator_name(), free, total);
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "MEM: {} ({} MIB FREE)", mem.allocator_name(), (free * 4) / 1024);
                }
            }
            "alloc" => {
                if let Some(addr) = mem.alloc_frame() {
                    let (free, _) = mem.stats();
                    let _ = writeln!(serial, "Allocated 4 KiB frame at {:#x} (free: {})", addr, free);
                    if let Some(ref mut f) = fb {
                        let _ = writeln!(f, "ALLOC 4K FRAME: {:#X} (FREE: {})", addr, free);
                    }
                }
            }
            "cores" => {
                let _ = writeln!(serial, "CPU Cores  : {} active ({})", profile.cpu_count, profile.boot_mode.as_str());
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "CORES: {} ONLINE", profile.cpu_count);
                }
            }
            "clear" => {
                let _ = write!(serial, "\x1b[2J\x1b[H");
                if let Some(ref mut f) = fb {
                    f.clear();
                }
            }
            "shutdown" | "exit" => {
                let _ = writeln!(serial, "Shutting down {}...", ATTRIBUTION_BANNER);
                unsafe {
                    core::arch::asm!("out dx, ax", in("dx") 0x604u16, in("ax") 0x2000u16, options(nomem, nostack));
                }
                loop {
                    unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) }
                }
            }
            _ => {
                let _ = writeln!(serial, "Unknown command '{}'. Type 'help'.", cmd);
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "UNKNOWN COMMAND '{}'. TYPE 'HELP'.", cmd);
                }
            }
        }
    }
}
