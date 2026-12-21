use core::arch::asm;
use core::sync::atomic::{fence, Ordering};

use crate::hal::x86_64::pci::{self, PciDevice};
use crate::memory::AdaptiveMemoryManager;

const REG_DEV_FEATURES: u16 = 0x00;
const REG_GUEST_FEATURES: u16 = 0x04;
const REG_QUEUE_ADDR: u16 = 0x08;
const REG_QUEUE_SIZE: u16 = 0x0C;
const REG_QUEUE_SELECT: u16 = 0x0E;
const REG_QUEUE_NOTIFY: u16 = 0x10;
const REG_STATUS: u16 = 0x12;
const REG_MAC: u16 = 0x14;

const STATUS_ACK: u8 = 0x01;
const STATUS_DRIVER: u8 = 0x02;
const STATUS_DRIVER_OK: u8 = 0x04;

const VIRTIO_NET_F_MAC: u32 = 1 << 5;
const VIRTQ_DESC_F_WRITE: u16 = 2;
const NET_HDR_LEN: usize = 10;
const RX_SLOTS: usize = 4;
const BUF_SIZE: usize = 2048;

#[repr(C)]
#[derive(Copy, Clone)]
struct VirtqDesc {
    addr: u64,
    len: u32,
    flags: u16,
    next: u16,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct VirtqUsedElem {
    id: u32,
    len: u32,
}

#[inline]
unsafe fn inb(port: u16) -> u8 {
    let val: u8;
    asm!("in al, dx", out("al") val, in("dx") port, options(nomem, nostack, preserves_flags));
    val
}

#[inline]
unsafe fn outb(port: u16, val: u8) {
    asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack, preserves_flags));
}

#[inline]
unsafe fn inw(port: u16) -> u16 {
    let val: u16;
    asm!("in ax, dx", out("ax") val, in("dx") port, options(nomem, nostack, preserves_flags));
    val
}

#[inline]
unsafe fn outw(port: u16, val: u16) {
    asm!("out dx, ax", in("dx") port, in("ax") val, options(nomem, nostack, preserves_flags));
}

#[inline]
unsafe fn inl(port: u16) -> u32 {
    let val: u32;
    asm!("in eax, dx", out("eax") val, in("dx") port, options(nomem, nostack, preserves_flags));
    val
}

#[inline]
unsafe fn outl(port: u16, val: u32) {
    asm!("out dx, eax", in("dx") port, in("eax") val, options(nomem, nostack, preserves_flags));
}

fn alloc_contig_pages(mem: &mut AdaptiveMemoryManager, hhdm: u64, count: usize) -> Option<u64> {
    let first = mem.alloc_frame()?;
    let mut prev = first;
    for _ in 1..count {
        let f = mem.alloc_frame()?;
        if f != prev + 4096 {
            return None;
        }
        prev = f;
    }
    unsafe {
        core::ptr::write_bytes((first + hhdm) as *mut u8, 0, count * 4096);
    }
    Some(first)
}

pub struct VirtioNet {
    io_base: u16,
    hhdm: u64,
    pub mac: [u8; 6],
    rx_q_phys: u64,
    rx_q_size: u16,
    rx_avail_idx: u16,
    rx_last_used: u16,
    rx_buf_phys: u64,
    tx_q_phys: u64,
    tx_q_size: u16,
    tx_avail_idx: u16,
    tx_buf_phys: u64,
}

