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

/// Well-known Traksha OS microkernel IPC service endpoint IDs.
pub const EP_KERNEL: usize = 0;
pub const EP_WM: usize = 1;
pub const EP_VFS: usize = 2;
pub const EP_NET: usize = 3;
pub const EP_AUDIO: usize = 4;
pub const EP_SHELL: usize = 5;

/// Typed IPC message kinds for cross-subsystem signaling.
pub const MSG_PING: u16 = 0x0001;
pub const MSG_PONG: u16 = 0x0002;
pub const MSG_INPUT: u16 = 0x0010;
pub const MSG_REDRAW: u16 = 0x0020;
pub const MSG_FS_STAT: u16 = 0x0030;
pub const MSG_NET_STATE: u16 = 0x0040;

/// Zero-trust per-endpoint IPC send capability bitmask.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CapabilityMask(pub u8);

impl CapabilityMask {
    pub const ALL: Self = Self(0xFF);
    pub const NONE: Self = Self(0x00);

    pub const fn allow(ep: usize) -> Self {
        if ep < MAX_ENDPOINTS { Self(1u8 << ep) } else { Self(0) }
    }
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    pub const fn permits(self, target_ep: usize) -> bool {
        target_ep < MAX_ENDPOINTS && (self.0 & (1u8 << target_ep)) != 0
    }
}

/// Sends an IPC message only if `cap` explicitly grants access to `target_ep`.
pub fn send_checked(
    cap: CapabilityMask,
    sender_ep: usize,
    target_ep: usize,
    kind: u16,
    data: &[u8],
) -> bool {
    if !cap.permits(target_ep) {
        return false;
    }
    send(sender_ep, target_ep, kind, data)
}

/// Performs a synchronous PING -> PONG check against `target_ep` mailbox.
pub fn ping_service(sender_ep: usize, target_ep: usize, tag: &[u8]) -> bool {
    if !send(sender_ep, target_ep, MSG_PING, tag) {
        return false;
    }
    match recv(target_ep) {
        Some(msg) => {
            if msg.kind != MSG_PING || msg.sender_pid as usize != sender_ep {
                return false;
            }
            send(target_ep, sender_ep, MSG_PONG, tag) && recv(sender_ep).map(|m| m.kind == MSG_PONG).unwrap_or(false)
        }
        None => false,
    }
}

/// Self-test for capability enforcement, typed service endpoints & PING/PONG round-trip.
pub fn router_self_test() -> bool {
    // Drain any leftover messages on test endpoints first
    while recv(EP_KERNEL).is_some() {}
    while recv(EP_SHELL).is_some() {}
    let shell_cap = CapabilityMask::allow(EP_WM).union(CapabilityMask::allow(EP_VFS));
    let ok_deny = !send_checked(shell_cap, EP_SHELL, EP_AUDIO, MSG_PING, b"NO")
        && !send_checked(CapabilityMask::NONE, EP_SHELL, EP_WM, MSG_REDRAW, b"NO");
    let ok_allow = send_checked(shell_cap, EP_SHELL, EP_WM, MSG_REDRAW, b"UI")
        && recv(EP_WM).map(|m| m.kind == MSG_REDRAW).unwrap_or(false);
    let ok_ping = ping_service(EP_SHELL, EP_KERNEL, b"TSOS");
    let ok_all = CapabilityMask::ALL.permits(EP_NET)
        && !CapabilityMask::ALL.permits(MAX_ENDPOINTS);
    let _ = (MSG_INPUT, MSG_FS_STAT, MSG_NET_STATE);
    ok_deny && ok_allow && ok_ping && ok_all
}

/// Sends a TLV-encoded typed record (`[tag, len, payload..]`) over the existing IPC mailbox.
pub fn send_tlv(sender_pid: usize, target_pid: usize, kind: u16, tag: u8, payload: &[u8]) -> bool {
    let mut frame = [0u8; MSG_PAYLOAD_LEN];
    let Some(n) = tsos_identity::tlv_encode(&mut frame, tag, payload) else {
        return false;
    };
    send(sender_pid, target_pid, kind, &frame[..n])
}

/// Decodes a TLV payload stored inside an `IpcMessage`, returning `(tag, slice)`.
pub fn decode_msg_tlv(msg: &IpcMessage) -> Option<(u8, &[u8])> {
    let mlen = (msg.len as usize).min(MSG_PAYLOAD_LEN);
    let (tag, val, _rest) = tsos_identity::tlv_decode(&msg.payload[..mlen])?;
    Some((tag, val))
}

/// Self-test proving `ipc.rs` TLV helpers delegate to `tsos_identity::{tlv_encode,tlv_decode}`.
pub fn ipc_tlv_wired_self_test() -> bool {
    let mut frame = [0u8; MSG_PAYLOAD_LEN];
    let Some(n) = tsos_identity::tlv_encode(&mut frame, 0x42, b"TSOS-IPC") else {
        return false;
    };
    let msg = IpcMessage::from_bytes(1, 7, &frame[..n]);
    let ok_dec = decode_msg_tlv(&msg) == Some((0x42, &b"TSOS-IPC"[..]));
    let ok_bad = !send_tlv(0, 1, 7, 0x01, &[0xAA; MSG_PAYLOAD_LEN]);
    ok_dec && ok_bad
}


