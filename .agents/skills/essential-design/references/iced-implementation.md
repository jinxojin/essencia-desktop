# Iced 0.14 implementation patterns

All styling flows through `src/ui/theme/mod.rs`; never inline raw hex values.

## Theme plumbing
```rust
use crate::app::ThemeMode;
use crate::ui::theme::{motion, radius, spacing, theme_for, tokens_for, typography};
// App entry: theme is a closure over app state —
// iced::Application / Program builds Theme via theme_for(mode).
let theme = theme_for(mode); // Theme::custom("Open Essential Light|Dark", palette)
```
`palette_for` maps: background ← background, text ← text_primary, primary ←
accent (signal), success/warning/danger ← semantic tokens. Read non-palette
tokens via `tokens_for(mode)`: `parse_hex(tokens.surface_raised)` etc.
`parse_hex` panics on malformed hex — tokens are compile-time constants.

## Colors & tiers
```rust
let t = tokens_for(mode);
let c = |hex: &'static str| parse_hex(hex); // returns iced::Color
container().background(c(t.surface));           // panels/cards
container().background(c(t.surface_raised));    // hover, insets, selection backing
Rule::width(1).color(c(t.divider_subtle));      // hairlines (never 2px, never colored)
```
Depth = tiers + 1px `Rule`/container borders. NEVER a shadow, gradient, or
translucent-blend "glass" — Iced has no shadows, so any request for one is a
tier-assignment bug; fix the tier instead.

## Active state = monochrome inversion
```rust
button(label).style(
    Theme::custom("", Palette { background: c(t.text_primary), text: c(t.accent_ink),
        ..palette_for(mode) }),  // or a per-widget style fn
)
```
Selected chips/nav items/switch "on": fill `text_primary`, label
`background`/`accent_ink`. Reserve red for destructive/error only
(palette `danger` = error token; `error` label on outlined destructive button).

## Hover & focus
Hover = `Element::opacity(motion::HOVER_OPACITY)` (0.8) or swap background to
`surface_raised`; disabled = opacity 0.5. Keep iced's built-in focus states
visible (ACCESSIBILITY.md: never suppress); custom focus = 2px outset ring in
`focus_ring`.

## Typography
```rust
text("…", 14 /* typography::BODY */).size(typography::BODY) // 36/28/22/18/14/13/11 only
```
Geist for UI, Geist Mono for data/IDs/metrics/dot output, Newsreader for
onboarding prose, Doto only ≥28px weight 400–500 (Phase 3 bundles fonts via
`application::load_fonts`). Respect per-screen budgets (≤2 families, ≤3 sizes,
≤2 weights); split or demote to Geist when exceeded.

## Spacing / radius / motion
```rust
column().spacing(spacing::MD)                 // 4..64 scale only
container().padding([spacing::SM, spacing::MD]).border_radius(radius::SMALL) // controls 6
container().border_radius(radius::MEDIUM)     // cards 8 — maximum
pill widgets: border_radius(radius::PILL)
```
Motion durations 150/250ms, linear/ease-out; collapse to 0 for reduced motion.
Control heights ≥32px (`container().height(32)` minimum on interactive rows).

## Dot matrix
Render as tiny 2px dots spaced 4px (a grid of small `Rule`s/circles or a
Canvas) in `text_muted`/`divider_strong`/`accent` at ≥3:1. Decorative headers
and empty-state glyphs ONLY; max one per screen; never body/controls/data.

## Layer rule — UI != DB/MCP (binding, tests/boundaries.rs)
`src/ui` imports ONLY `iced` + `app`. UI never touches database/integrations.
Pattern: UI emits `AppMessage` → `app::update` → `src/services` performs
DB/MCP work asynchronously → result messages update state → UI re-renders.
The UI never learns how data was fetched. Do not add `sqlx`/`rmcp`/`keyring`
types to UI signatures or component props.

## New components
Follow docs/COMPONENTS.md specs exactly; the five-state machine lives in
state enums, not ad-hoc bools (`running` blocks repeat-trigger). Ship with
accessible names; test via `tests/boundaries.rs` staying green. No one-off
colors: extend `design/TOKENS.toml` + `src/ui/theme/mod.rs` together first.
