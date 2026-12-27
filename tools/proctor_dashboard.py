#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Live Proctor Fleet Monitor (Read-Only)
Developed by Tattvashila Labs
Zero external dependencies (Python stdlib only).

Reads TSOS_CHECKPOINT_FILE and TSOS_RECEIPT_LOG strictly read-only, verifies
receipt hash-chain continuity (and HMAC-SHA256 when TSOS_RECEIPT_KEY is set),
and serves an auto-refreshing HTML dashboard plus GET /api/status on localhost.
"""
import argparse
import html
import json
import os
import sys
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlparse

TOOLS_DIR = os.path.dirname(os.path.abspath(__file__))
if TOOLS_DIR not in sys.path:
    sys.path.insert(0, TOOLS_DIR)

import verify_receipt  # noqa: E402

ATTRIBUTION = "Traksha OS (TSOS) — Developed by Tattvashila Labs"
DEFAULT_HOST = "127.0.0.1"
DEFAULT_PORT = 8095
DEFAULT_STALE_SECS = 90
DEFAULT_CHECKPOINT_FILE = os.environ.get("TSOS_CHECKPOINT_FILE", "/tmp/tsos_checkpoints.json")
DEFAULT_RECEIPT_LOG = os.environ.get("TSOS_RECEIPT_LOG", "/tmp/tsos_receipts.jsonl")
DEFAULT_RECEIPT_KEY = os.environ.get("TSOS_RECEIPT_KEY") or None

STATUS_ORDER = {"STALE": 0, "ACTIVE": 1, "SUBMITTED": 2}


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


def _read_receipts_ro(path: str, receipt_key: str = None) -> tuple[bool, str, str, int, str, dict]:
    """Return (exists, chain_status, chain_detail, verified_count, head_hash, latest_by_id)."""
    if not os.path.isfile(path):
        return False, "WAITING", "No receipt log yet — waiting for exam traffic.", 0, "", {}

    raw_lines = []
    try:
        with open(path, "r", encoding="utf-8") as rf:
            raw_lines = [ln.strip() for ln in rf if ln.strip()]
    except Exception as exc:
        return True, "TAMPER_ALERT", f"Failed to read receipt log: {exc}", 0, "", {}

    if not raw_lines:
        return True, "WAITING", "Receipt log is empty — waiting for submissions.", 0, "", {}

    ok, verified_count, msg = verify_receipt.verify_log(path, key=receipt_key)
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

    chain_status = "VERIFIED" if ok else "TAMPER_ALERT"
    return True, chain_status, msg, verified_count, head_hash, latest_by_id


def build_fleet_state(
    checkpoint_path: str = DEFAULT_CHECKPOINT_FILE,
    receipt_path: str = DEFAULT_RECEIPT_LOG,
    receipt_key: str = None,
    now_ts: float = None,
    stale_secs: int = DEFAULT_STALE_SECS,
) -> dict:
    now = float(time.time()) if now_ts is None else float(now_ts)
    ckpt_exists, checkpoints, ckpt_error = _read_checkpoints_ro(checkpoint_path)
    rcpt_exists, chain_status, chain_detail, verified_count, head_hash, latest_receipts = (
        _read_receipts_ro(receipt_path, receipt_key=receipt_key)
    )

    candidate_ids = sorted(set(checkpoints.keys()) | set(latest_receipts.keys()))
    candidates = []
    active_cnt = 0
    stale_cnt = 0
    submitted_cnt = 0

    for cid in candidate_ids:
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

        candidates.append(
            {
                "id": cid,
                "answered": answered,
                "total_slots": total_slots,
                "status": status,
                "last_checkpoint_ts": int(ckpt_ts) if ckpt_ts is not None else None,
                "last_checkpoint_age_secs": age_secs,
                "receipt_seq": rcpt.get("seq") if rcpt is not None else None,
                "receipt_hash": str(rcpt.get("entry_hash", ""))[:16] if rcpt is not None else None,
                "receipt_score": str(rcpt.get("score", "")) if rcpt is not None else None,
                "receipt_denies": str(rcpt.get("denies", "0")) if rcpt is not None else None,
            }
        )

    candidates.sort(key=lambda c: (STATUS_ORDER.get(c["status"], 9), c["id"]))
    waiting = (not candidates) and (chain_status == "WAITING")

    return {
        "attribution": ATTRIBUTION,
        "generated_at": int(now),
        "stale_threshold_secs": int(stale_secs),
        "read_only": True,
        "hmac_enabled": receipt_key is not None,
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
        "candidates": candidates,
    }


def render_html(state: dict) -> str:
    kpis = state["kpis"]
    chain = state["chain"]
    chain_status = chain["status"]
    stale_secs = state["stale_threshold_secs"]

    if chain_status == "VERIFIED":
        chain_color = "#14C3B8"
        chain_bg = "#042f2e"
    elif chain_status == "TAMPER_ALERT":
        chain_color = "#f87171"
        chain_bg = "#450a0a"
    else:
        chain_color = "#94a3b8"
        chain_bg = "#1e293b"

    banners = ""
    if chain_status == "TAMPER_ALERT":
        banners += (
            "<div class='banner banner-danger'>"
            "<strong>TAMPER ALERT — RECEIPT CHAIN VERIFICATION FAILED:</strong> "
            f"{html.escape(chain['detail'])}"
            "</div>"
        )
    ckpt_err = state["sources"].get("checkpoint_error", "")
    if ckpt_err:
        banners += (
            "<div class='banner banner-warn'>"
            "<strong>CHECKPOINT READ WARNING:</strong> "
            f"{html.escape(ckpt_err)}"
            "</div>"
        )

    rows = ""
    for c in state["candidates"]:
        st = c["status"]
        if st == "ACTIVE":
            badge_cls = "badge-active"
        elif st == "STALE":
            badge_cls = "badge-stale"
        else:
            badge_cls = "badge-submitted"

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
            "<tr>"
            f"<td><strong>{html.escape(str(c['id']))}</strong></td>"
            f"<td>{html.escape(ans_txt)}</td>"
            f"<td><span class='badge {badge_cls}'>{html.escape(st)}</span></td>"
            f"<td>{html.escape(age_txt)}</td>"
            f"<td>{rcpt_txt}</td>"
            "</tr>"
        )

    if not rows:
        rows = (
            "<tr><td colspan='5' class='empty'>"
            "Waiting for exam traffic — no checkpoints or submissions recorded yet."
            "</td></tr>"
        )

    hmac_label = "HMAC-SHA256 ON" if state["hmac_enabled"] else "Chain-Only (set TSOS_RECEIPT_KEY for HMAC)"
    head_txt = f" · head <code>{html.escape(chain['head_hash'])}</code>" if chain["head_hash"] else ""

    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta http-equiv="refresh" content="5">
<title>Traksha OS (TSOS) — Live Proctor Fleet Monitor</title>
<style>
  :root {{
    --bg: #0f172a;
    --card: #1e293b;
    --border: #334155;
    --text: #e2e8f0;
    --muted: #94a3b8;
    --teal: #14C3B8;
  }}
  * {{ box-sizing: border-box; }}
  body {{
    font-family: system-ui, -apple-system, sans-serif;
    background: var(--bg);
    color: var(--text);
    margin: 0;
    padding: 24px 28px;
  }}
  .hdr {{
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 16px;
    border-bottom: 1px solid var(--border);
    padding-bottom: 14px;
    margin-bottom: 18px;
  }}
  .brand {{ display: flex; align-items: center; gap: 10px; }}
  .dot {{ width: 10px; height: 10px; border-radius: 50%; background: var(--teal); }}
  h1 {{ font-size: 20px; margin: 0; letter-spacing: 0.2px; }}
  .sub {{ color: var(--muted); font-size: 12px; margin-top: 4px; }}
  .pill {{
    background: var(--card);
    border: 1px solid var(--border);
    color: var(--teal);
    padding: 6px 12px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
    text-decoration: none;
  }}
  .banner {{
    padding: 12px 16px;
    border-radius: 8px;
    margin-bottom: 16px;
    font-size: 13px;
  }}
  .banner-danger {{ background: #450a0a; border: 1px solid #ef4444; color: #fecaca; }}
  .banner-warn {{ background: #451a03; border: 1px solid #f59e0b; color: #fde68a; }}
  .kpis {{
    display: grid;
    grid-template-columns: repeat(4, minmax(160px, 1fr));
    gap: 14px;
    margin-bottom: 20px;
  }}
  .kpi {{
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 14px 16px;
  }}
  .kpi-label {{ color: var(--muted); font-size: 12px; text-transform: uppercase; letter-spacing: 0.5px; }}
  .kpi-val {{ font-size: 28px; font-weight: 700; margin-top: 6px; }}
  .teal {{ color: var(--teal); }}
  .amber {{ color: #fbbf24; }}
  .emerald {{ color: #34d399; }}
  .table-wrap {{
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 10px;
    overflow: hidden;
  }}
  table {{ width: 100%; border-collapse: collapse; }}
  th, td {{ padding: 11px 14px; border-bottom: 1px solid var(--border); text-align: left; font-size: 13px; }}
  th {{ background: #0b1220; color: var(--teal); font-weight: 600; }}
  tr:last-child td {{ border-bottom: none; }}
  .badge {{
    display: inline-block;
    padding: 3px 10px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.3px;
  }}
  .badge-active {{ background: #042f2e; color: #14C3B8; border: 1px solid #14C3B8; }}
  .badge-stale {{ background: #451a03; color: #fbbf24; border: 1px solid #f59e0b; }}
  .badge-submitted {{ background: #064e3b; color: #6ee7b7; border: 1px solid #10b981; }}
  code {{ color: #5eead4; font-family: ui-monospace, SFMono-Regular, monospace; font-size: 12px; }}
  .empty {{ text-align: center; color: var(--muted); padding: 28px 14px; }}
  .foot {{ margin-top: 14px; color: var(--muted); font-size: 12px; display: flex; justify-content: space-between; }}
</style>
</head>
<body>
  <div class="hdr">
    <div>
      <div class="brand"><span class="dot"></span><h1>Live Proctor Fleet Monitor</h1></div>
      <div class="sub">{html.escape(ATTRIBUTION)} · Read-Only · {html.escape(hmac_label)}{head_txt}</div>
    </div>
    <div>
      <a class="pill" href="/api/status">JSON API</a>
      <span class="pill" style="margin-left:8px;">Auto-refresh 5s</span>
    </div>
  </div>
  {banners}
  <div class="kpis">
    <div class="kpi">
      <div class="kpi-label">Total Active</div>
      <div class="kpi-val teal">{kpis['active']}</div>
    </div>
    <div class="kpi">
      <div class="kpi-label">Stale &gt;{stale_secs}s</div>
      <div class="kpi-val amber">{kpis['stale']}</div>
    </div>
    <div class="kpi">
      <div class="kpi-label">Submitted</div>
      <div class="kpi-val emerald">{kpis['submitted']}</div>
    </div>
    <div class="kpi" style="background:{chain_bg}; border-color:{chain_color};">
      <div class="kpi-label">Chain Status</div>
      <div class="kpi-val" style="color:{chain_color}; font-size:20px; padding-top:6px;">{html.escape(chain_status)}</div>
    </div>
  </div>
  <div class="table-wrap">
    <table>
      <thead>
        <tr>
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
    <span>Total Candidates: {kpis['total_candidates']} · Verified Receipts: {chain['verified_count']}</span>
    <span>{html.escape(chain['detail'])}</span>
  </div>
</body>
</html>"""


class ProctorHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"
    checkpoint_path = DEFAULT_CHECKPOINT_FILE
    receipt_path = DEFAULT_RECEIPT_LOG
    receipt_key = DEFAULT_RECEIPT_KEY
    stale_secs = DEFAULT_STALE_SECS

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
        state = build_fleet_state(
            checkpoint_path=self.checkpoint_path,
            receipt_path=self.receipt_path,
            receipt_key=self.receipt_key,
            stale_secs=self.stale_secs,
        )
        if parsed.path == "/api/status":
            body = json.dumps(state, indent=2, sort_keys=True).encode("utf-8")
            self._send(200, body, "application/json; charset=utf-8")
            return
        if parsed.path in ("/", "/dashboard"):
            body = render_html(state).encode("utf-8")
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
    ap.add_argument("--stale-secs", type=int, default=DEFAULT_STALE_SECS, help=f"Stale threshold seconds (default: {DEFAULT_STALE_SECS})")
    args = ap.parse_args()

    ProctorHandler.checkpoint_path = args.checkpoint_file
    ProctorHandler.receipt_path = args.receipt_log
    ProctorHandler.receipt_key = args.receipt_key or None
    ProctorHandler.stale_secs = max(1, args.stale_secs)

    httpd = HTTPServer((args.host, args.port), ProctorHandler)
    print(
        f"[MONITOR] {ATTRIBUTION} | http://{args.host}:{args.port}/ (read-only, "
        f"ckpt={ProctorHandler.checkpoint_path}, rcpt={ProctorHandler.receipt_path}, "
        f"hmac={'ON' if ProctorHandler.receipt_key else 'OFF'})",
        flush=True,
    )
    httpd.serve_forever()


if __name__ == "__main__":
    main()
