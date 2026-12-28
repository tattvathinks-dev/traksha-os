use crate::hal::x86_64::{timer, virtio_net::VirtioNet};

/// Hardware-agnostic Ethernet L2 frame transport trait (zero heap, zero `unsafe`, static dispatch).
pub trait NetDevice {
    fn mac_addr(&self) -> [u8; 6];
    fn send_frame(&mut self, eth_frame: &[u8]) -> bool;
    fn poll_frame(&mut self, out: &mut [u8]) -> Option<usize>;
}

impl NetDevice for VirtioNet {
    #[inline]
    fn mac_addr(&self) -> [u8; 6] {
        self.mac
    }

    #[inline]
    fn send_frame(&mut self, eth_frame: &[u8]) -> bool {
        VirtioNet::send_frame(self, eth_frame)
    }

    #[inline]
    fn poll_frame(&mut self, out: &mut [u8]) -> Option<usize> {
        VirtioNet::poll_frame(self, out)
    }
}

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

fn arp_resolve(nic: &mut impl NetDevice, target_ip: [u8; 4]) -> Result<[u8; 6], &'static str> {
    let mut rx_buf = [0u8; 1518];
    let arp_req = build_arp_request(nic.mac_addr(), GUEST_IP, target_ip);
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

pub fn ping(nic: &mut impl NetDevice, target_ip: [u8; 4], seq: u16) -> Result<([u8; 6], u64), &'static str> {
    let dst_mac = arp_resolve(nic, target_ip)?;
    let mut rx_buf = [0u8; 1518];

    let t0 = timer::ticks();
    let echo = build_icmp_echo(nic.mac_addr(), dst_mac, GUEST_IP, target_ip, seq);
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

pub fn dns_resolve(nic: &mut impl NetDevice, domain: &str) -> Result<([u8; 4], u64), &'static str> {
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
    pkt[6..12].copy_from_slice(&nic.mac_addr());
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

fn tcp_checksum(src_ip: [u8; 4], dst_ip: [u8; 4], tcp: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    sum += u16::from_be_bytes([src_ip[0], src_ip[1]]) as u32;
    sum += u16::from_be_bytes([src_ip[2], src_ip[3]]) as u32;
    sum += u16::from_be_bytes([dst_ip[0], dst_ip[1]]) as u32;
    sum += u16::from_be_bytes([dst_ip[2], dst_ip[3]]) as u32;
    sum += 6u32; // TCP protocol
    sum += tcp.len() as u32;

    let mut i = 0;
    while i + 1 < tcp.len() {
        sum += u16::from_be_bytes([tcp[i], tcp[i + 1]]) as u32;
        i += 2;
    }
    if i < tcp.len() {
        sum += (tcp[i] as u32) << 8;
    }
    while (sum >> 16) != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

fn send_tcp_packet(
    nic: &mut impl NetDevice,
    dst_mac: [u8; 6],
    dst_ip: [u8; 4],
    src_port: u16,
    dst_port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    payload: &[u8],
) -> bool {
    let mut pkt = [0u8; 1024];
    let tcp_len = 20 + payload.len();
    let ip_len = 20 + tcp_len;
    let total = 14 + ip_len;
    if total > pkt.len() {
        return false;
    }

    // Ethernet
    pkt[0..6].copy_from_slice(&dst_mac);
    pkt[6..12].copy_from_slice(&nic.mac_addr());
    pkt[12..14].copy_from_slice(&0x0800u16.to_be_bytes());

    // IPv4
    pkt[14] = 0x45;
    pkt[16..18].copy_from_slice(&(ip_len as u16).to_be_bytes());
    pkt[18..20].copy_from_slice(&(seq as u16).to_be_bytes());
    pkt[22] = 64;
    pkt[23] = 6; // TCP
    pkt[26..30].copy_from_slice(&GUEST_IP);
    pkt[30..34].copy_from_slice(&dst_ip);
    let ip_csum = internet_checksum(&pkt[14..34]);
    pkt[24..26].copy_from_slice(&ip_csum.to_be_bytes());

    // TCP Header (20 bytes)
    let t = 34;
    pkt[t..t + 2].copy_from_slice(&src_port.to_be_bytes());
    pkt[t + 2..t + 4].copy_from_slice(&dst_port.to_be_bytes());
    pkt[t + 4..t + 8].copy_from_slice(&seq.to_be_bytes());
    pkt[t + 8..t + 12].copy_from_slice(&ack.to_be_bytes());
    pkt[t + 12] = 0x50; // data offset = 5 (20 bytes)
    pkt[t + 13] = flags;
    pkt[t + 14..t + 16].copy_from_slice(&4096u16.to_be_bytes()); // window
    if !payload.is_empty() {
        pkt[t + 20..t + 20 + payload.len()].copy_from_slice(payload);
    }
    let csum = tcp_checksum(GUEST_IP, dst_ip, &pkt[t..t + tcp_len]);
    pkt[t + 16..t + 18].copy_from_slice(&csum.to_be_bytes());

    nic.send_frame(&pkt[..total])
}

/// Clean-room TCP 3-way handshake + HTTP/1.0 GET fetch over port 80
pub fn http_get(
    nic: &mut impl NetDevice,
    host: &str,
    dst_ip: [u8; 4],
    out: &mut [u8],
) -> Result<usize, &'static str> {
    let gw_mac = arp_resolve(nic, DEFAULT_GW_IP)?;
    let src_port: u16 = 49200 + ((timer::ticks() & 0xFF) as u16);
    let mut seq: u32 = 0x1000_0001 + (timer::ticks() as u32);
    let dst_port: u16 = 80;

    // 1. Send SYN
    if !send_tcp_packet(nic, gw_mac, dst_ip, src_port, dst_port, seq, 0, 0x02, &[]) {
        return Err("TX failed for TCP SYN");
    }

    // 2. Wait for SYN-ACK
    let mut rx_buf = [0u8; 1518];
    let t0 = timer::ticks();
    let mut server_ack: Option<u32> = None;

    while timer::ticks().saturating_sub(t0) < 400 {
        if let Some(len) = nic.poll_frame(&mut rx_buf) {
            if len >= 54
                && &rx_buf[12..14] == &[0x08, 0x00]
                && rx_buf[23] == 6
                && rx_buf[26..30] == dst_ip
                && u16::from_be_bytes([rx_buf[36], rx_buf[37]]) == src_port
            {
                let flags = rx_buf[47];
                if (flags & 0x12) == 0x12 {
                    let s_seq = u32::from_be_bytes([rx_buf[38], rx_buf[39], rx_buf[40], rx_buf[41]]);
                    server_ack = Some(s_seq.wrapping_add(1));
                    break;
                }
            }
        }
        unsafe { core::arch::asm!("hlt", options(nomem, nostack)) }
    }

    let mut ack = server_ack.ok_or("TCP SYN-ACK timeout")?;
    seq = seq.wrapping_add(1);

    // 3. Send ACK
    let _ = send_tcp_packet(nic, gw_mac, dst_ip, src_port, dst_port, seq, ack, 0x10, &[]);

    // 4. Send HTTP/1.0 GET
    let mut req = [0u8; 160];
    let mut p = 0;
    for chunk in [
        "GET / HTTP/1.0\r\nHost: ",
        host,
        "\r\nUser-Agent: TrakshaOS-TSOS/1.4\r\nConnection: close\r\n\r\n",
    ] {
        let b = chunk.as_bytes();
        if p + b.len() > req.len() {
            return Err("Hostname too long");
        }
        req[p..p + b.len()].copy_from_slice(b);
        p += b.len();
    }
    let _ = send_tcp_packet(nic, gw_mac, dst_ip, src_port, dst_port, seq, ack, 0x18, &req[..p]);
    seq = seq.wrapping_add(p as u32);

    // 5. Collect HTTP response bytes
    let mut written = 0usize;
    let t1 = timer::ticks();
    while timer::ticks().saturating_sub(t1) < 500 && written < out.len() {
        if let Some(len) = nic.poll_frame(&mut rx_buf) {
            if len >= 54
                && &rx_buf[12..14] == &[0x08, 0x00]
                && rx_buf[23] == 6
                && rx_buf[26..30] == dst_ip
                && u16::from_be_bytes([rx_buf[36], rx_buf[37]]) == src_port
            {
                let ip_hdr_len = ((rx_buf[14] & 0x0F) as usize) * 4;
                let ip_total = u16::from_be_bytes([rx_buf[16], rx_buf[17]]) as usize;
                let tcp_start = 14 + ip_hdr_len;
                if tcp_start + 20 > len {
                    continue;
                }
                let tcp_hdr_len = ((rx_buf[tcp_start + 12] >> 4) as usize) * 4;
                let flags = rx_buf[tcp_start + 13];
                let payload_start = tcp_start + tcp_hdr_len;
                let pkt_end = core::cmp::min(14 + ip_total, len);

                if payload_start < pkt_end {
                    let data = &rx_buf[payload_start..pkt_end];
                    let take = core::cmp::min(data.len(), out.len() - written);
                    out[written..written + take].copy_from_slice(&data[..take]);
                    written += take;
                    ack = ack.wrapping_add(data.len() as u32);
                    let _ = send_tcp_packet(nic, gw_mac, dst_ip, src_port, dst_port, seq, ack, 0x10, &[]);
                }
                if (flags & 0x01) != 0 || (flags & 0x04) != 0 {
                    // FIN or RST
                    if (flags & 0x01) != 0 {
                        ack = ack.wrapping_add(1);
                        let _ = send_tcp_packet(nic, gw_mac, dst_ip, src_port, dst_port, seq, ack, 0x11, &[]);
                    }
                    break;
                }
            }
        }
        unsafe { core::arch::asm!("hlt", options(nomem, nostack)) }
    }

    Ok(written)
}

