#![allow(dead_code)]
//! Clean-room DesignWare / Intel LPSS I2C register ABI & HID-over-I2C v1.0 protocol core.
//! Zero GPL, zero `unsafe` in protocol/descriptor parsing.
//! Developed by Tattvashila Labs — Traksha OS (TSOS).

/// DesignWare DW_apb_i2c / Intel LPSS I2C MMIO register offsets.
pub const IC_CON: usize = 0x00;
pub const IC_TAR: usize = 0x04;
pub const IC_DATA_CMD: usize = 0x10;
pub const IC_SS_SCL_HCNT: usize = 0x14;
pub const IC_SS_SCL_LCNT: usize = 0x18;
pub const IC_FS_SCL_HCNT: usize = 0x1C;
pub const IC_FS_SCL_LCNT: usize = 0x20;
pub const IC_ENABLE: usize = 0x6C;
pub const IC_STATUS: usize = 0x70;
pub const IC_TXFLR: usize = 0x74;
pub const IC_RXFLR: usize = 0x78;
pub const IC_ENABLE_STATUS: usize = 0x9C;
pub const IC_COMP_PARAM_1: usize = 0xF4;

/// `IC_DATA_CMD` command flags.
pub const IC_DATA_CMD_READ: u32 = 1 << 8;
pub const IC_DATA_CMD_STOP: u32 = 1 << 9;

/// `IC_STATUS` FIFO state flags.
pub const IC_STATUS_TFNF: u32 = 1 << 1;
pub const IC_STATUS_TFE: u32 = 1 << 2;
pub const IC_STATUS_RFNE: u32 = 1 << 3;

/// HID-over-I2C v1.0 command opcodes.
pub const HID_CMD_RESET: u8 = 0x01;
pub const HID_CMD_SET_POWER: u8 = 0x08;
pub const HID_POWER_ON: u8 = 0x00;
pub const HID_POWER_SLEEP: u8 = 0x01;

/// Parsed 30-byte HID-over-I2C v1.0 device descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HidI2cDescriptor {
    pub desc_len: u16,
    pub bcd_version: u16,
    pub report_desc_len: u16,
    pub report_desc_reg: u16,
    pub input_reg: u16,
    pub max_input_len: u16,
    pub output_reg: u16,
    pub max_output_len: u16,
    pub command_reg: u16,
    pub data_reg: u16,
    pub vendor_id: u16,
    pub product_id: u16,
    pub version_id: u16,
}

#[inline]
fn le_u16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

/// Validates and parses a 30-byte HID-over-I2C v1.0 descriptor.
pub fn parse_hid_descriptor(buf: &[u8]) -> Option<HidI2cDescriptor> {
    if buf.len() < 30 {
        return None;
    }
    let desc_len = le_u16(buf, 0);
    let bcd_version = le_u16(buf, 2);
    let report_desc_len = le_u16(buf, 4);
    let input_reg = le_u16(buf, 8);
    if desc_len != 30 || bcd_version != 0x0100 || report_desc_len == 0 || input_reg == 0 {
        return None;
    }
    Some(HidI2cDescriptor {
        desc_len,
        bcd_version,
        report_desc_len,
        report_desc_reg: le_u16(buf, 6),
        input_reg,
        max_input_len: le_u16(buf, 10),
        output_reg: le_u16(buf, 12),
        max_output_len: le_u16(buf, 14),
        command_reg: le_u16(buf, 16),
        data_reg: le_u16(buf, 18),
        vendor_id: le_u16(buf, 20),
        product_id: le_u16(buf, 22),
        version_id: le_u16(buf, 24),
    })
}

/// Encodes a 4-byte HID-over-I2C `RESET` command frame for `command_reg`.
pub fn encode_hid_cmd_reset(command_reg: u16) -> [u8; 4] {
    let reg = command_reg.to_le_bytes();
    [reg[0], reg[1], 0x00, HID_CMD_RESET]
}

/// Encodes a 4-byte HID-over-I2C `SET_POWER` command frame (`ON` or `SLEEP`).
pub fn encode_hid_cmd_set_power(command_reg: u16, sleep: bool) -> [u8; 4] {
    let reg = command_reg.to_le_bytes();
    let pwr = if sleep { HID_POWER_SLEEP } else { HID_POWER_ON };
    [reg[0], reg[1], pwr, HID_CMD_SET_POWER]
}

