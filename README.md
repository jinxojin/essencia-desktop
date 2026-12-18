# Essencia

Essencia is a free, open-source desktop client exploring a minimal,
monochrome-plus-red "essential" interaction style. It is an **independent
project inspired by the design language of Nothing OS**; it is **not
affiliated with, endorsed by, or sponsored by Nothing Technology Ltd.**

License: GPL-3.0-or-later (see `LICENSE`).

## Status

Milestones A–C plus the peer-sync phases and Wave 1–3 refactors are implemented
and verified (`cargo test`: **1,024 passed, 0 failed** — 966 unit, 19 boundary,
9 headless `desktop_smoke`, 27 `platform_compat`, 3 sync-vector, plus 1 opt-in
live Quality 4B text+vision test). The result is a local-first Rust + Iced 0.14
workspace — blank fresh SQLite + FTS5 persistence with strict 5-layer boundaries
(`docs/ARCHITECTURE.md`), inline confirmations on destructive actions, Essential
Key quick capture (screen + voice + clipboard), a **managed local AI runtime**
with hardware probing and **Prompt v8c** extraction (two-stage vision-to-text
gate + opt-in `--reasoning auto`), a **Global Essential Key** trigger CLI over a
single-instance Unix socket, tags + smart collections + auto-related captures,
For You buckets + Today's Schedule, **Backup export with an import-merge path**,
and opt-in device-to-device **Peer Sync** with Essencia Mobile (QR/`ESSA2:`
pairing, sealed batches, BLAKE3 media blobs). Nothing Essential Space MCP v1.0
is supported but strictly optional.

## Requirements

