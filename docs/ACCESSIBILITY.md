# ACCESSIBILITY.md

Accessibility is a requirement in every phase, not a final polish pass.

## Contrast

Token pairs must meet WCAG 2.1 AA (≥4.5:1 body text, ≥3:1 large text/UI).
All hex values below match `design/TOKENS.toml` exactly (Light, Dark
Nothing grays, Extra Dark OLED, and the Essential Yellow pairs):

| Mode | Text on background | Ratio | Status |
|---|---|---|---|
| Light | #1C1C1C (text_primary) on #F2F2F2 | ≈15.2:1 | passes |
| Light | #666666 (text_secondary) on #F2F2F2 | ≈5.1:1 | passes |
| Light | #8C8C8C (text_muted) on #F2F2F2 | ≈3.0:1 | large text/UI only |
| Light | #7A5900 (essential_yellow_text) on #FDF6D8 | ≈5.9:1 | passes (AI badge labels, ≥5.5:1 target) |
| Light | #7A5900 on #FFFFFF / #F2F2F2 | ≈6.4:1 / ≈5.8:1 | passes |
| Light | #111111 (essential_yellow_ink) on #F5C400 | ≈11.5:1 | passes |
| Dark | #EDEDED on #111111 / #1A1A1A | ≈16.1:1 / ≈14.9:1 | passes |
| Dark | #9A9A9A (text_secondary) on #111111 | ≈6.7:1 | passes |
| Dark | #6B6B6B (text_muted) on #111111 | ≈3.5:1 | large text/UI only |
| Dark | #FFD400 on #111111 / #1A1A1A | ≈13.2:1 / ≈12.2:1 | passes |
| Dark | #111111 (essential_yellow_ink) on #FFD400 | ≈13.2:1 | passes |
| Extra Dark | #EDEDED on #000000 / #0E0E0E | ≈17.9:1 / ≈16.5:1 | passes |
| Extra Dark | #8C8C8C (text_secondary) on #000000 | ≈6.3:1 | passes |
| Extra Dark | #5A5A5A (text_muted) on #000000 | ≈3.0:1 | large text/UI only |
| Extra Dark | #FFD400 on #0E0E0E / #000000 | ≈13.5:1 / ≈14.7:1 | passes |
| Accent red | #D71921 / #C2141C (light) | ≈5.2:1 on #FFFFFF / ≈6.2:1 text | ≥3:1 as UI element; #C2141C usable as text on light surfaces |
| Accent red | #FF4438 (dark/extra dark) | ≈5.1:1 on #1A1A1A / ≈6.1:1 on #000000 | passes as text; never sole hue for meaning |

Rule: meaning must never be conveyed by color alone (pair with text/icons).

## Focus & keyboard

- Every interactive element shows a visible focus indicator (iced renders
  focus states; do not suppress them).
- The Phase 1 theme toggle must be reachable and operable by keyboard.
- Phase 7 audits full keyboard-only navigation.

## Semantics

- Use iced semantic widgets (buttons as buttons), real text labels (no
  icon-only controls without labels), and meaningful window title/status
  text ("Ready — no provider connected" states the actual connection state).
- Screen-reader support on Linux depends on iced/AccessKit maturity; track
  upstream and note gaps here rather than papering over them.

## Motion & density

- Keep animations short and optional; respect reduced-motion expectations
  when motion is introduced (Phase 2).
