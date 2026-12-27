//! Clean-room `#![no_std]` cryptographic primitives for Traksha OS (TSOS).
//! Developed by Tattvashila Labs — Zero GPL, zero heap allocation.
//!
//! Implements:
//! - SHA-256 (FIPS 180-4)
//! - HMAC-SHA256 (RFC 2104)
//! - HKDF-SHA256 (RFC 5869)
//! - TLS 1.3 HKDF-Expand-Label (RFC 8446 §7.1)
//! - Constant-time byte comparison (`ct_eq`)

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

#[derive(Clone)]
pub struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
    pub const fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut out = [0u8; 32];
        for (i, &w) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize()
}

/// Constant-time equality comparison for digests and authentication tags.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

/// HMAC-SHA256 (RFC 2104).
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k_pad = [0u8; 64];
    if key.len() > 64 {
        let kh = sha256(key);
        k_pad[..32].copy_from_slice(&kh);
    } else {
        k_pad[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k_pad[i];
        opad[i] ^= k_pad[i];
    }

    let mut inner = Sha256::new();
    inner.update(&ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(&opad);
    outer.update(&inner_hash);
    outer.finalize()
}

/// HKDF-Extract using SHA-256 (RFC 5869 §2.2).
pub fn hkdf_extract(salt: &[u8], ikm: &[u8]) -> [u8; 32] {
    let zero_salt = [0u8; 32];
    let s = if salt.is_empty() { &zero_salt[..] } else { salt };
    hmac_sha256(s, ikm)
}

/// HKDF-Expand using SHA-256 (RFC 5869 §2.3).
/// Returns `false` if `out.len() > 255 * 32`.
pub fn hkdf_expand(prk: &[u8; 32], info: &[u8], out: &mut [u8]) -> bool {
    if out.len() > 255 * 32 {
        return false;
    }
    let mut t = [0u8; 32];
    let mut t_len = 0usize;
    let mut pos = 0usize;
    let mut counter = 1u8;

    while pos < out.len() {
        let mut msg = [0u8; 256];
        let mut mpos = 0usize;
        if t_len > 0 {
            if mpos + t_len > msg.len() {
                return false;
            }
            msg[mpos..mpos + t_len].copy_from_slice(&t[..t_len]);
            mpos += t_len;
        }
        if mpos + info.len() + 1 > msg.len() {
            return false;
        }
        msg[mpos..mpos + info.len()].copy_from_slice(info);
        mpos += info.len();
        msg[mpos] = counter;
        mpos += 1;

        t = hmac_sha256(prk, &msg[..mpos]);
        t_len = 32;
        let copy_n = 32.min(out.len() - pos);
        out[pos..pos + copy_n].copy_from_slice(&t[..copy_n]);
        pos += copy_n;
        counter = counter.wrapping_add(1);
    }
    true
}

/// TLS 1.3 HKDF-Expand-Label (RFC 8446 §7.1).
/// Prepends `"tls13 "` to `label`. Returns `false` if inputs exceed fixed stack bounds.
pub fn hkdf_expand_label(secret: &[u8; 32], label: &[u8], context: &[u8], out: &mut [u8]) -> bool {
    let prefix = b"tls13 ";
    let full_label_len = prefix.len() + label.len();
    if out.len() > u16::MAX as usize || full_label_len > 255 || context.len() > 255 {
        return false;
    }
    let total = 2 + 1 + full_label_len + 1 + context.len();
    if total > 220 {
        return false;
    }
    let mut info = [0u8; 220];
    let len_be = (out.len() as u16).to_be_bytes();
    info[0] = len_be[0];
    info[1] = len_be[1];
    info[2] = full_label_len as u8;
    let mut p = 3;
    info[p..p + prefix.len()].copy_from_slice(prefix);
    p += prefix.len();
    info[p..p + label.len()].copy_from_slice(label);
    p += label.len();
    info[p] = context.len() as u8;
    p += 1;
    info[p..p + context.len()].copy_from_slice(context);
    p += context.len();
    hkdf_expand(secret, &info[..p], out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex32(s: &str) -> [u8; 32] {
        let b = s.as_bytes();
        let mut out = [0u8; 32];
        for i in 0..32 {
            let hi = (b[i * 2] as char).to_digit(16).unwrap() as u8;
            let lo = (b[i * 2 + 1] as char).to_digit(16).unwrap() as u8;
            out[i] = (hi << 4) | lo;
        }
        out
    }

    #[test]
    fn test_fips_sha256_abc() {
        let got = sha256(b"abc");
        let exp = hex32("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(ct_eq(&got, &exp));
    }

    #[test]
    fn test_fips_sha256_multiblock_and_streaming() {
        // 0-byte empty vector
        assert!(ct_eq(
            &sha256(b""),
            &hex32("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
        ));

        // 56-byte (448-bit) exact two-block padding boundary (FIPS 180-4)
        let msg56 = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(msg56.len(), 56);
        assert!(ct_eq(
            &sha256(msg56),
            &hex32("248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"),
        ));

        // 112-byte (896-bit) multi-block vector (FIPS 180-4)
        let msg112 = b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu";
        assert_eq!(msg112.len(), 112);
        let exp112 = hex32("cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1");
        assert!(ct_eq(&sha256(msg112), &exp112));

        // 372-byte (5 full blocks + 52-byte tail) one-shot vs streaming chunk parity
        let mut msg372 = [0u8; 372];
        for (i, b) in msg372.iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(31).wrapping_add(7);
        }
        let oneshot = sha256(&msg372);
        for chunk_sz in [1usize, 17, 37, 64, 100] {
            let mut h = Sha256::new();
            for chunk in msg372.chunks(chunk_sz) {
                h.update(chunk);
            }
            assert!(ct_eq(&h.finalize(), &oneshot));
        }
    }

    #[test]
    fn test_rfc4231_hmac_sha256_tc2_and_tc6() {
        let got2 = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        let exp2 = hex32("5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        assert!(ct_eq(&got2, &exp2));

        let key6 = [0xaau8; 131];
        let got6 = hmac_sha256(&key6, b"Test Using Larger Than Block-Size Key - Hash Key First");
        let exp6 = hex32("60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54");
        assert!(ct_eq(&got6, &exp6));
    }

    #[test]
    fn test_rfc5869_hkdf_sha256_tc1() {
        let ikm = [0x0bu8; 22];
        let salt = [0x00u8, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c];
        let info = [0xf0u8, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9];
        let prk = hkdf_extract(&salt, &ikm);
        let exp_prk = hex32("077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5");
        assert!(ct_eq(&prk, &exp_prk));

        let mut okm = [0u8; 42];
        assert!(hkdf_expand(&prk, &info, &mut okm));
        let exp_okm: [u8; 42] = [
            0x3c, 0xb2, 0x5f, 0x25, 0xfa, 0xac, 0xd5, 0x7a, 0x90, 0x43, 0x4f, 0x64, 0xd0, 0x36,
            0x2f, 0x2a, 0x2d, 0x2d, 0x0a, 0x90, 0xcf, 0x1a, 0x5a, 0x4c, 0x5d, 0xb0, 0x2d, 0x56,
            0xec, 0xc4, 0xc5, 0xbf, 0x34, 0x00, 0x72, 0x08, 0xd5, 0xb8, 0x87, 0x18, 0x58, 0x65,
        ];
        assert!(ct_eq(&okm, &exp_okm));
    }

    #[test]
    fn test_tls13_hkdf_expand_label_smoke_and_ct_eq() {
        let secret = hkdf_extract(&[], &[0u8; 32]);
        let mut key = [0u8; 16];
        assert!(hkdf_expand_label(&secret, b"key", &[], &mut key));
        let mut key2 = [0u8; 16];
        assert!(hkdf_expand_label(&secret, b"iv", &[], &mut key2));
        assert!(!ct_eq(&key, &key2));
        assert!(!ct_eq(&key[..8], &key[..16]));
    }
}
