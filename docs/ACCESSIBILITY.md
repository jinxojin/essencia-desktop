# ACCESSIBILITY.md

Accessibility is a requirement in every phase, not a final polish pass.

## Contrast

Token pairs must meet WCAG 2.1 AA (≥4.5:1 body text, ≥3:1 large text/UI):

| Mode | Text on background | Status |
|---|---|---|
| Light | #111111 on #F4F4F4 | passes (≈17:1) |
| Light | #737373 on #F4F4F4 | passes for large text; audit before using for small body text |
| Dark | #FFFFFF on #101010 | passes (≈19:1) |
| Dark | #A0A0A0 on #101010 | passes (≈8.6:1) |
| Accent red | #D71920 / #E02D35 | ≥3:1 on surfaces as UI element; never as sole text color on light backgrounds |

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
