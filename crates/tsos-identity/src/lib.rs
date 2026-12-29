#![no_std]

pub mod crypto;
pub mod chacha20_poly1305;
pub mod x25519;
pub mod tls13;
pub mod tls13_handshake;

pub const OS_NAME: &str = "Traksha OS";
pub const KERNEL_CODENAME: &str = "TSOS";
pub const DEVELOPER: &str = "Tattvashila Labs";
pub const ATTRIBUTION_BANNER: &str = "Traksha OS (TSOS) — Developed by Tattvashila Labs";
pub const VERSION: &str = "34.30.0";

#[repr(C)]
pub struct SysInfo {
    pub attribution: &'static str,
    pub version: &'static str,
    pub arch: &'static str,
    pub mode: &'static str,
    pub usable_ram_mib: u64,
    pub cpu_count: u64,
}

/// Canonical permanent attribution string for Traksha OS (TSOS).
pub const TSOS_CANONICAL_ATTRIBUTION: &str = "Traksha OS (TSOS) — Developed by Tattvashila Labs";

/// Validates a strict `MAJOR.MINOR.PATCH` ASCII semantic version string.
pub fn is_valid_semver(s: &str) -> bool {
    let mut parts = s.split('.');
    let (Some(a), Some(b), Some(c), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !a.is_empty()
        && !b.is_empty()
        && !c.is_empty()
        && a.bytes().all(|x| x.is_ascii_digit())
        && b.bytes().all(|x| x.is_ascii_digit())
        && c.bytes().all(|x| x.is_ascii_digit())
}

/// Checks that mandatory Tattvashila Labs attribution text is intact.
pub fn attribution_intact(banner: &str) -> bool {
    banner.contains("Traksha OS (TSOS)") && banner.contains("Tattvashila Labs")
}

/// Self-test for shared multi-arch identity semver & permanent attribution invariants.
pub fn identity_abi_self_test() -> bool {
    is_valid_semver("34.30.0")
        && is_valid_semver("34.30.0")
        && !is_valid_semver("8.0")
        && !is_valid_semver("v34.30.0")
        && !is_valid_semver("8.0.a")
        && attribution_intact(TSOS_CANONICAL_ATTRIBUTION)
        && !attribution_intact("Generic OS")
}

/// Constant-time byte-slice equality (avoids early-exit timing leaks on hashes/tokens).
pub fn ct_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    let mut i = 0;
    while i < a.len() {
        diff |= a[i] ^ b[i];
        i += 1;
    }
    diff == 0
}

/// Computes the standard 64-bit FNV-1a integrity digest (clean-room `#![no_std]`).
pub fn fnv1a_64(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xCBF2_9CE4_8422_2325;
    let mut i = 0;
    while i < data.len() {
        hash ^= data[i] as u64;
        hash = hash.wrapping_mul(0x0100_0000_01B3);
        i += 1;
    }
    hash
}

/// Self-test for constant-time compare & FNV-1a 64-bit reference digest.
pub fn crypto_util_self_test() -> bool {
    let ok_ct = ct_eq_bytes(b"TrakshaOS", b"TrakshaOS")
        && !ct_eq_bytes(b"TrakshaOS", b"Trakshaos")
        && !ct_eq_bytes(b"TSOS", b"TSOS!");

    // Standard FNV-1a 64-bit vectors: "" -> 0xCBF29CE484222325, "a" -> 0xAF63DC4C8601EC8C
    let ok_fnv = fnv1a_64(b"") == 0xCBF2_9CE4_8422_2325
        && fnv1a_64(b"a") == 0xAF63_DC4C_8601_EC8C
        && fnv1a_64(b"TSOS") != fnv1a_64(b"TSOT");

    ok_ct && ok_fnv
}

/// Maximum safe normalized VFS path length (bytes) shared across all TSOS architectures.
pub const TSOS_MAX_VFS_PATH: usize = 128;

/// Validates a clean-room POSIX-style VFS path (rejects `..`, NUL, `\`, control chars, `//`).
pub fn is_safe_vfs_path(path: &str) -> bool {
    if path.is_empty() || path.len() > TSOS_MAX_VFS_PATH {
        return false;
    }
    let bytes = path.as_bytes();
    if bytes[0] != b'/' {
        return false;
    }
    if bytes.iter().any(|&b| b == b'\\' || b < 0x20 || b == 0x7F) {
        return false;
    }
    if path == "/" {
        return true;
    }
    if path.contains("//") {
        return false;
    }
    for seg in path[1..].split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return false;
        }
    }
    true
}

