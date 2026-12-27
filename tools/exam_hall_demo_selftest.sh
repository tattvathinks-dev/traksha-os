#!/usr/bin/env bash
# Traksha OS (TSOS) — Developed by Tattvashila Labs
# Self-test for tools/exam_hall_demo.sh (safe --dry-run check; cleans up temp dir).

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

LAUNCHER="tools/exam_hall_demo.sh"
TMP_STATE="$(mktemp -d /tmp/tsos_demo_selftest.XXXXXX)"

cleanup() {
    rm -rf "$TMP_STATE"
}
trap cleanup EXIT

echo "=== [1/4] Syntax check: bash -n ${LAUNCHER} ==="
bash -n "$LAUNCHER"
echo "PASS: bash -n ${LAUNCHER}"

echo "=== [2/4] Dry-run with temp state dir ==="
OUT1="$(bash "$LAUNCHER" --dry-run --state-dir "$TMP_STATE")"
echo "$OUT1"

KEY_FILE="${TMP_STATE}/receipt.key"
[[ -s "$KEY_FILE" ]] || { echo "FAIL: missing or empty ${KEY_FILE}" >&2; exit 1; }
KEY1="$(tr -d '[:space:]' < "$KEY_FILE")"
[[ "$KEY1" =~ ^[0-9a-f]{64}$ ]] || { echo "FAIL: receipt.key is not 64-hex chars" >&2; exit 1; }
MODE="$(stat -c '%a' "$KEY_FILE")"
[[ "$MODE" == "600" ]] || { echo "FAIL: receipt.key mode is ${MODE}, expected 600" >&2; exit 1; }
echo "PASS: receipt.key generated (64-hex, chmod 600)"

echo "=== [3/4] Verify key reuse on second dry-run ==="
OUT2="$(bash "$LAUNCHER" --dry-run --state-dir "$TMP_STATE")"
KEY2="$(tr -d '[:space:]' < "$KEY_FILE")"
[[ "$KEY1" == "$KEY2" ]] || { echo "FAIL: receipt.key was not reused across runs" >&2; exit 1; }
echo "$OUT2" | grep -q "(reused, chmod 600)" || { echo "FAIL: expected reused status line" >&2; exit 1; }
echo "PASS: receipt.key reused cleanly"

echo "=== [4/4] Assert service commands, shared env vars, URLs, verifier, and QEMU ==="
for needle in \
    "Traksha OS (TSOS) — Developed by Tattvashila Labs" \
    "tools/authoring_portal.py" \
    "tools/exam_server.py" \
    "tools/proctor_dashboard.py" \
    "tools/verify_receipt.py" \
    "TSOS_RECEIPT_KEY" \
    "TSOS_CHECKPOINT_FILE" \
    "TSOS_RECEIPT_LOG" \
    "${TMP_STATE}/checkpoints.json" \
    "${TMP_STATE}/receipts.jsonl" \
    "http://127.0.0.1:8090" \
    "http://127.0.0.1:8095" \
    "qemu-system-x86_64" \
    "tsos.iso"; do
    echo "$OUT1" | grep -qF "$needle" || { echo "FAIL: missing '${needle}' in dry-run output" >&2; exit 1; }
done

# Ensure the raw secret key value is NOT echoed into output.
if echo "$OUT1" | grep -qF "$KEY1"; then
    echo "FAIL: raw TSOS_RECEIPT_KEY value leaked into stdout" >&2
    exit 1
fi
echo "PASS: All 3 service commands, env vars, URLs, verifier, and QEMU command verified (no key leak)"

echo "ALL EXAM-HALL DEMO SELFTESTS PASSED"
