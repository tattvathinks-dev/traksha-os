use core::arch::x86_64::__cpuid;
use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering};

#[repr(C)]
struct MemmapRequest {
    id: [u64; 4],
    revision: u64,
    response: AtomicPtr<MemmapResponse>,
}

#[repr(C)]
struct MemmapResponse {
    revision: u64,
    entry_count: u64,
    entries: *const *const MemmapEntry,
}

#[repr(C)]
struct MemmapEntry {
    base: u64,
    length: u64,
    entry_type: u64,
}

#[repr(C)]
pub struct MpInfo {
    pub processor_id: u32,
    pub lapic_id: u32,
    pub reserved: u64,
    pub goto_address: AtomicU64,
    pub extra_argument: u64,
}

#[repr(C)]
struct MpRequest {
    id: [u64; 4],
    revision: u64,
    response: AtomicPtr<MpResponse>,
    flags: u64,
}

#[repr(C)]
pub struct MpResponse {
    pub revision: u64,
    pub flags: u32,
    pub bsp_lapic_id: u32,
    pub cpu_count: u64,
    pub cpus: *const *const MpInfo,
}

#[repr(C)]
struct HhdmRequest {
    id: [u64; 4],
    revision: u64,
    response: AtomicPtr<HhdmResponse>,
}

#[repr(C)]
struct HhdmResponse {
    revision: u64,
    offset: u64,
}

#[used]
#[link_section = ".requests"]
static MEMMAP_REQUEST: MemmapRequest = MemmapRequest {
    id: [
        0xc7b1dd30df4c8b88,
        0x0a82e883a194f07b,
        0x67cf3d9d378a806f,
        0xe304acdfc50c3c62,
    ],
    revision: 0,
    response: AtomicPtr::new(core::ptr::null_mut()),
};

#[used]
#[link_section = ".requests"]
static MP_REQUEST: MpRequest = MpRequest {
    id: [
        0xc7b1dd30df4c8b88,
        0x0a82e883a194f07b,
        0x95a67b819a1b857e,
        0xa0b61b723b6a73e0,
    ],
    revision: 0,
    response: AtomicPtr::new(core::ptr::null_mut()),
    flags: 0,
};

#[used]
#[link_section = ".requests"]
static HHDM_REQUEST: HhdmRequest = HhdmRequest {
    id: [
        0xc7b1dd30df4c8b88,
        0x0a82e883a194f07b,
        0x48dcf1cb8ad2b852,
        0x63984e959a98244b,
    ],
    revision: 0,
    response: AtomicPtr::new(core::ptr::null_mut()),
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BootMode {
    Embedded,
    ComputeStandard,
    ComputeFullParallel,
}

impl BootMode {
    pub fn as_str(self) -> &'static str {
        match self {
            BootMode::Embedded => "EMBEDDED MODE (Low-Resource / Single-Core)",
            BootMode::ComputeStandard => "COMPUTE MODE (Standard SMP)",
            BootMode::ComputeFullParallel => "COMPUTE MODE (Full Parallel 8G+ Tier)",
        }
    }
}

#[derive(Copy, Clone)]
pub struct MemoryRegion {
    pub base: u64,
    pub length: u64,
}

pub const MAX_USABLE_REGIONS: usize = 32;

#[allow(dead_code)]
pub struct HardwareProfile {
    pub usable_ram_mib: u64,
    pub total_regions: u64,
    pub usable_regions: [MemoryRegion; MAX_USABLE_REGIONS],
    pub usable_region_count: usize,
    pub hhdm_offset: u64,
    pub cpu_count: u64,
    pub mp_response: *const MpResponse,
    pub is_hypervisor: bool,
    pub power_state: &'static str,
    pub boot_mode: BootMode,
}