/// Self-test for shared cross-arch VFS path traversal & sanitization guard.
pub fn identity_path_guard_self_test() -> bool {
    is_safe_vfs_path("/")
        && is_safe_vfs_path("/etc/tsos.conf")
        && is_safe_vfs_path("/home/user/notes.txt")
        && !is_safe_vfs_path("")
        && !is_safe_vfs_path("relative/path")
        && !is_safe_vfs_path("/etc/../shadow")
        && !is_safe_vfs_path("/etc/./conf")
        && !is_safe_vfs_path("/etc//conf")
        && !is_safe_vfs_path("/etc\\conf")
        && !is_safe_vfs_path("/etc/bad\0name")
}

/// Sovereign capability bitmask flags shared across all TSOS architectures.
pub const TSOS_CAP_READ_STORAGE: u64 = 1 << 0;
pub const TSOS_CAP_NET_RX: u64       = 1 << 1;
pub const TSOS_CAP_NET_TX: u64       = 1 << 2;
pub const TSOS_CAP_IPC_SEND: u64     = 1 << 3;
pub const TSOS_CAP_UI_DRAW: u64      = 1 << 4;
pub const TSOS_CAP_ALL_KNOWN: u64    = (1 << 5) - 1;

/// Returns `true` only if `held` contains every requested capability bit and no unknown bits.
pub const fn cap_has_all(held: u64, required: u64) -> bool {
    (held & !TSOS_CAP_ALL_KNOWN) == 0
        && (required & !TSOS_CAP_ALL_KNOWN) == 0
        && (held & required) == required
}

/// Strictly attenuates capabilities: returns `Some(requested)` only if it is a subset of `parent`.
pub const fn cap_attenuate(parent: u64, requested: u64) -> Option<u64> {
    if cap_has_all(parent, requested) {
        Some(requested)
    } else {
        None
    }
}

/// Self-test for shared cross-arch non-escalating capability attenuation guard.
pub fn identity_cap_guard_self_test() -> bool {
    let parent = TSOS_CAP_READ_STORAGE | TSOS_CAP_IPC_SEND | TSOS_CAP_NET_RX;
    let child_ok = cap_attenuate(parent, TSOS_CAP_READ_STORAGE | TSOS_CAP_IPC_SEND)
        == Some(TSOS_CAP_READ_STORAGE | TSOS_CAP_IPC_SEND);
    let block_escalate = cap_attenuate(parent, TSOS_CAP_READ_STORAGE | TSOS_CAP_NET_TX).is_none();
    let block_unknown = cap_attenuate(TSOS_CAP_ALL_KNOWN, 1 << 63).is_none();
    let block_empty_bad = cap_attenuate(1 << 40, 0).is_none();
    child_ok && block_escalate && block_unknown && block_empty_bad
}

/// Allocation-free single-producer/single-consumer ring cursor (requires power-of-two `cap`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RingCursor {
    pub cap: usize,
    pub head: usize,
    pub tail: usize,
}

impl RingCursor {
    pub const fn new(cap: usize) -> Option<Self> {
        if cap == 0 || !cap.is_power_of_two() {
            return None;
        }
        Some(Self { cap, head: 0, tail: 0 })
    }

    pub const fn len(&self) -> usize {
        self.head.wrapping_sub(self.tail)
    }

    pub const fn is_empty(&self) -> bool {
        self.head == self.tail
    }

    pub const fn is_full(&self) -> bool {
        self.len() >= self.cap
    }

    /// Reserves a producer slot index, returning `None` when full.
    pub fn push_slot(&mut self) -> Option<usize> {
        if self.is_full() {
            return None;
        }
        let idx = self.head & (self.cap - 1);
        self.head = self.head.wrapping_add(1);
        Some(idx)
    }

    /// Consumes a consumer slot index, returning `None` when empty.
    pub fn pop_slot(&mut self) -> Option<usize> {
        if self.is_empty() {
            return None;
        }
        let idx = self.tail & (self.cap - 1);
        self.tail = self.tail.wrapping_add(1);
        Some(idx)
    }
}

/// Self-test for shared cross-arch SPSC power-of-two ring cursor ABI.
pub fn identity_ring_spsc_self_test() -> bool {
    if RingCursor::new(0).is_some() || RingCursor::new(3).is_some() {
        return false;
    }
    let mut r = match RingCursor::new(4) {
        Some(v) => v,
        None => return false,
    };
    let ok_empty = r.is_empty() && r.pop_slot().is_none();
    let ok_fill = r.push_slot() == Some(0)
        && r.push_slot() == Some(1)
        && r.push_slot() == Some(2)
        && r.push_slot() == Some(3)
        && r.is_full()
        && r.push_slot().is_none();
    let ok_wrap = r.pop_slot() == Some(0)
        && r.pop_slot() == Some(1)
        && r.push_slot() == Some(0)
        && r.push_slot() == Some(1)
        && r.len() == 4;
    ok_empty && ok_fill && ok_wrap
}

