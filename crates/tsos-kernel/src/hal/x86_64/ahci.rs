use core::fmt::Write;
use core::sync::atomic::{fence, Ordering};
use crate::fb::FbConsole;
use crate::hal::x86_64::pci::{self, PciDevice};
use crate::memory::AdaptiveMemoryManager;

const HBA_CAP: usize = 0x00;
const HBA_GHC: usize = 0x04;
const HBA_PI: usize = 0x0C;
const HBA_VS: usize = 0x10;

const PORT_CLB: usize = 0x00;
const PORT_CLBU: usize = 0x04;
const PORT_FB: usize = 0x08;
const PORT_FBU: usize = 0x0C;
const PORT_IS: usize = 0x10;
const PORT_CMD: usize = 0x18;
const PORT_TFD: usize = 0x20;
const PORT_SIG: usize = 0x24;
const PORT_SSTS: usize = 0x28;
const PORT_CI: usize = 0x38;

const CMD_ST: u32 = 1 << 0;
const CMD_FRE: u32 = 1 << 4;
const CMD_FR: u32 = 1 << 14;
const CMD_CR: u32 = 1 << 15;
const TFD_DRQ: u32 = 1 << 3;
const TFD_BSY: u32 = 1 << 7;
const IS_TFES: u32 = 1 << 30;

const SIG_ATA: u32 = 0x0000_0101;
const SIG_ATAPI: u32 = 0xEB14_0101;
const SIG_SEMB: u32 = 0xC33C_0101;
const SIG_PM: u32 = 0x9669_0101;

#[repr(C)]
struct CmdHeader {
    flags: u16,
    prdtl: u16,
    prdbc: u32,
    ctba: u32,
    ctbau: u32,
    _rsv: [u32; 4],
}

#[repr(C)]
struct PrdtEntry {
    dba: u32,
    dbau: u32,
    _rsv: u32,
    dbc: u32,
}

#[repr(C)]
struct FisRegH2D {
    fis_type: u8,
    pm_c: u8,
    command: u8,
    feature_lo: u8,
    lba0: u8,
    lba1: u8,
    lba2: u8,
    device: u8,
    lba3: u8,
    lba4: u8,
    lba5: u8,
    feature_hi: u8,
    count_lo: u8,
    count_hi: u8,
    icc: u8,
    control: u8,
    _rsv: [u8; 4],
}

fn port_base(mmio: *mut u32, port: u32) -> *mut u32 {
    unsafe { mmio.byte_add((0x100 + port * 0x80) as usize) }
}

unsafe fn stop_cmd(pbase: *mut u32) {
    let mut cmd = pbase.byte_add(PORT_CMD).read_volatile();
    cmd &= !(CMD_ST | CMD_FRE);
    pbase.byte_add(PORT_CMD).write_volatile(cmd);
    for _ in 0..1_000_000 {
        if (pbase.byte_add(PORT_CMD).read_volatile() & (CMD_FR | CMD_CR)) == 0 {
            return;
        }
        core::hint::spin_loop();
    }
}

unsafe fn start_cmd(pbase: *mut u32) {
    for _ in 0..1_000_000 {
        if (pbase.byte_add(PORT_CMD).read_volatile() & CMD_CR) == 0 {
            break;
        }
        core::hint::spin_loop();
    }
    let mut cmd = pbase.byte_add(PORT_CMD).read_volatile();
    cmd |= CMD_FRE | CMD_ST;
    pbase.byte_add(PORT_CMD).write_volatile(cmd);
}

fn decode_ata_string(words: &[u16], out: &mut [u8]) -> usize {
    let mut len = 0usize;
    for &w in words {
        if len + 2 > out.len() { break; }
        out[len] = (w >> 8) as u8;
        out[len + 1] = (w & 0xFF) as u8;
        len += 2;
    }
    while len > 0 && (out[len - 1] == b' ' || out[len - 1] == 0) {
        len -= 1;
    }
    len
}