/// Relative pointer delta extracted from a length-prefixed HID-over-I2C input packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HidMouseDelta {
    pub report_id: u8,
    pub buttons: u8,
    pub dx: i8,
    pub dy: i8,
}

/// Parses a length-prefixed HID-over-I2C mouse/touchpad relative input frame.
pub fn parse_mouse_input_frame(frame: &[u8], has_report_id: bool) -> Option<HidMouseDelta> {
    let min_len = if has_report_id { 6 } else { 5 };
    if frame.len() < min_len {
        return None;
    }
    let pkt_len = le_u16(frame, 0) as usize;
    if pkt_len < min_len || pkt_len > frame.len() {
        return None;
    }
    if has_report_id {
        Some(HidMouseDelta {
            report_id: frame[2],
            buttons: frame[3],
            dx: frame[4] as i8,
            dy: frame[5] as i8,
        })
    } else {
        Some(HidMouseDelta {
            report_id: 0,
            buttons: frame[2],
            dx: frame[3] as i8,
            dy: frame[4] as i8,
        })
    }
}

/// Self-test covering HID-over-I2C v1.0 descriptor validation, command framing, and input decoding.
pub fn i2c_hid_abi_self_test() -> bool {
    let mut desc = [0u8; 30];
    desc[0..2].copy_from_slice(&30u16.to_le_bytes());
    desc[2..4].copy_from_slice(&0x0100u16.to_le_bytes());
    desc[4..6].copy_from_slice(&64u16.to_le_bytes());
    desc[6..8].copy_from_slice(&0x0020u16.to_le_bytes());
    desc[8..10].copy_from_slice(&0x0021u16.to_le_bytes());
    desc[16..18].copy_from_slice(&0x0022u16.to_le_bytes());
    desc[20..22].copy_from_slice(&0x06CBu16.to_le_bytes());
    let ok_desc = match parse_hid_descriptor(&desc) {
        Some(d) => d.vendor_id == 0x06CB && d.input_reg == 0x0021 && d.command_reg == 0x0022,
        None => false,
    };
    let bad_short = parse_hid_descriptor(&desc[..16]).is_none();
    let mut bad_ver = desc;
    bad_ver[2..4].copy_from_slice(&0x0200u16.to_le_bytes());
    let bad_ver_ok = parse_hid_descriptor(&bad_ver).is_none();

    let ok_rst = encode_hid_cmd_reset(0x0022) == [0x22, 0x00, 0x00, HID_CMD_RESET];
    let ok_pwr = encode_hid_cmd_set_power(0x0022, true) == [0x22, 0x00, HID_POWER_SLEEP, HID_CMD_SET_POWER];

    let frame5 = [5, 0, 0x01, 0x05, 0xFB];
    let ok_m5 = parse_mouse_input_frame(&frame5, false)
        == Some(HidMouseDelta { report_id: 0, buttons: 0x01, dx: 5, dy: -5 });
    let frame6 = [6, 0, 0x04, 0x02, 0xFE, 0x03];
    let ok_m6 = parse_mouse_input_frame(&frame6, true)
        == Some(HidMouseDelta { report_id: 0x04, buttons: 0x02, dx: -2, dy: 3 });
    let bad_frame = parse_mouse_input_frame(&[10, 0, 0, 0, 0], false).is_none();

    ok_desc && bad_short && bad_ver_ok && ok_rst && ok_pwr && ok_m5 && ok_m6 && bad_frame
}

/// Maximum MMIO status poll iterations before returning a timeout (never hangs on bare metal).
pub const DW_I2C_POLL_LIMIT: u32 = 4096;

/// Validates a 4 KiB-aligned 32-bit BAR0 MMIO base address before mapping via HHDM.
pub fn validate_mmio_bar(bar: u64) -> Option<u64> {
    if bar == 0 || (bar & 0xFFF) != 0 || bar >= 0xFFFF_FFFF {
        return None;
    }
    Some(bar)
}

/// Bounded DesignWare / Intel LPSS I2C master MMIO accessor.
pub struct DwI2cBus {
    base_virt: usize,
}

