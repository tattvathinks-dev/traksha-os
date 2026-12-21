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

        // 6. READ-ONLY: Allocate I/O CQ (QID=1), I/O SQ (QID=1), and sector buffer
        if nn >= 1 {
            if let (Some(iocq_phys), Some(iosq_phys), Some(data_phys)) = (
                mem.alloc_frame(),
                mem.alloc_frame(),
                mem.alloc_frame(),
            ) {
                let iocq_ptr = (iocq_phys + hhdm) as *mut u8;
                let iosq_ptr = (iosq_phys + hhdm) as *mut u8;
                let data_ptr = (data_phys + hhdm) as *mut u8;
                core::ptr::write_bytes(iocq_ptr, 0, 4096);
                core::ptr::write_bytes(iosq_ptr, 0, 4096);
                core::ptr::write_bytes(data_ptr, 0, 4096);

                let iocq = iocq_ptr as *mut u32;
                let iosq = iosq_ptr as *mut u32;

                // 6a. IDENTIFY NAMESPACE 1 (opcode=0x06, NSID=1, CNS=0x00, CID=2)
                let a1 = asq.add(16);
                a1.add(0).write_volatile(0x06 | (2u32 << 16));
                a1.add(1).write_volatile(1);
                a1.add(6).write_volatile(id_phys as u32);
                a1.add(7).write_volatile((id_phys >> 32) as u32);
                a1.add(10).write_volatile(0x00);
                (base.add(NVME_SQ0TDBL) as *mut u32).write_volatile(2);
                let mut w = 0u32;
                let mut d1 = 0u32;
                while w < 5_000_000 {
                    d1 = acq.add(4 + 3).read_volatile();
                    if ((d1 >> 16) & 1) == 1 { break; }
                    core::hint::spin_loop();
                    w += 1;
                }
                if ((d1 >> 16) & 1) == 1 {
                    (base.add(NVME_SQ0TDBL + dstrd) as *mut u32).write_volatile(2);
                    if ((d1 >> 17) & 0x7FFF) == 0 {
                        let ns_raw = core::slice::from_raw_parts(id_buf, 16);
                        let nsze = u64::from_le_bytes([
                            ns_raw[0], ns_raw[1], ns_raw[2], ns_raw[3],
                            ns_raw[4], ns_raw[5], ns_raw[6], ns_raw[7],
                        ]);
                        let mib = (nsze * 512) / (1024 * 1024);
                        let _ = writeln!(out, "  [NVME NS1] PASS | SECTORS={} SIZE={} MiB", nsze, mib);
                    }
                }

                // 6b. CREATE I/O COMPLETION QUEUE (QID=1, opcode=0x05, 16 entries, PC=1)
                let a2 = asq.add(32);
                a2.add(0).write_volatile(0x05 | (3u32 << 16));
                a2.add(6).write_volatile(iocq_phys as u32);
                a2.add(7).write_volatile((iocq_phys >> 32) as u32);
                a2.add(10).write_volatile((15u32 << 16) | 1);
                a2.add(11).write_volatile(1);
                (base.add(NVME_SQ0TDBL) as *mut u32).write_volatile(3);
                let mut w2 = 0u32;
                let mut d2 = 0u32;
                while w2 < 5_000_000 {
                    d2 = acq.add(8 + 3).read_volatile();
                    if ((d2 >> 16) & 1) == 1 { break; }
                    core::hint::spin_loop();
                    w2 += 1;
                }
                let cq_ok = ((d2 >> 16) & 1) == 1 && ((d2 >> 17) & 0x7FFF) == 0;
                if ((d2 >> 16) & 1) == 1 {
                    (base.add(NVME_SQ0TDBL + dstrd) as *mut u32).write_volatile(3);
                }
                let _ = writeln!(out, "  [NVME IOCQ] {} | QID=1 DEPTH=16", if cq_ok { "PASS" } else { "FAIL" });

                // 6c. CREATE I/O SUBMISSION QUEUE (QID=1, opcode=0x01, CQID=1, PC=1)
                let mut sq_ok = false;
                if cq_ok {
                    let a3 = asq.add(48);
                    a3.add(0).write_volatile(0x01 | (4u32 << 16));
                    a3.add(6).write_volatile(iosq_phys as u32);
                    a3.add(7).write_volatile((iosq_phys >> 32) as u32);
                    a3.add(10).write_volatile((15u32 << 16) | 1);
                    a3.add(11).write_volatile((1u32 << 16) | 1);
                    (base.add(NVME_SQ0TDBL) as *mut u32).write_volatile(4);
                    let mut w3 = 0u32;
                    let mut d3 = 0u32;
                    while w3 < 5_000_000 {
                        d3 = acq.add(12 + 3).read_volatile();
                        if ((d3 >> 16) & 1) == 1 { break; }
                        core::hint::spin_loop();
                        w3 += 1;
                    }
                    sq_ok = ((d3 >> 16) & 1) == 1 && ((d3 >> 17) & 0x7FFF) == 0;
                    if ((d3 >> 16) & 1) == 1 {
                        (base.add(NVME_SQ0TDBL + dstrd) as *mut u32).write_volatile(4);
                    }
                    let _ = writeln!(out, "  [NVME IOSQ] {} | QID=1 CQID=1 DEPTH=16", if sq_ok { "PASS" } else { "FAIL" });
                }

                // 6d. READ-ONLY NVM READ (opcode=0x02, LBA=0, 1 sector / 512B)
                if sq_ok {
                    iosq.add(0).write_volatile(0x02 | (5u32 << 16));
                    iosq.add(1).write_volatile(1); // NSID=1
                    iosq.add(6).write_volatile(data_phys as u32);
                    iosq.add(7).write_volatile((data_phys >> 32) as u32);
                    iosq.add(10).write_volatile(0); // SLBA low = 0
                    iosq.add(11).write_volatile(0); // SLBA high = 0
                    iosq.add(12).write_volatile(0); // NLB = 0 (1 block)
                    // Ring I/O SQ1 Tail Doorbell = base + 0x1000 + 2*dstrd
                    (base.add(NVME_SQ0TDBL + 2 * dstrd) as *mut u32).write_volatile(1);
                    let mut w4 = 0u32;
                    let mut d4 = 0u32;
                    while w4 < 5_000_000 {
                        d4 = iocq.add(3).read_volatile();
                        if ((d4 >> 16) & 1) == 1 { break; }
                        core::hint::spin_loop();
                        w4 += 1;
                    }
                    let rd_ok = ((d4 >> 16) & 1) == 1 && ((d4 >> 17) & 0x7FFF) == 0;
                    if ((d4 >> 16) & 1) == 1 {
                        // Ring I/O CQ1 Head Doorbell = base + 0x1000 + 3*dstrd
                        (base.add(NVME_SQ0TDBL + 3 * dstrd) as *mut u32).write_volatile(1);
                    }
                    if rd_ok {
                        let b = core::slice::from_raw_parts(data_ptr, 8);
                        let _ = writeln!(
                            out,
                            "  [NVME IO] READ LBA=0 PASS | HEX={:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X}",
                            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]
                        );
                        let lba0 = core::slice::from_raw_parts(data_ptr, 512);
                        let kind = crate::gpt::inspect_lba0(lba0);
                        let kind_s = match kind {
                            crate::gpt::TableKind::ProtectiveGpt => "PROTECTIVE-MBR (GPT)",
                            crate::gpt::TableKind::LegacyMbr => "LEGACY-MBR",
                            crate::gpt::TableKind::None => "RAW/NO-MBR",
                        };
                        let _ = writeln!(out, "  [NVME MBR] {}", kind_s);

                        // Read LBA 1 (GPT header, read-only opcode=0x02)
                        let s1 = iosq.add(16);
                        s1.add(0).write_volatile(0x02 | (6u32 << 16));
                        s1.add(1).write_volatile(1);
                        s1.add(6).write_volatile((data_phys + 512) as u32);
                        s1.add(7).write_volatile(((data_phys + 512) >> 32) as u32);
                        s1.add(10).write_volatile(1); // SLBA=1
                        s1.add(11).write_volatile(0);
                        s1.add(12).write_volatile(0);
                        (base.add(NVME_SQ0TDBL + 2 * dstrd) as *mut u32).write_volatile(2);
                        let mut w5 = 0u32;
                        let mut d5 = 0u32;
                        while w5 < 5_000_000 {
                            d5 = iocq.add(4 + 3).read_volatile();
                            if ((d5 >> 16) & 1) == 1 { break; }
                            core::hint::spin_loop();
                            w5 += 1;
                        }
                        if ((d5 >> 16) & 1) == 1 {
                            (base.add(NVME_SQ0TDBL + 3 * dstrd) as *mut u32).write_volatile(2);
                            if ((d5 >> 17) & 0x7FFF) == 0 {
                                let lba1 = core::slice::from_raw_parts(data_ptr.add(512), 512);
                                if let Some(gh) = crate::gpt::parse_gpt_header(lba1) {
                                    let _ = writeln!(
                                        out,
                                        "  [NVME GPT] PASS | REV={:#x} ENTRIES={} ENTRY_SZ={}B USABLE={}..{}",
                                        gh.revision, gh.num_entries, gh.entry_size, gh.first_usable_lba, gh.last_usable_lba
                                    );
                                    // Read LBA 2 (first 4 partition entries, 4 * 128B = 512B)
                                    let s2 = iosq.add(32);
                                    s2.add(0).write_volatile(0x02 | (7u32 << 16));
                                    s2.add(1).write_volatile(1);
                                    s2.add(6).write_volatile((data_phys + 1024) as u32);
                                    s2.add(7).write_volatile(((data_phys + 1024) >> 32) as u32);
                                    s2.add(10).write_volatile(gh.entries_lba as u32);
                                    s2.add(11).write_volatile((gh.entries_lba >> 32) as u32);
                                    s2.add(12).write_volatile(0);
                                    (base.add(NVME_SQ0TDBL + 2 * dstrd) as *mut u32).write_volatile(3);
                                    let mut w6 = 0u32;
                                    let mut d6 = 0u32;
                                    while w6 < 5_000_000 {
                                        d6 = iocq.add(8 + 3).read_volatile();
                                        if ((d6 >> 16) & 1) == 1 { break; }
                                        core::hint::spin_loop();
                                        w6 += 1;
                                    }
                                    if ((d6 >> 16) & 1) == 1 {
                                        (base.add(NVME_SQ0TDBL + 3 * dstrd) as *mut u32).write_volatile(3);
                                        if ((d6 >> 17) & 0x7FFF) == 0 {
                                            let lba2 = core::slice::from_raw_parts(data_ptr.add(1024), 512);
                                            let mut found = 0usize;
                                            for idx in 0..4 {
                                                if let Some(ent) = crate::gpt::parse_gpt_entry(&lba2[idx * 128..(idx + 1) * 128]) {
                                                    let name = core::str::from_utf8(&ent.name_ascii[..ent.name_len]).unwrap_or("?");
                                                    let kib = ((ent.last_lba.saturating_sub(ent.first_lba) + 1) * 512) / 1024;
                                                    let role = if ent.is_efi_sys { "EFI-SYS" } else { "DATA" };
                                                    let _ = writeln!(
                                                        out,
                                                        "  [NVME PART {}] {} | NAME='{}' LBA={}..{} SIZE={} KiB",
                                                        idx + 1, role, name, ent.first_lba, ent.last_lba, kib
                                                    );
                                                    found += 1;
                                                }
                                            }
                                            let _ = writeln!(out, "  [NVME PARTS] {} active partition(s) in LBA 2", found);
                                        }
                                    }
                                } else {
                                    let _ = writeln!(out, "  [NVME GPT] No EFI PART header at LBA 1");
                                }
                            }
                        }
                    } else {
                        let _ = writeln!(out, "  [NVME IO] READ LBA=0 FAIL | ST={:#x}", (d4 >> 17) & 0x7FFF);
                    }
                }
            }
        }
        true
    }
}

