//! Clean-room `#![no_std]` TLS 1.3 Handshake Codec & Finished Verifier (RFC 8446 §4.1, §4.4.4).
//! Cipher suite: `TLS_CHACHA20_POLY1305_SHA256` (0x1303) over `x25519` (0x001d).
//! Developed by Tattvashila Labs — Zero GPL, zero heap allocation.

use crate::crypto::{ct_eq, hkdf_expand_label, hmac_sha256};
use crate::tls13::TLS13_CHACHA20_POLY1305_SHA256;

pub const TLS_CONTENT_HANDSHAKE: u8 = 22;
pub const TLS_HS_CLIENT_HELLO: u8 = 1;
pub const TLS_HS_SERVER_HELLO: u8 = 2;
pub const TLS_HS_FINISHED: u8 = 20;

pub const TLS_VERSION_1_2: u16 = 0x0303;
pub const TLS_VERSION_1_3: u16 = 0x0304;
pub const TLS_GROUP_X25519: u16 = 0x001d;
pub const TLS_SIG_ED25519: u16 = 0x0807;

const EXT_SERVER_NAME: u16 = 0x0000;
const EXT_SUPPORTED_GROUPS: u16 = 0x000a;
const EXT_SIG_ALGS: u16 = 0x000d;
const EXT_SUPPORTED_VERSIONS: u16 = 0x002b;
const EXT_KEY_SHARE: u16 = 0x0033;

#[derive(Clone, Copy, Debug)]
pub struct ServerHello {
    pub random: [u8; 32],
    pub cipher_suite: u16,
    pub selected_version: u16,
    pub server_x25519_pub: [u8; 32],
}

#[inline]
fn put_u8(buf: &mut [u8], pos: &mut usize, v: u8) -> Option<()> {
    if *pos >= buf.len() {
        return None;
    }
    buf[*pos] = v;
    *pos += 1;
    Some(())
}

#[inline]
fn put_u16(buf: &mut [u8], pos: &mut usize, v: u16) -> Option<()> {
    let b = v.to_be_bytes();
    put_bytes(buf, pos, &b)
}

#[inline]
fn put_bytes(buf: &mut [u8], pos: &mut usize, src: &[u8]) -> Option<()> {
    let end = pos.checked_add(src.len())?;
    if end > buf.len() {
        return None;
    }
    buf[*pos..end].copy_from_slice(src);
    *pos = end;
    Some(())
}

