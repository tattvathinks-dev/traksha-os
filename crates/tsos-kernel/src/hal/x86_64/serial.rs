use core::arch::asm;
use core::fmt;

const COM1: u16 = 0x3F8;

#[inline]
unsafe fn outb(port: u16, val: u8) {
    asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack, preserves_flags));
}

#[inline]
unsafe fn inb(port: u16) -> u8 {
    let val: u8;
    asm!("in al, dx", out("al") val, in("dx") port, options(nomem, nostack, preserves_flags));
    val
}

use core::sync::atomic::{AtomicBool, Ordering};

static SERIAL_PRESENT: AtomicBool = AtomicBool::new(false);

pub struct SerialPort;

impl SerialPort {
    pub fn init() {
        unsafe {
            // Probe for a real 16550A UART using scratchpad register (COM1 + 7)
            // so laptops without COM1 never hang or flood 0xFF into the input loop.
            outb(COM1 + 7, 0xA5);
            let a = inb(COM1 + 7);
            outb(COM1 + 7, 0x5A);
            let b = inb(COM1 + 7);
            let lsr = inb(COM1 + 5);
            if a != 0xA5 || b != 0x5A || lsr == 0xFF {
                SERIAL_PRESENT.store(false, Ordering::Release);
                return;
            }
            outb(COM1 + 1, 0x00);
            outb(COM1 + 3, 0x80);
            outb(COM1 + 0, 0x03);
            outb(COM1 + 1, 0x00);
            outb(COM1 + 3, 0x03);
            outb(COM1 + 2, 0xC7);
            outb(COM1 + 4, 0x0B);
            SERIAL_PRESENT.store(true, Ordering::Release);
        }
    }

    pub fn write_byte(byte: u8) {
        if !SERIAL_PRESENT.load(Ordering::Acquire) {
            return;
        }
        unsafe {
            let mut spins = 0u32;
            while (inb(COM1 + 5) & 0x20) == 0 {
                spins += 1;
                if spins >= 4096 {
                    return;
                }
                core::hint::spin_loop();
            }
            outb(COM1, byte);
        }
    }

    pub fn try_read_byte() -> Option<u8> {
        if !SERIAL_PRESENT.load(Ordering::Acquire) {
            return None;
        }
        unsafe {
            let lsr = inb(COM1 + 5);
            if lsr == 0xFF {
                return None;
            }
            if (lsr & 0x01) != 0 {
                Some(inb(COM1))
            } else {
                None
            }
        }
    }
}

impl fmt::Write for SerialPort {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for byte in s.bytes() {
            if byte == b'\n' {
                Self::write_byte(b'\r');
            }
            Self::write_byte(byte);
        }
        Ok(())
    }
}

/// Standard PC 16550A UART base clock after internal /16 prescaler (Hz).
pub const UART_BASE_BAUD: u32 = 115_200;
pub const UART_LSR_DATA_READY: u8 = 0x01;
pub const UART_LSR_THR_EMPTY: u8 = 0x20;
pub const UART_LCR_8N1: u8 = 0x03;

/// Computes the 16-bit 16550A UART divisor latch `(DLL/DLM)` for a target baud rate.
pub fn uart_divisor_for_baud(baud: u32) -> Option<u16> {
    if baud == 0 || baud > UART_BASE_BAUD || UART_BASE_BAUD % baud != 0 {
        return None;
    }
    let div = UART_BASE_BAUD / baud;
    if div == 0 || div > (u16::MAX as u32) {
        return None;
    }
    Some(div as u16)
}

/// Returns `true` if `lsr` indicates the transmit holding register is ready (`THRE`).
pub fn lsr_tx_empty(lsr: u8) -> bool {
    (lsr & UART_LSR_THR_EMPTY) != 0
}

/// Returns `true` if `lsr` indicates at least one received byte is ready (`DR`).
pub fn lsr_rx_ready(lsr: u8) -> bool {
    (lsr & UART_LSR_DATA_READY) != 0
}

/// Self-test for 16550A UART baud-divisor math, LCR 8N1 constant & LSR flag helpers.
pub fn serial_abi_self_test() -> bool {
    let ok_div = uart_divisor_for_baud(115_200) == Some(1)
        && uart_divisor_for_baud(38_400) == Some(3)
        && uart_divisor_for_baud(9_600) == Some(12)
        && uart_divisor_for_baud(0).is_none()
        && uart_divisor_for_baud(115_201).is_none()
        && uart_divisor_for_baud(12_345).is_none(); // non-exact divisor

    let ok_flags = UART_LCR_8N1 == 0x03
        && lsr_tx_empty(0x60)
        && !lsr_tx_empty(0x01)
        && lsr_rx_ready(0x01)
        && !lsr_rx_ready(0x20);

    ok_div && ok_flags
}

/// Encodes `payload` as a `0x00`-terminated COBS frame for deterministic UART diagnostics.
pub fn encode_uart_cobs_frame(payload: &[u8], out: &mut [u8]) -> Option<usize> {
    if out.is_empty() {
        return None;
    }
    let cap = out.len() - 1;
    let n = tsos_identity::cobs_encode(payload, &mut out[..cap])?;
    out[n] = 0x00;
    Some(n + 1)
}

/// Decodes a `0x00`-terminated COBS diagnostic frame back into raw bytes.
pub fn decode_uart_cobs_frame(frame: &[u8], out: &mut [u8]) -> Option<usize> {
    let flen = frame.len();
    if flen < 2 || frame[flen - 1] != 0x00 {
        return None;
    }
    tsos_identity::cobs_decode(&frame[..flen - 1], out)
}