fn identify_sata_port(
    pbase: *mut u32,
    mem: &mut AdaptiveMemoryManager,
    hhdm: u64,
) -> Result<([u8; 40], usize, [u8; 20], usize, u64), &'static str> {
    if crate::hal::STORAGE_READ_ONLY_ENFORCED {
        return Err("AHCI writes blocked (read-only mode)");
    }
    let clb_phys = mem.alloc_frame().ok_or("out of DMA frames (CLB)")?;
    let fb_phys = mem.alloc_frame().ok_or("out of DMA frames (FB)")?;
    let ct_phys = mem.alloc_frame().ok_or("out of DMA frames (CT)")?;
    let buf_phys = ct_phys + 0x200;

    unsafe {
        core::ptr::write_bytes((clb_phys + hhdm) as *mut u8, 0, 4096);
        core::ptr::write_bytes((fb_phys + hhdm) as *mut u8, 0, 4096);
        core::ptr::write_bytes((ct_phys + hhdm) as *mut u8, 0, 4096);

        stop_cmd(pbase);
        pbase.byte_add(PORT_CLB).write_volatile(clb_phys as u32);
        pbase.byte_add(PORT_CLBU).write_volatile((clb_phys >> 32) as u32);
        pbase.byte_add(PORT_FB).write_volatile(fb_phys as u32);
        pbase.byte_add(PORT_FBU).write_volatile((fb_phys >> 32) as u32);
        pbase.byte_add(PORT_IS).write_volatile(u32::MAX);

        let hdr = (clb_phys + hhdm) as *mut CmdHeader;
        (*hdr).flags = (core::mem::size_of::<FisRegH2D>() / 4) as u16;
        (*hdr).prdtl = 1;
        (*hdr).prdbc = 0;
        (*hdr).ctba = ct_phys as u32;
        (*hdr).ctbau = (ct_phys >> 32) as u32;

        let prdt = (ct_phys + hhdm + 0x80) as *mut PrdtEntry;
        (*prdt).dba = buf_phys as u32;
        (*prdt).dbau = (buf_phys >> 32) as u32;
        (*prdt).dbc = 511;

        let fis = (ct_phys + hhdm) as *mut FisRegH2D;
        (*fis).fis_type = 0x27;
        (*fis).pm_c = 0x80;
        (*fis).command = 0xEC;

        start_cmd(pbase);

        let mut ready = false;
        for _ in 0..1_000_000 {
            if (pbase.byte_add(PORT_TFD).read_volatile() & (TFD_BSY | TFD_DRQ)) == 0 {
                ready = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !ready { return Err("port busy timeout"); }

        fence(Ordering::SeqCst);
        pbase.byte_add(PORT_CI).write_volatile(1);

        let mut done = false;
        for _ in 0..5_000_000 {
            if (pbase.byte_add(PORT_IS).read_volatile() & IS_TFES) != 0 {
                return Err("AHCI task file error");
            }
            if (pbase.byte_add(PORT_CI).read_volatile() & 1) == 0 {
                done = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !done { return Err("AHCI DMA timeout"); }

        fence(Ordering::SeqCst);
        let words = core::slice::from_raw_parts((buf_phys + hhdm) as *const u16, 256);

        let mut model = [0u8; 40];
        let model_len = decode_ata_string(&words[27..47], &mut model);

        let mut serial_no = [0u8; 20];
        let serial_len = decode_ata_string(&words[10..20], &mut serial_no);

        let lba48 = (words[100] as u64)
            | ((words[101] as u64) << 16)
            | ((words[102] as u64) << 32)
            | ((words[103] as u64) << 48);
        let lba28 = (words[60] as u64) | ((words[61] as u64) << 16);
        let sectors = if lba48 != 0 { lba48 } else { lba28 };

        Ok((model, model_len, serial_no, serial_len, sectors))
    }
}

pub fn probe_and_identify<W: Write>(
    pci_devs: &[PciDevice],
    mem: &mut AdaptiveMemoryManager,
    hhdm: u64,
    out: &mut W,
    fb: &mut Option<&mut FbConsole>,
) {
    let mut found = 0usize;
    for d in pci_devs {
        if let Some(kind) = d.storage_kind() {
            found += 1;
            if d.subclass_id == 0x06 {
                let abar = d.read_bar(5) & !0xF;
                let _ = writeln!(out, "  [STORAGE] 00:{:02x}.{} [{:04x}:{:04x}] {} | ABAR(BAR5)={:#x} IRQ={}",
                    d.slot, d.func, d.vendor_id, d.device_id, kind, abar, d.irq_line());
                if let Some(ref mut f) = fb { let _ = writeln!(f, "STORAGE: {} @ {:#X}", kind, abar); }
                if abar != 0 {
                    pci::enable_bus_master(d);
                    let mmio = (abar as u64 + hhdm) as *mut u32;
                    unsafe {
                        let ghc = mmio.byte_add(HBA_GHC).read_volatile();
                        if (ghc & (1 << 31)) == 0 {
                            mmio.byte_add(HBA_GHC).write_volatile(ghc | (1 << 31));
                        }
                        let cap = mmio.byte_add(HBA_CAP).read_volatile();
                        let pi = mmio.byte_add(HBA_PI).read_volatile();
                        let vs = mmio.byte_add(HBA_VS).read_volatile();
                        let _ = writeln!(out, "    [AHCI]  v{}.{:02x} | ports={} slots={} dma64={} PI={:#x}",
                            (vs >> 16) & 0xFFFF, vs & 0xFFFF, (cap & 0x1F) + 1, ((cap >> 8) & 0x1F) + 1, (cap >> 31) & 1, pi);
                        for port in 0..32u32 {
                            if (pi & (1 << port)) != 0 {
                                let pbase = port_base(mmio, port);
                                if (pbase.byte_add(PORT_SSTS).read_volatile() & 0x0F) == 3 {
                                    let sig = pbase.byte_add(PORT_SIG).read_volatile();
                                    let dtype = match sig {
                                        SIG_ATA => "SATA Drive",
                                        SIG_ATAPI => "SATAPI (CD/DVD)",
                                        SIG_SEMB => "Enclosure (SEMB)",
                                        SIG_PM => "Port Multiplier",
                                        _ => "Unknown Device",
                                    };
                                    let _ = writeln!(out, "    [PORT {}] ONLINE -> {} (SIG={:#010x})", port, dtype, sig);
                                    if sig == SIG_ATA {
                                        match identify_sata_port(pbase, mem, hhdm) {
                                            Ok((model, mlen, ser, slen, sectors)) => {
                                                let m_str = core::str::from_utf8(&model[..mlen]).unwrap_or("?");
                                                let s_str = core::str::from_utf8(&ser[..slen]).unwrap_or("?");
                                                let mib = (sectors * 512) / (1024 * 1024);
                                                let _ = writeln!(out, "      [ID]  Model='{}' Serial='{}' Size={} MiB ({} sectors)",
                                                    m_str, s_str, mib, sectors);
                                                if let Some(ref mut f) = fb {
                                                    let _ = writeln!(f, "SATA {}: {} ({} MIB)", port, m_str, mib);
                                                }
                                            }
                                            Err(e) => {
                                                let _ = writeln!(out, "      [ID]  IDENTIFY failed: {}", e);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                let b0 = d.read_bar(0) & !0xF;
                let _ = writeln!(out, "  [STORAGE] 00:{:02x}.{} [{:04x}:{:04x}] {} | BAR0={:#x} IRQ={}",
                    d.slot, d.func, d.vendor_id, d.device_id, kind, b0, d.irq_line());
                if let Some(ref mut f) = fb { let _ = writeln!(f, "STORAGE: {} @ {:#X}", kind, b0); }
            }
        }
    }
    if found == 0 {
        let _ = writeln!(out, "  [STORAGE] No PCI storage controllers on Bus 0.");
    }
    let _ = writeln!(out, "  [TSFS]    ATA PIO disk online: {}", crate::hal::x86_64::ata::disk_present());
}

fn read_sector_dma(
    pbase: *mut u32,
    mem: &mut AdaptiveMemoryManager,
    hhdm: u64,
    lba: u64,
    out: &mut [u8; 512],
) -> Result<(), &'static str> {
    let clb_phys = mem.alloc_frame().ok_or("out of DMA frames (CLB)")?;
    let fb_phys = mem.alloc_frame().ok_or("out of DMA frames (FB)")?;
    let ct_phys = mem.alloc_frame().ok_or("out of DMA frames (CT)")?;
    let buf_phys = ct_phys + 0x200;

    unsafe {
        core::ptr::write_bytes((clb_phys + hhdm) as *mut u8, 0, 4096);
        core::ptr::write_bytes((fb_phys + hhdm) as *mut u8, 0, 4096);
        core::ptr::write_bytes((ct_phys + hhdm) as *mut u8, 0, 4096);

        stop_cmd(pbase);
        pbase.byte_add(PORT_CLB).write_volatile(clb_phys as u32);
        pbase.byte_add(PORT_CLBU).write_volatile((clb_phys >> 32) as u32);
        pbase.byte_add(PORT_FB).write_volatile(fb_phys as u32);
        pbase.byte_add(PORT_FBU).write_volatile((fb_phys >> 32) as u32);
        pbase.byte_add(PORT_IS).write_volatile(u32::MAX);

        let hdr = (clb_phys + hhdm) as *mut CmdHeader;
        (*hdr).flags = (core::mem::size_of::<FisRegH2D>() / 4) as u16;
        (*hdr).prdtl = 1;
        (*hdr).prdbc = 0;
        (*hdr).ctba = ct_phys as u32;
        (*hdr).ctbau = (ct_phys >> 32) as u32;

        let prdt = (ct_phys + hhdm + 0x80) as *mut PrdtEntry;
        (*prdt).dba = buf_phys as u32;
        (*prdt).dbau = (buf_phys >> 32) as u32;
        (*prdt).dbc = 511;

        let fis = (ct_phys + hhdm) as *mut FisRegH2D;
        (*fis).fis_type = 0x27;
        (*fis).pm_c = 0x80;
        (*fis).command = 0x25; // READ DMA EXT (LBA48)
        (*fis).device = 0x40;  // LBA mode
        (*fis).lba0 = (lba & 0xFF) as u8;
        (*fis).lba1 = ((lba >> 8) & 0xFF) as u8;
        (*fis).lba2 = ((lba >> 16) & 0xFF) as u8;
        (*fis).lba3 = ((lba >> 24) & 0xFF) as u8;
        (*fis).lba4 = ((lba >> 32) & 0xFF) as u8;
        (*fis).lba5 = ((lba >> 40) & 0xFF) as u8;
        (*fis).count_lo = 1;
        (*fis).count_hi = 0;

        start_cmd(pbase);

        let mut ready = false;
        for _ in 0..1_000_000 {
            if (pbase.byte_add(PORT_TFD).read_volatile() & (TFD_BSY | TFD_DRQ)) == 0 {
                ready = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !ready { return Err("port busy timeout"); }

        fence(Ordering::SeqCst);
        pbase.byte_add(PORT_CI).write_volatile(1);

        let mut done = false;
        for _ in 0..5_000_000 {
            if (pbase.byte_add(PORT_IS).read_volatile() & IS_TFES) != 0 {
                return Err("AHCI read error");
            }
            if (pbase.byte_add(PORT_CI).read_volatile() & 1) == 0 {
                done = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !done { return Err("AHCI read DMA timeout"); }

        fence(Ordering::SeqCst);
        let src = core::slice::from_raw_parts((buf_phys + hhdm) as *const u8, 512);
        out.copy_from_slice(src);
        Ok(())
    }
}

pub fn read_lba_cmd<W: Write>(
    pci_devs: &[PciDevice],
    mem: &mut AdaptiveMemoryManager,
    hhdm: u64,
    lba: u64,
    out: &mut W,
) {
    for d in pci_devs {
        if d.class_id == 0x01 && d.subclass_id == 0x06 {
            let abar = d.read_bar(5) & !0xF;
            if abar == 0 { continue; }
            pci::enable_bus_master(d);
            let mmio = (abar as u64 + hhdm) as *mut u32;
            unsafe {
                let ghc = mmio.byte_add(HBA_GHC).read_volatile();
                if (ghc & (1 << 31)) == 0 {
                    mmio.byte_add(HBA_GHC).write_volatile(ghc | (1 << 31));
                }
                let pi = mmio.byte_add(HBA_PI).read_volatile();
                for port in 0..32u32 {
                    if (pi & (1 << port)) != 0 {
                        let pbase = port_base(mmio, port);
                        if (pbase.byte_add(PORT_SSTS).read_volatile() & 0x0F) == 3
                            && pbase.byte_add(PORT_SIG).read_volatile() == SIG_ATA
                        {
                            let mut sec = [0u8; 512];
                            match read_sector_dma(pbase, mem, hhdm, lba, &mut sec) {
                                Ok(()) => {
                                    let _ = writeln!(out, "[AHCI-DMA] Read Port {} LBA {} (512 B OK):", port, lba);
                                    let _ = write!(out, "  HEX  : ");
                                    for b in &sec[..16] {
                                        let _ = write!(out, "{:02x} ", b);
                                    }
                                    let _ = writeln!(out);
                                    let _ = write!(out, "  ASCII: ");
                                    for &b in &sec[..32] {
                                        let ch = if (0x20..=0x7E).contains(&b) { b as char } else { '.' };
                                        let _ = write!(out, "{}", ch);
                                    }
                                    let _ = writeln!(out);
                                    if lba == 0 && &sec[..8] == b"TSFS0001" {
                                        let files = u32::from_le_bytes([sec[8], sec[9], sec[10], sec[11]]);
                                        let _ = writeln!(out, "  [TSFS] Verified magic TSFS0001 over SATA DMA ({} file(s))", files);
                                    }
                                    return;
                                }
                                Err(e) => {
                                    let _ = writeln!(out, "[AHCI-DMA] Port {} LBA {} failed: {}", port, lba, e);
                                    return;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let _ = writeln!(out, "[AHCI-DMA] No online SATA drive found.");
}

fn write_sector_dma(
    pbase: *mut u32,
    mem: &mut AdaptiveMemoryManager,
    hhdm: u64,
    lba: u64,
    data: &[u8; 512],
) -> Result<(), &'static str> {
    let clb_phys = mem.alloc_frame().ok_or("out of DMA frames (CLB)")?;
    let fb_phys = mem.alloc_frame().ok_or("out of DMA frames (FB)")?;
    let ct_phys = mem.alloc_frame().ok_or("out of DMA frames (CT)")?;
    let buf_phys = ct_phys + 0x200;

    unsafe {
        core::ptr::write_bytes((clb_phys + hhdm) as *mut u8, 0, 4096);
        core::ptr::write_bytes((fb_phys + hhdm) as *mut u8, 0, 4096);
        core::ptr::write_bytes((ct_phys + hhdm) as *mut u8, 0, 4096);
        core::ptr::copy_nonoverlapping(data.as_ptr(), (buf_phys + hhdm) as *mut u8, 512);

        stop_cmd(pbase);
        pbase.byte_add(PORT_CLB).write_volatile(clb_phys as u32);
        pbase.byte_add(PORT_CLBU).write_volatile((clb_phys >> 32) as u32);
        pbase.byte_add(PORT_FB).write_volatile(fb_phys as u32);
        pbase.byte_add(PORT_FBU).write_volatile((fb_phys >> 32) as u32);
        pbase.byte_add(PORT_IS).write_volatile(u32::MAX);

        let hdr = (clb_phys + hhdm) as *mut CmdHeader;
        // CFL = 5 DWORDs | W bit (bit 6 = 0x40) for Host-to-Device DMA Write
        (*hdr).flags = ((core::mem::size_of::<FisRegH2D>() / 4) as u16) | (1 << 6);
        (*hdr).prdtl = 1;
        (*hdr).prdbc = 0;
        (*hdr).ctba = ct_phys as u32;
        (*hdr).ctbau = (ct_phys >> 32) as u32;

        let prdt = (ct_phys + hhdm + 0x80) as *mut PrdtEntry;
        (*prdt).dba = buf_phys as u32;
        (*prdt).dbau = (buf_phys >> 32) as u32;
        (*prdt).dbc = 511;

        let fis = (ct_phys + hhdm) as *mut FisRegH2D;
        (*fis).fis_type = 0x27;
        (*fis).pm_c = 0x80;
        (*fis).command = 0x35; // WRITE DMA EXT (LBA48)
        (*fis).device = 0x40;  // LBA mode
        (*fis).lba0 = (lba & 0xFF) as u8;
        (*fis).lba1 = ((lba >> 8) & 0xFF) as u8;
        (*fis).lba2 = ((lba >> 16) & 0xFF) as u8;
        (*fis).lba3 = ((lba >> 24) & 0xFF) as u8;
        (*fis).lba4 = ((lba >> 32) & 0xFF) as u8;
        (*fis).lba5 = ((lba >> 40) & 0xFF) as u8;
        (*fis).count_lo = 1;
        (*fis).count_hi = 0;

        start_cmd(pbase);

        let mut ready = false;
        for _ in 0..1_000_000 {
            if (pbase.byte_add(PORT_TFD).read_volatile() & (TFD_BSY | TFD_DRQ)) == 0 {
                ready = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !ready { return Err("port busy timeout"); }

        fence(Ordering::SeqCst);
        pbase.byte_add(PORT_CI).write_volatile(1);

        let mut done = false;
        for _ in 0..5_000_000 {
            if (pbase.byte_add(PORT_IS).read_volatile() & IS_TFES) != 0 {
                return Err("AHCI write error");
            }
            if (pbase.byte_add(PORT_CI).read_volatile() & 1) == 0 {
                done = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !done { return Err("AHCI write DMA timeout"); }

        fence(Ordering::SeqCst);
        Ok(())
    }
}

pub fn write_lba_cmd<W: Write>(
    pci_devs: &[PciDevice],
    mem: &mut AdaptiveMemoryManager,
    hhdm: u64,
    lba: u64,
    text: &str,
    out: &mut W,
) {
    if crate::hal::STORAGE_READ_ONLY_ENFORCED {
        let _ = writeln!(out, "[AHCI] BLOCKED: read-only storage enforced (LBA {})", lba);
        return;
    }
    let mut sec = [0u8; 512];
    let bytes = text.as_bytes();
    let n = bytes.len().min(512);
    sec[..n].copy_from_slice(&bytes[..n]);

    for d in pci_devs {
        if d.class_id == 0x01 && d.subclass_id == 0x06 {
            let abar = d.read_bar(5) & !0xF;
            if abar == 0 { continue; }
            pci::enable_bus_master(d);
            let mmio = (abar as u64 + hhdm) as *mut u32;
            unsafe {
                let ghc = mmio.byte_add(HBA_GHC).read_volatile();
                if (ghc & (1 << 31)) == 0 {
                    mmio.byte_add(HBA_GHC).write_volatile(ghc | (1 << 31));
                }
                let pi = mmio.byte_add(HBA_PI).read_volatile();
                for port in 0..32u32 {
                    if (pi & (1 << port)) != 0 {
                        let pbase = port_base(mmio, port);
                        if (pbase.byte_add(PORT_SSTS).read_volatile() & 0x0F) == 3
                            && pbase.byte_add(PORT_SIG).read_volatile() == SIG_ATA
                        {
                            match write_sector_dma(pbase, mem, hhdm, lba, &sec) {
                                Ok(()) => {
                                    let _ = writeln!(out, "[AHCI-DMA] Wrote Port {} LBA {} ({} B OK)", port, lba, n);
                                    return;
                                }
                                Err(e) => {
                                    let _ = writeln!(out, "[AHCI-DMA] Write Port {} LBA {} failed: {}", port, lba, e);
                                    return;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let _ = writeln!(out, "[AHCI-DMA] No online SATA drive found.");
}

#[derive(Copy, Clone)]
pub struct AhciDisk {
    pub pbase: *mut u32,
    pub hhdm: u64,
    pub clb_phys: u64,
    pub fb_phys: u64,
    pub ct_phys: u64,
}

impl AhciDisk {
    pub fn open_first(
        pci_devs: &[PciDevice],
        mem: &mut AdaptiveMemoryManager,
        hhdm: u64,
    ) -> Option<Self> {
        for d in pci_devs {
            if d.class_id == 0x01 && d.subclass_id == 0x06 {
                let abar = d.read_bar(5) & !0xF;
                if abar == 0 { continue; }
                pci::enable_bus_master(d);
                let mmio = (abar as u64 + hhdm) as *mut u32;
                unsafe {
                    let ghc = mmio.byte_add(HBA_GHC).read_volatile();
                    if (ghc & (1 << 31)) == 0 {
                        mmio.byte_add(HBA_GHC).write_volatile(ghc | (1 << 31));
                    }
                    let pi = mmio.byte_add(HBA_PI).read_volatile();
                    for port in 0..32u32 {
                        if (pi & (1 << port)) != 0 {
                            let pbase = port_base(mmio, port);
                            if (pbase.byte_add(PORT_SSTS).read_volatile() & 0x0F) == 3
                                && pbase.byte_add(PORT_SIG).read_volatile() == SIG_ATA
                            {
                                let clb_phys = mem.alloc_frame()?;
                                let fb_phys = mem.alloc_frame()?;
                                let ct_phys = mem.alloc_frame()?;
                                return Some(Self { pbase, hhdm, clb_phys, fb_phys, ct_phys });
                            }
                        }
                    }
                }
            }
        }
        None
    }

    pub fn read_sector(&self, lba: u64, out: &mut [u8; 512]) -> bool {
        let buf_phys = self.ct_phys + 0x200;
        unsafe {
            core::ptr::write_bytes((self.clb_phys + self.hhdm) as *mut u8, 0, 4096);
            core::ptr::write_bytes((self.fb_phys + self.hhdm) as *mut u8, 0, 4096);
            core::ptr::write_bytes((self.ct_phys + self.hhdm) as *mut u8, 0, 4096);
            stop_cmd(self.pbase);
            self.pbase.byte_add(PORT_CLB).write_volatile(self.clb_phys as u32);
            self.pbase.byte_add(PORT_CLBU).write_volatile((self.clb_phys >> 32) as u32);
            self.pbase.byte_add(PORT_FB).write_volatile(self.fb_phys as u32);
            self.pbase.byte_add(PORT_FBU).write_volatile((self.fb_phys >> 32) as u32);
            self.pbase.byte_add(PORT_IS).write_volatile(u32::MAX);

            let hdr = (self.clb_phys + self.hhdm) as *mut CmdHeader;
            (*hdr).flags = (core::mem::size_of::<FisRegH2D>() / 4) as u16;
            (*hdr).prdtl = 1;
            (*hdr).prdbc = 0;
            (*hdr).ctba = self.ct_phys as u32;
            (*hdr).ctbau = (self.ct_phys >> 32) as u32;

            let prdt = (self.ct_phys + self.hhdm + 0x80) as *mut PrdtEntry;
            (*prdt).dba = buf_phys as u32;
            (*prdt).dbau = (buf_phys >> 32) as u32;
            (*prdt).dbc = 511;

            let fis = (self.ct_phys + self.hhdm) as *mut FisRegH2D;
            (*fis).fis_type = 0x27;
            (*fis).pm_c = 0x80;
            (*fis).command = 0x25;
            (*fis).device = 0x40;
            (*fis).lba0 = (lba & 0xFF) as u8;
            (*fis).lba1 = ((lba >> 8) & 0xFF) as u8;
            (*fis).lba2 = ((lba >> 16) & 0xFF) as u8;
            (*fis).lba3 = ((lba >> 24) & 0xFF) as u8;
            (*fis).lba4 = ((lba >> 32) & 0xFF) as u8;
            (*fis).lba5 = ((lba >> 40) & 0xFF) as u8;
            (*fis).count_lo = 1;

            start_cmd(self.pbase);
            for _ in 0..1_000_000 {
                if (self.pbase.byte_add(PORT_TFD).read_volatile() & (TFD_BSY | TFD_DRQ)) == 0 { break; }
                core::hint::spin_loop();
            }
            fence(Ordering::SeqCst);
            self.pbase.byte_add(PORT_CI).write_volatile(1);
            for _ in 0..5_000_000 {
                if (self.pbase.byte_add(PORT_IS).read_volatile() & IS_TFES) != 0 { return false; }
                if (self.pbase.byte_add(PORT_CI).read_volatile() & 1) == 0 {
                    fence(Ordering::SeqCst);
                    let src = core::slice::from_raw_parts((buf_phys + self.hhdm) as *const u8, 512);
                    out.copy_from_slice(src);
                    return true;
                }
                core::hint::spin_loop();
            }
            false
        }
    }

    pub fn write_sector(&self, lba: u64, data: &[u8; 512]) -> bool {
        if crate::hal::STORAGE_READ_ONLY_ENFORCED {
            return false;
        }
        let buf_phys = self.ct_phys + 0x200;
        unsafe {
            core::ptr::write_bytes((self.clb_phys + self.hhdm) as *mut u8, 0, 4096);
            core::ptr::write_bytes((self.fb_phys + self.hhdm) as *mut u8, 0, 4096);
            core::ptr::write_bytes((self.ct_phys + self.hhdm) as *mut u8, 0, 4096);
            core::ptr::copy_nonoverlapping(data.as_ptr(), (buf_phys + self.hhdm) as *mut u8, 512);
            stop_cmd(self.pbase);
            self.pbase.byte_add(PORT_CLB).write_volatile(self.clb_phys as u32);
            self.pbase.byte_add(PORT_CLBU).write_volatile((self.clb_phys >> 32) as u32);
            self.pbase.byte_add(PORT_FB).write_volatile(self.fb_phys as u32);
            self.pbase.byte_add(PORT_FBU).write_volatile((self.fb_phys >> 32) as u32);
            self.pbase.byte_add(PORT_IS).write_volatile(u32::MAX);

            let hdr = (self.clb_phys + self.hhdm) as *mut CmdHeader;
            (*hdr).flags = ((core::mem::size_of::<FisRegH2D>() / 4) as u16) | (1 << 6);
            (*hdr).prdtl = 1;
            (*hdr).prdbc = 0;
            (*hdr).ctba = self.ct_phys as u32;
            (*hdr).ctbau = (self.ct_phys >> 32) as u32;

            let prdt = (self.ct_phys + self.hhdm + 0x80) as *mut PrdtEntry;
            (*prdt).dba = buf_phys as u32;
            (*prdt).dbau = (buf_phys >> 32) as u32;
            (*prdt).dbc = 511;

            let fis = (self.ct_phys + self.hhdm) as *mut FisRegH2D;
            (*fis).fis_type = 0x27;
            (*fis).pm_c = 0x80;
            (*fis).command = 0x35;
            (*fis).device = 0x40;
            (*fis).lba0 = (lba & 0xFF) as u8;
            (*fis).lba1 = ((lba >> 8) & 0xFF) as u8;
            (*fis).lba2 = ((lba >> 16) & 0xFF) as u8;
            (*fis).lba3 = ((lba >> 24) & 0xFF) as u8;
            (*fis).lba4 = ((lba >> 32) & 0xFF) as u8;
            (*fis).lba5 = ((lba >> 40) & 0xFF) as u8;
            (*fis).count_lo = 1;

            start_cmd(self.pbase);
            for _ in 0..1_000_000 {
                if (self.pbase.byte_add(PORT_TFD).read_volatile() & (TFD_BSY | TFD_DRQ)) == 0 { break; }
                core::hint::spin_loop();
            }
            fence(Ordering::SeqCst);
            self.pbase.byte_add(PORT_CI).write_volatile(1);
            for _ in 0..5_000_000 {
                if (self.pbase.byte_add(PORT_IS).read_volatile() & IS_TFES) != 0 { return false; }
                if (self.pbase.byte_add(PORT_CI).read_volatile() & 1) == 0 {
                    fence(Ordering::SeqCst);
                    return true;
                }
                core::hint::spin_loop();
            }
            false
        }
    }
}

/// AHCI SATA Register Host-to-Device FIS type & strictly read-only ATA opcodes.
pub const FIS_TYPE_REG_H2D: u8 = 0x27;
pub const ATA_CMD_READ_DMA_EXT: u8 = 0x25;
pub const ATA_CMD_IDENTIFY: u8 = 0xEC;

/// Guard ensuring only read-only ATA commands are permitted (`READ_DMA_EXT`, `IDENTIFY`).
pub fn is_allowed_readonly_ata_cmd(cmd: u8) -> bool {
    matches!(cmd, ATA_CMD_READ_DMA_EXT | ATA_CMD_IDENTIFY)
}

/// Encodes a 20-byte SATA Register Host-to-Device (H2D) FIS for read-only commands.
pub fn encode_h2d_readonly_fis(cmd: u8, lba: u64, sector_count: u16) -> Option<[u8; 20]> {
    if !is_allowed_readonly_ata_cmd(cmd) || lba > 0x0000_FFFF_FFFF_FFFF {
        return None;
    }
    let mut fis = [0u8; 20];
    fis[0] = FIS_TYPE_REG_H2D;
    fis[1] = 0x80; // Command register update (C=1)
    fis[2] = cmd;
    fis[4] = (lba & 0xFF) as u8;
    fis[5] = ((lba >> 8) & 0xFF) as u8;
    fis[6] = ((lba >> 16) & 0xFF) as u8;
    fis[7] = if cmd == ATA_CMD_READ_DMA_EXT { 1 << 6 } else { 0 }; // LBA mode
    fis[8] = ((lba >> 24) & 0xFF) as u8;
    fis[9] = ((lba >> 32) & 0xFF) as u8;
    fis[10] = ((lba >> 40) & 0xFF) as u8;
    fis[12] = (sector_count & 0xFF) as u8;
    fis[13] = ((sector_count >> 8) & 0xFF) as u8;
    Some(fis)
}

/// Encodes a 16-byte AHCI Physical Region Descriptor Table (PRDT) entry.
pub fn encode_prdt_entry(phys_addr: u64, byte_count: u32, irq_on_completion: bool) -> Option<[u8; 16]> {
    if (phys_addr & 1) != 0 || byte_count == 0 || byte_count > 4_194_304 {
        return None;
    }
    let mut prdt = [0u8; 16];
    let dba = (phys_addr & 0xFFFF_FFFF) as u32;
    let dbau = (phys_addr >> 32) as u32;
    let mut dbc = (byte_count - 1) & 0x003F_FFFF;
    if irq_on_completion {
        dbc |= 1 << 31;
    }
    prdt[0..4].copy_from_slice(&dba.to_le_bytes());
    prdt[4..8].copy_from_slice(&dbau.to_le_bytes());
    prdt[12..16].copy_from_slice(&dbc.to_le_bytes());
    Some(prdt)
}

/// Self-test for strictly read-only AHCI H2D FIS encoding, write-opcode guard & PRDT ABI.
pub fn ahci_ro_abi_self_test() -> bool {
    let ok_read = encode_h2d_readonly_fis(ATA_CMD_READ_DMA_EXT, 0x0001_0203_0405, 8)
        .map(|f| {
            f[0] == FIS_TYPE_REG_H2D
                && f[1] == 0x80
                && f[2] == ATA_CMD_READ_DMA_EXT
                && f[4] == 0x05
                && f[5] == 0x04
                && f[6] == 0x03
                && f[7] == 0x40
                && f[8] == 0x02
                && f[9] == 0x01
                && f[12] == 8
        })
        .unwrap_or(false);

    let ok_id = encode_h2d_readonly_fis(ATA_CMD_IDENTIFY, 0, 0).is_some();
    // Strictly block WRITE_DMA_EXT (0x35) & WRITE_DMA (0x30)
    let ok_write_blocked = encode_h2d_readonly_fis(0x35, 0, 1).is_none()
        && encode_h2d_readonly_fis(0x30, 0, 1).is_none();

    let ok_prdt = encode_prdt_entry(0x0010_0000, 4096, true)
        .map(|p| {
            u32::from_le_bytes([p[0], p[1], p[2], p[3]]) == 0x0010_0000
                && u32::from_le_bytes([p[12], p[13], p[14], p[15]]) == ((1 << 31) | 4095)
        })
        .unwrap_or(false);
    let ok_prdt_guard = encode_prdt_entry(0x0010_0001, 512, false).is_none()
        && encode_prdt_entry(0x0010_0000, 0, false).is_none();

    ok_read && ok_id && ok_write_blocked && ok_prdt && ok_prdt_guard
}


/// Builds a strictly read-only AHCI command pair `(h2d_fis, prdt_entry)` for
/// `ATA_CMD_READ_DMA_EXT`, enforcing `STORAGE_READ_ONLY_ENFORCED`, bounded sector
/// count (`1..=128`), and valid DMA buffer alignment.
pub fn ahci_build_ro_cmd_packet(
    lba: u64,
    sector_count: u16,
    prdt_phys: u64,
) -> Option<([u8; 20], [u8; 16])> {
    if !crate::hal::STORAGE_READ_ONLY_ENFORCED {
        return None;
    }
    if !is_allowed_readonly_ata_cmd(ATA_CMD_READ_DMA_EXT) {
        return None;
    }
    if sector_count == 0 || sector_count > 128 || prdt_phys == 0 || (prdt_phys & 1) != 0 {
        return None;
    }
    let byte_count = (sector_count as u32).checked_mul(512)?;
    let fis = encode_h2d_readonly_fis(ATA_CMD_READ_DMA_EXT, lba, sector_count)?;
    let prdt = encode_prdt_entry(prdt_phys, byte_count, true)?;
    Some((fis, prdt))
}

pub fn ahci_ro_packet_self_test() -> bool {
    let Some((fis, prdt)) = ahci_build_ro_cmd_packet(2048, 4, 0x0040_0000) else {
        return false;
    };
    let ok_fis = fis[0] == FIS_TYPE_REG_H2D && fis[2] == ATA_CMD_READ_DMA_EXT;
    let ok_prdt = prdt[0..4] == 0x0040_0000u32.to_le_bytes();
    let bad_zero = ahci_build_ro_cmd_packet(2048, 0, 0x0040_0000).is_none();
    let bad_big = ahci_build_ro_cmd_packet(2048, 129, 0x0040_0000).is_none();
    let bad_null = ahci_build_ro_cmd_packet(2048, 1, 0).is_none();
    let bad_align = ahci_build_ro_cmd_packet(2048, 1, 0x0040_0001).is_none();
    let write_blocked = !is_allowed_readonly_ata_cmd(0x35) && !is_allowed_readonly_ata_cmd(0x30);
    ok_fis && ok_prdt && bad_zero && bad_big && bad_null && bad_align && write_blocked
}


/// Returns `true` when AHCI port `SSTS` reports device present + active PHY link
/// (`DET == 0x3`, `IPM == 0x1`) and `sig` matches `SIG_ATA`.
pub fn ahci_port_has_sata_device(ssts: u32, sig: u32) -> bool {
    let det = ssts & 0x0F;
    let ipm = (ssts >> 8) & 0x0F;
    det == 0x03 && ipm == 0x01 && sig == SIG_ATA
}

pub fn ahci_sata_link_self_test() -> bool {
    let active_sata = (0x01 << 8) | 0x03;
    let no_dev = (0x01 << 8) | 0x00;
    ahci_port_has_sata_device(active_sata, SIG_ATA)
        && !ahci_port_has_sata_device(active_sata, SIG_ATAPI)
        && !ahci_port_has_sata_device(no_dev, SIG_ATA)
}


/// Returns `true` when `port` (`0..32`) is marked implemented in the HBA `PI` bitmask.
pub fn ahci_port_bit_is_implemented(pi_mask: u32, port: u8) -> bool {
    port < 32 && (pi_mask & (1u32 << port)) != 0
}

pub fn ahci_port_mask_self_test() -> bool {
    ahci_port_bit_is_implemented(0b0000_0101, 0)
        && ahci_port_bit_is_implemented(0b0000_0101, 2)
        && !ahci_port_bit_is_implemented(0b0000_0101, 1)
        && !ahci_port_bit_is_implemented(0xFFFF_FFFF, 32)
}


/// Returns `true` for the standard AHCI SATA drive signature (`0x0000_0101`).
pub fn ahci_sata_sig_is_ata(sig: u32) -> bool {
    sig == 0x0000_0101
}

pub fn ahci_sata_sig_self_test() -> bool {
    ahci_sata_sig_is_ata(0x0000_0101)
        && !ahci_sata_sig_is_ata(0xEB14_0101)
        && !ahci_sata_sig_is_ata(0xC33C_0101)
        && !ahci_sata_sig_is_ata(0)
}


/// Returns `true` when `slot` is a valid AHCI command list slot index (`0..32`).
pub fn ahci_is_port_slot_valid(slot: u8) -> bool {
    slot < 32
}

pub fn ahci_cmd_slot_self_test() -> bool {
    ahci_is_port_slot_valid(0)
        && ahci_is_port_slot_valid(31)
        && !ahci_is_port_slot_valid(32)
        && !ahci_is_port_slot_valid(255)
}
