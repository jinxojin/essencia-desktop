# ARCHITECTURE.md — five strict layers

Open Essential enforces a one-directional dependency graph so that the UI
can never touch persistence or external integrations directly. Stubs exist
today; the rules bind all later phases.

```
ui ──▶ app ──▶ services ──▶ database
                └────────▶ integrations
platform (cross-cutting, imported by services only)
```

## Layers

1. **`src/app` — application core (Layer 1).** Pure Rust: state, messages,
   state transitions. Imports only std + `tracing`. Never `iced`, never
   `database`, never `integrations`. This keeps product logic unit-testable
   without a renderer.
2. **`src/ui` — Iced shell (Layer 2).** `iced` + `app` only. Theme tokens
   mirror `design/TOKENS.toml`. **Never imports `database` or
   `integrations`** — UI != DB/MCP is the core boundary rule.
3. **`src/database` — persistence (Layer 3).** Local-first SQLite + FTS5
   (`sqlx 0.9` + embedded `migrations/0001_initial.sql`, WAL mode, source-scoped
   MCP-ready metadata). No UI, app, services, or integrations imports.
4. **`src/integrations` — external world (Layer 4).** Essential Space MCP v1.0
   (`reqwest` JSON-RPC 2.0 + OAuth 2.1 PKCE + `keyring 4.2` OS credential store)
   and the offline synthetic `mock` provider. No UI, app, services, or database imports.
5. **`src/services` — business logic (Layer 5).** Coordinates `database`,
   `integrations`, and `platform` (`SpaceStore` for SQLite + FTS5,
   `McpWorkspaceService` for live Essential MCP). Never imports `ui` or `app`.

**Cross-cutting `src/platform`:** OS/Wayland/X11 detection; imported by
services, never by `ui`/`app` logic paths that must stay portable.

## Enforcement

- `tests/boundaries.rs` asserts boundary types stay inert and pure app
  state drives theme selection.
- AGENTS-style review rules forbid cross-layer imports; CI runs clippy on
  all targets so dead/inert stubs stay warning-free.
- Adding a dependency requires an ADR (see `docs/decisions/`).

## Data flow (target, later phases)

UI emits `AppMessage` → `app::update` mutates state → services perform
DB/MCP work asynchronously → result messages update state → UI re-renders.
The UI never learns *how* data was fetched.
