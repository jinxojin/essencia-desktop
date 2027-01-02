# PRODUCT.md — Essencia

## What it is

A free, open-source native desktop client (Rust + Iced 0.14) for managing a
local-first **Essential Space** workspace: quick captures (notes, voice
memos, screenshots, web links), AI-extracted tasks, manual and
rule-based smart collections, tags, instant search, and a
1-click Markdown + JSON backup — without an account, Essencia cloud, or
telemetry. It is offline by default; device-to-device **Peer Sync** and
**External AI mode** are explicit opt-ins (Peer Sync stays on your own LAN
unless you explicitly enable the encrypted relay for VPN/5G).

Its visual language uses minimal monochrome surfaces, a single restrained
red signal color (overdue tasks, destructive actions, errors), calm
typography (Doto, Geist, Geist Mono, Newsreader), and fast keyboard-
friendly workflows.

## Identity & affiliation

Essencia is an **independent project inspired by the design language
of Nothing OS**. It has **no official affiliation, endorsement, or
sponsorship from Nothing Technology Ltd.** We do not ship Nothing assets or
trademarks, and we never claim or invent capabilities of Nothing's own
products (including any unreleased Nothing cloud services) beyond what
public, documented specifications actually state.

## Product principles

1. **Do less, do it well** — the shell stays quiet; features earn their
   screen space.
2. **Local-first by default** — all captures, tasks, collections, events,
   and tags persist locally in SQLite with FTS5 full-text search
   (`--db <path>` and `--memory` supported), and secrets for optional
   integrations live exclusively in the OS keyring. There is no Essencia
   cloud sync and no telemetry; data leaves this machine only if you opt
   into Peer Sync or point External AI mode at a remote endpoint.
3. **Local AI that just works** — the app probes the machine and manages
   inference end-to-end (see below); captures fall back instantly to the
   deterministic `chrono` task parser when AI is off or unavailable.
4. **Honest status** — the UI always states what is connected (`LOCAL ·
   OFFLINE`; Peer Sync reports its own device-to-device state and never
   borrows the sync label) and surfaces every failure verbatim in a copyable
   error banner or the pinned error toast.
5. **Own your data** — one click exports the whole workspace to portable
   Markdown + JSON (plus an optional `media/<hash>` sidecar), a backup can be
   merged back in by id without ever wiping local records, and two of your
   own devices can converge directly over the LAN. There is no cloud
   lock-in.

## Managed Local AI (Milestone C)

`Settings → Local Models` is zero-friction:

- **Hardware probe:** total/available RAM plus *live free VRAM*
  (`nvidia-smi` / AMD sysfs) drive a recommendation (preset + GPU offload
  level or CPU/RAM fallback, sequential execution on constrained machines).
- **Curated presets:** **Lite** (Qwen 3.5 0.8B **Q6_K** + fp16 mmproj +
  Whisper base, ~904 MB, 4 GB machines — shared with mobile), **Standard**
  (internal enum `Balanced`: Qwen 3.5 2B **Q4_K_M** + fp16 mmproj + Whisper
  small Q5_1, ~2.1 GB — default on desktop via `llama.cpp` GPU), **Quality**
  (Qwen 3.5 4B **Q4_K_M** + fp16 mmproj + Whisper large-v3-turbo Q8,
  ~4.25 GB, 8 GB+ VRAM), and **Custom** (bring your own model files or URLs).
- **Prompt v9 + deterministic cleanup:** the capture prompt is the shared
  Prompt v9 2-stage pipeline (Stage 1 Vision Gate + Stage 2 text extraction
  with strict JSON schemas and worked examples), and every title/summary/task
  title passes through `strip_narrator_prefix` so "User wants to …" narration
  is removed even when a model emits it.
- **GGUF kind probe:** custom `.gguf` paths are probed from the file header
  and labeled `TEXT` / `VISION` / `UNKNOWN`, so a language model and a vision
  projector can never be silently swapped.
- **Automatic install:** the official prebuilt `ggml-org/llama.cpp` GitHub
  release for the running OS (Linux `.tar.gz`, macOS `.tar.gz`/`.zip`,
  Windows `.zip`; Vulkan build when a GPU is present, CPU build otherwise)
  and whisper.cpp binaries (cmake build, suffix-aware binary placement)
  install with a single **Download** action — cancelable progress, no manual
  setup.
- **Managed runtime:** engines run locally on `127.0.0.1` (ports 18080 /
  18178), auto-unload after 120 s idle unless "keep warm", and launch
  failures report exit status + engine stderr in a copyable banner. An
  **External** mode probes user-hosted engines instead.