/// Strictly READ-ONLY NVMe opcodes allowed by Traksha OS host-safety guard.
pub const NVME_NVM_OP_READ: u8 = 0x02;
pub const NVME_ADMIN_OP_IDENTIFY: u8 = 0x06;

/// Standard 64-byte NVMe Submission Queue Entry (NVMe Base Spec 1.4).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct NvmeSqEntry {
    pub cdw0: u32,
    pub nsid: u32,
    pub cdw2: u32,
    pub cdw3: u32,
    pub mptr: u64,
    pub prp1: u64,
    pub prp2: u64,
    pub cdw10: u32,
    pub cdw11: u32,
    pub cdw12: u32,
    pub cdw13: u32,
    pub cdw14: u32,
    pub cdw15: u32,
}

impl NvmeSqEntry {
    /// Builds a strictly READ-ONLY NVM Read (0x02) command descriptor.
    pub const fn new_read_cmd(cid: u16, nsid: u32, lba: u64, blocks_minus_1: u16, prp1: u64) -> Self {
        Self {
            cdw0: (NVME_NVM_OP_READ as u32) | ((cid as u32) << 16),
            nsid,
            cdw2: 0,
            cdw3: 0,
            mptr: 0,
            prp1,
            prp2: 0,
            cdw10: (lba & 0xFFFF_FFFF) as u32,
            cdw11: (lba >> 32) as u32,
            cdw12: blocks_minus_1 as u32,
            cdw13: 0,
            cdw14: 0,
            cdw15: 0,
        }
    }

