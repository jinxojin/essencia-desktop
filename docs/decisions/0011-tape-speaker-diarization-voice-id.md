# ADR-0011: Tape Speaker Diarization, Local Voice ID, and Settings > Tape

- **Status:** Accepted
- **Date:** 2026-12-30
- **Scope:** Shared schema `0010_tape_speakers.sql`, pure `essencia_core::diarization`, CRUD stores, `TapeKindPreference` (`Default tape type`), and live `Settings > Tape` (`Default tape type` + `Saved voices`) across Desktop and Mobile (Slice 1). Slice 2 adds `sherpa-onnx = "2.0.4"` (Apache-2.0, static prebuilt libs) on Desktop Layer 4 (`src/integrations/ai/diarization.rs`), verified ~32 MB optional ONNX model pack (`sherpa-onnx-pyannote-segmentation-3-0.onnx` + `wespeaker_en_voxceleb_resnet34_LM.onnx`), additive timed Whisper segments, automatic fail-open Tape diarization, and live `Speaker separation` controls in `Settings > Tape`. Slice 3 (Desktop, Mobile ADR-0112 parity) adds `Settings > Tape` → `Your voice` enrollment (voice-note medoid consensus + 10-second sample recorder, honest enrolled/skipped counts) and the inspector's wrapped speaker chip strip (tape-local rename, remember-this-voice profile save + cluster link, merge-with-another-speaker), with segments + transcript + FTS5 committed atomically per write.
- **Coordinates with:** ADR-0001 (layer boundaries), ADR-0002 (SQLite persistence), ADR-0008 (shared `essencia-core` and schema ownership), ADR-0009 (peer sync wire stability), Mobile ADR-0111 (Tape Mode), Mobile ADR-0112 (companion ADR).

## Context

Tape recordings often contain multiple speakers, and users benefit from attributing transcript turns to consistent labels (`You`, `Speaker 2`, or named saved voices) and overriding the automatic `TapeKind` classifier when recording a known session format. We need a shared, local-first storage schema and pure alignment math that compile cleanly on both Desktop (`sqlx`, `essencia-core` with `default-features = false`) and Mobile (`rusqlite`, UniFFI) with zero new dependencies in Slice 1 and zero sync wire-format changes.

## Decisions

### 1. Runtime & Models (for Slice 2)

Native speaker diarization and voiceprint extraction (Slice 2) will use:

- **Runtime:** Official `sherpa-onnx` (`2.0.4`, Apache-2.0) — zero `ggml` symbol overlap with `llama.cpp` / `whisper.cpp`.
- **Segmentation:** `sherpa-onnx-pyannote-segmentation-3-0.onnx` (`5,992,913` bytes, SHA-256 `220ad67ca923bef2fa91f2390c786097bf305bceb5e261d4af67b38e938e1079`, MIT).
- **Speaker embeddings:** `wespeaker_en_voxceleb_resnet34_LM.onnx` (`26,530,589` bytes, SHA-256 `ce2c5db3fb2c438f1d58de35577c951bc27ea0d41ef74968de4a480a1a59e39b`, Apache-2.0, 256-dim float32, ~52 MB RAM, ~0.047 RTF on 1 CPU thread).
- **Optional download total:** ~32.5 MB. Slice 2 integrates `sherpa-onnx = "2.0.4"` on Desktop (and `sherpa-onnx-2.0.4.aar` on Android, keeping alignment/matching/formatting in `essencia_core::diarization`).

### 2. Explicit Rejection of `3D-Speaker CAM++`

`3D-Speaker CAM++` ONNX exports are explicitly rejected because their `ceil_mode` segment-pooling bug causes severe embedding drift across clip lengths modulo `2.0 s`. `WeSpeaker ResNet34-LM` and `ERes2Net` remain stable (`0.999–1.000`) across segment lengths.

### 3. Voiceprint Representation & Deletion Hygiene

- Voiceprints are stored as L2-normalized 256-dim little-endian `f32` vectors (`1024` bytes) in `speaker_profiles.embedding_blob` inside the local encrypted/app-owned SQLite database.
- Deleting (forgetting) a saved voice profile immediately zeroes `embedding_blob` (`X''`), clears `is_self = 0`, sets `deleted = 1`, and updates `updated_at`. Existing tape transcripts are untouched.

### 4. Materialization, Search & Sync Compatibility

- Structured speaker turns live in `tape_segments` (referencing `captures(capture_id)` with `ON DELETE CASCADE` and `speaker_profiles(id)` with `ON DELETE SET NULL`).
- Renaming or merging speakers updates `tape_segments` and re-materializes `captures.transcript` (`[MM:SS] Label: text`, switching to `[H:MM:SS]` past 1 hour) and rebuilds the capture's `0009` FTS5 row inside the same SQLite transaction.
- Consequently, `0009` FTS5 search, Prompt v3.3 summarization, and `essencia-sync/v1` peer sync carry speaker-attributed transcripts on day 1 with zero wire-format changes.
- Syncing `speaker_profiles` as a dedicated entity is deferred to a post-Slice-3 sync ADR.

### 5. Slice 1 Scope & Honesty Rule

- Slice 1 ships only real, wired controls in `Settings > Tape`:
  - **`Default tape type`** (`Auto`, `Meeting`, `Lecture`, `Interview`, `General`): non-`Auto` skips `TAPE_CLASSIFY_PROMPT` and routes straight into that kind's Map/Reduce prompts (Prompt v3.3 and Guards A–C unchanged).
  - **`Saved voices`**: live view over `speaker_profiles` with Rename and confirmation-gated Forget.
- Zero fake/unwired toggles or "Coming soon" controls are rendered. The `Identify speakers` switch, ~32 MB model downloader, and `Enroll your voice` recorder land in Slices 2 & 3 when their engines exist.

## Consequences

- **+** Zero new dependencies, zero `essencia-sync/v1` wire changes, full `essencia-core` `default-features = false` isolation preserved.
- **+** Byte-identical `0010_tape_speakers.sql` enforced by parity tests in both repos.
- **+** Materialized transcripts stay searchable immediately via `0009` FTS5 after speaker rename.
- **−** Voice profiles remain device-local until a future sync ADR defines dedicated profile replication.
