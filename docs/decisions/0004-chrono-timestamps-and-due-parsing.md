# ADR-0004: Structured Local Timestamps (`chrono`) and Migration 0002

- Status: accepted
- Date: 2026-12-07
- Context: Systemic persistence audit findings F1–F4 (`phase5_systemic_audit.md`)

## Decision

1. **Adopt `chrono 0.4` (`default-features = false`, features: `["clock", "std", "serde"]`):**
   Replace string-only `due_label` / `created_label` handling with real local
   wall-clock timestamps (`NaiveDateTime` / `DateTime<Local>`) so:
   - Natural due inputs (`"Yesterday 15:00"`, `"15:00 Yesterday"`,
     `"Today 18:00"`, `"Tomorrow 14:00"`, weekday + time, and ISO
     `YYYY-MM-DD [HH:MM[:SS]]`) parse deterministically into local
     `YYYY-MM-DDTHH:MM:SS` strings matching Essential Space MCP's floating local
     `dueDate` wire format (`docs/MCP_SPEC.md`).
   - `TaskStatus::Overdue` is evaluated dynamically (`due_at < now`) on task
     creation, unchecking, and workspace reload rather than hardcoded only in
     mock fixtures.
   - Newly created captures persist real `created_at` timestamps instead of a
     frozen `"Just now"` string.
   - Toggling a task completed/open preserves its real `due_at` and `due_label`
     instead of overwriting with `"Done"` / `"Sample slot"`.
2. **Additive SQLite migration (`migrations/0002_timestamps.sql`):**
   Add nullable `due_at TEXT` to `tasks` and `created_at TEXT` to `captures`
   so existing databases upgrade cleanly with zero data loss.

## License compatibility

`chrono` is dual-licensed `MIT OR Apache-2.0`, combining cleanly with
`GPL-3.0-or-later`.

## Consequences

- `src/app/datetime.rs` remains pure Rust (`std` + `chrono` only; no `iced`,
  `sqlx`, or `reqwest`) and keeps every parser/formatter unit-testable against
  an explicit `now: NaiveDateTime` parameter.
- `migrations/0002_timestamps.sql` is embedded alongside `0001_initial.sql` in
  `src/database/mod.rs`.
