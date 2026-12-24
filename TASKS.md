# TASKS.md — Essencia roadmap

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

## Phase 2 — Design system — 🔄 in progress
- [x] Task 2A — reference/license audit + conflict resolution (Neon decisions:
  dark #000/#0E0E0E/#171717 tiers, role-based typography, radius cap 8px,
  no shadows/glassmorphism/gradients; recorded in THIRD_PARTY_NOTICES.md).
- [x] Task 2B — finalize `design/TOKENS.toml` (full light/dark palettes,
  typography scale + budgets, spacing xs–xxxl, radius none/small/medium/pill,
  motion, dot-matrix rules) and mirror in `src/ui/theme`; author
  `docs/DESIGN_SYSTEM.md` + `docs/COMPONENTS.md`.
- [x] Task 2C — design-skill capture under `.agents/skills/essential-design/`
  (SKILL.md + 5 references, synchronized with TOKENS.toml/theme/docs).
- [x] Component library (buttons, cards, lists) implemented in `src/ui/components`
  (`controls/surfaces/feedback/state.rs`, specs from `docs/COMPONENTS.md`; 45/45 tests).
- [x] Light/Dark parity audit against WCAG contrast (2026-12-16): automated
  WCAG 2.1 AA contrast suite in `src/ui/theme/mod.rs` (body ≥4.5:1, UI/large/
  focus-ring ≥3.0:1 across Light/Dark/Extra Dark incl. Essential Yellow
  pairs); verified matrix + recorded marginal findings in ACCESSIBILITY.md;
  `design/TOKENS.toml` intentionally unchanged.

## Phase 3 — Design build-out — ✅ done (2026-12-04)
- [x] Bundle OFL-1.1 fonts (Geist, Geist Mono, Doto, Newsreader) in `assets/`,
  embedded via `include_bytes!` in `src/ui/theme/fonts.rs` and registered in
  `src/ui/mod.rs` (`app.font(*bytes)` + `default_font(UI_FONT)`).
- [x] Component library from `docs/COMPONENTS.md` in `src/ui/components/`.
- [x] Task 3C — standalone interactive showcase `examples/design_showcase.rs`
  (fonts, live Light/Dark toggle, UI scale presets 0.9/1.0/1.25/1.5, 5-state
  machine, full Controls/Surfaces/Feedback kit, zero hardcoded hex; unit tests
  under `--all-targets`); `iced-implementation.md` synced to verified 0.14 APIs.

## Phase 4 — Essential Space core & desktop application shell — ✅ done (2026-12-05); persistence pending
- [x] Essential Space domain in `src/app` (`src/app/domain.rs`, `src/app/mod.rs`:
  `WorkspaceView::{ForYou, Library, Collections, Search, Settings}`,
  `Capture` across `Note`/`Voice`/`Screenshot`/`Web`, `ExtractedLink`,
  `SpaceEvent`, `SpaceTask` across `Upcoming`/`Overdue`/`Completed`,
  `Collection` manual & smart, `ClipboardPreview`, `QuickCaptureDraft`,
  `SyncStatus`, `PendingChange` — 100% synthetic local sample data).
- [x] `SpaceService` facade + pluggable `SyncAdapter` trait (`OfflineMcpAdapter`)
  in `src/services/mod.rs` delegating to honest offline mock data in
  `src/integrations/mock.rs` (`LOCAL · MCP OFFLINE`).
- [x] Desktop Essential Space UI shell in `src/ui/views/` (`sidebar.rs`,
  `for_you.rs`, `library.rs`, `inspector.rs`, `collections.rs`, `settings.rs`,
  `modals.rs`, `media.rs`, `mod.rs`): fixed 260px sidebar with top geometric
  Search icon, 3 calm bordered nav items (`For you`, `Library`, `Collections`),
  and a bottom utility footer (`Settings` + local persistence indicator),
  `For you` overview, `Library` with `From clipboard` + clickable filter chips
  + 2-column masonry grid (two independent-height columns via the pure
  `masonry_columns` partition), 340px right Detail Inspector (uppercase Doto
  summary, tasks, links, related captures, collections, delete), `Collections`,
  and `Settings` (appearance + MCP connection status).
