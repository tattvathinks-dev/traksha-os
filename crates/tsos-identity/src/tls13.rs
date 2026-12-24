//! Clean-room `#![no_std]` TLS 1.3 Key Schedule & Record Layer (RFC 8446 §5, §7.1).
//! Cipher suite: `TLS_CHACHA20_POLY1305_SHA256` (0x1303).
//! Developed by Tattvashila Labs — Zero GPL, zero heap allocation.

use crate::chacha20_poly1305::{aead_open, aead_seal};
use crate::crypto::{hkdf_expand_label, hkdf_extract, sha256};

pub const TLS13_CHACHA20_POLY1305_SHA256: u16 = 0x1303;
pub const TLS_CONTENT_APPLICATION_DATA: u8 = 23;
pub const TLS_LEGACY_VERSION: [u8; 2] = [0x03, 0x03];
pub const TLS_TAG_LEN: usize = 16;

/// Empty transcript SHA-256 digest `Hash("")`.
#[inline]
pub fn empty_transcript_hash() -> [u8; 32] {
    sha256(b"")
}

/// RFC 8446 §7.1 `Derive-Secret(Secret, Label, Messages)`.
/// `transcript_hash` is `Hash(Messages)`.
pub fn derive_secret(secret: &[u8; 32], label: &[u8], transcript_hash: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let ok = hkdf_expand_label(secret, label, transcript_hash, &mut out);
    debug_assert!(ok);
    out
}

/// RFC 8446 §7.1 TLS 1.3 traffic key + IV derivation for ChaCha20-Poly1305.
#[derive(Clone, Copy)]
pub struct TrafficKeys {
    pub key: [u8; 32],
    pub iv: [u8; 12],
}

pub fn derive_traffic_keys(traffic_secret: &[u8; 32]) -> TrafficKeys {
    let mut key = [0u8; 32];
    let mut iv = [0u8; 12];
    let ok_k = hkdf_expand_label(traffic_secret, b"key", &[], &mut key);
    let ok_i = hkdf_expand_label(traffic_secret, b"iv", &[], &mut iv);
    debug_assert!(ok_k && ok_i);
    TrafficKeys { key, iv }
}

/// RFC 8446 §7.1 handshake & application traffic secrets derived from an X25519 shared secret.
pub struct KeySchedule {
    pub early_secret: [u8; 32],
    pub handshake_secret: [u8; 32],
    pub master_secret: [u8; 32],
}

impl KeySchedule {
    pub fn from_ecdhe(shared_secret: &[u8; 32]) -> Self {
        let zeros = [0u8; 32];
        let early_secret = hkdf_extract(&zeros, &zeros);
        let derived_early = derive_secret(&early_secret, b"derived", &empty_transcript_hash());
        let handshake_secret = hkdf_extract(&derived_early, shared_secret);
        let derived_hs = derive_secret(&handshake_secret, b"derived", &empty_transcript_hash());
        let master_secret = hkdf_extract(&derived_hs, &zeros);
        Self {
            early_secret,
            handshake_secret,
            master_secret,
        }
    }

    pub fn client_handshake_secret(&self, ch_sh_hash: &[u8; 32]) -> [u8; 32] {
        derive_secret(&self.handshake_secret, b"c hs traffic", ch_sh_hash)
    }

    pub fn server_handshake_secret(&self, ch_sh_hash: &[u8; 32]) -> [u8; 32] {
        derive_secret(&self.handshake_secret, b"s hs traffic", ch_sh_hash)
    }

    pub fn client_app_secret(&self, finished_hash: &[u8; 32]) -> [u8; 32] {
        derive_secret(&self.master_secret, b"c ap traffic", finished_hash)
    }

    pub fn server_app_secret(&self, finished_hash: &[u8; 32]) -> [u8; 32] {
        derive_secret(&self.master_secret, b"s ap traffic", finished_hash)
    }
}

/// RFC 8446 §5.2–5.3 stateful TLS 1.3 record cipher with monotonic sequence counter.
pub struct TlsRecordCipher {
    keys: TrafficKeys,
    seq: u64,
}