/// Capability-gated TLV IPC send enforcing `TSOS_CAP_IPC_SEND`, endpoint bounds,
/// and payload size limits before invoking the live `send_tlv` mailbox path.
pub fn send_ipc_with_cap(
    sender_pid: usize,
    target_ep: usize,
    held_caps: u64,
    kind: u16,
    tag: u8,
    payload: &[u8],
) -> Result<(), &'static str> {
    if !tsos_identity::cap_has_all(held_caps, tsos_identity::TSOS_CAP_IPC_SEND) {
        return Err("EPERM: missing TSOS_CAP_IPC_SEND");
    }
    if target_ep >= MAX_ENDPOINTS {
        return Err("EINVAL: invalid IPC endpoint");
    }
    if payload.len() > MSG_PAYLOAD_LEN.saturating_sub(2) {
        return Err("EMSGSIZE: TLV payload exceeds mailbox slot");
    }
    if send_tlv(sender_pid, target_ep, kind, tag, payload) {
        Ok(())
    } else {
        Err("EAGAIN: mailbox full")
    }
}

/// Live end-to-end self-test for capability-gated TLV IPC delivery & rejection paths.
pub fn ipc_cap_bridge_self_test() -> bool {
    let ep = EP_NET;
    while recv(ep).is_some() {}

    let deny_cap = send_ipc_with_cap(1, ep, 0, MSG_NET_STATE, 0x42, b"NO").is_err();
    let deny_ep = send_ipc_with_cap(1, MAX_ENDPOINTS, tsos_identity::TSOS_CAP_IPC_SEND, MSG_NET_STATE, 0x42, b"NO").is_err();
    let deny_len = send_ipc_with_cap(1, ep, tsos_identity::TSOS_CAP_IPC_SEND, MSG_NET_STATE, 0x42, &[0u8; MSG_PAYLOAD_LEN]).is_err();

    let ok_send = send_ipc_with_cap(
        2,
        ep,
        tsos_identity::TSOS_CAP_IPC_SEND,
        MSG_NET_STATE,
        0x55,
        b"OK",
    )
    .is_ok();

    let ok_recv = recv(ep)
        .and_then(|m| {
            let ok_hdr = m.sender_pid == 2 && m.kind == MSG_NET_STATE;
            decode_msg_tlv(&m).map(|(t, v)| ok_hdr && t == 0x55 && v == b"OK")
        })
        .unwrap_or(false);

    deny_cap && deny_ep && deny_len && ok_send && ok_recv
}


/// Performs a capability-gated TLV IPC send via `send_ipc_with_cap`, drains the target
/// mailbox, decodes the TLV payload via `decode_msg_tlv`, and verifies exact tag & bytes.
pub fn rpc_ping_pong_tlv(
    sender_ep: usize,
    target_ep: usize,
    held_caps: u64,
    tag: u8,
    payload: &[u8],
) -> Result<usize, &'static str> {
    send_ipc_with_cap(sender_ep, target_ep, held_caps, MSG_PING, tag, payload)?;
    let msg = recv(target_ep).ok_or("EAGAIN: mailbox empty after send")?;
    let (rx_tag, rx_payload) = decode_msg_tlv(&msg).ok_or("EBADMSG: invalid TLV frame")?;
    if rx_tag != tag || rx_payload != payload {
        return Err("EPROTO: TLV mismatch");
    }
    Ok(rx_payload.len())
}

pub fn ipc_tlv_roundtrip_self_test() -> bool {
    let caps = tsos_identity::TSOS_CAP_IPC_SEND;
    while recv(EP_SHELL).is_some() {}
    let ok = rpc_ping_pong_tlv(EP_KERNEL, EP_SHELL, caps, 0x42, b"TSOS14") == Ok(6);
    let denied = rpc_ping_pong_tlv(EP_KERNEL, EP_SHELL, 0, 0x42, b"NO").is_err();
    ok && denied
}


/// Returns `true` when `ep` addresses a valid built-in IPC endpoint (`0..=EP_SHELL`).
pub fn ipc_is_valid_endpoint(ep: usize) -> bool {
    ep <= EP_SHELL
}

pub fn ipc_ep_bounds_self_test() -> bool {
    ipc_is_valid_endpoint(EP_KERNEL)
        && ipc_is_valid_endpoint(EP_SHELL)
        && !ipc_is_valid_endpoint(EP_SHELL + 1)
        && !ipc_is_valid_endpoint(usize::MAX)
}


/// Returns `true` when an IPC message payload length fits within `max_len`.
pub fn ipc_is_payload_len_valid(len: usize, max_len: usize) -> bool {
    len <= max_len
}

pub fn ipc_payload_len_self_test() -> bool {
    ipc_is_payload_len_valid(0, 64)
        && ipc_is_payload_len_valid(64, 64)
        && !ipc_is_payload_len_valid(65, 64)
        && !ipc_is_payload_len_valid(usize::MAX, 64)
}


/// Returns `true` when an IPC message tag denotes a reply (`0x8000` flag set).
pub fn ipc_is_reply_msg_type(tag: u16) -> bool {
    (tag & 0x8000) != 0
}

pub fn ipc_reply_tag_self_test() -> bool {
    ipc_is_reply_msg_type(0x8001)
        && ipc_is_reply_msg_type(0x8000)
        && !ipc_is_reply_msg_type(0x0001)
        && !ipc_is_reply_msg_type(0x0000)
}


/// Returns `true` when `port` is a valid non-zero IPC endpoint port ID.
pub fn ipc_is_valid_port_id(port: u16) -> bool {
    port != 0
}

pub fn ipc_port_id_self_test() -> bool {
    ipc_is_valid_port_id(1)
        && ipc_is_valid_port_id(65535)
        && !ipc_is_valid_port_id(0)
}