/// Returns `true` if `mask` is a contiguous IPv4 netmask (e.g. `255.255.255.0`).
#[allow(dead_code)]
pub struct Tls13HandshakeState {
    pub gw_mac: [u8; 6],
    pub dst_ip: [u8; 4],
    pub src_port: u16,
    pub dst_port: u16,
    pub seq: u32,
    pub ack: u32,
    pub key_schedule: tsos_identity::tls13::KeySchedule,
    pub server_cipher_suite: u16,
    pub server_version: u16,
}

/// Performs a live TCP 3-way handshake + RFC 8446 TLS 1.3 ClientHello/ServerHello
/// with X25519 ECDHE key agreement over `NetDevice` (`e1000`).
#[allow(dead_code)]
pub fn tls13_connect_handshake(
    nic: &mut impl NetDevice,
    sni_host: &str,
    dst_ip: [u8; 4],
    dst_port: u16,
    client_random: &[u8; 32],
    client_eph_secret: &[u8; 32],
) -> Result<Tls13HandshakeState, &'static str> {
    let gw_mac = arp_resolve(nic, DEFAULT_GW_IP)?;
    let src_port: u16 = 49300 + ((timer::ticks() & 0xFF) as u16);
    let mut seq: u32 = 0x2000_0001 + (timer::ticks() as u32);

    // 1. TCP SYN
    if !send_tcp_packet(nic, gw_mac, dst_ip, src_port, dst_port, seq, 0, 0x02, &[]) {
        return Err("TLS13: TX failed for TCP SYN");
    }

    // 2. Wait for SYN-ACK
    let mut rx_buf = [0u8; 1518];
    let t0 = timer::ticks();
    let mut server_ack: Option<u32> = None;
    while timer::ticks().saturating_sub(t0) < 400 {
        if let Some(len) = nic.poll_frame(&mut rx_buf) {
            if len >= 54
                && &rx_buf[12..14] == &[0x08, 0x00]
                && rx_buf[23] == 6
                && rx_buf[26..30] == dst_ip
                && u16::from_be_bytes([rx_buf[36], rx_buf[37]]) == src_port
                && (rx_buf[47] & 0x12) == 0x12
            {
                let s_seq = u32::from_be_bytes([rx_buf[38], rx_buf[39], rx_buf[40], rx_buf[41]]);
                server_ack = Some(s_seq.wrapping_add(1));
                break;
            }
        }
        unsafe { core::arch::asm!("hlt", options(nomem, nostack)) }
    }
    let mut ack = server_ack.ok_or("TLS13: TCP SYN-ACK timeout")?;
    seq = seq.wrapping_add(1);
    let _ = send_tcp_packet(nic, gw_mac, dst_ip, src_port, dst_port, seq, ack, 0x10, &[]);

    // 3. Encode & transmit TLS 1.3 ClientHello (X25519 + SNI)
    let client_pub = tsos_identity::x25519::x25519_public(client_eph_secret);
    let mut ch_buf = [0u8; 512];
    let ch_len = tsos_identity::tls13_handshake::encode_client_hello(
        client_random,
        &client_pub,
        sni_host,
        &mut ch_buf,
    )
    .ok_or("TLS13: ClientHello encode failed")?;
    if !send_tcp_packet(nic, gw_mac, dst_ip, src_port, dst_port, seq, ack, 0x18, &ch_buf[..ch_len]) {
        return Err("TLS13: TX failed for ClientHello");
    }
    seq = seq.wrapping_add(ch_len as u32);

    // 4. Receive ServerHello record & derive X25519 ECDHE KeySchedule
    let t1 = timer::ticks();
    let mut sh_buf = [0u8; 1024];
    let mut sh_len = 0usize;
    while timer::ticks().saturating_sub(t1) < 500 && sh_len < sh_buf.len() {
        if let Some(len) = nic.poll_frame(&mut rx_buf) {
            if len >= 54
                && &rx_buf[12..14] == &[0x08, 0x00]
                && rx_buf[23] == 6
                && rx_buf[26..30] == dst_ip
                && u16::from_be_bytes([rx_buf[36], rx_buf[37]]) == src_port
            {
                let ihl = ((rx_buf[14] & 0x0F) as usize) * 4;
                let ip_len = u16::from_be_bytes([rx_buf[16], rx_buf[17]]) as usize;
                let tcp_off = 14 + ihl;
                if tcp_off + 13 < len {
                    let hdr_len = ((rx_buf[tcp_off + 12] >> 4) as usize) * 4;
                    let pay_off = tcp_off + hdr_len;
                    let frame_end = (14 + ip_len).min(len);
                    if pay_off < frame_end {
                        let chunk = &rx_buf[pay_off..frame_end];
                        let copy_n = chunk.len().min(sh_buf.len() - sh_len);
                        sh_buf[sh_len..sh_len + copy_n].copy_from_slice(&chunk[..copy_n]);
                        sh_len += copy_n;
                        ack = ack.wrapping_add(chunk.len() as u32);
                        let _ = send_tcp_packet(nic, gw_mac, dst_ip, src_port, dst_port, seq, ack, 0x10, &[]);
                        if sh_len >= 5 && sh_buf[0] == 0x16 {
                            let rec_len = u16::from_be_bytes([sh_buf[3], sh_buf[4]]) as usize;
                            if sh_len >= 5 + rec_len {
                                let sh = tsos_identity::tls13_handshake::parse_server_hello(
                                    &sh_buf[5..5 + rec_len],
                                )
                                .ok_or("TLS13: invalid ServerHello")?;
                                let shared = tsos_identity::x25519::x25519(
                                    client_eph_secret,
                                    &sh.server_x25519_pub,
                                );
                                let ks = tsos_identity::tls13::KeySchedule::from_ecdhe(&shared);
                                return Ok(Tls13HandshakeState {
                                    gw_mac,
                                    dst_ip,
                                    src_port,
                                    dst_port,
                                    seq,
                                    ack,
                                    key_schedule: ks,
                                    server_cipher_suite: sh.cipher_suite,
                                    server_version: sh.selected_version,
                                });
                            }
                        }
                    }
                }
            }
        }
        unsafe { core::arch::asm!("hlt", options(nomem, nostack)) }
    }
    Err("TLS13: ServerHello timeout")
}

pub fn is_valid_subnet_mask(mask: [u8; 4]) -> bool {
    let m = u32::from_be_bytes(mask);
    if m == 0 {
        return false;
    }
    let inv = !m;
    inv.wrapping_add(1) & inv == 0
}

/// Returns `true` if `a` and `b` share the same IPv4 network prefix under `mask`.
pub fn is_same_ipv4_subnet(a: [u8; 4], b: [u8; 4], mask: [u8; 4]) -> Option<bool> {
    if !is_valid_subnet_mask(mask) {
        return None;
    }
    let ma = u32::from_be_bytes(a) & u32::from_be_bytes(mask);
    let mb = u32::from_be_bytes(b) & u32::from_be_bytes(mask);
    Some(ma == mb)
}

/// Computes the IPv4 directed broadcast address for `(ip, mask)`.
pub fn ipv4_directed_broadcast(ip: [u8; 4], mask: [u8; 4]) -> Option<[u8; 4]> {
    if !is_valid_subnet_mask(mask) {
        return None;
    }
    let bcast = u32::from_be_bytes(ip) | !u32::from_be_bytes(mask);
    Some(bcast.to_be_bytes())
}

/// Self-test for IPv4 contiguous subnet-mask validation, same-LAN check & broadcast math.
pub fn net_cidr_self_test() -> bool {
    let m24 = [255, 255, 255, 0];
    let ok_mask = is_valid_subnet_mask(m24)
        && is_valid_subnet_mask([255, 255, 240, 0])
        && is_valid_subnet_mask([255, 255, 255, 255])
        && !is_valid_subnet_mask([0, 0, 0, 0])
        && !is_valid_subnet_mask([255, 0, 255, 0]); // non-contiguous

    let ok_lan = is_same_ipv4_subnet([192, 168, 1, 10], [192, 168, 1, 200], m24) == Some(true)
        && is_same_ipv4_subnet([192, 168, 1, 10], [192, 168, 2, 10], m24) == Some(false)
        && is_same_ipv4_subnet([10, 0, 0, 1], [10, 0, 0, 2], [255, 0, 255, 0]).is_none();

    let ok_bcast = ipv4_directed_broadcast([192, 168, 1, 42], m24) == Some([192, 168, 1, 255])
        && ipv4_directed_broadcast([10, 0, 0, 1], [255, 0, 255, 0]).is_none();

    ok_mask && ok_lan && ok_bcast
}

