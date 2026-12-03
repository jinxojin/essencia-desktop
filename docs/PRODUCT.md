# PRODUCT.md — Open Essential

## What it is

A free, open-source desktop client (Rust + Iced) exploring an "essential"
interaction style: minimal monochrome surfaces, one red accent, calm
typography, and fast keyboard-friendly workflows.

## Identity & affiliation

Open Essential is an **independent project inspired by the design language
of Nothing OS**. It has **no official affiliation, endorsement, or
sponsorship from Nothing Technology Ltd.** We do not ship Nothing assets or
trademarks, and we never claim or invent capabilities of Nothing's own
products (including any hypothetical "Nothing MCP" service) beyond what
public, documented specifications actually state.

## Product principles

1. Do less, do it well — the shell stays quiet; features earn their screen space.
2. Local-first: data lives in a local SQLite database; secrets live in the OS keyring.
3. Honest status: the UI always states what is connected (Phase 1 shows
   "Ready — no provider connected").
4. Accessible by default: contrast, focus, and semantics are requirements (see ACCESSIBILITY.md).
5. Extensible via open standards: MCP for tool/provider integration in later phases.

## Current scope (Phase 1)

An Iced desktop shell with a Light/Dark theme toggle, design tokens, strict
layer boundaries, and CI. No chat, providers, database, or MCP yet —
roadmap in `TASKS.md`.

## Non-goals

- Cloning or reverse-engineering Nothing OS/Nothing devices.
- Cloud accounts or telemetry.
- Feature parity with commercial assistants before Phase 4.