/// Standard reflected IEEE 802.3 CRC-32 polynomial (clean-room `#![no_std]`).
pub const TSOS_CRC32_IEEE_POLY: u32 = 0xEDB8_8320;

/// Updates an existing IEEE 802.3 CRC-32 digest incrementally (pass `0` to start).
pub fn crc32_ieee_update(seed: u32, data: &[u8]) -> u32 {
    let mut crc = !seed;
    let mut i = 0;
    while i < data.len() {
        crc ^= data[i] as u32;
        let mut bit = 0;
        while bit < 8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (TSOS_CRC32_IEEE_POLY & mask);
            bit += 1;
        }
        i += 1;
    }
    !crc
}

/// Computes the standard IEEE 802.3 CRC-32 checksum over `data`.
pub fn crc32_ieee(data: &[u8]) -> u32 {
    crc32_ieee_update(0, data)
}

/// Self-test for shared cross-arch IEEE 802.3 CRC-32 codec & streaming update.
pub fn identity_crc32_ieee_self_test() -> bool {
    let ok_empty = crc32_ieee(b"") == 0x0000_0000;
    let ok_vec = crc32_ieee(b"123456789") == 0xCBF4_3926;
    let ok_stream = crc32_ieee_update(crc32_ieee_update(0, b"1234"), b"56789") == 0xCBF4_3926;
    let ok_diff = crc32_ieee(b"TSOS") != crc32_ieee(b"TSOT");
    ok_empty && ok_vec && ok_stream && ok_diff
}

/// Canonical 4 KiB base page size shared across x86_64, riscv64, and aarch64.
pub const TSOS_PAGE_SIZE: u64 = 4096;

/// Aligns `addr` down to a power-of-two `align` boundary (returns `None` if invalid).
pub const fn align_down_u64(addr: u64, align: u64) -> Option<u64> {
    if align == 0 || !align.is_power_of_two() {
        return None;
    }
    Some(addr & !(align - 1))
}

/// Aligns `addr` up to a power-of-two `align` boundary without overflow.
pub const fn align_up_u64(addr: u64, align: u64) -> Option<u64> {
    if align == 0 || !align.is_power_of_two() {
        return None;
    }
    let mask = align - 1;
    match addr.checked_add(mask) {
        Some(v) => Some(v & !mask),
        None => None,
    }
}

/// Returns `true` when `addr` is aligned to `TSOS_PAGE_SIZE` (4 KiB).
pub const fn is_page_aligned_u64(addr: u64) -> bool {
    (addr & (TSOS_PAGE_SIZE - 1)) == 0
}

/// Returns ceiling number of 4 KiB pages required for `bytes` without overflow.
pub const fn page_count_u64(bytes: u64) -> Option<u64> {
    match align_up_u64(bytes, TSOS_PAGE_SIZE) {
        Some(aligned) => Some(aligned / TSOS_PAGE_SIZE),
        None => None,
    }
}

/// Self-test for shared cross-arch overflow-safe page alignment & page-count helpers.
pub fn identity_page_align_self_test() -> bool {
    let ok_down = align_down_u64(0x1FFF, TSOS_PAGE_SIZE) == Some(0x1000)
        && align_down_u64(0x2000, TSOS_PAGE_SIZE) == Some(0x2000)
        && align_down_u64(0x1000, 0).is_none()
        && align_down_u64(0x1000, 3).is_none();
    let ok_up = align_up_u64(0x1001, TSOS_PAGE_SIZE) == Some(0x2000)
        && align_up_u64(0x2000, TSOS_PAGE_SIZE) == Some(0x2000)
        && align_up_u64(u64::MAX, TSOS_PAGE_SIZE).is_none()
        && align_up_u64(0x1000, 6).is_none();
    let ok_pages = is_page_aligned_u64(0x4000)
        && !is_page_aligned_u64(0x4001)
        && page_count_u64(0) == Some(0)
        && page_count_u64(1) == Some(1)
        && page_count_u64(4096) == Some(1)
        && page_count_u64(4097) == Some(2)
        && page_count_u64(u64::MAX).is_none();
    ok_down && ok_up && ok_pages
}

/// Half-open `[base, base + len)` physical/virtual address span with overflow guards.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AddrSpan {
    pub base: u64,
    pub len: u64,
}

impl AddrSpan {
    /// Creates a validated non-empty span whose exclusive end fits in `u64`.
    pub const fn new(base: u64, len: u64) -> Option<Self> {
        if len == 0 || base.checked_add(len).is_none() {
            return None;
        }
        Some(Self { base, len })
    }

    /// Returns the exclusive end address (`base + len`).
    pub const fn end(&self) -> Option<u64> {
        self.base.checked_add(self.len)
    }

