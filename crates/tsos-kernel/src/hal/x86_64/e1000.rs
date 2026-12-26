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

/// 16-byte aligned hardware descriptor rings for Intel e1000 DMA.
#[repr(C, align(16))]
pub struct DescriptorRings {
    pub rx: [RxDesc; RING_SIZE],
    pub tx: [TxDesc; RING_SIZE],
}

impl DescriptorRings {
    pub const fn new() -> Self {
        Self {
            rx: [RxDesc::empty(); RING_SIZE],
            tx: [TxDesc::empty(); RING_SIZE],
        }
    }
}

/// Safe TX/RX queue cursor & backpressure controller over `DescriptorRings`.
pub struct RingQueue {
    pub rings: DescriptorRings,
    pub rx_next: usize,
    pub tx_head: usize,
    pub tx_tail: usize,
    pub tx_in_flight: usize,
}

impl RingQueue {
    pub const fn new() -> Self {
        Self {
            rings: DescriptorRings::new(),
            rx_next: 0,
            tx_head: 0,
            tx_tail: 0,
            tx_in_flight: 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Enqueues a TX descriptor if the ring has capacity (leaves 1 slot sentinel).
    pub fn submit_tx(&mut self, buf_addr: u64, len: u16) -> Option<usize> {
        if self.tx_in_flight >= RING_SIZE - 1 {
            return None;
        }
        let idx = self.tx_tail;
        self.rings.tx[idx] = TxDesc::prepare(buf_addr, len);
        self.tx_tail = next_ring_idx(idx);
        self.tx_in_flight += 1;
        Some(idx)
    }

    /// Reclaims all completed TX descriptors whose DD (Descriptor Done) bit is set.
    pub fn complete_tx(&mut self) -> usize {
        let mut reclaimed = 0usize;
        while self.tx_in_flight > 0 && self.rings.tx[self.tx_head].transmit_done() {
            self.rings.tx[self.tx_head] = TxDesc::empty();
            self.tx_head = next_ring_idx(self.tx_head);
            self.tx_in_flight -= 1;
            reclaimed += 1;
        }
        reclaimed
    }

    /// Checks the next RX descriptor; if DD is set, clears status and returns `(idx, len)`.
    pub fn poll_rx(&mut self) -> Option<(usize, u16)> {
        let idx = self.rx_next;
        if !self.rings.rx[idx].descriptor_done() {
            return None;
        }
        let len = self.rings.rx[idx].length;
        self.rings.rx[idx].status = 0;
        self.rx_next = next_ring_idx(idx);
        Some((idx, len))
    }
}

/// Pure software state-machine self-test for `RingQueue` (zero MMIO/DMA writes).
pub fn queue_self_test() -> bool {
    let mut q = RingQueue::new();
    let aligned = (core::mem::align_of::<DescriptorRings>() == 16)
        && (core::mem::size_of::<DescriptorRings>() == RING_SIZE * 32);
    // Fill to capacity (RING_SIZE - 1) and verify backpressure rejects next submit
    for i in 0..(RING_SIZE - 1) {
        if q.submit_tx(0x2000 + (i as u64) * 2048, 60).is_none() {
            return false;
        }
    }
    let full_rejected = q.submit_tx(0x9000, 60).is_none();
    // Mark first two TX descriptors done and reclaim them
    q.rings.tx[0].status = 1;
    q.rings.tx[1].status = 1;
    let reclaimed = q.complete_tx();
    // Verify wrap-friendly RX completion
    q.rings.rx[0].status = 1;
    q.rings.rx[0].length = 128;
    let rx_ok = q.poll_rx() == Some((0, 128)) && q.poll_rx().is_none();
    q.reset();
    aligned && full_rejected && reclaimed == 2 && rx_ok && q.tx_in_flight == 0
}

/// Standard Ethernet MTU buffer size rounded up for cache-friendly alignment.
pub const PKT_BUF_SIZE: usize = 1536;
pub const PKT_POOL_COUNT: usize = 8;

pub const ETH_TYPE_IPV4: u16 = 0x0800;
pub const ETH_TYPE_ARP: u16 = 0x0806;
pub const ETH_BROADCAST: [u8; 6] = [0xFF; 6];

/// Fixed `#![no_std]` DMA-ready packet buffer pool (12 KiB total).
#[repr(C, align(16))]
pub struct PacketPool {
    pub bufs: [[u8; PKT_BUF_SIZE]; PKT_POOL_COUNT],
}

impl PacketPool {
    pub const fn new() -> Self {
        Self { bufs: [[0u8; PKT_BUF_SIZE]; PKT_POOL_COUNT] }
    }
    pub fn clear(&mut self, slot: usize) {
        if slot < PKT_POOL_COUNT {
            self.bufs[slot].fill(0);
        }
    }
}

/// Encodes a 14-byte Ethernet II header + payload into `out`, returning total frame length.
pub fn encode_eth_frame(
    out: &mut [u8],
    dst_mac: [u8; 6],
    src_mac: [u8; 6],
    ethertype: u16,
    payload: &[u8],
) -> Option<usize> {
    let total = 14 + payload.len();
    if total > out.len() || total > PKT_BUF_SIZE {
        return None;
    }
    out[0..6].copy_from_slice(&dst_mac);
    out[6..12].copy_from_slice(&src_mac);
    out[12..14].copy_from_slice(&ethertype.to_be_bytes());
    out[14..total].copy_from_slice(payload);
    Some(total)
}

/// Parses the EtherType field from a raw Ethernet II frame.
pub fn parse_ethertype(frame: &[u8]) -> Option<u16> {
    if frame.len() < 14 {
        return None;
    }
    Some(u16::from_be_bytes([frame[12], frame[13]]))
}

/// Encodes a 42-byte RFC 826 ARP Request frame into `out`.
pub fn encode_arp_request(
    out: &mut [u8],
    src_mac: [u8; 6],
    src_ip: [u8; 4],
    target_ip: [u8; 4],
) -> Option<usize> {
    let mut arp = [0u8; 28];
    arp[0..2].copy_from_slice(&1u16.to_be_bytes());             // HTYPE: Ethernet
    arp[2..4].copy_from_slice(&ETH_TYPE_IPV4.to_be_bytes());   // PTYPE: IPv4
    arp[4] = 6;                                                 // HLEN
    arp[5] = 4;                                                 // PLEN
    arp[6..8].copy_from_slice(&1u16.to_be_bytes());             // OPER: Request
    arp[8..14].copy_from_slice(&src_mac);                       // SHA
    arp[14..18].copy_from_slice(&src_ip);                       // SPA
    arp[18..24].copy_from_slice(&[0u8; 6]);                     // THA
    arp[24..28].copy_from_slice(&target_ip);                    // TPA
    encode_eth_frame(out, ETH_BROADCAST, src_mac, ETH_TYPE_ARP, &arp)
}

/// Pure software self-test for `PacketPool`, Ethernet II & ARP frame encoding.
pub fn frame_self_test() -> bool {
    let mut pool = PacketPool::new();
    let mac = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
    let n = encode_arp_request(&mut pool.bufs[0], mac, [10, 0, 2, 15], [10, 0, 2, 2]);
    let ok_arp = n == Some(42)
        && parse_ethertype(&pool.bufs[0][..42]) == Some(ETH_TYPE_ARP)
        && pool.bufs[0][0..6] == ETH_BROADCAST
        && pool.bufs[0][6..12] == mac
        && pool.bufs[0][38..42] == [10, 0, 2, 2];
    let ok_short = parse_ethertype(&[0u8; 8]).is_none();
    pool.clear(0);
    let ok_clear = pool.bufs[0][0] == 0 && pool.bufs[0][41] == 0;
    let aligned = core::mem::align_of::<PacketPool>() == 16;
    ok_arp && ok_short && ok_clear && aligned
}


pub const IP_PROTO_ICMP: u8 = 1;

/// Computes RFC 1071 one's-complement Internet checksum.
pub fn internet_checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut i = 0usize;
    while i + 1 < data.len() {
        sum += u16::from_be_bytes([data[i], data[i + 1]]) as u32;
        i += 2;
    }
    if i < data.len() {
        sum += (data[i] as u32) << 8;
    }
    while (sum >> 16) != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// Encodes a 20-byte RFC 791 IPv4 header + payload into `out`, returning total length.
pub fn encode_ipv4_packet(
    out: &mut [u8],
    src_ip: [u8; 4],
    dst_ip: [u8; 4],
    proto: u8,
    payload: &[u8],
) -> Option<usize> {
    let total = 20 + payload.len();
    if total > out.len() || total > u16::MAX as usize {
        return None;
    }
    out[0] = 0x45; // IPv4, IHL = 5 (20 bytes)
    out[1] = 0x00; // DSCP/ECN
    out[2..4].copy_from_slice(&(total as u16).to_be_bytes());
    out[4..6].copy_from_slice(&1u16.to_be_bytes()); // Identification
    out[6..8].copy_from_slice(&0x4000u16.to_be_bytes()); // Don't Fragment
    out[8] = 64; // TTL
    out[9] = proto;
    out[10..12].copy_from_slice(&[0, 0]);
    out[12..16].copy_from_slice(&src_ip);
    out[16..20].copy_from_slice(&dst_ip);
    let csum = internet_checksum(&out[0..20]);
    out[10..12].copy_from_slice(&csum.to_be_bytes());
    out[20..total].copy_from_slice(payload);
    Some(total)
}

/// Encodes an RFC 792 ICMP Echo Request (Type 8, Code 0) into `out`.
pub fn encode_icmp_echo_request(out: &mut [u8], id: u16, seq: u16, payload: &[u8]) -> Option<usize> {
    let total = 8 + payload.len();
    if total > out.len() {
        return None;
    }
    out[0] = 8; // Echo Request
    out[1] = 0; // Code 0
    out[2..4].copy_from_slice(&[0, 0]);
    out[4..6].copy_from_slice(&id.to_be_bytes());
    out[6..8].copy_from_slice(&seq.to_be_bytes());
    out[8..total].copy_from_slice(payload);
    let csum = internet_checksum(&out[0..total]);
    out[2..4].copy_from_slice(&csum.to_be_bytes());
    Some(total)
}

/// Encodes a complete Ethernet II -> IPv4 -> ICMP Echo Request wire frame into `out`.
pub fn encode_eth_icmp_ping(
    out: &mut [u8],
    dst_mac: [u8; 6],
    src_mac: [u8; 6],
    src_ip: [u8; 4],
    dst_ip: [u8; 4],
    id: u16,
    seq: u16,
    payload: &[u8],
) -> Option<usize> {
    let mut icmp_buf = [0u8; 128];
    let icmp_len = encode_icmp_echo_request(&mut icmp_buf, id, seq, payload)?;
    let mut ip_buf = [0u8; 160];
    let ip_len = encode_ipv4_packet(&mut ip_buf, src_ip, dst_ip, IP_PROTO_ICMP, &icmp_buf[..icmp_len])?;
    encode_eth_frame(out, dst_mac, src_mac, ETH_TYPE_IPV4, &ip_buf[..ip_len])
}

/// Pure software self-test verifying RFC 1071/791/792 wire checksums end-to-end.
pub fn l3_self_test() -> bool {
    let mut frame = [0u8; PKT_BUF_SIZE];
    let src_mac = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
    let dst_mac = [0x52, 0x55, 0x0A, 0x00, 0x02, 0x02];
    let n = encode_eth_icmp_ping(&mut frame, dst_mac, src_mac, [10, 0, 2, 15], [10, 0, 2, 2], 1, 1, b"TSOS");
    let expected = 14 + 20 + 8 + 4;
    if n != Some(expected) {
        return false;
    }
    let ok_eth = parse_ethertype(&frame[..expected]) == Some(ETH_TYPE_IPV4);
    let ok_ip_csum = internet_checksum(&frame[14..34]) == 0;
    let ok_icmp_csum = internet_checksum(&frame[34..expected]) == 0;
    let ok_ip_ver = frame[14] == 0x45 && frame[23] == IP_PROTO_ICMP;
    let ok_bounds = encode_ipv4_packet(&mut [0u8; 10], [0; 4], [0; 4], IP_PROTO_ICMP, &[]).is_none();
    ok_eth && ok_ip_csum && ok_icmp_csum && ok_ip_ver && ok_bounds
}

/// Parsed RFC 791 IPv4 header metadata.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Ipv4Header {
    pub ihl_bytes: usize,
    pub total_len: usize,
    pub proto: u8,
    pub src_ip: [u8; 4],
    pub dst_ip: [u8; 4],
}

/// Validates and parses an RFC 791 IPv4 header (version 4, IHL >= 5, checksum == 0).
pub fn parse_ipv4_header(pkt: &[u8]) -> Option<Ipv4Header> {
    if pkt.len() < 20 || (pkt[0] >> 4) != 4 {
        return None;
    }
    let ihl_bytes = ((pkt[0] & 0x0F) as usize) * 4;
    if ihl_bytes < 20 || pkt.len() < ihl_bytes {
        return None;
    }
    let total_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    if total_len < ihl_bytes || pkt.len() < total_len {
        return None;
    }
    if internet_checksum(&pkt[..ihl_bytes]) != 0 {
        return None;
    }
    let mut src_ip = [0u8; 4];
    let mut dst_ip = [0u8; 4];
    src_ip.copy_from_slice(&pkt[12..16]);
    dst_ip.copy_from_slice(&pkt[16..20]);
    Some(Ipv4Header { ihl_bytes, total_len, proto: pkt[9], src_ip, dst_ip })
}

/// Parses an RFC 826 ARP Reply (OPER=2) from a full Ethernet II frame, returning `(sender_mac, sender_ip)`.
pub fn parse_arp_reply(frame: &[u8]) -> Option<([u8; 6], [u8; 4])> {
    if frame.len() < 42 || parse_ethertype(frame) != Some(ETH_TYPE_ARP) {
        return None;
    }
    let a = &frame[14..42];
    if u16::from_be_bytes([a[0], a[1]]) != 1
        || u16::from_be_bytes([a[2], a[3]]) != ETH_TYPE_IPV4
        || a[4] != 6
        || a[5] != 4
        || u16::from_be_bytes([a[6], a[7]]) != 2
    {
        return None;
    }
    let mut sha = [0u8; 6];
    let mut spa = [0u8; 4];
    sha.copy_from_slice(&a[8..14]);
    spa.copy_from_slice(&a[14..18]);
    Some((sha, spa))
}

/// Validates an RFC 792 ICMP Echo Reply (Type 0, Code 0) and returns `(id, seq)`.
pub fn parse_icmp_echo_reply(icmp: &[u8]) -> Option<(u16, u16)> {
    if icmp.len() < 8 || icmp[0] != 0 || icmp[1] != 0 {
        return None;
    }
    if internet_checksum(icmp) != 0 {
        return None;
    }
    let id = u16::from_be_bytes([icmp[4], icmp[5]]);
    let seq = u16::from_be_bytes([icmp[6], icmp[7]]);
    Some((id, seq))
}

/// Pure software self-test for RX wire decoders (valid frames + corruption rejection).
pub fn rx_decode_self_test() -> bool {
    let mut frame = [0u8; PKT_BUF_SIZE];
    let src_mac = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
    let dst_mac = [0x52, 0x55, 0x0A, 0x00, 0x02, 0x02];
    let n = match encode_eth_icmp_ping(&mut frame, dst_mac, src_mac, [10, 0, 2, 15], [10, 0, 2, 2], 7, 3, b"OK") {
        Some(len) => len,
        None => return false,
    };
    let hdr = match parse_ipv4_header(&frame[14..n]) {
        Some(h) => h,
        None => return false,
    };
    let ok_ip = hdr.ihl_bytes == 20 && hdr.proto == IP_PROTO_ICMP && hdr.dst_ip == [10, 0, 2, 2];
    // Corrupt one IPv4 byte and confirm checksum check rejects it
    let mut bad_ip = frame[14..n].to_vec();
    bad_ip[19] ^= 0xFF;
    let ok_bad_ip = parse_ipv4_header(&bad_ip).is_none();
    // Flip ICMP Echo Request (8) into Echo Reply (0) and recompute checksum
    let mut icmp = frame[34..n].to_vec();
    icmp[0] = 0;
    icmp[2] = 0;
    icmp[3] = 0;
    let cs = internet_checksum(&icmp);
    icmp[2..4].copy_from_slice(&cs.to_be_bytes());
    let ok_icmp = parse_icmp_echo_reply(&icmp) == Some((7, 3));
    // Build minimal ARP Reply frame
    let mut arp_frame = [0u8; 42];
    let _ = encode_arp_request(&mut arp_frame, dst_mac, [10, 0, 2, 2], [10, 0, 2, 15]);
    arp_frame[21] = 2; // OPER: Reply
    let ok_arp = parse_arp_reply(&arp_frame) == Some((dst_mac, [10, 0, 2, 2]));
    ok_ip && ok_bad_ip && ok_icmp && ok_arp
}

pub const IP_PROTO_UDP: u8 = 17;
pub const UDP_HEADER_LEN: usize = 8;
pub const DNS_PORT: u16 = 53;

/// Parsed RFC 768 UDP header metadata.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct UdpHeader {
    pub src_port: u16,
    pub dst_port: u16,
    pub len: u16,
    pub checksum: u16,
}

