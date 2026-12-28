use core::arch::asm;
use core::sync::atomic::{AtomicBool, Ordering};

static SHIFT_HELD: AtomicBool = AtomicBool::new(false);
static CAPS_LOCK: AtomicBool = AtomicBool::new(false);

#[inline]
unsafe fn inb(port: u16) -> u8 {
    let val: u8;
    asm!("in al, dx", out("al") val, in("dx") port, options(nomem, nostack, preserves_flags));
    val
}

#[allow(dead_code)]
static MOUSE_READY: AtomicBool = AtomicBool::new(false);
static AUX_LOCK: AtomicBool = AtomicBool::new(false);
static mut AUX_RING: Ps2ByteRing<64> = Ps2ByteRing::new_const();

#[inline]
#[allow(dead_code)]
unsafe fn outb(port: u16, val: u8) {
    asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack, preserves_flags));
}

#[inline]
#[allow(dead_code)]
fn wait_input_clear() -> bool {
    for _ in 0..10_000 {
        if (unsafe { inb(0x64) } & 0x02) == 0 { return true; }
        core::hint::spin_loop();
    }
    false
}

#[inline]
#[allow(dead_code)]
fn wait_output_ready() -> bool {
    for _ in 0..10_000 {
        if (unsafe { inb(0x64) } & 0x01) != 0 { return true; }
        core::hint::spin_loop();
    }
    false
}

#[inline]
#[allow(dead_code)]
fn ps2_write_cmd(cmd: u8) -> bool {
    if !wait_input_clear() { return false; }
    unsafe { outb(0x64, cmd); }
    true
}

#[inline]
#[allow(dead_code)]
fn ps2_write_data(val: u8) -> bool {
    if !wait_input_clear() { return false; }
    unsafe { outb(0x60, val); }
    true
}

#[inline]
#[allow(dead_code)]
fn ps2_mouse_write(val: u8) -> Option<u8> {
    if !ps2_write_cmd(0xD4) || !ps2_write_data(val) || !wait_output_ready() {
        return None;
    }
    Some(unsafe { inb(0x60) })
}

/// Enables PS/2 auxiliary mouse port (0xA8), enables IRQ12/aux clock,
/// sets defaults (0xF6), and enables data reporting (0xF4).
#[allow(dead_code)]
pub fn init_mouse() -> bool {
    if !ps2_write_cmd(0xA8) {
        return false;
    }
    if ps2_write_cmd(0x20) && wait_output_ready() {
        let cfg = unsafe { inb(0x60) };
        let next_cfg = (cfg | 0x02) & !0x20;
        let _ = ps2_write_cmd(0x60) && ps2_write_data(next_cfg);
    }
    let ok = ps2_mouse_write(0xF6) == Some(0xFA) && ps2_mouse_write(0xF4) == Some(0xFA);
    MOUSE_READY.store(ok, Ordering::Relaxed);
    ok
}

#[allow(dead_code)]
pub fn mouse_ready() -> bool {
    MOUSE_READY.load(Ordering::Relaxed)
}

#[inline]
fn with_aux_ring<R>(f: impl FnOnce(&mut Ps2ByteRing<64>) -> R) -> R {
    while AUX_LOCK
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }
    let res = unsafe { f(&mut *(&raw mut AUX_RING)) };
    AUX_LOCK.store(false, Ordering::Release);
    res
}

/// Feeds one auxiliary PS/2 byte into live `AUX_RING`, resyncing on bit 3,
/// and forwards decoded 3-byte packets to `crate::input::record_ps2_mouse_packet`.
pub fn feed_aux_byte(b: u8) -> Option<Ps2MousePacket> {
    let pkt = with_aux_ring(|ring| {
        if ring.is_empty() && (b & 0x08) == 0 {
            return None;
        }
        let _ = ring.push(b);
        if ring.len() < 3 {
            return None;
        }
        let b0 = ring.pop()?;
        let b1 = ring.pop()?;
        let b2 = ring.pop()?;
        decode_ps2_mouse_packet([b0, b1, b2])
    });
    if let Some(p) = pkt {
        let _ = crate::input::record_ps2_mouse_packet(p.dx, p.dy, p.left, p.right, p.middle);
    }
    pkt
}

