#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Pure-Stdlib Selftest for TSOSTIL1 Bitmap Tile Atlas
Developed by Tattvashila Labs (clean-room, zero pip deps, zero GPL)
"""
from __future__ import annotations

import hashlib
import json
import os
import struct
import sys

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
if SCRIPT_DIR not in sys.path:
    sys.path.insert(0, SCRIPT_DIR)

import tsos_tiles as tt  # noqa: E402


def _expect_value_error(label: str, blob: bytes) -> None:
    try:
        tt.unpack_tiles(blob)
    except ValueError:
        return
    raise AssertionError(f"Expected ValueError for {label}, but unpack_tiles accepted it!")


def main() -> None:
    # 1. Build stem, option, and formula tiles using pure-stdlib fallback renderer.
    stem = tt.render_ascii_tile("Q1: 4 m/s^2?", 1, tile_id=101, flags=tt.FLAG_STEM)
    opt = tt.render_ascii_tile("A) 10 m", 2, tile_id=102, flags=tt.FLAG_OPTION)
    formula = tt.render_ascii_tile("s = ut + 1/2 at^2", 1, tile_id=103, flags=tt.FLAG_FORMULA)
    multiline = tt.render_ascii_tile("L1\nL2", 1, tile_id=104, flags=tt.FLAG_STEM)
    unicode_fb = tt.render_ascii_tile("प्रश्न 1", 1, tile_id=105, flags=tt.FLAG_STEM)

    # Confirm 2-arg call render_ascii_tile(text, scale) works as specified.
    two_arg = tt.render_ascii_tile("OK", 2)
    assert two_arg["tile_id"] == 0 and two_arg["flags"] == tt.FLAG_STEM
    assert two_arg["width"] == (2 * 6 - 1) * 2 and two_arg["height"] == 7 * 2

    tiles = [stem, opt, formula, multiline, unicode_fb]
    blob = tt.pack_tiles(tiles)

    # 2. Bit-exact round-trip pack/unpack across stem/option/formula tiles.
    unpacked = tt.unpack_tiles(blob)
    assert len(unpacked) == len(tiles), f"Count mismatch: {len(unpacked)} != {len(tiles)}"
    for orig, got in zip(tiles, unpacked):
        assert got["tile_id"] == orig["tile_id"]
        assert got["width"] == orig["width"]
        assert got["height"] == orig["height"]
        assert got["flags"] == orig["flags"]
        assert got["data"] == orig["data"], f"Bitmap mismatch for tile_id={orig['tile_id']}"

    # 3. Empty atlas round-trip.
    empty_blob = tt.pack_tiles([])
    assert len(empty_blob) == tt.HEADER_SIZE
    assert tt.unpack_tiles(empty_blob) == []

    # 4. Deterministic output (identical SHA-256 on repeated pack).
    blob_again = tt.pack_tiles(tiles)
    sha1 = hashlib.sha256(blob).hexdigest()
    sha2 = hashlib.sha256(blob_again).hexdigest()
    assert blob == blob_again and sha1 == sha2, "Non-deterministic atlas output!"

    # 5. Trailing row padding bits are masked to zero deterministically on pack.
    unmasked_tile = {
        "tile_id": 7,
        "width": 5,
        "height": 2,
        "flags": tt.FLAG_FORMULA,
        "data": b"\xFF\xAB",
    }
    padded_out = tt.unpack_tiles(tt.pack_tiles([unmasked_tile]))
    assert padded_out[0]["data"] == bytes([0xFF & 0xF8, 0xAB & 0xF8])

    # 6. Strict bounds validation & rejection tests.
    _expect_value_error("truncated header", blob[: tt.HEADER_SIZE - 1])
    _expect_value_error("empty buffer", b"")
    _expect_value_error("bad magic", b"BADMAGIC" + blob[8:])
    _expect_value_error("wrong version", struct.pack(tt.HEADER_FMT, tt.MAGIC, 2, 0, 0))
    _expect_value_error("non-zero reserved", struct.pack(tt.HEADER_FMT, tt.MAGIC, 1, 0, 1))
    _expect_value_error("truncated entry table", blob[: tt.HEADER_SIZE + 4])

    # Out-of-bounds data_offset (beyond end of blob)
    bad_oob = bytearray(blob)
    t0_id, t0_w, t0_h, t0_f, _t0_off, t0_len = struct.unpack(
        tt.ENTRY_FMT, bad_oob[tt.HEADER_SIZE : tt.HEADER_SIZE + tt.ENTRY_SIZE]
    )
    struct.pack_into(
        tt.ENTRY_FMT, bad_oob, tt.HEADER_SIZE, t0_id, t0_w, t0_h, t0_f, len(blob) + 16, t0_len
    )
    _expect_value_error("out-of-bounds data_offset", bytes(bad_oob))

    # Overlapping data_offset (points into header/entry table)
    bad_ovlp = bytearray(blob)
    struct.pack_into(tt.ENTRY_FMT, bad_ovlp, tt.HEADER_SIZE, t0_id, t0_w, t0_h, t0_f, 0, t0_len)
    _expect_value_error("overlapping data_offset", bytes(bad_ovlp))

    # Oversized width & oversized height
    bad_w_hdr = struct.pack(tt.HEADER_FMT, tt.MAGIC, tt.FORMAT_VERSION, 1, 0)
    bad_w_w = tt.MAX_TILE_WIDTH + 1
    bad_w_len = tt.row_stride(bad_w_w) * 1
    bad_w_ent = struct.pack(tt.ENTRY_FMT, 1, bad_w_w, 1, tt.FLAG_STEM, 32, bad_w_len)
    _expect_value_error("oversized width", bad_w_hdr + bad_w_ent + bytes(bad_w_len))

    bad_h_h = tt.MAX_TILE_HEIGHT + 1
    bad_h_len = tt.row_stride(1) * bad_h_h
    bad_h_ent = struct.pack(tt.ENTRY_FMT, 2, 1, bad_h_h, tt.FLAG_STEM, 32, bad_h_len)
    _expect_value_error("oversized height", bad_w_hdr + bad_h_ent + bytes(bad_h_len))

    # Zero dims & invalid flags & mismatched data_len
    zero_w_ent = struct.pack(tt.ENTRY_FMT, 3, 0, 1, tt.FLAG_STEM, 32, 0)
    _expect_value_error("zero width", bad_w_hdr + zero_w_ent)
    bad_flag_ent = struct.pack(tt.ENTRY_FMT, 4, 1, 1, 99, 32, 1)
    _expect_value_error("invalid flags", bad_w_hdr + bad_flag_ent + b"\x00")
    bad_len_ent = struct.pack(tt.ENTRY_FMT, 5, 8, 1, tt.FLAG_STEM, 32, 2)
    _expect_value_error("mismatched data_len", bad_w_hdr + bad_len_ent + b"\x00\x00")

    # 7. Sanity check with sample_exam_bank.json (zero modifications to .tsospkg).
    bank_path = os.path.join(SCRIPT_DIR, "sample_exam_bank.json")
    with open(bank_path, "r", encoding="utf-8") as f:
        bank = json.load(f)
    q0 = bank["questions"][0]
    bank_tiles = [
        tt.render_ascii_tile(q0["prompt"][:40], 1, tile_id=1, flags=tt.FLAG_STEM),
        tt.render_ascii_tile(q0["options"]["A"], 1, tile_id=2, flags=tt.FLAG_OPTION),
    ]
    bank_blob = tt.pack_tiles(bank_tiles)
    assert len(tt.unpack_tiles(bank_blob)) == 2

    print(
        f"TSOS_TILES SELFTEST PASS | tiles={len(tiles)} | bytes={len(blob)} | "
        f"sha256={sha1[:16]} | validation=OK | sample_bank=OK"
    )


if __name__ == "__main__":
    main()
