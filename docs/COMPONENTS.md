# COMPONENTS.md — Open Essential component library

Specs for the implemented library in `src/ui/components` (Iced 0.14, native
widgets) and the shared view helpers in `src/ui/views/mod.rs`. All tokens
come from `design/TOKENS.toml` / `src/ui/theme/mod.rs`; all components
implement the shared state machine (idle / running / needs_input / done /
error — see DESIGN_SYSTEM.md §7).

Build-from-helpers rule (DESIGN_SYSTEM.md §0.5): controls are constructed
with `components::controls::{action_button, icon_button, chip,
clickable_chip, ...}` and `styles::*` / `surface_panel` /
`surface_raised_panel`. **Never** hand-roll `iced::widget::button` with a
custom style closure or `container(...).style(|theme, ...| ...)` in a view —
add the style to `src/ui/theme/styles.rs` and reuse it.

Common rules: control height >=32px, radius `small`=6 on controls, `pill`
on chips/switches, hover = opacity 0.8 or surface_raised, focus via 2px
`focus_ring`, gaps/padding from `spacing::*` tokens only (4px grid, no raw
2px literals), transitions `motion::MICRO_MS`. No shadows, gradients, or
glassmorphism anywhere.

## Button

Five variants, one geometry (radius 6, padding y=sm/x=mlg, label body 14
`UI_FONT_SEMIBOLD`). Always construct via `action_button(mode, variant,
label, on_press)`; `None` press renders disabled.

| Variant | Look | Use | Don't use for |
|---|---|---|---|
| **Primary** | monochrome inversion: fill `text_primary`, label `background` | routine affirmative actions: save, create, edit, export, close-a-form | anything that would put two strong fills in one region |
| **Execute** | Essential Yellow fill `essential_yellow`, label `essential_yellow_ink` | **max 1 per screen/modal/region** — the single primary capture / AI-proceed / forward action ("Capture", "Process with AI", "Download model") | routine saves, creates, downloads of non-AI artifacts, settings apply, modal cancel paths |
| **Secondary** | outlined: transparent surface, 1px `divider_strong`, `text_primary` label; hover → surface_raised | alternates paired with Primary/Execute, low-commitment actions | competing with the region's Execute fill |
| **Ghost** | no border/fill, `text_secondary` label; hover → opacity 0.8 | close/dismiss (×), cancel, row affordances, copy | affirmative primary actions |
| **Destructive** | the only red button: `error` label on outlined form | irreversible actions, confirmation required | routine delete of recoverable items (use Ghost + confirm row), decoration |

DO: `action_button(mode, ButtonVariant::Primary, "Save", …)` for a settings
save; exactly one `ButtonVariant::Execute` per screen ("Process with AI").
DON'T: `ButtonVariant::Execute` on every primary button; two yellow fills
side by side; red for anything but destruction/error. States: running =
spinner + label swap, disabled = opacity 0.5 + no hover, done/error follow
the state machine.

## IconButton

Square 32px via `icon_button(mode, variant, glyph, tooltip, on_press)`,
ghost by default, radius 6 (pill for circular close/record). Icon 16–18px
stroke 1.5; always ships with tooltip text + accessible name. Hover =
opacity 0.8 or surface_raised square.

## TextInput

Height 32 (multiline: min 3 lines, grow), background `surface` (insets:
`surface_raised`), 1px `divider_strong` border, radius 6, body 14; label
above in caption 11 `text_secondary`; helper/error line below (error uses
`error`). Focus: 2px `focus_ring` outset. Monospace (Geist Mono) for IDs,
paths, amounts. Paste-safe; Enter submits only when the form declares it.

## Chip / TagChip / FilterTag

Height 24, radius pill, padding x=md, label small 13 `UI_FONT_SEMIBOLD`.
Built with `chip()` (non-interactive) / `clickable_chip()` (pressable).
Default: hairline `divider_subtle` outline, `text_secondary`. Selected:
monochrome inversion (fill `text_primary`, label `background`). Removable
chips show an icon-button ×. Filter chips toggle immediately (micro
motion); **never red**. Tag chips in the Inspector render `#tag` and click
through to Spotlight Search prefilled with the tag; empty tag lists render
nothing, not an empty panel.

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

Background `surface` (`surface_panel`), 1px `divider_subtle` hairline,
radius `medium`=8 (the maximum), padding md=16; header row caption/small +
body. Insets use `surface_raised` (`surface_raised_panel`), not shadows.
Interactive cards: hover → surface_raised + cursor pointer; selected →
inversion of the header row only.

## StatusIndicator

Dot 8px + label (small 13). Shape+label first: spinner glyph (running),
check (done), alert triangle (error), question/caret (needs_input); color
second (success/warning/error/secondary). Used in headers, list rows,
provider chips.

## SegmentedBar

Horizontal meter on `surface_raised` track, hairline outline, segments in
`text_primary` (fill) with `text_secondary` remainder; optional caption %
in Geist Mono. No gradients; segment boundaries via 1px gaps. For tokens,
latency budgets, progress. The model-download bar is the one
Essential-Yellow exception: token-styled track + fill via `FillPortion`,
zero inline styles (`styles::download_progress_*_style`).

## MetricDisplay