- [x] Centered modal overlays replace the old inline panels: playful centered
  Quick Capture dialog and dead-middle Spotlight Search (`modals.rs`) —
  Round 1: one unified widget tree with a stable input `Id` so focus, caret,
  and selection survive idle → active rebuilds while typing; Round 2: a focus
  task whenever Search opens (sidebar icon, `Ctrl+K`) or the query is cleared,
  so the input is always auto-focused on open. `Ctrl/Cmd+K` toggles Search,
  `Ctrl/Cmd+N` toggles Quick Capture, `Esc` dismisses either.
- [x] Embedded synthetic sample imagery: 5 100%-synthetic PNGs under
  `assets/samples/` rendered as Library thumbnails via `media.rs` and the
  `iced` `image` feature (the only Cargo change; no new crates).
- [x] CLI via `ui::LaunchOptions` + `ui::run_with_options`: `--dark`,
  `--view <for-you|library|collections|search|settings>`,
  `--overlay <quick-capture|search>`, `--query <text>` (prefills Spotlight),
  `--select <capture-id>` (opens the inspector on boot).
- [x] Updated `docs/PRODUCT.md` and `tests/boundaries.rs`.
- [ ] serde/serde_json adoption — pending (paired with persistence in Phase 5).

## Phase 5 — Persistence (SQLite + FTS5) — ✅ done (2026-12-07)
- [x] Adopted `sqlx 0.9.1` + `tokio 1.54.1` + `serde`/`serde_json` + `iced/tokio` (`rust-version = 1.94`, ADR-0002).
- [x] MCP-ready, source-scoped SQLite schema & triggers (`migrations/0001_initial.sql`), FTS5 BM25 search (`src/database`), std platform data path (`src/platform`), and `SpaceStore` + `WorkspaceSnapshot` (`src/services/store.rs`).
- [x] Opaque `StoreRuntime` & `AppEffect` persistence pipeline (`src/app/store_runtime.rs`, `src/app/mod.rs`), `--db <path>` / `--memory` CLI flags with session-only `--dark`/`--no-motion` overrides (`src/ui/mod.rs`), Settings DB location + Clear workspace, and non-destructive persistence error banners.

## Phase 6 — Essential Space MCP client & OAuth 2.1 — 🔄 in progress (client proven against server; upstream account gate active)
- [x] Verified read-only MCP v1.0 discovery against `https://mcp.essential.com/mcp` (`docs/MCP_SPEC.md`, 13 tools, OAuth 2.1 PKCE + RFC 7591 at `https://mcp.nothing.tech`).
- [x] Adopted `reqwest 0.13.5` + `keyring 4.2.0` + `uuid`/`sha2`/`base64`/`url` (ADR-0003).
- [x] OAuth 2.1 PKCE (`S256`) + desktop loopback + manual callback URL fallback + OS keyring token store (`src/integrations/mcp/`).
- [x] Live JSON-RPC 2.0 client for all 13 verified Essential MCP tools (`essential_health`, `essential_search`, records/summary/transcript, notes, confirmed todos CRUD + AI suggestions) with automatic `401` refresh and `409` optimistic-concurrency handling.
- [x] Capability-gated `services` / `app` / Settings / Inspector / Quick Capture UI wiring.
- [ ] Live end-to-end test against user's Essential Space account + optional offline SQLite mirror integration.

## Phase 6b — Peer sync, backup parity, prompt v5 — ✅ done (2026-12-12 → 2026-12-16)
Shipped through commit `8217833`; details in `docs/PRODUCT.md`,
`docs/ARCHITECTURE.md`, ADR-0008/0009.

- [x] Adopted `essencia-core` (ADR-0008) for domain, sync schema/vectors, HLC
  + dual stamps, crypto, pairing, backup, and `derive`; `CORE_VERSION` shown
  in Settings → About.