    pub const fn opcode(&self) -> u8 {
        (self.cdw0 & 0xFF) as u8
    }

    /// Host-safety guard: permits ONLY READ (0x02) and IDENTIFY (0x06).
    pub const fn is_read_only_safe(&self) -> bool {
        let op = self.opcode();
        op == NVME_NVM_OP_READ || op == NVME_ADMIN_OP_IDENTIFY
    }
}

/// Standard 16-byte NVMe Completion Queue Entry (NVMe Base Spec 1.4).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct NvmeCqEntry {
    pub dw0: u32,
    pub dw1: u32,
    pub sq_head_id: u32,
    pub cid_status: u32,
}

impl NvmeCqEntry {
    pub const fn cid(&self) -> u16 {
        (self.cid_status & 0xFFFF) as u16
    }

    pub const fn phase(&self) -> bool {
        ((self.cid_status >> 16) & 1) != 0
    }

    pub const fn status_code(&self) -> u8 {
        ((self.cid_status >> 17) & 0xFF) as u8
    }
}

/// Self-test for strictly read-only NVMe 64B SQE / 16B CQE ABI & opcode guard.
pub fn ro_queue_abi_self_test() -> bool {
    let ok_sizes = core::mem::size_of::<NvmeSqEntry>() == 64
        && core::mem::size_of::<NvmeCqEntry>() == 16;

    let lba: u64 = 0x0000_0002_0000_0080;
    let sq = NvmeSqEntry::new_read_cmd(0x1234, 1, lba, 7, 0x0010_0000);
    let ok_read = sq.opcode() == NVME_NVM_OP_READ
        && sq.is_read_only_safe()
        && sq.cdw10 == 0x0000_0080
        && sq.cdw11 == 0x0000_0002
        && sq.cdw12 == 7;

    let mut blocked = sq;
    blocked.cdw0 = 0x99 | ((0x1234u32) << 16);
    let ok_guard = !blocked.is_read_only_safe();

    let cq = NvmeCqEntry {
        dw0: 0,
        dw1: 0,
        sq_head_id: 1,
        cid_status: 0x1234 | (1 << 16), // phase=1, status_code=0 (Success)
    };
    let ok_cq = cq.cid() == 0x1234 && cq.phase() && cq.status_code() == 0;

    ok_sizes && ok_read && ok_guard && ok_cq
}


