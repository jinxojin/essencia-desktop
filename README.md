<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/banner-light.svg">
  <img alt="Essencia Desktop" src="docs/assets/banner-dark.svg" width="560">
</picture>

<h3>Capture screenshots, voice, text, and links. Run AI on-device.</h3>

<p>Local-first Rust + Iced workspace with Essential Key quick capture, a managed local AI runtime, and opt-in encrypted peer sync.</p>

<p>No account. No Essencia cloud. No telemetry — offline by default, with opt-in Peer Sync and External AI. Free and open source under GPL-3.0.</p>

<p>
  <a href="https://github.com/jinxojin/essencia-desktop/releases"><img alt="Linux Packaged" src="https://img.shields.io/badge/Linux-Packaged-111111?style=flat-square&labelColor=262626"></a>
  <a href="docs/PLATFORM_SUPPORT.md"><img alt="macOS and Windows CI-built (testers welcome)" src="https://img.shields.io/badge/macOS%20%C2%B7%20Windows-CI--built%20(testers%20welcome)-111111?style=flat-square&labelColor=262626"></a>
  <a href="LICENSE"><img alt="License GPL-3.0" src="https://img.shields.io/badge/License-GPL--3.0-111111?style=flat-square&labelColor=262626"></a>
  <a href="#support"><img alt="Bitcoin tip jar" src="https://img.shields.io/badge/Bitcoin-tip%20jar-FFD400?style=flat-square&labelColor=262626"></a>
</p>

<p>
  <a href="#what-essencia-does"><strong>Features</strong></a> ·
  <a href="#managed-local-ai">Local AI</a> ·
  <a href="#peer-sync">Peer Sync</a> ·
  <a href="#backup">Backup</a> ·
  <a href="#build-from-source">Build from Source</a> ·
  <a href="#support">Support</a>
</p>

</div>

> Independent open-source app inspired by Nothing OS. Nothing Technology Ltd does not endorse, sponsor, or build Essencia.

> [!IMPORTANT]
> **Linux x86_64 is the primary tested platform today.** macOS arm64 (`macos-arm64.tar.gz`) and Windows x86_64 (`windows-x86_64.zip`) are **CI-built in GitHub Releases — untested on real hardware, hardware testers welcome**. See [`docs/PLATFORM_SUPPORT.md`](docs/PLATFORM_SUPPORT.md) for the 10-minute verification checklists.

## Demo

https://github.com/user-attachments/assets/5aa2899c-41d5-477a-9758-1a23a5e366b6

<sub>32-second 1080p 60fps demo · <a href="https://github.com/jinxojin/essencia-desktop/releases/download/v0.1.0/essencia-demo-16x9.mp4">Download MP4 (3.7 MB)</a></sub>

## Screenshots

Three core screens. Your captures stay on your machine by default — no account, no Essencia cloud, no telemetry; Peer Sync and External AI mode are explicit opt-ins.

| For You | Library | Detail Inspector |
| :---: | :---: | :---: |
| <img src="docs/assets/screen-for-you.png" width="100%" alt="For You overview with pending tasks and quick capture"> | <img src="docs/assets/screen-library.png" width="100%" alt="Library grid with notes, voice memos, screenshots, and links"> | <img src="docs/assets/screen-inspector.png" width="100%" alt="Detail Inspector with summary, tags, image preview, tasks, and collections"> |

## Download & Install

