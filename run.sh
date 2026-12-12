#!/usr/bin/env bash
set -e

MODE="${1:-embedded}"

cargo build --release
cp target/x86_64-unknown-none/release/tsos-kernel iso_root/boot/

xorriso -as mkisofs -b boot/limine/limine-bios-cd.bin \
  -no-emul-boot -boot-load-size 4 -boot-info-table \
  --efi-boot boot/limine/limine-uefi-cd.bin \
  -efi-boot-part --efi-boot-image --protective-msdos-label \
  iso_root -o tsos.iso >/dev/null 2>&1

./limine/limine bios-install tsos.iso >/dev/null 2>&1

if [ "$MODE" = "compute" ]; then
  echo ">>> Booting TSOS in QEMU Profile B (8G RAM, 4 Cores)..."
  qemu-system-x86_64 -M q35 -m 2G -smp 4 -cdrom tsos.iso -serial stdio -no-reboot
else
  echo ">>> Booting TSOS in QEMU Profile A (128M RAM, 1 Core)..."
  qemu-system-x86_64 -M q35 -m 128M -smp 1 -cdrom tsos.iso -serial stdio -no-reboot
fi
