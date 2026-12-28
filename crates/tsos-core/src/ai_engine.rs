//! Offline Multi-Intelligence AI Engine core policy, hardware tiering, and
//! deterministic anti-cheat scoring for Traksha OS (TSOS).
//!
//! Pure `#![no_std]`, zero-heap, zero-`unsafe`, zero-float for identical
//! behavior across `x86_64`, `aarch64`, and `riscv64`.

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AiRole {
    /// Candidate sitting inside Exam Vault: zero generative/answering AI.
    CandidateExamVault,
    /// Local LAN proctor console: offline anti-cheat aggregation only.
    ProctorNode,
    /// Exam authority / admin station: offline Hindi/regional drafting allowed
    /// prior to human sign-off and Ed25519 signing.
    AuthorityAuthoring,
    /// General non-exam TSOS desktop workstation: full offline assistant allowed.
    DesktopWorkstation,
}

impl AiRole {
    #[inline]
    pub const fn can_run_generative(self) -> bool {
        matches!(self, AiRole::AuthorityAuthoring | AiRole::DesktopWorkstation)
    }

    #[inline]
    pub const fn can_run_offline_translation(self) -> bool {
        matches!(self, AiRole::AuthorityAuthoring | AiRole::DesktopWorkstation)
    }

    #[inline]
    pub const fn can_run_anticheat(self) -> bool {
        matches!(self, AiRole::CandidateExamVault | AiRole::ProctorNode)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            AiRole::CandidateExamVault => "CANDIDATE_EXAM_VAULT",
            AiRole::ProctorNode => "PROCTOR_NODE",
            AiRole::AuthorityAuthoring => "AUTHORITY_AUTHORING",
            AiRole::DesktopWorkstation => "DESKTOP_WORKSTATION",
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AiTier {
    /// < 2048 MiB RAM (e.g. 512MB exam lab PCs): deterministic rules only.
    RuleEngineOnly,
    /// 2048..7679 MiB RAM: compact quantized SLM / Indic NLP pack eligible.
    CompactQuantized,
    /// >= 7680 MiB RAM & >= 4 CPUs: full multi-intelligence offline suite.
    FullMultiModal,
}

impl AiTier {
    #[inline]
    pub const fn classify(usable_ram_mib: u64, cpu_count: u64) -> Self {
        if usable_ram_mib >= 7680 && cpu_count >= 4 {
            AiTier::FullMultiModal
        } else if usable_ram_mib >= 2048 {
            AiTier::CompactQuantized
        } else {
            AiTier::RuleEngineOnly
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            AiTier::RuleEngineOnly => "RULE_ENGINE_ONLY",
            AiTier::CompactQuantized => "COMPACT_QUANTIZED",
            AiTier::FullMultiModal => "FULL_MULTI_MODAL",
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AlertLevel {
    Normal,
    Watch,
    Flagged,
}

impl AlertLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            AlertLevel::Normal => "NORMAL",
            AlertLevel::Watch => "WATCH",
            AlertLevel::Flagged => "FLAGGED",
        }
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct OfflineAntiCheatEngine {
    pub rapid_guess_events: u16,
    pub timing_outlier_events: u16,
    pub focus_loss_events: u16,
    pub usb_hotplug_events: u16,
    pub net_egress_attempts: u16,
    pub boot_tamper_events: u16,
}

impl OfflineAntiCheatEngine {
    pub const fn new() -> Self {
        Self {
            rapid_guess_events: 0,
            timing_outlier_events: 0,
            focus_loss_events: 0,
            usb_hotplug_events: 0,
            net_egress_attempts: 0,
            boot_tamper_events: 0,
        }
    }

    #[inline]
    pub fn record_rapid_guess(&mut self) {
        self.rapid_guess_events = self.rapid_guess_events.saturating_add(1);
    }

    #[inline]
    pub fn record_timing_outlier(&mut self) {
        self.timing_outlier_events = self.timing_outlier_events.saturating_add(1);
    }

    #[inline]
    pub fn record_focus_loss(&mut self) {
        self.focus_loss_events = self.focus_loss_events.saturating_add(1);
    }

    #[inline]
    pub fn record_usb_hotplug(&mut self) {
        self.usb_hotplug_events = self.usb_hotplug_events.saturating_add(1);
    }

    #[inline]
    pub fn record_net_egress_attempt(&mut self) {
        self.net_egress_attempts = self.net_egress_attempts.saturating_add(1);
    }

    #[inline]
    pub fn record_boot_tamper(&mut self) {
        self.boot_tamper_events = self.boot_tamper_events.saturating_add(1);
    }

    /// Deterministic risk score clamped to `0..=100`.
    pub fn risk_score(&self) -> u8 {
        let raw: u32 = (self.rapid_guess_events as u32) * 5
            + (self.timing_outlier_events as u32) * 8
            + (self.focus_loss_events as u32) * 15
            + (self.usb_hotplug_events as u32) * 35
            + (self.net_egress_attempts as u32) * 40
            + (self.boot_tamper_events as u32) * 60;
        if raw > 100 { 100 } else { raw as u8 }
    }

    pub fn alert_level(&self) -> AlertLevel {
        let s = self.risk_score();
        if s >= 50 {
            AlertLevel::Flagged
        } else if s >= 20 {
            AlertLevel::Watch
        } else {
            AlertLevel::Normal
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PackRejectReason {
    RoleDisallowed,
    InternetForbidden,
    SignatureInvalid,
    InsufficientRam,
    HumanReviewRequired,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ModelPackDescriptor {
    pub id: &'static str,
    pub min_ram_mib: u64,
    pub signature_verified: bool,
    pub internet_required: bool,
    pub is_translation_pack: bool,
    pub human_review_gate: bool,
}

pub fn verify_pack_eligibility(
    role: AiRole,
    usable_ram_mib: u64,
    cpu_count: u64,
    pack: &ModelPackDescriptor,
) -> Result<AiTier, PackRejectReason> {
    if pack.internet_required {
        return Err(PackRejectReason::InternetForbidden);
    }
    if !pack.signature_verified {
        return Err(PackRejectReason::SignatureInvalid);
    }
    if !role.can_run_generative() {
        return Err(PackRejectReason::RoleDisallowed);
    }
    if pack.is_translation_pack && !pack.human_review_gate {
        return Err(PackRejectReason::HumanReviewRequired);
    }
    let tier = AiTier::classify(usable_ram_mib, cpu_count);
    if usable_ram_mib < pack.min_ram_mib || matches!(tier, AiTier::RuleEngineOnly) {
        return Err(PackRejectReason::InsufficientRam);
    }
    Ok(tier)
}

/// Built-in deterministic self-test for kernel boot / selftest gates.
pub fn ai_engine_self_test() -> bool {
    if AiRole::CandidateExamVault.can_run_generative()
        || AiRole::CandidateExamVault.can_run_offline_translation()
        || !AiRole::CandidateExamVault.can_run_anticheat()
    {
        return false;
    }
    if !AiRole::AuthorityAuthoring.can_run_offline_translation()
        || !AiRole::DesktopWorkstation.can_run_generative()
    {
        return false;
    }

    if AiTier::classify(512, 1) != AiTier::RuleEngineOnly
        || AiTier::classify(4096, 2) != AiTier::CompactQuantized
        || AiTier::classify(8192, 4) != AiTier::FullMultiModal
    {
        return false;
    }

    let mut ac = OfflineAntiCheatEngine::new();
    if ac.alert_level() != AlertLevel::Normal || ac.risk_score() != 0 {
        return false;
    }
    ac.record_rapid_guess();
    ac.record_focus_loss();
    if ac.alert_level() != AlertLevel::Watch || ac.risk_score() != 20 {
        return false;
    }
    ac.record_usb_hotplug();
    if ac.alert_level() != AlertLevel::Flagged || ac.risk_score() != 55 {
        return false;
    }
    ac.record_boot_tamper();
    if ac.risk_score() != 100 {
        return false;
    }

    let pack = ModelPackDescriptor {
        id: "tsos-indic-slm-q4",
        min_ram_mib: 2048,
        signature_verified: true,
        internet_required: false,
        is_translation_pack: true,
        human_review_gate: true,
    };

    verify_pack_eligibility(AiRole::CandidateExamVault, 8192, 4, &pack)
        == Err(PackRejectReason::RoleDisallowed)
        && verify_pack_eligibility(AiRole::AuthorityAuthoring, 512, 1, &pack)
            == Err(PackRejectReason::InsufficientRam)
        && verify_pack_eligibility(AiRole::AuthorityAuthoring, 4096, 2, &pack)
            == Ok(AiTier::CompactQuantized)
        && verify_pack_eligibility(AiRole::DesktopWorkstation, 8192, 4, &pack)
            == Ok(AiTier::FullMultiModal)
        && verify_pack_eligibility(
            AiRole::AuthorityAuthoring,
            8192,
            4,
            &ModelPackDescriptor { internet_required: true, ..pack },
        ) == Err(PackRejectReason::InternetForbidden)
        && verify_pack_eligibility(
            AiRole::AuthorityAuthoring,
            8192,
            4,
            &ModelPackDescriptor { signature_verified: false, ..pack },
        ) == Err(PackRejectReason::SignatureInvalid)
        && verify_pack_eligibility(
            AiRole::AuthorityAuthoring,
            8192,
            4,
            &ModelPackDescriptor { human_review_gate: false, ..pack },
        ) == Err(PackRejectReason::HumanReviewRequired)
}