pub fn probe_hardware() -> HardwareProfile {
    let mut usable_bytes: u64 = 0;
    let mut total_regions: u64 = 0;
    let mut usable_regions = [MemoryRegion { base: 0, length: 0 }; MAX_USABLE_REGIONS];
    let mut usable_region_count: usize = 0;

    let memmap_ptr = MEMMAP_REQUEST.response.load(Ordering::Acquire);
    if !memmap_ptr.is_null() {
        unsafe {
            let resp = &*memmap_ptr;
            total_regions = resp.entry_count;
            let entries = core::slice::from_raw_parts(resp.entries, resp.entry_count as usize);
            for &entry_ptr in entries {
                if !entry_ptr.is_null() {
                    let entry = &*entry_ptr;
                    if entry.entry_type == 0 {
                        usable_bytes = usable_bytes.saturating_add(entry.length);
                        if usable_region_count < MAX_USABLE_REGIONS {
                            usable_regions[usable_region_count] = MemoryRegion {
                                base: entry.base,
                                length: entry.length,
                            };
                            usable_region_count += 1;
                        }
                    }
                }
            }
        }
    }

    let mut hhdm_offset: u64 = 0;
    let hhdm_ptr = HHDM_REQUEST.response.load(Ordering::Acquire);
    if !hhdm_ptr.is_null() {
        unsafe {
            hhdm_offset = (*hhdm_ptr).offset;
        }
    }

    let mut cpu_count: u64 = 1;
    let mp_ptr = MP_REQUEST.response.load(Ordering::Acquire) as *const MpResponse;
    if !mp_ptr.is_null() {
        unsafe {
            let resp = &*mp_ptr;
            if resp.cpu_count > 0 {
                cpu_count = resp.cpu_count;
            }
        }
    }

    let cpuid_leaf1 = __cpuid(1);
    let is_hypervisor = ((cpuid_leaf1.ecx >> 31) & 1) == 1;
    let power_state = if is_hypervisor { "AC_Mains (VM)" } else { "AC_Mains" };

    let usable_ram_mib = usable_bytes / (1024 * 1024);

    let boot_mode = match tsos_identity::SharedBootMode::classify(usable_ram_mib, cpu_count) {
        tsos_identity::SharedBootMode::Embedded => BootMode::Embedded,
        tsos_identity::SharedBootMode::Compute if usable_ram_mib >= 7680 => BootMode::ComputeFullParallel,
        tsos_identity::SharedBootMode::Compute => BootMode::ComputeStandard,
    };

    HardwareProfile {
        usable_ram_mib,
        total_regions,
        usable_regions,
        usable_region_count,
        hhdm_offset,
        cpu_count,
        mp_response: mp_ptr,
        is_hypervisor,
        power_state,
        boot_mode,
    }
}

/// Hardware-adaptive boot profile shared across x86_64, ARM64 & RISC-V 64.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BootTier {
    Embedded,
    Compute,
}

/// Classifies target hardware with zero device discrimination:
/// - `Embedded` if `usable_ram_mib < 512` OR `cpu_count <= 1`
/// - `Compute`  if `usable_ram_mib >= 512` AND `cpu_count >= 2`
pub fn classify_boot_tier(usable_ram_mib: u64, cpu_count: u32) -> BootTier {
    match tsos_identity::SharedBootMode::classify(usable_ram_mib, cpu_count as u64) {
        tsos_identity::SharedBootMode::Embedded => BootTier::Embedded,
        tsos_identity::SharedBootMode::Compute => BootTier::Compute,
    }
}

/// Self-test for adaptive Embedded vs. Compute classification edge boundaries.
pub fn discovery_abi_self_test() -> bool {
    classify_boot_tier(512, 2) == BootTier::Compute
        && classify_boot_tier(8192, 8) == BootTier::Compute
        && classify_boot_tier(511, 4) == BootTier::Embedded
        && classify_boot_tier(4096, 1) == BootTier::Embedded
        && classify_boot_tier(256, 1) == BootTier::Embedded
        && classify_boot_tier(0, 0) == BootTier::Embedded
}

/// Self-test proving `discovery::classify_boot_tier` delegates to `tsos_identity::SharedBootMode`.
pub fn discovery_tier_wired_self_test() -> bool {
    classify_boot_tier(512, 2) == BootTier::Compute
        && tsos_identity::SharedBootMode::classify(512, 2) == tsos_identity::SharedBootMode::Compute
        && classify_boot_tier(511, 8) == BootTier::Embedded
        && classify_boot_tier(4096, 1) == BootTier::Embedded
        && classify_boot_tier(4096, 0) == BootTier::Embedded
}