impl DwI2cBus {
    /// Constructs a bus handle only if `bar` passes 4 KiB alignment and floating-bus guards.
    pub fn new(bar: u64, hhdm: u64) -> Option<Self> {
        let safe_bar = validate_mmio_bar(bar)?;
        let virt = safe_bar.checked_add(hhdm)? as usize;
        if virt == 0 {
            return None;
        }
        Some(Self { base_virt: virt })
    }

    #[inline]
    pub fn read_reg(&self, off: usize) -> u32 {
        unsafe { ((self.base_virt + off) as *const u32).read_volatile() }
    }

    #[inline]
    pub fn write_reg(&mut self, off: usize, val: u32) {
        unsafe { ((self.base_virt + off) as *mut u32).write_volatile(val) }
    }

    /// Rejects clock-gated or unmapped LPSS controllers returning all-ones floating bus.
    pub fn is_present(&self) -> bool {
        let st = self.read_reg(IC_STATUS);
        st != 0xFFFF_FFFF
    }

    /// Programs the 7-bit I2C slave target address (`IC_TAR`) safely while disabled.
    pub fn set_target_addr(&mut self, addr_7bit: u8) -> bool {
        if addr_7bit == 0 || addr_7bit > 0x7F || !self.is_present() {
            return false;
        }
        self.write_reg(IC_ENABLE, 0);
        self.write_reg(IC_TAR, addr_7bit as u32);
        self.write_reg(IC_ENABLE, 1);
        true
    }

    pub fn wait_tx_not_full(&self) -> bool {
        let mut spins = 0u32;
        while spins < DW_I2C_POLL_LIMIT {
            let st = self.read_reg(IC_STATUS);
            if st == 0xFFFF_FFFF {
                return false;
            }
            if (st & IC_STATUS_TFNF) != 0 {
                return true;
            }
            spins += 1;
        }
        false
    }

    pub fn wait_rx_not_empty(&self) -> bool {
        let mut spins = 0u32;
        while spins < DW_I2C_POLL_LIMIT {
            let st = self.read_reg(IC_STATUS);
            if st == 0xFFFF_FFFF {
                return false;
            }
            if (st & IC_STATUS_RFNE) != 0 {
                return true;
            }
            spins += 1;
        }
        false
    }

    /// Executes a bounded I2C write followed by repeated-start read (e.g. HID descriptor fetch).
    pub fn write_then_read_bounded(&mut self, tx: &[u8], rx: &mut [u8]) -> Option<usize> {
        if !self.is_present() || (tx.is_empty() && rx.is_empty()) {
            return None;
        }
        for &b in tx {
            if !self.wait_tx_not_full() {
                return None;
            }
            self.write_reg(IC_DATA_CMD, b as u32);
        }
        let n = rx.len();
        for i in 0..n {
            if !self.wait_tx_not_full() {
                return None;
            }
            let cmd = IC_DATA_CMD_READ | if i + 1 == n { IC_DATA_CMD_STOP } else { 0 };
            self.write_reg(IC_DATA_CMD, cmd);
            if !self.wait_rx_not_empty() {
                return None;
            }
            rx[i] = (self.read_reg(IC_DATA_CMD) & 0xFF) as u8;
        }
        Some(n)
    }
}

/// Self-test verifying `DwI2cBus` BAR validation and floating-bus/alignment guards.
pub fn dw_i2c_bus_guard_self_test() -> bool {
    validate_mmio_bar(0xFE01_0000) == Some(0xFE01_0000)
        && validate_mmio_bar(0).is_none()
        && validate_mmio_bar(0xFE01_0004).is_none()
        && validate_mmio_bar(0xFFFF_FFFF).is_none()
        && DwI2cBus::new(0, 0xFFFF_8000_0000_0000).is_none()
        && DwI2cBus::new(0xFE01_0000, 0xFFFF_8000_0000_0000).is_some()
}

/// Intel LPSS private register offsets (present at BAR0 + 0x200 on Tiger Lake / Skylake+ I2C).
pub const LPSS_PRIV_CLOCK_PARAMS: usize = 0x200;
pub const LPSS_PRIV_RESETS: usize = 0x204;
pub const LPSS_RESETS_FUNC_DEASSERT: u32 = 0x03;

