//! Clean-room read-only discovery & MMIO probes for Intel Tiger Lake-LP & Realtek peripherals.

use core::fmt::Write;
use crate::hal::x86_64::pci::PciDevice;

// DesignWare / Intel LPSS I2C register offsets
const IC_CON: usize = 0x00;
const IC_ENABLE: usize = 0x6C;
const IC_STATUS: usize = 0x70;

pub fn probe_summary<W: Write>(pci_devs: &[PciDevice], hhdm: u64, out: &mut W) {
    let mut found = 0usize;
    for d in pci_devs {
        let (label, is_i2c) = match (d.vendor_id, d.device_id) {
            (0x8086, 0xA0E8) => ("LPSS I2C #0 (HID)", true),
            (0x8086, 0xA0E9) => ("LPSS I2C #1 (HID)", true),
            (0x8086, 0xA0F0) => ("Wi-Fi 6 AX201", false),
            (0x8086, 0xA0C8) => ("Smart Sound Audio", false),
            (0x10EC, 0x525A) => ("Realtek RTS525A SD", false),
            _ => continue,
        };
        let mut bar = d.read_bar64(0);
        let mut bar_label = "BAR0";
        if bar == 0 {
            let b1 = d.read_bar64(1);
            if b1 != 0 {
                bar = b1;
                bar_label = "BAR1";
            }
        }
        let irq_mode = d.irq_mode_label();
        if is_i2c && bar != 0 && bar < 0x1_0000_0000 {
            let mmio = (bar + hhdm) as *const u8;
            unsafe {
                let con = (mmio.add(IC_CON) as *const u32).read_volatile();
                let en = (mmio.add(IC_ENABLE) as *const u32).read_volatile() & 1;
                let st = (mmio.add(IC_STATUS) as *const u32).read_volatile();
                let _ = writeln!(
                    out,
                    "  [TGL  {:02X}:{:02X}.{}] {} | BAR0={:#x} EN={} CON={:#x} ST={:#x}",
                    d.bus, d.slot, d.func, label, bar, en, con, st
                );
            }
        } else {
            let _ = writeln!(
                out,
                "  [TGL  {:02X}:{:02X}.{}] {} | {}={:#x} IRQ={}",
                d.bus, d.slot, d.func, label, bar_label, bar, irq_mode
            );
        }
        found += 1;
    }
    if found == 0 {
        let _ = writeln!(out, "  [TGL]  No Intel Tiger Lake peripherals on virtual bus");
    }
}

/// Intel PCI vendor ID (`0x8086`) and known Tiger Lake-U/H Iris Xe / UHD device IDs.
pub const PCI_VENDOR_INTEL_TGL: u16 = 0x8086;

/// Returns `true` for Intel Tiger Lake integrated GPU PCI device IDs (`0x9A40..=0x9A78`).
pub fn is_tigerlake_igpu_id(vendor_id: u16, device_id: u16) -> bool {
    vendor_id == PCI_VENDOR_INTEL_TGL
        && matches!(device_id, 0x9A40 | 0x9A49 | 0x9A59 | 0x9A60 | 0x9A68 | 0x9A70 | 0x9A78)
}

/// Computes the 64-byte aligned scanline stride (bytes) for a 32-bpp linear display plane.
pub fn tgl_plane_stride_64(width_px: u32, bpp: u8) -> Option<u32> {
    if width_px == 0 || bpp == 0 || bpp % 8 != 0 {
        return None;
    }
    let row_bytes = width_px.checked_mul((bpp / 8) as u32)?;
    row_bytes.checked_add(63).map(|v| v & !63u32)
}

/// Self-test for Tiger Lake iGPU PCI ID recognition & 64-byte display-plane stride alignment.
pub fn tgl_abi_self_test() -> bool {
    let ok_id = is_tigerlake_igpu_id(0x8086, 0x9A49)
        && is_tigerlake_igpu_id(0x8086, 0x9A78)
        && !is_tigerlake_igpu_id(0x10DE, 0x9A49) // non-Intel vendor rejected
        && !is_tigerlake_igpu_id(0x8086, 0x1234);

    let ok_stride = tgl_plane_stride_64(1920, 32) == Some(7680) // already 64B aligned
        && tgl_plane_stride_64(1366, 32) == Some(5504)         // 5464 rounded up to 64B
        && tgl_plane_stride_64(0, 32).is_none();

    ok_id && ok_stride
}


/// Overflow-safe Intel Tiger Lake iGPU scanout surface span via `tsos_identity::AddrSpan`.
pub const fn tgl_surface_span_safe(base: u64, height: u32, stride_bytes: u32) -> Option<tsos_identity::AddrSpan> {
    if base == 0 {
        return None;
    }
    let Some(bytes) = (height as u64).checked_mul(stride_bytes as u64) else {
        return None;
    };
    tsos_identity::AddrSpan::new(base, bytes)
}

