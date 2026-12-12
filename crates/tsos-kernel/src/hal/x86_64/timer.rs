use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU64, Ordering};

static TICKS: AtomicU64 = AtomicU64::new(0);

extern "C" {
    fn irq0_stub();
}

global_asm!(
    ".globl irq0_stub",
    "irq0_stub:",
    "push rax",
    "push rcx",
    "push rdx",
    "push rsi",
    "push rdi",
    "push r8",
    "push r9",
    "push r10",
    "push r11",
    "call timer_tick_handler",
    "pop r11",
    "pop r10",
    "pop r9",
    "pop r8",
    "pop rdi",
    "pop rsi",
    "pop rdx",
    "pop rcx",
    "pop rax",
    "iretq",
);

#[no_mangle]
pub extern "C" fn timer_tick_handler() {
    TICKS.fetch_add(1, Ordering::Relaxed);
    unsafe {
        outb(0x20, 0x20); // Send EOI to Master PIC
    }
}

#[inline]
unsafe fn outb(port: u16, val: u8) {
    asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack, preserves_flags));
}

#[repr(C, packed)]
#[derive(Copy, Clone)]
struct IdtEntry {
    offset_low: u16,
    selector: u16,
    ist: u8,
    type_attr: u8,
    offset_mid: u16,
    offset_high: u32,
    zero: u32,
}

impl IdtEntry {
    const fn missing() -> Self {
        Self {
            offset_low: 0,
            selector: 0,
            ist: 0,
            type_attr: 0,
            offset_mid: 0,
            offset_high: 0,
            zero: 0,
        }
    }

    fn set_handler(&mut self, addr: usize, cs: u16) {
        self.offset_low = addr as u16;
        self.selector = cs;
        self.ist = 0;
        self.type_attr = 0x8E; // Present, Ring 0, 64-bit Interrupt Gate
        self.offset_mid = (addr >> 16) as u16;
        self.offset_high = (addr >> 32) as u32;
        self.zero = 0;
    }
}

#[repr(C, packed)]
struct IdtDescriptor {
    limit: u16,
    base: u64,
}

static mut IDT: [IdtEntry; 256] = [IdtEntry::missing(); 256];

pub fn init() {
    let cs: u16;
    unsafe {
        asm!("mov {:x}, cs", out(reg) cs, options(nomem, nostack, preserves_flags));
    }

    unsafe {
        let handler_addr = irq0_stub as *const () as usize;
        IDT[32].set_handler(handler_addr, cs);

        let idtr = IdtDescriptor {
            limit: (core::mem::size_of::<[IdtEntry; 256]>() - 1) as u16,
            base: core::ptr::addr_of!(IDT) as u64,
        };
        asm!("lidt [{}]", in(reg) &idtr, options(readonly, nostack, preserves_flags));

        // Remap 8259 PIC: Master -> 0x20 (32), Slave -> 0x28 (40)
        outb(0x20, 0x11);
        outb(0xA0, 0x11);
        outb(0x21, 0x20);
        outb(0xA1, 0x28);
        outb(0x21, 0x04);
        outb(0xA1, 0x02);
        outb(0x21, 0x01);
        outb(0xA1, 0x01);

        // Unmask ONLY IRQ0 (Timer) on Master PIC, mask all else
        outb(0x21, 0xFE);
        outb(0xA1, 0xFF);

        // Program PIT Channel 0 to ~100 Hz (1193182 / 11932 = 100 Hz)
        let divisor: u16 = 11932;
        outb(0x43, 0x36);
        outb(0x40, (divisor & 0xFF) as u8);
        outb(0x40, (divisor >> 8) as u8);

        asm!("sti", options(nomem, nostack));
    }
}

pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}
