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
