---
name: essential-design
description: Use when designing, implementing, or reviewing Essencia UI (src/ui, docs/COMPONENTS.md). Native Rust + Iced 0.14 monochrome design system; tokens from design/TOKENS.toml are canonical.
---

# Essencia — Iced 0.14 agent design skill

Agent-oriented rules for building Essencia's native desktop UI. This is
NOT a web port: no HTML/CSS/JS, no CSS-in-Rust. All styling is Iced 0.14
widgets + design tokens.

## Triggers — load this skill when you
- Create or modify anything under `src/ui/` (theme, components, views).
- Implement a Phase 3 component listed in `docs/COMPONENTS.md`.
- Pick colors, fonts, sizes, spacing, radius, or motion for UI.
- Review UI diffs for visual or accessibility compliance.

## Source of truth
`design/TOKENS.toml` ⇄ `src/ui/theme/mod.rs` (mirror). Canonical prose:
`docs/DESIGN_SYSTEM.md`, `docs/COMPONENTS.md`, `docs/ACCESSIBILITY.md`.
Never hard-code a hex/px value not present in the tokens; add it to the TOML
and `mod.rs` first (both stay in sync; tests assert it).

## Per-screen visual budgets (hard)
- Max 2 font families per screen (3 only when a Doto display metric ≥28px is used).
- Max 3 font sizes per screen; max 2 weights per screen.
- Doto: weight 400–500 only, size ≥28px only, one hero number per screen.
- At most ONE dot-matrix texture per screen (decorative headers / empty-state glyphs only).
- At most ONE simultaneous red signal per region; consolidate otherwise.
- Dot matrix never for body copy, controls, or data rows.

## Hard Don'ts
- No shadows, no glassmorphism, no gradients — anywhere. Depth = solid tiers
  (background → surface → surface_raised) + 1px hairlines.
- No decorative red. Red (`accent`/`accent_text`/`error`) is a signal only:
  destructive actions, errors, running-status emphasis.
- No red for active/selected controls — active primary buttons use monochrome
  inversion (fill `text_primary`, label `background`/`accent_ink`), while active
  sidebar navigation uses the calmer `surface_raised` fill + `1px` `text_muted`
  border + `text_primary` ink (`surfaces::nav_item_appearance`).
- No inline `Style { ... }` closures inside `src/ui/views/`. All widget styles
  belong in `src/ui/theme/styles.rs`, and all reusable UI primitives (checkbox,
  list row, card button, keycap, geometric icons, modal overlay) belong in
  `src/ui/components/`.
- One view per file under `src/ui/views/`. Never pile multiple unrelated views
  and modals into a catch-all file; split modules once a view grows past ~250–300
  lines.
- No hardcoded sync/status/sample copy in views. Always bind labels to
  `AppState` (`state.sync_status.mode_label`, `state.sync_status.note`, etc.).
- No raw numeric radius or spacing literals (`999.0`, `0.0`, etc.); always use
  `radius::{NONE, SMALL, MEDIUM, PILL}` and `spacing::*` tokens.
- Never use unverified Unicode symbols (`✓`, `✔`, `⌕`, `🔍` are absent from
  bundled `Geist-SemiBold.ttf`); build geometric UI icons/checkboxes from pure
  Iced containers or verified glyphs (`×` is present).
- No radius >20px on cards/panels (`radius::MEDIUM = 20` per `TOKENS.toml` / ADR-0095; the old 8px cap was retired). Controls = `small` (6), chips/switches/pills = `pill` (9999).
- No status conveyed by color alone — always shape glyph + label first.
- Transient notices use the single **`GlobalToast`** (`ToastState` / `views::toast_overlay`, see `docs/DESIGN_SYSTEM.md` §0.11). Do not add duplicate toast systems or auto-dismiss unresolved errors.
- No UI → database/integrations imports. UI never touches DB/network/OS directly:
  UI emits `AppMessage` → `app::update` → services do DB/sync/AI work → state
  updates → UI re-renders. `src/ui` imports only `iced` + `app`.
- No proprietary Nothing typefaces (NDot/NType/Lettera); OFL-1.1 only:
  Geist, Geist Mono, Doto, Newsreader.

## Reference index
1. `references/design-principles.md` — surface tiers, red-as-signal, typography roles, motion, dot-matrix rules.
2. `references/tokens.md` — exact token tables (colors light/dark/extra_dark, `essential_yellow*`, typography, spacing, radius, spring motion, dot-matrix) matching `design/TOKENS.toml` verbatim.
3. `references/components.md` — all Phase 3 components + the idle/running/needs_input/done/error state machine.
4. `references/iced-implementation.md` — concrete Iced 0.14 patterns via `src/ui/theme/mod.rs`; layer-boundary enforcement.
5. `references/review-checklist.md` — actionable visual + light/dark + accessibility review gate.
