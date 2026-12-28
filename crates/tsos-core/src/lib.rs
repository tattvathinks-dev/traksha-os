#![no_std]

pub mod theme;
pub mod tiles;
pub mod ai_engine;

use core::fmt::Write;
use tsos_identity::{ATTRIBUTION_BANNER, VERSION};
use tsos_vm::{self, VmContext, APP_ADAPT, APP_CALC, APP_SYSINFO, CAP_LOG, CAP_MATH, CAP_SYSINFO};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BootMode {
    Embedded,
    ComputeStandard,
    ComputeFullParallel,
}

impl BootMode {
    pub fn as_str(self) -> &'static str {
        match self {
            BootMode::Embedded => "EMBEDDED MODE (Low-Resource / Single-Core)",
            BootMode::ComputeStandard => "COMPUTE MODE (Standard SMP)",
            BootMode::ComputeFullParallel => "COMPUTE MODE (Full Parallel 8G+ Tier)",
        }
    }
}

pub fn select_boot_mode(usable_ram_mib: u64, cpu_count: u64) -> BootMode {
    match tsos_identity::SharedBootMode::classify(usable_ram_mib, cpu_count) {
        tsos_identity::SharedBootMode::Embedded => BootMode::Embedded,
        tsos_identity::SharedBootMode::Compute if usable_ram_mib >= 7680 => BootMode::ComputeFullParallel,
        tsos_identity::SharedBootMode::Compute => BootMode::ComputeStandard,
    }
}

pub struct DeviceInfo {
    pub arch: &'static str,
    pub firmware: &'static str,
    pub usable_ram_mib: u64,
    pub cpu_count: u64,
    pub mode: BootMode,
}

fn read_be_u32(addr: usize) -> u32 {
    let p = addr as *const u8;
    unsafe { u32::from_be_bytes([*p, *p.add(1), *p.add(2), *p.add(3)]) }
}

fn read_be_u64(addr: usize) -> u64 {
    let p = addr as *const u8;
    unsafe {
        u64::from_be_bytes([
            *p, *p.add(1), *p.add(2), *p.add(3),
            *p.add(4), *p.add(5), *p.add(6), *p.add(7),
        ])
    }
}

fn align4(val: usize) -> usize {
    (val + 3) & !3
}

unsafe fn cstr_at(mut ptr: usize) -> &'static str {
    let start = ptr;
    while *(ptr as *const u8) != 0 {
        ptr += 1;
    }
    let slice = core::slice::from_raw_parts(start as *const u8, ptr - start);
    core::str::from_utf8(slice).unwrap_or("")
}

/// Shared Flattened Device Tree (DTB) parser for both RISC-V 64 and ARM64.
pub fn parse_dtb(dtb_ptr: usize) -> (u64, u64) {
    if dtb_ptr == 0 || read_be_u32(dtb_ptr) != 0xd00d_feed {
        return (128, 1);
    }

    let off_struct = read_be_u32(dtb_ptr + 8) as usize;
    let off_strings = read_be_u32(dtb_ptr + 12) as usize;
    let mut cur = dtb_ptr + off_struct;
    let strings_base = dtb_ptr + off_strings;

    let mut ram_bytes: u64 = 0;
    let mut cpu_count: u64 = 0;
    let mut in_memory_node = false;

    loop {
        let token = read_be_u32(cur);
        cur += 4;
        match token {
            1 => {
                let name = unsafe { cstr_at(cur) };
                cur = align4(cur + name.len() + 1);
                in_memory_node = name.starts_with("memory@") || name == "memory";
                if name.starts_with("cpu@") {
                    cpu_count += 1;
                }
            }
            2 => {
                in_memory_node = false;
            }
            3 => {
                let len = read_be_u32(cur) as usize;
                let nameoff = read_be_u32(cur + 4) as usize;
                cur += 8;
                let prop_name = unsafe { cstr_at(strings_base + nameoff) };
                if in_memory_node && prop_name == "reg" && len >= 16 {
                    ram_bytes = ram_bytes.saturating_add(read_be_u64(cur + 8));
                }
                cur = align4(cur + len);
            }
            4 => {}
            9 => break,
            _ => break,
        }
    }

    let ram_mib = if ram_bytes > 0 { ram_bytes / (1024 * 1024) } else { 128 };
    let cpus = if cpu_count > 0 { cpu_count } else { 1 };
    (ram_mib, cpus)
}