/// Common 7-bit I2C slave addresses used by laptop HID-over-I2C touchpads.
pub const COMMON_TOUCHPAD_ADDRS: [u8; 5] = [0x15, 0x2C, 0x20, 0x38, 0x09];
/// Common HID descriptor register addresses defined by ACPI _DSM on x86 laptops.
pub const COMMON_HID_DESC_REGS: [u16; 2] = [0x0001, 0x0020];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveTouchpadInfo {
    pub ctrl_count: usize,
    pub present_ctrl_count: usize,
    pub found: bool,
    pub bus: u8,
    pub slot: u8,
    pub func: u8,
    pub slave_addr: u8,
    pub desc_reg: u16,
    pub vendor_id: u16,
    pub product_id: u16,
    pub input_reg: u16,
    pub command_reg: u16,
}

impl LiveTouchpadInfo {
    pub const fn empty() -> Self {
        Self {
            ctrl_count: 0,
            present_ctrl_count: 0,
            found: false,
            bus: 0,
            slot: 0,
            func: 0,
            slave_addr: 0,
            desc_reg: 0,
            vendor_id: 0,
            product_id: 0,
            input_reg: 0,
            command_reg: 0,
        }
    }
}

/// Safe helper to de-assert Intel LPSS I2C controller resets if register is mapped.
pub fn lpss_ensure_active(bus: &mut DwI2cBus) -> bool {
    if !bus.is_present() {
        return false;
    }
    let rst = bus.read_reg(LPSS_PRIV_RESETS);
    if rst != 0xFFFF_FFFF && (rst & LPSS_RESETS_FUNC_DEASSERT) != LPSS_RESETS_FUNC_DEASSERT {
        bus.write_reg(LPSS_PRIV_RESETS, rst | LPSS_RESETS_FUNC_DEASSERT);
    }
    bus.is_present()
}

/// Probes all discovered PCI Intel LPSS / DesignWare I2C controllers for a live HID-over-I2C touchpad.
/// Bounded by `DW_I2C_POLL_LIMIT`; safe on QEMU and non-LPSS hardware (returns `found: false`).
pub fn probe_pci_touchpads(
    pci_devs: &[crate::hal::x86_64::pci::PciDevice],
    hhdm: u64,
) -> LiveTouchpadInfo {
    let mut info = LiveTouchpadInfo::empty();
    for dev in pci_devs {
        if !dev.is_i2c_hid_controller() {
            continue;
        }
        info.ctrl_count += 1;
        let bar = dev.read_bar64(0) & !0xF;
        let mut bus = match DwI2cBus::new(bar, hhdm) {
            Some(b) => b,
            None => continue,
        };
        if !lpss_ensure_active(&mut bus) {
            continue;
        }
        info.present_ctrl_count += 1;
        if info.found {
            continue;
        }
        for &addr in &COMMON_TOUCHPAD_ADDRS {
            if !bus.set_target_addr(addr) {
                continue;
            }
            for &dreg in &COMMON_HID_DESC_REGS {
                let tx = dreg.to_le_bytes();
                let mut rx = [0u8; 30];
                if let Some(n) = bus.write_then_read_bounded(&tx, &mut rx) {
                    if n == 30 {
                        if let Some(desc) = parse_hid_descriptor(&rx) {
                            info.found = true;
                            info.bus = dev.bus;
                            info.slot = dev.slot;
                            info.func = dev.func;
                            info.slave_addr = addr;
                            info.desc_reg = dreg;
                            info.vendor_id = desc.vendor_id;
                            info.product_id = desc.product_id;
                            info.input_reg = desc.input_reg;
                            info.command_reg = desc.command_reg;
                            break;
                        }
                    }
                }
            }
            if info.found {
                break;
            }
        }
    }
    info
}

use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicUsize, Ordering};

static TP_ACTIVE: AtomicBool = AtomicBool::new(false);
static TP_BASE_VIRT: AtomicUsize = AtomicUsize::new(0);
static TP_ADDR: AtomicU8 = AtomicU8::new(0);
static TP_INPUT_REG: AtomicU16 = AtomicU16::new(0);
static TP_MAX_IN: AtomicU16 = AtomicU16::new(0);
static TP_LAST_BTN: AtomicU8 = AtomicU8::new(0);

