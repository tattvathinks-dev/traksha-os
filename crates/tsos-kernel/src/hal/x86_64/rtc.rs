use core::arch::asm;

const CMOS_ADDR: u16 = 0x70;
const CMOS_DATA: u16 = 0x71;

#[inline]
unsafe fn outb(port: u16, val: u8) {
    asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack, preserves_flags));
}

#[inline]
unsafe fn inb(port: u16) -> u8 {
    let val: u8;
    asm!("in al, dx", out("al") val, in("dx") port, options(nomem, nostack, preserves_flags));
    val
}

fn read_reg(reg: u8) -> u8 {
    unsafe {
        outb(CMOS_ADDR, reg);
        inb(CMOS_DATA)
    }
}

fn update_in_progress() -> bool {
    (read_reg(0x0A) & 0x80) != 0
}

fn bcd_to_bin(val: u8) -> u8 {
    (val & 0x0F) + ((val / 16) * 10)
}

#[derive(Copy, Clone)]
pub struct DateTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

pub fn now_utc() -> DateTime {
    // Wait until CMOS is not updating
    while update_in_progress() {
        core::hint::spin_loop();
    }

    let mut sec = read_reg(0x00);
    let mut min = read_reg(0x02);
    let mut hour = read_reg(0x04);
    let mut day = read_reg(0x07);
    let mut month = read_reg(0x08);
    let mut year = read_reg(0x09) as u16;
    let reg_b = read_reg(0x0B);

    if (reg_b & 0x04) == 0 {
        sec = bcd_to_bin(sec);
        min = bcd_to_bin(min);
        hour = bcd_to_bin(hour & 0x7F) | (hour & 0x80);
        day = bcd_to_bin(day);
        month = bcd_to_bin(month);
        year = bcd_to_bin(year as u8) as u16;
    }

    if (reg_b & 0x02) == 0 && (hour & 0x80) != 0 {
        hour = ((hour & 0x7F) + 12) % 24;
    }

    year += 2000;

    DateTime {
        year,
        month,
        day,
        hour,
        minute: min,
        second: sec,
    }
}
