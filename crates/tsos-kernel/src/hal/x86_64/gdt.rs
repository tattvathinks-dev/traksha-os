use core::arch::asm;

#[repr(C, packed)]
struct GdtPtr {
    limit: u16,
    base: u64,
}

#[repr(C, packed)]
#[derive(Copy, Clone)]
struct Tss {
    reserved1: u32,
    rsp: [u64; 3],
    reserved2: u64,
    ist: [u64; 7],
    reserved3: u64,
    reserved4: u16,
    iomap_base: u16,
}

static mut TSS: Tss = Tss {
    reserved1: 0,
    rsp: [0; 3],
    reserved2: 0,
    ist: [0; 7],
    reserved3: 0,
    reserved4: 0,
    iomap_base: core::mem::size_of::<Tss>() as u16,
};

#[repr(align(16))]
#[allow(dead_code)]
struct Stack([u8; 16384]);

static mut KERNEL_RSP0: Stack = Stack([0; 16384]);

// GDT Layout required for SYSCALL/SYSRET:
// 0x00: Null
// 0x08: Kernel Code (0x9A)
// 0x10: Kernel Data (0x92)
// 0x18: User Data   (0xF2) -> selector 0x1B
// 0x20: User Code   (0xFA) -> selector 0x23
// 0x28: TSS (16 bytes)
static mut GDT: [u64; 7] = [
    0x0000_0000_0000_0000, // 0x00 Null
    0x00AF_9A00_0000_FFFF, // 0x08 Kernel Code 64
    0x00CF_9200_0000_FFFF, // 0x10 Kernel Data
    0x00CF_F200_0000_FFFF, // 0x18 User Data (DPL=3)
    0x00AF_FA00_0000_FFFF, // 0x20 User Code 64 (DPL=3)
    0,                     // 0x28 TSS Low
    0,                     // 0x30 TSS High
];

pub fn init() {
    unsafe {
        let rsp0_top = core::ptr::addr_of!(KERNEL_RSP0) as u64 + 16384;
        TSS.rsp[0] = rsp0_top;

        let tss_base = core::ptr::addr_of!(TSS) as u64;
        let tss_limit = (core::mem::size_of::<Tss>() - 1) as u64;

        let low = (tss_limit & 0xFFFF)
            | ((tss_base & 0xFFFFFF) << 16)
            | (0x89u64 << 40)
            | (((tss_limit >> 16) & 0xF) << 48)
            | (((tss_base >> 24) & 0xFF) << 56);
        let high = tss_base >> 32;

        GDT[5] = low;
        GDT[6] = high;

        let gdtr = GdtPtr {
            limit: (core::mem::size_of::<[u64; 7]>() - 1) as u16,
            base: core::ptr::addr_of!(GDT) as u64,
        };

        asm!(
            "lgdt [{}]",
            "push 0x08",
            "lea {tmp}, [rip + 2f]",
            "push {tmp}",
            "retfq",
            "2:",
            "mov {tmp:x}, 0x10",
            "mov ds, {tmp:x}",
            "mov es, {tmp:x}",
            "mov ss, {tmp:x}",
            "mov {tmp:x}, 0x28",
            "ltr {tmp:x}",
            in(reg) &gdtr,
            tmp = out(reg) _,
            options(preserves_flags)
        );
    }
}
