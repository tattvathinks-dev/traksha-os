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

/// Summary extracted from an ACPI MADT (`APIC`) table for SMP bring-up.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MadtSummary {
    pub lapic_addr: u64,
    pub enabled_cpus: u16,
    pub io_apic_count: u8,
    pub io_apic_addr: u32,
    pub iso_count: u8,
}

/// Validates and parses MADT (`APIC`) entries (`Local APIC`=0, `IO APIC`=1, `ISO`=2, `LAPIC64`=5).
pub fn parse_madt(table: &[u8]) -> Option<MadtSummary> {
    let hdr = parse_sdt_header(table)?;
    if hdr.signature != *b"APIC" || (hdr.length as usize) < SDT_HEADER_LEN + 8 {
        return None;
    }
    let len = hdr.length as usize;
    let mut summary = MadtSummary {
        lapic_addr: u32::from_le_bytes([table[36], table[37], table[38], table[39]]) as u64,
        enabled_cpus: 0,
        io_apic_count: 0,
        io_apic_addr: 0,
        iso_count: 0,
    };

    let mut pos = SDT_HEADER_LEN + 8; // skip Local APIC Addr (4B) + Flags (4B)
    while pos + 2 <= len {
        let etype = table[pos];
        let elen = table[pos + 1] as usize;
        if elen < 2 || pos + elen > len {
            return None;
        }
        match etype {
            0 if elen >= 8 => {
                // Processor Local APIC: flags bit 0 (Enabled) or bit 1 (Online Capable)
                let flags = u32::from_le_bytes([table[pos + 4], table[pos + 5], table[pos + 6], table[pos + 7]]);
                if (flags & 0x03) != 0 {
                    summary.enabled_cpus = summary.enabled_cpus.saturating_add(1);
                }
            }
            1 if elen >= 12 => {
                if summary.io_apic_count == 0 {
                    summary.io_apic_addr = u32::from_le_bytes([table[pos + 4], table[pos + 5], table[pos + 6], table[pos + 7]]);
                }
                summary.io_apic_count = summary.io_apic_count.saturating_add(1);
            }
            2 if elen >= 10 => {
                summary.iso_count = summary.iso_count.saturating_add(1);
            }
            5 if elen >= 12 => {
                summary.lapic_addr = u64::from_le_bytes([
                    table[pos + 4], table[pos + 5], table[pos + 6], table[pos + 7],
                    table[pos + 8], table[pos + 9], table[pos + 10], table[pos + 11],
                ]);
            }
            _ => {}
        }
        pos += elen;
    }
    Some(summary)
}

/// Self-test for ACPI MADT multicore Local APIC, IO APIC & ISO parsing + corruption guard.
pub fn madt_abi_self_test() -> bool {
    let mut t = [0u8; 82]; // 36 hdr + 8 fixed + 2*8 LAPIC + 12 IOAPIC + 10 ISO
    t[0..4].copy_from_slice(b"APIC");
    let tlen = t.len() as u32;
    t[4..8].copy_from_slice(&tlen.to_le_bytes());
    t[36..40].copy_from_slice(&0xFEE0_0000u32.to_le_bytes());
    // CPU 0 enabled
    t[44] = 0; t[45] = 8; t[48..52].copy_from_slice(&1u32.to_le_bytes());
    // CPU 1 online-capable
    t[52] = 0; t[53] = 8; t[56..60].copy_from_slice(&2u32.to_le_bytes());
    // IO APIC @ 0xFEC0_0000
    t[60] = 1; t[61] = 12; t[64..68].copy_from_slice(&0xFEC0_0000u32.to_le_bytes());
    // ISO entry
    t[72] = 2; t[73] = 10;
    let sum: u8 = t.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    t[9] = 0u8.wrapping_sub(sum);

    let ok_valid = parse_madt(&t)
        .map(|m| {
            m.lapic_addr == 0xFEE0_0000
                && m.enabled_cpus == 2
                && m.io_apic_count == 1
                && m.io_apic_addr == 0xFEC0_0000
                && m.iso_count == 1
        })
        .unwrap_or(false);

    let mut bad = t;
    bad[45] = 0; // Invalid zero entry length
    let bs: u8 = bad.iter().enumerate().filter(|(i, _)| *i != 9).fold(0u8, |a, (_, &b)| a.wrapping_add(b));
    bad[9] = 0u8.wrapping_sub(bs);
    let ok_guard = parse_madt(&bad).is_none();

    ok_valid && ok_guard
}

