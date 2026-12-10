# ADR-0006: Managed Local AI Supervisor, Global Essential Key IPC, Tags/Smart Collections, and Local-First Backup

- **Status:** Accepted
- **Date:** 2026-12-09
- **Scope:** Milestone C — local-first pivot with Nothing Essential Space MCP made strictly optional, hardware-aware managed local AI (probe + curated presets + zero-friction engine install), single-instance Global Essential Key via a Unix-socket IPC trigger channel, per-capture tag persistence with auto-related captures and rule-driven smart collections, and a 1-click Markdown + JSON workspace backup exporter.

## Context

Milestone B shipped local AI as an *opt-in* path that assumed the user already ran `llama-server` / `whisper-server` with a compatible model on their own. That is realistic for ML enthusiasts but friction-free for nobody else: most desktop users have no `llama.cpp` binary, no model files, and no idea which quant fits their machine. Meanwhile the optional Nothing Essential Space MCP connection read like a co-equal pillar of the product, which undercut the local-first promise for users who never connect it.

Milestone C closes both gaps:

- **Local-first pivot:** every core feature (captures, tasks, collections, search, backup) works with zero network and zero external accounts. Nothing MCP remains available but strictly optional (`Settings → Integrations`); nothing depends on it.
- **Zero-friction local AI:** the app probes the machine's RAM and *live free VRAM*, recommends a curated preset, and installs the engines themselves from official upstream artifacts when they are missing — no manual `git clone`, no cmake by hand, no model hunting.
- **Global Essential Key:** desktop users want the mobile "press Essential Key anywhere" feel without stealing a global hotkey from the compositor, so triggers arrive over an IPC channel to the already-running instance instead of launching competing processes.
- **Tags as first-class data:** AI-extracted tags were display-only text; smart collections and "related captures" need normalized, queryable tag rows.
- **Own your data:** local-first is incomplete without a readable, lossless export the user can take anywhere.

## Architectural Decisions

### 1. Local-First Core, Strictly Optional Nothing MCP

- All workspace data lives in SQLite under `source_id = "local"`; captures, tasks, collections, events, tags, and backups never require MCP, a keyring entry, or the network.
- The Nothing Essential Space MCP v1.0 client (`src/integrations/mcp/`, ADR-0003) is an *optional* integration surfaced only in `Settings → Integrations` with the honest `LOCAL · MCP OFFLINE` status; connecting merges `"mcp:essential"` rows without touching local data (ADR-0005 §2 unchanged).
- The Open Essential project remains independently GPL-3.0 with **no affiliation with Nothing Technology Ltd.**; the MCP path follows only the public documented spec.

### 2. Hardware-Aware Managed Local AI Supervisor

The supervisor (`src/services/ai_supervisor.rs`, Layer 5) owns engine lifecycle in **Managed** mode (default) or **External** mode (user-hosted engines, endpoints only probed).

- **Hardware probe (Layer 4, `src/platform/hardware.rs`):** `/proc/meminfo` total/available RAM plus *live free VRAM* from `nvidia-smi --query-gpu` CSV and AMD sysfs `gpu_vram` totals, each tool capped at a 2-second timeout and silently ignored when missing. `recommend_hardware` maps the probe to one of four tiers (`UltraLowRam`, `Constrained`, `TightVram`, `HighSpec`) and produces a `HardwareRecommendation` with a suggested preset id, an effective `llama-server -ngl` value (0 CPU/RAM, 20 partial offload, 99 full offload), a sequential-execution flag for constrained machines, and a human-readable reason.
- **Three-tier curated presets + Custom (Layer 4, `src/integrations/ai/catalog.rs`):**
  - `Lite` — Qwen 3.5 0.8B Q4_K_M + fp16 vision projector + Whisper base (~761 MB total), runs on 4 GB machines.
  - `Balanced` — Gemma 4 E2B Q4_K_M + fp16 vision projector + Whisper `large-v3-turbo` (~4.45 GB).
  - `Quality` — Gemma 4 E2B Q8_0 + fp16 vision projector + Whisper turbo Q8 (~6.59 GB), 8 GB+ free VRAM.
  - `Custom` — nothing curated: the user supplies model paths or URLs and optional custom binary paths.
  Compute target is `Auto` (probe-driven), `CpuRam` (`-ngl 0`), or `GpuVram` (`-ngl 99`). Preset ids (`lite`/`balanced`/`quality`/`custom`) round-trip through the `settings` table alongside mode, compute target, `keep_warm`, and custom binary overrides.
- **Zero-friction engine install (Layer 5 supervisor + Layer 4 downloader):** the `Download` action in Settings installs missing engines with cancelable streamed progress:
  - **llama.cpp:** the official prebuilt **`ggml-org/llama.cpp` GitHub release** latest-release API (`api.github.com/repos/ggml-org/llama.cpp/releases/latest`, required `User-Agent`) is queried and `select_llama_release_asset` picks the `*.tar.gz` archive — preferring `bin-ubuntu-vulkan-*` on machines with a discrete GPU and falling back to the non-Vulkan `bin-ubuntu-*` build for CPU-only hosts — extracts it, and installs `llama-server` into the app data bin dir.
  - **whisper.cpp:** because `ggml-org/whisper.cpp` publishes no prebuilt Linux release binaries, a **cmake fallback build** runs (`clone` → `configure` with `-DBUILD_SHARED_LIBS=OFF` → `build --target whisper-server whisper-cli -j` against `github.com/ggml-org/whisper.cpp.git`) with per-step progress labels and missing-toolchain errors (`git`/`cmake`).
