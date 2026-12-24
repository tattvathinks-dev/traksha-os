#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Offline Exam Vault Audit Log Verifier
Developed by Tattvashila Labs
Verifies HMAC-SHA256 signature on every line of exam_submissions.jsonl.
"""
import argparse
import hashlib
import hmac
import json
import sys


def expected_sig(rec: dict, secret: str) -> str:
    msg = (
        f"{rec.get('ts','')}|{rec.get('id','')}|{rec.get('ans','')}|"
        f"{rec.get('paper','')}|{rec.get('sha256','')}|{rec.get('denies','0')}"
    )
    return hmac.new(secret.encode("utf-8"), msg.encode("utf-8"), hashlib.sha256).hexdigest()[:16]


def main():
    ap = argparse.ArgumentParser(description="Verify Traksha OS exam_submissions.jsonl HMAC-SHA256 signatures")
    ap.add_argument("log_file", help="Path to exam_submissions.jsonl")
    ap.add_argument("--secret", default="tsos-proctor-default-secret", help="HMAC-SHA256 signing secret")
    args = ap.parse_args()

    total = 0
    bad = 0
    with open(args.log_file, "r", encoding="utf-8") as f:
        for lineno, line in enumerate(f, 1):
            raw = line.strip()
            if not raw:
                continue
            total += 1
            rec = json.loads(raw)
            exp = expected_sig(rec, args.secret)
            got = rec.get("sig", "")
            if not hmac.compare_digest(str(got), exp):
                print(f"TAMPERED line {lineno} (id={rec.get('id')}): got={got} expected={exp}")
                bad += 1

    if total == 0:
        print("FAIL: empty audit log")
        sys.exit(1)
    if bad > 0:
        print(f"FAIL: {bad}/{total} record(s) failed HMAC-SHA256 verification")
        sys.exit(1)
    print(f"PASS: {total}/{total} audit log record(s) verified (HMAC-SHA256 OK)")


if __name__ == "__main__":
    main()