/// Returns `true` if `mac` is a usable unicast source MAC (non-zero, I/G bit 0 clear).
pub fn mac_is_valid_src(mac: [u8; 6]) -> bool {
    let all_zero = mac == [0, 0, 0, 0, 0, 0];
    let multicast = (mac[0] & 0x01) != 0; // catches broadcast FF:FF:FF:FF:FF:FF too
    !all_zero && !multicast
}

/// Returns `true` if `ip` is a valid unicast host address (excludes `0.x`, `127.x`, `224+`).
pub fn ipv4_is_usable_host(ip: [u8; 4]) -> bool {
    ip[0] != 0 && ip[0] != 127 && ip[0] < 224
}

/// Self-test for L2 unicast source MAC & L3 usable IPv4 host anti-spoof guards.
pub fn net_addr_guard_self_test() -> bool {
    let ok_mac = mac_is_valid_src([0x52, 0x54, 0x00, 0x12, 0x34, 0x56])
        && !mac_is_valid_src([0, 0, 0, 0, 0, 0])
        && !mac_is_valid_src([0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF])
        && !mac_is_valid_src([0x01, 0x00, 0x5E, 0x00, 0x00, 0x01]);

    let ok_ip = ipv4_is_usable_host([192, 168, 1, 10])
        && ipv4_is_usable_host([10, 0, 2, 15])
        && !ipv4_is_usable_host([0, 0, 0, 0])
        && !ipv4_is_usable_host([127, 0, 0, 1])
        && !ipv4_is_usable_host([224, 0, 0, 1])
        && !ipv4_is_usable_host([255, 255, 255, 255]);

    ok_mac && ok_ip
}

/// Computes the standard RFC 1071 16-bit ones'-complement Internet checksum.
pub fn ipv4_hdr_checksum_1071(bytes: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i + 1 < bytes.len() {
        let word = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as u32;
        sum = sum.wrapping_add(word);
        i += 2;
    }
    if i < bytes.len() {
        sum = sum.wrapping_add((bytes[i] as u32) << 8);
    }
    while (sum >> 16) != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// Validates an IPv4 header slice: version==4, IHL>=5, total_len>=ihl_bytes, RFC 1071 checksum==0.
pub fn validate_ipv4_hdr_v4(pkt: &[u8]) -> Option<usize> {
    if pkt.len() < 20 {
        return None;
    }
    let ver = pkt[0] >> 4;
    let ihl = (pkt[0] & 0x0F) as usize;
    if ver != 4 || ihl < 5 {
        return None;
    }
    let hdr_len = ihl * 4;
    if pkt.len() < hdr_len {
        return None;
    }
    let total_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    if total_len < hdr_len || total_len > pkt.len() {
        return None;
    }
    if ipv4_hdr_checksum_1071(&pkt[..hdr_len]) != 0 {
        return None;
    }
    Some(hdr_len)
}

/// Self-test for RFC 1071 checksum & strict IPv4 header bounds validator.
pub fn net_ipv4_hdr_self_test() -> bool {
    let mut hdr = [0u8; 20];
    hdr[0] = 0x45; // IPv4, IHL=5 (20 bytes)
    hdr[2..4].copy_from_slice(&20u16.to_be_bytes());
    hdr[8] = 64; // TTL
    hdr[9] = 17; // UDP
    hdr[12..16].copy_from_slice(&[10, 0, 2, 15]);
    hdr[16..20].copy_from_slice(&[10, 0, 2, 2]);
    let csum = ipv4_hdr_checksum_1071(&hdr);
    hdr[10..12].copy_from_slice(&csum.to_be_bytes());

    let mut bad_csum = hdr;
    bad_csum[8] = 63;

    let mut bad_ver = hdr;
    bad_ver[0] = 0x65; // IPv6 version nibble

    let mut bad_len = hdr;
    bad_len[2..4].copy_from_slice(&12u16.to_be_bytes());

    validate_ipv4_hdr_v4(&hdr) == Some(20)
        && validate_ipv4_hdr_v4(&bad_csum).is_none()
        && validate_ipv4_hdr_v4(&bad_ver).is_none()
        && validate_ipv4_hdr_v4(&bad_len).is_none()
        && validate_ipv4_hdr_v4(&hdr[..19]).is_none()
}

/// Parsed RFC 826 ARP payload for IPv4-over-Ethernet (28 bytes).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ArpPacketV4 {
    pub oper: u16,
    pub sha: [u8; 6],
    pub spa: [u8; 4],
    pub tha: [u8; 6],
    pub tpa: [u8; 4],
}

/// Parses & validates a 28-byte IPv4-over-Ethernet ARP payload with anti-spoof guards.
pub fn parse_arp_ipv4(buf: &[u8]) -> Option<ArpPacketV4> {
    if buf.len() < 28 {
        return None;
    }
    let htype = u16::from_be_bytes([buf[0], buf[1]]);
    let ptype = u16::from_be_bytes([buf[2], buf[3]]);
    let hlen = buf[4];
    let plen = buf[5];
    let oper = u16::from_be_bytes([buf[6], buf[7]]);
    if htype != 1 || ptype != 0x0800 || hlen != 6 || plen != 4 || (oper != 1 && oper != 2) {
        return None;
    }
    let mut sha = [0u8; 6];
    let mut spa = [0u8; 4];
    let mut tha = [0u8; 6];
    let mut tpa = [0u8; 4];
    sha.copy_from_slice(&buf[8..14]);
    spa.copy_from_slice(&buf[14..18]);
    tha.copy_from_slice(&buf[18..24]);
    tpa.copy_from_slice(&buf[24..28]);
    if !mac_is_valid_src(sha) || !ipv4_is_usable_host(spa) || !ipv4_is_usable_host(tpa) {
        return None;
    }
    Some(ArpPacketV4 { oper, sha, spa, tha, tpa })
}

/// Encodes a 28-byte RFC 826 ARP Reply (`oper = 2`) for an IPv4-over-Ethernet target.
pub fn build_arp_reply_ipv4(src_mac: [u8; 6], src_ip: [u8; 4], dst_mac: [u8; 6], dst_ip: [u8; 4]) -> Option<[u8; 28]> {
    if !mac_is_valid_src(src_mac) || !mac_is_valid_src(dst_mac) {
        return None;
    }
    if !ipv4_is_usable_host(src_ip) || !ipv4_is_usable_host(dst_ip) {
        return None;
    }
    let mut out = [0u8; 28];
    out[0..2].copy_from_slice(&1u16.to_be_bytes());      // HTYPE = Ethernet
    out[2..4].copy_from_slice(&0x0800u16.to_be_bytes()); // PTYPE = IPv4
    out[4] = 6;
    out[5] = 4;
    out[6..8].copy_from_slice(&2u16.to_be_bytes());      // OPER = Reply
    out[8..14].copy_from_slice(&src_mac);
    out[14..18].copy_from_slice(&src_ip);
    out[18..24].copy_from_slice(&dst_mac);
    out[24..28].copy_from_slice(&dst_ip);
    Some(out)
}

/// Self-test for RFC 826 ARP IPv4 codec & anti-spoof validation.
pub fn net_arp_v4_self_test() -> bool {
    let my_mac = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
    let my_ip = [10, 0, 2, 15];
    let gw_mac = [0x52, 0x55, 0x0A, 0x00, 0x02, 0x02];
    let gw_ip = [10, 0, 2, 2];

    let pkt = match build_arp_reply_ipv4(my_mac, my_ip, gw_mac, gw_ip) {
        Some(p) => p,
        None => return false,
    };
    let parsed = match parse_arp_ipv4(&pkt) {
        Some(a) => a,
        None => return false,
    };
    let mut bad_mac = pkt;
    bad_mac[8] = 0xFF; // multicast/broadcast sender MAC must be rejected
    let mut bad_ip = pkt;
    bad_ip[14] = 127; // loopback SPA must be rejected

    parsed.oper == 2
        && parsed.sha == my_mac
        && parsed.spa == my_ip
        && parsed.tha == gw_mac
        && parsed.tpa == gw_ip
        && parse_arp_ipv4(&bad_mac).is_none()
        && parse_arp_ipv4(&bad_ip).is_none()
        && parse_arp_ipv4(&pkt[..27]).is_none()
}

/// Parsed RFC 792 ICMPv4 Echo header (`type` = 8 request / 0 reply, `code` = 0).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct IcmpEchoV4 {
    pub icmp_type: u8,
    pub id: u16,
    pub seq: u16,
    pub payload_len: usize,
}

