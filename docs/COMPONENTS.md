# COMPONENTS.md — reusable Phase 3 component library

Specs for the components to implement in `src/ui/components` (Iced 0.14,
native widgets). All tokens referenced here come from `design/TOKENS.toml`
/ `src/ui/theme/mod.rs`; all components implement the shared state machine
(idle / running / needs_input / done / error — see DESIGN_SYSTEM.md §7).

Common rules: control height >=32px, radius `small`=6 on controls, `pill`
on chips/switches, hover = opacity 0.8 or surface_raised, focus via 2px
`focus_ring`, transitions `motion::MICRO_MS`. No shadows, gradients, or
glassmorphism anywhere.

## Button
Four variants, one geometry (radius 6, padding x=md/y=sm, body 14px ui):
- **primary** — monochrome inversion: fill `text_primary` (light) /
  `text_display`, label `background`/`accent_ink`; label `background`. Not red.
- **secondary** — outlined: transparent surface, 1px `divider_strong`
  border, `text_primary` label; hover → surface_raised.
- **ghost** — no border/fill, `text_secondary` label; hover → opacity 0.8.
- **destructive** — the only red button: `error` label on outlined form;
  confirmation required for irreversible actions.
States: running = spinner + label swap, disabled = opacity 0.5 + no hover,
done/error follow the state machine.

## IconButton
Square 32px, ghost by default, radius 6 (pill for circular close/record).
Icon 16–18px stroke 1.5; always ships with tooltip text + accessible name.
Hover = opacity 0.8 or surface_raised square.

## TextInput
Height 32 (multiline: min 3 lines, grow), background `surface` (insets:
`surface_raised`), 1px `divider_strong` border, radius 6, body 14; label
above in caption 11 `text_secondary`; helper/error line below (error uses
`error`). Focus: 2px `focus_ring` outset. Monospace (Geist Mono) for IDs,
paths, amounts. Paste-safe; Enter submits only when the form declares it.

## Chip / FilterTag
Height 24, radius pill, padding x=sm. Default: hairline `divider_subtle`
outline, `text_secondary`. Selected: monochrome inversion (fill
`text_primary`, label `background`). Removable chips show an icon-button ×.
Filter chips toggle immediately (micro motion); never red.

## ToggleSwitch
Track 36×20 radius pill, 1px `divider_strong` hairline; off = surface,
on = inverted fill `text_primary` with knob `background`. 150ms knob slide.
State also encoded by position + adjacent label ("On/Off" text where the
row allows); never color-only.

## Divider
1px hairline. `divider_subtle` for routine separation inside panels;
`divider_strong` for section boundaries and against hover tiers. Full-width
in lists, inset 16px in sidebar rows. No 2px rules, no colored rules.

## SurfacePanel / Card
Background `surface`, 1px `divider_subtle` hairline, radius `medium`=8 (the
maximum), padding md=16; header row caption/small + body. Nested insets use
`surface_raised`, not shadows. Interactive cards: hover → surface_raised +
cursor pointer; selected → inversion of the header row only.

## StatusIndicator
Dot 8px + label (small 13). Shape+label first: spinner glyph (running),
check (done), alert triangle (error), question/caret (needs_input); color
second (success/warning/error/secondary). Used in headers, list rows,
provider chips.

## SegmentedBar
Horizontal meter on `surface_raised` track, hairline outline, segments in
`text_primary` (fill) with `text_secondary` remainder; optional caption % in
Geist Mono. No gradients; segment boundaries via 1px gaps. For tokens,
latency budgets, progress.

## MetricDisplay
Geist Mono, digits at xl=28 or lg=22, label caption 11 `text_muted`
(uppercase optional). Leading zeros/units muted; change flash uses
`success`/`warning` text once, not a fill. Doto only when the metric is a
hero number at >=28px on a screen with display usage.

## SidebarNavItem
Row 32–36px, indent md=16, icon 16 + label body 14. Idle `text_secondary`;
hover opacity 0.8 / surface_raised; **selected = monochrome inversion or
2px left rule `text_primary`** (chosen per layout, never red); keyboard
focus ring; section headers caption `text_muted`.

## DataRow / ListItem
Height 32–40, two-line max (body primary + small/caption secondary), hairline
`divider_subtle` between rows, hover → surface_raised, click target = whole
row. Trailing slots reserved for StatusIndicator / InlineStatusBadge /
IconButton. Virtualize long lists.

## EmptyState
Centered column: dot-matrix glyph (allowed here) or outline icon, one
editorial 18–22px line (Newsreader), one ghost CTA. Max one matrix per
screen; copy explains what fills the state, not what failed.

## LoadingState
Inline: spinner (Geist Mono bracket glyph or arc) + "Working…" small
`text_secondary`. Initial paint: skeleton rows on surface_raised, no
shimmer gradients. Blocks repeat-trigger (state machine `running`).

## ErrorBanner
Panel: surface_raised background, 1px `error` hairline left border only,
alert icon + message body 14 + optional retry ghost button. Shown inline in
the failing region; auto-dismiss never hides an unresolved error (dismiss
acknowledges; banner reappears on next failure).

## InlineStatusBadge
Small 11 caption chip, radius pill, hairline outline, semantic text color +
shape glyph (✓ / ● / !). Attached to rows and headers to show state without
toast spam. **No toast component**: transient notices are inline badges or
the footer status line only.

## Composition notes
- Every interactive component exposes accessible names and focus order.
- Red count rule: ≤1 simultaneous red signal per region.
- New components must add specs here + tokens usage before implementation;
  no one-off colors or off-scale sizes.
