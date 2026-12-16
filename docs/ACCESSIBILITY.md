# ACCESSIBILITY.md

Accessibility is a requirement in every phase, not a final polish pass.

## Contrast — verified WCAG 2.1 AA matrix (Phase 2 audit, 2026-12-16)

Token pairs must meet WCAG 2.1 AA (≥4.5:1 body text, ≥3:1 large text/UI).
All ratios below were computed from the exact `design/TOKENS.toml` hex
values by the automated test suite in `src/ui/theme/mod.rs`
(`wcag_luminance`/`contrast_ratio` + per-palette assertions) — the table and
the tests are the same audit. TOKENS.toml is never adjusted to satisfy a
test; marginal pairs are recorded as findings instead.

| Mode | Pair | Ratio | Target | Status |
|---|---|---|---|---|
| Light | text_display #111111 on #F2F2F2 / #FFFFFF | 16.87 / 18.88 | 4.5 | passes |
| Light | text_primary #1C1C1C on bg / surface / raised | 15.22 / 17.04 / 14.17 | 4.5 | passes |
| Light | text_secondary #666666 on bg / surface / raised | 5.13 / 5.74 / 4.77 | 4.5 | passes |
| Light | text_muted #8C8C8C on bg / surface | 3.00 / 3.36 | 3.0 | large text/UI only |
| Light | essential_yellow_text #7A5900 on #FDF6D8 | 5.94 | 5.5 badge target | passes |
| Light | essential_yellow_text on #F2F2F2 / #FFFFFF | 5.76 / 6.45 | 4.5 | passes |
| Light | essential_yellow_ink #111111 on #F5C400 | 11.49 | 4.5 | passes |
| Light | accent_text #C2141C on bg / surface | 5.50 / 6.16 | 4.5 | passes |
| Light | accent #D71921 as UI part on bg / surface | 4.63 / 5.18 | 3.0 | passes |
| Light | accent_ink #FFFFFF on #D71921 | 5.18 | 4.5 | passes |
| Light | focus_ring #2563EB on bg / surface | 4.62 / 5.17 | 3.0 | passes |
| Light | success / warning / error on #FFFFFF | 5.02 / 5.02 / 6.16 | 4.5 | passes |
| Dark | text_display #FFFFFF on #111111 / #1A1A1A | 18.88 / 17.40 | 4.5 | passes |
| Dark | text_primary #EDEDED on bg / surface / raised | 16.13 / 14.87 / 13.26 | 4.5 | passes |
| Dark | text_secondary #9A9A9A on bg / surface / raised | 6.71 / 6.19 / 5.52 | 4.5 | passes |
| Dark | text_muted #6B6B6B on bg / surface | 3.54 / 3.27 | 3.0 | large text/UI only |
| Dark | #FFD400 on #111111 / #1A1A1A | 13.19 / 12.16 | 4.5 | passes |
| Dark | essential_yellow_ink on #FFD400 | 13.19 | 4.5 | passes |
| Dark | essential_yellow_text #FFD400 on #2B2510 | 10.67 | 4.5 | passes |
| Dark | accent_text #FF4438 on bg / surface | 5.52 / 5.09 | 4.5 | passes as text |
| Dark | accent #D71921 as UI part on bg / surface | 3.64 / 3.36 | 3.0 | passes |
| Dark | focus_ring #3B82F6 on bg / surface | 5.13 / 4.73 | 3.0 | passes |
| Dark | success / warning on surface | 7.64 / 8.10 | 4.5 | passes |
| Extra Dark | text_display #FFFFFF on #000000 / #0E0E0E | 21.00 / 19.30 | 4.5 | passes |
| Extra Dark | text_primary #EDEDED on bg / surface / raised | 17.94 / 16.49 / 15.31 | 4.5 | passes |
| Extra Dark | text_secondary #8C8C8C on bg / surface / raised | 6.25 / 5.74 / 5.33 | 4.5 | passes |
| Extra Dark | text_muted #5A5A5A on #000000 | 3.04 | 3.0 | large text/UI only |
| Extra Dark | #FFD400 on #000000 / #0E0E0E | 14.67 / 13.49 | 4.5 | passes |
| Extra Dark | essential_yellow_text #FFD400 on #221D0A | 11.75 | 4.5 | passes |
| Extra Dark | accent_text #FF4438 on bg / surface | 6.14 / 5.64 | 4.5 | passes |
| Extra Dark | accent #D71921 as UI part on bg / surface | 4.05 / 3.72 | 3.0 | passes |
| Extra Dark | focus_ring #3B82F6 on bg / surface | 5.71 / 5.25 | 3.0 | passes |

