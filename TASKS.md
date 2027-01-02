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

## Phase 2 — Design system — ✅ done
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
- [x] `SpaceService` facade + pluggable `SyncAdapter` trait (`LocalSyncAdapter`)
  in `src/services/mod.rs` delegating to honest offline mock data in
  `src/integrations/mock.rs` (`LOCAL · OFFLINE`).
- [x] Desktop Essential Space UI shell in `src/ui/views/` (`sidebar.rs`,
  `for_you.rs`, `library.rs`, `inspector.rs`, `collections.rs`, `settings.rs`,
  `modals.rs`, `media.rs`, `mod.rs`): fixed 260px sidebar with top geometric
  Search icon, 3 calm bordered nav items (`For you`, `Library`, `Collections`),
  and a bottom utility footer (`Settings` + local persistence indicator),
  `For you` overview, `Library` with `From clipboard` + clickable filter chips
  + 2-column masonry grid (two independent-height columns via the pure
  `masonry_columns` partition), 340px right Detail Inspector (uppercase Doto
  summary, tasks, links, related captures, collections, delete), `Collections`,
  and `Settings` (appearance + honest local sync status).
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
- [x] serde/serde_json adoption — completed in Phase 5.

## Phase 5 — Persistence (SQLite + FTS5) — ✅ done (2026-12-07)
- [x] Adopted `sqlx 0.9.1` + `tokio 1.54.1` + `serde`/`serde_json` + `iced/tokio` (`rust-version = 1.94`, ADR-0002).
- [x] Source-scoped SQLite schema & triggers (`migrations/0001_initial.sql`), FTS5 BM25 search (`src/database`), std platform data path (`src/platform`), and `SpaceStore` + `WorkspaceSnapshot` (`src/services/store.rs`).
- [x] Opaque `StoreRuntime` & `AppEffect` persistence pipeline (`src/app/store_runtime.rs`, `src/app/mod.rs`), `--db <path>` / `--memory` CLI flags with session-only `--dark`/`--no-motion` overrides (`src/ui/mod.rs`), Settings DB location + Clear workspace, and non-destructive persistence error banners.

## Phase 6 — Essential Space MCP client & OAuth 2.1 — ❌ removed (2026-12-24)
The optional Essential Space cloud MCP integration was retired before the
public release: Essencia is strictly local-first with device-to-device Peer
Sync as the only cross-device path. Removed: `src/integrations/mcp/`,
`src/services/mcp.rs`, `src/app/mcp_runtime.rs`, `src/app/handlers/mcp.rs`,
`src/ui/views/settings/integrations.rs`, `docs/MCP_SPEC.md`, the
`McpMessage`/`McpEffect` families, the Settings → Integrations tab, and the
`url` dependency. `SyncInfo`/`SyncAdapter`/`LocalSyncAdapter` remain as honest
offline stubs (`LOCAL · OFFLINE`). Historical detail lives in the git history
and in ADR-0003 (immutable; left as written).

## Phase 6b — Peer sync, backup parity, prompt v9 — ✅ done (2026-12-12 → 2026-12-16)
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
- [x] AI parity: Prompt v9 + `strip_narrator_prefix` (ADR-0098), Lite preset
  moved Q4_K_M → Qwen 3.5 0.8B **Q6_K**, and custom-GGUF `TEXT`/`VISION`
  header probe.
- [x] UI: `radius.medium` 20 (mobile ADR-0095), single global floating toast
  (pinned errors), Peer Sync panel and 6-tab Settings drill-down.
- [x] Task due reminders (ADR-0010, mobile ADR-0099 parity): opt-in
  `Settings → Appearance` switch, 30-second timer subscribed only while
  enabled, T−30 (+15-minute grace) window, `(task_id, due_at)` session dedup,
  global info toast, and a test-gated `notify-send` on Linux — zero new
  dependencies, zero migrations.

## Phase 6c — Vault-key recovery & rotation parity (mobile ADR-0110) — ✅ done (2026-12-28)

- [x] `argon2` 0.6.0 (MIT OR Apache-2.0) recorded in `THIRD_PARTY_NOTICES.md`;
  the `Cargo.lock` delta is limited to `argon2` and its transitive
  `blake2` / `password-hash` / `phc` (pulled in by `essencia-core`, no direct
  crate added to `Cargo.toml`).
