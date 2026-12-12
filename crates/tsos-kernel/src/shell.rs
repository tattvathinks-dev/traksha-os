use alloc::vec::Vec;
use core::arch::x86_64::_rdtsc;
use core::fmt::Write;
use tsos_identity::{ATTRIBUTION_BANNER, VERSION};

use crate::discovery::HardwareProfile;
use crate::fb::FbConsole;
use crate::hal::x86_64::{ps2, serial::SerialPort};
use crate::memory::AdaptiveMemoryManager;
use crate::runtime::{run_sandboxed_app, Op, UniversalApp, CAP_LOG, CAP_SYSINFO};
use crate::vfs::Vfs;
use crate::HEAP;

fn read_input_byte() -> u8 {
    loop {
        if let Some(b) = SerialPort::try_read_byte() {
            return b;
        }
        if let Some(b) = ps2::try_read_byte() {
            return b;
        }
        core::hint::spin_loop();
    }
}

pub fn run_shell(
    profile: &HardwareProfile,
    mem: &mut AdaptiveMemoryManager,
    vfs: &mut Vfs,
    mut fb: Option<&mut FbConsole>,
    boot_tsc: u64,
) -> ! {
    let mut serial = SerialPort;
    let _ = writeln!(serial, "\n[TSOS-SH]   v0.5 Shell ready (Persistent TSFS). Type 'help'.");
    if let Some(ref mut f) = fb {
        let _ = writeln!(f, "\n[TSOS-SH] V0.5 READY (PERSISTENT DISK). TYPE 'HELP'.");
    }

    let mut buf = [0u8; 128];

    loop {
        let _ = write!(serial, "tsos> ");
        if let Some(ref mut f) = fb {
            let _ = write!(f, "TSOS> ");
        }
        let mut len: usize = 0;

        loop {
            let b = read_input_byte();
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

        let line = core::str::from_utf8(&buf[..len]).unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }

        let (cmd, arg) = match line.split_once(' ') {
            Some((c, a)) => (c, a.trim()),
            None => (line, ""),
        };

        match cmd {
            "help" => {
                let msg = "Commands: ls - cat <f> - write <f> <txt> - rm <f> - run <app> - sysinfo - mem - uptime - clear - shutdown";
                let _ = writeln!(serial, "{}", msg);
                if let Some(ref mut f) = fb { let _ = writeln!(f, "{}", msg); }
            }
            "ls" => {
                for (path, data) in vfs.list() {
                    let _ = writeln!(serial, "  {} ({} bytes)", path, data.len());
                    if let Some(ref mut f) = fb {
                        let _ = writeln!(f, "  {} ({} B)", path, data.len());
                    }
                }
            }
            "cat" => {
                if arg.is_empty() {
                    let _ = writeln!(serial, "Usage: cat <path>");
                } else if let Some(data) = vfs.read(arg) {
                    let text = core::str::from_utf8(data).unwrap_or("<binary>");
                    let _ = writeln!(serial, "{}", text.trim_end());
                    if let Some(ref mut f) = fb {
                        let _ = writeln!(f, "{}", text.trim_end());
                    }
                } else {
                    let _ = writeln!(serial, "File not found: {}", arg);
                    if let Some(ref mut f) = fb { let _ = writeln!(f, "NOT FOUND: {}", arg); }
                }
            }
            "write" => {
                if let Some((path, text)) = arg.split_once(' ') {
                    match vfs.write(path.trim(), text.as_bytes()) {
                        Ok(synced) => {
                            let tag = if synced { "saved to disk" } else { "RAM only" };
                            let _ = writeln!(serial, "Wrote {} bytes to {} ({})", text.len(), path.trim(), tag);
                            if let Some(ref mut f) = fb { let _ = writeln!(f, "SAVED {} ({})", path.trim(), tag); }
                        }
                        Err(e) => {
                            let _ = writeln!(serial, "Error: {}", e);
                            if let Some(ref mut f) = fb { let _ = writeln!(f, "ERR: {}", e); }
                        }
                    }
                } else {
                    let _ = writeln!(serial, "Usage: write <path> <text>");
                }
            }
            "rm" => {
                match vfs.remove(arg) {
                    Ok(_) => {
                        let _ = writeln!(serial, "Removed {}", arg);
                        if let Some(ref mut f) = fb { let _ = writeln!(f, "REMOVED {}", arg); }
                    }
                    Err(e) => {
                        let _ = writeln!(serial, "Error: {}", e);
                        if let Some(ref mut f) = fb { let _ = writeln!(f, "ERR: {}", e); }
                    }
                }
            }
            "run" => {
                if let Some(bytes) = vfs.read(arg) {
                    let mut ops: Vec<Op> = Vec::new();
                    for &b in bytes {
                        match b {
                            0x01 => ops.push(Op::QuerySysInfo),
                            0x02 => ops.push(Op::PrintIdentity),
                            0xFF => ops.push(Op::Halt),
                            _ => {}
                        }
                    }
                    let app = UniversalApp {
                        name: arg,
                        capabilities: CAP_SYSINFO | CAP_LOG,
                        bytecode: &ops,
                    };
                    run_sandboxed_app(&app, profile);
                    if let Some(ref mut f) = fb {
                        let _ = writeln!(f, "APP '{}' EXECUTED OK", arg);
                    }
                } else {
                    let _ = writeln!(serial, "App not found: {}", arg);
                    if let Some(ref mut f) = fb { let _ = writeln!(f, "APP NOT FOUND: {}", arg); }
                }
            }
            "sysinfo" => {
                let _ = writeln!(serial, "{} | v{} | {} | {} MiB | {} Cores", ATTRIBUTION_BANNER, VERSION, profile.boot_mode.as_str(), profile.usable_ram_mib, profile.cpu_count);
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "{} - V{}", ATTRIBUTION_BANNER, VERSION);
                }
            }
            "mem" => {
                let (free, total) = mem.stats();
                let _ = writeln!(serial, "Phys: {} / {} frames free | Heap: {} / {} B", free, total, HEAP.used_bytes(), HEAP.total_bytes());
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "PHYS: {} MIB FREE - HEAP: {} B", (free * 4) / 1024, HEAP.used_bytes());
                }
            }
            "uptime" => {
                let delta_cycles = unsafe { _rdtsc() }.saturating_sub(boot_tsc);
                let _ = writeln!(serial, "CPU Cycles: {} M", delta_cycles / 1_000_000);
                if let Some(ref mut f) = fb { let _ = writeln!(f, "UPTIME: {} M CYCLES", delta_cycles / 1_000_000); }
            }
            "clear" => {
                let _ = write!(serial, "\x1b[2J\x1b[H");
                if let Some(ref mut f) = fb { f.clear(); }
            }
            "shutdown" | "exit" => {
                let _ = writeln!(serial, "Shutting down {}...", ATTRIBUTION_BANNER);
                unsafe {
                    core::arch::asm!("out dx, ax", in("dx") 0x604u16, in("ax") 0x2000u16, options(nomem, nostack));
                    core::arch::asm!("out dx, ax", in("dx") 0xB004u16, in("ax") 0x2000u16, options(nomem, nostack));
                }
                loop {
                    unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) }
                }
            }
            _ => {
                let _ = writeln!(serial, "Unknown command '{}'. Type 'help'.", cmd);
                if let Some(ref mut f) = fb { let _ = writeln!(f, "UNKNOWN '{}'", cmd); }
            }
        }
    }
}
