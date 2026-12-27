#!/usr/bin/env bash
# Traksha OS (TSOS) — Developed by Tattvashila Labs
# Pre-Pilot Real Hardware Readiness Survey (v34.13.0)
#
# STRICTLY READ-ONLY: Does not write to disks, NVMe namespaces, EFI variables,
# BIOS/UEFI settings, or network state. Optional --out <path> writes only the
# plain-text survey report to the requested path.
# Zero GPL code is added to the TSOS kernel/runtime; this is host-side tooling.

set -euo pipefail

ATTRIBUTION="Traksha OS (TSOS) — Developed by Tattvashila Labs"
TOOL_VERSION="v34.13.0"

OUT_PATH=""
RUN_SELFTEST=0
SELFTEST_TMPDIR=""

usage() {
    cat <<EOF
${ATTRIBUTION}
Pre-Pilot Hardware Survey (${TOOL_VERSION}) — STRICTLY READ-ONLY

Usage: $(basename "$0") [OPTIONS]

Options:
  --out <path>   Write the survey report to <path> (default: stdout)
  --selftest     Run self-test checks (live read-only scan + mock NIC/fallback tests)
  -h, --help     Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --out)
            if [[ $# -lt 2 || -z "$2" ]]; then
                echo "ERROR: --out requires a file path" >&2
                exit 2
            fi
            OUT_PATH="$2"
            shift 2
            ;;
        --selftest)
            RUN_SELFTEST=1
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

# Known Intel e1000 PCI IDs supported by the current live TSOS e1000 path.
# Other Ethernet/Network devices (including Realtek r8169 and Intel e1000e)
# are flagged for pilot readiness tracking (see docs/UPGRADE_ROADMAP.md).
classify_nic_line() {
    local line="$1"
    local pci_id=""
    local lower=""
    lower="$(printf '%s' "$line" | tr '[:upper:]' '[:lower:]')"

    if [[ "$lower" =~ ([0-9a-f]{4}:[0-9a-f]{4}) ]]; then
        pci_id="${BASH_REMATCH[1]}"
    fi

    case "$pci_id" in
        8086:100e|8086:100f|8086:1010|8086:1011|8086:1013|8086:1015|8086:1016)
            printf 'OK (e1000)'
            return 0
            ;;
        8086:1017|8086:1018|8086:1019|8086:101a|8086:101d|8086:101e|8086:1026)
            printf 'OK (e1000)'
            return 0
            ;;
        8086:1027|8086:1028|8086:1075|8086:1076|8086:1077|8086:1079|8086:107a)
            printf 'OK (e1000)'
            return 0
            ;;
        8086:107b|8086:107c|8086:107d|8086:108a|8086:1098|8086:1099|8086:10b5)
            printf 'OK (e1000)'
            return 0
            ;;
    esac

    if [[ "$lower" =~ driver=e1000([^e0-9a-z]|$) ]]; then
        printf 'OK (e1000)'
        return 0
    fi

    case "$pci_id" in
        10ec:8168|10ec:8169|10ec:8161|10ec:8136|10ec:8125|10ec:8162)
            printf 'FLAG_NON_E1000 (Realtek r8169 family — queued in roadmap)'
            return 0
            ;;
        8086:15b7|8086:15b8|8086:15bb|8086:15bc|8086:15bd|8086:15be)
            printf 'FLAG_NON_E1000 (Intel e1000e I217/I218/I219 family — queued in roadmap)'
            return 0
            ;;
        8086:15d7|8086:15d8|8086:15f4|8086:15f9|8086:15fa|8086:15fb|8086:15fc)
            printf 'FLAG_NON_E1000 (Intel e1000e I217/I218/I219 family — queued in roadmap)'
            return 0
            ;;
        8086:0d4c|8086:0d4d|8086:0d4e|8086:0d4f|8086:1a1c|8086:1a1d|8086:1a1e|8086:1a1f)
            printf 'FLAG_NON_E1000 (Intel e1000e I217/I218/I219 family — queued in roadmap)'
            return 0
            ;;
        8086:153a|8086:153b|8086:1559|8086:155a|8086:156f|8086:1570|8086:15a0|8086:15a1|8086:15a2|8086:15a3)
            printf 'FLAG_NON_E1000 (Intel e1000e I217/I218/I219 family — queued in roadmap)'
            return 0
            ;;
    esac

    if [[ "$lower" == *"rtl8111"* || "$lower" == *"rtl8168"* || "$lower" == *"rtl8169"* || "$lower" == *"driver=r8169"* ]]; then
        printf 'FLAG_NON_E1000 (Realtek r8169 family — queued in roadmap)'
    elif [[ "$lower" == *"i219"* || "$lower" == *"i218"* || "$lower" == *"i217"* || "$lower" == *"driver=e1000e"* ]]; then
        printf 'FLAG_NON_E1000 (Intel e1000e family — queued in roadmap)'
    else
        printf 'FLAG_NON_E1000 (verify TSOS driver support before pilot)'
    fi
}