    /// Returns `true` if `addr` lies within `[base, end)`.
    pub const fn contains_addr(&self, addr: u64) -> bool {
        match self.end() {
            Some(e) => addr >= self.base && addr < e,
            None => false,
        }
    }

    /// Returns `true` if `inner` is completely contained within `self`.
    pub const fn contains_span(&self, inner: AddrSpan) -> bool {
        match (self.end(), inner.end()) {
            (Some(se), Some(ie)) => inner.base >= self.base && ie <= se,
            _ => false,
        }
    }

    /// Returns `true` if `self` and `other` share at least one byte address.
    pub const fn overlaps(&self, other: AddrSpan) -> bool {
        match (self.end(), other.end()) {
            (Some(se), Some(oe)) => self.base < oe && other.base < se,
            _ => false,
        }
    }
}

/// Self-test for shared cross-arch overflow-safe `AddrSpan` bounds & overlap guards.
pub fn identity_span_guard_self_test() -> bool {
    let bad_empty = AddrSpan::new(0x1000, 0).is_none();
    let bad_ovf = AddrSpan::new(u64::MAX - 8, 16).is_none();
    let (Some(a), Some(b), Some(c), Some(sub)) = (
        AddrSpan::new(0x1000, 0x2000),
        AddrSpan::new(0x2000, 0x2000),
        AddrSpan::new(0x3000, 0x1000),
        AddrSpan::new(0x1800, 0x0800),
    ) else {
        return false;
    };
    let ok_addr = a.contains_addr(0x1000) && a.contains_addr(0x2FFF) && !a.contains_addr(0x3000);
    let ok_sub = a.contains_span(sub) && !a.contains_span(b);
    let ok_ov = a.overlaps(b) && !a.overlaps(c) && b.overlaps(c);
    bad_empty && bad_ovf && ok_addr && ok_sub && ok_ov
}

/// Minimum usable RAM (MiB) and CPU count required for Compute boot mode.
pub const TSOS_COMPUTE_MIN_RAM_MIB: u64 = 512;
pub const TSOS_COMPUTE_MIN_CPUS: u64 = 2;

/// Canonical cross-arch device boot tier (zero device discrimination policy).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SharedBootMode {
    Embedded = 0,
    Compute = 1,
}

impl SharedBootMode {
    /// Classifies hardware as `Embedded` when RAM < 512 MiB OR CPUs <= 1, else `Compute`.
    pub const fn classify(usable_ram_mib: u64, cpu_count: u64) -> Self {
        if usable_ram_mib < TSOS_COMPUTE_MIN_RAM_MIB || cpu_count < TSOS_COMPUTE_MIN_CPUS {
            Self::Embedded
        } else {
            Self::Compute
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Embedded => "Embedded",
            Self::Compute => "Compute",
        }
    }

    pub const fn allows_network(self) -> bool {
        matches!(self, Self::Compute)
    }
}

/// Self-test for shared cross-arch Embedded vs. Compute boot-mode classification.
pub fn identity_boot_tier_self_test() -> bool {
    let ok_emb = SharedBootMode::classify(256, 4) == SharedBootMode::Embedded
        && SharedBootMode::classify(511, 2) == SharedBootMode::Embedded
        && SharedBootMode::classify(1024, 1) == SharedBootMode::Embedded
        && SharedBootMode::classify(0, 0) == SharedBootMode::Embedded
        && !SharedBootMode::Embedded.allows_network()
        && SharedBootMode::Embedded.as_str() == "Embedded";
    let ok_cmp = SharedBootMode::classify(512, 2) == SharedBootMode::Compute
        && SharedBootMode::classify(8192, 8) == SharedBootMode::Compute
        && SharedBootMode::Compute.allows_network()
        && SharedBootMode::Compute.as_str() == "Compute";
    ok_emb && ok_cmp
}

/// Compact binary TLV record header length (`tag: u8`, `len: u8`).
pub const TSOS_TLV_HDR_LEN: usize = 2;

/// Encodes a single TLV record (`[tag, len, payload..]`) into `out`.
pub fn tlv_encode(out: &mut [u8], tag: u8, payload: &[u8]) -> Option<usize> {
    let plen = payload.len();
    if plen > u8::MAX as usize {
        return None;
    }
    let total = TSOS_TLV_HDR_LEN + plen;
    if out.len() < total {
        return None;
    }
    out[0] = tag;
    out[1] = plen as u8;
    out[TSOS_TLV_HDR_LEN..total].copy_from_slice(payload);
    Some(total)
}

/// Decodes one TLV record from `buf`, returning `(tag, value, remaining)`.
pub fn tlv_decode(buf: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    if buf.len() < TSOS_TLV_HDR_LEN {
        return None;
    }
    let tag = buf[0];
    let vlen = buf[1] as usize;
    let total = TSOS_TLV_HDR_LEN + vlen;
    if buf.len() < total {
        return None;
    }
    Some((tag, &buf[TSOS_TLV_HDR_LEN..total], &buf[total..]))
}