impl VirtioNet {
    pub fn init(devices: &[PciDevice], mem: &mut AdaptiveMemoryManager, hhdm: u64) -> Option<Self> {
        let dev = devices.iter().find(|d| {
            d.vendor_id == 0x1AF4 && (d.device_id == 0x1000 || d.device_id == 0x1041) && (d.bar0 & 1) == 1
        })?;

        pci::enable_bus_master(dev);
        let io_base = (dev.bar0 & !0x03) as u16;

        unsafe {
            outb(io_base + REG_STATUS, 0x00); // Reset
            outb(io_base + REG_STATUS, STATUS_ACK | STATUS_DRIVER);

            let dev_feat = inl(io_base + REG_DEV_FEATURES);
            outl(io_base + REG_GUEST_FEATURES, dev_feat & VIRTIO_NET_F_MAC);

            let mut mac = [0u8; 6];
            for (i, b) in mac.iter_mut().enumerate() {
                *b = inb(io_base + REG_MAC + (i as u16));
            }

            // Setup Queue 0 (RX)
            outw(io_base + REG_QUEUE_SELECT, 0);
            let rx_q_size = inw(io_base + REG_QUEUE_SIZE);
            if rx_q_size == 0 || rx_q_size > 256 {
                return None;
            }
            let rx_q_phys = alloc_contig_pages(mem, hhdm, 3)?;
            let rx_buf_phys = alloc_contig_pages(mem, hhdm, 2)?; // 8 KiB = 4 x 2048 B
            outl(io_base + REG_QUEUE_ADDR, (rx_q_phys >> 12) as u32);

            // Setup Queue 1 (TX)
            outw(io_base + REG_QUEUE_SELECT, 1);
            let tx_q_size = inw(io_base + REG_QUEUE_SIZE);
            if tx_q_size == 0 || tx_q_size > 256 {
                return None;
            }
            let tx_q_phys = alloc_contig_pages(mem, hhdm, 3)?;
            let tx_buf_phys = alloc_contig_pages(mem, hhdm, 1)?;
            outl(io_base + REG_QUEUE_ADDR, (tx_q_phys >> 12) as u32);

            // Mark Driver OK
            outb(io_base + REG_STATUS, STATUS_ACK | STATUS_DRIVER | STATUS_DRIVER_OK);

            let mut nic = Self {
                io_base,
                hhdm,
                mac,
                rx_q_phys,
                rx_q_size,
                rx_avail_idx: 0,
                rx_last_used: 0,
                rx_buf_phys,
                tx_q_phys,
                tx_q_size,
                tx_avail_idx: 0,
                tx_buf_phys,
            };

            // Post RX buffers
            for i in 0..RX_SLOTS {
                nic.post_rx_buffer(i as u16);
            }
            outw(io_base + REG_QUEUE_NOTIFY, 0);

            Some(nic)
        }
    }

    fn post_rx_buffer(&mut self, slot: u16) {
        let q_virt = (self.rx_q_phys + self.hhdm) as usize;
        let descs = q_virt as *mut VirtqDesc;
        let avail_idx_ptr = (q_virt + 4096 + 2) as *mut u16;
        let avail_ring_ptr = (q_virt + 4096 + 4) as *mut u16;

        let buf_phys = self.rx_buf_phys + ((slot as u64) * (BUF_SIZE as u64));
        unsafe {
            descs.add(slot as usize).write_volatile(VirtqDesc {
                addr: buf_phys,
                len: BUF_SIZE as u32,
                flags: VIRTQ_DESC_F_WRITE,
                next: 0,
            });
            let ring_pos = (self.rx_avail_idx % self.rx_q_size) as usize;
            avail_ring_ptr.add(ring_pos).write_volatile(slot);
            fence(Ordering::Release);
            self.rx_avail_idx = self.rx_avail_idx.wrapping_add(1);
            avail_idx_ptr.write_volatile(self.rx_avail_idx);
        }
    }