- Rust 1.94+ (edition 2024; pinned in `Cargo.toml` per ADR-0002)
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
essencia --db <path> | --memory
```

Essencia is single-instance: a second launch focuses the running
window instead of opening a new one (use `--new-instance` to override).

## Global Essential Key

Bind a compositor hotkey to send triggers to the running instance over the
Unix socket (`$XDG_RUNTIME_DIR/essencia.sock`):

```sh
essencia --trigger capture   # screen grab + compact note bar (Ctrl+N tap)
essencia --trigger voice     # toggle long voice recording (Ctrl+Shift+R)
essencia --trigger search    # Spotlight overlay (Ctrl+K)
essencia --trigger focus     # raise and focus the existing window
```

Niri example (shown, copyable, in `Settings → Hotkeys`):

```
Super+E { spawn "essencia" "--trigger" "capture"; }
```

## Managed Local AI

`Settings → Local AI` probes RAM and live free VRAM, recommends a preset,
and installs everything with one `Download` click:

- **Lite** — Qwen 3.5 0.8B **Q6_K** + vision + Whisper base Q5_1 (~904 MB, runs
  on 4 GB machines; shared with mobile)
- **Standard** — Qwen 3.5 2B **Q4_K_M** + vision + Whisper small Q5_1
  (shared with mobile)
- **Quality** — Qwen 3.5 4B **Q4_K_M** + vision + Whisper large-v3-turbo Q8_0
  (~4.25 GB, 8 GB+ VRAM)
- **Custom** — bring your own model files or URLs (custom `.gguf` files get a
  `TEXT`/`VISION`/`UNKNOWN` header probe; optional external engines via
  `External` mode)

The capture prompt is **Prompt v8c** (anti-bleed rules + two-stage
vision-to-text gate) with a deterministic post-processing hygiene pass. Managed
`llama-server` runs with `--reasoning off` by default and switches to
`--reasoning auto --reasoning-effort low --reasoning-budget 192` when the
opt-in Reasoning toggle is enabled (so the Stage 1 vision gate stays
non-thinking). Engines run locally on `127.0.0.1` (ports 18080/18178),
auto-unload after 120 s idle, and failures surface as copyable stderr banners.
See `docs/decisions/0006-managed-local-ai-ipc-tags-and-backup.md`.

## Peer Sync (opt-in, device-to-device)

`Settings → Peer Sync` pairs this desktop with your own Essencia Mobile
devices over the LAN — no account, no server:

- **Pairing:** scannable QR + copyable `ESSA2:` code (v1 `ESSA1:` still
  decodes), paste-to-pair, and a global Accept/Decline banner for
  vault-authenticated inbound `essencia-pair/v1` requests.
- **Vault conflicts:** Merge & pair (re-seal this desktop's log under the
  peer vault) or two-step Erase desktop & pair (mobile ADR-0090).
- **Transport:** `iroh` QUIC on `essencia-sync/v1` with
  `_essencia-sync._tcp.local.` mDNS; LAN-only unless `Allow relay (VPN & 5G)`
  is enabled.
- **Sharing:** sealed HLC/dual-stamped batches, tombstone pruning, and
  BLAKE3 `blobs/<hash>` media that travels hash-only and is verified on
  arrival. A vault-synced `SyncPrefs` row shares the image/audio/relay policy.
- **Automation:** auto-listens while open with a paired device and syncs a few
  seconds after changes; `Sync now` and a `Listen on LAN` pause toggle are
  always available. Linux firewall blocks are cleared through an explicit,
  previewed `pkexec` UFW/firewalld rule.

See `docs/decisions/0008-adopt-essencia-core-and-sync-schema.md` and
`docs/decisions/0009-peer-sync-iroh-transport-and-qr-pairing.md`.

## Backup

`Settings → Storage → Export backup` writes a timestamped folder under
`<data dir>/exports/` with a lossless `backup.json` plus human-readable
Markdown (`TASKS.md`, `COLLECTIONS.md`, `captures/<slug>.md`) and, by default,
a `media/<hash>` sidecar of verified blobs. `Import backup` merges a folder
or `backup.json` by id — never replacing local data — and verifies sidecar
media against its hash before ingest (mobile ADR-0075/0096). Pure filesystem
I/O — no network.

## Validate

All five gates must pass with zero warnings:

```sh
cargo fmt --check
cargo check
AWS_LC_SYS_USE_SYSTEM=0 cargo clippy --all-targets --all-features -- -D warnings
AWS_LC_SYS_USE_SYSTEM=0 cargo test        # includes boundaries + desktop_smoke
AWS_LC_SYS_USE_SYSTEM=0 cargo test --test desktop_smoke smoke_live_quality_4b_end_to_end -- --ignored --nocapture
AWS_LC_SYS_USE_SYSTEM=0 cargo build --release
```

`AWS_LC_SYS_USE_SYSTEM=0` keeps aws-lc building from source on hosts without
the system lib; set it for `test`/`build --release` on Linux.

## Contributing

Setup (Linux/macOS/Windows, incl. the sibling `essencia-mobile` checkout),
architecture guardrails, and the PR verification checklist live in
[`CONTRIBUTING.md`](CONTRIBUTING.md).

## Layout

- `src/app` — pure application core (state, messages, transitions, IPC triggers, `store_runtime` + `lan_listener`, peer-sync + toast state)
- `src/ui` — Iced 0.14 shell (theme, components, views, split `views/settings/*` tabs, floating toast)
- `src/services` — business logic (store, MCP, media, split `ai_supervisor/*`, backup export/import, peer sync, BLAKE3 blobs)
- `tests/` — `boundaries.rs`, `desktop_smoke.rs` (headless E2E + opt-in live 4B test), `platform_compat.rs`, `sync_vectors.rs`
- `src/database` — SQLite + FTS5 persistence (embedded migrations)
- `src/integrations` — MCP / local-AI catalog / downloader / keyring / iroh transport / LAN firewall
- `src/platform` — OS/window-system boundary (screenshot, audio, clipboard, hardware probe, IPC socket)
- `migrations/` — embedded SQLite schema migrations 0001–0008 (0001–0007 shared with mobile, never edited)
- `design/TOKENS.toml` — design-token source of truth (`radius.medium = 20`)
- `docs/` — product, architecture, platform, accessibility docs and ADRs
- `CONTRIBUTING.md` — cross-platform (Linux/macOS/Windows) development & contributing guide
- `AGENTS.md` — rules for AI agents working in this repo
- `THIRD_PARTY_NOTICES.md` — dependency and reference notices
