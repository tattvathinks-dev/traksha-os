# Traksha OS (TSOS) — Exam Vault Product Guide (v25.0.0)

**Attribution:** Traksha OS (TSOS) — Developed by Tattvashila Labs  
**Entity Status:** Unincorporated research & engineering project (prior to April 1, 2027)  
**License Posture:** Clean-room `#![no_std]` Rust kernel, zero GPL in kernel/runtime  

## Core Guarantees
- **Immutable Host Storage Guard:** `STORAGE_READ_ONLY_ENFORCED = true` (NVMe `0x02` read-only lock)
- **Zero-Tamper Exam Kiosk:** Locked desktop strip, live RTC countdown, SHA-256 paper & receipt hashing
- **Hardware Telemetry:** On-screen GUI `hwdiag` & `touchpad` output (no serial cable required)
- **Proctor Server:** Zero-dependency `tools/exam_server.py` with `/paper`, `/submit`, `/admin`, and `tools/exam_submissions.jsonl`

## Exam Vault Commands
| Command | Action |
|---|---|
| `hwdiag` | Show PCI, WiFi, RO guard, NET, and I2C-HID status on GUI Terminal |
| `touchpad` | Probe Intel LPSS / I2C-HID touchpad controllers |
| `net` | Inspect live NIC status (`Intel e1000` / `virtio` / `Realtek RTL8169`) |
| `exam id <ID>` | Set candidate ID |
| `exam lock <IP>` | Lock proctor server IP |
| `exam fetch` | Download live paper over HTTP/TCP |
| `exam kiosk` | Launch locked Exam Kiosk UI |
| `exam ans <A-D>` | Record answer |
| `exam upload` | Submit signed receipt to proctor server |

## Hardware Verification Matrix
- **QEMU `x86_64` / `riscv64` / `aarch64`:** Clean build, 0 warnings, 0 errors, `20/20` host tests, `314/314` verify gates
- **Real Dell Tiger Lake Laptop (USB Boot):** `23` PCI devices, `NVMe Guard: Read-Only OK`, `3` USB active, `SHA-256 3/3`
