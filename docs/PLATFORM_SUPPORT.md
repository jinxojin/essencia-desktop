# PLATFORM_SUPPORT.md

## Linux (primary)

- **Wayland (incl. Niri):** first-class. iced 0.14 defaults enable the
  wayland backend; wgpu/tiny-skia rendering works under compositors
  including tileable Wayland WMs like Niri. HiDPI scaling follows
  iced's wayland fractional-scale handling.
- **X11:** supported via iced's x11 backend (default feature set includes
  x11). No extra configuration needed.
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
