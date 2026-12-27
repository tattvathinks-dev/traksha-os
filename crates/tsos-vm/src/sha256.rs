//! Clean-room FIPS 180-4 SHA-256 (zero-alloc, #![no_std]).

pub use tsos_identity::crypto::sha256;

pub fn to_hex(digest: &[u8; 32], out: &mut [u8; 64]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (i, &b) in digest.iter().enumerate() {
        out[i * 2] = HEX[(b >> 4) as usize];
        out[i * 2 + 1] = HEX[(b & 0x0f) as usize];
    }
}

pub fn self_test() -> bool {
    const EXPECTED_ABC: [u8; 32] = [
        0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea,
        0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22, 0x23,
        0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c,
        0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00, 0x15, 0xad,
    ];
    sha256(b"abc") == EXPECTED_ABC
}

pub const HASH_CALC: &str = "bdfc6e7c8cc097e01f2228584bef3dfcc03dac19e2abbdb94c144900d345a8b3";
pub const HASH_ADAPT: &str = "7b8edd834144e4fbe683804d76a893c39decb221309521045a9ed69e8a770e84";
pub const HASH_SYSINFO: &str = "0526d0e18ea19dfaad9d79166bec1e18d6221ef6b1830385fe9bf67022ed5f96";

pub fn verify_bytes(data: &[u8], expected_hex: &str) -> bool {
    let d = sha256(data);
    let mut hex = [0u8; 64];
    to_hex(&d, &mut hex);
    core::str::from_utf8(&hex).map(|h| h == expected_hex).unwrap_or(false)
}