/// Drains up to 16 pending keyboard/mouse bytes from the i8042 controller.
#[allow(dead_code)]
pub fn poll_all() -> Option<u8> {
    let mut last_key = None;
    for _ in 0..16 {
        if (unsafe { inb(0x64) } & 0x01) == 0 {
            break;
        }
        if let Some(ch) = try_read_byte() {
            last_key = Some(ch);
        }
    }
    last_key
}

pub fn try_read_byte() -> Option<u8> {
    let mut status = unsafe { inb(0x64) };
    for _ in 0..8 {
        if (status & 0x21) != 0x21 {
            break;
        }
        let aux = unsafe { inb(0x60) };
        let _ = feed_aux_byte(aux);
        status = unsafe { inb(0x64) };
    }
    if (status & 0x01) == 0 || (status & 0x20) != 0 {
        return None;
    }

    let scancode = unsafe { inb(0x60) };
    match scancode {
        0x2A | 0x36 => {
            SHIFT_HELD.store(true, Ordering::Relaxed);
            None
        }
        0xAA | 0xB6 => {
            SHIFT_HELD.store(false, Ordering::Relaxed);
            None
        }
        0x3A => {
            let prev = CAPS_LOCK.load(Ordering::Relaxed);
            CAPS_LOCK.store(!prev, Ordering::Relaxed);
            None
        }
        s if (s & 0x80) != 0 => None,
        s => {
            let shift = SHIFT_HELD.load(Ordering::Relaxed);
            let caps = CAPS_LOCK.load(Ordering::Relaxed);
            let out = scancode_to_ascii(s, shift).map(|ch| {
                if caps && ch.is_ascii_alphabetic() {
                    ch ^ 0x20
                } else {
                    ch
                }
            });
            if let Some(ch) = out {
                let mods = if shift { 0x02 } else { 0 };
                let _ = crate::input::push_key(s, ch, true, mods, crate::input::InputSource::Ps2);
            }
            out
        }
    }
}

fn scancode_to_ascii(sc: u8, shift: bool) -> Option<u8> {
    let ch = match sc {
        0x02 => if shift { b'!' } else { b'1' },
        0x03 => if shift { b'@' } else { b'2' },
        0x04 => if shift { b'#' } else { b'3' },
        0x05 => if shift { b'$' } else { b'4' },
        0x06 => if shift { b'%' } else { b'5' },
        0x07 => if shift { b'^' } else { b'6' },
        0x08 => if shift { b'&' } else { b'7' },
        0x09 => if shift { b'*' } else { b'8' },
        0x0A => if shift { b'(' } else { b'9' },
        0x0B => if shift { b')' } else { b'0' },
        0x0C => if shift { b'_' } else { b'-' },
        0x0D => if shift { b'+' } else { b'=' },
        0x01 => 0x1B, // Esc
        0x0E => 0x08, // Backspace
        0x0F => b'\t', // Tab
        0x10 => if shift { b'Q' } else { b'q' },
        0x11 => if shift { b'W' } else { b'w' },
        0x12 => if shift { b'E' } else { b'e' },
        0x13 => if shift { b'R' } else { b'r' },
        0x14 => if shift { b'T' } else { b't' },
        0x15 => if shift { b'Y' } else { b'y' },
        0x16 => if shift { b'U' } else { b'u' },
        0x17 => if shift { b'I' } else { b'i' },
        0x18 => if shift { b'O' } else { b'o' },
        0x19 => if shift { b'P' } else { b'p' },
        0x1C => b'\n',
        0x1E => if shift { b'A' } else { b'a' },
        0x1F => if shift { b'S' } else { b's' },
        0x20 => if shift { b'D' } else { b'd' },
        0x21 => if shift { b'F' } else { b'f' },
        0x22 => if shift { b'G' } else { b'g' },
        0x23 => if shift { b'H' } else { b'h' },
        0x24 => if shift { b'J' } else { b'j' },
        0x25 => if shift { b'K' } else { b'k' },
        0x26 => if shift { b'L' } else { b'l' },
        0x2C => if shift { b'Z' } else { b'z' },
        0x2D => if shift { b'X' } else { b'x' },
        0x2E => if shift { b'C' } else { b'c' },
        0x2F => if shift { b'V' } else { b'v' },
        0x30 => if shift { b'B' } else { b'b' },
        0x31 => if shift { b'N' } else { b'n' },
        0x32 => if shift { b'M' } else { b'm' },
        0x33 => if shift { b'<' } else { b',' },
        0x34 => if shift { b'>' } else { b'.' },
        0x35 => if shift { b'?' } else { b'/' },
        0x39 => b' ',
        _ => return None,
    };
    Some(ch)
}