/// Constructs a validated, strictly read-only NVMe NVM READ (`0x02`) Submission Queue
/// command, enforcing `STORAGE_READ_ONLY_ENFORCED`, non-zero `nsid`, 4 KiB-aligned
/// non-zero `prp1`, and bounded transfer count (`blocks_minus_1 < 64`).
pub fn nvme_build_ro_read(
    cid: u16,
    nsid: u32,
    lba: u64,
    blocks_minus_1: u16,
    prp1: u64,
) -> Option<NvmeSqEntry> {
    if !crate::hal::STORAGE_READ_ONLY_ENFORCED {
        return None;
    }
    if nsid == 0 || prp1 == 0 || (prp1 & 0xFFF) != 0 || blocks_minus_1 >= 64 {
        return None;
    }
    let cmd = NvmeSqEntry::new_read_cmd(cid, nsid, lba, blocks_minus_1, prp1);
    if cmd.opcode() != NVME_NVM_OP_READ || !cmd.is_read_only_safe() {
        return None;
    }
    Some(cmd)
}

pub fn nvme_ro_gate_self_test() -> bool {
    let Some(cmd) = nvme_build_ro_read(7, 1, 2048, 7, 0x0020_0000) else {
        return false;
    };
    let bad_nsid = nvme_build_ro_read(7, 0, 2048, 0, 0x0020_0000).is_none();
    let bad_prp_zero = nvme_build_ro_read(7, 1, 2048, 0, 0).is_none();
    let bad_prp_align = nvme_build_ro_read(7, 1, 2048, 0, 0x0020_0100).is_none();
    let bad_blocks = nvme_build_ro_read(7, 1, 2048, 64, 0x0020_0000).is_none();
    cmd.opcode() == NVME_NVM_OP_READ
        && cmd.is_read_only_safe()
        && bad_nsid
        && bad_prp_zero
        && bad_prp_align
        && bad_blocks
}