read_first_line() {
    local file="$1"
    if [[ -r "$file" ]]; then
        head -n 1 "$file" 2>/dev/null | tr -d '\r' || true
    fi
}

collect_sys_class_net() {
    local net_root="${1:-/sys/class/net}"
    local found=0
    local entry iface iface_type vendor device driver operstate addr pci_id line

    if [[ ! -d "$net_root" ]]; then
        printf '  (unavailable: %s does not exist)\n' "$net_root"
        return 0
    fi

    for entry in "$net_root"/*; do
        [[ -e "$entry" ]] || continue
        iface="$(basename "$entry")"
        [[ "$iface" == "lo" ]] && continue
        iface_type="$(read_first_line "$entry/type")"
        # Skip non-Ethernet links when type is known (ARPHRD_ETHER=1), unless it has a PCI device.
        if [[ -n "$iface_type" && "$iface_type" != "1" && ! -e "$entry/device" ]]; then
            continue
        fi
        found=1
        vendor="$(read_first_line "$entry/device/vendor")"
        device="$(read_first_line "$entry/device/device")"
        vendor="${vendor#0x}"
        device="${device#0x}"
        if [[ -n "$vendor" && -n "$device" ]]; then
            pci_id="${vendor}:${device}"
        else
            pci_id="unknown"
        fi
        driver="unknown"
        if [[ -L "$entry/device/driver" ]]; then
            driver="$(basename "$(readlink "$entry/device/driver" 2>/dev/null || printf 'unknown')")"
        fi
        operstate="$(read_first_line "$entry/operstate")"
        addr="$(read_first_line "$entry/address")"
        line="iface=${iface} pci=[${pci_id}] driver=${driver} state=${operstate:-unknown} mac=${addr:-unknown}"
        printf '  - %s  => %s\n' "$line" "$(classify_nic_line "$line")"
    done

    if [[ "$found" -eq 0 ]]; then
        printf '  (no non-loopback network interfaces found under %s)\n' "$net_root"
    fi
}

collect_firmware_and_secure_boot() {
    local fw_mode="Legacy BIOS (CSM / non-UEFI)"
    local fw_bits="unknown"
    local sb_state="N/A (Legacy BIOS)"

    if [[ -d /sys/firmware/efi ]]; then
        fw_bits="$(read_first_line /sys/firmware/efi/fw_platform_size)"
        if [[ -n "$fw_bits" ]]; then
            fw_mode="UEFI (${fw_bits}-bit)"
        else
            fw_mode="UEFI"
        fi
        sb_state="Unknown (unable to read SecureBoot state without elevated tool)"

        if command -v mokutil >/dev/null 2>&1; then
            local mok_out=""
            mok_out="$(mokutil --sb-state 2>/dev/null | head -n 1 || true)"
            if [[ -n "$mok_out" ]]; then
                sb_state="$mok_out"
            fi
        fi

        if [[ "$sb_state" == Unknown* && -d /sys/firmware/efi/efivars ]]; then
            local sb_var=""
            for cand in /sys/firmware/efi/efivars/SecureBoot-*; do
                if [[ -r "$cand" ]]; then
                    sb_var="$cand"
                    break
                fi
            done
            if [[ -n "$sb_var" ]]; then
                local last_byte=""
                if command -v od >/dev/null 2>&1; then
                    last_byte="$(od -An -t u1 "$sb_var" 2>/dev/null | awk '{print $NF}' | tr -d '[:space:]' || true)"
                fi
                case "$last_byte" in
                    1) sb_state="SecureBoot enabled (efivars)" ;;
                    0) sb_state="SecureBoot disabled (efivars)" ;;
                esac
            fi
        fi
    fi

    printf 'Firmware Mode     : %s\n' "$fw_mode"
    printf 'Secure Boot State : %s\n' "$sb_state"
}

collect_ram_info() {
    if [[ -r /proc/meminfo ]]; then
        awk '
            /^MemTotal:/     { total_kb = $2 }
            /^MemAvailable:/ { avail_kb = $2 }
            END {
                if (total_kb > 0) {
                    printf "Total RAM         : %.2f GiB (%d kB)\n", total_kb / 1048576, total_kb
                } else {
                    printf "Total RAM         : unknown\n"
                }
                if (avail_kb > 0) {
                    printf "Available RAM     : %.2f GiB (%d kB)\n", avail_kb / 1048576, avail_kb
                }
            }
        ' /proc/meminfo
    else
        printf 'Total RAM         : unknown (/proc/meminfo unreadable)\n'
    fi
}

collect_storage_controllers() {
    local lines=""
    if command -v lspci >/dev/null 2>&1; then
        lines="$(lspci -nn 2>/dev/null | grep -iE '\[01[0-9a-f]{2}\]|non-volatile memory|nvme|sata controller|ahci controller|raid bus controller|scsi storage|ide interface|mass storage' || true)"
    fi

    if [[ -n "$lines" ]]; then
        while IFS= read -r l; do
            [[ -n "$l" ]] || continue
            printf '  - %s\n' "$l"
        done <<< "$lines"
    else
        printf '  (lspci unavailable or no PCI storage lines matched; /sys/block fallback)\n'
        local blk found=0 name size_sectors model
        if [[ -d /sys/block ]]; then
            for blk in /sys/block/*; do
                [[ -e "$blk" ]] || continue
                name="$(basename "$blk")"
                [[ "$name" =~ ^(loop|ram|zram) ]] && continue
                found=1
                size_sectors="$(read_first_line "$blk/size")"
                model="$(read_first_line "$blk/device/model")"
                printf '  - block=%s sectors=%s model=%s\n' "$name" "${size_sectors:-unknown}" "${model:-unknown}"
            done
        fi
        if [[ "$found" -eq 0 ]]; then
            printf '  (no block devices detected under /sys/block)\n'
        fi
    fi
}

collect_display_info() {
    local gpu_lines=""
    if command -v lspci >/dev/null 2>&1; then
        gpu_lines="$(lspci -nn 2>/dev/null | grep -iE '\[03[0-9a-f]{2}\]|vga compatible controller|3d controller|display controller' || true)"
    fi
    if [[ -n "$gpu_lines" ]]; then
        printf 'PCI Display Devices:\n'
        while IFS= read -r l; do
            [[ -n "$l" ]] || continue
            printf '  - %s\n' "$l"
        done <<< "$gpu_lines"
    else
        printf 'PCI Display Devices: (lspci unavailable or none matched)\n'
    fi

    printf 'Framebuffer (/sys/class/graphics/fb0):\n'
    if [[ -d /sys/class/graphics/fb0 ]]; then
        local fb_name fb_vsize fb_bpp fb_modes
        fb_name="$(read_first_line /sys/class/graphics/fb0/name)"
        fb_vsize="$(read_first_line /sys/class/graphics/fb0/virtual_size)"
        fb_bpp="$(read_first_line /sys/class/graphics/fb0/bits_per_pixel)"
        fb_modes="$(read_first_line /sys/class/graphics/fb0/modes)"
        printf '  - name            : %s\n' "${fb_name:-unknown}"
        printf '  - virtual_size    : %s\n' "${fb_vsize:-unknown}"
        printf '  - bits_per_pixel  : %s\n' "${fb_bpp:-unknown}"
        printf '  - primary_mode    : %s\n' "${fb_modes:-unknown}"
    else
        printf '  - (fb0 not present)\n'
    fi

    if [[ -d /sys/class/drm ]]; then
        local drm_found=0 conn status mode cname
        for conn in /sys/class/drm/card*-*; do
            [[ -d "$conn" ]] || continue
            status="$(read_first_line "$conn/status")"
            [[ "$status" == "connected" ]] || continue
            drm_found=1
            cname="$(basename "$conn")"
            mode="$(read_first_line "$conn/modes")"
            printf '  - drm/%s: status=%s preferred_mode=%s\n' "$cname" "$status" "${mode:-unknown}"
        done
        if [[ "$drm_found" -eq 0 ]]; then
            printf '  - (no connected DRM connectors reported)\n'
        fi
    fi
}

generate_report() {
    local arch kernel_rel host_name ts_utc
    local nic_source="" nic_lines="" non_e1000_count=0 total_nic_count=0 status=""

    arch="$(uname -m 2>/dev/null || printf 'unknown')"
    kernel_rel="$(uname -r 2>/dev/null || printf 'unknown')"
    host_name="$(hostname 2>/dev/null || printf 'unknown')"
    ts_utc="$(date -u '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null || printf 'unknown')"

    cat <<EOF
========================================================================
${ATTRIBUTION}
Pre-Pilot Real Hardware Survey (${TOOL_VERSION})
Mode: STRICTLY READ-ONLY (no disk, EFI, or network state modified)
========================================================================
Timestamp (UTC)   : ${ts_utc}
Hostname          : ${host_name}
Architecture      : ${arch}
Host Kernel       : ${kernel_rel}
EOF

    collect_firmware_and_secure_boot

    printf '\n[1] Memory (RAM)\n'
    collect_ram_info

    printf '\n[2] Ethernet / Network Controllers\n'
    if command -v lspci >/dev/null 2>&1; then
        nic_lines="$(lspci -nn 2>/dev/null | grep -iE '\[02[0-9a-f]{2}\]|ethernet controller|network controller' || true)"
        if [[ -n "$nic_lines" ]]; then
            nic_source="lspci -nn"
            printf 'Source: %s\n' "$nic_source"
            while IFS= read -r l; do
                [[ -n "$l" ]] || continue
                total_nic_count=$((total_nic_count + 1))
                status="$(classify_nic_line "$l")"
                if [[ "$status" == FLAG_NON_E1000* ]]; then
                    non_e1000_count=$((non_e1000_count + 1))
                fi
                printf '  - %s  => %s\n' "$l" "$status"
            done <<< "$nic_lines"
        fi
    fi

    if [[ -z "$nic_source" ]]; then
        printf 'Source: /sys/class/net fallback (lspci unavailable or no PCI NICs matched)\n'
        local fallback_out
        fallback_out="$(collect_sys_class_net /sys/class/net)"
        printf '%s\n' "$fallback_out"
        total_nic_count="$(printf '%s\n' "$fallback_out" | grep -c '^  - ' || true)"
        non_e1000_count="$(printf '%s\n' "$fallback_out" | grep -c 'FLAG_NON_E1000' || true)"
    fi

    printf '\n[3] Storage Controllers\n'
    collect_storage_controllers

    printf '\n[4] Display / Framebuffer (fb0)\n'
    collect_display_info

    printf '\n[5] Pilot Readiness Summary\n'
    printf '  - Network interfaces checked : %d\n' "$total_nic_count"
    printf '  - Non-e1000 NICs flagged     : %d\n' "$non_e1000_count"
    if [[ "$non_e1000_count" -gt 0 ]]; then
        printf '  - Action                     : Review flagged PCI IDs against docs/UPGRADE_ROADMAP.md (r8169 / e1000e queue) before exam-day pilot.\n'
    else
        printf '  - Action                     : No non-e1000 NICs flagged. Proceed with PXE canary test (tools/pxe/PXE_BOOT_GUIDE.md).\n'
    fi
    printf '========================================================================\n'
}

run_selftest() {
    local mock_net report_file c_e1000 c_r8169 c_i219 fallback_mock
    SELFTEST_TMPDIR="$(mktemp -d)"
    trap '[[ -n "${SELFTEST_TMPDIR:-}" ]] && rm -rf "$SELFTEST_TMPDIR"' EXIT

    echo "=== [1/4] NIC classifier checks ==="
    c_e1000="$(classify_nic_line '00:03.0 Ethernet controller [0200]: Intel Corporation 82540EM Gigabit Ethernet Controller [8086:100e] (rev 03)')"
    [[ "$c_e1000" == "OK (e1000)" ]] || { echo "FAIL: expected OK (e1000), got: $c_e1000" >&2; exit 1; }

    c_r8169="$(classify_nic_line '02:00.0 Ethernet controller [0200]: Realtek Semiconductor Co., Ltd. RTL8111/8168/8411 PCI Express Gigabit Ethernet Controller [10ec:8168] (rev 15)')"
    [[ "$c_r8169" == FLAG_NON_E1000* ]] || { echo "FAIL: expected FLAG_NON_E1000 for r8169, got: $c_r8169" >&2; exit 1; }

    c_i219="$(classify_nic_line '00:1f.6 Ethernet controller [0200]: Intel Corporation Ethernet Connection (7) I219-V [8086:15bc] (rev 31)')"
    [[ "$c_i219" == FLAG_NON_E1000* ]] || { echo "FAIL: expected FLAG_NON_E1000 for e1000e I219-V, got: $c_i219" >&2; exit 1; }
    echo "PASS: NIC classifier handles e1000, r8169 (10ec:8168), and e1000e I219-V (8086:15bc)"

    echo "=== [2/4] /sys/class/net fallback check ==="
    mock_net="${SELFTEST_TMPDIR}/sys_net"
    mkdir -p "${mock_net}/eth0/device" "${mock_net}/lo"
    printf '1\n' > "${mock_net}/eth0/type"
    printf '0x10ec\n' > "${mock_net}/eth0/device/vendor"
    printf '0x8168\n' > "${mock_net}/eth0/device/device"
    printf 'up\n' > "${mock_net}/eth0/operstate"
    printf '00:11:22:33:44:55\n' > "${mock_net}/eth0/address"
    ln -s /fake/drivers/r8169 "${mock_net}/eth0/device/driver"
    fallback_mock="$(collect_sys_class_net "$mock_net")"
    grep -q 'iface=eth0' <<< "$fallback_mock" || { echo "FAIL: fallback missing eth0" >&2; exit 1; }
    grep -q 'pci=\[10ec:8168\]' <<< "$fallback_mock" || { echo "FAIL: fallback missing PCI ID" >&2; exit 1; }
    grep -q 'driver=r8169' <<< "$fallback_mock" || { echo "FAIL: fallback missing driver=r8169" >&2; exit 1; }
    grep -q 'FLAG_NON_E1000' <<< "$fallback_mock" || { echo "FAIL: fallback did not flag non-e1000 NIC" >&2; exit 1; }
    echo "PASS: /sys/class/net fallback parses vendor/device/driver and flags non-e1000"

    echo "=== [3/4] Live read-only report + --out file write check ==="
    report_file="${SELFTEST_TMPDIR}/hw_survey_selftest.txt"
    generate_report > "$report_file"
    [[ -s "$report_file" ]] || { echo "FAIL: generated report is empty" >&2; exit 1; }
    grep -q "$ATTRIBUTION" "$report_file" || { echo "FAIL: missing attribution header" >&2; exit 1; }
    grep -q "^Architecture" "$report_file" || { echo "FAIL: missing Architecture field" >&2; exit 1; }
    grep -q "^Firmware Mode" "$report_file" || { echo "FAIL: missing Firmware Mode field" >&2; exit 1; }
    grep -q "^Secure Boot State" "$report_file" || { echo "FAIL: missing Secure Boot State field" >&2; exit 1; }
    grep -q "^\[1\] Memory (RAM)" "$report_file" || { echo "FAIL: missing RAM section" >&2; exit 1; }
    grep -q "^\[2\] Ethernet / Network Controllers" "$report_file" || { echo "FAIL: missing NIC section" >&2; exit 1; }
    grep -q "^\[3\] Storage Controllers" "$report_file" || { echo "FAIL: missing Storage section" >&2; exit 1; }
    grep -q "^\[4\] Display / Framebuffer (fb0)" "$report_file" || { echo "FAIL: missing Display/fb0 section" >&2; exit 1; }
    echo "PASS: live read-only survey report generated with all required sections"

    if [[ -n "$OUT_PATH" ]]; then
        cp -f "$report_file" "$OUT_PATH"
        echo "Wrote selftest survey report to: ${OUT_PATH}"
    fi

    echo "=== [4/4] All hw_survey.sh selftest checks PASSED ==="
}

if [[ "$RUN_SELFTEST" -eq 1 ]]; then
    run_selftest
    exit 0
fi

if [[ -n "$OUT_PATH" ]]; then
    out_dir="$(dirname "$OUT_PATH")"
    if [[ ! -d "$out_dir" ]]; then
        echo "ERROR: Output directory does not exist: ${out_dir}" >&2
        exit 2
    fi
    generate_report > "$OUT_PATH"
    echo "[TSOS-HW-SURVEY] Report written (read-only scan): ${OUT_PATH}"
else
    generate_report
fi