- [x] Shared ESSAKEY1 golden-vector parity test
  (`tests/vault_recovery_vectors.rs`) runs the mobile-committed vectors
  through `essencia_core::vault_envelope` (ADR-0110 §5 invariant 6 /
  DESKTOP_HANDOFF D12), with a sibling-gated drift guard that skips cleanly
  when the mobile checkout is absent.
- [x] Settings → Peer Sync gains a **Vault-key recovery** group: Export
  (native save dialog → passphrase sheet with live entropy meter; ≥12 chars /
  ≥60 bits floor enforced with the shared estimator), Restore (native open
  dialog → direct adopt on a pristine workspace, or the ADR-0090-style Merge &
  re-seal / two-step Erase & adopt choice when local data exists), and Rotate
  (two-step confirm with the honest caveat: fresh 32-byte key, atomic
  `sync_events` re-seal, keyring persistence, `paired_devices` cleared for
  re-pairing).
- [x] Key hygiene: no vault-key material (plaintext or ESSAKEY1) ever enters
  `backup.json` or any log/copy path; passphrases are redacted in `Debug`,
  cleared after one use, and zeroized inside the shared core.

## Cross-repo migration lockstep — `essencia-mobile` cdece8b (Commit A)

Shared-contract status against the sibling checkout, per `AGENTS.md` rule 11:

- `migrations/0001`–`0009` are **byte-identical** to
  `essencia-mobile/crates/essencia-core/migrations/0001`–`0009` (verified with
  `diff`), so schema, sync columns, trash columns and the expanded search
  index stay in lockstep.
- `0009_local_search_index.sql` (ADR-0109 Phase 1) was adopted 2026-12-28 in
  `a8e829e`: `captures_fts` rebuilt as
  `(capture_id, title, summary, body, transcript, image_caption, tags, links)`
  with `JOIN captures` visibility filtering in
  `src/database/fts.rs::CAPTURE_SEARCH_SQL`, plus the local-only
  `capture_embeddings` table. Every `src/database/queries.rs` write path
  (`insert_capture_tx`, `update_capture[_full_tx]`, tag/link replacement,
  trash/restore, purge, AI-field updates, `upsert_peer_capture_tx`) maintains
  the index transactionally via `refresh_capture_fts_tx` /
  `delete_capture_fts_tx`, and `PeerSyncService::apply_peer_batch` indexes
  synced payloads on arrival (verified end-to-end in
  `src/services/peer_sync_tests.rs`).
- Frozen wire constants are pinned by test, not by trust:
  `src/integrations/peer_transport.rs` cross-checks `ALPN` and
  `MDNS_SERVICE_TYPE` against the sibling `essencia-transport` sources
  (`PAIR_ALPN` stays a direct `assert_eq!` since it is root-exported). The
  source-level guard exists because desktop consumes `essencia-transport` with
  `default-features = false`, leaving `store`/`iroh`/`lan-discovery` off per
  ADR-0008.

- [x] Port mobile ADR-0109 Phase 1 (expanded `captures_fts` + local-only
      `capture_embeddings`): `src/database/fts.rs` reworked to the mobile
      column set and 0009 adopted as a shared migration (`a8e829e`).
- [x] Mirror this lockstep note into `../essencia-mobile/docs/DESIGN_SYNC.md`
      and its `TASKS.md` (the sibling records the 2026-12-28 adoption).

## Phase 7 — Accessibility & input polish — ✅ done (2026-12-16)
- [x] Keyboard-only navigation audit: `Tab`/`Shift+Tab` now fall back to
  `operation::focus_next`/`focus_previous` outside Quick Capture
  (`ui::focus_cycle_task` + `focus_cycle_fallback`, unit-tested); full key
  table + icon-only control audit in `docs/ACCESSIBILITY.md`.
- [x] Icon-only control labels: all glyph buttons already carry hover
  tooltips; the inspector image-preview lightbox trigger gained
  `button_with_tooltip("View full image")`. Screen-reader/AccessKit and the
  Iced 0.14 button-focus gap documented honestly (no TOKENS.toml changes).

## Phase 8 — Packaging — ✅ done (3-OS matrix shipped; Flatpak/AppImage manifests ready)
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
- [x] macOS `.app` bundle script (`packaging/macos/build-macos-bundle.sh` +
  `Info.plist.template`) and Windows zip packager
  (`packaging/windows/package-windows.ps1` + `README-WINDOWS.txt`) shipped in
  the 3-OS `release.yml` matrix.
