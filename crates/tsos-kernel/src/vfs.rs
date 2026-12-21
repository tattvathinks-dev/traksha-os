use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use tsos_identity::{ATTRIBUTION_BANNER, VERSION};
use tsos_vm::{APP_ADAPT, APP_CALC, APP_SYSINFO};

use crate::discovery::{BootMode, HardwareProfile};
use crate::hal::x86_64::{ahci::AhciDisk, ata, pci::PciDevice};
use crate::memory::AdaptiveMemoryManager;

const TSFS_MAGIC_V1: &[u8; 8] = b"TSFS0001";
const TSFS_MAGIC_V2: &[u8; 8] = b"TSFS0002";
const MAX_DISK_FILES: usize = 32;
const DATA_START_LBA: u32 = 33;
const MAX_FILE_BYTES: usize = 65536; // 64 KiB max per file

pub struct Vfs {
    files: BTreeMap<String, Vec<u8>>,
    max_files: usize,
    pub disk_backed: bool,
    pub loaded_from_disk: usize,
    ahci_disk: Option<AhciDisk>,
    pub read_only: bool,
}

impl Vfs {
    fn read_raw(&self, lba: u32, buf: &mut [u8; 512]) -> bool {
        if let Some(ref d) = self.ahci_disk {
            d.read_sector(lba as u64, buf)
        } else {
            ata::read_sector(lba, buf)
        }
    }

    fn write_raw(&self, lba: u32, buf: &[u8; 512]) -> bool {
        if crate::hal::STORAGE_READ_ONLY_ENFORCED {
            return false;
        }
        if let Some(ref d) = self.ahci_disk {
            d.write_sector(lba as u64, buf)
        } else {
            ata::write_sector(lba, buf)
        }
    }