/// Concrete runtime resource budget derived from `classify_boot_tier` so Traksha OS
/// scales smoothly across `Embedded` and `Compute` hardware with zero device discrimination.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AdaptiveBudget {
    pub tier: BootTier,
    pub gui_enabled: bool,
    pub max_procs: usize,
    pub cache_mib: u64,
    pub worker_slots: u32,
}

pub fn compute_adaptive_budget(usable_ram_mib: u64, cpu_count: u32) -> AdaptiveBudget {
    let cpus = cpu_count.max(1);
    let tier = classify_boot_tier(usable_ram_mib, cpus);
    let (gui_enabled, max_procs, cache_cap, worker_slots) = match tier {
        BootTier::Embedded => (false, 16, 16u64, 1),
        BootTier::Compute => (true, 128, 256u64, cpus.min(16)),
    };
    let cache_mib = (usable_ram_mib / 8).min(cache_cap);
    AdaptiveBudget { tier, gui_enabled, max_procs, cache_mib, worker_slots }
}

pub fn discovery_budget_self_test() -> bool {
    let emb = compute_adaptive_budget(256, 1);
    let comp = compute_adaptive_budget(512, 4);
    let hi = compute_adaptive_budget(8192, 32);
    emb.tier == BootTier::Embedded && !emb.gui_enabled && emb.max_procs == 16 && emb.cache_mib == 16 && emb.worker_slots == 1
        && comp.tier == BootTier::Compute && comp.gui_enabled && comp.max_procs == 128 && comp.cache_mib == 64 && comp.worker_slots == 4
        && hi.tier == BootTier::Compute && hi.cache_mib == 256 && hi.worker_slots == 16
}


/// Returns usable RAM per CPU core in MiB, or `None` when `cpu_count == 0`.
pub fn ram_per_cpu_mib(usable_ram_mib: u64, cpu_count: u32) -> Option<u64> {
    if cpu_count == 0 {
        return None;
    }
    Some(usable_ram_mib / (cpu_count as u64))
}

/// Returns `true` when usable RAM is below the 512 MiB `Compute` threshold.
pub fn is_low_memory_device(usable_ram_mib: u64) -> bool {
    usable_ram_mib < 512
}

pub fn discovery_ram_density_self_test() -> bool {
    ram_per_cpu_mib(2048, 4) == Some(512)
        && ram_per_cpu_mib(512, 0).is_none()
        && is_low_memory_device(256)
        && !is_low_memory_device(512)
}


/// Classifies installed system memory (MiB) into an adaptive runtime tier label.
pub fn discovery_classify_ram_tier(ram_mib: u64) -> &'static str {
    if ram_mib < 512 {
        "Embedded"
    } else if ram_mib < 2048 {
        "Light"
    } else if ram_mib < 8192 {
        "Standard"
    } else {
        "Workstation"
    }
}

pub fn discovery_ram_tier_self_test() -> bool {
    discovery_classify_ram_tier(256) == "Embedded"
        && discovery_classify_ram_tier(1024) == "Light"
        && discovery_classify_ram_tier(4096) == "Standard"
        && discovery_classify_ram_tier(16384) == "Workstation"
}


/// Returns `true` when at least 2 logical CPUs are detected.
pub fn discovery_is_multicore(cpus: u32) -> bool {
    cpus >= 2
}

pub fn discovery_multicore_self_test() -> bool {
    discovery_is_multicore(2)
        && discovery_is_multicore(8)
        && !discovery_is_multicore(1)
        && !discovery_is_multicore(0)
}


/// Validates reported physical address width within `32..=52` bits.
pub fn discovery_is_valid_phys_bits(bits: u8) -> bool {
    (32..=52).contains(&bits)
}

pub fn discovery_phys_bits_self_test() -> bool {
    discovery_is_valid_phys_bits(36)
        && discovery_is_valid_phys_bits(48)
        && discovery_is_valid_phys_bits(52)
        && !discovery_is_valid_phys_bits(0)
        && !discovery_is_valid_phys_bits(64)
}
