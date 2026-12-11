# ADR-0008: Adopt the pure `essencia-core` crate, shared sync schema numbering, and cross-repo parity vectors

- **Status:** Accepted
- **Date:** 2026-12-10
- **Scope:** Phase A of desktop/mobile parity (`essencia-mobile/docs/DESKTOP_HANDOFF.md` D1–D4): adoption of the shared `essencia-core` crate in its pure (feature-gated) form, the layer gate that keeps it behind `services`/`integrations`, the ADR-0005 dual-stamp sync header model, joint migration numbering around `0008_sync_columns.sql`, UUIDv7 id minting, and the sibling-gated golden sync-vector parity test.
- **Supersedes / coordinates with:** mobile ADR-0001 (shared core), mobile ADR-0005 (capture dual-stamp split), desktop ADR-0002 (SQLite/sqlx storage stays).

## Context

The same concepts currently exist twice: desktop `src/database`/`src/app` defines its own record shapes, tag normalization, and ordering, while the mobile repo's `crates/essencia-core` owns the canonical `ids`/`hlc`/`domain`/`crypto`/`sync`/`pairing` layers plus the frozen `sync-vectors-v1.json` fixture. Any divergence is a future sync bug (DESKTOP_HANDOFF D1). The core exposes optional cargo features — `store` (rusqlite) and `ffi` (uniffi, implies `store`) — so a build with `default-features = false` compiles only the pure layers and links neither SQLite nor UniFFI, which would otherwise conflict with the desktop's sqlx-based binary (desktop ADR-0002).

## Decisions

### 1. Pure adoption via sibling path dependency (DESKTOP_HANDOFF D1)

`Cargo.toml` gains:

```toml
essencia-core = { path = "../essencia-mobile/crates/essencia-core", default-features = false }
```

- `store`/`ffi` stay off: `cargo tree -p essencia` must show zero `rusqlite`, `libsqlite3-sys`, or `uniffi` entries (enforced by review; verified per change).
- Desktop keeps its sqlx storage and the 5-layer dependency graph; only the pure parts (`ids`, `hlc`, `domain`, `crypto`, `sync` incl. `should_apply`/`normalize_tags`, `pairing`) are shared.
- Handoff D1 asks for a pinned git dependency (rev/tag) as the durable mechanism since both crates are `publish = false`. The user approved the sibling **path** dependency as the Phase A mechanism; switching to a pinned git dependency is deferred until the core is tagged/remote-pinned, with the path dependency as the interim.

### 2. Layer gate: core reached only from `services`/`integrations`

`essencia_core` may be imported only from `src/services/` (L5) and `src/integrations/` (L4). `ui` (L2), `app` (L1), `database` (L3), `platform`, and the crate roots must never import it — the same one-way rule already enforced for intra-repo layers. (Amended in Phase A3, §7 below: `src/app/` gains a narrow exception for the pure-derivation module `essencia_core::derive` only.) The single re-export point is `src/services/core.rs` (`pub use essencia_core::{crypto, domain, hlc, ids, pairing, sync};`): consumers above the services layer reach the pure core through `crate::services::core`, mirroring the existing Layer-4 re-export convention in `src/services/mod.rs`. Phase A wires no behavior onto it (the dual-write engine and UUIDv7 minting consume it in Phase A2); the re-export also keeps the crate referenced by the lib target, as rust 1.94's `unused_dependencies` gate requires. `tests/boundaries.rs::essencia_core_is_reachable_only_from_services_integrations_and_app_derive` sweeps every `.rs` file under `src/` recursively (no hardcoded file list) and fails on any import outside the allowed directories (and beyond the §7 app-derive exception). The same sweep also codifies the desktop §0 design rules on `src/ui/views/`: zero `#RRGGBB`/`#RRGGBBAA` hex literals (colors come from `design/TOKENS.toml` via `parse_hex(tokens.*)`), zero inline `.style(| …)` closures (styles live in `src/ui/theme/styles.rs`), and zero `DISPLAY_FONT` (Doto) chains with `.size(< N)` below 28px.

### 3. Sync header model: ADR-0005 dual stamps (mobile)

Desktop adopts the capture dual-stamp split recorded in mobile ADR-0005 and `docs/SYNC_PROTOCOL.md` §Header: every event header carries a user stamp (`hlc`/`device`) plus an independent AI-group stamp (`ai_hlc`/`ai_device`). The AI header stamp governs only `summary`, `ai_*` enrichment fields; user fields (including `tags`, `audio_asset`, `trashed_at`) follow the user stamp. Enrichment-only events carry the existing user stamp in `hlc` so they never disturb user fields; `ai_hlc = 0` means never-enriched (legacy stamp). Ordering stays HLC-only, deletes stay tombstones, LWW tiebreak by device id. Desktop seal AAD is `essencia/v1/{device}/{event}` — AAD binds (device, event_id), never entity id.

### 4. Joint migration numbering; `0008_sync_columns.sql` shared verbatim (D4)

