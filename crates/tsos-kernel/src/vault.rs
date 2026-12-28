//! Traksha OS (TSOS) — Exam Vault Mode & Immutable Session Attestation
//! Clean-room `#![no_std]` kernel policy module — Developed by Tattvashila Labs.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

static EXAM_LOCKED: AtomicBool = AtomicBool::new(false);
static ALLOWED_SERVER_IP: AtomicU32 = AtomicU32::new(0);
static DENY_COUNT: AtomicU32 = AtomicU32::new(0);
static LOCK_TS_SEC: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug)]
pub struct VaultStatus {
    pub locked: bool,
    pub allowed_ip: [u8; 4],
    pub storage_ro: bool,
    pub denies: u32,
    pub lock_ts_sec: u64,
}

/// Locks the kernel into Exam Vault Mode for this boot session (one-way until reboot).
/// Returns `true` if newly locked, `false` if already locked.
pub fn lock_exam(server_ip: [u8; 4], ts_sec: u64) -> bool {
    if EXAM_LOCKED.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok() {
        ALLOWED_SERVER_IP.store(u32::from_be_bytes(server_ip), Ordering::Release);
        LOCK_TS_SEC.store(ts_sec, Ordering::Release);
        DENY_COUNT.store(0, Ordering::Release);
        true
    } else {
        false
    }
}

pub fn is_locked() -> bool {
    EXAM_LOCKED.load(Ordering::Acquire)
}

/// Returns `true` if traffic to `ip` is permitted by current Exam Vault policy.
/// When locked, only the single authorized exam server IP is allowed; denied attempts are counted.
pub fn allow_ip(ip: [u8; 4]) -> bool {
    if !EXAM_LOCKED.load(Ordering::Acquire) {
        return true;
    }
    let allowed = ALLOWED_SERVER_IP.load(Ordering::Acquire);
    if u32::from_be_bytes(ip) == allowed {
        true
    } else {
        DENY_COUNT.fetch_add(1, Ordering::Relaxed);
        false
    }
}

pub fn status() -> VaultStatus {
    VaultStatus {
        locked: EXAM_LOCKED.load(Ordering::Acquire),
        allowed_ip: ALLOWED_SERVER_IP.load(Ordering::Acquire).to_be_bytes(),
        storage_ro: crate::hal::STORAGE_READ_ONLY_ENFORCED,
        denies: DENY_COUNT.load(Ordering::Relaxed),
        lock_ts_sec: LOCK_TS_SEC.load(Ordering::Relaxed),
    }
}

/// Clean-room FIPS 180-4 SHA-256 digest (`#![no_std]`).
pub use tsos_identity::crypto::sha256;

/// Computes the deterministic SHA-256 session receipt over current Exam Vault state.
pub fn session_receipt(version: &str) -> [u8; 32] {
    let st = status();
    let mut payload = [0u8; 128];
    let mut pos = 0usize;
    for chunk in [b"TSOS-EXAM-VAULT-V1|".as_slice(), version.as_bytes()] {
        let n = core::cmp::min(chunk.len(), payload.len() - pos);
        payload[pos..pos + n].copy_from_slice(&chunk[..n]);
        pos += n;
    }
    if pos + 18 <= payload.len() {
        payload[pos] = if st.locked { 1 } else { 0 };
        payload[pos + 1] = if st.storage_ro { 1 } else { 0 };
        payload[pos + 2..pos + 6].copy_from_slice(&st.allowed_ip);
        payload[pos + 6..pos + 10].copy_from_slice(&st.denies.to_be_bytes());
        payload[pos + 10..pos + 18].copy_from_slice(&st.lock_ts_sec.to_be_bytes());
        pos += 18;
    }
    sha256(&payload[..pos])
}

pub fn format_hex(digest: &[u8; 32], out: &mut [u8; 64]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (i, &b) in digest.iter().enumerate() {
        out[i * 2] = HEX[(b >> 4) as usize];
        out[i * 2 + 1] = HEX[(b & 0x0F) as usize];
    }
}

static KIOSK_ACTIVE: AtomicBool = AtomicBool::new(false);
static EXAM_SUBMITTED: AtomicBool = AtomicBool::new(false);
static EXAM_Q_INDEX: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
pub const MAX_EXAM_QUESTIONS: usize = 256;
#[allow(clippy::declare_interior_mutable_const)]
const ZERO_Q_U8: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
#[allow(clippy::declare_interior_mutable_const)]
const FALSE_Q_BOOL: AtomicBool = AtomicBool::new(false);
static EXAM_ANS: [core::sync::atomic::AtomicU8; MAX_EXAM_QUESTIONS] = [ZERO_Q_U8; MAX_EXAM_QUESTIONS];
static EXAM_REV: [AtomicBool; MAX_EXAM_QUESTIONS] = [FALSE_Q_BOOL; MAX_EXAM_QUESTIONS];
static EXAM_COUNT: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

