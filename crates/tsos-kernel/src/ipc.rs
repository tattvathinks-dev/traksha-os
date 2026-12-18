#![allow(dead_code)]
//! Clean-room Isolated IPC Message Broker & Syscall ABI (Phase 7 — Traksha OS / TSOS).
//! Developed by Tattvashila Labs — clean-room `#![no_std]` Rust.

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub const MAX_ENDPOINTS: usize = 8;
pub const MAILBOX_DEPTH: usize = 16;
pub const MSG_PAYLOAD_LEN: usize = 32;

/// Stable Userspace Syscall ABI Numbers (Traksha OS v1)
pub const SYS_ABI_VERSION: u64 = 0x10;
pub const SYS_INPUT_POLL: u64 = 0x11;
pub const SYS_IPC_SEND: u64 = 0x12;
pub const SYS_IPC_RECV: u64 = 0x13;
pub const SYS_EXIT: u64 = 0x3C;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct IpcMessage {
    pub sender_pid: u8,
    pub kind: u16,
    pub len: u8,
    pub payload: [u8; MSG_PAYLOAD_LEN],
}

impl IpcMessage {
    pub const fn empty() -> Self {
        Self {
            sender_pid: 0,
            kind: 0,
            len: 0,
            payload: [0u8; MSG_PAYLOAD_LEN],
        }
    }

    pub fn from_bytes(sender_pid: u8, kind: u16, data: &[u8]) -> Self {
        let mut msg = Self::empty();
        msg.sender_pid = sender_pid;
        msg.kind = kind;
        let n = data.len().min(MSG_PAYLOAD_LEN);
        msg.payload[..n].copy_from_slice(&data[..n]);
        msg.len = n as u8;
        msg
    }
}

#[derive(Copy, Clone)]
struct Mailbox {
    head: usize,
    tail: usize,
    slots: [IpcMessage; MAILBOX_DEPTH],
}

impl Mailbox {
    const fn new() -> Self {
        Self {
            head: 0,
            tail: 0,
            slots: [IpcMessage::empty(); MAILBOX_DEPTH],
        }
    }
}

static LOCK: AtomicBool = AtomicBool::new(false);
static TOTAL_SENT: AtomicUsize = AtomicUsize::new(0);
static mut MAILBOXES: [Mailbox; MAX_ENDPOINTS] = [Mailbox::new(); MAX_ENDPOINTS];

#[inline]
fn lock() {
    while LOCK
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }
}

#[inline]
fn unlock() {
    LOCK.store(false, Ordering::Release);
}

/// Send a message from `sender_pid` to `target_pid` mailbox. Returns false if PID invalid or full.
pub fn send(sender_pid: usize, target_pid: usize, kind: u16, data: &[u8]) -> bool {
    if sender_pid >= MAX_ENDPOINTS || target_pid >= MAX_ENDPOINTS {
        return false;
    }
    let msg = IpcMessage::from_bytes(sender_pid as u8, kind, data);
    lock();
    let ok = unsafe {
        let mb = &mut MAILBOXES[target_pid];
        let next = (mb.head + 1) % MAILBOX_DEPTH;
        if next != mb.tail {
            mb.slots[mb.head] = msg;
            mb.head = next;
            TOTAL_SENT.fetch_add(1, Ordering::Relaxed);
            true
        } else {
            false
        }
    };
    unlock();
    ok
}

/// Non-blocking receive from `pid` mailbox.
pub fn recv(pid: usize) -> Option<IpcMessage> {
    if pid >= MAX_ENDPOINTS {
        return None;
    }
    lock();
    let msg = unsafe {
        let mb = &mut MAILBOXES[pid];
        if mb.head != mb.tail {
            let m = mb.slots[mb.tail];
            mb.tail = (mb.tail + 1) % MAILBOX_DEPTH;
            Some(m)
        } else {
            None
        }
    };
    unlock();
    msg
}

pub fn total_sent() -> usize {
    TOTAL_SENT.load(Ordering::Relaxed)
}

/// Verify isolated PID 1 -> PID 2 delivery and invalid-PID rejection.
pub fn self_test() -> (bool, usize) {
    let invalid_blocked = !send(1, 99, 1, b"bad") && recv(99).is_none();
    let sent = send(1, 2, 0x0101, b"HELLO-FROM-APP1");
    let recv_ok = match recv(2) {
        Some(m) => {
            m.sender_pid == 1
                && m.kind == 0x0101
                && &m.payload[..m.len as usize] == b"HELLO-FROM-APP1"
        }
        None => false,
    };
    (invalid_blocked && sent && recv_ok, total_sent())
}
