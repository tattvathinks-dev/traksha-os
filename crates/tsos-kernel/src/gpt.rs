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