pub fn active_question_count() -> usize {
    let c = EXAM_COUNT.load(Ordering::Acquire);
    if c == 0 {
        EXAM_QUESTIONS.len()
    } else {
        c.min(MAX_EXAM_QUESTIONS)
    }
}

pub fn set_active_question_count(count: usize) {
    let clamped = count.clamp(1, MAX_EXAM_QUESTIONS);
    EXAM_COUNT.store(clamped, Ordering::Release);
}

pub fn question_answer(idx: usize) -> u8 {
    if idx < MAX_EXAM_QUESTIONS {
        EXAM_ANS[idx].load(Ordering::Relaxed)
    } else {
        0
    }
}

pub fn question_review(idx: usize) -> bool {
    if idx < MAX_EXAM_QUESTIONS {
        EXAM_REV[idx].load(Ordering::Relaxed)
    } else {
        false
    }
}
/// Stores `(end_seconds_of_day % 86400) + 1`, where `0` means unset.
static EXAM_END_SOD_P1: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub const EXAM_DURATION_SECS: u32 = 180;
static ACTIVE_DURATION_SECS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(EXAM_DURATION_SECS);

/// Concise floor-triage diagnostic codes (v34.17.0).
#[allow(dead_code)]
pub const ERR_TLS_PIN_MISMATCH: &str = "ERR-TLS-02";
#[allow(dead_code)]
pub const ERR_PKG_SEAL_INVALID: &str = "ERR-PKG-03";
#[allow(dead_code)]
pub const ERR_NIC_UNSUPPORTED: &str = "ERR-NIC-04";

/// Returns a concise operator-facing label for a known TSOS diagnostic code.
#[allow(dead_code)]
pub const fn diag_code_label(code: &str) -> &'static str {
    let b = code.as_bytes();
    if b.len() == 10 && b[0] == b'E' && b[1] == b'R' && b[2] == b'R' && b[3] == b'-' {
        if b[4] == b'T' && b[5] == b'L' && b[6] == b'S' && b[7] == b'-' && b[8] == b'0' && b[9] == b'2' {
            return "TLS pin mismatch";
        }
        if b[4] == b'P' && b[5] == b'K' && b[6] == b'G' && b[7] == b'-' && b[8] == b'0' && b[9] == b'3' {
            return "Invalid package seal";
        }
        if b[4] == b'N' && b[5] == b'I' && b[6] == b'C' && b[7] == b'-' && b[8] == b'0' && b[9] == b'4' {
            return "Unsupported/missing NIC";
        }
    }
    "Unknown diagnostic"
}

/// Single-char ASCII glyph for Question Palette tiles & legend (no color-only reliance).
#[allow(dead_code)]
pub const fn palette_glyph(is_current: bool, is_review: bool, is_answered: bool) -> u8 {
    if is_current {
        b'>'
    } else if is_review {
        b'!'
    } else if is_answered {
        b'*'
    } else {
        b'.'
    }
}

/// Default auto-checkpoint interval: 30 seconds at 100 Hz PIT tick rate.
pub const AUTO_CHECKPOINT_INTERVAL_TICKS: u64 = 3_000;
static ANSWERS_DIRTY: AtomicBool = AtomicBool::new(false);
static CHECKPOINT_LAST_FAILED: AtomicBool = AtomicBool::new(false);
static CHECKPOINT_LAST_TICK: AtomicU64 = AtomicU64::new(0);
static CHECKPOINT_TARGET_SET: AtomicBool = AtomicBool::new(false);
static CHECKPOINT_TARGET_IP: AtomicU32 = AtomicU32::new(0);
static CHECKPOINT_TARGET_PORT: core::sync::atomic::AtomicU16 = core::sync::atomic::AtomicU16::new(8443);
static CHECKPOINT_HAS_PIN: AtomicBool = AtomicBool::new(false);
static CHECKPOINT_PIN: [core::sync::atomic::AtomicU8; 32] = [ZERO_BYTE; 32];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckpointTarget {
    pub ip: [u8; 4],
    pub port: u16,
    pub pin: Option<[u8; 32]>,
}

/// Records the active TLS checkpoint server target (set on `fetchtls` / `savetls` success).
pub fn set_checkpoint_target(ip: [u8; 4], port: u16, pin: Option<[u8; 32]>) {
    if is_exam_submitted() || port == 0 {
        return;
    }
    CHECKPOINT_TARGET_IP.store(u32::from_be_bytes(ip), Ordering::Release);
    CHECKPOINT_TARGET_PORT.store(port, Ordering::Release);
    match pin {
        Some(p) => {
            let mut i = 0usize;
            while i < 32 {
                CHECKPOINT_PIN[i].store(p[i], Ordering::Relaxed);
                i += 1;
            }
            CHECKPOINT_HAS_PIN.store(true, Ordering::Release);
        }
        None => {
            CHECKPOINT_HAS_PIN.store(false, Ordering::Release);
        }
    }
    CHECKPOINT_TARGET_SET.store(true, Ordering::Release);
}