/// Encodes an RFC 768 UDP header + payload into `out` (IPv4 checksum optional = 0).
pub fn encode_udp_datagram(src_port: u16, dst_port: u16, payload: &[u8], out: &mut [u8]) -> Option<usize> {
    let total = UDP_HEADER_LEN.checked_add(payload.len())?;
    if total > out.len() || total > u16::MAX as usize {
        return None;
    }
    out[0..2].copy_from_slice(&src_port.to_be_bytes());
    out[2..4].copy_from_slice(&dst_port.to_be_bytes());
    out[4..6].copy_from_slice(&(total as u16).to_be_bytes());
    out[6..8].copy_from_slice(&0u16.to_be_bytes());
    out[8..total].copy_from_slice(payload);
    Some(total)
}

/// Strictly validates and parses an 8-byte RFC 768 UDP header.
pub fn parse_udp_header(buf: &[u8]) -> Option<UdpHeader> {
    if buf.len() < UDP_HEADER_LEN {
        return None;
    }
    let len = u16::from_be_bytes([buf[4], buf[5]]);
    if (len as usize) < UDP_HEADER_LEN || (len as usize) > buf.len() {
        return None;
    }
    Some(UdpHeader {
        src_port: u16::from_be_bytes([buf[0], buf[1]]),
        dst_port: u16::from_be_bytes([buf[2], buf[3]]),
        len,
        checksum: u16::from_be_bytes([buf[6], buf[7]]),
    })
}

/// Encodes a standard RFC 1035 DNS A-record query (`RD=1`, `QDCOUNT=1`) into `out`.
pub fn encode_dns_query_a(tx_id: u16, hostname: &str, out: &mut [u8]) -> Option<usize> {
    if hostname.is_empty() || out.len() < 12 + 5 {
        return None;
    }
    out[0..12].fill(0);
    out[0..2].copy_from_slice(&tx_id.to_be_bytes());
    out[2..4].copy_from_slice(&0x0100u16.to_be_bytes()); // Recursion Desired
    out[4..6].copy_from_slice(&1u16.to_be_bytes());      // QDCOUNT = 1

    let mut pos = 12usize;
    for label in hostname.split('.') {
        let lb = label.as_bytes();
        if lb.is_empty() || lb.len() > 63 || pos + 1 + lb.len() + 5 > out.len() {
            return None;
        }
        out[pos] = lb.len() as u8;
        pos += 1;
        out[pos..pos + lb.len()].copy_from_slice(lb);
        pos += lb.len();
    }
    out[pos] = 0; // Root terminator
    pos += 1;
    out[pos..pos + 2].copy_from_slice(&1u16.to_be_bytes()); // QTYPE = A
    out[pos + 2..pos + 4].copy_from_slice(&1u16.to_be_bytes()); // QCLASS = IN
    Some(pos + 4)
}

/// Self-test for RFC 768 UDP codec & RFC 1035 DNS A-record query framing.
pub fn l4_self_test() -> bool {
    let mut dns = [0u8; 64];
    let Some(dns_len) = encode_dns_query_a(0x4242, "tsos.dev", &mut dns) else {
        return false;
    };
    let ok_dns = dns_len == 26
        && dns[12] == 4
        && &dns[13..17] == b"tsos"
        && dns[17] == 3
        && &dns[18..21] == b"dev"
        && dns[21] == 0
        && u16::from_be_bytes([dns[22], dns[23]]) == 1
        && u16::from_be_bytes([dns[24], dns[25]]) == 1;

    let mut udp = [0u8; 96];
    let Some(udp_len) = encode_udp_datagram(49152, DNS_PORT, &dns[..dns_len], &mut udp) else {
        return false;
    };
    let ok_udp = parse_udp_header(&udp[..udp_len])
        .map(|h| h.src_port == 49152 && h.dst_port == DNS_PORT && h.len as usize == udp_len)
        .unwrap_or(false);

    let ok_reject = parse_udp_header(&udp[..4]).is_none()
        && encode_dns_query_a(1, "bad..host", &mut dns).is_none()
        && encode_dns_query_a(1, "", &mut dns).is_none();

    let _ = IP_PROTO_UDP;
    ok_dns && ok_udp && ok_reject
}

/// Advances past a DNS wire name (handling labels or `0xC0` compression pointers).
fn skip_dns_name(pkt: &[u8], mut offset: usize) -> Option<usize> {
    let mut jumps = 0usize;
    loop {
        if offset >= pkt.len() || jumps > 8 {
            return None;
        }
        let len = pkt[offset];
        if len == 0 {
            return Some(offset + 1);
        }
        if (len & 0xC0) == 0xC0 {
            if offset + 1 >= pkt.len() {
                return None;
            }
            return Some(offset + 2);
        }
        if (len & 0xC0) != 0 {
            return None;
        }
        offset = offset.checked_add(1 + len as usize)?;
        jumps += 1;
    }
}

/// Parses an RFC 1035 DNS response matching `expected_tx` and returns the first IPv4 A record.
pub fn parse_dns_a_response(pkt: &[u8], expected_tx: u16) -> Option<[u8; 4]> {
    if pkt.len() < 12 {
        return None;
    }
    let tx_id = u16::from_be_bytes([pkt[0], pkt[1]]);
    let flags = u16::from_be_bytes([pkt[2], pkt[3]]);
    let qdcount = u16::from_be_bytes([pkt[4], pkt[5]]);
    let ancount = u16::from_be_bytes([pkt[6], pkt[7]]);
    // Require matching tx_id, QR=1 (response), RCODE=0 (NOERROR), and at least 1 answer
    if tx_id != expected_tx || (flags & 0x8000) == 0 || (flags & 0x000F) != 0 || ancount == 0 {
        return None;
    }

    let mut pos = 12usize;
    for _ in 0..qdcount {
        pos = skip_dns_name(pkt, pos)?;
        pos = pos.checked_add(4)?; // QTYPE + QCLASS
        if pos > pkt.len() {
            return None;
        }
    }
    for _ in 0..ancount {
        pos = skip_dns_name(pkt, pos)?;
        if pos + 10 > pkt.len() {
            return None;
        }
        let rtype = u16::from_be_bytes([pkt[pos], pkt[pos + 1]]);
        let rclass = u16::from_be_bytes([pkt[pos + 2], pkt[pos + 3]]);
        let rdlen = u16::from_be_bytes([pkt[pos + 8], pkt[pos + 9]]) as usize;
        pos += 10;
        if pos + rdlen > pkt.len() {
            return None;
        }
        if rtype == 1 && rclass == 1 && rdlen == 4 {
            return Some([pkt[pos], pkt[pos + 1], pkt[pos + 2], pkt[pos + 3]]);
        }
        pos += rdlen;
    }
    None
}

/// Self-test for RFC 1035 DNS A-record response parsing, compression pointers & error rejection.
pub fn dns_rx_self_test() -> bool {
    let mut pkt = [0u8; 64];
    let Some(qlen) = encode_dns_query_a(0xCAFE, "tsos.dev", &mut pkt) else {
        return false;
    };
    pkt[2..4].copy_from_slice(&0x8180u16.to_be_bytes()); // QR=1, RD=1, RA=1, NOERROR
    pkt[6..8].copy_from_slice(&1u16.to_be_bytes());      // ANCOUNT=1
    let mut p = qlen;
    pkt[p..p + 2].copy_from_slice(&0xC00Cu16.to_be_bytes()); p += 2; // Ptr to offset 12
    pkt[p..p + 2].copy_from_slice(&1u16.to_be_bytes()); p += 2;      // TYPE = A
    pkt[p..p + 2].copy_from_slice(&1u16.to_be_bytes()); p += 2;      // CLASS = IN
    pkt[p..p + 4].copy_from_slice(&60u32.to_be_bytes()); p += 4;     // TTL = 60s
    pkt[p..p + 2].copy_from_slice(&4u16.to_be_bytes()); p += 2;      // RDLENGTH = 4
    pkt[p..p + 4].copy_from_slice(&[93, 184, 216, 34]); p += 4;

    let ok_valid = parse_dns_a_response(&pkt[..p], 0xCAFE) == Some([93, 184, 216, 34]);
    let ok_bad_tx = parse_dns_a_response(&pkt[..p], 0x1234).is_none();

    let mut nx = pkt;
    nx[3] = 0x83; // RCODE = NXDOMAIN (3)
    let ok_nx = parse_dns_a_response(&nx[..p], 0xCAFE).is_none();

    let ok_trunc = parse_dns_a_response(&pkt[..p - 1], 0xCAFE).is_none();
    ok_valid && ok_bad_tx && ok_nx && ok_trunc
}

/// Standard RFC 2131/2132 DHCP ports & magic cookie.
pub const DHCP_CLIENT_PORT: u16 = 68;
pub const DHCP_SERVER_PORT: u16 = 67;
pub const DHCP_MAGIC_COOKIE: [u8; 4] = [99, 130, 83, 99];
pub const DHCP_DISCOVER_MIN_LEN: usize = 250;

/// Encodes a standard RFC 2131/2132 DHCP DISCOVER payload (BOOTREQUEST + Opt 53/55/255).
pub fn encode_dhcp_discover(xid: u32, mac: [u8; 6], out: &mut [u8]) -> Option<usize> {
    if out.len() < DHCP_DISCOVER_MIN_LEN {
        return None;
    }
    out[..DHCP_DISCOVER_MIN_LEN].fill(0);
    out[0] = 1; // BOOTREQUEST
    out[1] = 1; // HTYPE = Ethernet
    out[2] = 6; // HLEN = 6
    out[4..8].copy_from_slice(&xid.to_be_bytes());
    out[10..12].copy_from_slice(&0x8000u16.to_be_bytes()); // Broadcast flag
    out[28..34].copy_from_slice(&mac);
    out[236..240].copy_from_slice(&DHCP_MAGIC_COOKIE);
    // Option 53: DHCP Message Type = DISCOVER (1)
    out[240] = 53;
    out[241] = 1;
    out[242] = 1;
    // Option 55: Parameter Request List (Subnet Mask=1, Router=3, DNS=6)
    out[243] = 55;
    out[244] = 3;
    out[245] = 1;
    out[246] = 3;
    out[247] = 6;
    // Option 255: End
    out[248] = 255;
    Some(DHCP_DISCOVER_MIN_LEN)
}

/// Self-test for RFC 2131/2132 DHCP DISCOVER wire framing & buffer bounds guard.
pub fn dhcp_tx_self_test() -> bool {
    let mut pkt = [0u8; 300];
    let mac = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
    let xid: u32 = 0x5453_4F53; // "TSOS"
    let Some(n) = encode_dhcp_discover(xid, mac, &mut pkt) else {
        return false;
    };
    let ok_hdr = n == DHCP_DISCOVER_MIN_LEN
        && pkt[0] == 1
        && pkt[1] == 1
        && pkt[2] == 6
        && u32::from_be_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]) == xid
        && pkt[28..34] == mac
        && pkt[236..240] == DHCP_MAGIC_COOKIE
        && pkt[240..243] == [53, 1, 1]
        && pkt[248] == 255;
    let ok_small = encode_dhcp_discover(xid, mac, &mut pkt[..100]).is_none();
    let _ = (DHCP_CLIENT_PORT, DHCP_SERVER_PORT);
    ok_hdr && ok_small
}

/// Parsed RFC 2131/2132 IPv4 DHCP lease parameters from an OFFER or ACK reply.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DhcpLease {
    pub yiaddr: [u8; 4],
    pub msg_type: u8,
    pub subnet: [u8; 4],
    pub router: [u8; 4],
    pub dns: [u8; 4],
    pub lease_secs: u32,
}

/// Parses a DHCP BOOTREPLY (`OFFER`=2 or `ACK`=5) matching `expected_xid`.
pub fn parse_dhcp_offer_ack(pkt: &[u8], expected_xid: u32) -> Option<DhcpLease> {
    if pkt.len() < 240 || pkt[0] != 2 || pkt[236..240] != DHCP_MAGIC_COOKIE {
        return None;
    }
    let xid = u32::from_be_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]);
    if xid != expected_xid {
        return None;
    }
    let mut lease = DhcpLease {
        yiaddr: [pkt[16], pkt[17], pkt[18], pkt[19]],
        msg_type: 0,
        subnet: [0; 4],
        router: [0; 4],
        dns: [0; 4],
        lease_secs: 0,
    };
    let mut pos = 240usize;
    while pos < pkt.len() {
        let opt = pkt[pos];
        if opt == 0 {
            pos += 1;
            continue;
        }
        if opt == 255 {
            break;
        }
        if pos + 1 >= pkt.len() {
            return None;
        }
        let olen = pkt[pos + 1] as usize;
        pos += 2;
        if pos + olen > pkt.len() {
            return None;
        }
        match opt {
            53 if olen >= 1 => lease.msg_type = pkt[pos],
            1 if olen >= 4 => lease.subnet.copy_from_slice(&pkt[pos..pos + 4]),
            3 if olen >= 4 => lease.router.copy_from_slice(&pkt[pos..pos + 4]),
            6 if olen >= 4 => lease.dns.copy_from_slice(&pkt[pos..pos + 4]),
            51 if olen >= 4 => lease.lease_secs = u32::from_be_bytes([pkt[pos], pkt[pos + 1], pkt[pos + 2], pkt[pos + 3]]),
            _ => {}
        }
        pos += olen;
    }
    if lease.msg_type == 2 || lease.msg_type == 5 {
        Some(lease)
    } else {
        None
    }
}

