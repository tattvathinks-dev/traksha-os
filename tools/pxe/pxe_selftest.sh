#!/usr/bin/env bash
# Traksha OS (TSOS) — Developed by Tattvashila Labs
# Self-test for tools/pxe/setup_pxe.sh (safe dry-run verification; no sudo required).

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

SELFTEST_DIR="/tmp/tsos_pxe_selftest"
ISO_PATH="${HOME}/traksha-os/tsos.iso"
SETUP_SH="tools/pxe/setup_pxe.sh"

cleanup() {
    rm -rf "$SELFTEST_DIR"
}
trap cleanup EXIT

rm -rf "$SELFTEST_DIR"

echo "=== [1/4] Syntax check: bash -n ${SETUP_SH} ==="
bash -n "$SETUP_SH"
echo "PASS: bash -n ${SETUP_SH}"

echo "=== [2/4] Dry-run stage generation ==="
[[ -f "$ISO_PATH" ]] || { echo "FAIL: canonical ISO missing at ${ISO_PATH}" >&2; exit 1; }
bash "$SETUP_SH" \
    --stage-dir "$SELFTEST_DIR" \
    --server-ip 192.168.50.10 \
    --iface eth0

echo "=== [3/4] Asserting generated artifacts ==="
DNSMASQ_CONF="${SELFTEST_DIR}/dnsmasq.conf"
SHA_FILE="${SELFTEST_DIR}/tsos.iso.sha256"
HTTP_MANIFEST="${SELFTEST_DIR}/http_manifest.json"
SERVE_HTTP_SH="${SELFTEST_DIR}/serve_http.sh"

[[ -s "$DNSMASQ_CONF" ]] || { echo "FAIL: missing or empty ${DNSMASQ_CONF}" >&2; exit 1; }
grep -q "port=0" "$DNSMASQ_CONF" || { echo "FAIL: dnsmasq.conf missing port=0" >&2; exit 1; }
grep -q "dhcp-range=192.168.50.0,proxy" "$DNSMASQ_CONF" || { echo "FAIL: dnsmasq.conf missing ProxyDHCP range" >&2; exit 1; }
grep -q "interface=eth0" "$DNSMASQ_CONF" || { echo "FAIL: dnsmasq.conf missing interface=eth0" >&2; exit 1; }
grep -q "limine-bios-pxe.bin" "$DNSMASQ_CONF" || { echo "FAIL: dnsmasq.conf missing Legacy BIOS PXE entry" >&2; exit 1; }
grep -q "BOOTX64.EFI" "$DNSMASQ_CONF" || { echo "FAIL: dnsmasq.conf missing UEFI x86_64 PXE entry" >&2; exit 1; }
echo "PASS: dnsmasq.conf verified (ProxyDHCP, port=0, BIOS + UEFI x86_64)"

[[ -s "$SHA_FILE" ]] || { echo "FAIL: missing or empty ${SHA_FILE}" >&2; exit 1; }
EXPECTED_SHA="$(sha256sum "$ISO_PATH")"
ACTUAL_SHA="$(cat "$SHA_FILE")"
if [[ "$ACTUAL_SHA" != "$EXPECTED_SHA" ]]; then
    echo "FAIL: tsos.iso.sha256 mismatch" >&2
    echo "  expected: ${EXPECTED_SHA}" >&2
    echo "  actual:   ${ACTUAL_SHA}" >&2
    exit 1
fi
echo "PASS: tsos.iso.sha256 exact match with sha256sum ${ISO_PATH}"

[[ -s "$HTTP_MANIFEST" ]] || { echo "FAIL: missing or empty ${HTTP_MANIFEST}" >&2; exit 1; }
python3 -m json.tool "$HTTP_MANIFEST" >/dev/null
echo "PASS: http_manifest.json exists, non-empty, valid JSON"

[[ -s "$SERVE_HTTP_SH" ]] || { echo "FAIL: missing or empty ${SERVE_HTTP_SH}" >&2; exit 1; }
bash -n "$SERVE_HTTP_SH"
echo "PASS: serve_http.sh exists, non-empty, bash -n OK"

echo "=== [4/4] All PXE selftest checks PASSED ==="
