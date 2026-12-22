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
    let mut uip_spins = 0u32;
    while update_in_progress() && uip_spins < 200_000 {
        uip_spins += 1;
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

/// Converts a valid BCD-encoded byte (`0x00..=0x99`) to binary (`0..=99`).
pub fn bcd_byte_to_bin(bcd: u8) -> Option<u8> {
    let hi = bcd >> 4;
    let lo = bcd & 0x0F;
    if hi > 9 || lo > 9 {
        return None;
    }
    Some(hi * 10 + lo)
}

/// Returns `true` if Gregorian `year` is a leap year.
pub fn is_leap_year(year: u16) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

/// Returns the number of days in `(year, month)` for `month` in `1..=12`.
pub fn days_in_month(year: u16, month: u8) -> Option<u8> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => Some(if is_leap_year(year) { 29 } else { 28 }),
        _ => None,
    }
}

/// Converts a validated Gregorian UTC timestamp (`year >= 1970`) to Unix epoch seconds.
pub fn rtc_to_unix_epoch(year: u16, month: u8, day: u8, hour: u8, min: u8, sec: u8) -> Option<u64> {
    if year < 1970 || hour >= 24 || min >= 60 || sec >= 60 {
        return None;
    }
    let dim = days_in_month(year, month)?;
    if day == 0 || day > dim {
        return None;
    }
    let mut days: u64 = 0;
    let mut y = 1970u16;
    while y < year {
        days += if is_leap_year(y) { 366 } else { 365 };
        y += 1;
    }
    let mut m = 1u8;
    while m < month {
        days += days_in_month(year, m)? as u64;
        m += 1;
    }
    days += (day - 1) as u64;
    Some(days * 86_400 + (hour as u64) * 3_600 + (min as u64) * 60 + (sec as u64))
}

/// Self-test for RTC BCD decoding, leap-year calendar validation & Unix epoch math.
pub fn rtc_abi_self_test() -> bool {
    let ok_bcd = bcd_byte_to_bin(0x59) == Some(59)
        && bcd_byte_to_bin(0x00) == Some(0)
        && bcd_byte_to_bin(0x1A).is_none();

    let ok_leap = is_leap_year(2000)
        && is_leap_year(2024)
        && !is_leap_year(1900)
        && !is_leap_year(2026)
        && days_in_month(2024, 2) == Some(29)
        && days_in_month(2026, 2) == Some(28)
        && days_in_month(2026, 13).is_none();

    // Known vectors: 1970-01-01 00:00:00 == 0, 2024-02-29 12:00:00 == 1709208000
    let ok_epoch = rtc_to_unix_epoch(1970, 1, 1, 0, 0, 0) == Some(0)
        && rtc_to_unix_epoch(2024, 2, 29, 12, 0, 0) == Some(1_709_208_000)
        && rtc_to_unix_epoch(2026, 2, 29, 0, 0, 0).is_none()
        && rtc_to_unix_epoch(2026, 12, 1, 24, 0, 0).is_none();

    ok_bcd && ok_leap && ok_epoch
}

/// Formats `HH:MM` into a zero-alloc `tsos_identity::FixedBuf<8>` for the top-bar RTC pill.
pub fn format_rtc_hhmm(hour: u8, min: u8, out: &mut tsos_identity::FixedBuf<8>) -> bool {
    if hour > 23 || min > 59 {
        return false;
    }
    out.clear();
    let bytes: [u8; 5] = [
        b'0' + (hour / 10),
        b'0' + (hour % 10),
        b':',
        b'0' + (min / 10),
        b'0' + (min % 10),
    ];
    out.extend_from(&bytes)
}

/// Self-test proving `rtc.rs` formats valid `HH:MM` pills via `tsos_identity::FixedBuf`.
pub fn rtc_buf_wired_self_test() -> bool {
    let mut buf: tsos_identity::FixedBuf<8> = tsos_identity::FixedBuf::new();
    format_rtc_hhmm(9, 5, &mut buf)
        && buf.as_slice() == b"09:05"
        && format_rtc_hhmm(23, 59, &mut buf)
        && buf.as_slice() == b"23:59"
        && !format_rtc_hhmm(24, 0, &mut buf)
        && !format_rtc_hhmm(12, 60, &mut buf)
}


/// Converts a Unix timestamp (seconds since 1970-01-01 00:00:00 UTC) back into
/// `(year, month, day, hour, min, sec)` for years `1970..=2199`.
pub fn unix_epoch_to_datetime(epoch: u64) -> Option<(u16, u8, u8, u8, u8, u8)> {
    let mut days = epoch / 86_400;
    let sod = epoch % 86_400;
    let hour = (sod / 3_600) as u8;
    let min = ((sod % 3_600) / 60) as u8;
    let sec = (sod % 60) as u8;

    let mut year: u16 = 1970;
    loop {
        if year > 2199 {
            return None;
        }
        let ydays = if is_leap_year(year) { 366u64 } else { 365u64 };
        if days < ydays {
            break;
        }
        days -= ydays;
        year += 1;
    }

    let mut month: u8 = 1;
    while month <= 12 {
        let mdays = days_in_month(year, month)? as u64;
        if days < mdays {
            let day = (days + 1) as u8;
            return Some((year, month, day, hour, min, sec));
        }
        days -= mdays;
        month += 1;
    }
    None
}

