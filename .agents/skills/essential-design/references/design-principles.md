# Design principles — Essencia

Nothing-inspired monochrome depth, adapted to native Iced 0.14 desktop UI.
Concepts only: zero code/assets from any Nothing product or web port; no
HTML/CSS/JS; OFL fonts only (Geist, Geist Mono, Doto, Newsreader).

## 1. Depth = solid tiers + hairlines, never effects
| Tier | Light | Dark | Extra Dark (OLED) | Use |
|---|---|---|---|---|
| background | #F2F2F2 | #111111 | #000000 | window fill |
| surface | #FFFFFF | #1A1A1A | #0E0E0E | panels, cards |
| surface_raised | #EAEAEA | #242424 | #171717 | hover, insets, selected-row backing |

Separation is 1px hairlines: `divider_subtle` (#E2E2E2 / #2A2A2A / #222222) for routine
rules, `divider_strong` (#CCCCCC / #3D3D3D / #333333) for emphasis. A widget that needs
a shadow to read as raised is a tier-assignment bug. Zero drop shadows, zero
glassmorphism, zero gradients.

Text tiers: `text_display` (headlines), `text_primary` (default),
`text_secondary` (supporting), `text_muted` (metadata, captions).

## 2. Red is a signal, never decoration
`accent` #D71921 (both modes) + mode-local red text `accent_text`
(#C2141C light / #FF4438 dark): destructive actions, errors, running-status
emphasis only. Active/selected controls use monochrome inversion —
text/background swap (`text_primary` fill, `background`/`accent_ink` label).
≤1 simultaneous red element per region; consolidate. Red text is never the
sole text color on light backgrounds.

## 3. Typography roles + budget
- ui = Geist (body, labels, controls); mono = Geist Mono (data, IDs,
  metrics, dot-matrix output); display = Doto (hero metric, ≥28px, w400–500);
  editorial = Newsreader (long-form, onboarding prose).
- Scale (px): display 36, xl 28, lg 22, md 18, body 14, small 13, caption 11.
  Line heights: heading 1.2, body 1.5.
- Budget per screen: ≤2 families (3 only with a Doto metric), ≤3 sizes, ≤2
  weights. Screens exceeding the budget are split or demoted to Geist.

## 4. Spacing & radius
4px-based: xs 4, sm 8, smd 12, md 16, mlg 20, lg 24, xl 32, xxl 48, xxxl 64.
Radius: none 0, small 6 (controls), medium 20 (cards/panels — canonical since ADR-0095; old 8px cap retired),
pill 9999 (switches, chips, filter tags). Dense desktop beats
generous padding: prefer sm/md gutters.

## 5. Motion
micro 150ms (state flips, hover), transition 250ms (panel/modal).
`spring = true` with damped-spring presets (`snappy`, `drawer`, `modal`) for
drawers, inspector, modals, and micro-controls. Hover feedback = opacity 0.8 or
switch to `surface_raised` — nothing more. Respect reduced-motion by collapsing
durations and springs to instant 0ms snaps.

## 6. Dot-matrix discipline (signature texture, sparingly)
2px dots on a 4px grid, only `text_muted` / `divider_strong` / `accent` at
≥3:1 contrast. Allowed: decorative headers, empty-state glyphs. Never: body
copy, controls, data rows. Max one matrix per screen — an accent, not a theme.

## 7. Desktop adaptations
Pointer targets ≥32px tall; keyboard focus always visible via `focus_ring`
(#2563EB light / #3B82F6 dark), 2px outset. Body 14px, rows 32–40px, sidebar
indent md=16. Every screen must work in both light and dark palettes.
