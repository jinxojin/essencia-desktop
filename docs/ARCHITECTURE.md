# ARCHITECTURE.md — five strict layers

Essencia enforces a one-directional dependency graph so that the UI
can never touch persistence or external integrations directly. The rules
bind every phase, including the Milestone A–C modules listed below.

```
ui ──▶ app ──▶ services ──▶ database
                └────────▶ integrations
platform (cross-cutting, imported by services only)
```

## Layers

1. **`src/app` — application core (Layer 1).** Pure Rust: state, messages,
   state transitions. Imports only std + `tracing`. Never `iced`, never
   `database`, never `integrations`. This keeps product logic unit-testable
   without a renderer. Additions:
   - `src/app/ipc_runtime.rs` — maps Global Essential Key IPC triggers
     (`capture` → `EssentialKeyTapText`, `voice` → `ToggleLongVoice`,
     `search` → `ToggleSearch`, `focus` → state no-op) onto `AppMessage`s
     and exposes the `TriggerCommand` re-export plus socket path/send
     helpers from the platform layer. It is also the **Layer-1 global
     hotkey runtime bridge** (ADR-0007 slice 3): process-global slots hold
     the live `GlobalHotkeyHandle` + trigger receiver, and the shell-facing
     helpers `start_global_hotkey_runtime` (idempotent three-tier boot),
     `next_hotkey_trigger` (subscription pump), `rebind_global_hotkeys`
     (in-place native re-register / Niri apply), `open_global_shortcut_portal`,
     and `global_compositor_snippet` (live Tier-3 snippet) reach Layer 4 only
     through `crate::services` re-exports — app never names `crate::platform`.
   - Smart-collection rule interpreter (`tag:<name>` / `#<name>` / `voice`
     / `audio` / `image` / `web`, evaluated live against current library
     contents) and the deterministic auto-related-captures ranker
     (shared-tag count, capped at 3 per AI pass) in `src/app/mod.rs`.
   - Peer-sync + toast state — `PeerSyncState` (pairing code/QR, paired
     devices, listener/sync flags, vault conflict, `SyncPrefs` mirrors, LAN
     firewall probe) and `ToastState` (one slot, `ToastTone`, id-gated
     expiry). Both are plain data: `Debug` redacts pairing codes and paste
     drafts, and no sync-field drives either.
2. **`src/ui` — Iced shell (Layer 2).** `iced` + `app` only. Theme tokens
   mirror `design/TOKENS.toml`. **Never imports `database` or
   `integrations`** — UI != DB is the core boundary rule. Additions:
   - **Mobile drill-down Settings** — seven sub-menu tabs
     (`SettingsTab::ALL`: Appearance, LocalModels, Hotkeys, Tape, Storage,
     PeerSync, About) rendered one panel at a time with a back header,
     mirroring the mobile settings drill-down.
   - **Copyable error banners** — `copyable_error_banner` +
     `compact_copy_button` in `src/ui/components/feedback.rs` surface
     persistence, managed-AI, engine-launch, whisper-build, and backup
     failures verbatim with a copy-to-clipboard action
     (`AppMessage::CopyToClipboard`).
   - **Global hotkey shell wiring** (ADR-0007 slice 3) —
     `src/ui/mod.rs` boots the Layer-4 runtime once per process when a
     `WorkspaceLoaded` settles (`should_start_global_hotkey_runtime` →
     `Task::perform(start_global_hotkey_runtime(...))`, status reported back
     via `GlobalHotkeyStatusUpdated`), pumps runtime presses through a
     zero-capture `hotkey_trigger_stream` subscription into the same
     `UiMessage::IpcTrigger` routing as socket triggers, executes the
     Hotkey-family effects (`OpenGlobalShortcutPortal` dialog task,
     `ApplyNiriGlobalHotkeys` → pure `niri_apply_followup` feedback), and
     re-registers the native binding table when a saved rebind changes it
     (`should_reapply_global_hotkeys`, Tier 1 only — portal bindings stay
     user-owned, the Niri write stays opt-in).
     `src/ui/keyboard.rs` forwards `modifiers.logo()` into candidate
     `super_key`, so Settings can capture `Super + Alt/Shift + letter`
     global rebinds; `route_hotkey_candidate` sends candidates to
     `CommitGlobalHotkeyRebind` while a global capture is open, and `Esc`
     cancels the capture before touching any overlay tier.
   - **Inspector tag chips** — the Detail Inspector renders a compact
     `#tag` chip row; clicking a chip opens Spotlight Search prefilled
     with that tag (`AppMessage::SearchByTag`).