    pub fn send_frame(&mut self, eth_frame: &[u8]) -> bool {
        if eth_frame.len() + NET_HDR_LEN > 4096 {
            return false;
        }
        let tx_virt = (self.tx_buf_phys + self.hhdm) as *mut u8;
        let q_virt = (self.tx_q_phys + self.hhdm) as usize;
        let descs = q_virt as *mut VirtqDesc;
        let avail_idx_ptr = (q_virt + 4096 + 2) as *mut u16;
        let avail_ring_ptr = (q_virt + 4096 + 4) as *mut u16;

        unsafe {
            core::ptr::write_bytes(tx_virt, 0, NET_HDR_LEN);
            core::ptr::copy_nonoverlapping(eth_frame.as_ptr(), tx_virt.add(NET_HDR_LEN), eth_frame.len());

            descs.write_volatile(VirtqDesc {
                addr: self.tx_buf_phys,
                len: (NET_HDR_LEN + eth_frame.len()) as u32,
                flags: 0,
                next: 0,
            });

            let ring_pos = (self.tx_avail_idx % self.tx_q_size) as usize;
            avail_ring_ptr.add(ring_pos).write_volatile(0);
            fence(Ordering::Release);
            self.tx_avail_idx = self.tx_avail_idx.wrapping_add(1);
            avail_idx_ptr.write_volatile(self.tx_avail_idx);
            fence(Ordering::SeqCst);
            outw(self.io_base + REG_QUEUE_NOTIFY, 1);
        }
        true
    }

    pub fn poll_frame(&mut self, out: &mut [u8]) -> Option<usize> {
        let q_virt = (self.rx_q_phys + self.hhdm) as usize;
        let used_idx_ptr = (q_virt + 8192 + 2) as *const u16;
        let used_ring_ptr = (q_virt + 8192 + 4) as *const VirtqUsedElem;

        let cur_used = unsafe { used_idx_ptr.read_volatile() };
        if cur_used == self.rx_last_used {
            return None;
        }
        fence(Ordering::Acquire);

        let ring_pos = (self.rx_last_used % self.rx_q_size) as usize;
        let elem = unsafe { used_ring_ptr.add(ring_pos).read_volatile() };
        self.rx_last_used = self.rx_last_used.wrapping_add(1);

        let slot = elem.id as usize;
        let total_len = elem.len as usize;
        let mut copied = None;

        if slot < RX_SLOTS && total_len > NET_HDR_LEN {
            let frame_len = core::cmp::min(total_len - NET_HDR_LEN, out.len());
            let src = ((self.rx_buf_phys + (slot as u64) * (BUF_SIZE as u64) + self.hhdm) as *const u8)
                .wrapping_add(NET_HDR_LEN);
            unsafe {
                core::ptr::copy_nonoverlapping(src, out.as_mut_ptr(), frame_len);
            }
            copied = Some(frame_len);
        }

        if slot < RX_SLOTS {
            self.post_rx_buffer(slot as u16);
            unsafe {
                fence(Ordering::SeqCst);
                outw(self.io_base + REG_QUEUE_NOTIFY, 0);
            }
        }
        copied
    }
}

/// Standard VirtIO 1.0 split-virtqueue descriptor flags.
pub const VIRTQ_DESC_F_NEXT: u16 = 1;

/// Encodes a 16-byte VirtIO split-virtqueue descriptor (`addr`, `len`, `flags`, `next`).
pub fn encode_virtq_desc(addr: u64, len: u32, flags: u16, next: u16) -> Option<[u8; 16]> {
    if len == 0 {
        return None;
    }
    if (flags & VIRTQ_DESC_F_NEXT) == 0 && next != 0 {
        return None;
    }
    let mut d = [0u8; 16];
    d[0..8].copy_from_slice(&addr.to_le_bytes());
    d[8..12].copy_from_slice(&len.to_le_bytes());
    d[12..14].copy_from_slice(&flags.to_le_bytes());
    d[14..16].copy_from_slice(&next.to_le_bytes());
    Some(d)
}

/// Validates a VirtIO-Net TX/RX queue size (must be a power of two within `2..=32768`).
pub fn is_virtq_size_valid(qsize: u16) -> bool {
    qsize >= 2 && qsize.is_power_of_two() && qsize <= 32_768
}

