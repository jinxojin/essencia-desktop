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
heights ≥32px (`icon_button` pads to ≥32); motion MICRO_MS 150 / TRANSITION_MS
250, collapse to 0 for reduced motion.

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

## New components
Follow docs/COMPONENTS.md specs exactly; ship with accessible names; extend
`design/TOKENS.toml` + `src/ui/theme/mod.rs` together first — no one-off colors.
