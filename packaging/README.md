# Essencia — packaging

Per-target packaging sources for the desktop client. Nothing here is a Cargo
dependency: the scripts wrap external OS tools (`appimagetool`,
`flatpak-builder`, `rsvg-convert`/`sips`/`iconutil`/`codesign`,
`Compress-Archive`) that live outside the Rust build.

```
packaging/
├── aur/       AUR -bin PKGBUILD, .SRCINFO, update-pkgbuild.sh + README.md
│              release checklist (Arch / CachyOS)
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
one unified `SHA256SUMS` and standalone `THIRD_PARTY_NOTICES.md`. The Linux leg
additionally packs a portable AppImage (`essencia-<ver>-linux-x86_64.AppImage`)
with pinned, SHA-256-verified `appimagetool` 1.9.1. Stable tags publish full
GitHub Releases; suffixed tags (e.g. `v0.1.0-rc.1`) publish prereleases. Manual
`workflow_dispatch` runs build and upload artifacts only.

## Linux tarball

```sh
tar -C /usr/local --strip-components=1 -xzf essencia-0.1.0-linux-x86_64.tar.gz   # then run `essencia`
```

Contains a minimal FHS tree (`bin/essencia`,
`share/applications/essencia.desktop`,
`share/icons/hicolor/scalable/apps/essencia.svg`) plus `LICENSE` and
`THIRD_PARTY_NOTICES.md`.

## Arch Linux / AUR (`essencia-desktop-bin`)

`packaging/aur/` ships a `-bin` PKGBUILD that installs directly from the
published `essencia-<version>-linux-x86_64.tar.gz` GitHub Release asset. The
in-tree `PKGBUILD` must carry the real release digest — **never push
`sha256sums=('SKIP')` to the AUR**.

[`packaging/aur/README.md`](aur/README.md) is the full release checklist
(`update-pkgbuild.sh`, `updpkgsums`, `makepkg --printsrcinfo`, `namcap`,
`git push`). Short version, after a GitHub Release publishes its unified
`SHA256SUMS`:

```sh
# 1. Update pkgver, pkgrel, sha256sums, and regenerate .SRCINFO
packaging/aur/update-pkgbuild.sh --version 0.1.0 --checksums-file SHA256SUMS

# 2. Verify locally (optional) and copy into your AUR clone
cp packaging/aur/PKGBUILD packaging/aur/.SRCINFO /path/to/aur-essencia-desktop-bin/
cd /path/to/aur-essencia-desktop-bin
makepkg --printsrcinfo > .SRCINFO
git add PKGBUILD .SRCINFO
git commit -m "Update to 0.1.0"
git push
```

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
  validates the staging. `release.yml` downloads pinned `appimagetool` 1.9.1,
  verifies its SHA-256, and passes it via `APPIMAGETOOL=`; the pack step sets
  `ARCH` + `APPIMAGE_EXTRACT_AND_RUN=1` so FUSE-less runners work.
- `ci.yml` runs `--stage-only` on `ubuntu-latest` as a packaging smoke check.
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
- **Not built end-to-end yet:** `essencia-mobile` is now published at
  `jinxojin/essencia`, but its source still tracks `master` and cargo deps are
  fetched online — pin the commit and add offline cargo vendoring before a
  Flathub submission. See the manifest header for the exact checklist.

## Post-verification channels

Homebrew Cask (macOS) and Winget (Windows) manifests are planned once the
10-minute hardware verification checklists in
[`docs/PLATFORM_SUPPORT.md`](../docs/PLATFORM_SUPPORT.md) pass on real
devices.
