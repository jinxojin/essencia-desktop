# Contributing to Essencia

Essencia is a free, open-source desktop client inspired by the design
language of Nothing OS — **independent**, not affiliated with or endorsed by
Nothing Technology Ltd. Licensed **GPL-3.0-or-later** (see `LICENSE`).

Before larger changes, read `AGENTS.md`, `docs/ARCHITECTURE.md`,
`docs/PRODUCT.md`, `docs/PLATFORM_SUPPORT.md`, and `docs/decisions/`.

## 1. Quickstart & repo layout

- Rust **1.94+**, edition 2024 (`rust-version` pinned in `Cargo.toml`,
  ADR-0002).
- The manifest has two **path dependencies in a sibling repository**
  (ADR-0008/0009): `../essencia-mobile/crates/essencia-core` and
  `../essencia-mobile/crates/essencia-transport`. Clone both repos side by
  side, exactly as CI does (defaults to `<owner>/essencia`; overridable via
  `vars.ESSENCIA_MOBILE_REPO`):

  ```sh
  git clone https://github.com/jinxojin/essencia-desktop.git
  git clone https://github.com/jinxojin/essencia.git essencia-mobile
  ```

  Without that sibling checkout every cargo command fails at manifest
  resolution. Sanity check: `test -d ../essencia-mobile/crates/essencia-core`
  and `test -d ../essencia-mobile/crates/essencia-transport`.

- `cargo run` starts the app (`RUST_LOG=debug cargo run` for verbose).
- Layout: `src/app` → `src/ui` → `src/services` → `src/database` /
  `src/integrations` / `src/platform` (see §3), plus `migrations/`,
  `design/TOKENS.toml`, `packaging/`, `docs/`, `tests/`.

## 2. Platform setup

`aws-lc-sys` compiles from source everywhere (`AWS_LC_SYS_USE_SYSTEM=0`,
which CI also sets): no platform guarantees a compatible system libcrypto.
`cmake` is needed to build it, and `nasm` assembles its x86 code on Linux and
Windows (MSVC especially).

### Linux (Ubuntu/Debian, Arch, Fedora)

```sh
# Ubuntu/Debian — the same set CI installs on ubuntu-latest
sudo apt-get install -y --no-install-recommends \
  pkg-config libasound2-dev libxkbcommon-dev libwayland-dev libdbus-1-dev \
  cmake nasm

# Arch
sudo pacman -S --needed pkgconf alsa-lib libxkbcommon wayland dbus cmake nasm

# Fedora
sudo dnf install pkgconf-pkg-config alsa-lib-devel libxkbcommon-devel \
  wayland-devel dbus-devel cmake nasm
```

- **Wayland is first-class** (iced 0.14 wayland backend; works under tileable
  WMs like Niri); **X11** works via the default iced feature set with no
  extra configuration.
- Set the source-build env var for test/release builds:

  ```sh
  AWS_LC_SYS_USE_SYSTEM=0 cargo test
  ```
