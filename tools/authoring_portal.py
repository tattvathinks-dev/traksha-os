#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Developed by Tattvashila Labs
Sovereign Authoring & Maker-Checker Sealing Portal (Zero External Dependencies)
Serves on http://127.0.0.1:8090 (local air-gapped authoring workstation).
"""
import argparse
import hashlib
import html
import http.server
import json
import os
import secrets
import subprocess
import sys
import time
import urllib.parse

AUDIT_LOG = os.environ.get("TSOS_AUTHORING_AUDIT", "/tmp/tsos_authoring_audit.jsonl")
OUT_DIR = os.environ.get("TSOS_AUTHORING_OUT", "/tmp/tsos_authoring")
SEAL_SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "tsos_paper_seal.py")

os.makedirs(OUT_DIR, exist_ok=True)
DRAFTS = {}

_FP_ADJ = (
    "amber", "azure", "birch", "bright", "calm", "cedar", "clear", "cobalt",
    "coral", "crisp", "dawn", "dusk", "fern", "flint", "gold", "indigo",
    "jade", "linen", "maple", "mint", "mist", "opal", "pearl", "pine",
    "quiet", "sage", "silver", "solar", "teal", "umber", "vivid", "warm",
)
_FP_PLACE = (
    "arch", "basin", "bay", "bridge", "brook", "canyon", "cliff", "coast",
    "cove", "creek", "crest", "delta", "dune", "field", "fjord", "ford",
    "glen", "harbor", "hill", "island", "lake", "meadow", "pass", "peak",
    "plain", "pond", "ridge", "river", "shore", "slope", "trail", "valley",
)
_FP_NATURE = (
    "acorn", "alder", "ash", "bamboo", "bloom", "breeze", "cloud", "clover",
    "crane", "cypress", "ember", "falcon", "feather", "finch", "frost", "grain",
    "heron", "iris", "jasmine", "larch", "laurel", "lotus", "moss", "olive",
    "orchid", "pebble", "petal", "reed", "robin", "spruce", "stone", "willow",
)


def fingerprint_words(hex_digest: str) -> str:
    """Map the first 4 bytes of a hex digest/tag to 4 memorable phone-friendly tokens.

    Example output: 'amber-river-72-lotus'. Returns '' if fewer than 8 hex chars.
    """
    cleaned = str(hex_digest or "").strip().lower()
    if cleaned.startswith("0x"):
        cleaned = cleaned[2:]
    if len(cleaned) < 8:
        return ""
    try:
        raw = bytes.fromhex(cleaned[:8])
    except ValueError:
        return ""
    w0 = _FP_ADJ[raw[0] % len(_FP_ADJ)]
    w1 = _FP_PLACE[raw[1] % len(_FP_PLACE)]
    n2 = f"{raw[2] % 100:02d}"
    w3 = _FP_NATURE[raw[3] % len(_FP_NATURE)]
    return f"{w0}-{w1}-{n2}-{w3}"


def log_audit(event: str, **fields):
    rec = {"ts": int(time.time()), "event": event, **fields}
    with open(AUDIT_LOG, "a", encoding="utf-8") as f:
        f.write(json.dumps(rec) + "\n")


def validate_bank(raw_bytes: bytes):
    data = json.loads(raw_bytes.decode("utf-8"))
    qs = data.get("questions") if isinstance(data, dict) else data
    if not isinstance(qs, list) or not qs:
        raise ValueError("JSON must contain a non-empty 'questions' array")
    subjects = {}
    for i, q in enumerate(qs):
        if not isinstance(q, dict):
            raise ValueError(f"Question #{i+1} must be an object")
        opts = q.get("options") or q.get("opts")
        if not isinstance(opts, (list, dict)) or len(opts) < 2:
            raise ValueError(f"Question #{i+1} needs at least 2 options")
        subj = str(q.get("section") or q.get("subject") or "General").strip() or "General"
        subjects[subj] = subjects.get(subj, 0) + 1
    dur = int(data.get("duration_secs", 10800)) if isinstance(data, dict) else 10800
    sha = hashlib.sha256(raw_bytes).hexdigest()
    return {
        "count": len(qs),
        "duration_secs": dur,
        "subjects": subjects,
        "sha256": sha,
        "fingerprint_words": fingerprint_words(sha),
    }


def render_page(msg_html: str = "", body_extra: str = "") -> bytes:
    rows = []
    for did, d in sorted(DRAFTS.items(), reverse=True):
        status = d["status"]
        badge_col = "#047857" if status == "SEALED" else ("#1d4ed8" if status == "APPROVED" else "#b45309")
        subj_str = ", ".join(f"{k}: {v}" for k, v in d["meta"]["subjects"].items())
        draft_words = d["meta"].get("fingerprint_words") or fingerprint_words(d["meta"].get("sha256", ""))
        fp_pill = (
            f'<br><span class="fp-pill">{html.escape(draft_words)}</span>'
            if draft_words else ""
        )
        actions = ""
        if status == "DRAFT":
            actions = f'''
            <form method="POST" action="/approve" style="display:inline">
              <input type="hidden" name="id" value="{html.escape(did)}">
              <input name="checker" placeholder="Checker ID" required style="padding:5px 8px;border:1px solid #cbd5e1;border-radius:6px;width:120px">
              <button type="submit" style="background:#1d4ed8;color:#fff;border:0;padding:6px 12px;border-radius:6px;cursor:pointer">Approve</button>
            </form>'''
        elif status == "APPROVED":
            actions = f'''
            <form method="POST" action="/seal" style="display:inline">
              <input type="hidden" name="id" value="{html.escape(did)}">
              <button type="submit" style="background:#047857;color:#fff;border:0;padding:6px 14px;border-radius:6px;cursor:pointer;font-weight:600">1-Click Seal .tsospkg</button>
            </form>'''
        else:
            tag_val = d.get("tag", "")
            tag_words = d.get("tag_words") or fingerprint_words(tag_val)
            tw_html = f'<br><span class="fp-pill">{html.escape(tag_words)}</span>' if tag_words else ""
            actions = f'<span style="font-family:monospace;font-size:12px;color:#065f46">tag={html.escape(tag_val)}</span>{tw_html}'
        rows.append(f"""
        <tr>
          <td style="font-family:monospace">{html.escape(did)}{fp_pill}</td>
          <td><b>{d['meta']['count']} Q</b><br><span style="font-size:12px;color:#475569">{html.escape(subj_str)}</span></td>
          <td>{d['meta']['duration_secs']//60} min</td>
          <td><span style="background:{badge_col};color:#fff;padding:3px 9px;border-radius:999px;font-size:12px;font-weight:600">{html.escape(status)}</span></td>
          <td>{html.escape(d['maker'])} / {html.escape(d.get('checker','-'))}</td>
          <td>{actions}</td>
        </tr>""")
    table_html = (
        '<table style="width:100%;border-collapse:collapse;margin-top:12px">'
        '<tr style="background:#e2e8f0;text-align:left"><th>Draft ID</th><th>Bank</th><th>Duration</th><th>Status</th><th>Maker / Checker</th><th>Action</th></tr>'
        + "".join(rows) + "</table>"
        if rows else '<p style="color:#64748b;margin-top:12px">No drafts yet. Upload/paste a question bank JSON above.</p>'
    )
    page = f"""<!doctype html>
<html><head><meta charset="utf-8"><title>TSOS Authoring Portal</title>
<style>
  body {{ font-family: system-ui, -apple-system, sans-serif; background:#f1f5f9; color:#0f172a; margin:0; }}
  header {{ background:#0f172a; color:#f8fafc; padding:16px 28px; display:flex; justify-content:space-between; align-items:center; }}
  .wrap {{ max-width:1080px; margin:24px auto; padding:0 16px; }}
  .card {{ background:#fff; border:1px solid #cbd5e1; border-radius:10px; padding:20px; margin-bottom:20px; box-shadow:0 1px 3px rgba(15,23,42,.06); }}
  th, td {{ padding:10px 12px; border-bottom:1px solid #e2e8f0; vertical-align:top; font-size:14px; }}
  textarea {{ width:100%; height:140px; font-family:monospace; font-size:12px; padding:10px; border:1px solid #cbd5e1; border-radius:8px; box-sizing:border-box; }}
  .btn {{ background:#047857; color:#fff; border:0; padding:10px 18px; border-radius:8px; font-weight:600; cursor:pointer; }}
  .pill {{ background:#064e3b; color:#6ee7b7; padding:4px 10px; border-radius:6px; font-size:12px; font-weight:600; }}
  .fp-pill {{ display:inline-block; margin-top:3px; background:#e6fffa; color:#0f766e; border:1px solid #14C3B8; padding:1px 7px; border-radius:999px; font-family:ui-monospace,SFMono-Regular,monospace; font-size:11px; font-weight:600; }}
</style></head>
<body>
<header>
  <div><b>TRAKSHA OS</b> &nbsp;|&nbsp; AUTHORING &amp; SEALING PORTAL</div>
  <div class="pill">AIR-GAPPED &bull; MAKER-CHECKER</div>
</header>
<div class="wrap">
  {msg_html}
  {body_extra}
  <div class="card">
    <h2 style="margin-top:0">1. Maker — Submit Question Bank JSON</h2>
    <form method="POST" action="/draft">
      <div style="margin-bottom:10px">
        <input name="maker" placeholder="Maker ID (e.g. SETTER-01)" required style="padding:8px 10px;border:1px solid #cbd5e1;border-radius:6px;width:220px">
        <input name="json_path" placeholder="Or server JSON path (e.g. tools/sample_exam_bank_180.json)" style="padding:8px 10px;border:1px solid #cbd5e1;border-radius:6px;width:440px;margin-left:8px">
      </div>
      <textarea name="json_text" placeholder='Paste question bank JSON here (optional if server JSON path is given)'></textarea>
      <div style="margin-top:10px"><button class="btn" type="submit">Validate &amp; Create Draft</button></div>
    </form>
  </div>
  <div class="card">
    <h2 style="margin-top:0">2. Checker &amp; 1-Click Sealing Queue</h2>
    {table_html}
  </div>
  <p style="font-size:12px;color:#64748b;text-align:center">Traksha OS (TSOS) &mdash; Developed by Tattvashila Labs &bull; Audit Log: {html.escape(AUDIT_LOG)}</p>
</div></body></html>"""
    return page.encode("utf-8")


class Handler(http.server.BaseHTTPRequestHandler):
    def _send(self, code: int, body: bytes):
        self.send_response(code)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _read_form(self):
        ln = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(ln).decode("utf-8", errors="replace")
        return {k: v[0] for k, v in urllib.parse.parse_qs(raw, keep_blank_values=True).items()}

    def do_GET(self):
        if self.path == "/health":
            self._send(200, b"OK\n")
            return
        self._send(200, render_page())

    def do_POST(self):
        form = self._read_form()
        if self.path == "/draft":
            maker = form.get("maker", "").strip()
            jpath = form.get("json_path", "").strip()
            jtext = form.get("json_text", "").strip()
            try:
                if not maker:
                    raise ValueError("Maker ID is required")
                if jpath:
                    raw = open(jpath, "rb").read()
                elif jtext:
                    raw = jtext.encode("utf-8")
                else:
                    raise ValueError("Provide either JSON path or paste JSON content")
                meta = validate_bank(raw)
                did = "DRF-" + secrets.token_hex(4).upper()
                saved = os.path.join(OUT_DIR, f"{did}.json")
                with open(saved, "wb") as f:
                    f.write(raw)
                DRAFTS[did] = {"maker": maker, "status": "DRAFT", "path": saved, "meta": meta}
                log_audit("DRAFT_CREATED", draft_id=did, maker=maker, count=meta["count"], sha256=meta["sha256"], fp_words=meta["fingerprint_words"])
                msg = (
                    f'<div class="card" style="border-color:#047857;background:#ecfdf5">'
                    f'Draft <b>{html.escape(did)}</b> validated: {meta["count"]} Q, '
                    f'SHA256=<code>{html.escape(meta["sha256"][:16])}...</code> '
                    f'<span class="fp-pill">{html.escape(meta["fingerprint_words"])}</span>'
                    f'</div>'
                )
                self._send(200, render_page(msg))
            except Exception as e:
                msg = f'<div class="card" style="border-color:#b91c1c;background:#fef2f2">Validation error: {html.escape(str(e))}</div>'
                self._send(400, render_page(msg))
            return

        if self.path == "/approve":
            did = form.get("id", "").strip()
            checker = form.get("checker", "").strip()
            d = DRAFTS.get(did)
            if not d or not checker:
                self._send(400, render_page('<div class="card" style="border-color:#b91c1c;background:#fef2f2">Invalid draft or checker ID.</div>'))
                return
            if checker.lower() == d["maker"].lower():
                log_audit("APPROVE_DENIED_SAME_USER", draft_id=did, user=checker)
                self._send(403, render_page('<div class="card" style="border-color:#b91c1c;background:#fef2f2">Maker-Checker Violation: Checker must be different from Maker.</div>'))
                return
            d["checker"] = checker
            d["status"] = "APPROVED"
            draft_words = d["meta"].get("fingerprint_words") or fingerprint_words(d["meta"].get("sha256", ""))
            log_audit("DRAFT_APPROVED", draft_id=did, maker=d["maker"], checker=checker, fp_words=draft_words)
            self._send(200, render_page(f'<div class="card" style="border-color:#1d4ed8;background:#eff6ff">Draft <b>{html.escape(did)}</b> approved by <b>{html.escape(checker)}</b> (<span class="fp-pill">{html.escape(draft_words)}</span>). Ready to seal.</div>'))
            return

        if self.path == "/seal":
            did = form.get("id", "").strip()
            d = DRAFTS.get(did)
            if not d or d["status"] != "APPROVED":
                self._send(400, render_page('<div class="card" style="border-color:#b91c1c;background:#fef2f2">Draft must be APPROVED before sealing.</div>'))
                return
            key_hex = secrets.token_hex(32)
            out_pkg = os.path.join(OUT_DIR, f"{did}.tsospkg")
            key_file = os.path.join(OUT_DIR, f"{did}.key")
            with open(key_file, "w", encoding="utf-8") as kf:
                kf.write(key_hex + "\n")
            os.chmod(key_file, 0o600)
            res = subprocess.run(
                [sys.executable, SEAL_SCRIPT, "seal", "--in", d["path"], "--out", out_pkg, "--key-hex", key_hex],
                capture_output=True, text=True, check=True,
            )
            info = json.loads(res.stdout)
            d["status"] = "SEALED"
            d["tag"] = info.get("tag", "")
            d["tag_words"] = fingerprint_words(d["tag"])
            log_audit("PACKAGE_SEALED", draft_id=did, pkg=out_pkg, tag=d["tag"], fp_words=d["tag_words"], questions=info.get("questions"))
            cmd = (
                f'python3 tools/exam_server.py --port 8443 --tls-cert /tmp/tsos_exam_cert.pem '
                f'--tls-key /tmp/tsos_exam_key.pem --sealed-pkg {out_pkg} '
                f'--seal-key-hex "$(cat {key_file})" --answer-key-json {info.get("answer_key","")}'
            )
            extra = (
                f'<div class="card" style="border-color:#047857;background:#ecfdf5">'
                f'<h3 style="margin-top:0;color:#065f46">Sealed Package Ready ({html.escape(did)})</h3>'
                f'<p><b>Package:</b> <code>{html.escape(out_pkg)}</code> (tag=<code>{html.escape(d["tag"])}</code>)<br>'
                f'<b>Phone Verification Words:</b> <span class="fp-pill">{html.escape(d["tag_words"])}</span><br>'
                f'<b>Server-Only Key File (chmod 600):</b> <code>{html.escape(key_file)}</code><br>'
                f'<b>Answer Key (DO NOT copy to exam PCs):</b> <code>{html.escape(info.get("answer_key",""))}</code></p>'
                f'<pre style="background:#0f172a;color:#34d399;padding:12px;border-radius:8px;overflow-x:auto">{html.escape(cmd)}</pre></div>'
            )
            self._send(200, render_page("", extra))
            return

        self._send(404, b"Not Found")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=8090)
    args = ap.parse_args()
    srv = http.server.ThreadingHTTPServer((args.host, args.port), Handler)
    print(f"[AUTHORING] Traksha OS Authoring Portal listening on http://{args.host}:{args.port}", flush=True)
    srv.serve_forever()


if __name__ == "__main__":
    main()
