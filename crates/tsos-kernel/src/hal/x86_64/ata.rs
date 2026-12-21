use core::arch::asm;

const ATA_DATA: u16 = 0x1F0;
const ATA_SECCOUNT: u16 = 0x1F2;
const ATA_LBA0: u16 = 0x1F3;
const ATA_LBA1: u16 = 0x1F4;
const ATA_LBA2: u16 = 0x1F5;
const ATA_DRIVE: u16 = 0x1F6;
const ATA_CMD: u16 = 0x1F7;
const ATA_STATUS: u16 = 0x1F7;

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

#[inline]
unsafe fn outw(port: u16, val: u16) {
    asm!("out dx, ax", in("dx") port, in("ax") val, options(nomem, nostack, preserves_flags));
}

#[inline]
unsafe fn inw(port: u16) -> u16 {
    let val: u16;
    asm!("in ax, dx", out("ax") val, in("dx") port, options(nomem, nostack, preserves_flags));
    val
}

fn wait_ready() -> bool {
    for _ in 0..100_000 {
        let s = unsafe { inb(ATA_STATUS) };
        if (s & 0x80) == 0 && (s & 0x08) != 0 {
            return true;
        }
        core::hint::spin_loop();
    }
    false
}

fn wait_not_busy() {
    for _ in 0..100_000 {
        let s = unsafe { inb(ATA_STATUS) };
        if (s & 0x80) == 0 {
            return;
        }
        core::hint::spin_loop();
    }
}

pub fn disk_present() -> bool {
    unsafe {
        outb(ATA_DRIVE, 0xA0);
        outb(ATA_SECCOUNT, 0);
        outb(ATA_LBA0, 0);
        outb(ATA_LBA1, 0);
        outb(ATA_LBA2, 0);
        outb(ATA_CMD, 0xEC); // IDENTIFY
        let status = inb(ATA_STATUS);
        if status == 0 {
            return false;
        }
        if !wait_ready() {
            return false;
        }
        for _ in 0..256 {
            let _ = inw(ATA_DATA);
        }
        true
    }
}

pub fn read_sector(lba: u32, buf: &mut [u8; 512]) -> bool {
    unsafe {
        outb(ATA_DRIVE, 0xE0 | ((lba >> 24) & 0x0F) as u8);
        outb(ATA_SECCOUNT, 1);
        outb(ATA_LBA0, lba as u8);
        outb(ATA_LBA1, (lba >> 8) as u8);
        outb(ATA_LBA2, (lba >> 16) as u8);
        outb(ATA_CMD, 0x20); // READ SECTORS

        if !wait_ready() {
            return false;
        }
        for i in 0..256 {
            let w = inw(ATA_DATA);
            buf[i * 2] = w as u8;
            buf[i * 2 + 1] = (w >> 8) as u8;
        }
        true
    }
}

pub fn write_sector(lba: u32, buf: &[u8; 512]) -> bool {
    if crate::hal::STORAGE_READ_ONLY_ENFORCED {
        return false;
    }
    unsafe {
        outb(ATA_DRIVE, 0xE0 | ((lba >> 24) & 0x0F) as u8);
        outb(ATA_SECCOUNT, 1);
        outb(ATA_LBA0, lba as u8);
        outb(ATA_LBA1, (lba >> 8) as u8);
        outb(ATA_LBA2, (lba >> 16) as u8);
        outb(ATA_CMD, 0x30); // WRITE SECTORS

        if !wait_ready() {
            return false;
        }
        for i in 0..256 {
            let w = (buf[i * 2] as u16) | ((buf[i * 2 + 1] as u16) << 8);
            outw(ATA_DATA, w);
        }
        outb(ATA_CMD, 0xE7); // CACHE FLUSH
        wait_not_busy();
        true
    }
}

/// Strictly read-only ATA PIO opcodes (`READ SECTORS` & `IDENTIFY DEVICE`).
pub const ATA_PIO_RO_READ28: u8 = 0x20;
pub const ATA_PIO_RO_IDENTIFY: u8 = 0xEC;

/// Encoded ATA LBA28 task-file register bundle (`sector_count`, `lba_lo/mid/hi`, `drive`, `cmd`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AtaLba28Regs {
    pub sector_count: u8,
    pub lba_lo: u8,
    pub lba_mid: u8,
    pub lba_hi: u8,
    pub drive_head: u8,
    pub command: u8,
}

/// Guard allowing only read-only ATA PIO commands (`0x20` READ, `0xEC` IDENTIFY).
pub fn is_allowed_ata_pio_ro(cmd: u8) -> bool {
    matches!(cmd, ATA_PIO_RO_READ28 | ATA_PIO_RO_IDENTIFY)
}

/// Encodes LBA28 ATA task-file registers for master/slave with strict read-only opcode enforcement.
pub fn encode_ata_lba28_regs(cmd: u8, lba: u32, sectors: u8, slave: bool) -> Option<AtaLba28Regs> {
    if !is_allowed_ata_pio_ro(cmd) || lba > 0x0FFF_FFFF {
        return None;
    }
    if cmd == ATA_PIO_RO_READ28 && sectors == 0 {
        return None;
    }
    let drive_base = if slave { 0xF0u8 } else { 0xE0u8 }; // LBA mode bit (0x40) | legacy 0xA0 | DRV
    Some(AtaLba28Regs {
        sector_count: sectors,
        lba_lo: (lba & 0xFF) as u8,
        lba_mid: ((lba >> 8) & 0xFF) as u8,
        lba_hi: ((lba >> 16) & 0xFF) as u8,
        drive_head: drive_base | (((lba >> 24) & 0x0F) as u8),
        command: cmd,
    })
}

