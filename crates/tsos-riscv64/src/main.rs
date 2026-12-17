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
    "la sp, _boot_stack_top",
    "j rust_main",
);

const UART0_DATA: *mut u8 = 0x1000_0000 as *mut u8;
const UART0_LSR: *const u8 = 0x1000_0005 as *const u8;

struct Uart;

impl Uart {
    fn read_byte() -> u8 {
        unsafe {
            while (UART0_LSR.read_volatile() & 0x01) == 0 {
                core::hint::spin_loop();
            }
            UART0_DATA.read_volatile()
        }
    }
}

impl Write for Uart {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            if b == b'\n' {
                unsafe { UART0_DATA.write_volatile(b'\r') };
            }
            unsafe { UART0_DATA.write_volatile(b) };
        }
        Ok(())
    }
}

#[no_mangle]
pub extern "C" fn rust_main(hartid: usize, dtb_ptr: usize) -> ! {
    let mut uart = Uart;
    let (ram_mib, cpus) = parse_dtb(dtb_ptr);
    let info = DeviceInfo {
        arch: "riscv64",
        firmware: "OpenSBI / FDT",
        usable_ram_mib: ram_mib,
        cpu_count: cpus,
        mode: select_boot_mode(ram_mib, cpus),
    };

    print_boot_banner(&mut uart, &info);
    let _ = writeln!(uart, "[TSOS-RV]   Boot Hart #{}, DTB {:#x}", hartid, dtb_ptr);

    run_universal_shell(
        &mut uart,
        Uart::read_byte,
        || loop {
            unsafe { core::arch::asm!("wfi") }
        },
        &info,
    );
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    let mut uart = Uart;
    let _ = writeln!(uart, "\n[TSOS-PANIC] {} — {}", ATTRIBUTION_BANNER, info);
    loop {
        unsafe { core::arch::asm!("wfi") }
    }
}
