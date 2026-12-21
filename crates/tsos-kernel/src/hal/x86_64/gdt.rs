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

/// Encodes a 16-byte x86_64 Available 64-bit TSS system descriptor `(low, high)`.
pub fn encode_tss64_descriptor(base: u64, limit: u32) -> (u64, u64) {
    let lim = (limit & 0x000F_FFFF) as u64;
    let low_limit = lim & 0xFFFF;
    let high_limit = (lim >> 16) & 0x0F;
    let base_low = base & 0x00FF_FFFF;
    let base_mid = (base >> 24) & 0xFF;
    let base_high = (base >> 32) & 0xFFFF_FFFF;
    // Type = 0x9 (Available 64-bit TSS), Present = 1 (bit 47)
    let access = 0x89u64;
    let low = low_limit
        | ((base_low & 0xFFFF) << 16)
        | (((base_low >> 16) & 0xFF) << 32)
        | (access << 40)
        | (high_limit << 48)
        | (base_mid << 56);
    let high = base_high;
    (low, high)
}

/// Extracts the Requested Privilege Level (`RPL`, bits `1:0`) from a segment selector.
pub fn selector_rpl(selector: u16) -> u8 {
    (selector & 0x03) as u8
}

/// Validates a non-null Ring-3 segment selector (`index != 0 && RPL == 3`).
pub fn is_ring3_selector_safe(selector: u16) -> bool {
    let index = selector >> 3;
    index != 0 && selector_rpl(selector) == 3
}

/// Self-test for x86_64 TSS64 16-byte descriptor encoding & Ring-3 selector RPL guard.
pub fn gdt_abi_self_test() -> bool {
    let base = 0xFFFF_8000_0020_1234u64;
    let limit = 0x0067u32;
    let (low, high) = encode_tss64_descriptor(base, limit);
    let decoded_base = ((low >> 16) & 0xFFFF)
        | (((low >> 32) & 0xFF) << 16)
        | (((low >> 56) & 0xFF) << 24)
        | (high << 32);
    let decoded_limit = (low & 0xFFFF) | (((low >> 48) & 0x0F) << 16);
    let access = ((low >> 40) & 0xFF) as u8;

    let ok_tss = decoded_base == base && decoded_limit == (limit as u64) && access == 0x89;
    let ok_rpl = is_ring3_selector_safe(0x1B)
        && is_ring3_selector_safe(0x23)
        && !is_ring3_selector_safe(0x08) // Ring-0 CS rejected
        && !is_ring3_selector_safe(0x03); // Null selector with RPL=3 rejected

    ok_tss && ok_rpl
}


/// Overflow-safe 64-bit TSS descriptor bounds check backed by `tsos_identity::AddrSpan`.
pub const fn tss_span_safe(base: u64, limit: u32) -> Option<tsos_identity::AddrSpan> {
    if base == 0 {
        return None;
    }
    let Some(len) = (limit as u64).checked_add(1) else {
        return None;
    };
    tsos_identity::AddrSpan::new(base, len)
}

pub fn gdt_tss_span_wired_self_test() -> bool {
    tss_span_safe(0xFFFF_8000_0020_0000, 103).map(|s| s.len == 104).unwrap_or(false)
        && tss_span_safe(0, 103).is_none()
        && tss_span_safe(u64::MAX - 4, 16).is_none()
}


/// Encodes a standard 8-byte x86 GDT code/data segment descriptor with strict
/// `dpl <= 3` and 20-bit `limit <= 0xFFFFF` validation.
pub fn encode_ring_segment_desc(base: u32, limit: u32, dpl: u8, executable: bool) -> Option<u64> {
    if dpl > 3 || limit > 0x000F_FFFF {
        return None;
    }
    let lim_lo = (limit & 0xFFFF) as u64;
    let lim_hi = ((limit >> 16) & 0xF) as u64;
    let base_lo = (base & 0x00FF_FFFF) as u64;
    let base_hi = ((base >> 24) & 0xFF) as u64;
    // Present(1) | S=1 (code/data) | RW(1) | Exec(executable)
    let access: u64 = 0x92 | ((dpl as u64) << 5) | if executable { 0x08 } else { 0x00 };
    // Granularity 4KiB(1) | L=1 for 64-bit code, D=1 for data
    let flags: u64 = if executable { 0xA } else { 0xC };
    Some(lim_lo | (base_lo << 16) | (access << 40) | (lim_hi << 48) | (flags << 52) | (base_hi << 56))
}

