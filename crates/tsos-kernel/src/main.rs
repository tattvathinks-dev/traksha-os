#![no_std]
#![no_main]

extern crate alloc;

mod discovery;
mod fb;
mod hal;
mod heap;
mod memory;
mod runtime;
mod scheduler;
mod shell;
mod usermode;
mod vfs;

use core::fmt::Write;
use core::panic::PanicInfo;
use fb::FbConsole;
use hal::x86_64::{gdt, serial::SerialPort, timer};
use heap::KernelHeap;
use memory::AdaptiveMemoryManager;
use vfs::Vfs;
use tsos_identity::{ATTRIBUTION_BANNER, VERSION};

#[global_allocator]
static HEAP: KernelHeap = KernelHeap::new();

#[used]
#[link_section = ".requests"]
static BASE_REVISION: [u64; 3] = [0xf9562b2d5c95a6c8, 0x6a7b384944536bdc, 2];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    SerialPort::init();
    let mut serial = SerialPort;
    let mut fb = FbConsole::init();

    gdt::init();
    usermode::init_syscalls();

    let profile = discovery::probe_hardware();
    let mut mem = AdaptiveMemoryManager::init(&profile);
    let heap_kib = HEAP.init(&profile, &mut mem);
    let mut vfs = Vfs::init(&profile);
    let (free_frames, total_frames) = mem.stats();

    let _ = writeln!(serial, "============================================================");
    let _ = writeln!(serial, "{}", ATTRIBUTION_BANNER);
    let _ = writeln!(serial, "[TSOS-BOOT] Kernel Version : {}", VERSION);
    let _ = writeln!(serial, "[TSOS-MODE] Active Policy  : {}", profile.boot_mode.as_str());
    let _ = writeln!(serial, "[TSOS-MEM]  Heap / Frames  : {} KiB heap | {} / {} free", heap_kib, free_frames, total_frames);
    let _ = writeln!(serial, "[TSOS-DISK] ATA Storage    : {} ({} file(s) loaded)", if vfs.disk_backed { "ONLINE (TSFS)" } else { "NONE" }, vfs.loaded_from_disk);
    let _ = writeln!(serial, "[TSOS-SEC]  Ring 3 & SYSCALL/SYSRET initialized.");

    if let Some(ref mut f) = fb {
        let _ = writeln!(f, "VERSION : {} - ARCH: X86_64", VERSION);
        let _ = writeln!(f, "POLICY  : {}", profile.boot_mode.as_str());
        let _ = writeln!(f, "HARDWARE: {} MIB RAM - {} CPU CORE(S)", profile.usable_ram_mib, profile.cpu_count);
        let _ = writeln!(f, "SECURITY: RING 3 + SYSCALL/SYSRET READY");
    }

    scheduler::start_scheduler(&profile);
    timer::init();
    let _ = writeln!(serial, "[TSOS-IRQ]  100 Hz PIT Timer & 64-bit IDT online.");
    let _ = writeln!(serial, "============================================================");

    shell::run_shell(&profile, &mut mem, &mut vfs, fb.as_mut());
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    let mut serial = SerialPort;
    let _ = writeln!(serial, "\n[TSOS-PANIC] {} — {}", ATTRIBUTION_BANNER, info);
    loop {
        unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) }
    }
}