/// Summary extracted from an ACPI FADT (`FACP`) table for power-off & reboot.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FadtSummary {
    pub dsdt_addr: u32,
    pub smi_cmd: u32,
    pub acpi_enable: u8,
    pub pm1a_cnt_blk: u32,
    pub pm1b_cnt_blk: u32,
    pub reset_supported: bool,
    pub reset_addr_space: u8,
    pub reset_addr: u64,
    pub reset_value: u8,
}

/// Validates and parses fixed ACPI FADT (`FACP`) fields (`PM1a_CNT_BLK`, `DSDT`, `RESET_REG`).
pub fn parse_fadt(table: &[u8]) -> Option<FadtSummary> {
    let hdr = parse_sdt_header(table)?;
    if hdr.signature != *b"FACP" || (hdr.length as usize) < 72 {
        return None;
    }
    let len = hdr.length as usize;
    let dsdt_addr = u32::from_le_bytes([table[40], table[41], table[42], table[43]]);
    let smi_cmd = u32::from_le_bytes([table[48], table[49], table[50], table[51]]);
    let acpi_enable = table[52];
    let pm1a_cnt_blk = u32::from_le_bytes([table[64], table[65], table[66], table[67]]);
    let pm1b_cnt_blk = u32::from_le_bytes([table[68], table[69], table[70], table[71]]);

    let mut reset_supported = false;
    let mut reset_addr_space = 0u8;
    let mut reset_addr = 0u64;
    let mut reset_value = 0u8;
    if len >= 129 {
        let flags = u32::from_le_bytes([table[112], table[113], table[114], table[115]]);
        reset_supported = (flags & (1 << 10)) != 0; // RESET_REG_SUP
        reset_addr_space = table[116];
        reset_addr = u64::from_le_bytes([
            table[120], table[121], table[122], table[123],
            table[124], table[125], table[126], table[127],
        ]);
        reset_value = table[128];
    }

    Some(FadtSummary {
        dsdt_addr,
        smi_cmd,
        acpi_enable,
        pm1a_cnt_blk,
        pm1b_cnt_blk,
        reset_supported,
        reset_addr_space,
        reset_addr,
        reset_value,
    })
}

/// Self-test for ACPI FADT (`FACP`) parsing + checksum & signature guards.
pub fn fadt_abi_self_test() -> bool {
    let mut t = [0u8; 129];
    let tlen = t.len() as u32;
    t[0..4].copy_from_slice(b"FACP");
    t[4..8].copy_from_slice(&tlen.to_le_bytes());
    t[40..44].copy_from_slice(&0x7FFE_1000u32.to_le_bytes()); // DSDT
    t[48..52].copy_from_slice(&0x00B2u32.to_le_bytes());      // SMI_CMD
    t[52] = 0xA0;                                             // ACPI_ENABLE
    t[64..68].copy_from_slice(&0x0604u32.to_le_bytes());      // PM1a_CNT_BLK
    t[112..116].copy_from_slice(&(1u32 << 10).to_le_bytes()); // RESET_REG_SUP
    t[116] = 1;                                               // System I/O space
    t[120..128].copy_from_slice(&0x0CF9u64.to_le_bytes());    // CF9 reset port
    t[128] = 0x06;                                            // Full reset value
    let sum: u8 = t.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    t[9] = 0u8.wrapping_sub(sum);

    let ok_valid = parse_fadt(&t)
        .map(|f| {
            f.dsdt_addr == 0x7FFE_1000
                && f.smi_cmd == 0x00B2
                && f.acpi_enable == 0xA0
                && f.pm1a_cnt_blk == 0x0604
                && f.reset_supported
                && f.reset_addr_space == 1
                && f.reset_addr == 0x0CF9
                && f.reset_value == 0x06
        })
        .unwrap_or(false);

    let mut bad = t;
    bad[0] = b'X';
    let ok_guard = parse_fadt(&bad).is_none();

    ok_valid && ok_guard
}

