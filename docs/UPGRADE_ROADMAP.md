# Traksha OS (TSOS) — Upgrade Roadmap & Standing Rules

**Traksha OS (TSOS) — Developed by Tattvashila Labs**  
*Entity notice: Tattvashila Labs is unincorporated until after April 1, 2027.*

This document captures the non-negotiable engineering rules and the post-`v34.12.0` upgrade queue for Traksha OS (TSOS). All future releases, drivers, tooling, and documentation must conform to these standing rules.

---

## 1. Attribution

- Standard header across code, scripts, docs, and generated reports:
  > `Traksha OS (TSOS) — Developed by Tattvashila Labs`
- Legal/entity status: **Unincorporated until after April 1, 2027.** Do not imply incorporation (e.g., Pvt Ltd, LLC, Inc.) prior to that date.

---

## 2. Non-Negotiables

| Rule | Requirement |
|---|---|
| **Read-Only Host Storage** | `STORAGE_READ_ONLY_ENFORCED=true` at all times. TSOS must never mutate client NVMe/SATA/host disks. |
| **Zero GPL in Kernel / Runtime** | No GPL-licensed code in the TSOS kernel or runtime image. `dnsmasq` is strictly **external host-side provisioning** on the LAN boot server. |
| **3-Arch Parity** | Maintain `x86_64`, `aarch64`, and `riscv64` build and verification parity (0 warnings / 0 errors across all three targets). |
| **Single ISO Output** | Canonical Windows mirror output is strictly `/mnt/c/Users/Dell/TrakshaOS-ISO/traksha-os-latest.iso` (repo build: `~/traksha-os/tsos.iso`). Never scatter versioned ISO copies across Desktop/Downloads or staging folders. |
| **Zero-Flicker UI** | Kiosk and shell rendering must remain flicker-free (partial/dirty redraw paths; avoid full-screen backdrop clears on routine input/navigation). |
| **Vibrant UI Signature** | Maintain a vibrant, legible interface anchored by **Traksha Teal (`#14C3B8`)** as the focal signature color — **never** flat dark monochrome. |

---

## 3. Post-`v34.12.0` Upgrade Queue

### 1. `v34.13.0` — Real Hardware Readiness
- **Deliverables:**
  - `tools/hw_survey.sh` — strictly read-only host hardware survey (`bash -euo pipefail`, `--out <path>`, `--selftest`) collecting architecture, UEFI vs Legacy BIOS mode, Secure Boot state, Ethernet/Network PCI IDs (`lspci -nn` with `/sys/class/net` fallback, flagging non-`e1000` NICs), storage controllers, RAM, and display/`fb0` details.
  - `tools/pxe/PXE_BOOT_GUIDE.md` — add **Pre-Pilot Hardware Survey**, **UEFI Secure Boot BIOS-Prep SOP** (Dell `F2`/`F12`, HP `F10`/`F9`, Lenovo `F1`/`F12`, Acer `F2`/`F12`, plus multi-VLAN PXE relay note), and exact wording clarifying **atomic server-side disk store via pinned TLS 1.3** and `dnsmasq` as **external host-side provisioning**.
- **Status:** DONE (`2f1626e`).

### 2. Real Lab NIC Drivers
- Add native `#![no_std]` zero-GPL kernel NIC drivers targeting real Indian/global exam-lab desktops:
  - **`r8169`** — Realtek RTL8111/8168 Gigabit Ethernet family (PCI `10ec:8168` / `8169` / `8161` / `8136` / `8125`).
  - **`e1000e`** — Intel I219-V / I217 / I218 PCIe Gigabit Ethernet family (e.g., Dell/HP/Lenovo OptiPlex, EliteDesk, ThinkCentre).