    fn load_from_backend(&mut self) {
        let mut sb = [0u8; 512];
        if !self.read_raw(0, &mut sb) {
            return;
        }
        if &sb[0..8] == TSFS_MAGIC_V2 {
            let count = u32::from_le_bytes([sb[8], sb[9], sb[10], sb[11]]) as usize;
            for idx in 0..core::cmp::min(count, MAX_DISK_FILES) {
                let mut dir = [0u8; 512];
                if self.read_raw((idx + 1) as u32, &mut dir) {
                    let name_end = dir[0..64].iter().position(|&b| b == 0).unwrap_or(64);
                    if let Ok(name) = core::str::from_utf8(&dir[0..name_end]) {
                        let size = u32::from_le_bytes([dir[64], dir[65], dir[66], dir[67]]) as usize;
                        let start_lba = u32::from_le_bytes([dir[68], dir[69], dir[70], dir[71]]);
                        let sec_count = u32::from_le_bytes([dir[72], dir[73], dir[74], dir[75]]) as usize;
                        let dlen = core::cmp::min(size, MAX_FILE_BYTES);
                        if !name.is_empty() && name != "/etc/identity" && start_lba >= DATA_START_LBA {
                            let mut data = vec![0u8; 0];
                            data.reserve(sec_count * 512);
                            for s in 0..sec_count {
                                let mut blk = [0u8; 512];
                                if self.read_raw(start_lba + s as u32, &mut blk) {
                                    data.extend_from_slice(&blk);
                                }
                            }
                            data.truncate(dlen);
                            self.files.insert(name.to_string(), data);
                            self.loaded_from_disk += 1;
                        }
                    }
                }
            }
        } else if &sb[0..8] == TSFS_MAGIC_V1 {
            // Backward-compatible TSFS0001 reader (auto-upgrades to TSFS0002 on next write)
            let count = u32::from_le_bytes([sb[8], sb[9], sb[10], sb[11]]) as usize;
            for idx in 0..core::cmp::min(count, MAX_DISK_FILES) {
                let mut sec = [0u8; 512];
                if self.read_raw((idx + 1) as u32, &mut sec) {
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
    }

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
        files.insert("/apps/sysinfo.tsos".to_string(), APP_SYSINFO.to_vec());
        files.insert("/apps/calc.tsvm".to_string(), APP_CALC[..19].to_vec());
        files.insert("/apps/adapt.tsvm".to_string(), APP_ADAPT.to_vec());

        let disk_backed = ata::disk_present();
        let mut vfs = Self {
            files,
            max_files,
            disk_backed,
            loaded_from_disk: 0,
            ahci_disk: None,
            read_only: false,
        };
        if disk_backed {
            vfs.load_from_backend();
        }
        vfs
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
        self.ahci_disk = Some(disk);
        self.disk_backed = true;
        self.load_from_backend();
        true
    }

    pub fn sync_disk(&self) -> bool {
        if !self.disk_backed {
            return false;
        }
        let mut count: usize = 0;
        let mut next_lba: u32 = DATA_START_LBA;

        for (path, data) in &self.files {
            if path.starts_with("/etc/") || path.starts_with("/apps/") {
                continue;
            }
            if count >= MAX_DISK_FILES {
                break;
            }
            let dlen = core::cmp::min(data.len(), MAX_FILE_BYTES);
            let sec_count = if dlen == 0 { 0 } else { (dlen + 511) / 512 };
            let start_lba = next_lba;

            for s in 0..sec_count {
                let mut blk = [0u8; 512];
                let off = s * 512;
                let end = core::cmp::min(off + 512, dlen);
                blk[..end - off].copy_from_slice(&data[off..end]);
                self.write_raw(start_lba + s as u32, &blk);
            }
            next_lba += sec_count as u32;

            let mut dir = [0u8; 512];
            let name_bytes = path.as_bytes();
            let nlen = core::cmp::min(name_bytes.len(), 63);
            dir[0..nlen].copy_from_slice(&name_bytes[0..nlen]);
            dir[64..68].copy_from_slice(&(dlen as u32).to_le_bytes());
            dir[68..72].copy_from_slice(&start_lba.to_le_bytes());
            dir[72..76].copy_from_slice(&(sec_count as u32).to_le_bytes());
            self.write_raw((count + 1) as u32, &dir);
            count += 1;
        }

        let mut sb = [0u8; 512];
        sb[0..8].copy_from_slice(TSFS_MAGIC_V2);
        sb[8..12].copy_from_slice(&(count as u32).to_le_bytes());
        self.write_raw(0, &sb)
    }


    pub fn backend_name(&self) -> &'static str {
        if self.ahci_disk.is_some() {
            "AHCI SATA DMA"
        } else if self.disk_backed {
            "ATA PIO (Legacy IDE)"
        } else {
            "RAM-only"
        }
    }

    pub fn disk_stats(&self) -> (usize, usize, usize) {
        let mut files = 0usize;
        let mut sectors = 0usize;
        let mut bytes = 0usize;
        for (path, data) in &self.files {
            if path.starts_with("/etc/") || path.starts_with("/apps/") {
                continue;
            }
            if files >= MAX_DISK_FILES { break; }
            let dlen = core::cmp::min(data.len(), MAX_FILE_BYTES);
            files += 1;
            bytes += dlen;
            sectors += if dlen == 0 { 0 } else { (dlen + 511) / 512 };
        }
        (files, sectors, bytes)
    }

    pub fn copy(&mut self, src: &str, dst: &str) -> Result<bool, &'static str> {
        let data = self.files.get(src).cloned().ok_or("Source file not found")?;
        self.write(dst, &data)
    }

    pub fn list(&self) -> impl Iterator<Item = (&String, &Vec<u8>)> {
        self.files.iter()
    }

    pub fn read(&self, path: &str) -> Option<&[u8]> {
        if !tsos_identity::is_safe_vfs_path(path) {
            return None;
        }
        self.files.get(path).map(|v| v.as_slice())
    }

    pub fn set_read_only(&mut self, ro: bool) {
        self.read_only = ro;
    }