pub fn rtc_epoch_roundtrip_self_test() -> bool {
    let cases: [(u16, u8, u8, u8, u8, u8); 4] = [
        (1970, 1, 1, 0, 0, 0),
        (2000, 2, 29, 23, 59, 59),
        (2024, 2, 29, 12, 34, 56),
        (2026, 12, 21, 17, 40, 0),
    ];
    for &(y, mo, d, h, mi, s) in &cases {
        let Some(ep) = rtc_to_unix_epoch(y, mo, d, h, mi, s) else {
            return false;
        };
        if unix_epoch_to_datetime(ep) != Some((y, mo, d, h, mi, s)) {
            return false;
        }
    }
    true
}


/// Formats a Unix epoch timestamp into a fixed 20-byte ISO-8601 UTC string (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn format_iso8601_utc(epoch: u64, out: &mut [u8; 20]) -> bool {
    let Some((y, mo, d, h, mi, s)) = unix_epoch_to_datetime(epoch) else {
        return false;
    };
    let write_2 = |dst: &mut [u8], val: u8| {
        dst[0] = b'0' + (val / 10);
        dst[1] = b'0' + (val % 10);
    };
    out[0] = b'0' + ((y / 1000) % 10) as u8;
    out[1] = b'0' + ((y / 100) % 10) as u8;
    out[2] = b'0' + ((y / 10) % 10) as u8;
    out[3] = b'0' + (y % 10) as u8;
    out[4] = b'-';
    write_2(&mut out[5..7], mo);
    out[7] = b'-';
    write_2(&mut out[8..10], d);
    out[10] = b'T';
    write_2(&mut out[11..13], h);
    out[13] = b':';
    write_2(&mut out[14..16], mi);
    out[16] = b':';
    write_2(&mut out[17..19], s);
    out[19] = b'Z';
    true
}

pub fn rtc_iso8601_self_test() -> bool {
    let mut buf = [0u8; 20];
    if !format_iso8601_utc(0, &mut buf) || &buf != b"1970-01-01T00:00:00Z" {
        return false;
    }
    let Some(ep) = rtc_to_unix_epoch(2026, 12, 21, 20, 22, 23) else {
        return false;
    };
    format_iso8601_utc(ep, &mut buf) && &buf == b"2026-12-21T20:22:23Z"
}


/// Returns the Gregorian calendar day count for `month` (`1..=12`) in `year`, or `0` if invalid.
pub fn rtc_days_in_month(year: u16, month: u8) -> u8 {
    let leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if leap { 29 } else { 28 },
        _ => 0,
    }
}

pub fn rtc_calendar_self_test() -> bool {
    rtc_days_in_month(1900, 2) == 28
        && rtc_days_in_month(2000, 2) == 29
        && rtc_days_in_month(2024, 2) == 29
        && rtc_days_in_month(2025, 2) == 28
        && rtc_days_in_month(2025, 4) == 30
        && rtc_days_in_month(2025, 13) == 0
}


/// Validates 24-hour RTC wall-clock components (`hour < 24`, `min < 60`, `sec < 60`).
pub fn rtc_is_valid_hms(hour: u8, min: u8, sec: u8) -> bool {
    hour < 24 && min < 60 && sec < 60
}

pub fn rtc_hms_bounds_self_test() -> bool {
    rtc_is_valid_hms(0, 0, 0)
        && rtc_is_valid_hms(23, 59, 59)
        && !rtc_is_valid_hms(24, 0, 0)
        && !rtc_is_valid_hms(12, 60, 0)
        && !rtc_is_valid_hms(12, 30, 60)
}


/// Validates a Gregorian calendar date (`year >= 1970`, valid month and day including leap years).
pub fn rtc_is_valid_ymd(year: u16, month: u8, day: u8) -> bool {
    if year < 1970 || day == 0 {
        return false;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if leap { 29 } else { 28 },
        _ => return false,
    };
    day <= max_day
}

pub fn rtc_ymd_bounds_self_test() -> bool {
    rtc_is_valid_ymd(2024, 2, 29)
        && !rtc_is_valid_ymd(2023, 2, 29)
        && !rtc_is_valid_ymd(1900, 2, 29)
        && rtc_is_valid_ymd(2000, 2, 29)
        && !rtc_is_valid_ymd(2026, 13, 1)
        && !rtc_is_valid_ymd(1969, 12, 31)
}


/// Returns `true` when `year` is a Gregorian leap year.
pub fn rtc_is_leap_year(year: u16) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

pub fn rtc_leap_year_self_test() -> bool {
    rtc_is_leap_year(2000)
        && rtc_is_leap_year(2024)
        && !rtc_is_leap_year(1900)
        && !rtc_is_leap_year(2026)
}
