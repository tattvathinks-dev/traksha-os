//! Clean-room `#![no_std]` ACPI 1.0/2.0 RSDP & SDT header validator.
//! Traksha OS (TSOS) — Developed by Tattvashila Labs.

pub const RSDP_SIGNATURE: [u8; 8] = *b"RSD PTR ";
pub const RSDP_V1_LEN: usize = 20;
pub const RSDP_V2_LEN: usize = 36;
pub const SDT_HEADER_LEN: usize = 36;

/// Validated ACPI Root System Description Pointer metadata.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RsdpMeta {
    pub revision: u8,
    pub rsdt_addr: u32,
    pub xsdt_addr: u64,
}

/// Validated ACPI System Description Table (SDT) header metadata.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SdtHeaderMeta {
    pub signature: [u8; 4],
    pub length: u32,
    pub revision: u8,
}

/// Returns true if the byte sum modulo 256 equals 0 (ACPI checksum invariant).
pub fn checksum_valid(bytes: &[u8]) -> bool {
    let mut sum: u8 = 0;
    for &b in bytes {
        sum = sum.wrapping_add(b);
    }
    sum == 0
}

/// Strictly validates an ACPI 1.0 (20B) or 2.0+ (36B) RSDP structure.
pub fn parse_rsdp(buf: &[u8]) -> Option<RsdpMeta> {
    if buf.len() < RSDP_V1_LEN || buf[0..8] != RSDP_SIGNATURE {
        return None;
    }
    if !checksum_valid(&buf[0..RSDP_V1_LEN]) {
        return None;
    }
    let revision = buf[15];
    let rsdt_addr = u32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]);
    if revision >= 2 {
        if buf.len() < RSDP_V2_LEN {
            return None;
        }
        let len = u32::from_le_bytes([buf[20], buf[21], buf[22], buf[23]]) as usize;
        if len < RSDP_V2_LEN || len > buf.len() || !checksum_valid(&buf[0..len]) {
            return None;
        }
        let xsdt_addr = u64::from_le_bytes([
            buf[24], buf[25], buf[26], buf[27], buf[28], buf[29], buf[30], buf[31],
        ]);
        Some(RsdpMeta { revision, rsdt_addr, xsdt_addr })
    } else {
        Some(RsdpMeta { revision, rsdt_addr, xsdt_addr: 0 })
    }
}

/// Strictly validates an ACPI SDT table header (`RSDT`, `XSDT`, `APIC`, `FACP`, `MCFG`).
pub fn parse_sdt_header(table: &[u8]) -> Option<SdtHeaderMeta> {
    if table.len() < SDT_HEADER_LEN {
        return None;
    }
    let length = u32::from_le_bytes([table[4], table[5], table[6], table[7]]);
    if (length as usize) < SDT_HEADER_LEN || (length as usize) > table.len() {
        return None;
    }
    if !checksum_valid(&table[0..length as usize]) {
        return None;
    }
    let mut signature = [0u8; 4];
    signature.copy_from_slice(&table[0..4]);
    Some(SdtHeaderMeta { signature, length, revision: table[8] })
}

/// Self-test for ACPI RSDP v2, SDT header checksum invariants & corruption rejection.
pub fn acpi_abi_self_test() -> bool {
    let mut rsdp = [0u8; RSDP_V2_LEN];
    rsdp[0..8].copy_from_slice(&RSDP_SIGNATURE);
    rsdp[15] = 2;
    rsdp[16..20].copy_from_slice(&0x000E_0000u32.to_le_bytes());
    rsdp[20..24].copy_from_slice(&(RSDP_V2_LEN as u32).to_le_bytes());
    rsdp[24..32].copy_from_slice(&0x0000_0000_7FFE_1000u64.to_le_bytes());
    let s1: u8 = rsdp[0..20].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    rsdp[8] = 0u8.wrapping_sub(s1);
    let s2: u8 = rsdp[0..36].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    rsdp[32] = 0u8.wrapping_sub(s2);

    let ok_rsdp = parse_rsdp(&rsdp)
        .map(|m| m.revision == 2 && m.rsdt_addr == 0x000E_0000 && m.xsdt_addr == 0x7FFE_1000)
        .unwrap_or(false);

    let mut bad_rsdp = rsdp;
    bad_rsdp[25] ^= 0xFF;
    let ok_rsdp_guard = parse_rsdp(&bad_rsdp).is_none();

    let mut madt = [0u8; SDT_HEADER_LEN];
    madt[0..4].copy_from_slice(b"APIC");
    madt[4..8].copy_from_slice(&(SDT_HEADER_LEN as u32).to_le_bytes());
    madt[8] = 4;
    let sm: u8 = madt.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    madt[9] = 0u8.wrapping_sub(sm);

    let ok_sdt = parse_sdt_header(&madt)
        .map(|h| h.signature == *b"APIC" && h.length == SDT_HEADER_LEN as u32 && h.revision == 4)
        .unwrap_or(false);

    let mut bad_sdt = madt;
    bad_sdt[10] = 0x55;
    let ok_sdt_guard = parse_sdt_header(&bad_sdt).is_none();

    ok_rsdp && ok_rsdp_guard && ok_sdt && ok_sdt_guard
}
