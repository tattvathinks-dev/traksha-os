#![allow(dead_code)]
//! Clean-room Realtek RTL8111/8168/8169/8125 PCIe Gigabit Ethernet driver core.
//! Zero GPL, bounded MMIO polling, static dispatch via `crate::net::NetDevice`.
//! Developed by Tattvashila Labs — Traksha OS (TSOS).

use crate::hal::x86_64::pci::PciDevice;
use crate::net::NetDevice;

pub const REALTEK_VENDOR_ID: u16 = 0x10EC;
pub const RTL_DEVICE_IDS: [u16; 5] = [0x8168, 0x8169, 0x8136, 0x8161, 0x8125];

/// Realtek MMIO register offsets.
pub const REG_IDR0: usize = 0x00;      // MAC bytes 0..3
pub const REG_IDR4: usize = 0x04;      // MAC bytes 4..5
pub const REG_TX_DESC_LO: usize = 0x20;
pub const REG_TX_DESC_HI: usize = 0x24;
pub const REG_CMD: usize = 0x37;
pub const REG_TX_POLL: usize = 0x38;
pub const REG_IMR: usize = 0x3C;
pub const REG_ISR: usize = 0x3E;
pub const REG_TX_CFG: usize = 0x40;
pub const REG_RX_CFG: usize = 0x44;
pub const REG_CFG_9346: usize = 0x50;
pub const REG_PHYSTATUS: usize = 0x6C;
pub const REG_RX_MAX_SIZE: usize = 0xDA;
pub const REG_CPLUS_CMD: usize = 0xE0;
pub const REG_RX_DESC_LO: usize = 0xE4;
pub const REG_RX_DESC_HI: usize = 0xE8;

/// Command / status bits.
pub const CMD_RX_EN: u8 = 1 << 3;
pub const CMD_TX_EN: u8 = 1 << 2;
pub const CMD_RST: u8 = 1 << 4;
pub const PHYSTATUS_LINK_UP: u8 = 1 << 1;

/// Descriptor option bits (16-byte Realtek RX/TX descriptor).
pub const DESC_OWN: u32 = 1 << 31;
pub const DESC_EOR: u32 = 1 << 30;
pub const DESC_FS: u32 = 1 << 29;
pub const DESC_LS: u32 = 1 << 28;
pub const DESC_LEN_MASK: u32 = 0x3FFF;

pub const RTL_POLL_LIMIT: u32 = 10_000;

/// Hardware 16-byte RX/TX DMA ring descriptor.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RtlDesc {
    pub opts1: u32,
    pub opts2: u32,
    pub addr_lo: u32,
    pub addr_hi: u32,
}

impl RtlDesc {
    pub const fn empty() -> Self {
        Self { opts1: 0, opts2: 0, addr_lo: 0, addr_hi: 0 }
    }

    #[inline]
    pub fn set_rx(&mut self, buf_phys: u64, buf_len: u16, end_of_ring: bool) {
        self.addr_lo = buf_phys as u32;
        self.addr_hi = (buf_phys >> 32) as u32;
        self.opts2 = 0;
        self.opts1 = DESC_OWN | if end_of_ring { DESC_EOR } else { 0 } | (buf_len as u32 & DESC_LEN_MASK);
    }

    #[inline]
    pub fn is_owned_by_nic(&self) -> bool {
        (self.opts1 & DESC_OWN) != 0
    }

    #[inline]
    pub fn frame_len(&self) -> usize {
        (self.opts1 & DESC_LEN_MASK) as usize
    }
}

#[inline]
pub fn is_supported_realtek(vendor: u16, device: u16) -> bool {
    if vendor != REALTEK_VENDOR_ID {
        return false;
    }
    RTL_DEVICE_IDS.contains(&device)
}

#[derive(Clone, Copy, Debug)]
pub struct RtlProbeInfo {
    pub found: bool,
    pub bus: u8,
    pub slot: u8,
    pub func: u8,
    pub device_id: u16,
    pub mac: [u8; 6],
    pub link_up: bool,
}

impl RtlProbeInfo {
    pub const fn empty() -> Self {
        Self {
            found: false,
            bus: 0,
            slot: 0,
            func: 0,
            device_id: 0,
            mac: [0u8; 6],
            link_up: false,
        }
    }
}

