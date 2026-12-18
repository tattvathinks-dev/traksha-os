use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use tsos_identity::{ATTRIBUTION_BANNER, VERSION};
use tsos_vm::{APP_ADAPT, APP_CALC, APP_SYSINFO};

use crate::discovery::{BootMode, HardwareProfile};
use crate::hal::x86_64::{ahci::AhciDisk, ata, pci::PciDevice};
use crate::memory::AdaptiveMemoryManager;

const TSFS_MAGIC: &[u8; 8] = b"TSFS0001";
const MAX_DISK_FILES: usize = 32;

pub struct Vfs {
    files: BTreeMap<String, Vec<u8>>,
    max_files: usize,
    pub disk_backed: bool,
    pub loaded_from_disk: usize,
    ahci_disk: Option<AhciDisk>,
}

impl Vfs {
    pub fn init(profile: &HardwareProfile) -> Self {
        let max_files = match profile.boot_mode {
            BootMode::Embedded => 16,
            _ => 256,
        };

        let mut files = BTreeMap::new();
        files.insert(
            "/etc/identity".to_string(),
            format!("{}\nVersion: {}\nArch: x86_64\n", ATTRIBUTION_BANNER, VERSION).into_bytes(),
        );
        files.insert(
            "/etc/policy".to_string(),
            format!(
                "policy={}\nusable_ram_mib={}\ncpu_cores={}\n",
                profile.boot_mode.as_str(),
                profile.usable_ram_mib,
                profile.cpu_count
            )
            .into_bytes(),
        );
        // Universal TSVM apps (same binary runs on x86_64, RISC-V 64, and ARM64)
        files.insert("/apps/sysinfo.tsos".to_string(), APP_SYSINFO.to_vec());
        files.insert("/apps/calc.tsvm".to_string(), APP_CALC[..19].to_vec());
        files.insert("/apps/adapt.tsvm".to_string(), APP_ADAPT.to_vec());

        let disk_backed = ata::disk_present();
        let mut loaded_from_disk = 0;

        if disk_backed {
            let mut sb = [0u8; 512];
            if ata::read_sector(0, &mut sb) && &sb[0..8] == TSFS_MAGIC {
                let count = u32::from_le_bytes([sb[8], sb[9], sb[10], sb[11]]) as usize;
                for idx in 0..core::cmp::min(count, MAX_DISK_FILES) {
                    let mut sec = [0u8; 512];
                    if ata::read_sector((idx + 1) as u32, &mut sec) {
                        let name_end = sec[0..64].iter().position(|&b| b == 0).unwrap_or(64);
                        if let Ok(name) = core::str::from_utf8(&sec[0..name_end]) {
                            let len = u32::from_le_bytes([sec[64], sec[65], sec[66], sec[67]]) as usize;
                            let data_len = core::cmp::min(len, 444);
                            if !name.is_empty() && name != "/etc/identity" {
                                files.insert(name.to_string(), sec[68..68 + data_len].to_vec());
                                loaded_from_disk += 1;
                            }
                        }
                    }
                }
            }
        }

        Self {
            files,
            max_files,
            disk_backed,
            loaded_from_disk,
            ahci_disk: None,
        }
    }


    pub fn try_mount_ahci(
        &mut self,
        pci_devs: &[PciDevice],
        mem: &mut AdaptiveMemoryManager,
        hhdm: u64,
    ) -> bool {
        if self.disk_backed {
            return false;
        }
        let disk = match AhciDisk::open_first(pci_devs, mem, hhdm) {
            Some(d) => d,
            None => return false,
        };
        let mut sb = [0u8; 512];
        if disk.read_sector(0, &mut sb) && &sb[0..8] == TSFS_MAGIC {
            let count = u32::from_le_bytes([sb[8], sb[9], sb[10], sb[11]]) as usize;
            for idx in 0..core::cmp::min(count, MAX_DISK_FILES) {
                let mut sec = [0u8; 512];
                if disk.read_sector((idx + 1) as u64, &mut sec) {
                    let name_end = sec[0..64].iter().position(|&b| b == 0).unwrap_or(64);
                    if let Ok(name) = core::str::from_utf8(&sec[0..name_end]) {
                        let len = u32::from_le_bytes([sec[64], sec[65], sec[66], sec[67]]) as usize;
                        let data_len = core::cmp::min(len, 444);
                        if !name.is_empty() && name != "/etc/identity" {
                            self.files.insert(name.to_string(), sec[68..68 + data_len].to_vec());
                            self.loaded_from_disk += 1;
                        }
                    }
                }
            }
        }
        self.ahci_disk = Some(disk);
        self.disk_backed = true;
        true
    }

    pub fn sync_disk(&self) -> bool {
        if !self.disk_backed {
            return false;
        }
        let mut count: usize = 0;
        for (path, data) in &self.files {
            if path.starts_with("/etc/") || path.starts_with("/apps/") {
                continue;
            }
            if count >= MAX_DISK_FILES {
                break;
            }
            let mut sec = [0u8; 512];
            let name_bytes = path.as_bytes();
            let nlen = core::cmp::min(name_bytes.len(), 63);
            sec[0..nlen].copy_from_slice(&name_bytes[0..nlen]);
            let dlen = core::cmp::min(data.len(), 444);
            sec[64..68].copy_from_slice(&(dlen as u32).to_le_bytes());
            sec[68..68 + dlen].copy_from_slice(&data[0..dlen]);
            if let Some(ref d) = self.ahci_disk { d.write_sector((count + 1) as u64, &sec); } else { ata::write_sector((count + 1) as u32, &sec); }
            count += 1;
        }

        let mut sb = [0u8; 512];
        sb[0..8].copy_from_slice(TSFS_MAGIC);
        sb[8..12].copy_from_slice(&(count as u32).to_le_bytes());
        if let Some(ref d) = self.ahci_disk { d.write_sector(0, &sb) } else { ata::write_sector(0, &sb) }
    }

    pub fn list(&self) -> impl Iterator<Item = (&String, &Vec<u8>)> {
        self.files.iter()
    }

    pub fn read(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(|v| v.as_slice())
    }

    pub fn write(&mut self, path: &str, data: &[u8]) -> Result<bool, &'static str> {
        if path == "/etc/identity" {
            return Err("Permission denied: /etc/identity is immutable");
        }
        if !self.files.contains_key(path) && self.files.len() >= self.max_files {
            return Err("VFS limit reached for active BootMode");
        }
        self.files.insert(path.to_string(), data.to_vec());
        Ok(self.sync_disk())
    }

    pub fn remove(&mut self, path: &str) -> Result<bool, &'static str> {
        if path == "/etc/identity" {
            return Err("Permission denied: /etc/identity is immutable");
        }
        if self.files.remove(path).is_some() {
            Ok(self.sync_disk())
        } else {
            Err("File not found")
        }
    }
}
