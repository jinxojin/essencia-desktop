# PRODUCT.md — Open Essential

## What it is

A free, open-source native desktop client (Rust + Iced 0.14) for managing an
**Essential Space** workspace from desktop: quick captures (notes, voice memos,
screenshots, web links), extracted tasks and events, manual and smart
collections, instant search, and an MCP-ready sync architecture.

Its visual language uses minimal monochrome surfaces, a single restrained red
signal color (overdue tasks, destructive actions, errors), calm typography
(Doto, Geist, Geist Mono, Newsreader), and fast keyboard-friendly workflows.

## Identity & affiliation

Open Essential is an **independent project inspired by the design language
of Nothing OS**. It has **no official affiliation, endorsement, or
sponsorship from Nothing Technology Ltd.** We do not ship Nothing assets or
trademarks, and we never claim or invent capabilities of Nothing's own
products (including any unreleased Essential Space MCP server) beyond what
public, documented specifications actually state.

## Product principles

1. **Do less, do it well** — the shell stays quiet; features earn their screen
   space.
2. **Local-first with optional MCP priority** — data persists locally in SQLite
   with FTS5 full-text search (Phase 5; `--db <path>` and `--memory` supported),
   and OAuth secrets live exclusively in the OS keyring (Phase 6). Connecting
   Essential Space MCP prioritizes live remote data while keeping local storage
   isolated under `source_id = "local"`.
3. **Honest status** — the UI always states what is connected (`LOCAL · MCP
   OFFLINE` until an official or compatible Essential Space MCP server is
   configured).
4. **Accessible by default** — contrast, focus, and semantics are requirements
   (see `docs/ACCESSIBILITY.md`).
5. **Extensible via open standards** — every local mutation flows through a
   pluggable `SyncAdapter` boundary in `src/services`, ready to activate with
   standard MCP tools/resources (`rmcp`) once an Essential Space MCP server is
   available.

## Desktop workspace structure (Phase 4)

- **Shell** — fixed sidebar with three bordered views (`For you`, `Library`,
  `Collections`), a geometric Search icon on top, and a bottom `Settings`
  utility footer; Quick Capture and Search appear as centered modal overlays.
- **For you** — dynamic open-task count, upcoming events, interactive task
  checklist (overdue dates highlighted in red), and recent captures.
- **Library + Detail Inspector** — optional `From clipboard` quick-save card,
  capture kind filter chips with live counts (`All`, `Note`, `Voice`,
  `Screenshot`, `Web`), and a 2-column masonry capture grid whose two
  independent-height columns stack cards separately (with embedded synthetic
  sample-PNG thumbnails), plus a right-hand Detail Inspector (uppercase Doto
  summary, original capture + kind-specific cues, extracted links, linked
  tasks, related captures, collection membership, and delete).
- **Collections** — manual and rule-based smart collections, collection
  creation, and member browsing.
- **Quick Capture** — playful centered modal dialog (`Ctrl/Cmd+N`) saving
  notes locally.
- **Search** — dead-middle Spotlight overlay with an auto-focused input,
  launched from the compact magnifying-glass icon at the top of the sidebar
  or `Ctrl/Cmd+K` (`Esc` dismisses); instant local search across captures
  and tasks.
- **Settings** — Light/Dark theme switch, **MCP Connection & Sync** (honest
  `LOCAL · MCP OFFLINE` status, pending local change queue, and reset sample
  space), and quiet load-state diagnostics.

## Non-goals

- Cloning or reverse-engineering Nothing OS, private APIs, or Nothing devices.
- Cloud accounts or telemetry.
- Claiming or assuming unreleased MCP endpoints before they are published.