/// Returns the active TLS checkpoint target, or `None` if unset or exam already submitted.
pub fn checkpoint_target() -> Option<CheckpointTarget> {
    if !CHECKPOINT_TARGET_SET.load(Ordering::Acquire) || is_exam_submitted() {
        return None;
    }
    let ip = CHECKPOINT_TARGET_IP.load(Ordering::Acquire).to_be_bytes();
    let port = CHECKPOINT_TARGET_PORT.load(Ordering::Acquire);
    if port == 0 {
        return None;
    }
    let pin = if CHECKPOINT_HAS_PIN.load(Ordering::Acquire) {
        let mut p = [0u8; 32];
        let mut i = 0usize;
        while i < 32 {
            p[i] = CHECKPOINT_PIN[i].load(Ordering::Relaxed);
            i += 1;
        }
        Some(p)
    } else {
        None
    };
    Some(CheckpointTarget { ip, port, pin })
}

/// Clears the active TLS checkpoint target (called on exam submit / reset).
pub fn clear_checkpoint_target() {
    CHECKPOINT_TARGET_SET.store(false, Ordering::Release);
    CHECKPOINT_TARGET_IP.store(0, Ordering::Release);
    CHECKPOINT_TARGET_PORT.store(8443, Ordering::Release);
    CHECKPOINT_HAS_PIN.store(false, Ordering::Release);
    CHECKPOINT_LAST_FAILED.store(false, Ordering::Release);
    let mut i = 0usize;
    while i < 32 {
        CHECKPOINT_PIN[i].store(0, Ordering::Relaxed);
        i += 1;
    }
}

pub fn is_answers_dirty() -> bool {
    ANSWERS_DIRTY.load(Ordering::Acquire)
}

/// Records the tick of a checkpoint attempt without clearing `ANSWERS_DIRTY` (backs off on error).
pub fn mark_checkpoint_attempt(now_ticks: u64) {
    CHECKPOINT_LAST_TICK.store(now_ticks, Ordering::Release);
}

/// Records that the last auto-checkpoint TLS sync failed while keeping `ANSWERS_DIRTY` for retry.
#[allow(dead_code)]
pub fn mark_checkpoint_failed(now_ticks: u64) {
    CHECKPOINT_LAST_FAILED.store(true, Ordering::Release);
    CHECKPOINT_LAST_TICK.store(now_ticks, Ordering::Release);
}

#[allow(dead_code)]
pub fn is_checkpoint_failed() -> bool {
    CHECKPOINT_LAST_FAILED.load(Ordering::Acquire)
}

/// Returns a calm Exam Vault header sync pill `(label, is_retry)` when auto-save is active.
#[allow(dead_code)]
pub fn checkpoint_sync_badge() -> Option<(&'static str, bool)> {
    if EXAM_SUBMITTED.load(Ordering::Acquire) || !CHECKPOINT_TARGET_SET.load(Ordering::Acquire) {
        return None;
    }
    if CHECKPOINT_LAST_FAILED.load(Ordering::Acquire) && ANSWERS_DIRTY.load(Ordering::Acquire) {
        Some(("SYNC RETRY", true))
    } else if ANSWERS_DIRTY.load(Ordering::Acquire) {
        Some(("SAVING...", false))
    } else {
        None
    }
}

/// Clears `ANSWERS_DIRTY` and records the sync tick after a verified server checkpoint ACK.
pub fn mark_checkpoint_synced(now_ticks: u64) {
    ANSWERS_DIRTY.store(false, Ordering::Release);
    CHECKPOINT_LAST_FAILED.store(false, Ordering::Release);
    CHECKPOINT_LAST_TICK.store(now_ticks, Ordering::Release);
}

/// Pure `#![no_std]` eligibility helper for periodic auto-checkpointing.
pub const fn checkpoint_needed_raw(
    dirty: bool,
    submitted: bool,
    has_target: bool,
    now_ticks: u64,
    last_ticks: u64,
    interval_ticks: u64,
) -> bool {
    if !dirty || submitted || !has_target || interval_ticks == 0 {
        return false;
    }
    now_ticks.saturating_sub(last_ticks) >= interval_ticks
}

