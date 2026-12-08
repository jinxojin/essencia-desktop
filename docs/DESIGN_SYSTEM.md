# DESIGN_SYSTEM.md — Open Essential visual language

Native visual system for Open Essential, built directly in Iced 0.14 widgets.
Not a web port: no HTML/CSS/JS anywhere. The inspiration is Nothing's
design language (monochrome depth, restrained red signal, dot-matrix
texture); it is referenced as concepts only — zero code or assets from
NThing-UI, vibe-nothing-ui-design, or any Nothing product are reused, and no
proprietary NDot/NType/Lettera typefaces are bundled (see
THIRD_PARTY_NOTICES.md).

Source of truth: `design/TOKENS.toml`, mirrored in `src/ui/theme/mod.rs`.
Both must stay in sync.

## 1. Color — solid surface tiers, hairlines, no effects

Three full palettes — Light, Dark, Extra Dark (OLED) — share token names;
every screen must work in all three. The theme cycles Light → Dark →
Extra Dark → Light. Dark uses Nothing's layered neutral grays; Extra Dark
is the pure-black OLED nested tier. Depth comes from **solid tiers**, never
elevation effects:

| Tier | Light | Dark | Extra Dark | Use |
|---|---|---|---|---|
| background | #F2F2F2 | #111111 | #000000 | window fill |
| surface | #FFFFFF | #1A1A1A | #0E0E0E | panels, cards |
| surface_raised | #EAEAEA | #242424 | #171717 | hover, insets, selected-row backing |

Separation is 1px hairlines (`divider_subtle` for routine rules,
`divider_strong` for emphasis). **Zero drop shadows, zero glassmorphism,
zero gradients** — any widget needing a shadow to read as raised is a bug in
its tier assignment. Text tiers: `text_display` (headlines), `text_primary`
(default), `text_secondary` (supporting), `text_muted` (metadata, captions).

## 2. Red as a signal, not decoration

`accent` (#D71921) and its mode-local text variants (`accent_text`:
#C2141C light / #FF4438 dark) carry meaning only: destructive actions,
errors, running-status emphasis. **Active/selected controls use monochrome
inversion** — text/background swap (e.g. `text_primary` fill with
`background` or `accent_ink` label) — never a decorative red fill. Semantic
colors (`success`, `warning`, `error`) and `focus_ring` (#2563EB light /
#3B82F6 dark) are fixed tokens; contrast pairings must meet WCAG AA per
docs/ACCESSIBILITY.md.

Essential Yellow is the **execution** color, separate from red: the
`execute` button variant and "proceed/next" actions fill `essential_yellow`
(#F5C400 light / #FFD400 dark & extra dark) with `essential_yellow_ink`
(#111111) labels, and AI-processing affordances (the AI badge and dot) ride
on `essential_yellow_surface` with `essential_yellow_text` labels — darkened
to #7A5900 in light mode so 11px labels pass WCAG AA on #FDF6D8 (see
docs/ACCESSIBILITY.md). Yellow never signals destruction or error.

## 3. Typography — roles and per-screen budget

Role-based families (SIL OFL-1.1; bundled in Phase 3):

- `ui` = Geist — body, labels, controls
- `mono` = Geist Mono — data, IDs, metrics, dot-matrix output
- `display` = Doto — headline metric only, weight 400–500, **>=28px only**
- `editorial` = Newsreader — long-form reading, onboarding prose

Desktop scale: display=36, xl=28, lg=22, md=18, body=14, small=13,
caption=11. Line heights: heading 1.2, body 1.5.

**Budget per screen: max 2 families (3 only when the Doto display metric is
used), max 3 sizes, max 2 weights.** Screens that exceed the budget must be
split or demoted to the ui family.

## 4. Spacing & radius

4px-based scale: xs=4, sm=8, smd=12, md=16, mlg=20, lg=24, xl=32, xxl=48,
xxxl=64. Radius: `none`=0, `small`=6 (controls), `medium`=8 (cards/panels —
**the maximum; no 16px cards**), `pill`=9999 (switches, chips, filter tags,
pills). Dense desktop layouts favor sm/md gutters over generous padding.

## 5. Motion

micro_ms=150 (state flips, hover), transition_ms=250 (panel/modal changes).
Hover feedback is **opacity 0.8 or a switch to surface_raised** — nothing
more. Motion is **spring-driven** (`spring = true`): drawers, the detail
inspector, modals, and micro-controls animate with damped-spring presets,
each underdamped (damping ratio ζ = damping / (2·√(stiffness·mass)) < 1) for
a playful overshoot-and-settle feel:

| Preset | stiffness | damping | mass | settle_epsilon | velocity_epsilon | ζ |
|---|---|---|---|---|---|---|
| snappy | 520 | 28 | 1.0 | 0.001 | 0.005 | ≈0.61 |
| drawer | 380 | 30 | 1.0 | 0.001 | 0.005 | ≈0.77 |
| modal | 440 | 29 | 1.0 | 0.001 | 0.005 | ≈0.69 |

`snappy` drives micro-controls (chips, switches, buttons), `drawer` drives
sidebar/drawer slides, `modal` drives Quick Capture/Search dialogs and the
detail inspector. A spring settles once its distance to target falls under
`settle_epsilon` and its velocity under `velocity_epsilon`. When the user's
reduced-motion preference is on (AppState `reduced_motion`), every spring
collapses to an instant 0ms snap — no overshoot, no easing. Shadows,
glassmorphism, and gradients remain false everywhere.

## 6. Dot-matrix discipline

The signature texture: 2px dots on a 4px grid, rendered only in
`text_muted`, `divider_strong`, or `accent` at >=3:1 contrast. Allowed in
decorative headers and empty-state glyphs. **Never** for body copy,
controls, or data rows. It is an accent, not a theme: at most one matrix per
screen.

## 7. Shared component state machine

Every actionable/async component uses the same five states, communicated
**shape + label first, color second** (color-blind-safe):

| State | Shape/label cue | Color cue |
|---|---|---|
| idle | default label, enabled | surface/background tiers |
| running | spinner glyph + "Working…" label | text_secondary |
| needs_input | prompt label + inverted control | focus_ring on the input |
| done | check glyph + result label | success |
| error | icon + explicit message | error / warning |

Transitions: idle → running → done | error; running → needs_input when a
decision is required; error retries return to running. Status indicators
never rely on hue alone.

## 8. Desktop adaptations

- Solid surface tiers + 1px hairlines replace mobile elevation.
- Pointer targets >=32px tall; keyboard focus always visible via
  `focus_ring`, 2px outset.
- Density: body 14px, rows 32–40px; sidebar navigation uses `md` indent.
- Red signals are rare on purpose: a screen with more than one simultaneous
  red element should consolidate them.

Component specs live in docs/COMPONENTS.md.