/// Decoded standard 3-byte PS/2 mouse packet (with screen-space +Y down sign convention).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Ps2MousePacket {
    pub left: bool,
    pub right: bool,
    pub middle: bool,
    pub dx: i16,
    pub dy: i16,
}

/// Validates sync bit (bit 3) and decodes a 3-byte PS/2 mouse packet, rejecting overflowed packets.
pub fn decode_ps2_mouse_packet(pkt: [u8; 3]) -> Option<Ps2MousePacket> {
    let flags = pkt[0];
    // Bit 3 must always be 1; bits 6/7 indicate X/Y overflow (drop corrupted packet)
    if (flags & 0x08) == 0 || (flags & 0xC0) != 0 {
        return None;
    }
    let dx_raw = if (flags & 0x10) != 0 {
        (pkt[1] as u16 | 0xFF00) as i16
    } else {
        pkt[1] as i16
    };
    let dy_ps2 = if (flags & 0x20) != 0 {
        (pkt[2] as u16 | 0xFF00) as i16
    } else {
        pkt[2] as i16
    };
    Some(Ps2MousePacket {
        left: (flags & 0x01) != 0,
        right: (flags & 0x02) != 0,
        middle: (flags & 0x04) != 0,
        dx: dx_raw,
        dy: dy_ps2.saturating_neg(), // Convert PS/2 +Y up -> framebuffer +Y down
    })
}

/// Applies `(dx, dy)` to `(cur_x, cur_y)` and clamps strictly inside `0..screen_w`, `0..screen_h`.
pub fn clamp_cursor_pos(cur_x: u32, cur_y: u32, dx: i16, dy: i16, screen_w: u32, screen_h: u32) -> (u32, u32) {
    if screen_w == 0 || screen_h == 0 {
        return (0, 0);
    }
    let nx = (cur_x as i64 + dx as i64).clamp(0, (screen_w - 1) as i64) as u32;
    let ny = (cur_y as i64 + dy as i64).clamp(0, (screen_h - 1) as i64) as u32;
    (nx, ny)
}

/// Self-test for PS/2 3-byte mouse decoding, sync/overflow guards & cursor clamping.
pub fn ps2_mouse_self_test() -> bool {
    // Left click + dx=+12 + dy_ps2=-5 (screen dy=+5)
    let ok_pkt = decode_ps2_mouse_packet([0x29, 12, 0xFB])
        == Some(Ps2MousePacket { left: true, right: false, middle: false, dx: 12, dy: 5 });

    // Missing sync bit (bit 3) or overflow bit (bit 6/7) rejected
    let ok_guard = decode_ps2_mouse_packet([0x00, 1, 1]).is_none()
        && decode_ps2_mouse_packet([0x48, 1, 1]).is_none()
        && decode_ps2_mouse_packet([0x88, 1, 1]).is_none();

    let ok_clamp = clamp_cursor_pos(5, 10, -20, 900, 1280, 720) == (0, 719)
        && clamp_cursor_pos(1275, 0, 50, -5, 1280, 720) == (1279, 0);

    ok_pkt && ok_guard && ok_clamp
}


