use core::fmt::Write;
use crate::hal::x86_64::mmio;
use crate::hal::x86_64::pci::{self, PciDevice};
use crate::memory::AdaptiveMemoryManager;

const TRB_TYPE_ENABLE_SLOT: u32 = 9;
const TRB_TYPE_ADDRESS_DEVICE: u32 = 11;
const TRB_TYPE_CONFIGURE_ENDPOINT: u32 = 12;
const TRB_TYPE_NORMAL: u32 = 1;
const TRB_TYPE_NOOP_CMD: u32 = 23;
const TRB_TYPE_SETUP_STAGE: u32 = 2;
const TRB_TYPE_DATA_STAGE: u32 = 3;
const TRB_TYPE_STATUS_STAGE: u32 = 4;
const TRB_TYPE_TRANSFER_EVENT: u32 = 32;
const TRB_TYPE_CMD_COMPLETION: u32 = 33;

pub fn probe<W: Write>(pci_devs: &[PciDevice], hhdm: u64, out: &mut W) -> usize {
    let mut count = 0usize;
    for d in pci_devs {
        if d.class_id == 0x0C && d.subclass_id == 0x03 && d.prog_if() == 0x30 {
            count += 1;
            let bar_phys = d.read_bar64(0);
            let _ = writeln!(
                out,
                "  [USB]     {:02x}:{:02x}.{} [{:04x}:{:04x}] USB xHCI | BAR0={:#x} IRQ={}",
                d.bus, d.slot, d.func, d.vendor_id, d.device_id, bar_phys, d.irq_mode_label()
            );
            if bar_phys == 0 || bar_phys >= 0x1_0000_0000 {
                continue;
            }
            pci::enable_bus_master(d);
            let mmio_ptr = (bar_phys + hhdm) as *const u8;
            unsafe {
                let cap_len = mmio_ptr.add(0x00).read_volatile();
                let hci_ver = (mmio_ptr.add(0x02) as *const u16).read_volatile();
                let hcsparams1 = (mmio_ptr.add(0x04) as *const u32).read_volatile();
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
pub fn scan_root_ports<W: Write>(
    pci_devs: &[PciDevice],
    mem: &mut AdaptiveMemoryManager,
    hhdm: u64,
    out: &mut W,
) -> usize {
    let mut connected_total = 0usize;
    for d in pci_devs {
        if d.class_id == 0x0C && d.subclass_id == 0x03 && d.prog_if() == 0x30 {
            let bar = d.read_bar64(0);
            let mmio_ptr = match mmio::map_mmio(bar, 0x1000, mem, hhdm) {
                Some(ptr) => ptr,
                None => continue,
            };
            unsafe {
                let cap_len = mmio_ptr.add(0x00).read_volatile() as usize;
                let hcs1 = (mmio_ptr.add(0x04) as *const u32).read_volatile();
                let max_ports = ((hcs1 >> 24) & 0xFF) as usize;
                let op_base = mmio_ptr.add(cap_len);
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

/// Resets the first xHCI controller, sets up DCBAA/Command/Event rings, and sends a NO-OP command.
pub fn init_and_noop<W: Write>(
    pci_devs: &[PciDevice],
    mem: &mut AdaptiveMemoryManager,
    hhdm: u64,
    out: &mut W,
) -> bool {
    let mut chosen: Option<(&PciDevice, *const u8)> = None;
    for cand in pci_devs
        .iter()
        .filter(|d| d.class_id == 0x0C && d.subclass_id == 0x03 && d.prog_if() == 0x30)
    {
        let cbar = cand.read_bar64(0);
        let Some(ptr) = mmio::map_mmio(cbar, 0x4000, mem, hhdm) else {
            continue;
        };
        let has_conn = unsafe {
            let clen = ptr.add(0x00).read_volatile() as usize;
            let hcs1 = (ptr.add(0x04) as *const u32).read_volatile();
            let mports = ((hcs1 >> 24) & 0xFF) as usize;
            let op = ptr.add(clen);
            (0..mports.min(16)).any(|p| ((op.add(0x400 + p * 0x10) as *const u32).read_volatile() & 1) != 0)
        };
        if has_conn {
            chosen = Some((cand, ptr));
            break;
        }
        if chosen.is_none() {
            chosen = Some((cand, ptr));
        }
    }
    let Some((d, cap_ro)) = chosen else {
        return false;
    };
    let cap_base = cap_ro as *mut u8;
    pci::enable_bus_master(d);

    let (Some(dcbaa_phys), Some(cmd_phys), Some(evt_phys), Some(erst_phys)) = (
        mem.alloc_frame(),
        mem.alloc_frame(),
        mem.alloc_frame(),
        mem.alloc_frame(),
    ) else {
        let _ = writeln!(out, "  [XHCI RING] Out of DMA frames");
        return false;
    };

    unsafe {
        core::ptr::write_bytes((dcbaa_phys + hhdm) as *mut u8, 0, 4096);
        core::ptr::write_bytes((cmd_phys + hhdm) as *mut u8, 0, 4096);
        core::ptr::write_bytes((evt_phys + hhdm) as *mut u8, 0, 4096);
        core::ptr::write_bytes((erst_phys + hhdm) as *mut u8, 0, 4096);

        let cap_len = cap_base.add(0x00).read_volatile() as usize;
        let hcs1 = (cap_base.add(0x04) as *const u32).read_volatile();
        let max_slots = (hcs1 & 0xFF).min(64);
        let dboff = ((cap_base.add(0x14) as *const u32).read_volatile() & !0x3) as usize;
        let rtsoff = ((cap_base.add(0x18) as *const u32).read_volatile() & !0x1F) as usize;

        let op_base = cap_base.add(cap_len);
        let usbcmd = op_base.add(0x00) as *mut u32;
        let usbsts = op_base.add(0x04) as *const u32;
        let crcr = op_base.add(0x18) as *mut u64;
        let dcbaap = op_base.add(0x30) as *mut u64;
        let config = op_base.add(0x38) as *mut u32;

        // 1. Stop controller if running
        let cmd_val = usbcmd.read_volatile();
        usbcmd.write_volatile(cmd_val & !1);
        let mut t = 0u32;
        while (usbsts.read_volatile() & 1) == 0 && t < 2_000_000 {
            core::hint::spin_loop();
            t += 1;
        }

        // 2. Host Controller Reset (HCRST = bit 1)
        usbcmd.write_volatile(1 << 1);
        let mut t2 = 0u32;
        while ((usbcmd.read_volatile() & (1 << 1)) != 0 || (usbsts.read_volatile() & (1 << 11)) != 0)
            && t2 < 5_000_000
        {
            core::hint::spin_loop();
            t2 += 1;
        }
        if (usbsts.read_volatile() & (1 << 11)) != 0 {
            let _ = writeln!(out, "  [XHCI RING] Timeout waiting for CNR=0");
            return false;
        }

        // 3. Program MaxSlotsEn, DCBAAP, Command Ring (RCS=1)
        config.write_volatile(max_slots);
        dcbaap.write_volatile(dcbaa_phys);
        crcr.write_volatile(cmd_phys | 1);

        // 4. Program Event Ring Segment Table (1 segment, 64 TRBs)
        let erst = (erst_phys + hhdm) as *mut u64;
        erst.add(0).write_volatile(evt_phys);
        erst.add(1).write_volatile(64);

        let ir0 = cap_base.add(rtsoff + 0x20);
        (ir0.add(0x08) as *mut u32).write_volatile(1);         // ERSTSZ
        (ir0.add(0x18) as *mut u64).write_volatile(evt_phys);  // ERDP
        (ir0.add(0x10) as *mut u64).write_volatile(erst_phys); // ERSTBA

        // 5. Start xHCI controller (Run/Stop = 1)
        usbcmd.write_volatile(1);
        let mut t3 = 0u32;
        while (usbsts.read_volatile() & 1) != 0 && t3 < 2_000_000 {
            core::hint::spin_loop();
            t3 += 1;
        }

        // 6. Enqueue NO-OP Command TRB (type=23, cycle=1)
        let cmd_trb = (cmd_phys + hhdm) as *mut u32;
        cmd_trb.add(0).write_volatile(0);
        cmd_trb.add(1).write_volatile(0);
        cmd_trb.add(2).write_volatile(0);
        cmd_trb.add(3).write_volatile((TRB_TYPE_NOOP_CMD << 10) | 1);

        // 7. Ring Host Controller Doorbell 0 (Command Ring)
        (cap_base.add(dboff) as *mut u32).write_volatile(0);

        // 8. Poll Event Ring TRB 0 for Cycle bit = 1
        let evt_trb = (evt_phys + hhdm) as *const u32;
        let mut t4 = 0u32;
        let mut dw3 = 0u32;
        while t4 < 5_000_000 {
            dw3 = evt_trb.add(3).read_volatile();
            if (dw3 & 1) == 1 {
                break;
            }
            core::hint::spin_loop();
            t4 += 1;
        }
        if (dw3 & 1) != 1 {
            let _ = writeln!(out, "  [XHCI RING] NO-OP event timeout");
            return false;
        }
        let trb_type = (dw3 >> 10) & 0x3F;
        let cc = (evt_trb.add(2).read_volatile() >> 24) & 0xFF;
        let ok = trb_type == TRB_TYPE_CMD_COMPLETION && cc == 1;
        let _ = writeln!(
            out,
            "  [XHCI RING] NO-OP {} | TYPE={} CC={} SLOTS={}",
            if ok { "PASS" } else { "FAIL" },
            trb_type,
            cc,
            max_slots
        );
        if !ok {
            return false;
        }

        // 9. Enqueue ENABLE_SLOT Command TRB (type=9, cycle=1) at cmd[1]
        cmd_trb.add(4).write_volatile(0);
        cmd_trb.add(5).write_volatile(0);
        cmd_trb.add(6).write_volatile(0);
        cmd_trb.add(7).write_volatile((TRB_TYPE_ENABLE_SLOT << 10) | 1);
        (cap_base.add(dboff) as *mut u32).write_volatile(0);

        // 10. Poll Event Ring TRB 1 for Cycle bit = 1
        let mut t5 = 0u32;
        let mut s_dw3 = 0u32;
        while t5 < 5_000_000 {
            s_dw3 = evt_trb.add(7).read_volatile();
            if (s_dw3 & 1) == 1 {
                break;
            }
            core::hint::spin_loop();
            t5 += 1;
        }
        if (s_dw3 & 1) != 1 {
            let _ = writeln!(out, "  [XHCI SLOT] ENABLE_SLOT timeout");
            return false;
        }
        let s_type = (s_dw3 >> 10) & 0x3F;
        let s_cc = (evt_trb.add(6).read_volatile() >> 24) & 0xFF;
        let slot_id = (s_dw3 >> 24) & 0xFF;
        let s_ok = s_type == TRB_TYPE_CMD_COMPLETION && s_cc == 1 && slot_id != 0;
        let _ = writeln!(
            out,
            "  [XHCI SLOT] ENABLE_SLOT {} | SLOT_ID={} CC={}",
            if s_ok { "PASS" } else { "FAIL" },
            slot_id,
            s_cc
        );
        (ir0.add(0x18) as *mut u64).write_volatile((evt_phys + 32) | (1 << 3));
        if !s_ok {
            return false;
        }

        // 11. Find first connected Root-Hub port & speed for ADDRESS_DEVICE
        let hcs1_p = (cap_base.add(0x04) as *const u32).read_volatile();
        let max_ports = ((hcs1_p >> 24) & 0xFF) as usize;
        let mut target_port = 0u32;
        let mut target_speed = 0u32;
        for port in 0..max_ports.min(16) {
            let portsc = (op_base.add(0x400 + port * 0x10) as *const u32).read_volatile();
            if (portsc & 1) != 0 {
                target_port = (port + 1) as u32;
                target_speed = (portsc >> 10) & 0xF;
                break;
            }
        }
        if target_port == 0 {
            let _ = writeln!(out, "  [XHCI ADDR] No connected port to address");
            return true;
        }

        let (Some(out_ctx_phys), Some(in_ctx_phys), Some(ep0_phys)) =
            (mem.alloc_frame(), mem.alloc_frame(), mem.alloc_frame())
        else {
            let _ = writeln!(out, "  [XHCI ADDR] Out of DMA frames");
            return false;
        };
        let out_ctx = (out_ctx_phys + hhdm) as *mut u8;
        let in_ctx = (in_ctx_phys + hhdm) as *mut u8;
        let ep0_ring = (ep0_phys + hhdm) as *mut u8;
        core::ptr::write_bytes(out_ctx, 0, 4096);
        core::ptr::write_bytes(in_ctx, 0, 4096);
        core::ptr::write_bytes(ep0_ring, 0, 4096);

        let hcc1 = (cap_base.add(0x10) as *const u32).read_volatile();
        let ctx_size: usize = if (hcc1 & (1 << 2)) != 0 { 64 } else { 32 };

        // Register Output Device Context in DCBAA[slot_id]
        let dcbaa = (dcbaa_phys + hhdm) as *mut u64;
        dcbaa.add(slot_id as usize).write_volatile(out_ctx_phys);

        // Input Control Context: Add Slot (bit 0) + EP0 (bit 1)
        (in_ctx.add(0x04) as *mut u32).write_volatile((1 << 0) | (1 << 1));

        // Slot Context (index 1)
        let slot_ctx = in_ctx.add(ctx_size);
        (slot_ctx.add(0x00) as *mut u32).write_volatile((1u32 << 27) | (target_speed << 20));
        (slot_ctx.add(0x04) as *mut u32).write_volatile(target_port << 16);

        // EP0 Context (index 2): Control Bidirectional (EP Type = 4), CErr = 3
        let max_pkt: u32 = match target_speed {
            2 => 8,
            1 | 3 => 64,
            4 | 5 => 512,
            _ => 8,
        };
        let ep0_ctx = in_ctx.add(ctx_size * 2);
        (ep0_ctx.add(0x04) as *mut u32).write_volatile((3u32 << 1) | (4u32 << 3) | (max_pkt << 16));
        (ep0_ctx.add(0x08) as *mut u64).write_volatile(ep0_phys | 1);
        (ep0_ctx.add(0x10) as *mut u32).write_volatile(8);

        // Enqueue ADDRESS_DEVICE Command TRB (type=11) at cmd[2]
        cmd_trb.add(8).write_volatile(in_ctx_phys as u32);
        cmd_trb.add(9).write_volatile((in_ctx_phys >> 32) as u32);
        cmd_trb.add(10).write_volatile(0);
        cmd_trb.add(11).write_volatile((slot_id << 24) | (TRB_TYPE_ADDRESS_DEVICE << 10) | 1);
        (cap_base.add(dboff) as *mut u32).write_volatile(0);

        // Poll Event Ring TRB 2 for Cycle bit = 1
        let mut t6 = 0u32;
        let mut a_dw3 = 0u32;
        while t6 < 5_000_000 {
            a_dw3 = evt_trb.add(11).read_volatile();
            if (a_dw3 & 1) == 1 {
                break;
            }
            core::hint::spin_loop();
            t6 += 1;
        }
        if (a_dw3 & 1) != 1 {
            let _ = writeln!(out, "  [XHCI ADDR] ADDRESS_DEVICE timeout");
            return false;
        }
        let a_type = (a_dw3 >> 10) & 0x3F;
        let a_cc = (evt_trb.add(10).read_volatile() >> 24) & 0xFF;
        let a_ok = a_type == TRB_TYPE_CMD_COMPLETION && a_cc == 1;
        let _ = writeln!(
            out,
            "  [XHCI ADDR] ADDRESS_DEVICE {} | SLOT={} PORT={:02} SPD={} CC={}",
            if a_ok { "PASS" } else { "FAIL" },
            slot_id,
            target_port,
            target_speed,
            a_cc
        );
        (ir0.add(0x18) as *mut u64).write_volatile((evt_phys + 48) | (1 << 3));
        if !a_ok {
            return false;
        }

        // 12. Send USB GET_DESCRIPTOR (Device, 18 bytes) over EP0 Control Transfer
        let Some(desc_phys) = mem.alloc_frame() else {
            let _ = writeln!(out, "  [USB DESC] Out of DMA frames");
            return false;
        };
        let desc_buf = (desc_phys + hhdm) as *mut u8;
        core::ptr::write_bytes(desc_buf, 0, 4096);

        let ep0 = ep0_ring as *mut u32;
        // Setup Stage TRB: bmRequestType=0x80, bRequest=0x06, wValue=0x0100, wIndex=0, wLength=18
        ep0.add(0).write_volatile(0x0100_0680);
        ep0.add(1).write_volatile(0x0012_0000);
        ep0.add(2).write_volatile(8);
        ep0.add(3).write_volatile((3u32 << 16) | (TRB_TYPE_SETUP_STAGE << 10) | (1u32 << 6) | 1);

        // Data Stage TRB (IN, 18 bytes)
        ep0.add(4).write_volatile(desc_phys as u32);
        ep0.add(5).write_volatile((desc_phys >> 32) as u32);
        ep0.add(6).write_volatile(18);
        ep0.add(7).write_volatile((1u32 << 16) | (TRB_TYPE_DATA_STAGE << 10) | 1);

        // Status Stage TRB (OUT, IOC=1)
        ep0.add(8).write_volatile(0);
        ep0.add(9).write_volatile(0);
        ep0.add(10).write_volatile(0);
        ep0.add(11).write_volatile((TRB_TYPE_STATUS_STAGE << 10) | (1u32 << 5) | 1);

        // Ring Slot Doorbell target=1 (Endpoint 0)
        (cap_base.add(dboff + (slot_id as usize) * 4) as *mut u32).write_volatile(1);

        // Poll Event Ring TRB 3 for Transfer Event (cycle=1)
        let mut t7 = 0u32;
        let mut d_dw3 = 0u32;
        while t7 < 5_000_000 {
            d_dw3 = evt_trb.add(15).read_volatile();
            if (d_dw3 & 1) == 1 {
                break;
            }
            core::hint::spin_loop();
            t7 += 1;
        }
        if (d_dw3 & 1) != 1 {
            let _ = writeln!(out, "  [USB DESC] Transfer event timeout");
            return false;
        }
        let d_type = (d_dw3 >> 10) & 0x3F;
        let d_cc = (evt_trb.add(14).read_volatile() >> 24) & 0xFF;
        let d_ok = d_type == TRB_TYPE_TRANSFER_EVENT && (d_cc == 1 || d_cc == 13);
        (ir0.add(0x18) as *mut u64).write_volatile((evt_phys + 64) | (1 << 3));

        if d_ok {
            let b = core::slice::from_raw_parts(desc_buf, 18);
            let vid = u16::from_le_bytes([b[8], b[9]]);
            let pid = u16::from_le_bytes([b[10], b[11]]);
            let _ = writeln!(
                out,
                "  [USB DESC] PASS | VID:PID={:04X}:{:04X} CLASS={:02X}:{:02X}:{:02X} CC={}",
                vid, pid, b[4], b[5], b[6], d_cc
            );
        } else {
            let _ = writeln!(out, "  [USB DESC] FAIL | TYPE={} CC={}", d_type, d_cc);
            return false;
        }

        // 13. Send USB GET_DESCRIPTOR (Configuration, 64 bytes) to classify device role
        core::ptr::write_bytes(desc_buf, 0, 128);
        ep0.add(12).write_volatile(0x0200_0680);
        ep0.add(13).write_volatile(0x0040_0000);
        ep0.add(14).write_volatile(8);
        ep0.add(15).write_volatile((3u32 << 16) | (TRB_TYPE_SETUP_STAGE << 10) | (1u32 << 6) | 1);

        ep0.add(16).write_volatile(desc_phys as u32);
        ep0.add(17).write_volatile((desc_phys >> 32) as u32);
        ep0.add(18).write_volatile(64);
        ep0.add(19).write_volatile((1u32 << 16) | (TRB_TYPE_DATA_STAGE << 10) | 1);

        ep0.add(20).write_volatile(0);
        ep0.add(21).write_volatile(0);
        ep0.add(22).write_volatile(0);
        ep0.add(23).write_volatile((TRB_TYPE_STATUS_STAGE << 10) | (1u32 << 5) | 1);

        (cap_base.add(dboff + (slot_id as usize) * 4) as *mut u32).write_volatile(1);

        let mut t8 = 0u32;
        let mut c_dw3 = 0u32;
        while t8 < 5_000_000 {
            c_dw3 = evt_trb.add(19).read_volatile();
            if (c_dw3 & 1) == 1 {
                break;
            }
            core::hint::spin_loop();
            t8 += 1;
        }
        if (c_dw3 & 1) == 1 {
            let c_cc = (evt_trb.add(18).read_volatile() >> 24) & 0xFF;
            (ir0.add(0x18) as *mut u64).write_volatile((evt_phys + 80) | (1 << 3));
            if c_cc == 1 || c_cc == 13 {
                let cfg = core::slice::from_raw_parts(desc_buf, 64);
                let mut off = 0usize;
                let mut found_if = false;
                let mut is_hid_mouse = false;
                let mut cfg_val = 0u8;
                let mut found_ep = false;
                let mut is_hid_kbd = false;
                let mut ep_addr_found = 0u8;
                let mut ep_max_pkt = 8u16;
                let mut ep_interval = 7u8;
                while off + 2 <= cfg.len() {
                    let dlen = cfg[off] as usize;
                    let dtype = cfg[off + 1];
                    if dlen < 2 || off + dlen > cfg.len() {
                        break;
                    }
                    if dtype == 2 && dlen >= 9 && cfg_val == 0 {
                        cfg_val = cfg[off + 5];
                    } else if dtype == 4 && dlen >= 9 && !found_if {
                        let ic = cfg[off + 5];
                        let isc = cfg[off + 6];
                        let ip = cfg[off + 7];
                        is_hid_mouse = ic == 0x03 && isc == 0x01 && ip == 0x02;
                        let role = match (ic, isc, ip) {
                            (0x03, 0x01, 0x01) => "HID KEYBOARD",
                            (0x03, 0x01, 0x02) => "HID MOUSE",
                            (0x03, _, _) => "HID DEVICE",
                            (0x08, _, _) => "USB STORAGE",
                            (0x09, _, _) => "USB HUB",
                            (0xE0, 0x01, 0x01) => "BLUETOOTH",
                            _ => "OTHER USB",
                        };
                        let _ = writeln!(
                            out,
                            "  [USB IFACE] {} ({:02X}:{:02X}:{:02X})",
                            role, ic, isc, ip
                        );
                        if ic == 0x03 && isc == 0x01 && ip == 0x01 {
                            is_hid_kbd = true;
                        }
                        found_if = true;
                    } else if dtype == 5 && dlen >= 7 && !found_ep {
                        let ep_addr = cfg[off + 2];
                        let ep_attr = cfg[off + 3] & 0x03;
                        let max_pkt = u16::from_le_bytes([cfg[off + 4], cfg[off + 5]]);
                        let interval = cfg[off + 6];
                        let is_in = (ep_addr & 0x80) != 0;
                        let ep_type = match ep_attr {
                            0 => "CTRL",
                            1 => "ISOC",
                            2 => "BULK",
                            _ => "INTR",
                        };
                        if is_in {
                            let _ = writeln!(
                                out,
                                "  [USB EP] IN={:#04X} TYPE={} MAXPKT={}B INTERVAL={} CFG={}",
                                ep_addr, ep_type, max_pkt, interval, cfg_val
                            );
                            ep_addr_found = ep_addr;
                            ep_max_pkt = max_pkt;
                            ep_interval = interval;
                            found_ep = true;
                        }
                    }
                    off += dlen;
                }
                // 14. Open Interrupt IN pipe for HID Keyboard: SET_CONFIGURATION + SET_PROTOCOL(Boot) + CONFIGURE_ENDPOINT
                if is_hid_kbd && found_ep && cfg_val != 0 {
                    // 14a. SET_CONFIGURATION(cfg_val) — no data stage (TRT=0)
                    ep0.add(24).write_volatile(0x0000_0900 | ((cfg_val as u32) << 16));
                    ep0.add(25).write_volatile(0);
                    ep0.add(26).write_volatile(8);
                    ep0.add(27).write_volatile((TRB_TYPE_SETUP_STAGE << 10) | (1u32 << 6) | 1);
                    ep0.add(28).write_volatile(0);
                    ep0.add(29).write_volatile(0);
                    ep0.add(30).write_volatile(0);
                    ep0.add(31).write_volatile((TRB_TYPE_STATUS_STAGE << 10) | (1u32 << 16) | (1u32 << 5) | 1);
                    (cap_base.add(dboff + (slot_id as usize) * 4) as *mut u32).write_volatile(1);

                    let mut t9 = 0u32;
                    let mut sc_dw3 = 0u32;
                    while t9 < 5_000_000 {
                        sc_dw3 = evt_trb.add(23).read_volatile();
                        if (sc_dw3 & 1) == 1 { break; }
                        core::hint::spin_loop();
                        t9 += 1;
                    }
                    let sc_cc = (evt_trb.add(22).read_volatile() >> 24) & 0xFF;
                    if (sc_dw3 & 1) == 1 {
                        (ir0.add(0x18) as *mut u64).write_volatile((evt_phys + 96) | (1 << 3));
                    }
                    let sc_ok = (sc_dw3 & 1) == 1 && sc_cc == 1;
                    let _ = writeln!(out, "  [USB CFG] SET_CONFIGURATION({}) {} | CC={}", cfg_val, if sc_ok { "PASS" } else { "FAIL" }, sc_cc);

                    // 14b. HID SET_PROTOCOL(0 = Boot Protocol)
                    if sc_ok {
                        ep0.add(32).write_volatile(0x0000_0B21);
                        ep0.add(33).write_volatile(0);
                        ep0.add(34).write_volatile(8);
                        ep0.add(35).write_volatile((TRB_TYPE_SETUP_STAGE << 10) | (1u32 << 6) | 1);
                        ep0.add(36).write_volatile(0);
                        ep0.add(37).write_volatile(0);
                        ep0.add(38).write_volatile(0);
                        ep0.add(39).write_volatile((TRB_TYPE_STATUS_STAGE << 10) | (1u32 << 16) | (1u32 << 5) | 1);
                        (cap_base.add(dboff + (slot_id as usize) * 4) as *mut u32).write_volatile(1);

                        let mut t10 = 0u32;
                        let mut pr_dw3 = 0u32;
                        while t10 < 5_000_000 {
                            pr_dw3 = evt_trb.add(27).read_volatile();
                            if (pr_dw3 & 1) == 1 { break; }
                            core::hint::spin_loop();
                            t10 += 1;
                        }
                        let pr_cc = (evt_trb.add(26).read_volatile() >> 24) & 0xFF;
                        if (pr_dw3 & 1) == 1 {
                            (ir0.add(0x18) as *mut u64).write_volatile((evt_phys + 112) | (1 << 3));
                        }
                        let pr_ok = (pr_dw3 & 1) == 1 && pr_cc == 1;
                        let _ = writeln!(out, "  [HID BOOT] SET_PROTOCOL(0) {} | CC={}", if pr_ok { "PASS" } else { "FAIL" }, pr_cc);
                    }

                    // 14c. Allocate Interrupt IN ring + configure DCI endpoint
                    if sc_ok {
                        let ep_num = (ep_addr_found & 0x0F) as usize;
                        let dci = ep_num * 2 + 1;
                        let intr_phys = match mem.alloc_frame() {
                            Some(f) => f,
                            None => 0,
                        };
                        if intr_phys != 0 && dci >= 3 && dci < 32 {
                            let intr_ring = (intr_phys + hhdm) as *mut u8;
                            core::ptr::write_bytes(intr_ring, 0, 4096);

                            // Update Input Control Context: Add Slot (bit 0) + Add EP (bit dci)
                            let icc = in_ctx as *mut u32;
                            icc.add(0).write_volatile(0);
                            icc.add(1).write_volatile((1u32 << 0) | (1u32 << dci));

                            // Update Slot Context Context Entries = dci
                            let slot_ctx = in_ctx.add(ctx_size) as *mut u32;
                            let dw0 = slot_ctx.add(0).read_volatile();
                            slot_ctx.add(0).write_volatile((dw0 & !(0x1F << 27)) | ((dci as u32) << 27));

                            // Configure Interrupt IN Endpoint Context
                            let ep_ctx = in_ctx.add(ctx_size * (dci + 1)) as *mut u32;
                            core::ptr::write_bytes(ep_ctx as *mut u8, 0, ctx_size);
                            let x_interval = if ep_interval >= 1 && ep_interval <= 15 { ep_interval as u32 } else { 6u32 };
                            ep_ctx.add(0).write_volatile(x_interval << 16);
                            ep_ctx.add(1).write_volatile((3u32 << 1) | (7u32 << 3) | ((ep_max_pkt as u32) << 16));
                            ep_ctx.add(2).write_volatile((intr_phys as u32) | 1);
                            ep_ctx.add(3).write_volatile((intr_phys >> 32) as u32);
                            ep_ctx.add(4).write_volatile((ep_max_pkt as u32) | ((ep_max_pkt as u32) << 16));

                            // Issue CONFIGURE_ENDPOINT command TRB (slot 3 -> index 12..16)
                            cmd_trb.add(12).write_volatile(in_ctx_phys as u32);
                            cmd_trb.add(13).write_volatile((in_ctx_phys >> 32) as u32);
                            cmd_trb.add(14).write_volatile(0);
                            cmd_trb.add(15).write_volatile((slot_id << 24) | (TRB_TYPE_CONFIGURE_ENDPOINT << 10) | 1);
                            (cap_base.add(dboff) as *mut u32).write_volatile(0);

                            let mut t11 = 0u32;
                            let mut ce_dw3 = 0u32;
                            while t11 < 5_000_000 {
                                ce_dw3 = evt_trb.add(31).read_volatile();
                                if (ce_dw3 & 1) == 1 { break; }
                                core::hint::spin_loop();
                                t11 += 1;
                            }
                            let ce_type = (ce_dw3 >> 10) & 0x3F;
                            let ce_cc = (evt_trb.add(30).read_volatile() >> 24) & 0xFF;
                            if (ce_dw3 & 1) == 1 {
                                (ir0.add(0x18) as *mut u64).write_volatile((evt_phys + 128) | (1 << 3));
                            }
                            let ce_ok = (ce_dw3 & 1) == 1 && ce_type == TRB_TYPE_CMD_COMPLETION && ce_cc == 1;
                            let _ = writeln!(
                                out,
                                "  [XHCI EP] CONFIGURE_ENDPOINT {} | DCI={} INTR_IN={:#04X} MAXPKT={}B CC={}",
                                if ce_ok { "PASS" } else { "FAIL" },
                                dci, ep_addr_found, ep_max_pkt, ce_cc
                            );

                            // 15. Arm Interrupt IN TRB (TRB_TYPE_NORMAL) & poll one 8-byte HID Boot Keyboard report
                            if ce_ok {
                                let rep_phys = intr_phys + 2048;
                                let rep_buf = intr_ring.add(2048);
                                core::ptr::write_bytes(rep_buf, 0, 16);

                                let itr = intr_ring as *mut u32;
                                itr.add(0).write_volatile(rep_phys as u32);
                                itr.add(1).write_volatile((rep_phys >> 32) as u32);
                                itr.add(2).write_volatile(8);
                                itr.add(3).write_volatile((TRB_TYPE_NORMAL << 10) | (1u32 << 5) | (1u32 << 2) | 1);

                                // Ring Endpoint Doorbell for DCI (Interrupt IN)
                                (cap_base.add(dboff + (slot_id as usize) * 4) as *mut u32).write_volatile(dci as u32);

                                let mut t12 = 0u32;
                                let mut ir_dw3 = 0u32;
                                while t12 < 80_000_000 {
                                    ir_dw3 = evt_trb.add(35).read_volatile();
                                    if (ir_dw3 & 1) == 1 { break; }
                                    core::hint::spin_loop();
                                    t12 += 1;
                                }
                                if (ir_dw3 & 1) == 1 {
                                    let ir_type = (ir_dw3 >> 10) & 0x3F;
                                    let ir_cc = (evt_trb.add(34).read_volatile() >> 24) & 0xFF;
                                    (ir0.add(0x18) as *mut u64).write_volatile((evt_phys + 144) | (1 << 3));
                                    let rep = core::slice::from_raw_parts(rep_buf, 8);
                                    if is_hid_mouse {
                                        let _ = crate::input::push_boot_mouse_report(&rep[..4]);
                                        if let Some(m) = crate::input::decode_boot_mouse_report(&rep[..4]) {
                                            let _ = writeln!(
                                                out,
                                                "  [USB MOUSE] PASS | TYPE={} CC={} REPORT=[{:02X},{:02X},{:02X},{:02X}] BTN={} DX={} DY={}",
                                                ir_type, ir_cc, rep[0], rep[1], rep[2], rep[3], m.buttons, m.dx, m.dy
                                            );
                                        }
                                    } else {
                                        let mods = rep[0];
                                        let shift = (mods & 0x22) != 0;
                                        let usage = rep[2];
                                        let ch = crate::input::hid_usage_to_ascii(usage, shift);
                                        if usage != 0 && ch != 0 {
                                            let _ = crate::input::push_key(usage, ch, true, mods, crate::input::InputSource::UsbHid);
                                        }
                                        let _ = writeln!(
                                            out,
                                            "  [USB KBD] PASS | TYPE={} CC={} REPORT=[{:02X},{:02X},{:02X},{:02X}] USAGE={:#04X} CHAR='{}'",
                                            ir_type, ir_cc, rep[0], rep[1], rep[2], rep[3], usage,
                                            if ch >= 0x20 && ch <= 0x7E { ch as char } else { '?' }
                                        );
                                    }
                                } else if is_hid_mouse {
                                    let _ = writeln!(out, "  [USB MOUSE] Interrupt IN armed (waiting for move/click)");
                                } else {
                                    let _ = writeln!(out, "  [USB KBD] Interrupt IN armed (waiting for key)");
                                }
                                unsafe {
                                    let next_evt_slot = if (ir_dw3 & 1) == 1 { 9usize } else { 8usize };
                                    LIVE_HID = LiveHidState {
                                        cap_base: cap_base as usize,
                                        dboff,
                                        slot_id: slot_id as u8,
                                        dci: dci as u8,
                                        intr_ring: intr_ring as usize,
                                        intr_phys,
                                        evt_trb: evt_trb as usize,
                                        evt_phys,
                                        ir0: ir0 as usize,
                                        evt_slot: next_evt_slot,
                                        trb_cycle: 1,
                                        is_hid_mouse,
                                    };
                                    LIVE_HID_READY.store(true, core::sync::atomic::Ordering::Release);
                                }
                            }
                        }
                    }
                }
                if !found_if {
                    let _ = writeln!(out, "  [USB IFACE] No interface descriptor in 64B");
                }
            }
        }
        d_ok
    }
}

/// Standard xHCI 1.2 TRB Type IDs & Completion Code constants.
pub const XHCI_TRB_LINK: u32 = 6;
pub const XHCI_TRB_ENABLE_SLOT: u32 = 9;
pub const XHCI_TRB_ADDRESS_DEVICE: u32 = 11;
pub const XHCI_TRB_NOOP_CMD: u32 = 23;
pub const XHCI_TRB_CC_SUCCESS: u8 = 1;

/// Standard 16-byte xHCI Transfer Request Block (TRB).
#[repr(C, align(16))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct XhciTrb {
    pub param: u64,
    pub status: u32,
    pub ctrl: u32,
}

impl XhciTrb {
    /// Constructs a Command TRB with `trb_type` (bits 15:10) and producer `cycle` bit.
    pub const fn new_cmd(trb_type: u32, cycle: bool) -> Self {
        Self {
            param: 0,
            status: 0,
            ctrl: ((trb_type & 0x3F) << 10) | (cycle as u32),
        }
    }

    /// Constructs a Link TRB pointing to `target_phys` with optional Toggle Cycle (TC) bit.
    pub const fn new_link(target_phys: u64, toggle_cycle: bool, cycle: bool) -> Self {
        Self {
            param: target_phys & !0x0F,
            status: 0,
            ctrl: ((XHCI_TRB_LINK & 0x3F) << 10) | ((toggle_cycle as u32) << 1) | (cycle as u32),
        }
    }

    pub const fn trb_type(&self) -> u32 {
        (self.ctrl >> 10) & 0x3F
    }

    pub const fn cycle_bit(&self) -> bool {
        (self.ctrl & 1) != 0
    }

    pub const fn toggle_cycle(&self) -> bool {
        (self.ctrl & 0x02) != 0
    }

    pub const fn completion_code(&self) -> u8 {
        ((self.status >> 24) & 0xFF) as u8
    }
}

/// Decoded xHCI `PORTSC` root hub port status register bits.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PortScStatus {
    pub connected: bool,
    pub enabled: bool,
    pub reset: bool,
    pub speed_id: u8,
}

impl PortScStatus {
    pub const fn decode(raw: u32) -> Self {
        Self {
            connected: (raw & (1 << 0)) != 0,
            enabled: (raw & (1 << 1)) != 0,
            reset: (raw & (1 << 4)) != 0,
            speed_id: ((raw >> 10) & 0x0F) as u8,
        }
    }
}

/// Self-test for xHCI 16B TRB encoding, Link TC bit, completion code & PORTSC decoding.
pub fn trb_abi_self_test() -> bool {
    let ok_size = core::mem::size_of::<XhciTrb>() == 16;

    let en = XhciTrb::new_cmd(XHCI_TRB_ENABLE_SLOT, true);
    let ok_cmd = en.trb_type() == XHCI_TRB_ENABLE_SLOT && en.cycle_bit();

    let link = XhciTrb::new_link(0x0020_0005, true, false);
    let ok_link = link.param == 0x0020_0000
        && link.trb_type() == XHCI_TRB_LINK
        && link.toggle_cycle()
        && !link.cycle_bit();

    let mut ev = XhciTrb::new_cmd(XHCI_TRB_NOOP_CMD, true);
    ev.status = (XHCI_TRB_CC_SUCCESS as u32) << 24;
    let ok_cc = ev.completion_code() == XHCI_TRB_CC_SUCCESS;

    let ps = PortScStatus::decode(0x0000_1003); // Speed=4 (SuperSpeed), CCS=1, PED=1
    let ok_ps = ps.connected && ps.enabled && !ps.reset && ps.speed_id == 4;

    let _ = XHCI_TRB_ADDRESS_DEVICE;
    ok_size && ok_cmd && ok_link && ok_cc && ok_ps
}


/// Power-of-two USB xHCI TRB ring cursor backed by `tsos_identity::RingCursor`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct XhciTrbCursor(tsos_identity::RingCursor);

impl XhciTrbCursor {
    pub const fn new(depth: usize) -> Option<Self> {
        match tsos_identity::RingCursor::new(depth) {
            Some(c) => Some(Self(c)),
            None => None,
        }
    }
    pub fn push(&mut self) -> Option<usize> { self.0.push_slot() }
    pub fn pop(&mut self) -> Option<usize> { self.0.pop_slot() }
}

pub fn xhci_ring_wired_self_test() -> bool {
    if XhciTrbCursor::new(5).is_some() { return false; }
    let Some(mut r) = XhciTrbCursor::new(4) else { return false; };
    r.push() == Some(0) && r.push() == Some(1) && r.pop() == Some(0) && r.pop() == Some(1) && r.pop().is_none()
}


/// Bounded xHCI command TRB ring buffer backed by `XhciTrbCursor`, recording
/// TRB command type and cycle bit per slot and rejecting overflow cleanly.
pub struct XhciCmdRingBuf<const N: usize> {
    cursor: XhciTrbCursor,
    types: [u32; N],
    cycles: [bool; N],
    count: usize,
}

impl<const N: usize> XhciCmdRingBuf<N> {
    pub fn new() -> Option<Self> {
        let cursor = XhciTrbCursor::new(N)?;
        Some(Self {
            cursor,
            types: [0u32; N],
            cycles: [false; N],
            count: 0,
        })
    }

    pub fn push_cmd(&mut self, trb_type: u32, cycle: bool) -> bool {
        if trb_type == 0 {
            return false;
        }
        let Some(idx) = self.cursor.push() else { return false; };
        self.types[idx] = trb_type;
        self.cycles[idx] = cycle;
        self.count = self.count.saturating_add(1);
        true
    }

    pub fn pop_cmd(&mut self) -> Option<XhciTrb> {
        let idx = self.cursor.pop()?;
        self.count = self.count.saturating_sub(1);
        Some(XhciTrb::new_cmd(self.types[idx], self.cycles[idx]))
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

pub fn xhci_cmd_ring_self_test() -> bool {
    let Some(mut ring) = XhciCmdRingBuf::<4>::new() else {
        return false;
    };
    if !ring.is_empty() || ring.len() != 0 {
        return false;
    }
    if ring.push_cmd(0, true) {
        return false;
    }
    if !ring.push_cmd(XHCI_TRB_ENABLE_SLOT, true)
        || !ring.push_cmd(XHCI_TRB_ADDRESS_DEVICE, true)
        || !ring.push_cmd(XHCI_TRB_NOOP_CMD, false)
        || !ring.push_cmd(XHCI_TRB_NOOP_CMD, true)
    {
        return false;
    }
    if ring.push_cmd(XHCI_TRB_NOOP_CMD, true) || ring.len() != 4 || ring.is_empty() {
        return false;
    }
    let Some(t0) = ring.pop_cmd() else { return false; };
    let Some(t1) = ring.pop_cmd() else { return false; };
    let Some(t2) = ring.pop_cmd() else { return false; };
    let Some(t3) = ring.pop_cmd() else { return false; };
    t0.trb_type() == XHCI_TRB_ENABLE_SLOT && t0.cycle_bit()
        && t1.trb_type() == XHCI_TRB_ADDRESS_DEVICE && t1.cycle_bit()
        && t2.trb_type() == XHCI_TRB_NOOP_CMD && !t2.cycle_bit()
        && t3.trb_type() == XHCI_TRB_NOOP_CMD && t3.cycle_bit()
        && ring.pop_cmd().is_none()
        && ring.is_empty()
}


/// Maps an xHCI `PORTSC.Speed` ID (bits 13:10) to a human-readable USB link speed label.
pub fn xhci_speed_label(speed_id: u8) -> &'static str {
    match speed_id {
        1 => "Full-Speed (12 Mbps)",
        2 => "Low-Speed (1.5 Mbps)",
        3 => "High-Speed (480 Mbps)",
        4 => "SuperSpeed (5 Gbps)",
        5 => "SuperSpeedPlus (10 Gbps)",
        _ => "Unknown",
    }
}

/// Returns `true` for supported xHCI command ring TRB opcodes.
pub fn xhci_trb_is_command(trb_type: u32) -> bool {
    matches!(
        trb_type,
        TRB_TYPE_ENABLE_SLOT
            | TRB_TYPE_ADDRESS_DEVICE
            | TRB_TYPE_CONFIGURE_ENDPOINT
            | TRB_TYPE_NOOP_CMD
    )
}

pub fn xhci_speed_trb_self_test() -> bool {
    xhci_speed_label(3) == "High-Speed (480 Mbps)"
        && xhci_speed_label(4) == "SuperSpeed (5 Gbps)"
        && xhci_speed_label(0) == "Unknown"
        && xhci_trb_is_command(TRB_TYPE_ENABLE_SLOT)
        && xhci_trb_is_command(TRB_TYPE_NOOP_CMD)
        && !xhci_trb_is_command(99)
}


/// Returns `true` when xHCI `slot_id` is non-zero (0 is reserved) and `<= max_slots`.
pub fn xhci_slot_id_is_valid(slot_id: u8, max_slots: u8) -> bool {
    slot_id >= 1 && slot_id <= max_slots
}

pub fn xhci_slot_bounds_self_test() -> bool {
    xhci_slot_id_is_valid(1, 32)
        && xhci_slot_id_is_valid(32, 32)
        && !xhci_slot_id_is_valid(0, 32)
        && !xhci_slot_id_is_valid(33, 32)
        && !xhci_slot_id_is_valid(1, 0)
}


/// Returns `true` for valid xHCI Device Context Endpoint IDs (`DCI 1..=31`).
pub fn xhci_is_valid_ep_id(ep_id: u8) -> bool {
    (1..=31).contains(&ep_id)
}

pub fn xhci_ep_id_self_test() -> bool {
    xhci_is_valid_ep_id(1)
        && xhci_is_valid_ep_id(31)
        && !xhci_is_valid_ep_id(0)
        && !xhci_is_valid_ep_id(32)
}


/// Returns `true` when the xHCI `PORTSC` register has Current Connect Status (bit 0) set.
pub fn xhci_is_port_connected(portsc: u32) -> bool {
    (portsc & 1) != 0
}

pub fn xhci_portsc_ccs_self_test() -> bool {
    xhci_is_port_connected(0x0000_0001)
        && xhci_is_port_connected(0x0000_0E03)
        && !xhci_is_port_connected(0x0000_0000)
        && !xhci_is_port_connected(0x0000_02A0)
}


/// Returns `true` when `PORTSC.PED` (bit 1) indicates the USB port is enabled.
pub fn xhci_is_port_enabled(portsc: u32) -> bool {
    (portsc & (1 << 1)) != 0
}

pub fn xhci_portsc_ped_self_test() -> bool {
    xhci_is_port_enabled(0x0000_0002)
        && xhci_is_port_enabled(0x0000_0203)
        && !xhci_is_port_enabled(0x0000_0001)
        && !xhci_is_port_enabled(0)
}

#[derive(Clone, Copy)]
struct LiveHidState {
    cap_base: usize,
    dboff: usize,
    slot_id: u8,
    dci: u8,
    intr_ring: usize,
    intr_phys: u64,
    evt_trb: usize,
    evt_phys: u64,
    ir0: usize,
    evt_slot: usize,
    trb_cycle: u32,
    is_hid_mouse: bool,
}

static LIVE_HID_READY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static mut LIVE_HID: LiveHidState = LiveHidState {
    cap_base: 0, dboff: 0, slot_id: 0, dci: 0,
    intr_ring: 0, intr_phys: 0, evt_trb: 0, evt_phys: 0,
    ir0: 0, evt_slot: 8, trb_cycle: 1, is_hid_mouse: false,
};

/// Non-blocking runtime poll of the armed xHCI HID Interrupt-IN endpoint.
/// Returns immediately (1 atomic load) when no live USB HID device was enumerated at boot.
pub fn poll_live_hid() {
    if !LIVE_HID_READY.load(core::sync::atomic::Ordering::Acquire) {
        return;
    }
    unsafe {
        let s = &mut LIVE_HID;
        let evt_ptr = s.evt_trb as *mut u32;
        let dw3 = evt_ptr.add(s.evt_slot * 4 + 3).read_volatile();
        if (dw3 & 1) == 0 {
            return;
        }
        // Clear consumed cycle bit & advance ERDP (wrap safely inside 16-TRB window)
        evt_ptr.add(s.evt_slot * 4 + 3).write_volatile(0);
        let next_slot = if s.evt_slot >= 15 { 8 } else { s.evt_slot + 1 };
        s.evt_slot = next_slot;
        let ir0 = s.ir0 as *mut u8;
        (ir0.add(0x18) as *mut u64).write_volatile((s.evt_phys + (next_slot as u64) * 16) | (1 << 3));

        // Decode 8-byte HID Boot Keyboard or Mouse report into central input ring
        let rep_buf = (s.intr_ring as *mut u8).add(2048);
        let rep = core::slice::from_raw_parts(rep_buf, 8);
        if s.is_hid_mouse {
            let _ = crate::input::push_boot_mouse_report(&rep[..4]);
        } else {
            let mods = rep[0];
            let shift = (mods & 0x22) != 0;
            let usage = rep[2];
            let ch = crate::input::hid_usage_to_ascii(usage, shift);
            if usage != 0 && ch != 0 {
                let _ = crate::input::push_key(usage, ch, true, mods, crate::input::InputSource::UsbHid);
            }
        }

        // Re-arm Interrupt-IN TRB slot 0 with toggled cycle bit and ring doorbell
        let rep_phys = s.intr_phys + 2048;
        core::ptr::write_bytes(rep_buf, 0, 16);
        let itr = s.intr_ring as *mut u32;
        s.trb_cycle ^= 1;
        itr.add(0).write_volatile(rep_phys as u32);
        itr.add(1).write_volatile((rep_phys >> 32) as u32);
        itr.add(2).write_volatile(8);
        itr.add(3).write_volatile((TRB_TYPE_NORMAL << 10) | (1u32 << 5) | (1u32 << 2) | (s.trb_cycle & 1));
        let cap = s.cap_base as *mut u8;
        (cap.add(s.dboff + (s.slot_id as usize) * 4) as *mut u32).write_volatile(s.dci as u32);
    }
}
