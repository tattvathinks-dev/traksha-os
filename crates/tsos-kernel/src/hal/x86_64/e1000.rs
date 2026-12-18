use core::fmt::Write;
use crate::hal::x86_64::pci::{self, PciDevice};

const E1000_STATUS: usize = 0x0008;
const E1000_RAL0: usize = 0x5400;
const E1000_RAH0: usize = 0x5404;

pub fn probe<W: Write>(pci_devs: &[PciDevice], hhdm: u64, out: &mut W) -> usize {
    let mut count = 0usize;
    for d in pci_devs {
        let is_intel_nic = d.vendor_id == 0x8086
            && matches!(d.device_id, 0x100E | 0x100F | 0x10D3 | 0x153A | 0x153B | 0x15B7 | 0x15B8);
        if !is_intel_nic { continue; }
        count += 1;
        let bar_phys = (d.read_bar(0) & !0xF) as u64;
        let _ = writeln!(
            out,
            "  [e1000]   00:{:02x}.{} [{:04x}:{:04x}] Intel Gigabit NIC | BAR0={:#x} IRQ={}",
            d.slot, d.func, d.vendor_id, d.device_id, bar_phys, d.irq_line()
        );
        if bar_phys == 0 { continue; }
        pci::enable_bus_master(d);
        let mmio = (bar_phys + hhdm) as *const u8;
        unsafe {
            let status = (mmio.add(E1000_STATUS) as *const u32).read_volatile();
            let ral = (mmio.add(E1000_RAL0) as *const u32).read_volatile();
            let rah = (mmio.add(E1000_RAH0) as *const u32).read_volatile();
            let mac = [
                (ral & 0xFF) as u8,
                ((ral >> 8) & 0xFF) as u8,
                ((ral >> 16) & 0xFF) as u8,
                ((ral >> 24) & 0xFF) as u8,
                (rah & 0xFF) as u8,
                ((rah >> 8) & 0xFF) as u8,
            ];
            let link_up = (status & (1 << 1)) != 0;
            let speed = match (status >> 6) & 0x3 {
                0 => "10 Mbps",
                1 => "100 Mbps",
                _ => "1000 Mbps",
            };
            let _ = writeln!(
                out,
                "    [e1000] MAC={:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} Link={} Speed={}",
                mac[0], mac[1], mac[2], mac[3], mac[4], mac[5],
                if link_up { "UP" } else { "DOWN" }, speed
            );
        }
    }
    count
}
