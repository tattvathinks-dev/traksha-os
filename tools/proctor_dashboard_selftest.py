#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Self-Test for Live Proctor Fleet Monitor
Developed by Tattvashila Labs
Zero external dependencies (Python stdlib only).

Covers:
  1. Missing checkpoint/receipt files -> graceful WAITING state
  2. Valid checkpoints + valid HMAC receipt chain -> Active/Stale/Submitted + VERIFIED
  3. Tampered receipt JSONL -> TAMPER_ALERT with non-empty error detail + HTML banner
  4. Read-only guarantee -> input files unchanged byte-for-byte
"""
import json
import os
import secrets
import sys
import tempfile

TOOLS_DIR = os.path.dirname(os.path.abspath(__file__))
if TOOLS_DIR not in sys.path:
    sys.path.insert(0, TOOLS_DIR)

import exam_server  # noqa: E402
import proctor_dashboard  # noqa: E402


def main() -> None:
    key = secrets.token_hex(32)
    now_ts = 1_700_000_000

    with tempfile.TemporaryDirectory(prefix="tsos_proctor_st_") as td:
        missing_ckpt = os.path.join(td, "missing_ckpt.json")
        missing_rcpt = os.path.join(td, "missing_rcpt.jsonl")

        # 1. Missing files -> graceful WAITING state (no crash).
        st_wait = proctor_dashboard.build_fleet_state(
            checkpoint_path=missing_ckpt,
            receipt_path=missing_rcpt,
            receipt_key=key,
            now_ts=now_ts,
        )
        assert st_wait["waiting"] is True, f"expected waiting=True: {st_wait}"
        assert st_wait["chain"]["status"] == "WAITING", f"expected WAITING chain: {st_wait['chain']}"
        assert st_wait["kpis"] == {"active": 0, "stale": 0, "submitted": 0, "total_candidates": 0}
        html_wait = proctor_dashboard.render_html(st_wait)
        assert "Waiting for exam traffic" in html_wait
        assert "#14C3B8" in html_wait
        assert "Tattvashila Labs" in html_wait
        print("PASS [1/4]: Missing files handled gracefully (WAITING state + Traksha Teal HTML)")

        # 2. Valid checkpoints + valid HMAC-signed receipt chain.
        ckpt_path = os.path.join(td, "checkpoints.json")
        rcpt_path = os.path.join(td, "receipts.jsonl")
        checkpoints = {
            "CAND-ACTIVE": {"ans": "1024", "ts": now_ts - 20},
            "CAND-STALE": {"ans": "1200", "ts": now_ts - 150},
            "CAND-SUBMIT": {"ans": "1234", "ts": now_ts - 120},
        }
        with open(ckpt_path, "w", encoding="utf-8") as cf:
            json.dump(checkpoints, cf)

        exam_server.RECEIPT_LOG_FILE = rcpt_path
        exam_server.RECEIPT_KEY = key
        exam_server.append_receipt(
            {
                "ts": "2026-12-27 12:00:00 UTC",
                "id": "CAND-SUBMIT",
                "ans": "1234",
                "score": "4/4 (100%)",
                "paper": "aaaa1111bbbb2222",
                "sha256": "ab" * 32,
                "denies": "0",
            }
        )

        with open(ckpt_path, "rb") as f:
            ckpt_before = f.read()
        with open(rcpt_path, "rb") as f:
            rcpt_before = f.read()

        st_ok = proctor_dashboard.build_fleet_state(
            checkpoint_path=ckpt_path,
            receipt_path=rcpt_path,
            receipt_key=key,
            now_ts=now_ts,
            stale_secs=90,
        )
        assert st_ok["waiting"] is False
        assert st_ok["kpis"]["active"] == 1, f"expected active=1: {st_ok['kpis']}"
        assert st_ok["kpis"]["stale"] == 1, f"expected stale=1: {st_ok['kpis']}"
        assert st_ok["kpis"]["submitted"] == 1, f"expected submitted=1: {st_ok['kpis']}"
        assert st_ok["kpis"]["total_candidates"] == 3
        assert st_ok["chain"]["status"] == "VERIFIED", f"expected VERIFIED: {st_ok['chain']}"
        assert st_ok["chain"]["verified_count"] == 1
        assert st_ok["hmac_enabled"] is True

        by_id = {c["id"]: c for c in st_ok["candidates"]}
        assert by_id["CAND-ACTIVE"]["answered"] == 3 and by_id["CAND-ACTIVE"]["status"] == "ACTIVE"
        assert by_id["CAND-STALE"]["answered"] == 2 and by_id["CAND-STALE"]["status"] == "STALE"
        assert by_id["CAND-SUBMIT"]["status"] == "SUBMITTED" and by_id["CAND-SUBMIT"]["receipt_seq"] == 1

        html_ok = proctor_dashboard.render_html(st_ok)
        assert "VERIFIED" in html_ok and "TAMPER ALERT" not in html_ok
        print("PASS [2/4]: Active=1, Stale=1, Submitted=1, chain=VERIFIED")

        # 3. Read-only guarantee (files untouched byte-for-byte).
        with open(ckpt_path, "rb") as f:
            ckpt_after = f.read()
        with open(rcpt_path, "rb") as f:
            rcpt_after = f.read()
        assert ckpt_before == ckpt_after and rcpt_before == rcpt_after
        print("PASS [3/4]: Input files strictly read-only (unchanged byte-for-byte)")

        # 4. Tampered receipt JSONL -> TAMPER_ALERT + non-empty error detail.
        bad_rcpt_path = os.path.join(td, "tampered_receipts.jsonl")
        raw = rcpt_before.decode("utf-8")
        assert '"ans":"1234"' in raw
        with open(bad_rcpt_path, "w", encoding="utf-8") as bf:
            bf.write(raw.replace('"ans":"1234"', '"ans":"1231"', 1))

        st_bad = proctor_dashboard.build_fleet_state(
            checkpoint_path=ckpt_path,
            receipt_path=bad_rcpt_path,
            receipt_key=key,
            now_ts=now_ts,
            stale_secs=90,
        )
        assert st_bad["chain"]["status"] == "TAMPER_ALERT", f"expected TAMPER_ALERT: {st_bad['chain']}"
        assert st_bad["chain"]["detail"] and "line 1" in st_bad["chain"]["detail"], (
            f"expected non-empty line 1 error detail: {st_bad['chain']}"
        )
        html_bad = proctor_dashboard.render_html(st_bad)
        assert "TAMPER ALERT" in html_bad
        print(f"PASS [4/4]: Tampered chain detected ({st_bad['chain']['detail']})")

    print("ALL 4 PROCTOR DASHBOARD SELFTESTS PASSED")


if __name__ == "__main__":
    main()