/// Returns `true` when answers are dirty, exam is unsubmitted, a TLS checkpoint target
/// is active, and at least `interval_ticks` have elapsed since the last attempt.
pub fn checkpoint_tick_needed(now_ticks: u64, interval_ticks: u64) -> bool {
    checkpoint_needed_raw(
        ANSWERS_DIRTY.load(Ordering::Acquire),
        EXAM_SUBMITTED.load(Ordering::Acquire),
        CHECKPOINT_TARGET_SET.load(Ordering::Acquire),
        now_ticks,
        CHECKPOINT_LAST_TICK.load(Ordering::Acquire),
        interval_ticks,
    )
}

/// Side-effect-free unit self-test covering dirty flag, cooldown, submitted, and target guards.
pub fn selftest_auto_checkpoint() -> bool {
    let clean_skip = !checkpoint_needed_raw(false, false, true, 10_000, 0, AUTO_CHECKPOINT_INTERVAL_TICKS);
    let sub_guard = !checkpoint_needed_raw(true, true, true, 10_000, 0, AUTO_CHECKPOINT_INTERVAL_TICKS);
    let target_guard = !checkpoint_needed_raw(true, false, false, 10_000, 0, AUTO_CHECKPOINT_INTERVAL_TICKS);
    let zero_iv = !checkpoint_needed_raw(true, false, true, 10_000, 0, 0);
    let cooldown_wait = !checkpoint_needed_raw(true, false, true, 3_999, 1_000, AUTO_CHECKPOINT_INTERVAL_TICKS)
        && !checkpoint_needed_raw(true, false, true, 500, 1_000, AUTO_CHECKPOINT_INTERVAL_TICKS);
    let fires_exact = checkpoint_needed_raw(true, false, true, 4_000, 1_000, AUTO_CHECKPOINT_INTERVAL_TICKS);
    let fires_after = checkpoint_needed_raw(true, false, true, 9_500, 1_000, AUTO_CHECKPOINT_INTERVAL_TICKS);
    clean_skip && sub_guard && target_guard && zero_iv && cooldown_wait && fires_exact && fires_after
}

pub fn set_exam_duration_secs(secs: u32) {
    let clamped = secs.clamp(60, 43_200);
    ACTIVE_DURATION_SECS.store(clamped, Ordering::Release);
}

pub fn exam_duration_secs() -> u32 {
    ACTIVE_DURATION_SECS.load(Ordering::Acquire)
}

pub fn copy_all_answers(out: &mut [u8]) -> usize {
    let n = active_question_count().min(out.len());
    let mut i = 0;
    while i < n {
        out[i] = EXAM_ANS[i].load(Ordering::Relaxed);
        i += 1;
    }
    n
}

pub fn restore_all_answers(ans: &[u8]) -> usize {
    if is_exam_submitted() {
        return 0;
    }
    let n = active_question_count().min(ans.len()).min(MAX_EXAM_QUESTIONS);
    let mut restored = 0usize;
    let mut i = 0usize;
    while i < n {
        let v = ans[i];
        if v <= 4 {
            EXAM_ANS[i].store(v, Ordering::Release);
            if v != 0 {
                restored += 1;
            }
        }
        i += 1;
    }
    if n > 0 {
        ANSWERS_DIRTY.store(false, Ordering::Release);
        CHECKPOINT_LAST_FAILED.store(false, Ordering::Release);
    }
    restored
}

#[derive(Clone, Copy, Debug)]
pub struct ExamSnapshot {
    pub active: bool,
    pub submitted: bool,
    pub q_idx: usize,
    pub answers: [u8; 4],
    #[allow(dead_code)]
    pub review: [bool; 4],
}

pub const EXAM_QUESTIONS: [(&str, [&str; 4]); 12] = [
    (
        "Q1. What is the time complexity of binary search?",
        ["A) O(n)", "B) O(log n)", "C) O(n log n)", "D) O(1)"],
    ),
    (
        "Q2. Which protocol resolves IPv4 to MAC address?",
        ["A) DNS", "B) HTTP", "C) ARP", "D) ICMP"],
    ),
    (
        "Q3. Which SHA-256 output size is standard?",
        ["A) 128 bits", "B) 160 bits", "C) 256 bits", "D) 512 bits"],
    ),
    (
        "Q4. Which AEAD cipher secures TSOS TLS 1.3 records?",
        ["A) RC4", "B) ChaCha20-Poly1305", "C) DES-CBC", "D) MD5-HMAC"],
    ),
    (
        "Q5. Which signature scheme verifies TSOS audit receipts?",
        ["A) RSA-512", "B) Ed25519", "C) DSA-1024", "D) CRC32"],
    ),
    (
        "Q6. What enforces read-only protection on host NVMe drives?",
        ["A) SWAP", "B) RO=ON Guard", "C) DHCP", "D) NAT"],
    ),
    (
        "Q7. Which CPU privilege ring runs the TSOS kernel?",
        ["A) Ring 3", "B) Ring 2", "C) Ring 1", "D) Ring 0"],
    ),
    (
        "Q8. Which transport protocol carries DNS queries by default?",
        ["A) UDP 53", "B) TCP 22", "C) ICMP 0", "D) TCP 443"],
    ),
    (
        "Q9. Which data structure operates in FIFO order?",
        ["A) Stack", "B) Queue", "C) Heap", "D) Trie"],
    ),
    (
        "Q10. Which AI role blocks generative answers in Exam Vault?",
        ["A) Desktop", "B) Authority", "C) CandidateLocked", "D) Debug"],
    ),
    (
        "Q11. Which hardware descriptor size matches r8169/e1000e?",
        ["A) 4 bytes", "B) 8 bytes", "C) 16 bytes", "D) 64 bytes"],
    ),
    (
        "Q12. Which boot standard verifies signed PXE kernels?",
        ["A) Legacy MBR", "B) UEFI Secure Boot", "C) FAT12", "D) Telnet"],
    ),
];