pub fn print_boot_banner<W: Write>(w: &mut W, info: &DeviceInfo) {
    let _ = writeln!(w, "============================================================");
    let _ = writeln!(w, "{}", ATTRIBUTION_BANNER);
    let _ = writeln!(w, "[TSOS-BOOT] Kernel Version : {}", VERSION);
    let _ = writeln!(w, "[TSOS-BOOT] Architecture   : {} ({})", info.arch, info.firmware);
    let _ = writeln!(w, "[TSOS-HW]   Usable RAM     : {} MiB | Cores: {}", info.usable_ram_mib, info.cpu_count);
    let _ = writeln!(w, "[TSOS-MODE] Active Policy  : {}", info.mode.as_str());
    let _ = writeln!(w, "============================================================");
}

/// Shared universal command loop for any architecture with a console writer + byte reader.
pub fn run_universal_shell<W, R, H>(w: &mut W, mut read_byte: R, mut halt: H, info: &DeviceInfo) -> !
where
    W: Write,
    R: FnMut() -> u8,
    H: FnMut() -> !,
{
    let _ = writeln!(w, "\n[TSOS-CORE] Universal Shell ready on {}. Type 'help'.", info.arch);
    let mut buf = [0u8; 96];

    loop {
        let _ = write!(w, "tsos> ");
        let mut len = 0usize;

        loop {
            let b = read_byte();
            match b {
                b'\r' | b'\n' => {
                    let _ = writeln!(w);
                    break;
                }
                0x08 | 0x7F => {
                    if len > 0 {
                        len -= 1;
                        let _ = write!(w, "\x08 \x08");
                    }
                }
                0x20..=0x7E => {
                    if len < buf.len() {
                        buf[len] = b;
                        len += 1;
                        if let Ok(ch) = core::str::from_utf8(&buf[len - 1..len]) {
                            let _ = write!(w, "{}", ch);
                        }
                    }
                }
                _ => {}
            }
        }

        let cmd = core::str::from_utf8(&buf[..len]).unwrap_or("").trim();
        if cmd.is_empty() {
            continue;
        }

        match cmd {
            "help" => {
                let _ = writeln!(w, "Commands: sysinfo | mode | arch | apps | run <calc|adapt|sysinfo> | about | clear | halt");
            }
            "sysinfo" => {
                let _ = writeln!(w, "Identity : {}", ATTRIBUTION_BANNER);
                let _ = writeln!(w, "Version  : {} | Arch: {} ({})", VERSION, info.arch, info.firmware);
                let _ = writeln!(w, "RAM/Core : {} MiB | {} Core(s)", info.usable_ram_mib, info.cpu_count);
                let _ = writeln!(w, "Policy   : {}", info.mode.as_str());
            }
            "mode" => {
                let _ = writeln!(w, "{}", info.mode.as_str());
            }
            "arch" => {
                let _ = writeln!(w, "{} (firmware: {})", info.arch, info.firmware);
            }
            "apps" => {
                let _ = writeln!(w, "  calc.tsvm    ({} bytes) - arithmetic VM test", APP_CALC.len());
                let _ = writeln!(w, "  adapt.tsvm   ({} bytes) - adaptive boot-mode query", APP_ADAPT.len());
                let _ = writeln!(w, "  sysinfo.tsos ({} bytes) - identity & hardware report", APP_SYSINFO.len());
            }
            c if c.starts_with("run ") => {
                let target = c[4..].trim();
                let (name, code): (&str, &[u8]) = match target {
                    "calc" | "calc.tsvm" | "/apps/calc.tsvm" => ("calc.tsvm", &APP_CALC),
                    "adapt" | "adapt.tsvm" | "/apps/adapt.tsvm" => ("adapt.tsvm", &APP_ADAPT),
                    "sysinfo" | "sysinfo.tsos" | "/apps/sysinfo.tsos" => ("sysinfo.tsos", &APP_SYSINFO),
                    _ => {
                        let _ = writeln!(w, "Unknown app '{}'. Try: apps", target);
                        continue;
                    }
                };
                let ctx = VmContext {
                    arch: info.arch,
                    mode_str: info.mode.as_str(),
                    is_compute: info.mode.as_str().contains("COMPUTE"),
                    usable_ram_mib: info.usable_ram_mib,
                    cpu_count: info.cpu_count,
                    caps: CAP_SYSINFO | CAP_LOG | CAP_MATH,
                };
                let status = tsos_vm::execute(name, code, &ctx, w);
                let _ = writeln!(w, "TSVM '{}' -> {:?}", name, status);
            }
            "selftest" => {
                let checks: [(&str, bool); 13] = [
                    ("identity_meta", tsos_identity::identity_abi_self_test()),
                    ("identity_ct_fnv", tsos_identity::crypto_util_self_test()),
                    ("identity_path_guard", tsos_identity::identity_path_guard_self_test()),
                    ("identity_cap_guard", tsos_identity::identity_cap_guard_self_test()),
                    ("identity_ring_spsc", tsos_identity::identity_ring_spsc_self_test()),
                    ("identity_crc32_ieee", tsos_identity::identity_crc32_ieee_self_test()),
                    ("identity_page_align", tsos_identity::identity_page_align_self_test()),
                    ("identity_span_guard", tsos_identity::identity_span_guard_self_test()),
                    ("identity_boot_tier", tsos_identity::identity_boot_tier_self_test()),
                    ("identity_tlv_codec", tsos_identity::identity_tlv_codec_self_test()),
                    ("identity_varint_leb128", tsos_identity::identity_varint_leb128_self_test()),
                    ("identity_cobs_frame", tsos_identity::identity_cobs_frame_self_test()),
                    ("identity_hex_codec", tsos_identity::identity_hex_codec_self_test()),
                ];
                let mut passed = 0usize;
                for (n, ok) in checks {
                    if ok { passed += 1; }
                    let _ = writeln!(w, "  - {}: {}", n, if ok { "PASS" } else { "FAIL" });
                }
                let _ = writeln!(w, "[SELFTEST] ({}) SCORE: {}/{} {}", info.arch, passed, checks.len(), if passed == checks.len() { "PASS" } else { "FAIL" });
            }
            "about" => {
                let _ = writeln!(w, "{} — Hardware-adaptive, zero-discrimination OS.", ATTRIBUTION_BANNER);
            }
            "clear" => {
                let _ = write!(w, "\x1b[2J\x1b[H");
            }
            "halt" | "shutdown" | "exit" => {
                let _ = writeln!(w, "Halting {} ({})...", ATTRIBUTION_BANNER, info.arch);
                halt();
            }
            _ => {
                let _ = writeln!(w, "Unknown command '{}'. Type 'help'.", cmd);
            }
        }
    }
}