Desktop owns `migrations/0001..0007` (unchanged by this ADR; Phase A2 adopts `0008`). Migration numbers are a single shared sequence allocated by desktop (PRINCIPLES §4); mobile's `tests/desktop_compat.rs` byte-compares copied migrations as the drift tripwire. Phase A2 lands desktop `migrations/0008_sync_columns.sql` verbatim from `essencia-mobile/crates/essencia-core/migrations/0008_sync_columns.sql` — amended pre-adoption to include the AI-stamp columns (`captures.ai_hlc`/`captures.ai_origin_device`, per ADR-0005) — bringing fresh and upgraded desktop DBs to migration version 8 with `sync_events`, `paired_devices`, and `vault_meta`. Note: sqlx records applied migrations in its own `_sqlx_migrations` ledger and does not touch `PRAGMA user_version`; that pragma (the handoff's literal `user_version = 8` wording) is the rusqlite convention the mobile store uses for the same migration set.

### 5. UUIDv7 minting for new local entities (D3)

Phase A2 enables `uuid/v7` on the desktop and mints UUIDv7 for new local captures/tasks/events/collections via a single helper, `src/app/mod.rs::new_local_id()`. Minting in the app layer uses only the `uuid` crate, which `tests/boundaries.rs` permits (the layer already carries `tokio::sync` alongside std + `tracing`). Core `EntityId::parse` accepts any UUID version, so existing v4 ids parse unchanged; seeded non-UUID sample ids (`cap-…`, `evt-1`…) stay local-only and the sync guard skips/logs them instead of failing. One minting rule prevents a permanent mixed-version id space; v7's time-ordered prefix makes cross-device id ordering agree.

### 6. Cross-repo parity tests: golden sync vectors (D12)

`tests/sync_vectors.rs` (desktop) mirrors the mobile crate's `tests/golden_vectors.rs` and runs against the mobile-maintained fixture `crates/essencia-core/tests/fixtures/sync-vectors-v1.json`, read at runtime so the test skips cleanly when the sibling checkout is absent and asserts every case (0 skipped) when present: pairing QR decode + blake3 fingerprint, the four sealed entity envelopes (Capture/Task/SpaceEvent/Collection) opening to the exact expected records, and the negative crypto cases (wrong key, tampered nonce, wrong AAD) rejecting. The fixture is regenerated only in the mobile repo (`cargo run -p essencia-core --example gen_sync_vectors`); the dual-stamp conflict matrix stays store-gated on the mobile side (desktop storage is sqlx, not rusqlite).

### 7. Phase A3 amendment (D2): narrow pure-derivation exception for `src/app`

Phase A3 moves the two deterministic derivations — the auto-related capture ranker (`MAX_AUTO_RELATED_CAPTURES = 3`, shared-tag desc / id asc tie-break) and the smart-collection rule interpreter (`tag:`/`#` case-insensitive, voice/audio, image, web + related-web) — into `essencia_core::derive`, the single source of truth for both platforms. They operate on zero-overhead borrowed views (`RelatedCandidate<'a>`, `SmartRuleSubject<'a>` with `is_voice`/`has_audio`/`has_image`/`is_web` flags), with convenience wrappers over `essencia_core::domain::Capture` for mobile, so neither platform's capture type leaks into the other's layer graph.

Amendment to the §2 layer gate: `src/app/` (L1) may import **only** `essencia_core::derive`, spelled out verbatim, for these pure derivations; every other `essencia_core` module stays forbidden in L1, and `ui`/`database`/`platform`/crate roots stay 100% forbidden. `src/services/core.rs` re-exports `derive` alongside the other pure modules. Desktop keeps thin adapters in `src/app/mod.rs` that only map `app::Capture` onto the borrowed views — no ranking or rule-matching logic remains in L1. `tests/boundaries.rs::essencia_core_is_reachable_only_from_services_integrations_and_app_derive` enforces this narrow form (any other `essencia_core` token in an app file fails the sweep).

## Cargo dependency additions (approved by the user for Phase A)

| Crate / Feature | Version / Scope | Justification |
|---|---|---|
| `essencia-core` | path `../essencia-mobile/crates/essencia-core`, `default-features = false` | Shared domain/crypto/sync/pairing single source of truth (Handoff D1); pure build proves zero `rusqlite`/`libsqlite3-sys`/`uniffi` in `cargo tree -p essencia` |

No new crates enter the tree beyond `essencia-core`'s pure deps (`blake3`, `chacha20poly1305`, `x25519-dalek`, `zeroize`, plus already-present `base64`/`serde`/`serde_json`/`uuid`/`thiserror`/`getrandom`). `uuid` feature unification adds the core's version features; desktop's own `uuid` `v7` enablement is Phase A2.

## Consequences

- **+** One canonical implementation of ids, HLC, sealed envelopes, and pairing on both platforms; parity regressions surface as failing golden-vector tests, not as sync drift in the field.
- **+** Boundary and design-rule tests sweep trees dynamically, so new files are covered without touching hardcoded lists.
- **−** Desktop builds now depend on the sibling checkout being present (path dependency) until the pinned git dependency lands; CI must check out both repos side by side.
- **−** Phase A2 carries the behavioral half: `0008` application, `uuid/v7` enablement, dual-write sealing in save transactions (Handoff D5), and the sync-peer surface.