## Global Essential Key

The app is single-instance (a second launch focuses the running window;
`--new-instance` overrides). A compositor hotkey can trigger the mobile
Essential Key flow anywhere via a Unix socket:

```sh
essencia --trigger capture   # screen grab + compact note bar
essencia --trigger voice     # toggle long voice recording
essencia --trigger search    # Spotlight overlay
essencia --trigger focus     # raise + focus the window
```

Niri example, copyable from `Settings → Hotkeys`:

```
Super+E { spawn "essencia" "--trigger" "capture"; }
```

In-app hotkeys stay identical: `Ctrl+N` tap (quick capture) / hold (voice),
`Ctrl+Shift+R` (long voice), `Ctrl+K` (search).

## Peer Sync (device-to-device, opt-in)

`Settings → Peer Sync` syncs this workspace with your own Essencia Mobile
devices directly — no account, no server, no cloud involvement. Shared `essencia-core` domain/derive code and the
`essencia-transport` wire protocol (ADR-0008, ADR-0009) keep both platforms
byte-compatible.

- **Pairing:** this desktop shows a copyable `ESSA2:` compact pairing code
  (shared-core v2 payload, ADR-0091; pasted `ESSA1:` v1 codes still decode)
  plus a 200px scannable QR beside it. A phone can scan it, or paste the
  code into `Pair device`. Inbound `essencia-pair/v1` requests that pass
  vault authentication and node-id verification appear as a global
  Accept/Decline banner on any tab.
- **Vault conflicts (ADR-0090):** pairing two workspaces that both hold data
  under different vault keys offers **Merge & pair** (re-seal this desktop's
  sync log under the peer vault, keep every local record) or **Erase desktop
  & pair** (two-step destructive confirm: wipe this desktop first, then pair
  under the peer vault). A pristine desktop still adopts the peer vault
  silently.
- **Vault key (mobile ADR-0110 parity):** a **Vault key** group offers three
  calm action rows — **Export key** (one passphrase-sealed `.essencia-key`
  file; ESSAKEY1: Argon2id KDF + XChaCha20-Poly1305, shared golden vectors
  with Mobile; ≥12-character / ≥60-bit passphrase floor with a live entropy
  meter; not included in regular backups), **Restore key** (direct adopt on a
  pristine workspace; Merge & re-seal vs two-step Erase & adopt when local
  data exists), and **Rotate key** (two-step honest caveat: fresh 32-byte
  key, atomic log re-seal, keyring persistence, `paired_devices` cleared for
  re-pairing). Key material never joins `backup.json` and is never logged or
  copied.
- **Transport:** `iroh` QUIC on ALPN `essencia-sync/v1` over LAN, with
  `_essencia-sync._tcp.local.` mDNS discovery. **LAN-only by default**;
  `Allow relay (VPN & 5G)` is an explicit opt-in that binds the iroh `N0`
  relay preset so peers can be reached across VPNs or mobile data.
- **Sync model:** sealed, HLC/dual-stamped event batches
  (`essencia-core::sync`) merged atomically with ADR-0005 ownership rules,
  per-peer resume cursors, tombstones with unpair-quorum pruning, and
  BLAKE3 content-addressed media blobs (`blobs/<hex>`) that travel
  hash-only and are verified on receipt.
- **Media & preferences:** a vault-synced `SyncPrefs` singleton carries
  `sync_images`, `sync_audio`, and `allow_relay`, so every paired device
  converges on the same media policy; toggling one schedules a debounced
  silent auto-sync.
- **Automation:** with at least one paired device, the LAN listener
  auto-starts while the app is open and quietly syncs a few seconds after a
  change. `Listen on LAN` pauses it, and `Sync now` runs a foreground pass on
  demand. Opening the Peer Sync tab starts the listener even with zero
  paired devices, so a phone can scan the QR code immediately.
- **Linux firewall helper:** a strict incoming firewall blocks mDNS/peer UDP;
  the panel probes UFW/firewalld and the LAN subnet, previews the exact
  command, and applies it via direct-argv `pkexec` only after an explicit
  `Allow LAN sync in firewall` press (with a `Copy command` fallback for
  sessions without a Polkit agent).

## Desktop workspace structure

- **Shell** — fixed sidebar with four bordered destinations (`For you`,
  `Library`, `Collections`, and `Trash` grouped directly under Collections
  with a live count badge), a geometric Search icon on top, and a bottom
  `Settings` utility footer; Quick Capture and Search appear as centered
  modal overlays, and the global toast floats above them.
