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
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];

    let bit_len = (data.len() as u64) * 8;
    let total_len = (data.len() + 9).div_ceil(64) * 64;
    let len_bytes = bit_len.to_be_bytes();

    let mut off = 0usize;
    while off < total_len {
        let mut block = [0u8; 64];
        for (i, slot) in block.iter_mut().enumerate() {
            let idx = off + i;
            if idx < data.len() {
                *slot = data[idx];
            } else if idx == data.len() {
                *slot = 0x80;
            } else if idx >= total_len - 8 {
                *slot = len_bytes[idx - (total_len - 8)];
            }
        }
        let mut w = [0u32; 64];
        for (i, slot) in w.iter_mut().take(16).enumerate() {
            let j = i * 4;
            *slot = u32::from_be_bytes([block[j], block[j + 1], block[j + 2], block[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
        off += 64;
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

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

pub const EXAM_QUESTIONS: [(&str, [&str; 4]); 4] = [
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
pub fn start_kiosk(server_ip: [u8; 4], ts_sec: u64) -> bool {
    let newly = lock_exam(server_ip, ts_sec);
    if EXAM_END_SOD_P1.load(Ordering::Acquire) == 0 {
        let end_sod = ((ts_sec as u32) % 86_400 + exam_duration_secs()) % 86_400;
        EXAM_END_SOD_P1.store(end_sod + 1, Ordering::Release);
    }
    KIOSK_ACTIVE.store(true, Ordering::Release);
    newly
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
    EXAM_ANS[idx].store(choice, Ordering::Release);
    true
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