/// Validates a segment selector's RPL, null-index rejection, and LDT/GDT table policy.
pub fn validate_segment_selector(selector: u16, expected_dpl: u8, ldt_allowed: bool) -> bool {
    if expected_dpl > 3 || (selector >> 3) == 0 {
        return false;
    }
    let ti_is_ldt = (selector & 0x0004) != 0;
    if ti_is_ldt && !ldt_allowed {
        return false;
    }
    if selector_rpl(selector) != expected_dpl {
        return false;
    }
    if expected_dpl == 3 {
        return is_ring3_selector_safe(selector);
    }
    true
}

pub fn gdt_seg_validator_self_test() -> bool {
    let Some(kcode) = encode_ring_segment_desc(0, 0x000F_FFFF, 0, true) else {
        return false;
    };
    let Some(udata) = encode_ring_segment_desc(0, 0x000F_FFFF, 3, false) else {
        return false;
    };
    let bad_dpl = encode_ring_segment_desc(0, 0x100, 4, true).is_none();
    let bad_lim = encode_ring_segment_desc(0, 0x0010_0000, 0, true).is_none();
    let ok_kcode = (kcode & (1u64 << 47)) != 0 && ((kcode >> 45) & 0x3) == 0;
    let ok_udata = (udata & (1u64 << 47)) != 0 && ((udata >> 45) & 0x3) == 3;
    let ok_sel = validate_segment_selector(0x0008, 0, false)
        && validate_segment_selector(0x001B, 3, false)
        && !validate_segment_selector(0x0000, 0, false)
        && !validate_segment_selector(0x000F, 3, false)
        && !validate_segment_selector(0x0018, 3, false);
    bad_dpl && bad_lim && ok_kcode && ok_udata && ok_sel
}


/// Splits an x86_64 segment selector into `(descriptor_index, rpl)`.
pub fn decode_selector_rpl(selector: u16) -> (u16, u8) {
    (selector >> 3, (selector & 0x03) as u8)
}

/// Validates that `selector` points to a non-null entry in the 7-slot kernel GDT (`1..=6`)
/// without selecting LDT (`TI` bit 2 must be 0).
pub fn is_valid_gdt_selector(selector: u16) -> bool {
    let ti = (selector >> 2) & 1;
    let (idx, _) = decode_selector_rpl(selector);
    ti == 0 && idx >= 1 && idx <= 6
}

pub fn gdt_selector_decode_self_test() -> bool {
    decode_selector_rpl(0x23) == (4, 3)
        && decode_selector_rpl(0x08) == (1, 0)
        && is_valid_gdt_selector(0x08)
        && is_valid_gdt_selector(0x23)
        && !is_valid_gdt_selector(0x00)
        && !is_valid_gdt_selector(0x04)
        && !is_valid_gdt_selector(0x38)
}


/// Returns `true` when `selector` is non-null, references the GDT (`TI=0`), and has `RPL=3`.
pub fn gdt_selector_is_ring3(selector: u16) -> bool {
    let idx = selector >> 3;
    let ti = (selector >> 2) & 1;
    let rpl = selector & 0x03;
    idx != 0 && ti == 0 && rpl == 3
}

pub fn gdt_ring3_check_self_test() -> bool {
    gdt_selector_is_ring3(0x1B)
        && gdt_selector_is_ring3(0x23)
        && !gdt_selector_is_ring3(0x08)
        && !gdt_selector_is_ring3(0x03)
        && !gdt_selector_is_ring3(0x1F)
}


/// Returns `true` when `selector` is non-null, references the GDT (`TI=0`), and has `RPL=0`.
pub fn gdt_selector_is_ring0(selector: u16) -> bool {
    let idx = selector >> 3;
    let ti = (selector >> 2) & 1;
    let rpl = selector & 0x03;
    idx != 0 && ti == 0 && rpl == 0
}

pub fn gdt_ring0_check_self_test() -> bool {
    gdt_selector_is_ring0(0x08)
        && gdt_selector_is_ring0(0x10)
        && !gdt_selector_is_ring0(0x00)
        && !gdt_selector_is_ring0(0x1B)
        && !gdt_selector_is_ring0(0x0C)
}


/// Extracts the descriptor table entry index from an x86_64 segment selector.
pub fn gdt_selector_table_index(selector: u16) -> u16 {
    selector >> 3
}

pub fn gdt_sel_idx_self_test() -> bool {
    gdt_selector_table_index(0x00) == 0
        && gdt_selector_table_index(0x08) == 1
        && gdt_selector_table_index(0x10) == 2
        && gdt_selector_table_index(0x1B) == 3
}