/// Self-test for DHCP OFFER/ACK TLV option parsing, xid mismatch & truncation guards.
pub fn dhcp_rx_self_test() -> bool {
    let mut pkt = [0u8; 272];
    let xid: u32 = 0x5453_4F53;
    pkt[0] = 2; // BOOTREPLY
    pkt[4..8].copy_from_slice(&xid.to_be_bytes());
    pkt[16..20].copy_from_slice(&[10, 0, 2, 15]);
    pkt[236..240].copy_from_slice(&DHCP_MAGIC_COOKIE);
    let opts: &[u8] = &[
        53, 1, 2,                       // OFFER
        1, 4, 255, 255, 255, 0,         // Subnet
        3, 4, 10, 0, 2, 2,              // Router
        6, 4, 10, 0, 2, 3,              // DNS
        51, 4, 0, 1, 0x51, 0x80,        // Lease = 86400s
        255,                            // End
    ];
    pkt[240..240 + opts.len()].copy_from_slice(opts);

    let ok_valid = parse_dhcp_offer_ack(&pkt[..240 + opts.len()], xid)
        .map(|l| {
            l.yiaddr == [10, 0, 2, 15]
                && l.msg_type == 2
                && l.subnet == [255, 255, 255, 0]
                && l.router == [10, 0, 2, 2]
                && l.dns == [10, 0, 2, 3]
                && l.lease_secs == 86400
        })
        .unwrap_or(false);
    let ok_bad_xid = parse_dhcp_offer_ack(&pkt[..240 + opts.len()], 0xDEAD_BEEF).is_none();
    let ok_trunc = parse_dhcp_offer_ack(&pkt[..246], xid).is_none();
    ok_valid && ok_bad_xid && ok_trunc
}

pub const IP_PROTO_TCP: u8 = 6;

pub const TCP_HEADER_MIN_LEN: usize = 20;
pub const TCP_FLAG_FIN: u8 = 0x01;
pub const TCP_FLAG_SYN: u8 = 0x02;
pub const TCP_FLAG_RST: u8 = 0x04;
pub const TCP_FLAG_PSH: u8 = 0x08;
pub const TCP_FLAG_ACK: u8 = 0x10;

/// Parsed RFC 793 TCP header metadata.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TcpHeader {
    pub src_port: u16,
    pub dst_port: u16,
    pub seq: u32,
    pub ack: u32,
    pub data_offset_bytes: usize,
    pub flags: u8,
    pub window: u16,
}

/// Encodes a 20-byte RFC 793 TCP header + optional payload into `out`.
pub fn encode_tcp_segment(
    src_port: u16,
    dst_port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    window: u16,
    payload: &[u8],
    out: &mut [u8],
) -> Option<usize> {
    let total = TCP_HEADER_MIN_LEN.checked_add(payload.len())?;
    if total > out.len() {
        return None;
    }
    out[0..2].copy_from_slice(&src_port.to_be_bytes());
    out[2..4].copy_from_slice(&dst_port.to_be_bytes());
    out[4..8].copy_from_slice(&seq.to_be_bytes());
    out[8..12].copy_from_slice(&ack.to_be_bytes());
    out[12] = 0x50; // Data offset = 5 (20 bytes), reserved = 0
    out[13] = flags;
    out[14..16].copy_from_slice(&window.to_be_bytes());
    out[16..20].fill(0); // Checksum + urgent pointer
    out[20..total].copy_from_slice(payload);
    Some(total)
}

/// Strictly validates and parses an RFC 793 TCP header.
pub fn parse_tcp_header(buf: &[u8]) -> Option<TcpHeader> {
    if buf.len() < TCP_HEADER_MIN_LEN {
        return None;
    }
    let data_offset_bytes = ((buf[12] >> 4) as usize) * 4;
    if data_offset_bytes < TCP_HEADER_MIN_LEN || data_offset_bytes > buf.len() {
        return None;
    }
    Some(TcpHeader {
        src_port: u16::from_be_bytes([buf[0], buf[1]]),
        dst_port: u16::from_be_bytes([buf[2], buf[3]]),
        seq: u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]),
        ack: u32::from_be_bytes([buf[8], buf[9], buf[10], buf[11]]),
        data_offset_bytes,
        flags: buf[13],
        window: u16::from_be_bytes([buf[14], buf[15]]),
    })
}

/// Self-test for RFC 793 TCP SYN/ACK/PSH encoding, parsing & invalid data-offset rejection.
pub fn tcp_abi_self_test() -> bool {
    let mut seg = [0u8; 64];
    let Some(n1) = encode_tcp_segment(49152, 80, 0x0102_0304, 0, TCP_FLAG_SYN, 65535, &[], &mut seg) else {
        return false;
    };
    let ok_syn = n1 == 20
        && parse_tcp_header(&seg[..n1])
            .map(|h| h.src_port == 49152 && h.dst_port == 80 && h.seq == 0x0102_0304 && h.flags == TCP_FLAG_SYN && h.window == 65535)
            .unwrap_or(false);

    let payload = b"GET / HTTP/1.1
";
    let Some(n2) = encode_tcp_segment(49152, 80, 0x0102_0305, 0x0A0B_0C0D, TCP_FLAG_PSH | TCP_FLAG_ACK, 32768, payload, &mut seg) else {
        return false;
    };
    let ok_psh = n2 == 20 + payload.len()
        && parse_tcp_header(&seg[..n2])
            .map(|h| h.flags == (TCP_FLAG_PSH | TCP_FLAG_ACK) && h.ack == 0x0A0B_0C0D)
            .unwrap_or(false);

    let mut bad = seg;
    bad[12] = 0x30; // Invalid data offset (12 bytes < 20)
    let ok_guard = parse_tcp_header(&bad[..n2]).is_none() && parse_tcp_header(&seg[..10]).is_none();

    let _ = (IP_PROTO_TCP, TCP_FLAG_FIN, TCP_FLAG_RST);
    ok_syn && ok_psh && ok_guard
}

/// Computes RFC 793 TCP checksum over the 12-byte IPv4 pseudo-header + TCP segment.
pub fn tcp_checksum_ipv4(src_ip: [u8; 4], dst_ip: [u8; 4], tcp_seg: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    sum += u16::from_be_bytes([src_ip[0], src_ip[1]]) as u32;
    sum += u16::from_be_bytes([src_ip[2], src_ip[3]]) as u32;
    sum += u16::from_be_bytes([dst_ip[0], dst_ip[1]]) as u32;
    sum += u16::from_be_bytes([dst_ip[2], dst_ip[3]]) as u32;
    sum += IP_PROTO_TCP as u32;
    sum += tcp_seg.len() as u32;
    let mut i = 0usize;
    while i + 1 < tcp_seg.len() {
        sum += u16::from_be_bytes([tcp_seg[i], tcp_seg[i + 1]]) as u32;
        i += 2;
    }
    if i < tcp_seg.len() {
        sum += (tcp_seg[i] as u32) << 8;
    }
    while (sum >> 16) != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// Minimal RFC 793 client TCP connection states.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TcpState {
    Closed,
    SynSent,
    Established,
    FinWait1,
}

/// Deterministic zero-alloc TCP client handshake & teardown state machine.
#[derive(Clone, Copy)]
pub struct TcpConn {
    pub state: TcpState,
    pub snd_nxt: u32,
    pub rcv_nxt: u32,
}

impl TcpConn {
    pub const fn new() -> Self {
        Self { state: TcpState::Closed, snd_nxt: 0, rcv_nxt: 0 }
    }

    /// Initiates active open (`Closed -> SynSent`), returning `(seq, SYN)`.
    pub fn start_connect(&mut self, isn: u32) -> Option<(u32, u8)> {
        if self.state != TcpState::Closed {
            return None;
        }
        self.state = TcpState::SynSent;
        self.snd_nxt = isn.wrapping_add(1);
        Some((isn, TCP_FLAG_SYN))
    }

    /// Processes an incoming TCP header, optionally returning `(seq, ack, flags)` reply.
    pub fn on_segment(&mut self, hdr: &TcpHeader) -> Option<(u32, u32, u8)> {
        if (hdr.flags & TCP_FLAG_RST) != 0 {
            self.state = TcpState::Closed;
            return None;
        }
        match self.state {
            TcpState::SynSent => {
                if (hdr.flags & (TCP_FLAG_SYN | TCP_FLAG_ACK)) == (TCP_FLAG_SYN | TCP_FLAG_ACK)
                    && hdr.ack == self.snd_nxt
                {
                    self.rcv_nxt = hdr.seq.wrapping_add(1);
                    self.state = TcpState::Established;
                    Some((self.snd_nxt, self.rcv_nxt, TCP_FLAG_ACK))
                } else {
                    None
                }
            }
            TcpState::Established | TcpState::FinWait1 => {
                if (hdr.flags & TCP_FLAG_FIN) != 0 {
                    self.rcv_nxt = hdr.seq.wrapping_add(1);
                    self.state = TcpState::Closed;
                    Some((self.snd_nxt, self.rcv_nxt, TCP_FLAG_ACK))
                } else {
                    None
                }
            }
            TcpState::Closed => None,
        }
    }

    /// Initiates graceful close (`Established -> FinWait1`), returning `(seq, ack, FIN|ACK)`.
    pub fn start_close(&mut self) -> Option<(u32, u32, u8)> {
        if self.state != TcpState::Established {
            return None;
        }
        let seq = self.snd_nxt;
        self.snd_nxt = self.snd_nxt.wrapping_add(1);
        self.state = TcpState::FinWait1;
        Some((seq, self.rcv_nxt, TCP_FLAG_FIN | TCP_FLAG_ACK))
    }
}

/// Self-test for TCP pseudo-header checksum, 3-way handshake, FIN close & RST abort.
pub fn tcp_fsm_self_test() -> bool {
    let mut seg = [0u8; 32];
    let Some(n) = encode_tcp_segment(49152, 80, 1000, 0, TCP_FLAG_SYN, 65535, &[], &mut seg) else {
        return false;
    };
    let csum = tcp_checksum_ipv4([10, 0, 2, 15], [93, 184, 216, 34], &seg[..n]);
    seg[16..18].copy_from_slice(&csum.to_be_bytes());
    let ok_csum = tcp_checksum_ipv4([10, 0, 2, 15], [93, 184, 216, 34], &seg[..n]) == 0;

    let mut c = TcpConn::new();
    let ok_syn = c.start_connect(1000) == Some((1000, TCP_FLAG_SYN)) && c.state == TcpState::SynSent;
    let synack = TcpHeader { src_port: 80, dst_port: 49152, seq: 5000, ack: 1001, data_offset_bytes: 20, flags: TCP_FLAG_SYN | TCP_FLAG_ACK, window: 65535 };
    let ok_est = c.on_segment(&synack) == Some((1001, 5001, TCP_FLAG_ACK)) && c.state == TcpState::Established;
    let ok_fin_tx = c.start_close() == Some((1001, 5001, TCP_FLAG_FIN | TCP_FLAG_ACK)) && c.state == TcpState::FinWait1;
    let fin_rx = TcpHeader { src_port: 80, dst_port: 49152, seq: 5001, ack: 1002, data_offset_bytes: 20, flags: TCP_FLAG_FIN | TCP_FLAG_ACK, window: 65535 };
    let ok_closed = c.on_segment(&fin_rx) == Some((1002, 5002, TCP_FLAG_ACK)) && c.state == TcpState::Closed;

    let mut c2 = TcpConn::new();
    let _ = c2.start_connect(2000);
    let rst = TcpHeader { src_port: 80, dst_port: 49152, seq: 0, ack: 0, data_offset_bytes: 20, flags: TCP_FLAG_RST, window: 0 };
    let _ = c2.on_segment(&rst);
    let ok_rst = c2.state == TcpState::Closed;

    ok_csum && ok_syn && ok_est && ok_fin_tx && ok_closed && ok_rst
}

/// Parsed HTTP/1.1 response status line & body offset metadata.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HttpResponseMeta {
    pub status_code: u16,
    pub body_offset: usize,
    pub content_len: Option<usize>,
}

/// Encodes a clean HTTP/1.1 GET request into `out`, returning byte length.
pub fn encode_http_get(host: &str, path: &str, out: &mut [u8]) -> Option<usize> {
    if host.is_empty() || path.is_empty() || !path.starts_with('/') {
        return None;
    }
    let parts: [&[u8]; 5] = [
        b"GET ",
        path.as_bytes(),
        b" HTTP/1.1\r\nHost: ",
        host.as_bytes(),
        b"\r\nUser-Agent: TrakshaOS\r\nConnection: close\r\n\r\n",
    ];
    let mut pos = 0usize;
    for p in parts {
        if pos + p.len() > out.len() {
            return None;
        }
        out[pos..pos + p.len()].copy_from_slice(p);
        pos += p.len();
    }
    Some(pos)
}

fn parse_ascii_u32(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut val: u32 = 0;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        val = val.checked_mul(10)?.checked_add((b - b'0') as u32)?;
    }
    Some(val)
}

/// Parses an HTTP/1.x status code, CRLFCRLF body boundary & optional Content-Length.
pub fn parse_http_response(buf: &[u8]) -> Option<HttpResponseMeta> {
    if !buf.starts_with(b"HTTP/1.") || buf.len() < 12 || buf[8] != b' ' {
        return None;
    }
    let status_code = parse_ascii_u32(&buf[9..12])? as u16;
    let body_offset = buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)?;
    let headers = &buf[..body_offset - 2];
    let mut content_len: Option<usize> = None;
    for line in headers.split(|&b| b == b'\n') {
        let trimmed = line.strip_suffix(b"\r").unwrap_or(line);
        if trimmed.len() >= 15 && trimmed[..15].eq_ignore_ascii_case(b"content-length:") {
            let mut rest = &trimmed[15..];
            while let Some(&b' ') = rest.first() {
                rest = &rest[1..];
            }
            if let Some(n) = parse_ascii_u32(rest) {
                content_len = Some(n as usize);
            }
        }
    }
    Some(HttpResponseMeta { status_code, body_offset, content_len })
}

/// Self-test for HTTP/1.1 GET framing, status/Content-Length parsing & invalid input rejection.
pub fn http_abi_self_test() -> bool {
    let mut req = [0u8; 128];
    let Some(n) = encode_http_get("tsos.dev", "/health", &mut req) else {
        return false;
    };
    let ok_req = req[..n].starts_with(b"GET /health HTTP/1.1\r\nHost: tsos.dev\r\n")
        && req[..n].ends_with(b"\r\n\r\n");

    let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nTSOS";
    let ok_resp = parse_http_response(raw)
        .map(|m| m.status_code == 200 && m.content_len == Some(4) && &raw[m.body_offset..] == b"TSOS")
        .unwrap_or(false);

    let ok_guard = encode_http_get("tsos.dev", "no-slash", &mut req).is_none()
        && encode_http_get("", "/", &mut req).is_none()
        && parse_http_response(b"BAD/1.0 200 OK\r\n\r\n").is_none();

    ok_req && ok_resp && ok_guard
}


/// Power-of-two Intel e1000 TX/RX descriptor cursor backed by `tsos_identity::RingCursor`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct E1000DescRing(tsos_identity::RingCursor);

