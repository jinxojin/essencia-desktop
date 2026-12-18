# ADR-0002: Local-First SQLite + FTS5 Persistence, MCP-Ready Schema, and MSRV 1.94

- Status: accepted
- Date: 2026-12-06
- Context: Phase 5 persistence (replacing Phase 4's in-memory synthetic store)

## Decision

1. **Local-first with optional MCP priority:** Essencia runs natively as a
   standalone local desktop workspace backed by SQLite (`source_id = "local"`).
   When a user later connects an Essential Space MCP server (Phase 6), the active
   workspace prioritizes the MCP source (`source_id = "mcp:<profile_id>"`) while
   preserving local records intact in SQLite for backup or optional push when
   server capabilities allow.
2. **Persistence & serialization dependencies:** Adopt the planned Phase 5 crates
   originally scoped in ADR-0001:
   - `sqlx 0.9` (`default-features = false`, features: `["sqlite", "runtime-tokio", "migrate"]`)
   - `tokio 1` (features: `["rt-multi-thread", "macros", "sync"]`)
   - `iced 0.14` enabling the `tokio` feature alongside `image` so `iced::Task::perform`
     shares the Tokio executor cleanly without spawning a redundant runtime.
   - `serde 1` (`features = ["derive"]`) and `serde_json 1` for structured metadata,
     capability manifests, and lossless workspace snapshots.
3. **MSRV bump (`1.88` → `1.94`):** Adopting `sqlx 0.9` raises `package.rust-version`
   in `Cargo.toml` from `1.88` to `1.94` (validated locally on `rustc 1.100.1`).
4. **Zero extra path crates:** Cross-platform data-directory resolution stays in
   `src/platform` using `std::env` (`$XDG_DATA_HOME` / `$HOME/.local/share` on
   Linux, `Library/Application Support` on macOS, `%LOCALAPPDATA%` on Windows).
5. **MCP-ready schema metadata:** All primary entity tables in
   `migrations/0001_initial.sql` carry generic `source_id`, `remote_id`,
   `sync_state`, `remote_updated_at`, and `raw_payload_json` columns plus a
   `workspace_sources` table, without assuming any undocumented Nothing MCP
   endpoints.
6. **Strict 5-layer boundaries preserved:**
   - `src/ui` continues importing ONLY `iced` and `src/app`.
   - `src/app` remains pure Rust (`std`, `tracing`, `serde`, `src/services`) with
     zero `iced`, `sqlx`, `tokio`, `database`, or `integrations` imports, emitting
     `AppEffect` commands executed asynchronously via an opaque handle.
   - `src/services` coordinates `src/database`, `src/integrations`, and `src/platform`.

## License compatibility

All added crates (`sqlx`, `tokio`, `serde`, `serde_json`) are dual-licensed
`MIT OR Apache-2.0` (or `MIT`), combining cleanly with `GPL-3.0-or-later`.

## Consequences

- Builds require Rust `1.94+`.
- `migrations/0001_initial.sql` is embedded at compile time via `sqlx::migrate!`.
- Local-only mode stays quiet (`sync_state = 'local_only'`; mutations on
  configured MCP sources are marked `sync_state = 'pending_push'`).
- FTS5 tables (`captures_fts`, `tasks_fts`) are kept synchronized by SQLite
  triggers and always filtered by active `source_id`.