/// Self-test for shared cross-arch zero-alloc binary TLV encoder/decoder.
pub fn identity_tlv_codec_self_test() -> bool {
    let mut buf = [0u8; 16];
    let Some(n1) = tlv_encode(&mut buf, 0x11, b"TSOS") else { return false; };
    let Some(n2) = tlv_encode(&mut buf[n1..], 0x22, b"OK") else { return false; };
    let used = n1 + n2;

    let Some((t1, v1, rest1)) = tlv_decode(&buf[..used]) else { return false; };
    let Some((t2, v2, rest2)) = tlv_decode(rest1) else { return false; };

    let ok_rt = t1 == 0x11 && v1 == b"TSOS" && t2 == 0x22 && v2 == b"OK" && rest2.is_empty();
    let ok_short = tlv_decode(&buf[..1]).is_none() && tlv_decode(&[0x11, 5, 1, 2]).is_none();
    let mut tiny = [0u8; 3];
    let ok_oom = tlv_encode(&mut tiny, 0x01, b"ABCD").is_none();
    ok_rt && ok_short && ok_oom
}

/// Maximum encoded length of a 64-bit unsigned LEB128 varint.
pub const TSOS_ULEB128_MAX_BYTES: usize = 10;

/// Encodes `value` as unsigned LEB128 into `out`, returning bytes written.
pub fn uleb128_encode(out: &mut [u8], mut value: u64) -> Option<usize> {
    let mut i = 0;
    loop {
        if i >= out.len() {
            return None;
        }
        let mut byte = (value & 0x7F) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out[i] = byte;
        i += 1;
        if value == 0 {
            return Some(i);
        }
    }
}

/// Decodes an unsigned LEB128 `u64` from `buf`, returning `(value, bytes_read)`.
pub fn uleb128_decode(buf: &[u8]) -> Option<(u64, usize)> {
    let mut result: u64 = 0;
    let mut shift: u32 = 0;
    let mut i = 0;
    while i < buf.len() && i < TSOS_ULEB128_MAX_BYTES {
        let byte = buf[i];
        let payload = (byte & 0x7F) as u64;
        if shift == 63 && payload > 1 {
            return None;
        }
        result |= payload << shift;
        i += 1;
        if (byte & 0x80) == 0 {
            return Some((result, i));
        }
        shift += 7;
    }
    None
}

/// Self-test for shared cross-arch zero-alloc ULEB128 varint encoder/decoder.
pub fn identity_varint_leb128_self_test() -> bool {
    let mut buf = [0u8; 16];
    let cases: [u64; 5] = [0, 127, 128, 624_485, u64::MAX];
    for &v in &cases {
        let Some(n) = uleb128_encode(&mut buf, v) else { return false; };
        if n == 0 || n > TSOS_ULEB128_MAX_BYTES {
            return false;
        }
        if uleb128_decode(&buf[..n]) != Some((v, n)) {
            return false;
        }
    }
    let ok_trunc = uleb128_decode(&[0x80]).is_none() && uleb128_decode(&[]).is_none();
    let ok_ovf = uleb128_decode(&[0xFF; 10]).is_none();
    let mut tiny = [0u8; 1];
    let ok_oom = uleb128_encode(&mut tiny, 128).is_none();
    ok_trunc && ok_ovf && ok_oom
}

/// Encodes `src` using COBS (no `0x00` bytes in output) into `out`, returning bytes written.
pub fn cobs_encode(src: &[u8], out: &mut [u8]) -> Option<usize> {
    if out.is_empty() {
        return None;
    }
    let mut read_idx = 0usize;
    let mut write_idx = 1usize;
    let mut code_idx = 0usize;
    let mut code: u8 = 1;

    while read_idx < src.len() {
        let b = src[read_idx];
        read_idx += 1;
        if b == 0 {
            out[code_idx] = code;
            if write_idx >= out.len() {
                return None;
            }
            code_idx = write_idx;
            write_idx += 1;
            code = 1;
        } else {
            if write_idx >= out.len() {
                return None;
            }
            out[write_idx] = b;
            write_idx += 1;
            code = code.wrapping_add(1);
            if code == 0xFF {
                out[code_idx] = code;
                if read_idx < src.len() {
                    if write_idx >= out.len() {
                        return None;
                    }
                    code_idx = write_idx;
                    write_idx += 1;
                }
                code = 1;
            }
        }
    }
    out[code_idx] = code;
    Some(write_idx)
}