    pub fn mode_str(&self) -> &'static str {
        if self.read_only { "RO GUARD" } else { "RW" }
    }

    pub fn write(&mut self, path: &str, data: &[u8]) -> Result<bool, &'static str> {
        if self.read_only {
            return Err("Read-only protected media");
        }
        if !tsos_identity::is_safe_vfs_path(path) {
            return Err("Invalid or unsafe VFS path");
        }
        if path == "/etc/identity" {
            return Err("Permission denied: /etc/identity is immutable");
        }
        if !self.files.contains_key(path) && self.files.len() >= self.max_files {
            return Err("VFS limit reached for active BootMode");
        }
        self.files.insert(path.to_string(), data.to_vec());
        Ok(self.sync_disk())
    }

    pub fn append(&mut self, path: &str, extra: &[u8]) -> Result<bool, &'static str> {
        if self.read_only {
            return Err("Read-only protected media");
        }
        if !tsos_identity::is_safe_vfs_path(path) {
            return Err("Invalid or unsafe VFS path");
        }
        if path == "/etc/identity" {
            return Err("Permission denied: /etc/identity is immutable");
        }
        if let Some(existing) = self.files.get_mut(path) {
            if existing.len() + extra.len() > MAX_FILE_BYTES {
                return Err("File exceeds MAX_FILE_BYTES");
            }
            existing.extend_from_slice(extra);
        } else {
            if self.files.len() >= self.max_files {
                return Err("VFS limit reached for active BootMode");
            }
            if extra.len() > MAX_FILE_BYTES {
                return Err("File exceeds MAX_FILE_BYTES");
            }
            self.files.insert(path.to_string(), extra.to_vec());
        }
        Ok(self.sync_disk())
    }

    pub fn self_test_rw_and_guard(&mut self) -> bool {
        let prev_ro = self.read_only;
        let probe = "/tmp/.tsos_rw_probe";
        self.read_only = false;
        let ok_w = self.write(probe, b"TSOS-").is_ok();
        let ok_a = self.append(probe, b"OK").is_ok();
        let ok_r = self.read(probe) == Some(&b"TSOS-OK"[..]);
        self.read_only = true;
        let ok_blk_w = self.write(probe, b"BLOCKED").is_err();
        let ok_blk_a = self.append(probe, b"!").is_err();
        let ok_blk_r = self.remove(probe).is_err();
        self.read_only = false;
        let ok_del = self.remove(probe).is_ok();
        self.read_only = prev_ro;
        ok_w && ok_a && ok_r && ok_blk_w && ok_blk_a && ok_blk_r && ok_del
    }

    pub fn remove(&mut self, path: &str) -> Result<bool, &'static str> {
        if self.read_only {
            return Err("Read-only protected media");
        }
        if !tsos_identity::is_safe_vfs_path(path) {
            return Err("Invalid or unsafe VFS path");
        }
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

/// On-disk magic header for Traksha OS read-only/verified TSFS v2 metadata.
pub const TSFS_META_LEN: usize = 20;
pub const TSFS_MAX_PATH_LEN: usize = 64;

/// Computes a fast deterministic 32-bit FNV-1a integrity checksum.
pub fn fnv1a_32(data: &[u8]) -> u32 {
    let mut hash: u32 = 0x811C_9DC5;
    for &b in data {
        hash ^= b as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Fixed 20-byte TSFS0002 superblock metadata summary with FNV-1a checksum.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FsSuperblockMeta {
    pub magic: [u8; 8],
    pub version: u16,
    pub file_count: u16,
    pub total_bytes: u32,
    pub checksum: u32,
}

/// Encodes `FsSuperblockMeta` into a 20-byte little-endian buffer with computed checksum.
pub fn encode_superblock_meta(version: u16, file_count: u16, total_bytes: u32, out: &mut [u8; TSFS_META_LEN]) -> u32 {
    out[0..8].copy_from_slice(TSFS_MAGIC_V2);
    out[8..10].copy_from_slice(&version.to_le_bytes());
    out[10..12].copy_from_slice(&file_count.to_le_bytes());
    out[12..16].copy_from_slice(&total_bytes.to_le_bytes());
    let csum = fnv1a_32(&out[0..16]);
    out[16..20].copy_from_slice(&csum.to_le_bytes());
    csum
}

/// Strictly validates magic (`TSFS0002`), version (`2`), and FNV-1a checksum.
pub fn parse_superblock_meta(buf: &[u8]) -> Option<FsSuperblockMeta> {
    if buf.len() < TSFS_META_LEN || buf[0..8] != *TSFS_MAGIC_V2 {
        return None;
    }
    let version = u16::from_le_bytes([buf[8], buf[9]]);
    if version != 2 {
        return None;
    }
    let expected = fnv1a_32(&buf[0..16]);
    let stored = u32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]);
    if stored != expected {
        return None;
    }
    let mut magic = [0u8; 8];
    magic.copy_from_slice(&buf[0..8]);
    Some(FsSuperblockMeta {
        magic,
        version,
        file_count: u16::from_le_bytes([buf[10], buf[11]]),
        total_bytes: u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]),
        checksum: stored,
    })
}

