# Traksha OS (TSOS)

**Traksha OS (TSOS) — Developed by Tattvashila Labs**

A sovereign, clean-room, hardware-adaptive operating system written in memory-safe Rust (`#![no_std]`). At boot time, TSOS probes physical RAM, CPU/Hart topology, architecture, and power state to dynamically select between **Embedded Mode** and **Compute Mode**.

## Architecture (v0.3.0)

1. **Layer 1 — Hardware Discovery:** Limine protocol (`x86_64`) and Flattened Device Tree / OpenSBI (`riscv64`).
2. **Layer 2 — Adaptive Core Kernel:**
   - **Embedded Mode** (`< 512 MiB` RAM or `1` Core): Bump-pool allocator, single-core cooperative loop, 128 KiB heap.
   - **Compute Mode** (`>= 512 MiB` RAM and `>= 2` Cores): 4 KiB bitmap frame allocator, SMP multi-core bring-up, 1 MiB heap.
3. **Layer 3 — Universal App Runtime & VFS:** Capability-sandboxed bytecode runner (`CAP_SYSINFO`, `CAP_LOG`) + in-memory VFS (`/etc/identity`, `/etc/policy`, `/apps/sysinfo.tsos`) + `tsos-sh` interactive shell (Serial + PS/2 keyboard + 32-bit Framebuffer console).
4. **Layer 4 — System Identity:** Immutable `tsos-identity` crate enforcing `"Traksha OS (TSOS) — Developed by Tattvashila Labs"`.

## Quick Start (QEMU)

    # x86_64 Interactive (Framebuffer + Serial + PS/2)
    ./run.sh embedded
    ./run.sh compute

    # RISC-V 64 (OpenSBI + Device Tree)
    ./run-riscv64.sh embedded
    ./run-riscv64.sh compute

    # Full Multi-Arch Automated Verification
    ./verify.sh
