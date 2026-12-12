use core::arch::asm;

const PCI_CONFIG_ADDR: u16 = 0xCF8;
const PCI_CONFIG_DATA: u16 = 0xCFC;

#[inline]
unsafe fn outl(port: u16, val: u32) {
    asm!("out dx, eax", in("dx") port, in("eax") val, options(nomem, nostack, preserves_flags));
}

#[inline]
unsafe fn inl(port: u16) -> u32 {
    let val: u32;
    asm!("in eax, dx", out("eax") val, in("dx") port, options(nomem, nostack, preserves_flags));
    val
}

#[inline]
unsafe fn inb(port: u16) -> u8 {
    let val: u8;
    asm!("in al, dx", out("al") val, in("dx") port, options(nomem, nostack, preserves_flags));
    val
}

#[inline]
unsafe fn outb(port: u16, val: u8) {
    asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack, preserves_flags));
}

pub fn read_u32(bus: u8, slot: u8, func: u8, offset: u8) -> u32 {
    let addr: u32 = (1u32 << 31)
        | ((bus as u32) << 16)
        | ((slot as u32) << 11)
        | ((func as u32) << 8)
        | ((offset as u32) & 0xFC);
    unsafe {
        outl(PCI_CONFIG_ADDR, addr);
        inl(PCI_CONFIG_DATA)
    }
}

#[derive(Copy, Clone)]
pub struct PciDevice {
    pub bus: u8,
    pub slot: u8,
    pub vendor_id: u16,
    pub device_id: u16,
    pub class_id: u8,
    pub subclass_id: u8,
    pub bar0: u32,
}

impl PciDevice {
    pub fn label(&self) -> &'static str {
        match (self.vendor_id, self.device_id) {
            (0x8086, 0x1237) => "Intel 440FX Host Bridge",
            (0x8086, 0x7000) => "Intel PIIX3 ISA Bridge",
            (0x8086, 0x7010) => "Intel PIIX3 IDE Controller",
            (0x8086, 0x7113) => "Intel PIIX4 ACPI Power",
            (0x1234, 0x1111) => "QEMU Bochs VGA Display",
            (0x1AF4, 0x1000) | (0x1AF4, 0x1041) => "VirtIO Network Adapter",
            (0x8086, 0x100E) => "Intel e1000 Gigabit NIC",
            _ => match (self.class_id, self.subclass_id) {
                (0x02, _) => "Network Controller",
                (0x01, _) => "Storage Controller",
                (0x03, _) => "Display Controller",
                (0x06, _) => "PCI Bridge",
                _ => "PCI Device",
            },
        }
    }
}

pub fn scan_bus0(out: &mut [PciDevice; 16]) -> usize {
    let mut count = 0;
    for slot in 0..32u8 {
        let id = read_u32(0, slot, 0, 0x00);
        let vendor_id = (id & 0xFFFF) as u16;
        if vendor_id == 0xFFFF {
            continue;
        }
        let device_id = ((id >> 16) & 0xFFFF) as u16;
        let class_reg = read_u32(0, slot, 0, 0x08);
        let class_id = ((class_reg >> 24) & 0xFF) as u8;
        let subclass_id = ((class_reg >> 16) & 0xFF) as u8;
        let bar0 = read_u32(0, slot, 0, 0x10);

        if count < out.len() {
            out[count] = PciDevice {
                bus: 0,
                slot,
                vendor_id,
                device_id,
                class_id,
                subclass_id,
                bar0,
            };
            count += 1;
        }
    }
    count
}

pub fn probe_virtio_net_mac(devices: &[PciDevice]) -> Option<[u8; 6]> {
    for dev in devices {
        if dev.vendor_id == 0x1AF4 && (dev.device_id == 0x1000 || dev.device_id == 0x1041) {
            if (dev.bar0 & 0x01) == 1 {
                let io_base = (dev.bar0 & !0x03) as u16;
                unsafe {
                    outb(io_base + 0x12, 0x00); // Reset
                    outb(io_base + 0x12, 0x03); // ACKNOWLEDGE | DRIVER
                    let mut mac = [0u8; 6];
                    for (i, byte) in mac.iter_mut().enumerate() {
                        *byte = inb(io_base + 0x14 + (i as u16));
                    }
                    return Some(mac);
                }
            }
        }
    }
    None
}
