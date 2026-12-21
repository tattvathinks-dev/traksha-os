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

pub const GPT_SIGNATURE: [u8; 8] = *b"EFI PART";
pub const GPT_HEADER_MIN_LEN: usize = 92;

/// Standard reflected IEEE 802.3 CRC32 used by UEFI GPT headers & partition arrays.
pub fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Validated 92-byte UEFI GPT header metadata.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct GptHeaderMeta {
    pub header_size: u32,
    pub header_crc32: u32,
    pub my_lba: u64,
    pub alt_lba: u64,
    pub num_entries: u32,
    pub entry_size: u32,
}

/// Validates a GPT header sector signature, length & zeroed-field IEEE CRC32 checksum.
pub fn parse_gpt_header_crc32(sector: &[u8]) -> Option<GptHeaderMeta> {
    if sector.len() < GPT_HEADER_MIN_LEN || sector[0..8] != *b"EFI PART" {
        return None;
    }
    let header_size = u32::from_le_bytes([sector[12], sector[13], sector[14], sector[15]]) as usize;
    if header_size < GPT_HEADER_MIN_LEN || header_size > sector.len() || header_size > 512 {
        return None;
    }
    let stored_crc = u32::from_le_bytes([sector[16], sector[17], sector[18], sector[19]]);
    let mut copy = [0u8; 512];
    copy[..header_size].copy_from_slice(&sector[..header_size]);
    copy[16..20].fill(0);
    if crc32_ieee(&copy[..header_size]) != stored_crc {
        return None;
    }
    let my_lba = u64::from_le_bytes([sector[24], sector[25], sector[26], sector[27], sector[28], sector[29], sector[30], sector[31]]);
    let alt_lba = u64::from_le_bytes([sector[32], sector[33], sector[34], sector[35], sector[36], sector[37], sector[38], sector[39]]);
    let num_entries = u32::from_le_bytes([sector[80], sector[81], sector[82], sector[83]]);
    let entry_size = u32::from_le_bytes([sector[84], sector[85], sector[86], sector[87]]);
    Some(GptHeaderMeta { header_size: header_size as u32, header_crc32: stored_crc, my_lba, alt_lba, num_entries, entry_size })
}

/// Self-test for IEEE 802.3 CRC32 vector, GPT header validation & corruption rejection.
pub fn gpt_abi_self_test() -> bool {
    let ok_vec = crc32_ieee(b"123456789") == 0xCBF4_3926;

    let mut hdr = [0u8; 92];
    hdr[0..8].copy_from_slice(b"EFI PART");
    hdr[12..16].copy_from_slice(&92u32.to_le_bytes());
    hdr[24..32].copy_from_slice(&1u64.to_le_bytes());
    hdr[32..40].copy_from_slice(&1023u64.to_le_bytes());
    hdr[80..84].copy_from_slice(&128u32.to_le_bytes());
    hdr[84..88].copy_from_slice(&128u32.to_le_bytes());
    let crc = crc32_ieee(&hdr);
    hdr[16..20].copy_from_slice(&crc.to_le_bytes());

    let ok_valid = parse_gpt_header_crc32(&hdr)
        .map(|m| m.my_lba == 1 && m.alt_lba == 1023 && m.num_entries == 128 && m.entry_size == 128 && m.header_crc32 == crc)
        .unwrap_or(false);

    let mut bad_crc = hdr;
    bad_crc[32] ^= 0x01;
    let ok_crc_guard = parse_gpt_header_crc32(&bad_crc).is_none();

    let mut bad_sig = hdr;
    bad_sig[0] = b'X';
    let ok_sig_guard = parse_gpt_header_crc32(&bad_sig).is_none();

    ok_vec && ok_valid && ok_crc_guard && ok_sig_guard
}

/// Standard UEFI GPT 128-byte partition entry size & mixed-endian ESP type GUID.
pub const GPT_ENTRY_SIZE: usize = 128;
/// C12A7328-F81F-11D2-BA4B-00A0C93EC93B (EFI System Partition).
pub const GPT_GUID_EFI_SYSTEM: [u8; 16] = [
    0x28, 0x73, 0x2A, 0xC1, 0x1F, 0xF8, 0xD2, 0x11,
    0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B,
];

/// Parsed 128-byte UEFI GPT partition table entry metadata.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct GptPartitionEntry {
    pub type_guid: [u8; 16],
    pub first_lba: u64,
    pub last_lba: u64,
    pub attrs: u64,
}

impl GptPartitionEntry {
    pub fn is_esp(&self) -> bool {
        self.type_guid == GPT_GUID_EFI_SYSTEM
    }