/// Sends a bounded I2C write frame (no read phase) with STOP on the final byte.
pub fn write_bytes_bounded(bus: &mut DwI2cBus, tx: &[u8]) -> bool {
    if !bus.is_present() || tx.is_empty() {
        return false;
    }
    let n = tx.len();
    for i in 0..n {
        if !bus.wait_tx_not_full() {
            return false;
        }
        let cmd = (tx[i] as u32) | if i + 1 == n { IC_DATA_CMD_STOP } else { 0 };
        bus.write_reg(IC_DATA_CMD, cmd);
    }
    true
}

/// Initializes the first detected HID-over-I2C touchpad (`SET_POWER(ON)` + `RESET`)
/// and arms non-blocking polling via `poll_live_touchpad()`.
pub fn init_live_touchpad(
    pci_devs: &[crate::hal::x86_64::pci::PciDevice],
    hhdm: u64,
) -> LiveTouchpadInfo {
    let info = probe_pci_touchpads(pci_devs, hhdm);
    if !info.found || info.command_reg == 0 || info.input_reg == 0 {
        TP_ACTIVE.store(false, Ordering::Release);
        return info;
    }
    let mut target_bar = 0u64;
    for dev in pci_devs {
        if dev.bus == info.bus && dev.slot == info.slot && dev.func == info.func {
            target_bar = dev.read_bar64(0) & !0xF;
            break;
        }
    }
    let mut bus = match DwI2cBus::new(target_bar, hhdm) {
        Some(b) => b,
        None => return info,
    };
    if !lpss_ensure_active(&mut bus) || !bus.set_target_addr(info.slave_addr) {
        return info;
    }
    let pwr_on = encode_hid_cmd_set_power(info.command_reg, false);
    let _ = write_bytes_bounded(&mut bus, &pwr_on);
    let reset = encode_hid_cmd_reset(info.command_reg);
    let _ = write_bytes_bounded(&mut bus, &reset);

    if let Some(virt) = validate_mmio_bar(target_bar).and_then(|b| b.checked_add(hhdm)) {
        TP_BASE_VIRT.store(virt as usize, Ordering::Relaxed);
        TP_ADDR.store(info.slave_addr, Ordering::Relaxed);
        TP_INPUT_REG.store(info.input_reg, Ordering::Relaxed);
        TP_MAX_IN.store(6, Ordering::Relaxed);
        TP_LAST_BTN.store(0, Ordering::Relaxed);
        TP_ACTIVE.store(true, Ordering::Release);
    }
    info
}

#[inline]
pub fn is_live_touchpad_active() -> bool {
    TP_ACTIVE.load(Ordering::Acquire)
}

/// Non-blocking poll for one HID-over-I2C relative input packet.
/// Returns `Some((delta, left_clicked_edge))` when movement or button change is received.
pub fn poll_live_touchpad() -> Option<(HidMouseDelta, bool)> {
    if !TP_ACTIVE.load(Ordering::Acquire) {
        return None;
    }
    let base_virt = TP_BASE_VIRT.load(Ordering::Relaxed);
    let addr = TP_ADDR.load(Ordering::Relaxed);
    let in_reg = TP_INPUT_REG.load(Ordering::Relaxed);
    if base_virt == 0 || addr == 0 || in_reg == 0 {
        return None;
    }
    let mut bus = DwI2cBus { base_virt };
    if !bus.is_present() {
        return None;
    }
    let tx = in_reg.to_le_bytes();
    let mut rx = [0u8; 6];
    let n = bus.write_then_read_bounded(&tx, &mut rx)?;
    if n < 5 {
        return None;
    }
    let pkt = parse_mouse_input_frame(&rx[..n], true)
        .or_else(|| parse_mouse_input_frame(&rx[..n], false))?;
    let prev = TP_LAST_BTN.swap(pkt.buttons, Ordering::Relaxed);
    let click_edge = (pkt.buttons & 0x01) != 0 && (prev & 0x01) == 0;
    if pkt.dx == 0 && pkt.dy == 0 && !click_edge {
        return None;
    }
    Some((pkt, click_edge))
}
