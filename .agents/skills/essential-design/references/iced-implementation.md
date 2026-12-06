# Iced 0.14 implementation patterns (verified against iced 0.14.2 + this codebase)

All styling flows through `src/ui/theme/`; never inline raw hex values.

## App entry & font registration (verified in src/ui/mod.rs)
```rust
let mut app = iced::application(boot, update, view)
    .theme(|state: &AppState| theme::theme_for(state.theme)) // Theme::custom(name, palette_for(mode))
    .title(crate::app::APP_TITLE)
    .scale_factor(|state: &AppState| f32);                    // f32, not f64
for font_bytes in theme::fonts::ALL_FONTS {
    app = app.font(*font_bytes);                              // FontBytes per font
}
app.default_font(theme::fonts::UI_FONT).run()                 // -> iced::Result
```
No `load_fonts` (Phase 2 shorthand). Fonts are `include_bytes!`-embedded
consts in `theme/fonts.rs`: `UI_FONT`, `UI_FONT_SEMIBOLD`, `MONO_FONT`,
`MONO_FONT_MEDIUM`, `DISPLAY_FONT`, `EDITORIAL_FONT`, `ALL_FONTS: [&[u8]; 6]`.

## No widget-level `.map()` in 0.14
`button/container.map()` do not exist in iced_widget 0.14.2. Components are
generic over `Message` and take the concrete message directly:
```rust
components::action_button(mode, ButtonVariant::Primary, "Save", Some(MyMessage::Save))
components::toggle_switch(mode, "Wifi", on, MyMessage::WifiToggled)   // FnOnce(bool) -> Message
components::labeled_input(mode, "Name", value, MyMessage::NameChanged, hint, mono)
```
`components::theme_toggle(mode)` hardcodes `AppMessage::ToggleTheme` — usable
only where the view's `Message` is `AppMessage`; standalone examples build
their own toggle via `action_button(..., Some(ShowcaseMessage::ToggleTheme))`.

## Widgets: macros vs builders (verified)
- `row![..]` / `column![..]` macros for static children.
- Dynamic children: `Row::with_children(vec).spacing(spacing::MD)`,
  `Column::with_children(vec)` (import `iced::widget::{Row, Column}`).
- `.wrap()` on Rows, `.align_y(Alignment::Center)`, `Space::new()` spacer in a
  `container(...).width(Length::Fill)`, `scrollable(child).height(Length::Fill)`.
- `text("…").font(fonts::UI_FONT).size(typography::BODY).color(parse_hex(...))`
  — no size positional arg (Phase 2 shorthand `text("…", 14)` is wrong).

## Colors & tiers (src/ui/theme/mod.rs)
`theme_for(mode)` -> `Theme::custom("Open Essential Light|Dark", palette_for(mode))`.
`palette_for` maps background ← background, text ← text_primary, primary ←
accent (signal only), success/warning/danger ← semantic tokens. Non-palette
tokens via `tokens_for(mode)` + `parse_hex(tokens.surface_raised)` etc.
Depth = tiers (`surface`, `surface_raised`) + 1px hairlines. NEVER a shadow,
gradient, or glass: every style in `theme/styles.rs` sets
`shadow: no_shadow()` (`Shadow { offset: Vector::new(0,0), blur_radius: 0,
color: Color::TRANSPARENT }`) and `snap: false`.

## Styles = style fns, emphasis via alpha (not Element::opacity)
```rust
button(label).style(theme::styles::primary_button(mode))  // impl Fn(&Theme, ButtonStatus) -> button::Style
```
`styles::status_emphasis(status)`: Active 1.0, Hovered|Pressed
`motion::HOVER_OPACITY` (0.8), Disabled 0.5 — applied with
`styles::with_alpha(color, emphasis)` inside the closure, so hover/disabled
never touch widget opacity. All button styles set `border_radius:
radius::SMALL` (6); containers `radius::MEDIUM` (8) max, `radius::PILL` for
chips/toggles; `border_width: 1.0` hairline borders in `divider_subtle`.
Active state = monochrome inversion: primary fills `with_alpha(text_primary,
emphasis)`, label `background`. Red is reserved: `ComponentState::Error`,
`SegmentState::OverLimit`, `ButtonVariant::Destructive`, `error_banner`.
Keep iced's built-in focus states visible (custom focus = 2px outset
`focus_ring` ring; ACCESSIBILITY.md: never suppress).

## Five-state machine (components/state.rs)
`ComponentState::{Idle, Running, NeedsInput, Done, Error}` with `shape_glyph()`,
`label()`, `is_busy()`, `foreground()`, `background()`; `state_badge`/
`status_indicator`/`inline_status_badge` derive all colors from tokens.
State lives in enums, never ad-hoc bools; `is_busy()` blocks repeat-trigger.

## Segmented bar & metrics
`segment_states(total, filled, over_limit)` clamps `filled.min(total)`; on
over-limit exactly one filled segment flips to `OverLimit` (the only red).
`metric_display` renders Doto at `typography::XL` (28) minimum — Doto only
≥28px weight 400–500; Newsreader only for editorial prose; per-screen budgets
≤2 families, ≤3 sizes, ≤2 weights.

## Spacing / motion
`spacing::{XS,SM,SMD,MD,MLG,LG,XL,XXL,XXXL}` = 4..64 scale only; control
heights ≥32px (`icon_button` pads to ≥32); motion tokens live in
`design/TOKENS.toml` + `src/ui/theme/mod.rs` (`SPRING_ENABLED = true`, named
damped-spring presets `motion::springs::{SNAPPY, DRAWER, MODAL}`) driven by the
modular `src/ui/motion/mod.rs` solver and conditional `iced::window::frames()`
(0% idle CPU when settled; instant 0ms snap under `Reduce motion` / `--no-motion`).