    pub const fn sector_count(&self) -> u64 {
        self.last_lba.saturating_sub(self.first_lba).saturating_add(1)
    }
}

/// Parses a single 128-byte GPT partition entry, rejecting unused or inverted LBA ranges.
pub fn parse_gpt_entry_v2(buf: &[u8]) -> Option<GptPartitionEntry> {
    if buf.len() < GPT_ENTRY_SIZE {
        return None;
    }
    let mut type_guid = [0u8; 16];
    type_guid.copy_from_slice(&buf[0..16]);
    if type_guid.iter().all(|&b| b == 0) {
        return None;
    }
    let first_lba = u64::from_le_bytes([buf[32], buf[33], buf[34], buf[35], buf[36], buf[37], buf[38], buf[39]]);
    let last_lba = u64::from_le_bytes([buf[40], buf[41], buf[42], buf[43], buf[44], buf[45], buf[46], buf[47]]);
    if last_lba < first_lba {
        return None;
    }
    let attrs = u64::from_le_bytes([buf[48], buf[49], buf[50], buf[51], buf[52], buf[53], buf[54], buf[55]]);
    Some(GptPartitionEntry { type_guid, first_lba, last_lba, attrs })
}

/// Self-test for GPT 128B partition entry parsing, ESP GUID detection & range guards.
pub fn gpt_entry_self_test() -> bool {
    let mut e = [0u8; GPT_ENTRY_SIZE];
    e[0..16].copy_from_slice(&GPT_GUID_EFI_SYSTEM);
    e[32..40].copy_from_slice(&2048u64.to_le_bytes());
    e[40..48].copy_from_slice(&1_048_575u64.to_le_bytes());
    let ok_esp = parse_gpt_entry_v2(&e)
        .map(|p| p.is_esp() && p.sector_count() == 1_046_528)
        .unwrap_or(false);

    let unused = [0u8; GPT_ENTRY_SIZE];
    let ok_unused = parse_gpt_entry_v2(&unused).is_none();

    let mut inv = e;
    inv[32..40].copy_from_slice(&5000u64.to_le_bytes());
    inv[40..48].copy_from_slice(&4000u64.to_le_bytes());
    let ok_inv = parse_gpt_entry_v2(&inv).is_none();

    ok_esp && ok_unused && ok_inv
}

/// Verifies standard 92-byte UEFI GPT Header CRC-32 using `tsos_identity::crc32_ieee` (read-only).
pub fn verify_gpt_header_crc32(lba1: &[u8]) -> bool {
    if lba1.len() < 92 || &lba1[0..8] != b"EFI PART" {
        return false;
    }
    let stored = u32::from_le_bytes([lba1[16], lba1[17], lba1[18], lba1[19]]);
    let mut hdr = [0u8; 92];
    hdr.copy_from_slice(&lba1[0..92]);
    hdr[16..20].copy_from_slice(&[0u8; 4]);
    tsos_identity::crc32_ieee(&hdr) == stored
}

/// Self-test proving read-only GPT header CRC-32 verification rejects tampered headers.
pub fn gpt_crc_wired_self_test() -> bool {
    let mut lba1 = [0u8; 92];
    lba1[0..8].copy_from_slice(b"EFI PART");
    lba1[12..16].copy_from_slice(&92u32.to_le_bytes());
    let csum = tsos_identity::crc32_ieee(&lba1);
    lba1[16..20].copy_from_slice(&csum.to_le_bytes());
    let ok_valid = verify_gpt_header_crc32(&lba1);
    lba1[80] ^= 0xFF;
    let ok_tamper = !verify_gpt_header_crc32(&lba1);
    ok_valid && ok_tamper
}


/// Verifies the IEEE CRC32 checksum of a raw GPT partition entry array slice.
pub fn verify_gpt_entry_array(entries_raw: &[u8], expected_count: usize, expected_crc32: u32) -> bool {
    let Some(need) = expected_count.checked_mul(GPT_ENTRY_SIZE) else {
        return false;
    };
    if entries_raw.len() < need {
        return false;
    }
    crc32_ieee(&entries_raw[..need]) == expected_crc32
}

/// Scans `entry_count` 128-byte GPT entries and returns the first valid EFI System Partition.
pub fn find_esp_partition(entries_raw: &[u8], entry_count: usize) -> Option<GptPartitionEntry> {
    let need = entry_count.checked_mul(GPT_ENTRY_SIZE)?;
    if entries_raw.len() < need {
        return None;
    }
    let mut i = 0usize;
    while i < entry_count {
        let off = i * GPT_ENTRY_SIZE;
        if let Some(entry) = parse_gpt_entry_v2(&entries_raw[off..off + GPT_ENTRY_SIZE]) {
            if entry.is_esp() && entry.sector_count() > 0 {
                return Some(entry);
            }
        }
        i += 1;
    }
    None
}