/// Parses & checksum-verifies an ICMPv4 Echo Request (`8`) or Reply (`0`) packet.
pub fn parse_icmp_echo_v4(buf: &[u8]) -> Option<IcmpEchoV4> {
    if buf.len() < 8 {
        return None;
    }
    let icmp_type = buf[0];
    let code = buf[1];
    if (icmp_type != 8 && icmp_type != 0) || code != 0 {
        return None;
    }
    if ipv4_hdr_checksum_1071(buf) != 0 {
        return None;
    }
    let id = u16::from_be_bytes([buf[4], buf[5]]);
    let seq = u16::from_be_bytes([buf[6], buf[7]]);
    Some(IcmpEchoV4 { icmp_type, id, seq, payload_len: buf.len() - 8 })
}

/// Builds a checksummed RFC 792 ICMPv4 Echo Reply (`type = 0, code = 0`) into `out`.
pub fn build_icmp_echo_reply_v4(id: u16, seq: u16, payload: &[u8], out: &mut [u8]) -> Option<usize> {
    let total = 8usize.checked_add(payload.len())?;
    if out.len() < total {
        return None;
    }
    out[0] = 0; // Echo Reply
    out[1] = 0; // Code 0
    out[2] = 0;
    out[3] = 0;
    out[4..6].copy_from_slice(&id.to_be_bytes());
    out[6..8].copy_from_slice(&seq.to_be_bytes());
    out[8..total].copy_from_slice(payload);
    let csum = ipv4_hdr_checksum_1071(&out[..total]);
    out[2..4].copy_from_slice(&csum.to_be_bytes());
    Some(total)
}

/// Self-test for RFC 792 ICMPv4 Echo codec & RFC 1071 checksum verification.
pub fn net_icmp_v4_self_test() -> bool {
    let payload = b"TSOS";
    let mut reply = [0u8; 16];
    let n = match build_icmp_echo_reply_v4(0x1234, 7, payload, &mut reply) {
        Some(len) => len,
        None => return false,
    };
    let parsed = match parse_icmp_echo_v4(&reply[..n]) {
        Some(p) => p,
        None => return false,
    };
    let mut corrupted = reply;
    corrupted[8] ^= 0xFF;

    n == 12
        && parsed.icmp_type == 0
        && parsed.id == 0x1234
        && parsed.seq == 7
        && parsed.payload_len == 4
        && parse_icmp_echo_v4(&corrupted[..n]).is_none()
        && parse_icmp_echo_v4(&reply[..7]).is_none()
}

/// Parsed RFC 768 UDP datagram header (8 bytes).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct UdpHeader {
    pub src_port: u16,
    pub dst_port: u16,
    pub length: u16,
    pub checksum: u16,
}

/// Parses & bounds-checks an 8-byte UDP header against the enclosing slice length.
pub fn parse_udp_hdr(buf: &[u8]) -> Option<UdpHeader> {
    if buf.len() < 8 {
        return None;
    }
    let src_port = u16::from_be_bytes([buf[0], buf[1]]);
    let dst_port = u16::from_be_bytes([buf[2], buf[3]]);
    let length = u16::from_be_bytes([buf[4], buf[5]]);
    let checksum = u16::from_be_bytes([buf[6], buf[7]]);
    if dst_port == 0 || (length as usize) < 8 || (length as usize) > buf.len() {
        return None;
    }
    Some(UdpHeader { src_port, dst_port, length, checksum })
}

/// Encodes an 8-byte RFC 768 UDP header + payload slice into `out`.
pub fn encode_udp_hdr(src_port: u16, dst_port: u16, payload: &[u8], out: &mut [u8]) -> Option<usize> {
    let total = 8usize.checked_add(payload.len())?;
    if dst_port == 0 || total > u16::MAX as usize || out.len() < total {
        return None;
    }
    out[0..2].copy_from_slice(&src_port.to_be_bytes());
    out[2..4].copy_from_slice(&dst_port.to_be_bytes());
    out[4..6].copy_from_slice(&(total as u16).to_be_bytes());
    out[6..8].copy_from_slice(&0u16.to_be_bytes()); // optional IPv4 UDP checksum
    out[8..total].copy_from_slice(payload);
    Some(total)
}

/// Self-test for RFC 768 UDP header codec & bounds guards.
pub fn net_udp_hdr_self_test() -> bool {
    let mut pkt = [0u8; 16];
    let n = match encode_udp_hdr(5353, 53, b"DNSQ", &mut pkt) {
        Some(len) => len,
        None => return false,
    };
    let parsed = match parse_udp_hdr(&pkt[..n]) {
        Some(u) => u,
        None => return false,
    };
    let mut bad_dst = pkt;
    bad_dst[2..4].copy_from_slice(&0u16.to_be_bytes());
    let mut bad_len = pkt;
    bad_len[4..6].copy_from_slice(&6u16.to_be_bytes());

    n == 12
        && parsed.src_port == 5353
        && parsed.dst_port == 53
        && parsed.length == 12
        && parse_udp_hdr(&bad_dst[..n]).is_none()
        && parse_udp_hdr(&bad_len[..n]).is_none()
        && parse_udp_hdr(&pkt[..7]).is_none()
}

/// Parsed 14-byte Ethernet II frame header (`dst`, `src`, `ethertype`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct EthFrameHdr {
    pub dst: [u8; 6],
    pub src: [u8; 6],
    pub ethertype: u16,
}

/// Parses & validates a 14-byte Ethernet II frame header (rejects EtherType < 0x0600 & spoofed src MAC).
pub fn parse_eth_frame_v2(frame: &[u8]) -> Option<(EthFrameHdr, usize)> {
    if frame.len() < 14 {
        return None;
    }
    let mut dst = [0u8; 6];
    let mut src = [0u8; 6];
    dst.copy_from_slice(&frame[0..6]);
    src.copy_from_slice(&frame[6..12]);
    let ethertype = u16::from_be_bytes([frame[12], frame[13]]);
    if !mac_is_valid_src(src) || ethertype < 0x0600 {
        return None;
    }
    Some((EthFrameHdr { dst, src, ethertype }, 14))
}

/// Encodes a 14-byte Ethernet II header + payload into `out` (returns total bytes written).
pub fn encode_eth_frame_v2(dst: [u8; 6], src: [u8; 6], ethertype: u16, payload: &[u8], out: &mut [u8]) -> Option<usize> {
    if !mac_is_valid_src(src) || ethertype < 0x0600 {
        return None;
    }
    let total = 14usize.checked_add(payload.len())?;
    if out.len() < total {
        return None;
    }
    out[0..6].copy_from_slice(&dst);
    out[6..12].copy_from_slice(&src);
    out[12..14].copy_from_slice(&ethertype.to_be_bytes());
    out[14..total].copy_from_slice(payload);
    Some(total)
}

/// Self-test for Ethernet II 14B frame codec & anti-spoof/EtherType validation.
pub fn net_eth_v2_self_test() -> bool {
    let dst = [0xFF; 6];
    let src = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
    let mut buf = [0u8; 32];
    let n = match encode_eth_frame_v2(dst, src, 0x0806, b"ARP!", &mut buf) {
        Some(len) => len,
        None => return false,
    };
    let (hdr, off) = match parse_eth_frame_v2(&buf[..n]) {
        Some(v) => v,
        None => return false,
    };
    let mut bad_src = buf;
    bad_src[6] = 0x01; // multicast source MAC must be rejected
    let mut bad_type = buf;
    bad_type[12..14].copy_from_slice(&0x05DCu16.to_be_bytes()); // IEEE 802.3 len, not Ethernet II

    n == 18
        && off == 14
        && hdr.dst == dst
        && hdr.src == src
        && hdr.ethertype == 0x0806
        && parse_eth_frame_v2(&bad_src[..n]).is_none()
        && parse_eth_frame_v2(&bad_type[..n]).is_none()
        && parse_eth_frame_v2(&buf[..13]).is_none()
}

/// Classification returned by the unified zero-allocation L2->L3->L4 RX demux pipeline.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RxNetAction {
    Drop,
    Arp(ArpPacketV4),
    IcmpEcho(IcmpEchoV4),
    Udp(UdpHeader),
}

/// Validates and demuxes a raw Ethernet II frame through L2 -> L3 -> L4 guards.
pub fn demux_eth_rx_v4(frame: &[u8]) -> RxNetAction {
    let (eth, l3_off) = match parse_eth_frame_v2(frame) {
        Some(v) => v,
        None => return RxNetAction::Drop,
    };
    let l3 = &frame[l3_off..];
    match eth.ethertype {
        0x0806 => match parse_arp_ipv4(l3) {
            Some(a) => RxNetAction::Arp(a),
            None => RxNetAction::Drop,
        },
        0x0800 => {
            let ihl_bytes = match validate_ipv4_hdr_v4(l3) {
                Some(n) => n,
                None => return RxNetAction::Drop,
            };
            let total_len = u16::from_be_bytes([l3[2], l3[3]]) as usize;
            let proto = l3[9];
            let l4 = &l3[ihl_bytes..total_len];
            match proto {
                1 => match parse_icmp_echo_v4(l4) {
                    Some(icmp) => RxNetAction::IcmpEcho(icmp),
                    None => RxNetAction::Drop,
                },
                17 => match parse_udp_hdr(l4) {
                    Some(udp) => RxNetAction::Udp(udp),
                    None => RxNetAction::Drop,
                },
                _ => RxNetAction::Drop,
            }
        }
        _ => RxNetAction::Drop,
    }
}