/// Encodes a complete TLS 1.3 `ClientHello` handshake record (`TLSPlaintext`).
/// Returns total wire bytes written to `out`.
pub fn encode_client_hello(
    client_random: &[u8; 32],
    x25519_pub: &[u8; 32],
    sni_host: &str,
    out: &mut [u8],
) -> Option<usize> {
    let host_bytes = sni_host.as_bytes();
    if host_bytes.is_empty() || host_bytes.len() > 128 {
        return None;
    }

    let mut p = 0usize;
    // Reserve 5B record header + 4B handshake header
    put_bytes(out, &mut p, &[0u8; 9])?;

    // legacy_version = TLS 1.2 (0x0303)
    put_u16(out, &mut p, TLS_VERSION_1_2)?;
    // random (32B)
    put_bytes(out, &mut p, client_random)?;
    // legacy_session_id (empty)
    put_u8(out, &mut p, 0)?;
    // cipher_suites: [TLS_CHACHA20_POLY1305_SHA256]
    put_u16(out, &mut p, 2)?;
    put_u16(out, &mut p, TLS13_CHACHA20_POLY1305_SHA256)?;
    // legacy_compression_methods: [null]
    put_u8(out, &mut p, 1)?;
    put_u8(out, &mut p, 0)?;

    // Extensions length placeholder
    let ext_len_pos = p;
    put_u16(out, &mut p, 0)?;
    let ext_start = p;

    // 1. server_name (SNI)
    let sni_name_len = host_bytes.len() as u16;
    let sni_list_len = 1 + 2 + sni_name_len;
    put_u16(out, &mut p, EXT_SERVER_NAME)?;
    put_u16(out, &mut p, 2 + sni_list_len)?;
    put_u16(out, &mut p, sni_list_len)?;
    put_u8(out, &mut p, 0)?; // host_name
    put_u16(out, &mut p, sni_name_len)?;
    put_bytes(out, &mut p, host_bytes)?;

    // 2. supported_groups: [x25519]
    put_u16(out, &mut p, EXT_SUPPORTED_GROUPS)?;
    put_u16(out, &mut p, 4)?;
    put_u16(out, &mut p, 2)?;
    put_u16(out, &mut p, TLS_GROUP_X25519)?;

    // 3. signature_algorithms: ed25519 + ECDSA P-256/P-384 + RSA-PSS SHA-256/384/512
    put_u16(out, &mut p, EXT_SIG_ALGS)?;
    put_u16(out, &mut p, 14)?;
    put_u16(out, &mut p, 12)?;
    put_u16(out, &mut p, TLS_SIG_ED25519)?;
    put_u16(out, &mut p, 0x0403)?; // ecdsa_secp256r1_sha256
    put_u16(out, &mut p, 0x0503)?; // ecdsa_secp384r1_sha384
    put_u16(out, &mut p, 0x0804)?; // rsa_pss_rsae_sha256
    put_u16(out, &mut p, 0x0805)?; // rsa_pss_rsae_sha384
    put_u16(out, &mut p, 0x0806)?; // rsa_pss_rsae_sha512

    // 4. supported_versions: [TLS 1.3]
    put_u16(out, &mut p, EXT_SUPPORTED_VERSIONS)?;
    put_u16(out, &mut p, 3)?;
    put_u8(out, &mut p, 2)?;
    put_u16(out, &mut p, TLS_VERSION_1_3)?;

    // 5. key_share: [x25519, 32B]
    put_u16(out, &mut p, EXT_KEY_SHARE)?;
    put_u16(out, &mut p, 2 + 2 + 2 + 32)?;
    put_u16(out, &mut p, 2 + 2 + 32)?;
    put_u16(out, &mut p, TLS_GROUP_X25519)?;
    put_u16(out, &mut p, 32)?;
    put_bytes(out, &mut p, x25519_pub)?;

    let ext_len = (p - ext_start) as u16;
    out[ext_len_pos..ext_len_pos + 2].copy_from_slice(&ext_len.to_be_bytes());

    let hs_body_len = p - 9;
    let rec_len = (4 + hs_body_len) as u16;

    // Record header (legacy TLS 1.0 = 0x0301 for middlebox compatibility per RFC 8446 §5.1)
    out[0] = TLS_CONTENT_HANDSHAKE;
    out[1] = 0x03;
    out[2] = 0x01;
    out[3..5].copy_from_slice(&rec_len.to_be_bytes());

    // Handshake header
    out[5] = TLS_HS_CLIENT_HELLO;
    out[6] = ((hs_body_len >> 16) & 0xff) as u8;
    out[7] = ((hs_body_len >> 8) & 0xff) as u8;
    out[8] = (hs_body_len & 0xff) as u8;

    Some(p)
}

/// Parses a TLS 1.3 `ServerHello` handshake message (without the 5-byte record header).
/// Enforces `TLS_VERSION_1_3`, `TLS_CHACHA20_POLY1305_SHA256`, and `x25519` key share.
pub fn parse_server_hello(hs_msg: &[u8]) -> Option<ServerHello> {
    if hs_msg.len() < 4 + 2 + 32 + 1 + 2 + 1 + 2 {
        return None;
    }
    if hs_msg[0] != TLS_HS_SERVER_HELLO {
        return None;
    }
    let body_len = ((hs_msg[1] as usize) << 16) | ((hs_msg[2] as usize) << 8) | (hs_msg[3] as usize);
    if hs_msg.len() < 4 + body_len {
        return None;
    }
    let body = &hs_msg[4..4 + body_len];
    let mut p = 0usize;

    let legacy_ver = u16::from_be_bytes([body[p], body[p + 1]]);
    if legacy_ver != TLS_VERSION_1_2 {
        return None;
    }
    p += 2;

    let mut random = [0u8; 32];
    random.copy_from_slice(&body[p..p + 32]);
    p += 32;

    let sid_len = body[p] as usize;
    p += 1;
    if p + sid_len + 3 + 2 > body.len() {
        return None;
    }
    p += sid_len;

    let cipher_suite = u16::from_be_bytes([body[p], body[p + 1]]);
    p += 2;
    if cipher_suite != TLS13_CHACHA20_POLY1305_SHA256 {
        return None;
    }

    let comp = body[p];
    p += 1;
    if comp != 0 {
        return None;
    }

    let ext_total = u16::from_be_bytes([body[p], body[p + 1]]) as usize;
    p += 2;
    if p + ext_total > body.len() {
        return None;
    }
    let ext_end = p + ext_total;

    let mut selected_version: Option<u16> = None;
    let mut server_x25519_pub: Option<[u8; 32]> = None;

    while p + 4 <= ext_end {
        let etype = u16::from_be_bytes([body[p], body[p + 1]]);
        let elen = u16::from_be_bytes([body[p + 2], body[p + 3]]) as usize;
        p += 4;
        if p + elen > ext_end {
            return None;
        }
        let edata = &body[p..p + elen];
        p += elen;

        match etype {
            EXT_SUPPORTED_VERSIONS => {
                if edata.len() != 2 {
                    return None;
                }
                selected_version = Some(u16::from_be_bytes([edata[0], edata[1]]));
            }
            EXT_KEY_SHARE => {
                if edata.len() != 2 + 2 + 32 {
                    return None;
                }
                let grp = u16::from_be_bytes([edata[0], edata[1]]);
                let klen = u16::from_be_bytes([edata[2], edata[3]]) as usize;
                if grp != TLS_GROUP_X25519 || klen != 32 {
                    return None;
                }
                let mut pk = [0u8; 32];
                pk.copy_from_slice(&edata[4..36]);
                server_x25519_pub = Some(pk);
            }
            _ => {}
        }
    }

    let ver = selected_version?;
    if ver != TLS_VERSION_1_3 {
        return None;
    }
    Some(ServerHello {
        random,
        cipher_suite,
        selected_version: ver,
        server_x25519_pub: server_x25519_pub?,
    })
}