- [x] AppImage build wired into `release.yml` (pinned `appimagetool` 1.9.1 +
  SHA-256 verification, `APPIMAGE_EXTRACT_AND_RUN=1` for FUSE-less runners) and
  a `--stage-only` smoke check into `ci.yml`; AUR release checklist added at
  `packaging/aur/README.md`.
- [ ] First real Flatpak build in CI with pinned/vendored sources once
  `essencia-mobile` is published (Flathub policy).

## Phase 9 — Release hardening — 🔄 in progress (3-OS CI matrix + Linux release shipped 2026-12-16)
- [x] CI (`ci.yml`) upgraded for the ADR-0008 reality: desktop checked out as
  `essencia-desktop` with the sibling `essencia-mobile` beside it
  (`vars.ESSENCIA_MOBILE_REPO`, default `<owner>/essencia`, optional
  `secrets.ESSENCIA_MOBILE_TOKEN` for a private sibling), now on a
  `fail-fast: false` **3-OS matrix: `ubuntu-latest`, `windows-latest`,
  `macos-15`**. `AWS_LC_SYS_USE_SYSTEM=0` on every OS; apt build deps
  (pkg-config, libasound2/libxkbcommon/libwayland/libdbus-dev, cmake, nasm)
  and the free-disk step stay Linux-only, windows-latest installs cmake +
  nasm via Chocolatey (aws-lc-sys needs NASM under MSVC), macos-15 needs no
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
  Recorded follow-ups (now resolved): release asset selection + extraction
  are cross-OS via the pure `select_llama_release_asset_for_target` /
  `extract_archive_command` helpers (Linux `.tar.gz`, macOS `.tar.gz`/`.zip`,
  Windows `.zip` + PowerShell `Expand-Archive` fallback, `cudart-*`
  excluded), and the Whisper build step copies through the suffix-aware
  `install_whisper_from_build_for_suffix` recursive search, so the 1-click
  engine install works on Windows/macOS too.
- [x] Headless cross-platform compatibility suite (`tests/platform_compat.rs`)
  for the `ubuntu-latest` / `windows-latest` / `macos-15` matrix:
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
- [x] Tag-driven `release.yml`: 3-OS release matrix (`ubuntu-latest`,
  `macos-15`, `windows-latest`) packaging Linux `.tar.gz`, macOS `.app`
  archive, and Windows `.zip`, emitting `SHA256SUMS`, and publishing a
  GitHub release — full release for stable tags, prerelease for suffixed
  ones; `workflow_dispatch` uploads artifacts only.
- [x] Cross-platform contributor guide `CONTRIBUTING.md` (Linux/macOS/Windows
  setup incl. the sibling `essencia-mobile` path-dep checkout,
  `AWS_LC_SYS_USE_SYSTEM=0`, boundary + platform-compat PR verification
  checklist, manual desktop smoke-check lists, GPL licensing policy), linked
  from `README.md`.
- [ ] Release notes automation + 0.1 tag once `essencia-mobile` is published
  (until then CI/release need `ESSENCIA_MOBILE_REPO` pointed at a reachable sibling).
- [x] License audit refresh (`THIRD_PARTY_NOTICES.md`) covering the
  Windows/macOS-native crates the matrix now pulls in.

## Meeting Mode Phase 1 — Slice C desktop mirror (mobile ADR-0111) — ✅ done (2026-12-28)

- [x] Streaming pause/resume WAV recorder: `src/platform/audio.rs`
  `StreamingWavFile` (periodic header size patch, `Send+Sync` handle)
  + `StreamingAudioRecorder` (appends PCM per cpal callback; bounded
  peak RAM).
- [x] Chunked Whisper: `src/integrations/ai/whisper.rs::transcribe_wav_chunked`
  (single pass ≤45 s, 60 s windows / 2 s overlap).
- [x] `src/integrations/ai/llm.rs::complete_structured_json` +
  Map-Reduce mirror in `src/services/ai_meeting.rs` (chunk split,
  overlap stitch, summary/highlights assembly, task dedupe).
- [x] `src/ui/views/meeting_recorder.rs::meeting_overlay` recorder card
  + Library `Meeting` entry; `M`/`Ctrl+M` markers; guarded `Esc` (takes
  older than 5 s ignore `CloseOverlay`).
