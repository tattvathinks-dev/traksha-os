#![allow(dead_code)]
//! Clean-room Interactive Notes Editor App (Traksha OS / TSOS v28.0.0).
//! Developed by Tattvashila Labs — pure `#![no_std]` Rust, zero `unsafe`.

use core::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

pub const MAX_NOTES_BYTES: usize = 512;

static BUF: [AtomicU8; MAX_NOTES_BYTES] = [const { AtomicU8::new(0) }; MAX_NOTES_BYTES];
static LEN: AtomicUsize = AtomicUsize::new(0);
static SAVED: AtomicBool = AtomicBool::new(true);

pub fn clear() {
    LEN.store(0, Ordering::Relaxed);
    SAVED.store(false, Ordering::Relaxed);
}

pub fn save() {
    SAVED.store(true, Ordering::Relaxed);
}

pub fn is_saved() -> bool {
    SAVED.load(Ordering::Relaxed)
}

pub fn char_count() -> usize {
    LEN.load(Ordering::Relaxed)
}

pub fn copy_text(out: &mut [u8]) -> usize {
    let n = LEN.load(Ordering::Relaxed).min(out.len()).min(MAX_NOTES_BYTES);
    let mut i = 0;
    while i < n {
        out[i] = BUF[i].load(Ordering::Relaxed);
        i += 1;
    }
    n
}

pub fn line_count() -> usize {
    let n = LEN.load(Ordering::Relaxed).min(MAX_NOTES_BYTES);
    let mut lines = 1usize;
    let mut i = 0;
    while i < n {
        if BUF[i].load(Ordering::Relaxed) == b'\n' {
            lines += 1;
        }
        i += 1;
    }
    lines
}

pub fn word_count() -> usize {
    let n = LEN.load(Ordering::Relaxed).min(MAX_NOTES_BYTES);
    let mut words = 0usize;
    let mut in_word = false;
    let mut i = 0;
    while i < n {
        let b = BUF[i].load(Ordering::Relaxed);
        let ws = b == b' ' || b == b'\n' || b == b'\t';
        if !ws && !in_word {
            words += 1;
            in_word = true;
        } else if ws {
            in_word = false;
        }
        i += 1;
    }
    words
}

/// Returns true if the key was consumed by the Notes editor.
/// Esc (0x1B) and Tab (0x09) are intentionally left unconsumed to switch apps.
pub fn handle_key(b: u8) -> bool {
    match b {
        0x1B | b'\t' => false,
        0x13 => {
            // Ctrl+S: mark saved in RAM buffer
            save();
            true
        }
        0x08 | 0x7F => {
            let n = LEN.load(Ordering::Relaxed);
            if n > 0 {
                LEN.store(n - 1, Ordering::Relaxed);
                SAVED.store(false, Ordering::Relaxed);
            }
            true
        }
        b'\r' | b'\n' => {
            let n = LEN.load(Ordering::Relaxed);
            if n < MAX_NOTES_BYTES {
                BUF[n].store(b'\n', Ordering::Relaxed);
                LEN.store(n + 1, Ordering::Relaxed);
                SAVED.store(false, Ordering::Relaxed);
            }
            true
        }
        0x20..=0x7E => {
            let n = LEN.load(Ordering::Relaxed);
            if n < MAX_NOTES_BYTES {
                BUF[n].store(b, Ordering::Relaxed);
                LEN.store(n + 1, Ordering::Relaxed);
                SAVED.store(false, Ordering::Relaxed);
            }
            true
        }
        _ => false,
    }
}

pub fn self_test() -> bool {
    let prev_saved = is_saved();
    let mut backup = [0u8; MAX_NOTES_BYTES];
    let prev_len = copy_text(&mut backup);

    clear();
    for &ch in b"Hi TSOS\nLine 2" {
        let _ = handle_key(ch);
    }
    let ok_len = char_count() == 14;
    let ok_lines = line_count() == 2;
    let ok_words = word_count() == 4;
    let _ = handle_key(0x08); // remove '2'
    let ok_bs = char_count() == 13;
    let _ = handle_key(0x13); // Ctrl+S
    let ok_save = is_saved();

    // Restore prior state
    let mut i = 0;
    while i < prev_len {
        BUF[i].store(backup[i], Ordering::Relaxed);
        i += 1;
    }
    LEN.store(prev_len, Ordering::Relaxed);
    SAVED.store(prev_saved, Ordering::Relaxed);

    ok_len && ok_lines && ok_words && ok_bs && ok_save
}
