# THIRD_PARTY_NOTICES.md — Essencia Desktop

Essencia is **GPL-3.0-or-later** (see `LICENSE`) and is an independent,
local-first desktop client. It is not affiliated with, endorsed by, or
sponsored by Nothing Technology Ltd, and ships no Nothing code, assets or
trademarks. This file tracks third-party licenses for the crates the desktop
app declares in `Cargo.toml`, mirroring
`../essencia-mobile/THIRD_PARTY_NOTICES.md`.

Versions and SPDX licenses below were read from the resolved `Cargo.lock` and
the crates.io manifests on 2026-12-27 via `cargo metadata --format-version 1`
(819 resolved packages; the full transitive graph is in `Cargo.lock`). The
2026-12-28 ADR-0110 addition (`argon2` + `blake2` / `password-hash` / `phc`
pulled in by `essencia-core`) is recorded in the transitive table below. Update
this file whenever a dependency is added, removed, or re-licensed — adding a
dependency needs an ADR in `docs/decisions/` first (AGENTS.md rules 6 and 10).

Settings → About shows a short license index; **this file is the source of
truth**, and a unit test in `src/ui/views/settings/about.rs` asserts that every
crate named in that card also appears here.

## Direct dependencies (`Cargo.toml`)

MIT / Apache-2.0 / BSD-3-Clause licensed crates are permissive and compatible
with distributing this combined work under GPL-3.0-or-later.

### Own workspace code (not third-party, GPL-3.0-or-later)

| Crate | Version | SPDX license | MSRV | Notes |
|---|---|---|---|---|
| essencia-core | 1.0.0 | GPL-3.0-or-later | 1.94 | `path = ../essencia-mobile/crates/essencia-core`, `default-features = false` (ADR-0008) |
| essencia-transport | 1.0.0 | GPL-3.0-or-later | 1.94 | `path = ../essencia-mobile/crates/essencia-transport`, `default-features = false` (ADR-0009) |

Because both are built with `default-features = false`, the optional `store`
(`rusqlite`/`libsqlite3-sys`) and `ffi` (`uniffi` family) features stay off and
nothing from them is linked into the desktop binary. The MPL-2.0 review for the
`uniffi` family is `../essencia-mobile/docs/decisions/0100-mpl-uniffi-review.md`
(ADR-0100); it applies to the mobile FFI boundary only.

### UI & rendering

| Crate | Version | SPDX license | MSRV | Notes |
|---|---|---|---|---|
| iced | 0.14.0 | MIT | 1.88 | features `image`, `svg`, `tokio`; defaults include wgpu, tiny-skia, wayland, x11, crisp, linux-theme-detection |

### Runtime, data & hashing

| Crate | Version | SPDX license | MSRV | Notes |
|---|---|---|---|---|
| tokio | 1.55.0 | MIT | 1.85 | `rt-multi-thread`, `macros`, `sync`, `net`, `io-util`, `time`, `fs`, `process` |
| sqlx | 0.9.1 | MIT OR Apache-2.0 | 1.94 | `default-features = false` + `sqlite`, `runtime-tokio`, `migrate` (ADR-0002) |
| serde | 1.0.230 | MIT OR Apache-2.0 | 1.71 | `derive` |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | 1.71 | |
| chrono | 0.4.46 | MIT OR Apache-2.0 | 1.62 | `clock`, `std`, `serde` only (ADR-0004) |
| uuid | 1.30.0 | Apache-2.0 OR MIT | 1.89 | `v4`, `v7` |
| base64 | 0.22.1 | MIT OR Apache-2.0 | 1.48 | Pairing payloads |
| sha2 | 0.11.3 | MIT OR Apache-2.0 | 1.88 | SHA-256 for pairing/hash checks |

### Networking & peer sync

| Crate | Version | SPDX license | MSRV | Notes |
|---|---|---|---|---|
| reqwest | 0.13.5 | MIT OR Apache-2.0 | 1.85 | `json`, `form`, `multipart` (local-AI HTTP / model downloads) |
| iroh | 1.7.0 | MIT OR Apache-2.0 | 1.91 | peer-sync transport (ADR-0009) |
| mdns-sd | 0.23.1 | Apache-2.0 OR MIT | 1.71 | LAN discovery |
| keyring | 4.2.0 | MIT OR Apache-2.0 | 1.88 | Secret Service / OS keyring (integrations layer only) |