- **For you** — dynamic open-task count, 6 pinned filter pills (`Overdue`,
  `Today`, `Tomorrow`, `Future`, `No date`, `Past`), and interactive task
  checklist (overdue dates highlighted in red).
- **Library + Detail Inspector** — capture kind filter chips with live counts
  (`All`, `Note`, `Voice`, `Screenshot`, `Web`), a 2-column masonry capture
  grid, and a right-hand Detail Inspector (structured summary blocks,
  original capture + kind-specific cues — a `tape`/`meeting`-tagged voice
  memo badges **TAPE** — **tag chips** that jump into tag search,
  extracted links, linked tasks, related captures, collection membership,
  delete, and a Local AI job button — **Stop** while the capture is queued or
  processing (cooperative cancellation, immediate idle reset, late output
  discarded), **Process** otherwise). Clipboard suggestions float as a
  bottom-center shell overlay (`clipboard_overlay`) instead of shifting
  Library or For You inline.
- **Tags & Smart Collections** — AI-extracted tags persist as normalized
  `capture_tags` rows (migration 0004); captures that share tags are
  **auto-related** (up to 3 per AI pass); smart collections evaluate rules
  live: `tag:<name>` / `#<name>` (case-insensitive), `voice` / `audio`,
  `image`, `web`.
- **Trash** — deleting a capture soft-deletes it (`deleted_at`, migration
  0006) out of lists, search, and linked tasks; Trash shows days remaining
  with per-row Restore and a confirmed Empty Trash, and peers learn the
  tombstone rather than a silent disappearance.
- **Quick Capture** — Essential Key modal (`Ctrl/Cmd+N` tap = screen grab +
  note bar; hold = voice; `Ctrl+Shift+R` = long voice), with relevance-aware
  screen discard and local AI processing.