- Keyring (secrets) needs a Secret Service daemon on desktops without one
  (e.g. `gnome-keyring` or KDE's `kwallet`).
- Formatting canonicality: rustfmt output is line-ending sensitive, so
  `cargo fmt --check` has one home — Linux (CI runs it there only).

### macOS

```sh
xcode-select --install        # clang toolchain (wgpu/Metal, aws-lc-sys)
brew install cmake nasm       # cmake for aws-lc-sys/whisper fallback; nasm optional on Apple silicon
```

CI runs `macos-15` (Apple silicon) with clang/cmake/pkg-config preinstalled —
nothing extra there. Use PowerShell-free plain shells; `$HOME/Library/
Application Support/essencia` is the data dir.

### Windows

- Install **Visual Studio Build Tools** with the "Desktop development with
  C++" (MSVC) workload + Windows SDK.
- `cmake` and `nasm` (aws-lc-sys needs NASM to assemble under MSVC) — CI
  uses Chocolatey:

  ```powershell
  choco install cmake nasm --no-progress
  ```
- Set the env var per PowerShell session:

  ```powershell
  $env:AWS_LC_SYS_USE_SYSTEM = "0"
  cargo test
  ```
- Skip `cargo fmt --check` locally on Windows (CRLF-sensitive; CI checks
  format on Linux). Data dir: `%LOCALAPPDATA%\essencia`.

## 3. Architecture & parity guardrails

**Five strict layers, one direction only** (`docs/ARCHITECTURE.md`):

```
ui ──▶ app ──▶ services ──▶ database
                └────────▶ integrations
platform (cross-cutting; imported by services only)
```

`src/app` is std + `tracing` only; `src/ui` imports only `iced` + `app`
(UI never touches database/integrations); `essencia_core` is reachable only
from `services`/`integrations` (plus app's pure `derive` use).
`tests/boundaries.rs` (19 checks) enforces all of this by source inspection —
a cross-layer import is a defect, and the suite must stay green on every OS.

**Design rules (DESIGN_SYSTEM §0).** `design/TOKENS.toml` is the single
source of truth, mirrored in `src/ui/theme/mod.rs` — keep both in sync and
never hardcode hex/px/radius literals. Widget styles belong in
`src/ui/theme/styles.rs`, reusable primitives in `src/ui/components/`.
`tests/boundaries.rs` scans `src/ui/views/` for the §0 rules: no raw
`#RRGGBB` literals, no inline `.style(|…|)` closures, Doto display font
≥28px, token-only radius/spacing. `radius.medium = 20` is the canonical
both-platform value (mobile ADR-0095) — token parity with
`essencia-mobile` is binding.

**Migrations `0001`–`0008`.** `0001`–`0007` are shared byte-identical with
mobile and **never edited**; `0008` is the shared sync schema. Schema
changes are **additive only**, as new migration files.

**Portability (`tests/platform_compat.rs`, 30 tests).** Every
`std::os::unix` / `ashpd::` use in `src/` must sit behind a `#[cfg(unix)]` or
`#[cfg(target_os = "linux")]` gate, and Linux-only crates must stay inside a
`target.'cfg(target_os = "linux")'.dependencies` section — both are static
guardrails that run on all three CI OSes. New platform-bound code goes in
`src/platform` (services only) and must keep the suite headless-safe (no
display, audio device, network, or privileged helper).

## 4. Verification checklist before opening a PR

Run from the repo root; warnings are failures. On Linux/macOS:

```sh
cargo fmt --check                                        # canonical on Linux
cargo check --all-targets --all-features
AWS_LC_SYS_USE_SYSTEM=0 cargo clippy --all-targets --all-features -- -D warnings
AWS_LC_SYS_USE_SYSTEM=0 cargo test --test boundaries
AWS_LC_SYS_USE_SYSTEM=0 cargo test --test platform_compat
AWS_LC_SYS_USE_SYSTEM=0 cargo test
AWS_LC_SYS_USE_SYSTEM=0 cargo build --release
```

On Windows, set `$env:AWS_LC_SYS_USE_SYSTEM="0"` first and omit `cargo fmt
--check` (CI owns the format gate). New behavior ships with tests;
`cargo test` runs unit, boundary, sync-vector, and platform-compat suites.
CI additionally runs the Linux-only AppImage staging smoke check
(`packaging/appimage/build-appimage.sh --stage-only`) on `ubuntu-latest`.

## 5. Platform-specific manual checks

The headless suites cannot cover live desktop behavior, so smoke-test the
OS you changed on:

- **Linux DEs (Niri, Hyprland, Sway, KDE, GNOME):** global hotkey tiers —
  native (`global-hotkey`) on X11, XDG portal on Wayland sessions, and the
  Tier-3 compositor snippets copied from `Settings → Hotkeys` (the Niri
  opt-in `Apply to ~/.config/niri/config.kdl` write keeps a `.bak`);
  screenshots via grim/Niri/portal/`gnome-screenshot`; clipboard via
  `wl-paste`; keyring over the Secret Service; the peer-sync `pkexec`
  UFW/firewalld rule preview.
- **macOS:** `.app` bundling via `packaging/macos/build-macos-bundle.sh` +
  `Info.plist.template`; Tier-1 native hotkeys; `screencapture` backend;
  Unix-socket IPC; `osascript` notifications; Keychain Services; AI binaries —
  engine discovery is suffix-aware, but 1-click llama.cpp install still
  assumes Linux `.tar.gz` (macOS `.zip` assets are a recorded follow-up).
- **Windows:** packaging via `packaging/windows/package-windows.ps1` +
  `README-WINDOWS.txt`; Tier-1 native hotkeys; GDI screenshot capture
  (`ScreenshotBackend::WindowsGdi`); named-pipe single-instance IPC; WinRT
  toast notifications; `llama-server.exe`/`whisper-*.exe` discovery works,
  but `.zip` extraction and suffix-aware whisper install are the recorded
  follow-ups; secrets via Credential Manager.

**Licensing & dependencies.** GPL-3.0-or-later only: no proprietary or
GPL-incompatible dependencies, no secrets or telemetry in code, logs, or
fixtures. Adding any dependency requires an ADR in `docs/decisions/` first
(see ADR-0001–0010), and third-party notices belong in
`THIRD_PARTY_NOTICES.md`. Bundled fonts are OFL-1.1; keep glyph coverage
verified before using Unicode symbols in UI text.

Keep pull requests focused ("remaster", not overhaul), bind status/sync copy
to `AppState` rather than hardcoding strings, and never invent undocumented
Nothing cloud capabilities — implement only what `docs/` or an accepted ADR
says.
