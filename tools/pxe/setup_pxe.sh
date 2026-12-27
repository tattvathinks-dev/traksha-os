#!/usr/bin/env bash
# Traksha OS (TSOS) — Developed by Tattvashila Labs
# Zero-USB Exam-Hall PXE Network Boot Setup (ProxyDHCP + TFTP + Read-Only HTTP)
#
# Default mode is safe DRY-RUN (--check): generates staged configs into
# /tmp/tsos_pxe_stage/ without requiring sudo or touching /etc.
# Zero GPL code is added to the TSOS kernel/runtime; dnsmasq is host-only tooling.
# Single ISO Rule: references ~/traksha-os/tsos.iso (Windows mirror:
# /mnt/c/Users/Dell/TrakshaOS-ISO/traksha-os-latest.iso) without creating copies.

set -euo pipefail

ATTRIBUTION="Traksha OS (TSOS) — Developed by Tattvashila Labs"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

DEFAULT_ISO="${HOME}/traksha-os/tsos.iso"
WIN_ISO_MIRROR="/mnt/c/Users/Dell/TrakshaOS-ISO/traksha-os-latest.iso"
DEFAULT_STAGE_DIR="/tmp/tsos_pxe_stage"
DEFAULT_HTTP_PORT="8000"

ISO_PATH="$DEFAULT_ISO"
IFACE=""
SERVER_IP=""
STAGE_DIR="$DEFAULT_STAGE_DIR"
HTTP_PORT="$DEFAULT_HTTP_PORT"
MODE="dry-run"

usage() {
    cat <<EOF
${ATTRIBUTION}
Usage: $(basename "$0") [OPTIONS]

Default mode is safe DRY-RUN / --check (writes only to --stage-dir, no sudo).

Options:
  --iso <path>        Path to TSOS ISO (default: ~/traksha-os/tsos.iso)
  --iface <nic>       LAN interface for ProxyDHCP (e.g. eth0, eno1)
  --server-ip <ip>    Static IPv4 address of this PXE/HTTP server
  --stage-dir <dir>   Output staging directory (default: /tmp/tsos_pxe_stage)
  --http-port <port>  Read-only HTTP ISO delivery port (default: 8000; avoids 8080/8443)
  --check             Safe dry-run mode (default; does not touch /etc)
  --apply             Install staged config to /etc/dnsmasq.d/ and /srv/tftp/tsos (requires root)
  -h, --help          Show this help message
EOF
}