- [x] Clickable `[MM:SS]`/`[H:MM:SS]` seek chips in the inspector
  (`AudioSeekToMs`); `AudioPlayerHandle::open_at`/`seek_ms` seek math.
- [x] `AiRuntime` live stage progress `(stage, done, total)` + honest
  200 ms reduced-motion live poll (`src/ui/windows.rs`).
- [x] Parity recorded in `essencia-mobile/docs/DESIGN_SYNC.md` (Slice D
  docs sync, 2026-12-28; no shared wire-format/token/migration change).
  Phase 2 deferrals per mobile ADR-0111: Flip-to-Record, mid-meeting
  photos, speaker diarization, live captions.
- [ ] On-device phone↔desktop smoke test — pending device attachment.

## Meeting Mode fast-entry polish — Slice 7b desktop (2026-12-28) — ✅ done

- [x] Clickable `Add marker` Secondary button beside the muted `M` /
  `Ctrl+M` hint in `src/ui/views/meeting_recorder.rs` (inert while no take
  is live; dispatches `AddMeetingMarker`).
- [x] Signal Red pill restricted strictly to `TapePhase::Recording`;
  idle READY / PAUSED render the new `styles::muted_pill_style`
  (`surface_elevated` fill + `text_secondary` ink).
- [x] Two-step inline Discard confirm for takes > 5 s
  (`TapeState::confirm_discard` + `CancelMeetingDiscard`; armed confirm
  cleared by Save, Resume, Cancel, and every reset) + unit tests in
  `src/app/tests/meeting.rs`.
- [x] Mobile parity follow-up — recorded in
  `../essencia-mobile/docs/DESIGN_SYNC.md` (Meeting Mode row + Log,
  2026-12-28), `../essencia-mobile/TASKS.md`, and
  `../essencia-mobile/docs/DEVICE_VERIFICATION.md` (on-device rows
  pending).

## Tape Mode (Slices 2 & 4) — canonical tape tag, classifier, prompts, pure markers — ✅ done (2026-12-29)

- [x] Canonical `tape` tag with `meeting` read-compat: `TAPE_TAG = "tape"`
  is the invariant tag (`src/services/ai_meeting.rs`), written at index 0
  by `tape_tags` (alias `meeting_tags`) — the legacy spelling is dropped
  as a duplicate and the normalization cap tail-trims, never at the
  invariant; `is_tape_tag` is the single case-insensitive matcher for both
  spellings. Save stamps `[tape]` (`src/app/handlers/meeting.rs`), the
  deterministic fallback re-asserts it, and the Library `Tape` filter pill
  + `tape_capture_count` badge match both spellings
  (`src/app/queries.rs`, `src/ui/views/library.rs`).
- [x] Marker-agnostic `TapeKind` classifier: one cheap fail-open call
  (`TAPE_CLASSIFY_PROMPT` + single-`kind` JSON schema, temperature 0.0,
  24-token cap, no retry ladder; `src/integrations/ai/llm.rs`) over a
  marker-agnostic excerpt (`classifier_transcript_excerpt`: inline stamps
  stripped, ≤1800 chars whole, else ~1200 head + `\n...\n` + ~600 midpoint
  tail on word boundaries) picks the Map/Reduce prompt variant and summary
  heading; any backend/parse/grammar failure degrades to
  `TapeKind::General`.
- [x] 4-way Map/Reduce prompts on one `key_points` schema:
  `tape_map_prompt` / `tape_reduce_prompt` pick meeting/lecture/interview/
  general variants (the Meeting pair stays byte-identical to
  `MEETING_MAP_PROMPT` / `MEETING_REDUCE_PROMPT`); Map `decisions` and
  Reduce `key_decisions` both became `key_points`, with the legacy
  spellings still parsing through serde aliases; the summary heading
  follows the kind (Key decisions / Key concepts / Key answers / Key
  points).
- [x] Pure timestamp markers: the recorder overlay drops its free-text
  NOTES field for a read-only grouped `[MM:SS]` stamp strip (recessed
  `styles::marker_stamp_style` pills, "No markers yet" caption) — markers
  open bare `[MM:SS]` lines (`src/app/meeting.rs`) — and the inspector
  renders the take's markers as a clickable `Markers` seek-pill row
  (`body_marker_pills` → `AudioSeekToMs`) with raw marker lines stripped
  from the plain body display (`body_without_marker_lines`); saved data
  keeps the invariant marker block verbatim (ADR-0111 invariant 1).
