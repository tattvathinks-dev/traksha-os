#!/usr/bin/env bash
# Traksha OS (TSOS) — Developed by Tattvashila Labs
# 1-Command Exam-Hall Demo Stack Launcher
#
# Launches:
#   1. Sovereign Authoring Portal  (tools/authoring_portal.py  -> 127.0.0.1:8090)
#   2. Exam Vault Proctor Server   (tools/exam_server.py       -> 0.0.0.0:8080 or TLS 8443)
#   3. Live Proctor Fleet Monitor  (tools/proctor_dashboard.py -> 127.0.0.1:8095)
#
# Zero external dependencies, zero-GPL.
# Single ISO Rule: references ~/traksha-os/tsos.iso only (never copies or versions ISO).

set -euo pipefail

ATTRIBUTION="Traksha OS (TSOS) — Developed by Tattvashila Labs"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

STATE_DIR="/tmp/tsos_demo_stack"
ISO_PATH="${HOME}/traksha-os/tsos.iso"
AUTHORING_PORT="8090"
EXAM_PORT=""
MONITOR_PORT="8095"
TLS_CERT=""
TLS_KEY=""
DRY_RUN="0"

usage() {
    cat <<EOF
${ATTRIBUTION}
Usage: $(basename "$0") [OPTIONS]

Options:
  --state-dir <dir>        Shared state dir (default: /tmp/tsos_demo_stack)
  --iso <path>             Path to canonical TSOS ISO (default: ~/traksha-os/tsos.iso)
  --authoring-port <port>  Authoring portal port (default: 8090)
  --exam-port <port>       Exam server port (default: 8080, or 8443 when TLS cert/key set)
  --monitor-port <port>    Proctor dashboard port (default: 8095)
  --tls-cert <pem>         Optional PEM certificate for exam_server.py HTTPS
  --tls-key <pem>          Optional PEM private key for exam_server.py HTTPS
  --dry-run                Print resolved commands, URLs, and QEMU command without launching
  -h, --help               Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --state-dir)
            [[ $# -ge 2 ]] || { echo "ERROR: --state-dir requires a value" >&2; exit 2; }
            STATE_DIR="$2"
            shift 2
            ;;
        --iso)
            [[ $# -ge 2 ]] || { echo "ERROR: --iso requires a value" >&2; exit 2; }
            ISO_PATH="$2"
            shift 2
            ;;
        --authoring-port)
            [[ $# -ge 2 ]] || { echo "ERROR: --authoring-port requires a value" >&2; exit 2; }
            AUTHORING_PORT="$2"
            shift 2
            ;;
        --exam-port)
            [[ $# -ge 2 ]] || { echo "ERROR: --exam-port requires a value" >&2; exit 2; }
            EXAM_PORT="$2"
            shift 2
            ;;
        --monitor-port)
            [[ $# -ge 2 ]] || { echo "ERROR: --monitor-port requires a value" >&2; exit 2; }
            MONITOR_PORT="$2"
            shift 2
            ;;
        --tls-cert)
            [[ $# -ge 2 ]] || { echo "ERROR: --tls-cert requires a value" >&2; exit 2; }
            TLS_CERT="$2"
            shift 2
            ;;
        --tls-key)
            [[ $# -ge 2 ]] || { echo "ERROR: --tls-key requires a value" >&2; exit 2; }
            TLS_KEY="$2"
            shift 2
            ;;
        --dry-run)
            DRY_RUN="1"
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "ERROR: Unknown option: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

if [[ ( -n "$TLS_CERT" && -z "$TLS_KEY" ) || ( -z "$TLS_CERT" && -n "$TLS_KEY" ) ]]; then
    echo "ERROR: --tls-cert and --tls-key must be supplied together" >&2
    exit 2
fi

EXAM_SCHEME="http"
if [[ -n "$TLS_CERT" && -n "$TLS_KEY" ]]; then
    EXAM_SCHEME="https"
fi

if [[ -z "$EXAM_PORT" ]]; then
    if [[ "$EXAM_SCHEME" == "https" ]]; then
        EXAM_PORT="8443"
    else
        EXAM_PORT="8080"
    fi
fi

# Shared persistent state paths inside STATE_DIR.
AUTHORING_OUT_DIR="${STATE_DIR}/authoring_out"
AUTHORING_AUDIT_FILE="${STATE_DIR}/authoring_audit.jsonl"
CHECKPOINT_FILE="${STATE_DIR}/checkpoints.json"
RECEIPT_LOG_FILE="${STATE_DIR}/receipts.jsonl"
RECEIPT_KEY_FILE="${STATE_DIR}/receipt.key"

mkdir -p "$STATE_DIR" "$AUTHORING_OUT_DIR"

# Generate or reuse persistent 256-bit CSPRNG receipt signing key (chmod 600).
KEY_STATUS="reused"
if [[ ! -s "$RECEIPT_KEY_FILE" ]]; then
    python3 -c 'import secrets; print(secrets.token_hex(32))' > "$RECEIPT_KEY_FILE"
    KEY_STATUS="generated"
fi
chmod 600 "$RECEIPT_KEY_FILE"
TSOS_RECEIPT_KEY_VAL="$(tr -d '[:space:]' < "$RECEIPT_KEY_FILE")"

# Resolve exact service commands (secrets passed via env, never argv).
PAPER_FILE="${REPO_ROOT}/tools/sample_paper.txt"
KEY_FILE="${REPO_ROOT}/tools/sample_key.txt"

AUTH_CMD="python3 -u tools/authoring_portal.py --host 127.0.0.1 --port ${AUTHORING_PORT}"
EXAM_ARGS=(
    --paper "$PAPER_FILE"
    --key "$KEY_FILE"
    --port "$EXAM_PORT"
)
if [[ "$EXAM_SCHEME" == "https" ]]; then
    EXAM_ARGS+=(--tls-cert "$TLS_CERT" --tls-key "$TLS_KEY")
fi
EXAM_CMD="python3 -u tools/exam_server.py ${EXAM_ARGS[*]}"
MONITOR_CMD="python3 -u tools/proctor_dashboard.py --host 127.0.0.1 --port ${MONITOR_PORT} --checkpoint-file ${CHECKPOINT_FILE} --receipt-log ${RECEIPT_LOG_FILE}"
VERIFY_CMD="python3 tools/verify_receipt.py ${RECEIPT_LOG_FILE} --key \"\$(cat ${RECEIPT_KEY_FILE})\""
QEMU_CMD="qemu-system-x86_64 -m 512M -cdrom ${ISO_PATH} -nic user,model=e1000 -display gtk -serial stdio"

cat <<EOF
========================================================================
${ATTRIBUTION}
Exam-Hall Demo Stack ($([[ "$DRY_RUN" == "1" ]] && echo "DRY-RUN" || echo "LIVE"))
========================================================================
State Directory     : ${STATE_DIR}
TSOS_RECEIPT_KEY    : ${RECEIPT_KEY_FILE} (${KEY_STATUS}, chmod 600)
TSOS_CHECKPOINT_FILE: ${CHECKPOINT_FILE}
TSOS_RECEIPT_LOG    : ${RECEIPT_LOG_FILE}
TSOS_AUTHORING_OUT  : ${AUTHORING_OUT_DIR}
TSOS_AUTHORING_AUDIT: ${AUTHORING_AUDIT_FILE}

URLs:
  Authoring Portal  : http://127.0.0.1:${AUTHORING_PORT}
  Exam Proctor Admin: ${EXAM_SCHEME}://127.0.0.1:${EXAM_PORT}/admin
  Fleet Monitor UI  : http://127.0.0.1:${MONITOR_PORT}
  Fleet Monitor API : http://127.0.0.1:${MONITOR_PORT}/api/status

Resolved Service Commands (shared env exported to all processes):
  [1] ${AUTH_CMD}
  [2] ${EXAM_CMD}
  [3] ${MONITOR_CMD}

Offline Receipt Audit Command:
  ${VERIFY_CMD}

QEMU Boot Command (Single ISO Rule):
  ${QEMU_CMD}
========================================================================
EOF

if [[ "$DRY_RUN" == "1" ]]; then
    exit 0
fi

cd "$REPO_ROOT"

if [[ ! -f "$ISO_PATH" ]]; then
    echo "WARN: Canonical ISO not found at ${ISO_PATH} (run ./verify.sh before QEMU boot)." >&2
fi

export TSOS_RECEIPT_KEY="$TSOS_RECEIPT_KEY_VAL"
export TSOS_CHECKPOINT_FILE="$CHECKPOINT_FILE"
export TSOS_RECEIPT_LOG="$RECEIPT_LOG_FILE"
export TSOS_AUTHORING_AUDIT="$AUTHORING_AUDIT_FILE"
export TSOS_AUTHORING_OUT="$AUTHORING_OUT_DIR"

PIDS=()
cleanup() {
    local code=$?
    trap - EXIT INT TERM
    if [[ "${#PIDS[@]}" -gt 0 ]]; then
        echo ""
        echo "[DEMO-STACK] Stopping background services (${PIDS[*]})..."
        for pid in "${PIDS[@]}"; do
            kill "$pid" 2>/dev/null || true
        done
        for pid in "${PIDS[@]}"; do
            wait "$pid" 2>/dev/null || true
        done
    fi
    exit "$code"
}
trap cleanup EXIT INT TERM

python3 -u tools/authoring_portal.py --host 127.0.0.1 --port "$AUTHORING_PORT" \
    > "${STATE_DIR}/authoring_portal.log" 2>&1 &
PIDS+=("$!")

python3 -u tools/exam_server.py "${EXAM_ARGS[@]}" \
    > "${STATE_DIR}/exam_server.log" 2>&1 &
PIDS+=("$!")

python3 -u tools/proctor_dashboard.py \
    --host 127.0.0.1 \
    --port "$MONITOR_PORT" \
    --checkpoint-file "$CHECKPOINT_FILE" \
    --receipt-log "$RECEIPT_LOG_FILE" \
    > "${STATE_DIR}/proctor_dashboard.log" 2>&1 &
PIDS+=("$!")

sleep 1
for pid in "${PIDS[@]}"; do
    if ! kill -0 "$pid" 2>/dev/null; then
        echo "ERROR: Service PID ${pid} exited prematurely. Check logs in ${STATE_DIR}/" >&2
        exit 1
    fi
done

echo "[DEMO-STACK] All 3 services running (logs in ${STATE_DIR}/*.log). Press Ctrl-C to stop."
wait
