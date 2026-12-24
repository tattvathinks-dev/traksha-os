# Traksha OS (TSOS) — Exam Vault Product Guide (v25.1.0)

**Attribution:** Traksha OS (TSOS) — Developed by Tattvashila Labs
**Entity Status:** Unincorporated research & engineering project (prior to April 1, 2027)
**License Posture:** Clean-room #![no_std] Rust kernel, zero GPL in kernel/runtime

## Core Guarantees
- Immutable Host Storage Guard: STORAGE_READ_ONLY_ENFORCED = true (NVMe 0x02 RO lock)
- Streaming FIPS 180-4 SHA-256: zero-truncation 64B loop, exact parity with Python hashlib.sha256
- Flicker-Free Exam Kiosk: redraw_kiosk_fast() skips full-screen backdrop clear
- Proctor Console: tools/exam_server.py (--paper, /exam.txt, /submit, /admin, /export.csv)
- Automated CI: ./tools/run_exam_vault_ci.sh (positive + negative security assertions)