impl E1000DescRing {
    pub const fn new(depth: usize) -> Option<Self> {
        match tsos_identity::RingCursor::new(depth) {
            Some(c) => Some(Self(c)),
            None => None,
        }
    }
    pub fn push(&mut self) -> Option<usize> { self.0.push_slot() }
    pub fn pop(&mut self) -> Option<usize> { self.0.pop_slot() }
}

pub fn e1000_ring_wired_self_test() -> bool {
    if E1000DescRing::new(10).is_some() { return false; }
    let Some(mut r) = E1000DescRing::new(16) else { return false; };
    r.push() == Some(0) && r.pop() == Some(0) && r.pop().is_none()
}

/// Standard Intel 8254x (e1000) register offsets for link status and descriptor rings.
#[allow(dead_code)]
pub const E1000_REG_STATUS: usize = 0x0008;
#[allow(dead_code)]
pub const E1000_STATUS_LU: u32 = 1 << 1;
#[allow(dead_code)]
pub const E1000_REG_RCTRL: usize = 0x0100;
#[allow(dead_code)]
pub const E1000_REG_TCTRL: usize = 0x0400;
#[allow(dead_code)]
pub const E1000_REG_RDBAL: usize = 0x2800;
#[allow(dead_code)]
pub const E1000_REG_RDBAH: usize = 0x2804;
#[allow(dead_code)]
pub const E1000_REG_RDLEN: usize = 0x2808;
#[allow(dead_code)]
pub const E1000_REG_RDH: usize = 0x2810;
#[allow(dead_code)]
pub const E1000_REG_RDT: usize = 0x2818;
#[allow(dead_code)]
pub const E1000_REG_TDBAL: usize = 0x3800;
#[allow(dead_code)]
pub const E1000_REG_TDBAH: usize = 0x3804;
#[allow(dead_code)]
pub const E1000_REG_TDLEN: usize = 0x3808;
#[allow(dead_code)]
pub const E1000_REG_TDH: usize = 0x3810;
#[allow(dead_code)]
pub const E1000_REG_TDT: usize = 0x3818;

/// Hardware legacy 16-byte Intel e1000 RX descriptor.
#[repr(C, align(16))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct E1000RxDesc {
    pub buffer_addr: u64,
    pub length: u16,
    pub checksum: u16,
    pub status: u8,
    pub errors: u8,
    pub special: u16,
}

/// Hardware legacy 16-byte Intel e1000 TX descriptor.
#[repr(C, align(16))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct E1000TxDesc {
    pub buffer_addr: u64,
    pub length: u16,
    pub cso: u8,
    pub cmd: u8,
    pub status: u8,
    pub css: u8,
    pub special: u16,
}

/// Reads the live e1000 `STATUS` MMIO register and returns true when Link Up (`LU`) is set.
/// # Safety
/// `mmio_base` must be a valid mapped e1000 BAR0 virtual address.
#[allow(dead_code)]
pub unsafe fn is_link_up(mmio_base: usize) -> bool {
    let val = core::ptr::read_volatile((mmio_base + E1000_REG_STATUS) as *const u32);
    (val & E1000_STATUS_LU) != 0
}

/// Programs RX descriptor ring base/length/head/tail registers (128-byte aligned length).
/// # Safety
/// `mmio_base` must be mapped BAR0 and `ring_phys` must be DMA-safe 16-byte aligned memory.
#[allow(dead_code)]
pub unsafe fn program_rx_ring(mmio_base: usize, ring_phys: u64, len_bytes: u32, desc_count: u32) -> bool {
    if ring_phys == 0 || (ring_phys & 0x0F) != 0 || len_bytes == 0 || (len_bytes & 0x7F) != 0 || desc_count == 0 {
        return false;
    }
    core::ptr::write_volatile((mmio_base + E1000_REG_RDBAL) as *mut u32, ring_phys as u32);
    core::ptr::write_volatile((mmio_base + E1000_REG_RDBAH) as *mut u32, (ring_phys >> 32) as u32);
    core::ptr::write_volatile((mmio_base + E1000_REG_RDLEN) as *mut u32, len_bytes);
    core::ptr::write_volatile((mmio_base + E1000_REG_RDH) as *mut u32, 0);
    core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, desc_count - 1);
    true
}

/// Programs TX descriptor ring base/length/head/tail registers (128-byte aligned length).
/// # Safety
/// `mmio_base` must be mapped BAR0 and `ring_phys` must be DMA-safe 16-byte aligned memory.
#[allow(dead_code)]
pub unsafe fn program_tx_ring(mmio_base: usize, ring_phys: u64, len_bytes: u32) -> bool {
    if ring_phys == 0 || (ring_phys & 0x0F) != 0 || len_bytes == 0 || (len_bytes & 0x7F) != 0 {
        return false;
    }
    core::ptr::write_volatile((mmio_base + E1000_REG_TDBAL) as *mut u32, ring_phys as u32);
    core::ptr::write_volatile((mmio_base + E1000_REG_TDBAH) as *mut u32, (ring_phys >> 32) as u32);
    core::ptr::write_volatile((mmio_base + E1000_REG_TDLEN) as *mut u32, len_bytes);
    core::ptr::write_volatile((mmio_base + E1000_REG_TDH) as *mut u32, 0);
    core::ptr::write_volatile((mmio_base + E1000_REG_TDT) as *mut u32, 0);
    true
}

/// Live RX demux bridge forwarding raw Ethernet frames through `crate::net::demux_eth_rx_guarded`.
pub fn poll_rx_frame_guarded(
    frame: &[u8],
    guard: &mut crate::net::RxNetGuard,
    now_tick: u64,
) -> crate::net::RxNetAction {
    crate::net::demux_eth_rx_guarded(frame, guard, now_tick)
}

/// Self-test verifying 16-byte descriptor ABI and guarded RX demux bridge wiring.
pub fn e1000_hw_ring_self_test() -> bool {
    let ok_abi = core::mem::size_of::<E1000RxDesc>() == 16
        && core::mem::size_of::<E1000TxDesc>() == 16;
    let mut guard = crate::net::RxNetGuard::new(2, 1, 10);
    let ok_drop = matches!(poll_rx_frame_guarded(&[0u8; 8], &mut guard, 10), crate::net::RxNetAction::Drop);
    ok_abi && ok_drop
}



/// Zero-copy L2 -> L3 -> L4 demux for Ethernet II + IPv4 + UDP frames.
/// Returns `(ipv4_hdr, udp_hdr, udp_payload)` after validating EtherType,
/// IP protocol, header bounds, and UDP total length.
pub fn validate_ipv4_udp_frame(frame: &[u8]) -> Option<(Ipv4Header, UdpHeader, &[u8])> {
    if frame.len() < 14 + 20 + UDP_HEADER_LEN {
        return None;
    }
    if parse_ethertype(frame)? != ETH_TYPE_IPV4 {
        return None;
    }
    let ip_slice = &frame[14..];
    let ip = parse_ipv4_header(ip_slice)?;
    if ip.proto != IP_PROTO_UDP {
        return None;
    }
    let ihl = ip.ihl_bytes as usize;
    if ihl < 20 || ip_slice.len() < ihl + UDP_HEADER_LEN {
        return None;
    }
    let udp_slice = &ip_slice[ihl..];
    let udp = parse_udp_header(udp_slice)?;
    let udp_len = udp.len as usize;
    if udp_len < UDP_HEADER_LEN || udp_len > udp_slice.len() {
        return None;
    }
    Some((ip, udp, &udp_slice[UDP_HEADER_LEN..udp_len]))
}

pub fn e1000_udp_demux_self_test() -> bool {
    let mut udp_buf = [0u8; 32];
    let payload = b"TSOS";
    let Some(udp_len) = encode_udp_datagram(1234, DNS_PORT, payload, &mut udp_buf) else {
        return false;
    };
    let mut ip_buf = [0u8; 64];
    let Some(ip_len) = encode_ipv4_packet(&mut ip_buf, [10, 0, 2, 15], [10, 0, 2, 3], IP_PROTO_UDP, &udp_buf[..udp_len]) else {
        return false;
    };
    let mut frame = [0u8; 128];
    let Some(flen) = encode_eth_frame(&mut frame, ETH_BROADCAST, [0x52, 0x54, 0, 0x12, 0x34, 0x56], ETH_TYPE_IPV4, &ip_buf[..ip_len]) else {
        return false;
    };
    let Some((ip, udp, body)) = validate_ipv4_udp_frame(&frame[..flen]) else {
        return false;
    };
    let bad_short = validate_ipv4_udp_frame(&frame[..20]).is_none();
    ip.proto == IP_PROTO_UDP && udp.dst_port == DNS_PORT && body == payload && bad_short
}


/// Zero-copy L2 -> L3 -> L4 demux for Ethernet II + IPv4 + TCP frames.
/// Returns `(ipv4_hdr, tcp_hdr, tcp_payload)` after validating EtherType,
/// IP protocol, `ip.total_len`, and `tcp.data_offset_bytes` bounds.
pub fn validate_ipv4_tcp_frame(frame: &[u8]) -> Option<(Ipv4Header, TcpHeader, &[u8])> {
    if frame.len() < 14 + 20 + TCP_HEADER_MIN_LEN {
        return None;
    }
    if parse_ethertype(frame)? != ETH_TYPE_IPV4 {
        return None;
    }
    let ip_slice = &frame[14..];
    let ip = parse_ipv4_header(ip_slice)?;
    if ip.proto != IP_PROTO_TCP {
        return None;
    }
    let ihl = ip.ihl_bytes as usize;
    let total_len = ip.total_len as usize;
    if ihl < 20 || total_len < ihl + TCP_HEADER_MIN_LEN || total_len > ip_slice.len() {
        return None;
    }
    let tcp_slice = &ip_slice[ihl..total_len];
    let tcp = parse_tcp_header(tcp_slice)?;
    if tcp.data_offset_bytes < TCP_HEADER_MIN_LEN || tcp.data_offset_bytes > tcp_slice.len() {
        return None;
    }
    Some((ip, tcp, &tcp_slice[tcp.data_offset_bytes..]))
}

pub fn e1000_tcp_demux_self_test() -> bool {
    let payload = b"HELLO";
    let mut tcp_buf = [0u8; 64];
    let Some(tlen) = encode_tcp_segment(5000, 80, 100, 1, TCP_FLAG_PSH | TCP_FLAG_ACK, 4096, payload, &mut tcp_buf) else {
        return false;
    };
    let mut ip_buf = [0u8; 96];
    let Some(ilen) = encode_ipv4_packet(&mut ip_buf, [10, 0, 2, 15], [93, 184, 216, 34], IP_PROTO_TCP, &tcp_buf[..tlen]) else {
        return false;
    };
    let mut frame = [0u8; 160];
    let Some(flen) = encode_eth_frame(&mut frame, ETH_BROADCAST, [0x52, 0x54, 0, 0x12, 0x34, 0x56], ETH_TYPE_IPV4, &ip_buf[..ilen]) else {
        return false;
    };
    let Some((ip, tcp, body)) = validate_ipv4_tcp_frame(&frame[..flen]) else {
        return false;
    };
    let bad_short = validate_ipv4_tcp_frame(&frame[..30]).is_none();
    ip.proto == IP_PROTO_TCP && tcp.dst_port == 80 && tcp.seq == 100 && body == payload && bad_short
}


/// Returns `true` when `(vendor_id, device_id)` matches an Intel e1000/e1000e NIC
/// supported by `e1000::probe`.
pub fn is_intel_e1000_pci_id(vendor_id: u16, device_id: u16) -> bool {
    vendor_id == 0x8086
        && matches!(
            device_id,
            0x100E | 0x100F | 0x10D3 | 0x153A | 0x153B | 0x15B7 | 0x15B8
        )
}

pub fn e1000_pci_match_self_test() -> bool {
    is_intel_e1000_pci_id(0x8086, 0x100E)
        && is_intel_e1000_pci_id(0x8086, 0x15B8)
        && !is_intel_e1000_pci_id(0x10EC, 0x100E)
        && !is_intel_e1000_pci_id(0x8086, 0xFFFF)
}


/// Returns `true` when `mac` is the IEEE 802.3 Ethernet broadcast address (`FF:FF:FF:FF:FF:FF`).
pub fn e1000_is_broadcast_mac(mac: &[u8; 6]) -> bool {
    *mac == [0xFF; 6]
}

pub fn e1000_bcast_mac_self_test() -> bool {
    e1000_is_broadcast_mac(&[0xFF; 6])
        && !e1000_is_broadcast_mac(&[0x00; 6])
        && !e1000_is_broadcast_mac(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE])
}


/// Returns `true` for IPv4 (`0x0800`) and ARP (`0x0806`) IEEE 802.3 EtherTypes.
pub fn e1000_is_ethertype_ipv4_or_arp(ethertype: u16) -> bool {
    matches!(ethertype, 0x0800 | 0x0806)
}

pub fn e1000_ethertype_self_test() -> bool {
    e1000_is_ethertype_ipv4_or_arp(0x0800)
        && e1000_is_ethertype_ipv4_or_arp(0x0806)
        && !e1000_is_ethertype_ipv4_or_arp(0x86DD)
        && !e1000_is_ethertype_ipv4_or_arp(0x0000)
}


/// Returns `true` for a non-zero IEEE 802.3 unicast MAC (I/G bit clear).
pub fn e1000_is_unicast_mac(mac: &[u8; 6]) -> bool {
    (mac[0] & 0x01) == 0 && *mac != [0; 6]
}

pub fn e1000_unicast_mac_self_test() -> bool {
    e1000_is_unicast_mac(&[0x52, 0x54, 0x00, 0x12, 0x34, 0x56])
        && !e1000_is_unicast_mac(&[0xFF; 6])
        && !e1000_is_unicast_mac(&[0x01, 0x00, 0x5E, 0x00, 0x00, 0x01])
        && !e1000_is_unicast_mac(&[0; 6])
}

pub const E1000_REG_RAL0: usize = 0x5400;
pub const E1000_REG_RAH0: usize = 0x5404;

/// Reads the 6-byte hardware MAC address from Intel e1000 `RAL0`/`RAH0` MMIO registers.
/// # Safety
/// `mmio_base` must be a valid mapped e1000 BAR0 virtual address.
pub unsafe fn read_mac(mmio_base: usize) -> [u8; 6] {
    let ral = core::ptr::read_volatile((mmio_base + E1000_REG_RAL0) as *const u32);
    let rah = core::ptr::read_volatile((mmio_base + E1000_REG_RAH0) as *const u32);
    [
        (ral & 0xFF) as u8,
        ((ral >> 8) & 0xFF) as u8,
        ((ral >> 16) & 0xFF) as u8,
        ((ral >> 24) & 0xFF) as u8,
        (rah & 0xFF) as u8,
        ((rah >> 8) & 0xFF) as u8,
    ]
}