/// Returns `true` if a USB interface class is permitted under current Exam Vault policy.
/// When locked, USB Mass Storage (class `0x08`) is blocked and counted as a tamper deny.
pub fn allow_usb_class(usb_class: u8) -> bool {
    if !EXAM_LOCKED.load(Ordering::Acquire) {
        return true;
    }
    if usb_class == 0x08 {
        DENY_COUNT.fetch_add(1, Ordering::Relaxed);
        false
    } else {
        true
    }
}

/// Locks Vault Mode and activates the distraction-free Exam Kiosk UI.
/// The countdown timer stays held at full duration until `arm_exam_timer()` is called
/// when the candidate acknowledges the Pre-Exam Instructions modal.
pub fn start_kiosk(server_ip: [u8; 4], ts_sec: u64) -> bool {
    let newly = lock_exam(server_ip, ts_sec);
    KIOSK_ACTIVE.store(true, Ordering::Release);
    newly
}

/// Starts the exam countdown timer once when the candidate confirms Pre-Exam Instructions.
pub fn arm_exam_timer(now_sod: u32) {
    if !EXAM_SUBMITTED.load(Ordering::Acquire) && EXAM_END_SOD_P1.load(Ordering::Acquire) == 0 {
        let end_sod = ((now_sod % 86_400) + exam_duration_secs()) % 86_400;
        EXAM_END_SOD_P1.store(end_sod + 1, Ordering::Release);
    }
}

pub fn remaining_secs(now_sod: u32) -> u32 {
    if EXAM_SUBMITTED.load(Ordering::Acquire) {
        return 0;
    }
    let raw = EXAM_END_SOD_P1.load(Ordering::Acquire);
    if raw == 0 {
        return exam_duration_secs();
    }
    let end = raw - 1;
    let now = now_sod % 86_400;
    let diff = (end + 86_400 - now) % 86_400;
    if diff > exam_duration_secs() { 0 } else { diff }
}

pub fn toggle_review() -> bool {
    if EXAM_SUBMITTED.load(Ordering::Acquire) {
        return false;
    }
    let n = active_question_count();
    let idx = (EXAM_Q_INDEX.load(Ordering::Relaxed) as usize) % n;
    let prev = EXAM_REV[idx].load(Ordering::Acquire);
    EXAM_REV[idx].store(!prev, Ordering::Release);
    true
}

pub fn is_kiosk_active() -> bool {
    KIOSK_ACTIVE.load(Ordering::Acquire)
}

pub fn exam_snapshot() -> ExamSnapshot {
    ExamSnapshot {
        active: KIOSK_ACTIVE.load(Ordering::Acquire),
        submitted: EXAM_SUBMITTED.load(Ordering::Acquire),
        q_idx: (EXAM_Q_INDEX.load(Ordering::Relaxed) as usize) % active_question_count(),
        answers: [
            EXAM_ANS[0].load(Ordering::Relaxed),
            EXAM_ANS[1].load(Ordering::Relaxed),
            EXAM_ANS[2].load(Ordering::Relaxed),
            EXAM_ANS[3].load(Ordering::Relaxed),
        ],
        review: [
            EXAM_REV[0].load(Ordering::Relaxed),
            EXAM_REV[1].load(Ordering::Relaxed),
            EXAM_REV[2].load(Ordering::Relaxed),
            EXAM_REV[3].load(Ordering::Relaxed),
        ],
    }
}

pub fn select_answer(choice: u8) -> bool {
    if EXAM_SUBMITTED.load(Ordering::Acquire) {
        DENY_COUNT.fetch_add(1, Ordering::Relaxed);
        return false;
    }
    if !(1..=4).contains(&choice) {
        return false;
    }
    let n = active_question_count();
    let idx = (EXAM_Q_INDEX.load(Ordering::Relaxed) as usize) % n;
    let prev = EXAM_ANS[idx].swap(choice, Ordering::AcqRel);
    if prev != choice {
        ANSWERS_DIRTY.store(true, Ordering::Release);
    }
    true
}

