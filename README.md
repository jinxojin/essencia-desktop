# Open Essential

Open Essential is a free, open-source desktop client exploring a minimal,
monochrome-plus-red "essential" interaction style. It is an **independent
project inspired by the design language of Nothing OS**; it is **not
affiliated with, endorsed by, or sponsored by Nothing Technology Ltd.**

License: GPL-3.0-or-later (see `LICENSE`).

## Status

Phase 1 (foundation) is complete: an Iced 0.14 desktop shell with Light/Dark
theme tokens, a pure application core, strict layer boundaries, boundary
tests, CI, and governance docs. No chat, database, MCP, or provider
functionality exists yet — see `TASKS.md` for the roadmap.

## Requirements

- Rust 1.88+ (edition 2024; validated on rustc 1.100.0)
- Linux (Wayland or X11) for the current build; Windows/macOS tracked in
  `docs/PLATFORM_SUPPORT.md`

## Run

```sh
cargo run                 # default log level: info
RUST_LOG=debug cargo run  # verbose tracing
```

## Validate

```sh
cargo fmt --check
cargo check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
```

## Layout

- `src/app` — pure application core (state, messages, transitions)
- `src/ui` — Iced 0.14 shell (theme, components, views)
- `src/services` — business-logic boundary stub
- `src/database` — persistence boundary stub
- `src/integrations` — MCP/HTTP/keyring boundary stub
- `src/platform` — OS/window-system boundary stub
- `design/TOKENS.toml` — design-token source of truth
- `docs/` — product, architecture, platform, accessibility docs and ADRs
- `AGENTS.md` — rules for AI agents working in this repo
- `THIRD_PARTY_NOTICES.md` — dependency and reference notices