/// End-to-end self-test for the integrated L2->L3->L4 RX demux pipeline.
pub fn net_rx_demux_self_test() -> bool {
    let my_mac = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
    let gw_mac = [0x52, 0x55, 0x0A, 0x00, 0x02, 0x02];
    let my_ip = [10, 0, 2, 15];
    let gw_ip = [10, 0, 2, 2];

    // 1. ARP frame end-to-end
    let arp_body = match build_arp_reply_ipv4(gw_mac, gw_ip, my_mac, my_ip) {
        Some(a) => a,
        None => return false,
    };
    let mut arp_frame = [0u8; 64];
    let arp_n = match encode_eth_frame_v2(my_mac, gw_mac, 0x0806, &arp_body, &mut arp_frame) {
        Some(n) => n,
        None => return false,
    };
    let ok_arp = matches!(demux_eth_rx_v4(&arp_frame[..arp_n]), RxNetAction::Arp(a) if a.oper == 2 && a.spa == gw_ip);

    // 2. IPv4 -> ICMPv4 Echo Reply frame end-to-end
    let mut icmp_body = [0u8; 16];
    let icmp_n = match build_icmp_echo_reply_v4(0x42, 3, b"OK", &mut icmp_body) {
        Some(n) => n,
        None => return false,
    };
    let mut ipv4_pkt = [0u8; 40];
    let ipv4_total = (20 + icmp_n) as u16;
    ipv4_pkt[0] = 0x45;
    ipv4_pkt[2..4].copy_from_slice(&ipv4_total.to_be_bytes());
    ipv4_pkt[8] = 64;
    ipv4_pkt[9] = 1; // ICMP
    ipv4_pkt[12..16].copy_from_slice(&gw_ip);
    ipv4_pkt[16..20].copy_from_slice(&my_ip);
    let ip_csum = ipv4_hdr_checksum_1071(&ipv4_pkt[..20]);
    ipv4_pkt[10..12].copy_from_slice(&ip_csum.to_be_bytes());
    ipv4_pkt[20..20 + icmp_n].copy_from_slice(&icmp_body[..icmp_n]);

    let mut icmp_frame = [0u8; 64];
    let f_n = match encode_eth_frame_v2(my_mac, gw_mac, 0x0800, &ipv4_pkt[..ipv4_total as usize], &mut icmp_frame) {
        Some(n) => n,
        None => return false,
    };
    let ok_icmp = matches!(demux_eth_rx_v4(&icmp_frame[..f_n]), RxNetAction::IcmpEcho(i) if i.id == 0x42 && i.seq == 3);

    // 3. Corrupted payload must drop cleanly
    icmp_frame[f_n - 1] ^= 0xAA;
    let ok_drop = matches!(demux_eth_rx_v4(&icmp_frame[..f_n]), RxNetAction::Drop);

    ok_arp && ok_icmp && ok_drop
}

/// Combined zero-alloc RX flood throttle and ICMP sequence anti-replay guard.
#[derive(Clone, Copy)]
pub struct RxNetGuard {
    pub rate: tsos_identity::TokenBucket,
    pub icmp_replay: tsos_identity::ReplayWindow64,
}

impl RxNetGuard {
    pub const fn new(burst_cap: u64, refill_per_tick: u64, start_tick: u64) -> Self {
        Self {
            rate: tsos_identity::TokenBucket::new(burst_cap, refill_per_tick, start_tick),
            icmp_replay: tsos_identity::ReplayWindow64::new(),
        }
    }

    /// Returns `true` if packet passes rate limiting and (when `seq` is `Some`) anti-replay check.
    pub fn allow_rx(&mut self, seq: Option<u64>, now_tick: u64) -> bool {
        if !self.rate.try_take(1, now_tick) {
            return false;
        }
        match seq {
            Some(s) => self.icmp_replay.check_and_accept(s),
            None => true,
        }
    }
}

/// Self-test proving `net.rs` integrates `tsos_identity::{TokenBucket,ReplayWindow64}`.
pub fn net_guard_wired_self_test() -> bool {
    let mut g = RxNetGuard::new(3, 1, 10);
    let ok_seq = g.allow_rx(Some(5), 10) && !g.allow_rx(Some(5), 10) && g.allow_rx(Some(6), 10);
    let ok_rate = !g.allow_rx(Some(7), 10);
    let ok_refill = g.allow_rx(Some(7), 11);
    ok_seq && ok_rate && ok_refill
}

/// Live guarded RX demux pipeline combining `demux_eth_rx_v4` with `RxNetGuard` throttling & ICMP anti-replay.
pub fn demux_eth_rx_guarded(frame: &[u8], guard: &mut RxNetGuard, now_tick: u64) -> RxNetAction {
    let action = demux_eth_rx_v4(frame);
    let seq = match action {
        RxNetAction::Drop => return RxNetAction::Drop,
        RxNetAction::IcmpEcho(icmp) => Some(icmp.seq as u64),
        RxNetAction::Arp(_) | RxNetAction::Udp(_) => None,
    };
    if guard.allow_rx(seq, now_tick) {
        action
    } else {
        RxNetAction::Drop
    }
}

/// Live integration self-test proving `RxNetGuard` drops replayed ICMP frames & flood bursts.
pub fn net_rx_guarded_self_test() -> bool {
    let my_mac = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
    let gw_mac = [0x52, 0x55, 0x0A, 0x00, 0x02, 0x02];
    let my_ip = [10, 0, 2, 15];
    let gw_ip = [10, 0, 2, 2];

    let mut icmp_body = [0u8; 16];
    let Some(icmp_n) = build_icmp_echo_reply_v4(0x77, 12, b"HI", &mut icmp_body) else { return false; };
    let mut ipv4_pkt = [0u8; 40];
    let total = (20 + icmp_n) as u16;
    ipv4_pkt[0] = 0x45;
    ipv4_pkt[2..4].copy_from_slice(&total.to_be_bytes());
    ipv4_pkt[8] = 64;
    ipv4_pkt[9] = 1;
    ipv4_pkt[12..16].copy_from_slice(&gw_ip);
    ipv4_pkt[16..20].copy_from_slice(&my_ip);
    let ip_csum = ipv4_hdr_checksum_1071(&ipv4_pkt[..20]);
    ipv4_pkt[10..12].copy_from_slice(&ip_csum.to_be_bytes());
    ipv4_pkt[20..20 + icmp_n].copy_from_slice(&icmp_body[..icmp_n]);

    let mut frame = [0u8; 64];
    let Some(fn_len) = encode_eth_frame_v2(my_mac, gw_mac, 0x0800, &ipv4_pkt[..total as usize], &mut frame) else { return false; };

    let mut guard = RxNetGuard::new(2, 1, 100);
    // Token 1: seq 12 passes
    let ok_first = matches!(demux_eth_rx_guarded(&frame[..fn_len], &mut guard, 100), RxNetAction::IcmpEcho(i) if i.seq == 12);
    // Token 2: seq 13 passes
    let Some(icmp2_n) = build_icmp_echo_reply_v4(0x77, 13, b"HI", &mut icmp_body) else { return false; };
    ipv4_pkt[20..20 + icmp2_n].copy_from_slice(&icmp_body[..icmp2_n]);
    let mut frame2 = [0u8; 64];
    let Some(f2_len) = encode_eth_frame_v2(my_mac, gw_mac, 0x0800, &ipv4_pkt[..total as usize], &mut frame2) else { return false; };
    let ok_second = matches!(demux_eth_rx_guarded(&frame2[..f2_len], &mut guard, 100), RxNetAction::IcmpEcho(i) if i.seq == 13);
    // Burst exhausted: seq 14 drops at tick 100
    let Some(icmp3_n) = build_icmp_echo_reply_v4(0x77, 14, b"HI", &mut icmp_body) else { return false; };
    ipv4_pkt[20..20 + icmp3_n].copy_from_slice(&icmp_body[..icmp3_n]);
    let mut frame3 = [0u8; 64];
    let Some(f3_len) = encode_eth_frame_v2(my_mac, gw_mac, 0x0800, &ipv4_pkt[..total as usize], &mut frame3) else { return false; };
    let ok_flood_drop = matches!(demux_eth_rx_guarded(&frame3[..f3_len], &mut guard, 100), RxNetAction::Drop);
    // Tick 101 refills 1 token, but replayed seq 12 must STILL drop via ReplayWindow64
    let ok_replay_drop = matches!(demux_eth_rx_guarded(&frame[..fn_len], &mut guard, 101), RxNetAction::Drop);
    // Tick 102 refills 1 token, fresh seq 14 passes
    let ok_refill_pass = matches!(demux_eth_rx_guarded(&frame3[..f3_len], &mut guard, 102), RxNetAction::IcmpEcho(i) if i.seq == 14);

    ok_first && ok_second && ok_flood_drop && ok_replay_drop && ok_refill_pass
}