/// Clears the currently selected answer and marks `ANSWERS_DIRTY` if it changed.
pub fn clear_answer() -> bool {
    if EXAM_SUBMITTED.load(Ordering::Acquire) {
        DENY_COUNT.fetch_add(1, Ordering::Relaxed);
        return false;
    }
    let n = active_question_count();
    let idx = (EXAM_Q_INDEX.load(Ordering::Relaxed) as usize) % n;
    let prev = EXAM_ANS[idx].swap(0, Ordering::AcqRel);
    if prev != 0 {
        ANSWERS_DIRTY.store(true, Ordering::Release);
    }
    true
}


/// Jumps directly to the next question marked for review (wraps around across
/// all `active_question_count()` questions up to `MAX_EXAM_QUESTIONS` = 256).
/// Returns `Some(new_idx)` if a reviewed question exists, or `None` otherwise.
pub fn jump_next_review() -> Option<usize> {
    let n = active_question_count();
    if n == 0 {
        return None;
    }
    let cur = exam_snapshot().q_idx % n;
    for step in 1..=n {
        let cand = (cur + step) % n;
        if EXAM_REV[cand].load(Ordering::Acquire) {
            let delta = cand as isize - cur as isize;
            return Some(move_question(delta));
        }
    }
    None
}

pub fn move_question(delta: isize) -> usize {
    let n = active_question_count() as isize;
    let cur = (EXAM_Q_INDEX.load(Ordering::Relaxed) as isize) % n;
    let next = (cur + delta).rem_euclid(n) as u8;
    EXAM_Q_INDEX.store(next, Ordering::Release);
    next as usize
}

/// Freezes candidate answers and returns a FIPS 180-4 SHA-256 receipt binding Vault state + answers.
pub fn submit_exam(version: &str) -> [u8; 32] {
    EXAM_SUBMITTED.store(true, Ordering::Release);
    ANSWERS_DIRTY.store(false, Ordering::Release);
    clear_checkpoint_target();
    let st = status();
    let ex = exam_snapshot();
    let mut payload = [0u8; 128];
    let mut pos = 0usize;
    for chunk in [b"TSOS-EXAM-SUBMIT-V1|".as_slice(), version.as_bytes()] {
        let n = core::cmp::min(chunk.len(), payload.len() - pos);
        payload[pos..pos + n].copy_from_slice(&chunk[..n]);
        pos += n;
    }
    if pos + 22 <= payload.len() {
        payload[pos] = if st.locked { 1 } else { 0 };
        payload[pos + 1] = if st.storage_ro { 1 } else { 0 };
        payload[pos + 2..pos + 6].copy_from_slice(&st.allowed_ip);
        payload[pos + 6..pos + 10].copy_from_slice(&st.denies.to_be_bytes());
        payload[pos + 10..pos + 18].copy_from_slice(&st.lock_ts_sec.to_be_bytes());
        payload[pos + 18..pos + 22].copy_from_slice(&ex.answers);
        pos += 22;
    }
    sha256(&payload[..pos])
}

const PAPER_CAP: usize = 65536;
#[allow(clippy::declare_interior_mutable_const)]
const ZERO_BYTE: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
static LIVE_PAPER_BUF: [core::sync::atomic::AtomicU8; PAPER_CAP] = [ZERO_BYTE; PAPER_CAP];
static LIVE_PAPER_LEN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static LIVE_PAPER_HASH: [core::sync::atomic::AtomicU8; 32] = [ZERO_BYTE; 32];
static LIVE_PAPER_READY: AtomicBool = AtomicBool::new(false);

pub fn has_live_paper() -> bool {
    LIVE_PAPER_READY.load(Ordering::Acquire)
}

fn strip_http_headers(raw: &[u8]) -> &[u8] {
    if raw.len() >= 4 {
        let mut i = 0;
        while i + 3 < raw.len() {
            if raw[i] == b'\r' && raw[i + 1] == b'\n' && raw[i + 2] == b'\r' && raw[i + 3] == b'\n' {
                return &raw[i + 4..];
            }
            i += 1;
        }
    }
    raw
}

