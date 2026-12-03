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

## Phase 2 — Design system — ☐
- [ ] Extend tokens (typography scale, motion); component library (buttons, cards, lists).
- [ ] Light/Dark parity audit against WCAG contrast (see ACCESSIBILITY.md).

## Phase 3 — Local persistence — ☐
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