/// Decodes NVMe `CAP` register into `(max_queue_entries, min_page_size_bytes)`.
/// Uses `u32` for `max_queue_entries` so zero-based `MQES = 0xFFFF` yields `65536`.
pub fn decode_nvme_cap_mqes_mps(cap: u64) -> (u32, u64) {
    let mqes = (cap & 0xFFFF) as u32 + 1;
    let mpsmin = ((cap >> 48) & 0x0F) as u32;
    let page_bytes = 4096u64 << mpsmin.min(16);
    (mqes, page_bytes)
}

pub fn nvme_cap_decode_self_test() -> bool {
    let cap_std = 0x00FFu64; // MQES=255 -> 256 entries, MPSMIN=0 -> 4096 B
    let cap_max = 0x0001_0000_0000_FFFFu64; // MQES=0xFFFF -> 65536, MPSMIN=1 -> 8192 B
    decode_nvme_cap_mqes_mps(cap_std) == (256, 4096)
        && decode_nvme_cap_mqes_mps(cap_max) == (65536, 8192)
}


/// Allowlist for strictly read-only NVMe Admin opcodes (`0x01`, `0x05`, `0x06`).
pub fn nvme_is_allowed_admin_ro_opcode(opcode: u8) -> bool {
    matches!(opcode, 0x01 | 0x05 | 0x06)
}

pub fn nvme_admin_ro_self_test() -> bool {
    nvme_is_allowed_admin_ro_opcode(0x06)
        && nvme_is_allowed_admin_ro_opcode(0x05)
        && nvme_is_allowed_admin_ro_opcode(0x01)
        && !nvme_is_allowed_admin_ro_opcode(0x80)
        && !nvme_is_allowed_admin_ro_opcode(0x84)
        && !nvme_is_allowed_admin_ro_opcode(0x10)
}


/// Strict read-only NVM I/O opcode allowlist — permits `0x02` (READ) only.
pub fn nvme_is_allowed_io_ro_opcode(opcode: u8) -> bool {
    opcode == 0x02
}

pub fn nvme_io_ro_self_test() -> bool {
    nvme_is_allowed_io_ro_opcode(0x02)
        && !nvme_is_allowed_io_ro_opcode(0x01)
        && !nvme_is_allowed_io_ro_opcode(0x00)
        && !nvme_is_allowed_io_ro_opcode(0x09)
}


/// Returns `true` when NVMe `CSTS.RDY` (bit 0) indicates the controller is ready.
pub fn nvme_is_ready_csts(csts: u32) -> bool {
    (csts & 1) != 0
}

pub fn nvme_csts_rdy_self_test() -> bool {
    nvme_is_ready_csts(0x0000_0001)
        && !nvme_is_ready_csts(0x0000_0000)
        && !nvme_is_ready_csts(0x0000_0002)
}
