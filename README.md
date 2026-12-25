<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/banner-light.svg">
  <img alt="Essencia Desktop" src="docs/assets/banner-dark.svg" width="560">
</picture>

<h3>Capture screenshots, voice, text, and links. Run AI on-device.</h3>

<p>Local-first Rust + Iced workspace with Essential Key quick capture, a managed local AI runtime, and opt-in encrypted peer sync.</p>

<p>No account. No cloud. No telemetry. Free and open source under GPL-3.0.</p>

<p>
  <a href="https://github.com/jinxojin/essencia-desktop/releases"><img alt="Linux Packaged" src="https://img.shields.io/badge/Linux-Packaged-111111?style=flat-square&labelColor=262626"></a>
  <a href="docs/PLATFORM_SUPPORT.md"><img alt="macOS and Windows Untested" src="https://img.shields.io/badge/macOS%20%C2%B7%20Windows-Untested%20(help%20wanted)-111111?style=flat-square&labelColor=262626"></a>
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
> **Linux is the only tested and packaged platform today.** macOS and Windows builds compile in CI, but they are **untested on real hardware** and need maintainers to verify and contribute fixes. Until then, releases only package Linux builds. See [`docs/PLATFORM_SUPPORT.md`](docs/PLATFORM_SUPPORT.md).

## Screenshots

Three core screens. Every capture stays on your machine.

| For You | Library | Quick Capture |
| :---: | :---: | :---: |
| <img src="docs/assets/screen-for-you.png" width="33%" alt="For You overview with pending tasks and quick capture"> | <img src="docs/assets/screen-library.png" width="33%" alt="Library grid with notes, voice memos, screenshots, and links"> | <img src="docs/assets/screen-quick-capture.png" width="33%" alt="Quick Capture modal over the For You task overview"> |

---

## What Essencia Does

| Feature | What it does |
| --- | --- |
| **Quick Capture** | Screen grabs, voice memos, typed notes, and saved links via `Ctrl+N` (tap) / hold, with clipboard detection and a floating clipboard quick-capture card. |
| **Essential Key** | A compositor hotkey sends triggers to the single-instance app over single-instance IPC (Unix socket on Linux/macOS, named pipe on Windows): capture, voice, search, focus. |
| **On-device AI** | Extracts titles, summaries, tags, and dated tasks completely offline with managed `llama.cpp` + `whisper.cpp` engines and a deterministic fallback parser. |
| **Search & Collections** | FTS5 BM25 full-text search across captures and tasks, tags, smart collections, and auto-related captures. |
| **Encrypted P2P Sync** | Pair with [Essencia Mobile](https://github.com/jinxojin/essencia) or another machine via `ESSA2:` QR codes. Syncs directly over encrypted `iroh` QUIC on your LAN, with no central server. |
| **Backup & Portability** | One-click Markdown + JSON export with verified media sidecars, and a merge-by-id import that never wipes local data. |

---

## Managed Local AI

`Settings → Local AI` probes RAM and live free VRAM, recommends a preset, and installs everything with one **Download** click:

- **Lite** — Qwen 3.5 0.8B **Q6_K** + vision + Whisper base (~904 MB; shared with mobile).
- **Standard** — Qwen 3.5 2B **Q4_K_M** + vision + Whisper small (shared with mobile).
- **Quality** — Qwen 3.5 4B **Q4_K_M** + vision + Whisper large-v3-turbo (~4.25 GB, 8 GB+ VRAM).
- **Custom** — bring your own `.gguf` files or URLs, with a header probe and optional external engines.

Engines run locally on `127.0.0.1`, auto-unload after idle, and failures surface as copyable stderr banners. Downloads are verified against pinned SHA-256 digests.

---

## Peer Sync

`Settings → Peer Sync` pairs this workspace with your own [Essencia Mobile](https://github.com/jinxojin/essencia) devices over the LAN — no account, no server:

- **Pairing:** scannable QR + copyable `ESSA2:` code (v1 `ESSA1:` still decodes), paste-to-pair, and a global Accept/Decline banner for inbound pairing requests.
- **Vault conflicts:** Merge & pair (re-seal this log under the peer vault) or two-step Erase & pair — nothing is silently overwritten.
- **Transport:** `iroh` QUIC on `essencia-sync/v1` with mDNS discovery; LAN-only unless **Allow relay (VPN & 5G)** is explicitly enabled.
- **Sharing:** sealed, HLC/dual-stamped batches and BLAKE3 `blobs/<hash>` media that travels hash-only and is verified on arrival.

---

## Backup

`Settings → Storage → Export backup` writes a timestamped folder with a lossless `backup.json` plus human-readable Markdown (`TASKS.md`, `COLLECTIONS.md`, `captures/<slug>.md`) and, by default, a `media/<hash>` sidecar of verified blobs. `Import backup` merges by id — never replacing local data — and verifies sidecar media against its hash before ingest. Pure filesystem I/O, no network.

---

## Build from Source

> [!IMPORTANT]
> Only Linux builds are tested and packaged for release right now. macOS and Windows build paths compile in CI, but need maintainers with real hardware to test, verify permissions/installers, and contribute fixes — see [`docs/PLATFORM_SUPPORT.md`](docs/PLATFORM_SUPPORT.md).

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

Essencia is free and open source with no ads, accounts, or paid features. If you find it useful and want to support development voluntarily, you can send a Bitcoin tip.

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