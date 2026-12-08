# ADR-0005: Quick Capture Media, Essential Key Gestures, and Local AI ↔ MCP Modularity

- **Status:** Accepted
- **Date:** 2026-12-08
- **Scope:** Milestone B — Essential Key Quick Capture rework, local screen/clipboard/microphone capture, local Gemma 4 E2B + Whisper `large-v3-turbo` processing, and modular SQLite-backed synchronization with Nothing Essential Space MCP.

## Context

Open Essential's original Quick Capture modal required manually filling three fields (`Title`, `Details`, `Task Due`), which creates friction compared to mobile Essential Space's instant Essential Key workflow:
- **Single press:** capture current screen + quick text note.
- **Press and hold:** capture current screen + voice memo (release to end and process).
- **Long voice (desktop extension):** toggle continuous hands-free recording for meetings and lectures.
- **Screen relevance filtering:** if the captured screen is a lockscreen, homescreen, Open Essential itself, or unrelated to the user's text/voice input, discard the screenshot and process only the user's thought.

Simultaneously, live discovery against Essential Space MCP v1.0 (`docs/MCP_SPEC.md`) established that `recordings` and `notes` are read-only while `todos` support read/write/delete (`create_todo`, `update_todo`, `complete_todo`, `delete_todo`). Therefore, desktop Quick Capture must remain modular so Local AI and Nothing MCP interoperate cleanly today and can adopt future MCP upload tools without rewriting UI or app state.

## Architectural Decisions

### 1. Unified `CaptureProcessor` Trait & Hybrid Routing
All capture intelligence sits behind a Layer 3/4 `CaptureProcessor` abstraction:
- **Local AI (default for desktop captures):**
  - **Speech-to-Text:** Local Whisper endpoint (`POST /v1/audio/transcriptions` on `whisper-server`) with optional `whisper-cli` subprocess fallback, defaulting to `whisper-large-v3-turbo`.
  - **Multimodal Vision + Text LLM:** Local OpenAI-compatible `POST /v1/chat/completions` (`llama-server` with `--mmproj` or Ollama), defaulting to **Gemma 4 E2B** (`q4`/`q8` quant + `fp16` `mmproj`), returning strict structured JSON:
    - `keep_image: bool`, `discard_reason: Option<String>`
    - `title`, `summary`, `tags`
    - `extracted_tasks: Vec<{ title, due_text }>` (parsed through `src/services/datetime.rs` into structured `due_at` timestamps)
  - **Offline Fallback:** If local endpoints are unreachable or unconfigured, captures save immediately (preserving raw screenshot/WAV) and fall back to our deterministic `chrono` natural-date/task parser (`ai_status = "fallback"`).
- **Nothing MCP Interop:**
  - When Nothing MCP is connected, newly AI-extracted tasks automatically push to Essential Space via `create_todo` (using existing `McpService`).
  - A drop-in `McpUploadProcessor` slot remains behind `CaptureProcessor` so if Nothing adds `create_recording` / `create_note` in a future MCP v1.1+, switching requires only a new adapter in `src/integrations/`.

### 2. SQLite as Single Source of Truth (`source_id` Partitioning)
- Every capture, task, collection, and event lives in SQLite tagged with `source_id` (`"local"` vs `"mcp:essential"`) and `sync_state` (`local_only`, `synced`, `pending_push`).
- Connecting Nothing MCP merges/caches `"mcp:essential"` rows into SQLite without wiping or hiding `"local"` captures, collections, or events.
- **Migration `0003_capture_media_and_ai.sql`** adds:
  - `captures.audio_path TEXT`
  - `captures.transcript TEXT`
  - `captures.ai_status TEXT NOT NULL DEFAULT 'idle'` (`idle | processing | completed | fallback | failed`)
  - `captures.ai_discarded_image INTEGER NOT NULL DEFAULT 0`
  - `CREATE INDEX IF NOT EXISTS idx_captures_created_at ON captures(source_id, created_at)`

### 3. Irrelevant-Screen Discard Lifecycle
When Gemma 4 E2B returns `keep_image: false` (lockscreen, homescreen, Open Essential window, or unrelated screen):
1. Delete the unused PNG file from `<app_data>/media/`.
2. Update the capture atomically via `update_capture_full_tx` clearing `image_asset` and setting `ai_discarded_image = true`.
3. Render a subtle note in the Detail Inspector (`"Screen discarded — unrelated to note"`).

### 4. Explicit Effect Families & Non-Blocking Runtime
- Extend `EffectFamily` (`Store`, `Mcp`, `Media`, `Ai`) with exhaustive matches so no effect can ever be silently dropped.
- Add `platform/mod.rs::default_media_dir()` (`<app_data>/media/`), `platform/screenshot.rs` (Wayland `grim` / `niri msg action screenshot-screen` / portal fallback; macOS `screencapture`), `platform/audio.rs` (`cpal` 16kHz mono PCM WAV writer + live RMS meter), and `platform/clipboard.rs` (`arboard` + Wayland `wl-paste` fallback).
- Extend `src/ui/keyboard.rs` with `KeyReleased` and `Window::Unfocused` handling for:
  - **Tap `Ctrl+N` (< 300ms):** silent screen capture + compact Essential Text bar.
  - **Press & Hold `Ctrl+N` (>= 300ms):** silent screen capture + live voice recording; release ends recording and triggers AI processing.
  - **Toggle `Ctrl+Shift+R`:** continuous hands-free voice recording for meetings/lectures.
- Extend `MotionState` with a lightweight active-pulse driver while recording or AI processing is active, maintaining 0% CPU when idle.

## Cargo Dependency Additions (Approval Required)

| Crate / Feature | Version / Scope | Justification |
|---|---|---|
| `cpal` | `0.15` (or latest MSRV 1.94 compatible) | Pure-Rust cross-platform microphone capture (ALSA/PipeWire/PulseAudio on Linux, CoreAudio on macOS, WASAPI on Windows). PCM WAV framing is written in ~40 LOC of std Rust (no extra WAV crate needed). |
| `arboard` | `3` (default features) | Cross-platform clipboard image & text read (`Ctrl+V` inside Quick Capture), paired with Wayland `wl-paste` fallback when needed. |
| `tokio` features | add `"fs"`, `"process"` | Non-blocking async media file I/O (saving/deleting PNG/WAV) and spawning local subprocesses (`grim`, `wl-paste`, `whisper-cli`) without blocking Iced's UI executor. |

**Explicitly avoided:** No embedded C++/CUDA `llama-cpp-2` or `whisper-rs` bindings (keeps compile times fast, binary small, and lets users swap any local OpenAI-compatible `llama-server` / Ollama / `whisper-server` backend).

## Consequences
- **Positive:** Strict 5-layer isolation preserved and enforced by `tests/boundaries.rs`; zero lock-in between local models and Nothing MCP; instant non-blocking capture UX with Essential Yellow AI processing feedback.
- **Trade-off:** Users who want local AI run `llama-server` / Ollama (Gemma 4 E2B) and `whisper-server` / `whisper-cli` (`large-v3-turbo`) locally, while users without local models still get instant offline captures + `chrono` task extraction.