- [x] Peer Sync (`Settings → Peer Sync`): keyring identity, `ESSA2:` v2
  payload + scannable QR (v1 decode retained), paste-to-pair, inbound
  `essencia-pair/v1` Accept/Decline banner, ADR-0090 vault merge / two-step
  erase, `SyncPrefs` (pictures / voice memos / relay) convergence, tombstone
  pruning, and BLAKE3 `blobs/<hash>` media.
- [x] `iroh` QUIC transport on `essencia-sync/v1` + LAN mDNS (ADR-0009),
  opt-in `N0` relay for VPN/5G, foreground LAN listener with auto-listen /
  debounced auto-sync, and the previewed `pkexec` UFW/firewalld helper.
- [x] Backup parity: ADR-0096 `media/<hash>` sidecar (default on) and
  ADR-0075 import-merge (upsert-by-id, desktop **or** mobile schema, never
  destructive).
- [x] AI parity: Prompt v5 + `strip_narrator_prefix` (ADR-0098), Lite preset
  moved Q4_K_M → Qwen 3.5 0.8B **Q6_K**, and custom-GGUF `TEXT`/`VISION`
  header probe.
- [x] UI: `radius.medium` 20 (mobile ADR-0095), single global floating toast
  (pinned errors), Peer Sync panel and 7-tab Settings drill-down.
- [x] Task due reminders (ADR-0010, mobile ADR-0099 parity): opt-in
  `Settings → Appearance` switch, 30-second timer subscribed only while
  enabled, T−30 (+15-minute grace) window, `(task_id, due_at)` session dedup,
  global info toast, and a test-gated `notify-send` on Linux — zero new
  dependencies, zero migrations.

## Cross-repo migration lockstep — `essencia-mobile` cdece8b (Commit A)

Shared-contract status against the sibling checkout, per `AGENTS.md` rule 11:

- `migrations/0001`–`0008` are **byte-identical** to
  `essencia-mobile/crates/essencia-core/migrations/0001`–`0008` (verified with
  `diff`), so schema, sync columns and trash columns stay in lockstep.
- **`0009_local_search_index.sql` is deliberately NOT adopted.** Mobile's 0009
  (ADR-0109 Phase 1) drops and rebuilds `captures_fts` as
  `(capture_id, title, summary, body, transcript, image_caption, tags, links)`,
  removing the `kind`, `links_text` and `source_id` columns that shared
  migration 0001 creates. Desktop search still binds them —
  `src/database/fts.rs::CAPTURE_SEARCH_SQL` filters on `captures_fts.source_id`
  and indexes `kind`/`links_text` — so copying 0009 verbatim would break every
  capture search with `no such column: source_id`. Desktop therefore stays on
  0001's trigger-maintained FTS shape and has **no 0009**; adopting mobile's
  expanded index needs a desktop-side FTS rewrite first (tracked below), not a
  migration copy.
- Frozen wire constants are pinned by test, not by trust:
  `src/integrations/peer_transport.rs` cross-checks `ALPN` and
  `MDNS_SERVICE_TYPE` against the sibling `essencia-transport` sources
  (`PAIR_ALPN` stays a direct `assert_eq!` since it is root-exported). The
  source-level guard exists because desktop consumes `essencia-transport` with
  `default-features = false`, leaving `store`/`iroh`/`lan-discovery` off per
  ADR-0008.

- [ ] Port mobile ADR-0109 Phase 1 (expanded `captures_fts` + local-only
      `capture_embeddings`) *after* reworking `src/database/fts.rs` to the
      mobile column set, then adopt 0009 as a shared migration.
- [ ] Mirror this lockstep note into `../essencia-mobile/docs/DESIGN_SYNC.md`
      and its `TASKS.md` (out of scope for this task: sibling repo untouched).

