# AGENTS.md — Essencia

Always-loaded rules for any agent (human or AI) working in this repo.
Read `docs/ARCHITECTURE.md`, `docs/PRODUCT.md`, `TASKS.md`, and
`docs/decisions/` before larger changes; nothing here overrides them.

## Project identity

Essencia is an **independent** open-source desktop client inspired by
the design language of Nothing OS. It is not affiliated with, endorsed by,
or sponsored by Nothing Technology Ltd. Never claim affiliation, use
Nothing trademarks as ours, or imply an official product.

Never invent or assume undocumented Nothing cloud capabilities. Only implement
integration behavior that is documented in `docs/` or an accepted ADR;
otherwise record it as unknown and stop.

## Always-loaded rules

1. Rust edition 2024, `rust-version = 1.94` (per ADR-0002). Keep `Cargo.toml` metadata
   (GPL-3.0-or-later, publish = false) intact.
2. Strict layer boundaries (see below) are binding. A cross-layer import is
   a defect, not a shortcut.
3. `src/app` is pure Rust: std + `tracing` only. No `iced`, no Iced types.
4. `src/ui` imports only `iced` and `app`. Never `database`, never
   `integrations`, never `platform`.
5. Design tokens come from `design/TOKENS.toml` — the single source of
   truth for colors, spacing, radius. Mirror changes in
   `src/ui/theme/mod.rs`; never hardcode hex/px/radius literals (`999.0`, `0.0`)
   or inline `Style { ... }` closures inside `src/ui/views/`. Put all widget
   styles in `src/ui/theme/styles.rs` and reusable primitives in
   `src/ui/components/`. Keep one focused view per file under `src/ui/views/`
   and bind status/sync copy to `AppState` (never hardcode offline/sample
   strings in views). Verify glyph coverage in bundled OFL fonts before using
   Unicode symbols (`✓`/`⌕`/`🔍` are absent from Geist; build geometric icons
   from pure Iced containers).
6. Adding any dependency requires an ADR in `docs/decisions/` first.
7. New behavior ships with tests; keep `tests/boundaries.rs` green and
   extend it when structure changes.
8. Run all 5 validation commands below before declaring work done. Warnings
   are failures (`clippy -D warnings`).
9. No secrets, credentials, or telemetry in the repo or logs. Keyring
   access (later phases) must stay in `src/integrations`.
10. Keep changes focused and minimal ("remaster", not overhaul). Do not
    broaden scope beyond the task; do not commit unless asked.
11. **Cross-repo parity lockstep (`../essencia-mobile`).** Whenever a change
    touches a shared contract — `design/TOKENS.toml`, `migrations/`,
    `essencia-core` / `essencia-transport`, AI extraction `SYSTEM_PROMPT` or
    model presets, backup schema, task reminders, or user-facing parity
    features — keep the sibling mobile repo in lockstep: mirror the update
    in `../essencia-mobile` in the same session when authorized, or record
    the exact follow-up in `../essencia-mobile/docs/DESIGN_SYNC.md` and
    `TASKS.md` before closing the task. Never let shared contracts drift
    silently.
12. **Release tags are two-tier: public "What's New" + technical CHANGELOG.**
    Annotated tags (`git tag -a vX.Y.Z`, ideally `-F` from a draft saved
    under `docs/releases/vX.Y.Z-whats-new.md`) carry the public "What's
    New": an energized ASD-STE100 opener (2–3 sentences), outcome-led bold
    bullets, zero commit SHAs / file paths / ADR numbers / class names;
    exclamations stay in the title/opener of major releases only.
    `CHANGELOG.md` stays the full technical contributor log (SHAs, ADRs,
    refactors) and is exempt from STE100. Before drafting either, run
    `git log <prev-tag>..HEAD --oneline` and review parity rows dated since
    the previous tag — every user-facing feature must appear (Custom
    Endpoint and Vault Key were missed once). The mobile repo's
    `scripts/check-ste100-docs.py --file <path>` is the mechanical gate for
    the tag text.
