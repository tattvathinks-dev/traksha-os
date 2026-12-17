use crate::hal::x86_64::{timer, virtio_net::VirtioNet};

pub const GUEST_IP: [u8; 4] = [10, 0, 2, 15];
pub const DEFAULT_GW_IP: [u8; 4] = [10, 0, 2, 2];
pub const DNS_IP: [u8; 4] = [10, 0, 2, 3];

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
    pkt[0..6].copy_from_slice(&[0xFF; 6]);
    pkt[6..12].copy_from_slice(&src_mac);
    pkt[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
    pkt[14..16].copy_from_slice(&1u16.to_be_bytes());
    pkt[16..18].copy_from_slice(&0x0800u16.to_be_bytes());
    pkt[18] = 6;
    pkt[19] = 4;
    pkt[20..22].copy_from_slice(&1u16.to_be_bytes());
    pkt[22..28].copy_from_slice(&src_mac);
    pkt[28..32].copy_from_slice(&src_ip);
    pkt[32..38].copy_from_slice(&[0; 6]);
    pkt[38..42].copy_from_slice(&target_ip);
    pkt
}

fn arp_resolve(nic: &mut VirtioNet, target_ip: [u8; 4]) -> Result<[u8; 6], &'static str> {
    let mut rx_buf = [0u8; 1518];
    let arp_req = build_arp_request(nic.mac, GUEST_IP, target_ip);
    if !nic.send_frame(&arp_req) {
        return Err("TX failed for ARP request");
    }

    let start = timer::ticks();
    while timer::ticks().saturating_sub(start) < 150 {
        if let Some(len) = nic.poll_frame(&mut rx_buf) {
            if len >= 42 && &rx_buf[12..14] == &[0x08, 0x06] {
                let opcode = u16::from_be_bytes([rx_buf[20], rx_buf[21]]);
                if opcode == 2 && rx_buf[28..32] == target_ip {
                    let mut m = [0u8; 6];
                    m.copy_from_slice(&rx_buf[22..28]);
                    return Ok(m);
                }
            }
        }
        unsafe { core::arch::asm!("hlt", options(nomem, nostack)) }
    }
    Err("ARP timeout (no reply)")
}

fn build_icmp_echo(
    src_mac: [u8; 6],
    dst_mac: [u8; 6],
    src_ip: [u8; 4],
    dst_ip: [u8; 4],
    seq: u16,
) -> [u8; 58] {
    let mut pkt = [0u8; 58];
    pkt[0..6].copy_from_slice(&dst_mac);
    pkt[6..12].copy_from_slice(&src_mac);
    pkt[12..14].copy_from_slice(&0x0800u16.to_be_bytes());

    let ip_start = 14;
    pkt[ip_start] = 0x45;
    pkt[ip_start + 2..ip_start + 4].copy_from_slice(&44u16.to_be_bytes());
    pkt[ip_start + 4..ip_start + 6].copy_from_slice(&seq.to_be_bytes());
    pkt[ip_start + 8] = 64;
    pkt[ip_start + 9] = 1;
    pkt[ip_start + 12..ip_start + 16].copy_from_slice(&src_ip);
    pkt[ip_start + 16..ip_start + 20].copy_from_slice(&dst_ip);
    let ip_csum = internet_checksum(&pkt[ip_start..ip_start + 20]);
    pkt[ip_start + 10..ip_start + 12].copy_from_slice(&ip_csum.to_be_bytes());

    let ic = 34;
    pkt[ic] = 8;
    pkt[ic + 1] = 0;
    pkt[ic + 4..ic + 6].copy_from_slice(&0x5453u16.to_be_bytes());
    pkt[ic + 6..ic + 8].copy_from_slice(&seq.to_be_bytes());
    pkt[ic + 8..ic + 24].copy_from_slice(b"TrakshaOS-TSOS!!");
    let icmp_csum = internet_checksum(&pkt[ic..ic + 24]);
    pkt[ic + 2..ic + 4].copy_from_slice(&icmp_csum.to_be_bytes());
    pkt
}

pub fn ping(nic: &mut VirtioNet, target_ip: [u8; 4], seq: u16) -> Result<([u8; 6], u64), &'static str> {
    let dst_mac = arp_resolve(nic, target_ip)?;
    let mut rx_buf = [0u8; 1518];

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

fn skip_dns_name(dns: &[u8], mut off: usize) -> Option<usize> {
    while off < dns.len() {
        let len = dns[off];
        if len == 0 {
            return Some(off + 1);
        }
        if (len & 0xC0) == 0xC0 {
            return Some(off + 2);
        }
        off += 1 + (len as usize);
    }
    None
}