/// Rejects empty, oversized, NUL-containing, backslash, or `..` traversal paths.
pub fn path_is_safe(path: &str) -> bool {
    if path.is_empty() || path.len() > TSFS_MAX_PATH_LEN {
        return false;
    }
    if path.bytes().any(|b| b == 0 || b == b'\\') {
        return false;
    }
    for seg in path.split('/') {
        if seg == ".." {
            return false;
        }
    }
    true
}

/// Self-test for TSFS0002 superblock encode/verify, corruption rejection & path guard.
pub fn integrity_self_test() -> bool {
    let mut buf = [0u8; TSFS_META_LEN];
    let csum = encode_superblock_meta(2, 5, 4096, &mut buf);
    let ok_valid = parse_superblock_meta(&buf)
        .map(|m| m.version == 2 && m.file_count == 5 && m.total_bytes == 4096 && m.checksum == csum)
        .unwrap_or(false);

    let mut bad_csum = buf;
    bad_csum[12] ^= 0xFF;
    let ok_csum_reject = parse_superblock_meta(&bad_csum).is_none();

    let mut bad_magic = buf;
    bad_magic[0] = b'X';
    let ok_magic_reject = parse_superblock_meta(&bad_magic).is_none();

    let ok_paths = path_is_safe("/etc/config.txt")
        && path_is_safe("readme.md")
        && !path_is_safe("")
        && !path_is_safe("../secret")
        && !path_is_safe("/a/../b")
        && !path_is_safe("dir\\file");

    ok_valid && ok_csum_reject && ok_magic_reject && ok_paths
}

/// Self-test proving `tsos_identity::is_safe_vfs_path` guards live VFS operations.
pub fn vfs_path_wired_self_test() -> bool {
    tsos_identity::is_safe_vfs_path("/tmp/.tsos_rw_probe")
        && tsos_identity::is_safe_vfs_path("/etc/identity")
        && !tsos_identity::is_safe_vfs_path("/etc/../identity")
        && !tsos_identity::is_safe_vfs_path("/tmp/bad\\name")
        && !tsos_identity::is_safe_vfs_path("relative/path")
}


/// Canonicalizes a VFS path into `out` (returns written length): requires leading `/`,
/// collapses duplicate `/` separators, trims trailing `/` (except root `/`),
/// and rejects null bytes, `.`/`..` traversal segments, and lengths exceeding `TSFS_MAX_PATH_LEN`.
pub fn normalize_vfs_path(raw: &str, out: &mut [u8; TSFS_MAX_PATH_LEN]) -> Option<usize> {
    let bytes = raw.as_bytes();
    if bytes.is_empty() || bytes[0] != b'/' || bytes.contains(&0) {
        return None;
    }
    let mut len = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i] == b'/' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        while i < bytes.len() && bytes[i] != b'/' {
            i += 1;
        }
        let seg = &bytes[start..i];
        if seg == b"." || seg == b".." {
            return None;
        }
        if len + 1 + seg.len() > TSFS_MAX_PATH_LEN {
            return None;
        }
        out[len] = b'/';
        len += 1;
        out[len..len + seg.len()].copy_from_slice(seg);
        len += seg.len();
    }
    if len == 0 {
        out[0] = b'/';
        len = 1;
    }
    let s = core::str::from_utf8(&out[..len]).ok()?;
    if !path_is_safe(s) {
        return None;
    }
    Some(len)
}

