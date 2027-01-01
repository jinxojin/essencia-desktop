# PLATFORM_SUPPORT.md

Essencia Desktop targets Linux (primary), macOS (Apple Silicon), and Windows
(x86_64). CI (`.github/workflows/ci.yml`) runs `check`, `clippy`, boundary
tests, and unit/integration tests across `ubuntu-latest`, `macos-15`, and
`windows-latest`. Release packaging (`.github/workflows/release.yml`) builds
and publishes archives for all three platforms with a unified `SHA256SUMS`.

## Capability Matrix

| Capability | Linux (primary) | macOS (arm64, 13+) | Windows (x86_64, 10/11) |
| --- | --- | --- | --- |
| **Windowing & rendering** | iced 0.14 (Wayland incl. Niri, plus X11) | iced 0.14 (Metal via wgpu) | iced 0.14 (Win32 + DirectX/Vulkan via wgpu) |
| **App data directory** | `$XDG_DATA_HOME/essencia` (fallback `~/.local/share/essencia`) | `~/Library/Application Support/essencia` | `%LOCALAPPDATA%\essencia` (fallback `%USERPROFILE%\AppData\Local\essencia`) |
| **Screenshots** (`src/platform/screenshot.rs`) | Niri → `grim` → Spectacle → XDG Portal (`ashpd`) → `gnome-screenshot` | `screencapture -x` (requires Screen Recording permission) | `WindowsGdi` via hidden PowerShell (`VirtualScreen` PNG, `CREATE_NO_WINDOW`) |
| **Single-instance IPC** (`src/platform/ipc.rs`) | Unix-domain socket (`essencia --trigger <cmd>`) | Unix-domain socket (`essencia --trigger <cmd>`) | Windows named pipe (`\\.\pipe\essencia-<hash>`) |
| **OS notifications** (`src/platform/notifications.rs`) | In-app toast + best-effort `notify-send` | In-app toast + best-effort `osascript` `display notification` | In-app toast + best-effort WinRT toast via hidden PowerShell (`CREATE_NO_WINDOW`) |
| **Global hotkeys** (`src/platform/global_hotkeys.rs`) | 3-tier: X11 native (`global-hotkey`) · Wayland XDG portal (`ashpd`) · compositor IPC snippet (incl. opt-in Niri KDL apply) | Tier 1 native (`global-hotkey`, main-thread init); `Cmd` folding & rebind normalization | Tier 1 native (`global-hotkey`, main-thread init) |
| **Secrets / keyring** (`src/integrations/peer_sync.rs`) | Secret Service API (`keyring 4.2`: GNOME Keyring / KWallet) | Keychain Services (`keyring 4.2`) | Windows Credential Manager (`keyring 4.2`) |
| **Release packaging** (`.github/workflows/release.yml`) | `essencia-<ver>-linux-x86_64.tar.gz` + `essencia-<ver>-linux-x86_64.AppImage` (plus `packaging/aur/`, `packaging/appimage/` & `packaging/flatpak/` recipes) | `essencia-<ver>-macos-arm64.tar.gz` (ad-hoc signed `Essencia.app`, `essencia.icns`) | `essencia-<ver>-windows-x86_64.zip` (portable `essencia.exe` + `README-WINDOWS.txt`) |

## Distribution Channels

| Platform | Primary (available now) | Status | Follow-up channels |
| --- | --- | --- | --- |
| **Linux (x86_64)** | GitHub Releases (`essencia-<ver>-linux-x86_64.tar.gz`, `essencia-<ver>-linux-x86_64.AppImage`), AUR `essencia-desktop-bin` (`packaging/aur/`) | Tested, primary | Flathub (`packaging/flatpak/`) |
| **macOS (arm64, 13+)** | GitHub Releases (`essencia-<ver>-macos-arm64.tar.gz`) | CI-built, hardware testers welcome | Homebrew Cask (post-hardware verification) |
| **Windows (x86_64, 10/11)** | GitHub Releases (`essencia-<ver>-windows-x86_64.zip`) | CI-built, hardware testers welcome | Winget (post-hardware verification) |

