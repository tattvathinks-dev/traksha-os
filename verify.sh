#!/usr/bin/env bash
set -e

echo "=== Building Traksha OS (TSOS) v0.1 ==="
cargo build --release
cp target/x86_64-unknown-none/release/tsos-kernel iso_root/boot/

xorriso -as mkisofs -b boot/limine/limine-bios-cd.bin \
  -no-emul-boot -boot-load-size 4 -boot-info-table \
  --efi-boot boot/limine/limine-uefi-cd.bin \
  -efi-boot-part --efi-boot-image --protective-msdos-label \
  iso_root -o tsos.iso >/dev/null 2>&1
./limine/limine bios-install tsos.iso >/dev/null 2>&1

echo "=== Running QEMU Profile A (Embedded: 128M, 1 Core) ==="
timeout 4s qemu-system-x86_64 -M q35 -m 128M -smp 1 -cdrom tsos.iso -display none -serial stdio -no-reboot > profile_a.log 2>&1 || true

echo "=== Running QEMU Profile B (Compute: 2G, 4 Cores) ==="
timeout 4s qemu-system-x86_64 -M q35 -m 2G -smp 4 -cdrom tsos.iso -display none -serial stdio -no-reboot > profile_b.log 2>&1 || true

check_log() {
  local file="$1"
  local pattern="$2"
  if ! grep -q "$pattern" "$file"; then
    echo "FAIL [$file]: missing '$pattern'"
    cat "$file"
    exit 1
  fi
}

check_log profile_a.log "Traksha OS (TSOS) — Developed by Tattvashila Labs"
check_log profile_a.log "EMBEDDED MODE"
check_log profile_a.log "Embedded Bump-Pool Allocator"
check_log profile_a.log "\[SYSINFO\]   Identity : Traksha OS (TSOS) — Developed by Tattvashila Labs"
check_log profile_a.log "exited cleanly"

check_log profile_b.log "Traksha OS (TSOS) — Developed by Tattvashila Labs"
check_log profile_b.log "COMPUTE MODE"
check_log profile_b.log "Compute 4 KiB Bitmap Frame Allocator"
check_log profile_b.log "4 / 4 online"
check_log profile_b.log "\[SYSINFO\]   Identity : Traksha OS (TSOS) — Developed by Tattvashila Labs"
check_log profile_b.log "exited cleanly"

echo "ALL CHECKS PASSED: Traksha OS (TSOS) v0.1 Dual-Profile Verification Complete!"