## Phase 7 — Accessibility & input polish — ✅ done (2026-12-16)
- [x] Keyboard-only navigation audit: `Tab`/`Shift+Tab` now fall back to
  `operation::focus_next`/`focus_previous` outside Quick Capture
  (`ui::focus_cycle_task` + `focus_cycle_fallback`, unit-tested); full key
  table + icon-only control audit in `docs/ACCESSIBILITY.md`.
- [x] Icon-only control labels: all glyph buttons already carry hover
  tooltips; the inspector image-preview lightbox trigger gained
  `button_with_tooltip("View full image")`. Screen-reader/AccessKit and the
  Iced 0.14 button-focus gap documented honestly (no TOKENS.toml changes).

## Phase 8 — Packaging — 🔄 in progress (Linux entry + AppImage/Flatpak manifests shipped 2026-12-16)
- [x] Linux desktop entry `packaging/linux/essencia.desktop` (freedesktop
  Desktop Entry: `Exec=essencia`, `Icon=essencia`, `StartupWMClass=essencia`,
  `Categories=Office;Utility;`) + monochrome dot-matrix app icon
  `assets/branding/essencia.svg`; both staged at their FHS paths by the
  release tarball (`share/applications/`, `share/icons/hicolor/scalable/apps/`).
- [x] AppImage builder `packaging/appimage/build-appimage.sh`: classic
  AppDir staging (`AppRun`, `usr/bin/essencia`, desktop entry, icon +
  `.DirIcon`, license files), `--stage-only` dry-run + required-entry
  verification, `appimagetool` packing when present; documented in
  `packaging/README.md`.
- [x] Flatpak manifest `packaging/flatpak/io.essencia.Essencia.yml`
  (freedesktop 24.08 + rust-stable SDK extension, bundled Wayland/
  wayland-protocols/libxkbcommon/alsa-lib, nasm for vendored aws-lc-sys
  asm, honest Wayland/XWayland/DRI/audio/network/SecretService finish-args)
  + AppStream metadata `io.essencia.Essencia.metainfo.xml`
  (GPL-3.0-or-later, OARS-1.1, no fake screenshots); `appstreamcli validate`
  clean.
- [ ] First real AppImage + Flatpak builds in CI, pinned/vendored sources
  once `essencia-mobile` is published (Flathub policy); Windows + macOS
  `.exe`/`.app` packaging targets (placeholders only so far — the Phase 9 CI
  matrix now compiles and tests on those OSes, but produces no artifacts).

## Phase 9 — Release hardening — 🔄 in progress (3-OS CI matrix + Linux release shipped 2026-12-16)
- [x] CI (`ci.yml`) upgraded for the ADR-0008 reality: desktop checked out as
  `open-essential` with the sibling `essencia-mobile` beside it
  (`vars.ESSENCIA_MOBILE_REPO`, default `<owner>/essencia-mobile`, optional
  `secrets.ESSENCIA_MOBILE_TOKEN` for a private sibling), now on a
  `fail-fast: false` **3-OS matrix: `ubuntu-latest`, `windows-latest`,
  `macos-14`**. `AWS_LC_SYS_USE_SYSTEM=0` on every OS; apt build deps
  (pkg-config, libasound2/libxkbcommon/libwayland/libdbus-dev, cmake, nasm)
  and the free-disk step stay Linux-only, windows-latest installs cmake +
  nasm via Chocolatey (aws-lc-sys needs NASM under MSVC), macos-14 needs no
  extra packages (clang/cmake preinstalled). `cargo fmt --check` has one
  canonical home (Linux: rustfmt output is CRLF-sensitive on Windows), while
  `cargo check --all-features` → `clippy -D warnings` →
  `cargo test --test boundaries` → `cargo test` run on all three OSes.
