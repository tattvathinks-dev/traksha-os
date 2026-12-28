//! Traksha OS (TSOS) — Zero-Heap `#![no_std]` TSOSTIL1 Bitmap Tile Atlas Parser
//! Developed by Tattvashila Labs (clean-room, zero GPL, 3-arch shared via `tsos-core`).
//!
//! Matches `tools/tsos_tiles.py` byte-for-byte:
//!   Header (16 B, little-endian):
//!     magic      : [u8; 8] = b"TSOSTIL1"
//!     version    : u16     = 1
//!     tile_count : u16     = 0..=MAX_TILES
//!     reserved   : u32     = 0
//!   Entry table (16 B * tile_count, little-endian):
//!     tile_id     : u16
//!     width       : u16 (1..=MAX_TILE_WIDTH)
//!     height      : u16 (1..=MAX_TILE_HEIGHT)
//!     flags       : u16 (0=stem, 1=option, 2=formula)
//!     data_offset : u32 (byte offset from atlas start, >= table_end)
//!     data_len    : u32 (== ((width + 7) / 8) * height)
//!   Payload:
//!     Packed 1-bit MSB-first row-major monochrome bitmaps.

pub const TILE_MAGIC: [u8; 8] = *b"TSOSTIL1";
pub const TILE_VERSION: u16 = 1;
pub const TILE_HEADER_SIZE: usize = 16;
pub const TILE_ENTRY_SIZE: usize = 16;

pub const TILE_FLAG_STEM: u16 = 0;
pub const TILE_FLAG_OPTION: u16 = 1;
pub const TILE_FLAG_FORMULA: u16 = 2;

pub const MAX_TILE_WIDTH: u16 = 2048;
pub const MAX_TILE_HEIGHT: u16 = 1024;
pub const MAX_TILES: u16 = 4096;
pub const MAX_ATLAS_BYTES: usize = 16 * 1024 * 1024;

/// Validation errors returned by `parse_tile_atlas` (zero-panic, no heap).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TileError {
    TruncatedHeader,
    AtlasTooLarge,
    BadMagic,
    UnsupportedVersion,
    NonZeroReserved,
    TooManyTiles,
    TruncatedTable,
    InvalidDimensions,
    InvalidFlags,
    DataLenMismatch,
    OffsetOverlap,
    PayloadOutOfBounds,
    Overflow,
}

#[inline]
fn read_u16_le(buf: &[u8], off: usize) -> Option<u16> {
    let b0 = *buf.get(off)?;
    let b1 = *buf.get(off.checked_add(1)?)?;
    Some(u16::from_le_bytes([b0, b1]))
}

#[inline]
fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let b0 = *buf.get(off)?;
    let b1 = *buf.get(off.checked_add(1)?)?;
    let b2 = *buf.get(off.checked_add(2)?)?;
    let b3 = *buf.get(off.checked_add(3)?)?;
    Some(u32::from_le_bytes([b0, b1, b2, b3]))
}

/// Computes packed 1-bit row stride in bytes for a validated width (`1..=MAX_TILE_WIDTH`).
#[inline]
pub fn row_stride(width: u16) -> Option<usize> {
    if width == 0 || width > MAX_TILE_WIDTH {
        return None;
    }
    (width as usize).checked_add(7).map(|n| n / 8)
}

#[inline]
fn is_valid_flag(flags: u16) -> bool {
    matches!(flags, TILE_FLAG_STEM | TILE_FLAG_OPTION | TILE_FLAG_FORMULA)
}

/// Borrowed view of a single validated 1-bit monochrome bitmap tile inside a `TileAtlas`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct TileRef<'a> {
    pub tile_id: u16,
    pub width: u16,
    pub height: u16,
    pub flags: u16,
    pub stride: usize,
    pub data: &'a [u8],
}

