# Tokens — verbatim mirror of design/TOKENS.toml (source of truth)

Mirrored in `src/ui/theme/mod.rs` (`LIGHT_TOKENS`, `DARK_TOKENS`,
`EXTRA_DARK_TOKENS`, `spacing`, `radius`, `motion`, `typography`, `parse_hex`,
`palette_for`, `theme_for`, `tokens_for`). Keep TOML and Rust in sync;
`src/ui/theme/mod.rs` tests assert all three palettes, spacing, radius, motion,
typography, and palette mapping.

## Colors — light (`[colors.light]`)
| token | hex |
|---|---|
| background | #F2F2F2 |
| surface | #FFFFFF |
| surface_raised | #EAEAEA |
| text_display | #111111 |
| text_primary | #1C1C1C |
| text_secondary | #666666 |
| text_muted | #8C8C8C |
| divider_subtle | #E2E2E2 |
| divider_strong | #CCCCCC |
| accent | #D71921 |
| accent_text | #C2141C |
| accent_ink | #FFFFFF |
| focus_ring | #2563EB |
| success | #15803D |
| warning | #B45309 |
| error | #C2141C |
| essential_yellow | #F5C400 |
| essential_yellow_ink | #111111 |
| essential_yellow_text | #7A5900 |
| essential_yellow_surface | #FDF6D8 |

## Colors — dark (`[colors.dark]`) — layered neutral grays
| token | hex |
|---|---|
| background | #111111 |
| surface | #1A1A1A |
| surface_raised | #242424 |
| text_display | #FFFFFF |
| text_primary | #EDEDED |
| text_secondary | #9A9A9A |
| text_muted | #6B6B6B |
| divider_subtle | #2A2A2A |
| divider_strong | #3D3D3D |
| accent | #D71921 |
| accent_text | #FF4438 |
| accent_ink | #FFFFFF |
| focus_ring | #3B82F6 |
| success | #22C55E |
| warning | #F59E0B |
| error | #FF4438 |
| essential_yellow | #FFD400 |
| essential_yellow_ink | #111111 |
| essential_yellow_text | #FFD400 |
| essential_yellow_surface | #2B2510 |

## Colors — extra dark OLED (`[colors.extra_dark]`)
| token | hex |
|---|---|
| background | #000000 |
| surface | #0E0E0E |
| surface_raised | #171717 |
| text_display | #FFFFFF |
| text_primary | #EDEDED |
| text_secondary | #8C8C8C |
| text_muted | #5A5A5A |
| divider_subtle | #222222 |
| divider_strong | #333333 |
| accent | #D71921 |
| accent_text | #FF4438 |
| accent_ink | #FFFFFF |
| focus_ring | #3B82F6 |
| success | #22C55E |
| warning | #F59E0B |
| error | #FF4438 |
| essential_yellow | #FFD400 |
| essential_yellow_ink | #111111 |
| essential_yellow_text | #FFD400 |
| essential_yellow_surface | #221D0A |

`accent` and `accent_ink` are identical across modes. `accent` is the
palette `primary` but semantically a signal color; `accent_text` is the
readable red-text variant, never the palette primary role.

## Typography
Families (`[typography.families]`, SIL OFL-1.1, bundled Phase 3):
ui = "Geist", mono = "Geist Mono", display = "Doto" (≥28px, w400–500 only),
editorial = "Newsreader".

Desktop scale (`[typography.desktop]`, px): display 36, xl 28, lg 22,
md 18, body 14, small 13, caption 11. Line heights: heading 1.2, body 1.5.

Budget (`[typography.budget]`): max_families_per_screen 2 (3 only with a
Doto metric), max_sizes_per_screen 3, max_weights_per_screen 2,
doto_min_px 28, doto_weights [400, 500].

## Spacing (`[spacing]`, px, 4-based)
xs 4, sm 8, smd 12, md 16, mlg 20, lg 24, xl 32, xxl 48, xxxl 64.

## Radius (`[radius]`, px)
none 0, small 6 (buttons/inputs), medium 20 (cards/panels — canonical since ADR-0095; old 8px cap retired),
pill 9999 (switches, chips, filter tags, pills).

## Motion (`[motion]`)
micro_ms 150, transition_ms 250, spring true,
hover "opacity_0.8_or_surface_raised", shadows false, glassmorphism false,
gradients false. Rust also exposes `motion::HOVER_OPACITY = 0.8`.

Spring presets (all underdamped, damping ratio < 1; instant 0ms snap under Reduce motion):
- `snappy`: stiffness `520.0`, damping `28.0`, mass `1.0`, settle_epsilon `0.001`, velocity_epsilon `0.005`
- `drawer`: stiffness `380.0`, damping `30.0`, mass `1.0`, settle_epsilon `0.001`, velocity_epsilon `0.005`
- `modal`: stiffness `440.0`, damping `29.0`, mass `1.0`, settle_epsilon `0.001`, velocity_epsilon `0.005`

## Dot matrix (`[dot_matrix]`)
usage: decorative headers and empty-state glyphs only, never body text.
dot_px 2, grid_gap_px 4, min_contrast_ratio 3.0, allowed_colors
["text_muted", "divider_strong", "accent"], never_for ["body copy",
"controls", "data rows"].
