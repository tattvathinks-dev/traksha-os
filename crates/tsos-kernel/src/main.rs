#![no_std]
#![no_main]

mod discovery;
mod hal;
mod memory;
mod runtime;
mod scheduler;

use core::fmt::Write;
use core::panic::PanicInfo;
use hal::x86_64::serial::SerialPort;
use memory::AdaptiveMemoryManager;
use runtime::{Op, UniversalApp, CAP_LOG, CAP_SYSINFO};
use tsos_identity::{ATTRIBUTION_BANNER, VERSION};

#[used]
#[link_section = ".requests"]
static BASE_REVISION: [u64; 3] = [0xf9562b2d5c95a6c8, 0x6a7b384944536bdc, 2];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    SerialPort::init();
    let mut serial = SerialPort;

    let profile = discovery::probe_hardware();
    let mem = AdaptiveMemoryManager::init(&profile);
    let (free_frames, total_frames) = mem.stats();

    let _ = writeln!(serial, "============================================================");
    let _ = writeln!(serial, "{}", ATTRIBUTION_BANNER);
    let _ = writeln!(serial, "[TSOS-BOOT] Kernel Version : {}", VERSION);
    let _ = writeln!(serial, "[TSOS-BOOT] Architecture   : x86_64 (HHDM: {:#x})", profile.hhdm_offset);
    let _ = writeln!(serial, "[TSOS-HW]   Usable RAM     : {} MiB | Cores: {}", profile.usable_ram_mib, profile.cpu_count);
    let _ = writeln!(serial, "[TSOS-MODE] Active Policy  : {}", profile.boot_mode.as_str());
    let _ = writeln!(serial, "[TSOS-MEM]  Allocator      : {}", mem.allocator_name());
    let _ = writeln!(serial, "[TSOS-MEM]  Frames Ready   : {} / {} ({} MiB)", free_frames, total_frames, (free_frames * 4) / 1024);

    scheduler::start_scheduler(&profile);

    let sysinfo_app = UniversalApp {
        name: "tsos-sysinfo-probe",
        capabilities: CAP_SYSINFO | CAP_LOG,
        bytecode: &[Op::QuerySysInfo, Op::PrintIdentity, Op::Halt],
    };
    runtime::run_sandboxed_app(&sysinfo_app, &profile);

    let _ = writeln!(serial, "[TSOS-BOOT] Traksha OS v0.1 Ready. System Halted.");
    let _ = writeln!(serial, "============================================================");

    halt_loop();
}

fn halt_loop() -> ! {
    loop {
        unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) }
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    let mut serial = SerialPort;
    let _ = writeln!(serial, "\n[TSOS-PANIC] {} — {}", ATTRIBUTION_BANNER, info);
    halt_loop();
}