/// Extracts the leaf X.509 DER certificate from an RFC 8446 §4.4.2 `Certificate` handshake message.
pub fn extract_leaf_cert_from_hs(cert_hs_msg: &[u8]) -> Option<&[u8]> {
    if cert_hs_msg.len() < 8 || cert_hs_msg[0] != 0x0b {
        return None;
    }
    let body_len = ((cert_hs_msg[1] as usize) << 16)
        | ((cert_hs_msg[2] as usize) << 8)
        | (cert_hs_msg[3] as usize);
    if cert_hs_msg.len() < 4 + body_len || body_len < 4 {
        return None;
    }
    let mut p = 4usize;
    let ctx_len = cert_hs_msg[p] as usize;
    p += 1;
    if p + ctx_len + 3 > 4 + body_len {
        return None;
    }
    p += ctx_len;
    let list_len = ((cert_hs_msg[p] as usize) << 16)
        | ((cert_hs_msg[p + 1] as usize) << 8)
        | (cert_hs_msg[p + 2] as usize);
    p += 3;
    if list_len < 3 || p + list_len > 4 + body_len {
        return None;
    }
    let cert_len = ((cert_hs_msg[p] as usize) << 16)
        | ((cert_hs_msg[p + 1] as usize) << 8)
        | (cert_hs_msg[p + 2] as usize);
    p += 3;
    if cert_len == 0 || p + cert_len > 4 + body_len {
        return None;
    }
    Some(&cert_hs_msg[p..p + cert_len])
}

/// Constant-time SHA-256 certificate pin verification for RFC 8446 `Certificate` handshake messages.
pub fn verify_leaf_cert_sha256_pin(cert_hs_msg: &[u8], expected_sha256: &[u8; 32]) -> bool {
    match extract_leaf_cert_from_hs(cert_hs_msg) {
        Some(der) => {
            let digest = crate::crypto::sha256(der);
            ct_eq(&digest, expected_sha256)
        }
        None => false,
    }
}

/// RFC 8446 §4.4.4 `Finished` verify_data computation.
pub fn compute_finished_verify_data(
    traffic_secret: &[u8; 32],
    transcript_hash: &[u8; 32],
) -> [u8; 32] {
    let mut finished_key = [0u8; 32];
    let ok = hkdf_expand_label(traffic_secret, b"finished", &[], &mut finished_key);
    debug_assert!(ok);
    hmac_sha256(&finished_key, transcript_hash)
}