pub fn store_fetched_paper(raw: &[u8]) -> ([u8; 32], usize) {
    let body = strip_http_headers(raw);
    let n = if body.len() > PAPER_CAP { PAPER_CAP } else { body.len() };
    let mut i = 0;
    while i < n {
        LIVE_PAPER_BUF[i].store(body[i], Ordering::Relaxed);
        i += 1;
    }
    LIVE_PAPER_LEN.store(n, Ordering::Relaxed);
    // Count non-empty lines and update dynamic question palette count (1..=256)
    let mut q_cnt = 0usize;
    let mut in_line = false;
    let mut k = 0usize;
    while k < n {
        let b = body[k];
        if b == b'\n' {
            if in_line {
                q_cnt += 1;
                in_line = false;
            }
        } else if b != b'\r' && b != b' ' && b != b'\t' {
            in_line = true;
        }
        k += 1;
    }
    if in_line {
        q_cnt += 1;
    }
    if q_cnt > 0 {
        set_active_question_count(q_cnt);
    }
    let digest = sha256(body);
    let mut j = 0;
    while j < 32 {
        LIVE_PAPER_HASH[j].store(digest[j], Ordering::Relaxed);
        j += 1;
    }
    LIVE_PAPER_READY.store(true, Ordering::Release);
    (digest, n)
}
pub fn read_live_paper(out: &mut [u8]) -> Option<(usize, [u8; 32])> {
    if !LIVE_PAPER_READY.load(Ordering::Acquire) {
        return None;
    }
    let len = LIVE_PAPER_LEN.load(Ordering::Relaxed);
    let n = if len > out.len() { out.len() } else { len };
    let mut i = 0;
    while i < n {
        out[i] = LIVE_PAPER_BUF[i].load(Ordering::Relaxed);
        i += 1;
    }
    let mut hash = [0u8; 32];
    let mut j = 0;
    while j < 32 {
        hash[j] = LIVE_PAPER_HASH[j].load(Ordering::Relaxed);
        j += 1;
    }
    Some((n, hash))
}

pub fn live_paper_hash_prefix(out: &mut [u8; 16]) -> bool {
    if !LIVE_PAPER_READY.load(Ordering::Acquire) {
        return false;
    }
    let mut hash = [0u8; 32];
    let mut j = 0;
    while j < 32 {
        hash[j] = LIVE_PAPER_HASH[j].load(Ordering::Relaxed);
        j += 1;
    }
    let mut hex = [0u8; 64];
    format_hex(&hash, &mut hex);
    let mut k = 0;
    while k < 16 {
        out[k] = hex[k];
        k += 1;
    }
    true
}

pub const CAND_ID_CAP: usize = 16;
static CAND_ID_BUF: [core::sync::atomic::AtomicU8; CAND_ID_CAP] = [ZERO_BYTE; CAND_ID_CAP];
static CAND_ID_LEN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static CAND_ID_LOCKED: AtomicBool = AtomicBool::new(false);