/// Self-test proving `serial.rs` UART COBS framing delegates to `tsos_identity`.
pub fn serial_cobs_wired_self_test() -> bool {
    let mut enc = [0u8; 32];
    let mut dec = [0u8; 32];
    let msg = b"TSOS\x00UART";
    let Some(en) = encode_uart_cobs_frame(msg, &mut enc) else { return false; };
    if enc[en - 1] != 0x00 || enc[..en - 1].iter().any(|&b| b == 0) {
        return false;
    }
    let Some(dn) = decode_uart_cobs_frame(&enc[..en], &mut dec) else { return false; };
    &dec[..dn] == msg && decode_uart_cobs_frame(&enc[..en - 1], &mut dec).is_none()
}


/// Bounded COM1 serial TX byte ring backed by `tsos_identity::RingCursor`
/// with strict overflow rejection and FIFO ordering.
pub struct SerialTxRing<const N: usize> {
    cursor: tsos_identity::RingCursor,
    bytes: [u8; N],
}

impl<const N: usize> SerialTxRing<N> {
    pub const fn new() -> Option<Self> {
        let cursor = match tsos_identity::RingCursor::new(N) {
            Some(c) => c,
            None => return None,
        };
        Some(Self { cursor, bytes: [0u8; N] })
    }

    pub fn push_byte(&mut self, b: u8) -> bool {
        let Some(idx) = self.cursor.push_slot() else {
            return false;
        };
        self.bytes[idx] = b;
        true
    }

    pub fn pop_byte(&mut self) -> Option<u8> {
        let idx = self.cursor.pop_slot()?;
        Some(self.bytes[idx])
    }

    pub fn len(&self) -> usize {
        self.cursor.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cursor.is_empty()
    }
}

pub fn serial_tx_ring_self_test() -> bool {
    if SerialTxRing::<3>::new().is_some() {
        return false;
    }
    let Some(mut ring) = SerialTxRing::<4>::new() else {
        return false;
    };
    if !ring.is_empty() || ring.len() != 0 {
        return false;
    }
    if !ring.push_byte(b'T') || !ring.push_byte(b'S') || !ring.push_byte(b'O') || !ring.push_byte(b'S') {
        return false;
    }
    if ring.push_byte(b'!') || ring.len() != 4 || ring.is_empty() {
        return false;
    }
    ring.pop_byte() == Some(b'T')
        && ring.pop_byte() == Some(b'S')
        && ring.pop_byte() == Some(b'O')
        && ring.pop_byte() == Some(b'S')
        && ring.pop_byte().is_none()
        && ring.is_empty()
}


const UART_BASE_CLOCK_HZ: u32 = 115_200;

/// Computes the 16550A UART divisor for `baud` (`1..=115_200`), rejecting overflow.
pub fn uart_baud_divisor(baud: u32) -> Option<u16> {
    if baud == 0 || baud > UART_BASE_CLOCK_HZ {
        return None;
    }
    let div = UART_BASE_CLOCK_HZ / baud;
    if div == 0 || div > 0xFFFF {
        return None;
    }
    Some(div as u16)
}

/// Computes the actual achieved UART baud rate for a non-zero `divisor`.
pub fn uart_actual_baud(divisor: u16) -> Option<u32> {
    if divisor == 0 {
        return None;
    }
    Some(UART_BASE_CLOCK_HZ / (divisor as u32))
}

pub fn serial_baud_math_self_test() -> bool {
    uart_baud_divisor(115_200) == Some(1)
        && uart_baud_divisor(38_400) == Some(3)
        && uart_actual_baud(3) == Some(38_400)
        && uart_baud_divisor(0).is_none()
        && uart_baud_divisor(230_400).is_none()
        && uart_actual_baud(0).is_none()
}


/// Returns `true` for standard PC 16550A COM1..COM4 base I/O ports.
pub fn uart_is_standard_com_port(port: u16) -> bool {
    matches!(port, 0x3F8 | 0x2F8 | 0x3E8 | 0x2E8)
}

pub fn serial_com_port_self_test() -> bool {
    uart_is_standard_com_port(0x3F8)
        && uart_is_standard_com_port(0x2F8)
        && uart_is_standard_com_port(0x3E8)
        && uart_is_standard_com_port(0x2E8)
        && !uart_is_standard_com_port(0x3F9)
        && !uart_is_standard_com_port(0)
}


/// Returns `true` for standard PC 16550A UART baud rates.
pub fn uart_is_standard_baud(baud: u32) -> bool {
    matches!(baud, 9600 | 19200 | 38400 | 57600 | 115200)
}

pub fn serial_baud_allow_self_test() -> bool {
    uart_is_standard_baud(115200)
        && uart_is_standard_baud(9600)
        && uart_is_standard_baud(57600)
        && !uart_is_standard_baud(0)
        && !uart_is_standard_baud(1234)
}


/// Returns `true` when 16550A Line Status Register bit 5 (`0x20`, THRE) is set.
pub fn uart_is_tx_holding_empty(lsr: u8) -> bool {
    (lsr & 0x20) != 0
}

pub fn serial_lsr_thre_self_test() -> bool {
    uart_is_tx_holding_empty(0x20)
        && uart_is_tx_holding_empty(0x60)
        && !uart_is_tx_holding_empty(0x00)
        && !uart_is_tx_holding_empty(0x01)
}
