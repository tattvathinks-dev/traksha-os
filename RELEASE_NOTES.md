## v15.3.0 (HdaPcmSampleRing Stereo Audio Buffer & Unified Desktop Pointer Router, 200/200 PASS)
- Added `HdaPcmSampleRing<N>` in `crates/tsos-kernel/src/hal/x86_64/audio.rs` providing bounded stereo `i16` PCM buffering backed by `HdaPcmQueue` with percentage gain scaling.
- Added `route_desktop_click` in `crates/tsos-kernel/src/desktop.rs` unifying topbar-first pointer routing with OOB rejection and pill CRC32 verification.
- Registered `audio_pcm_ring_live` and `desktop_focus_router_live` in `shell.rs` (`200/200 PASS`).
- Verified: `0` warnings, `0` errors, `17/17` host unit tests PASS, `6/6` multi-arch PASS (`x86_64`, `riscv64`, `aarch64`).

## v13.0.0 (Milestone: 130/130 Selftest, 17/17 Host Tests, DTB Header Guard)
- Added `DtbHeader` and `validate_dtb_header` in `crates/tsos-core/src/lib.rs` (FDT magic `0xD00DFEED`, bounds & version >= 16 checks for RISC-V 64 and ARM64 boot safety) with 3 new native host unit tests (`17/17 PASS`).
- Registered `v13_milestone_integrity` in `shell.rs` (`130/130 PASS`) verifying `STORAGE_READ_ONLY_ENFORCED`, `VERSION == "13.0.0"`, and Tattvashila Labs attribution.
- Verified: `0` warnings, `0` errors, `17/17` host unit tests PASS, `6/6` multi-arch PASS (`x86_64`, `riscv64`, `aarch64`).

## v12.9.0 (Clipped RGB888 Alpha Blit & FbDoubleBufPlan VRAM Guard, 129/129 PASS)
- Added `blit_alpha_clipped` in `crates/tsos-kernel/src/gfx.rs` reusing `clamp_blit_rect` and `blend_rgb888` for signed-coordinate-safe surface composition.
- Added `FbDoubleBufPlan` in `crates/tsos-kernel/src/fb.rs` enforcing framebuffer geometry, pitch padding, overflow-safe total bytes, and VRAM row-span bounds.
- Registered `gfx_blit_clipped_live` and `fb_doublebuf_plan_live` in `shell.rs` (`129/129 PASS`).
- Verified: `0` warnings, `0` errors, `14/14` host unit tests PASS, `6/6` multi-arch PASS (`x86_64`, `riscv64`, `aarch64`).

## v12.8.0 (WmDirtyRectTracker Partial Redraws & MouseCoalescer, 127/127 PASS)
- Added `DirtyRect` and `WmDirtyRectTracker` in `crates/tsos-kernel/src/wm.rs` for screen-clamped bounding-box damage merging.
- Added `MouseCoalescer` in `crates/tsos-kernel/src/input.rs` coalescing consecutive mouse motion deltas with saturating `i16` math and instant button-edge flush.
- Registered `wm_dirty_rect_live` and `input_coalescer_live` in `shell.rs` (`127/127 PASS`).
- Verified: `0` warnings, `0` errors, `14/14` host unit tests PASS, `6/6` multi-arch PASS (`x86_64`, `riscv64`, `aarch64`).

## v12.7.0 (x86_64 Trap Containment Router & Anti-Spoof TTL ArpCache, 125/125 PASS)
- Added `TrapAction` and `route_x86_trap` in `crates/tsos-kernel/src/runtime.rs` so Ring-3 faults kill only the offending process instead of panicking the kernel.
- Added `ArpCache<N>` in `crates/tsos-kernel/src/net.rs` with anti-spoof host/MAC validation, refresh, and TTL expiration.
- Registered `runtime_trap_router_live` and `net_arp_cache_live` in `shell.rs` (`125/125 PASS`).
- Verified: `0` warnings, `0` errors, `14/14` host unit tests PASS, `6/6` multi-arch PASS (`x86_64`, `riscv64`, `aarch64`).

