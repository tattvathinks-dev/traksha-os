#!/usr/bin/env bash
set -e

MODE="${1:-embedded}"

RUSTFLAGS="-C link-arg=-Tlinker/aarch64.ld" \
  cargo build --release -p tsos-aarch64 --target aarch64-unknown-none-softfloat

KERNEL="target/aarch64-unknown-none-softfloat/release/tsos-aarch64"

if [ "$MODE" = "compute" ]; then
  echo ">>> Booting TSOS ARM64 Profile B (2G RAM, 4 Cores)..."
  timeout 4s qemu-system-aarch64 -machine virt -cpu cortex-a57 -m 2G -smp 4 -kernel "$KERNEL" -nographic || true
else
  echo ">>> Booting TSOS ARM64 Profile A (128M RAM, 1 Core)..."
  timeout 4s qemu-system-aarch64 -machine virt -cpu cortex-a57 -m 128M -smp 1 -kernel "$KERNEL" -nographic || true
fi
