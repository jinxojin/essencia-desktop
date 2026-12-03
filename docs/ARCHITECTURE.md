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
3. **`src/database` — persistence (Layer 3).** SQLite + migrations in
   Phase 3 (sqlx/tokio planned). No UI imports.
4. **`src/integrations` — external world (Layer 4).** MCP (rmcp), HTTP
   (reqwest), keyring — planned, not present in Phase 1. No UI imports.
5. **`src/services` — business logic (Layer 5).** Coordinates `database`
   and `integrations`; `app` will drive it in later phases. Never imports `ui`.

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
