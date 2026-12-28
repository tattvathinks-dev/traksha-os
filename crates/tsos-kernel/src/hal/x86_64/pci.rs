use core::arch::asm;

const PCI_CONFIG_ADDR: u16 = 0xCF8;
const PCI_CONFIG_DATA: u16 = 0xCFC;

#[inline]
unsafe fn outl(port: u16, val: u32) {
    asm!("out dx, eax", in("dx") port, in("eax") val, options(nomem, nostack, preserves_flags));
}

#[inline]
unsafe fn inl(port: u16) -> u32 {
    let val: u32;
    asm!("in eax, dx", out("eax") val, in("dx") port, options(nomem, nostack, preserves_flags));
    val
}

pub fn read_u32(bus: u8, slot: u8, func: u8, offset: u8) -> u32 {
    let addr: u32 = (1u32 << 31)
        | ((bus as u32) << 16)
        | ((slot as u32) << 11)
        | ((func as u32) << 8)
        | ((offset as u32) & 0xFC);
    unsafe {
        outl(PCI_CONFIG_ADDR, addr);
        inl(PCI_CONFIG_DATA)
    }
}

pub fn write_u32(bus: u8, slot: u8, func: u8, offset: u8, val: u32) {
    let addr: u32 = (1u32 << 31)
        | ((bus as u32) << 16)
        | ((slot as u32) << 11)
        | ((func as u32) << 8)
        | ((offset as u32) & 0xFC);
    unsafe {
        outl(PCI_CONFIG_ADDR, addr);
        outl(PCI_CONFIG_DATA, val);
    }
}

pub fn enable_bus_master(dev: &PciDevice) {
    let cmd = read_u32(dev.bus, dev.slot, dev.func, 0x04);
    write_u32(dev.bus, dev.slot, dev.func, 0x04, cmd | 0x05); // I/O Space + Bus Master
}

#[derive(Copy, Clone)]
pub struct PciDevice {
    pub bus: u8,
    pub slot: u8,
    pub func: u8,
    pub vendor_id: u16,
    pub device_id: u16,
    pub class_id: u8,
    pub subclass_id: u8,
    pub bar0: u32,
}

impl PciDevice {
    pub fn read_bar(&self, index: u8) -> u32 {
        read_u32(self.bus, self.slot, self.func, 0x10 + (index * 4))
    }

    /// Spec-accurate PCI BAR decoder (32-bit vs 64-bit memory BAR; skips I/O BARs).
    pub fn read_bar64(&self, index: u8) -> u64 {
        let raw = self.read_bar(index);
        if (raw & 1) != 0 {
            return 0; // I/O space BAR
        }
        let lo = (raw & !0xF) as u64;
        if (raw & 0x6) == 0x4 {
            let hi = self.read_bar(index + 1) as u64;
            lo | (hi << 32)
        } else {
            lo
        }
    }

    /// Returns `true` when this device is an Intel LPSS or generic class `0x0C/0x80` I2C-HID bus controller.
    pub fn is_i2c_hid_controller(&self) -> bool {
        matches!(
            (self.vendor_id, self.device_id),
            (0x8086, 0xA0E8) | (0x8086, 0xA0E9) | (0x8086, 0x51E8) | (0x8086, 0x51E9)
        ) || (self.class_id == 0x0C && self.subclass_id == 0x80)
    }

    /// Returns PCI Programming Interface byte (offset 0x09) — e.g. 0x30 for xHCI, 0x40 for USB4 NHI.
    pub fn prog_if(&self) -> u8 {
        ((read_u32(self.bus, self.slot, self.func, 0x08) >> 8) & 0xFF) as u8
    }

    pub fn irq_line(&self) -> u8 {
        (read_u32(self.bus, self.slot, self.func, 0x3C) & 0xFF) as u8
    }

    /// Walks the PCI capability list (bounded) to detect MSI (0x05) and MSI-X (0x11).
    pub fn msi_caps(&self) -> (bool, bool) {
        let status = (read_u32(self.bus, self.slot, self.func, 0x04) >> 16) & 0xFFFF;
        if (status & 0x0010) == 0 {
            return (false, false);
        }
        let mut ptr = (read_u32(self.bus, self.slot, self.func, 0x34) & 0xFC) as u8;
        let (mut has_msi, mut has_msix) = (false, false);
        for _ in 0..48 {
            if ptr < 0x40 {
                break;
            }
            let cap = read_u32(self.bus, self.slot, self.func, ptr);
            let cap_id = (cap & 0xFF) as u8;
            let next = ((cap >> 8) & 0xFC) as u8;
            if cap_id == 0x05 {
                has_msi = true;
            } else if cap_id == 0x11 {
                has_msix = true;
            }
            if next == 0 || next == ptr {
                break;
            }
            ptr = next;
        }
        (has_msi, has_msix)
    }