Geist Mono, digits at xl=28 or lg=22, label caption 11 `text_muted`
(uppercase optional). Leading zeros/units muted; change flash uses
`success`/`warning` text once, not a fill. Doto only when the metric is a
hero number at >=28px on a screen with display usage — never at 18–22px
(DESIGN_SYSTEM §0.2).

## SidebarNavItem

Row 32–36px, indent md=16, icon 16 + label body 14. Idle `text_secondary`;
hover opacity 0.8 / surface_raised; **selected = monochrome inversion or
2px left rule `text_primary`** (chosen per layout, never red); keyboard
focus ring; section headers caption `text_muted`.

## DataRow / Task & Schedule Rows

Unified typography and padding for For You, Library, and Inspector rows —
one shared composition, no per-view drift:

- Height 32–40px, two-line max, slot gaps `sm=8`, click target = whole row,
  hover → surface_raised, hairline `divider_subtle` between rows.
- **Title: `UI_FONT` body 14 `text_primary`** (`UI_FONT_SEMIBOLD` allowed
  for the emphasized title variant only).
- **Metadata (time, due, source, IDs): `MONO_FONT` caption 11
  `text_muted`**, right-aligned in a fixed slot that is a multiple of 4px
  (or `FillPortion`); overdue due text may use `warning`/`error` text.
- Trailing slots reserved for StatusIndicator / InlineStatusBadge /
  IconButton (Ghost ×). Virtualize long lists.

Do not mix `UI_FONT small semibold` times in one view with `MONO caption`
times in another; pick the spec above and share the row helper.

## EmptyState

Centered column: dot-matrix glyph (allowed here) or outline icon, one
editorial 18–22px line (Newsreader), one ghost CTA. Max one matrix per
screen; copy explains what fills the state, not what failed.

## LoadingState

Inline: spinner (Geist Mono bracket glyph or arc) + "Working…" small
`text_secondary`. Initial paint: skeleton rows on surface_raised, no
shimmer gradients. Blocks repeat-trigger (state machine `running`).
Dev load-state preview panels are showcase-only (examples/design_showcase.rs),
never in production views.

## ErrorBanner / CopyableErrorBanner

Panel (`error_banner_style`): surface_raised background, 1px `error`
hairline left border only, alert icon + message body 14 + optional retry
ghost button. Shown inline in the failing region; auto-dismiss never hides
an unresolved error (dismiss acknowledges; banner reappears on next
failure). **CopyableErrorBanner** (`copyable_error_banner`) is the standard
production banner: same panel, message `UI_FONT_SEMIBOLD` body, plus a
compact Ghost "Copy" button (caption, padding xs/sm) sending
`AppMessage::CopyToClipboard`. View error states use the copyable variant;
plain `error_banner` stays for callers/tests without the copy affordance.

## InlineStatusBadge

Small 11 caption chip, radius pill, hairline outline, semantic text color +
shape glyph (✓ / ● / !). Attached to rows and headers to show state without
toast spam. **No toast component**: transient notices are inline badges or
the footer status line only.

## DrillDownSettings

Mobile-style drill-down settings: one tab per screen from `SettingsTab::ALL`
(Appearance, Local AI, Hotkeys, Storage, Integrations, About), never a long
scroll of stacked sections. Anatomy: back header (Ghost back button + tab
name `UI_FONT_SEMIBOLD` md=18), tab rows body 14 semibold with one-line
description small `text_secondary`, selected row surface_raised.
Sub-structure inside a tab uses `section_label` (1–3 plain words, no
hardcoded model names) + `meta_pair` rows — no deeper nesting levels.
Section labels describe the function ("LOCAL AI"), not the current model
identity, which comes from runtime config.

## AudioPlayerBar

Inline voice-memo player (`voice_memo_player`), rendered only for captures
with a locally saved WAV — never fabricated playback: Play/Pause button,
seekable scrub slider (style exclusively `styles::audio_seek_style`, no
inline closures), and a `MONO_FONT` caption `MM:SS / MM:SS` elapsed/total
readout `text_muted`. State mirrors `AppState::audio_playback` reconciled
against live cpal telemetry; slider drags send `AppMessage::AudioSeek`.
Row layout: control left, bar `Length::Fill`, readout right.

## ImageLightboxModal

Top-tier modal stacked above every other overlay
(`image_lightbox_modal`). Scrim + centered card from
`styles::modal_scrim_style` / `styles::modal_card_style` (modal spring
preset); zero inline styles. Header: title `UI_FONT_SEMIBOLD` body 14 (not
Doto) + Ghost × close. Image fills the frame with `ContentFit::Contain`
inside `styles::media_frame_style`; an unresolvable path degrades to the
honest EmptyState, never fabricated pixels. Footer: caption small
`text_secondary` (when present) above filename `MONO_FONT` caption
`text_muted`. Close via scrim click outside the card, ×, or `Esc`
(`AppMessage::CloseImageLightbox` / app-layer `CloseOverlay`).

## Composition notes
- Every interactive component exposes accessible names and focus order.
- Signal budget per region: ≤1 red element, ≤1 Execute (yellow) fill.
- Controls come from helpers (`action_button`, `chip`, …) — no hand-rolled
  `button()` with custom styles, no inline `container::Style` closures.
- Row typography is the DataRow spec everywhere (UI body title, MONO
  caption metadata), shared across views.
- New components must add specs here + tokens usage before implementation;
  no one-off colors or off-scale sizes.
