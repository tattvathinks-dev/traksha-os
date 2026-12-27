#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Self-Test for Hash-Chained Audit Receipt & Offline Verifier
Developed by Tattvashila Labs
Zero external dependencies (Python stdlib only).

Covers:
  1. Valid multi-entry chain PASS (hash-chain + HMAC-SHA256)
  2. Single-byte payload tamper FAIL (pinpoints tampered line)
  3. Deleted middle entry FAIL (pinpoints broken chain line)
  4. Wrong HMAC key FAIL (pinpoints signature mismatch line)
"""
import os
import secrets
import subprocess
import sys
import tempfile

TOOLS_DIR = os.path.dirname(os.path.abspath(__file__))
VERIFIER = os.path.join(TOOLS_DIR, "verify_receipt.py")
sys.path.insert(0, TOOLS_DIR)

import exam_server  # noqa: E402


def run_verifier(log_path: str, key: str = None) -> subprocess.CompletedProcess:
    cmd = [sys.executable, VERIFIER, log_path]
    if key is not None:
        cmd.extend(["--key", key])
    return subprocess.run(cmd, capture_output=True, text=True)


def write_sample_chain(log_path: str, key: str) -> None:
    exam_server.RECEIPT_LOG_FILE = log_path
    exam_server.RECEIPT_KEY = key
    samples = [
        {
            "ts": "2026-12-27 10:00:01 UTC",
            "id": "CAND-001",
            "ans": "1234",
            "score": "4/4 (100%)",
            "paper": "aaaa1111bbbb2222",
            "sha256": "11" * 32,
            "denies": "0",
        },
        {
            "ts": "2026-12-27 10:00:05 UTC",
            "id": "CAND-002",
            "ans": "2234",
            "score": "3/4 (75%)",
            "paper": "cccc3333dddd4444",
            "sha256": "22" * 32,
            "denies": "0",
        },
        {
            "ts": "2026-12-27 10:00:09 UTC",
            "id": "CAND-003",
            "ans": "1233",
            "score": "3/4 (75%)",
            "paper": "eeee5555ffff6666",
            "sha256": "33" * 32,
            "denies": "1",
        },
    ]
    for rec in samples:
        exam_server.append_receipt(rec)


def main() -> None:
    key = secrets.token_hex(32)
    wrong_key = secrets.token_hex(32)
    while wrong_key == key:
        wrong_key = secrets.token_hex(32)

    with tempfile.TemporaryDirectory(prefix="tsos_receipt_st_") as td:
        chain_path = os.path.join(td, "receipts.jsonl")
        write_sample_chain(chain_path, key)

        # 1. Valid multi-entry chain PASS (with HMAC key and hash-chain only).
        r_ok = run_verifier(chain_path, key=key)
        assert r_ok.returncode == 0, f"expected PASS, got rc={r_ok.returncode}: {r_ok.stdout}{r_ok.stderr}"
        assert "PASS: 3/3" in r_ok.stdout, f"unexpected PASS output: {r_ok.stdout}"
        r_no_key = run_verifier(chain_path, key=None)
        assert r_no_key.returncode == 0, f"expected hash-chain PASS, got rc={r_no_key.returncode}: {r_no_key.stdout}"
        print(f"PASS [1/4]: Valid 3-entry chain verified ({r_ok.stdout.strip()})")

        with open(chain_path, "r", encoding="utf-8") as f:
            lines = f.readlines()
        assert len(lines) == 3, f"expected 3 lines, got {len(lines)}"

        # 2. Single-byte payload tamper on line 2 FAIL.
        tamper_path = os.path.join(td, "tampered.jsonl")
        tampered_lines = list(lines)
        assert '"ans":"2234"' in tampered_lines[1], f"unexpected line 2 format: {tampered_lines[1]}"
        tampered_lines[1] = tampered_lines[1].replace('"ans":"2234"', '"ans":"2231"', 1)
        with open(tamper_path, "w", encoding="utf-8") as f:
            f.writelines(tampered_lines)
        r_tamper = run_verifier(tamper_path, key=key)
        assert r_tamper.returncode != 0, "expected FAIL on single-byte tamper"
        assert "line 2" in r_tamper.stdout, f"expected line 2 pinpoint, got: {r_tamper.stdout}"
        print(f"PASS [2/4]: Single-byte tamper caught ({r_tamper.stdout.strip()})")

        # 3. Deleted middle entry (line 2) FAIL.
        del_path = os.path.join(td, "deleted.jsonl")
        with open(del_path, "w", encoding="utf-8") as f:
            f.write(lines[0])
            f.write(lines[2])
        r_del = run_verifier(del_path, key=key)
        assert r_del.returncode != 0, "expected FAIL on deleted middle entry"
        assert "line 2" in r_del.stdout, f"expected line 2 pinpoint, got: {r_del.stdout}"
        print(f"PASS [3/4]: Deleted middle entry caught ({r_del.stdout.strip()})")

        # 4. Wrong HMAC key FAIL.
        r_bad_key = run_verifier(chain_path, key=wrong_key)
        assert r_bad_key.returncode != 0, "expected FAIL on wrong HMAC key"
        assert "line 1" in r_bad_key.stdout and "HMAC" in r_bad_key.stdout, (
            f"expected line 1 HMAC mismatch, got: {r_bad_key.stdout}"
        )
        print(f"PASS [4/4]: Wrong HMAC key caught ({r_bad_key.stdout.strip()})")

    print("ALL 4 RECEIPT VERIFIER SELFTESTS PASSED")


if __name__ == "__main__":
    main()
