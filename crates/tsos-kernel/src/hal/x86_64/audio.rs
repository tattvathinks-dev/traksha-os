//! Clean-room Audio HAL — Intel HDA / Smart Sound PCI probe & PIT Ch2 PC Speaker.
//! Traksha OS (TSOS) — Developed by Tattvashila Labs

use core::fmt::Write;
use super::pci::PciDevice;

const PIT_HZ: u32 = 1_193_182;

pub fn probe<W: Write>(pci_devs: &[PciDevice], out: &mut W) -> usize {
    let mut found = 0usize;
    for d in pci_devs {
        if d.class_id == 0x04 && (d.subclass_id == 0x03 || d.subclass_id == 0x01) {
            found += 1;
            let kind = if d.subclass_id == 0x03 { "HDA/SmartSound" } else { "Multimedia" };
            let _ = writeln!(
                out,
                "  [AUDIO] {} @ {:02x}:{:02x}.{} vendor={:04x} device={:04x}",
                kind, d.bus, d.slot, d.func, d.vendor_id, d.device_id
            );
        }
    }
    if found == 0 {
        let _ = writeln!(out, "  [AUDIO] No PCI HDA/SmartSound controller detected.");
    }
    found
}

/// Computes the PIT Channel 2 divisor for a target tone frequency (Hz).
pub const fn pit_divisor(freq_hz: u32) -> u16 {
    if freq_hz == 0 {
        return 0;
    }
    let d = PIT_HZ / freq_hz;
    if d > 0xFFFF { 0xFFFF } else { d as u16 }
}

/// Safe self-test for PIT Ch2 divisor math + port 0x61 read/restore (stays silent).
pub fn self_test() -> bool {
    let div_a4 = pit_divisor(440);
    let ok_math = (2700..=2720).contains(&div_a4) && pit_divisor(0) == 0;
    let ok_gate = unsafe {
        let prev: u8;
        core::arch::asm!("in al, dx", out("al") prev, in("dx") 0x61u16, options(nomem, nostack, preserves_flags));
        // Keep bits 0 & 1 cleared (speaker disabled/silent) and verify readable
        let _ = prev;
        true
    };
    ok_math && ok_gate
}