/// Constant-time verification of a peer's TLS 1.3 `Finished` verify_data.
pub fn verify_finished(
    traffic_secret: &[u8; 32],
    transcript_hash: &[u8; 32],
    received_verify_data: &[u8; 32],
) -> bool {
    let expected = compute_finished_verify_data(traffic_secret, transcript_hash);
    ct_eq(&expected, received_verify_data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::sha256;
    use crate::tls13::KeySchedule;
    use crate::x25519::{x25519, x25519_public};

    fn build_mock_server_hello(
        random: &[u8; 32],
        cipher: u16,
        ver: u16,
        srv_pub: &[u8; 32],
        out: &mut [u8],
    ) -> usize {
        let mut p = 0usize;
        put_bytes(out, &mut p, &[TLS_HS_SERVER_HELLO, 0, 0, 0]).unwrap();
        put_u16(out, &mut p, TLS_VERSION_1_2).unwrap();
        put_bytes(out, &mut p, random).unwrap();
        put_u8(out, &mut p, 0).unwrap();
        put_u16(out, &mut p, cipher).unwrap();
        put_u8(out, &mut p, 0).unwrap();
        let ext_len_pos = p;
        put_u16(out, &mut p, 0).unwrap();
        let ext_start = p;

        put_u16(out, &mut p, EXT_SUPPORTED_VERSIONS).unwrap();
        put_u16(out, &mut p, 2).unwrap();
        put_u16(out, &mut p, ver).unwrap();

        put_u16(out, &mut p, EXT_KEY_SHARE).unwrap();
        put_u16(out, &mut p, 36).unwrap();
        put_u16(out, &mut p, TLS_GROUP_X25519).unwrap();
        put_u16(out, &mut p, 32).unwrap();
        put_bytes(out, &mut p, srv_pub).unwrap();

        let elen = (p - ext_start) as u16;
        out[ext_len_pos..ext_len_pos + 2].copy_from_slice(&elen.to_be_bytes());
        let blen = p - 4;
        out[1] = ((blen >> 16) & 0xff) as u8;
        out[2] = ((blen >> 8) & 0xff) as u8;
        out[3] = (blen & 0xff) as u8;
        p
    }

    #[test]
    fn test_tls13_client_server_hello_and_finished_roundtrip() {
        let c_sk = [0x31u8; 32];
        let s_sk = [0x42u8; 32];
        let c_pk = x25519_public(&c_sk);
        let s_pk = x25519_public(&s_sk);
        let c_rnd = [0xa1u8; 32];
        let s_rnd = [0xb2u8; 32];

        let mut ch_rec = [0u8; 256];
        let ch_len = encode_client_hello(&c_rnd, &c_pk, "exam.local", &mut ch_rec).unwrap();
        assert_eq!(ch_rec[0], TLS_CONTENT_HANDSHAKE);
        assert_eq!(ch_rec[5], TLS_HS_CLIENT_HELLO);
        let ch_hs = &ch_rec[5..ch_len];

        let mut sh_buf = [0u8; 160];
        let sh_len = build_mock_server_hello(
            &s_rnd,
            TLS13_CHACHA20_POLY1305_SHA256,
            TLS_VERSION_1_3,
            &s_pk,
            &mut sh_buf,
        );
        let sh = parse_server_hello(&sh_buf[..sh_len]).unwrap();
        assert_eq!(sh.cipher_suite, TLS13_CHACHA20_POLY1305_SHA256);
        assert_eq!(sh.selected_version, TLS_VERSION_1_3);
        assert!(ct_eq(&sh.random, &s_rnd));
        assert!(ct_eq(&sh.server_x25519_pub, &s_pk));

        // Reject downgrade to TLS 1.2 or wrong cipher
        let bad_ver_len = build_mock_server_hello(&s_rnd, TLS13_CHACHA20_POLY1305_SHA256, TLS_VERSION_1_2, &s_pk, &mut sh_buf);
        assert!(parse_server_hello(&sh_buf[..bad_ver_len]).is_none());
        let bad_cs_len = build_mock_server_hello(&s_rnd, 0x1301, TLS_VERSION_1_3, &s_pk, &mut sh_buf);
        assert!(parse_server_hello(&sh_buf[..bad_cs_len]).is_none());

        // Derive shared secret & verify Finished MAC
        let ss_c = x25519(&c_sk, &sh.server_x25519_pub);
        let ss_s = x25519(&s_sk, &c_pk);
        let ks_c = KeySchedule::from_ecdhe(&ss_c);
        let ks_s = KeySchedule::from_ecdhe(&ss_s);

        let mut transcript = [0u8; 512];
        transcript[..ch_hs.len()].copy_from_slice(ch_hs);
        transcript[ch_hs.len()..ch_hs.len() + sh_len].copy_from_slice(&sh_buf[..sh_len]);
        let th = sha256(&transcript[..ch_hs.len() + sh_len]);

        let s_hs = ks_s.server_handshake_secret(&th);
        let c_hs = ks_c.server_handshake_secret(&th);
        let vd = compute_finished_verify_data(&s_hs, &th);
        assert!(verify_finished(&c_hs, &th, &vd));

        let mut bad_vd = vd;
        bad_vd[0] ^= 0x80;
        assert!(!verify_finished(&c_hs, &th, &bad_vd));
    }
}
