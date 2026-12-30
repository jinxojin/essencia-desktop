# ADR-0012: Tape-Aware Ask Vault & Ask This Tape (Desktop Mirror)

- **Status:** Accepted
- **Date:** 2026-12-30
- **Scope:** Desktop mirror of Mobile ADR-0113, Slice 1 plumbing only: the
  Step 0 doc nit, the unconditional `essencia_core::tape_ask` re-export at
  Layer 5, `CaptureMessage::SelectCaptureAt` (select + lazy tape-segment
  load + citation seek), and `SpaceStore::build_tape_ask_prompt`. The UI
  Ask Vault excerpt upgrade and the Step 5 "Ask This Tape" inspector entry
  stay open for a later slice. Zero new Cargo crates, zero migrations
  (`0009`/`0010` untouched), Tape Prompt v3.3 and Guards A–C untouched.
- **Coordinates with:** ADR-0001 (layer boundaries), ADR-0008 (shared
  `essencia-core`, Layer-5 re-export gate), ADR-0011 (tape speakers /
  `tape_segments`), Mobile ADR-0113 (companion ADR), Mobile ADR-0112
  (diarization).

## Context

Mobile ADR-0113 shipped the pure `essencia_core::tape_ask` contract
(targeted turn scoring, `[MM:SS]` citation system prompt, honesty rule,
citation parser) plus the Mobile Ask Vault upgrade. Desktop must reuse the
same contract unchanged: the module compiles unconditionally with
`default-features = false` and pulls no rusqlite/uniffi, so the Layer-5
re-export gate (ADR-0008) stays intact. This slice lands only the plumbing
the desktop UI will consume later — no user-facing copy changes.

## Decisions

### 1. Layer-5 re-export

`src/services/core.rs` re-exports `tape_ask` alongside the existing core
modules. App/UI keep reaching the core only through `crate::services::core`
(ADR-0008); nothing above services imports `essencia_core::tape_ask`
directly, so `tests/boundaries.rs` stays green with zero rusqlite/uniffi in
the Desktop tree.

### 2. `CaptureMessage::SelectCaptureAt { id, seek_ms }`

Selects the capture exactly like `SelectCapture` (nav history, stop another
capture's inline player, reset inspector disclosure, lazy-load
`tape_segments` for tape captures), then lands playback on `seek_ms`:

- A player already loaded for **this** capture seeks in place
  (`MediaAudioSeekMs`).
- Otherwise the memo opens through the marker-seek path
  (`MediaAudioPlayAt` → `open_voice_player_at`, which seeds the cursor at
  open — the seek-on-open race fix). The seek therefore never races audio
  startup, mirroring Mobile's `initialSeekMs` applied once on audio load.
- Captures without a memo just select; unknown ids are honest no-ops.

### 3. `SpaceStore::build_tape_ask_prompt`

Fetches the capture row (`Database::get_capture`, source-scoped) and its
speaker-attributed `tape_segments`, maps `prior_turns` `(question, answer)`
pairs onto core `TapeAskTurn`, and delegates excerpt selection, budgeting,
and the honesty rule to `essencia_core::tape_ask::build_tape_ask_prompt`.
An unknown capture id is an honest `DbError`; no new query, schema, or wire
surface is added.

### 4. Step 0 nit

The orphaned half-line doc comment above `SELF_VOICE_DISPLAY_NAME` in
`src/app/handlers/mod.rs` is removed (the intact ADR-0011 Slice 3.1 comment
stays).

## Consequences

- **+** Desktop grounds tape answers on the turns that answer them through
  the shared pure contract; a citation tap can land playback on the
  answering moment without racing audio startup.
- **+** The honesty rule (no fabricated anchor for unmatched tapes) is
  inherited verbatim from the core module.
- **−** The desktop Ask Vault UI excerpt upgrade and the Step 5 "Ask This
  Tape" inspector entry remain open; the UI still renders the head-truncated
  context until a later slice wires `tape_ask` excerpts and seek pills.