### Recorded marginal findings (TOKENS.toml unchanged)

- **Extra Dark `text_muted` on card tiers**: 2.80:1 on #0E0E0E, 2.60:1 on
  #171717 — under 3:1 even for large text. Muted copy must sit on the OLED
  background, not on the nested surface tiers. Pinned as a test finding.
- **Dark `text_muted` on `surface_raised` #242424**: 2.91:1 — same rule.
- **Light `text_muted` on #F2F2F2**: 3.00:1 — passes with zero margin.
- **Light `essential_yellow` #F5C400 on light surfaces**: 1.47–1.64:1 — the
  fill is decorative; labels ride on `essential_yellow_text`/`_ink` pairs.

Rule: meaning must never be conveyed by color alone (pair with text/icons).

## Focus & keyboard (Phase 7 audit, 2026-12-16)

| Key | Behavior |
|---|---|
| `Tab` / `Shift+Tab` | Quick Capture drawer open: cycles TITLE → DETAILS → TASK DUE (wraps, core-owned). Everywhere else: falls back to `iced::widget::operation::focus_next` / `focus_previous`, which wrap around the focusable widgets in the tree (`ui::focus_cycle_task`). |
| `↑` / `↓` / `Enter` | Search overlay result cursor (only while Search is open; flow through otherwise). |
| `Esc` | Closes active overlays, including the first press while a modal `text_input` is focused. |
| `Ctrl/Cmd+K` | Toggle Search + focus its input. |
| `Ctrl/Cmd+N` | Essential Key: tap = text capture (focus lands on TITLE), hold = voice capture. |
| `Ctrl/Cmd+B` | Sidebar Dock/Undock. `Ctrl/Cmd+1/2/3`: For you / Library / Collections. `Ctrl/Cmd+,`: Settings. |
| `Ctrl/Cmd+V` | Paste clipboard into the Essencia bar. |

Icon-only controls: every glyph button (`icon_button`, `search_icon_button`,
`sidebar_dock_button`, `edit_icon_button`, `trash_icon_button`, compact
close) carries a hover tooltip naming its action. The Phase 7 audit found
one media-only control without a label — the inspector image-preview
lightbox trigger — now wrapped in `button_with_tooltip(… , "View full
image")`. Zero raw unlabeled icon buttons remain in `src/ui/views/`.

### Iced 0.14 / AccessKit limitations (honest, tracked upstream)

- Focus traversal: in Iced 0.14 only `text_input`/`text_editor` implement
  the focusable operation; buttons, togglers, sliders, chips, and pick
  lists are NOT in the focus ring and render no focus indicator. `Tab`
  therefore cycles among text fields only. Every command those controls
  perform is additionally reachable by a global hotkey above, so no action
  is keyboard-locked, but widget-level focus polish awaits upstream Iced
  support (no workaround hacks without a dependency/ADR).
- Screen readers on Linux depend on Iced's AccessKit tree plus AT-SPI
  bridge maturity; support is partial. Gaps are recorded here rather than
  papered over; re-audit each phase.

## Semantics

- Use iced semantic widgets (buttons as buttons), real text labels (no
  icon-only controls without labels), and meaningful window title/status
  text ("Ready — no provider connected" states the actual connection state).

## Motion & density

- Keep animations short and optional; respect reduced-motion expectations
  (the Settings `Reduced motion` toggle snaps springs instead of animating).