3. **`src/database` — persistence (Layer 3).** Local-first SQLite + FTS5
   (`sqlx 0.9` + embedded migrations `0001`–`0010`, WAL mode, source-scoped
   workspace metadata). No UI, app, services, or integrations imports.
   Migration additions:
   - **`migrations/0004_capture_tags.sql`** — `capture_tags (capture_id,
     tag)` with a composite primary key (duplicate tags impossible at the
     storage level), an `ON DELETE CASCADE` FK, and `idx_capture_tags_tag`
     backing tag-driven lookups; `normalize_tags` trims/dedupes/limits tags
     on every write path, and `replace_capture_tags[_tx]` keeps tag rows in
     sync with AI-extracted and manual tags.
   - **`migrations/0005`–`0007`** — drop the seeded demo events and seeded
     smart collections, and add capture trash (`deleted_at`).
   - **`migrations/0008_sync_columns.sql`** — the shared `essencia-core`
     sync columns: per-row HLC/device stamps (user + AI groups), tombstones,
     `vault_meta` cursors, `paired_devices`, and the sealed `sync_events`
     log. Byte-identical to mobile's copy of the shared schema; `0001`–`0007`
     are never edited (additive only).
    - **`migrations/0009_local_search_index.sql`** — ADR-0109 Phase 1, adopted
     verbatim from the mobile core: `captures_fts` rebuilt with the full
     searchable capture surface (transcript, image_caption, aggregated
     tags/links, diacritic folding), the old six `captures_fts_after_*`
     triggers replaced by a single AFTER DELETE cleanup trigger, and the
     local-only `capture_embeddings` table (never synced, never in
     `backup.json`). Expanded FTS rows are maintained transactionally by
     `Database::refresh_capture_fts_tx` / `delete_capture_fts_tx` inside
     `src/database` on every capture/tag/link/AI/peer/trash/restore/delete
     write path. Byte-parity with the mobile source is asserted by
     `migration_0009_matches_mobile_sibling_byte_for_byte`.
    - **`migrations/0010_tape_speakers.sql`** — ADR-0011 / Mobile ADR-0112,
     desktop-owned schema copied byte-for-byte to mobile: local Voice ID
     `speaker_profiles` (256-dim LE `f32` voiceprint blobs, zeroed on delete)
     and per-tape `tape_segments` (FK to `captures(capture_id)` with
     `ON DELETE CASCADE` and `speaker_profiles(id)` with `ON DELETE SET NULL`).
     Pure alignment, cosine similarity, and transcript formatting live in
     `essencia_core::diarization` (`default-features = false`); byte-parity
     with mobile is asserted by
     `migration_0010_matches_mobile_sibling_byte_for_byte`.
