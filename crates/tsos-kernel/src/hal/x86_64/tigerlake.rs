//! Clean-room read-only discovery probes for Intel Tiger Lake-LP & Realtek peripherals.

use core::fmt::Write;
use crate::hal::x86_64::pci::PciDevice;

pub fn probe_summary<W: Write>(pci_devs: &[PciDevice], out: &mut W) {
    let mut found = 0usize;
    for d in pci_devs {
        let label = match (d.vendor_id, d.device_id) {
            (0x8086, 0xA0E8) => "LPSS I2C #0 (HID)",
            (0x8086, 0xA0E9) => "LPSS I2C #1 (HID)",
            (0x8086, 0xA0F0) => "Wi-Fi 6 AX201",
            (0x8086, 0xA0C8) => "Smart Sound Audio",
            (0x10EC, 0x525A) => "Realtek RTS525A SD",
            _ => continue,
        };
        let lo = (d.read_bar(0) & !0xF) as u64;
        let hi = d.read_bar(1) as u64;
        let bar = lo | (hi << 32);
        let irq = d.irq_line();
        let _ = writeln!(
            out,
            "  [TGL  {:02X}:{:02X}.{}] {} | BAR0={:#x} IRQ={}",
            d.bus, d.slot, d.func, label, bar, irq
        );
        found += 1;
    }
    if found == 0 {
        let _ = writeln!(out, "  [TGL]  No Intel Tiger Lake peripherals on virtual bus");
    }
}