### Platform, system & media

| Crate | Version | SPDX license | MSRV | Notes |
|---|---|---|---|---|
| arboard | 3.7.0 | MIT OR Apache-2.0 | 1.71 | clipboard read/write |
| cpal | 0.15.3 | Apache-2.0 | 1.70 | microphone capture for local STT |
| sherpa-onnx | 2.0.4 | Apache-2.0 | 1.70 | offline speaker diarization and voice embedding extraction (ADR-0011; statically links prebuilt ONNX Runtime, MIT) |
| global-hotkey | 0.11.0 | Apache-2.0 OR MIT | 1.77 | X11/Wayland/macOS/Windows global shortcuts (ADR-0007) |
| ashpd | 0.14.3 | MIT | 1.89 | Linux target only; `tokio` + `global_shortcuts` + `screenshot` + `file_chooser` (ADR-0007 Tier 2) |
| qrcode | 0.14.1 | MIT OR Apache-2.0 | 1.67 | `svg` only, `default-features = false` — pairing QR |
| tracing | 0.1.45 | MIT | 1.71 | instrumentation; no telemetry is sent |
| tracing-subscriber | 0.3.24 | MIT | 1.71 | `env-filter` only |

## Notable transitive licenses (`Cargo.lock`)

Only the license-sensitive ones are listed; anything else resolved is in
`Cargo.lock` under the same permissive terms.

| Crate | Version | SPDX license | Notes |
|---|---|---|---|
| wgpu / naga | 27.0.1 / 27.0.3 | MIT OR Apache-2.0 | GPU/text pipeline via iced |
| tiny-skia | 0.11.4 | BSD-3-Clause | software rasterizer fallback |
| cosmic-text / ab_glyph | 0.15.0 / 0.2.33 | MIT OR Apache-2.0 / Apache-2.0 | text shaping + rasterization |
| libsqlite3-sys | 0.40.0 | MIT | SQLite C sources compiled in via sqlx's resolved `sqlite-bundled` feature; the SQLite code itself is public domain |
| rustls / rustls-webpki / webpki-roots | 0.23.49 / 0.103.17 / 1.0.12 | Apache-2.0 OR ISC OR MIT / ISC / CDLA-Permissive-2.0 | TLS for reqwest; the root-certificate list is under CDLA-Permissive-2.0 |
| ring | 0.17.14 | Apache-2.0 AND ISC | crypto primitives behind rustls |
| aws-lc-rs / aws-lc-sys | 1.20.0 / 0.48.0 | ISC AND (Apache-2.0 OR ISC) / ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0) | TLS/crypto backend built from source (`AWS_LC_SYS_USE_SYSTEM=0`) |
| curve25519-dalek / x25519-dalek / ed25519-dalek | 5.1.1 / 3.0.0 / 3.0.0 | BSD-3-Clause | iroh + sync identities |
| chacha20poly1305 / postcard / zeroize | 0.11.0 / 1.2.0 / 1.9.2 | Apache-2.0 OR MIT (postcard also MIT OR Apache-2.0) | sealed envelopes, wire format, key hygiene |
| blake3 | 1.8.9 | CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception | content hashing via `essencia-core` |
| argon2 / blake2 / password-hash / phc | 0.6.0 / 0.11.0 / 0.6.1 / 0.6.1 | MIT OR Apache-2.0 (phc: Apache-2.0 OR MIT) | Argon2id passphrase KDF behind the ESSAKEY1 vault-key recovery envelope, pulled in by `essencia-core` (mobile ADR-0110, desktop parity 2026-12-28); pure Rust, no C toolchain |
| zbus / zvariant | 5.19.0 & 6.9.0 / 5.15.1 | MIT | D-Bus: ashpd portals, keyring Secret Service |
| alsa / coreaudio-rs / x11rb / wayland-client | 0.9.1 / 0.11.3 / 0.13.2 / 0.31.15 | Apache-2.0 OR MIT / MIT OR Apache-2.0 (mixed per crate) | platform backends for cpal/iced/global-hotkey, built only for the target OS |
| base64 | 0.23.1 | MIT OR Apache-2.0 | second resolved copy, pulled in transitively (direct dep is 0.22.1) |