- [x] Cross-platform portability audit (Windows/macOS): every Unix/Wayland-only
  API is cfg-gated — `platform/ipc.rs` stubs non-Unix IPC,
  `platform/clipboard.rs` gates `wl-paste`, `platform/global_hotkeys.rs` gates
  `ashpd` behind a Linux-only `start_portal` plus a `#[allow(dead_code)]`
  non-Linux stub, and `keyring` 4.2 defaults already carry the Windows
  Credential Manager and macOS Keychain stores (no manifest change needed).
  Fixed: `integrations/lan_firewall.rs::apply_lan_firewall` now refuses
  honestly off Linux instead of spawning `pkexec` (OS-gated tests added).
  Fixed: Managed AI engine discovery is now platform-suffix aware — the pure
  `integrations/ai/catalog.rs::with_exe_suffix` helper (reused by the
  services layer) appends `std::env::consts::EXE_SUFFIX`, so `bin_dir` and
  `PATH` probes match `llama-server.exe` / `whisper-server.exe` /
  `whisper-cli.exe` on Windows (with an extension-less fallback) and custom
  paths typed without the extension resolve too. The llama.cpp installer
  likewise looks for `llama-server.exe` first and copies `.so`, versioned
  `.so.N.M`, `.dll` (any casing) and `.dylib` siblings via the pure
  `services/ai_supervisor.rs::is_shared_library_name` helper; both are
  unit-tested against Linux, macOS and Windows extract layouts (plus
  `#[cfg(windows)]` tests that run on the CI Windows runner).
  Recorded follow-ups (out of this fix's scope): release asset selection +
  extraction still assume the Linux `.tar.gz` + `tar` path
  (`select_llama_release_asset`), and the Whisper build step copies the bare
  `whisper-server` / `whisper-cli` names out of `build/bin` where cmake
  produces `.exe` outputs — so the 1-click engine install on Windows/macOS
  needs `.zip` support and a suffix-aware Whisper install step next.
- [x] Headless cross-platform compatibility suite (`tests/platform_compat.rs`,
  27 tests) for the `ubuntu-latest` / `windows-latest` / `macos-14` matrix:
  pure cross-OS contracts (engine suffix + shared-library filter, llama.cpp
  install for all three extract layouts, data-dir and legacy-migration
  resolution, IPC socket paths and trigger wire format, desktop-session
  detection, hotkey tier plan, screenshot backend plan/argv, clipboard and
  WAV/DSP helpers, LAN firewall CIDR + argv builders) that exercise the other
  two platforms on every runner, `#[cfg(target_os = ...)]` host smoke checks,
  and two static portability guardrails — every `std::os::unix` / `ashpd::`
  use in `src/` must sit behind a `#[cfg(unix)]` or Linux gate (the scanner is
  self-tested so it cannot go vacuous) and Linux-only crates must stay inside
  a `target.'cfg(target_os = "linux")'` dependency section. Nothing spawns a
  display, audio device, network or privileged helper, so it runs unchanged on
  all three CI runners; the Linux host test only ever feeds `apply_lan_firewall`
  a rejected CIDR so `pkexec` is never reached.
- [x] Tag-driven `release.yml`: builds the Linux x86_64 release binary,
  packages `essencia-<version>-linux-x86_64.tar.gz` (binary + desktop entry +
  icon + `LICENSE` + `THIRD_PARTY_NOTICES.md`), verifies the archive contents,
  emits `SHA256SUMS`, and publishes a GitHub release — full release for stable
  tags, prerelease for suffixed ones; `workflow_dispatch` uploads an artifact
  only.
- [x] Cross-platform contributor guide `CONTRIBUTING.md` (Linux/macOS/Windows
  setup incl. the sibling `essencia-mobile` path-dep checkout,
  `AWS_LC_SYS_USE_SYSTEM=0`, boundary + platform-compat PR verification
  checklist, manual desktop smoke-check lists, GPL licensing policy), linked
  from `README.md`.
- [ ] Release notes automation + 0.1 tag once `essencia-mobile` is published
  (until then CI/release need `ESSENCIA_MOBILE_REPO` pointed at a reachable sibling).
- [ ] License audit refresh (`THIRD_PARTY_NOTICES.md`) covering the
  Windows/macOS-native crates the matrix now pulls in.