/// Self-test for VirtIO-Net 16-byte virtqueue descriptor encoding & queue-size guards.
pub fn virtio_abi_self_test() -> bool {
    let ok_desc = encode_virtq_desc(0x0020_0000, 1514, VIRTQ_DESC_F_NEXT | VIRTQ_DESC_F_WRITE, 1)
        .map(|d| {
            u64::from_le_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]]) == 0x0020_0000
                && u32::from_le_bytes([d[8], d[9], d[10], d[11]]) == 1514
                && u16::from_le_bytes([d[12], d[13]]) == (VIRTQ_DESC_F_NEXT | VIRTQ_DESC_F_WRITE)
                && u16::from_le_bytes([d[14], d[15]]) == 1
        })
        .unwrap_or(false);

    let ok_guard = encode_virtq_desc(0x0020_0000, 0, 0, 0).is_none()
        && encode_virtq_desc(0x0020_0000, 64, 0, 2).is_none(); // next set without NEXT flag

    let ok_qsize = is_virtq_size_valid(256)
        && is_virtq_size_valid(2)
        && !is_virtq_size_valid(0)
        && !is_virtq_size_valid(100); // not power of 2

    ok_desc && ok_guard && ok_qsize
}


/// Power-of-two VirtIO descriptor ring cursor backed by `tsos_identity::RingCursor`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct VirtqCursor(tsos_identity::RingCursor);

impl VirtqCursor {
    pub const fn new(depth: usize) -> Option<Self> {
        match tsos_identity::RingCursor::new(depth) {
            Some(c) => Some(Self(c)),
            None => None,
        }
    }
    pub fn push(&mut self) -> Option<usize> { self.0.push_slot() }
    pub fn pop(&mut self) -> Option<usize> { self.0.pop_slot() }
}

pub fn virtio_ring_wired_self_test() -> bool {
    if VirtqCursor::new(3).is_some() { return false; }
    let Some(mut q) = VirtqCursor::new(8) else { return false; };
    q.push() == Some(0) && q.pop() == Some(0) && q.pop().is_none()
}


/// Bounded VirtIO TX/RX descriptor-frame queue backed by `VirtqCursor` with
/// power-of-two queue-size validation, Ethernet MTU bounds (`14..=1514`),
/// and live `encode_virtq_desc` serialization checks.
pub struct VirtqFrameRing<const N: usize> {
    cursor: VirtqCursor,
    addrs: [u64; N],
    lens: [u32; N],
    flags: [u16; N],
    nexts: [u16; N],
    count: usize,
}

impl<const N: usize> VirtqFrameRing<N> {
    pub fn new() -> Option<Self> {
        if N > u16::MAX as usize || !is_virtq_size_valid(N as u16) {
            return None;
        }
        let cursor = VirtqCursor::new(N)?;
        Some(Self {
            cursor,
            addrs: [0u64; N],
            lens: [0u32; N],
            flags: [0u16; N],
            nexts: [0u16; N],
            count: 0,
        })
    }

    pub fn push_frame(&mut self, addr: u64, len: u32, flags: u16, next: u16) -> bool {
        if addr == 0 || !(14..=1514).contains(&len) {
            return false;
        }
        if encode_virtq_desc(addr, len, flags, next).is_none() {
            return false;
        }
        let Some(idx) = self.cursor.push() else { return false; };
        self.addrs[idx] = addr;
        self.lens[idx] = len;
        self.flags[idx] = flags;
        self.nexts[idx] = next;
        self.count = self.count.saturating_add(1);
        true
    }

