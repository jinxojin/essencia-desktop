# Essencia — packaging

Per-target packaging sources for the desktop client (Phase 8). Nothing here
is a Cargo dependency: the scripts wrap external tools (`appimagetool`,
`flatpak-builder`) that you install yourself, so no ADR is needed to add
them.

```
packaging/
├── linux/     freedesktop desktop entry (shipped by the release tarball)
├── appimage/  AppImage build script (classic AppDir + appimagetool)
├── flatpak/   Flatpak manifest + AppStream metainfo
├── windows/   placeholder — planned, see docs/PLATFORM_SUPPORT.md
└── macos/     placeholder — planned, see docs/PLATFORM_SUPPORT.md
```

## Linux tarball (shipped)

Tag pushes build the x86_64 release binary and publish
`essencia-<version>-linux-x86_64.tar.gz` via `.github/workflows/release.yml`:
a tiny FHS tree (`bin/essencia`, `share/applications/essencia.desktop`,
`share/icons/hicolor/scalable/apps/essencia.svg`) plus `LICENSE` and
`THIRD_PARTY_NOTICES.md`, with `SHA256SUMS`:

```sh
tar -C /usr/local -xzf essencia-0.1.0-linux-x86_64.tar.gz   # then run `essencia`
```

## AppImage

```sh
packaging/appimage/build-appimage.sh                 # build + pack
packaging/appimage/build-appimage.sh --stage-only    # assemble AppDir only
packaging/appimage/build-appimage.sh --binary target/release/essencia
```

- Assembles a classic AppDir (`AppRun`, `usr/bin/essencia`,
  `essencia.desktop`, `essencia.svg`, `.DirIcon` → the monochrome icon,
  `LICENSE`, `THIRD_PARTY_NOTICES.md`) in `dist/essencia.AppDir`, verifies
  every required entry exists, then packs it with `appimagetool` into
  `dist/essencia-<version>-linux-<arch>.AppImage`.
- `appimagetool` is not vendored here; put it on `PATH` or set
  `APPIMAGETOOL=/path/to/appimagetool`. Without it, `--stage-only` still
  validates the staging.
- `--binary` skips the cargo build (useful in CI where the binary is already
  built); otherwise the script runs `cargo build --release` with the same
  `AWS_LC_SYS_USE_SYSTEM=0` convention as CI.

## Flatpak

```sh
flatpak-builder --user --install --force-clean build-dir \
  packaging/flatpak/io.essencia.Essencia.yml
flatpak run io.essencia.Essencia
```

- Manifest: freedesktop runtime 24.08 + `rust-stable` SDK extension; bundled
  Wayland/wayland-protocols/libxkbcommon/alsa-lib modules (the SDK ships no
  headers for them) and nasm for the vendored aws-lc-sys asm.
- `finish-args` are honest about what the app actually uses: Wayland +
  XWayland fallback, `/dev/dri` for wgpu, PulseAudio/PipeWire for voice
  capture, `--share=network` for iroh peer sync + MCP HTTPS, and the
  session bus for Secret Service keyring + `notify-send` reminders.
- AppStream metadata lives in `io.essencia.Essencia.metainfo.xml`
  (`GPL-3.0-or-later`, OARS-1.1 all-none; deliberately no screenshots yet).
- **Not built end-to-end yet:** the `essencia-mobile` sibling repo
  (ADR-0008 path dependency) is unpublished, so its source tracks `main`
  and cargo deps are fetched online — both must be pinned/vendored before a
  Flathub submission. See the manifest header for the exact checklist.

## Windows / macOS (planned)

`packaging/windows/` and `packaging/macos/` hold `.gitkeep` placeholders
only. Windows installer and macOS `.app` bundling are planned alongside the
per-platform CI matrix (Phase 9); target notes are in
`docs/PLATFORM_SUPPORT.md`.
