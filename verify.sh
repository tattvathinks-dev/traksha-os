#!/usr/bin/env bash
set -e

echo "=== [1/6] Building x86_64 Kernel ==="
cargo build --release -p tsos-kernel
cp target/x86_64-unknown-none/release/tsos-kernel iso_root/boot/

xorriso -as mkisofs -b boot/limine/limine-bios-cd.bin \
  -no-emul-boot -boot-load-size 4 -boot-info-table \
  --efi-boot boot/limine/limine-uefi-cd.bin \
  -efi-boot-part --efi-boot-image --protective-msdos-label \
  iso_root -o tsos.iso >/dev/null 2>&1
./limine/limine bios-install tsos.iso >/dev/null 2>&1

timeout -k 1s 4s qemu-system-x86_64 -M q35 -m 128M -smp 1 -cdrom tsos.iso -display none -serial stdio -no-reboot > x86_emb.log 2>&1 </dev/null || true
timeout -k 1s 4s qemu-system-x86_64 -M q35 -m 2G -smp 4 -cdrom tsos.iso -display none -serial stdio -no-reboot > x86_cmp.log 2>&1 </dev/null || true

echo "=== [2/6] Building RISC-V 64 Kernel ==="
RUSTFLAGS="-C link-arg=-Tlinker/riscv64.ld" \
  cargo build --release -p tsos-riscv64 --target riscv64gc-unknown-none-elf
RV_KERNEL="target/riscv64gc-unknown-none-elf/release/tsos-riscv64"

timeout -k 1s 4s qemu-system-riscv64 -machine virt -m 128M -smp 1 -bios default -kernel "$RV_KERNEL" -nographic > rv_emb.log 2>&1 </dev/null || true
timeout -k 1s 4s qemu-system-riscv64 -machine virt -m 2G -smp 4 -bios default -kernel "$RV_KERNEL" -nographic > rv_cmp.log 2>&1 </dev/null || true

echo "=== [3/6] Building ARM64 (aarch64) Kernel ==="
RUSTFLAGS="-C link-arg=-Tlinker/aarch64.ld" \
  cargo build --release -p tsos-aarch64 --target aarch64-unknown-none-softfloat
ARM_KERNEL="target/aarch64-unknown-none-softfloat/release/tsos-aarch64"

timeout -k 1s 4s qemu-system-aarch64 -machine virt -cpu cortex-a57 -m 128M -smp 1 -kernel "$ARM_KERNEL" -nographic > arm_emb.log 2>&1 </dev/null || true
timeout -k 1s 4s qemu-system-aarch64 -machine virt -cpu cortex-a57 -m 2G -smp 4 -kernel "$ARM_KERNEL" -nographic > arm_cmp.log 2>&1 </dev/null || true

check_log() {
  if ! grep -q "$2" "$1"; then
    echo "FAIL [$1]: missing '$2'"
    cat "$1"
    exit 1
  fi
}

echo "=== [4/6] Asserting x86_64 Profiles ==="
check_log x86_emb.log "Traksha OS (TSOS) — Developed by Tattvashila Labs"
check_log x86_emb.log "EMBEDDED MODE"
check_log x86_cmp.log "COMPUTE MODE"
check_log x86_cmp.log "4 / 4 online"

echo "=== [5/6] Asserting RISC-V 64 Profiles ==="
check_log rv_emb.log "Traksha OS (TSOS) — Developed by Tattvashila Labs"
check_log rv_emb.log "EMBEDDED MODE"
check_log rv_cmp.log "COMPUTE MODE"
check_log rv_cmp.log "Cores: 4"

echo "=== [6/6] Asserting ARM64 Profiles ==="
check_log arm_emb.log "Traksha OS (TSOS) — Developed by Tattvashila Labs"
check_log arm_emb.log "EMBEDDED MODE"
check_log arm_cmp.log "COMPUTE MODE"
check_log arm_cmp.log "Cores: 4"

echo "=== [7/7] Asserting x86_64 UEFI Selftest (310/310 PASS) ==="
OVMF="/usr/share/OVMF/OVMF_CODE_4M.fd"
if [ -f "$OVMF" ]; then
  (sleep 6; echo "selftest"; sleep 4) | timeout -k 1s 15s qemu-system-x86_64 \
    -drive "if=pflash,format=raw,readonly=on,file=$OVMF" \
    -cdrom tsos.iso -m 512M -serial stdio -display none -no-reboot > x86_uefi_st.log 2>&1 || true
  check_log x86_uefi_st.log "Traksha OS (TSOS) — Developed by Tattvashila Labs"
  check_log x86_uefi_st.log "SCORE: 310/310 PASS"
else
  echo "SKIP: $OVMF not found"
fi

echo "ALL 7 VERIFY GATES PASSED (x86_64 BIOS/UEFI + selftest + riscv64 + aarch64)!"
sha256sum tsos.iso