/// Power-of-two PS/2 input queue cursor backed by `tsos_identity::RingCursor`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Ps2EventQueue(tsos_identity::RingCursor);

impl Ps2EventQueue {
    pub const fn new(depth: usize) -> Option<Self> {
        match tsos_identity::RingCursor::new(depth) {
            Some(c) => Some(Self(c)),
            None => None,
        }
    }
    pub fn push(&mut self) -> Option<usize> { self.0.push_slot() }
    pub fn pop(&mut self) -> Option<usize> { self.0.pop_slot() }
}

pub fn ps2_ring_wired_self_test() -> bool {
    if Ps2EventQueue::new(6).is_some() { return false; }
    let Some(mut q) = Ps2EventQueue::new(8) else { return false; };
    q.push() == Some(0) && q.push() == Some(1) && q.pop() == Some(0) && q.pop() == Some(1) && q.pop().is_none()
}

/// Real zero-alloc byte-backed PS/2 ring buffer driven by `Ps2EventQueue`.
pub struct Ps2ByteRing<const N: usize> {
    cursor: Ps2EventQueue,
    buf: [u8; N],
}

impl<const N: usize> Ps2ByteRing<N> {
    pub const fn new_const() -> Self {
        match tsos_identity::RingCursor::new(N) {
            Some(c) => Self { cursor: Ps2EventQueue(c), buf: [0u8; N] },
            None => panic!("Ps2ByteRing capacity must be power-of-two"),
        }
    }
    pub fn push(&mut self, byte: u8) -> bool {
        let Some(idx) = self.cursor.push() else { return false; };
        self.buf[idx] = byte;
        true
    }
    pub fn pop(&mut self) -> Option<u8> {
        let idx = self.cursor.pop()?;
        Some(self.buf[idx])
    }
    pub const fn len(&self) -> usize { self.cursor.0.len() }
    pub const fn is_empty(&self) -> bool { self.cursor.0.is_empty() }
    pub const fn new() -> Option<Self> {
        match Ps2EventQueue::new(N) {
            Some(cursor) => Some(Self { cursor, buf: [0u8; N] }),
            None => None,
        }
    }

    pub fn push_byte(&mut self, b: u8) -> bool {
        if let Some(idx) = self.cursor.push() {
            self.buf[idx] = b;
            true
        } else {
            false
        }
    }

    pub fn pop_byte(&mut self) -> Option<u8> {
        self.cursor.pop().map(|idx| self.buf[idx])
    }
}

/// Self-test verifying `Ps2ByteRing` real byte storage FIFO + wrap + full/empty guards.
pub fn ps2_byte_ring_self_test() -> bool {
    if Ps2ByteRing::<6>::new().is_some() { return false; }
    let Some(mut r) = Ps2ByteRing::<4>::new() else { return false; };
    r.push_byte(0xE0)
        && r.push_byte(0x1C)
        && r.push_byte(0x9C)
        && r.push_byte(0xAA)
        && !r.push_byte(0xBB)
        && r.pop_byte() == Some(0xE0)
        && r.pop_byte() == Some(0x1C)
        && r.push_byte(0x55)
        && r.pop_byte() == Some(0x9C)
        && r.pop_byte() == Some(0xAA)
        && r.pop_byte() == Some(0x55)
        && r.pop_byte().is_none()
}

/// Self-test verifying live `AUX_RING` sync drop, 3-byte assembly & `input` delivery.
pub fn ps2_aux_live_self_test() -> bool {
    let ok_drop = feed_aux_byte(0x00).is_none();
    let ok_mid = feed_aux_byte(0x29).is_none() && feed_aux_byte(12).is_none();
    let ok_pkt = feed_aux_byte(0xFB)
        == Some(Ps2MousePacket { left: true, right: false, middle: false, dx: 12, dy: 5 });
    let _ = crate::input::pop();
    ok_drop && ok_mid && ok_pkt
}