- Maintain `x86_64` / `aarch64` / `riscv64` compile parity and gate rollout using `tools/hw_survey.sh` reports from target pilot labs.
- **Status (`v34.19.0` — Multi-NIC PCI Classification + Driver Trait Scaffold):** DONE (`4872505`).
  - Added `NicKind` (`E1000`, `E1000e`, `RealtekR8169`, `VirtioNet`, `Unknown`), `NicDriverStatus` (`ACTIVE` / `DETECTED_UNSUPPORTED`), `classify_nic(vendor, device)`, `nic_model_name(vendor, device)`, and honest detection-only `NicDriverInfo` scaffolds (`R8169DriverScaffold`, `E1000eDriverScaffold` — zero fake packet TX/RX).
  - Updated `PciDevice::label()`, boot serial logging, `netinfo` shell command, `net`, and all `ERR-NIC-04` error paths to report detected PCI `vendor:device` IDs (e.g., `ERR-NIC-04: Detected Realtek RTL8168 (10ec:8168) — driver pending`).
  - Added `net::nic_classify_self_test()` covering `8086:100E`, `10ec:8168`/`8161`/`8136`, `8086:15bc`/`15b7`/`15b8`/`15d7`/`15d8`/`0d4e`/`0d4f`, `1af4:1000`/`1041`, and unknown IDs, wired into `net_device_trait_live` without breaking the `316/316` baseline.
  - Existing `e1000` QEMU networking and Exam Vault UI untouched. Full live DMA TX/RX bring-up for `r8169` and `e1000e` remains queued next.

### 3. `v34.14.0` — Ed25519 Upgrade for Audit Receipts
- Upgrade audit receipt signing and offline verification across `tools/exam_server.py` and `tools/verify_receipt.py` from optional symmetric HMAC-SHA256 to asymmetric **Ed25519** signatures (while preserving SHA-256 hash-chain continuity across `seq` / `prev_hash` / `entry_hash` and 100% HMAC-SHA256 backward compatibility).
- Pure-Python stdlib RFC 8032 helper (`tools/tsos_ed25519.py`) supports PKCS#8/SPKI PEM and 64-hex/raw 32-byte keys with zero new dependencies and zero GPL code.
- Enables independent third-party verification using only the proctor server's published public key (`--pubkey <path>`), with zero shared-secret exposure.
- **Status:** DONE (`730042d`).

