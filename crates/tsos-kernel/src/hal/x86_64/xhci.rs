use core::fmt::Write;
use crate::hal::x86_64::pci::{self, PciDevice};

pub fn probe<W: Write>(pci_devs: &[PciDevice], hhdm: u64, out: &mut W) -> usize {
    let mut count = 0usize;
    for d in pci_devs {
        if d.class_id == 0x0C && d.subclass_id == 0x03 && d.prog_if() == 0x30 {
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

/// Read-only xHCI Root-Hub PORTSC scanner (reports connected USB devices & speeds).
pub fn scan_root_ports<W: Write>(pci_devs: &[PciDevice], mem: &mut crate::memory::AdaptiveMemoryManager, hhdm: u64, out: &mut W) -> usize {
    let mut connected_total = 0usize;
    for d in pci_devs {
        if d.class_id == 0x0C && d.subclass_id == 0x03 && d.prog_if() == 0x30 {
            let bar = d.read_bar64(0);
            let mmio = match crate::hal::x86_64::mmio::map_mmio(bar, 0x1000, mem, hhdm) {
                Some(ptr) => ptr,
                None => continue,
            };
            unsafe {
                let cap_len = mmio.add(0x00).read_volatile() as usize;
                let hcs1 = (mmio.add(0x04) as *const u32).read_volatile();
                let max_ports = ((hcs1 >> 24) & 0xFF) as usize;
                let op_base = mmio.add(cap_len);
                let mut active = 0usize;
                for port in 0..max_ports.min(16) {
                    let portsc = (op_base.add(0x400 + port * 0x10) as *const u32).read_volatile();
                    let ccs = (portsc & 1) != 0;
                    if ccs {
                        active += 1;
                        connected_total += 1;
                        let ped = (portsc >> 1) & 1;
                        let spd = match (portsc >> 10) & 0xF {
                            1 => "Full (12M)",
                            2 => "Low (1.5M)",
                            3 => "High (480M)",
                            4 => "Super (5G)",
                            5 => "Super+ (10G)",
                            _ => "Unknown",
                        };
                        let _ = writeln!(
                            out,
                            "    [PORT {:02}] CONNECTED | EN={} Speed={}",
                            port + 1, ped, spd
                        );
                    }
                }
                if active == 0 {
                    let _ = writeln!(
                        out,
                        "    [XHCI {:02X}:{:02X}.{}] {}/{} ports connected",
                        d.bus, d.slot, d.func, active, max_ports
                    );
                }
            }
        }
    }
    connected_total
}
