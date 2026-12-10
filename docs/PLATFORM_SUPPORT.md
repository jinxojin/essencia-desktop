# PLATFORM_SUPPORT.md

## Linux (primary)

- **Wayland (incl. Niri):** first-class. iced 0.14 defaults enable the
  wayland backend; wgpu/tiny-skia rendering works under compositors
  including tileable Wayland WMs like Niri. HiDPI scaling follows
  iced's wayland fractional-scale handling.
- **X11:** supported via iced's x11 backend (default feature set includes
  x11). No extra configuration needed.
- **OS global hotkeys (ADR-0007, three tiers — `src/platform/global_hotkeys.rs`):**
  - **Tier 1 · Native** (`global-hotkey` crate): Windows, macOS, and X11 register
    `Super+Alt+E/R/K` (Capture/Voice/Search) directly; saved rebinds re-register
    live from Settings → Hotkeys.
  - **Tier 2 · Wayland portal** (`ashpd` XDG `GlobalShortcuts`): tried first on
    every Wayland session (KDE, GNOME, COSMIC, wlroots); the Settings card shows
    a `Configure Global Shortcuts` button that opens the desktop's own dialog —
    portal bindings stay user-owned.
  - **Tier 3 · Compositor IPC** (always the fallback): Niri, Hyprland, Sway, KDE
    and GNOME config snippets are generated live from the current bindings and
    copied via the Settings card, calling back through the single-instance IPC
    socket (`open-essential --trigger capture|voice|search`). On Niri the card
    additionally offers an **opt-in** `Apply to ~/.config/niri/config.kdl`
    button that replaces a clearly marked managed block and keeps a `.bak`
    backup — never applied automatically.
  - The card's `BACKEND` badge reports the detected tier + session
    (e.g. `NATIVE OS HOTKEYS`, `WAYLAND PORTAL`, `COMPOSITOR CONFIG · NIRI`).
- **Secrets:** Phase 6 adoption of `keyring` 4.2.0 defaults to the Secret
  Service API over zbus (GNOME Keyring, KWallet via seahorse/kde). Desktops
  without a Secret Service daemon need one installed (e.g. `gnome-keyring`
  or `kwallet`); document this per distro at adoption time.
- **Packaging targets:** Flatpak (preferred) and AppImage in `packaging/`
  (Phase 8).

## Windows

Planned (Phase 8): native window via iced's Windows backend; secrets via
Windows Credential Manager through `keyring`. Testing on Windows CI runners
begins with Phase 9.

## macOS

Planned (Phase 8): iced renders via Metal-capable wgpu on Apple silicon and
Intel; secrets via Keychain Services through `keyring`. `.app` bundling in
`packaging/macos`.

## Notes

- MSRV 1.88 everywhere today; sqlx 0.9.1 would raise it to 1.94 (ADR
  required before adoption).
- `src/platform` is the only place allowed to know about OS/window-system
  specifics; feature code stays portable.
