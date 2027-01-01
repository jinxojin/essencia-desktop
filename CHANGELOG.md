# Changelog

All notable changes to Essencia Desktop are documented in this file.

## [Unreleased]

## [v0.2.0] — 2027-01-01

### Features

- **Tape Mode (Slices 2 & 4, mobile ADR-0111 §9 parity):** canonical
  `tape` capture tag with `meeting` read-compat everywhere (save stamp,
  fallback re-assert, Library `Tape` filter pill + count); a marker-
  agnostic `TapeKind` classifier (meeting / lecture / interview / general,
  fail-open to general) picks one of four Map-Reduce prompt variants on a
  unified `key_points` schema (legacy `decisions` / `key_decisions` still
  parse); pure `[MM:SS]` timestamp markers — the recorder overlay's
  free-text NOTES field is replaced by a read-only stamp strip, and the
  inspector shows clickable marker seek pills with raw marker lines
  stripped from the plain body display (saved verbatim).
- **Meeting Mode Phase 1 mirror (Slice C + Slice 7b polish):** streaming
  pause/resume WAV recorder overlay, chunked Whisper transcription,
  Map-Reduce meeting notes, clickable `[MM:SS]` seek chips, live AI stage
  progress badge, two-step Discard confirm for takes past 5 s, and the
  `Add marker` button with muted idle/paused status pills.
- **Voice ID & on-device speaker separation (ADR-0011):** enroll "Your
  voice" from Settings → Tape and keep `Saved voices` profiles with
  inline rename/forget; the pinned Pyannote 3.0 + WeSpeaker ONNX pair
  (unified picker naming, `Manage model files` storage row) turns
  diarization turns into speaker-attributed transcript segments with a
  micro-cluster consolidation pass, and a resurfacing bench measures
  saved-profile matches against positive/negative audio controls.
- **Tape Ask:** fully offline Q&A over a saved take — pinned question bar,
  streaming assistant answers with a `Thinking…` pulse, and an edge-faded
  horizontal citation rail whose chips seek the memo audio back to the
  cited moment; no separate Ask Vault surface on Desktop.
- **Vault-key export, restore, and rotation (ADR-0110, mobile parity):**
  Settings → Sync exports this device's vault key as a passphrase-sealed
  `.essencia-key` file (ESSAKEY1: Argon2id KDF + XChaCha20-Poly1305),
  restores it into a fresh or existing vault with Merge/Erase handling,
  and rotates it to re-seal the vault and unpair old devices cleanly;
  recovery passphrases are zeroized after use (`acd529f`, `0ff17f8`).
- **Stop active AI jobs:** the inspector gains a **Stop** action that
  cancels in-flight transcription and extraction through cooperative
  cancellation flags checked at every stage boundary, with sync guards so
  a stopped job never commits late output (`75c14c2`).
- **Optional Bearer API key for external endpoints:** external
  OpenAI-compatible endpoint settings accept an optional key and send it
  as a Bearer token; on-device AI stays the private default (`84fa83a`).
- **Cross-OS local engine installers:** the pinned llama.cpp and
  whisper.cpp engine installers now cover Windows, macOS, and Linux with
  platform-compat tests, plus a cancel-token guard and refreshed notices
  (`0708c06`).
- **Deeper local search (mobile migration `0009` parity):** `captures_fts`
  now spans the full capture surface — title, summary, body, transcript,
  image caption, aggregated tags, and links — with diacritic folding and
  a transactional rebuild that keeps the row in sync with tag/link
  rewrites; zero synced-entity or wire-format changes (`a8e829e`).
- **Settings & Library polish:** Local Models five-card hierarchy with
  honest preset statuses and a single `Local Models` jump from the Tape
  page; Library `Tape` filter pill with toggle-off selection and the
  11×11 engine/sync icon set.

### Fixes

- **PipeWire/ALSA input device fallback (recording on CachyOS-class
  hosts):** device selection accepted the first ALSA plugin that reported
  an `Ok` config, then died at `snd_pcm_hw_params` on PipeWire hosts where
  `default`/`pipewire`/`pulse` report configs but cannot build a stream.
  A shared `open_input_stream_with_fallback` now validates candidates by
  actually building and playing the stream, walking devices as host
  default → PipeWire/Pulse compat → real hardware → synthetic ALSA plugins
  last, and ranking configs F32→I16→I32 with the rate closest to the
  target (≤8 candidates per device to bound startup). A zero-sample guard
  deletes the draft and surfaces `AudioError::NoSamples` instead of
  queueing a silent WAV into Whisper, and failed starts remove the
  44-byte draft header so no orphaned files remain.