- [x] Copy reads **Tape** on every user-facing surface (overlay title,
  Library pill/empty state, status lines) while internal `Meeting*` names
  stay, mirroring mobile ADR-0111 §9.5's upgrade-safe naming.
- [x] EssenciaTapeDeck blueprint (`task_desktop_tape_deck_ui`,
  2026-12-29): the overlay mirrors the mobile Tape recorder sheet —
  single-line "Tape" header with the live Signal Red / muted status dot +
  compact ×, the deck telemetry card (`src/ui/components/tape_deck.rs`:
  pack-aware twin reels rotating off the sample-counted clock, centered
  `[Play/Pause]` + `MM:SS` transport, 12-square RMS meter, 50ms-attack /
  750ms-decay Essential Yellow cue bridge via per-frame
  `svg::Handle::from_memory` — zero new crates, no `iced/canvas`), the
  always-visible MARKERS card (count + slot-0 `[+]` + read-only pills),
  and the retired middle row leaving Save (Execute) + guarded Discard
  (Ghost). `TapeState::cue_pulse_started` stamps the wall-clock pulse;
  `is_active_pulse` arms the frame stream for live tape sessions.
- [x] Slice 1 parity nit-picks (2026-12-29, mirrors the mobile
  `docs/DESIGN_SYNC.md` Tape Mode row update + the mobile `TASKS.md`
  nit-pick record): the default untitled tape title reads **Tape**
  (`TAPE_CAPTURE_TITLE` in `src/app/mod.rs`, saved via
  `src/app/handlers/meeting.rs`) matching mobile's saved title "Tape";
  the dead `assemble_meeting_highlights` helper and its dead test
  assertions are retired from `src/services/ai_meeting.rs` (same shape
  as mobile `crates/essencia-inference/src/meeting.rs`), with
  `dedupe_highlights` staying the only Highlights path; the
  `TapeKind::Interview` "Key answers" heading is untouched.
- [ ] Follow-up: record the desktop Tape mirror (slices 2/4 + the
  EssenciaTapeDeck blueprint) in `../essencia-mobile/docs/DESIGN_SYNC.md`
  (its Meeting Mode row open gap + deck entry still need a mobile-repo
  session; the slice-1 title/nit-pick half is recorded on both sides —
  these tasks were workspace-only, so the mobile repo was not touched).
- [ ] On-device phone↔desktop smoke test for tape tags, classifier, and
  marker seek — pending device attachment.

## Pass 1 polish — inspector Option A, seek-only markers, speaker sheet — ✅ done (2026-12-30)

(`task_desktop_pass1_polish_v1`, mirrors the mobile Pass 1 log in
`../essencia-mobile/docs/DESIGN_SYNC.md`.)

- [x] Tape-marker re-exports: `essencia_core::tape_markers` rides the
  Layer-5 `services::core` re-export, and Layer 1 bridges
  `update_marker_label_in_body` (`src/app/mod.rs`) so `src/ui` never
  imports `crate::services` (boundaries 19/19 green).
- [x] Tighter audio row: `AUDIO_TOGGLE_WIDTH` 96 → 82, transport buttons
  at `spacing::XS`; the player is pinned below the inspector action bar
  (Option A layout) instead of riding the scroll body.
- [x] Option A inspector: `InspectorTab` (Overview default / Ask),
  `SelectInspectorTab`, and a dedicated `tape_ask_tab` — scrollable
  turns history, `Thinking…` indicator, seek-only citation chips, honest
  error line, pinned question bar. The collapsible "Ask this tape"
  disclosure (`ToggleTapeAsk`, `tape_ask.expanded`) is retired; the tab
  resets on capture change.
- [x] Speaker sheet: "Name for this speaker" placeholder, "Save voice"
  button, `tokens.error` error ink.
- [x] Seek-only markers: `AudioSeekToMs` / `SelectCaptureAt` /
  `MediaAudioPlayAt` carry `auto_play` — marker/citation taps seek
  without ever starting or resuming playback (loaded players keep their
  play state; unloaded memos open paused at the stamp); labeled markers
  add a tappable label that arms an inline relabel editor
  (`StartEditMarker` → draft → `SaveMarkerLabel` via the core
  `update_marker_label_in_body`, ADR-0111 invariant 1).