#[derive(Clone, Copy, PartialEq, Eq)]
struct ArpEntry {
    valid: bool,
    ip: [u8; 4],
    mac: [u8; 6],
    expires_tick: u64,
}

impl ArpEntry {
    const fn empty() -> Self {
        Self { valid: false, ip: [0; 4], mac: [0; 6], expires_tick: 0 }
    }
}

/// Fixed-capacity IPv4-to-MAC ARP cache enforcing host/MAC sanity guards and TTL expiry.
pub struct ArpCache<const N: usize> {
    entries: [ArpEntry; N],
    ttl_ticks: u64,
}

impl<const N: usize> ArpCache<N> {
    pub const fn new(ttl_ticks: u64) -> Self {
        Self {
            entries: [ArpEntry::empty(); N],
            ttl_ticks: if ttl_ticks == 0 { 1 } else { ttl_ticks },
        }
    }

    pub fn insert(&mut self, ip: [u8; 4], mac: [u8; 6], now_tick: u64) -> bool {
        if !ipv4_is_usable_host(ip) || !mac_is_valid_src(mac) {
            return false;
        }
        let exp = now_tick.saturating_add(self.ttl_ticks);
        for e in self.entries.iter_mut() {
            if e.valid && e.ip == ip {
                e.mac = mac;
                e.expires_tick = exp;
                return true;
            }
        }
        for e in self.entries.iter_mut() {
            if !e.valid || now_tick >= e.expires_tick {
                *e = ArpEntry { valid: true, ip, mac, expires_tick: exp };
                return true;
            }
        }
        false
    }

    pub fn lookup(&self, ip: [u8; 4], now_tick: u64) -> Option<[u8; 6]> {
        for e in self.entries.iter() {
            if e.valid && e.ip == ip && now_tick < e.expires_tick {
                return Some(e.mac);
            }
        }
        None
    }
}

/// Live self-test verifying anti-spoof validation, refresh, and TTL expiry in `ArpCache`.
pub fn net_arp_cache_self_test() -> bool {
    let mut cache: ArpCache<2> = ArpCache::new(50);
    let mac1 = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
    let mac2 = [0x52, 0x54, 0x00, 0xAA, 0xBB, 0xCC];
    let ip1 = [10, 0, 2, 2];

    let deny_bcast_mac = !cache.insert(ip1, [0xFF; 6], 10);
    let deny_zero_ip = !cache.insert([0, 0, 0, 0], mac1, 10);
    let ok_ins = cache.insert(ip1, mac1, 10);
    let ok_hit = cache.lookup(ip1, 30) == Some(mac1);
    let ok_refresh = cache.insert(ip1, mac2, 40) && cache.lookup(ip1, 65) == Some(mac2);
    let ok_expired = cache.lookup(ip1, 90).is_none();

    deny_bcast_mac && deny_zero_ip && ok_ins && ok_hit && ok_refresh && ok_expired
}


/// Validates IPv4 version (`4`), IHL bounds (`20..=hdr.len()`), and RFC 1071 header checksum.
pub fn ipv4_header_checksum_valid(hdr: &[u8]) -> bool {
    if hdr.len() < 20 {
        return false;
    }
    let version = hdr[0] >> 4;
    let ihl = ((hdr[0] & 0x0F) as usize) * 4;
    if version != 4 || ihl < 20 || hdr.len() < ihl {
        return false;
    }
    internet_checksum(&hdr[..ihl]) == 0
}

/// Returns `true` when `ip_a` and `ip_b` share the same network prefix under `mask`.
pub fn same_ipv4_subnet(ip_a: [u8; 4], ip_b: [u8; 4], mask: [u8; 4]) -> bool {
    let mut i = 0;
    while i < 4 {
        if (ip_a[i] & mask[i]) != (ip_b[i] & mask[i]) {
            return false;
        }
        i += 1;
    }
    true
}

pub fn net_ipv4_route_check_self_test() -> bool {
    let mut hdr = [0u8; 20];
    hdr[0] = 0x45;
    hdr[2..4].copy_from_slice(&40u16.to_be_bytes());
    hdr[8] = 64;
    hdr[9] = 1;
    hdr[12..16].copy_from_slice(&GUEST_IP);
    hdr[16..20].copy_from_slice(&DEFAULT_GW_IP);
    let csum = internet_checksum(&hdr);
    hdr[10..12].copy_from_slice(&csum.to_be_bytes());

    let ok_valid = ipv4_header_checksum_valid(&hdr);
    let ok_short = !ipv4_header_checksum_valid(&hdr[..19]);
    let mut bad = hdr;
    bad[9] ^= 0x01;
    let ok_corrupt = !ipv4_header_checksum_valid(&bad);
    let ok_sub = same_ipv4_subnet([10, 0, 2, 15], [10, 0, 2, 2], [255, 255, 255, 0])
        && !same_ipv4_subnet([10, 0, 2, 15], [10, 0, 3, 2], [255, 255, 255, 0]);
    ok_valid && ok_short && ok_corrupt && ok_sub
}


/// Returns `true` for RFC 1918 private subnets (`10/8`, `172.16/12`, `192.168/16`)
/// and loopback (`127/8`).
pub fn net_is_private_or_loopback_ipv4(ip: [u8; 4]) -> bool {
    ip[0] == 10
        || ip[0] == 127
        || (ip[0] == 172 && (16..=31).contains(&ip[1]))
        || (ip[0] == 192 && ip[1] == 168)
}

pub fn net_ipv4_class_self_test() -> bool {
    net_is_private_or_loopback_ipv4([10, 0, 2, 15])
        && net_is_private_or_loopback_ipv4([127, 0, 0, 1])
        && net_is_private_or_loopback_ipv4([172, 16, 5, 1])
        && net_is_private_or_loopback_ipv4([192, 168, 1, 10])
        && !net_is_private_or_loopback_ipv4([172, 32, 0, 1])
        && !net_is_private_or_loopback_ipv4([93, 184, 216, 34])
}


/// Returns `true` when `ip` lies in the RFC 5771 IPv4 multicast block (`227.0.0.0/4`).
pub fn net_is_multicast_ipv4(ip: [u8; 4]) -> bool {
    (ip[0] & 0xF0) == 0xE0
}

pub fn net_mcast_ipv4_self_test() -> bool {
    net_is_multicast_ipv4([224, 0, 0, 1])
        && net_is_multicast_ipv4([239, 255, 255, 250])
        && !net_is_multicast_ipv4([223, 255, 255, 255])
        && !net_is_multicast_ipv4([240, 0, 0, 1])
}


/// Returns `true` when `ip` lies in the RFC 1122 IPv4 loopback block (`127.0.0.0/8`).
pub fn net_is_loopback_ipv4(ip: [u8; 4]) -> bool {
    ip[0] == 127
}

pub fn net_loopback_ipv4_self_test() -> bool {
    net_is_loopback_ipv4([127, 0, 0, 1])
        && net_is_loopback_ipv4([127, 255, 255, 254])
        && !net_is_loopback_ipv4([128, 0, 0, 1])
        && !net_is_loopback_ipv4([10, 0, 0, 1])
}


/// Returns `true` for RFC 1918 private IPv4 addresses (`10/8`, `172.16/12`, `192.168/16`).
pub fn net_is_private_rfc1918_ipv4(ip: [u8; 4]) -> bool {
    ip[0] == 10
        || (ip[0] == 172 && (16..=31).contains(&ip[1]))
        || (ip[0] == 192 && ip[1] == 168)
}

pub fn net_rfc1918_self_test() -> bool {
    net_is_private_rfc1918_ipv4([10, 0, 0, 1])
        && net_is_private_rfc1918_ipv4([172, 16, 0, 1])
        && net_is_private_rfc1918_ipv4([192, 168, 1, 1])
        && !net_is_private_rfc1918_ipv4([172, 32, 0, 1])
        && !net_is_private_rfc1918_ipv4([8, 8, 8, 8])
}

/// Self-test verifying `NetDevice` generic trait dispatch via an in-memory loopback mock.
pub fn net_device_trait_self_test() -> bool {
    struct LoopbackNic {
        mac: [u8; 6],
        buf: [u8; 64],
        len: usize,
    }
    impl NetDevice for LoopbackNic {
        fn mac_addr(&self) -> [u8; 6] { self.mac }
        fn send_frame(&mut self, eth_frame: &[u8]) -> bool {
            if eth_frame.len() > self.buf.len() { return false; }
            self.buf[..eth_frame.len()].copy_from_slice(eth_frame);
            self.len = eth_frame.len();
            true
        }
        fn poll_frame(&mut self, out: &mut [u8]) -> Option<usize> {
            if self.len == 0 || self.len > out.len() { return None; }
            let n = self.len;
            out[..n].copy_from_slice(&self.buf[..n]);
            self.len = 0;
            Some(n)
        }
    }
    fn roundtrip(nic: &mut impl NetDevice, frame: &[u8], out: &mut [u8]) -> Option<usize> {
        if !nic.send_frame(frame) { return None; }
        nic.poll_frame(out)
    }
    let mut mock = LoopbackNic { mac: [0x52, 0x54, 0x00, 0x12, 0x34, 0x56], buf: [0; 64], len: 0 };
    let mut rx = [0u8; 64];
    let tx = [0xAA, 0xBB, 0xCC, 0xDD];
    mock.mac_addr()[0] == 0x52
        && roundtrip(&mut mock, &tx, &mut rx) == Some(4)
        && rx[..4] == tx
        && mock.poll_frame(&mut rx).is_none()
}