/// Validated Flattened Device Tree (FDT/DTB) header for RISC-V 64 and ARM64 boot safety.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct DtbHeader {
    pub totalsize: u32,
    pub off_dt_struct: u32,
    pub off_dt_strings: u32,
    pub version: u32,
}

/// Validates a big-endian FDT/DTB header slice (magic `0xD00DFEED`, bounds & version >= 16).
pub fn validate_dtb_header(buf: &[u8]) -> Option<DtbHeader> {
    if buf.len() < 40 {
        return None;
    }
    let read_u32 = |off: usize| -> u32 {
        u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    };
    if read_u32(0) != 0xD00D_FEED {
        return None;
    }
    let totalsize = read_u32(4);
    let off_dt_struct = read_u32(8);
    let off_dt_strings = read_u32(12);
    let version = read_u32(20);
    if totalsize < 40 || (totalsize as usize) > buf.len() || version < 16 {
        return None;
    }
    if off_dt_struct < 40 || off_dt_struct >= totalsize {
        return None;
    }
    if off_dt_strings < 40 || off_dt_strings >= totalsize {
        return None;
    }
    Some(DtbHeader { totalsize, off_dt_struct, off_dt_strings, version })
}


/// Cross-architecture boot policy snapshot shared by RISC-V 64 and ARM64 kernels.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BootPolicySnapshot {
    pub mode: BootMode,
    pub gui_ready: bool,
    pub smp_enabled: bool,
    pub recommended_stack_kib: u32,
    pub max_tasks: u32,
}

