//! ADR-0008: the shared `essencia-core` surface, gated at the services
//! layer. The canonical ids, HLC clock, domain records, vault crypto, sealed
//! sync envelopes, and pairing payload live in `essencia-core` (pure build —
//! no `store`/`ffi` features) so desktop and mobile can never drift apart.
//!
//! This is the single re-export point: consumers above this layer reach the
//! core through `crate::services::core`, mirroring the existing Layer-4
//! re-exports in `mod.rs`. Phase A wires no behavior onto it yet; the
//! dual-write sync engine (Handoff D5) and UUIDv7 minting (D3) consume it in
//! Phase A2.

pub use essencia_core::{
    backup, crypto, derive, diarization, domain, hlc, ids, pairing, sync, tape_ask, tape_markers,
    vault_envelope,
};

/// Semver of the shared `essencia-core` — re-exported through Layer 5 so
/// app/ui reach it only as `crate::services::core::CORE_VERSION` (the
/// ADR-0008 layer gate forbids `essencia_core` imports outside
/// services/integrations, plus the app `derive` exception). Surfaced in
/// Settings alongside the desktop app version; tracks the mobile
/// workspace version (`1.0.0` today) by construction, never by hand.
pub const CORE_VERSION: &str = essencia_core::CORE_VERSION;

#[cfg(test)]
mod tests {
    use super::CORE_VERSION;

    #[test]
    fn core_version_matches_the_shared_crate_exactly() {
        // Parity: the Layer-5 re-export is the upstream constant verbatim.
        assert_eq!(CORE_VERSION, essencia_core::CORE_VERSION);
        // Pin the current shared release so a core bump is a deliberate,
        // reviewed change on desktop too (Mobile workspace = 1.0.0).
        assert_eq!(CORE_VERSION, "1.0.0");
    }
}