/// Self-test for ATA PIO LBA28 encoding, bounds checks & strict write-opcode rejection.
pub fn ata_ro_abi_self_test() -> bool {
    let ok_read = encode_ata_lba28_regs(ATA_PIO_RO_READ28, 0x0A1B_2C3D, 4, false)
        == Some(AtaLba28Regs {
            sector_count: 4,
            lba_lo: 0x3D,
            lba_mid: 0x2C,
            lba_hi: 0x1B,
            drive_head: 0xEA,
            command: ATA_PIO_RO_READ28,
        });
    let ok_id = encode_ata_lba28_regs(ATA_PIO_RO_IDENTIFY, 0, 0, true)
        .map(|r| r.drive_head == 0xF0 && r.command == ATA_PIO_RO_IDENTIFY)
        .unwrap_or(false);
    // Reject WRITE SECTORS (0x30), overflowed LBA28 & zero-sector READ
    let ok_guard = encode_ata_lba28_regs(0x30, 0, 1, false).is_none()
        && encode_ata_lba28_regs(ATA_PIO_RO_READ28, 0x1000_0000, 1, false).is_none()
        && encode_ata_lba28_regs(ATA_PIO_RO_READ28, 1, 0, false).is_none();

    ok_read && ok_id && ok_guard
}


/// Constructs validated, strictly read-only ATA PIO LBA28 registers for `ATA_PIO_RO_READ28`,
/// enforcing `STORAGE_READ_ONLY_ENFORCED`, 28-bit LBA bounds, and non-zero sector count.
pub fn ata_build_ro_pio_read(lba: u32, sectors: u8, slave: bool) -> Option<AtaLba28Regs> {
    if !crate::hal::STORAGE_READ_ONLY_ENFORCED {
        return None;
    }
    if !is_allowed_ata_pio_ro(ATA_PIO_RO_READ28) || sectors == 0 || lba >= (1u32 << 28) {
        return None;
    }
    encode_ata_lba28_regs(ATA_PIO_RO_READ28, lba, sectors, slave)
}

pub fn ata_ro_packet_self_test() -> bool {
    let ok_master = ata_build_ro_pio_read(128, 2, false).is_some();
    let ok_slave = ata_build_ro_pio_read(2048, 1, true).is_some();
    let bad_zero = ata_build_ro_pio_read(128, 0, false).is_none();
    let bad_lba = ata_build_ro_pio_read(1u32 << 28, 1, false).is_none();
    let write_blocked = !is_allowed_ata_pio_ro(0x30) && !is_allowed_ata_pio_ro(0x34) && !is_allowed_ata_pio_ro(0xE7);
    ok_master && ok_slave && bad_zero && bad_lba && write_blocked
}


/// Returns `true` when ATA status indicates not busy (`BSY=0`), no error/fault
/// (`DF=0`, `ERR=0`), and drive/data ready (`DRDY=1`, `DRQ=1`).
pub fn ata_status_is_ready(status: u8) -> bool {
    (status & 0x80) == 0 && (status & 0x21) == 0 && (status & 0x48) == 0x48
}

/// Returns `true` when ATA Device Fault (`DF`) or Error (`ERR`) bits are set.
pub fn ata_status_has_fault(status: u8) -> bool {
    (status & 0x21) != 0
}

pub fn ata_status_decode_self_test() -> bool {
    ata_status_is_ready(0x58)
        && !ata_status_is_ready(0xD8)
        && !ata_status_is_ready(0x59)
        && ata_status_has_fault(0x01)
        && ata_status_has_fault(0x20)
        && !ata_status_has_fault(0x58)
}


/// Returns `true` when `lba` fits in standard 28-bit ATA PIO addressing (`0..=0x0FFF_FFFF`).
pub fn ata_lba28_in_bounds(lba: u32) -> bool {
    lba <= 0x0FFF_FFFF
}

pub fn ata_lba28_bounds_self_test() -> bool {
    ata_lba28_in_bounds(0)
        && ata_lba28_in_bounds(0x0FFF_FFFF)
        && !ata_lba28_in_bounds(0x1000_0000)
        && !ata_lba28_in_bounds(u32::MAX)
}


/// Strict read-only ATA PIO command allowlist (`0x20`, `0x24`, `0xEC`).
pub fn ata_is_allowed_pio_ro_cmd(cmd: u8) -> bool {
    matches!(cmd, 0x20 | 0x24 | 0xEC)
}

pub fn ata_pio_ro_cmd_self_test() -> bool {
    ata_is_allowed_pio_ro_cmd(0x20)
        && ata_is_allowed_pio_ro_cmd(0x24)
        && ata_is_allowed_pio_ro_cmd(0xEC)
        && !ata_is_allowed_pio_ro_cmd(0x30)
        && !ata_is_allowed_pio_ro_cmd(0x34)
        && !ata_is_allowed_pio_ro_cmd(0xE7)
}


/// Converts a 512-byte sector count to total bytes, or `None` on overflow.
pub fn ata_sector_count_to_bytes(sectors: u32) -> Option<u32> {
    sectors.checked_mul(512)
}

pub fn ata_sec_bytes_self_test() -> bool {
    ata_sector_count_to_bytes(0) == Some(0)
        && ata_sector_count_to_bytes(1) == Some(512)
        && ata_sector_count_to_bytes(8) == Some(4096)
        && ata_sector_count_to_bytes(u32::MAX).is_none()
}
