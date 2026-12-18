//! Clean-room read-only discovery & MMIO probes for Intel Tiger Lake-LP & Realtek peripherals.

use core::fmt::Write;
use crate::hal::x86_64::pci::PciDevice;

// DesignWare / Intel LPSS I2C register offsets
const IC_CON: usize = 0x00;
const IC_ENABLE: usize = 0x6C;
const IC_STATUS: usize = 0x70;

pub fn probe_summary<W: Write>(pci_devs: &[PciDevice], hhdm: u64, out: &mut W) {
    let mut found = 0usize;
    for d in pci_devs {
        let (label, is_i2c) = match (d.vendor_id, d.device_id) {
            (0x8086, 0xA0E8) => ("LPSS I2C #0 (HID)", true),
            (0x8086, 0xA0E9) => ("LPSS I2C #1 (HID)", true),
            (0x8086, 0xA0F0) => ("Wi-Fi 6 AX201", false),
            (0x8086, 0xA0C8) => ("Smart Sound Audio", false),
            (0x10EC, 0x525A) => ("Realtek RTS525A SD", false),
            _ => continue,
        };
        let mut bar = d.read_bar64(0);
        let mut bar_label = "BAR0";
        if bar == 0 {
            let b1 = d.read_bar64(1);
            if b1 != 0 {
                bar = b1;
                bar_label = "BAR1";
            }
        }
        let irq_mode = d.irq_mode_label();
        if is_i2c && bar != 0 && bar < 0x1_0000_0000 {
            let mmio = (bar + hhdm) as *const u8;
            unsafe {
                let con = (mmio.add(IC_CON) as *const u32).read_volatile();
                let en = (mmio.add(IC_ENABLE) as *const u32).read_volatile() & 1;
                let st = (mmio.add(IC_STATUS) as *const u32).read_volatile();
                let _ = writeln!(
                    out,
                    "  [TGL  {:02X}:{:02X}.{}] {} | BAR0={:#x} EN={} CON={:#x} ST={:#x}",
                    d.bus, d.slot, d.func, label, bar, en, con, st
                );
            }
        } else {
            let _ = writeln!(
                out,
                "  [TGL  {:02X}:{:02X}.{}] {} | {}={:#x} IRQ={}",
                d.bus, d.slot, d.func, label, bar_label, bar, irq_mode
            );
        }
        found += 1;
    }
    if found == 0 {
        let _ = writeln!(out, "  [TGL]  No Intel Tiger Lake peripherals on virtual bus");
    }
}