pub fn dns_resolve(nic: &mut VirtioNet, domain: &str) -> Result<([u8; 4], u64), &'static str> {
    let gw_mac = arp_resolve(nic, DEFAULT_GW_IP)?;

    let mut pkt = [0u8; 512];
    let dns_start = 14 + 20 + 8; // 42
    let mut pos = dns_start;

    // DNS Header (12 bytes)
    let tx_id: u16 = 0x5453;
    pkt[pos..pos + 2].copy_from_slice(&tx_id.to_be_bytes());
    pkt[pos + 2..pos + 4].copy_from_slice(&0x0100u16.to_be_bytes()); // RD=1
    pkt[pos + 4..pos + 6].copy_from_slice(&1u16.to_be_bytes());      // QDCOUNT=1
    pos += 12;

    // Encode QNAME
    for label in domain.split('.') {
        if label.is_empty() || label.len() > 63 || pos + 1 + label.len() + 6 > pkt.len() {
            return Err("Invalid domain name");
        }
        pkt[pos] = label.len() as u8;
        pos += 1;
        pkt[pos..pos + label.len()].copy_from_slice(label.as_bytes());
        pos += label.len();
    }
    pkt[pos] = 0; // End of QNAME
    pos += 1;
    pkt[pos..pos + 2].copy_from_slice(&1u16.to_be_bytes()); // QTYPE = A
    pkt[pos + 2..pos + 4].copy_from_slice(&1u16.to_be_bytes()); // QCLASS = IN
    pos += 4;

    let dns_len = pos - dns_start;
    let udp_len = (8 + dns_len) as u16;
    let ip_len = (20 + udp_len as usize) as u16;

    // Ethernet header
    pkt[0..6].copy_from_slice(&gw_mac);
    pkt[6..12].copy_from_slice(&nic.mac);
    pkt[12..14].copy_from_slice(&0x0800u16.to_be_bytes());

    // IPv4 header
    pkt[14] = 0x45;
    pkt[16..18].copy_from_slice(&ip_len.to_be_bytes());
    pkt[18..20].copy_from_slice(&tx_id.to_be_bytes());
    pkt[22] = 64;
    pkt[23] = 17; // UDP
    pkt[26..30].copy_from_slice(&GUEST_IP);
    pkt[30..34].copy_from_slice(&DNS_IP);
    let ip_csum = internet_checksum(&pkt[14..34]);
    pkt[24..26].copy_from_slice(&ip_csum.to_be_bytes());

    // UDP header
    pkt[34..36].copy_from_slice(&49152u16.to_be_bytes()); // src port
    pkt[36..38].copy_from_slice(&53u16.to_be_bytes());    // dst port (DNS)
    pkt[38..40].copy_from_slice(&udp_len.to_be_bytes());
    pkt[40..42].copy_from_slice(&0u16.to_be_bytes());     // optional checksum in IPv4

    let t0 = timer::ticks();
    if !nic.send_frame(&pkt[..pos]) {
        return Err("TX failed for DNS query");
    }

    let mut rx_buf = [0u8; 1518];
    while timer::ticks().saturating_sub(t0) < 400 {
        if let Some(len) = nic.poll_frame(&mut rx_buf) {
            if len >= dns_start + 12
                && &rx_buf[12..14] == &[0x08, 0x00]
                && rx_buf[23] == 17
                && u16::from_be_bytes([rx_buf[34], rx_buf[35]]) == 53
            {
                let dns = &rx_buf[dns_start..len];
                let resp_id = u16::from_be_bytes([dns[0], dns[1]]);
                if resp_id != tx_id {
                    continue;
                }
                let qd = u16::from_be_bytes([dns[4], dns[5]]) as usize;
                let an = u16::from_be_bytes([dns[6], dns[7]]) as usize;
                let mut off = 12;
                for _ in 0..qd {
                    off = skip_dns_name(dns, off).ok_or("Malformed DNS question")? + 4;
                }
                for _ in 0..an {
                    off = skip_dns_name(dns, off).ok_or("Malformed DNS answer")?;
                    if off + 10 > dns.len() {
                        break;
                    }
                    let rtype = u16::from_be_bytes([dns[off], dns[off + 1]]);
                    let rdlen = u16::from_be_bytes([dns[off + 8], dns[off + 9]]) as usize;
                    off += 10;
                    if rtype == 1 && rdlen == 4 && off + 4 <= dns.len() {
                        let ip = [dns[off], dns[off + 1], dns[off + 2], dns[off + 3]];
                        let dt_ms = timer::ticks().saturating_sub(t0) * 10;
                        return Ok((ip, dt_ms));
                    }
                    off += rdlen;
                }
                return Err("No IPv4 A record found");
            }
        }
        unsafe { core::arch::asm!("hlt", options(nomem, nostack)) }
    }

    Err("DNS timeout (check internet/QEMU user-net)")
}
