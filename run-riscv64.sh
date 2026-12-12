#!/usr/bin/env bash
set -e

MODE="${1:-embedded}"

RUSTFLAGS="-C link-arg=-Tlinker/riscv64.ld" \
  cargo build --release -p tsos-riscv64 --target riscv64gc-unknown-none-elf

KERNEL="target/riscv64gc-unknown-none-elf/release/tsos-riscv64"

if [ "$MODE" = "compute" ]; then
  echo ">>> Booting TSOS RISC-V 64 Profile B (2G RAM, 4 Harts)..."
  timeout 4s qemu-system-riscv64 -machine virt -m 2G -smp 4 -bios default -kernel "$KERNEL" -nographic || true
else
  echo ">>> Booting TSOS RISC-V 64 Profile A (128M RAM, 1 Hart)..."
  timeout 4s qemu-system-riscv64 -machine virt -m 128M -smp 1 -bios default -kernel "$KERNEL" -nographic || true
fi
