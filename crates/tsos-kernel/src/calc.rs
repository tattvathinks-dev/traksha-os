//! Clean-room Interactive Calculator App (Traksha OS / TSOS v27.0.0).
//! Developed by Tattvashila Labs — pure `#![no_std]` Rust, zero `unsafe`.

use core::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, Ordering};

static ACC: AtomicI64 = AtomicI64::new(0);
static CUR: AtomicI64 = AtomicI64::new(0);
static OP: AtomicU8 = AtomicU8::new(0); // 0=none, b'+', b'-', b'*', b'/'
static HAS_CUR: AtomicBool = AtomicBool::new(false);
static ERR: AtomicBool = AtomicBool::new(false);

fn apply_op(a: i64, b: i64, op: u8) -> Result<i64, ()> {
    match op {
        b'+' => Ok(a.saturating_add(b)),
        b'-' => Ok(a.saturating_sub(b)),
        b'*' => Ok(a.saturating_mul(b)),
        b'/' => {
            if b == 0 {
                Err(())
            } else {
                Ok(a / b)
            }
        }
        _ => Ok(b),
    }
}

pub fn clear() {
    ACC.store(0, Ordering::Relaxed);
    CUR.store(0, Ordering::Relaxed);
    OP.store(0, Ordering::Relaxed);
    HAS_CUR.store(false, Ordering::Relaxed);
    ERR.store(false, Ordering::Relaxed);
}

pub fn handle_key(b: u8) -> bool {
    if b == b'c' || b == b'C' {
        clear();
        return true;
    }
    if ERR.load(Ordering::Relaxed) {
        if b.is_ascii_digit() {
            clear();
        } else {
            return false;
        }
    }
    match b {
        b'0'..=b'9' => {
            let d = (b - b'0') as i64;
            let cur = CUR.load(Ordering::Relaxed);
            if cur.abs() < 999_999_999_999 {
                let next = if cur < 0 { cur * 10 - d } else { cur * 10 + d };
                CUR.store(next, Ordering::Relaxed);
                HAS_CUR.store(true, Ordering::Relaxed);
            }
            true
        }
        0x08 | 0x7F => {
            let cur = CUR.load(Ordering::Relaxed);
            CUR.store(cur / 10, Ordering::Relaxed);
            true
        }
        b'+' | b'-' | b'*' | b'/' => {
            let op_prev = OP.load(Ordering::Relaxed);
            let cur = CUR.load(Ordering::Relaxed);
            if HAS_CUR.load(Ordering::Relaxed) {
                let acc = ACC.load(Ordering::Relaxed);
                match apply_op(acc, cur, op_prev) {
                    Ok(res) => ACC.store(res, Ordering::Relaxed),
                    Err(()) => {
                        ERR.store(true, Ordering::Relaxed);
                        return true;
                    }
                }
                CUR.store(0, Ordering::Relaxed);
                HAS_CUR.store(false, Ordering::Relaxed);
            }
            OP.store(b, Ordering::Relaxed);
            true
        }
        b'=' | b'\r' | b'\n' => {
            let op_prev = OP.load(Ordering::Relaxed);
            if op_prev != 0 && HAS_CUR.load(Ordering::Relaxed) {
                let acc = ACC.load(Ordering::Relaxed);
                let cur = CUR.load(Ordering::Relaxed);
                match apply_op(acc, cur, op_prev) {
                    Ok(res) => {
                        ACC.store(res, Ordering::Relaxed);
                        CUR.store(0, Ordering::Relaxed);
                        HAS_CUR.store(false, Ordering::Relaxed);
                        OP.store(0, Ordering::Relaxed);
                    }
                    Err(()) => {
                        ERR.store(true, Ordering::Relaxed);
                    }
                }
                return true;
            }
            false
        }
        _ => false,
    }
}

pub fn op_str() -> &'static str {
    if ERR.load(Ordering::Relaxed) {
        return "ERR";
    }
    match OP.load(Ordering::Relaxed) {
        b'+' => "+",
        b'-' => "-",
        b'*' => "x",
        b'/' => "/",
        _ => " ",
    }
}

pub fn format_display(out: &mut [u8; 24]) -> &str {
    if ERR.load(Ordering::Relaxed) {
        out[..3].copy_from_slice(b"ERR");
        return core::str::from_utf8(&out[..3]).unwrap_or("ERR");
    }
    let val = if HAS_CUR.load(Ordering::Relaxed) || OP.load(Ordering::Relaxed) == 0 {
        if HAS_CUR.load(Ordering::Relaxed) {
            CUR.load(Ordering::Relaxed)
        } else {
            ACC.load(Ordering::Relaxed)
        }
    } else {
        ACC.load(Ordering::Relaxed)
    };
    if val == 0 {
        out[0] = b'0';
        return core::str::from_utf8(&out[..1]).unwrap_or("0");
    }
    let neg = val < 0;
    let mut n = if neg { val.unsigned_abs() } else { val as u64 };
    let mut pos = out.len();
    while n > 0 && pos > 1 {
        pos -= 1;
        out[pos] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    if neg && pos > 0 {
        pos -= 1;
        out[pos] = b'-';
    }
    core::str::from_utf8(&out[pos..]).unwrap_or("0")
}

#[allow(dead_code)]
pub fn self_test() -> bool {
    clear();
    let ok1 = apply_op(12, 30, b'+') == Ok(42);
    let ok2 = apply_op(100, 4, b'/') == Ok(25);
    let ok3 = apply_op(9, 0, b'/').is_err();
    ok1 && ok2 && ok3
}