## Dot matrix
Decorative headers and empty-state glyphs ONLY; max one per screen
(`empty_state` glyph); `text_muted`/`divider_strong`/`accent` at ≥3:1; never
body/controls/data.

## Layer rule — UI != DB/MCP (binding, tests/boundaries.rs)
`src/ui` imports ONLY `iced` + `app`. UI never touches database/integrations.
Pattern: UI emits `AppMessage` → `app::update` → `src/services` performs
DB/MCP work asynchronously → result messages update state → UI re-renders.
Do not add `sqlx`/`rmcp`/`keyring` types to UI signatures or component props.

## Showcase example
`examples/design_showcase.rs` is the standalone interactive demo (registering
`ALL_FONTS` + `default_font(UI_FONT)`, `.theme(...)`, `.scale_factor(f32)`
presets 0.9/1.0/1.25/1.5, Light/Dark toggle, 5-state switcher, Typography,
Surface tiers & hairlines, all Controls/Surfaces/Feedback components, plus
pure-transition unit tests that run under `cargo test --all-targets`). Run:
`cargo run --example design_showcase`. Zero hardcoded hex literals — every
color resolves through `theme::parse_hex(tokens_for(mode).*)`.

## Modularity & view cleanliness (binding)
- **`src/ui/theme/styles.rs`** owns ALL `button::Style`, `container::Style`,
  `text_input::Style`, `rule::Style`, and `toggler::Style` closures. Views under
  `src/ui/views/` must NEVER construct raw `Style { ... }` structs inline.
- **`src/ui/components/`** owns ALL reusable UI primitives (buttons, chips,
  checkboxes, list rows, card buttons, keycaps, geometric icons, modal overlays,
  panels, feedback widgets).
- **`src/ui/views/`** owns screen composition only — one focused view per file
  (`for_you.rs`, `library.rs`, `collections.rs`, `settings.rs`, `inspector.rs`,
  `modals.rs`, `sidebar.rs`). Never accumulate unrelated views in a catch-all
  file.
- **State-bound copy only:** never hardcode status strings like
  `"LOCAL · MCP OFFLINE"` or `"synthetic voice sample"` inside views; read from
  `state.sync_status` or domain models.
- **Token radii & verified glyphs:** always use `radius::{NONE, SMALL, MEDIUM,
  PILL}` (never raw `0.0` or `999.0`). Bundled `Geist-SemiBold.ttf` does NOT
  contain `✓`, `✔`, `⌕`, or `🔍` (`×` U+00D7 is present) — build icons and
  checkboxes from pure Iced containers (`stack!` + `container`).

## Iced 0.14 runtime & animation rules (verified)
- **Never mint `image::Handle::from_bytes` inside `view()`:** `Handle::from_bytes`
  allocates a brand-new `Id::unique()` every call, invalidating Iced's GPU
  texture cache on every frame (causing blank-frame flicker and heavy CPU/GPU
  PNG re-decode lag). Always cache handles in process-wide `OnceLock<Handle>`
  (or `Handle::from_path`) and `.clone()` them so `Handle::id()` stays stable.
- **Closing springs must floor-settle at `0.0`:** Underdamped springs keep
  playful overshoot on entrance (`0 -> 1`), but closing springs (`target == 0.0`)
  must stop hard and settle at `0.0` upon reaching `<= 0.0` so modals/panels
  never dip negative and rebound above `0.0` for a 1-frame phantom flash. Also
  clear `last_frame = None` once settled so re-triggers don't jump 50ms.
- **Keep `opaque()` strictly on the card/drawer:** Never wrap a `Length::Fill`
  alignment container in `opaque(...)` — it swallows clicks intended for the
  scrim or canvas beneath.
- **True off-screen physical slides without text juggling:**
  - Left-edge sliding drawers: lay out the inner panel at fixed `SIDEBAR_WIDTH`
    inside `iced::widget::pin(inner).x((visible_width - full_width).min(0.0))`
    wrapped in `container(...).width(Fixed(visible_width)).clip(true)`.
  - Right-edge sliding panels (Inspector): wrap the fixed `INSPECTOR_WIDTH`
    panel directly in `scrollable(inner).direction(Direction::Horizontal(Scrollbar::hidden()))`
    at `width(Fixed(visible_width))` **only while actively sliding** — once
    settled open, mount `inner` directly with no outer `scrollable` wrapper,
    and do NOT nest negative-`x` `pin` inside it.
- **Global `Esc` over focused `text_input`:** Iced's `text_input` captures `Esc`
  to unfocus itself, so `iced::keyboard::listen()` (which drops `Status::Captured`)
  swallows the 1st press. Use `iced::event::listen_with(...)` to route `Esc`
  regardless of `event::Status`, while keeping other shortcuts gated on
  `Status::Ignored`.
- **Token-derived monochrome scrollbars (`styles::scrollable_style`):** Never
  rely on `scrollable::default` — its dark-mode rail (`~#0A0A0A`) and thumb
  (`~#1B1B1B`) invert against `surface_raised` (`#171717`) and turn red on
  hover. Always use `styles::thin_scrollbar()` + `styles::scrollable_style`
  (transparent rail, monochrome pill thumb).
- **Unbroken input focus across modal state changes:** Keep one invariant widget
  tree (same root type, same child slot types, stable `widget::Id`) and lock bar
  height (`SEARCH_BAR_HEIGHT`) so showing/hiding buttons or results never tears
  down the `text_input` or shifts controls vertically.

## New components
Follow docs/COMPONENTS.md specs exactly; ship with accessible names; extend
`design/TOKENS.toml` + `src/ui/theme/mod.rs` together first — no one-off colors.
