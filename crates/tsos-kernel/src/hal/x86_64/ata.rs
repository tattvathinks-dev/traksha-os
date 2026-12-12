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