/// Allocates 8-entry legacy RX/TX descriptor rings + 2 KiB RX buffers, programs
/// `RDBAL`/`TDBAL`, and enables e1000 RX/TX DMA engines (`RCTRL`/`TCTRL`).
/// # Safety
/// `mmio_base` must be a valid mapped e1000 BAR0 virtual address and PCI bus-mastering enabled.
pub unsafe fn enable_rx_tx_dma(
    mmio_base: usize,
    mem: &mut crate::memory::AdaptiveMemoryManager,
    hhdm: u64,
) -> bool {
    const DESC_COUNT: usize = 8;
    const RING_BYTES: u32 = (DESC_COUNT * 16) as u32; // 128-byte aligned

    let (Some(rx_ring_phys), Some(tx_ring_phys)) = (mem.alloc_frame(), mem.alloc_frame()) else {
        return false;
    };
    core::ptr::write_bytes((rx_ring_phys + hhdm) as *mut u8, 0, 4096);
    core::ptr::write_bytes((tx_ring_phys + hhdm) as *mut u8, 0, 4096);

    let rx_descs = (rx_ring_phys + hhdm) as *mut E1000RxDesc;
    // Allocate 4 × 4 KiB frames providing 8 × 2 KiB RX packet buffers
    for pair in 0..4usize {
        let Some(buf_page) = mem.alloc_frame() else { return false; };
        core::ptr::write_bytes((buf_page + hhdm) as *mut u8, 0, 4096);
        let d0 = rx_descs.add(pair * 2);
        (*d0).buffer_addr = buf_page;
        let d1 = rx_descs.add(pair * 2 + 1);
        (*d1).buffer_addr = buf_page + 2048;
    }

    E1000_RX_RING_PHYS.store(rx_ring_phys, core::sync::atomic::Ordering::Release);
    E1000_TX_RING_PHYS.store(tx_ring_phys, core::sync::atomic::Ordering::Release);
    if !program_rx_ring(mmio_base, rx_ring_phys, RING_BYTES, DESC_COUNT as u32)
        || !program_tx_ring(mmio_base, tx_ring_phys, RING_BYTES)
    {
        return false;
    }

    // RCTRL: EN (1<<1) | BAM (1<<15) | BSIZE=2048 (0) | SECRC (1<<26)
    let rctrl: u32 = (1 << 1) | (1 << 15) | (1 << 26);
    // TCTRL: EN (1<<1) | PSP (1<<3) | CT=0x10<<4 | COLD=0x40<<12
    let tctrl: u32 = (1 << 1) | (1 << 3) | (0x10 << 4) | (0x40 << 12);
    core::ptr::write_volatile((mmio_base + E1000_REG_RCTRL) as *mut u32, rctrl);
    core::ptr::write_volatile((mmio_base + E1000_REG_TCTRL) as *mut u32, tctrl);
    true
}

static E1000_RX_RING_PHYS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static E1000_TX_RING_PHYS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

fn ipv4_hdr_checksum(hdr: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i + 1 < hdr.len() {
        sum += u16::from_be_bytes([hdr[i], hdr[i + 1]]) as u32;
        i += 2;
    }
    while (sum >> 16) != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// Sends a real Ethernet/IPv4/UDP DHCP Discover broadcast over the active e1000 TX DMA ring
/// and polls the RX DMA ring for a matching DHCP Offer/ACK (bounded timeout).
/// # Safety
/// `enable_rx_tx_dma()` must have succeeded and `mmio_base` must be mapped BAR0.
pub unsafe fn dhcp_probe_live(
    mmio_base: usize,
    mac: [u8; 6],
    mem: &mut crate::memory::AdaptiveMemoryManager,
    hhdm: u64,
) -> Option<DhcpLease> {
    let rx_ring_phys = E1000_RX_RING_PHYS.load(core::sync::atomic::Ordering::Acquire);
    let tx_ring_phys = E1000_TX_RING_PHYS.load(core::sync::atomic::Ordering::Acquire);
    if rx_ring_phys == 0 || tx_ring_phys == 0 {
        return None;
    }
    let tx_buf_phys = mem.alloc_frame()?;
    let frame = core::slice::from_raw_parts_mut((tx_buf_phys + hhdm) as *mut u8, 1514);
    frame.fill(0);

    // Build DHCP Discover payload at Ethernet(14) + IPv4(20) + UDP(8) = offset 42
    let xid: u32 = 0x5453_4F53; // "TSOS"
    let dhcp_len = encode_dhcp_discover(xid, mac, &mut frame[42..])?;
    let udp_len = 8 + dhcp_len;
    let ip_total_len = 20 + udp_len;
    let eth_len = 14 + ip_total_len;

    // Ethernet II header (broadcast FF:FF:FF:FF:FF:FF, EtherType 0x0800)
    frame[0..6].copy_from_slice(&[0xFF; 6]);
    frame[6..12].copy_from_slice(&mac);
    frame[12..14].copy_from_slice(&0x0800u16.to_be_bytes());

    // IPv4 header (0.0.0.0 -> 255.255.255.255, UDP=17)
    frame[14] = 0x45;
    frame[15] = 0;
    frame[16..18].copy_from_slice(&(ip_total_len as u16).to_be_bytes());
    frame[18..20].copy_from_slice(&1u16.to_be_bytes());
    frame[20..22].copy_from_slice(&0u16.to_be_bytes());
    frame[22] = 64;
    frame[23] = 17;
    frame[24..26].copy_from_slice(&0u16.to_be_bytes());
    frame[26..30].copy_from_slice(&[0, 0, 0, 0]);
    frame[30..34].copy_from_slice(&[255, 255, 255, 255]);
    let ip_ck = ipv4_hdr_checksum(&frame[14..34]);
    frame[24..26].copy_from_slice(&ip_ck.to_be_bytes());

    // UDP header (68 -> 67, checksum 0 = optional for IPv4)
    frame[34..36].copy_from_slice(&68u16.to_be_bytes());
    frame[36..38].copy_from_slice(&67u16.to_be_bytes());
    frame[38..40].copy_from_slice(&(udp_len as u16).to_be_bytes());
    frame[40..42].copy_from_slice(&0u16.to_be_bytes());

    // Submit TX descriptor 0 (EOP=0x01 | IFCS=0x02 | RS=0x08 = 0x0B)
    let tx_descs = (tx_ring_phys + hhdm) as *mut E1000TxDesc;
    (*tx_descs).buffer_addr = tx_buf_phys;
    (*tx_descs).length = eth_len as u16;
    (*tx_descs).cso = 0;
    (*tx_descs).cmd = 0x0B;
    (*tx_descs).status = 0;
    (*tx_descs).css = 0;
    (*tx_descs).special = 0;
    core::ptr::write_volatile((mmio_base + E1000_REG_TDT) as *mut u32, 1);

    // Poll RX descriptors 0..8 for DHCP Offer/ACK reply
    let rx_descs = (rx_ring_phys + hhdm) as *mut E1000RxDesc;
    for _ in 0..8_000_000u32 {
        for idx in 0..8usize {
            let d = rx_descs.add(idx);
            let st = core::ptr::read_volatile(&(*d).status);
            if (st & 0x01) == 0 {
                continue;
            }
            let pkt_len = core::ptr::read_volatile(&(*d).length) as usize;
            let buf_phys = (*d).buffer_addr;
            if pkt_len >= 282 && pkt_len <= 2048 {
                let rx_pkt = core::slice::from_raw_parts((buf_phys + hhdm) as *const u8, pkt_len);
                let eth_type = u16::from_be_bytes([rx_pkt[12], rx_pkt[13]]);
                if eth_type == 0x0800 && rx_pkt[23] == 17 {
                    let ihl = ((rx_pkt[14] & 0x0F) as usize) * 4;
                    let udp_off = 14 + ihl;
                    if pkt_len > udp_off + 8 {
                        let sport = u16::from_be_bytes([rx_pkt[udp_off], rx_pkt[udp_off + 1]]);
                        let dport = u16::from_be_bytes([rx_pkt[udp_off + 2], rx_pkt[udp_off + 3]]);
                        if sport == 67 && dport == 68 {
                            if let Some(lease) = parse_dhcp_offer_ack(&rx_pkt[udp_off + 8..], xid) {
                                core::ptr::write_volatile(&mut (*d).status, 0);
                                core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, idx as u32);
                                return Some(lease);
                            }
                        }
                    }
                }
            }
            core::ptr::write_volatile(&mut (*d).status, 0);
            core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, idx as u32);
        }
        core::hint::spin_loop();
    }
    None
}

/// Sends a raw Ethernet frame using the next available slot in the 8-entry TX DMA ring.
unsafe fn tx_submit(mmio_base: usize, tx_ring_phys: u64, hhdm: u64, buf_phys: u64, len: usize) {
    let tdt = core::ptr::read_volatile((mmio_base + E1000_REG_TDT) as *const u32) as usize % 8;
    let tx_descs = (tx_ring_phys + hhdm) as *mut E1000TxDesc;
    let d = tx_descs.add(tdt);
    (*d).buffer_addr = buf_phys;
    (*d).length = len as u16;
    (*d).cso = 0;
    (*d).cmd = 0x0B; // EOP | IFCS | RS
    (*d).status = 0;
    (*d).css = 0;
    (*d).special = 0;
    core::ptr::write_volatile((mmio_base + E1000_REG_TDT) as *mut u32, ((tdt + 1) % 8) as u32);
}

/// Resolves `dst_ip` via live ARP Request/Reply and sends a live ICMP Echo Request,
/// returning `(gw_mac, reply_ttl)` on a matching Echo Reply from the gateway.
/// # Safety
/// `enable_rx_tx_dma()` must have succeeded and `mmio_base` must be mapped BAR0.
pub unsafe fn arp_and_ping_live(
    mmio_base: usize,
    src_mac: [u8; 6],
    src_ip: [u8; 4],
    dst_ip: [u8; 4],
    seq: u16,
    mem: &mut crate::memory::AdaptiveMemoryManager,
    hhdm: u64,
) -> Option<([u8; 6], u8)> {
    let rx_ring_phys = E1000_RX_RING_PHYS.load(core::sync::atomic::Ordering::Acquire);
    let tx_ring_phys = E1000_TX_RING_PHYS.load(core::sync::atomic::Ordering::Acquire);
    if rx_ring_phys == 0 || tx_ring_phys == 0 {
        return None;
    }
    let rx_descs = (rx_ring_phys + hhdm) as *mut E1000RxDesc;
    let tx_phys = mem.alloc_frame()?;
    let pkt = core::slice::from_raw_parts_mut((tx_phys + hhdm) as *mut u8, 128);

    // 1) Broadcast ARP Request (42 bytes)
    pkt[..60].fill(0);
    pkt[0..6].copy_from_slice(&[0xFF; 6]);
    pkt[6..12].copy_from_slice(&src_mac);
    pkt[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
    pkt[14..16].copy_from_slice(&1u16.to_be_bytes());      // HTYPE = Ethernet
    pkt[16..18].copy_from_slice(&0x0800u16.to_be_bytes()); // PTYPE = IPv4
    pkt[18] = 6;
    pkt[19] = 4;
    pkt[20..22].copy_from_slice(&1u16.to_be_bytes());      // OPER = request
    pkt[22..28].copy_from_slice(&src_mac);
    pkt[28..32].copy_from_slice(&src_ip);
    pkt[32..38].copy_from_slice(&[0; 6]);
    pkt[38..42].copy_from_slice(&dst_ip);
    tx_submit(mmio_base, tx_ring_phys, hhdm, tx_phys, 42);

    let mut gw_mac = None;
    for _ in 0..4_000_000u32 {
        for idx in 0..8usize {
            let d = rx_descs.add(idx);
            let st = core::ptr::read_volatile(&(*d).status);
            if (st & 0x01) == 0 { continue; }
            let len = core::ptr::read_volatile(&(*d).length) as usize;
            let buf_phys = (*d).buffer_addr;
            if len >= 42 && len <= 2048 {
                let rx = core::slice::from_raw_parts((buf_phys + hhdm) as *const u8, len);
                if let Some((mac, ip)) = parse_arp_reply(rx) {
                    if ip == dst_ip {
                        gw_mac = Some(mac);
                    }
                }
            }
            core::ptr::write_volatile(&mut (*d).status, 0);
            core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, idx as u32);
            if gw_mac.is_some() { break; }
        }
        if gw_mac.is_some() { break; }
        core::hint::spin_loop();
    }
    let dst_mac = gw_mac?;

    // 2) Send ICMP Echo Request (Ethernet 14 + IPv4 20 + ICMP 8 + 4 payload = 46 bytes)
    let id: u16 = 0x5453; // "TS"
    let icmp_buf = core::slice::from_raw_parts_mut((tx_phys + hhdm) as *mut u8, 128);
    icmp_buf[..64].fill(0);
    icmp_buf[0..6].copy_from_slice(&dst_mac);
    icmp_buf[6..12].copy_from_slice(&src_mac);
    icmp_buf[12..14].copy_from_slice(&0x0800u16.to_be_bytes());
    icmp_buf[14] = 0x45;
    icmp_buf[16..18].copy_from_slice(&32u16.to_be_bytes()); // IPv4(20) + ICMP(12)
    icmp_buf[18..20].copy_from_slice(&seq.to_be_bytes());
    icmp_buf[22] = 64;
    icmp_buf[23] = 1; // ICMP
    icmp_buf[26..30].copy_from_slice(&src_ip);
    icmp_buf[30..34].copy_from_slice(&dst_ip);
    let ip_ck = ipv4_hdr_checksum(&icmp_buf[14..34]);
    icmp_buf[24..26].copy_from_slice(&ip_ck.to_be_bytes());

    icmp_buf[34] = 8; // Echo Request
    icmp_buf[35] = 0;
    icmp_buf[38..40].copy_from_slice(&id.to_be_bytes());
    icmp_buf[40..42].copy_from_slice(&seq.to_be_bytes());
    icmp_buf[42..46].copy_from_slice(b"TSOS");
    let icmp_ck = ipv4_hdr_checksum(&icmp_buf[34..46]);
    icmp_buf[36..38].copy_from_slice(&icmp_ck.to_be_bytes());
    tx_submit(mmio_base, tx_ring_phys, hhdm, tx_phys, 46);

    for _ in 0..6_000_000u32 {
        for idx in 0..8usize {
            let d = rx_descs.add(idx);
            let st = core::ptr::read_volatile(&(*d).status);
            if (st & 0x01) == 0 { continue; }
            let len = core::ptr::read_volatile(&(*d).length) as usize;
            let buf_phys = (*d).buffer_addr;
            if len >= 42 && len <= 2048 {
                let rx = core::slice::from_raw_parts((buf_phys + hhdm) as *const u8, len);
                if u16::from_be_bytes([rx[12], rx[13]]) == 0x0800 && rx[23] == 1 {
                    let ttl = rx[22];
                    let ihl = ((rx[14] & 0x0F) as usize) * 4;
                    let off = 14 + ihl;
                    if len >= off + 8 {
                        if let Some((rid, rseq)) = parse_icmp_echo_reply(&rx[off..len]) {
                            if rid == id && rseq == seq {
                                core::ptr::write_volatile(&mut (*d).status, 0);
                                core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, idx as u32);
                                return Some((dst_mac, ttl));
                            }
                        }
                    }
                }
            }
            core::ptr::write_volatile(&mut (*d).status, 0);
            core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, idx as u32);
        }
        core::hint::spin_loop();
    }
    None
}

