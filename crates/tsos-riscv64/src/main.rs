#![no_std]
#![no_main]

use core::arch::global_asm;
use core::fmt::{self, Write};
use core::panic::PanicInfo;
use tsos_identity::{ATTRIBUTION_BANNER, VERSION};

global_asm!(
    ".section .text.entry",
    ".globl _start",
    "_start:",
    "la sp, _boot_stack_top",
    "j rust_main",
);

const UART0: usize = 0x1000_0000;

struct Uart;

impl Write for Uart {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            if b == b'\n' {
                unsafe { (UART0 as *mut u8).write_volatile(b'\r') };
            }
            unsafe { (UART0 as *mut u8).write_volatile(b) };
        }
        Ok(())
    }
}

fn read_be_u32(addr: usize) -> u32 {
    u32::from_be(unsafe { (addr as *const u32).read_unaligned() })
}

fn read_be_u64(addr: usize) -> u64 {
    u64::from_be(unsafe { (addr as *const u64).read_unaligned() })
}

fn align4(val: usize) -> usize {
    (val + 3) & !3
}

unsafe fn cstr_at(mut ptr: usize) -> &'static str {
    let start = ptr;
    while *(ptr as *const u8) != 0 {
        ptr += 1;
    }
    let slice = core::slice::from_raw_parts(start as *const u8, ptr - start);
    core::str::from_utf8(slice).unwrap_or("")
}

fn parse_dtb(dtb_ptr: usize) -> (u64, u64) {
    if dtb_ptr == 0 || read_be_u32(dtb_ptr) != 0xd00d_feed {
        return (128, 1);
    }

    let off_struct = read_be_u32(dtb_ptr + 8) as usize;
    let off_strings = read_be_u32(dtb_ptr + 12) as usize;
    let mut cur = dtb_ptr + off_struct;
    let strings_base = dtb_ptr + off_strings;

    let mut ram_bytes: u64 = 0;
    let mut cpu_count: u64 = 0;
    let mut in_memory_node = false;

    loop {
        let token = read_be_u32(cur);
        cur += 4;
        match token {
            1 => {
                // FDT_BEGIN_NODE
                let name = unsafe { cstr_at(cur) };
                cur = align4(cur + name.len() + 1);
                in_memory_node = name.starts_with("memory@") || name == "memory";
                if name.starts_with("cpu@") {
                    cpu_count += 1;
                }
            }
            2 => {
                // FDT_END_NODE
                in_memory_node = false;
            }
            3 => {
                // FDT_PROP
                let len = read_be_u32(cur) as usize;
                let nameoff = read_be_u32(cur + 4) as usize;
                cur += 8;
                let prop_name = unsafe { cstr_at(strings_base + nameoff) };
                if in_memory_node && prop_name == "reg" && len >= 16 {
                    ram_bytes = ram_bytes.saturating_add(read_be_u64(cur + 8));
                }
                cur = align4(cur + len);
            }
            4 => {} // FDT_NOP
            9 => break, // FDT_END
            _ => break,
        }
    }

    let ram_mib = if ram_bytes > 0 { ram_bytes / (1024 * 1024) } else { 128 };
    let cpus = if cpu_count > 0 { cpu_count } else { 1 };
    (ram_mib, cpus)
}

#[no_mangle]
pub extern "C" fn rust_main(hartid: usize, dtb_ptr: usize) -> ! {
    let mut uart = Uart;
    let (ram_mib, cpus) = parse_dtb(dtb_ptr);

    let policy = if ram_mib < 512 || cpus == 1 {
        "EMBEDDED MODE (Low-Resource / Single-Hart)"
    } else {
        "COMPUTE MODE (Multi-Hart SMP)"
    };

    let _ = writeln!(uart, "============================================================");
    let _ = writeln!(uart, "{}", ATTRIBUTION_BANNER);
    let _ = writeln!(uart, "[TSOS-BOOT] Kernel Version : {} (RISC-V 64 Bring-Up)", VERSION);
    let _ = writeln!(uart, "[TSOS-BOOT] Architecture   : riscv64 (Hart #{}, DTB {:#x})", hartid, dtb_ptr);
    let _ = writeln!(uart, "[TSOS-HW]   Usable RAM     : {} MiB | Harts (Cores): {}", ram_mib, cpus);
    let _ = writeln!(uart, "[TSOS-MODE] Active Policy  : {}", policy);
    let _ = writeln!(uart, "============================================================");

    loop {
        unsafe { core::arch::asm!("wfi") }
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    let mut uart = Uart;
    let _ = writeln!(uart, "\n[TSOS-PANIC] {} — {}", ATTRIBUTION_BANNER, info);
    loop {
        unsafe { core::arch::asm!("wfi") }
    }
}