/// Decodes a COBS frame from `src` (without trailing `0x00` delimiter) into `out`.
pub fn cobs_decode(src: &[u8], out: &mut [u8]) -> Option<usize> {
    if src.is_empty() {
        return None;
    }
    let mut read_idx = 0usize;
    let mut write_idx = 0usize;

    while read_idx < src.len() {
        let code = src[read_idx];
        if code == 0 {
            return None;
        }
        read_idx += 1;
        let run = (code - 1) as usize;
        if read_idx + run > src.len() {
            return None;
        }
        let mut i = 0usize;
        while i < run {
            let b = src[read_idx + i];
            if b == 0 || write_idx >= out.len() {
                return None;
            }
            out[write_idx] = b;
            write_idx += 1;
            i += 1;
        }
        read_idx += run;
        if code < 0xFF && read_idx < src.len() {
            if write_idx >= out.len() {
                return None;
            }
            out[write_idx] = 0;
            write_idx += 1;
        }
    }
    Some(write_idx)
}

/// Self-test for shared cross-arch zero-alloc COBS frame encoder/decoder.
pub fn identity_cobs_frame_self_test() -> bool {
    let mut enc = [0u8; 32];
    let mut dec = [0u8; 32];
    let samples: [&[u8]; 4] = [b"", &[0x00, 0x00], &[0x11, 0x00, 0x22, 0x33], b"TSOS"];
    for &s in &samples {
        let Some(en) = cobs_encode(s, &mut enc) else { return false; };
        if enc[..en].iter().any(|&b| b == 0) {
            return false;
        }
        let Some(dn) = cobs_decode(&enc[..en], &mut dec) else { return false; };
        if &dec[..dn] != s {
            return false;
        }
    }
    let ok_bad = cobs_decode(&[], &mut dec).is_none()
        && cobs_decode(&[0x00], &mut dec).is_none()
        && cobs_decode(&[0x04, 0x11, 0x22], &mut dec).is_none();
    let mut tiny = [0u8; 2];
    let ok_oom = cobs_encode(&[0x11, 0x22, 0x33], &mut tiny).is_none();
    ok_bad && ok_oom
}

const TSOS_HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Encodes `src` as lowercase ASCII hex into `out`, returning bytes written (`src.len() * 2`).
pub fn hex_encode_lower(src: &[u8], out: &mut [u8]) -> Option<usize> {
    let need = src.len().checked_mul(2)?;
    if out.len() < need {
        return None;
    }
    let mut i = 0usize;
    while i < src.len() {
        let b = src[i];
        out[i * 2] = TSOS_HEX_LOWER[(b >> 4) as usize];
        out[i * 2 + 1] = TSOS_HEX_LOWER[(b & 0x0F) as usize];
        i += 1;
    }
    Some(need)
}