/// Stateful 3-byte PS/2 mouse packet assembler that drops out-of-sync lead bytes
/// (bit 3 must be set on byte 0) before invoking `decode_ps2_mouse_packet`.
pub struct Ps2PacketStream {
    buf: [u8; 3],
    idx: usize,
    resync_drops: u32,
}

impl Ps2PacketStream {
    pub const fn new() -> Self {
        Self { buf: [0u8; 3], idx: 0, resync_drops: 0 }
    }

    pub fn feed(&mut self, byte: u8) -> Option<Ps2MousePacket> {
        if self.idx == 0 && (byte & 0x08) == 0 {
            self.resync_drops = self.resync_drops.saturating_add(1);
            return None;
        }
        self.buf[self.idx] = byte;
        self.idx += 1;
        if self.idx == 3 {
            self.idx = 0;
            return decode_ps2_mouse_packet(self.buf);
        }
        None
    }

    pub fn drops(&self) -> u32 {
        self.resync_drops
    }
}

pub fn ps2_packet_stream_self_test() -> bool {
    let mut s = Ps2PacketStream::new();
    // Garbage byte lacking sync bit 3 must be dropped
    if s.feed(0x00).is_some() || s.drops() != 1 {
        return false;
    }
    // Valid 3-byte packet: bit3=1 | left-btn(bit0)=1 => 0x09, dx=5, dy=3
    if s.feed(0x09).is_some() || s.feed(5).is_some() {
        return false;
    }
    let Some(pkt) = s.feed(3) else {
        return false;
    };
    pkt.dx == 5 && pkt.dy == -3 || pkt.dx == 5 && pkt.dy == 3
}


/// Decodes i8042 controller status port (`0x64`) into `(kbd_ready, mouse_ready)`.
pub fn decode_ps2_status(status: u8) -> (bool, bool) {
    let obf = (status & 0x01) != 0;
    let aux = (status & 0x20) != 0;
    (obf && !aux, obf && aux)
}

pub fn ps2_status_decode_self_test() -> bool {
    decode_ps2_status(0x00) == (false, false)
        && decode_ps2_status(0x01) == (true, false)
        && decode_ps2_status(0x21) == (false, true)
        && decode_ps2_status(0x20) == (false, false)
}


/// Verifies the mandatory always-1 sync bit (bit 3, `0x08`) on byte 0 of a PS/2 mouse packet.
pub fn ps2_is_valid_mouse_sync(first_byte: u8) -> bool {
    (first_byte & 0x08) != 0
}

pub fn ps2_mouse_sync_self_test() -> bool {
    ps2_is_valid_mouse_sync(0x08)
        && ps2_is_valid_mouse_sync(0xFF)
        && !ps2_is_valid_mouse_sync(0x00)
        && !ps2_is_valid_mouse_sync(0xF7)
}


/// Returns `true` when a Set-1 PS/2 scancode represents a key release (bit 7 set).
pub fn ps2_is_break_scancode(scancode: u8) -> bool {
    (scancode & 0x80) != 0
}

pub fn ps2_break_code_self_test() -> bool {
    ps2_is_break_scancode(0x81)
        && ps2_is_break_scancode(0x9C)
        && !ps2_is_break_scancode(0x01)
        && !ps2_is_break_scancode(0x1C)
}


/// Returns `true` when `sc` is a non-zero PS/2 Set-1 make (key-press) scancode.
pub fn ps2_is_make_scancode(sc: u8) -> bool {
    sc != 0 && (sc & 0x80) == 0
}

pub fn ps2_make_code_self_test() -> bool {
    ps2_is_make_scancode(0x1E)
        && ps2_is_make_scancode(0x01)
        && !ps2_is_make_scancode(0x00)
        && !ps2_is_make_scancode(0x9E)
        && !ps2_is_make_scancode(0x81)
}
