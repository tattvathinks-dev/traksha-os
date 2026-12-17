use crate::hal::x86_64::{timer, virtio_net::VirtioNet};

pub const GUEST_IP: [u8; 4] = [10, 0, 2, 15];
pub const DEFAULT_GW_IP: [u8; 4] = [10, 0, 2, 2];

pub fn parse_ipv4(s: &str) -> Option<[u8; 4]> {
    let mut parts = s.split('.');
    let mut ip = [0u8; 4];
    for byte in ip.iter_mut() {
        let p = parts.next()?;
        *byte = p.parse::<u8>().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    Some(ip)
}

fn internet_checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut i = 0;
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

fn build_arp_request(src_mac: [u8; 6], src_ip: [u8; 4], target_ip: [u8; 4]) -> [u8; 42] {
    let mut pkt = [0u8; 42];
    pkt[0..6].copy_from_slice(&[0xFF; 6]);       // Broadcast dst MAC
    pkt[6..12].copy_from_slice(&src_mac);        // Src MAC
    pkt[12..14].copy_from_slice(&0x0806u16.to_be_bytes()); // ARP
    pkt[14..16].copy_from_slice(&1u16.to_be_bytes());      // Ethernet
    pkt[16..18].copy_from_slice(&0x0800u16.to_be_bytes()); // IPv4
    pkt[18] = 6; // MAC len
    pkt[19] = 4; // IP len
    pkt[20..22].copy_from_slice(&1u16.to_be_bytes());      // Request
    pkt[22..28].copy_from_slice(&src_mac);
    pkt[28..32].copy_from_slice(&src_ip);
    pkt[32..38].copy_from_slice(&[0; 6]);
    pkt[38..42].copy_from_slice(&target_ip);
    pkt
}

fn build_icmp_echo(
    src_mac: [u8; 6],
    dst_mac: [u8; 6],
    src_ip: [u8; 4],
    dst_ip: [u8; 4],
    seq: u16,
) -> [u8; 58] {
    let mut pkt = [0u8; 58];
    // Ethernet header (14 B)
    pkt[0..6].copy_from_slice(&dst_mac);
    pkt[6..12].copy_from_slice(&src_mac);
    pkt[12..14].copy_from_slice(&0x0800u16.to_be_bytes());

    // IPv4 header (20 B) -> total len = 44 B (20 IP + 24 ICMP)
    let ip_start = 14;
    pkt[ip_start] = 0x45;
    pkt[ip_start + 2..ip_start + 4].copy_from_slice(&44u16.to_be_bytes());
    pkt[ip_start + 4..ip_start + 6].copy_from_slice(&seq.to_be_bytes());
    pkt[ip_start + 8] = 64; // TTL
    pkt[ip_start + 9] = 1;  // ICMP
    pkt[ip_start + 12..ip_start + 16].copy_from_slice(&src_ip);
    pkt[ip_start + 16..ip_start + 20].copy_from_slice(&dst_ip);
    let ip_csum = internet_checksum(&pkt[ip_start..ip_start + 20]);
    pkt[ip_start + 10..ip_start + 12].copy_from_slice(&ip_csum.to_be_bytes());

    // ICMP Echo Request (8 B header + 16 B payload = 24 B)
    let ic = 34;
    pkt[ic] = 8; // Echo Request
    pkt[ic + 1] = 0;
    pkt[ic + 4..ic + 6].copy_from_slice(&0x5453u16.to_be_bytes()); // ID "TS"
    pkt[ic + 6..ic + 8].copy_from_slice(&seq.to_be_bytes());
    pkt[ic + 8..ic + 24].copy_from_slice(b"TrakshaOS-TSOS!!");
    let icmp_csum = internet_checksum(&pkt[ic..ic + 24]);
    pkt[ic + 2..ic + 4].copy_from_slice(&icmp_csum.to_be_bytes());

    pkt
}

pub fn ping(nic: &mut VirtioNet, target_ip: [u8; 4], seq: u16) -> Result<([u8; 6], u64), &'static str> {
    let mut rx_buf = [0u8; 1518];

    // Step 1: ARP Resolution
    let arp_req = build_arp_request(nic.mac, GUEST_IP, target_ip);
    if !nic.send_frame(&arp_req) {
        return Err("TX failed for ARP request");
    }

    let start_arp = timer::ticks();
    let mut target_mac: Option<[u8; 6]> = None;

    while timer::ticks().saturating_sub(start_arp) < 150 {
        if let Some(len) = nic.poll_frame(&mut rx_buf) {
            if len >= 42 && &rx_buf[12..14] == &[0x08, 0x06] {
                let opcode = u16::from_be_bytes([rx_buf[20], rx_buf[21]]);
                if opcode == 2 && rx_buf[28..32] == target_ip {
                    let mut m = [0u8; 6];
                    m.copy_from_slice(&rx_buf[22..28]);
                    target_mac = Some(m);
                    break;
                }
            }
        }
        unsafe { core::arch::asm!("hlt", options(nomem, nostack)) }
    }

    let dst_mac = target_mac.ok_or("ARP timeout (no reply)")?;

    // Step 2: ICMP Echo Request
    let t0 = timer::ticks();
    let echo = build_icmp_echo(nic.mac, dst_mac, GUEST_IP, target_ip, seq);
    if !nic.send_frame(&echo) {
        return Err("TX failed for ICMP echo");
    }

    while timer::ticks().saturating_sub(t0) < 200 {
        if let Some(len) = nic.poll_frame(&mut rx_buf) {
            if len >= 42
                && &rx_buf[12..14] == &[0x08, 0x00]
                && rx_buf[23] == 1
                && rx_buf[34] == 0
                && rx_buf[26..30] == target_ip
            {
                let dt_ms = timer::ticks().saturating_sub(t0) * 10;
                return Ok((dst_mac, dt_ms));
            }
        }
        unsafe { core::arch::asm!("hlt", options(nomem, nostack)) }
    }

    Err("ICMP timeout (no echo reply)")
}