    pub fn irq_mode_label(&self) -> &'static str {
        match self.msi_caps() {
            (true, true) => "MSI/MSI-X",
            (false, true) => "MSI-X",
            (true, false) => "MSI",
            (false, false) => {
                if self.irq_line() == 255 {
                    "NONE"
                } else {
                    "PIC"
                }
            }
        }
    }

    pub fn storage_kind(&self) -> Option<&'static str> {
        if self.class_id != 0x01 {
            return None;
        }
        Some(match self.subclass_id {
            0x01 => "IDE / Legacy ATA",
            0x06 => "AHCI SATA",
            0x08 => "NVMe SSD",
            0x07 => "SAS",
            _ => "Mass Storage",
        })
    }

    pub fn label(&self) -> &'static str {
        match (self.vendor_id, self.device_id) {
            (0x8086, 0x1237) => "Intel 440FX Host Bridge",
            (0x8086, 0x7000) => "Intel PIIX3 ISA Bridge",
            (0x8086, 0x7010) => "Intel PIIX3 IDE Controller",
            (0x8086, 0x7113) => "Intel PIIX4 ACPI Power",
            (0x1234, 0x1111) => "QEMU Bochs VGA Display",
            (0x1AF4, 0x1000) | (0x1AF4, 0x1041) => "VirtIO Network Adapter",
            (0x8086, 0x100E) => "Intel e1000 Gigabit NIC",
            (0x8086, 0x9A49) => "Intel Iris Xe Graphics",
            (0x8086, 0xA0ED) => "Intel USB 3.1 xHCI",
            (0x8086, 0xA0F0) => "Intel Wi-Fi 6 AX201",
            (0x8086, 0xA0E8) | (0x8086, 0xA0E9) | (0x8086, 0x51E8) | (0x8086, 0x51E9) => "Intel LPSS I2C (HID)",
            _ => match (self.class_id, self.subclass_id) {
                (0x01, 0x06) => "AHCI SATA Controller",
                (0x01, 0x08) => "NVMe SSD Controller",
                (0x01, _) => "Storage Controller",
                (0x02, 0x00) => crate::net::nic_model_name(self.vendor_id, self.device_id),
                (0x02, 0x80) => "Wi-Fi / Wireless Adapter",
                (0x02, _) => "Network Controller",
                (0x03, _) => "Display Controller",
                (0x04, 0x03) => "HD Audio Controller",
                (0x06, _) => "PCI Bridge",
                (0x0C, 0x03) => "USB Controller (EHCI/xHCI)",
                (0x0C, 0x80) if self.is_i2c_hid_controller() => "Serial Bus (I2C-HID / LPSS)",
                _ => "PCI Device",
            },
        }
    }
}

#[allow(dead_code)]
pub fn scan_bus0(out: &mut [PciDevice; 16]) -> usize {
    let mut count = 0;
    for slot in 0..32u8 {
        let hdr = read_u32(0, slot, 0, 0x0C);
        let max_funcs: u8 = if ((hdr >> 16) & 0x80) != 0 { 8 } else { 1 };
        for func in 0..max_funcs {
            let id = read_u32(0, slot, func, 0x00);
            let vendor_id = (id & 0xFFFF) as u16;
            if vendor_id == 0xFFFF {
                continue;
            }
            let device_id = ((id >> 16) & 0xFFFF) as u16;
            let class_reg = read_u32(0, slot, func, 0x08);
            let class_id = ((class_reg >> 24) & 0xFF) as u8;
            let subclass_id = ((class_reg >> 16) & 0xFF) as u8;
            let bar0 = read_u32(0, slot, func, 0x10);

            if count < out.len() {
                out[count] = PciDevice {
                    bus: 0,
                    slot,
                    func,
                    vendor_id,
                    device_id,
                    class_id,
                    subclass_id,
                    bar0,
                };
                count += 1;
            }
        }
    }
    count
}