/// Summary extracted from an ACPI `MCFG` table for PCIe ECAM discovery.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct McfgSummary {
    pub entry_count: u8,
    pub base_addr: u64,
    pub segment_group: u16,
    pub start_bus: u8,
    pub end_bus: u8,
}

/// Validates and parses an ACPI `MCFG` table header + 16-byte ECAM allocation entries.
pub fn parse_mcfg(table: &[u8]) -> Option<McfgSummary> {
    let hdr = parse_sdt_header(table)?;
    let len = hdr.length as usize;
    if hdr.signature != *b"MCFG" || len < SDT_HEADER_LEN + 8 + 16 {
        return None;
    }
    let body_len = len - (SDT_HEADER_LEN + 8);
    if body_len % 16 != 0 {
        return None;
    }
    let off = SDT_HEADER_LEN + 8;
    let base_addr = u64::from_le_bytes([
        table[off], table[off + 1], table[off + 2], table[off + 3],
        table[off + 4], table[off + 5], table[off + 6], table[off + 7],
    ]);
    let segment_group = u16::from_le_bytes([table[off + 8], table[off + 9]]);
    let start_bus = table[off + 10];
    let end_bus = table[off + 11];
    if start_bus > end_bus {
        return None;
    }
    Some(McfgSummary {
        entry_count: (body_len / 16) as u8,
        base_addr,
        segment_group,
        start_bus,
        end_bus,
    })
}

/// Computes the physical PCIe ECAM configuration address for `(bus, dev, func, offset)`.
pub fn ecam_config_addr(base: u64, bus: u8, dev: u8, func: u8, offset: u16) -> Option<u64> {
    if dev >= 32 || func >= 8 || offset >= 4096 {
        return None;
    }
    let delta = ((bus as u64) << 20)
        | ((dev as u64) << 15)
        | ((func as u64) << 12)
        | (offset as u64);
    base.checked_add(delta)
}

/// Self-test for ACPI `MCFG` parsing, ECAM address math & malformed-entry guards.
pub fn mcfg_abi_self_test() -> bool {
    let mut t = [0u8; 60]; // 36 hdr + 8 reserved + 16 entry
    let tlen = t.len() as u32;
    t[0..4].copy_from_slice(b"MCFG");
    t[4..8].copy_from_slice(&tlen.to_le_bytes());
    t[44..52].copy_from_slice(&0xE000_0000u64.to_le_bytes());
    t[52..54].copy_from_slice(&0u16.to_le_bytes()); // segment 0
    t[54] = 0;   // start bus
    t[55] = 255; // end bus
    let sum: u8 = t.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    t[9] = 0u8.wrapping_sub(sum);

    let ok_valid = parse_mcfg(&t)
        .map(|m| {
            m.entry_count == 1
                && m.base_addr == 0xE000_0000
                && m.segment_group == 0
                && m.start_bus == 0
                && m.end_bus == 255
        })
        .unwrap_or(false);

    let ok_ecam = ecam_config_addr(0xE000_0000, 1, 2, 3, 0x10)
        == Some(0xE000_0000 + (1 << 20) + (2 << 15) + (3 << 12) + 0x10)
        && ecam_config_addr(0xE000_0000, 0, 32, 0, 0).is_none();

    let mut bad = t;
    bad[54] = 10;
    bad[55] = 5; // start_bus > end_bus
    let bs: u8 = bad.iter().enumerate().filter(|(i, _)| *i != 9).fold(0u8, |a, (_, &b)| a.wrapping_add(b));
    bad[9] = 0u8.wrapping_sub(bs);
    let ok_guard = parse_mcfg(&bad).is_none();

    ok_valid && ok_ecam && ok_guard
}

