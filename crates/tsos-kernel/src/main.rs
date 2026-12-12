#![no_std]
#![no_main]

mod discovery;
mod fb;
mod hal;
mod memory;
mod runtime;
mod scheduler;
mod shell;

use core::fmt::Write;
use core::panic::PanicInfo;
use fb::FbConsole;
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
    let mut fb = FbConsole::init();

    let profile = discovery::probe_hardware();
    let mut mem = AdaptiveMemoryManager::init(&profile);
    let (free_frames, total_frames) = mem.stats();

    let _ = writeln!(serial, "============================================================");
    let _ = writeln!(serial, "{}", ATTRIBUTION_BANNER);
    let _ = writeln!(serial, "[TSOS-BOOT] Kernel Version : {}", VERSION);
    let _ = writeln!(serial, "[TSOS-BOOT] Architecture   : x86_64 (HHDM: {:#x})", profile.hhdm_offset);
    let _ = writeln!(serial, "[TSOS-HW]   Usable RAM     : {} MiB | Cores: {}", profile.usable_ram_mib, profile.cpu_count);
    let _ = writeln!(serial, "[TSOS-MODE] Active Policy  : {}", profile.boot_mode.as_str());
    let _ = writeln!(serial, "[TSOS-MEM]  Allocator      : {}", mem.allocator_name());
    let _ = writeln!(serial, "[TSOS-MEM]  Frames Ready   : {} / {} ({} MiB)", free_frames, total_frames, (free_frames * 4) / 1024);

    if let Some(ref mut f) = fb {
        let _ = writeln!(f, "VERSION : {} | ARCH: X86_64", VERSION);
        let _ = writeln!(f, "POLICY  : {}", profile.boot_mode.as_str());
        let _ = writeln!(f, "HARDWARE: {} MIB RAM | {} CPU CORE(S)", profile.usable_ram_mib, profile.cpu_count);
        let _ = writeln!(f, "MEMORY  : {} ({} MIB FREE)", mem.allocator_name(), (free_frames * 4) / 1024);
    }

    scheduler::start_scheduler(&profile);

    let sysinfo_app = UniversalApp {
        name: "tsos-sysinfo-probe",
        capabilities: CAP_SYSINFO | CAP_LOG,
        bytecode: &[Op::QuerySysInfo, Op::PrintIdentity, Op::Halt],
    };
    runtime::run_sandboxed_app(&sysinfo_app, &profile);

    let _ = writeln!(serial, "============================================================");

    shell::run_shell(&profile, &mut mem, fb.as_mut());
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    let mut serial = SerialPort;
    let _ = writeln!(serial, "\n[TSOS-PANIC] {} — {}", ATTRIBUTION_BANNER, info);
    loop {
        unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) }
    }
}
