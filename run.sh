#!/usr/bin/env bash
set -e

MODE="${1:-embedded}"

if [ ! -f tsos-disk.img ]; then
  truncate -s 4M tsos-disk.img
fi

cargo build --release -p tsos-kernel
cp target/x86_64-unknown-none/release/tsos-kernel iso_root/boot/

xorriso -as mkisofs -b boot/limine/limine-bios-cd.bin \
  -no-emul-boot -boot-load-size 4 -boot-info-table \
  --efi-boot boot/limine/limine-uefi-cd.bin \
  -efi-boot-part --efi-boot-image --protective-msdos-label \
  iso_root -o tsos.iso >/dev/null 2>&1

./limine/limine bios-install tsos.iso >/dev/null 2>&1

if [ "$MODE" = "compute" ]; then
  echo ">>> Booting TSOS in QEMU Profile B (2G RAM, 4 Cores, 4M Disk, VirtIO-Net)..."
  qemu-system-x86_64 -M pc -m 2G -smp 4 -cdrom tsos.iso -drive file=tsos-disk.img,format=raw,index=0,media=disk -netdev user,id=n0 -device virtio-net-pci,netdev=n0 -serial stdio -no-reboot
else
  echo ">>> Booting TSOS in QEMU Profile A (128M RAM, 1 Core, 4M Disk, No NIC)..."
  qemu-system-x86_64 -M pc -m 128M -smp 1 -cdrom tsos.iso -drive file=tsos-disk.img,format=raw,index=0,media=disk -serial stdio -no-reboot
fi
