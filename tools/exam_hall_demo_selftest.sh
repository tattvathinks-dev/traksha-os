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

ED_PRIV_FILE="${TMP_STATE}/receipt_ed25519.key"
ED_PUB_FILE="${TMP_STATE}/receipt_ed25519.pub"
[[ -s "$ED_PRIV_FILE" ]] || { echo "FAIL: missing or empty ${ED_PRIV_FILE}" >&2; exit 1; }
[[ -s "$ED_PUB_FILE" ]] || { echo "FAIL: missing or empty ${ED_PUB_FILE}" >&2; exit 1; }
ED_MODE="$(stat -c '%a' "$ED_PRIV_FILE")"
[[ "$ED_MODE" == "600" ]] || { echo "FAIL: receipt_ed25519.key mode is ${ED_MODE}, expected 600" >&2; exit 1; }
grep -q "BEGIN PRIVATE KEY" "$ED_PRIV_FILE" || { echo "FAIL: receipt_ed25519.key is not PKCS#8 PEM" >&2; exit 1; }
grep -q "BEGIN PUBLIC KEY" "$ED_PUB_FILE" || { echo "FAIL: receipt_ed25519.pub is not SPKI PEM" >&2; exit 1; }
ED_PRIV_SHA1="$(sha256sum "$ED_PRIV_FILE" | awk '{print $1}')"
ED_PUB_SHA1="$(sha256sum "$ED_PUB_FILE" | awk '{print $1}')"
ED_SEED_HEX="$(TSOS_TOOLS_DIR="${REPO_ROOT}/tools" ED_PRIV_IN="$ED_PRIV_FILE" python3 -c 'import os, sys; sys.path.insert(0, os.environ["TSOS_TOOLS_DIR"]); import tsos_ed25519; print(tsos_ed25519.load_private_key_file(os.environ["ED_PRIV_IN"]).hex())')"
ED_PEM_BODY="$(grep -v '^-----' "$ED_PRIV_FILE" | tr -d '[:space:]')"
echo "PASS: Ed25519 keypair generated (receipt_ed25519.key chmod 600 + receipt_ed25519.pub)"

echo "=== [3/4] Verify key reuse on second dry-run ==="
OUT2="$(bash "$LAUNCHER" --dry-run --state-dir "$TMP_STATE")"
KEY2="$(tr -d '[:space:]' < "$KEY_FILE")"
[[ "$KEY1" == "$KEY2" ]] || { echo "FAIL: receipt.key was not reused across runs" >&2; exit 1; }
echo "$OUT2" | grep -q "(reused, chmod 600)" || { echo "FAIL: expected reused status line" >&2; exit 1; }
ED_PRIV_SHA2="$(sha256sum "$ED_PRIV_FILE" | awk '{print $1}')"
ED_PUB_SHA2="$(sha256sum "$ED_PUB_FILE" | awk '{print $1}')"
[[ "$ED_PRIV_SHA1" == "$ED_PRIV_SHA2" ]] || { echo "FAIL: receipt_ed25519.key was not reused across runs" >&2; exit 1; }
[[ "$ED_PUB_SHA1" == "$ED_PUB_SHA2" ]] || { echo "FAIL: receipt_ed25519.pub was not reused across runs" >&2; exit 1; }
echo "$OUT2" | grep -E "TSOS_RECEIPT_ED25519_PRIV_KEY.*\(reused, chmod 600\)" >/dev/null || { echo "FAIL: expected Ed25519 reused status line" >&2; exit 1; }
echo "PASS: receipt.key and Ed25519 keypair reused cleanly"

echo "=== [4/4] Assert service commands, shared env vars, URLs, verifier, and QEMU ==="
for needle in \
    "Traksha OS (TSOS) — Developed by Tattvashila Labs" \
    "tools/authoring_portal.py" \
    "tools/exam_server.py" \
    "tools/proctor_dashboard.py" \
    "tools/verify_receipt.py" \
    "TSOS_RECEIPT_KEY" \
    "TSOS_RECEIPT_ED25519_PRIV_KEY" \
    "TSOS_RECEIPT_ED25519_PUB" \
    "TSOS_CHECKPOINT_FILE" \
    "TSOS_RECEIPT_LOG" \
    "--pubkey ${TMP_STATE}/receipt_ed25519.pub" \
    "fp=" \
    "${TMP_STATE}/checkpoints.json" \
    "${TMP_STATE}/receipts.jsonl" \
    "http://127.0.0.1:8090" \
    "http://127.0.0.1:8095" \
    "qemu-system-x86_64" \
    "tsos.iso"; do
    echo "$OUT1" | grep -qF -- "$needle" || { echo "FAIL: missing '${needle}' in dry-run output" >&2; exit 1; }
done

# Ensure raw secret key values (HMAC and Ed25519 seed/PEM body) are NOT echoed into output.
if echo "$OUT1" | grep -qF "$KEY1"; then
    echo "FAIL: raw TSOS_RECEIPT_KEY value leaked into stdout" >&2
    exit 1
fi
if echo "$OUT1" | grep -qF -- "$ED_SEED_HEX" || echo "$OUT2" | grep -qF -- "$ED_SEED_HEX"; then
    echo "FAIL: raw Ed25519 private seed leaked into stdout" >&2
    exit 1
fi
if echo "$OUT1" | grep -qF -- "$ED_PEM_BODY" || echo "$OUT2" | grep -qF -- "$ED_PEM_BODY"; then
    echo "FAIL: raw Ed25519 private PEM body leaked into stdout" >&2
    exit 1
fi
echo "PASS: All 3 service commands, env vars, --pubkey wiring, URLs, verifier, and QEMU verified (zero secret leaks)"

echo "ALL EXAM-HALL DEMO SELFTESTS PASSED"