    pub fn pop_frame(&mut self) -> Option<[u8; 16]> {
        let idx = self.cursor.pop()?;
        self.count = self.count.saturating_sub(1);
        encode_virtq_desc(self.addrs[idx], self.lens[idx], self.flags[idx], self.nexts[idx])
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

pub fn virtio_frame_ring_self_test() -> bool {
    if VirtqFrameRing::<3>::new().is_some() {
        return false;
    }
    let Some(mut ring) = VirtqFrameRing::<4>::new() else {
        return false;
    };
    if !ring.is_empty() || ring.len() != 0 {
        return false;
    }
    if ring.push_frame(0, 64, 0, 0) || ring.push_frame(0x1000, 10, 0, 0) || ring.push_frame(0x1000, 2000, 0, 0) {
        return false;
    }
    if !ring.push_frame(0x2000, 64, VIRTQ_DESC_F_NEXT, 1) {
        return false;
    }
    if !ring.push_frame(0x3000, 1514, 0, 0) {
        return false;
    }
    if ring.len() != 2 || ring.is_empty() {
        return false;
    }
    let Some(d0) = ring.pop_frame() else { return false; };
    let Some(d1) = ring.pop_frame() else { return false; };
    let exp0 = match encode_virtq_desc(0x2000, 64, VIRTQ_DESC_F_NEXT, 1) { Some(b) => b, None => return false };
    let exp1 = match encode_virtq_desc(0x3000, 1514, 0, 0) { Some(b) => b, None => return false };
    d0 == exp0 && d1 == exp1 && ring.pop_frame().is_none() && ring.is_empty()
}


/// Validates a legacy 10-byte VirtIO-net header prepended to an Ethernet II RX frame.
/// Returns the Ethernet frame payload length (`buf.len() - NET_HDR_LEN`) when valid.
pub fn validate_virtio_net_hdr(buf: &[u8]) -> Option<usize> {
    if buf.len() < NET_HDR_LEN + 14 {
        return None;
    }
    let gso_type = buf[1] & 0x7F;
    if gso_type > 4 {
        return None;
    }
    Some(buf.len() - NET_HDR_LEN)
}

pub fn virtio_net_hdr_self_test() -> bool {
    let mut ok_buf = [0u8; NET_HDR_LEN + 60];
    ok_buf[1] = 0; // VIRTIO_NET_HDR_GSO_NONE
    let mut bad_gso = ok_buf;
    bad_gso[1] = 9;
    let short_buf = [0u8; NET_HDR_LEN + 10];
    validate_virtio_net_hdr(&ok_buf) == Some(60)
        && validate_virtio_net_hdr(&bad_gso).is_none()
        && validate_virtio_net_hdr(&short_buf).is_none()
}


/// Returns `true` when `len` is within standard untagged Ethernet II bounds (`14..=1514`).
pub fn virtio_is_valid_eth_frame_len(len: usize) -> bool {
    len >= 14 && len <= 1514
}

pub fn virtio_mtu_bounds_self_test() -> bool {
    virtio_is_valid_eth_frame_len(14)
        && virtio_is_valid_eth_frame_len(60)
        && virtio_is_valid_eth_frame_len(1514)
        && !virtio_is_valid_eth_frame_len(13)
        && !virtio_is_valid_eth_frame_len(1515)
}


/// Returns `true` when `qsize` is a valid VirtIO split virtqueue size (power of two, `<= 32768`).
pub fn virtio_is_power_of_two_qsize(qsize: u16) -> bool {
    qsize.is_power_of_two() && qsize <= 32768
}

pub fn virtio_qsize_pow2_self_test() -> bool {
    virtio_is_power_of_two_qsize(16)
        && virtio_is_power_of_two_qsize(256)
        && virtio_is_power_of_two_qsize(32768)
        && !virtio_is_power_of_two_qsize(0)
        && !virtio_is_power_of_two_qsize(100)
}


/// Returns `true` when `vendor` matches the Red Hat / VirtIO PCI vendor ID (`0x1AF4`).
pub fn virtio_is_valid_pci_vendor(vendor: u16) -> bool {
    vendor == 0x1AF4
}

pub fn virtio_vendor_id_self_test() -> bool {
    virtio_is_valid_pci_vendor(0x1AF4)
        && !virtio_is_valid_pci_vendor(0x8086)
        && !virtio_is_valid_pci_vendor(0xFFFF)
}


/// Returns `true` for VirtIO net PCI device IDs (legacy `0x1000`, modern `0x1041`).
pub fn virtio_is_legacy_or_modern_dev(dev_id: u16) -> bool {
    matches!(dev_id, 0x1000 | 0x1041)
}

pub fn virtio_dev_id_self_test() -> bool {
    virtio_is_legacy_or_modern_dev(0x1000)
        && virtio_is_legacy_or_modern_dev(0x1041)
        && !virtio_is_legacy_or_modern_dev(0x1001)
        && !virtio_is_legacy_or_modern_dev(0xFFFF)
}
