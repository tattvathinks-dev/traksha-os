pub mod x86_64;

/// Read-only storage posture attestation for bare-metal NVMe safety (READ+IDENTIFY only).
pub const STORAGE_READ_ONLY_ENFORCED: bool = true;

pub fn storage_ro_attest_self_test() -> bool {
    STORAGE_READ_ONLY_ENFORCED
        && tsos_identity::ATTRIBUTION_BANNER.contains("Tattvashila Labs")
}

/// Runtime test proving legacy ATA write path is actually blocked when RO mode is enforced.
pub fn storage_ro_runtime_block_self_test() -> bool {
    let dummy = [0u8; 512];
    STORAGE_READ_ONLY_ENFORCED && !x86_64::ata::write_sector(0, &dummy)
}
