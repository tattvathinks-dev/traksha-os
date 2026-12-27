#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Exam Vault Proctor Server (v32.1.0 Compatible)
Developed by Tattvashila Labs
Zero external dependencies. Serves /exam.txt, /paper, /submit, /admin, and /export.csv.
"""
import csv
import datetime
import hashlib
import hmac
import ssl
import html
import io
import argparse
import json
import time
import os
import re
import secrets
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import parametric_exam
import tsos_ed25519
import tsos_paper_seal
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import parse_qs, urlparse

HOST = "0.0.0.0"
PORT = 8080
LOG_FILE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "exam_submissions.jsonl")
GENESIS_RECEIPT_HASH = "0" * 64
RECEIPT_LOG_FILE = os.environ.get("TSOS_RECEIPT_LOG", "/tmp/tsos_receipts.jsonl")
RECEIPT_KEY = os.environ.get("TSOS_RECEIPT_KEY") or None
RECEIPT_ED25519_PRIV_SEED = None
RECEIPT_ED25519_PUB_BYTES = None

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

EXPECTED_PAPER_HASH = hashlib.sha256(LIVE_PAPER.encode("utf-8")).hexdigest()[:16]
ANSWER_KEY = {"Q1": "B", "Q2": "B", "Q3": "B"}
SUBMISSIONS = []
CHECKPOINT_FILE = os.environ.get("TSOS_CHECKPOINT_FILE", "/tmp/tsos_checkpoints.json")

def _load_checkpoints():
    try:
        if os.path.exists(CHECKPOINT_FILE):
            with open(CHECKPOINT_FILE, "r", encoding="utf-8") as cf:
                data = json.load(cf)
                if isinstance(data, dict):
                    return data
    except Exception as e:
        print(f"[EXAM-CHECKPOINT] load warn: {e}", flush=True)
    return {}

def _save_checkpoints():
    tmp = CHECKPOINT_FILE + ".tmp"
    with open(tmp, "w", encoding="utf-8") as cf:
        json.dump(CHECKPOINTS, cf, indent=2)
    os.replace(tmp, CHECKPOINT_FILE)

CHECKPOINTS = _load_checkpoints()
EXAM_SEED = "TSOS-2027-S1"
STUDENT_PAPERS = {}
STUDENT_ID_RE = re.compile(r"^[A-Za-z0-9_-]{1,32}$")
SEALED_PKG_PATH = None
SEAL_MASTER_KEY = None
SEALED_ANSWER_MAP = {}


def render_parametric_paper(paper_obj: dict) -> str:
    blocks = []
    for q in paper_obj["questions"]:
        lines = [f"Q{q['qno']}: {q['prompt']}"]
        for opt in ("A", "B", "C", "D"):
            lines.append(f"{opt}) {q['options'][opt]}")
        blocks.append("\n".join(lines))
    return "\n\n".join(blocks) + "\n"


def render_pipe_paper(paper: dict) -> str:
    def _clean(val: str) -> str:
        return " ".join(str(val).replace("|", "/").replace("\r", " ").replace("\n", " ").split())
    lines = []
    for q in paper["questions"]:
        opts = q.get("options", {})
        if isinstance(opts, dict):
            oa, ob, oc, od = (_clean(opts.get(k, "")) for k in ("A", "B", "C", "D"))
        else:
            oa, ob, oc, od = (_clean(opts[i]) for i in range(4))
        prompt = _clean(f"Q{q['qno']}. {q.get('prompt', '')}")
        lines.append(f"{prompt}|{oa}|{ob}|{oc}|{od}")
    return "\n".join(lines) + "\n"


def get_or_create_student_paper(student_id: str, fmt: str = "") -> tuple[bytes, str]:
    if SEALED_PKG_PATH and SEAL_MASTER_KEY is not None:
        now_utc = datetime.datetime.now(datetime.timezone.utc).isoformat().replace("+00:00", "Z")
        pool = tsos_paper_seal.open_pkg(SEALED_PKG_PATH, SEAL_MASTER_KEY, now_utc)
        p = tsos_paper_seal.generate_student_paper(pool, SEAL_MASTER_KEY, student_id)
        body = (render_pipe_paper(p) if fmt == "pipe" else render_parametric_paper(p)).encode("utf-8")
        body_sha16 = hashlib.sha256(body).hexdigest()[:16]
        ans_key = {}
        for q in p["questions"]:
            orig_correct = SEALED_ANSWER_MAP.get(q["canonical_id"], "")
            inv_map = {orig: disp for disp, orig in q["option_map"].items()}
            ans_key[f"Q{q['qno']}"] = inv_map.get(orig_correct, "")
        STUDENT_PAPERS[student_id] = {
            "duration_secs": int(pool.get("duration_secs", 180)),
            "paper_hash": body_sha16,
            "canonical_sha256": p["paper_sha256"],
            "seed_sha16": p["seed_sha16"],
            "answer_key": ans_key,
        }
        return body, body_sha16
    p = parametric_exam.generate_paper(EXAM_SEED, student_id)
    body = (render_pipe_paper(p) if fmt == "pipe" else render_parametric_paper(p)).encode("utf-8")
    body_sha16 = hashlib.sha256(body).hexdigest()[:16]
    STUDENT_PAPERS[student_id] = {
        "paper_hash": body_sha16,
        "canonical_sha256": p["paper_sha256"],
        "answer_key": {f"Q{q['qno']}": q["correct"] for q in p["questions"]},
    }
    return body, body_sha16
SIGNING_SECRET = "tsos-proctor-default-secret"


def sign_record(record: dict) -> str:
    msg = f"{record.get('ts','')}|{record.get('id','')}|{record.get('ans','')}|{record.get('paper','')}|{record.get('sha256','')}|{record.get('denies','0')}"
    return hmac.new(SIGNING_SECRET.encode("utf-8"), msg.encode("utf-8"), hashlib.sha256).hexdigest()[:16]


def load_answer_key(path: str) -> dict:
    key = {}
    with open(path, "r", encoding="utf-8") as kf:
        for line in kf:
            ln = line.strip()
            if not ln or ln.startswith("#") or "=" not in ln:
                continue
            q, a = ln.split("=", 1)
            key[q.strip().upper()] = a.strip().upper()
    return key


def score_answer(ans_raw: str, key: dict = None) -> str:
    active_key = key if key is not None else ANSWER_KEY
    s = (ans_raw or "").strip().upper()
    if not s:
        return "NONE"
    if s in ("B", "2", "200", "2000"):
        q1 = active_key.get("Q1", "B")
        return "PASS (1/1)" if q1 == "B" else "0/1 (0%)"
    if s in ("A", "1", "100", "1000"):
        return "PASS (1/1)" if active_key.get("Q1", "B") == "A" else "0/1 (0%)"
    if active_key and len(s) == len(active_key) and all(c in "01234" for c in s):
        cmap = {"1": "A", "2": "B", "3": "C", "4": "D"}
        keys = list(active_key.keys())
        hits = sum(1 for k, c in zip(keys, s) if cmap.get(c) == active_key[k])
        wrong = sum(1 for k, c in zip(keys, s) if c != "0" and cmap.get(c) != active_key[k])
        marks = hits * 4 - wrong
        pct = round((hits * 100) / len(keys))
        return f"{hits}/{len(keys)} ({pct}%) | marks={marks}"
    keys = list(active_key.keys())
    if keys and len(s) == len(keys) and all(c in "ABCD" for c in s):
        hits = sum(1 for k, c in zip(keys, s) if active_key[k] == c)
        pct = round((hits * 100) / len(keys))
        return f"{hits}/{len(keys)} ({pct}%)"
    if ":" in s:
        hits = 0
        total = len(active_key)
        for part in s.split(","):
            if ":" in part:
                q, a = part.split(":", 1)
                if active_key.get(q.strip()) == a.strip():
                    hits += 1
        if total > 0:
            pct = round((hits * 100) / total)
            return f"{hits}/{total} ({pct}%)"
    return f"RECORDED ({s})"


def compute_integrity(record: dict, seen_ids: set, seen_receipts: set) -> tuple[str, str]:
    paper = str(record.get("paper", ""))[:16]
    denies = int(str(record.get("denies", "0")) or "0")
    cid = str(record.get("id", "UNKNOWN"))
    expected_hash = STUDENT_PAPERS[cid]["paper_hash"] if cid in STUDENT_PAPERS else EXPECTED_PAPER_HASH
    if paper != expected_hash:
        return ("HASH MISMATCH", "#dc2626")
    if denies > 0:
        return (f"TAMPER ({denies})", "#d97706")
    rcpt = str(record.get("sha256", "")).strip()
    if cid in seen_ids:
        return ("DUPLICATE", "#7c3aed")
    if rcpt and rcpt != "00" and rcpt in seen_receipts:
        return ("REPLAY", "#be123c")
    return ("VERIFIED", "#059669")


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


def canonical_receipt_json(payload: dict) -> bytes:
    return json.dumps(payload, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode("utf-8")


def _ensure_receipt_key() -> str:
    global RECEIPT_KEY
    if not RECEIPT_KEY:
        RECEIPT_KEY = secrets.token_hex(32)
        print(f"[RECEIPT] Generated ephemeral TSOS_RECEIPT_KEY={RECEIPT_KEY}", flush=True)
    return RECEIPT_KEY


def configure_ed25519_from_env():
    """Load optional Ed25519 signing key from TSOS_RECEIPT_ED25519_PRIV_KEY path.

    Returns the 16-hex public-key fingerprint if enabled, else None.
    Never prints or logs private key material.
    """
    global RECEIPT_ED25519_PRIV_SEED, RECEIPT_ED25519_PUB_BYTES
    key_path = os.environ.get("TSOS_RECEIPT_ED25519_PRIV_KEY") or ""
    if not key_path:
        RECEIPT_ED25519_PRIV_SEED = None
        RECEIPT_ED25519_PUB_BYTES = None
        return None
    seed = tsos_ed25519.load_private_key_file(key_path)
    pub = tsos_ed25519.public_key_from_seed(seed)
    RECEIPT_ED25519_PRIV_SEED = seed
    RECEIPT_ED25519_PUB_BYTES = pub
    return tsos_ed25519.pubkey_fingerprint(pub)


def append_receipt(record: dict) -> dict:
    """Atomically append a hash-chained audit receipt (HMAC-SHA256 and/or Ed25519) to TSOS_RECEIPT_LOG."""
    log_path = RECEIPT_LOG_FILE
    parent = os.path.dirname(os.path.abspath(log_path))
    if parent:
        os.makedirs(parent, exist_ok=True)
    existing_raw = b""
    prev_hash = GENESIS_RECEIPT_HASH
    next_seq = 1
    if os.path.exists(log_path):
        with open(log_path, "rb") as rf:
            existing_raw = rf.read()
        non_empty = [ln.strip() for ln in existing_raw.splitlines() if ln.strip()]
        if non_empty:
            last_rec = json.loads(non_empty[-1].decode("utf-8"))
            prev_hash = str(last_rec.get("entry_hash", GENESIS_RECEIPT_HASH))
            next_seq = int(last_rec.get("seq", len(non_empty))) + 1
    payload = {
        "seq": next_seq,
        "ts": record.get("ts", ""),
        "id": record.get("id", "UNKNOWN"),
        "ans": record.get("ans", ""),
        "score": record.get("score", ""),
        "paper": record.get("paper", ""),
        "sha256": record.get("sha256", ""),
        "denies": str(record.get("denies", "0")),
        "prev_hash": prev_hash,
    }
    canon = canonical_receipt_json(payload)
    entry_hash = hashlib.sha256(canon).hexdigest()
    ed_seed = RECEIPT_ED25519_PRIV_SEED
    ed_pub = RECEIPT_ED25519_PUB_BYTES
    if ed_seed is not None and ed_pub is None:
        ed_pub = tsos_ed25519.public_key_from_seed(ed_seed)
    if RECEIPT_KEY or ed_seed is None:
        key = _ensure_receipt_key()
        entry_hmac = hmac.new(key.encode("utf-8"), canon, hashlib.sha256).hexdigest()
    else:
        entry_hmac = ""
    entry = dict(payload)
    entry["entry_hash"] = entry_hash
    entry["hmac"] = entry_hmac
    if ed_seed is not None and ed_pub is not None:
        entry["sig_alg"] = "ed25519"
        entry["ed25519_sig"] = tsos_ed25519.sign(ed_seed, canon).hex()
        entry["ed25519_pub"] = tsos_ed25519.pubkey_fingerprint(ed_pub)
    new_line = (json.dumps(entry, sort_keys=True, separators=(",", ":"), ensure_ascii=True) + "\n").encode("utf-8")
    tmp_path = log_path + ".tmp"
    with open(tmp_path, "wb") as wf:
        if existing_raw:
            wf.write(existing_raw)
            if not existing_raw.endswith(b"\n"):
                wf.write(b"\n")
        wf.write(new_line)
        wf.flush()
        os.fsync(wf.fileno())
    os.replace(tmp_path, log_path)
    return entry


class ExamHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def _send(self, code: int, body: bytes, content_type: str = "text/plain; charset=utf-8", extra_headers=None):
        self.send_response(code)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        if extra_headers:
            for k, v in extra_headers.items():
                self.send_header(k, v)
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def _handle_submit(self, params: dict):
        ts = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d %H:%M:%S UTC")
        cid = params.get("id", ["UNKNOWN"])[0]
        locked_key = STUDENT_PAPERS[cid]["answer_key"] if cid in STUDENT_PAPERS else None
        record = {
            "ts": ts,
            "id": cid,
            "ans": params.get("ans", [""])[0],
            "score": score_answer(params.get("ans", [""])[0], locked_key),
            "paper": params.get("paper", [""])[0],
            "sha256": params.get("sha256", [""])[0],
            "denies": params.get("denies", ["0"])[0],
        }
        record["sig"] = sign_record(record)
        append_submission(record)
        receipt = append_receipt(record)
        print(f"[EXAM-SUBMIT] {json.dumps(record)}", flush=True)
        print(f"[EXAM-RECEIPT] seq={receipt['seq']} id={receipt['id']} entry_hash={receipt['entry_hash'][:16]}", flush=True)
        self._send(200, f"ACCEPTED_LIVE sig={record['sig']}\n".encode("utf-8"))

    def do_GET(self):
        parsed = urlparse(self.path)
        if parsed.path.startswith("/exam.txt") or parsed.path.startswith("/paper"):
            qs = parse_qs(parsed.query)
            sid = qs.get("student", [""])[0].strip()
            fmt = qs.get("fmt", [""])[0].strip().lower()
            if sid:
                if not STUDENT_ID_RE.fullmatch(sid):
                    self._send(400, b"INVALID_STUDENT_ID\n")
                    return
                try:
                    body, body_sha16 = get_or_create_student_paper(sid, fmt=fmt)
                except PermissionError as exc:
                    print(f"[EXAM-LOCKED] student={sid} {exc}", flush=True)
                    self._send(403, f"TIME_LOCK_ACTIVE: {exc}\n".encode("utf-8"))
                    return
                print(f"[EXAM-PAPER] student={sid} served {len(body)} B body_sha256={body_sha16}", flush=True)
                self._send(200, body, extra_headers={"X-Paper-SHA256": body_sha16, "X-Student-ID": sid, "X-Exam-Duration": str(STUDENT_PAPERS.get(sid, {}).get("duration_secs", 180))})
                return
            if SEALED_PKG_PATH:
                self._send(400, b"STUDENT_ID_REQUIRED_FOR_SEALED_MODE\n")
                return
            body = LIVE_PAPER.encode("utf-8")
            print(f"[EXAM-PAPER] served {len(body)} B body_sha256={EXPECTED_PAPER_HASH}", flush=True)
            self._send(200, body)
            return
        if parsed.path.startswith("/checkpoint"):
            q = parse_qs(parsed.query)
            sid = str(q.get("id", ["UNKNOWN"])[0]).strip() or "UNKNOWN"
            ans = str(q.get("ans", [""])[0]).strip()
            CHECKPOINTS[sid] = {"ans": ans, "ts": int(time.time())}
            _save_checkpoints()
            print(f"[EXAM-CHECKPOINT] saved id={sid} len={len(ans)}", flush=True)
            self._send(200, f"CHECKPOINT_OK id={sid} len={len(ans)}\n".encode("utf-8"))
            return
        if parsed.path.startswith("/resume"):
            q = parse_qs(parsed.query)
            sid = str(q.get("id", ["UNKNOWN"])[0]).strip() or "UNKNOWN"
            rec = CHECKPOINTS.get(sid)
            if rec is None:
                self._send(404, b"NO_CHECKPOINT\n")
                return
            ans = rec["ans"]
            print(f"[EXAM-RESUME] served id={sid} len={len(ans)}", flush=True)
            self._send(200, f"RESUME_OK id={sid} ans={ans}\n".encode("utf-8"))
            return
        if parsed.path.startswith("/submit"):
            self._handle_submit(parse_qs(parsed.query))
            return
        if parsed.path == "/export.csv":
            out = io.StringIO()
            w = csv.writer(out)
            w.writerow(["ts", "id", "ans", "score", "paper_hash", "receipt_sha256", "denies", "integrity", "sig"])
            seen = set()
            seen_rcpts = set()
            for s in SUBMISSIONS:
                badge, _ = compute_integrity(s, seen, seen_rcpts)
                seen.add(str(s.get("id", "UNKNOWN")))
                r_val = str(s.get("sha256", "")).strip()
                if r_val and r_val != "00":
                    seen_rcpts.add(r_val)
                w.writerow([s.get("ts", ""), s.get("id", ""), s.get("ans", ""), s.get("score", ""),
                            s.get("paper", ""), s.get("sha256", ""), s.get("denies", "0"), badge, s.get("sig", "")])
            self._send(
                200,
                out.getvalue().encode("utf-8"),
                "text/csv; charset=utf-8",
                {"Content-Disposition": 'attachment; filename="traksha_exam_results.csv"'},
            )
            return
        if parsed.path in ("/admin", "/"):
            seen = set()
            seen_rcpts = set()
            computed = []
            for s in SUBMISSIONS:
                badge, color = compute_integrity(s, seen, seen_rcpts)
                seen.add(str(s.get("id", "UNKNOWN")))
                r_val = str(s.get("sha256", "")).strip()
                if r_val and r_val != "00":
                    seen_rcpts.add(r_val)
                computed.append((s, badge, color))
            rows = ""
            for s, badge, color in reversed(computed[-100:]):
                rows += (
                    "<tr>"
                    f"<td>{html.escape(str(s.get('ts', '')))}</td>"
                    f"<td><b>{html.escape(str(s.get('id', '')))}</b></td>"
                    f"<td>{html.escape(str(s.get('ans', '')))}</td>"
                    f"<td>{html.escape(str(s.get('score', '')))}</td>"
                    f"<td><span class='badge' style='background:{color}'>{html.escape(badge)}</span></td>"
                    f"<td><code>{html.escape(str(s.get('paper', ''))[:16])}</code></td>"
                    f"<td><code>{html.escape(str(s.get('sha256', ''))[:16])}</code></td>"
                    f"<td>{html.escape(str(s.get('denies', '0')))}</td>"
                    "</tr>"
                )
            if not rows:
                rows = "<tr><td colspan='8'>No submissions yet.</td></tr>"
            page = f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"><meta http-equiv="refresh" content="3">
<title>Traksha OS — Proctor Admin Console</title>
<style>
  body {{ font-family: system-ui, sans-serif; background: #0f172a; color: #e2e8f0; margin: 24px; }}
  .hdr {{ display: flex; justify-content: space-between; align-items: center; margin-bottom: 12px; }}
  h1 {{ font-size: 20px; margin: 0; }}
  .btn {{ background: #0284c7; color: #fff; text-decoration: none; padding: 8px 14px; border-radius: 6px; font-size: 13px; }}
  .sub {{ color: #94a3b8; font-size: 13px; margin-bottom: 18px; }}
  table {{ width: 100%; border-collapse: collapse; background: #1e293b; border-radius: 8px; overflow: hidden; }}
  th, td {{ padding: 10px 12px; border-bottom: 1px solid #334155; text-align: left; font-size: 13px; }}
  th {{ background: #0b1220; color: #38bdf8; }}
  .badge {{ padding: 2px 8px; border-radius: 999px; color: #fff; font-size: 11px; font-weight: 600; }}
  code {{ color: #a7f3d0; }}
</style>
</head>
<body>
  <div class="hdr">
    <h1>Traksha OS (TSOS) — Exam Vault Proctor Console</h1>
    <a class="btn" href="/export.csv">Export CSV</a>
  </div>
  <div class="sub">Developed by Tattvashila Labs | Expected Paper SHA-256: <code>{EXPECTED_PAPER_HASH}</code> | Key Loaded: {len(ANSWER_KEY)} Qs | Total Submissions: {len(SUBMISSIONS)} | Auto-refresh: 3s</div>
  <table>
    <thead><tr><th>Timestamp (UTC)</th><th>Candidate ID</th><th>Answer</th><th>Score</th><th>Integrity</th><th>Paper Hash</th><th>Receipt SHA-256</th><th>Denies</th></tr></thead>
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
    ap = argparse.ArgumentParser(description="Traksha OS Exam Vault Proctor Server")
    ap.add_argument("--paper", help="Path to UTF-8 question paper file")
    ap.add_argument("--key", help="Path to Q1=B answer key file")
    ap.add_argument("--port", type=int, default=PORT, help="Listen port (default: 8080)")
    ap.add_argument("--secret", default=SIGNING_SECRET, help="HMAC-SHA256 signing secret")
    ap.add_argument("--tls-cert", help="Optional PEM certificate for HTTPS")
    ap.add_argument("--tls-key", help="Optional PEM private key for HTTPS")
    ap.add_argument("--seed", default=EXAM_SEED, help="Master seed for parametric per-student exams")
    ap.add_argument("--sealed-pkg", help="Path to time-locked .tsospkg master pool")
    ap.add_argument("--seal-key-hex", help="64-hex master key for .tsospkg")
    ap.add_argument("--answer-key-json", help="Path to server-only *.answer_key.json")
    args = ap.parse_args()
    if args.paper:
        with open(args.paper, "r", encoding="utf-8") as pf:
            LIVE_PAPER = pf.read()
        EXPECTED_PAPER_HASH = hashlib.sha256(LIVE_PAPER.encode("utf-8")).hexdigest()[:16]
    if args.key:
        loaded_key = load_answer_key(args.key)
        if loaded_key:
            ANSWER_KEY = loaded_key
    PORT = args.port
    EXAM_SEED = args.seed
    if args.sealed_pkg:
        if not args.seal_key_hex:
            raise SystemExit("--seal-key-hex is required with --sealed-pkg")
        SEALED_PKG_PATH = args.sealed_pkg
        SEAL_MASTER_KEY = bytes.fromhex(args.seal_key_hex)
        if args.answer_key_json:
            with open(args.answer_key_json, "r", encoding="utf-8") as akf:
                SEALED_ANSWER_MAP = json.load(akf).get("answers", {})
    load_existing_submissions()
    SIGNING_SECRET = args.secret
    ed_pub_fp = configure_ed25519_from_env()
    if ed_pub_fp:
        print(f"[RECEIPT] Ed25519 signing enabled (pub_fp={ed_pub_fp}, log={RECEIPT_LOG_FILE})", flush=True)
    if os.environ.get("TSOS_RECEIPT_KEY"):
        RECEIPT_KEY = os.environ["TSOS_RECEIPT_KEY"]
        print(f"[RECEIPT] Audit receipt log={RECEIPT_LOG_FILE} (key loaded from TSOS_RECEIPT_KEY)", flush=True)
    elif not ed_pub_fp:
        _ensure_receipt_key()
        print(f"[RECEIPT] Audit receipt log={RECEIPT_LOG_FILE}", flush=True)
    httpd = HTTPServer((HOST, PORT), ExamHandler)
    scheme = "http"
    if args.tls_cert and args.tls_key:
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(certfile=args.tls_cert, keyfile=args.tls_key)
        httpd.socket = ctx.wrap_socket(httpd.socket, server_side=True)
        scheme = "https"
    print(f"[PROCTOR] Traksha OS Exam Server listening on {scheme}://{HOST}:{PORT}/admin (paper_sha256={EXPECTED_PAPER_HASH}, bytes={len(LIVE_PAPER.encode('utf-8'))})", flush=True)
    httpd.serve_forever()