fn scan_bus_recursive(bus: u8, out: &mut [PciDevice], count: &mut usize, visited: &mut [bool; 256]) {
    if visited[bus as usize] {
        return;
    }
    visited[bus as usize] = true;

    for slot in 0..32u8 {
        let hdr = read_u32(bus, slot, 0, 0x0C);
        let max_funcs: u8 = if ((hdr >> 16) & 0x80) != 0 { 8 } else { 1 };
        for func in 0..max_funcs {
            let id = read_u32(bus, slot, func, 0x00);
            let vendor_id = (id & 0xFFFF) as u16;
            if vendor_id == 0xFFFF {
                continue;
            }
            let device_id = ((id >> 16) & 0xFFFF) as u16;
            let class_reg = read_u32(bus, slot, func, 0x08);
            let class_id = ((class_reg >> 24) & 0xFF) as u8;
            let subclass_id = ((class_reg >> 16) & 0xFF) as u8;
            let bar0 = read_u32(bus, slot, func, 0x10);

            if *count < out.len() {
                out[*count] = PciDevice {
                    bus,
                    slot,
                    func,
                    vendor_id,
                    device_id,
                    class_id,
                    subclass_id,
                    bar0,
                };
                *count += 1;
            }

            // Follow PCI-to-PCI bridges (class 0x06, subclass 0x04)
            if class_id == 0x06 && subclass_id == 0x04 {
                let buses = read_u32(bus, slot, func, 0x18);
                let secondary = ((buses >> 8) & 0xFF) as u8;
                if secondary != 0 && secondary != bus {
                    scan_bus_recursive(secondary, out, count, visited);
                }
            }
        }
    }
}

pub fn scan_all(out: &mut [PciDevice]) -> usize {
    let mut count = 0usize;
    let mut visited = [false; 256];
    scan_bus_recursive(0, out, &mut count, &mut visited);
    count
}

/// Standard PCI capability IDs.
pub const PCI_CAP_ID_PM: u8 = 0x01;
pub const PCI_CAP_ID_MSI: u8 = 0x05;
pub const PCI_CAP_ID_PCIE: u8 = 0x10;
pub const PCI_CAP_ID_MSIX: u8 = 0x11;

/// Parsed PCI MSI capability metadata (Capability ID `0x05`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PciMsiMeta {
    pub offset: u8,
    pub is_64bit: bool,
    pub per_vec_mask: bool,
    pub max_vectors: u8,
}

/// Walks a 256-byte PCI config space capability list with cycle & bounds guards.
pub fn find_pci_capability(cfg: &[u8], target_id: u8) -> Option<u8> {
    if cfg.len() < 0x40 {
        return None;
    }
    let status = u16::from_le_bytes([cfg[0x06], cfg[0x07]]);
    if (status & 0x0010) == 0 {
        return None; // Capabilities List bit not set
    }
    let mut ptr = cfg[0x34] & 0xFC;
    let mut hops = 0u8;
    while ptr >= 0x40 && (ptr as usize) + 2 <= cfg.len() && hops < 48 {
        let cap_id = cfg[ptr as usize];
        if cap_id == target_id {
            return Some(ptr);
        }
        let next = cfg[(ptr as usize) + 1] & 0xFC;
        if next == 0 || next == ptr {
            break;
        }
        ptr = next;
        hops += 1;
    }
    None
}

/// Parses MSI capability fields (`64-bit`, `per-vector masking`, `Multiple Message Capable`).
pub fn parse_pci_msi(cfg: &[u8]) -> Option<PciMsiMeta> {
    let off = find_pci_capability(cfg, PCI_CAP_ID_MSI)?;
    let o = off as usize;
    if o + 4 > cfg.len() {
        return None;
    }
    let msg_ctrl = u16::from_le_bytes([cfg[o + 2], cfg[o + 3]]);
    let mmc = ((msg_ctrl >> 1) & 0x07) as u8;
    let max_vectors = if mmc <= 5 { 1u8 << mmc } else { 32 };
    Some(PciMsiMeta {
        offset: off,
        is_64bit: (msg_ctrl & (1 << 7)) != 0,
        per_vec_mask: (msg_ctrl & (1 << 8)) != 0,
        max_vectors,
    })
}