## v12.6.0 (GuardedHeapTracker Canary/Double-Free Guard & TaskContextFrame, 123/123 PASS)
- Added `GuardedHeapTracker<N>` in `crates/tsos-kernel/src/heap.rs` enforcing span safety, peak usage tracking, double-free rejection, and head/tail canary verification.
- Added `#[repr(C)] TaskContextFrame` in `crates/tsos-kernel/src/task.rs` enforcing 16-byte SysV alignment, guard-page bounds, and `IF=1` (`0x202`).
- Registered `heap_guarded_pool_live` and `task_ctx_frame_live` in `shell.rs` (`123/123 PASS`).
- Verified: `0` warnings, `0` errors, `14/14` host unit tests PASS, `6/6` multi-arch PASS (`x86_64`, `riscv64`, `aarch64`).

## v12.5.0 (Capability-Gated IPC TLV Bridge & Timer-IRQ Preempt Step, 121/121 PASS)
- Added `send_ipc_with_cap` in `crates/tsos-kernel/src/ipc.rs` enforcing `TSOS_CAP_IPC_SEND`, endpoint bounds, and TLV payload limits before calling live `send_tlv`.
- Added reusable `drive_preempt_step` in `crates/tsos-kernel/src/scheduler.rs` connecting `PreemptTimer::on_timer_tick` to `ManagedScheduler::next_pid`.
- Registered `ipc_cap_bridge_live` and `sched_irq_step_live` in `shell.rs` (`121/121 PASS`).
- Verified: `0` warnings, `0` errors, `14/14` host unit tests PASS, `6/6` multi-arch PASS (`x86_64`, `riscv64`, `aarch64`).

## v12.4.0 (Unified Capability-Gated Ring-3 Syscall Router, 119/119 PASS)
- Added `SyscallErr`, `SYS_BRK` (`6`), and `dispatch_syscall_checked` in `crates/tsos-kernel/src/usermode.rs` connecting `UserProcTable`, `UserAddrSpace::grow_heap`, `PreemptTimer::yield_to_next`, `is_user_buf_safe`, and `check_syscall_cap`.
- Registered live end-to-end `syscall_router_live` selftest in `shell.rs` (`119/119 PASS`).
- Verified: `0` warnings, `0` errors, `14/14` host unit tests PASS, `6/6` multi-arch PASS (`x86_64`, `riscv64`, `aarch64`).

## v12.3.1 (Merged Lane A + Lane B, 0 Warnings, 118/118 Selftest, 14/14 Host Tests)
- Merged `lane-a/kernel` (`8f0c97e`): `PreemptTimer` + `yield_to_next`, `UserProcTable<N>` PCB lifecycle, `Elf64SegPlan` W^X loader planner, `UserAddrSpace` layout/checked `grow_heap`, plus `tsos-core` (2) and `tsos-vm` (6) native host unit tests.
- Merged `lane-b/drivers-ui` (`5d9ad08`): PS/2 aux mouse init (`0xA8`/`0xD4`/`0xF4`) & `Ps2ByteRing`, `e1000` RX/TX ring + guarded RX bridge.
- Fixed Rust 2024 `static_mut_refs` warning at `ps2.rs:90` (`&mut *(&raw mut AUX_RING)`) and added targeted `#[allow(dead_code)]` to 27 pending boot-wiring helpers.
- Registered 6 new selftests in `shell.rs` (`118/118 PASS`): `sched_preempt_timer`, `user_proc_table`, `user_elf_plan_lifecycle`, `mem_user_addr_space`, `ps2_aux_live`, `e1000_hw_ring`.
- Verified: `14/14` host unit tests PASS (`tsos-identity` 6 + `tsos-core` 2 + `tsos-vm` 6), `6/6` multi-arch PASS (`x86_64`, `riscv64`, `aarch64`), `STORAGE_READ_ONLY_ENFORCED = true`.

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