pub struct Rtl8169 {
    base_virt: usize,
    pub mac: [u8; 6],
    pub device_id: u16,
    pub link_up: bool,
}

impl Rtl8169 {
    #[inline]
    fn read_u8(&self, off: usize) -> u8 {
        unsafe { ((self.base_virt + off) as *const u8).read_volatile() }
    }

    #[inline]
    fn write_u8(&mut self, off: usize, val: u8) {
        unsafe { ((self.base_virt + off) as *mut u8).write_volatile(val) }
    }

    #[inline]
    fn write_u16(&mut self, off: usize, val: u16) {
        unsafe { ((self.base_virt + off) as *mut u16).write_volatile(val) }
    }

    #[inline]
    fn read_u32(&self, off: usize) -> u32 {
        unsafe { ((self.base_virt + off) as *const u32).read_volatile() }
    }

    pub fn from_pci(dev: &PciDevice, hhdm: u64) -> Option<Self> {
        if !is_supported_realtek(dev.vendor_id, dev.device_id) {
            return None;
        }
        // Realtek PCIe NICs typically expose MMIO at BAR2 (or BAR0 on older RTL8169).
        let bar2 = dev.read_bar64(2) & !0xF;
        let bar0 = dev.read_bar64(0) & !0xF;
        let bar = if bar2 != 0 && (bar2 & 0xFFF) == 0 { bar2 } else { bar0 };
        if bar == 0 || (bar & 0xFFF) != 0 {
            return None;
        }
        let virt = bar.checked_add(hhdm)? as usize;
        let mut nic = Self {
            base_virt: virt,
            mac: [0u8; 6],
            device_id: dev.device_id,
            link_up: false,
        };
        // Reject floating bus before touching registers.
        if nic.read_u32(REG_IDR0) == 0xFFFF_FFFF {
            return None;
        }
        // Bounded software reset.
        nic.write_u8(REG_CMD, CMD_RST);
        let mut spins = 0u32;
        while spins < RTL_POLL_LIMIT {
            if (nic.read_u8(REG_CMD) & CMD_RST) == 0 {
                break;
            }
            spins += 1;
        }
        nic.write_u16(REG_IMR, 0x0000);
        for i in 0..6 {
            nic.mac[i] = nic.read_u8(REG_IDR0 + i);
        }
        nic.link_up = (nic.read_u8(REG_PHYSTATUS) & PHYSTATUS_LINK_UP) != 0;
        Some(nic)
    }

    pub fn is_link_up(&self) -> bool {
        (self.read_u8(REG_PHYSTATUS) & PHYSTATUS_LINK_UP) != 0
    }
}

impl NetDevice for Rtl8169 {
    #[inline]
    fn mac_addr(&self) -> [u8; 6] {
        self.mac
    }

    fn send_frame(&mut self, _eth_frame: &[u8]) -> bool {
        // TX DMA ring arming wired in next milestone once DMA page pool is attached.
        false
    }

    fn poll_frame(&mut self, _out: &mut [u8]) -> Option<usize> {
        None
    }
}

/// Scans PCI devices for a supported Realtek RTL8111/8168/8169/8125 controller.
pub fn probe_pci(pci_devs: &[PciDevice], hhdm: u64) -> RtlProbeInfo {
    let mut info = RtlProbeInfo::empty();
    for dev in pci_devs {
        if !is_supported_realtek(dev.vendor_id, dev.device_id) {
            continue;
        }
        info.found = true;
        info.bus = dev.bus;
        info.slot = dev.slot;
        info.func = dev.func;
        info.device_id = dev.device_id;
        if let Some(nic) = Rtl8169::from_pci(dev, hhdm) {
            info.mac = nic.mac;
            info.link_up = nic.link_up;
        }
        return info;
    }
    info
}

/// Self-test covering Realtek PCI IDs and 16-byte RX/TX descriptor ABI.
pub fn rtl8169_abi_self_test() -> bool {
    let mut d = RtlDesc::empty();
    d.set_rx(0x0012_3000, 1536, true);
    is_supported_realtek(0x10EC, 0x8168)
        && is_supported_realtek(0x10EC, 0x8169)
        && !is_supported_realtek(0x8086, 0x100E)
        && d.is_owned_by_nic()
        && (d.opts1 & DESC_EOR) != 0
        && d.frame_len() == 1536
        && core::mem::size_of::<RtlDesc>() == 16
}
