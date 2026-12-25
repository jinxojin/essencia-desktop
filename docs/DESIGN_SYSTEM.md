# DESIGN_SYSTEM.md — Essencia visual language

Native visual system for Essencia, built directly in Iced 0.14 widgets.
Not a web port: no HTML/CSS/JS anywhere. The inspiration is Nothing's
design language (monochrome depth, restrained red signal, dot-matrix
texture); it is referenced as concepts only — zero code or assets from
NThing-UI, vibe-nothing-ui-design, or any Nothing product are reused, and no
proprietary NDot/NType/Lettera typefaces are bundled (see
THIRD_PARTY_NOTICES.md).

Source of truth: `design/TOKENS.toml`, mirrored in `src/ui/theme/mod.rs`.
Both must stay in sync.

## 0. Hard rules — enforce these mechanically in every UI pass

Violation of any rule below is a bug, not a taste decision. Each rule is
checkable by grep/inspection alone.

1. **Execute budget.** `ButtonVariant::Execute` (Essential Yellow fill) is
   the single strongest action on a screen: **max 1 per screen, per modal,
   per inspector region**. Reserved for primary capture ("Capture"),
   AI-proceed ("Process with AI", "Run"), and one irreversible-forward
   action ("Download model"). DO use monochrome `Primary` for routine
   saves/creates/edits/exports/downloads of non-AI artifacts, and
   `Secondary`/`Ghost` for alternates. DON'T make every primary button
   Execute; two yellow fills in one region means one of them is wrong.
2. **Doto budget.** `DISPLAY_FONT` (Doto) is for hero headlines and hero
   metrics **at >=28px only** (token `xl=28` or `display=36`), weight 400–500,
   max one per screen. NEVER render Doto at 18–22px (`md`/`lg`).
   View/inspector/modal/lightbox titles use `UI_FONT_SEMIBOLD`
   (titles `md=18`, panel headers `body=14`). An 18–22px `DISPLAY_FONT`
   text is a violation.
3. **Per-screen font budget.** Max 2 families (3 only when the Doto metric
   is present), max 3 sizes, max 2 weights. An inspector region using all
   four families or >3 sizes must be split or demoted to `ui`.
4. **4px spacing grid.** All gaps/padding/widths come from `spacing::*`
   tokens (xs=4 … xxxl=64) or are multiples of 4 justified as layout
   (`Length::Fill`, `FillPortion`). No raw odd literals (`spacing(2)`,
   `gap 2px`, magic widths). Stroke exceptions: 1px hairlines, 2px
   focus-ring outset, 2px dot-matrix dots — strokes are not spacing.
5. **Zero inline Style closures.** No `container(...).style(|theme, ...| ...)`
   and no hand-rolled `button(...).style(...)` in views. Every visual comes
   from `styles::*`, a `ButtonVariant::style_fn`, or a component helper. A
   new look is added to `src/ui/theme/styles.rs` first, then reused.
   Build controls with `components::controls::{action_button, icon_button,
   chip, clickable_chip, ...}` — never raw `iced::widget::button`.
6. **Section labels.** `section_label` copy is 1–3 plain words
   ("LOCAL AI", "STORAGE"). NO tech jargon ("SQLITE + FTS5" as a label
   belongs in body copy), NO hardcoded model names ("QWEN 3.5 2B" — the
   model identity comes from runtime config, not label text).
7. **No dev-only panels in production views.** Load-state previews,
   simulated failures, and showcase fixtures live only in
   `examples/design_showcase.rs` (and the Settings About tab by explicit
   design). Production views render real state or the honest EmptyState.
8. **One sync-status statement per screen.** `state.sync_status.mode_label`
   (`LOCAL · OFFLINE`) lives in the Sidebar brand header only; view heroes,
   sublines, and section headers must never duplicate it. Empty sections use the shared `empty_state` primitive —
   full-width centered container, `spacing::LG` vertical / `spacing::MD`
   horizontal token padding — never a hand-rolled left-aligned placeholder.
9. **Narrow-panel stacking.** In the 340px Detail Inspector (and any panel
   narrower than ~300px inner width), a title-plus-metadata pair stacks the
   metadata BELOW the title in a `Column` — never side-by-side in one Row.
   Every wrapping text carries `width(Length::Fill)`; multi-chip rows use
   `wrap()` with `spacing::XS` in both directions. A narrow panel never
   hosts a 3-item horizontal row. Recording strips and audio players are
   two-row stacks: controls + readout on Row 1, meter/slider full-width on
   Row 2.

10. **Form panels.** In Settings form panels (Local AI and friends): every
    key-value row (`meta_pair`) gives BOTH halves `width(Length::Fill)` so
    long MONO values wrap inside their own half — a value may never collide
    with or clip against its label. Selectable options are chips in a
    `.wrap()`ed row at `spacing::SM`; multi-button action rows also
    `.wrap()`. PickList dropdowns carry `padding([spacing::SM,
    spacing::MD])` plus `pick_list_style`/`pick_list_menu_style`; option
    labels are clean copy (no raw CLI flags like `-ngl` — those belong in
    MONO status readouts only). Body/description text is UI_FONT at
    `typography::SMALL`; `CAPTION` sizes are reserved for MONO data lines
    and section labels.

