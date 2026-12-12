#![no_std]

pub const OS_NAME: &str = "Traksha OS";
pub const KERNEL_CODENAME: &str = "TSOS";
pub const DEVELOPER: &str = "Tattvashila Labs";
pub const ATTRIBUTION_BANNER: &str = "Traksha OS (TSOS) — Developed by Tattvashila Labs";
pub const VERSION: &str = "0.3.0-alpha";

#[repr(C)]
pub struct SysInfo {
    pub attribution: &'static str,
    pub version: &'static str,
    pub arch: &'static str,
    pub mode: &'static str,
    pub usable_ram_mib: u64,
    pub cpu_count: u64,
}
