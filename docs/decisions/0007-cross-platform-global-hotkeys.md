# ADR-0007: Cross-Platform Global Hotkeys — 3-Tier Backend (global-hotkey + Wayland Portal + Compositor Config Fallback)

- **Status:** Accepted
- **Date:** 2026-12-10
- **Scope:** Slice 1 of the approved Option-B architecture: OS-agnostic global
  Essential Key shortcuts (Capture `Super+Alt+E`, Voice `Super+Alt+R`,
  Search `Super+Alt+K`) delivered as `TriggerCommand` values over an async
  channel, implemented entirely in Layer 4 (`src/platform/global_hotkeys.rs`).
  No Layer 1/2 wiring yet.

## Context

ADR-0006 made triggers arrive through the single-instance Unix-socket IPC
(`open-essential --trigger capture|voice|search|focus`), but nothing invokes
that binary globally yet: the user must bind OS hotkeys by hand. We want the
mobile "press Essential Key anywhere" feel on every desktop:

- **Windows / macOS** have no global-shortcut standard, but native OS APIs
  exist and are crate-supported.
- **Linux X11** global hotkeys are also native (XGrabKey).
- **Linux Wayland forbids global hotkey grabbing.** The modern path is the
  XDG Desktop Portal `org.freedesktop.portal.GlobalShortcuts` interface —
  implemented by KDE Plasma, GNOME 48+, Hyprland, and COSMIC.
- **Niri and bare Sway ship no portal GlobalShortcuts implementation.** For
  them the correct path is compositor-native key bindings (`hotkey` KDL /
  `bindsym`) that spawn `open-essential --trigger <cmd>`, which our existing
  IPC server already handles.

Requirements from AGENTS.md: Layer 4 must never import `crate::app`,
`crate::ui`, `crate::database`, or `crate::integrations`; every new
dependency needs this ADR first.

## Decision

Implement a **3-tier runtime** in `src/platform/global_hotkeys.rs` that picks
the best backend at start and always degrades gracefully:

1. **Tier 1 — native (`global-hotkey` crate).**
   `GlobalHotKeyManager` + `GlobalHotKeyEvent` on Windows, macOS, and Linux
   X11. Presses map hotkey-id → `TriggerCommand` and are forwarded onto a
   `tokio::sync::mpsc::UnboundedSender`. On Linux Wayland Tier 1 is *skipped*
   (the crate is X11-only on Linux), so Wayland sessions try Tier 2 first.
2. **Tier 2 — Wayland portal (`ashpd`).**
   `ashpd::desktop::global_shortcuts::GlobalShortcuts` (pure-Rust zbus +
   tokio, **no GTK**): create a session, `bind_shortcuts` with our
   `Super+Alt+E/R/K` preferred triggers, and forward `Activated` signals as
   `TriggerCommand`s. If the portal interface is absent (Niri/Sway) or the
   session bus is unreachable, the start **silently falls back to Tier 3** —
   no error surfaces to the user.
3. **Tier 3 — compositor configuration + IPC.**
   A pure snippet generator produces compositor-native global bindings that
   spawn `open-essential --trigger <cmd>`: Niri KDL `hotkey`, Hyprland
   `bind`, Sway `bindsym`, KDE `kglobalshortcutsrc` entries, GNOME
   `gsettings` custom keybindings. For Niri the runtime can additionally
   apply the snippet to `config.kdl` with `apply_niri_config_block(path,
   snippet)`: a managed `// BEGIN open-essential global shortcuts` …
   `// END open-essential global shortcuts` marker block, idempotent on
   re-apply (never duplicates bindings, never touches user bindings outside
   the block), with a `.bak` backup written before every modification.
   IPC triggers reach the same async channel through
   `GlobalHotkeyHandle::inject_trigger`.

API surface (Layer 4, re-exported by `crate::services`):

- `GlobalShortcutSpec { command, super_key, alt, shift, key }` — a
  self-contained descriptor so Layer 1/3 can map their own key definitions
  without circular imports. Defaults: Capture `Super+Alt+E`, Voice
  `Super+Alt+R`, Search `Super+Alt+K`.
- `GlobalHotkeyRuntime::start(specs)` → `(GlobalHotkeyCapability,
  UnboundedReceiver<TriggerCommand>, GlobalHotkeyHandle)`.
- `handle.rebind(specs)` — native re-registration (Tier 1), snippet
  regeneration + idempotent Niri block application (Tier 3); Tier 2 bindings
  are user-owned once bound, so rebind points at the portal dialog instead.
- `handle.open_portal_config()` — Tier 2 requests the portal
  `ConfigureShortcuts` dialog; other tiers report `Unsupported`.
- Pure, unit-testable pieces: `detect_desktop_session` (Windows/MacOS/Niri/
  Hyprland/Sway/Kde/Gnome/Cosmic/WaylandOther/X11), `tier_plan`, snippet
  generators, `apply_niri_config_block`, `resolve_compositor_config_path`.

## Dependencies & license compatibility

- **`global-hotkey` 0.11** (Tauri-maintained fork; Apache-2.0 OR MIT) — added
  under `[dependencies]` for all targets. GPL-3.0-or-later: compatible
  (permissive MIT/Apache).
- **`ashpd` 0.14** (MIT) — Linux-only,
  `[target.'cfg(target_os = "linux")'.dependencies]`,
  `default-features = false, features = ["tokio", "global_shortcuts"]`.
  `global_shortcuts` is a required interface feature flag; disabling default
  features keeps GTK/wayland backends out of the tree. GPL-3 compatible.
  No other dependencies were added; zbus/tokio were already in the graph.

## Alternatives considered

- **GTK-based portal client** — pulls GTK into an Iced app; rejected (ashpd
  is pure zbus).
- **`hotkeys`/evdev raw keyboard grabbing on Wayland** — impossible by
  design; rejected.
- **Per-keystroke process launch with no IPC** — races window focus and
  spawns competing instances; rejected (ADR-0006 IPC slot model kept).
- **Single-tier "portal only, X11/Windows unsupported"** — would leave
  Windows/macOS users without global keys; rejected.

## Wayland / Niri fallback rationale

Niri deliberately does not implement the GlobalShortcuts portal today, and
Niri's own KDL `hotkey` bindings are the documented, user-owned mechanism.
Auto-editing `config.kdl` is therefore scoped to a clearly marked managed
block with a mandatory `.bak` backup and strict idempotency, and tests only
ever run against temp directories — the user's real
`~/.config/niri/config.kdl` is never touched by `cargo test`. On
Hyprland/Sway/KDE/GNOME the generator emits paste-ready snippets rather than
auto-writing each format, because those config dialects vary across versions.

## Consequences

- `global-hotkey` keeps one process-global event bridge; exactly one native
  runtime per process (documented module limitation).
- macOS/win32 require the manager to be created on the event-loop thread —
  relevant when Layer 1 wiring (Slice 2) starts the runtime from the shell.
- `cargo fmt --check`, `cargo check`, `cargo clippy --all-targets
  --all-features -- -D warnings`, `cargo test --lib global_hotkeys`, and
  `cargo test --test boundaries` pass; `tests/boundaries.rs` now also
  enforces the layer rules on `src/platform/global_hotkeys.rs`.