11. **One global toast.** Transient notices use the single floating toast
    (`state.toast` → `views::toast_overlay`): one message, one slot, pinned
    bottom-right above every tab, modal, and lightbox. Info toasts expire on
    their own (`TOAST_INFO_MS`); **error toasts stay pinned until dismissed**
    and always carry a Copy action. Views never spawn their own toast, stack
    two, or replace a pinned error with a newer info line.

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

## 2. Red signal and Essential Yellow — role-scoped fills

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

Budget (see §0.1): at most one yellow Execute fill per screen/modal/region.
The AI badge/dot on yellow surface is not the CTA fill and does not consume
the budget, but a region with a yellow badge **and** a yellow Execute
button must demote the button to Primary.

## 3. Typography — roles and per-screen budget

Role-based families (SIL OFL-1.1; bundled):

- `ui` = Geist (`UI_FONT`) — body, labels, controls
- `ui` emphasis = Geist Semibold (`UI_FONT_SEMIBOLD`) — titles, buttons,
  emphasized body; same family, counts as the `ui` family
- `mono` = Geist Mono (`MONO_FONT`) — data, IDs, timestamps, due labels,
  metrics, dot-matrix output
- `display` = Doto (`DISPLAY_FONT`) — hero headline/metric only, weight
  400–500, **>=28px only**; never on 18–22px titles (§0.2)
- `editorial` = Newsreader (`EDITORIAL_FONT`) — long-form reading,
  onboarding prose only

Desktop scale: display=36, xl=28, lg=22, md=18, body=14, small=13,
caption=11. Line heights: heading 1.2, body 1.5.

**Budget per screen: max 2 families (3 only when the Doto display metric is
used), max 3 sizes, max 2 weights.** Screens that exceed the budget must be
split or demoted to the ui family.

Row typography is unified across views: row/entry **titles use
`UI_FONT` `body=14`**, row **metadata (time, due, IDs, source labels) uses
`MONO_FONT` `caption=11` `text_muted`** — same in For You, Library, and
the Inspector. Do not style one view's rows with `UI_FONT_SEMIBOLD small`
and another's with `MONO caption`.

## 4. Spacing & radius

4px-based scale: xs=4, sm=8, smd=12, md=16, mlg=20, lg=24, xl=32, xxl=48,
xxxl=64. Every gap/padding is a `spacing::*` token — no raw literals
(§0.4). Radius: `none`=0, `small`=6 (controls), `medium`=20 (cards/panels —
**the maximum**; the earlier 8px card cap is retired), `pill`=9999
(switches, chips, filter tags, pills). `radius.medium = 20` is the canonical
both-platform value (mobile ADR-0095 "canonical radius 20"; desktop
`design/TOKENS.toml` + `src/ui/theme/mod.rs` mirror it): buttons, inputs, and
keycaps stay at `small`=6, only surfaces take the 20px round. Dense desktop
layouts favor sm/md gutters over generous padding.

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
- Signal density: ≤1 red element and ≤1 yellow Execute fill per region;
  a screen exceeding either must consolidate.
- Icons are the bundled monochrome stroke SVGs (`assets/icons/`, embedded
  via `include_bytes!`) re-tinted through `styles::svg_icon_style` — never
  font glyph characters the bundled fonts cannot render.
- Keyboard: the six in-app hotkeys (Essential Key tap/hold, Long Voice,
  Paste into Quick Capture, Search, Sidebar cycle, Settings) are
  **user-customisable** — Settings → Hotkeys click-to-rebind with
  app-core validation (Ctrl/Cmd or Alt required; `Esc` and plain
  `Ctrl+1–9` reserved; duplicate combos rejected with conflict copy),
  persisted in the SQLite `hotkey_bindings` settings row. `Ctrl+1–N`
  workspace navigation stays dynamic against the canonical sidebar list
  and is never rebindable; `Esc` stays the universal overlay/rebind cancel;
  compositor global shortcuts use the interactive `GlobalShortcutsCard`
  (ADR-0007: native `global-hotkey`, XDG portal, and compositor IPC `--trigger`
  fallback).
- The clipboard suggestion banner is one shared primitive rendered as a
  floating bottom-center shell overlay (`clipboard_overlay`) — views never
  hand-roll their own clipboard chrome or shift layout inline, and the
  Library filter pills scroll horizontally in a dedicated viewport instead
  of wrapping.
- Transient feedback is the single global floating toast (rule 11); Settings
  → Peer Sync reports direct device-to-device state only (pairing code, QR,
  paired devices, sync counts, LAN firewall), never cloud-sync status.
- Mobile-only token `widgetSurface` (#1B1B1B, mobile ADR-0097) is scoped to
  launcher widgets and has **no desktop token or counterpart**; desktop keeps
  its three-tier surface scale.

Component specs live in docs/COMPONENTS.md.