is_valid_ipv4() {
    local ip="$1"
    [[ "$ip" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || return 1
    local IFS='.'
    local -a octets
    read -r -a octets <<< "$ip"
    local o
    for o in "${octets[@]}"; do
        (( 10#$o >= 0 && 10#$o <= 255 )) || return 1
    done
    return 0
}

is_valid_port() {
    local p="$1"
    [[ "$p" =~ ^[0-9]+$ ]] || return 1
    (( 10#$p >= 1 && 10#$p <= 65535 )) || return 1
    return 0
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --iso)
            [[ $# -ge 2 ]] || { echo "ERROR: --iso requires a value" >&2; exit 2; }
            ISO_PATH="$2"
            shift 2
            ;;
        --iface)
            [[ $# -ge 2 ]] || { echo "ERROR: --iface requires a value" >&2; exit 2; }
            IFACE="$2"
            shift 2
            ;;
        --server-ip)
            [[ $# -ge 2 ]] || { echo "ERROR: --server-ip requires a value" >&2; exit 2; }
            SERVER_IP="$2"
            shift 2
            ;;
        --stage-dir)
            [[ $# -ge 2 ]] || { echo "ERROR: --stage-dir requires a value" >&2; exit 2; }
            STAGE_DIR="$2"
            shift 2
            ;;
        --http-port)
            [[ $# -ge 2 ]] || { echo "ERROR: --http-port requires a value" >&2; exit 2; }
            HTTP_PORT="$2"
            shift 2
            ;;
        --check|--dry-run)
            MODE="dry-run"
            shift
            ;;
        --apply)
            MODE="apply"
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

# Auto-detect interface and IPv4 if omitted (dry-run falls back to safe placeholders).
if [[ -z "$IFACE" ]]; then
    if command -v ip >/dev/null 2>&1; then
        IFACE="$(ip -o route show default 2>/dev/null | awk '{print $5; exit}' || true)"
    fi
    if [[ -z "$IFACE" ]]; then
        if [[ "$MODE" == "apply" ]]; then
            echo "ERROR: --iface <nic> is required with --apply (could not auto-detect)" >&2
            exit 1
        fi
        IFACE="eth0"
    fi
fi

if [[ -z "$SERVER_IP" ]]; then
    if command -v ip >/dev/null 2>&1; then
        SERVER_IP="$(ip -4 -o addr show dev "$IFACE" scope global 2>/dev/null | awk '{print $4}' | cut -d/ -f1 | head -n1 || true)"
    fi
    if [[ -z "$SERVER_IP" ]]; then
        if [[ "$MODE" == "apply" ]]; then
            echo "ERROR: --server-ip <ip> is required with --apply (could not auto-detect)" >&2
            exit 1
        fi
        SERVER_IP="192.168.50.10"
    fi
fi

if ! is_valid_ipv4 "$SERVER_IP"; then
    echo "ERROR: Invalid IPv4 address for --server-ip: ${SERVER_IP}" >&2
    exit 2
fi

if ! is_valid_port "$HTTP_PORT"; then
    echo "ERROR: Invalid port for --http-port: ${HTTP_PORT}" >&2
    exit 2
fi

if [[ ! -f "$ISO_PATH" ]]; then
    echo "ERROR: ISO not found: ${ISO_PATH}" >&2
    echo "       Expected canonical ISO: ${DEFAULT_ISO}" >&2
    echo "       Windows mirror path:    ${WIN_ISO_MIRROR}" >&2
    exit 1
fi

SUBNET_NET="${SERVER_IP%.*}.0"
TFTP_DIR="${STAGE_DIR}/tftp"
HTTP_DIR="${STAGE_DIR}/http"
APPLY_TFTP_ROOT="/srv/tftp/tsos"
APPLY_DNSMASQ_CONF="/etc/dnsmasq.d/tsos-pxe.conf"

if [[ "$MODE" == "apply" ]]; then
    EFFECTIVE_TFTP_ROOT="$APPLY_TFTP_ROOT"
else
    EFFECTIVE_TFTP_ROOT="$TFTP_DIR"
fi

mkdir -p "$TFTP_DIR/boot" "$HTTP_DIR"

# 1. Compute and write exact ISO SHA-256 (matching `sha256sum ~/traksha-os/tsos.iso`).
SHA_FILE="${STAGE_DIR}/tsos.iso.sha256"
sha256sum "$ISO_PATH" > "$SHA_FILE"
ISO_SHA256="$(awk '{print $1}' "$SHA_FILE")"
ISO_BYTES="$(wc -c < "$ISO_PATH" | tr -d ' ')"

# Symlink canonical ISO into read-only HTTP docroot (zero duplicate ISO copies).
ln -sfn "$ISO_PATH" "${HTTP_DIR}/tsos.iso"
cp -f "$SHA_FILE" "${HTTP_DIR}/tsos.iso.sha256"

# 2. Verify/stage Limine bootloader artifacts (verified from verify.sh).
LIMINE_CONF_SRC="${REPO_ROOT}/iso_root/boot/limine/limine.conf"
LIMINE_BIOS_CD="${REPO_ROOT}/iso_root/boot/limine/limine-bios-cd.bin"
LIMINE_UEFI_CD="${REPO_ROOT}/iso_root/boot/limine/limine-uefi-cd.bin"
KERNEL_SRC="${REPO_ROOT}/iso_root/boot/tsos-kernel"

if [[ -f "$LIMINE_CONF_SRC" ]]; then
    cp -f "$LIMINE_CONF_SRC" "${TFTP_DIR}/limine.conf"
    LIMINE_CONF_STATUS="staged from iso_root/boot/limine/limine.conf"
else
    cat > "${TFTP_DIR}/limine.conf" <<'EOF'
timeout: 0
serial: yes

/Traksha OS (TSOS)
    protocol: limine
    path: boot():/boot/tsos-kernel
EOF
    LIMINE_CONF_STATUS="generated default (iso_root/boot/limine/limine.conf not found)"
fi

if [[ -f "$KERNEL_SRC" ]]; then
    ln -sfn "$KERNEL_SRC" "${TFTP_DIR}/boot/tsos-kernel"
    KERNEL_STATUS="linked from iso_root/boot/tsos-kernel"
else
    KERNEL_STATUS="missing (build via ./verify.sh first)"
fi

BIOS_CD_STATUS="missing"
[[ -f "$LIMINE_BIOS_CD" ]] && BIOS_CD_STATUS="verified (${LIMINE_BIOS_CD})"
UEFI_CD_STATUS="missing"
[[ -f "$LIMINE_UEFI_CD" ]] && UEFI_CD_STATUS="verified (${LIMINE_UEFI_CD})"

# Detect PXE-specific Limine binaries without assuming unverified paths exist.
BIOS_PXE_SRC=""
for cand in \
    "${REPO_ROOT}/iso_root/boot/limine/limine-bios-pxe.bin" \
    "${REPO_ROOT}/limine/limine-bios-pxe.bin"; do
    if [[ -f "$cand" ]]; then
        BIOS_PXE_SRC="$cand"
        break
    fi
done
if [[ -n "$BIOS_PXE_SRC" ]]; then
    cp -f "$BIOS_PXE_SRC" "${TFTP_DIR}/limine-bios-pxe.bin"
    BIOS_PXE_STATUS="staged from ${BIOS_PXE_SRC}"
else
    BIOS_PXE_STATUS="NOT FOUND — copy Limine limine-bios-pxe.bin into ${EFFECTIVE_TFTP_ROOT}/limine-bios-pxe.bin"
fi

UEFI_PXE_SRC=""
for cand in \
    "${REPO_ROOT}/iso_root/EFI/BOOT/BOOTX64.EFI" \
    "${REPO_ROOT}/limine/BOOTX64.EFI"; do
    if [[ -f "$cand" ]]; then
        UEFI_PXE_SRC="$cand"
        break
    fi
done
if [[ -n "$UEFI_PXE_SRC" ]]; then
    cp -f "$UEFI_PXE_SRC" "${TFTP_DIR}/BOOTX64.EFI"
    UEFI_PXE_STATUS="staged from ${UEFI_PXE_SRC}"
else
    UEFI_PXE_STATUS="NOT FOUND — extract/copy Limine BOOTX64.EFI into ${EFFECTIVE_TFTP_ROOT}/BOOTX64.EFI"
fi

# 3. Generate ProxyDHCP dnsmasq config (BIOS + UEFI x86_64; does NOT hijack DHCP).
DNSMASQ_CONF="${STAGE_DIR}/dnsmasq.conf"
cat > "$DNSMASQ_CONF" <<EOF
# ${ATTRIBUTION}
# ProxyDHCP + TFTP configuration for zero-USB exam-hall PXE boot.
# Mode: ${MODE}
# Generated for interface ${IFACE} / server IP ${SERVER_IP} / subnet ${SUBNET_NET}
#
# Safety:
# - port=0 disables DNS so this never interferes with the hall DNS resolver.
# - dhcp-range=${SUBNET_NET},proxy enables ProxyDHCP only (no IP leases issued,
#   existing exam-hall DHCP router remains authoritative).

port=0
interface=${IFACE}
bind-interfaces
log-dhcp
log-facility=-

# ProxyDHCP: reply with PXE boot info only; do NOT allocate IP addresses.
dhcp-range=${SUBNET_NET},proxy

# Client architecture classification (RFC 4578 DHCP option 93).
dhcp-match=set:bios,option:client-arch,0
dhcp-match=set:efi-x86_64,option:client-arch,7
dhcp-match=set:efi-x86_64,option:client-arch,9

# Legacy BIOS PXE boot (Limine PXE loader).
pxe-service=tag:bios,X86PC,"Traksha OS (TSOS) BIOS PXE",limine-bios-pxe.bin,${SERVER_IP}
dhcp-boot=tag:bios,limine-bios-pxe.bin,,${SERVER_IP}

# UEFI x86_64 PXE boot (Limine EFI loader).
pxe-service=tag:efi-x86_64,X86-64_EFI,"Traksha OS (TSOS) UEFI PXE",BOOTX64.EFI,${SERVER_IP}
pxe-service=tag:efi-x86_64,BC_EFI,"Traksha OS (TSOS) UEFI PXE",BOOTX64.EFI,${SERVER_IP}
dhcp-boot=tag:efi-x86_64,BOOTX64.EFI,,${SERVER_IP}

# Read-only TFTP root serving Limine loader, limine.conf, and boot/tsos-kernel.
enable-tftp
tftp-root=${EFFECTIVE_TFTP_ROOT}
EOF

# 4. Generate minimal zero-dep HTTP read-only manifest & server script.
HTTP_MANIFEST="${STAGE_DIR}/http_manifest.json"
cat > "$HTTP_MANIFEST" <<EOF
{
  "attribution": "${ATTRIBUTION}",
  "mode": "${MODE}",
  "iso_path": "${ISO_PATH}",
  "windows_iso_mirror": "${WIN_ISO_MIRROR}",
  "iso_sha256": "${ISO_SHA256}",
  "iso_bytes": ${ISO_BYTES},
  "bind_host": "${SERVER_IP}",
  "http_port": ${HTTP_PORT},
  "docroot": "${HTTP_DIR}",
  "read_only": true,
  "endpoints": {
    "iso": "http://${SERVER_IP}:${HTTP_PORT}/tsos.iso",
    "sha256": "http://${SERVER_IP}:${HTTP_PORT}/tsos.iso.sha256"
  },
  "note": "Zero external deps (python3 -m http.server). Bind to exam VLAN only; see PXE_BOOT_GUIDE.md for nginx alternative."
}
EOF

SERVE_HTTP_SH="${STAGE_DIR}/serve_http.sh"
cat > "$SERVE_HTTP_SH" <<EOF
#!/usr/bin/env bash
# ${ATTRIBUTION}
# Read-only HTTP ISO server (zero external dependencies) for fast LAN delivery.
#
# Optional nginx alternative (read-only location block):
#   server {
#       listen ${SERVER_IP}:${HTTP_PORT};
#       root ${HTTP_DIR};
#       autoindex off;
#       limit_except GET HEAD { deny all; }
#       location = /tsos.iso        { add_header Cache-Control "public, max-age=3600"; }
#       location = /tsos.iso.sha256 { default_type text/plain; }
#       location / { return 404; }
#   }
set -euo pipefail
echo "[TSOS-HTTP] ${ATTRIBUTION}"
echo "[TSOS-HTTP] Serving ${HTTP_DIR} (read-only) on http://${SERVER_IP}:${HTTP_PORT}/tsos.iso"
echo "[TSOS-HTTP] SHA-256: ${ISO_SHA256}"
exec python3 -m http.server "${HTTP_PORT}" --bind "${SERVER_IP}" --directory "${HTTP_DIR}"
EOF
chmod +x "$SERVE_HTTP_SH"

# 5. Apply only when explicitly requested with --apply.
if [[ "$MODE" == "apply" ]]; then
    if [[ "${EUID}" -ne 0 ]]; then
        echo "ERROR: --apply requires root (run with sudo)." >&2
        exit 1
    fi
    if ! command -v dnsmasq >/dev/null 2>&1; then
        echo "ERROR: dnsmasq is not installed. Install it first (e.g. apt install dnsmasq)." >&2
        exit 1
    fi
    mkdir -p "$APPLY_TFTP_ROOT/boot" "$(dirname "$APPLY_DNSMASQ_CONF")"
    cp -f "$DNSMASQ_CONF" "$APPLY_DNSMASQ_CONF"
    cp -f "${TFTP_DIR}/limine.conf" "${APPLY_TFTP_ROOT}/limine.conf"
    if [[ -e "${TFTP_DIR}/boot/tsos-kernel" ]]; then
        cp -Lf "${TFTP_DIR}/boot/tsos-kernel" "${APPLY_TFTP_ROOT}/boot/tsos-kernel"
    fi
    if [[ -f "${TFTP_DIR}/limine-bios-pxe.bin" ]]; then
        cp -f "${TFTP_DIR}/limine-bios-pxe.bin" "${APPLY_TFTP_ROOT}/limine-bios-pxe.bin"
    fi
    if [[ -f "${TFTP_DIR}/BOOTX64.EFI" ]]; then
        cp -f "${TFTP_DIR}/BOOTX64.EFI" "${APPLY_TFTP_ROOT}/BOOTX64.EFI"
    fi
    chmod -R a+rX "$APPLY_TFTP_ROOT"
    dnsmasq --test -C "$APPLY_DNSMASQ_CONF"
    echo "[PXE-APPLY] Installed ${APPLY_DNSMASQ_CONF} and populated ${APPLY_TFTP_ROOT}"
fi

# 6. Print clean readiness summary.
cat <<EOF
========================================================================
${ATTRIBUTION}
Zero-USB Exam-Hall PXE Readiness Summary
========================================================================
Mode              : ${MODE}
Interface         : ${IFACE}
Server IP / Net   : ${SERVER_IP} (ProxyDHCP subnet ${SUBNET_NET})
Canonical ISO     : ${ISO_PATH} (${ISO_BYTES} bytes)
Windows Mirror    : ${WIN_ISO_MIRROR}
ISO SHA-256       : ${ISO_SHA256}
Stage Directory   : ${STAGE_DIR}

Generated Artifacts:
  - ${DNSMASQ_CONF}
  - ${SHA_FILE}
  - ${HTTP_MANIFEST}
  - ${SERVE_HTTP_SH}
  - ${HTTP_DIR}/tsos.iso -> ${ISO_PATH}
  - ${TFTP_DIR}/limine.conf (${LIMINE_CONF_STATUS})

Bootloader Artifact Check (from verify.sh layout):
  - limine-bios-cd.bin  : ${BIOS_CD_STATUS}
  - limine-uefi-cd.bin  : ${UEFI_CD_STATUS}
  - boot/tsos-kernel    : ${KERNEL_STATUS}
  - limine-bios-pxe.bin : ${BIOS_PXE_STATUS}
  - BOOTX64.EFI         : ${UEFI_PXE_STATUS}

Next Step:
EOF

if [[ "$MODE" == "dry-run" ]]; then
    cat <<EOF
  1. Review ${DNSMASQ_CONF} and ${HTTP_MANIFEST}.
  2. Apply on the exam-hall LAN server:
     sudo ${REPO_ROOT}/tools/pxe/setup_pxe.sh --iso "${ISO_PATH}" --iface "${IFACE}" --server-ip "${SERVER_IP}" --http-port "${HTTP_PORT}" --apply
  3. Start read-only HTTP ISO server (separate terminal/service):
     ${SERVE_HTTP_SH}
  4. Start Exam Vault TLS proctor server on port 8443:
     python3 ${REPO_ROOT}/tools/exam_server.py --port 8443 --tls-cert <cert.pem> --tls-key <key.pem>
========================================================================
EOF
else
    cat <<EOF
  1. Start/reload dnsmasq using the validated ProxyDHCP config:
     sudo systemctl restart dnsmasq   # or: sudo dnsmasq -k -C ${APPLY_DNSMASQ_CONF}
  2. Start read-only HTTP ISO server:
     ${SERVE_HTTP_SH}
  3. Start Exam Vault TLS proctor server on port 8443:
     python3 ${REPO_ROOT}/tools/exam_server.py --port 8443 --tls-cert <cert.pem> --tls-key <key.pem>
========================================================================
EOF
fi
