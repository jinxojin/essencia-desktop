# Review checklist — UI review gate

Run against every UI change before it is accepted. All items are blocking.

## Tokens & fidelity
- [ ] No hex/px/size literal outside `design/TOKENS.toml` + `src/ui/theme/mod.rs`
      values in UI code (grep for `#[0-9a-fA-F]{6}` outside theme module and tests).
- [ ] TOML and `mod.rs` changed together when tokens change; theme tests updated
      and passing (`cargo test ui::theme` or full suite).
- [ ] Sizes only from {36,28,22,18,14,13,11}; spacing only from the 4..64 scale;
      radius only {0,6,20,9999}; cards use `radius::MEDIUM = 20` (no arbitrary literals).

## Visual language
- [ ] Zero shadows, zero glassmorphism, zero gradients anywhere.
- [ ] Depth via solid tiers (background/surface/surface_raised) + 1px hairlines
      (`divider_subtle` routine, `divider_strong` emphasis; never 2px, never colored).
- [ ] Red appears ≤1 time per region and only as signal (destructive/error/
      running emphasis); no red decorative fills.
- [ ] Active/selected controls use monochrome inversion (fill `text_primary`,
      label `background`/`accent_ink`).
- [ ] Dot matrix: ≤1 per screen, headers/empty-states only, colors from
      {text_muted, divider_strong, accent}, never on body/controls/data rows.
- [ ] Hover = opacity 0.8 or surface_raised only; disabled = opacity 0.5.

## Typography budget (per screen)
- [ ] ≤2 families (3 only if a Doto metric ≥28px is present).
- [ ] ≤3 sizes, ≤2 weights.
- [ ] Doto: ≥28px, weight 400–500, one hero metric max.
- [ ] Families match roles: Geist ui / Geist Mono data / Newsreader prose.

## State machine
- [ ] Async/actionable components expose idle/running/needs_input/done/error.
- [ ] State cued by shape glyph + label first, color second (color-blind-safe);
      never hue alone. `running` blocks repeat-trigger; error retry → running.

## Light/dark parity
- [ ] Screen inspected in BOTH palettes; every text pairing readable
      (WCAG AA: ≥4.5:1 body, ≥3:1 large/UI per docs/ACCESSIBILITY.md).
- [ ] `accent_text` used for red text (#C2141C light / #FF4438 dark); red text
      never the sole color on light backgrounds.
- [ ] accent/accent_ink unchanged across modes.

## Accessibility & interaction
- [ ] Focus ring visible everywhere (2px `focus_ring`, iced focus states not
      suppressed); full keyboard path reaches every control incl. theme toggle.
- [ ] Pointer targets ≥32px; rows 32–40px; accessible names + tooltips on all
      icon-only controls; real iced semantic widgets.
- [ ] Window/status text states real condition (e.g. `"LOCAL · OFFLINE"`).
- [ ] Reduced motion: durations and springs collapse to instant 0ms snaps.

## Architecture gates
- [ ] `src/ui` imports only `iced` + `app`; `tests/boundaries.rs` green.
- [ ] Data flow: AppMessage → app::update → services async → state → re-render.
- [ ] `cargo fmt --check`, `cargo check`,
      `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test`
      all pass with 0 errors/warnings/failures.
- [ ] New component documented in docs/COMPONENTS.md before/with implementation.
