#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Self-Test for Hash-Chained Audit Receipt & Offline Verifier
Developed by Tattvashila Labs
Zero external dependencies (Python stdlib only).

Covers:
  HMAC-SHA256 (legacy / symmetric):
    1. Valid multi-entry chain PASS (hash-chain + HMAC-SHA256)
    2. Single-byte payload tamper FAIL (pinpoints tampered line)
    3. Deleted middle entry FAIL (pinpoints broken chain line)
    4. Wrong HMAC key FAIL (pinpoints signature mismatch line)
  Ed25519 (v34.14.0 / public-key offline verification):
    5. Valid Ed25519 signed chain PASS (public key only, no secret key)
    6. Single-byte payload tamper FAIL (pinpoints tampered line)
    7. Wrong Ed25519 public key FAIL (pinpoints line 1 pubkey/sig mismatch)
    8. Deleted middle entry FAIL (pinpoints broken chain line)
"""
import json
import os
import secrets
import subprocess
import sys
import tempfile

TOOLS_DIR = os.path.dirname(os.path.abspath(__file__))
VERIFIER = os.path.join(TOOLS_DIR, "verify_receipt.py")
sys.path.insert(0, TOOLS_DIR)

import exam_server  # noqa: E402
import tsos_ed25519  # noqa: E402


def run_verifier(log_path: str, key: str = None, pubkey: str = None) -> subprocess.CompletedProcess:
    cmd = [sys.executable, VERIFIER, log_path]
    if key is not None:
        cmd.extend(["--key", key])
    if pubkey is not None:
        cmd.extend(["--pubkey", pubkey])
    return subprocess.run(cmd, capture_output=True, text=True)


def _sample_records() -> list[dict]:
    return [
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


def write_sample_chain(log_path: str, key: str) -> None:
    exam_server.RECEIPT_LOG_FILE = log_path
    exam_server.RECEIPT_KEY = key
    exam_server.RECEIPT_ED25519_PRIV_SEED = None
    exam_server.RECEIPT_ED25519_PUB_BYTES = None
    for rec in _sample_records():
        exam_server.append_receipt(rec)


def write_ed25519_chain(log_path: str, priv_pem_path: str) -> str:
    exam_server.RECEIPT_LOG_FILE = log_path
    exam_server.RECEIPT_KEY = None
    prev_env = os.environ.get("TSOS_RECEIPT_ED25519_PRIV_KEY")
    os.environ["TSOS_RECEIPT_ED25519_PRIV_KEY"] = priv_pem_path
    try:
        pub_fp = exam_server.configure_ed25519_from_env()
        assert pub_fp is not None, "expected Ed25519 pubkey fingerprint"
        for rec in _sample_records():
            exam_server.append_receipt(rec)
        return pub_fp
    finally:
        if prev_env is None:
            os.environ.pop("TSOS_RECEIPT_ED25519_PRIV_KEY", None)
        else:
            os.environ["TSOS_RECEIPT_ED25519_PRIV_KEY"] = prev_env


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
        print(f"PASS [1/8]: Valid 3-entry chain verified ({r_ok.stdout.strip()})")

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
        print(f"PASS [2/8]: Single-byte tamper caught ({r_tamper.stdout.strip()})")

        # 3. Deleted middle entry (line 2) FAIL.
        del_path = os.path.join(td, "deleted.jsonl")
        with open(del_path, "w", encoding="utf-8") as f:
            f.write(lines[0])
            f.write(lines[2])
        r_del = run_verifier(del_path, key=key)
        assert r_del.returncode != 0, "expected FAIL on deleted middle entry"
        assert "line 2" in r_del.stdout, f"expected line 2 pinpoint, got: {r_del.stdout}"
        print(f"PASS [3/8]: Deleted middle entry caught ({r_del.stdout.strip()})")

        # 4. Wrong HMAC key FAIL.
        r_bad_key = run_verifier(chain_path, key=wrong_key)
        assert r_bad_key.returncode != 0, "expected FAIL on wrong HMAC key"
        assert "line 1" in r_bad_key.stdout and "HMAC" in r_bad_key.stdout, (
            f"expected line 1 HMAC mismatch, got: {r_bad_key.stdout}"
        )
        print(f"PASS [4/8]: Wrong HMAC key caught ({r_bad_key.stdout.strip()})")

        # Ed25519 keypairs (generated via pure-Python stdlib helper; PEM roundtrip exercised).
        seed, pub = tsos_ed25519.generate_keypair()
        wrong_seed, wrong_pub = tsos_ed25519.generate_keypair()
        while wrong_pub == pub:
            wrong_seed, wrong_pub = tsos_ed25519.generate_keypair()

        priv_pem = os.path.join(td, "ed25519_priv.pem")
        pub_pem = os.path.join(td, "ed25519_pub.pem")
        wrong_pub_pem = os.path.join(td, "ed25519_wrong_pub.pem")
        pub_hex = os.path.join(td, "ed25519_pub.hex")
        with open(priv_pem, "w", encoding="utf-8") as f:
            f.write(tsos_ed25519.seed_to_pem(seed))
        with open(pub_pem, "w", encoding="utf-8") as f:
            f.write(tsos_ed25519.pubkey_to_pem(pub))
        with open(wrong_pub_pem, "w", encoding="utf-8") as f:
            f.write(tsos_ed25519.pubkey_to_pem(wrong_pub))
        with open(pub_hex, "w", encoding="utf-8") as f:
            f.write(pub.hex() + "\n")

        ed_chain_path = os.path.join(td, "receipts_ed25519.jsonl")
        pub_fp = write_ed25519_chain(ed_chain_path, priv_pem)

        with open(ed_chain_path, "r", encoding="utf-8") as f:
            ed_lines = f.readlines()
        assert len(ed_lines) == 3, f"expected 3 Ed25519 lines, got {len(ed_lines)}"
        first_obj = json.loads(ed_lines[0])
        assert first_obj.get("sig_alg") == "ed25519", f"unexpected sig_alg: {first_obj.get('sig_alg')!r}"
        assert len(bytes.fromhex(first_obj["ed25519_sig"])) == 64, "expected 64-byte Ed25519 signature"
        assert first_obj.get("ed25519_pub") == pub_fp, "expected matching Ed25519 pubkey fingerprint"

        # 5. Valid Ed25519 signed chain verified with public key only (PEM + hex).
        r_ed_ok = run_verifier(ed_chain_path, pubkey=pub_pem)
        assert r_ed_ok.returncode == 0, f"expected Ed25519 PASS, got rc={r_ed_ok.returncode}: {r_ed_ok.stdout}{r_ed_ok.stderr}"
        assert "PASS: 3/3" in r_ed_ok.stdout and "Ed25519 OK" in r_ed_ok.stdout, f"unexpected PASS output: {r_ed_ok.stdout}"
        r_ed_hex_ok = run_verifier(ed_chain_path, pubkey=pub_hex)
        assert r_ed_hex_ok.returncode == 0, f"expected Ed25519 hex pubkey PASS, got: {r_ed_hex_ok.stdout}"
        print(f"PASS [5/8]: Valid 3-entry Ed25519 chain verified with pubkey only ({r_ed_ok.stdout.strip()})")

        # 6. Single-byte payload tamper on Ed25519 chain FAIL.
        ed_tamper_path = os.path.join(td, "ed25519_tampered.jsonl")
        ed_tampered = list(ed_lines)
        assert '"ans":"2234"' in ed_tampered[1], f"unexpected line 2 format: {ed_tampered[1]}"
        ed_tampered[1] = ed_tampered[1].replace('"ans":"2234"', '"ans":"2231"', 1)
        with open(ed_tamper_path, "w", encoding="utf-8") as f:
            f.writelines(ed_tampered)
        r_ed_tamper = run_verifier(ed_tamper_path, pubkey=pub_pem)
        assert r_ed_tamper.returncode != 0, "expected FAIL on Ed25519 single-byte tamper"
        assert "line 2" in r_ed_tamper.stdout, f"expected line 2 pinpoint, got: {r_ed_tamper.stdout}"
        print(f"PASS [6/8]: Ed25519 single-byte tamper caught ({r_ed_tamper.stdout.strip()})")

        # 7. Wrong Ed25519 public key FAIL (both fingerprint check and raw signature check without ed25519_pub).
        r_ed_bad_pub = run_verifier(ed_chain_path, pubkey=wrong_pub_pem)
        assert r_ed_bad_pub.returncode != 0, "expected FAIL on wrong Ed25519 public key"
        assert "line 1" in r_ed_bad_pub.stdout and "Ed25519" in r_ed_bad_pub.stdout, (
            f"expected line 1 Ed25519 mismatch, got: {r_ed_bad_pub.stdout}"
        )
        # Also verify cryptographic rejection when ed25519_pub field is stripped.
        ed_nofp_path = os.path.join(td, "ed25519_nofp.jsonl")
        with open(ed_nofp_path, "w", encoding="utf-8") as f:
            for ln in ed_lines:
                obj = json.loads(ln)
                obj.pop("ed25519_pub", None)
                f.write(json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True) + "\n")
        r_ed_bad_sig = run_verifier(ed_nofp_path, pubkey=wrong_pub_pem)
        assert r_ed_bad_sig.returncode != 0, "expected FAIL on wrong Ed25519 pubkey without ed25519_pub"
        assert "line 1" in r_ed_bad_sig.stdout and "Ed25519 signature mismatch" in r_ed_bad_sig.stdout, (
            f"expected line 1 Ed25519 signature mismatch, got: {r_ed_bad_sig.stdout}"
        )
        print(f"PASS [7/8]: Wrong Ed25519 public key caught ({r_ed_bad_pub.stdout.strip()})")

        # 8. Deleted middle entry on Ed25519 chain FAIL.
        ed_del_path = os.path.join(td, "ed25519_deleted.jsonl")
        with open(ed_del_path, "w", encoding="utf-8") as f:
            f.write(ed_lines[0])
            f.write(ed_lines[2])
        r_ed_del = run_verifier(ed_del_path, pubkey=pub_pem)
        assert r_ed_del.returncode != 0, "expected FAIL on deleted middle entry (Ed25519)"
        assert "line 2" in r_ed_del.stdout, f"expected line 2 pinpoint, got: {r_ed_del.stdout}"
        print(f"PASS [8/8]: Ed25519 deleted middle entry caught ({r_ed_del.stdout.strip()})")

    print("ALL 8 RECEIPT VERIFIER SELFTESTS PASSED (4 HMAC-SHA256 + 4 Ed25519)")


if __name__ == "__main__":
    main()