No copyleft (GPL/LGPL) and no MPL-2.0 crate is linked into the desktop binary, so
the combined work is distributed under GPL-3.0-or-later without an MPL Larger-Work
split (see ADR-0100 in the mobile repo for why that case does not arise here).

## Fonts & reference material

The OFL-1.1 fonts are bundled in `assets/fonts/`. Each family directory ships
the TTF binaries plus the upstream `OFL.txt`. All binaries were verified as
valid TrueType (`0x00010000` sfnt header) and their embedded name tables
inspected; `src/ui/theme/fonts.rs` uses the exact embedded family names.

| Item | Bundled files | Upstream | License | Notes |
|---|---|---|---|---|
| Geist (ui family) | `assets/fonts/geist/Geist-Regular.ttf`, `Geist-SemiBold.ttf`, `OFL.txt` | <https://github.com/vercel/geist-font> | SIL Open Font License 1.1 (OFL-1.1) | Copyright 2024 The Geist Project Authors. Embedded family `Geist`; SemiBold via typographic subfamily name ID 17. |
| Geist Mono (mono family) | `assets/fonts/geist-mono/GeistMono-Regular.ttf`, `GeistMono-Medium.ttf`, `OFL.txt` | <https://github.com/vercel/geist-font> | SIL OFL-1.1 | Copyright 2024 The Geist Project Authors. Embedded family `Geist Mono`; Medium via name ID 17. |
| Doto (display family) | `assets/fonts/doto/Doto-Medium.ttf`, `OFL.txt` | <https://github.com/oliverlalan/Doto> (google/fonts mirror `ofl/doto`) | SIL OFL-1.1 | Copyright 2024 The Doto Project Authors. Static Medium instance (usWeightClass 500), derived offline with fontTools from the `Doto[ROND,wght]` variable original (OFL permits modified versions). Name table verified: ID 1 `Doto`, ID 2 `Medium`, ID 16 `Doto`, ID 17 `Medium` — the exact match for the `("Doto", Medium)` lookup in `src/ui/theme/fonts.rs`. The old variable `Doto.ttf` was removed: its default instance reports family `Doto Black` (weight 900), which fontdb rejected, silently falling back to Geist. |
| Newsreader (editorial family) | `assets/fonts/newsreader/Newsreader-Italic.ttf`, `OFL.txt` | <https://github.com/productiontype/Newsreader> | SIL OFL-1.1 | Copyright 2020 The Newsreader Project Authors. 16pt optical Italic; embedded family name `Newsreader 16pt`. |
| NDot / NType / Lettera | none | **Never bundled** | Proprietary Nothing typefaces; not redistributed, not referenced as shippable assets |
| vibe-nothing-ui-design | Referenced — concepts only | MIT license + trademark/proprietary-typeface carve-out: we take design concepts only, copy zero code, and ship no Nothing trademarks or proprietary typefaces |
| nothing-design-skill | Referenced — skill-pattern inspiration | MIT; methodology inspiration only, no code or assets reused |
| NThing-UI | Visual inspiration only | **No license / all rights reserved.** Zero code or asset reuse; nothing from it is copied, ported, or bundled |
| `assets/branding`, `assets/icons`, `assets/samples` | `assets/icons/*.svg` are our own geometric SVGs; `assets/samples/*` are local sample media; `assets/branding/essencia.svg` is the dot-matrix Pica logo | Original work / local fixtures | Our own GPL-3.0-or-later material; no third-party artwork |
| Nothing OS / Nothing marks | Referenced in docs as inspiration only | Not affiliated with Nothing; no Nothing code, assets, or trademarks are shipped |
| Optional speaker models (user-downloaded, never bundled) | `sherpa-onnx-pyannote-segmentation-3-0.onnx` (MIT) and `wespeaker_en_voxceleb_resnet34_LM.onnx` (Apache-2.0) | <https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0> / <https://github.com/k2-fsa/sherpa-onnx/releases/tag/speaker-recongition-models> | MIT / Apache-2.0 | Verified SHA-256 catalog downloads for Tape speaker separation (ADR-0011). |

Source-code availability (GPL-3.0 §6 / Apache-2.0 §4): this project's own source
is the public repository at each release tag, and `Cargo.lock` pins the exact
third-party versions above; every crate listed is fetched unmodified from
crates.io (`registry+https://github.com/rust-lang/crates.io-index`) with no
patches or vendoring.

Update this file whenever a dependency is added, removed, or re-licensed.
