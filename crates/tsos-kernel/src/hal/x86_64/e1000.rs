use core::fmt::Write;
use crate::hal::x86_64::pci::{self, PciDevice};

const E1000_STATUS: usize = 0x0008;
const E1000_RAL0: usize = 0x5400;
const E1000_RAH0: usize = 0x5404;

pub fn probe<W: Write>(pci_devs: &[PciDevice], hhdm: u64, out: &mut W) -> usize {
    let mut count = 0usize;
    for d in pci_devs {
        let is_intel_nic = d.vendor_id == 0x8086
            && matches!(d.device_id, 0x100E | 0x100F | 0x10D3 | 0x153A | 0x153B | 0x15B7 | 0x15B8);
        if !is_intel_nic { continue; }
        count += 1;
        let bar_phys = (d.read_bar(0) & !0xF) as u64;
        let _ = writeln!(
            out,
            "  [e1000]   00:{:02x}.{} [{:04x}:{:04x}] Intel Gigabit NIC | BAR0={:#x} IRQ={}",
            d.slot, d.func, d.vendor_id, d.device_id, bar_phys, d.irq_line()
        );
        if bar_phys == 0 { continue; }
        pci::enable_bus_master(d);
        let mmio = (bar_phys + hhdm) as *const u8;
        unsafe {
            let status = (mmio.add(E1000_STATUS) as *const u32).read_volatile();
            let ral = (mmio.add(E1000_RAL0) as *const u32).read_volatile();
            let rah = (mmio.add(E1000_RAH0) as *const u32).read_volatile();
            let mac = [
                (ral & 0xFF) as u8,
                ((ral >> 8) & 0xFF) as u8,
                ((ral >> 16) & 0xFF) as u8,
                ((ral >> 24) & 0xFF) as u8,
                (rah & 0xFF) as u8,
                ((rah >> 8) & 0xFF) as u8,
            ];
            let link_up = (status & (1 << 1)) != 0;
            let speed = match (status >> 6) & 0x3 {
                0 => "10 Mbps",
                1 => "100 Mbps",
                _ => "1000 Mbps",
            };
            let _ = writeln!(
                out,
                "    [e1000] MAC={:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} Link={} Speed={}",
                mac[0], mac[1], mac[2], mac[3], mac[4], mac[5],
                if link_up { "UP" } else { "DOWN" }, speed
            );
        }
    }
    count
}

/// Number of descriptors in each Intel e1000 RX/TX ring (must be multiple of 8).
pub const RING_SIZE: usize = 32;

/// Intel e1000 Legacy Receive Descriptor (16 bytes, hardware ABI).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RxDesc {
    pub buffer_addr: u64,
    pub length: u16,
    pub checksum: u16,
    pub status: u8,
    pub errors: u8,
    pub special: u16,
}

impl RxDesc {
    pub const fn empty() -> Self {
        Self { buffer_addr: 0, length: 0, checksum: 0, status: 0, errors: 0, special: 0 }
    }
    pub const fn descriptor_done(&self) -> bool {
        (self.status & 0x01) != 0
    }
}

/// Intel e1000 Legacy Transmit Descriptor (16 bytes, hardware ABI).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TxDesc {
    pub buffer_addr: u64,
    pub length: u16,
    pub cso: u8,
    pub cmd: u8,
    pub status: u8,
    pub css: u8,
    pub special: u16,
}

impl TxDesc {
    pub const CMD_EOP: u8 = 1 << 0;
    pub const CMD_IFCS: u8 = 1 << 1;
    pub const CMD_RS: u8 = 1 << 3;

    pub const fn empty() -> Self {
        Self { buffer_addr: 0, length: 0, cso: 0, cmd: 0, status: 0, css: 0, special: 0 }
    }
    pub const fn prepare(buffer_addr: u64, length: u16) -> Self {
        Self {
            buffer_addr,
            length,
            cso: 0,
            cmd: Self::CMD_EOP | Self::CMD_IFCS | Self::CMD_RS,
            status: 0,
            css: 0,
            special: 0,
        }
    }
    pub const fn transmit_done(&self) -> bool {
        (self.status & 0x01) != 0
    }
}

/// Advances a descriptor ring index modulo RING_SIZE.
pub const fn next_ring_idx(idx: usize) -> usize {
    (idx + 1) % RING_SIZE
}

/// Pure ABI & ring-logic self-test (zero MMIO/DMA writes — safe on bare metal).
pub fn ring_self_test() -> bool {
    let rx = RxDesc::empty();
    let tx = TxDesc::prepare(0x1000, 64);
    core::mem::size_of::<RxDesc>() == 16
        && core::mem::size_of::<TxDesc>() == 16
        && RING_SIZE % 8 == 0
        && !rx.descriptor_done()
        && !tx.transmit_done()
        && tx.cmd == (TxDesc::CMD_EOP | TxDesc::CMD_IFCS | TxDesc::CMD_RS)
        && next_ring_idx(RING_SIZE - 1) == 0
        && next_ring_idx(0) == 1
}
