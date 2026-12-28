//! Traksha OS (TSOS) — Shared `#![no_std]` ThemeTokens Contract ("One Kernel, 4 Modes")
//! Developed by Tattvashila Labs (clean-room, zero GPL, 3-arch shared via `tsos-core`).
//!
//! All four product modes are anchored on Traksha Teal (`#14C3B8`) as the official
//! brand focal accent — never flat dark monochrome.
//!
//! Mode alignment:
//!   - `ExamVault`         : Tamper-proof competitive exam kiosk (flagship Stage 1).
//!   - `CivicKiosk`        : Stage 2 non-ATM institutional endpoints (BC/branch terminals,
//!                           passbook printers, CSC / e-Mitra / hospital token kiosks,
//!                           managed thin-clients — explicitly NOT cash-dispensing ATMs).
//!   - `AirGappedTerminal` : Offline / air-gapped sovereign audit & operator terminal.
//!   - `SovereignDesktop`  : General-purpose read-only Traksha OS desktop shell.

/// Official Traksha OS brand signature focal color (`#14C3B8`).
pub const TRAKSHA_TEAL: u32 = 0x14_C3_B8;

/// Primary Traksha OS product mode selector ("One Kernel, 4 Modes").
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum OsMode {
    ExamVault,
    CivicKiosk,
    AirGappedTerminal,
    SovereignDesktop,
}

/// Pure RGB (`0x00RRGGBB`) visual contract shared by all TSOS UI surfaces.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ThemeTokens {
    pub bg_base: u32,
    pub bg_surface: u32,
    pub bg_elevated: u32,
    pub border: u32,
    pub text_primary: u32,
    pub text_muted: u32,
    pub brand_teal: u32,
    pub status_ok: u32,
    pub status_warn: u32,
    pub status_err: u32,
    pub mode_badge: &'static str,
    pub is_light: bool,
}

/// Returns the canonical vibrant dark-slate theme tokens for the requested `OsMode`.
pub const fn theme_for_mode(mode: OsMode) -> ThemeTokens {
    match mode {
        OsMode::ExamVault => ThemeTokens {
            bg_base: 0x0B_12_20,
            bg_surface: 0x13_1E_33,
            bg_elevated: 0x1C_2B_45,
            border: 0x26_38_54,
            text_primary: 0xF1_F5_F9,
            text_muted: 0x94_A3_B8,
            brand_teal: TRAKSHA_TEAL,
            status_ok: 0x22_C5_5E,
            status_warn: 0xF5_9E_0B,
            status_err: 0xEF_44_44,
            mode_badge: "EXAM VAULT",
            is_light: false,
        },
        OsMode::CivicKiosk => ThemeTokens {
            bg_base: 0x0A_16_24,
            bg_surface: 0x11_24_38,
            bg_elevated: 0x1A_33_4D,
            border: 0x23_44_66,
            text_primary: 0xEC_FE_FF,
            text_muted: 0x8F_B3_C9,
            brand_teal: TRAKSHA_TEAL,
            status_ok: 0x10_B9_81,
            status_warn: 0xFB_BF_24,
            status_err: 0xF4_3F_5E,
            mode_badge: "CIVIC KIOSK",
            is_light: false,
        },
        OsMode::AirGappedTerminal => ThemeTokens {
            bg_base: 0x0C_14_1E,
            bg_surface: 0x14_21_30,
            bg_elevated: 0x1D_2F_44,
            border: 0x29_41_5C,
            text_primary: 0xE2_E8_F0,
            text_muted: 0x90_A4_BA,
            brand_teal: TRAKSHA_TEAL,
            status_ok: 0x34_D3_99,
            status_warn: 0xF5_9E_0B,
            status_err: 0xFB_71_85,
            mode_badge: "AIR-GAPPED",
            is_light: false,
        },
        OsMode::SovereignDesktop => ThemeTokens {
            bg_base: 0x0D_15_26,
            bg_surface: 0x16_21_3A,
            bg_elevated: 0x1F_2E_4E,
            border: 0x2B_3E_63,
            text_primary: 0xF8_FA_FC,
            text_muted: 0x94_A3_B8,
            brand_teal: TRAKSHA_TEAL,
            status_ok: 0x22_C5_5E,
            status_warn: 0xF5_9E_0B,
            status_err: 0xEF_44_44,
            mode_badge: "TSOS DESKTOP",
            is_light: false,
        },
    }
}

/// Optional high-contrast light ("Daylight Lab") palette for bright Indian exam halls.
pub const fn exam_daylight_lab_theme() -> ThemeTokens {
    ThemeTokens {
        bg_base: 0xF1_F5_F9,
        bg_surface: 0xFF_FF_FF,
        bg_elevated: 0xE2_E8_F0,
        border: 0xCB_D5_E1,
        text_primary: 0x0F_17_2A,
        text_muted: 0x47_55_69,
        brand_teal: TRAKSHA_TEAL,
        status_ok: 0x15_80_3D,
        status_warn: 0xB4_53_09,
        status_err: 0xB9_1C_1C,
        mode_badge: "EXAM DAYLIGHT",
        is_light: true,
    }
}

const fn check_theme_invariants(t: ThemeTokens, expected_light: bool) -> bool {
    t.brand_teal == TRAKSHA_TEAL
        && t.is_light == expected_light
        && t.bg_base != t.text_primary
        && t.bg_base != t.bg_surface
        && t.bg_surface != t.bg_elevated
        && t.status_ok != t.status_err
        && t.status_ok != t.status_warn
        && t.status_warn != t.status_err
        && !t.mode_badge.is_empty()
}

/// Pure `#![no_std]` self-test verifying Traksha Teal brand anchor, light flags,
/// contrast/distinctness invariants, and non-empty mode badges across all themes.
pub fn theme_self_test() -> bool {
    let exam = theme_for_mode(OsMode::ExamVault);
    let civic = theme_for_mode(OsMode::CivicKiosk);
    let air = theme_for_mode(OsMode::AirGappedTerminal);
    let desk = theme_for_mode(OsMode::SovereignDesktop);
    let daylight = exam_daylight_lab_theme();

    check_theme_invariants(exam, false)
        && check_theme_invariants(civic, false)
        && check_theme_invariants(air, false)
        && check_theme_invariants(desk, false)
        && check_theme_invariants(daylight, true)
        && daylight.bg_base != exam.bg_base
}
