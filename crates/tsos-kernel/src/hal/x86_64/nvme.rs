use core::fmt::Write;
use crate::fb::FbConsole;
use crate::hal::x86_64::mmio;
use crate::hal::x86_64::pci::{self, PciDevice};
use crate::memory::AdaptiveMemoryManager;

// NVMe Controller Register offsets (NVMe Base Spec 2.0)
const NVME_CAP: usize = 0x00;  // u64: Controller Capabilities
const NVME_VS: usize = 0x08;   // u32: Version
const NVME_CC: usize = 0x14;   // u32: Controller Configuration
const NVME_CSTS: usize = 0x1C; // u32: Controller Status
const NVME_AQA: usize = 0x24;  // u32: Admin Queue Attributes
const NVME_ASQ: usize = 0x28;  // u64: Admin Submission Queue Base
const NVME_ACQ: usize = 0x30;  // u64: Admin Completion Queue Base
const NVME_SQ0TDBL: usize = 0x1000;

fn fmt_trimmed_ascii(bytes: &[u8]) -> &str {
    let mut start = 0;
    while start < bytes.len() && (bytes[start] == b' ' || bytes[start] == 0) {
        start += 1;
    }
    let mut end = bytes.len();
    while end > start && (bytes[end - 1] == b' ' || bytes[end - 1] == 0) {
        end -= 1;
    }
    core::str::from_utf8(&bytes[start..end]).unwrap_or("?")
}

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
            let bar_phys = d.read_bar64(0);
            let _ = writeln!(
                out,
                "  [NVMe]    {:02x}:{:02x}.{} [{:04x}:{:04x}] NVMe SSD | BAR0={:#x} IRQ={}",
                d.bus, d.slot, d.func, d.vendor_id, d.device_id, bar_phys, d.irq_mode_label()
            );
            if bar_phys == 0 || bar_phys >= 0x1_0000_0000 {
                continue;
            }
            pci::enable_bus_master(d);
            let mmio_ptr = (bar_phys + hhdm) as *const u8;
            unsafe {
                let cap = (mmio_ptr.add(NVME_CAP) as *const u64).read_volatile();
                let vs = (mmio_ptr.add(NVME_VS) as *const u32).read_volatile();
                let cc = (mmio_ptr.add(NVME_CC) as *const u32).read_volatile();
                let csts = (mmio_ptr.add(NVME_CSTS) as *const u32).read_volatile();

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

/// Safe, read-only NVMe Admin Queue IDENTIFY CONTROLLER (opcode 0x06, CNS=0x01).
pub fn identify_first<W: Write>(
    pci_devs: &[PciDevice],
    mem: &mut AdaptiveMemoryManager,
    hhdm: u64,
    out: &mut W,
) -> bool {
    let Some(d) = pci_devs.iter().find(|d| d.class_id == 0x01 && d.subclass_id == 0x08) else {
        return false;
    };
    let bar_phys = d.read_bar64(0);
    let Some(base_ro) = mmio::map_mmio(bar_phys, 0x2000, mem, hhdm) else {
        return false;
    };
    let base = base_ro as *mut u8;
    pci::enable_bus_master(d);

    let (Some(asq_phys), Some(acq_phys), Some(id_phys)) =
        (mem.alloc_frame(), mem.alloc_frame(), mem.alloc_frame())
    else {
        let _ = writeln!(out, "  [NVME ID] Out of DMA frames");
        return false;
    };

    unsafe {
        let asq = (asq_phys + hhdm) as *mut u32;
        let acq = (acq_phys + hhdm) as *mut u32;
        let id_buf = (id_phys + hhdm) as *mut u8;
        core::ptr::write_bytes(asq as *mut u8, 0, 4096);
        core::ptr::write_bytes(acq as *mut u8, 0, 4096);
        core::ptr::write_bytes(id_buf, 0, 4096);

        let cap = (base.add(NVME_CAP) as *const u64).read_volatile();
        let dstrd = 4usize << ((cap >> 32) & 0xF);

        // 1. Cleanly disable controller before setting Admin Queues
        (base.add(NVME_CC) as *mut u32).write_volatile(0);
        let mut t = 0u32;
        while ((base.add(NVME_CSTS) as *const u32).read_volatile() & 1) != 0 && t < 5_000_000 {
            core::hint::spin_loop();
            t += 1;
        }
        if ((base.add(NVME_CSTS) as *const u32).read_volatile() & 1) != 0 {
            let _ = writeln!(out, "  [NVME ID] Timeout waiting for RDY=0");
            return false;
        }

        // 2. Program Admin Submission & Completion Queue bases (64 SQE, 16 CQE)
        (base.add(NVME_AQA) as *mut u32).write_volatile((15u32 << 16) | 63u32);
        (base.add(NVME_ASQ) as *mut u64).write_volatile(asq_phys);
        (base.add(NVME_ACQ) as *mut u64).write_volatile(acq_phys);

        // 3. Enable controller: IOCQES=4 (16B), IOSQES=6 (64B), MPS=0 (4 KiB), CSS=0, EN=1
        (base.add(NVME_CC) as *mut u32).write_volatile((4u32 << 20) | (6u32 << 16) | 1);
        let mut t2 = 0u32;
        while t2 < 5_000_000 {
            let csts = (base.add(NVME_CSTS) as *const u32).read_volatile();
            if (csts & 2) != 0 {
                let _ = writeln!(out, "  [NVME ID] Controller fatal status (CFS=1)");
                return false;
            }
            if (csts & 1) != 0 {
                break;
            }
            core::hint::spin_loop();
            t2 += 1;
        }
        if ((base.add(NVME_CSTS) as *const u32).read_volatile() & 1) == 0 {
            let _ = writeln!(out, "  [NVME ID] Timeout waiting for RDY=1");
            return false;
        }

        // 4. Submit Admin IDENTIFY CONTROLLER command (opcode=0x06, CID=1, CNS=0x01)
        asq.add(0).write_volatile(0x06 | (1u32 << 16));
        asq.add(6).write_volatile(id_phys as u32);
        asq.add(7).write_volatile((id_phys >> 32) as u32);
        asq.add(10).write_volatile(0x01);

        // Ring Admin Submission Queue Tail Doorbell -> 1
        (base.add(NVME_SQ0TDBL) as *mut u32).write_volatile(1);

        // 5. Wait for Completion Queue Entry 0 (Phase Tag bit 16 == 1)
        let mut t3 = 0u32;
        let mut dw3 = 0u32;
        while t3 < 5_000_000 {
            dw3 = acq.add(3).read_volatile();
            if ((dw3 >> 16) & 1) == 1 {
                break;
            }
            core::hint::spin_loop();
            t3 += 1;
        }
        if ((dw3 >> 16) & 1) != 1 {
            let _ = writeln!(out, "  [NVME ID] Completion timeout");
            return false;
        }
        // Acknowledge completion doorbell
        (base.add(NVME_SQ0TDBL + dstrd) as *mut u32).write_volatile(1);

        let status = (dw3 >> 17) & 0x7FFF;
        if status != 0 {
            let _ = writeln!(out, "  [NVME ID] Failed status={:#x}", status);
            return false;
        }
        let raw = core::slice::from_raw_parts(id_buf, 520);
        let serial = fmt_trimmed_ascii(&raw[4..24]);
        let model = fmt_trimmed_ascii(&raw[24..64]);
        let fw = fmt_trimmed_ascii(&raw[64..72]);
        let nn = u32::from_le_bytes([raw[516], raw[517], raw[518], raw[519]]);
        let _ = writeln!(out, "  [NVME ID] MODEL={}  SN={}  FW={}  NS={}", model, serial, fw, nn);
        true
    }
}