/// Encodes a minimal DNS A-record query (`RD=1`, `QTYPE=A`, `QCLASS=IN`) into `out`.
fn encode_dns_query(txid: u16, host: &str, out: &mut [u8]) -> Option<usize> {
    if out.len() < 32 {
        return None;
    }
    out[..12].fill(0);
    out[0..2].copy_from_slice(&txid.to_be_bytes());
    out[2..4].copy_from_slice(&0x0100u16.to_be_bytes()); // RD=1
    out[4..6].copy_from_slice(&1u16.to_be_bytes());      // QDCOUNT=1
    let mut pos = 12usize;
    for label in host.split('.') {
        let lb = label.as_bytes();
        if lb.is_empty() || lb.len() > 63 || pos + 1 + lb.len() + 5 > out.len() {
            return None;
        }
        out[pos] = lb.len() as u8;
        pos += 1;
        out[pos..pos + lb.len()].copy_from_slice(lb);
        pos += lb.len();
    }
    out[pos] = 0; // root terminator
    pos += 1;
    out[pos..pos + 2].copy_from_slice(&1u16.to_be_bytes()); // QTYPE = A
    out[pos + 2..pos + 4].copy_from_slice(&1u16.to_be_bytes()); // QCLASS = IN
    Some(pos + 4)
}

/// Sends a live UDP/53 DNS A-record query to `dns_ip` via `dst_mac` and returns the first IPv4 answer.
/// # Safety
/// `enable_rx_tx_dma()` must have succeeded and `mmio_base` must be mapped BAR0.
pub unsafe fn dns_query_live(
    mmio_base: usize,
    src_mac: [u8; 6],
    dst_mac: [u8; 6],
    src_ip: [u8; 4],
    dns_ip: [u8; 4],
    host: &str,
    txid: u16,
    mem: &mut crate::memory::AdaptiveMemoryManager,
    hhdm: u64,
) -> Option<[u8; 4]> {
    let rx_ring_phys = E1000_RX_RING_PHYS.load(core::sync::atomic::Ordering::Acquire);
    let tx_ring_phys = E1000_TX_RING_PHYS.load(core::sync::atomic::Ordering::Acquire);
    if rx_ring_phys == 0 || tx_ring_phys == 0 {
        return None;
    }
    let rx_descs = (rx_ring_phys + hhdm) as *mut E1000RxDesc;
    let tx_phys = mem.alloc_frame()?;
    let buf = core::slice::from_raw_parts_mut((tx_phys + hhdm) as *mut u8, 256);
    buf.fill(0);

    let dns_len = encode_dns_query(txid, host, &mut buf[42..])?;
    let udp_len = 8 + dns_len;
    let ip_len = 20 + udp_len;
    let frame_len = 14 + ip_len;

    // Ethernet
    buf[0..6].copy_from_slice(&dst_mac);
    buf[6..12].copy_from_slice(&src_mac);
    buf[12..14].copy_from_slice(&0x0800u16.to_be_bytes());
    // IPv4
    buf[14] = 0x45;
    buf[16..18].copy_from_slice(&(ip_len as u16).to_be_bytes());
    buf[18..20].copy_from_slice(&txid.to_be_bytes());
    buf[22] = 64;
    buf[23] = 17; // UDP
    buf[26..30].copy_from_slice(&src_ip);
    buf[30..34].copy_from_slice(&dns_ip);
    let ip_ck = ipv4_hdr_checksum(&buf[14..34]);
    buf[24..26].copy_from_slice(&ip_ck.to_be_bytes());
    // UDP (checksum 0 = optional in IPv4)
    let src_port: u16 = 53000 + (txid & 0x03FF);
    buf[34..36].copy_from_slice(&src_port.to_be_bytes());
    buf[36..38].copy_from_slice(&53u16.to_be_bytes());
    buf[38..40].copy_from_slice(&(udp_len as u16).to_be_bytes());
    buf[40..42].copy_from_slice(&0u16.to_be_bytes());

    tx_submit(mmio_base, tx_ring_phys, hhdm, tx_phys, frame_len);

    for _ in 0..12_000_000u32 {
        for idx in 0..8usize {
            let d = rx_descs.add(idx);
            let st = core::ptr::read_volatile(&(*d).status);
            if (st & 0x01) == 0 { continue; }
            let len = core::ptr::read_volatile(&(*d).length) as usize;
            let buf_phys = (*d).buffer_addr;
            if len >= 54 && len <= 2048 {
                let rx = core::slice::from_raw_parts((buf_phys + hhdm) as *const u8, len);
                if u16::from_be_bytes([rx[12], rx[13]]) == 0x0800 && rx[23] == 17 {
                    let ihl = ((rx[14] & 0x0F) as usize) * 4;
                    let uoff = 14 + ihl;
                    if len >= uoff + 8 + 12 {
                        let r_sport = u16::from_be_bytes([rx[uoff], rx[uoff + 1]]);
                        let r_dport = u16::from_be_bytes([rx[uoff + 2], rx[uoff + 3]]);
                        if r_sport == 53 && r_dport == src_port {
                            if let Some(ans_ip) = parse_dns_a_response(&rx[uoff + 8..len], txid) {
                                core::ptr::write_volatile(&mut (*d).status, 0);
                                core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, idx as u32);
                                return Some(ans_ip);
                            }
                        }
                    }
                }
            }
            core::ptr::write_volatile(&mut (*d).status, 0);
            core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, idx as u32);
        }
        core::hint::spin_loop();
    }
    None
}

static E1000_MMIO_BASE: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static E1000_IP_U32: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static E1000_GW_U32: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static E1000_DNS_U32: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static E1000_MAC_LO: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static E1000_MAC_HI: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static E1000_GWMAC_LO: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static E1000_GWMAC_HI: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

#[derive(Clone, Copy, Debug)]
pub struct LiveNetState {
    pub mmio_base: usize,
    pub mac: [u8; 6],
    pub ip: [u8; 4],
    pub gw: [u8; 4],
    pub dns: [u8; 4],
    pub gw_mac: [u8; 6],
}

pub fn cache_live_state(
    mmio_base: usize,
    mac: [u8; 6],
    ip: [u8; 4],
    gw: [u8; 4],
    dns: [u8; 4],
    gw_mac: [u8; 6],
) {
    use core::sync::atomic::Ordering;
    E1000_IP_U32.store(u32::from_be_bytes(ip), Ordering::Relaxed);
    E1000_GW_U32.store(u32::from_be_bytes(gw), Ordering::Relaxed);
    E1000_DNS_U32.store(u32::from_be_bytes(dns), Ordering::Relaxed);
    E1000_MAC_LO.store(u32::from_le_bytes([mac[0], mac[1], mac[2], mac[3]]), Ordering::Relaxed);
    E1000_MAC_HI.store(u32::from_le_bytes([mac[4], mac[5], 0, 0]), Ordering::Relaxed);
    E1000_GWMAC_LO.store(u32::from_le_bytes([gw_mac[0], gw_mac[1], gw_mac[2], gw_mac[3]]), Ordering::Relaxed);
    E1000_GWMAC_HI.store(u32::from_le_bytes([gw_mac[4], gw_mac[5], 0, 0]), Ordering::Relaxed);
    E1000_MMIO_BASE.store(mmio_base, Ordering::Release);
}

pub fn live_state() -> Option<LiveNetState> {
    use core::sync::atomic::Ordering;
    let mmio_base = E1000_MMIO_BASE.load(Ordering::Acquire);
    if mmio_base == 0 {
        return None;
    }
    let ml = E1000_MAC_LO.load(Ordering::Relaxed).to_le_bytes();
    let mh = E1000_MAC_HI.load(Ordering::Relaxed).to_le_bytes();
    let gl = E1000_GWMAC_LO.load(Ordering::Relaxed).to_le_bytes();
    let gh = E1000_GWMAC_HI.load(Ordering::Relaxed).to_le_bytes();
    Some(LiveNetState {
        mmio_base,
        mac: [ml[0], ml[1], ml[2], ml[3], mh[0], mh[1]],
        ip: E1000_IP_U32.load(Ordering::Relaxed).to_be_bytes(),
        gw: E1000_GW_U32.load(Ordering::Relaxed).to_be_bytes(),
        dns: E1000_DNS_U32.load(Ordering::Relaxed).to_be_bytes(),
        gw_mac: [gl[0], gl[1], gl[2], gl[3], gh[0], gh[1]],
    })
}