impl<'a> TileRef<'a> {
    /// Returns `true` if foreground ink pixel `(x, y)` is set (MSB-first row-major).
    /// Returns `false` for out-of-bounds coordinates.
    #[inline]
    pub fn pixel(&self, x: u16, y: u16) -> bool {
        if x >= self.width || y >= self.height {
            return false;
        }
        let Some(row_off) = (y as usize).checked_mul(self.stride) else {
            return false;
        };
        let Some(idx) = row_off.checked_add((x as usize) >> 3) else {
            return false;
        };
        let Some(&b) = self.data.get(idx) else {
            return false;
        };
        (b & (0x80u8 >> (x & 7))) != 0
    }
}

/// Validated zero-copy view over a `TSOSTIL1` binary bitmap tile atlas.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct TileAtlas<'a> {
    blob: &'a [u8],
    tile_count: usize,
    table_end: usize,
}

impl<'a> TileAtlas<'a> {
    #[inline]
    pub fn len(&self) -> usize {
        self.tile_count
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.tile_count == 0
    }

    /// Returns the tile at entry index `idx`, or `None` if `idx >= self.len()`.
    pub fn get(&self, idx: usize) -> Option<TileRef<'a>> {
        if idx >= self.tile_count {
            return None;
        }
        let eo = TILE_HEADER_SIZE.checked_add(idx.checked_mul(TILE_ENTRY_SIZE)?)?;
        let tile_id = read_u16_le(self.blob, eo)?;
        let width = read_u16_le(self.blob, eo.checked_add(2)?)?;
        let height = read_u16_le(self.blob, eo.checked_add(4)?)?;
        let flags = read_u16_le(self.blob, eo.checked_add(6)?)?;
        let data_offset = read_u32_le(self.blob, eo.checked_add(8)?)?;
        let data_len = read_u32_le(self.blob, eo.checked_add(12)?)?;

        if !is_valid_flag(flags) || height == 0 || height > MAX_TILE_HEIGHT {
            return None;
        }
        let stride = row_stride(width)?;
        let expected_len = stride.checked_mul(height as usize)?;
        let dlen = usize::try_from(data_len).ok()?;
        let off = usize::try_from(data_offset).ok()?;
        if dlen != expected_len || off < self.table_end {
            return None;
        }
        let end = off.checked_add(expected_len)?;
        let data = self.blob.get(off..end)?;
        Some(TileRef {
            tile_id,
            width,
            height,
            flags,
            stride,
            data,
        })
    }

    /// Linearly searches for the first tile matching `tile_id`.
    pub fn find_by_id(&self, tile_id: u16) -> Option<TileRef<'a>> {
        let mut i = 0usize;
        while i < self.tile_count {
            if let Some(tile) = self.get(i) {
                if tile.tile_id == tile_id {
                    return Some(tile);
                }
            }
            i += 1;
        }
        None
    }
}

