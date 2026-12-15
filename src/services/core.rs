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

pub use essencia_core::{backup, crypto, derive, domain, hlc, ids, pairing, sync};
