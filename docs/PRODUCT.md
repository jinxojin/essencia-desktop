# PRODUCT.md — Open Essential

## What it is

A free, open-source native desktop client (Rust + Iced 0.14) for managing a
local-first **Essential Space** workspace: quick captures (notes, voice
memos, screenshots, web links), AI-extracted tasks and events, manual and
rule-based smart collections, tags, instant search, Today's Schedule, and a
1-click Markdown + JSON backup — all without an account, cloud, or network.

Its visual language uses minimal monochrome surfaces, a single restrained
red signal color (overdue tasks, destructive actions, errors), calm
typography (Doto, Geist, Geist Mono, Newsreader), and fast keyboard-
friendly workflows.

## Identity & affiliation

Open Essential is an **independent project inspired by the design language
of Nothing OS**. It has **no official affiliation, endorsement, or
sponsorship from Nothing Technology Ltd.** We do not ship Nothing assets or
trademarks, and we never claim or invent capabilities of Nothing's own
products (including any unreleased Essential Space MCP server) beyond what
public, documented specifications actually state.

## Product principles

1. **Do less, do it well** — the shell stays quiet; features earn their
   screen space.
2. **Local-first, nothing MCP strictly optional** — all captures, tasks,
   collections, events, and tags persist locally in SQLite with FTS5
   full-text search (`--db <path>` and `--memory` supported), and OAuth
   secrets for optional integrations live exclusively in the OS keyring.
   Nothing Essential Space MCP v1.0 is an optional add-on (`Settings →
   Integrations`) that merges `source_id = "mcp:essential"` rows without
   ever touching local data; no core feature depends on it.
3. **Local AI that just works** — the app probes the machine and manages
   inference end-to-end (see below); captures fall back instantly to the
   deterministic `chrono` task parser when AI is off or unavailable.
4. **Honest status** — the UI always states what is connected (`LOCAL ·
   MCP OFFLINE` until an official or compatible Essential Space MCP server
   is configured) and surfaces every failure verbatim in copyable error
   banners.
5. **Own your data** — one click exports the whole workspace to portable
   Markdown + JSON; there is no cloud lock-in.

## Managed Local AI (Milestone C)

`Settings → Local AI` is zero-friction:

- **Hardware probe:** total/available RAM plus *live free VRAM*
  (`nvidia-smi` / AMD sysfs) drive a recommendation (preset + GPU offload
  level or CPU/RAM fallback, sequential execution on constrained machines).
- **Curated presets:** **Lite** (Qwen 3.5 0.8B Q4 + Whisper base, ~590 MB,
  4 GB machines), **Balanced** (Gemma 4 E2B Q4 + vision + Whisper
  large-v3-turbo, ~4.1 GB — the default), **Quality** (Gemma 4 E2B Q8 +
  vision + Whisper turbo Q8, ~5.5 GB, 8 GB+ VRAM), and **Custom** (bring
  your own model files or URLs).
- **Automatic install:** the official prebuilt `ggml-org/llama.cpp` GitHub
  release (Vulkan build when a GPU is present, CPU build otherwise) and
  whisper.cpp binaries (official release, cmake fallback build) install
  with a single **Download** action — cancelable progress, no manual setup.
- **Managed runtime:** engines run locally on `127.0.0.1` (ports 18080 /
  18178), auto-unload after 120 s idle unless "keep warm", and launch
  failures report exit status + engine stderr in a copyable banner. An
  **External** mode probes user-hosted engines instead.

## Global Essential Key

The app is single-instance (a second launch focuses the running window;
`--new-instance` overrides). A compositor hotkey can trigger the mobile
Essential Key flow anywhere via a Unix socket:

```sh
open-essential --trigger capture   # screen grab + compact note bar
open-essential --trigger voice     # toggle long voice recording
open-essential --trigger search    # Spotlight overlay
open-essential --trigger focus     # raise + focus the window
```

Niri example, copyable from `Settings → Hotkeys`:

```
Super+E { spawn "open-essential" "--trigger" "capture"; }
```

In-app hotkeys stay identical: `Ctrl+N` tap (quick capture) / hold (voice),
`Ctrl+Shift+R` (long voice), `Ctrl+K` (search).

## Desktop workspace structure

- **Shell** — fixed sidebar with three bordered views (`For you`, `Library`,
  `Collections`), a geometric Search icon on top, and a bottom `Settings`
  utility footer; Quick Capture and Search appear as centered modal overlays.
- **For you** — dynamic open-task count, **Today's Schedule** merging open
  tasks due today with calendar events, interactive task checklist
  (overdue dates highlighted in red), and recent captures.
- **Library + Detail Inspector** — optional `From clipboard` quick-save
  card, capture kind filter chips with live counts (`All`, `Note`, `Voice`,
  `Screenshot`, `Web`), a 2-column masonry capture grid, and a right-hand
  Detail Inspector (uppercase Doto summary, original capture + kind-
  specific cues, **tag chips** that jump into tag search, extracted links,
  linked tasks, related captures, collection membership, and delete).
- **Tags & Smart Collections** — AI-extracted tags persist as normalized
  `capture_tags` rows (migration 0004); captures that share tags are
  **auto-related** (up to 3 per AI pass); smart collections evaluate rules
  live: `tag:<name>` / `#<name>` (case-insensitive), `voice` / `audio`,
  `image`, `web`.
- **Quick Capture** — Essential Key modal (`Ctrl/Cmd+N` tap = screen grab +
  note bar; hold = voice; `Ctrl+Shift+R` = long voice), with relevance-aware
  screen discard and local AI processing.
- **Search** — dead-middle Spotlight overlay with an auto-focused input,
  launched from the sidebar icon, `Ctrl/Cmd+K`, or `--trigger search`
  (`Esc` dismisses); instant local search across captures and tasks.
- **Settings** — mobile-style drill-down tabs: **Appearance** (Light/Dark/
  Extra Dark, motion), **Local AI** (hardware readout, presets, Download,
  compute target), **Hotkeys** (in-app keys + trigger CLI + copyable Niri
  bind), **Storage** (database location, reset/clear, and **1-click Export
  backup**), **Integrations** (optional MCP; honest `LOCAL · MCP OFFLINE`
  status, pending local change queue), and **About**. All failures render
  copyable error banners.

## Backup & portability

`Settings → Storage → Export backup` writes a timestamped folder under
`<data dir>/exports/` containing a lossless `backup.json`, `TASKS.md`,
`COLLECTIONS.md`, and one Markdown file per capture (`captures/<slug>.md`
with YAML frontmatter: id, kind, title, created_at, tags — plus summary,
body, transcript, links, and linked tasks). Pure local filesystem I/O.

## Non-goals

- Cloning or reverse-engineering Nothing OS, private APIs, or Nothing devices.
- Cloud accounts or telemetry.
- Claiming or assuming unreleased MCP endpoints before they are published.
- Grabbing global hotkeys from the compositor (triggers arrive via the IPC
  CLI instead).