pub fn set_candidate_id(raw: &str) -> Option<usize> {
    if CAND_ID_LOCKED.load(Ordering::Acquire) {
        DENY_COUNT.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    let mut n = 0usize;
    for b in raw.bytes() {
        if n >= CAND_ID_CAP {
            break;
        }
        let ok = (b >= b'A' && b <= b'Z')
            || (b >= b'a' && b <= b'z')
            || (b >= b'0' && b <= b'9')
            || b == b'-'
            || b == b'_';
        if ok {
            CAND_ID_BUF[n].store(b, Ordering::Relaxed);
            n += 1;
        }
    }
    CAND_ID_LEN.store(n, Ordering::Release);
    if n > 0 && is_locked() {
        CAND_ID_LOCKED.store(true, Ordering::Release);
    }
    Some(n)
}

pub fn get_candidate_id(out: &mut [u8; CAND_ID_CAP]) -> usize {
    let n = CAND_ID_LEN.load(Ordering::Acquire);
    let mut i = 0;
    while i < n && i < CAND_ID_CAP {
        out[i] = CAND_ID_BUF[i].load(Ordering::Relaxed);
        i += 1;
    }
    n
}

pub const CAND_NAME_CAP: usize = 28;
pub const CAND_SEAT_CAP: usize = 8;
pub const DEFAULT_INSTITUTE_CODE: &str = "DEMO-INST";
pub const DEFAULT_CENTER_CODE: &str = "CTR-01";
static CAND_NAME_BUF: [core::sync::atomic::AtomicU8; CAND_NAME_CAP] = [ZERO_BYTE; CAND_NAME_CAP];
static CAND_NAME_LEN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static CAND_SEAT_BUF: [core::sync::atomic::AtomicU8; CAND_SEAT_CAP] = [ZERO_BYTE; CAND_SEAT_CAP];
static CAND_SEAT_LEN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

#[allow(dead_code)]
pub fn set_candidate_name(raw: &str) -> usize {
    let mut n = 0usize;
    let mut prev_space = true;
    for b in raw.bytes() {
        if n >= CAND_NAME_CAP {
            break;
        }
        let is_alpha = (b >= b'A' && b <= b'Z') || (b >= b'a' && b <= b'z');
        if is_alpha {
            // Preserve typed A-Z verbatim; capitalize word-initial a-z for clean Title Case display.
            let ch = if prev_space && b >= b'a' && b <= b'z' { b - 32 } else { b };
            CAND_NAME_BUF[n].store(ch, Ordering::Relaxed);
            n += 1;
            prev_space = false;
        } else if b == b' ' && !prev_space {
            CAND_NAME_BUF[n].store(b' ', Ordering::Relaxed);
            n += 1;
            prev_space = true;
        }
    }
    while n > 0 && CAND_NAME_BUF[n - 1].load(Ordering::Relaxed) == b' ' {
        n -= 1;
    }
    CAND_NAME_LEN.store(n, Ordering::Release);
    n
}

#[allow(dead_code)]
pub fn get_candidate_name(out: &mut [u8; CAND_NAME_CAP]) -> usize {
    let n = CAND_NAME_LEN.load(Ordering::Acquire);
    let mut i = 0;
    while i < n && i < CAND_NAME_CAP {
        out[i] = CAND_NAME_BUF[i].load(Ordering::Relaxed);
        i += 1;
    }
    n
}

#[allow(dead_code)]
pub fn set_candidate_seat(raw: &str) -> usize {
    let mut n = 0usize;
    for b in raw.bytes() {
        if n >= CAND_SEAT_CAP {
            break;
        }
        let up = if b >= b'a' && b <= b'z' { b - 32 } else { b };
        if (up >= b'A' && up <= b'Z') || (up >= b'0' && up <= b'9') || up == b'-' {
            CAND_SEAT_BUF[n].store(up, Ordering::Relaxed);
            n += 1;
        }
    }
    CAND_SEAT_LEN.store(n, Ordering::Release);
    n
}

#[allow(dead_code)]
pub fn get_candidate_seat(out: &mut [u8; CAND_SEAT_CAP]) -> usize {
    let n = CAND_SEAT_LEN.load(Ordering::Acquire);
    let mut i = 0;
    while i < n && i < CAND_SEAT_CAP {
        out[i] = CAND_SEAT_BUF[i].load(Ordering::Relaxed);
        i += 1;
    }
    n
}

#[allow(dead_code)]
pub fn has_candidate_checkin() -> bool {
    CAND_ID_LEN.load(Ordering::Acquire) > 0 && CAND_NAME_LEN.load(Ordering::Acquire) > 0
}

pub fn is_paper_loaded() -> bool {
    LIVE_PAPER_READY.load(Ordering::Acquire)
}

pub fn is_candidate_id_locked() -> bool {
    CAND_ID_LOCKED.load(Ordering::Acquire)
}

pub fn is_exam_submitted() -> bool {
    EXAM_SUBMITTED.load(Ordering::Acquire)
}

pub fn record_deny() {
    DENY_COUNT.fetch_add(1, Ordering::Relaxed);
}

pub fn selftest_sha256_kat() -> bool {
    let d = sha256(b"abc");
    let mut hex = [0u8; 64];
    format_hex(&d, &mut hex);
    &hex == b"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
}

/// Parse live pipe-delimited question line (`Q|A|B|C|D`) into byte ranges inside `out_buf`.
/// Returns `None` when no live paper is loaded or line `q_idx` is missing/malformed.
pub fn parse_live_question_ranges(
    q_idx: usize,
    out_buf: &mut [u8; 512],
) -> Option<((usize, usize), [(usize, usize); 4])> {
    if !LIVE_PAPER_READY.load(Ordering::Acquire) {
        return None;
    }
    let total = LIVE_PAPER_LEN.load(Ordering::Relaxed).min(PAPER_CAP);
    let mut line_no = 0usize;
    let mut i = 0usize;
    while i < total && line_no < q_idx {
        if LIVE_PAPER_BUF[i].load(Ordering::Relaxed) == b'\n' {
            line_no += 1;
        }
        i += 1;
    }
    if line_no != q_idx || i >= total {
        return None;
    }
    let mut n = 0usize;
    while i < total && n < out_buf.len() {
        let b = LIVE_PAPER_BUF[i].load(Ordering::Relaxed);
        if b == b'\n' {
            break;
        }
        if b != b'\r' {
            out_buf[n] = b;
            n += 1;
        }
        i += 1;
    }
    if n == 0 {
        return None;
    }
    let mut parts = [(0usize, 0usize); 5];
    let mut p_idx = 0usize;
    let mut start = 0usize;
    let mut j = 0usize;
    while j <= n {
        if j == n || out_buf[j] == b'|' {
            if p_idx >= 5 {
                return None;
            }
            parts[p_idx] = (start, j);
            p_idx += 1;
            start = j + 1;
        }
        j += 1;
    }
    if p_idx != 5 || parts[0].1 <= parts[0].0 {
        return None;
    }
    Some((parts[0], [parts[1], parts[2], parts[3], parts[4]]))
}