- [x] Verified: fmt, clippy `-D warnings`, 1228 lib tests + boundaries
  19/19, release build; `llm.rs` untouched. Docs synced
  (`docs/COMPONENTS.md`, `docs/PRODUCT.md`, `README.md`);
  `docs/assets/screen-inspector.png` shows an image capture whose layout
  is unchanged, so no retake needed.

## v0.8.1 — Symbol identity cleanup (files renamed 2026-12-31; symbols cleaned up)

The Safe File & Asset Identity Rename handout renamed files/modules and icons
with zero behavioral change: `brain` → `engine` (icon SVGs + `UiIcon::Engine`),
`services::ai_meeting` → `ai_tape`, `app::meeting` / `app::handlers::meeting` /
`app::tests::meeting` → `tape`, `views::meeting_recorder` → `tape_recorder`,
`settings::local_ai` → `local_models` (tests follow as `local_models_tests`).

Symbol-level identity cleanup (zero behavior change) renamed:
- `MEETING_TAG` → `LEGACY_MEETING_TAG` (keeping `= "meeting"` read-compat)
- `MEETING_SINGLE_PASS_CHARS` → `TAPE_SINGLE_PASS_CHARS`,
  `MEETING_CHUNK_OVERLAP_CHARS` → `TAPE_CHUNK_OVERLAP_CHARS`,
  `MEETING_ESC_DISCARD_THRESHOLD_MS` → `TAPE_ESC_DISCARD_THRESHOLD_MS`,
  `MEETING_MARKER_PULSE_MS` → `TAPE_MARKER_PULSE_MS`
- `is_meeting_message` → `is_tape_message`,
  `assemble_meeting_summary` → `assemble_tape_summary`
- `MeetingState` → `TapeState`, `MeetingPhase` → `TapePhase`,
  `MeetingRecorderHandle` → `TapeRecorderHandle`
- `AppState.meeting` → `AppState.tape`,
  `AiRuntime.meeting_recorder` → `AiRuntime.tape_recorder`
- `SettingsTab::LocalAi` → `SettingsTab::LocalModels`,
  `LocalAiSection` → `LocalModelsSection`,
  `AiMessage::ToggleLocalAiSection` → `AiMessage::ToggleLocalModelsSection`,
  `local_ai_section()` → `local_models_section()`
- Test names:
  `unreachable_local_ai_falls_back_and_keeps_the_screenshot` →
  `unreachable_local_models_falls_back_and_keeps_the_screenshot`,
  `smoke_local_ai_quality_4b_preset_custom_spaces_and_reasoning_persistence` →
  `smoke_local_models_quality_4b_preset_custom_spaces_and_reasoning_persistence`

Intentionally left untouched:
- `src/integrations/ai/llm.rs` frozen prompts and its stale
  `crate::services::ai_meeting` doc reference (zero-diff file)
- `local_ai_stamp` local-peer stamp helper (`src/services/peer_sync.rs`) and
  `stale_ai_enrichment_never_clobbers_newer_local_ai` test (means local peer's
  AI stamp, not "Local AI")
- `meeting_ami_es2004a` / `meeting_ami_es2004c` (`TapeKind::Meeting` corpus IDs)
- `TapeKind::Meeting` and `EntityKind::SpaceEvent`
- CLI `--settings-tab local-ai` alias (`"local-ai" | "local-models" =>
  Some(SettingsTab::LocalModels)` in `src/ui/launch.rs`)

### v0.8.1 — Pre-existing observation: diarized non-speech speaker labels (2027-01-02)

- **Diarized non-speech speaker-label gate:** when Whisper returns a
  bracket-only marker (`[Music]` / `[Coughing]` / `[BLANK_AUDIO]`) on a
  tape with the speaker-diarization toggle on, speaker labeling runs
  before the bracket-only no-speech gate and emits
  `[MM:SS] Speaker N: [Music]` lines, so `is_bracket_only_non_speech`
  sees non-bracket text and misses. Gate the raw transcript before
  speaker labeling (or ignore timestamp + speaker prefixes in the gate)
  so non-speech tapes skip speaker labels and map-reduce. Mobile parity
  (`pipeline.rs` `is_non_speech_transcript` + TapeSpeakerDiarizer)
  shares the fix.