/// Computes RFC 793 TCP checksum over IPv4 pseudo-header + TCP segment.
fn tcp_checksum(src_ip: [u8; 4], dst_ip: [u8; 4], tcp: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    sum += u16::from_be_bytes([src_ip[0], src_ip[1]]) as u32;
    sum += u16::from_be_bytes([src_ip[2], src_ip[3]]) as u32;
    sum += u16::from_be_bytes([dst_ip[0], dst_ip[1]]) as u32;
    sum += u16::from_be_bytes([dst_ip[2], dst_ip[3]]) as u32;
    sum += 6u32; // IPPROTO_TCP
    sum += tcp.len() as u32;
    let mut i = 0usize;
    while i < tcp.len() {
        let w = if i + 1 < tcp.len() {
            u16::from_be_bytes([tcp[i], tcp[i + 1]])
        } else {
            (tcp[i] as u16) << 8
        };
        sum += w as u32;
        i += 2;
    }
    while (sum >> 16) != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

#[allow(clippy::too_many_arguments)]
unsafe fn send_tcp_seg(
    mmio_base: usize,
    tx_ring_phys: u64,
    tx_phys: u64,
    hhdm: u64,
    src_mac: [u8; 6],
    dst_mac: [u8; 6],
    src_ip: [u8; 4],
    dst_ip: [u8; 4],
    src_port: u16,
    dst_port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    payload: &[u8],
) {
    let tcp_len = 20 + payload.len();
    let ip_len = 20 + tcp_len;
    let frame_len = 14 + ip_len;
    let buf = core::slice::from_raw_parts_mut((tx_phys + hhdm) as *mut u8, 1024);
    buf[..frame_len].fill(0);

    // Ethernet
    buf[0..6].copy_from_slice(&dst_mac);
    buf[6..12].copy_from_slice(&src_mac);
    buf[12..14].copy_from_slice(&0x0800u16.to_be_bytes());
    // IPv4
    buf[14] = 0x45;
    buf[16..18].copy_from_slice(&(ip_len as u16).to_be_bytes());
    buf[18..20].copy_from_slice(&(seq as u16).to_be_bytes());
    buf[22] = 64;
    buf[23] = 6; // TCP
    buf[26..30].copy_from_slice(&src_ip);
    buf[30..34].copy_from_slice(&dst_ip);
    let ip_ck = ipv4_hdr_checksum(&buf[14..34]);
    buf[24..26].copy_from_slice(&ip_ck.to_be_bytes());
    // TCP
    buf[34..36].copy_from_slice(&src_port.to_be_bytes());
    buf[36..38].copy_from_slice(&dst_port.to_be_bytes());
    buf[38..42].copy_from_slice(&seq.to_be_bytes());
    buf[42..46].copy_from_slice(&ack.to_be_bytes());
    buf[46] = 0x50; // data offset = 5 (20 bytes)
    buf[47] = flags;
    buf[48..50].copy_from_slice(&4096u16.to_be_bytes()); // window
    if !payload.is_empty() {
        buf[54..54 + payload.len()].copy_from_slice(payload);
    }
    let tck = tcp_checksum(src_ip, dst_ip, &buf[34..34 + tcp_len]);
    buf[50..52].copy_from_slice(&tck.to_be_bytes());

    tx_submit(mmio_base, tx_ring_phys, hhdm, tx_phys, frame_len);
}

/// Performs a live TCP/80 HTTP/1.0 GET request over the `e1000` DMA ring.
/// Returns `Some(bytes_written)` into `out` when a response is received.
/// # Safety
/// `enable_rx_tx_dma()` must have succeeded and `mmio_base` must be mapped BAR0.
#[allow(clippy::too_many_arguments)]
/// Performs a live TCP + RFC 8446 TLS 1.3 ClientHello/ServerHello handshake
/// with X25519 ECDHE key agreement directly over Intel e1000 DMA rings.
/// Returns `Ok((selected_version, cipher_suite))` on success.
static TLS_DBG_LEN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
#[allow(clippy::declare_interior_mutable_const)]
const TLS_DBG_ZERO: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
static TLS_DBG_HEAD: [core::sync::atomic::AtomicU8; 8] = [TLS_DBG_ZERO; 8];

pub fn last_tls_rx_debug() -> (usize, [u8; 8]) {
    let mut b = [0u8; 8];
    for i in 0..8 {
        b[i] = TLS_DBG_HEAD[i].load(core::sync::atomic::Ordering::Relaxed);
    }
    (TLS_DBG_LEN.load(core::sync::atomic::Ordering::Relaxed), b)
}

pub unsafe fn tls13_probe_live(
    mmio_base: usize,
    src_mac: [u8; 6],
    dst_mac: [u8; 6],
    src_ip: [u8; 4],
    dst_ip: [u8; 4],
    dst_port: u16,
    sni_host: &str,
    client_random: &[u8; 32],
    client_eph_secret: &[u8; 32],
    mem: &mut crate::memory::AdaptiveMemoryManager,
    hhdm: u64,
) -> Result<(u16, u16), &'static str> {
    let rx_ring_phys = E1000_RX_RING_PHYS.load(core::sync::atomic::Ordering::Acquire);
    let tx_ring_phys = E1000_TX_RING_PHYS.load(core::sync::atomic::Ordering::Acquire);
    if rx_ring_phys == 0 || tx_ring_phys == 0 {
        return Err("e1000 rings not initialized");
    }
    let rx_descs = (rx_ring_phys + hhdm) as *mut E1000RxDesc;
    let tx_phys = mem.alloc_frame().ok_or("OOM allocating TX frame")?;
    static E1000_TLS_PORT: core::sync::atomic::AtomicU16 = core::sync::atomic::AtomicU16::new(49800);
    let src_port: u16 = E1000_TLS_PORT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    let mut seq: u32 = 0x3000_0001;
    let mut tx_slot = 0u64;
    let mut next_tx = || -> u64 {
        let addr = tx_phys + (tx_slot % 4) * 1024;
        tx_slot = tx_slot.wrapping_add(1);
        addr
    };

    // 1) SYN
    send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, 0, 0x02, &[]);
    let mut srv_ack: Option<u32> = None;
    for _ in 0..80_000_000u32 {
        for idx in 0..8usize {
            let d = rx_descs.add(idx);
            let st = core::ptr::read_volatile(&(*d).status);
            if (st & 0x01) == 0 { continue; }
            let len = core::ptr::read_volatile(&(*d).length) as usize;
            let buf_phys = (*d).buffer_addr;
            if len >= 54 && len <= 2048 {
                let rx = core::slice::from_raw_parts((buf_phys + hhdm) as *const u8, len);
                if u16::from_be_bytes([rx[12], rx[13]]) == 0x0800 && rx[23] == 6 {
                    let ihl = ((rx[14] & 0x0F) as usize) * 4;
                    let toff = 14 + ihl;
                    if len >= toff + 20 {
                        let r_sport = u16::from_be_bytes([rx[toff], rx[toff + 1]]);
                        let r_dport = u16::from_be_bytes([rx[toff + 2], rx[toff + 3]]);
                        if r_sport == dst_port && r_dport == src_port && (rx[toff + 13] & 0x12) == 0x12 {
                            let sseq = u32::from_be_bytes([rx[toff + 4], rx[toff + 5], rx[toff + 6], rx[toff + 7]]);
                            srv_ack = Some(sseq.wrapping_add(1));
                        }
                    }
                }
            }
            core::ptr::write_volatile(&mut (*d).status, 0);
            core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, idx as u32);
            if srv_ack.is_some() { break; }
        }
        if srv_ack.is_some() { break; }
        core::hint::spin_loop();
    }
    let mut ack = srv_ack.ok_or("TCP SYN-ACK timeout")?;
    seq = seq.wrapping_add(1);
    send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x10, &[]);

    // 2) Send TLS 1.3 ClientHello (SNI + X25519)
    let client_pub = tsos_identity::x25519::x25519_public(client_eph_secret);
    let mut ch_buf = [0u8; 512];
    let ch_len = tsos_identity::tls13_handshake::encode_client_hello(client_random, &client_pub, sni_host, &mut ch_buf)
        .ok_or("ClientHello encode failed")?;
    send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x18, &ch_buf[..ch_len]);
    seq = seq.wrapping_add(ch_len as u32);

    // 3) Receive ServerHello record & derive X25519 KeySchedule
    let mut sh_buf = [0u8; 1024];
    let mut sh_len = 0usize;
    for _ in 0..80_000_000u32 {
        for idx in 0..8usize {
            let d = rx_descs.add(idx);
            let st = core::ptr::read_volatile(&(*d).status);
            if (st & 0x01) == 0 { continue; }
            let len = core::ptr::read_volatile(&(*d).length) as usize;
            let buf_phys = (*d).buffer_addr;
            let mut done: Option<Result<(u16, u16), &'static str>> = None;
            if len >= 54 && len <= 2048 {
                let rx = core::slice::from_raw_parts((buf_phys + hhdm) as *const u8, len);
                if u16::from_be_bytes([rx[12], rx[13]]) == 0x0800 && rx[23] == 6 {
                    let ihl = ((rx[14] & 0x0F) as usize) * 4;
                    let ip_len = u16::from_be_bytes([rx[16], rx[17]]) as usize;
                    let toff = 14 + ihl;
                    if len >= toff + 20 {
                        let r_sport = u16::from_be_bytes([rx[toff], rx[toff + 1]]);
                        let r_dport = u16::from_be_bytes([rx[toff + 2], rx[toff + 3]]);
                        if r_sport == dst_port && r_dport == src_port {
                            let sseq = u32::from_be_bytes([rx[toff + 4], rx[toff + 5], rx[toff + 6], rx[toff + 7]]);
                            let hdr_len = ((rx[toff + 12] >> 4) as usize) * 4;
                            let poff = toff + hdr_len;
                            let fend = (14 + ip_len).min(len);
                            if sseq == ack && poff < fend {
                                let chunk = &rx[poff..fend];
                                let cn = chunk.len().min(sh_buf.len() - sh_len);
                                sh_buf[sh_len..sh_len + cn].copy_from_slice(&chunk[..cn]);
                                sh_len += cn;
                                ack = ack.wrapping_add(chunk.len() as u32);
                                send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x10, &[]);
                                if sh_len >= 7 && sh_buf[0] == 0x15 {
                                    // TLS Alert record: return alert description code as Err
                                    let _lvl = sh_buf[5];
                                    let desc = sh_buf[6];
                                    let msg = match desc {
                                        0 => "TLS Alert: close_notify",
                                        10 => "TLS Alert: unexpected_message",
                                        40 => "TLS Alert: handshake_failure",
                                        47 => "TLS Alert: illegal_parameter",
                                        50 => "TLS Alert: decode_error",
                                        70 => "TLS Alert: protocol_version",
                                        109 => "TLS Alert: missing_extension",
                                        _ => "TLS Alert: other",
                                    };
                                    send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x11, &[]);
                                    done = Some(Err(msg));
                                } else if sh_len >= 5 && sh_buf[0] == 0x16 {
                                    let rec_len = u16::from_be_bytes([sh_buf[3], sh_buf[4]]) as usize;
                                    if sh_len >= 5 + rec_len {
                                        let res = match tsos_identity::tls13_handshake::parse_server_hello(&sh_buf[5..5 + rec_len]) {
                                            Some(sh) => {
                                                let shared = tsos_identity::x25519::x25519(client_eph_secret, &sh.server_x25519_pub);
                                                let _ks = tsos_identity::tls13::KeySchedule::from_ecdhe(&shared);
                                                Ok((sh.selected_version, sh.cipher_suite))
                                            }
                                            None => Err("invalid ServerHello"),
                                        };
                                        send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x11, &[]);
                                        done = Some(res);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            core::ptr::write_volatile(&mut (*d).status, 0);
            core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, idx as u32);
            if let Some(res) = done {
                return res;
            }
        }
        core::hint::spin_loop();
    }
    TLS_DBG_LEN.store(sh_len, core::sync::atomic::Ordering::Relaxed);
    for i in 0..8 {
        TLS_DBG_HEAD[i].store(if i < sh_len { sh_buf[i] } else { 0 }, core::sync::atomic::Ordering::Relaxed);
    }
    if sh_len > 0 {
        Err("TLS13 partial/unknown RX (non-0x16/0x15)")
    } else {
        Err("TLS13 ServerHello timeout (0 payload bytes)")
    }
}

#[allow(clippy::declare_interior_mutable_const)]
const TLS_LEAF_ZERO: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
static TLS_LAST_LEAF_SHA256: [core::sync::atomic::AtomicU8; 32] = [TLS_LEAF_ZERO; 32];

pub fn last_tls_leaf_sha256() -> [u8; 32] {
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = TLS_LAST_LEAF_SHA256[i].load(core::sync::atomic::Ordering::Relaxed);
    }
    out
}

static mut TLS13_STREAM_BUF: [u8; 65536] = [0u8; 65536];
static mut TLS13_TRANSCRIPT_BUF: [u8; 16384] = [0u8; 16384];
static mut TLS13_HS_BUF: [u8; 16384] = [0u8; 16384];

/// Performs a full RFC 8446 TLS 1.3 handshake + encrypted HTTP/1.0 GET over e1000 DMA rings.
/// # Safety
/// `enable_rx_tx_dma()` must have succeeded and `mmio_base` must be mapped BAR0.
#[allow(clippy::too_many_arguments)]
pub unsafe fn https_get_live(
    mmio_base: usize,
    src_mac: [u8; 6],
    dst_mac: [u8; 6],
    src_ip: [u8; 4],
    dst_ip: [u8; 4],
    dst_port: u16,
    host: &str,
    path: &str,
    client_random: &[u8; 32],
    client_eph_secret: &[u8; 32],
    out: &mut [u8],
    mem: &mut crate::memory::AdaptiveMemoryManager,
    hhdm: u64,
) -> Result<usize, &'static str> {
    let rx_ring_phys = E1000_RX_RING_PHYS.load(core::sync::atomic::Ordering::Acquire);
    let tx_ring_phys = E1000_TX_RING_PHYS.load(core::sync::atomic::Ordering::Acquire);
    if rx_ring_phys == 0 || tx_ring_phys == 0 || out.is_empty() {
        return Err("e1000 rings not initialized");
    }
    let rx_descs = (rx_ring_phys + hhdm) as *mut E1000RxDesc;
    let tx_phys = mem.alloc_frame().ok_or("OOM allocating TX frame")?;
    static E1000_HTTPS_PORT: core::sync::atomic::AtomicU16 = core::sync::atomic::AtomicU16::new(50100);
    let src_port: u16 = E1000_HTTPS_PORT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    let mut seq: u32 = 0x4000_0001;
    let mut tx_slot = 0u64;
    let mut next_tx = || -> u64 {
        let addr = tx_phys + (tx_slot % 4) * 1024;
        tx_slot = tx_slot.wrapping_add(1);
        addr
    };

    // 1) TCP SYN
    send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, 0, 0x02, &[]);
    let mut srv_ack: Option<u32> = None;
    for _ in 0..80_000_000u32 {
        for idx in 0..8usize {
            let d = rx_descs.add(idx);
            let st = core::ptr::read_volatile(&(*d).status);
            if (st & 0x01) == 0 { continue; }
            let len = core::ptr::read_volatile(&(*d).length) as usize;
            let buf_phys = (*d).buffer_addr;
            if len >= 54 && len <= 2048 {
                let rx = core::slice::from_raw_parts((buf_phys + hhdm) as *const u8, len);
                if u16::from_be_bytes([rx[12], rx[13]]) == 0x0800 && rx[23] == 6 {
                    let ihl = ((rx[14] & 0x0F) as usize) * 4;
                    let toff = 14 + ihl;
                    if len >= toff + 20 {
                        let r_sport = u16::from_be_bytes([rx[toff], rx[toff + 1]]);
                        let r_dport = u16::from_be_bytes([rx[toff + 2], rx[toff + 3]]);
                        if r_sport == dst_port && r_dport == src_port && (rx[toff + 13] & 0x12) == 0x12 {
                            let sseq = u32::from_be_bytes([rx[toff + 4], rx[toff + 5], rx[toff + 6], rx[toff + 7]]);
                            srv_ack = Some(sseq.wrapping_add(1));
                        }
                    }
                }
            }
            core::ptr::write_volatile(&mut (*d).status, 0);
            core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, idx as u32);
            if srv_ack.is_some() { break; }
        }
        if srv_ack.is_some() { break; }
        core::hint::spin_loop();
    }
    let mut ack = srv_ack.ok_or("TCP SYN-ACK timeout")?;
    seq = seq.wrapping_add(1);
    send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x10, &[]);

    // BSS scratch slices (zero stack pressure)
    let stream = core::slice::from_raw_parts_mut(core::ptr::addr_of_mut!(TLS13_STREAM_BUF) as *mut u8, 65536);
    let transcript = core::slice::from_raw_parts_mut(core::ptr::addr_of_mut!(TLS13_TRANSCRIPT_BUF) as *mut u8, 16384);
    let hs_buf = core::slice::from_raw_parts_mut(core::ptr::addr_of_mut!(TLS13_HS_BUF) as *mut u8, 16384);
    let mut s_len = 0usize;
    let mut t_len = 0usize;
    let mut hs_len = 0usize;

    // 2) Send TLS 1.3 ClientHello
    let client_pub = tsos_identity::x25519::x25519_public(client_eph_secret);
    let mut ch_buf = [0u8; 512];
    let ch_len = tsos_identity::tls13_handshake::encode_client_hello(client_random, &client_pub, host, &mut ch_buf)
        .ok_or("ClientHello encode failed")?;
    if ch_len < 6 { return Err("ClientHello too short"); }
    let ch_hs = &ch_buf[5..ch_len];
    transcript[..ch_hs.len()].copy_from_slice(ch_hs);
    t_len += ch_hs.len();
    send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x18, &ch_buf[..ch_len]);
    seq = seq.wrapping_add(ch_len as u32);

    // 3) Record state machine: 0=WaitSH, 1=WaitServerFinished, 2=AppData
    let mut stage = 0u8;
    let mut ks_opt: Option<tsos_identity::tls13::KeySchedule> = None;
    let mut cli_hs_sec = [0u8; 32];
    let mut srv_hs_sec = [0u8; 32];
    let mut cli_hs: Option<tsos_identity::tls13::TlsRecordCipher> = None;
    let mut srv_hs: Option<tsos_identity::tls13::TlsRecordCipher> = None;
    let mut cli_app: Option<tsos_identity::tls13::TlsRecordCipher> = None;
    let mut srv_app: Option<tsos_identity::tls13::TlsRecordCipher> = None;
    let mut out_len = 0usize;

    for _ in 0..160_000_000u32 {
        for idx in 0..8usize {
            let d = rx_descs.add(idx);
            let st = core::ptr::read_volatile(&(*d).status);
            if (st & 0x01) == 0 { continue; }
            let len = core::ptr::read_volatile(&(*d).length) as usize;
            let buf_phys = (*d).buffer_addr;
            let mut finish: Option<Result<usize, &'static str>> = None;

            if len >= 54 && len <= 2048 {
                let rx = core::slice::from_raw_parts((buf_phys + hhdm) as *const u8, len);
                if u16::from_be_bytes([rx[12], rx[13]]) == 0x0800 && rx[23] == 6 {
                    let ihl = ((rx[14] & 0x0F) as usize) * 4;
                    let ip_len = u16::from_be_bytes([rx[16], rx[17]]) as usize;
                    let toff = 14 + ihl;
                    if len >= toff + 20 {
                        let r_sport = u16::from_be_bytes([rx[toff], rx[toff + 1]]);
                        let r_dport = u16::from_be_bytes([rx[toff + 2], rx[toff + 3]]);
                        if r_sport == dst_port && r_dport == src_port {
                            let sseq = u32::from_be_bytes([rx[toff + 4], rx[toff + 5], rx[toff + 6], rx[toff + 7]]);
                            let hdr_len = ((rx[toff + 12] >> 4) as usize) * 4;
                            let flags = rx[toff + 13];
                            let poff = toff + hdr_len;
                            let fend = (14 + ip_len).min(len);
                            if sseq == ack && poff < fend {
                                let chunk = &rx[poff..fend];
                                let cn = chunk.len().min(stream.len() - s_len);
                                stream[s_len..s_len + cn].copy_from_slice(&chunk[..cn]);
                                s_len += cn;
                                ack = ack.wrapping_add(chunk.len() as u32);
                                send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x10, &[]);
                            }

                            while s_len >= 5 && finish.is_none() {
                                let rec_type = stream[0];
                                let rec_len = u16::from_be_bytes([stream[3], stream[4]]) as usize;
                                let total = 5 + rec_len;
                                if s_len < total { break; }

                                if stage == 0 {
                                    if rec_type == 0x15 {
                                        finish = Some(Err("TLS13 plaintext alert (SH)"));
                                    } else if rec_type == 0x16 {
                                        match tsos_identity::tls13_handshake::parse_server_hello(&stream[5..total]) {
                                            Some(sh) => {
                                                if t_len + rec_len > transcript.len() {
                                                    finish = Some(Err("TLS13 transcript overflow"));
                                                } else {
                                                    transcript[t_len..t_len + rec_len].copy_from_slice(&stream[5..total]);
                                                    t_len += rec_len;
                                                    let shared = tsos_identity::x25519::x25519(client_eph_secret, &sh.server_x25519_pub);
                                                    let ks = tsos_identity::tls13::KeySchedule::from_ecdhe(&shared);
                                                    let ch_sh_hash = tsos_identity::crypto::sha256(&transcript[..t_len]);
                                                    cli_hs_sec = ks.client_handshake_secret(&ch_sh_hash);
                                                    srv_hs_sec = ks.server_handshake_secret(&ch_sh_hash);
                                                    cli_hs = Some(tsos_identity::tls13::TlsRecordCipher::new(&cli_hs_sec));
                                                    srv_hs = Some(tsos_identity::tls13::TlsRecordCipher::new(&srv_hs_sec));
                                                    ks_opt = Some(ks);
                                                    stage = 1;
                                                }
                                            }
                                            None => finish = Some(Err("TLS13 invalid ServerHello")),
                                        }
                                    }
                                } else if stage == 1 {
                                    if rec_type == 0x14 {
                                        // Middlebox ChangeCipherSpec: skip
                                    } else if rec_type == 0x15 {
                                        finish = Some(Err("TLS13 plaintext alert (HS)"));
                                    } else if rec_type == 0x17 {
                                        let opened = srv_hs.as_mut().and_then(|c| c.open_record(&mut stream[..total]));
                                        match opened {
                                            Some((0x15, plen)) => {
                                                let desc = if plen >= 2 { stream[6] } else { 255 };
                                                let msg = match desc {
                                                    0 => "TLS13 enc alert(HS): close_notify",
                                                    10 => "TLS13 enc alert(HS): unexpected_message",
                                                    20 => "TLS13 enc alert(HS): bad_record_mac",
                                                    40 => "TLS13 enc alert(HS): handshake_failure",
                                                    47 => "TLS13 enc alert(HS): illegal_parameter",
                                                    48 => "TLS13 enc alert(HS): unknown_ca",
                                                    50 => "TLS13 enc alert(HS): decode_error",
                                                    51 => "TLS13 enc alert(HS): decrypt_error",
                                                    70 => "TLS13 enc alert(HS): protocol_version",
                                                    80 => "TLS13 enc alert(HS): internal_error",
                                                    109 => "TLS13 enc alert(HS): missing_extension",
                                                    112 => "TLS13 enc alert(HS): unrecognized_name",
                                                    116 => "TLS13 enc alert(HS): certificate_required",
                                                    120 => "TLS13 enc alert(HS): no_application_protocol",
                                                    _ => "TLS13 enc alert(HS): other",
                                                };
                                                finish = Some(Err(msg));
                                            }
                                            Some((0x16, plen)) => {
                                                if hs_len + plen > hs_buf.len() {
                                                    finish = Some(Err("TLS13 HS buffer overflow"));
                                                } else {
                                                    hs_buf[hs_len..hs_len + plen].copy_from_slice(&stream[5..5 + plen]);
                                                    hs_len += plen;
                                                    while hs_len >= 4 && stage == 1 && finish.is_none() {
                                                        let htype = hs_buf[0];
                                                        let mlen = ((hs_buf[1] as usize) << 16) | ((hs_buf[2] as usize) << 8) | (hs_buf[3] as usize);
                                                        let mtotal = 4 + mlen;
                                                        if hs_len < mtotal { break; }
                                                        if htype == 0x14 {
                                                            if mlen != 32 {
                                                                finish = Some(Err("TLS13 bad Server Finished len"));
                                                            } else {
                                                                let sf_hash = tsos_identity::crypto::sha256(&transcript[..t_len]);
                                                                let mut rvd = [0u8; 32];
                                                                rvd.copy_from_slice(&hs_buf[4..36]);
                                                                if !tsos_identity::tls13_handshake::verify_finished(&srv_hs_sec, &sf_hash, &rvd) {
                                                                    finish = Some(Err("TLS13 Server Finished verify failed"));
                                                                } else if t_len + mtotal > transcript.len() {
                                                                    finish = Some(Err("TLS13 transcript overflow"));
                                                                } else {
                                                                    transcript[t_len..t_len + mtotal].copy_from_slice(&hs_buf[..mtotal]);
                                                                    t_len += mtotal;
                                                                    let fin_hash = tsos_identity::crypto::sha256(&transcript[..t_len]);
                                                                    let ks = ks_opt.as_ref().unwrap();
                                                                    let mut c_app = tsos_identity::tls13::TlsRecordCipher::new(&ks.client_app_secret(&fin_hash));
                                                                    let s_app = tsos_identity::tls13::TlsRecordCipher::new(&ks.server_app_secret(&fin_hash));

                                                                    // Send Client Finished
                                                                    let cvd = tsos_identity::tls13_handshake::compute_finished_verify_data(&cli_hs_sec, &fin_hash);
                                                                    let mut cfin = [0u8; 36];
                                                                    cfin[0] = 0x14;
                                                                    cfin[3] = 0x20;
                                                                    cfin[4..36].copy_from_slice(&cvd);
                                                                    let mut enc = [0u8; 512];
                                                                    let elen = cli_hs.as_mut().unwrap().seal_record(0x16, &cfin, &mut enc).ok_or("seal Client Finished failed")?;
                                                                    send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x18, &enc[..elen]);
                                                                    seq = seq.wrapping_add(elen as u32);

                                                                    // Send Encrypted HTTP/1.0 GET
                                                                    let mut req = [0u8; 256];
                                                                    let mut rpos = 0usize;
                                                                    for part in ["GET ", path, " HTTP/1.0\r\nHost: ", host, "\r\nConnection: close\r\n\r\n"] {
                                                                        let pb = part.as_bytes();
                                                                        if rpos + pb.len() > req.len() { return Err("HTTP req too long"); }
                                                                        req[rpos..rpos + pb.len()].copy_from_slice(pb);
                                                                        rpos += pb.len();
                                                                    }
                                                                    let hlen = c_app.seal_record(0x17, &req[..rpos], &mut enc).ok_or("seal HTTP GET failed")?;
                                                                    send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x18, &enc[..hlen]);
                                                                    seq = seq.wrapping_add(hlen as u32);

                                                                    cli_app = Some(c_app);
                                                                    srv_app = Some(s_app);
                                                                    stage = 2;
                                                                }
                                                            }
                                                        } else {
                                                            if htype == 0x0b {
                                                                if let Some(der) = tsos_identity::tls13_handshake::extract_leaf_cert_from_hs(&hs_buf[..mtotal]) {
                                                                    let d = tsos_identity::crypto::sha256(der);
                                                                    for i in 0..32 {
                                                                        TLS_LAST_LEAF_SHA256[i].store(d[i], core::sync::atomic::Ordering::Relaxed);
                                                                    }
                                                                }
                                                            }
                                                            if t_len + mtotal <= transcript.len() {
                                                                transcript[t_len..t_len + mtotal].copy_from_slice(&hs_buf[..mtotal]);
                                                                t_len += mtotal;
                                                            }
                                                        }
                                                        hs_buf.copy_within(mtotal..hs_len, 0);
                                                        hs_len -= mtotal;
                                                    }
                                                }
                                            }
                                            Some(_) => {}
                                            None => finish = Some(Err("TLS13 HS AEAD open failed")),
                                        }
                                    }
                                } else if stage == 2 {
                                    if rec_type == 0x17 {
                                        let opened = srv_app.as_mut().and_then(|c| c.open_record(&mut stream[..total]));
                                        match opened {
                                            Some((0x17, plen)) => {
                                                let copy_n = plen.min(out.len() - out_len);
                                                out[out_len..out_len + copy_n].copy_from_slice(&stream[5..5 + copy_n]);
                                                out_len += copy_n;
                                                if out_len >= out.len() {
                                                    send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x11, &[]);
                                                    finish = Some(Ok(out_len));
                                                }
                                            }
                                            Some((0x15, _)) => {
                                                send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x11, &[]);
                                                finish = Some(if out_len > 0 { Ok(out_len) } else { Err("TLS13 closed before HTTP body") });
                                            }
                                            Some((0x16, _)) => { /* ignore NewSessionTicket */ }
                                            Some(_) => {}
                                            None => finish = Some(Err("TLS13 APP AEAD open failed")),
                                        }
                                    }
                                }

                                stream.copy_within(total..s_len, 0);
                                s_len -= total;
                            }

                            if finish.is_none() && (flags & 0x01) != 0 && sseq == ack {
                                ack = ack.wrapping_add(1);
                                send_tcp_seg(mmio_base, tx_ring_phys, next_tx(), hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x11, &[]);
                                finish = Some(if out_len > 0 { Ok(out_len) } else { Err("TLS13 FIN before HTTP data") });
                            }
                        }
                    }
                }
            }
            core::ptr::write_volatile(&mut (*d).status, 0);
            core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, idx as u32);
            if let Some(res) = finish {
                let _ = cli_app.as_ref();
                return res;
            }
        }
        core::hint::spin_loop();
    }
    if out_len > 0 { Ok(out_len) } else { Err("TLS13 httpsget timeout") }
}

