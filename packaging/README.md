# Essencia — packaging

Per-target packaging sources for the desktop client. Nothing here is a Cargo
dependency: the scripts wrap external OS tools (`appimagetool`,
`flatpak-builder`, `rsvg-convert`/`sips`/`iconutil`/`codesign`,
`Compress-Archive`) that live outside the Rust build.

```
packaging/
├── linux/     freedesktop desktop entry (shipped by the Linux tarball)
├── appimage/  AppImage build script (classic AppDir + appimagetool)
├── flatpak/   Flatpak manifest + AppStream metainfo
├── macos/     Info.plist.template + .app bundle packager (macOS arm64)
└── windows/   package-windows.ps1 + README-WINDOWS.txt (Windows x86_64)
```

## Cross-platform releases (`.github/workflows/release.yml`)

Tag pushes (`v*`) build all three desktop targets in parallel across
`ubuntu-latest` (`linux-x86_64`), `macos-15` (`macos-arm64`), and
`windows-latest` (`windows-x86_64`), then combine them in a `publish` job with
one unified `SHA256SUMS` and standalone `THIRD_PARTY_NOTICES.md`. Stable tags
publish full GitHub Releases; suffixed tags (e.g. `v0.1.0-rc.1`) publish
prereleases. Manual `workflow_dispatch` runs build and upload artifacts only.

## Linux tarball

```sh
tar -C /usr/local -xzf essencia-0.1.0-linux-x86_64.tar.gz   # then run `essencia`
```

Contains a minimal FHS tree (`bin/essencia`,
`share/applications/essencia.desktop`,
`share/icons/hicolor/scalable/apps/essencia.svg`) plus `LICENSE` and
`THIRD_PARTY_NOTICES.md`.

## macOS `.app` bundle

```sh
packaging/macos/build-macos-bundle.sh \
  --version 0.1.0 \
  --binary target/release/essencia \
  --out-dir dist
```

- Renders `essencia.icns` from `assets/branding/essencia.svg` using
  `rsvg-convert` (or `qlmanage`) + `sips` + `iconutil` on macOS; fails loudly
  on macOS if the `.icns` cannot be produced. Non-macOS hosts may run it as a
  dry-run (skips icon generation and ad-hoc signing).
- Stages `Essencia.app/Contents/{MacOS/essencia,Resources/essencia.icns,Info.plist}`
  from `packaging/macos/Info.plist.template` (`io.essencia.Essencia`, macOS
  13.0+, microphone and screen-capture usage descriptions).
- Applies ad-hoc signing (`codesign --force --deep --sign - Essencia.app`) on
  macOS and archives `Essencia.app`, `LICENSE`, and `THIRD_PARTY_NOTICES.md`
  into `dist/essencia-<version>-macos-arm64.tar.gz`, verifying required entries.

## Windows portable zip

```powershell
./packaging/windows/package-windows.ps1 `
  -Version 0.1.0 `
  -Binary target/release/essencia.exe `
  -OutDir dist
```

- Stages `essencia-<version>-windows-x86_64/` containing `essencia.exe`,
  `LICENSE`, `THIRD_PARTY_NOTICES.md`, and `README-WINDOWS.txt`.
- Compresses to `dist/essencia-<version>-windows-x86_64.zip` and verifies every
  required entry inside the archive.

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
  capture, `--share=network` for iroh peer sync, and the
  session bus for Secret Service keyring + `notify-send` reminders.
- AppStream metadata lives in `io.essencia.Essencia.metainfo.xml`
  (`GPL-3.0-or-later`, OARS-1.1 all-none; deliberately no screenshots yet).
- **Not built end-to-end yet:** the `essencia-mobile` sibling repo
  (ADR-0008 path dependency) is unpublished, so its source tracks `main`
  and cargo deps are fetched online — both must be pinned/vendored before a
  Flathub submission. See the manifest header for the exact checklist.
