#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
(pkill -f exam_server.py 2>/dev/null || true)
python3 -u tools/exam_server.py --paper tools/sample_paper.txt --port 8080 > /tmp/tsos_demo_srv.log 2>&1 &
SRV_PID=$!
trap 'kill $SRV_PID 2>/dev/null || true' EXIT
sleep 1
echo "========================================================"
echo "Traksha OS (TSOS) v32.1.0 — Exam Vault Live Demo"
echo "Proctor Console : http://localhost:8080/admin"
echo "CSV Export      : http://localhost:8080/export.csv"
echo "Inside OS       : exam id TSOS-2026 | exam lock 10.0.2.2"
echo "                  exam fetch | exam kiosk | exam upload"
echo "========================================================"
qemu-system-x86_64 -m 512M -cdrom tsos.iso -display gtk -serial stdio
