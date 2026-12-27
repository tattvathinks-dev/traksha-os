#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Self-Test for Live Proctor Fleet Monitor
Developed by Tattvashila Labs
Zero external dependencies (Python stdlib only).

Covers:
  1. Missing checkpoint/receipt files -> graceful WAITING state
  2. Valid checkpoints + valid HMAC receipt chain -> Active/Stale/Submitted + VERIFIED
  3. Read-only guarantee -> input files unchanged byte-for-byte
  4. Tampered HMAC receipt JSONL -> TAMPER_ALERT with non-empty error detail + HTML banner
  5. Spatial Row×Seat Lab Map grid renders seat labels, --cols layout, and glyph+color badges
  6. Status filter pills (All, Active, Stale, Submitted) + query-preserving filter handling
  7. --pubkey verifies Ed25519-signed receipt log (Ed25519 Verified + 16-hex fingerprint)
  8. Tampered Ed25519 receipt log / wrong pubkey -> TAMPER_ALERT + ✖ Tamper glyph + XSS escaping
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
import tsos_ed25519  # noqa: E402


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
        print("PASS [1/8]: Missing files handled gracefully (WAITING state + Traksha Teal HTML)")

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
        print("PASS [2/8]: Active=1, Stale=1, Submitted=1, chain=VERIFIED")

        # 3. Read-only guarantee (files untouched byte-for-byte).
        with open(ckpt_path, "rb") as f:
            ckpt_after = f.read()
        with open(rcpt_path, "rb") as f:
            rcpt_after = f.read()
        assert ckpt_before == ckpt_after and rcpt_before == rcpt_after
        print("PASS [3/8]: Input files strictly read-only (unchanged byte-for-byte)")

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
        print(f"PASS [4/8]: Tampered chain detected ({st_bad['chain']['detail']})")

        # 5. Spatial Row×Seat Lab Map grid renders seat labels, --cols, and status glyphs.
        st_grid = proctor_dashboard.build_fleet_state(
            checkpoint_path=ckpt_path,
            receipt_path=rcpt_path,
            receipt_key=key,
            now_ts=now_ts,
            stale_secs=90,
            cols=2,
        )
        html_grid = proctor_dashboard.render_html(st_grid)
        assert "Spatial Row × Seat Lab Map" in html_grid
        assert "repeat(2, minmax(132px, 1fr))" in html_grid
        assert ">A1<" in html_grid and ">A2<" in html_grid and ">B1<" in html_grid
        assert "● Active" in html_grid
        assert "⚠ Stale" in html_grid
        assert "✓ Submitted" in html_grid
        assert "HMAC Verified" in html_grid
        print("PASS [5/8]: Spatial Row×Seat map renders A1/A2/B1 with 2-col layout + glyph badges")

        # 6. Status filter pills (All, Active, Stale, Submitted) + query-preserving filter mode.
        assert "data-filter-btn='all'" in html_grid and "All (3)" in html_grid
        assert "data-filter-btn='active'" in html_grid and "Active (1)" in html_grid
        assert "data-filter-btn='stale'" in html_grid and "Stale (1)" in html_grid
        assert "data-filter-btn='submitted'" in html_grid and "Submitted (1)" in html_grid
        html_filtered = proctor_dashboard.render_html(st_grid, active_filter="stale")
        assert "class='filter-pill active' href='/?filter=stale'" in html_filtered
        assert "class='seat-tile seat-active is-hidden'" in html_filtered
        assert "class='seat-tile seat-stale'" in html_filtered
        print("PASS [6/8]: Status filter pills render and apply filter state cleanly")

        # 7. Ed25519 --pubkey verifies signed receipt log and shows 16-hex fingerprint.
        seed, pub = tsos_ed25519.generate_keypair()
        wrong_seed, wrong_pub = tsos_ed25519.generate_keypair()
        while wrong_pub == pub:
            wrong_seed, wrong_pub = tsos_ed25519.generate_keypair()
        pub_fp = tsos_ed25519.pubkey_fingerprint(pub)

        ed_priv_pem = os.path.join(td, "ed_priv.pem")
        ed_pub_pem = os.path.join(td, "ed_pub.pem")
        ed_wrong_pub_pem = os.path.join(td, "ed_wrong_pub.pem")
        with open(ed_priv_pem, "w", encoding="utf-8") as f:
            f.write(tsos_ed25519.seed_to_pem(seed))
        with open(ed_pub_pem, "w", encoding="utf-8") as f:
            f.write(tsos_ed25519.pubkey_to_pem(pub))
        with open(ed_wrong_pub_pem, "w", encoding="utf-8") as f:
            f.write(tsos_ed25519.pubkey_to_pem(wrong_pub))

        ed_rcpt_path = os.path.join(td, "ed_receipts.jsonl")
        exam_server.RECEIPT_LOG_FILE = ed_rcpt_path
        exam_server.RECEIPT_KEY = None
        exam_server.RECEIPT_ED25519_PRIV_SEED = seed
        exam_server.RECEIPT_ED25519_PUB_BYTES = pub
        try:
            exam_server.append_receipt(
                {
                    "ts": "2026-12-27 12:05:00 UTC",
                    "id": "CAND-SUBMIT",
                    "ans": "1234",
                    "score": "4/4 (100%)",
                    "paper": "aaaa1111bbbb2222",
                    "sha256": "cd" * 32,
                    "denies": "0",
                }
            )
        finally:
            exam_server.RECEIPT_ED25519_PRIV_SEED = None
            exam_server.RECEIPT_ED25519_PUB_BYTES = None

        st_ed = proctor_dashboard.build_fleet_state(
            checkpoint_path=ckpt_path,
            receipt_path=ed_rcpt_path,
            pubkey_path=ed_pub_pem,
            now_ts=now_ts,
            stale_secs=90,
            cols=4,
        )
        assert st_ed["chain"]["status"] == "VERIFIED", f"expected VERIFIED: {st_ed['chain']}"
        assert st_ed["ed25519_verified"] is True
        assert st_ed["ed25519_pubkey_fp"] == pub_fp
        html_ed = proctor_dashboard.render_html(st_ed)
        assert "Ed25519 Verified" in html_ed
        assert pub_fp in html_ed
        assert seed.hex() not in html_ed
        print(f"PASS [7/8]: Ed25519 pubkey verified (Ed25519 Verified, fp={pub_fp})")

        # 8. Tampered Ed25519 receipt log + wrong pubkey -> TAMPER_ALERT + ✖ Tamper glyph + XSS escape.
        ed_bad_path = os.path.join(td, "ed_tampered.jsonl")
        with open(ed_rcpt_path, "r", encoding="utf-8") as f:
            ed_raw = f.read()
        with open(ed_bad_path, "w", encoding="utf-8") as f:
            f.write(ed_raw.replace('"ans":"1234"', '"ans":"1231"', 1))

        st_ed_bad = proctor_dashboard.build_fleet_state(
            checkpoint_path=ckpt_path,
            receipt_path=ed_bad_path,
            pubkey_path=ed_pub_pem,
            now_ts=now_ts,
            stale_secs=90,
        )
        assert st_ed_bad["chain"]["status"] == "TAMPER_ALERT"
        assert st_ed_bad["chain"]["badge"] == "TAMPER_ALERT"
        html_ed_bad = proctor_dashboard.render_html(st_ed_bad)
        assert "TAMPER_ALERT" in html_ed_bad and "✖ Tamper" in html_ed_bad

        st_ed_wrong_pub = proctor_dashboard.build_fleet_state(
            checkpoint_path=ckpt_path,
            receipt_path=ed_rcpt_path,
            pubkey_path=ed_wrong_pub_pem,
            now_ts=now_ts,
            stale_secs=90,
        )
        assert st_ed_wrong_pub["chain"]["status"] == "TAMPER_ALERT"

        xss_ckpt_path = os.path.join(td, "xss_ckpt.json")
        with open(xss_ckpt_path, "w", encoding="utf-8") as xf:
            json.dump({"<script>alert(1)</script>": {"ans": "1", "ts": now_ts - 5}}, xf)
        st_xss = proctor_dashboard.build_fleet_state(
            checkpoint_path=xss_ckpt_path,
            receipt_path=missing_rcpt,
            now_ts=now_ts,
        )
        html_xss = proctor_dashboard.render_html(st_xss)
        assert "<script>alert(1)</script>" not in html_xss
        assert "&lt;script&gt;alert(1)&lt;/script&gt;" in html_xss
        print("PASS [8/8]: Ed25519 tamper/wrong-pubkey flagged TAMPER_ALERT + ✖ Tamper + XSS escaped")

    print("ALL 8 PROCTOR DASHBOARD SELFTESTS PASSED")


if __name__ == "__main__":
    main()
