#![allow(dead_code)]
//! Clean-room Read-Only MBR & GPT Partition Header Parser (Phase 6 — Traksha OS / TSOS).
//! Developed by Tattvashila Labs — clean-room `#![no_std]` Rust.

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GptHeader {
    pub revision: u32,
    pub my_lba: u64,
    pub first_usable_lba: u64,
    pub last_usable_lba: u64,
    pub entries_lba: u64,
    pub num_entries: u32,
    pub entry_size: u32,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TableKind {
    ProtectiveGpt,
    LegacyMbr,
    None,
}

/// Detect MBR signature (0x55AA at 510..512) and whether partition 1 is GPT protective (0xEE).
pub fn inspect_lba0(lba0: &[u8]) -> TableKind {
    if lba0.len() < 512 {
        return TableKind::None;
    }
    if lba0[510] != 0x55 || lba0[511] != 0xAA {
        return TableKind::None;
    }
    for i in 0..4 {
        let ptype = lba0[446 + i * 16 + 4];
        if ptype == 0xEE {
            return TableKind::ProtectiveGpt;
        }
    }
    TableKind::LegacyMbr
}

/// Parse a 512-byte GPT Header sector (LBA 1) checking the "EFI PART" signature.
pub fn parse_gpt_header(lba1: &[u8]) -> Option<GptHeader> {
    if lba1.len() < 92 {
        return None;
    }
    if &lba1[0..8] != b"EFI PART" {
        return None;
    }
    let revision = u32::from_le_bytes([lba1[8], lba1[9], lba1[10], lba1[11]]);
    let my_lba = u64::from_le_bytes([
        lba1[24], lba1[25], lba1[26], lba1[27],
        lba1[28], lba1[29], lba1[30], lba1[31],
    ]);
    let first_usable_lba = u64::from_le_bytes([
        lba1[40], lba1[41], lba1[42], lba1[43],
        lba1[44], lba1[45], lba1[46], lba1[47],
    ]);
    let last_usable_lba = u64::from_le_bytes([
        lba1[48], lba1[49], lba1[50], lba1[51],
        lba1[52], lba1[53], lba1[54], lba1[55],
    ]);
    let entries_lba = u64::from_le_bytes([
        lba1[72], lba1[73], lba1[74], lba1[75],
        lba1[76], lba1[77], lba1[78], lba1[79],
    ]);
    let num_entries = u32::from_le_bytes([lba1[80], lba1[81], lba1[82], lba1[83]]);
    let entry_size = u32::from_le_bytes([lba1[84], lba1[85], lba1[86], lba1[87]]);
    Some(GptHeader {
        revision,
        my_lba,
        first_usable_lba,
        last_usable_lba,
        entries_lba,
        num_entries,
        entry_size,
    })
}


#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GptEntry {
    pub first_lba: u64,
    pub last_lba: u64,
    pub is_efi_sys: bool,
    pub name_len: usize,
    pub name_ascii: [u8; 36],
}

/// EFI System Partition Type GUID (mixed-endian): C12A7328-F81F-11D2-BA4B-00A0C93EC93B
const EFI_SYS_GUID: [u8; 16] = [
    0x28, 0x73, 0x2A, 0xC1, 0x1F, 0xF8, 0xD2, 0x11,
    0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B,
];

/// Parse a single 128-byte GPT partition entry. Returns None if unused (all-zero Type GUID).
pub fn parse_gpt_entry(raw: &[u8]) -> Option<GptEntry> {
    if raw.len() < 128 {
        return None;
    }
    let mut nonzero = false;
    for i in 0..16 {
        if raw[i] != 0 { nonzero = true; break; }
    }
    if !nonzero {
        return None;
    }
    let is_efi_sys = &raw[0..16] == &EFI_SYS_GUID;
    let first_lba = u64::from_le_bytes([
        raw[32], raw[33], raw[34], raw[35],
        raw[36], raw[37], raw[38], raw[39],
    ]);
    let last_lba = u64::from_le_bytes([
        raw[40], raw[41], raw[42], raw[43],
        raw[44], raw[45], raw[46], raw[47],
    ]);
    let mut name_ascii = [0u8; 36];
    let mut name_len = 0usize;
    for i in 0..36 {
        let lo = raw[56 + i * 2];
        let hi = raw[56 + i * 2 + 1];
        if lo == 0 && hi == 0 {
            break;
        }
        name_ascii[name_len] = if hi == 0 && lo >= 0x20 && lo <= 0x7E { lo } else { b'?' };
        name_len += 1;
    }
    Some(GptEntry { first_lba, last_lba, is_efi_sys, name_len, name_ascii })
}

pub fn self_test() -> bool {
    let mut mbr = [0u8; 512];
    mbr[446 + 4] = 0xEE;
    mbr[510] = 0x55;
    mbr[511] = 0xAA;
    if inspect_lba0(&mbr) != TableKind::ProtectiveGpt {
        return false;
    }
    let mut g = [0u8; 512];
    g[0..8].copy_from_slice(b"EFI PART");
    g[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    g[24..32].copy_from_slice(&1u64.to_le_bytes());
    g[40..48].copy_from_slice(&34u64.to_le_bytes());
    g[48..56].copy_from_slice(&4062u64.to_le_bytes());
    g[72..80].copy_from_slice(&2u64.to_le_bytes());
    g[80..84].copy_from_slice(&128u32.to_le_bytes());
    g[84..88].copy_from_slice(&128u32.to_le_bytes());
    matches!(parse_gpt_header(&g), Some(h) if h.num_entries == 128 && h.first_usable_lba == 34)
}
