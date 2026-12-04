# THIRD_PARTY_NOTICES.md

Open Essential is GPL-3.0-or-later. This file tracks third-party licenses.
"Active" = declared in `Cargo.toml`; "Planned" = verified on crates.io in
Task 1A (see ADR-0001) but **not yet a dependency**.

## Active dependencies

| Crate | Version | License | MSRV | Notes |
|---|---|---|---|---|
| iced | 0.14.0 | MIT | 1.88 | Defaults: wgpu, tiny-skia, wayland, x11, crisp, linux-theme-detection |
| tracing | 0.1.44 | MIT | 1.65 | Instrumentation |
| tracing-subscriber | 0.3.23 | MIT | 1.65 | `env-filter` feature only |

MIT-licensed crates are compatible with GPL-3.0-or-later distribution of
this combined work.

## Planned dependencies (not yet in Cargo.toml)

| Crate | Version | License | MSRV | Notes |
|---|---|---|---|---|
| tokio | 1.54.1 | MIT | 1.85 | Async runtime (Phase 3) |
| rmcp | 3.12.1 | Apache-2.0 | 1.88 | MCP client (Phase 5) |
| reqwest | 0.13.5 | MIT OR Apache-2.0 | 1.85 | HTTP client (Phase 6) |
| serde | 1.0.229 | MIT OR Apache-2.0 | 1.56 | Serialization |
| serde_json | 1.0.154 | MIT OR Apache-2.0 | 1.71 | JSON |
| sqlx | 0.9.1 | MIT OR Apache-2.0 | 1.94 | SQLite (raises MSRV to 1.94 — needs ADR) |
| keyring | 4.2.0 | MIT OR Apache-2.0 | 1.88 | Default v1: zbus Secret Service |

## Fonts & reference material

The OFL-1.1 fonts are bundled in `assets/fonts/` (Phase 3, Task 3A). Each
family directory ships the TTF binaries plus the upstream `OFL.txt`. All
binaries were verified as valid TrueType (`0x00010000` sfnt header) and
their embedded name tables inspected; `src/ui/theme/fonts.rs` uses the exact
embedded family names.

| Item | Bundled files | Upstream | License | Notes |
|---|---|---|---|---|
| Geist (ui family) | `assets/fonts/geist/Geist-Regular.ttf`, `Geist-SemiBold.ttf`, `OFL.txt` | <https://github.com/vercel/geist-font> | SIL Open Font License 1.1 (OFL-1.1) | Embedded family `Geist`; SemiBold via typographic subfamily name ID 17. |
| Geist Mono (mono family) | `assets/fonts/geist-mono/GeistMono-Regular.ttf`, `GeistMono-Medium.ttf`, `OFL.txt` | <https://github.com/vercel/geist-font> | SIL OFL-1.1 | Embedded family `Geist Mono`; Medium via name ID 17. |
| Doto (display family) | `assets/fonts/doto/Doto-Medium.ttf`, `OFL.txt` | <https://github.com/oliverlalan/Doto> (google/fonts mirror `ofl/doto`) | SIL OFL-1.1 | Static Medium instance (usWeightClass 500), derived offline with fontTools from the `Doto[ROND,wght]` variable original (OFL permits modified versions). Name table verified: ID 1 `Doto`, ID 2 `Medium`, ID 16 `Doto`, ID 17 `Medium` — the exact match for the `("Doto", Medium)` lookup in `src/ui/theme/fonts.rs`. The old variable `Doto.ttf` was removed: its default instance reports family `Doto Black` (weight 900), which fontdb rejected, silently falling back to Geist. |
| Newsreader (editorial family) | `assets/fonts/newsreader/Newsreader-Italic.ttf`, `OFL.txt` | <https://github.com/productiontype/Newsreader> | SIL OFL-1.1 | 16pt optical Italic; embedded family name `Newsreader 16pt`. |
| NDot / NType / Lettera | none | **Never bundled** | Proprietary Nothing typefaces; not redistributed, not referenced as shippable assets |
| vibe-nothing-ui-design | Referenced — concepts only | MIT license + trademark/proprietary-typeface carve-out: we take design concepts only, copy zero code, and ship no Nothing trademarks or proprietary typefaces |
| nothing-design-skill | Referenced — skill-pattern inspiration | MIT; methodology inspiration only, no code or assets reused |
| NThing-UI | Visual inspiration only | **No license / all rights reserved.** Zero code or asset reuse; nothing from it is copied, ported, or bundled |
| `design/references/` | Currently empty | References are inspiration only; no bundled Nothing assets, trademarks, or proprietary artwork |
| Nothing OS / Nothing marks | Referenced in docs as inspiration only | Not affiliated with Nothing; no Nothing code, assets, or trademarks are shipped |

Update this file whenever a dependency is added, removed, or re-licensed.
