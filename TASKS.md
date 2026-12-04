# TASKS.md — Open Essential roadmap

Phases run in order; each phase gates on `cargo fmt --check`, `cargo check`,
`cargo clippy --all-targets --all-features -- -D warnings`, and `cargo test`.

## Phase 0 — Ideation & research — ✅ done
- Define the independent Nothing-inspired identity (no affiliation).
- Collect design references (`design/references/`).

## Phase 1 — Foundation — ✅ done (2026-12-03)
- [x] Cargo package: edition 2024, rust-version 1.88, GPL-3.0-or-later.
- [x] Verified crates.io matrix for active + planned deps (Task 1A; recorded in ADR-0001).
- [x] Iced 0.14 shell: title, status placeholder, Light/Dark toggle (Task 1B).
- [x] 5-layer boundaries with stub modules + `tests/boundaries.rs` (Task 1B).
- [x] Design tokens in `design/TOKENS.toml` mirrored in `src/ui/theme`.
- [x] Phase 1 polish fixes + governance/docs/ADR/LICENSE/CI (Task 1C).

## Phase 2 — Design system — 🔄 in progress
- [x] Task 2A — reference/license audit + conflict resolution (Neon decisions:
  dark #000/#0E0E0E/#171717 tiers, role-based typography, radius cap 8px,
  no shadows/glassmorphism/gradients; recorded in THIRD_PARTY_NOTICES.md).
- [x] Task 2B — finalize `design/TOKENS.toml` (full light/dark palettes,
  typography scale + budgets, spacing xs–xxxl, radius none/small/medium/pill,
  motion, dot-matrix rules) and mirror in `src/ui/theme`; author
  `docs/DESIGN_SYSTEM.md` + `docs/COMPONENTS.md`.
- [x] Task 2C — design-skill capture under `.agents/skills/essential-design/`
  (SKILL.md + 5 references, synchronized with TOKENS.toml/theme/docs).
- [x] Component library (buttons, cards, lists) implemented in `src/ui/components`
  (`controls/surfaces/feedback/state.rs`, specs from `docs/COMPONENTS.md`; 45/45 tests).
- [ ] Light/Dark parity audit against WCAG contrast (see ACCESSIBILITY.md).

## Phase 3 — Design build-out — ✅ design items done (2026-12-04); persistence pending
- [x] Bundle OFL-1.1 fonts (Geist, Geist Mono, Doto, Newsreader) in `assets/`,
  embedded via `include_bytes!` in `src/ui/theme/fonts.rs` and registered in
  `src/ui/mod.rs` (`app.font(*bytes)` + `default_font(UI_FONT)`).
- [x] Component library from `docs/COMPONENTS.md` in `src/ui/components/`.
- [x] Task 3C — standalone interactive showcase `examples/design_showcase.rs`
  (fonts, live Light/Dark toggle, UI scale presets 0.9/1.0/1.25/1.5, 5-state
  machine, full Controls/Surfaces/Feedback kit, zero hardcoded hex; unit tests
  under `--all-targets`); `iced-implementation.md` synced to verified 0.14 APIs.
- [ ] Adopt sqlx 0.9.1 + tokio 1.54.1 (MSRV 1.94 impact — needs ADR + MSRV decision).
- [ ] SQLite migrations in `migrations/`; `src/database` implementation.

## Phase 4 — Provider & chat core — ☐
- [ ] Provider abstraction in `src/services`; message/thread domain in `src/app`.
- [ ] serde/serde_json adoption.

## Phase 5 — MCP integration — ☐
- [ ] rmcp 3.12.1 client in `src/integrations`; tool registry UI.
- [ ] Document only capabilities the MCP spec actually defines.

## Phase 6 — Secrets & networking — ☐
- [ ] keyring 4.2.0 (Secret Service on Linux) for API keys; reqwest 0.13.5 HTTP client.

## Phase 7 — Accessibility & input polish — ☐
- [ ] Keyboard-only navigation audit, focus rings, screen-reader labels.

## Phase 8 — Packaging — ☐
- [ ] Flatpak, AppImage, Windows, macOS targets (`packaging/`).

## Phase 9 — Release hardening — ☐
- [ ] CI matrix per platform, release notes, 0.1 tag, license audit refresh.