### 4. `v34.15.0` — Exam Vault UX Polish & Proctor Fleet Monitor
- **Glyph + color palette:** Accessible dual-encoded status indicators (`● Active`, `⚠ Stale`, `✓ Submitted`, `✖ Tamper`), anchored by Traksha Teal (`#14C3B8`) on a vibrant dark-slate theme.
- **Pre-rendered Indic / math bitmap tiles in `.tsospkg`:** Host-side `TSOSTIL1` packer/validator (`tools/tsos_tiles.py`, `tools/tsos_tiles_selftest.py`) DONE in `v34.20.0` (`31c809a`). Shared `#![no_std]` zero-heap/zero-panic Rust parser (`crates/tsos-core/src/tiles.rs`) + bounds-checked transparent `FbConsole::blit_tile_1bit()` (`crates/tsos-kernel/src/fb.rs`) DONE in `v34.21.0` (`fa338ac`). Live Exam Vault `.tsospkg` tile embedding queued next.
- **Spatial Row × Seat `:8095` map:** Live proctor seat-grid view (`tools/proctor_dashboard.py`, configurable `--cols`, default `8`) with `All`/`Active`/`Stale`/`Submitted` filter pills and `--pubkey` Ed25519 / HMAC / `TAMPER_ALERT` receipt integrity badges.
- **Calm LAN-drop banner:** Implemented in `v34.17.0` (`vault::checkpoint_sync_badge()` + calm Traksha Teal `SAVING...` / amber `SYNC RETRY` pill inside the 26 px Exam Vault header strip via `redraw_kiosk_header()`, zero full-screen `redraw_desktop()` calls).
- **`ERR-NIC-04` boot codes:** Implemented in `v34.17.0` (`ERR-NIC-04`, `ERR-TLS-02`, `ERR-PKG-03` constants + `vault::diag_code_label()`, wired into `shell.rs` NIC/TLS error paths).
- **Human fingerprint words:** Implemented in `tools/authoring_portal.py` (`fingerprint_words()`, phone-friendly `word-place-NN-nature` badges alongside SHA-256 / `.tsospkg` hex tags).
- **Optional Daylight Lab light toggle:** Shared `#![no_std]` `ThemeTokens` contract for "One Kernel, 4 Modes" (`ExamVault`, `CivicKiosk`, `AirGappedTerminal`, `SovereignDesktop`) + `exam_daylight_lab_theme()` light palette anchored on `TRAKSHA_TEAL` (`0x14C3B8`) implemented in `v34.22.0` (`crates/tsos-core/src/theme.rs`). Runtime UI toggle queued next.
- **Status:** `v34.15.0` DONE (`31b033a`). `v34.16.0` DONE (`09f4b65`). `v34.17.0` DONE (`0069f9e`). `v34.17.1` DONE (`7b2aa07`). `v34.18.0` Candidate Check-In implemented (`vault.rs`, `desktop.rs`, `fb.rs`, `shell.rs`). `v34.18.1` active-exam Name + Seat subheader pill implemented (`desktop.rs`, full unmasked `ID: <ROLL_NO>` preserved). `v34.20.0` DONE (`31c809a`). `v34.21.0` DONE (`fa338ac`). `v34.22.0` shared `#![no_std]` `ThemeTokens` + Daylight Lab palette contract implemented (`tsos-core/src/theme.rs`, `shell.rs`). `v34.22.1` visual/consistency polish: synced version string `32.1.0` → `34.22.1`, routed boot PCI/Bus 0 logs to COM1 serial only, guarded `FbConsole::write_byte` & `lspci` in kiosk mode, confirmed Calc already reads `"Calculator"`. `v34.22.2` Exam Vault layout polish: aligned post-submission Receipt Card as a 7-row 2-column table (min 40 px gap after longest label, separators, includes Name/Seat/Institute-Center), replaced floating subheader candidate pill with a right-sidebar Traksha Teal Candidate Profile Card (`DEFAULT_INSTITUTE_CODE = "DEMO-INST"`, `DEFAULT_CENTER_CODE = "CTR-01"`) + 16 px label-value gap + Title Case / PS/2 Caps Lock fix (`desktop.rs`, `vault.rs`, `ps2.rs`). `v34.22.3` Exam Vault layout rebalance: moved `ANS`/`REV`/`LEFT` status pills, progress bar, horizontal Question Palette grid (wrapping cleanly up to 2 rows/page via shared `kiosk_palette_layout()`), and glyph+color legend into a crisp full-width Bottom Palette Panel below the Question/Receipt Card and above the action bar; streamlined right sidebar to 3 calm cards (`CANDIDATE PROFILE`, `MARKING SCHEME`, `VAULT INTEGRITY`); synced `kiosk_hit_test()` / `kiosk_hit_test_self_test()` and bumped version to `v34.22.3`. Run WSL2 `./verify.sh`, ISO sync, commit, tag, and push.

### 5. Stage 2 Pivot — Non-ATM Kiosk & Thin-Client Fleet
- Expand beyond Exam Vault into adjacent high-integrity, read-only institutional endpoints (explicitly **not** cash-dispensing ATMs):
  - **BC / branch kiosks** (banking correspondent & assisted branch terminals)
  - **Passbook printers** (dedicated read-only kiosk hosts)
  - **CSC / e-Mitra / hospital token kiosks**
  - **Managed thin-clients** requiring immutable boot, zero-USB provisioning, and read-only host storage

## Offline Multi-Intelligence AI Engine (`tsos-ai`) — Planned Architecture
- **Split Design:** Keep `#![no_std]` kernel + Exam Vault core minimal, deterministic, and bootable on 512MB RAM lab PCs; run `tsos-ai` as a separate, signed, role-gated **Ring-3 userspace module**.
- **Exam Vault Security Rule:** Candidate nodes run **zero** generative/answering AI during exams and stay air-gapped or local-LAN-only. Only lightweight offline anti-cheat anomaly detection (timing, focus, USB/hardware hot-plug) runs on the system/proctor side.
- **Offline Bilingual Authoring:** On Authority/Admin nodes, `tsos-ai` drafts natural, context-aware Hindi/regional question banks from English offline; human reviewer sign-off + Ed25519 signature + `TSOSTIL1` tile baking happen **before** distribution to exam PCs.
- **Bilingual Exam UI:** Move from stem-only PoC strip to `[ EN | HI ]` language toggle supporting both question stems and option-level `TSOSTIL1` tiles where options are prose.