pub fn gpt_esp_locator_self_test() -> bool {
    let mut arr = [0u8; GPT_ENTRY_SIZE * 2];
    // Entry 0: non-ESP data partition
    arr[0] = 0xAA;
    arr[32..40].copy_from_slice(&2048u64.to_le_bytes());
    arr[40..48].copy_from_slice(&4095u64.to_le_bytes());
    // Entry 1: valid EFI System Partition (2048..=4095 -> 2048 sectors)
    let e1 = &mut arr[GPT_ENTRY_SIZE..GPT_ENTRY_SIZE * 2];
    e1[0..16].copy_from_slice(&GPT_GUID_EFI_SYSTEM);
    e1[16] = 0x01;
    e1[32..40].copy_from_slice(&2048u64.to_le_bytes());
    e1[40..48].copy_from_slice(&4095u64.to_le_bytes());

    let crc = crc32_ieee(&arr);
    let ok_crc = verify_gpt_entry_array(&arr, 2, crc) && !verify_gpt_entry_array(&arr, 2, crc ^ 1);
    let ok_esp = match find_esp_partition(&arr, 2) {
        Some(esp) => esp.is_esp() && esp.sector_count() == 2048,
        None => false,
    };
    let ok_oob = find_esp_partition(&arr, 3).is_none();
    ok_crc && ok_esp && ok_oob
}


/// Validates a partition's `(first_lba, last_lba)` range against `hdr`'s usable LBA bounds
/// and returns the exact sector count (`last_lba - first_lba + 1`).
pub fn gpt_partition_sector_count(hdr: &GptHeader, first_lba: u64, last_lba: u64) -> Option<u64> {
    if first_lba < hdr.first_usable_lba || last_lba > hdr.last_usable_lba || last_lba < first_lba {
        return None;
    }
    (last_lba - first_lba).checked_add(1)
}

pub fn gpt_partition_bounds_self_test() -> bool {
    let hdr = GptHeader {
        revision: 0x0001_0000,
        my_lba: 1,
        first_usable_lba: 34,
        last_usable_lba: 2048,
        entries_lba: 2,
        num_entries: 128,
        entry_size: 128,
    };
    gpt_partition_sector_count(&hdr, 34, 133) == Some(100)
        && gpt_partition_sector_count(&hdr, 33, 100).is_none()
        && gpt_partition_sector_count(&hdr, 100, 2049).is_none()
        && gpt_partition_sector_count(&hdr, 200, 100).is_none()
}


/// Converts a logical block address to a byte offset for standard sector sizes
/// (`512`, `1024`, `2048`, `4096`), rejecting invalid sizes or `u64` overflow.
pub fn gpt_lba_byte_offset(lba: u64, sector_size: u64) -> Option<u64> {
    if !matches!(sector_size, 512 | 1024 | 2048 | 4096) {
        return None;
    }
    lba.checked_mul(sector_size)
}

pub fn gpt_lba_offset_self_test() -> bool {
    gpt_lba_byte_offset(0, 512) == Some(0)
        && gpt_lba_byte_offset(2, 512) == Some(1024)
        && gpt_lba_byte_offset(1, 4096) == Some(4096)
        && gpt_lba_byte_offset(1, 300).is_none()
        && gpt_lba_byte_offset(u64::MAX, 512).is_none()
}


/// Returns `true` when `guid` is the all-zero unused GPT partition entry GUID.
pub fn gpt_is_zero_guid(guid: &[u8; 16]) -> bool {
    *guid == [0u8; 16]
}

pub fn gpt_zero_guid_self_test() -> bool {
    gpt_is_zero_guid(&[0u8; 16])
        && !gpt_is_zero_guid(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1])
}


/// Returns `true` when `[first_lba, last_lba]` is non-empty and excludes protective MBR LBA 0.
pub fn gpt_is_valid_lba_range(first_lba: u64, last_lba: u64) -> bool {
    first_lba > 0 && last_lba >= first_lba
}

pub fn gpt_lba_range_self_test() -> bool {
    gpt_is_valid_lba_range(2048, 4095)
        && gpt_is_valid_lba_range(34, 34)
        && !gpt_is_valid_lba_range(0, 100)
        && !gpt_is_valid_lba_range(500, 499)
}
