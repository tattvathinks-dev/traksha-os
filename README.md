# Traksha OS (TSOS) — v1.0.0

**Traksha OS (TSOS) — Developed by Tattvashila Labs**

A sovereign, clean-room, hardware-adaptive operating system built in memory-safe Rust (`#![no_std]`) with zero GPL code in the kernel or runtime. Built with a zero-device-discrimination mission: one OS that automatically adapts to `x86_64` PCs/servers, `ARM64` SBCs/mobile-class devices, and `RISC-V` boards.

## Adaptive Modes

- **Embedded Mode** (`< 512 MiB` RAM or `1` Core): Bump-pool allocator, 128 KiB heap, single-core loop, low-power defaults (networking disabled).
- **Compute Mode** (`>= 512 MiB` RAM and `>= 2` Cores; full tier at `8 GiB+`): 4 KiB bitmap frame allocator, 1 MiB heap, SMP wakeup, persistent storage, and VirtIO networking.

## Capabilities (v1.0.0)

- **Shared Cross-Arch Engine (`crates/tsos-core`):** Unified `BootMode` selector, Flattened Device Tree (DTB) parser, boot banners, and universal `tsos-sh` shell (`help`, `sysinfo`, `mode`, `arch`, `about`, `clear`, `halt`).
- **x86_64 (`crates/tsos-kernel`):** Limine UEFI + BIOS hybrid boot, 4-core SMP, `GlobalAlloc` heap, 32-bit Framebuffer console, PS/2 + Serial input, ATA PIO + persistent `TSFS0001` filesystem, 64-bit IDT + 8259 PIC + 100 Hz PIT timer, Ring 3 (`GDT`/`TSS` + `SYSCALL`/`SYSRET`), PCI Bus 0 scanner, VirtIO-Net Tx/Rx + ARP/IPv4/ICMP `ping`, and live multi-task context switching (`sched-demo`, `ps`).
- **RISC-V 64 (`crates/tsos-riscv64`):** OpenSBI + DTB discovery + interactive universal shell.
- **ARM64 (`crates/tsos-aarch64`):** PL011 UART + DTB discovery + interactive universal shell.

## Build & Verify

    # Build hybrid UEFI + BIOS bootable ISO (for QEMU or USB flash)
    ./build-usb-iso.sh

    # Run x86_64 interactively in QEMU
    ./run.sh embedded
    ./run.sh compute

    # Run RISC-V 64 or ARM64 interactively in QEMU
    ./run-riscv64.sh compute
    ./run-aarch64.sh compute

    # Verify all 6 multi-arch QEMU hardware profiles
    ./verify.sh
