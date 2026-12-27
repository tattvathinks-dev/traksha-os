# Traksha OS (TSOS)

**Traksha OS (TSOS) — Developed by Tattvashila Labs**  
*Clean-room `#![no_std]` Rust bare-metal operating system — Immutable Vault OS & Exam Vault Mode*

[https://img.shields.io/badge/release-v32.1.0-0284c7] [https://img.shields.io/badge/arch-x86__64%20%7C%20aarch64%20%7C%20riscv64-059669] [https://img.shields.io/badge/verify-316%2F316%20PASS-16a34a]

## What Is It?
Traksha OS boots directly on bare metal (5.1 MB hybrid UEFI/BIOS ISO) with a strict **read-only NVMe host guard** (`STORAGE_READ_ONLY_ENFORCED = true`) and zero GPL in kernel/runtime. Its flagship product mode is **Exam Vault**: a tamper-proof competitive exam kiosk with live SHA-256 verification and a zero-dependency Proctor Admin Console.

## Key Verified Guarantees (`v32.1.0`)
- **0 warnings / 0 errors** across `x86_64`, `aarch64`, and `riscv64`
- **20/20** host unit tests & **ALL 7 VERIFY GATES PASSED (`316/316 PASS`)**
- **Real Dell Tiger Lake USB Boot Verified:** `23` PCI devices, `NVMe Guard: Read-Only OK`, `3` USB active, `SHA-256 3/3`
- **Streaming FIPS 180-4 SHA-256:** zero-truncation 64 B loop with bit-for-bit client/server parity (`8f99675dfa5e6411`)
- **Flicker-Free Exam Kiosk:** `redraw_kiosk_fast()` eliminates full-screen backdrop blink on `N`/`P`/`A`-`D`/`S`
- **Proctor Admin Console:** live HTML dashboard (`/admin`), CSV export (`/export.csv`), custom `--paper` loader, and tamper/hash/duplicate detection

## 1-Command Live Demo
```bash
./tools/demo_exam_vault.sh
```

## 1-Command Automated E2E Security CI
```bash
./tools/run_exam_vault_ci.sh
```

## Documentation
- [Exam Vault Product Guide](docs/EXAM_VAULT_PRODUCT.md)

## Entity Notice
Developed by **Tattvashila Labs** (unincorporated research & engineering project prior to April 1, 2027).