4. **`src/integrations` — external world (Layer 4).** The `keyring 4.2` OS
   credential store for peer-sync identity, the offline synthetic `mock`
   provider, the managed-AI support modules, and the peer-sync transport.
   No UI, app, services, or database imports. Additions:
   - `src/integrations/ai/catalog.rs` — curated `ModelPreset` catalog
     (`Lite` / `Balanced` / `Quality` / `Custom`), `ComputeTarget`
     (`Auto` / `CpuRam` / `GpuVram`), artifact install-status inspection,
     engine-binary discovery, and per-OS/arch upstream release-URL patterns
     for `ggml-org/llama.cpp` and `ggml-org/whisper.cpp` (Lite = Qwen 3.5
     0.8B **Q6_K**, ADR-0098).
   - `src/integrations/ai/downloader.rs` — cancelable streamed downloads
     with byte progress reporting and resumable `.part` files.
   - `src/integrations/ai/diarization.rs` — offline speaker diarization and
     voiceprint extraction over `sherpa-onnx` 2.0.4 (pyannote segmentation
     3.0 + WeSpeaker ResNet34-LM; constructed per run and dropped after
     extracting turns and cluster centroids).
   - `src/integrations/peer_sync.rs` — keyring-backed `SyncIdentity`
     (`device_id`, X25519 vault key, `iroh` secret key), `ESSA2:`/`ESSA1:`
     pairing-payload encode/decode via shared core, and the vault
     adopt/merge/erase helpers.
   - `src/integrations/peer_transport.rs` — the async `iroh` QUIC session
     driver on ALPN `essencia-sync/v1`: length-prefixed `essencia-transport`
     framing, `_essencia-sync._tcp.local.` mDNS discovery, remote node-id
     authentication, and the chunked BLAKE3 blob exchange.
   - `src/integrations/lan_firewall.rs` — non-privileged UFW/firewalld +
     LAN-subnet probe and the single direct-argv `pkexec` apply (no shell
     interpolation; the CIDR is re-validated before exec).
