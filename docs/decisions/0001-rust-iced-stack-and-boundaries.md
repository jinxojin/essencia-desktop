# ADR-0001: Rust + Iced stack and strict layer boundaries

- Status: accepted
- Date: 2026-12-03
- Context: Phase 1 foundation (Tasks 1A–1C)

## Decision

1. **Language/toolchain:** Rust, edition 2024, `rust-version = 1.88`
   (validated on rustc 1.100.0).
2. **UI framework:** `iced 0.14.0` with default features (wgpu rendering,
   tiny-skia text, wayland + x11 backends, crisp mode, Linux theme
   detection). Iced is chosen for pure-Rust immediate-mode state-driven UI
   that keeps the app core renderer-independent.
3. **Observability:** `tracing 0.1.44` + `tracing-subscriber 0.3.23`
   (env-filter only). Default level `info`; `RUST_LOG` overrides.
4. **License:** GPL-3.0-or-later for the whole combined work.
5. **Explicit framework exclusions:** no Electron, no Tauri, no React or any
   JavaScript/TypeScript UI layer, no Slint, no Qt, no GTK. The stack is pure
   Rust + Iced; alternatives were considered and rejected for Phase 1+.
6. **Boundaries:** five strict layers (app / ui / database / integrations /
   services) plus a cross-cutting platform layer; UI never imports database
   or integrations (UI != DB/MCP rule).

## Verified crates.io matrix (Task 1A, 2026-12-03)

Active in Cargo.toml:

| Crate | Version | License | MSRV |
|---|---|---|---|
| iced | 0.14.0 | MIT | 1.88 |
| tracing | 0.1.44 | MIT | 1.65 |
| tracing-subscriber | 0.3.23 (env-filter) | MIT | 1.65 |

Planned later phases (not yet dependencies):

| Crate | Version | License | MSRV | Phase |
|---|---|---|---|---|
| tokio | 1.54.1 | MIT | 1.85 | 3 |
| rmcp | 3.12.1 | Apache-2.0 | 1.88 | 5 |
| reqwest | 0.13.5 | MIT OR Apache-2.0 | 1.85 | 6 |
| serde | 1.0.229 | MIT OR Apache-2.0 | 1.56 | 4 |
| serde_json | 1.0.154 | MIT OR Apache-2.0 | 1.71 | 4 |
| sqlx | 0.9.1 | MIT OR Apache-2.0 | **1.94** | 3 |
| keyring | 4.2.0 (default v1 zbus Secret Service) | MIT OR Apache-2.0 | 1.88 | 6 |

## Consequences

- MIT/Apache-2.0 dependencies combine cleanly with GPL-3.0-or-later.
- Adopting sqlx raises the MSRV from 1.88 to 1.94 and requires a new ADR.
- The boundary rules are permanent; every future feature must route DB/MCP
  access through `services`, keeping `ui` and `app` pure.
- iced's Linux theme detection means Light/Dark defaults follow the user's
  desktop theme; the in-app toggle overrides presentation mode.