/// Strictly parses and validates an entire `TSOSTIL1` atlas slice without allocating or panicking.
pub fn parse_tile_atlas<'a>(blob: &'a [u8]) -> Result<TileAtlas<'a>, TileError> {
    if blob.len() < TILE_HEADER_SIZE {
        return Err(TileError::TruncatedHeader);
    }
    if blob.len() > MAX_ATLAS_BYTES {
        return Err(TileError::AtlasTooLarge);
    }
    if blob.get(0..8) != Some(&TILE_MAGIC[..]) {
        return Err(TileError::BadMagic);
    }
    let version = read_u16_le(blob, 8).ok_or(TileError::TruncatedHeader)?;
    if version != TILE_VERSION {
        return Err(TileError::UnsupportedVersion);
    }
    let tile_count_u16 = read_u16_le(blob, 10).ok_or(TileError::TruncatedHeader)?;
    if tile_count_u16 > MAX_TILES {
        return Err(TileError::TooManyTiles);
    }
    let reserved = read_u32_le(blob, 12).ok_or(TileError::TruncatedHeader)?;
    if reserved != 0 {
        return Err(TileError::NonZeroReserved);
    }

    let tile_count = tile_count_u16 as usize;
    let table_bytes = tile_count
        .checked_mul(TILE_ENTRY_SIZE)
        .ok_or(TileError::Overflow)?;
    let table_end = TILE_HEADER_SIZE
        .checked_add(table_bytes)
        .ok_or(TileError::Overflow)?;
    if table_end > blob.len() {
        return Err(TileError::TruncatedTable);
    }

    let mut i = 0usize;
    while i < tile_count {
        let eo = i
            .checked_mul(TILE_ENTRY_SIZE)
            .and_then(|n| TILE_HEADER_SIZE.checked_add(n))
            .ok_or(TileError::Overflow)?;
        let _tile_id = read_u16_le(blob, eo).ok_or(TileError::TruncatedTable)?;
        let width = read_u16_le(blob, eo.checked_add(2).ok_or(TileError::Overflow)?)
            .ok_or(TileError::TruncatedTable)?;
        let height = read_u16_le(blob, eo.checked_add(4).ok_or(TileError::Overflow)?)
            .ok_or(TileError::TruncatedTable)?;
        let flags = read_u16_le(blob, eo.checked_add(6).ok_or(TileError::Overflow)?)
            .ok_or(TileError::TruncatedTable)?;
        let data_offset = read_u32_le(blob, eo.checked_add(8).ok_or(TileError::Overflow)?)
            .ok_or(TileError::TruncatedTable)?;
        let data_len = read_u32_le(blob, eo.checked_add(12).ok_or(TileError::Overflow)?)
            .ok_or(TileError::TruncatedTable)?;

        if !is_valid_flag(flags) {
            return Err(TileError::InvalidFlags);
        }
        if height == 0 || height > MAX_TILE_HEIGHT {
            return Err(TileError::InvalidDimensions);
        }
        let stride = row_stride(width).ok_or(TileError::InvalidDimensions)?;
        let expected_len = stride
            .checked_mul(height as usize)
            .ok_or(TileError::Overflow)?;
        let dlen = usize::try_from(data_len).map_err(|_| TileError::Overflow)?;
        if dlen != expected_len {
            return Err(TileError::DataLenMismatch);
        }
        let off = usize::try_from(data_offset).map_err(|_| TileError::Overflow)?;
        if off < table_end {
            return Err(TileError::OffsetOverlap);
        }
        let end = off.checked_add(expected_len).ok_or(TileError::Overflow)?;
        if end > blob.len() {
            return Err(TileError::PayloadOutOfBounds);
        }
        i += 1;
    }

    Ok(TileAtlas {
        blob,
        tile_count,
        table_end,
    })
}

/// Embedded valid 1-tile `TSOSTIL1` atlas (tile_id=42, 5x3, FLAG_FORMULA, 3-byte payload).
const SAMPLE_ATLAS_1TILE: [u8; 35] = [
    // Header (16 B): magic="TSOSTIL1", version=1, tile_count=1, reserved=0
    b'T', b'S', b'O', b'S', b'T', b'I', b'L', b'1',
    0x01, 0x00,
    0x01, 0x00,
    0x00, 0x00, 0x00, 0x00,
    // Entry 0 (16 B): tile_id=42, width=5, height=3, flags=2 (formula), offset=32, len=3
    0x2A, 0x00,
    0x05, 0x00,
    0x03, 0x00,
    0x02, 0x00,
    0x20, 0x00, 0x00, 0x00,
    0x03, 0x00, 0x00, 0x00,
    // Payload (3 B, MSB-first, low 3 padding bits cleared):
    // Row 0: 10100___  Row 1: 01010___  Row 2: 11111___
    0xA0, 0x50, 0xF8,
];