pub fn tgl_span_wired_self_test() -> bool {
    tgl_surface_span_safe(0x4000_0000, 1080, 1920 * 4).map(|s| s.len == 8_294_400).unwrap_or(false)
        && tgl_surface_span_safe(0, 1080, 1920 * 4).is_none()
        && tgl_surface_span_safe(u64::MAX - 8, 2, 16).is_none()
}


/// Validated Intel Tiger Lake / Xe display plane geometry with 64-byte-aligned stride.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TglPlaneConfig {
    pub width_px: u32,
    pub height_px: u32,
    pub bpp: u8,
    pub stride_bytes: u32,
    pub span: tsos_identity::AddrSpan,
}

/// Computes a safe Tiger Lake display plane layout, enforcing supported `bpp`
/// (`16`/`24`/`32`), non-zero resolution, 64-byte stride alignment, and VRAM span bounds.
pub fn plan_tgl_plane(base: u64, width_px: u32, height_px: u32, bpp: u8) -> Option<TglPlaneConfig> {
    if base == 0 || width_px == 0 || height_px == 0 || !matches!(bpp, 16 | 24 | 32) {
        return None;
    }
    let stride_bytes = tgl_plane_stride_64(width_px, bpp)?;
    let span = tgl_surface_span_safe(base, height_px, stride_bytes)?;
    Some(TglPlaneConfig { width_px, height_px, bpp, stride_bytes, span })
}

pub fn tgl_plane_plan_self_test() -> bool {
    let Some(fhd) = plan_tgl_plane(0xE000_0000, 1920, 1080, 32) else {
        return false;
    };
    let ok_stride = (fhd.stride_bytes & 63) == 0 && fhd.stride_bytes >= 1920 * 4;
    let bad_bpp = plan_tgl_plane(0xE000_0000, 1920, 1080, 12).is_none();
    let bad_zero_h = plan_tgl_plane(0xE000_0000, 1920, 0, 32).is_none();
    let bad_null = plan_tgl_plane(0, 1920, 1080, 32).is_none();
    ok_stride && bad_bpp && bad_zero_h && bad_null
}


/// Clean-room classifier for Intel Tiger Lake-LP and Realtek SD peripheral PCI IDs.
pub fn tgl_peripheral_kind(vendor_id: u16, device_id: u16) -> Option<&'static str> {
    match (vendor_id, device_id) {
        (0x8086, 0xA0E8) => Some("LPSS I2C #0 (HID)"),
        (0x8086, 0xA0E9) => Some("LPSS I2C #1 (HID)"),
        (0x8086, 0xA0F0) => Some("Wi-Fi 6 AX201"),
        (0x8086, 0xA0C8) => Some("Smart Sound Audio"),
        (0x10EC, 0x525A) => Some("Realtek RTS525A SD"),
        _ => None,
    }
}

pub fn tgl_pci_classify_self_test() -> bool {
    tgl_peripheral_kind(0x8086, 0xA0E8) == Some("LPSS I2C #0 (HID)")
        && tgl_peripheral_kind(0x8086, 0xA0F0) == Some("Wi-Fi 6 AX201")
        && tgl_peripheral_kind(0x10EC, 0x525A) == Some("Realtek RTS525A SD")
        && tgl_peripheral_kind(0x1234, 0x5678).is_none()
}


/// Returns `true` for supported linear display bits-per-pixel formats (`16`, `24`, `32`).
pub fn tgl_is_supported_bpp(bpp: u8) -> bool {
    matches!(bpp, 16 | 24 | 32)
}

pub fn tgl_bpp_guard_self_test() -> bool {
    tgl_is_supported_bpp(32)
        && tgl_is_supported_bpp(24)
        && tgl_is_supported_bpp(16)
        && !tgl_is_supported_bpp(8)
        && !tgl_is_supported_bpp(0)
}


/// Returns `true` when `vendor` matches Intel's PCI vendor ID (`0x8086`).
pub fn tgl_is_intel_vendor(vendor: u16) -> bool {
    vendor == 0x8086
}

pub fn tgl_intel_vendor_self_test() -> bool {
    tgl_is_intel_vendor(0x8086)
        && !tgl_is_intel_vendor(0x10DE)
        && !tgl_is_intel_vendor(0x1002)
        && !tgl_is_intel_vendor(0xFFFF)
}


/// Returns `true` when `class_code` matches PCI Display Controller base class (`0x03`).
pub fn tgl_is_pci_display_class(class_code: u8) -> bool {
    class_code == 0x03
}

pub fn tgl_disp_class_self_test() -> bool {
    tgl_is_pci_display_class(0x03)
        && !tgl_is_pci_display_class(0x01)
        && !tgl_is_pci_display_class(0x02)
        && !tgl_is_pci_display_class(0xFF)
}