/// Self-test for PCI capability chain walking, MSI decoding & self-loop guard.
pub fn pci_msi_abi_self_test() -> bool {
    let mut cfg = [0u8; 256];
    // Status register bit 4 (Capabilities List)
    cfg[0x06..0x08].copy_from_slice(&0x0010u16.to_le_bytes());
    cfg[0x34] = 0x40;
    // Cap @ 0x40: Power Management (0x01) -> next 0x50
    cfg[0x40] = PCI_CAP_ID_PM;
    cfg[0x41] = 0x50;
    // Cap @ 0x50: MSI (0x05) -> end (0x00), ctrl = 64-bit (bit 7) | PVM (bit 8) | MMC=2 (4 vecs)
    cfg[0x50] = PCI_CAP_ID_MSI;
    cfg[0x51] = 0x00;
    let ctrl: u16 = (1 << 7) | (1 << 8) | (2 << 1);
    cfg[0x52..0x54].copy_from_slice(&ctrl.to_le_bytes());

    let ok_valid = find_pci_capability(&cfg, PCI_CAP_ID_MSIX).is_none()
        && parse_pci_msi(&cfg)
            .map(|m| m.offset == 0x50 && m.is_64bit && m.per_vec_mask && m.max_vectors == 4)
            .unwrap_or(false);

    // Cycle guard: 0x40 -> 0x40
    let mut looped = [0u8; 256];
    looped[0x06..0x08].copy_from_slice(&0x0010u16.to_le_bytes());
    looped[0x34] = 0x40;
    looped[0x40] = PCI_CAP_ID_PM;
    looped[0x41] = 0x40;
    let ok_guard = find_pci_capability(&looped, PCI_CAP_ID_MSI).is_none();

    ok_valid && ok_guard
}

/// Parsed PCI MSI-X capability metadata (Capability ID `0x11`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PciMsixMeta {
    pub offset: u8,
    pub table_size: u16,
    pub table_bir: u8,
    pub table_offset: u32,
    pub pba_bir: u8,
    pub pba_offset: u32,
}

/// Parses MSI-X table count, BAR Indicator Registers (BIR), and Table/PBA offsets.
pub fn parse_pci_msix(cfg: &[u8]) -> Option<PciMsixMeta> {
    let off = find_pci_capability(cfg, PCI_CAP_ID_MSIX)?;
    let o = off as usize;
    if o + 12 > cfg.len() {
        return None;
    }
    let ctrl = u16::from_le_bytes([cfg[o + 2], cfg[o + 3]]);
    let table_raw = u32::from_le_bytes([cfg[o + 4], cfg[o + 5], cfg[o + 6], cfg[o + 7]]);
    let pba_raw = u32::from_le_bytes([cfg[o + 8], cfg[o + 9], cfg[o + 10], cfg[o + 11]]);
    let table_bir = (table_raw & 0x07) as u8;
    let pba_bir = (pba_raw & 0x07) as u8;
    if table_bir > 5 || pba_bir > 5 {
        return None;
    }
    Some(PciMsixMeta {
        offset: off,
        table_size: (ctrl & 0x07FF) + 1,
        table_bir,
        table_offset: table_raw & !0x07,
        pba_bir,
        pba_offset: pba_raw & !0x07,
    })
}

/// Returns `(cap_version, device_port_type)` from a PCIe capability (`0x10`).
pub fn parse_pci_pcie_cap(cfg: &[u8]) -> Option<(u8, u8)> {
    let off = find_pci_capability(cfg, PCI_CAP_ID_PCIE)?;
    let o = off as usize;
    if o + 4 > cfg.len() {
        return None;
    }
    let pcie_cap = u16::from_le_bytes([cfg[o + 2], cfg[o + 3]]);
    Some(((pcie_cap & 0x0F) as u8, ((pcie_cap >> 4) & 0x0F) as u8))
}