/// Decodes ASCII hex bytes (upper or lower case) from `src` into `out`.
pub fn hex_decode(src: &[u8], out: &mut [u8]) -> Option<usize> {
    if (src.len() & 1) != 0 {
        return None;
    }
    let need = src.len() / 2;
    if out.len() < need {
        return None;
    }
    let mut i = 0usize;
    while i < need {
        let hi = hex_nibble(src[i * 2])?;
        let lo = hex_nibble(src[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
        i += 1;
    }
    Some(need)
}

/// Self-test for shared cross-arch zero-alloc ASCII hex encoder/decoder.
pub fn identity_hex_codec_self_test() -> bool {
    let mut enc = [0u8; 16];
    let mut dec = [0u8; 16];
    let raw: [u8; 4] = [0xDE, 0xAD, 0xBE, 0xEF];
    let ok_enc = hex_encode_lower(&raw, &mut enc) == Some(8) && &enc[..8] == b"deadbeef";
    let ok_dec_lo = hex_decode(b"deadbeef", &mut dec) == Some(4) && &dec[..4] == &raw;
    let ok_dec_up = hex_decode(b"DEADBEEF", &mut dec) == Some(4) && &dec[..4] == &raw;
    let ok_bad = hex_decode(b"abc", &mut dec).is_none()
        && hex_decode(b"zz00", &mut dec).is_none()
        && hex_encode_lower(&raw, &mut enc[..4]).is_none();
    ok_enc && ok_dec_lo && ok_dec_up && ok_bad
}

/// Allocation-free fixed-capacity byte buffer for `#![no_std]` logs, IPC, and formatting.
#[derive(Clone, Copy)]
pub struct FixedBuf<const N: usize> {
    data: [u8; N],
    len: usize,
}

impl<const N: usize> FixedBuf<N> {
    pub const fn new() -> Self {
        Self { data: [0u8; N], len: 0 }
    }

    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub const fn remaining(&self) -> usize {
        N - self.len
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn push_byte(&mut self, b: u8) -> bool {
        if self.len >= N {
            return false;
        }
        self.data[self.len] = b;
        self.len += 1;
        true
    }

    /// Appends `src` atomically (returns `false` with no partial write if capacity is insufficient).
    pub fn extend_from(&mut self, src: &[u8]) -> bool {
        let slen = src.len();
        if slen > self.remaining() {
            return false;
        }
        self.data[self.len..self.len + slen].copy_from_slice(src);
        self.len += slen;
        true
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.data[..self.len]
    }
}

/// Self-test for shared cross-arch zero-alloc `FixedBuf<N>`.
pub fn identity_fixed_buf_self_test() -> bool {
    let mut b: FixedBuf<8> = FixedBuf::new();
    let ok_init = b.is_empty() && b.remaining() == 8;
    let ok_ext = b.extend_from(b"TSOS") && b.push_byte(b'-') && b.as_slice() == b"TSOS-";
    let ok_atomic = !b.extend_from(b"OVERFLOW") && b.as_slice() == b"TSOS-" && b.remaining() == 3;
    let ok_fill = b.extend_from(b"97!") && b.remaining() == 0 && !b.push_byte(b'X');
    let ok_val = b.as_slice() == b"TSOS-97!";
    b.clear();
    let ok_clr = b.is_empty() && b.remaining() == 8;
    ok_init && ok_ext && ok_atomic && ok_fill && ok_val && ok_clr
}

/// Compact O(1) 64-slot bitmap for `#![no_std]` fd/IRQ/task/frame slot allocation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Bitmap64(pub u64);

impl Bitmap64 {
    pub const fn new() -> Self {
        Self(0)
    }

    pub const fn is_set(&self, bit: u32) -> bool {
        if bit >= 64 {
            return false;
        }
        (self.0 & (1u64 << bit)) != 0
    }

    pub fn set(&mut self, bit: u32) -> bool {
        if bit >= 64 {
            return false;
        }
        self.0 |= 1u64 << bit;
        true
    }

    pub fn clear(&mut self, bit: u32) -> bool {
        if bit >= 64 {
            return false;
        }
        self.0 &= !(1u64 << bit);
        true
    }

    /// Reserves and returns the lowest free slot index (`0..64`), or `None` if full.
    pub fn alloc_first_free(&mut self) -> Option<u32> {
        let free = !self.0;
        if free == 0 {
            return None;
        }
        let idx = free.trailing_zeros();
        self.0 |= 1u64 << idx;
        Some(idx)
    }

    pub const fn used_count(&self) -> u32 {
        self.0.count_ones()
    }
}

/// Self-test for shared cross-arch O(1) `Bitmap64` slot allocator.
pub fn identity_bitmap_64_self_test() -> bool {
    let mut bm = Bitmap64::new();
    let ok_alloc = bm.alloc_first_free() == Some(0)
        && bm.alloc_first_free() == Some(1)
        && bm.set(63)
        && !bm.set(64)
        && bm.is_set(0)
        && bm.is_set(63)
        && bm.used_count() == 3;
    let ok_reuse = bm.clear(0) && !bm.is_set(0) && bm.alloc_first_free() == Some(0);
    let mut full = Bitmap64(u64::MAX);
    let ok_full = full.alloc_first_free().is_none() && full.used_count() == 64;
    ok_alloc && ok_reuse && ok_full
}

/// Allocation-free integer token-bucket rate limiter (monotonic tick clock, saturating math).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TokenBucket {
    pub capacity: u64,
    pub tokens: u64,
    pub refill_per_tick: u64,
    pub last_tick: u64,
}

impl TokenBucket {
    pub const fn new(capacity: u64, refill_per_tick: u64, start_tick: u64) -> Self {
        Self {
            capacity,
            tokens: capacity,
            refill_per_tick,
            last_tick: start_tick,
        }
    }

    /// Refills tokens based on elapsed ticks since `last_tick`, ignoring backward clock jumps.
    pub fn refill(&mut self, now_tick: u64) {
        if now_tick <= self.last_tick {
            return;
        }
        let elapsed = now_tick - self.last_tick;
        let add = elapsed.saturating_mul(self.refill_per_tick);
        let next = self.tokens.saturating_add(add);
        self.tokens = if next > self.capacity { self.capacity } else { next };
        self.last_tick = now_tick;
    }

    /// Attempts to consume `cost` tokens at `now_tick`, returning `true` if allowed.
    pub fn try_take(&mut self, cost: u64, now_tick: u64) -> bool {
        self.refill(now_tick);
        if self.tokens < cost {
            return false;
        }
        self.tokens -= cost;
        true
    }
}

/// Self-test for shared cross-arch saturating integer `TokenBucket` rate limiter.
pub fn identity_rate_bucket_self_test() -> bool {
    let mut tb = TokenBucket::new(10, 2, 100);
    let ok_burst = tb.try_take(6, 100) && tb.try_take(4, 100) && !tb.try_take(1, 100);
    let ok_back = !tb.try_take(1, 90);
    let ok_refill = tb.try_take(4, 102) && !tb.try_take(1, 102);
    tb.refill(500);
    let ok_cap = tb.tokens == 10;
    ok_burst && ok_back && ok_refill && ok_cap
}

/// 64-packet sliding anti-replay window for `#![no_std]` IPC and network sequences.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReplayWindow64 {
    pub max_seq: u64,
    pub bitmap: u64,
    pub initialized: bool,
}

impl ReplayWindow64 {
    pub const fn new() -> Self {
        Self { max_seq: 0, bitmap: 0, initialized: false }
    }

    /// Accepts fresh or in-window out-of-order sequence numbers; rejects duplicates and stale packets.
    pub fn check_and_accept(&mut self, seq: u64) -> bool {
        if !self.initialized {
            self.initialized = true;
            self.max_seq = seq;
            self.bitmap = 1;
            return true;
        }
        if seq > self.max_seq {
            let delta = seq - self.max_seq;
            self.bitmap = if delta >= 64 { 1 } else { (self.bitmap << delta) | 1 };
            self.max_seq = seq;
            return true;
        }
        let diff = self.max_seq - seq;
        if diff >= 64 {
            return false;
        }
        let mask = 1u64 << diff;
        if (self.bitmap & mask) != 0 {
            return false;
        }
        self.bitmap |= mask;
        true
    }
}

/// Self-test for shared cross-arch 64-packet sliding anti-replay window.
pub fn identity_seq_window_self_test() -> bool {
    let mut w = ReplayWindow64::new();
    let ok_init = w.check_and_accept(10) && !w.check_and_accept(10);
    let ok_ooo = w.check_and_accept(8) && !w.check_and_accept(8) && w.check_and_accept(12);
    let ok_jump = w.check_and_accept(100) && !w.check_and_accept(100);
    let ok_stale = !w.check_and_accept(0) && !w.check_and_accept(36) && w.check_and_accept(37);
    ok_init && ok_ooo && ok_jump && ok_stale
}

/// Release-gate cross-check across core `tsos_identity` primitives for v34.30.0.
pub fn identity_full_audit_self_test() -> bool {
    let tier_ok = matches!(SharedBootMode::classify(256, 2), SharedBootMode::Embedded)
        && matches!(SharedBootMode::classify(1024, 2), SharedBootMode::Compute);
    let span_ok = AddrSpan::new(0x1000, 0x2000).map(|s| s.end() == Some(0x3000)).unwrap_or(false)
        && AddrSpan::new(u64::MAX - 4, 16).is_none();
    let ring_ok = RingCursor::new(4).map(|mut r| r.push_slot() == Some(0) && r.pop_slot() == Some(0)).unwrap_or(false);
    let crc_ok = crc32_ieee(b"TSOS") == crc32_ieee(b"TSOS") && crc32_ieee(b"TSOS") != crc32_ieee(b"tsos");
    let mut bm = Bitmap64::new();
    let bm_ok = bm.set(7) && bm.is_set(7) && bm.clear(7) && !bm.is_set(7);
    let mut tb = TokenBucket::new(1, 1, 0);
    let tb_ok = tb.try_take(1, 0) && !tb.try_take(1, 0) && tb.try_take(1, 1);
    let ver_ok = VERSION.as_bytes() == b"34.30.0";
    tier_ok && span_ok && ring_ok && crc_ok && bm_ok && tb_ok && ver_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_version_and_attribution() {
        assert!(is_valid_semver(VERSION));
        assert!(attribution_intact(ATTRIBUTION_BANNER));
        assert!(identity_abi_self_test());
    }

    #[test]
    fn test_crypto_and_crc32() {
        assert!(crypto_util_self_test());
        assert!(identity_crc32_ieee_self_test());
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn test_path_and_cap_guards() {
        assert!(identity_path_guard_self_test());
        assert!(identity_cap_guard_self_test());
        assert!(!is_safe_vfs_path("/etc/../shadow"));
    }

    #[test]
    fn test_ring_and_codecs() {
        assert!(identity_ring_spsc_self_test());
        assert!(identity_tlv_codec_self_test());
        assert!(identity_varint_leb128_self_test());
        assert!(identity_cobs_frame_self_test());
        assert!(identity_hex_codec_self_test());
    }

    #[test]
    fn test_sched_and_security_primitives() {
        assert!(identity_page_align_self_test());
        assert!(identity_span_guard_self_test());
        assert!(identity_boot_tier_self_test());
        assert!(identity_fixed_buf_self_test());
        assert!(identity_bitmap_64_self_test());
        assert!(identity_rate_bucket_self_test());
        assert!(identity_seq_window_self_test());
    }

    #[test]
    fn test_full_audit() {
        assert!(identity_full_audit_self_test());
    }
}