/// Computes an overflow-safe `AddrSpan` for a PCIe MCFG ECAM bus range (1 MiB per bus).
pub const fn ecam_window_span(base: u64, start_bus: u8, end_bus: u8) -> Option<tsos_identity::AddrSpan> {
    if base == 0 || start_bus > end_bus {
        return None;
    }
    let buses = (end_bus as u64 - start_bus as u64) + 1;
    let Some(bytes) = buses.checked_mul(1024 * 1024) else {
        return None;
    };
    tsos_identity::AddrSpan::new(base, bytes)
}

/// Self-test proving `acpi.rs` validates ECAM windows via `tsos_identity::AddrSpan`.
pub fn acpi_ecam_span_self_test() -> bool {
    let ok_full = ecam_window_span(0xE000_0000, 0, 255)
        .map(|s| s.len == 256 * 1024 * 1024)
        .unwrap_or(false);
    let ok_bad = ecam_window_span(0, 0, 15).is_none()
        && ecam_window_span(0xE000_0000, 10, 5).is_none()
        && ecam_window_span(u64::MAX - 1024, 0, 1).is_none();
    ok_full && ok_bad
}


/// Validates an RSDT (`*b"RSDT"`, 4-byte entries) or XSDT (`*b"XSDT"`, 8-byte entries)
/// buffer (length, header, checksum) and extracts non-zero physical table pointers into `out`.
pub fn extract_sdt_phys_addrs(table: &[u8], out: &mut [u64]) -> Option<usize> {
    let hdr = parse_sdt_header(table)?;
    let total_len = hdr.length as usize;
    if total_len < SDT_HEADER_LEN || total_len > table.len() {
        return None;
    }
    if !checksum_valid(&table[..total_len]) {
        return None;
    }
    let entry_size = if hdr.signature == *b"RSDT" {
        4usize
    } else if hdr.signature == *b"XSDT" {
        8usize
    } else {
        return None;
    };
    let body = &table[SDT_HEADER_LEN..total_len];
    if body.len() % entry_size != 0 {
        return None;
    }
    let mut written = 0usize;
    let mut off = 0usize;
    while off < body.len() && written < out.len() {
        let addr = if entry_size == 4 {
            u32::from_le_bytes([body[off], body[off + 1], body[off + 2], body[off + 3]]) as u64
        } else {
            u64::from_le_bytes([
                body[off], body[off + 1], body[off + 2], body[off + 3],
                body[off + 4], body[off + 5], body[off + 6], body[off + 7],
            ])
        };
        if addr != 0 {
            out[written] = addr;
            written += 1;
        }
        off += entry_size;
    }
    Some(written)
}

pub fn acpi_sdt_dir_self_test() -> bool {
    // Build valid XSDT with 2 entries (44 + 8 = 52 bytes)
    let mut xsdt = [0u8; 52];
    xsdt[0..4].copy_from_slice(b"XSDT");
    xsdt[4..8].copy_from_slice(&52u32.to_le_bytes());
    xsdt[8] = 1;
    xsdt[36..44].copy_from_slice(&0x0000_0000_FEE0_1000u64.to_le_bytes());
    xsdt[44..52].copy_from_slice(&0x0000_0001_0000_2000u64.to_le_bytes());
    let mut sum = 0u8;
    for b in xsdt.iter() {
        sum = sum.wrapping_add(*b);
    }
    xsdt[9] = 0u8.wrapping_sub(sum);

    let mut addrs = [0u64; 4];
    let ok_valid = extract_sdt_phys_addrs(&xsdt, &mut addrs) == Some(2)
        && addrs[0] == 0xFEE0_1000
        && addrs[1] == 0x0001_0000_2000;

    // Corrupt checksum must fail
    let mut bad_csum = xsdt;
    bad_csum[9] = bad_csum[9].wrapping_add(1);
    let ok_bad_csum = extract_sdt_phys_addrs(&bad_csum, &mut addrs).is_none();

    // Non-directory signature must fail
    let mut bad_sig = xsdt;
    bad_sig[0..4].copy_from_slice(b"APIC");
    let ok_bad_sig = extract_sdt_phys_addrs(&bad_sig, &mut addrs).is_none();

    ok_valid && ok_bad_csum && ok_bad_sig
}