pub unsafe fn http_get_live(
    mmio_base: usize,
    src_mac: [u8; 6],
    dst_mac: [u8; 6],
    src_ip: [u8; 4],
    dst_ip: [u8; 4],
    host: &str,
    path: &str,
    out: &mut [u8],
    mem: &mut crate::memory::AdaptiveMemoryManager,
    hhdm: u64,
) -> Option<usize> {
    http_get_live_port(mmio_base, src_mac, dst_mac, src_ip, dst_ip, 80, host, path, out, mem, hhdm)
}

/// Performs a live TCP HTTP/1.0 GET request to `dst_ip:dst_port` over the `e1000` DMA ring.
/// # Safety
/// `enable_rx_tx_dma()` must have succeeded and `mmio_base` must be mapped BAR0.
#[allow(clippy::too_many_arguments)]
pub unsafe fn http_get_live_port(
    mmio_base: usize,
    src_mac: [u8; 6],
    dst_mac: [u8; 6],
    src_ip: [u8; 4],
    dst_ip: [u8; 4],
    dst_port: u16,
    host: &str,
    path: &str,
    out: &mut [u8],
    mem: &mut crate::memory::AdaptiveMemoryManager,
    hhdm: u64,
) -> Option<usize> {
    let rx_ring_phys = E1000_RX_RING_PHYS.load(core::sync::atomic::Ordering::Acquire);
    let tx_ring_phys = E1000_TX_RING_PHYS.load(core::sync::atomic::Ordering::Acquire);
    if rx_ring_phys == 0 || tx_ring_phys == 0 || out.is_empty() {
        return None;
    }
    let rx_descs = (rx_ring_phys + hhdm) as *mut E1000RxDesc;
    let tx_phys = mem.alloc_frame()?;
    static E1000_TCP_PORT: core::sync::atomic::AtomicU16 = core::sync::atomic::AtomicU16::new(49500);
    let src_port: u16 = E1000_TCP_PORT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    let mut seq: u32 = 0x1000_0001;

    // Use 4 non-overlapping 1 KiB slots inside the 4 KiB page so back-to-back DMA reads never collide.
    let mut tx_slot = 0u64;
    let mut next_tx = || -> u64 {
        let addr = tx_phys + (tx_slot % 4) * 1024;
        tx_slot = tx_slot.wrapping_add(1);
        addr
    };

    // 1) SYN
    let syn_buf = next_tx();
    send_tcp_seg(mmio_base, tx_ring_phys, syn_buf, hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, 0, 0x02, &[]);

    let mut srv_ack: Option<u32> = None;
    for _ in 0..80_000_000u32 {
        for idx in 0..8usize {
            let d = rx_descs.add(idx);
            let st = core::ptr::read_volatile(&(*d).status);
            if (st & 0x01) == 0 { continue; }
            let len = core::ptr::read_volatile(&(*d).length) as usize;
            let buf_phys = (*d).buffer_addr;
            if len >= 54 && len <= 2048 {
                let rx = core::slice::from_raw_parts((buf_phys + hhdm) as *const u8, len);
                if u16::from_be_bytes([rx[12], rx[13]]) == 0x0800 && rx[23] == 6 {
                    let ihl = ((rx[14] & 0x0F) as usize) * 4;
                    let toff = 14 + ihl;
                    if len >= toff + 20 {
                        let r_sport = u16::from_be_bytes([rx[toff], rx[toff + 1]]);
                        let r_dport = u16::from_be_bytes([rx[toff + 2], rx[toff + 3]]);
                        let flags = rx[toff + 13];
                        if r_sport == dst_port && r_dport == src_port && (flags & 0x12) == 0x12 {
                            let sseq = u32::from_be_bytes([rx[toff + 4], rx[toff + 5], rx[toff + 6], rx[toff + 7]]);
                            srv_ack = Some(sseq.wrapping_add(1));
                        }
                    }
                }
            }
            core::ptr::write_volatile(&mut (*d).status, 0);
            core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, idx as u32);
            if srv_ack.is_some() { break; }
        }
        if srv_ack.is_some() { break; }
        core::hint::spin_loop();
    }

    let mut ack = srv_ack?;
    seq = seq.wrapping_add(1);

    // 2) ACK handshake
    let ack_buf = next_tx();
    send_tcp_seg(mmio_base, tx_ring_phys, ack_buf, hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x10, &[]);

    // 3) Send HTTP/1.0 GET request (PSH | ACK)
    let mut req = [0u8; 256];
    let mut rpos = 0usize;
    for part in ["GET ", path, " HTTP/1.0\r\nHost: ", host, "\r\nConnection: close\r\n\r\n"] {
        let pb = part.as_bytes();
        if rpos + pb.len() > req.len() { return None; }
        req[rpos..rpos + pb.len()].copy_from_slice(pb);
        rpos += pb.len();
    }
    let get_buf = next_tx();
    send_tcp_seg(mmio_base, tx_ring_phys, get_buf, hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x18, &req[..rpos]);
    seq = seq.wrapping_add(rpos as u32);

    // 4) Collect response payload until FIN or buffer full
    let mut total = 0usize;
    let mut got_data = false;
    for _ in 0..120_000_000u32 {
        for idx in 0..8usize {
            let d = rx_descs.add(idx);
            let st = core::ptr::read_volatile(&(*d).status);
            if (st & 0x01) == 0 { continue; }
            let len = core::ptr::read_volatile(&(*d).length) as usize;
            let buf_phys = (*d).buffer_addr;
            let mut done = false;
            if len >= 54 && len <= 2048 {
                let rx = core::slice::from_raw_parts((buf_phys + hhdm) as *const u8, len);
                if u16::from_be_bytes([rx[12], rx[13]]) == 0x0800 && rx[23] == 6 {
                    let ip_total = u16::from_be_bytes([rx[16], rx[17]]) as usize;
                    let ihl = ((rx[14] & 0x0F) as usize) * 4;
                    let toff = 14 + ihl;
                    if len >= toff + 20 && 14 + ip_total <= len {
                        let r_sport = u16::from_be_bytes([rx[toff], rx[toff + 1]]);
                        let r_dport = u16::from_be_bytes([rx[toff + 2], rx[toff + 3]]);
                        if r_sport == dst_port && r_dport == src_port {
                            let sseq = u32::from_be_bytes([rx[toff + 4], rx[toff + 5], rx[toff + 6], rx[toff + 7]]);
                            let doff = ((rx[toff + 12] >> 4) as usize) * 4;
                            let flags = rx[toff + 13];
                            let p_start = toff + doff;
                            let p_end = 14 + ip_total;
                            if p_end >= p_start && p_start <= len {
                                let plen = p_end - p_start;
                                if plen > 0 && sseq == ack {
                                    let copy_n = core::cmp::min(plen, out.len() - total);
                                    out[total..total + copy_n].copy_from_slice(&rx[p_start..p_start + copy_n]);
                                    total += copy_n;
                                    ack = ack.wrapping_add(plen as u32);
                                    got_data = true;
                                    let dack_buf = next_tx(); send_tcp_seg(mmio_base, tx_ring_phys, dack_buf, hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x10, &[]);
                                }
                                if (flags & 0x01) != 0 && sseq == ack {
                                    ack = ack.wrapping_add(1);
                                    let fin_buf = next_tx(); send_tcp_seg(mmio_base, tx_ring_phys, fin_buf, hhdm, src_mac, dst_mac, src_ip, dst_ip, src_port, dst_port, seq, ack, 0x11, &[]);
                                    done = true;
                                }
                            }
                        }
                    }
                }
            }
            core::ptr::write_volatile(&mut (*d).status, 0);
            core::ptr::write_volatile((mmio_base + E1000_REG_RDT) as *mut u32, idx as u32);
            if done || total >= out.len() {
                return if got_data { Some(total) } else { None };
            }
        }
        core::hint::spin_loop();
    }
    if got_data { Some(total) } else { None }
}