/// Computes deterministic scheduling, stack, and UI capabilities from detected RAM & CPUs.
pub fn build_boot_policy(usable_ram_mib: u64, cpu_count: u64) -> BootPolicySnapshot {
    let cpus = if cpu_count == 0 { 1 } else { cpu_count };
    let mode = select_boot_mode(usable_ram_mib, cpus);
    match mode {
        BootMode::Embedded => BootPolicySnapshot {
            mode,
            gui_ready: false,
            smp_enabled: false,
            recommended_stack_kib: 64,
            max_tasks: 16,
        },
        BootMode::ComputeStandard => BootPolicySnapshot {
            mode,
            gui_ready: true,
            smp_enabled: cpus >= 2,
            recommended_stack_kib: 128,
            max_tasks: 64,
        },
        BootMode::ComputeFullParallel => BootPolicySnapshot {
            mode,
            gui_ready: true,
            smp_enabled: cpus >= 2,
            recommended_stack_kib: 256,
            max_tasks: 256,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_boot_mode_thresholds() {
        assert_eq!(select_boot_mode(256, 4), BootMode::Embedded);
        assert_eq!(select_boot_mode(511, 4), BootMode::Embedded);
        assert_eq!(select_boot_mode(512, 1), BootMode::Embedded);
        assert_eq!(select_boot_mode(512, 2), BootMode::ComputeStandard);
        assert_eq!(select_boot_mode(7679, 4), BootMode::ComputeStandard);
        assert_eq!(select_boot_mode(7680, 4), BootMode::ComputeFullParallel);
    }

    #[test]
    fn test_boot_mode_labels() {
        assert!(BootMode::Embedded.as_str().contains("EMBEDDED"));
        assert!(BootMode::ComputeStandard.as_str().contains("COMPUTE"));
        assert!(BootMode::ComputeFullParallel.as_str().contains("Full Parallel"));
    }

    #[test]
    fn test_boot_policy_embedded() {
        let p = build_boot_policy(256, 0);
        assert_eq!(p.mode, BootMode::Embedded);
        assert!(!p.gui_ready && !p.smp_enabled);
        assert_eq!(p.recommended_stack_kib, 64);
        assert_eq!(p.max_tasks, 16);
    }

    #[test]
    fn test_boot_policy_standard() {
        let p = build_boot_policy(1024, 4);
        assert_eq!(p.mode, BootMode::ComputeStandard);
        assert!(p.gui_ready && p.smp_enabled);
        assert_eq!(p.recommended_stack_kib, 128);
        assert_eq!(p.max_tasks, 64);
    }

    #[test]
    fn test_boot_policy_full_parallel() {
        let p = build_boot_policy(8192, 8);
        assert_eq!(p.mode, BootMode::ComputeFullParallel);
        assert!(p.gui_ready && p.smp_enabled);
        assert_eq!(p.recommended_stack_kib, 256);
        assert_eq!(p.max_tasks, 256);
    }

    #[test]
    fn test_dtb_valid_header() {
        let mut buf = [0u8; 64];
        buf[0..4].copy_from_slice(&0xD00D_FEEDu32.to_be_bytes());
        buf[4..8].copy_from_slice(&64u32.to_be_bytes());
        buf[8..12].copy_from_slice(&40u32.to_be_bytes());
        buf[12..16].copy_from_slice(&56u32.to_be_bytes());
        buf[20..24].copy_from_slice(&17u32.to_be_bytes());
        assert_eq!(
            validate_dtb_header(&buf),
            Some(DtbHeader { totalsize: 64, off_dt_struct: 40, off_dt_strings: 56, version: 17 })
        );
    }

    #[test]
    fn test_dtb_bad_magic() {
        let mut buf = [0u8; 64];
        buf[0..4].copy_from_slice(&0xDEAD_BEEFu32.to_be_bytes());
        assert_eq!(validate_dtb_header(&buf), None);
    }

    #[test]
    fn test_dtb_truncated_or_oob() {
        assert_eq!(validate_dtb_header(&[0u8; 16]), None);
        let mut buf = [0u8; 64];
        buf[0..4].copy_from_slice(&0xD00D_FEEDu32.to_be_bytes());
        buf[4..8].copy_from_slice(&128u32.to_be_bytes()); // exceeds buf len
        buf[8..12].copy_from_slice(&40u32.to_be_bytes());
        buf[12..16].copy_from_slice(&56u32.to_be_bytes());
        buf[20..24].copy_from_slice(&17u32.to_be_bytes());
        assert_eq!(validate_dtb_header(&buf), None);
    }
}
