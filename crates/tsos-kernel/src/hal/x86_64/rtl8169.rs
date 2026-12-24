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
    pub dma_ready: bool,
    tx_idx: usize,
    rx_idx: usize,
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
        crate::hal::x86_64::pci::enable_bus_master(dev);
        let mut nic = Self {
            base_virt: virt,
            mac: [0u8; 6],
            device_id: dev.device_id,
            link_up: false,
            dma_ready: false,
            tx_idx: 0,
            rx_idx: 0,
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
        nic.dma_ready = nic.init_dma_rings(hhdm);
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

    fn send_frame(&mut self, eth_frame: &[u8]) -> bool {
        if !self.dma_ready {
            return false;
        }
        let mut idx = self.tx_idx;
        let ok = self.send_frame_dma(eth_frame, &mut idx);
        self.tx_idx = idx;
        ok
    }

    fn poll_frame(&mut self, out: &mut [u8]) -> Option<usize> {
        if !self.dma_ready {
            return None;
        }
        let mut idx = self.rx_idx;
        let res = self.poll_frame_dma(out, &mut idx);
        self.rx_idx = idx;
        res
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

pub const RTL_RING_LEN: usize = 8;
pub const RTL_BUF_SIZE: usize = 2048;
pub const TX_POLL_NPQ: u8 = 1 << 6;
pub const CFG_9346_UNLOCK: u8 = 0xC0;
pub const CFG_9346_LOCK: u8 = 0x00;
/// Accept broadcast (AB) | multicast (AM) | physical match (APM) with unlimited DMA burst.
pub const RX_CFG_DEFAULT: u32 = (1 << 3) | (1 << 2) | (1 << 1) | (0b111 << 8);
/// Standard Interframe Gap + unlimited TX DMA burst.
pub const TX_CFG_DEFAULT: u32 = (0b11 << 24) | (0b111 << 8);

#[repr(C, align(256))]
struct RingBuf([RtlDesc; RTL_RING_LEN]);

#[repr(C, align(256))]
struct PktPool([[u8; RTL_BUF_SIZE]; RTL_RING_LEN]);

static mut RX_RING: RingBuf = RingBuf([RtlDesc::empty(); RTL_RING_LEN]);
static mut TX_RING: RingBuf = RingBuf([RtlDesc::empty(); RTL_RING_LEN]);
static mut RX_BUFS: PktPool = PktPool([[0u8; RTL_BUF_SIZE]; RTL_RING_LEN]);
static mut TX_BUFS: PktPool = PktPool([[0u8; RTL_BUF_SIZE]; RTL_RING_LEN]);

/// Converts a kernel virtual address into a physical DMA address under Limine HHDM.
/// Falls back cleanly returning `None` if `vaddr < hhdm`.
#[inline]
pub fn dma_phys(vaddr: usize, hhdm: u64) -> Option<u64> {
    (vaddr as u64).checked_sub(hhdm)
}

impl Rtl8169 {
    #[inline]
    fn write_u32(&mut self, off: usize, val: u32) {
        unsafe { ((self.base_virt + off) as *mut u32).write_volatile(val) }
    }

    /// Arms the 8+8 RX/TX DMA rings and enables packet RX/TX on the Realtek controller.
    pub fn init_dma_rings(&mut self, hhdm: u64) -> bool {
        let rx_ring_ptr = core::ptr::addr_of_mut!(RX_RING) as *mut RtlDesc;
        let tx_ring_ptr = core::ptr::addr_of_mut!(TX_RING) as *mut RtlDesc;
        let rx_pool_ptr = core::ptr::addr_of_mut!(RX_BUFS) as *mut [u8; RTL_BUF_SIZE];
        let tx_pool_ptr = core::ptr::addr_of_mut!(TX_BUFS) as *mut [u8; RTL_BUF_SIZE];

        let rx_phys = match dma_phys(rx_ring_ptr as usize, hhdm) {
            Some(p) => p,
            None => return false,
        };
        let tx_phys = match dma_phys(tx_ring_ptr as usize, hhdm) {
            Some(p) => p,
            None => return false,
        };

        unsafe {
            for i in 0..RTL_RING_LEN {
                let buf_p = match dma_phys(rx_pool_ptr.add(i) as usize, hhdm) {
                    Some(p) => p,
                    None => return false,
                };
                (*rx_ring_ptr.add(i)).set_rx(buf_p, RTL_BUF_SIZE as u16, i + 1 == RTL_RING_LEN);
                let tx_buf_p = match dma_phys(tx_pool_ptr.add(i) as usize, hhdm) {
                    Some(p) => p,
                    None => return false,
                };
                let td = &mut *tx_ring_ptr.add(i);
                td.addr_lo = tx_buf_p as u32;
                td.addr_hi = (tx_buf_p >> 32) as u32;
                td.opts2 = 0;
                td.opts1 = if i + 1 == RTL_RING_LEN { DESC_EOR } else { 0 };
            }
        }

        self.write_u8(REG_CFG_9346, CFG_9346_UNLOCK);
        self.write_u16(REG_RX_MAX_SIZE, 1536);
        self.write_u32(REG_RX_CFG, RX_CFG_DEFAULT);
        self.write_u32(REG_TX_CFG, TX_CFG_DEFAULT);
        self.write_u32(REG_RX_DESC_LO, rx_phys as u32);
        self.write_u32(REG_RX_DESC_HI, (rx_phys >> 32) as u32);
        self.write_u32(REG_TX_DESC_LO, tx_phys as u32);
        self.write_u32(REG_TX_DESC_HI, (tx_phys >> 32) as u32);
        self.write_u8(REG_CMD, CMD_RX_EN | CMD_TX_EN);
        self.write_u8(REG_CFG_9346, CFG_9346_LOCK);
        true
    }

    /// Transmits a raw Ethernet L2 frame using the next free TX DMA descriptor.
    pub fn send_frame_dma(&mut self, eth_frame: &[u8], tx_idx: &mut usize) -> bool {
        if eth_frame.is_empty() || eth_frame.len() > 1514 {
            return false;
        }
        let i = *tx_idx % RTL_RING_LEN;
        let tx_ring_ptr = core::ptr::addr_of_mut!(TX_RING) as *mut RtlDesc;
        let tx_pool_ptr = core::ptr::addr_of_mut!(TX_BUFS) as *mut [u8; RTL_BUF_SIZE];
        unsafe {
            let td = &mut *tx_ring_ptr.add(i);
            if td.is_owned_by_nic() {
                return false;
            }
            let buf = &mut *tx_pool_ptr.add(i);
            buf[..eth_frame.len()].copy_from_slice(eth_frame);
            let eor = if i + 1 == RTL_RING_LEN { DESC_EOR } else { 0 };
            td.opts1 = DESC_OWN | DESC_FS | DESC_LS | eor | (eth_frame.len() as u32 & DESC_LEN_MASK);
        }
        self.write_u8(REG_TX_POLL, TX_POLL_NPQ);
        *tx_idx = (i + 1) % RTL_RING_LEN;
        true
    }

    /// Polls one completed RX Ethernet L2 frame, stripping the 4-byte FCS CRC and re-arming the slot.
    pub fn poll_frame_dma(&mut self, out: &mut [u8], rx_idx: &mut usize) -> Option<usize> {
        let i = *rx_idx % RTL_RING_LEN;
        let rx_ring_ptr = core::ptr::addr_of_mut!(RX_RING) as *mut RtlDesc;
        let rx_pool_ptr = core::ptr::addr_of_mut!(RX_BUFS) as *mut [u8; RTL_BUF_SIZE];
        unsafe {
            let rd = &mut *rx_ring_ptr.add(i);
            if rd.is_owned_by_nic() {
                return None;
            }
            let raw_len = rd.frame_len();
            let frame_len = raw_len.saturating_sub(4);
            let copied = if frame_len >= 14 && frame_len <= out.len() && frame_len <= RTL_BUF_SIZE {
                let buf = &*rx_pool_ptr.add(i);
                out[..frame_len].copy_from_slice(&buf[..frame_len]);
                Some(frame_len)
            } else {
                None
            };
            let eor = if i + 1 == RTL_RING_LEN { DESC_EOR } else { 0 };
            rd.opts1 = DESC_OWN | eor | (RTL_BUF_SIZE as u32 & DESC_LEN_MASK);
            *rx_idx = (i + 1) % RTL_RING_LEN;
            copied
        }
    }
}

/// Self-test verifying Realtek DMA ring wrap (`EOR`), `OWN` handoff, and length bounds.
pub fn rtl8169_ring_self_test() -> bool {
    let mut ring = [RtlDesc::empty(); RTL_RING_LEN];
    for i in 0..RTL_RING_LEN {
        ring[i].set_rx(0x0020_0000 + (i as u64) * 2048, RTL_BUF_SIZE as u16, i + 1 == RTL_RING_LEN);
    }
    let eor_ok = (ring[0].opts1 & DESC_EOR) == 0 && (ring[RTL_RING_LEN - 1].opts1 & DESC_EOR) != 0;
    let phys_ok = dma_phys(0xFFFF_8000_0010_0000, 0xFFFF_8000_0000_0000) == Some(0x0010_0000)
        && dma_phys(0x1000, 0xFFFF_8000_0000_0000).is_none();
    eor_ok && phys_ok && ring.iter().all(|d| d.is_owned_by_nic() && d.frame_len() == RTL_BUF_SIZE)
}
