use core::fmt::Write;
use crate::hal::x86_64::pci::{self, PciDevice};

pub fn probe<W: Write>(pci_devs: &[PciDevice], hhdm: u64, out: &mut W) -> usize {
    let mut count = 0usize;
    for d in pci_devs {
        if d.class_id == 0x0C && d.subclass_id == 0x03 {
            count += 1;
            let bar0_lo = (d.read_bar(0) & !0xF) as u64;
            let bar0_hi = d.read_bar(1) as u64;
            let bar_phys = bar0_lo | (bar0_hi << 32);
            let _ = writeln!(
                out,
                "  [USB]     00:{:02x}.{} [{:04x}:{:04x}] USB xHCI | BAR0={:#x} IRQ={}",
                d.slot, d.func, d.vendor_id, d.device_id, bar_phys, d.irq_line()
            );
            if bar_phys == 0 { continue; }
            pci::enable_bus_master(d);
            let mmio = (bar_phys + hhdm) as *const u8;
            unsafe {
                let cap_len = mmio.add(0x00).read_volatile();
                let hci_ver = (mmio.add(0x02) as *const u16).read_volatile();
                let hcsparams1 = (mmio.add(0x04) as *const u32).read_volatile();
                let max_slots = hcsparams1 & 0xFF;
                let max_intrs = (hcsparams1 >> 8) & 0x7FF;
                let max_ports = (hcsparams1 >> 24) & 0xFF;
                let maj = (hci_ver >> 8) & 0xFF;
                let min = hci_ver & 0xFF;
                let _ = writeln!(
                    out,
                    "    [xHCI]  v{}.{:02x} | caplen={}B slots={} ports={} intrs={}",
                    maj, min, cap_len, max_slots, max_ports, max_intrs
                );
            }
        }
    }
    count
}