/// Validates an ACPI System Description Table (SDT) header's minimum length,
/// declared `length` field against `buf.len()`, and modulo-256 checksum.
pub fn validate_sdt_header(buf: &[u8]) -> Option<SdtHeaderMeta> {
    if buf.len() < SDT_HEADER_LEN {
        return None;
    }
    let length = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
    if (length as usize) < SDT_HEADER_LEN || (length as usize) > buf.len() {
        return None;
    }
    if !checksum_valid(&buf[..length as usize]) {
        return None;
    }
    let signature = [buf[0], buf[1], buf[2], buf[3]];
    let revision = buf[8];
    Some(SdtHeaderMeta { signature, length, revision })
}

pub fn acpi_sdt_validator_self_test() -> bool {
    let mut sdt = [0u8; SDT_HEADER_LEN];
    sdt[0..4].copy_from_slice(b"APIC");
    sdt[4..8].copy_from_slice(&(SDT_HEADER_LEN as u32).to_le_bytes());
    sdt[8] = 3;
    let sum: u8 = sdt.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    sdt[9] = 0u8.wrapping_sub(sum);

    let ok = validate_sdt_header(&sdt) == Some(SdtHeaderMeta {
        signature: *b"APIC",
        length: SDT_HEADER_LEN as u32,
        revision: 3,
    });
    let mut bad = sdt;
    bad[9] = bad[9].wrapping_add(1);
    ok && validate_sdt_header(&bad).is_none() && validate_sdt_header(&sdt[..20]).is_none()
}


/// Returns `true` for core x86_64 ACPI table signatures used during platform discovery.
pub fn acpi_is_core_table_sig(sig: &[u8; 4]) -> bool {
    matches!(sig, b"APIC" | b"MCFG" | b"FACP" | b"HPET" | b"SSDT" | b"DSDT")
}

pub fn acpi_sig_match_self_test() -> bool {
    acpi_is_core_table_sig(b"APIC")
        && acpi_is_core_table_sig(b"MCFG")
        && acpi_is_core_table_sig(b"FACP")
        && !acpi_is_core_table_sig(b"XXXX")
}


/// Returns `true` when `bytes` is non-empty and its wrapping 8-bit sum is `0`.
pub fn acpi_is_checksum_zero(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let mut sum: u8 = 0;
    for &b in bytes {
        sum = sum.wrapping_add(b);
    }
    sum == 0
}

pub fn acpi_cksum_zero_self_test() -> bool {
    acpi_is_checksum_zero(&[0x01, 0xFF])
        && acpi_is_checksum_zero(&[0x41, 0x50, 0x49, 0x43, 0xE3])
        && !acpi_is_checksum_zero(&[])
        && !acpi_is_checksum_zero(&[0x01, 0x02])
}


/// Returns `true` when `sig` matches the 8-byte ACPI RSDP signature (`"RSD PTR "`).
pub fn acpi_is_rsdp_sig_valid(sig: &[u8; 8]) -> bool {
    sig == b"RSD PTR "
}

pub fn acpi_rsdp_sig_self_test() -> bool {
    acpi_is_rsdp_sig_valid(b"RSD PTR ")
        && !acpi_is_rsdp_sig_valid(b"RSD PTRX")
        && !acpi_is_rsdp_sig_valid(b"\0\0\0\0\0\0\0\0")
}