Prebuilt archives are published on [GitHub Releases](https://github.com/jinxojin/essencia-desktop/releases) alongside a unified `SHA256SUMS`.

- **Linux (x86_64, primary tested):** download `essencia-<ver>-linux-x86_64.tar.gz` and install with:
  ```sh
  tar -C /usr/local --strip-components=1 -xzf essencia-<ver>-linux-x86_64.tar.gz
  ```
  - **Portable AppImage:** `essencia-<ver>-linux-x86_64.AppImage` ships in the same release (pinned, SHA-256-verified `appimagetool`; built by [`packaging/appimage/`](packaging/appimage/)).
  - **Arch Linux / CachyOS (AUR recipe):** `essencia-desktop-bin` in [`packaging/aur/PKGBUILD`](packaging/aur/PKGBUILD) — release checklist in [`packaging/aur/README.md`](packaging/aur/README.md).
  - **Follow-up recipe:** Flatpak ([`packaging/flatpak/`](packaging/flatpak/)).
- **macOS (Apple Silicon) & Windows (x86_64):** download `essencia-<ver>-macos-arm64.tar.gz` or `essencia-<ver>-windows-x86_64.zip`. **CI-built, hardware testers welcome** — both are untested on real hardware and unsigned/ad-hoc signed; see [`docs/PLATFORM_SUPPORT.md`](docs/PLATFORM_SUPPORT.md) for first-launch instructions and 10-minute verification checklists. Homebrew Cask and Winget are planned after hardware verification.

---

## What Essencia Does

| Feature | What it does |
| --- | --- |
| **Quick Capture** | Screen grabs, voice memos, typed notes, and saved links via `Ctrl+N` (tap) / hold, with clipboard detection and a floating clipboard quick-capture card. |
| **Tape Mode** | Streaming recorder overlay ("Tape") with the EssenciaTapeDeck telemetry card — pack-aware 48px twin reels spinning asymmetrically (26 RPM / 1.12x take-up with 180ms spin-up / 250ms coast-to-stop inertia), centered `[Play/Pause]` + `MM:SS` transport, 12-square RMS meter, and an Essential Yellow cue bridge + reel glow envelope flashing on every marker drop (in-memory SVG, no canvas dep) — a single-line status header, an always-visible MARKERS card (wrapping `[+]` + read-only `[MM:SS]` pills), `M`/`Ctrl+M` markers, and a two-step Discard confirm for long takes that the guarded × close also arms; saved tapes are `tape`-tagged (legacy `meeting` read-compatible) and run chunked Whisper + a marker-agnostic kind classifier through Map-Reduce notes on one `key_points` schema; an honest fallback keeps transcript and markers and toasts once. Inspector shows seek-only marker pills with inline label relabeling (raw lines stripped from the plain body), an Overview | Ask tab for the grounded tape Q&A, and transcript stamp seek buttons; diarized tapes add a wrapped Speakers chip strip with tape-local rename, save-voice, and merge-with-another-speaker actions, and `Settings > Tape > Your voice` enrolls your voiceprint from recent voice notes or a 10-second sample; speaker models download or swap custom ONNX slots in `Settings > Local Models > Models > Speaker models`. |
| **Essential Key** | A compositor hotkey sends triggers to the single-instance app over single-instance IPC (Unix socket on Linux/macOS, named pipe on Windows): capture, voice, search, focus. |
| **On-device AI** | Extracts titles, summaries, tags, and dated tasks completely offline with managed `llama.cpp` + `whisper.cpp` engines and a deterministic fallback parser. |
| **Search & Collections** | FTS5 BM25 full-text search across captures and tasks, tags, smart collections, and auto-related captures. |
| **Encrypted P2P Sync** | Pair with [Essencia Mobile](https://github.com/jinxojin/essencia) or another machine via `ESSA2:` QR codes. Syncs directly over encrypted `iroh` QUIC on your LAN, with no central server. |
| **Backup & Portability** | One-click Markdown + JSON export with verified media sidecars, and a merge-by-id import that never wipes local data. |

---

## Managed Local AI

`Settings → Local Models` probes RAM and live free VRAM, recommends a preset, and installs everything with one **Download** click:

- **Lite** — Qwen 3.5 0.8B **Q6_K** + vision + Whisper base (~904 MB; shared with mobile).
- **Standard** — Qwen 3.5 2B **Q4_K_M** + vision + Whisper small.
- **Quality** — Qwen 3.5 4B **Q4_K_M** + vision + Whisper large-v3-turbo (~4.25 GB, 8 GB+ VRAM).
- **Custom** — bring your own `.gguf` files or URLs, with a header probe and optional external engines.

Engines run locally on `127.0.0.1`, auto-unload after idle, and failures surface as copyable stderr banners. Downloads are verified against pinned SHA-256 digests. Switching the Engine to **External** is an explicit opt-in that sends processed captures (screenshots included when vision is enabled, plus Tape Ask questions and transcript context) to your configured endpoint under its own policy — a plain-HTTP endpoint on a LAN/Tailscale host has no transport encryption.

---

## Peer Sync

`Settings → Peer Sync` pairs this workspace with your own [Essencia Mobile](https://github.com/jinxojin/essencia) devices over the LAN — no account, no server:

- **Pairing:** scannable QR + copyable `ESSA2:` code (v1 `ESSA1:` still decodes), paste-to-pair, and a global Accept/Decline banner for inbound pairing requests.
- **Vault conflicts:** Merge & pair (re-seal this log under the peer vault) or two-step Erase & pair — nothing is silently overwritten.
- **Vault-key recovery (mobile ADR-0110 parity):** export the vault key as one passphrase-sealed `.essencia-key` file (Argon2id + XChaCha20-Poly1305; shared ESSAKEY1 golden vectors with Mobile), restore it on a fresh desktop (direct adopt) or one with local data (Merge & re-seal vs two-step Erase & adopt), and rotate with an honest caveat — key material never joins `backup.json` and is never logged.
- **Transport:** `iroh` QUIC on `essencia-sync/v1` with mDNS discovery; LAN-only unless **Allow relay (VPN & 5G)** is explicitly enabled.
- **Sharing:** sealed, HLC/dual-stamped batches and BLAKE3 `blobs/<hash>` media that travels hash-only and is verified on arrival.

---

## Backup

`Settings → Storage → Export backup` writes a timestamped folder with a lossless `backup.json` plus human-readable Markdown (`TASKS.md`, `COLLECTIONS.md`, `captures/<slug>.md`) and, by default, a `media/<hash>` sidecar of verified blobs. `Import backup` merges by id — never replacing local data — and verifies sidecar media against its hash before ingest. Pure filesystem I/O, no network.

---

## Build from Source

> [!IMPORTANT]
> Linux x86_64 is the primary tested platform. macOS arm64 (`macos-arm64.tar.gz`) and Windows x86_64 (`windows-x86_64.zip`) are **CI-built in GitHub Releases — untested on real hardware, hardware testers welcome**. Help verify permissions, installers, and edge cases using [`docs/PLATFORM_SUPPORT.md`](docs/PLATFORM_SUPPORT.md).

Requirements: Rust **1.94+** (edition 2024), `cmake`, and a sibling `essencia-mobile` checkout for the shared `essencia-core` and `essencia-transport` path dependencies. Set `AWS_LC_SYS_USE_SYSTEM=0` so `aws-lc-sys` compiles from source on every OS.

```sh
git clone https://github.com/jinxojin/essencia-desktop.git
git clone https://github.com/jinxojin/essencia.git essencia-mobile
cd essencia-desktop
```

### Linux (Wayland or X11)

Install system build dependencies (`pkg-config`, `libasound2-dev`, `libxkbcommon-dev`, `libwayland-dev`, `libdbus-1-dev`, `cmake`, `nasm` on Debian/Ubuntu — Arch and Fedora commands are in [`CONTRIBUTING.md`](CONTRIBUTING.md)):

```sh
AWS_LC_SYS_USE_SYSTEM=0 cargo run
AWS_LC_SYS_USE_SYSTEM=0 cargo build --release
```

### macOS (Apple Silicon, macOS 13+) — Untested (maintainers needed)

Install Xcode Command Line Tools (`xcode-select --install`) and Homebrew `cmake` (`brew install cmake`; optional `librsvg` to rasterize `.icns`):

```sh
AWS_LC_SYS_USE_SYSTEM=0 cargo run
AWS_LC_SYS_USE_SYSTEM=0 cargo build --release
```

Optional `.app` bundle: run `packaging/macos/build-macos-bundle.sh`. Builds are ad-hoc signed; clear Gatekeeper on first launch with right-click → Open or `xattr -cr Essencia.app`.

### Windows (10/11, x86_64) — Untested (maintainers needed)

Install Visual Studio Build Tools (**Desktop development with C++** / MSVC + Windows SDK), plus `cmake` and `nasm` (for example, `choco install cmake nasm`). Then in PowerShell:

```powershell
$env:AWS_LC_SYS_USE_SYSTEM = "0"
cargo run
cargo build --release
```

Optional portable zip: run `.\packaging\windows\package-windows.ps1`. Builds are unsigned (SmartScreen → **More info** → **Run anyway**).

Launch options:

```sh
essencia --db <path>         # or: --memory, --dark, --view <view>, --overlay <overlay>
```

All five validation gates (`fmt`, `check`, `clippy -D warnings`, `test`, `build --release`) must pass with zero warnings; see `CONTRIBUTING.md`, `AGENTS.md`, and `docs/PLATFORM_SUPPORT.md`.

---

## Companion App

- **[Essencia Mobile](https://github.com/jinxojin/essencia)** (Android): the phone companion. Pairs with Essencia Desktop over encrypted LAN sync and shares the same Rust core and database schema.

---

## Support

Essencia is free and open source with no ads, accounts, or paid features. If you find it useful and want to support development voluntarily, you can buy me a coffee on [Ko-fi](https://ko-fi.com/essencia) or send a Bitcoin tip.

> [!TIP]
> Bitcoin (on-chain) tip jar — copy the address exactly:

```text
bc1qzl5k6fcvt8ddu87gcuz34vhrfs0yzym0mnxhqf
```

---

## Project Docs

- [`docs/PRODUCT.md`](docs/PRODUCT.md) — product principles and feature inventory
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — the strict 5-layer boundary model
- [`docs/DESIGN_SYSTEM.md`](docs/DESIGN_SYSTEM.md) and [`docs/COMPONENTS.md`](docs/COMPONENTS.md) — visual language
- [`docs/PLATFORM_SUPPORT.md`](docs/PLATFORM_SUPPORT.md) — cross-platform capability matrix and macOS/Windows build & verification checklists
- [`SECURITY.md`](SECURITY.md) — security model and private vulnerability reporting
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — development and PR checklist
- [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) — open-source licenses and notices