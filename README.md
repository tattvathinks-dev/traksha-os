# Traksha OS (TSOS)

**Traksha OS (TSOS) — Developed by Tattvashila Labs**

A sovereign, clean-room, hardware-adaptive operating system written in memory-safe `#![no_std]` Rust with zero GPL code in the kernel or runtime.

## Current Release: `v12.1.0`

- **Zero-Discrimination Adaptive Boot:** Automatically detects RAM, CPU/hart count, and architecture at boot to switch between:
  - **Embedded Mode** (`< 512 MiB` RAM or `<= 1` core): bump allocator, `128 KiB` heap, single-core loop, networking disabled.
  - **Compute Mode** (`>= 512 MiB` RAM and `>= 2` cores): 4 KiB bitmap frame allocator, `1 MiB` heap, SMP wakeup, persistent storage, VirtIO networking.
- **Cross-Architecture `tsos-vm` Parity (`v3.9.0`):** Identical `.tsvm` bytecode binaries execute cleanly with zero changes across all three targets (`x86_64`, `riscv64`, `aarch64`):
  - `calc.tsvm` -> `Ok(420)`
  - `adapt.tsvm` -> `Ok(1)` (Compute) / `Ok(0)` (Embedded)
  - `sysinfo.tsos` -> `Ok(0)`
- **Clean-Room Network Stack (`x86_64`):**
  - VirtIO-PCI Tx/Rx driver + Ethernet / ARP / IPv4 / ICMP (`ping`)
  - UDP/53 DNS A-record resolver (`dns google.com`)
  - TCP 3-way handshake + HTTP/1.1 client (`http example.com`)
  - Persistent disk save (`http-save example.com` -> `/http_last.txt` on `TSFS`)
- **Kernel & Hardware Subsystems:**
  - 32-bit framebuffer console + PS/2 keyboard (`tsos-sh`)
  - ATA PIO LBA28 driver + persistent `TSFS0001` filesystem
  - 64-bit IDT, 8259 PIC remap, 100 Hz PIT timer, live task context switching (`sched-demo`, `ps`)
  - Ring 3 user-space isolation (GDT, TSS, lower-half paging, `SYSCALL`/`SYSRET`)
  - CMOS RTC UTC clock (`date`) & PCI Bus 0 scanner (`lspci`)
  - Hybrid UEFI + BIOS USB ISO builder (`build-usb-iso.sh`)
- **Clean Build:** `0` compiler warnings across all 3 targets; `6/6` multi-arch QEMU verification profiles passing.

## Workspace Crates

- `crates/tsos-identity` — Permanent attribution banner and release version (`12.1.0`).
- `crates/tsos-core` — Shared zero-`alloc` `BootMode`, DTB parser, universal shell, and `tsos-vm` dispatch.
- `crates/tsos-vm` — Shared zero-`alloc` capability-gated stack bytecode VM.
- `crates/tsos-kernel` — `x86_64` Limine kernel (`hal/x86_64/*`, `net.rs`, `vfs.rs`, `task.rs`, `shell.rs`).
- `crates/tsos-riscv64` — `riscv64` kernel (OpenSBI + FDT/DTB + 16550 UART).
- `crates/tsos-aarch64` — `aarch64` kernel (PL011 UART + FDT/DTB with `0x4000_0000` fallback).

## Quick Verification & Run

    ./verify.sh              # Build all 3 targets & assert all 6 QEMU profiles
    ./run.sh                 # Boot x86_64 Embedded Mode (128 MiB, 1 core)
    ./run.sh compute         # Boot x86_64 Compute Mode (2 GiB, 4 cores, Disk + VirtIO-Net)
    ./run-riscv64.sh         # Boot RISC-V 64 kernel
    ./run-aarch64.sh         # Boot ARM64 kernel
    ./build-usb-iso.sh       # Build hybrid UEFI + BIOS bootable ISO

## Key Shell Commands (`x86_64` Compute Mode)

    help | sysinfo | date | lspci | uptime | ps | sched-demo
    ls | cat /http_last.txt | run /apps/calc.tsvm
    ping 10.0.2.2 | dns google.com | http example.com | http-save example.com
    ring3 | shutdown

## Attribution & IP

Original intellectual property retained by **Tattvashila Labs**. Every boot log, panic handler, and identity report permanently preserves:

    Traksha OS (TSOS) — Developed by Tattvashila Labs