- **Tape Mode** (mobile ADR-0111 §9 parity) — the Library `Tape` filter
  pill (superscript count matches the canonical `tape` tag and the legacy
  `meeting` read-compat spelling) and the trailing `New tape` header
  action — the latter opens the recorder overlay: a single-line "Tape" header with the live
  Signal Red / muted status dot and compact ×, the EssenciaTapeDeck
  telemetry card (pack-aware 48px twin reels spinning on asymmetric reel
  inertia — 26 RPM supply / 1.12x take-up with 180ms spin-up and 250ms
  coast-to-stop, a centered `[Play/Pause]` + `MM:SS` transport, the
  12-square RMS meter, and the Essential Yellow cue bridge + reel glow
  envelopes flashing on every marker drop — dynamic in-memory SVG, no
  canvas dependency), and the always-visible MARKERS card (count + slot-0 `[+]`
  + read-only `[MM:SS]` pills) fed by a streaming 16 kHz WAV writer
  (header patched every 5 s, so a killed process loses at most 5 s).
  Pause/Resume lives in the deck transport and freezes the take; the `[+]`
  pill or `M`/`Ctrl+M` drop bare `[MM:SS]` marker lines. Save is the
  single Execute; it keeps a canonical `tape`-tagged capture and routes it
  through chunked Whisper transcription, a marker-agnostic `TapeKind`
  classifier (meeting / lecture / interview / general, fail-open to
  general) that picks one of four Map-Reduce prompt variants on one
  `key_points` schema, and an honest fallback that keeps a real
  transcript and the markers (the inspector telemetry strip shows live
  stage progress). A take older than 5 s is never silently
  discarded: `Esc` ignores the close and the guarded × close arms the
  same two-step inline confirm (Cancel / Confirm discard) — only Save or
  the confirmed Discard ends it, and a failed Save surfaces an error toast
  with the reason.
  The honest fallback keeps a real transcript and the markers and titles
  the tape from the first transcript sentence (a leading `[MM:SS]` window
  stamp is dropped first), then the first free-text
  body line, then `"Tape"` — never a bare `[MM:SS]` stamp. A calm toast
  reports the fallback and matches the state: a kept transcript is
  claimed only when one exists ("Local Tape processing fell back — kept
  transcript and markers."), the no-speech label says "No speech
  detected in this recording.", and any other transcript-less fallback
  says "No speech detected or transcription unavailable — kept audio and
  markers."; a completed pass stays quiet. In the inspector, the take's
  markers ride above the plain body as seek-only `[MM:SS]` pills
  (tapping never auto-plays; both bare and
  labeled markers arm an inline relabel editor — labeled markers via the
  tappable label, bare stamps via a muted edit affordance — and saving an
  empty draft clears the label back to a bare stamp; raw marker lines
  stripped from the display, saved verbatim; twin stamps in one formatted
  second collapse to the first) and the transcript hides behind
  a collapsed-by-default `Show transcript` disclosure whose seek buttons
  appear only expanded. Tape captures with spoken content switch between
  an `Overview` and a dedicated `Ask` tab through a stadium-capsule segment
  switcher — the grounded tape Q&A in minimal chat grammar: right-aligned
  question bubbles above frameless answers, a live `Thinking…` line, a calm
  offline-only idle prompt, a single-row citation rail, and a pinned
  question bar. Diarized tapes add a wrapped `Speakers` chip strip above the disclosure:
  tapping a chip opens tape-local actions — save name, save voice (saves a linked voice profile from the cluster's audio), and
  merge with another speaker — each write re-materializing transcript and
  search index atomically. `Settings > Tape > Your voice` enrolls the user
  from recent voice notes (medoid consensus, honest enrolled/skipped counts)
  or a 10-second sample (≥6 s, deleted after extraction). Speaker model
  management lives in `Settings > Local Models`: the built-in Pyannote 3.0 +
  WeSpeaker ONNX pair downloads in `Models > Speaker models` (pickers never
  delete; `Manage model files` removes it), and Custom ONNX swaps either
  segmentation or embedding `.onnx` with per-slot built-in fallback
  (256-dim embedding validation).
- **Search** — dead-middle Spotlight overlay with an auto-focused input,
  launched from the sidebar icon, `Ctrl/Cmd+K`, or `--trigger search`
  (`Esc` dismisses); instant local search across captures and tasks.
- **Settings** — mobile-style drill-down tabs: **Appearance** (Light/Dark/
  Extra Dark, motion, clipboard auto-detect, opt-in task due reminders),
  **Local Models** (hardware readout,
  presets, Download, compute target, custom GGUF kind badges, speaker models
  Built-in/Custom ONNX), **Hotkeys**
  (in-app keys + trigger CLI + copyable Niri bind), **Tape** (Identify
  speakers with Local Models jump, default tape type, Your voice enrollment,
  saved voices), **Storage** (database
  location, reset/clear, **Export backup** with an `Include images and audio`
  toggle, and **Import backup** merge), **Peer Sync** (pairing code + QR,
  paste-to-pair, vault conflict, Sync now, LAN listener, media sync,
  firewall helper, paired devices), and **About**
  (app version, shared `CORE_VERSION`, and local-first statement). All
  failures render copyable error banners.
- **Global toast** — one floating toast above every tab, modal, and
  lightbox: info toasts expire on their own, error toasts stay pinned until
  dismissed and always offer Copy. It is the only transient notice surface
  (status that must persist stays inline).

## Backup & portability

`Settings → Storage → Export backup` writes a timestamped folder under
`<data dir>/exports/` containing a lossless `backup.json`, `TASKS.md`,
`COLLECTIONS.md`, and one Markdown file per capture (`captures/<slug>.md`
with YAML frontmatter: id, kind, title, created_at, tags — plus summary,
body, transcript, links, and linked tasks). With `Include images and audio` on
(the default, ADR-0096) it also copies every referenced image/audio blob into
a `media/<hash>` sidecar, named by its verified BLAKE3 content address.

`Import backup` (ADR-0075 adoption) reads such a folder — or a bare
`backup.json` — in either the desktop snapshot schema or the mobile
`essencia-core::backup` schema, and **merges by id**: new and changed records
are written, identical ones are skipped, and nothing local is ever wiped. A
sibling `media/` directory is ingested only after hash verification; corrupt
or mismatched files are skipped and reported. Imported UUID rows dual-write
their sealed `sync_events` like any other local edit.

Pure local filesystem I/O — no network.

## Non-goals

- Cloning or reverse-engineering Nothing OS, private APIs, or Nothing devices.
- Cloud accounts or telemetry.
- Claiming or assuming unreleased Nothing cloud endpoints before they are
  published.
- Running a hosted sync service: Peer Sync is device-to-device, and the
  optional `essencia-node` mailbox remains an undecided, unbuilt idea.

Global hotkeys use the 3-tier ADR-0007 architecture: native `global-hotkey`
(Tier 1), XDG GlobalShortcuts portal on Wayland (Tier 2), and compositor IPC
triggers (`--trigger`) as the fallback (Tier 3).
