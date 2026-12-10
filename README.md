# Open Essential

Open Essential is a free, open-source desktop client exploring a minimal,
monochrome-plus-red "essential" interaction style. It is an **independent
project inspired by the design language of Nothing OS**; it is **not
affiliated with, endorsed by, or sponsored by Nothing Technology Ltd.**

License: GPL-3.0-or-later (see `LICENSE`).

## Status

Milestones A–C are implemented and verified (`cargo test`: 558 passed,
0 failed): a
local-first Rust + Iced 0.14 workspace — SQLite + FTS5 persistence with
strict 5-layer boundaries (`docs/ARCHITECTURE.md`), Essential Key quick
capture (screen + voice + clipboard), a **managed local AI runtime** with
hardware probing, a **Global Essential Key** trigger CLI over a single-
instance Unix socket, tags + smart collections + auto-related captures,
Today's Schedule, and a 1-click **Markdown + JSON backup**. Nothing
Essential Space MCP v1.0 is supported but strictly optional.

## Requirements

- Rust 1.88+ (edition 2024; validated on rustc 1.100.0)
- Linux (Wayland or X11) for the current build; Windows/macOS tracked in
  `docs/PLATFORM_SUPPORT.md`
- No accounts, no cloud, no network required for core features. Local AI
  is optional and self-contained; the app auto-installs the official
  prebuilt `ggml-org/llama.cpp` release (`llama-server`) and whisper.cpp
  binaries on demand.

## Run

```sh
cargo run                 # default log level: info
RUST_LOG=debug cargo run  # verbose tracing
open-essential --db <path> | --memory
```

Open Essential is single-instance: a second launch focuses the running
window instead of opening a new one (use `--new-instance` to override).

## Global Essential Key

Bind a compositor hotkey to send triggers to the running instance over the
Unix socket (`$XDG_RUNTIME_DIR/open-essential.sock`):

```sh
open-essential --trigger capture   # screen grab + compact note bar (Ctrl+N tap)
open-essential --trigger voice     # toggle long voice recording (Ctrl+Shift+R)
open-essential --trigger search    # Spotlight overlay (Ctrl+K)
open-essential --trigger focus     # raise and focus the existing window
```

Niri example (shown, copyable, in `Settings → Hotkeys`):

```
Super+E { spawn "open-essential" "--trigger" "capture"; }
```

## Managed Local AI

`Settings → Local AI` probes RAM and live free VRAM, recommends a preset,
and installs everything with one `Download` click:

- **Lite** — Qwen 3.5 0.8B Q4 + Whisper base (~590 MB, runs on 4 GB machines)
- **Balanced** — Gemma 4 E2B Q4 + vision + Whisper large-v3-turbo (~4.1 GB)
- **Quality** — Gemma 4 E2B Q8 + vision + Whisper turbo Q8 (~5.5 GB, 8 GB+ VRAM)
- **Custom** — bring your own model files or URLs (plus optional external
  engines via `External` mode)

Engines run locally on `127.0.0.1` (ports 18080/18178), auto-unload after
120 s idle, and failures surface as copyable stderr banners. See
`docs/decisions/0006-managed-local-ai-ipc-tags-and-backup.md`.

## Backup

`Settings → Storage → Export backup` writes a timestamped folder under
`<data dir>/exports/` with a lossless `backup.json` plus human-readable
Markdown (`TASKS.md`, `COLLECTIONS.md`, `captures/<slug>.md`). Pure
filesystem I/O — no network.

## Validate

```sh
cargo fmt --check
cargo check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
```

## Layout

- `src/app` — pure application core (state, messages, transitions, IPC triggers)
- `src/ui` — Iced 0.14 shell (theme, components, views, drill-down Settings)
- `src/services` — business logic (store, MCP, media, AI supervisor, backup export)
- `src/database` — SQLite + FTS5 persistence (embedded migrations)
- `src/integrations` — MCP / local-AI catalog / downloader / keyring boundary
- `src/platform` — OS/window-system boundary (screenshot, audio, clipboard, hardware probe, IPC socket)
- `migrations/` — embedded SQLite schema migrations 0001–0004
- `design/TOKENS.toml` — design-token source of truth
- `docs/` — product, architecture, platform, accessibility docs and ADRs
- `AGENTS.md` — rules for AI agents working in this repo
- `THIRD_PARTY_NOTICES.md` — dependency and reference notices
