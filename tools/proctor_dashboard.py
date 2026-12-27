#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Live Proctor Fleet Monitor (Read-Only, v34.15.0)
Developed by Tattvashila Labs
Zero external dependencies (Python stdlib only).

Reads TSOS_CHECKPOINT_FILE and TSOS_RECEIPT_LOG strictly read-only, verifies
receipt hash-chain continuity (plus optional HMAC-SHA256 via TSOS_RECEIPT_KEY
and/or offline Ed25519 public-key verification via --pubkey), and serves an
auto-refreshing Spatial Row×Seat HTML dashboard plus GET /api/status on localhost.
"""
import argparse
import html
import json
import os
import re
import sys
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import parse_qs, urlparse

TOOLS_DIR = os.path.dirname(os.path.abspath(__file__))
if TOOLS_DIR not in sys.path:
    sys.path.insert(0, TOOLS_DIR)

import tsos_ed25519  # noqa: E402
import verify_receipt  # noqa: E402

ATTRIBUTION = "Traksha OS (TSOS) — Developed by Tattvashila Labs"
DEFAULT_HOST = "127.0.0.1"
DEFAULT_PORT = 8095
DEFAULT_STALE_SECS = 90
DEFAULT_COLS = 8
DEFAULT_CHECKPOINT_FILE = os.environ.get("TSOS_CHECKPOINT_FILE", "/tmp/tsos_checkpoints.json")
DEFAULT_RECEIPT_LOG = os.environ.get("TSOS_RECEIPT_LOG", "/tmp/tsos_receipts.jsonl")
DEFAULT_RECEIPT_KEY = os.environ.get("TSOS_RECEIPT_KEY") or None
DEFAULT_RECEIPT_PUBKEY = os.environ.get("TSOS_RECEIPT_PUBKEY") or None

STATUS_ORDER = {"STALE": 0, "ACTIVE": 1, "SUBMITTED": 2}
VALID_FILTERS = ("all", "active", "stale", "submitted")

_STATUS_GLYPH = {
    "ACTIVE": "● Active",
    "STALE": "⚠ Stale",
    "SUBMITTED": "✓ Submitted",
    "TAMPER": "✖ Tamper",
}

_TAMPER_ID_RE = re.compile(r"\(id=([^)]+)\)")

_DASHBOARD_CSS = """
  :root {
    --bg: #0b1322;
    --bg-accent: #10243d;
    --card: #152236;
    --card-elev: #1a2a42;
    --border: #2a3e5c;
    --text: #e6eef8;
    --muted: #93a7c2;
    --teal: #14C3B8;
    --teal-soft: rgba(20, 195, 184, 0.14);
    --amber: #fbbf24;
    --emerald: #34d399;
    --danger: #f87171;
  }
  * { box-sizing: border-box; }
  body {
    font-family: system-ui, -apple-system, sans-serif;
    background: radial-gradient(circle at 12% 0%, rgba(20, 195, 184, 0.16), transparent 42%),
                linear-gradient(180deg, var(--bg-accent) 0%, var(--bg) 320px);
    color: var(--text);
    margin: 0;
    padding: 24px 28px;
    min-height: 100vh;
  }
  .hdr {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 16px;
    border-bottom: 1px solid var(--border);
    padding-bottom: 14px;
    margin-bottom: 18px;
  }
  .brand { display: flex; align-items: center; gap: 10px; }
  .dot {
    width: 11px;
    height: 11px;
    border-radius: 50%;
    background: var(--teal);
    box-shadow: 0 0 12px rgba(20, 195, 184, 0.75);
  }
  h1 { font-size: 20px; margin: 0; letter-spacing: 0.2px; }
  h2 { font-size: 14px; margin: 0; text-transform: uppercase; letter-spacing: 0.7px; color: var(--teal); }
  .sub { color: var(--muted); font-size: 12px; margin-top: 4px; }
  .hdr-actions { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .pill {
    background: var(--card);
    border: 1px solid var(--border);
    color: var(--teal);
    padding: 6px 12px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
    text-decoration: none;
  }
  .pill-verify-ed { background: #042f2e; border-color: var(--teal); color: #5eead4; }
  .pill-verify-hmac { background: #0b2c3d; border-color: #38bdf8; color: #7dd3fc; }
  .pill-verify-tamper { background: #450a0a; border-color: #ef4444; color: #fecaca; }
  .pill-verify-wait { background: var(--card); border-color: var(--border); color: var(--muted); }
  .banner {
    padding: 12px 16px;
    border-radius: 8px;
    margin-bottom: 16px;
    font-size: 13px;
  }
  .banner-danger { background: #450a0a; border: 1px solid #ef4444; color: #fecaca; }
  .banner-warn { background: #451a03; border: 1px solid #f59e0b; color: #fde68a; }
  .kpis {
    display: grid;
    grid-template-columns: repeat(4, minmax(160px, 1fr));
    gap: 14px;
    margin-bottom: 18px;
  }
  .kpi {
    background: var(--card);
    border: 1px solid var(--border);
    border-top: 2px solid var(--border);
    border-radius: 10px;
    padding: 14px 16px;
  }
  .kpi-teal { border-top-color: var(--teal); }
  .kpi-amber { border-top-color: var(--amber); }
  .kpi-emerald { border-top-color: var(--emerald); }
  .kpi-label { color: var(--muted); font-size: 11px; text-transform: uppercase; letter-spacing: 0.6px; }
  .kpi-val { font-size: 28px; font-weight: 700; margin-top: 6px; }
  .kpi-sub { font-size: 12px; font-weight: 600; margin-top: 4px; }
  .teal { color: var(--teal); }
  .amber { color: var(--amber); }
  .emerald { color: var(--emerald); }
  .danger { color: var(--danger); }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    margin-bottom: 14px;
  }
  .filters { display: flex; flex-wrap: wrap; gap: 8px; }
  .filter-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 13px;
    border-radius: 999px;
    background: var(--card);
    border: 1px solid var(--border);
    color: var(--text);
    text-decoration: none;
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
    transition: border-color 0.12s ease, background 0.12s ease;
  }
  .filter-pill:hover { border-color: var(--teal); }
  .filter-pill.active {
    background: var(--teal-soft);
    border-color: var(--teal);
    color: #5eead4;
  }
  .legend { display: flex; flex-wrap: wrap; gap: 12px; font-size: 11px; color: var(--muted); }
  .legend span { display: inline-flex; align-items: center; gap: 4px; font-weight: 600; }
  .panel {
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 12px;
    padding: 16px;
    margin-bottom: 18px;
  }
  .panel-hdr {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    margin-bottom: 12px;
  }
  .panel-meta { font-size: 12px; color: var(--muted); }
  .seat-grid {
    display: grid;
    gap: 10px;
  }
  .seat-tile {
    background: var(--card-elev);
    border: 1px solid var(--border);
    border-left: 4px solid var(--border);
    border-radius: 9px;
    padding: 10px 11px;
    min-height: 76px;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 5px;
  }
  .seat-active { border-left-color: var(--teal); background: linear-gradient(135deg, rgba(20, 195, 184, 0.14), var(--card-elev) 62%); }
  .seat-stale { border-left-color: var(--amber); background: linear-gradient(135deg, rgba(251, 191, 36, 0.14), var(--card-elev) 62%); }
  .seat-submitted { border-left-color: var(--emerald); background: linear-gradient(135deg, rgba(52, 211, 153, 0.14), var(--card-elev) 62%); }
  .seat-tamper { border-left-color: var(--danger); border-color: #ef4444; background: linear-gradient(135deg, rgba(239, 68, 68, 0.24), #2c1218 65%); }
  .seat-top { display: flex; justify-content: space-between; align-items: center; gap: 6px; }
  .seat-label {
    font-family: ui-monospace, SFMono-Regular, monospace;
    font-size: 11px;
    font-weight: 700;
    color: var(--muted);
    background: rgba(11, 19, 34, 0.55);
    padding: 1px 6px;
    border-radius: 4px;
  }
  .seat-id { font-size: 12px; font-weight: 700; color: var(--text); word-break: break-all; }
  .seat-meta { font-size: 11px; color: var(--muted); }
  .seat-empty {
    text-align: center;
    color: var(--muted);
    padding: 20px 12px;
    border: 1px dashed var(--border);
    border-radius: 8px;
    font-size: 13px;
  }
  .table-wrap {
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 12px;
    overflow: hidden;
  }
  table { width: 100%; border-collapse: collapse; }
  th, td { padding: 11px 14px; border-bottom: 1px solid var(--border); text-align: left; font-size: 13px; }
  th { background: #0d1829; color: var(--teal); font-weight: 600; }
  tr:last-child td { border-bottom: none; }
  .badge {
    display: inline-block;
    padding: 3px 9px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.25px;
    white-space: nowrap;
  }
  .badge-active { background: #042f2e; color: #5eead4; border: 1px solid #14C3B8; }
  .badge-stale { background: #451a03; color: #fbbf24; border: 1px solid #f59e0b; }
  .badge-submitted { background: #064e3b; color: #6ee7b7; border: 1px solid #10b981; }
  .badge-tamper { background: #450a0a; color: #fecaca; border: 1px solid #ef4444; }
  .is-hidden { display: none !important; }
  code { color: #5eead4; font-family: ui-monospace, SFMono-Regular, monospace; font-size: 12px; }
  .empty { text-align: center; color: var(--muted); padding: 28px 14px; }
  .foot { margin-top: 14px; color: var(--muted); font-size: 12px; display: flex; flex-wrap: wrap; gap: 10px; justify-content: space-between; }
  @media (max-width: 780px) {
    .kpis { grid-template-columns: repeat(2, minmax(140px, 1fr)); }
    .seat-grid { grid-template-columns: repeat(2, minmax(130px, 1fr)) !important; }
  }
"""

_DASHBOARD_JS = """
(function() {
  var pills = document.querySelectorAll('[data-filter-btn]');
  var items = document.querySelectorAll('[data-status]');
  function applyFilter(f, pushUrl) {
    var target = (f || 'all').toLowerCase();
    for (var i = 0; i < pills.length; i++) {
      var pf = pills[i].getAttribute('data-filter-btn');
      if (pf === target) {
        pills[i].classList.add('active');
      } else {
        pills[i].classList.remove('active');
      }
    }
    for (var j = 0; j < items.length; j++) {
      var st = (items[j].getAttribute('data-status') || '').toLowerCase();
      if (target === 'all' || st === target) {
        items[j].classList.remove('is-hidden');
      } else {
        items[j].classList.add('is-hidden');
      }
    }
    if (pushUrl && window.history && window.history.replaceState) {
      var url = new URL(window.location.href);
      if (target === 'all') {
        url.searchParams.delete('filter');
      } else {
        url.searchParams.set('filter', target);
      }
      window.history.replaceState(null, '', url.toString());
    }
  }
  for (var k = 0; k < pills.length; k++) {
    pills[k].addEventListener('click', function(ev) {
      ev.preventDefault();
      applyFilter(this.getAttribute('data-filter-btn'), true);
    });
  }
})();
"""


def count_answered(ans_raw: str) -> int:
    s = str(ans_raw or "").strip()
    return sum(1 for ch in s if ch not in ("0", " "))


def format_age(age_secs) -> str:
    if age_secs is None:
        return "—"
    sec = max(0, int(age_secs))
    if sec < 60:
        return f"{sec}s"
    mins, rem = divmod(sec, 60)
    if mins < 60:
        return f"{mins}m {rem:02d}s"
    hrs, mrem = divmod(mins, 60)
    return f"{hrs}h {mrem:02d}m"


def seat_label_for_index(idx: int, cols: int) -> str:
    c = max(1, int(cols))
    row_idx, col_idx = divmod(max(0, int(idx)), c)
    if row_idx < 26:
        row_name = chr(ord("A") + row_idx)
    else:
        row_name = f"R{row_idx + 1}"
    return f"{row_name}{col_idx + 1}"


def _normalize_filter(raw_filter: str) -> str:
    f = str(raw_filter or "all").strip().lower()
    return f if f in VALID_FILTERS else "all"


def _read_checkpoints_ro(path: str) -> tuple[bool, dict, str]:
    if not os.path.isfile(path):
        return False, {}, ""
    try:
        with open(path, "r", encoding="utf-8") as cf:
            data = json.load(cf)
        if not isinstance(data, dict):
            return True, {}, "Checkpoint file root must be a JSON object"
        return True, data, ""
    except Exception as exc:
        return True, {}, f"Failed to read checkpoint file: {exc}"


def _read_pubkey_fingerprint_ro(pubkey_path: str) -> str:
    if not pubkey_path:
        return ""
    try:
        pub_bytes = tsos_ed25519.load_public_key_file(pubkey_path)
        return tsos_ed25519.pubkey_fingerprint(pub_bytes)
    except Exception:
        return ""


def _read_receipts_ro(
    path: str,
    receipt_key: str = None,
    pubkey_path: str = None,
) -> tuple[bool, str, str, int, str, dict, str]:
    """Return (exists, chain_status, chain_detail, verified_count, head_hash, latest_by_id, pubkey_fp)."""
    pubkey_fp = _read_pubkey_fingerprint_ro(pubkey_path) if pubkey_path else ""
    if not os.path.isfile(path):
        return False, "WAITING", "No receipt log yet — waiting for exam traffic.", 0, "", {}, pubkey_fp

    raw_lines = []
    try:
        with open(path, "r", encoding="utf-8") as rf:
            raw_lines = [ln.strip() for ln in rf if ln.strip()]
    except Exception as exc:
        return True, "TAMPER_ALERT", f"Failed to read receipt log: {exc}", 0, "", {}, pubkey_fp

    if not raw_lines:
        return True, "WAITING", "Receipt log is empty — waiting for submissions.", 0, "", {}, pubkey_fp

    ok, verified_count, msg = verify_receipt.verify_log(path, key=receipt_key, pubkey_path=pubkey_path)
    latest_by_id = {}
    head_hash = ""
    for line in raw_lines:
        try:
            rec = json.loads(line)
        except json.JSONDecodeError:
            continue
        if isinstance(rec, dict):
            cid = str(rec.get("id", "UNKNOWN"))
            latest_by_id[cid] = rec
            if rec.get("entry_hash"):
                head_hash = str(rec["entry_hash"])
            if not pubkey_fp and rec.get("ed25519_pub"):
                pubkey_fp = str(rec["ed25519_pub"])

    chain_status = "VERIFIED" if ok else "TAMPER_ALERT"
    return True, chain_status, msg, verified_count, head_hash, latest_by_id, pubkey_fp


def build_fleet_state(
    checkpoint_path: str = DEFAULT_CHECKPOINT_FILE,
    receipt_path: str = DEFAULT_RECEIPT_LOG,
    receipt_key: str = None,
    pubkey_path: str = None,
    now_ts: float = None,
    stale_secs: int = DEFAULT_STALE_SECS,
    cols: int = DEFAULT_COLS,
) -> dict:
    now = float(time.time()) if now_ts is None else float(now_ts)
    seat_cols = max(1, int(cols))
    ckpt_exists, checkpoints, ckpt_error = _read_checkpoints_ro(checkpoint_path)
    rcpt_exists, chain_status, chain_detail, verified_count, head_hash, latest_receipts, pubkey_fp = (
        _read_receipts_ro(receipt_path, receipt_key=receipt_key, pubkey_path=pubkey_path)
    )

    ed25519_verified = (chain_status == "VERIFIED") and (pubkey_path is not None)
    hmac_verified = (chain_status == "VERIFIED") and (receipt_key is not None)
    if chain_status == "TAMPER_ALERT":
        integrity_badge = "TAMPER_ALERT"
    elif chain_status == "WAITING":
        integrity_badge = "WAITING"
    elif ed25519_verified:
        integrity_badge = "Ed25519 Verified"
    elif hmac_verified:
        integrity_badge = "HMAC Verified"
    else:
        integrity_badge = "Chain Verified"

    tampered_id = None
    if chain_status == "TAMPER_ALERT":
        m = _TAMPER_ID_RE.search(chain_detail)
        if m:
            tampered_id = m.group(1)

    candidate_ids = sorted(set(checkpoints.keys()) | set(latest_receipts.keys()))
    candidates = []
    active_cnt = 0
    stale_cnt = 0
    submitted_cnt = 0
    tamper_cnt = 0

    for idx, cid in enumerate(candidate_ids):
        ckpt = checkpoints.get(cid) if isinstance(checkpoints.get(cid), dict) else None
        rcpt = latest_receipts.get(cid)
        submitted = rcpt is not None

        ckpt_ts = None
        ckpt_ans = ""
        if ckpt is not None:
            raw_ts = ckpt.get("ts")
            if isinstance(raw_ts, (int, float)) and not isinstance(raw_ts, bool):
                ckpt_ts = float(raw_ts)
            ckpt_ans = str(ckpt.get("ans", ""))

        age_secs = max(0, int(now - ckpt_ts)) if ckpt_ts is not None else None
        ans_src = str(rcpt.get("ans", "")) if (submitted and not ckpt_ans) else ckpt_ans
        answered = count_answered(ans_src)
        total_slots = len(ans_src.strip())

        if submitted:
            status = "SUBMITTED"
            submitted_cnt += 1
        elif age_secs is not None and age_secs > stale_secs:
            status = "STALE"
            stale_cnt += 1
        else:
            status = "ACTIVE"
            active_cnt += 1

        denies_str = str(rcpt.get("denies", "0")) if rcpt is not None else None
        try:
            denies_int = int(denies_str) if denies_str is not None else 0
        except ValueError:
            denies_int = 1
        receipt_tampered = (
            submitted
            and chain_status == "TAMPER_ALERT"
            and (tampered_id is None or cid == tampered_id)
        )
        tamper = (denies_int > 0) or receipt_tampered
        if tamper:
            tamper_cnt += 1

        candidates.append(
            {
                "id": cid,
                "seat": seat_label_for_index(idx, seat_cols),
                "answered": answered,
                "total_slots": total_slots,
                "status": status,
                "tamper": tamper,
                "last_checkpoint_ts": int(ckpt_ts) if ckpt_ts is not None else None,
                "last_checkpoint_age_secs": age_secs,
                "receipt_seq": rcpt.get("seq") if rcpt is not None else None,
                "receipt_hash": str(rcpt.get("entry_hash", ""))[:16] if rcpt is not None else None,
                "receipt_score": str(rcpt.get("score", "")) if rcpt is not None else None,
                "receipt_denies": denies_str,
            }
        )

    candidates.sort(key=lambda c: (STATUS_ORDER.get(c["status"], 9), c["id"]))
    waiting = (not candidates) and (chain_status == "WAITING")

    return {
        "attribution": ATTRIBUTION,
        "generated_at": int(now),
        "stale_threshold_secs": int(stale_secs),
        "seat_cols": seat_cols,
        "read_only": True,
        "hmac_enabled": receipt_key is not None,
        "ed25519_enabled": pubkey_path is not None,
        "ed25519_verified": ed25519_verified,
        "ed25519_pubkey_fp": pubkey_fp,
        "waiting": waiting,
        "sources": {
            "checkpoint_file": checkpoint_path,
            "checkpoint_exists": ckpt_exists,
            "checkpoint_error": ckpt_error,
            "receipt_log": receipt_path,
            "receipt_exists": rcpt_exists,
        },
        "chain": {
            "status": chain_status,
            "badge": integrity_badge,
            "detail": chain_detail,
            "verified_count": verified_count,
            "head_hash": head_hash[:16] if head_hash else "",
        },
        "kpis": {
            "active": active_cnt,
            "stale": stale_cnt,
            "submitted": submitted_cnt,
            "total_candidates": len(candidates),
        },
        "tamper_count": tamper_cnt,
        "candidates": candidates,
    }


def _candidate_badge(c: dict) -> tuple[str, str, str]:
    """Return (css_badge_cls, css_seat_cls, glyph_label)."""
    if c.get("tamper"):
        return ("badge-tamper", "seat-tamper", _STATUS_GLYPH["TAMPER"])
    st = c.get("status", "ACTIVE")
    if st == "ACTIVE":
        return ("badge-active", "seat-active", _STATUS_GLYPH["ACTIVE"])
    if st == "STALE":
        return ("badge-stale", "seat-stale", _STATUS_GLYPH["STALE"])
    return ("badge-submitted", "seat-submitted", _STATUS_GLYPH["SUBMITTED"])


def render_html(state: dict, cols: int = None, active_filter: str = "all") -> str:
    kpis = state["kpis"]
    chain = state["chain"]
    chain_status = chain["status"]
    chain_badge = chain.get("badge") or chain_status
    stale_secs = state["stale_threshold_secs"]
    seat_cols = max(1, int(cols if cols is not None else state.get("seat_cols", DEFAULT_COLS)))
    flt = _normalize_filter(active_filter)

    if chain_status == "VERIFIED":
        chain_color = "#14C3B8"
        chain_bg = "#042f2e"
    elif chain_status == "TAMPER_ALERT":
        chain_color = "#f87171"
        chain_bg = "#450a0a"
    else:
        chain_color = "#94a3b8"
        chain_bg = "#152236"

    ed_fp = state.get("ed25519_pubkey_fp") or ""
    if chain_status == "TAMPER_ALERT":
        verify_pill_cls = "pill-verify-tamper"
        verify_pill_txt = f"{_STATUS_GLYPH['TAMPER']} TAMPER_ALERT"
    elif state.get("ed25519_verified"):
        verify_pill_cls = "pill-verify-ed"
        fp_suffix = f" · fp {html.escape(ed_fp)}" if ed_fp else ""
        verify_pill_txt = f"✓ Ed25519 Verified{fp_suffix}"
    elif chain_status == "VERIFIED" and state.get("hmac_enabled"):
        verify_pill_cls = "pill-verify-hmac"
        verify_pill_txt = "✓ HMAC Verified"
    elif chain_status == "VERIFIED":
        verify_pill_cls = "pill-verify-ed"
        verify_pill_txt = "✓ Chain Verified"
    else:
        verify_pill_cls = "pill-verify-wait"
        verify_pill_txt = "WAITING"

    banners = ""
    if chain_status == "TAMPER_ALERT":
        banners += (
            "<div class='banner banner-danger'>"
            f"<strong>{_STATUS_GLYPH['TAMPER']} TAMPER ALERT — RECEIPT CHAIN VERIFICATION FAILED:</strong> "
            f"{html.escape(chain['detail'])}"
            "</div>"
        )
    ckpt_err = state["sources"].get("checkpoint_error", "")
    if ckpt_err:
        banners += (
            "<div class='banner banner-warn'>"
            "<strong>⚠ CHECKPOINT READ WARNING:</strong> "
            f"{html.escape(ckpt_err)}"
            "</div>"
        )

    # Spatial Row×Seat Map (sorted deterministically by candidate ID / physical seat).
    seat_candidates = sorted(state["candidates"], key=lambda x: str(x["id"]))
    seat_tiles = ""
    for idx, c in enumerate(seat_candidates):
        st = str(c["status"])
        st_lower = st.lower()
        hidden_cls = "" if (flt == "all" or flt == st_lower) else " is-hidden"
        badge_cls, seat_cls, glyph_txt = _candidate_badge(c)
        s_label = str(c.get("seat") or seat_label_for_index(idx, seat_cols))
        if c["total_slots"] > 0:
            ans_txt = f"{c['answered']}/{c['total_slots']}"
        else:
            ans_txt = str(c["answered"])
        age_txt = format_age(c["last_checkpoint_age_secs"])
        tip = f"Seat {s_label} | {c['id']} | {glyph_txt} | Ans {ans_txt} | Age {age_txt}"
        seat_tiles += (
            f"<div class='seat-tile {seat_cls}{hidden_cls}' data-status='{html.escape(st_lower)}' "
            f"title='{html.escape(tip)}'>"
            "<div class='seat-top'>"
            f"<span class='seat-label'>{html.escape(s_label)}</span>"
            f"<span class='badge {badge_cls}'>{html.escape(glyph_txt)}</span>"
            "</div>"
            f"<div class='seat-id'>{html.escape(str(c['id']))}</div>"
            f"<div class='seat-meta'>Ans {html.escape(ans_txt)} · {html.escape(age_txt)}</div>"
            "</div>"
        )

    if seat_tiles:
        seat_map_body = (
            f"<div class='seat-grid' style='grid-template-columns: repeat({seat_cols}, minmax(132px, 1fr));'>"
            f"{seat_tiles}"
            "</div>"
        )
    else:
        seat_map_body = (
            "<div class='seat-empty'>"
            "No seats active yet — waiting for candidate check-ins."
            "</div>"
        )

    # Candidate Table.
    rows = ""
    for c in state["candidates"]:
        st = str(c["status"])
        st_lower = st.lower()
        hidden_cls = "" if (flt == "all" or flt == st_lower) else " is-hidden"
        badge_cls, _seat_cls, glyph_txt = _candidate_badge(c)
        s_label = str(c.get("seat") or "—")

        if c["total_slots"] > 0:
            ans_txt = f"{c['answered']} / {c['total_slots']}"
        else:
            ans_txt = str(c["answered"])

        age_txt = format_age(c["last_checkpoint_age_secs"])
        if c["receipt_seq"] is not None:
            rcpt_txt = f"#{html.escape(str(c['receipt_seq']))} · <code>{html.escape(str(c['receipt_hash'] or ''))}</code>"
        else:
            rcpt_txt = "—"

        rows += (
            f"<tr class='{hidden_cls.strip()}' data-status='{html.escape(st_lower)}'>"
            f"<td><span class='seat-label'>{html.escape(s_label)}</span></td>"
            f"<td><strong>{html.escape(str(c['id']))}</strong></td>"
            f"<td>{html.escape(ans_txt)}</td>"
            f"<td><span class='badge {badge_cls}'>{html.escape(glyph_txt)}</span></td>"
            f"<td>{html.escape(age_txt)}</td>"
            f"<td>{rcpt_txt}</td>"
            "</tr>"
        )

    if not rows:
        rows = (
            "<tr><td colspan='6' class='empty'>"
            "Waiting for exam traffic — no checkpoints or submissions recorded yet."
            "</td></tr>"
        )

    filter_specs = (
        ("all", f"All ({kpis['total_candidates']})"),
        ("active", f"● Active ({kpis['active']})"),
        ("stale", f"⚠ Stale ({kpis['stale']})"),
        ("submitted", f"✓ Submitted ({kpis['submitted']})"),
    )
    filter_pills = ""
    for f_key, f_label in filter_specs:
        active_cls = " active" if flt == f_key else ""
        href = "/" if f_key == "all" else f"/?filter={f_key}"
        filter_pills += (
            f"<a class='filter-pill{active_cls}' href='{href}' data-filter-btn='{f_key}'>"
            f"{html.escape(f_label)}"
            "</a>"
        )

    if state.get("ed25519_enabled"):
        fp_part = f" fp={ed_fp}" if ed_fp else ""
        auth_label = f"Ed25519 PubKey ON{fp_part}"
    elif state.get("hmac_enabled"):
        auth_label = "HMAC-SHA256 ON"
    else:
        auth_label = "Chain-Only (pass --pubkey or TSOS_RECEIPT_KEY)"
    head_txt = f" · head <code>{html.escape(chain['head_hash'])}</code>" if chain["head_hash"] else ""

    row_count = (len(seat_candidates) + seat_cols - 1) // seat_cols if seat_candidates else 0
    kpi_sub_cls = "danger" if chain_status == "TAMPER_ALERT" else ("teal" if chain_status == "VERIFIED" else "")
    fp_kpi_line = f" · fp <code>{html.escape(ed_fp)}</code>" if (ed_fp and state.get("ed25519_enabled")) else ""

    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta http-equiv="refresh" content="5">
<title>Traksha OS (TSOS) — Live Proctor Fleet Monitor</title>
<style>{_DASHBOARD_CSS}</style>
</head>
<body>
  <div class="hdr">
    <div>
      <div class="brand"><span class="dot"></span><h1>Live Proctor Fleet Monitor</h1></div>
      <div class="sub">{html.escape(ATTRIBUTION)} · Read-Only · {html.escape(auth_label)}{head_txt}</div>
    </div>
    <div class="hdr-actions">
      <span class="pill {verify_pill_cls}">{verify_pill_txt}</span>
      <a class="pill" href="/api/status">JSON API</a>
      <span class="pill">Auto-refresh 5s</span>
    </div>
  </div>
  {banners}
  <div class="kpis">
    <div class="kpi kpi-teal">
      <div class="kpi-label">● Active</div>
      <div class="kpi-val teal">{kpis['active']}</div>
    </div>
    <div class="kpi kpi-amber">
      <div class="kpi-label">⚠ Stale &gt;{stale_secs}s</div>
      <div class="kpi-val amber">{kpis['stale']}</div>
    </div>
    <div class="kpi kpi-emerald">
      <div class="kpi-label">✓ Submitted</div>
      <div class="kpi-val emerald">{kpis['submitted']}</div>
    </div>
    <div class="kpi" style="background:{chain_bg}; border-color:{chain_color}; border-top-color:{chain_color};">
      <div class="kpi-label">Chain Status</div>
      <div class="kpi-val" style="color:{chain_color}; font-size:20px; padding-top:4px;">{html.escape(chain_status)}</div>
      <div class="kpi-sub {kpi_sub_cls}">{html.escape(chain_badge)}{fp_kpi_line}</div>
    </div>
  </div>
  <div class="toolbar">
    <div class="filters" role="group" aria-label="Status filter">
      {filter_pills}
    </div>
    <div class="legend">
      <span class="teal">● Active</span>
      <span class="amber">⚠ Stale</span>
      <span class="emerald">✓ Submitted</span>
      <span class="danger">✖ Tamper</span>
    </div>
  </div>
  <section class="panel" aria-label="Spatial Row by Seat Lab Map">
    <div class="panel-hdr">
      <h2>Spatial Row × Seat Lab Map</h2>
      <span class="panel-meta">{seat_cols} cols × {row_count} row(s) · {kpis['total_candidates']} seat(s)</span>
    </div>
    {seat_map_body}
  </section>
  <div class="table-wrap">
    <table>
      <thead>
        <tr>
          <th>Seat</th>
          <th>Candidate ID</th>
          <th>Answered</th>
          <th>Status</th>
          <th>Last Checkpoint Age</th>
          <th>Receipt Seq / Hash</th>
        </tr>
      </thead>
      <tbody>{rows}</tbody>
    </table>
  </div>
  <div class="foot">
    <span>Total Candidates: {kpis['total_candidates']} · Verified Receipts: {chain['verified_count']} · Tamper Flags: {state.get('tamper_count', 0)}</span>
    <span>{html.escape(chain['detail'])}</span>
  </div>
  <script>{_DASHBOARD_JS}</script>
</body>
</html>"""


class ProctorHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"
    checkpoint_path = DEFAULT_CHECKPOINT_FILE
    receipt_path = DEFAULT_RECEIPT_LOG
    receipt_key = DEFAULT_RECEIPT_KEY
    pubkey_path = DEFAULT_RECEIPT_PUBKEY
    stale_secs = DEFAULT_STALE_SECS
    cols = DEFAULT_COLS

    def _send(self, code: int, body: bytes, content_type: str) -> None:
        self.send_response(code)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self) -> None:
        parsed = urlparse(self.path)
        qs = parse_qs(parsed.query)
        active_filter = _normalize_filter(qs.get("filter", ["all"])[0])
        state = build_fleet_state(
            checkpoint_path=self.checkpoint_path,
            receipt_path=self.receipt_path,
            receipt_key=self.receipt_key,
            pubkey_path=self.pubkey_path,
            stale_secs=self.stale_secs,
            cols=self.cols,
        )
        if parsed.path == "/api/status":
            body = json.dumps(state, indent=2, sort_keys=True).encode("utf-8")
            self._send(200, body, "application/json; charset=utf-8")
            return
        if parsed.path in ("/", "/dashboard"):
            body = render_html(state, cols=self.cols, active_filter=active_filter).encode("utf-8")
            self._send(200, body, "text/html; charset=utf-8")
            return
        self._send(404, b"NOT_FOUND\n", "text/plain; charset=utf-8")

    def log_message(self, fmt, *args) -> None:
        print(f"[MONITOR] {self.address_string()} - {fmt % args}", flush=True)


def main() -> None:
    ap = argparse.ArgumentParser(description=f"{ATTRIBUTION} — Live Proctor Fleet Monitor")
    ap.add_argument("--host", default=DEFAULT_HOST, help=f"Bind address (default: {DEFAULT_HOST})")
    ap.add_argument("--port", type=int, default=DEFAULT_PORT, help=f"Listen port (default: {DEFAULT_PORT})")
    ap.add_argument("--checkpoint-file", default=DEFAULT_CHECKPOINT_FILE, help="Path to TSOS_CHECKPOINT_FILE (read-only)")
    ap.add_argument("--receipt-log", default=DEFAULT_RECEIPT_LOG, help="Path to TSOS_RECEIPT_LOG (read-only)")
    ap.add_argument("--receipt-key", default=DEFAULT_RECEIPT_KEY, help="Optional HMAC-SHA256 receipt key (env TSOS_RECEIPT_KEY)")
    ap.add_argument("--pubkey", default=DEFAULT_RECEIPT_PUBKEY, help="Optional Ed25519 public key file (SPKI PEM, 64-hex, or raw 32-byte) for offline receipt verification")
    ap.add_argument("--stale-secs", type=int, default=DEFAULT_STALE_SECS, help=f"Stale threshold seconds (default: {DEFAULT_STALE_SECS})")
    ap.add_argument("--cols", type=int, default=DEFAULT_COLS, help=f"Seats per row in Spatial Lab Map (default: {DEFAULT_COLS})")
    args = ap.parse_args()

    ProctorHandler.checkpoint_path = args.checkpoint_file
    ProctorHandler.receipt_path = args.receipt_log
    ProctorHandler.receipt_key = args.receipt_key or None
    ProctorHandler.pubkey_path = args.pubkey or None
    ProctorHandler.stale_secs = max(1, args.stale_secs)
    ProctorHandler.cols = max(1, args.cols)

    pub_fp = _read_pubkey_fingerprint_ro(ProctorHandler.pubkey_path) if ProctorHandler.pubkey_path else ""
    ed_label = f"ON(fp={pub_fp})" if (ProctorHandler.pubkey_path and pub_fp) else ("ON" if ProctorHandler.pubkey_path else "OFF")

    httpd = HTTPServer((args.host, args.port), ProctorHandler)
    print(
        f"[MONITOR] {ATTRIBUTION} | http://{args.host}:{args.port}/ (read-only, "
        f"ckpt={ProctorHandler.checkpoint_path}, rcpt={ProctorHandler.receipt_path}, "
        f"hmac={'ON' if ProctorHandler.receipt_key else 'OFF'}, ed25519={ed_label}, "
        f"cols={ProctorHandler.cols})",
        flush=True,
    )
    httpd.serve_forever()


if __name__ == "__main__":
    main()
