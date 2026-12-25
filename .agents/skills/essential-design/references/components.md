# Components — Phase 3 library (spec: docs/COMPONENTS.md)

Implement in `src/ui/components` as Iced 0.14 native widgets. Common rules:
control height ≥32px; radius 6 on controls, pill on chips/switches; hover =
opacity 0.8 or surface_raised; focus = 2px `focus_ring`; transitions
`motion::MICRO_MS`; no shadows/gradients/glassmorphism; no one-off colors or
off-scale sizes (add tokens to TOML+mod.rs first). Every component implements
the shared state machine below.

## Shared state machine (idle / running / needs_input / done / error)
Shape + label FIRST, color second (color-blind-safe). Color-blind-safe cues:
| State | Shape/label cue | Color cue |
|---|---|---|
| idle | default label, enabled | surface/background tiers |
| running | spinner glyph + "Working…" label | text_secondary |
| needs_input | prompt label + inverted control | focus_ring on the input |
| done | check glyph + result label | success |
| error | icon + explicit message | error / warning |

Transitions: idle → running → done | error; running → needs_input when a
decision is required; error retries return to running. Status never relies
on hue alone; `running` blocks repeat-trigger.

## Button — 4 variants, one geometry (radius 6, padding x=md/y=sm, 14px ui)
- primary: monochrome inversion — fill `text_primary` (light) / `text_display`,
  label `background`/`accent_ink`. NOT red.
- secondary: outlined — transparent surface, 1px `divider_strong` border,
  `text_primary` label; hover → surface_raised.
- ghost: no border/fill, `text_secondary` label; hover → opacity 0.8.
- destructive: the only red button — `error` label, outlined form; require
  confirmation for irreversible actions.
States: running = spinner + label swap; disabled = opacity 0.5 + no hover;
done/error follow the state machine.

## IconButton
Square 32px, ghost default, radius 6 (pill for circular close/record). Icon
16–18px stroke 1.5. Always ships tooltip text + accessible name. Hover =
opacity 0.8 or surface_raised square.

## TextInput
Height 32 (multiline min 3 lines, grows); bg `surface` (insets
`surface_raised`); 1px `divider_strong` border; radius 6; body 14. Label
above: caption 11 `text_secondary`. Helper/error line below (error color
`error`). Focus: 2px `focus_ring` outset. Geist Mono for IDs/paths/amounts.
Paste-safe; Enter submits only when the form declares it.

## Chip / FilterTag
Height 24, pill, padding x=sm. Default: hairline `divider_subtle` outline,
`text_secondary`. Selected: monochrome inversion (fill `text_primary`, label
`background`). Removable chips: icon-button ×. Toggles immediately (micro);
never red.

## ToggleSwitch
Track 36×20 pill, 1px `divider_strong` hairline; off = surface; on = inverted
fill `text_primary` with knob `background`; 150ms knob slide. State also via
position + "On/Off" label; never color-only.

## Divider
1px hairline only. `divider_subtle` inside panels; `divider_strong` for
section boundaries / against hover tiers. Full-width in lists, inset 16px in
sidebar rows. No 2px rules, no colored rules.

## SurfacePanel / Card
Bg `surface`, 1px `divider_subtle` hairline, radius 20 (`radius::MEDIUM`), padding 16;
header row caption/small + body. Nested insets = `surface_raised`, not
shadows. Interactive: hover → surface_raised + pointer; selected → inversion
of header row only.

## StatusIndicator
Dot 8px + label 13. Shape+label first: spinner (running), check (done),
alert triangle (error), question/caret (needs_input); color second
(success/warning/error/secondary). Headers, list rows, provider chips.

## SegmentedBar
Meter on `surface_raised` track, hairline outline; segments `text_primary`
fill, `text_secondary` remainder; optional % caption in Geist Mono. No
gradients; 1px gaps between segments. Tokens/latency/progress.

## MetricDisplay
Geist Mono; digits xl 28 or lg 22; label caption 11 `text_muted` (uppercase
optional). Leading zeros/units muted; change flash = `success`/`warning`
text once, not a fill. Doto only for a hero metric ≥28px on a screen already
using display usage.

## SidebarNavItem
Row 32–36px, indent 16, icon 16 + label 14. Idle `text_secondary`; hover
opacity 0.8 / surface_raised; selected = monochrome inversion or 2px left
rule `text_primary` (per layout, never red); keyboard focus ring; section
headers caption `text_muted`.

## DataRow / ListItem
Height 32–40, two-line max (body primary + small/caption secondary), hairline
`divider_subtle` between rows, hover → surface_raised, whole row is the click
target. Trailing slots reserved for StatusIndicator / InlineStatusBadge /
IconButton. Virtualize long lists.

## EmptyState
Centered column: dot-matrix glyph (allowed here) or outline icon, one
editorial 18–22px Newsreader line, one ghost CTA. Max one matrix per screen;
copy explains what fills the state, not what failed.

## LoadingState
Inline: spinner (Geist Mono bracket glyph or arc) + "Working…" small
`text_secondary`. Initial paint: skeleton rows on surface_raised, no shimmer.
Blocks repeat-trigger (state `running`).

## ErrorBanner
Panel: `surface_raised` bg, 1px `error` hairline LEFT border only, alert
icon + message body 14 + optional retry ghost button. Inline in the failing
region; auto-dismiss never hides an unresolved error (dismiss acknowledges;
banner reappears on next failure).

## InlineStatusBadge
Caption 11 chip, pill, hairline outline, semantic text color + shape glyph
(shape first, color second). Rows and headers for inline state.

## GlobalToast (`views::toast_overlay`)
Single shell-level transient toast (`ToastState`) for brief action feedback
and due-task reminders (see `docs/DESIGN_SYSTEM.md` §0.11). Auto-dismiss never
hides an unresolved error; persistent errors stay in `ErrorBanner`.

## Composition rules
Every interactive component exposes accessible names and logical focus
order. ≤1 simultaneous red signal per region. New components: add spec to
docs/COMPONENTS.md + token usage BEFORE implementing.