5. **`src/services` — business logic (Layer 5).** Coordinates `database`,
   `integrations`, and `platform`. Never imports `ui` or `app`. Additions:
   - `src/services/ai_supervisor.rs` — the managed local-AI supervisor:
     Managed/External runtime modes, `llama-server`/`whisper-server`
     argument builders (`127.0.0.1`, ports 18080/18178, hardware-resolved
     `-ngl`), health polling, 120 s idle auto-unload (unless `keep_warm`),
     fail-fast launch errors with a 2 000-byte stderr tail, zero-friction
     preset download, GitHub-release `llama-server` installer (Vulkan tarball
     preferred on GPU machines, CPU tarball otherwise), and the whisper.cpp
     cmake fallback build (clone → configure → build).
   - `src/services/export.rs` — local-first Markdown + JSON workspace backup
     exporter (`backup.json`, `TASKS.md`, `COLLECTIONS.md`, per-capture
     `captures/<slug>.md` with sanitized slugs).
   - `src/services/backup.rs` — ADR-0075 import-merge (upsert-by-id, never
     replace; accepts the desktop snapshot *and* mobile `essencia-core::backup`
     schemas) plus the ADR-0096 `media/<hash>` export sidecar and verified
     import ingest.
   - `src/services/peer_sync.rs` — the peer-sync engine: sealed `sync_events`
     pages, atomic dual-stamp inbound merges, per-peer cursors, paired-device
     tracking, tombstone pruning on the unpair quorum, the `SyncPrefs`
     singleton, the pair handshake (accept/decline, vault adopt, ADR-0090
     merge/erase), listeners, and QR SVG rendering.
   - `src/services/blobs.rs` — BLAKE3 content-addressed media store
     (`blobs/<64-hex>`): atomic temp+rename writes, strict hash validation
     before any path is touched (traversal-proof), idempotent puts, and
     verify-on-read.
   - `src/services/core.rs` — the single re-export door to `essencia-core`
     (`CORE_VERSION`, domain, crypto, sync, pairing, backup, `derive`), so
     only `services`/`integrations` (plus app's pure `derive` use) name the
     shared crate.

**Cross-cutting `src/platform`:** OS/Wayland/X11 detection and OS-bound
adapters (screenshot, audio, clipboard, hardware, IPC); imported by
services, never by `ui`/`app` logic paths that must stay portable. Milestone
C additions:
- `src/platform/hardware.rs` — RAM probe (`/proc/meminfo`) and live
  free-VRAM probe (`nvidia-smi` CSV, AMD sysfs) with a 2 s per-tool cap,
  plus the pure `recommend_hardware` tier mapping (`UltraLowRam` /
  `Constrained` / `TightVram` / `HighSpec`) that yields the suggested
  preset, effective `-ngl`, sequential-execution flag, and reason string.
- `src/platform/ipc.rs` — single-instance IPC (Unix socket under
  `$XDG_RUNTIME_DIR/essencia.sock` on Linux / temp dir on macOS with data-dir
  fallback; named pipe `\\.\pipe\essencia-<hash>` on Windows): ack-safe
  server accept loop, 1 s ACK-timeout client `send_trigger`, and the
  `TriggerCommand` wire tokens (`capture` / `voice` / `search` / `focus`).

## Enforcement

- `tests/boundaries.rs` (19 checks) asserts boundary types stay inert, pure
  app state drives theme selection, every module respects the graph
  (`platform/hardware.rs` / `platform/ipc.rs` never import upper layers,
  `services/ai_supervisor.rs` stays one-way, `integrations/ai/*` take
  model/bin directories as parameters), and the shared crates stay put:
  `essencia_core` is reachable only from `services`/`integrations` (plus
  app's pure `derive` use) and `essencia_transport` / `iroh` / `qrcode` only
  from `services`/`integrations`. It also enforces the desktop §0 design
  rules (no raw hex, no inline style closures, Doto >=28px, radius/token use)
  by scanning the view sources.
- AGENTS-style review rules forbid cross-layer imports; CI runs clippy on
  all targets so dead/inert stubs stay warning-free.
- Adding a dependency requires an ADR (see `docs/decisions/`). ADR-0008
  adopted `essencia-core`; ADR-0009 added `essencia-transport`, `iroh`,
  `mdns-sd`, and `qrcode`.
- ADR numbering: `docs/decisions/0001`–`0010` are desktop-owned
  (including `0010-desktop-task-due-reminders.md`). Numeric references to
  `ADR-0075`, `ADR-0090`, `ADR-0091`, `ADR-0095`, `ADR-0096`, and `ADR-0098`
  in code/docs point at **mobile** ADRs that this repo adopts by reference
  (backup import-merge + media sidecar, vault merge/erase, `ESSA2:` payload
  v2, canonical radius 20, Prompt v9 extraction lineage), exactly as
  ADR-0009 already coordinates with mobile ADR-0002/0003/0004/0006/0007.

## Backup (export + import-merge)

`services::export` writes `backup.json` + Markdown; `services::backup` layers
ADR-0096's `media/<hash>` sidecar on export (verified BLAKE3 blobs only) and
ADR-0075's merge import (desktop snapshot **or** mobile core schema,
upsert-by-id, identical rows skipped, never destructive; `media/` files are
verified against their hash before ingest). Every imported UUID row goes
through the normal save path, so it dual-writes its sealed `sync_events`.

## Peer Sync data flow

```
UI (Settings → Peer Sync / pair banner) → AppMessage → app::update
   → AppEffect::Store* → services::StoreRuntime (spawn_blocking where needed)
      → services::peer_sync / blobs ←→ integrations::peer_transport (iroh QUIC)
                                      ←→ integrations::lan_firewall (pkexec)
   → result AppMessage → AppState → UI
```

Inbound batches apply inside one SQLx transaction (rows + stamps + cursor +
event log), so a peer sync can never leave a half-applied page; media bytes
travel hash-only and are verified before the blob is stored. `app` stays pure:
it only sees `PeerSyncState`, counts, and honest status strings.

## Data flow (implemented)

UI emits `AppMessage` → `app::update` mutates state → services perform
DB/AI/backup/peer-sync work asynchronously (`Task`s) → result messages
update state → UI re-renders. The UI never learns *how* data was fetched. IPC
triggers arrive through the Layer 1 runtime as the same `AppMessage`s as
in-app hotkeys, and the managed AI supervisor sits behind the same
`AppEffect` dispatch (Store/PeerSync/Media/Ai/Hotkey/Backup/Notify) as every
other service — the effect enum is exhaustive, so a future effect cannot
fall through a silent catch-all. Transient feedback is the single global toast
(`AppState::toast` → `views::toast_overlay`); errors stay pinned until
dismissed.
