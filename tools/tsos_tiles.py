#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Pre-Rendered 1-Bit Monochrome Bitmap Tile Atlas (TSOSTIL1)
Developed by Tattvashila Labs (clean-room, pure stdlib, zero GPL)

Compact, deterministic 1-bit MSB-first row-major bitmap tile format designed for
embedding pre-rendered Indic/Devanagari stems, options, and math formulas inside
`.tsospkg` packages so the `#![no_std]` TSOS framebuffer can blit them sharply
without FreeType, HarfBuzz, or GPL runtime bloat.

Binary layout (little-endian):
  Header (16 bytes):
    magic      : 8 bytes  (b"TSOSTIL1")
    version    : u16      (1)
    tile_count : u16      (0..=MAX_TILES)
    reserved   : u32      (0)

  Entry table (16 bytes * tile_count):
    tile_id     : u16     (caller-assigned ID, 0..=65535)
    width       : u16     (1..=MAX_TILE_WIDTH)
    height      : u16     (1..=MAX_TILE_HEIGHT)
    flags       : u16     (0=stem, 1=option, 2=formula)
    data_offset : u32     (byte offset from start of atlas blob)
    data_len    : u32     (must equal ((width + 7) // 8) * height)

  Payload:
    Concatenated packed 1-bit MSB-first row-major bitmaps.
    Unused trailing bits in each row's final byte are zeroed on pack.
"""
from __future__ import annotations

import argparse
import hashlib
import struct
from typing import Any

MAGIC = b"TSOSTIL1"
FORMAT_VERSION = 1
HEADER_FMT = "<8sHHI"
ENTRY_FMT = "<HHHHII"
HEADER_SIZE = struct.calcsize(HEADER_FMT)  # 16
ENTRY_SIZE = struct.calcsize(ENTRY_FMT)    # 16

FLAG_STEM = 0
FLAG_OPTION = 1
FLAG_FORMULA = 2
VALID_FLAGS = (FLAG_STEM, FLAG_OPTION, FLAG_FORMULA)
FLAG_NAMES = {
    FLAG_STEM: "stem",
    FLAG_OPTION: "option",
    FLAG_FORMULA: "formula",
}

MAX_TILE_WIDTH = 2048
MAX_TILE_HEIGHT = 1024
MAX_TILES = 4096
MAX_ATLAS_BYTES = 16 * 1024 * 1024  # 16 MiB safety cap


def row_stride(width: int) -> int:
    """Return packed 1-bit row stride in bytes for a tile of `width` pixels."""
    if isinstance(width, bool) or not isinstance(width, int) or width <= 0:
        raise ValueError(f"Invalid tile width: {width!r}")
    return (width + 7) // 8


def _require_u16_int(value: Any, name: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or not (0 <= value <= 0xFFFF):
        raise ValueError(f"{name} must be an integer in 0..=65535 (got {value!r})")
    return value


def _validate_dims(width: int, height: int) -> int:
    if isinstance(width, bool) or not isinstance(width, int) or not (1 <= width <= MAX_TILE_WIDTH):
        raise ValueError(f"Tile width out of bounds (1..={MAX_TILE_WIDTH}): {width!r}")
    if isinstance(height, bool) or not isinstance(height, int) or not (1 <= height <= MAX_TILE_HEIGHT):
        raise ValueError(f"Tile height out of bounds (1..={MAX_TILE_HEIGHT}): {height!r}")
    return row_stride(width) * height


def pack_tiles(tiles: list[dict[str, Any]] | tuple[dict[str, Any], ...]) -> bytes:
    """Pack a sequence of tile dicts into a deterministic TSOSTIL1 binary atlas.

    Each tile dict requires:
      - tile_id : int (0..=65535)
      - width   : int (1..=MAX_TILE_WIDTH)
      - height  : int (1..=MAX_TILE_HEIGHT)
      - flags   : int (0=stem, 1=option, 2=formula)
      - data    : bytes | bytearray (length == ((width + 7) // 8) * height)
    """
    if not isinstance(tiles, (list, tuple)):
        raise ValueError("tiles must be a list or tuple of dicts")
    tile_count = len(tiles)
    if tile_count > MAX_TILES:
        raise ValueError(f"tile_count {tile_count} exceeds MAX_TILES ({MAX_TILES})")

    table_end = HEADER_SIZE + tile_count * ENTRY_SIZE
    entries = bytearray()
    payload = bytearray()
    offset = table_end

    for idx, tile in enumerate(tiles):
        if not isinstance(tile, dict):
            raise ValueError(f"Tile at index {idx} must be a dict")
        tile_id = _require_u16_int(tile.get("tile_id"), f"tiles[{idx}].tile_id")
        width = _require_u16_int(tile.get("width"), f"tiles[{idx}].width")
        height = _require_u16_int(tile.get("height"), f"tiles[{idx}].height")
        flags = _require_u16_int(tile.get("flags", FLAG_STEM), f"tiles[{idx}].flags")
        if flags not in VALID_FLAGS:
            raise ValueError(f"tiles[{idx}].flags must be one of {VALID_FLAGS} (got {flags})")

        expected_len = _validate_dims(width, height)
        raw_data = tile.get("data")
        if not isinstance(raw_data, (bytes, bytearray)):
            raise ValueError(f"tiles[{idx}].data must be bytes or bytearray")
        if len(raw_data) != expected_len:
            raise ValueError(
                f"tiles[{idx}].data length {len(raw_data)} != expected {expected_len} "
                f"for {width}x{height}"
            )

        stride = row_stride(width)
        rem = width & 7
        if rem != 0:
            last_mask = (0xFF << (8 - rem)) & 0xFF
            norm = bytearray(raw_data)
            for y in range(height):
                norm[(y + 1) * stride - 1] &= last_mask
            chunk = bytes(norm)
        else:
            chunk = bytes(raw_data)

        if offset + expected_len > MAX_ATLAS_BYTES:
            raise ValueError(f"Atlas exceeds MAX_ATLAS_BYTES ({MAX_ATLAS_BYTES})")
        if offset > 0xFFFF_FFFF:
            raise ValueError("data_offset exceeds u32 range")

        entries += struct.pack(ENTRY_FMT, tile_id, width, height, flags, offset, expected_len)
        payload += chunk
        offset += expected_len

    header = struct.pack(HEADER_FMT, MAGIC, FORMAT_VERSION, tile_count, 0)
    return header + bytes(entries) + bytes(payload)


def unpack_tiles(blob: bytes | bytearray | memoryview) -> list[dict[str, Any]]:
    """Parse and strictly validate a TSOSTIL1 binary atlas into a list of tile dicts."""
    if not isinstance(blob, (bytes, bytearray, memoryview)):
        raise ValueError("blob must be bytes-like")
    total_len = len(blob)
    if total_len < HEADER_SIZE:
        raise ValueError(f"Truncated TSOSTIL1 header: got {total_len} bytes, need {HEADER_SIZE}")
    if total_len > MAX_ATLAS_BYTES:
        raise ValueError(f"Atlas size {total_len} exceeds MAX_ATLAS_BYTES ({MAX_ATLAS_BYTES})")

    view = memoryview(blob)
    magic, version, tile_count, reserved = struct.unpack(HEADER_FMT, view[:HEADER_SIZE])
    if magic != MAGIC:
        raise ValueError(f"Invalid TSOSTIL1 magic: {magic!r}")
    if version != FORMAT_VERSION:
        raise ValueError(f"Unsupported TSOSTIL1 version: {version}")
    if reserved != 0:
        raise ValueError(f"Non-zero reserved header field: {reserved}")
    if tile_count > MAX_TILES:
        raise ValueError(f"tile_count {tile_count} exceeds MAX_TILES ({MAX_TILES})")

    table_end = HEADER_SIZE + tile_count * ENTRY_SIZE
    if table_end > total_len:
        raise ValueError(
            f"Truncated TSOSTIL1 entry table: need {table_end} bytes, got {total_len}"
        )

    out: list[dict[str, Any]] = []
    for idx in range(tile_count):
        eo = HEADER_SIZE + idx * ENTRY_SIZE
        tile_id, width, height, flags, data_offset, data_len = struct.unpack(
            ENTRY_FMT, view[eo : eo + ENTRY_SIZE]
        )
        if flags not in VALID_FLAGS:
            raise ValueError(f"Entry {idx} has invalid flags: {flags}")
        expected_len = _validate_dims(width, height)
        if data_len != expected_len:
            raise ValueError(
                f"Entry {idx} data_len {data_len} != expected {expected_len} for {width}x{height}"
            )
        if data_offset < table_end:
            raise ValueError(
                f"Entry {idx} data_offset {data_offset} overlaps header/entry table ({table_end})"
            )
        if data_offset + data_len > total_len:
            raise ValueError(
                f"Entry {idx} payload [{data_offset}:{data_offset + data_len}] "
                f"exceeds atlas size {total_len}"
            )
        data = bytes(view[data_offset : data_offset + data_len])
        out.append(
            {
                "tile_id": tile_id,
                "width": width,
                "height": height,
                "flags": flags,
                "data": data,
            }
        )
    return out


# Clean-room 5x7 monochrome bitmap font (pure stdlib fallback; zero GPL/pip deps).
# Every glyph is strictly 7 rows x 5 columns ('#' = ink bit 1, '.' = background bit 0).
_FONT_5X7: dict[str, tuple[str, ...]] = {
    " ": (
        ".....",
        ".....",
        ".....",
        ".....",
        ".....",
        ".....",
        ".....",
    ),
    "0": (
        ".###.",
        "#...#",
        "#..##",
        "#.#.#",
        "##..#",
        "#...#",
        ".###.",
    ),
    "1": (
        "..#..",
        ".##..",
        "..#..",
        "..#..",
        "..#..",
        "..#..",
        ".###.",
    ),
    "2": (
        ".###.",
        "#...#",
        "....#",
        "..##.",
        ".#...",
        "#....",
        "#####",
    ),
    "3": (
        "####.",
        "....#",
        "....#",
        ".###.",
        "....#",
        "....#",
        "####.",
    ),
    "4": (
        "...#.",
        "..##.",
        ".#.#.",
        "#..#.",
        "#####",
        "...#.",
        "...#.",
    ),
    "5": (
        "#####",
        "#....",
        "####.",
        "....#",
        "....#",
        "#...#",
        ".###.",
    ),
    "6": (
        ".###.",
        "#....",
        "####.",
        "#...#",
        "#...#",
        "#...#",
        ".###.",
    ),
    "7": (
        "#####",
        "....#",
        "...#.",
        "..#..",
        ".#...",
        ".#...",
        ".#...",
    ),
    "8": (
        ".###.",
        "#...#",
        "#...#",
        ".###.",
        "#...#",
        "#...#",
        ".###.",
    ),
    "9": (
        ".###.",
        "#...#",
        "#...#",
        ".####",
        "....#",
        "...#.",
        ".##..",
    ),
    "A": (
        ".###.",
        "#...#",
        "#...#",
        "#####",
        "#...#",
        "#...#",
        "#...#",
    ),
    "B": (
        "####.",
        "#...#",
        "#...#",
        "####.",
        "#...#",
        "#...#",
        "####.",
    ),
    "C": (
        ".####",
        "#....",
        "#....",
        "#....",
        "#....",
        "#....",
        ".####",
    ),
    "D": (
        "####.",
        "#...#",
        "#...#",
        "#...#",
        "#...#",
        "#...#",
        "####.",
    ),
    "E": (
        "#####",
        "#....",
        "#....",
        "####.",
        "#....",
        "#....",
        "#####",
    ),
    "F": (
        "#####",
        "#....",
        "#....",
        "####.",
        "#....",
        "#....",
        "#....",
    ),
    "G": (
        ".####",
        "#....",
        "#....",
        "#..##",
        "#...#",
        "#...#",
        ".####",
    ),
    "H": (
        "#...#",
        "#...#",
        "#...#",
        "#####",
        "#...#",
        "#...#",
        "#...#",
    ),
    "I": (
        ".###.",
        "..#..",
        "..#..",
        "..#..",
        "..#..",
        "..#..",
        ".###.",
    ),
    "J": (
        "..###",
        "...#.",
        "...#.",
        "...#.",
        "#..#.",
        "#..#.",
        ".##..",
    ),
    "K": (
        "#...#",
        "#..#.",
        "#.#..",
        "##...",
        "#.#..",
        "#..#.",
        "#...#",
    ),
    "L": (
        "#....",
        "#....",
        "#....",
        "#....",
        "#....",
        "#....",
        "#####",
    ),
    "M": (
        "#...#",
        "##.##",
        "#.#.#",
        "#.#.#",
        "#...#",
        "#...#",
        "#...#",
    ),
    "N": (
        "#...#",
        "##..#",
        "#.#.#",
        "#..##",
        "#...#",
        "#...#",
        "#...#",
    ),
    "O": (
        ".###.",
        "#...#",
        "#...#",
        "#...#",
        "#...#",
        "#...#",
        ".###.",
    ),
    "P": (
        "####.",
        "#...#",
        "#...#",
        "####.",
        "#....",
        "#....",
        "#....",
    ),
    "Q": (
        ".###.",
        "#...#",
        "#...#",
        "#...#",
        "#.#.#",
        "#..#.",
        ".##.#",
    ),
    "R": (
        "####.",
        "#...#",
        "#...#",
        "####.",
        "#.#..",
        "#..#.",
        "#...#",
    ),
    "S": (
        ".####",
        "#....",
        "#....",
        ".###.",
        "....#",
        "....#",
        "####.",
    ),
    "T": (
        "#####",
        "..#..",
        "..#..",
        "..#..",
        "..#..",
        "..#..",
        "..#..",
    ),
    "U": (
        "#...#",
        "#...#",
        "#...#",
        "#...#",
        "#...#",
        "#...#",
        ".###.",
    ),
    "V": (
        "#...#",
        "#...#",
        "#...#",
        "#...#",
        ".#.#.",
        ".#.#.",
        "..#..",
    ),
    "W": (
        "#...#",
        "#...#",
        "#...#",
        "#.#.#",
        "#.#.#",
        "##.##",
        "#...#",
    ),
    "X": (
        "#...#",
        "#...#",
        ".#.#.",
        "..#..",
        ".#.#.",
        "#...#",
        "#...#",
    ),
    "Y": (
        "#...#",
        "#...#",
        ".#.#.",
        "..#..",
        "..#..",
        "..#..",
        "..#..",
    ),
    "Z": (
        "#####",
        "....#",
        "...#.",
        "..#..",
        ".#...",
        "#....",
        "#####",
    ),
    "+": (
        ".....",
        "..#..",
        "..#..",
        "#####",
        "..#..",
        "..#..",
        ".....",
    ),
    "-": (
        ".....",
        ".....",
        ".....",
        "#####",
        ".....",
        ".....",
        ".....",
    ),
    "=": (
        ".....",
        ".....",
        "#####",
        ".....",
        "#####",
        ".....",
        ".....",
    ),
    "/": (
        "....#",
        "....#",
        "...#.",
        "..#..",
        ".#...",
        "#....",
        "#....",
    ),
    "*": (
        ".....",
        "#.#.#",
        ".###.",
        "#####",
        ".###.",
        "#.#.#",
        ".....",
    ),
    "^": (
        "..#..",
        ".#.#.",
        "#...#",
        ".....",
        ".....",
        ".....",
        ".....",
    ),
    "_": (
        ".....",
        ".....",
        ".....",
        ".....",
        ".....",
        ".....",
        "#####",
    ),
    "(": (
        "...#.",
        "..#..",
        ".#...",
        ".#...",
        ".#...",
        "..#..",
        "...#.",
    ),
    ")": (
        ".#...",
        "..#..",
        "...#.",
        "...#.",
        "...#.",
        "..#..",
        ".#...",
    ),
    "[": (
        ".###.",
        ".#...",
        ".#...",
        ".#...",
        ".#...",
        ".#...",
        ".###.",
    ),
    "]": (
        ".###.",
        "...#.",
        "...#.",
        "...#.",
        "...#.",
        "...#.",
        ".###.",
    ),
    ".": (
        ".....",
        ".....",
        ".....",
        ".....",
        ".....",
        ".##..",
        ".##..",
    ),
    ",": (
        ".....",
        ".....",
        ".....",
        ".....",
        "..#..",
        "..#..",
        ".#...",
    ),
    ":": (
        ".....",
        ".##..",
        ".##..",
        ".....",
        ".##..",
        ".##..",
        ".....",
    ),
    ";": (
        ".....",
        "..#..",
        "..#..",
        ".....",
        "..#..",
        "..#..",
        ".#...",
    ),
    "?": (
        ".###.",
        "#...#",
        "....#",
        "..##.",
        "..#..",
        ".....",
        "..#..",
    ),
    "!": (
        "..#..",
        "..#..",
        "..#..",
        "..#..",
        "..#..",
        ".....",
        "..#..",
    ),
    "%": (
        "##..#",
        "##.#.",
        "...#.",
        "..#..",
        ".#...",
        ".#.##",
        "#..##",
    ),
    "<": (
        "...#.",
        "..#..",
        ".#...",
        "#....",
        ".#...",
        "..#..",
        "...#.",
    ),
    ">": (
        ".#...",
        "..#..",
        "...#.",
        "....#",
        "...#.",
        "..#..",
        ".#...",
    ),
    "|": (
        "..#..",
        "..#..",
        "..#..",
        "..#..",
        "..#..",
        "..#..",
        "..#..",
    ),
}

# Placeholder box glyph for unmapped / non-ASCII codepoints in stdlib fallback mode.
_UNKNOWN_GLYPH: tuple[str, ...] = (
    "#####",
    "#...#",
    "#.#.#",
    "#...#",
    "#.#.#",
    "#...#",
    "#####",
)


def render_ascii_tile(
    text: str,
    scale: int = 1,
    tile_id: int = 0,
    flags: int = FLAG_STEM,
) -> dict[str, Any]:
    """Render `text` into a 1-bit MSB-first tile dict using the built-in pure-stdlib 5x7 font.

    Requires zero pip dependencies. Non-ASCII codepoints (such as Devanagari without Pillow)
    render as a deterministic boxed placeholder glyph so selftests and fallback authoring
    always succeed offline.
    """
    if isinstance(scale, bool) or not isinstance(scale, int) or not (1 <= scale <= 16):
        raise ValueError(f"scale must be an integer in 1..=16 (got {scale!r})")
    _require_u16_int(tile_id, "tile_id")
    if flags not in VALID_FLAGS:
        raise ValueError(f"flags must be one of {VALID_FLAGS} (got {flags!r})")

    lines = text.splitlines() if text else [""]
    if not lines:
        lines = [""]
    max_cols = max(len(line) for line in lines)
    if max_cols == 0:
        width = scale
        height = scale
        return {
            "tile_id": tile_id,
            "width": width,
            "height": height,
            "flags": flags,
            "data": bytes(row_stride(width) * height),
        }

    base_w = max_cols * 6 - 1
    base_h = len(lines) * 8 - 1
    width = base_w * scale
    height = base_h * scale
    _validate_dims(width, height)

    stride = row_stride(width)
    buf = bytearray(stride * height)

    for line_idx, line in enumerate(lines):
        base_y = line_idx * 8
        for col_idx, ch in enumerate(line):
            glyph = _FONT_5X7.get(ch.upper(), _UNKNOWN_GLYPH)
            base_x = col_idx * 6
            for gy in range(7):
                row_pat = glyph[gy]
                for gx in range(5):
                    if row_pat[gx] != "#":
                        continue
                    px0 = (base_x + gx) * scale
                    py0 = (base_y + gy) * scale
                    for sy in range(scale):
                        row_off = (py0 + sy) * stride
                        for sx in range(scale):
                            px = px0 + sx
                            buf[row_off + (px >> 3)] |= 0x80 >> (px & 7)

    return {
        "tile_id": tile_id,
        "width": width,
        "height": height,
        "flags": flags,
        "data": bytes(buf),
    }


def render_text_tile_pillow(
    text: str,
    font_path: str,
    font_size: int = 20,
    tile_id: int = 0,
    flags: int = FLAG_STEM,
    padding: int = 2,
    threshold: int = 128,
) -> dict[str, Any]:
    """Optional Pillow-backed renderer for real Indic/Devanagari & math TTF/OTF fonts.

    Imports Pillow lazily so `tools/tsos_tiles.py` stays 100% pure-stdlib when Pillow is absent.
    """
    from PIL import Image, ImageDraw, ImageFont  # type: ignore[import-not-found]

    _require_u16_int(tile_id, "tile_id")
    if flags not in VALID_FLAGS:
        raise ValueError(f"flags must be one of {VALID_FLAGS} (got {flags!r})")

    font = ImageFont.truetype(font_path, font_size)
    probe = Image.new("L", (1, 1), 0)
    pdraw = ImageDraw.Draw(probe)
    left, top, right, bottom = pdraw.multiline_textbbox((0, 0), text or " ", font=font)
    width = max(1, (right - left) + padding * 2)
    height = max(1, (bottom - top) + padding * 2)
    _validate_dims(width, height)

    img = Image.new("L", (width, height), 0)
    draw = ImageDraw.Draw(img)
    draw.multiline_text((padding - left, padding - top), text or " ", fill=255, font=font)

    stride = row_stride(width)
    buf = bytearray(stride * height)
    pixels = img.load()
    for y in range(height):
        row_off = y * stride
        for x in range(width):
            if pixels[x, y] >= threshold:
                buf[row_off + (x >> 3)] |= 0x80 >> (x & 7)

    return {
        "tile_id": tile_id,
        "width": width,
        "height": height,
        "flags": flags,
        "data": bytes(buf),
    }


def _cmd_inspect(path: str) -> None:
    with open(path, "rb") as f:
        blob = f.read()
    tiles = unpack_tiles(blob)
    sha = hashlib.sha256(blob).hexdigest()
    print(f"TSOSTIL1 atlas: {path} ({len(blob)} bytes, {len(tiles)} tile(s), sha256={sha[:16]}...)")
    for t in tiles:
        kind = FLAG_NAMES.get(t["flags"], str(t["flags"]))
        print(
            f"  - id={t['tile_id']:>5}  {t['width']}x{t['height']}  "
            f"flag={kind:<7}  bytes={len(t['data'])}"
        )


def main() -> None:
    ap = argparse.ArgumentParser(description="TSOS 1-bit bitmap tile atlas tool (TSOSTIL1)")
    sub = ap.add_subparsers(dest="cmd", required=True)
    p_ins = sub.add_parser("inspect", help="Inspect and validate a TSOSTIL1 atlas file")
    p_ins.add_argument("path")
    args = ap.parse_args()
    if args.cmd == "inspect":
        _cmd_inspect(args.path)


if __name__ == "__main__":
    main()
