# Traksha OS (TSOS) v12.2.0 — Hardened Multi-Arch Milestone

**Traksha OS (TSOS) — Developed by Tattvashila Labs**

Sovereign, clean-room, zero-GPL, memory-safe `#![no_std]` Rust operating system engineered for adaptive execution across `x86_64`, `riscv64`, and `aarch64`.

## Highlights
- **Zero-Warning Multi-Arch Build:** Clean compilation with 0 warnings across `x86_64`, `riscv64`, and `aarch64`; 6/6 adaptive boot-profile assertions passed.
- **Adaptive Hardware Policy:** Automatic boot-time selection between Embedded Mode (`<512 MiB` RAM or `<=1` core) and Compute Mode (`>=512 MiB` RAM and `>=2` cores, SMP 4/4 online).
- **Hybrid UEFI + BIOS Boot:** Bootable `tsos.iso` verified under real OVMF UEFI firmware and standard BIOS with accompanying SHA-256 checksum (`tsos.iso.sha256`).
- **Storage & Filesystem (`TSFS0002`):** Unified auto-mounting over clean-room AHCI SATA DMA (LBA48 `READ/WRITE DMA EXT`) with Legacy ATA PIO fallback, up to 64 KiB/file, `df`, `cp`, and transparent `TSFS0001` migration.
- **Hardware Probes (`hw`):** Clean-room MMIO probes for PCIe NVMe SSD (`v1.4.0`), USB 3.0 xHCI, AHCI SATA (`v1.00`), and Intel Gigabit NIC `e1000` (`Link=UP`, `1000 Mbps`).
- **Networking & Shell (`tsos-sh`):** VirtIO-Net Tx/Rx, Ethernet/ARP/IPv4/ICMP (`ping`), UDP/53 (`dns`), TCP/HTTP/1.1 (`http`, `http-save`), Ring 3 user-space isolation, CMOS RTC (`date`), and clean power control (`reboot`, `shutdown`).
- **Cryptographic Integrity (`verify`, `sha256`, `cert`):** Clean-room zero-`alloc` FIPS 180-4 SHA-256 verifier shared via `tsos-vm`, pinned golden digests for all 3 embedded `.tsvm` apps (`3/3 VERIFIED OK`), and live release self-certification.

## Physical USB Testing
Flash `tsos.iso` to a USB drive using Rufus (DD mode) or BalenaEtcher and verify against `tsos.iso.sha256` before booting on `x86_64` hardware.

## Ownership & Attribution
All original source code and architecture are retained as 100% original IP under Tattvashila Labs.