/// Pure `#![no_std]` self-test for `TSOSTIL1` parsing, lookup, pixel decode & error rejection.
pub fn tiles_self_test() -> bool {
    let Ok(atlas) = parse_tile_atlas(&SAMPLE_ATLAS_1TILE) else {
        return false;
    };
    let Some(t0) = atlas.get(0) else {
        return false;
    };
    let Some(by_id) = atlas.find_by_id(42) else {
        return false;
    };
    let ok_roundtrip = atlas.len() == 1
        && !atlas.is_empty()
        && atlas.get(1).is_none()
        && atlas.find_by_id(99).is_none()
        && t0 == by_id
        && t0.tile_id == 42
        && t0.width == 5
        && t0.height == 3
        && t0.flags == TILE_FLAG_FORMULA
        && t0.stride == 1
        && t0.data == [0xA0, 0x50, 0xF8]
        && t0.pixel(0, 0)
        && !t0.pixel(1, 0)
        && t0.pixel(2, 0)
        && t0.pixel(3, 1)
        && t0.pixel(4, 2)
        && !t0.pixel(5, 0)
        && !t0.pixel(0, 3);

    // Empty atlas (0 tiles)
    let empty_hdr: [u8; 16] = [
        b'T', b'S', b'O', b'S', b'T', b'I', b'L', b'1',
        0x01, 0x00,
        0x00, 0x00,
        0x00, 0x00, 0x00, 0x00,
    ];
    let ok_empty = matches!(parse_tile_atlas(&empty_hdr), Ok(a) if a.is_empty() && a.len() == 0);

    // Rejection cases
    let ok_trunc_hdr = parse_tile_atlas(&SAMPLE_ATLAS_1TILE[..15]) == Err(TileError::TruncatedHeader);
    let ok_trunc_tbl = parse_tile_atlas(&SAMPLE_ATLAS_1TILE[..20]) == Err(TileError::TruncatedTable);

    let mut bad_magic = SAMPLE_ATLAS_1TILE;
    bad_magic[0] = b'X';
    let ok_bad_magic = parse_tile_atlas(&bad_magic) == Err(TileError::BadMagic);

    let mut bad_ver = SAMPLE_ATLAS_1TILE;
    bad_ver[8] = 2;
    let ok_bad_ver = parse_tile_atlas(&bad_ver) == Err(TileError::UnsupportedVersion);

    let mut bad_rsv = SAMPLE_ATLAS_1TILE;
    bad_rsv[12] = 1;
    let ok_bad_rsv = parse_tile_atlas(&bad_rsv) == Err(TileError::NonZeroReserved);

    let mut bad_ovlp = SAMPLE_ATLAS_1TILE;
    bad_ovlp[24] = 0;
    let ok_ovlp = parse_tile_atlas(&bad_ovlp) == Err(TileError::OffsetOverlap);

    let mut bad_oob = SAMPLE_ATLAS_1TILE;
    bad_oob[24] = 33; // 33 + 3 = 36 > 35
    let ok_oob = parse_tile_atlas(&bad_oob) == Err(TileError::PayloadOutOfBounds);

    let mut bad_w = SAMPLE_ATLAS_1TILE;
    bad_w[18] = 0x01; // 2049 = 0x0801
    bad_w[19] = 0x08;
    let ok_bad_w = parse_tile_atlas(&bad_w) == Err(TileError::InvalidDimensions);

    let mut zero_w = SAMPLE_ATLAS_1TILE;
    zero_w[18] = 0;
    zero_w[19] = 0;
    let ok_zero_w = parse_tile_atlas(&zero_w) == Err(TileError::InvalidDimensions);

    let mut bad_flag = SAMPLE_ATLAS_1TILE;
    bad_flag[22] = 9;
    let ok_bad_flag = parse_tile_atlas(&bad_flag) == Err(TileError::InvalidFlags);

    let mut bad_len = SAMPLE_ATLAS_1TILE;
    bad_len[28] = 4;
    let ok_bad_len = parse_tile_atlas(&bad_len) == Err(TileError::DataLenMismatch);

    ok_roundtrip
        && ok_empty
        && ok_trunc_hdr
        && ok_trunc_tbl
        && ok_bad_magic
        && ok_bad_ver
        && ok_bad_rsv
        && ok_ovlp
        && ok_oob
        && ok_bad_w
        && ok_zero_w
        && ok_bad_flag
        && ok_bad_len
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tiles_self_test() {
        assert!(tiles_self_test());
    }
}