impl TlsRecordCipher {
    pub fn new(traffic_secret: &[u8; 32]) -> Self {
        Self {
            keys: derive_traffic_keys(traffic_secret),
            seq: 0,
        }
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    fn nonce(&self) -> [u8; 12] {
        let mut n = self.keys.iv;
        let seq_be = self.seq.to_be_bytes();
        for i in 0..8 {
            n[4 + i] ^= seq_be[i];
        }
        n
    }

    fn record_header(payload_len_with_tag: usize) -> [u8; 5] {
        let len_be = (payload_len_with_tag as u16).to_be_bytes();
        [
            TLS_CONTENT_APPLICATION_DATA,
            TLS_LEGACY_VERSION[0],
            TLS_LEGACY_VERSION[1],
            len_be[0],
            len_be[1],
        ]
    }

    /// Seals `plaintext` + `inner_type` into `out` as a complete `TLSCiphertext` record.
    /// Returns total wire bytes written (`5 + plaintext.len() + 1 + 16`), or `None` if `out` is too small or seq exhausted.
    pub fn seal_record(&mut self, inner_type: u8, plaintext: &[u8], out: &mut [u8]) -> Option<usize> {
        let inner_len = plaintext.len().checked_add(1)?;
        let enc_len = inner_len.checked_add(TLS_TAG_LEN)?;
        if enc_len > u16::MAX as usize || self.seq == u64::MAX {
            return None;
        }
        let total = 5usize.checked_add(enc_len)?;
        if out.len() < total {
            return None;
        }

        let hdr = Self::record_header(enc_len);
        out[..5].copy_from_slice(&hdr);
        out[5..5 + plaintext.len()].copy_from_slice(plaintext);
        out[5 + plaintext.len()] = inner_type;

        let nonce = self.nonce();
        let tag = aead_seal(&self.keys.key, &nonce, &hdr, &mut out[5..5 + inner_len]);
        out[5 + inner_len..total].copy_from_slice(&tag);
        self.seq += 1;
        Some(total)
    }

    /// Opens a `TLSCiphertext` record in place from `record`, verifying header AAD and Poly1305 tag.
    /// Returns `Some((inner_type, plaintext_len))` where plaintext occupies `record[5..5 + plaintext_len]`.
    pub fn open_record(&mut self, record: &mut [u8]) -> Option<(u8, usize)> {
        if record.len() < 5 + 1 + TLS_TAG_LEN || self.seq == u64::MAX {
            return None;
        }
        let enc_len = u16::from_be_bytes([record[3], record[4]]) as usize;
        if record[0] != TLS_CONTENT_APPLICATION_DATA
            || record[1] != TLS_LEGACY_VERSION[0]
            || record[2] != TLS_LEGACY_VERSION[1]
            || record.len() != 5 + enc_len
            || enc_len < 1 + TLS_TAG_LEN
        {
            return None;
        }

        let hdr = [record[0], record[1], record[2], record[3], record[4]];
        let inner_len = enc_len - TLS_TAG_LEN;
        let mut tag = [0u8; TLS_TAG_LEN];
        tag.copy_from_slice(&record[5 + inner_len..5 + enc_len]);

        let nonce = self.nonce();
        if !aead_open(&self.keys.key, &nonce, &hdr, &mut record[5..5 + inner_len], &tag) {
            return None;
        }
        self.seq += 1;

        let inner_type = record[5 + inner_len - 1];
        Some((inner_type, inner_len - 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::ct_eq;
    use crate::x25519::{x25519, x25519_public};

    #[test]
    fn test_tls13_end_to_end_ecdhe_record_seal_open() {
        let client_sk = [0x11u8; 32];
        let server_sk = [0x22u8; 32];
        let client_pk = x25519_public(&client_sk);
        let server_pk = x25519_public(&server_sk);

        let ss_c = x25519(&client_sk, &server_pk);
        let ss_s = x25519(&server_sk, &client_pk);
        assert!(ct_eq(&ss_c, &ss_s));

        let ks_c = KeySchedule::from_ecdhe(&ss_c);
        let ks_s = KeySchedule::from_ecdhe(&ss_s);
        let transcript = sha256(b"TSOS-ExamVault-TLS13-Transcript");

        let c_app = ks_c.client_app_secret(&transcript);
        let s_app = ks_s.client_app_secret(&transcript);
        assert!(ct_eq(&c_app, &s_app));

        let mut tx = TlsRecordCipher::new(&c_app);
        let mut rx = TlsRecordCipher::new(&s_app);

        let msg = b"GET /exam.txt?student=TSOS-01 HTTP/1.1\r\nHost: exam.local\r\n\r\n";
        let mut wire = [0u8; 128];
        let wire_len = tx.seal_record(TLS_CONTENT_APPLICATION_DATA, msg, &mut wire).unwrap();
        assert_eq!(wire_len, 5 + msg.len() + 1 + TLS_TAG_LEN);
        assert_eq!(tx.seq(), 1);

        // Replay / tampered record must fail without advancing rx.seq
        let mut tampered = wire;
        tampered[10] ^= 0x01;
        assert!(rx.open_record(&mut tampered[..wire_len]).is_none());
        assert_eq!(rx.seq(), 0);

        // Authentic record opens cleanly and advances seq
        let (ct, pt_len) = rx.open_record(&mut wire[..wire_len]).unwrap();
        assert_eq!(ct, TLS_CONTENT_APPLICATION_DATA);
        assert!(ct_eq(&wire[5..5 + pt_len], msg));
        assert_eq!(rx.seq(), 1);

        // Replaying the already-accepted record fails (nonce seq mismatch)
        let msg2 = b"SUBMIT OK";
        let mut wire2 = [0u8; 64];
        let wire2_len = tx.seal_record(TLS_CONTENT_APPLICATION_DATA, msg2, &mut wire2).unwrap();
        let mut replay = wire2;
        assert!(rx.open_record(&mut replay[..wire2_len]).is_some());
        assert!(rx.open_record(&mut wire2[..wire2_len]).is_none());
    }
}
