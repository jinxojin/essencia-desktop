# ADR-0009: Peer Sync `iroh` P2P Transport, LAN mDNS Discovery, and QR Pairing

- **Status:** Accepted
- **Date:** 2026-12-12
- **Scope:** Phase B4b of desktop/mobile parity (`essencia-mobile/docs/DESKTOP_HANDOFF.md` D11 + `SYNC_PROTOCOL.md` §2, §5–§7): real peer-to-peer sync transport over `iroh` + LAN mDNS, QR code rendering for `ESSA1:` pairing payloads, persisted endpoint/X25519 keys in the OS keyring, and cross-device Settings → Sync now UX.
- **Supersedes / coordinates with:** desktop ADR-0008 (pure `essencia-core` adoption + layer isolation), mobile ADR-0002 (`iroh` direct transport), mobile ADR-0003 (`essencia-sync/v1` ALPN & peer authentication), mobile ADR-0004 (LAN mDNS `_essencia-sync._tcp.local.`), mobile ADR-0006 (persisted `iroh::SecretKey` + streaming blobs), mobile ADR-0007 (QR pairing & vault adoption rules).

## Context

Phase B1–B4a established Essencia Desktop's keyring sync identity, atomic SQLx dual-write outbox (`sync_events`), dual-stamp ingress (`PeerSyncService`), BLAKE3 media `BlobStore`, and the Settings → Peer Sync UI with copyable/pasteable `ESSA1:` text codes.

To sync directly with Essencia Mobile over LAN or `iroh` relays and let a phone pair via a single camera scan (SYNC_PROTOCOL §2):

1. Desktop must speak the **exact** length-prefixed framing (`Message`, `Ack`, `Decoder`, `encode_frame`) and chunked BLAKE3 blob protocol (`BlobExchange`, `BlobOffer`, `BlobSender`, `BlobReceiver`) defined in `essencia-mobile/crates/essencia-transport`.
2. Desktop must bind a stable `iroh` `EndpointId` (matching the `node_id` advertised inside its `ESSA1:` payload) and discover/advertise peers over LAN mDNS (`_essencia-sync._tcp.local.`) using the same `ALPN = b"essencia-sync/v1"`.
3. Desktop must render its `ESSA1:` payload as a scannable QR code in Settings → Peer Sync without adding heavy raster/image dependencies.
4. Per ADR-0008, `rusqlite`, `libsqlite3-sys` (via rusqlite), and `uniffi` must remain completely absent from `cargo tree -p essencia`.

## Decisions

### 1. Pure feature-gated `essencia-transport` adoption

`crates/essencia-transport` in `essencia-mobile` gates SQLite/rusqlite-coupled modules (`cursor`, `session`, `iroh_transport`, `lan_discovery`) behind a `store = ["essencia-core/store"]` feature (`default = ["store"]`), leaving `framing` and `blobs` pure. Desktop `Cargo.toml` adds:

```toml
essencia-transport = { path = "../essencia-mobile/crates/essencia-transport", default-features = false }
```

Desktop implements its async SQLx-backed `iroh` QUIC session driver and mDNS LAN discovery loop in Layer 4 (`src/integrations/peer_transport.rs`) driving Layer-5 `PeerSyncService` + `BlobStore`, guaranteeing 100% wire compatibility with mobile without duplicate codec logic and without pulling `rusqlite`.

Desktop mirrors mobile ADR-0002's bounded handshake: QUIC connection setup, stream accept, and the peer `Hello` share a ~10 s `HANDSHAKE_TIMEOUT`, and at most `MAX_PRE_AUTH_PENDING = 64` decoded frames may queue before `Hello`.

### 2. Layer-isolated transport and QR dependencies

| Crate | Version / Features | License | Layer / Justification |
|---|---|---|---|
| `essencia-transport` | path `../essencia-mobile/crates/essencia-transport`, `default-features = false` | GPL-3.0-or-later | L4/L5 only: canonical `Message`/`Ack`/`Decoder`/`Blob*` codecs (zero `store`/`rusqlite`) |
| `iroh` | `"1.6"` (matching mobile) | Apache-2.0 OR MIT | L4 only (`src/integrations/`): QUIC P2P endpoint + relay fallback on ALPN `b"essencia-sync/v1"` |
| `mdns-sd` | `"0.22"` (matching mobile) | MIT OR Apache-2.0 | L4 only (`src/integrations/`): LAN `_essencia-sync._tcp.local.` mDNS register + browse |
| `qrcode` | `"0.14"`, `default-features = false`, `features = ["svg"]` | MIT OR Apache-2.0 | L5 only (`src/services/peer_sync.rs`): pure-Rust QR → SVG string rendered via `iced::widget::svg` (no raster/font crate bloat) |

`tests/boundaries.rs` enforces that `essencia_transport` is reachable only from `src/services/` and `src/integrations/`, and `iroh` / `mdns_sd` are reachable only from `src/integrations/` (preserving Layer 1/2/3 isolation).

### 3. Persisted `iroh` & X25519 keys in OS Keyring

`SyncIdentity` (`src/integrations/peer_sync.rs`) persists optional `iroh_secret_b64` (`iroh::SecretKey` 32 bytes) and `x25519_secret_b64` (`[u8; 32]`) fields alongside `device_id` and `vault_b64` with `#[serde(default)]`:

- Existing Phase B1/B4a keyring entries upgrade seamlessly on load by minting and persisting missing keys once.
- Desktop's `ESSA1:` payload carries its stable `node_id = Some(endpoint_id.to_string())` and real X25519 public key.
- Peer sessions verify `conn.remote_id().to_string() == expected_node_id` whenever the paired peer record carries a `node_id` (matching mobile ADR-0003).
- `Debug` continues to redact all secret key material and `vault_b64`.

### 4. Foreground / On-Demand Sync & Pairing Adoption

- Settings → Peer Sync exposes a **Sync now** button and a toggleable/on-demand local LAN listener (`Listen for peers` / active while on Peer Sync or syncing) so desktop can act as dialer or listener against `essencia-mobile` without silent background polling when unused.
- **Vault mismatch guard (matching mobile ADR-0007 §4):** Pasting a peer's `ESSA1:` code whose `vault_key` differs from the local vault is rejected with an honest error if local user captures/events already exist, or adopts the peer's vault key when the local vault has zero non-sample user captures/events.

## Consequences

- **+** Full wire and UX parity between Essencia Desktop and Essencia Mobile over direct QUIC (`iroh`), LAN mDNS, `iroh` relay fallback, and single-scan `ESSA1:` QR codes.
- **+** Reuses mobile's `Message` / `Decoder` / `BlobSender` / `BlobReceiver` verbatim via `essencia-transport` `--no-default-features`; zero SQLite linkage conflicts.
- **−** Adds `iroh`, `mdns-sd`, and `qrcode` to desktop's dependency graph (already MIT/Apache-2.0; `iroh` and `mdns-sd` versions match `essencia-mobile` so workspace caches share builds).