13. **Unconditional doc, skill, and screenshot sync.** Before finishing or
    pushing any change (regardless of execution mode — direct, executor, swarm,
    or worker), update every affected doc, skill, and screenshot strictly from
    the diff:
    - `design/TOKENS.toml` or `src/ui/theme/` → `src/ui/theme/mod.rs`,
      `.agents/skills/essential-design/references/tokens.md`,
      `docs/DESIGN_SYSTEM.md`, `../essencia-mobile/docs/DESIGN_SYNC.md`.
    - UI views, defaults, copy, or settings → `docs/COMPONENTS.md`,
      `docs/PRODUCT.md`, `README.md`, and retake affected
      `docs/assets/screen-*.png` (never show stale layouts or private/clipboard
      data).
    - AI prompts / model presets → `README.md`, `docs/PRODUCT.md`,
      `../essencia-mobile/docs/DESIGN_SYNC.md`.
    - `Cargo.toml` dependencies → ADR first + `THIRD_PARTY_NOTICES.md`.
    - Platform / packaging changes → `README.md`, `docs/PLATFORM_SUPPORT.md`,
      `CONTRIBUTING.md`.
    Avoid hardcoded rule/test counts in prose headings or summaries.

## 5-layer dependency graph (one direction only)

```
ui ──▶ app ──▶ services ──▶ database
                └────────▶ integrations
platform (cross-cutting; imported by services only)
```

- `src/app` (L1): state, messages, transitions. std + `tracing` only.
- `src/ui` (L2): Iced shell; `iced` + `app` only. UI never touches
  database/integrations — UI != DB is the core rule.
- `src/database` (L3): persistence (SQLite + FTS5 via SQLx). No UI imports.
- `src/integrations` (L4): HTTP/keyring/local-AI/peer transport. No UI imports.
- `src/services` (L5): coordinates database + integrations. Never imports
  `ui`. `platform` is for services only.

Data flow: UI emits `AppMessage` → `app::update` → services do DB/AI/peer
work asynchronously → result messages update state → UI re-renders. The UI
never learns how data was fetched.

## Validation (all must pass, 0 errors/warnings)

```sh
python3 scripts/gen_icons.py --check
python3 scripts/gen_mascots.py --check
cargo fmt --check
AWS_LC_SYS_USE_SYSTEM=0 cargo check
AWS_LC_SYS_USE_SYSTEM=0 cargo clippy --all-targets --all-features -- -D warnings
AWS_LC_SYS_USE_SYSTEM=0 cargo test
AWS_LC_SYS_USE_SYSTEM=0 cargo build --release
```

UI assets & launch helpers:
- Icon packs (`Classic` default, `Dot Matrix` 11×11 toggle in `Settings > Appearance`, persisted as `icon_pack` in the `settings` KV table) live in `assets/icons/{classic,dot}/` and are generated/checked by `scripts/gen_icons.py` (`src/ui/icons.rs`).
- Animated 3-frame Pica dot-matrix mascots (`assets/mascots/`, dark + `_light` variants, `900 ms` hard-cut frame step, static frame `0` on `reduced_motion`) are generated/checked by `scripts/gen_mascots.py`.
- Transparent in-app Pica brand marks live in `assets/branding/pica_mark_{light,dark}.svg` via `pica_brand_bytes(ThemeMode)` (`assets/branding/essencia.svg` remains the opaque launcher icon synced with Mobile).
- Launch flags include `--view <for-you|library|collections|search|settings>`, `--settings-tab <appearance|local-models|hotkeys|storage|sync|about>` (`local-ai`/`peer-sync` aliases kept), `--overlay <quick-capture|search>`, `--query <text>`, and `--select <capture-id>` (applied after `WorkspaceLoaded`).

Run from the repo root. Do not run `git init`/`add`/`commit` unless the
task explicitly authorizes it.
