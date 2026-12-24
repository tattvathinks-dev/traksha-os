#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Exam Vault Proctor Server v25.0.0
Developed by Tattvashila Labs
Zero external dependencies. Serves /paper, /submit, and /admin.
"""
import datetime
import hashlib
import html
import json
import os
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import parse_qs, urlparse

HOST = "0.0.0.0"
PORT = 8080
LOG_FILE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "exam_submissions.jsonl")

LIVE_PAPER = (
    "Q1: Which CPU ring runs the Traksha OS kernel?\n"
    "A) Ring 3\n"
    "B) Ring 0\n"
    "C) Ring 2\n"
    "D) Ring 1\n"
    "\n"
    "Q2: Which opcode enforces strict NVMe read-only protection?\n"
    "A) 0x01 Write\n"
    "B) 0x02 Read-Only\n"
    "C) 0x00 Flush\n"
    "D) 0xFF Reset\n"
    "\n"
    "Q3: Which hash verifies exam receipt integrity?\n"
    "A) MD5\n"
    "B) SHA-256\n"
    "C) CRC32\n"
    "D) SHA-1\n"
)

ANSWER_KEY = {"Q1": "B", "Q2": "B", "Q3": "B"}
SUBMISSIONS = []


def score_answer(ans_raw: str) -> str:
    s = (ans_raw or "").strip().upper()
    if s in ("B", "2", "200", "BBB", "222"):
        return "PASS (1/1)"
    if len(s) == 3 and all(c in "ABCD" for c in s):
        hits = sum(1 for k, v in zip(("Q1", "Q2", "Q3"), s) if ANSWER_KEY[k] == v)
        return f"{hits}/3"
    return f"RECORDED ({s or 'NONE'})"


def load_existing_submissions():
    if not os.path.exists(LOG_FILE):
        return
    with open(LOG_FILE, "r", encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line:
                try:
                    SUBMISSIONS.append(json.loads(line))
                except json.JSONDecodeError:
                    pass


def append_submission(record: dict):
    SUBMISSIONS.append(record)
    with open(LOG_FILE, "a", encoding="utf-8") as f:
        f.write(json.dumps(record) + "\n")


class ExamHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def _send(self, code: int, body: bytes, content_type: str = "text/plain; charset=utf-8"):
        self.send_response(code)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def _handle_submit(self, params: dict):
        ts = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d %H:%M:%S UTC")
        record = {
            "ts": ts,
            "id": params.get("id", ["UNKNOWN"])[0],
            "ans": params.get("ans", [""])[0],
            "score": score_answer(params.get("ans", [""])[0]),
            "paper": params.get("paper", [""])[0],
            "sha256": params.get("sha256", [""])[0],
            "denies": params.get("denies", ["0"])[0],
        }
        append_submission(record)
        print(f"[EXAM-SUBMIT] {json.dumps(record)}", flush=True)
        self._send(200, b"ACCEPTED_LIVE\n")

    def do_GET(self):
        parsed = urlparse(self.path)
        if parsed.path.startswith("/exam.txt") or parsed.path.startswith("/paper"):
            body = LIVE_PAPER.encode("utf-8")
            p_hash = hashlib.sha256(body).hexdigest()[:16]
            print(f"[EXAM-PAPER] served {len(body)} B body_sha256={p_hash}", flush=True)
            self._send(200, body)
            return
        if parsed.path.startswith("/submit"):
            self._handle_submit(parse_qs(parsed.query))
            return
        if parsed.path in ("/admin", "/"):
            rows = ""
            for s in reversed(SUBMISSIONS[-100:]):
                rows += (
                    "<tr>"
                    f"<td>{html.escape(str(s.get('ts', '')))}</td>"
                    f"<td><b>{html.escape(str(s.get('id', '')))}</b></td>"
                    f"<td>{html.escape(str(s.get('ans', '')))}</td>"
                    f"<td>{html.escape(str(s.get('score', '')))}</td>"
                    f"<td><code>{html.escape(str(s.get('paper', ''))[:16])}</code></td>"
                    f"<td><code>{html.escape(str(s.get('sha256', ''))[:16])}</code></td>"
                    f"<td>{html.escape(str(s.get('denies', '0')))}</td>"
                    "</tr>"
                )
            if not rows:
                rows = "<tr><td colspan='7'>No submissions yet.</td></tr>"
            page = f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"><meta http-equiv="refresh" content="3">
<title>Traksha OS — Proctor Admin Console</title>
<style>
  body {{ font-family: system-ui, sans-serif; background: #0f172a; color: #e2e8f0; margin: 24px; }}
  h1 {{ font-size: 20px; margin-bottom: 4px; }}
  .sub {{ color: #94a3b8; font-size: 13px; margin-bottom: 18px; }}
  table {{ width: 100%; border-collapse: collapse; background: #1e293b; border-radius: 8px; overflow: hidden; }}
  th, td {{ padding: 10px 12px; border-bottom: 1px solid #334155; text-align: left; font-size: 13px; }}
  th {{ background: #0b1220; color: #38bdf8; }}
  code {{ color: #a7f3d0; }}
</style>
</head>
<body>
  <h1>Traksha OS (TSOS) — Exam Vault Proctor Console</h1>
  <div class="sub">Developed by Tattvashila Labs | v25.0.0 | Total Submissions: {len(SUBMISSIONS)} | Auto-refresh: 3s</div>
  <table>
    <thead><tr><th>Timestamp (UTC)</th><th>Candidate ID</th><th>Answer</th><th>Score</th><th>Paper Hash</th><th>Receipt SHA-256</th><th>Denies</th></tr></thead>
    <tbody>{rows}</tbody>
  </table>
</body>
</html>"""
            self._send(200, page.encode("utf-8"), "text/html; charset=utf-8")
            return
        self._send(404, b"NOT_FOUND\n")

    def do_POST(self):
        parsed = urlparse(self.path)
        if parsed.path.startswith("/submit"):
            length = int(self.headers.get("Content-Length", "0"))
            raw = self.rfile.read(length).decode("utf-8", errors="replace")
            self._handle_submit(parse_qs(raw) if raw else parse_qs(parsed.query))
            return
        self._send(404, b"NOT_FOUND\n")

    def log_message(self, fmt, *args):
        print(f"[HTTP] {self.address_string()} - {fmt % args}", flush=True)


if __name__ == "__main__":
    load_existing_submissions()
    print(f"[PROCTOR] Traksha OS Exam Server v25.0.0 listening on http://{HOST}:{PORT}/admin", flush=True)
    HTTPServer((HOST, PORT), ExamHandler).serve_forever()
