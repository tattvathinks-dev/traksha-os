#![no_std]
#![no_main]

extern crate alloc;

mod discovery;
mod desktop;
mod fb;
mod font;
mod gfx;
mod gpt;
mod input;
mod ipc;
mod calc;
mod notes;
mod wm;
mod hal;
mod heap;
mod memory;
mod net;
mod runtime;
mod scheduler;
mod shell;
mod task;
mod usermode;
mod vault;
mod vfs;

use core::fmt::Write;
use core::panic::PanicInfo;
use discovery::BootMode;
use fb::FbConsole;
use hal::x86_64::{gdt, pci, rtc, serial::SerialPort, timer, virtio_net::VirtioNet};
use heap::KernelHeap;
use memory::AdaptiveMemoryManager;
use vfs::Vfs;
use tsos_identity::{ATTRIBUTION_BANNER, VERSION};

#[global_allocator]
static HEAP: KernelHeap = KernelHeap::new();

#[used]
#[link_section = ".requests"]
static BASE_REVISION: [u64; 3] = [0xf9562b2d5c95a6c8, 0x6a7b384944536bdc, 2];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    SerialPort::init();
    let mut serial = SerialPort;
    let mut fb = FbConsole::init();

    gdt::init();
    usermode::init_syscalls();

    let profile = discovery::probe_hardware();
    let mut mem = AdaptiveMemoryManager::init(&profile);
    let heap_kib = HEAP.init(&profile, &mut mem);
    let mut vfs = Vfs::init(&profile);
    let (free_frames, total_frames) = mem.stats();

    let mut pci_buf = [pci::PciDevice {
        bus: 0, slot: 0, func: 0, vendor_id: 0, device_id: 0, class_id: 0, subclass_id: 0, bar0: 0,
    }; 64];
    let pci_count = pci::scan_all(&mut pci_buf);
    let pci_devs = &pci_buf[..pci_count];
    let _ahci_mounted = vfs.try_mount_ahci(pci_devs, &mut mem, profile.hhdm_offset);

    let nic = if profile.boot_mode != BootMode::Embedded {
        VirtioNet::init(pci_devs, &mut mem, profile.hhdm_offset)
    } else {
        None
    };
    let mut e1000_link_up = false;
    if nic.is_none() {
        if let Some(d) = pci_devs.iter().find(|d| hal::x86_64::e1000::is_intel_e1000_pci_id(d.vendor_id, d.device_id)) {
            let bar0_phys = d.read_bar64(0) & !0xFu64;
            if let Some(mmio_ptr) = hal::x86_64::mmio::map_mmio(bar0_phys, 0x1000, &mut mem, profile.hhdm_offset) {
                pci::enable_bus_master(d);
                e1000_link_up = unsafe { hal::x86_64::e1000::is_link_up(mmio_ptr as usize) };
                let mac = unsafe { hal::x86_64::e1000::read_mac(mmio_ptr as usize) };
                let dma_ok = unsafe { hal::x86_64::e1000::enable_rx_tx_dma(mmio_ptr as usize, &mut mem, profile.hhdm_offset) };
                let _ = writeln!(
                    serial,
                    "[NET] Intel e1000 ({:04X}:{:04X}) BAR0={:#x} LINK={} MAC={:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X} DMA={}",
                    d.vendor_id,
                    d.device_id,
                    bar0_phys,
                    if e1000_link_up { "UP" } else { "DOWN" },
                    mac[0], mac[1], mac[2], mac[3], mac[4], mac[5],
                    if dma_ok { "RX8/TX8" } else { "FAIL" }
                );
                if dma_ok && e1000_link_up {
                    if let Some(lease) = unsafe { hal::x86_64::e1000::dhcp_probe_live(mmio_ptr as usize, mac, &mut mem, profile.hhdm_offset) } {
                        let _ = writeln!(
                            serial,
                            "[NET] DHCP OFFER IP={}.{}.{}.{} GW={}.{}.{}.{} DNS={}.{}.{}.{}",
                            lease.yiaddr[0], lease.yiaddr[1], lease.yiaddr[2], lease.yiaddr[3],
                            lease.router[0], lease.router[1], lease.router[2], lease.router[3],
                            lease.dns[0], lease.dns[1], lease.dns[2], lease.dns[3]
                        );
                        if let Some((gw_mac, ttl)) = unsafe { hal::x86_64::e1000::arp_and_ping_live(mmio_ptr as usize, mac, lease.yiaddr, lease.router, 1, &mut mem, profile.hhdm_offset) } {
                            hal::x86_64::e1000::cache_live_state(mmio_ptr as usize, mac, lease.yiaddr, lease.router, lease.dns, gw_mac);
                            let _ = writeln!(
                                serial,
                                "[NET] ICMP ECHO REPLY FROM {}.{}.{}.{} MAC={:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X} SEQ=1 TTL={}",
                                lease.router[0], lease.router[1], lease.router[2], lease.router[3],
                                gw_mac[0], gw_mac[1], gw_mac[2], gw_mac[3], gw_mac[4], gw_mac[5],
                                ttl
                            );
                            match unsafe { hal::x86_64::e1000::dns_query_live(mmio_ptr as usize, mac, gw_mac, lease.yiaddr, lease.dns, "example.com", 0x5454, &mut mem, profile.hhdm_offset) } {
                                Some(ip) => {
                                    let _ = writeln!(
                                        serial,
                                        "[NET] DNS A example.com -> {}.{}.{}.{} (via {}.{}.{}.{})",
                                        ip[0], ip[1], ip[2], ip[3],
                                        lease.dns[0], lease.dns[1], lease.dns[2], lease.dns[3]
                                    );
                                }
                                None => {
                                    let _ = writeln!(
                                        serial,
                                        "[NET] DNS A example.com -> TIMEOUT (via {}.{}.{}.{})",
                                        lease.dns[0], lease.dns[1], lease.dns[2], lease.dns[3]
                                    );
                                }
                            }
                        }
                    }
                }
            } else {
                let _ = writeln!(
                    serial,
                    "[NET] Intel e1000 detected ({:04X}:{:04X}) — BAR0 unmapped",
                    d.vendor_id, d.device_id
                );
            }
        } else if let Some(d) = pci_devs.iter().find(|d| d.class_id == 0x02 && d.subclass_id == 0x00) {
            let kind = net::classify_nic(d.vendor_id, d.device_id);
            let _ = writeln!(
                serial,
                "[NET] {}: Detected {} ({:04x}:{:04x}) — driver pending [{}]",
                vault::ERR_NIC_UNSUPPORTED,
                net::nic_model_name(d.vendor_id, d.device_id),
                d.vendor_id,
                d.device_id,
                kind.driver_status().as_str()
            );
        }
    }
    wm::sync_net_ui(nic.is_some() || e1000_link_up);

    let _ = writeln!(serial, "============================================================");
    let _ = writeln!(serial, "{}", ATTRIBUTION_BANNER);
    let dt = rtc::now_utc();
    let _ = writeln!(serial, "[TSOS-BOOT] Kernel Version : {}", VERSION);
    let _ = writeln!(serial, "[TSOS-RTC]  Boot Time (UTC): {:04}-{:02}-{:02} {:02}:{:02}:{:02}", dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second);
    let _ = writeln!(serial, "[TSOS-MODE] Active Policy  : {}", profile.boot_mode.as_str());
    let _ = writeln!(serial, "[TSOS-MEM]  Heap / Frames  : {} KiB heap | {} / {} free", heap_kib, free_frames, total_frames);
    let _ = writeln!(serial, "[TSOS-DISK] ATA Storage    : {} ({} file(s) loaded)", if vfs.disk_backed { "ONLINE (TSFS)" } else { "NONE" }, vfs.loaded_from_disk);
    let _ = writeln!(serial, "[TSOS-PCI]  Bus 0 Scan     : {} device(s) detected", pci_count);
    if let Some(ref dev) = nic {
        let m = dev.mac;
        let _ = writeln!(serial, "[TSOS-NET]  VirtIO-Net UP  : 10.0.2.15 | MAC {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5]);
    }

    if let Some(ref mut f) = fb {
        // Keep PCI/Bus 0 hardware-map & MMIO probe logs on COM1 serial only
        // so text never bleeds over the GUI / Exam Vault framebuffer header.
        let _ = writeln!(serial, "VERSION : {} - ARCH: X86_64", VERSION);
        let _ = writeln!(serial, "POLICY  : {}", profile.boot_mode.as_str());
        let _ = writeln!(serial, "PCI BUS : {} DEVICES DETECTED", pci_count);
        let _ = writeln!(serial, "");
        let _ = writeln!(serial, "=== AUTO-BOOT HARDWARE MAP (NO KEYBOARD NEEDED) ===");
        for d in pci_devs {
            let tag = match (d.class_id, d.subclass_id) {
                (0x01, 0x08) => "NVME SSD",
                (0x01, 0x06) => "AHCI SATA",
                (0x0C, 0x03) => "USB XHCI",
                (0x0C, 0x80) => "I2C/SER ",
                (0x0C, 0x05) => "SMBUS   ",
                (0x02, 0x00) => "ETHERNET",
                (0x02, 0x80) => "WIFI    ",
                (0x03, _)    => "GPU     ",
                (0x04, _)    => "AUDIO   ",
                (0x06, _)    => "BRIDGE  ",
                (0x07, _)    => "MEI/COMM",
                (0x11, _)    => "SENSOR  ",
                _            => "DEVICE  ",
            };
            let _ = writeln!(
                serial,
                "  {:02X}:{:02X}.{}  [{:04X}:{:04X}]  C={:02X}:{:02X}  {}",
                d.bus, d.slot, d.func, d.vendor_id, d.device_id, d.class_id, d.subclass_id, tag
            );
        }
        let _ = writeln!(serial, "");
        let _ = writeln!(serial, "=== LIVE MMIO PROBES (READ-ONLY) ===");
        for d in pci_devs {
            if d.class_id == 0x01 && d.subclass_id == 0x08 {
                let bar = d.read_bar64(0);
                if bar != 0 && bar < 0x1_0000_0000 {
                    let mmio = (bar + profile.hhdm_offset) as *const u8;
                    unsafe {
                        let cap = (mmio.add(0x00) as *const u64).read_volatile();
                        let vs = (mmio.add(0x08) as *const u32).read_volatile();
                        let csts = (mmio.add(0x1C) as *const u32).read_volatile();
                        let maj = (vs >> 16) & 0xFFFF;
                        let min = (vs >> 8) & 0xFF;
                        let mqes = (cap & 0xFFFF) + 1;
                        let rdy = csts & 1;
                        let _ = writeln!(
                            serial,
                            "  [NVME {:02X}:{:02X}.{}] BAR0={:#x} v{}.{} MQES={} RDY={}",
                            d.bus, d.slot, d.func, bar, maj, min, mqes, rdy
                        );
                    }
                } else {
                    let _ = writeln!(serial, "  [NVME {:02X}:{:02X}.{}] BAR0={:#x} (unmapped)", d.bus, d.slot, d.func, bar);
                }
            }
            if d.class_id == 0x0C && d.subclass_id == 0x03 && d.prog_if() == 0x30 {
                let bar = d.read_bar64(0);
                if let Some(mmio) = crate::hal::x86_64::mmio::map_mmio(bar, 0x1000, &mut mem, profile.hhdm_offset) {
                    unsafe {
                        let cap_len = mmio.add(0x00).read_volatile();
                        let ver = (mmio.add(0x02) as *const u16).read_volatile();
                        let hcs1 = (mmio.add(0x04) as *const u32).read_volatile();
                        let slots = hcs1 & 0xFF;
                        let ports = (hcs1 >> 24) & 0xFF;
                        let _ = writeln!(
                            serial,
                            "  [XHCI {:02X}:{:02X}.{}] BAR0={:#x} v{}.{:02x} cap={}B slots={} ports={}",
                            d.bus, d.slot, d.func, bar, (ver >> 8) & 0xFF, ver & 0xFF, cap_len, slots, ports
                        );
                    }
                } else {
                    let _ = writeln!(serial, "  [XHCI {:02X}:{:02X}.{}] BAR0={:#x} (unmapped)", d.bus, d.slot, d.func, bar);
                }
            }
        }
        let usb_conn_boot = crate::hal::x86_64::xhci::scan_root_ports(pci_devs, &mut mem, profile.hhdm_offset, &mut serial);
        let nvme_id_boot = crate::hal::x86_64::nvme::identify_first(pci_devs, &mut mem, profile.hhdm_offset, &mut serial);
        let _ = crate::hal::x86_64::xhci::init_and_noop(pci_devs, &mut mem, profile.hhdm_offset, &mut serial);
        crate::hal::x86_64::tigerlake::probe_summary(pci_devs, profile.hhdm_offset, &mut serial);
        let input_ok = input::self_test();
        let _ = writeln!(serial, "  [INPUT] Queue 64-slot + HID Boot decoder: {}", if input_ok { "PASS" } else { "FAIL" });
        let nist_ok = tsos_vm::sha256::self_test();
        let mut tsvm_ok = 0usize;
        for (bytes, expected) in [
            (&tsos_vm::APP_CALC[..], tsos_vm::sha256::HASH_CALC),
            (&tsos_vm::APP_ADAPT[..], tsos_vm::sha256::HASH_ADAPT),
            (&tsos_vm::APP_SYSINFO[..], tsos_vm::sha256::HASH_SYSINFO),
        ] {
            if tsos_vm::sha256::verify_bytes(bytes, expected) { tsvm_ok += 1; }
        }
        let _ = writeln!(serial, "");
        let _ = writeln!(serial, "[CERT] SHA-256={}  TSVM={}/3  STATUS={}",
            if nist_ok { "PASS" } else { "FAIL" },
            tsvm_ok,
            if nist_ok && tsvm_ok == 3 { "READY" } else { "CHECK" }
        );
        let _ = writeln!(serial, "=== END REPORT (HOLD POWER 5S TO RETURN TO WINDOWS) ===");
        if let Some(ref dev) = nic {
            let m = dev.mac;
            let _ = writeln!(serial, "NET UP  : 10.0.2.15 (MAC {:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X})", m[0], m[1], m[2], m[3], m[4], m[5]);
        }
        let mut nvme_c = 0usize;
        let mut xhci_c = 0usize;
        let mut has_wifi = false;
        let mut has_audio = false;
        let mut has_sd = false;
        for d in pci_devs.iter() {
            if d.class_id == 0x01 && d.subclass_id == 0x08 { nvme_c += 1; }
            if d.class_id == 0x0C && d.subclass_id == 0x03 && d.prog_if() == 0x30 { xhci_c += 1; }
            if d.vendor_id == 0x8086 && d.device_id == 0xA0F0 { has_wifi = true; }
            if d.vendor_id == 0x8086 && d.device_id == 0xA0C8 { has_audio = true; }
            if d.vendor_id == 0x10EC && d.device_id == 0x525A { has_sd = true; }
        }
        f.render_dashboard(&crate::fb::DashboardState {
            pci_count: pci_devs.len(),
            nvme_count: nvme_c,
            nvme_id_ok: nvme_id_boot,
            xhci_count: xhci_c,
            usb_connected: usb_conn_boot,
            has_wifi,
            has_audio,
            has_sd,
            nist_ok,
            tsvm_ok,
            net_up: nic.is_some(),
        });
    }

    scheduler::start_scheduler(&profile);
    timer::init();
    let _ = writeln!(serial, "============================================================");

    shell::run_shell(&profile, &mut mem, &mut vfs, pci_devs, nic, fb.as_mut());
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    let mut serial = SerialPort;
    let _ = writeln!(serial, "\n[TSOS-PANIC] {} — {}", ATTRIBUTION_BANNER, info);
    loop {
        unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) }
    }
}