- **Silent & bracket-only Tape honesty (mobile parity):** the Whisper
  speech-energy guard now scans 500 ms sub-windows sized from the
  container's sample rate, so a brief quiet remark inside a 60 s chunk is
  no longer diluted below threshold by the surrounding silence; a fully
  silent long recording normalizes to no transcript instead of storing an
  empty string; a bracket-only transcript (`[BLANK_AUDIO]`,
  `[music playing]`, timestamped variants) short-circuits before
  Map-Reduce into the deterministic tape fallback — zero LLM calls,
  markers kept in the body, no fabricated meeting summary — while real
  speech after a marker still runs the full pipeline; and the Tape
  fallback toast now reports what actually happened ("No speech detected
  in this recording.", or "No speech detected or transcription
  unavailable — kept audio and markers.") instead of claiming a kept
  transcript that does not exist.

### Security

- **Store hardening:** HLC drift bound on sync payloads, a schema downgrade
  guard that refuses newer database files, and atomic bounded backups with
  merge-import idempotency.

### Refactors

- **Safe file & asset identity renames:** engine, tape, and local-model
  artifacts move to identity-stable names with read-compat for legacy
  spellings; no migrations added.

### Documentation

- **Tape Mode docs sync:** `TASKS.md`, `docs/COMPONENTS.md`,
  `docs/PRODUCT.md`, and `README.md` updated to the Tape Mode user-facing
  copy and pipeline.

## [v0.1.1] — 2026-12-27

Patch release on top of v0.1.0: CI and backup-import fixes, README updates, and an internal cleanup refactor. No dependency changes.

### Fixes

- **Windows CI:** Gated the Linux-only clipboard image-payload helper (`format_png_image_payload` in `src/platform/clipboard.rs`) to Linux and test builds, clearing the dead-code failure that broke the Windows CI job.
- **Backup merge idempotency:** Merge-importing a `backup.json` now compares tasks against the full task list (including tasks attached to trashed captures), so re-importing a backup containing tasks on trashed captures no longer duplicates task rows; covered by a new regression test.
- **Test flake:** Made relative-time label assertions in store tests date-aware so they no longer fail when a test runs across local midnight.

### Documentation

- **README:** Embedded an inline playable demo video (with poster image), swapped in a Detail Inspector screenshot, fixed table sizing, and removed stale "shared with mobile" wording on the Standard model pack.

### Internal

- **Refactor:** Completed Tier 1–3 cleanup — dead-code removal, deduplication, and module splits (theme styles split into `src/ui/theme/styles/` modules, `src/ui/views/` and settings module splits, new `src/ui/windows.rs`, `src/app/store_runtime*` split), with test modules moved alongside their implementations. No intended behavior change.
- **Packaging:** Refreshed AUR recipe checksums against the published v0.1.0 release `SHA256SUMS`.

## [v0.1.0] — 2026-12-26

First public release of Essencia Desktop — a local-first Rust + Iced workspace companion for [Essencia Mobile](https://github.com/jinxojin/essencia). No account, no cloud, no telemetry. Licensed GPL-3.0-or-later.

### Highlights

- **Local-first SQLite vault:** Stores captures, tasks, collections, smart collections, tags, and extracted links locally with SQLite migrations `0001`–`0008` (aligned with Essencia Mobile), FTS5 BM25 full-text search, and recoverable trash.
- **Quick Capture & global hotkeys:** Capture screenshots, voice memos, typed notes, and links with clipboard detection and a floating clipboard quick-capture card. Single-instance IPC drives Essential Key triggers (`capture`, `voice`, `search`, `focus`) over Unix sockets (Linux/macOS) or named pipes (Windows), with 3-tier global hotkeys on Linux (X11 native, Wayland XDG portal, and compositor IPC snippets incl. opt-in Niri KDL apply) and native Tier-1 hotkeys on macOS/Windows.
- **GNOME HIG / Libadwaita UI:** Iced 0.14 interface featuring boxed-list Preferences groups, two-pane Settings, Classic and Dot Matrix icon packs, light/dark/extra-dark themes with Pica mascots, and bundled OFL-1.1 fonts (Geist, Geist Mono, Doto, Newsreader).
- **On-device & external OpenAI-compatible AI:** Hardware-aware `Settings → Local Models` probes RAM and free VRAM, downloads pinned SHA-256-verified `llama.cpp` + `whisper.cpp` presets (Lite, Standard, Quality, or Custom `.gguf`/`.bin`), auto-unloads after idle, falls back deterministically offline, and supports external OpenAI-compatible endpoints with model-mismatch health hints and surfaced HTTP error details.
- **Encrypted P2P sync with Essencia Mobile:** Pair via `ESSA2:` QR codes (with `ESSA1:` decode compatibility) and sync directly over encrypted `iroh` QUIC (`X25519` + `ChaCha20-Poly1305`) with mDNS LAN discovery, opt-in relay support, BLAKE3 content-addressed media blobs, explicit Merge & pair / two-step Erase & pair conflict handling, and OS keyring identity storage.
- **Backup export & merge import:** Export lossless `backup.json` alongside human-readable Markdown (`TASKS.md`, `COLLECTIONS.md`, `captures/<slug>.md`) and verified `media/<hash>` sidecars. Merge-by-id import never wipes local data and accepts both Desktop and Essencia Mobile (`essencia-core::backup`) schemas while rejecting corrupt media blobs.
- **Packaging & cross-platform builds:**
  - **Linux x86_64 (primary, tested):** Release FHS tarball (`essencia-0.1.0-linux-x86_64.tar.gz`), Arch/CachyOS AUR recipe (`packaging/aur/PKGBUILD`, `essencia-desktop-bin`), plus AppImage and Flatpak recipes.
  - **macOS arm64 & Windows x86_64 (CI-built preview, hardware testers welcome):** Automated GitHub Releases archives (`essencia-0.1.0-macos-arm64.tar.gz` ad-hoc signed `.app`, `essencia-0.1.0-windows-x86_64.zip` portable bundle) with unified `SHA256SUMS` and verification checklists in [`docs/PLATFORM_SUPPORT.md`](docs/PLATFORM_SUPPORT.md).

### Known Notes

- macOS arm64 and Windows x86_64 archives are CI-built and untested on real hardware (unsigned/ad-hoc signed); see [`docs/PLATFORM_SUPPORT.md`](docs/PLATFORM_SUPPORT.md) for first-launch instructions and 10-minute verification checklists.
- `packaging/aur/PKGBUILD` ships with `sha256sums=('SKIP')` in-tree as a placeholder until populated via `packaging/aur/update-pkgbuild.sh` against the published release `SHA256SUMS`.
- `packaging/flatpak/io.essencia.Essencia.yml` has not been built end-to-end yet; commit pinning and offline cargo vendoring remain before Flathub submission.
