#![no_std]
#![no_main]

use core::arch::global_asm;
use core::fmt::{self, Write};
use core::panic::PanicInfo;
use tsos_core::{parse_dtb, print_boot_banner, run_universal_shell, select_boot_mode, DeviceInfo};
use tsos_identity::ATTRIBUTION_BANNER;

global_asm!(
    ".section .text.entry",
    ".globl _start",
    "_start:",
    "adrp x9, _boot_stack_top",
    "add x9, x9, :lo12:_boot_stack_top",
    "mov sp, x9",
    "b rust_main",
);

const PL011_DR: *mut u32 = 0x0900_0000 as *mut u32;
const PL011_FR: *const u32 = 0x0900_0018 as *const u32;

struct Uart;

impl Uart {
    fn read_byte() -> u8 {
        unsafe {
            while (PL011_FR.read_volatile() & 0x10) != 0 {
                core::hint::spin_loop();
            }
            (PL011_DR.read_volatile() & 0xFF) as u8
        }
    }
}

impl Write for Uart {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            unsafe {
                while (PL011_FR.read_volatile() & 0x20) != 0 {}
                if b == b'\n' {
                    PL011_DR.write_volatile(b'\r' as u32);
                    while (PL011_FR.read_volatile() & 0x20) != 0 {}
                }
                PL011_DR.write_volatile(b as u32);
            }
        }
        Ok(())
    }
}

#[no_mangle]
pub extern "C" fn rust_main(dtb_ptr: usize) -> ! {
    let mut uart = Uart;
    let effective_dtb = if dtb_ptr != 0 { dtb_ptr } else { 0x4000_0000 };
    let (ram_mib, cpus) = parse_dtb(effective_dtb);
    let info = DeviceInfo {
        arch: "aarch64",
        firmware: "PL011 / FDT",
        usable_ram_mib: ram_mib,
        cpu_count: cpus,
        mode: select_boot_mode(ram_mib, cpus),
    };

    print_boot_banner(&mut uart, &info);
    let _ = writeln!(uart, "[TSOS-ARM]  DTB {:#x} (raw {:#x})", effective_dtb, dtb_ptr);

    run_universal_shell(
        &mut uart,
        Uart::read_byte,
        || loop {
            unsafe { core::arch::asm!("wfe") }
        },
        &info,
    );
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    let mut uart = Uart;
    let _ = writeln!(uart, "\n[TSOS-PANIC] {} — {}", ATTRIBUTION_BANNER, info);
    loop {
        unsafe { core::arch::asm!("wfe") }
    }
}