/// Classified PCI Ethernet controller family for honest multi-NIC lab readiness reporting.
/// Traksha OS (TSOS) — Developed by Tattvashila Labs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NicKind {
    E1000,
    E1000e,
    RealtekR8169,
    VirtioNet,
    Unknown,
}

/// Honest driver readiness state for a detected PCI Ethernet NIC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NicDriverStatus {
    Active,
    DetectedUnsupported,
}

impl NicDriverStatus {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            NicDriverStatus::Active => "ACTIVE",
            NicDriverStatus::DetectedUnsupported => "DETECTED_UNSUPPORTED",
        }
    }
}

impl NicKind {
    #[inline]
    pub const fn name(self) -> &'static str {
        match self {
            NicKind::E1000 => "Intel e1000",
            NicKind::E1000e => "Intel e1000e",
            NicKind::RealtekR8169 => "Realtek RTL8111/8168 (r8169)",
            NicKind::VirtioNet => "VirtIO-Net",
            NicKind::Unknown => "Unknown Ethernet NIC",
        }
    }

    #[inline]
    pub const fn driver_status(self) -> NicDriverStatus {
        match self {
            NicKind::E1000 | NicKind::VirtioNet => NicDriverStatus::Active,
            NicKind::E1000e | NicKind::RealtekR8169 | NicKind::Unknown => {
                NicDriverStatus::DetectedUnsupported
            }
        }
    }

    #[inline]
    pub const fn is_active_supported(self) -> bool {
        match self.driver_status() {
            NicDriverStatus::Active => true,
            NicDriverStatus::DetectedUnsupported => false,
        }
    }
}

/// Classifies a PCI Ethernet controller `(vendor, device)` ID into its TSOS driver family.
/// Zero GPL, `#![no_std]`, aligned with `tools/hw_survey.sh` real-lab NIC inventory.
pub const fn classify_nic(vendor: u16, device: u16) -> NicKind {
    match (vendor, device) {
        (0x1AF4, 0x1000 | 0x1041) => NicKind::VirtioNet,
        (
            0x8086,
            0x100E
            | 0x100F
            | 0x1010
            | 0x1011
            | 0x1013
            | 0x1015
            | 0x1016
            | 0x1017
            | 0x1018
            | 0x1019
            | 0x101A
            | 0x101D
            | 0x101E
            | 0x1026
            | 0x1027
            | 0x1028
            | 0x1075
            | 0x1076
            | 0x1077
            | 0x1079
            | 0x107A
            | 0x107B
            | 0x107C
            | 0x107D
            | 0x108A
            | 0x1098
            | 0x1099
            | 0x10B5
            | 0x10D3,
        ) => NicKind::E1000,
        (
            0x8086,
            0x0D4C
            | 0x0D4D
            | 0x0D4E
            | 0x0D4F
            | 0x153A
            | 0x153B
            | 0x1559
            | 0x155A
            | 0x156F
            | 0x1570
            | 0x15A0
            | 0x15A1
            | 0x15A2
            | 0x15A3
            | 0x15B7
            | 0x15B8
            | 0x15BB
            | 0x15BC
            | 0x15BD
            | 0x15BE
            | 0x15D7
            | 0x15D8
            | 0x15F4
            | 0x15F9
            | 0x15FA
            | 0x15FB
            | 0x15FC
            | 0x1A1C
            | 0x1A1D
            | 0x1A1E
            | 0x1A1F,
        ) => NicKind::E1000e,
        (0x10EC, 0x8125 | 0x8136 | 0x8161 | 0x8162 | 0x8168 | 0x8169) => NicKind::RealtekR8169,
        _ => NicKind::Unknown,
    }
}

/// Returns a concise human-readable model label for known lab Ethernet PCI IDs.
pub const fn nic_model_name(vendor: u16, device: u16) -> &'static str {
    match (vendor, device) {
        (0x1AF4, 0x1000) => "VirtIO-Net (legacy)",
        (0x1AF4, 0x1041) => "VirtIO-Net (modern)",
        (0x8086, 0x100E) => "Intel 82540EM (e1000)",
        (0x8086, 0x100F) => "Intel 82545EM (e1000)",
        (0x8086, 0x10D3) => "Intel 82574L (e1000)",
        (0x8086, 0x15B7 | 0x15D7 | 0x0D4E) => "Intel I219-LM",
        (0x8086, 0x15B8 | 0x15BC | 0x15D8 | 0x0D4F) => "Intel I219-V",
        (0x8086, 0x153A | 0x155A | 0x156F) => "Intel I217/I218/I219-LM",
        (0x8086, 0x153B | 0x1559 | 0x1570) => "Intel I217/I218/I219-V",
        (0x10EC, 0x8168) => "Realtek RTL8168",
        (0x10EC, 0x8161) => "Realtek RTL8161",
        (0x10EC, 0x8136) => "Realtek RTL8136/8101E",
        (0x10EC, 0x8169) => "Realtek RTL8169",
        (0x10EC, 0x8125) => "Realtek RTL8125",
        (0x10EC, 0x8162) => "Realtek RTL8162",
        _ => classify_nic(vendor, device).name(),
    }
}

/// Static driver metadata scaffold for future `#![no_std]` NIC drivers (r8169, e1000e).
/// Unsupported drivers expose honest PCI identification only — never fake packet TX/RX.
pub trait NicDriverInfo {
    const KIND: NicKind;
    const NAME: &'static str;
    const STATUS: NicDriverStatus;

    fn matches_pci(vendor: u16, device: u16) -> bool;
}

/// Detection-only scaffold for Realtek RTL8111/8168/8169/8136/8161/8125 (no live TX/RX claim).
pub struct R8169DriverScaffold;

impl NicDriverInfo for R8169DriverScaffold {
    const KIND: NicKind = NicKind::RealtekR8169;
    const NAME: &'static str = "Realtek RTL8111/8168 (r8169)";
    const STATUS: NicDriverStatus = NicDriverStatus::DetectedUnsupported;

    #[inline]
    fn matches_pci(vendor: u16, device: u16) -> bool {
        matches!(classify_nic(vendor, device), NicKind::RealtekR8169)
    }
}

/// Detection-only scaffold for Intel I217/I218/I219 PCIe e1000e (no live TX/RX claim).
pub struct E1000eDriverScaffold;

impl NicDriverInfo for E1000eDriverScaffold {
    const KIND: NicKind = NicKind::E1000e;
    const NAME: &'static str = "Intel e1000e (I217/I218/I219)";
    const STATUS: NicDriverStatus = NicDriverStatus::DetectedUnsupported;

    #[inline]
    fn matches_pci(vendor: u16, device: u16) -> bool {
        matches!(classify_nic(vendor, device), NicKind::E1000e)
    }
}

/// Self-test verifying `classify_nic()`, driver readiness status, model names, and trait scaffolds.
pub fn nic_classify_self_test() -> bool {
    let ok_e1000 = classify_nic(0x8086, 0x100E) == NicKind::E1000
        && classify_nic(0x8086, 0x100E).driver_status() == NicDriverStatus::Active
        && classify_nic(0x8086, 0x100E).is_active_supported()
        && NicDriverStatus::Active.as_str() == "ACTIVE";

    let ok_virtio = classify_nic(0x1AF4, 0x1000) == NicKind::VirtioNet
        && classify_nic(0x1AF4, 0x1041) == NicKind::VirtioNet
        && classify_nic(0x1AF4, 0x1000).is_active_supported();

    let ok_r8169 = classify_nic(0x10EC, 0x8168) == NicKind::RealtekR8169
        && classify_nic(0x10EC, 0x8161) == NicKind::RealtekR8169
        && classify_nic(0x10EC, 0x8136) == NicKind::RealtekR8169
        && classify_nic(0x10EC, 0x8168).driver_status() == NicDriverStatus::DetectedUnsupported
        && !classify_nic(0x10EC, 0x8168).is_active_supported()
        && nic_model_name(0x10EC, 0x8168) == "Realtek RTL8168"
        && R8169DriverScaffold::KIND == NicKind::RealtekR8169
        && R8169DriverScaffold::STATUS == NicDriverStatus::DetectedUnsupported
        && !R8169DriverScaffold::NAME.is_empty()
        && R8169DriverScaffold::matches_pci(0x10EC, 0x8168)
        && !R8169DriverScaffold::matches_pci(0x8086, 0x100E);

    let ok_e1000e = classify_nic(0x8086, 0x15BC) == NicKind::E1000e
        && classify_nic(0x8086, 0x15B7) == NicKind::E1000e
        && classify_nic(0x8086, 0x15B8) == NicKind::E1000e
        && classify_nic(0x8086, 0x15D7) == NicKind::E1000e
        && classify_nic(0x8086, 0x15D8) == NicKind::E1000e
        && classify_nic(0x8086, 0x0D4E) == NicKind::E1000e
        && classify_nic(0x8086, 0x0D4F) == NicKind::E1000e
        && classify_nic(0x8086, 0x15BC).driver_status() == NicDriverStatus::DetectedUnsupported
        && !classify_nic(0x8086, 0x15BC).is_active_supported()
        && nic_model_name(0x8086, 0x15BC) == "Intel I219-V"
        && E1000eDriverScaffold::KIND == NicKind::E1000e
        && E1000eDriverScaffold::STATUS == NicDriverStatus::DetectedUnsupported
        && !E1000eDriverScaffold::NAME.is_empty()
        && E1000eDriverScaffold::matches_pci(0x8086, 0x15BC)
        && !E1000eDriverScaffold::matches_pci(0x10EC, 0x8168);

    let ok_unknown = classify_nic(0x1234, 0x5678) == NicKind::Unknown
        && classify_nic(0xFFFF, 0xFFFF) == NicKind::Unknown
        && classify_nic(0x1234, 0x5678).driver_status() == NicDriverStatus::DetectedUnsupported
        && nic_model_name(0x1234, 0x5678) == "Unknown Ethernet NIC"
        && NicDriverStatus::DetectedUnsupported.as_str() == "DETECTED_UNSUPPORTED";

    ok_e1000 && ok_virtio && ok_r8169 && ok_e1000e && ok_unknown && nic_hw_ring_self_test()
}

