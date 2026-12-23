#!/usr/bin/env python3
"""Minimal Exam Vault HTTP Server for Traksha OS (TSOS) — Tattvashila Labs."""
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlparse, parse_qs
import hashlib, datetime

PAPER = (
    "Q1. Which ring executes the TSOS bare-metal kernel?|Ring 3 (User)|Ring 0 (Kernel)|Ring 2|Hypervisor\n"
    "Q2. What opcode policy protects the internal NVMe?|0x01 WRITE|0x02 READ-ONLY|0x09 FORMAT|0x00 RESET\n"
    "Q3. Which algorithm signs the Exam Vault receipt?|MD5|CRC32|SHA-256|Base64\n"
).encode("utf-8")

PAPER_SHA = hashlib.sha256(PAPER).hexdigest()

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        p = urlparse(self.path)
        if p.path in ("/exam.txt", "/paper"):
            self.send_response(200)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Content-Length", str(len(PAPER)))
            self.send_header("X-Paper-SHA256", PAPER_SHA)
            self.end_headers()
            self.wfile.write(PAPER)
            print(f"[SERVER] Served LIVE paper ({len(PAPER)}B, sha256={PAPER_SHA[:16]}...)")
            return
        if p.path == "/submit":
            qs = parse_qs(p.query)
            ts = datetime.datetime.utcnow().strftime("%Y-%m-%d %H:%M:%S UTC")
            print(f"[SERVER] ACCEPTED_LIVE @ {ts} | {qs}")
            body = b"ACCEPTED_LIVE\n"
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_response(404)
        self.end_headers()

    def log_message(self, fmt, *args):
        pass

if __name__ == "__main__":
    print(f"Exam Vault Server listening on http://0.0.0.0:8080  (paper sha256={PAPER_SHA[:16]}...)")
    HTTPServer(("0.0.0.0", 8080), Handler).serve_forever()
