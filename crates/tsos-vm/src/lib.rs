#![no_std]

pub mod sha256;

use core::fmt::Write;
use tsos_identity::{ATTRIBUTION_BANNER, VERSION};

// Capability bits
pub const CAP_SYSINFO: u32 = 1 << 0;
pub const CAP_LOG: u32 = 1 << 1;
pub const CAP_MATH: u32 = 1 << 2;

// Clean-room TSVM v1 bytecode opcodes (hardware-agnostic)
pub const OP_PUSH_I32: u8 = 0x10; // followed by 4-byte LE i32
pub const OP_ADD: u8 = 0x11;
pub const OP_SUB: u8 = 0x12;
pub const OP_MUL: u8 = 0x13;
pub const OP_DIV: u8 = 0x14;
pub const OP_PRINT_TOP: u8 = 0x20;
pub const OP_SYSINFO: u8 = 0x01;
pub const OP_PRINT_ID: u8 = 0x02;
pub const OP_EMIT_MODE: u8 = 0x30; // pushes 0=Embedded, 1=Compute
pub const OP_HALT: u8 = 0xFF;

pub struct VmContext<'a> {
    pub arch: &'a str,
    pub mode_str: &'a str,
    pub is_compute: bool,
    pub usable_ram_mib: u64,
    pub cpu_count: u64,
    pub caps: u32,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum VmStatus {
    Ok(i32),
    PermissionDenied(&'static str),
    StackOverflow,
    StackUnderflow,
    DivisionByZero,
    InvalidOpcode(u8),
}

pub fn execute<W: Write>(name: &str, code: &[u8], ctx: &VmContext, out: &mut W) -> VmStatus {
    let mut stack = [0i32; 32];
    let mut sp: usize = 0;
    let mut pc: usize = 0;
    let mut has_sysinfo = false;

    let _ = writeln!(out, "[TSVM]      Running '{}' ({} B, caps={:#x})", name, code.len(), ctx.caps);

    while pc < code.len() {
        let op = code[pc];
        pc += 1;

        match op {
            OP_PUSH_I32 => {
                if (ctx.caps & CAP_MATH) == 0 {
                    return VmStatus::PermissionDenied("CAP_MATH");
                }
                if pc + 4 > code.len() || sp >= stack.len() {
                    return VmStatus::StackOverflow;
                }
                let val = i32::from_le_bytes([code[pc], code[pc + 1], code[pc + 2], code[pc + 3]]);
                pc += 4;
                stack[sp] = val;
                sp += 1;
            }
            OP_ADD | OP_SUB | OP_MUL | OP_DIV => {
                if sp < 2 {
                    return VmStatus::StackUnderflow;
                }
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                let res = match op {
                    OP_ADD => a.wrapping_add(b),
                    OP_SUB => a.wrapping_sub(b),
                    OP_MUL => a.wrapping_mul(b),
                    OP_DIV => {
                        if b == 0 {
                            return VmStatus::DivisionByZero;
                        }
                        a.wrapping_div(b)
                    }
                    _ => unreachable!(),
                };
                stack[sp - 2] = res;
                sp -= 1;
            }
            OP_EMIT_MODE => {
                if sp >= stack.len() {
                    return VmStatus::StackOverflow;
                }
                stack[sp] = if ctx.is_compute { 1 } else { 0 };
                sp += 1;
            }
            OP_PRINT_TOP => {
                if (ctx.caps & CAP_LOG) == 0 {
                    return VmStatus::PermissionDenied("CAP_LOG");
                }
                if sp < 1 {
                    return VmStatus::StackUnderflow;
                }
                let _ = writeln!(out, "[TSVM-OUT]  result = {}", stack[sp - 1]);
            }
            OP_SYSINFO => {
                if (ctx.caps & CAP_SYSINFO) == 0 {
                    return VmStatus::PermissionDenied("CAP_SYSINFO");
                }
                has_sysinfo = true;
            }
            OP_PRINT_ID => {
                if (ctx.caps & CAP_LOG) == 0 {
                    return VmStatus::PermissionDenied("CAP_LOG");
                }
                if has_sysinfo {
                    let _ = writeln!(out, "[SYSINFO]   {}", ATTRIBUTION_BANNER);
                    let _ = writeln!(
                        out,
                        "[SYSINFO]   {} v{} | {} | {} MiB | {} Core(s)",
                        ctx.arch, VERSION, ctx.mode_str, ctx.usable_ram_mib, ctx.cpu_count
                    );
                }
            }
            OP_HALT => {
                let top = if sp > 0 { stack[sp - 1] } else { 0 };
                let _ = writeln!(out, "[TSVM]      Exited cleanly (code {})", top);
                return VmStatus::Ok(top);
            }
            other => return VmStatus::InvalidOpcode(other),
        }
    }

    let top = if sp > 0 { stack[sp - 1] } else { 0 };
    VmStatus::Ok(top)
}

/// Built-in sample: computes (21 + 21) * 10 = 420 and prints result
pub const APP_CALC: [u8; 22] = [
    OP_PUSH_I32, 21, 0, 0, 0,
    OP_PUSH_I32, 21, 0, 0, 0,
    OP_ADD,
    OP_PUSH_I32, 10, 0, 0, 0,
    OP_MUL,
    OP_PRINT_TOP,
    OP_HALT,
    0, 0, 0,
];

/// Built-in sample: queries sysinfo & prints immutable attribution
pub const APP_SYSINFO: [u8; 3] = [OP_SYSINFO, OP_PRINT_ID, OP_HALT];

/// Built-in sample: queries hardware mode (0=Embedded, 1=Compute)
pub const APP_ADAPT: [u8; 3] = [OP_EMIT_MODE, OP_PRINT_TOP, OP_HALT];


#[cfg(test)]
mod tests {
    use super::*;

    struct NullSink;
    impl Write for NullSink {
        fn write_str(&mut self, _s: &str) -> core::fmt::Result {
            Ok(())
        }
    }

    fn base_ctx(is_compute: bool, caps: u32) -> VmContext<'static> {
        VmContext {
            arch: "x86_64",
            mode_str: if is_compute { "Compute" } else { "Embedded" },
            is_compute,
            usable_ram_mib: if is_compute { 1024 } else { 256 },
            cpu_count: if is_compute { 2 } else { 1 },
            caps,
        }
    }

    #[test]
    fn test_app_calc() {
        let mut sink = NullSink;
        let ctx = base_ctx(true, CAP_MATH | CAP_LOG);
        assert_eq!(execute("calc", &APP_CALC, &ctx, &mut sink), VmStatus::Ok(420));
    }

    #[test]
    fn test_app_adapt_modes() {
        let mut sink = NullSink;
        let emb = base_ctx(false, CAP_LOG);
        let cmp = base_ctx(true, CAP_LOG);
        assert_eq!(execute("adapt", &APP_ADAPT, &emb, &mut sink), VmStatus::Ok(0));
        assert_eq!(execute("adapt", &APP_ADAPT, &cmp, &mut sink), VmStatus::Ok(1));
    }

    #[test]
    fn test_app_sysinfo_caps() {
        let mut sink = NullSink;
        let ok_ctx = base_ctx(true, CAP_SYSINFO | CAP_LOG);
        assert_eq!(execute("sysinfo", &APP_SYSINFO, &ok_ctx, &mut sink), VmStatus::Ok(0));

        let no_cap = base_ctx(true, CAP_LOG);
        assert_eq!(
            execute("sysinfo", &APP_SYSINFO, &no_cap, &mut sink),
            VmStatus::PermissionDenied("CAP_SYSINFO")
        );
    }

    #[test]
    fn test_invalid_opcode() {
        let mut sink = NullSink;
        let ctx = base_ctx(true, CAP_MATH | CAP_LOG);
        assert_eq!(execute("bad", &[0x99], &ctx, &mut sink), VmStatus::InvalidOpcode(0x99));
    }

    #[test]
    fn test_division_by_zero() {
        let mut sink = NullSink;
        let ctx = base_ctx(true, CAP_MATH);
        let prog = [
            OP_PUSH_I32, 10, 0, 0, 0,
            OP_PUSH_I32, 0, 0, 0, 0,
            OP_DIV,
            OP_HALT,
        ];
        assert_eq!(execute("div0", &prog, &ctx, &mut sink), VmStatus::DivisionByZero);
    }

    #[test]
    fn test_stack_overflow() {
        let mut sink = NullSink;
        let ctx = base_ctx(true, CAP_MATH);
        let mut prog = [OP_EMIT_MODE; 33];
        let _ = &prog[0];
        assert_eq!(execute("ovf", &prog, &ctx, &mut sink), VmStatus::StackOverflow);
        prog[32] = OP_HALT;
        assert_eq!(execute("ok32", &prog, &ctx, &mut sink), VmStatus::Ok(1));
    }
}
