# Security Policy

## Supported Versions

Essencia Desktop is pre-1.0. Security fixes target the latest release on `main`. Older tags do not receive backports until a supported release line exists.

## Reporting a Vulnerability

Do **not** open a public GitHub issue for a security vulnerability. This covers keyring storage, encrypted pairing/sync, backup import parsing, model downloads, external AI endpoint handling, and the single-instance IPC socket.

Report vulnerabilities privately with [GitHub Security Advisories](https://github.com/jinxojin/essencia-desktop/security/advisories/new). Include:

- Affected version/tag (or commit SHA) and OS/window-system version
- Clear reproduction steps or proof of concept
- Potential impact

Do **not** include personal captures, vault keys, pairing codes, or keyring credentials in reports.

## Security Model Overview

- **Identity & keys:** the peer-sync device identity (device id + vault key) lives strictly in the OS credential store (Secret Service on Linux, Keychain on macOS, Credential Manager on Windows) via `keyring 4.2`. The vault key is never written to SQLite, config files, or logs.
- **Peer Sync:** Essencia encrypts end to end (`X25519` + `ChaCha20-Poly1305`) over `iroh` QUIC with sealed, HLC/dual-stamped event batches. Sync stays LAN-only unless the user explicitly opts into the relay (`Allow relay (VPN & 5G)`). Inbound events whose header HLC (user or AI group) is more than 24 hours ahead of this device's wall clock are rejected at ingest — before any row, stamp, or log write — and sealed payloads are verified (vault key + header/payload id match) before the event is logged or the sync clock observes it.
- **Vault conflicts:** pairing two workspaces under different vault keys requires an explicit Merge & pair or two-step Erase & pair confirmation; nothing is silently overwritten.
- **Media & downloads:** synced media blobs are verified against their BLAKE3 content address on arrival. Curated local-AI model downloads are verified against pinned SHA-256 digests with an atomic rename on success.
- **Local scope:** engines run on `127.0.0.1` only, and single-instance IPC uses a Unix socket under `$XDG_RUNTIME_DIR` on Linux (or temp dir on macOS) and a named pipe (`\\.\pipe\essencia-<hash>`) on Windows. No account, no Essencia cloud, and no telemetry.
- **External AI mode (opt-in):** the managed local AI engines run on `127.0.0.1` only. Switching `Settings → Local Models → Engine` to **External** sends processed captures — including screenshots when vision is enabled, and Tape Ask questions with transcript context — to the configured OpenAI-compatible endpoint under that endpoint's own policy. A plain-HTTP endpoint on a LAN/Tailscale host carries no transport encryption; treat it as trusted infrastructure.

## Out of Scope

- Vulnerabilities in upstream `llama.cpp` / `whisper.cpp` binaries (report upstream).
- Social-engineering attacks against the user's own pairing codes.