- **Managed lifecycle:** engines launch bound to `127.0.0.1` on fixed ports **18080** (llama) and **18178** (whisper), parsed back out of any configured base URL; health is polled until ready (25 s budget). Idle engines **auto-unload after 120 s** of no captures unless `keep_warm` is on, keeping VRAM/RAM free between uses. Engine launch failures are **fail-fast**: the supervisor captures up to 2 000 bytes of engine stderr and reports exit status + stderr tail verbatim in a copyable error banner, so loader/flag/OOM failures are diagnosable without shell access.

### 3. Global Essential Key: Single-Instance Unix-Socket IPC

- **One instance, socket triggers (Layer 4 `src/platform/ipc.rs`, Layer 1 `src/app/ipc_runtime.rs`):** the app binds an ack-safe Unix socket at `$XDG_RUNTIME_DIR/open-essential.sock` (falling back to the OS data dir when `XDG_RUNTIME_DIR` is unset/empty). Launching `open-essential` again *without* `--new-instance` sends a `focus` trigger to the running instance and exits instead of booting a second window.
- **CLI triggers:** `open-essential --trigger capture|voice|search|focus` sends a single line over the socket with a 1 s ACK timeout and exits 0 on ACK (non-zero when no instance is listening, in which case it boots with the trigger):
  - `capture` → Essential Key tap (screen grab + compact note bar, same as `Ctrl+N` tap),
  - `voice` → toggle long voice recording (same as `Ctrl+Shift+R`),
  - `search` → Spotlight overlay (`Ctrl+K`; ignored if already open),
  - `focus` → raise/focus the existing window without changing app state.
- Compositors supply the global hotkey themselves — e.g. Niri `Super+E { spawn "open-essential" "--trigger" "capture"; }` — so Open Essential never grabs global shortcuts. The `Settings → Hotkeys` tab shows the trigger CLI lines and a copyable Niri bind snippet.

### 4. Tag Persistence, Smart Collections, Auto-Related Captures

- **Migration `0004_capture_tags.sql` (Layer 3):** `capture_tags (capture_id, tag)` with a composite primary key so duplicate tags are impossible at the storage level, an `ON DELETE CASCADE` FK (removing a capture removes its tag rows), and `idx_capture_tags_tag` backing tag lookups. Tags are normalized (`normalize_tags`: trim, dedupe, cap per capture) on every write path.
- **Inspector tag chips (Layer 2):** the Detail Inspector renders a compact monochrome `#tag` chip row; clicking a chip closes Search and opens the Spotlight overlay prefilled with that tag (`SearchByTag`).
- **Auto-related captures:** after an AI pass assigns tags, a deterministic ranker links up to **3** captures (`MAX_AUTO_RELATED_CAPTURES`) that share the most tags with the processed capture (ties by ascending capture id) into `capture.related_ids`, persisted as `capture_relations`; untagged captures auto-link nothing.
- **Smart-collection rule interpreter (Layer 1):** rule membership is evaluated live against current library contents instead of a frozen row set. A `tag:<name>` or `#<name>` rule matches captures carrying that tag (case-insensitive); `voice`/`audio` matches voice captures and any capture with an audio path; `image` matches captures with an embedded image asset; `web` matches web captures plus curated captures related to one. Unknown rule labels honestly fall back to stored manual membership.

### 5. Local-First Markdown + JSON Backup Exporter

- **Layer 5 `src/services/export.rs`**, one click in `Settings → Storage`: `export_workspace_backup` writes a timestamped folder `<data dir>/exports/open-essential-backup-YYYYmmdd-HHMMSS/` containing:
  - `backup.json` — lossless full workspace dump (captures, tasks, collections, events, tags),
  - `TASKS.md` / `COLLECTIONS.md` — human-readable rollups,
  - `captures/<slug>.md` — one Markdown file per capture (YAML frontmatter with id/kind/title/created_at/tags, then summary, body, transcript, extracted links, and linked tasks) under path-safe slugs (`sanitize_filename`: lowercase ASCII alphanumeric plus `-`/`_`, capped at 64 chars, deterministic fallback slug, collision-suffix uniqued).
- The UI shows live progress, then either the backup folder path with a copy button or a copyable error banner; the export is pure filesystem I/O — no network, no cloud, no new crate.

## Cargo Dependency Additions

**None.** The Milestone C modules reuse the existing stack: `reqwest` for the GitHub release API and streamed downloads, `tokio` (`fs`, `process`, `time`) for extraction/build subprocesses and the idle watcher, `serde_json` for `backup.json` and release-asset parsing, and std `os::unix` sockets for IPC. `Cargo.toml` is unchanged.

## Consequences
- **Positive:** local AI works out of the box on unknown hardware (probe → preset → install → supervise → unload); the Essential Key model matches mobile without global-hotkey hijacking; tags become queryable data powering both smart collections and auto-related captures; backup makes local-first genuinely exit-able. Strict 5-layer isolation preserved and extended by `tests/boundaries.rs` (catalog/downloader may not import platform; hardware stays upper-layer-free).
- **Trade-off:** Managed mode needs ~600 MB–5.5 GB of local disk for model artifacts and one-time GitHub downloads (plus `git`/`cmake` only when the whisper release asset is unavailable and the cmake fallback build runs); the single-instance socket is Unix-only, matching the current Linux-first scope. Users on locked-down machines keep External mode or Custom presets with their own binaries.
