#![no_std]

pub const OS_NAME: &str = "Traksha OS";
pub const KERNEL_CODENAME: &str = "TSOS";
pub const DEVELOPER: &str = "Tattvashila Labs";
pub const ATTRIBUTION_BANNER: &str = "Traksha OS (TSOS) — Developed by Tattvashila Labs";
pub const VERSION: &str = "8.0.86";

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
    is_valid_semver("8.0.86")
        && is_valid_semver("12.0.0")
        && !is_valid_semver("8.0")
        && !is_valid_semver("v8.0.86")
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
