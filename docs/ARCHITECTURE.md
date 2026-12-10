# ARCHITECTURE.md — five strict layers

Open Essential enforces a one-directional dependency graph so that the UI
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
   without a renderer. Milestone C additions:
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
2. **`src/ui` — Iced shell (Layer 2).** `iced` + `app` only. Theme tokens
   mirror `design/TOKENS.toml`. **Never imports `database` or
   `integrations`** — UI != DB/MCP is the core boundary rule. Milestone C
   additions:
   - **Mobile drill-down Settings** — six sub-menu tabs
     (`SettingsTab::ALL`: Appearance, LocalAi, Hotkeys, Storage,
     Integrations, About) rendered one panel at a time with a back header,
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
   (`sqlx 0.9` + embedded migrations, WAL mode, source-scoped MCP-ready
   metadata). No UI, app, services, or integrations imports. Milestone C
   addition:
   - **`migrations/0004_capture_tags.sql`** — `capture_tags (capture_id,
     tag)` with a composite primary key (duplicate tags impossible at the
     storage level), an `ON DELETE CASCADE` FK, and `idx_capture_tags_tag`
     backing tag-driven lookups; `normalize_tags` trims/dedupes/limits tags
     on every write path, and `replace_capture_tags[_tx]` keeps tag rows in
     sync with AI-extracted and manual tags.
4. **`src/integrations` — external world (Layer 4).** Essential Space MCP v1.0
   (`reqwest` JSON-RPC 2.0 + OAuth 2.1 PKCE + `keyring 4.2` OS credential store),
   the offline synthetic `mock` provider, and the managed-AI support modules.
   No UI, app, services, or database imports. Milestone C additions:
   - `src/integrations/ai/catalog.rs` — curated `ModelPreset` catalog
     (`Lite` / `Balanced` / `Quality` / `Custom`), `ComputeTarget`
     (`Auto` / `CpuRam` / `GpuVram`), artifact install-status inspection,
     engine-binary discovery, and per-OS/arch upstream release-URL patterns
     for `ggml-org/llama.cpp` and `ggml-org/whisper.cpp`.
   - `src/integrations/ai/downloader.rs` — cancelable streamed downloads
     with byte progress reporting and resumable `.part` files.
5. **`src/services` — business logic (Layer 5).** Coordinates `database`,
   `integrations`, and `platform`. Never imports `ui` or `app`. Milestone C
   additions:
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

**Cross-cutting `src/platform`:** OS/Wayland/X11 detection and OS-bound
adapters (screenshot, audio, clipboard, hardware, IPC); imported by
services, never by `ui`/`app` logic paths that must stay portable. Milestone
C additions:
- `src/platform/hardware.rs` — RAM probe (`/proc/meminfo`) and live
  free-VRAM probe (`nvidia-smi` CSV, AMD sysfs) with a 2 s per-tool cap,
  plus the pure `recommend_hardware` tier mapping (`UltraLowRam` /
  `Constrained` / `TightVram` / `HighSpec`) that yields the suggested
  preset, effective `-ngl`, sequential-execution flag, and reason string.
- `src/platform/ipc.rs` — single-instance Unix-socket IPC
  (`$XDG_RUNTIME_DIR/open-essential.sock`, data-dir fallback): ack-safe
  server accept loop, 1 s ACK-timeout client `send_trigger`, and the
  `TriggerCommand` wire tokens (`capture` / `voice` / `search` / `focus`).

## Enforcement

- `tests/boundaries.rs` asserts boundary types stay inert, pure app state
  drives theme selection, and every Milestone C module respects the graph:
  `platform/hardware.rs` and `platform/ipc.rs` never import upper layers,
  `services/ai_supervisor.rs` stays one-way, and `integrations/ai/catalog.rs`
  / `downloader.rs` take model/bin directories as parameters and never reach
  into `crate::platform`.
- AGENTS-style review rules forbid cross-layer imports; CI runs clippy on
  all targets so dead/inert stubs stay warning-free.
- Adding a dependency requires an ADR (see `docs/decisions/`). Milestone C
  added no crates (see ADR-0006).

## Data flow (implemented)

UI emits `AppMessage` → `app::update` mutates state → services perform
DB/MCP/AI/backup work asynchronously (`Task`s) → result messages update
state → UI re-renders. The UI never learns *how* data was fetched. IPC
triggers arrive through the Layer 1 runtime as the same `AppMessage`s as
in-app hotkeys, and the managed AI supervisor sits behind the same
`EffectFamily` dispatch (Store/Mcp/Media/Ai) as every other service.