/// Public-datasheet MMIO register offsets & 16-byte DMA descriptor ring layout
/// for Realtek RTL8111/8168/8169/8136/8125 (`r8169`). Zero GPL, `#![no_std]`.
#[allow(dead_code)]
pub mod r8169_spec {
    pub const REG_MAC0: usize = 0x00;
    pub const REG_TX_DESC_LO: usize = 0x20;
    pub const REG_TX_DESC_HI: usize = 0x24;
    pub const REG_CHIP_CMD: usize = 0x37;
    pub const REG_TX_POLL: usize = 0x38;
    pub const REG_INTR_MASK: usize = 0x3C;
    pub const REG_INTR_STATUS: usize = 0x3E;
    pub const REG_TX_CFG: usize = 0x40;
    pub const REG_RX_CFG: usize = 0x44;
    pub const REG_CFG_9346: usize = 0x50;
    pub const REG_PHY_STATUS: usize = 0x6C;
    pub const REG_RX_DESC_LO: usize = 0xE4;
    pub const REG_RX_DESC_HI: usize = 0xE8;

    pub const CMD_RESET: u8 = 1 << 4;
    pub const CMD_RX_ENABLE: u8 = 1 << 3;
    pub const CMD_TX_ENABLE: u8 = 1 << 2;
    pub const PHY_LINK_UP: u8 = 1 << 1;

    pub const DESC_OWN: u32 = 1 << 31;
    pub const DESC_EOR: u32 = 1 << 30;
    pub const DESC_FS: u32 = 1 << 29;
    pub const DESC_LS: u32 = 1 << 28;
    pub const DESC_LEN_MASK: u32 = 0x3FFF;

    #[repr(C)]
    #[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
    pub struct R8169Desc {
        pub opts1: u32,
        pub opts2: u32,
        pub addr: u64,
    }

    impl R8169Desc {
        pub const fn empty() -> Self {
            Self { opts1: 0, opts2: 0, addr: 0 }
        }

        pub const fn rx_ready(buf_phys: u64, buf_len: u16, end_of_ring: bool) -> Self {
            let eor = if end_of_ring { DESC_EOR } else { 0 };
            Self {
                opts1: DESC_OWN | eor | ((buf_len as u32) & DESC_LEN_MASK),
                opts2: 0,
                addr: buf_phys,
            }
        }

        pub const fn tx_submit(buf_phys: u64, pkt_len: u16, end_of_ring: bool) -> Self {
            let eor = if end_of_ring { DESC_EOR } else { 0 };
            Self {
                opts1: DESC_OWN | eor | DESC_FS | DESC_LS | ((pkt_len as u32) & DESC_LEN_MASK),
                opts2: 0,
                addr: buf_phys,
            }
        }

        #[inline]
        pub const fn is_owned_by_nic(&self) -> bool {
            (self.opts1 & DESC_OWN) != 0
        }
    }

    #[inline]
    pub const fn is_link_up(phy_status: u8) -> bool {
        (phy_status & PHY_LINK_UP) != 0
    }
}

/// Public-datasheet MMIO register offsets & 16-byte DMA descriptor ring layout
/// for Intel I217/I218/I219 PCIe (`e1000e`). Zero GPL, `#![no_std]`.
#[allow(dead_code)]
pub mod e1000e_spec {
    pub const REG_CTRL: usize = 0x0000;
    pub const REG_STATUS: usize = 0x0008;
    pub const REG_RCTL: usize = 0x0100;
    pub const REG_TCTL: usize = 0x0400;
    pub const REG_RDBAL: usize = 0x2800;
    pub const REG_RDBAH: usize = 0x2804;
    pub const REG_RDLEN: usize = 0x2808;
    pub const REG_RDH: usize = 0x2810;
    pub const REG_RDT: usize = 0x2818;
    pub const REG_TDBAL: usize = 0x3800;
    pub const REG_TDBAH: usize = 0x3804;
    pub const REG_TDLEN: usize = 0x3808;
    pub const REG_TDH: usize = 0x3810;
    pub const REG_TDT: usize = 0x3818;
    pub const REG_RAL0: usize = 0x5400;
    pub const REG_RAH0: usize = 0x5404;

    pub const STATUS_LU: u32 = 1 << 1;
    pub const RX_STAT_DD: u8 = 1 << 0;
    pub const RX_STAT_EOP: u8 = 1 << 1;
    pub const TX_CMD_EOP: u8 = 1 << 0;
    pub const TX_CMD_IFCS: u8 = 1 << 1;
    pub const TX_CMD_RS: u8 = 1 << 3;
    pub const TX_STAT_DD: u8 = 1 << 0;

    #[repr(C)]
    #[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
    pub struct E1000eRxDesc {
        pub addr: u64,
        pub length: u16,
        pub checksum: u16,
        pub status: u8,
        pub errors: u8,
        pub special: u16,
    }

    #[repr(C)]
    #[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
    pub struct E1000eTxDesc {
        pub addr: u64,
        pub length: u16,
        pub cso: u8,
        pub cmd: u8,
        pub status: u8,
        pub css: u8,
        pub special: u16,
    }

    impl E1000eTxDesc {
        pub const fn submit(buf_phys: u64, pkt_len: u16) -> Self {
            Self {
                addr: buf_phys,
                length: pkt_len,
                cso: 0,
                cmd: TX_CMD_EOP | TX_CMD_IFCS | TX_CMD_RS,
                status: 0,
                css: 0,
                special: 0,
            }
        }
    }

    #[inline]
    pub const fn is_link_up(status_reg: u32) -> bool {
        (status_reg & STATUS_LU) != 0
    }
}

pub fn nic_hw_ring_self_test() -> bool {
    let sizes_ok = core::mem::size_of::<r8169_spec::R8169Desc>() == 16
        && core::mem::size_of::<e1000e_spec::E1000eRxDesc>() == 16
        && core::mem::size_of::<e1000e_spec::E1000eTxDesc>() == 16;

    let r_rx_last = r8169_spec::R8169Desc::rx_ready(0x20_0000, 1536, true);
    let r_tx = r8169_spec::R8169Desc::tx_submit(0x21_0000, 64, false);
    let r_ok = r_rx_last.is_owned_by_nic()
        && (r_rx_last.opts1 & r8169_spec::DESC_EOR) != 0
        && (r_rx_last.opts1 & r8169_spec::DESC_LEN_MASK) == 1536
        && r_tx.is_owned_by_nic()
        && (r_tx.opts1 & r8169_spec::DESC_FS) != 0
        && (r_tx.opts1 & r8169_spec::DESC_LS) != 0
        && (r_tx.opts1 & r8169_spec::DESC_EOR) == 0
        && r8169_spec::is_link_up(r8169_spec::PHY_LINK_UP)
        && !r8169_spec::is_link_up(0);

    let e_tx = e1000e_spec::E1000eTxDesc::submit(0x30_0000, 128);
    let e_ok = e_tx.length == 128
        && e_tx.cmd == (e1000e_spec::TX_CMD_EOP | e1000e_spec::TX_CMD_IFCS | e1000e_spec::TX_CMD_RS)
        && e1000e_spec::is_link_up(e1000e_spec::STATUS_LU)
        && !e1000e_spec::is_link_up(0)
        && e1000e_spec::REG_RDBAL == 0x2800
        && e1000e_spec::REG_TDBAL == 0x3800;

    sizes_ok && r_ok && e_ok
}