pub fn vfs_path_normalize_self_test() -> bool {
    let mut buf = [0u8; TSFS_MAX_PATH_LEN];
    let n1 = match normalize_vfs_path("//etc///tsos//", &mut buf) {
        Some(n) => n,
        None => return false,
    };
    let ok1 = &buf[..n1] == b"/etc/tsos";
    let n2 = match normalize_vfs_path("///", &mut buf) {
        Some(n) => n,
        None => return false,
    };
    let ok2 = &buf[..n2] == b"/";
    let bad_rel = normalize_vfs_path("etc/tsos", &mut buf).is_none();
    let bad_dotdot = normalize_vfs_path("/etc/../root", &mut buf).is_none();
    let bad_dot = normalize_vfs_path("/etc/./cfg", &mut buf).is_none();
    let bad_nul = normalize_vfs_path("/etc/a\0b", &mut buf).is_none();
    ok1 && ok2 && bad_rel && bad_dotdot && bad_dot && bad_nul
}


/// Splits a validated absolute VFS path into `(parent_dir, basename)`.
/// Rejects traversal, relative paths, empty names, and trailing slashes.
pub fn vfs_split_parent_name(path: &str) -> Option<(&str, &str)> {
    if !tsos_identity::is_safe_vfs_path(path) || path == "/" {
        return None;
    }
    let slash = path.rfind('/')?;
    let name = &path[slash + 1..];
    if name.is_empty() {
        return None;
    }
    let parent = if slash == 0 { "/" } else { &path[..slash] };
    Some((parent, name))
}

pub fn vfs_split_path_self_test() -> bool {
    vfs_split_parent_name("/etc/config.txt") == Some(("/etc", "config.txt"))
        && vfs_split_parent_name("/readme") == Some(("/", "readme"))
        && vfs_split_parent_name("/").is_none()
        && vfs_split_parent_name("/etc/").is_none()
        && vfs_split_parent_name("/etc/../secret").is_none()
        && vfs_split_parent_name("relative/file").is_none()
}


/// Returns the file extension after the last `.` in the basename, or `None`
/// for dotfiles, trailing dots, or directory dots.
pub fn vfs_file_extension(path: &str) -> Option<&str> {
    let base = match path.rfind('/') {
        Some(i) => &path[i + 1..],
        None => path,
    };
    let dot = base.rfind('.')?;
    if dot == 0 || dot + 1 >= base.len() {
        return None;
    }
    Some(&base[dot + 1..])
}

pub fn vfs_extension_self_test() -> bool {
    vfs_file_extension("/etc/config.toml") == Some("toml")
        && vfs_file_extension("/dir/a.b.txt") == Some("txt")
        && vfs_file_extension("/.hidden").is_none()
        && vfs_file_extension("/dir.v1/file").is_none()
        && vfs_file_extension("/dir/file.").is_none()
}


/// Returns `true` when `name` is a hidden dotfile (starts with `.`, excluding `.` and `..`).
pub fn vfs_is_hidden_name(name: &str) -> bool {
    name.starts_with('.') && name != "." && name != ".."
}

pub fn vfs_hidden_name_self_test() -> bool {
    vfs_is_hidden_name(".env")
        && vfs_is_hidden_name(".tsosrc")
        && !vfs_is_hidden_name(".")
        && !vfs_is_hidden_name("..")
        && !vfs_is_hidden_name("README.md")
}


/// Returns `true` when `path` is exactly the VFS root directory (`"/"`).
pub fn vfs_is_root_path(path: &str) -> bool {
    path == "/"
}

pub fn vfs_root_path_self_test() -> bool {
    vfs_is_root_path("/")
        && !vfs_is_root_path("/etc")
        && !vfs_is_root_path("")
        && !vfs_is_root_path("//")
}
