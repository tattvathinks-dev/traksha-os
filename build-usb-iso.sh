#!/usr/bin/env bash
set -e

VER=$(grep -oE '[0-9]+\.[0-9]+\.[0-9]+[^"]*' crates/tsos-identity/src/lib.rs | head -n1)
echo "=== Building Traksha OS (TSOS) v${VER} Hybrid UEFI + BIOS ISO ==="
cargo build --release -p tsos-kernel

rm -rf iso_root
mkdir -p iso_root/boot/limine iso_root/EFI/BOOT
cp target/x86_64-unknown-none/release/tsos-kernel iso_root/boot/
cp limine.conf limine/limine-bios.sys limine/limine-bios-cd.bin limine/limine-uefi-cd.bin iso_root/boot/limine/

if [ -f limine/BOOTX64.EFI ]; then
  cp limine/BOOTX64.EFI iso_root/EFI/BOOT/
fi
if [ -f limine/BOOTIA32.EFI ]; then
  cp limine/BOOTIA32.EFI iso_root/EFI/BOOT/
fi

xorriso -as mkisofs \
  -b boot/limine/limine-bios-cd.bin \
  -no-emul-boot -boot-load-size 4 -boot-info-table \
  --efi-boot boot/limine/limine-uefi-cd.bin \
  -efi-boot-part --efi-boot-image --protective-msdos-label \
  iso_root -o tsos.iso >/dev/null 2>&1

./limine/limine bios-install tsos.iso >/dev/null 2>&1
sha256sum tsos.iso > tsos.iso.sha256
echo "READY: ~/traksha-os/tsos.iso ($(du -h tsos.iso | cut -f1))"
echo "SHA256: $(cat tsos.iso.sha256)"
echo "Flash to USB with Rufus (DD mode) / BalenaEtcher to test on real x86_64 PCs."