/// Self-test for MSI-X Table/PBA locator, PCIe cap decoder & invalid-BIR guard.
pub fn pci_msix_abi_self_test() -> bool {
    let mut cfg = [0u8; 256];
    cfg[0x06..0x08].copy_from_slice(&0x0010u16.to_le_bytes());
    cfg[0x34] = 0x40;
    // Cap @ 0x40: PCIe (0x10) -> next 0x60, version=2, endpoint type=0
    cfg[0x40] = PCI_CAP_ID_PCIE;
    cfg[0x41] = 0x60;
    cfg[0x42..0x44].copy_from_slice(&0x0002u16.to_le_bytes());
    // Cap @ 0x60: MSI-X (0x11) -> end, 8 entries (raw=7), Table BIR=4 @ 0x2000, PBA BIR=4 @ 0x3000
    cfg[0x60] = PCI_CAP_ID_MSIX;
    cfg[0x61] = 0x00;
    cfg[0x62..0x64].copy_from_slice(&0x0007u16.to_le_bytes());
    cfg[0x64..0x68].copy_from_slice(&(0x2000u32 | 4).to_le_bytes());
    cfg[0x68..0x6C].copy_from_slice(&(0x3000u32 | 4).to_le_bytes());

    let ok_pcie = parse_pci_pcie_cap(&cfg) == Some((2, 0));
    let ok_msix = parse_pci_msix(&cfg)
        .map(|m| {
            m.offset == 0x60
                && m.table_size == 8
                && m.table_bir == 4
                && m.table_offset == 0x2000
                && m.pba_bir == 4
                && m.pba_offset == 0x3000
        })
        .unwrap_or(false);

    let mut bad = cfg;
    bad[0x64..0x68].copy_from_slice(&(0x2000u32 | 6).to_le_bytes()); // Invalid BIR > 5
    let ok_guard = parse_pci_msix(&bad).is_none();

    ok_pcie && ok_msix && ok_guard
}

/// Computes an overflow-safe `AddrSpan` for a PCIe MSI-X vector table (16 bytes per entry).
pub const fn pci_msix_table_span(
    bar_base: u64,
    table_offset: u32,
    table_size: u16,
) -> Option<tsos_identity::AddrSpan> {
    if bar_base == 0 || table_size == 0 {
        return None;
    }
    let Some(base) = bar_base.checked_add(table_offset as u64) else {
        return None;
    };
    let Some(bytes) = (table_size as u64).checked_mul(16) else {
        return None;
    };
    tsos_identity::AddrSpan::new(base, bytes)
}

/// Self-test proving `pci.rs` validates MSI-X table bounds via `tsos_identity::AddrSpan`.
pub fn pci_msix_span_self_test() -> bool {
    let ok_valid = pci_msix_table_span(0xFE00_0000, 0x2000, 8)
        .map(|s| s.base == 0xFE00_2000 && s.len == 128)
        .unwrap_or(false);
    let ok_bad = pci_msix_table_span(0, 0x1000, 4).is_none()
        && pci_msix_table_span(0xFE00_0000, 0x1000, 0).is_none()
        && pci_msix_table_span(u64::MAX - 8, 16, 2).is_none();
    ok_valid && ok_bad
}


/// Decoded and overflow-checked PCI Base Address Register (BAR) span.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PciBarSpan {
    pub is_io: bool,
    pub is_64bit: bool,
    pub base: u64,
    pub size: u64,
}

/// Safely decodes a PCI BAR (`raw_lo`, `raw_hi`) and validates its `(base, size)` span
/// against alignment, zero-size, and `u64` overflow limits.
pub fn decode_bar_span(raw_lo: u32, raw_hi: u32, size: u64) -> Option<PciBarSpan> {
    if size == 0 || !size.is_power_of_two() {
        return None;
    }
    let is_io = (raw_lo & 0x1) != 0;
    let (is_64bit, base) = if is_io {
        (false, (raw_lo & 0xFFFF_FFFC) as u64)
    } else {
        let mem_type = (raw_lo >> 1) & 0x3;
        let is_64 = mem_type == 0x2;
        let lo = (raw_lo & 0xFFFF_FFF0) as u64;
        let addr = if is_64 {
            ((raw_hi as u64) << 32) | lo
        } else {
            lo
        };
        (is_64, addr)
    };
    if base == 0 || (base & (size - 1)) != 0 {
        return None;
    }
    base.checked_add(size)?;
    Some(PciBarSpan { is_io, is_64bit, base, size })
}

