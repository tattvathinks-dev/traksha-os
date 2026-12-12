use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use tsos_identity::{ATTRIBUTION_BANNER, VERSION};

use crate::discovery::{BootMode, HardwareProfile};

pub struct Vfs {
    files: BTreeMap<String, Vec<u8>>,
    max_files: usize,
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

        // Portable TSOS Universal App bytecode: [QuerySysInfo(0x01), PrintIdentity(0x02), Halt(0xFF)]
        files.insert("/apps/sysinfo.tsos".to_string(), alloc::vec![0x01, 0x02, 0xFF]);

        Self { files, max_files }
    }

    pub fn list(&self) -> impl Iterator<Item = (&String, &Vec<u8>)> {
        self.files.iter()
    }

    pub fn read(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(|v| v.as_slice())
    }

    pub fn write(&mut self, path: &str, data: &[u8]) -> Result<(), &'static str> {
        if path == "/etc/identity" {
            return Err("Permission denied: /etc/identity is immutable");
        }
        if !self.files.contains_key(path) && self.files.len() >= self.max_files {
            return Err("VFS limit reached for active BootMode");
        }
        self.files.insert(path.to_string(), data.to_vec());
        Ok(())
    }

    pub fn remove(&mut self, path: &str) -> Result<(), &'static str> {
        if path == "/etc/identity" {
            return Err("Permission denied: /etc/identity is immutable");
        }
        if self.files.remove(path).is_some() {
            Ok(())
        } else {
            Err("File not found")
        }
    }
}
