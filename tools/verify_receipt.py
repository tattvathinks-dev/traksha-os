#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Offline Hash-Chained Audit Receipt Verifier
Developed by Tattvashila Labs
Zero external dependencies (Python stdlib only).

Verifies SHA-256 hash-chain continuity (seq, prev_hash -> entry_hash) and
optional HMAC-SHA256 signatures (--key) across a JSONL audit receipt log.
"""
import argparse
import hashlib
import hmac
import json
import os
import sys

GENESIS_RECEIPT_HASH = "0" * 64
REQUIRED_FIELDS = (
    "seq",
    "ts",
    "id",
    "ans",
    "score",
    "paper",
    "sha256",
    "denies",
    "prev_hash",
    "entry_hash",
    "hmac",
)


def canonical_receipt_json(payload: dict) -> bytes:
    return json.dumps(payload, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode("utf-8")


def verify_log(log_path: str, key: str = None) -> tuple[bool, int, str]:
    if not os.path.isfile(log_path):
        return False, 0, f"FAIL: receipt log not found: {log_path}"

    expected_prev = GENESIS_RECEIPT_HASH
    expected_seq = 1
    count = 0
    last_hash = GENESIS_RECEIPT_HASH

    with open(log_path, "r", encoding="utf-8") as f:
        for lineno, raw_line in enumerate(f, 1):
            stripped = raw_line.strip()
            if not stripped:
                continue
            try:
                entry = json.loads(stripped)
            except json.JSONDecodeError as exc:
                return False, count, f"FAIL line {lineno}: invalid JSON ({exc})"

            if not isinstance(entry, dict):
                return False, count, f"FAIL line {lineno}: receipt entry must be a JSON object"

            missing = [k for k in REQUIRED_FIELDS if k not in entry]
            if missing:
                return False, count, f"FAIL line {lineno}: missing field(s): {', '.join(missing)}"

            seq = entry["seq"]
            if not isinstance(seq, int) or isinstance(seq, bool) or seq != expected_seq:
                return False, count, f"FAIL line {lineno}: seq mismatch (got={seq!r}, expected={expected_seq})"

            prev_hash = entry["prev_hash"]
            if prev_hash != expected_prev:
                return (
                    False,
                    count,
                    f"FAIL line {lineno} (id={entry.get('id')}): prev_hash chain break "
                    f"(got={prev_hash}, expected={expected_prev})",
                )

            payload = {k: v for k, v in entry.items() if k not in ("entry_hash", "hmac")}
            canon = canonical_receipt_json(payload)
            calc_hash = hashlib.sha256(canon).hexdigest()
            got_hash = str(entry["entry_hash"])
            if not hmac.compare_digest(got_hash, calc_hash):
                return (
                    False,
                    count,
                    f"FAIL line {lineno} (id={entry.get('id')}): entry_hash mismatch "
                    f"(got={got_hash}, expected={calc_hash})",
                )

            if key is not None:
                calc_hmac = hmac.new(key.encode("utf-8"), canon, hashlib.sha256).hexdigest()
                got_hmac = str(entry["hmac"])
                if not hmac.compare_digest(got_hmac, calc_hmac):
                    return (
                        False,
                        count,
                        f"FAIL line {lineno} (id={entry.get('id')}): HMAC-SHA256 signature mismatch",
                    )

            expected_prev = calc_hash
            expected_seq += 1
            last_hash = calc_hash
            count += 1

    if count == 0:
        return False, 0, "FAIL: empty receipt log"

    if key is not None:
        return (
            True,
            count,
            f"PASS: {count}/{count} receipt(s) verified (hash-chain + HMAC-SHA256 OK, head={last_hash[:16]})",
        )
    return (
        True,
        count,
        f"PASS: {count}/{count} receipt(s) verified (hash-chain OK, head={last_hash[:16]}; pass --key to verify HMAC)",
    )


def main() -> None:
    ap = argparse.ArgumentParser(
        description="Traksha OS (TSOS) — Offline Hash-Chained Audit Receipt Verifier"
    )
    ap.add_argument(
        "log_file",
        nargs="?",
        default=os.environ.get("TSOS_RECEIPT_LOG", "/tmp/tsos_receipts.jsonl"),
        help="Path to audit receipt JSONL log (default: $TSOS_RECEIPT_LOG or /tmp/tsos_receipts.jsonl)",
    )
    ap.add_argument(
        "--key",
        default=None,
        help="Optional HMAC-SHA256 receipt signing key (TSOS_RECEIPT_KEY)",
    )
    args = ap.parse_args()
    ok, _count, message = verify_log(args.log_file, key=args.key)
    print(message)
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