pub fn pci_bar_span_self_test() -> bool {
    // Valid 64-bit MMIO BAR (type 0b10 = 0x4)
    let Some(mmio64) = decode_bar_span(0xFE00_0004, 0x0000_0010, 0x10_000) else {
        return false;
    };
    // Valid I/O port BAR (bit 0 = 1)
    let Some(io) = decode_bar_span(0x0000_C001, 0, 0x20) else {
        return false;
    };
    // Reject zero size, non-power-of-two, zero base, misaligned base, overflow
    let bad_zero = decode_bar_span(0xFE00_0000, 0, 0).is_none();
    let bad_pow2 = decode_bar_span(0xFE00_0000, 0, 0x3000).is_none();
    let bad_null = decode_bar_span(0x0000_0004, 0, 0x1000).is_none();
    let bad_align = decode_bar_span(0xFE00_0100, 0, 0x1000).is_none();
    let bad_ovf = decode_bar_span(0xFFFF_F004, 0xFFFF_FFFF, 0x2000).is_none();
    !mmio64.is_io && mmio64.is_64bit && mmio64.base == 0x0000_0010_FE00_0000 && mmio64.size == 0x10_000
        && io.is_io && !io.is_64bit && io.base == 0xC000 && io.size == 0x20
        && bad_zero && bad_pow2 && bad_null && bad_align && bad_ovf
}


/// Encodes a checked PCI Configuration Mechanism #1 (`0xCF8`) address.
/// Rejects invalid `slot >= 32`, `func >= 8`, or unaligned `offset`.
pub fn pci_config_addr(bus: u8, slot: u8, func: u8, offset: u8) -> Option<u32> {
    if slot >= 32 || func >= 8 || (offset & 0x03) != 0 {
        return None;
    }
    Some(
        (1u32 << 31)
            | ((bus as u32) << 16)
            | ((slot as u32) << 11)
            | ((func as u32) << 8)
            | (offset as u32),
    )
}

pub fn pci_config_addr_self_test() -> bool {
    let ok = pci_config_addr(0, 2, 0, 0x10) == Some(0x8000_1010);
    let bad_slot = pci_config_addr(0, 32, 0, 0).is_none();
    let bad_func = pci_config_addr(0, 1, 8, 0).is_none();
    let bad_align = pci_config_addr(0, 1, 0, 0x02).is_none();
    ok && bad_slot && bad_func && bad_align
}


/// Classifies PCI mass storage controllers (`class == 0x01`).
pub fn pci_storage_controller_label(class_id: u8, subclass_id: u8) -> Option<&'static str> {
    if class_id != 0x01 {
        return None;
    }
    match subclass_id {
        0x01 => Some("IDE"),
        0x06 => Some("SATA/AHCI"),
        0x08 => Some("NVMe"),
        _ => Some("Other Storage"),
    }
}

pub fn pci_storage_class_self_test() -> bool {
    pci_storage_controller_label(0x01, 0x08) == Some("NVMe")
        && pci_storage_controller_label(0x01, 0x06) == Some("SATA/AHCI")
        && pci_storage_controller_label(0x01, 0x01) == Some("IDE")
        && pci_storage_controller_label(0x02, 0x00).is_none()
}


/// Returns `true` when `vendor` indicates a populated PCI function (not `0x0000` or `0xFFFF`).
pub fn pci_is_valid_vendor_id(vendor: u16) -> bool {
    vendor != 0x0000 && vendor != 0xFFFF
}

pub fn pci_vendor_guard_self_test() -> bool {
    pci_is_valid_vendor_id(0x8086)
        && pci_is_valid_vendor_id(0x1AF4)
        && !pci_is_valid_vendor_id(0x0000)
        && !pci_is_valid_vendor_id(0xFFFF)
}


/// Returns `true` when `idx` addresses one of the 6 Type-0 PCI Base Address Registers (`0..6`).
pub fn pci_is_valid_bar_index(idx: usize) -> bool {
    idx < 6
}

pub fn pci_bar_idx_self_test() -> bool {
    pci_is_valid_bar_index(0)
        && pci_is_valid_bar_index(5)
        && !pci_is_valid_bar_index(6)
        && !pci_is_valid_bar_index(usize::MAX)
}


/// Returns `true` when `func` is a valid PCI function number (`0..8`).
pub fn pci_is_valid_fn_num(func: u8) -> bool {
    func < 8
}

pub fn v18_milestone_pci_self_test() -> bool {
    pci_is_valid_fn_num(0)
        && pci_is_valid_fn_num(7)
        && !pci_is_valid_fn_num(8)
        && !pci_is_valid_fn_num(255)
        && crate::hal::STORAGE_READ_ONLY_ENFORCED
        && tsos_identity::ATTRIBUTION_BANNER.contains("Tattvashila Labs")
        && tsos_identity::identity_full_audit_self_test()
}