## Platform Details

### Linux (primary)

- **Wayland (incl. Niri) & X11:** first-class. iced 0.14 defaults enable both
  wayland and x11 backends with HiDPI fractional scaling.
- **OS global hotkeys (ADR-0007, three tiers):**
  - **Tier 1 · Native** (`global-hotkey`): X11 registers `Super+Alt+E/R/K`
    (Capture/Voice/Search) directly; rebinds apply live from Settings → Hotkeys.
  - **Tier 2 · Wayland portal** (`ashpd` XDG `GlobalShortcuts`): tried first on
    every Wayland session; Settings opens the desktop's own shortcuts dialog.
  - **Tier 3 · Compositor IPC** (fallback): generates Niri, Hyprland, Sway, KDE,
    and GNOME config snippets calling `essencia --trigger capture|voice|search`
    over the single-instance Unix socket. On Niri, applying the managed KDL
    block is opt-in and writes a `.bak` backup first.
- **Audio input (PipeWire hosts):** recording validates ALSA candidates by
  actually building and playing the stream instead of trusting a reported
  config — plugin devices (`default`/`pipewire`/`pulse`) that enumerate but
  fail `snd_pcm_hw_params` are skipped for real hardware. A zero-sample
  take fails loudly (`NoSamples`) instead of queueing silent audio into
  Whisper, and failed starts clean up the draft WAV.
- **Secrets:** `keyring 4.2` uses Secret Service over D-Bus. Desktops without a
  daemon need `gnome-keyring` or `kwallet`; headless hosts fall back to an
  in-memory store so boot still succeeds.
- **Packaging:** release tarball + AppImage in `.github/workflows/release.yml`
  (pinned `appimagetool` 1.9.1, SHA-256-verified, `APPIMAGE_EXTRACT_AND_RUN=1`
  for FUSE-less runners); Flatpak recipe in `packaging/flatpak/`; AUR release
  checklist in `packaging/aur/README.md`.

### macOS (Apple Silicon, macOS 13+)

- Renders via Metal-backed wgpu on Apple Silicon.
- `packaging/macos/build-macos-bundle.sh` stages `Essencia.app` using
  `packaging/macos/Info.plist.template` (`io.essencia.Essencia`,
  `NSHighResolutionCapable`, `LSMinimumSystemVersion` `13.0`, microphone and
  screen-capture usage descriptions), rasterizes `essencia.icns` from
  `assets/branding/essencia.svg` via `rsvg-convert` (or `qlmanage`) + `sips` +
  `iconutil`, and applies an ad-hoc `codesign --force --deep --sign -`.
- Builds are ad-hoc signed (not notarized with a Developer ID certificate yet),
  so Gatekeeper requires right-click → Open or `xattr -cr Essencia.app` on first
  launch.
- Screenshots use `screencapture -x`; macOS will prompt for Screen Recording
  permission on first capture.
- OS notifications (due-task reminders and peer-sync pair requests) dispatch
  via `osascript` (`display notification`) with the in-app toast remaining
  authoritative.
- Native global hotkeys initialize synchronously on the main thread, and `Cmd`
  rebind combos normalize to `Super` (`Cmd+Alt+E` → `Super+Alt+E`).

### Windows (10/11 x86_64)

- Native Win32 window via iced; secrets via Windows Credential Manager; global
  hotkeys registered natively on the main thread via `global-hotkey`.
- Screenshots capture the virtual desktop (`VirtualScreen`) via hidden
  PowerShell (`System.Windows.Forms` / `System.Drawing`, `CREATE_NO_WINDOW`)
  without interpolating the destination path into the script.
- Single-instance IPC uses a SHA-256-derived Windows named pipe
  (`\\.\pipe\essencia-<16-hex>`).
