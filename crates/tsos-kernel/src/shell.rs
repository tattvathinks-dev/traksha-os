use alloc::string::String;
use alloc::vec::Vec;
use core::arch::x86_64::_rdtsc;
use core::fmt::Write;
use tsos_identity::{ATTRIBUTION_BANNER, VERSION};

use crate::discovery::HardwareProfile;
use crate::fb::FbConsole;
use crate::hal::x86_64::{ps2, serial::SerialPort};
use crate::memory::AdaptiveMemoryManager;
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

pub fn run_shell(profile: &HardwareProfile, mem: &mut AdaptiveMemoryManager, mut fb: Option<&mut FbConsole>, boot_tsc: u64) -> ! {
    let mut serial = SerialPort;
    let _ = writeln!(serial, "\n[TSOS-SH]   Interactive Shell ready (Serial + QEMU Keyboard). Type 'help'.");
    if let Some(ref mut f) = fb {
        let _ = writeln!(f, "\n[TSOS-SH] READY (TYPE HERE OR IN TERMINAL). TYPE 'HELP'.");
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

        let cmd = core::str::from_utf8(&buf[..len]).unwrap_or("").trim();
        if cmd.is_empty() {
            continue;
        }

        match cmd {
            "help" => {
                let msg = "Commands: sysinfo - mem - alloc - heap-test - cores - uptime - clear - shutdown";
                let _ = writeln!(serial, "{}", msg);
                if let Some(ref mut f) = fb { let _ = writeln!(f, "{}", msg); }
            }
            "sysinfo" => {
                let _ = writeln!(serial, "Identity   : {}", ATTRIBUTION_BANNER);
                let _ = writeln!(serial, "Version    : {} | Arch: x86_64", VERSION);
                let _ = writeln!(serial, "Policy     : {}", profile.boot_mode.as_str());
                let _ = writeln!(serial, "Hardware   : {} MiB RAM | {} Core(s)", profile.usable_ram_mib, profile.cpu_count);
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "IDENTITY: {}", ATTRIBUTION_BANNER);
                    let _ = writeln!(f, "POLICY  : {} ({} MIB, {} CORES)", profile.boot_mode.as_str(), profile.usable_ram_mib, profile.cpu_count);
                }
            }
            "mem" => {
                let (free, total) = mem.stats();
                let _ = writeln!(serial, "Physical   : {} ({} / {} frames free)", mem.allocator_name(), free, total);
                let _ = writeln!(serial, "KernelHeap : {} / {} bytes used", HEAP.used_bytes(), HEAP.total_bytes());
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "PHYS: {} MIB FREE - HEAP: {} / {} B", (free * 4) / 1024, HEAP.used_bytes(), HEAP.total_bytes());
                }
            }
            "alloc" => {
                if let Some(addr) = mem.alloc_frame() {
                    let (free, _) = mem.stats();
                    let _ = writeln!(serial, "Allocated 4 KiB frame at {:#x} (free: {})", addr, free);
                    if let Some(ref mut f) = fb {
                        let _ = writeln!(f, "ALLOC 4K: {:#X} (FREE: {})", addr, free);
                    }
                }
            }
            "heap-test" => {
                let mut v: Vec<u64> = Vec::new();
                v.push(10);
                v.push(20);
                v.push(30);
                let label = String::from("TSOS-ALLOC-OK");
                let _ = writeln!(serial, "Heap Vec={:?} Tag={} (used={} B)", v, label, HEAP.used_bytes());
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "HEAP TEST: {} (USED {} B)", label, HEAP.used_bytes());
                }
            }
            "cores" => {
                let _ = writeln!(serial, "CPU Cores  : {} active ({})", profile.cpu_count, profile.boot_mode.as_str());
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "CORES: {} ONLINE", profile.cpu_count);
                }
            }
            "uptime" => {
                let delta_cycles = unsafe { _rdtsc() }.saturating_sub(boot_tsc);
                let _ = writeln!(serial, "CPU Cycles since boot: {} M cycles", delta_cycles / 1_000_000);
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "UPTIME: {} M CPU CYCLES", delta_cycles / 1_000_000);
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