/// Parsed ACPI 6.x GenericSerialBus I2C Connection Descriptor (`_CRS` tag `0x8E`, type `0x01`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcpiI2cBusResource {
    pub speed_hz: u32,
    pub slave_addr: u16,
    pub is_10bit: bool,
}

/// Parses a single ACPI I2C Serial Bus Connection Descriptor starting at `buf[0]`.
pub fn parse_i2c_serial_bus_desc(buf: &[u8]) -> Option<AcpiI2cBusResource> {
    if buf.len() < 18 || buf[0] != 0x8E || buf[5] != 0x01 {
        return None;
    }
    let res_len = u16::from_le_bytes([buf[1], buf[2]]) as usize;
    let type_data_len = u16::from_le_bytes([buf[10], buf[11]]) as usize;
    if res_len < 15 || type_data_len < 6 || buf.len() < 3 + res_len {
        return None;
    }
    let type_flags = u16::from_le_bytes([buf[7], buf[8]]);
    let is_10bit = (type_flags & 1) != 0;
    let speed_hz = u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);
    let raw_addr = u16::from_le_bytes([buf[16], buf[17]]);
    let slave_addr = if is_10bit { raw_addr & 0x03FF } else { raw_addr & 0x007F };
    if speed_hz == 0 || slave_addr == 0 {
        return None;
    }
    Some(AcpiI2cBusResource { speed_hz, slave_addr, is_10bit })
}

/// Scans an AML `_CRS` byte slice for the first valid I2C Serial Bus descriptor.
pub fn find_i2c_serial_bus_in_aml(aml: &[u8]) -> Option<AcpiI2cBusResource> {
    let mut i = 0usize;
    while i + 18 <= aml.len() {
        if aml[i] == 0x8E {
            if let Some(res) = parse_i2c_serial_bus_desc(&aml[i..]) {
                return Some(res);
            }
        }
        i += 1;
    }
    None
}

/// Self-test verifying ACPI `_CRS` I2C Serial Bus descriptor parsing & AML scanning.
pub fn acpi_i2c_crs_self_test() -> bool {
    let mut desc = [0u8; 18];
    desc[0] = 0x8E;
    desc[1..3].copy_from_slice(&15u16.to_le_bytes());
    desc[3] = 1; // revision
    desc[5] = 0x01; // I2C serial bus type
    desc[9] = 1; // type revision
    desc[10..12].copy_from_slice(&6u16.to_le_bytes());
    desc[12..16].copy_from_slice(&400_000u32.to_le_bytes());
    desc[16..18].copy_from_slice(&0x002Cu16.to_le_bytes()); // typical Synaptics/Elan touchpad addr

    let ok_7bit = parse_i2c_serial_bus_desc(&desc)
        == Some(AcpiI2cBusResource { speed_hz: 400_000, slave_addr: 0x2C, is_10bit: false });

    let mut desc10 = desc;
    desc10[7] = 1; // 10-bit addressing flag
    desc10[16..18].copy_from_slice(&0x0155u16.to_le_bytes());
    let ok_10bit = parse_i2c_serial_bus_desc(&desc10)
        == Some(AcpiI2cBusResource { speed_hz: 400_000, slave_addr: 0x0155, is_10bit: true });

    let mut bad_bus = desc;
    bad_bus[5] = 0x02; // SPI, not I2C
    let ok_reject_spi = parse_i2c_serial_bus_desc(&bad_bus).is_none();
    let ok_reject_short = parse_i2c_serial_bus_desc(&desc[..10]).is_none();

    let mut aml = [0xAAu8; 24];
    aml[4..22].copy_from_slice(&desc);
    let ok_scan = find_i2c_serial_bus_in_aml(&aml)
        == Some(AcpiI2cBusResource { speed_hz: 400_000, slave_addr: 0x2C, is_10bit: false });

    ok_7bit && ok_10bit && ok_reject_spi && ok_reject_short && ok_scan
}