- OS notifications (due-task reminders and peer-sync pair requests) dispatch
  WinRT toasts via hidden PowerShell (`ToastNotificationManager`, XML-escaped
  env vars, `CREATE_NO_WINDOW`); the in-app toast remains authoritative.
- `packaging/windows/package-windows.ps1` produces a portable zip containing
  `essencia.exe`, `README-WINDOWS.txt`, `LICENSE`, and `THIRD_PARTY_NOTICES.md`.
- Builds are unsigned (SmartScreen shows "More info" → "Run anyway").

## 10-Minute Hardware Verification Checklists

Run these checks on real hardware before promoting a release tag from
prerelease to stable.

### macOS (Apple Silicon)

- [ ] Download `essencia-<ver>-macos-arm64.tar.gz` and `SHA256SUMS`; verify
      checksum with `shasum -a 256 -c SHA256SUMS --ignore-missing`.
- [ ] Extract archive; confirm `Essencia.app`, `LICENSE`, and
      `THIRD_PARTY_NOTICES.md` exist and Finder displays the Essencia icon.
- [ ] Clear quarantine if needed (`xattr -cr Essencia.app`) or right-click →
      Open; confirm launch succeeds on macOS 13+.
- [ ] Confirm data dir created at `~/Library/Application Support/essencia` and
      Keychain prompt/storage works without errors on restart.
- [ ] Verify Retina HiDPI text/icon sharpness and smooth window resize.
- [ ] Trigger in-app screenshot capture; confirm Screen Recording permission
      prompt appears and PNG saves into the vault after granting.
- [ ] Trigger voice recording; confirm Microphone permission prompt appears and
      audio waveform responds.
- [ ] Test global hotkeys (`Super+Alt+E/R/K` and a live rebind in Settings →
      Hotkeys) plus `Cmd+K` / `Cmd+,` in-app shortcuts.
- [ ] Launch a second `Essencia.app/Contents/MacOS/essencia --trigger search`
      while running; confirm single-instance IPC focuses/triggers the existing
      window.
- [ ] Confirm peer sync pairing UI opens, due-task reminder fires both an
      in-app toast and a macOS notification, and quitting cleanly leaves no
      orphan process.

### Windows (10/11 x64)

- [ ] Download `essencia-<ver>-windows-x86_64.zip` and `SHA256SUMS`; verify
      SHA-256 via `Get-FileHash .\essencia-<ver>-windows-x86_64.zip -Algorithm SHA256`.
- [ ] Extract zip; confirm `essencia.exe`, `README-WINDOWS.txt`, `LICENSE`, and
      `THIRD_PARTY_NOTICES.md` are present.
- [ ] Launch `essencia.exe` (via SmartScreen "More info" → "Run anyway" on
      unsigned builds); confirm window renders cleanly with no console flicker.
- [ ] Confirm data dir created at `%LOCALAPPDATA%\essencia` and Credential
      Manager stores peer-sync identity across restart.
- [ ] Test HiDPI scaling (e.g. 125%–200% display scale) and window resize.
- [ ] Create a note and a timed task; restart and verify SQLite persistence.
- [ ] Test native global hotkeys (`Super+Alt+E/R/K` and a live rebind in
      Settings → Hotkeys) from another focused app.
- [ ] Trigger voice recording and confirm microphone input works (if present).
- [ ] Trigger screenshot capture and confirm a PNG of the virtual screen saves
      into the vault without flashing a PowerShell console window.
- [ ] Launch a second `essencia.exe --trigger search` while running and confirm
      single-instance named-pipe IPC triggers the existing window.
- [ ] Confirm due-task reminder fires an in-app toast and Windows toast
      notification, optional Local AI model download path resolves under
      `%LOCALAPPDATA%\essencia\models`, and app exits cleanly.

## Notes

- **MSRV:** `1.94` (edition 2024, `sqlx 0.9`; see `Cargo.toml`).
- `src/platform` is the only layer allowed to know about OS/window-system
  specifics; feature code stays portable.
