#![no_std]

pub const OS_NAME: &str = "Traksha OS";
pub const KERNEL_CODENAME: &str = "TSOS";
pub const DEVELOPER: &str = "Tattvashila Labs";
pub const ATTRIBUTION_BANNER: &str = "Traksha OS (TSOS) — Developed by Tattvashila Labs";
pub const VERSION: &str = "8.0.76";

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
    is_valid_semver("8.0.76")
        && is_valid_semver("12.0.0")
        && !is_valid_semver("8.0")
        && !is_valid_semver("v8.0.76")
        && !is_valid_semver("8.0.a")
        && attribution_intact(TSOS_CANONICAL_ATTRIBUTION)
        && !attribution_intact("Generic OS")
}
