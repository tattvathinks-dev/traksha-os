use core::fmt::Write;
use crate::fb::FbConsole;
use crate::hal::x86_64::pci::{self, PciDevice};

// NVMe Controller Register offsets (NVMe Base Spec 2.0)
const NVME_CAP: usize = 0x00;  // u64: Controller Capabilities
const NVME_VS: usize = 0x08;   // u32: Version
const NVME_CC: usize = 0x14;   // u32: Controller Configuration
const NVME_CSTS: usize = 0x1C; // u32: Controller Status

pub fn probe<W: Write>(
    pci_devs: &[PciDevice],
    hhdm: u64,
    out: &mut W,
    fb: &mut Option<&mut FbConsole>,
) -> usize {
    let mut count = 0usize;
    for d in pci_devs {
        if d.class_id == 0x01 && d.subclass_id == 0x08 {
            count += 1;
            // NVMe BAR0 is 64-bit memory-mapped (low in BAR0, high in BAR1)
            let bar0_lo = (d.read_bar(0) & !0xF) as u64;
            let bar0_hi = d.read_bar(1) as u64;
            let bar_phys = bar0_lo | (bar0_hi << 32);

            let _ = writeln!(
                out,
                "  [NVMe]    00:{:02x}.{} [{:04x}:{:04x}] NVMe SSD | BAR0={:#x} IRQ={}",
                d.slot, d.func, d.vendor_id, d.device_id, bar_phys, d.irq_line()
            );
            if bar_phys == 0 {
                continue;
            }
            pci::enable_bus_master(d);
            let mmio = (bar_phys + hhdm) as *const u8;
            unsafe {
                let cap = (mmio.add(NVME_CAP) as *const u64).read_volatile();
                let vs = (mmio.add(NVME_VS) as *const u32).read_volatile();
                let cc = (mmio.add(NVME_CC) as *const u32).read_volatile();
                let csts = (mmio.add(NVME_CSTS) as *const u32).read_volatile();

                let maj = (vs >> 16) & 0xFFFF;
                let min = (vs >> 8) & 0xFF;
                let ter = vs & 0xFF;
                let mqes = (cap & 0xFFFF) + 1;
                let dstrd = 4u32 << ((cap >> 32) & 0xF);
                let mpsmin = 12 + ((cap >> 48) & 0xF);
                let enabled = (cc & 1) != 0;
                let ready = (csts & 1) != 0;

                let _ = writeln!(
                    out,
                    "    [NVMe]  v{}.{}.{} | MQES={} DSTRD={}B MPSMIN={}B EN={} RDY={}",
                    maj, min, ter, mqes, dstrd, 1u64 << mpsmin, enabled as u8, ready as u8
                );
                if let Some(ref mut f) = fb {
                    let _ = writeln!(f, "NVME V{}.{}.{} @ {:#X} (MQES={})", maj, min, ter, bar_phys, mqes);
                }
            }
        }
    }
    count
}
