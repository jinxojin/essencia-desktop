//! Layer-4 `iroh` P2P peer-sync transport + LAN mDNS discovery (Phase
//! B4b-1, ADR-0009).
//!
//! One QUIC connection on ALPN `essencia-sync/v1` carries the exact wire
//! protocol of `essencia-transport` (`Hello` / `Batch` / `Ack` /
//! `BlobWant` / `BlobBegin` / `BlobChunk` / `BlobEnd` / `BlobAck` /
//! `BlobPhaseDone` / `Done`): each side opens one bidirectional stream
//! carrying its outbound frames, and accepts the peer's stream on which
//! it writes `Ack`/`BlobAck` frames back. Peer authentication is the
//! paired `node_id` checked against `conn.remote_id()` before any batch
//! is applied (mobile ADR-0003).
//!
//! This layer owns sockets + mDNS only. Session state (event log paging,
//! cursors, blob store) lives behind [`PeerSyncBackend`], implemented by
//! the Layer-5 `PeerSyncService` — the transport never touches SQLite or
//! sealed-envelope contents beyond framing.

use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use essencia_core::crypto::VaultKey;
use essencia_core::ids::DeviceId;
use essencia_core::sync::{EventBatch, SyncEvent};
use essencia_transport::{
    BlobExchange, BlobReceiver, BlobSender, Decoder, Message, PairDecoder, PairMessage,
    PairRequestPayload, encode_frame, encode_pair_frame, open_pair_request,
};
use iroh::EndpointId;
use iroh::SecretKey;
use iroh::address_lookup::memory::MemoryLookup;
use iroh::address_lookup::{EndpointData, EndpointInfo};
use iroh::endpoint::presets::{Minimal, N0};
use iroh::endpoint::{Connection, Endpoint, RecvStream};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

/// The QUIC endpoint type, aliased so Layer-5 orchestration can name it
/// through this layer instead of importing the networking crate directly.
pub type PeerEndpoint = Endpoint;
/// The endpoint-id type, aliased for the same reason as [`PeerEndpoint`].
pub type PeerEndpointId = EndpointId;

/// Parses a paired `node_id` string back into an endpoint id.
pub fn parse_endpoint_id(raw: &str) -> Result<EndpointId, PeerTransportError> {
    raw.trim()
        .parse()
        .map_err(|_| err(format!("invalid peer node id: {raw:?}")))
}

/// ALPN for the sync protocol (mobile ADR-0002/0003). Frozen wire value,
/// identical to `essencia_transport::iroh_transport::ALPN`.
///
/// Unlike [`PAIR_ALPN`], that constant is *not* exported at the transport
/// crate root and the sibling module is `#[cfg(all(feature = "store",
/// feature = "iroh"))]`-gated; `Cargo.toml` consumes `essencia-transport`
/// with `default-features = false` (ADR-0008: `store` stays off so no
/// rusqlite/FFI link conflicts enter this sqlx binary). A direct
/// `assert_eq!` therefore cannot name it, so the
/// `frozen_sync_wire_values_match_the_sibling_transport_crate` test pins the
/// value against the sibling source instead.
pub const ALPN: &[u8] = b"essencia-sync/v1";
/// ALPN for vault-authenticated pair requests (`essencia-pair/v1`,
/// mobile Slice 1). Frozen wire value, identical to
/// `essencia_transport::PAIR_ALPN`.
pub const PAIR_ALPN: &[u8] = b"essencia-pair/v1";
/// How long the serving side waits for the user's Accept/Decline
/// decision (and for the request frame itself) before replying
/// `accepted: false`.
pub const PAIR_DECISION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// A vault-authenticated pair request, opened and node-checked by the
/// transport before any handler is prompted. Public material only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingPairRequest {
    /// Requesting device's id.
    pub device_id: DeviceId,
    /// Human label shown in the accept prompt.
    pub label: String,
    /// Requesting device's X25519 public key, URL-safe base64.
    pub public_key_b64: String,
    /// Requesting endpoint's id string; verified equal to the QUIC
    /// `remote_id` before prompting.
    pub node_id: String,
}

impl From<PairRequestPayload> for IncomingPairRequest {
    fn from(payload: PairRequestPayload) -> Self {
        Self {
            device_id: payload.device_id,
            label: payload.label,
            public_key_b64: payload.public_key_b64,
            node_id: payload.node_id,
        }
    }
}

/// Sends the user's pair decision back to the transport task waiting
/// on the response stream.
pub type PairDecisionSender = tokio::sync::oneshot::Sender<bool>;

/// Receives authenticated pair requests from the transport.
///
/// `on_pair_request` is called ONLY for a request that vault-opens and
/// whose claimed `node_id` equals the QUIC remote endpoint (wrong
/// vault / spoofed node / malformed public key are silently replied
/// `accepted: false` and never reach this trait). The handler stores
/// `decision` and sends the user's choice within
/// [`PAIR_DECISION_TIMEOUT`]; a dropped sender or timeout counts as a
/// decline. When the user accepts, `on_pair_accepted` runs BEFORE the
/// `accepted: true` reply is written, so persistence failures flip the
/// reply to `false` and a promptly-dialed follow-up sync session is
/// authenticated against already-persisted pairing state.
#[allow(async_fn_in_trait)]
pub trait PairRequestHandler: Send + Sync {
    /// Surface the prompt and arrange for `decision` to be sent.
    async fn on_pair_request(&self, request: IncomingPairRequest, decision: PairDecisionSender);
    /// Persist an accepted peer. `Err` flips the reply to declined.
    async fn on_pair_accepted(
        &self,
        request: &IncomingPairRequest,
    ) -> Result<(), PeerTransportError> {
        let _ = request;
        Ok(())
    }
}

/// What one accepted inbound connection turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcceptedOutcome {
    /// A full `essencia-sync/v1` session ran.
    Sync(SessionStats),
    /// A `essencia-pair/v1` connection was handled. `request` is
    /// `None` when the request was unauthenticated (wrong vault,
    /// spoofed `node_id`, malformed frame/key) and silently replied
    /// `accepted: false` without prompting; `Some` carries the
    /// authenticated payload with the final decision.
    Pair {
        request: Option<IncomingPairRequest>,
        accepted: bool,
    },
}

/// Best-effort desktop notification for a valid pair request.
///
/// Fires a non-blocking Linux `notify-send` (direct argv, never a
/// shell) and ignores every failure — the in-app banner is the
/// authoritative prompt. Gated twice so unit tests can never pop a
/// real notification: `enabled` must be `true` AND the crate must not
/// be built under `cfg(test)`.
pub fn notify_pair_request_os(label: &str, enabled: bool) {
    if !enabled || cfg!(test) {
        return;
    }
    #[cfg(target_os = "linux")]
    {
        let body = format!("{label} wants to pair and sync");
        let _ = tokio::process::Command::new("notify-send")
            .arg("Essencia pair request")
            .arg(body)
            .spawn();
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = label;
    }
}
/// mDNS service type for Essencia sync peers (mobile ADR-0004; mdns-sd
/// 0.22 requires the full `._tcp.local.` suffix on register and browse).
/// Frozen wire value, identical to `essencia_transport::lan_discovery::
/// SERVICE_TYPE` — see [`ALPN`] for why that constant is pinned by source
/// guard rather than `assert_eq!` (the `lan-discovery` feature is off here).
pub const MDNS_SERVICE_TYPE: &str = "_essencia-sync._tcp.local.";
/// Cap on addresses taken from one announcement (spoof/bloat guard).
const MAX_ADDRS: usize = 16;
/// Outbound page size (matches `essencia_transport`/`PeerSyncService`).
const BATCH_LIMIT: i64 = 256;

/// Transport failures. Every variant is secret-free.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerTransportError(pub String);

impl std::fmt::Display for PeerTransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PeerTransportError {}

fn err(message: impl Into<String>) -> PeerTransportError {
    PeerTransportError(message.into())
}

/// What one session accomplished.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionStats {
    /// Outbound batch frames written.
    pub batches_sent: usize,
    /// Events inside those frames.
    pub events_sent: usize,
    /// Inbound events merged locally.
    pub applied: usize,
    /// Inbound events already known.
    pub duplicate: usize,
    /// Inbound events older than the local row.
    pub stale: usize,
    /// Inbound events that failed to open/validate locally.
    pub failed: usize,
    /// Blobs sent and ACKed `ok` by the peer.
    pub blobs_sent: usize,
    /// Blobs received and hash-verified.
    pub blobs_received: usize,
    /// Verified blob bytes received.
    pub blob_bytes_received: u64,
    /// Blobs that failed: rejected by the peer, corrupt, or missing.
    pub blob_failed: usize,
}

/// Outcome counters from the backend applying one inbound batch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InboundApplyStats {
    pub applied: usize,
    pub duplicate: usize,
    pub stale: usize,
    pub failed: usize,
}

/// Session state the transport driver needs from the layer above.
/// Implemented by `PeerSyncService` (Layer 5); test backends implement
/// it over plain vectors. The backend is used from a single session
/// task (never shared across threads mid-future), so plain `async fn`
/// trait methods are sufficient here.
#[allow(async_fn_in_trait)]
pub trait PeerSyncBackend: Send + Sync {
    /// This device's id (sent in `Hello`).
    fn device_id(&self) -> DeviceId;
    /// Shared vault key authenticating inbound pair requests
    /// (`open_pair_request`); never logged.
    fn pair_vault(&self) -> VaultKey;
    /// Paired `node_id` (iroh `EndpointId` string) for `peer`, if any —
    /// authenticated against `conn.remote_id()` before batches apply.
    async fn paired_node_id(&self, peer: &DeviceId) -> Option<String>;
    /// Next outbound page: log events with `seq > after_seq`, skipping
    /// events authored by `peer`, ascending.
    async fn export_events(
        &self,
        peer: &DeviceId,
        after_seq: i64,
        limit: i64,
    ) -> Result<Vec<SyncEvent>, PeerTransportError>;
    /// Apply one inbound batch (dual-stamp merge in the real backend).
    async fn apply_events(
        &self,
        events: &[SyncEvent],
    ) -> Result<InboundApplyStats, PeerTransportError>;
    /// Advance the resume cursor for `peer` past `last_event_id`.
    /// `false` when the event is not in the local log.
    async fn ack_event(
        &self,
        peer: &DeviceId,
        last_event_id: &str,
    ) -> Result<bool, PeerTransportError>;
    /// Current resume cursor for `peer` (0 = never synced).
    async fn cursor_for(&self, peer: &DeviceId) -> Result<i64, PeerTransportError>;
    /// Blobs this side offers / wants hashes for, recomputed post-batch
    /// (after both sides' `BatchesDone`) from the live workspace, so
    /// captures and `SyncPrefs` synced in this session shape the blob
    /// phase (mobile's dynamic exchange).
    async fn blob_exchange(&self) -> Result<BlobExchange, PeerTransportError>;
    /// Persist hash-verified blobs received this session.
    async fn store_blobs(&self, blobs: Vec<(String, Vec<u8>)>) -> Result<(), PeerTransportError>;
}

/// Authenticates a connected peer: when a paired `node_id` exists, the
/// QUIC remote endpoint id must equal it exactly (mobile ADR-0003).
pub fn authenticate_remote(
    remote: &EndpointId,
    expected_node_id: Option<&str>,
) -> Result<(), PeerTransportError> {
    match expected_node_id {
        Some(expected) if expected != remote.to_string() => {
            Err(err("peer endpoint does not match the paired device"))
        }
        _ => Ok(()),
    }
}

/// Shared in-process address table for tests / explicit addressing
/// (same stand-in mobile uses; LAN mDNS replaces it in production).
pub fn memory_lookup() -> MemoryLookup {
    MemoryLookup::new()
}

/// Binds a sync endpoint (no relay, `Minimal` preset) on `lookup`,
/// optionally with a persisted secret (stable `EndpointId`).
pub async fn bind_memory_endpoint(
    lookup: &MemoryLookup,
    secret: Option<SecretKey>,
) -> Result<Endpoint, PeerTransportError> {
    let mut builder = Endpoint::builder(Minimal)
        .address_lookup(lookup.clone())
        .alpns(vec![ALPN.to_vec(), PAIR_ALPN.to_vec()]);
    if let Some(secret) = secret {
        builder = builder.secret_key(secret);
    }
    builder
        .bind()
        .await
        .map_err(|e| err(format!("endpoint bind failed: {e}")))
}

/// Publishes `endpoint`'s bound sockets into `lookup`.
pub fn advertise_endpoint(lookup: &MemoryLookup, endpoint: &Endpoint) {
    // On Windows a QUIC socket bound to the unspecified address
    // (`0.0.0.0` / `[::]`) is not dialable, so map it to the matching
    // loopback address before advertising; on every other OS it is
    // reachable either way.
    let addrs: BTreeSet<SocketAddr> = endpoint
        .bound_sockets()
        .into_iter()
        .map(|addr| {
            if addr.ip().is_unspecified() {
                SocketAddr::new(
                    if addr.is_ipv4() {
                        IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
                    } else {
                        IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
                    },
                    addr.port(),
                )
            } else {
                addr
            }
        })
        .collect();
    lookup.add_endpoint_info(EndpointInfo::from_parts(
        endpoint.id(),
        EndpointData::from(addrs),
    ));
}

/// Running LAN (mDNS) discovery for one bound endpoint. Drop to stop.
pub struct LanDiscovery {
    daemon: ServiceDaemon,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for LanDiscovery {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// Binds an endpoint that registers + browses
/// `_essencia-sync._tcp.local.` via mDNS, feeding resolved peer
/// addresses into its lookup table (mobile ADR-0004). TXT carries only
/// public addressing (`device`, `node`, `addrs`); discovery is a hint,
/// never authority — paired-endpoint authentication happens per session.
pub async fn bind_lan_endpoint(
    device: &DeviceId,
    secret: Option<SecretKey>,
) -> Result<(Endpoint, LanDiscovery), PeerTransportError> {
    bind_lan_endpoint_with_relay(device, secret, false).await
}

/// Like [`bind_lan_endpoint`], but with opt-in relay: when `allow_relay`
/// is true the endpoint uses `presets::N0` (n0 relay + DNS/Pkarr
/// discovery + NAT hole-punching) for VPN / 5G reachability by
/// `EndpointId`; when false it keeps the LAN-only `presets::Minimal`
/// binding. Both paths attach the same mDNS `MemoryLookup`, so local
/// Wi-Fi discovery works either way (mirrors mobile's
/// `bind_endpoint_lan_with_relay`).
pub async fn bind_lan_endpoint_with_relay(
    device: &DeviceId,
    secret: Option<SecretKey>,
    allow_relay: bool,
) -> Result<(Endpoint, LanDiscovery), PeerTransportError> {
    let lookup = memory_lookup();
    let mut builder = if allow_relay {
        Endpoint::builder(N0)
    } else {
        Endpoint::builder(Minimal)
    }
    .address_lookup(lookup.clone())
    .alpns(vec![ALPN.to_vec(), PAIR_ALPN.to_vec()]);
    if let Some(secret) = secret {
        builder = builder.secret_key(secret);
    }
    let endpoint = builder
        .bind()
        .await
        .map_err(|e| err(format!("endpoint bind failed: {e}")))?;

    let daemon = ServiceDaemon::new().map_err(|e| err(format!("lan discovery daemon: {e}")))?;

    let sockets: Vec<SocketAddr> = endpoint.bound_sockets().into_iter().collect();
    let port = sockets.first().map(|s| s.port()).unwrap_or(9);
    let txt_addrs: Vec<String> = sockets
        .iter()
        .filter(|s| !s.ip().is_unspecified())
        .take(MAX_ADDRS)
        .map(|s| s.to_string())
        .collect();
    let txt_addrs = txt_addrs.join(",");
    let instance = device.to_string();
    let host = format!("essencia-{instance}.local.");
    let node = endpoint.id().to_string();
    let properties = [
        ("device", instance.as_str()),
        ("node", node.as_str()),
        ("addrs", txt_addrs.as_str()),
    ];
    let info = ServiceInfo::new(
        MDNS_SERVICE_TYPE,
        &instance,
        &host,
        &[] as &[IpAddr],
        port,
        &properties[..],
    )
    .map_err(|e| err(format!("lan discovery service info: {e}")))?
    .enable_addr_auto();
    daemon
        .register(info)
        .map_err(|e| err(format!("lan discovery register: {e}")))?;

    let receiver = daemon
        .browse(MDNS_SERVICE_TYPE)
        .map_err(|e| err(format!("lan discovery browse: {e}")))?;
    let task = tokio::task::spawn_blocking(move || {
        while let Ok(event) = receiver.recv() {
            if let ServiceEvent::ServiceResolved(resolved) = event
                && let Some((endpoint_id, addrs)) = parse_resolved(&resolved)
            {
                lookup.add_endpoint_info(EndpointInfo::from_parts(
                    endpoint_id,
                    EndpointData::from(addrs),
                ));
            }
        }
    });

    Ok((
        endpoint,
        LanDiscovery {
            daemon,
            task: Some(task),
        },
    ))
}

/// Parses one resolved announcement into `(EndpointId, socket addrs)`.
/// Strict shapes only: malformed records return `None`.
fn parse_resolved(
    resolved: &mdns_sd::ResolvedService,
) -> Option<(EndpointId, BTreeSet<SocketAddr>)> {
    let device = resolved.txt_properties.get_property_val_str("device")?;
    DeviceId::parse(device).ok()?;
    let node = resolved.txt_properties.get_property_val_str("node")?;
    let endpoint_id: EndpointId = node.parse().ok()?;

    let mut addrs: BTreeSet<SocketAddr> = BTreeSet::new();
    if let Some(txt) = resolved.txt_properties.get_property_val_str("addrs") {
        for part in txt.split(',').take(MAX_ADDRS) {
            if let Ok(addr) = part.trim().parse::<SocketAddr>()
                && !addr.ip().is_unspecified()
            {
                addrs.insert(addr);
            }
        }
    }
    for ip in resolved.addresses.iter().map(|scoped| scoped.to_ip_addr()) {
        if !ip.is_unspecified() && addrs.len() < MAX_ADDRS {
            addrs.insert(SocketAddr::new(ip, resolved.port));
        }
    }
    if addrs.is_empty() {
        return None;
    }
    Some((endpoint_id, addrs))
}

/// Dials a paired peer and runs a full symmetric sync + blob session.
/// Retries briefly (20s deadline) so a just-bound LAN endpoint can
/// finish mDNS resolution before the first dial lands.
pub async fn dial_and_sync<B: PeerSyncBackend>(
    endpoint: &Endpoint,
    peer: EndpointId,
    backend: &B,
) -> Result<SessionStats, PeerTransportError> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    let conn = loop {
        let attempt = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            endpoint.connect(peer, ALPN),
        )
        .await;
        match attempt {
            Ok(Ok(conn)) => break conn,
            Ok(Err(error)) => {
                if tokio::time::Instant::now() >= deadline {
                    return Err(err(format!("peer connect failed: {error}")));
                }
            }
            Err(_elapsed) => {
                if tokio::time::Instant::now() >= deadline {
                    return Err(err("peer unreachable after discovery retries"));
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    };
    run_session(conn, backend).await
}

/// Waits for one inbound peer connection and runs a full symmetric
/// sync + blob session on it. Pair connections are refused here —
/// dual-ALPN listeners use [`accept_next`].
pub async fn accept_and_sync<B: PeerSyncBackend>(
    endpoint: &Endpoint,
    backend: &B,
) -> Result<SessionStats, PeerTransportError> {
    // Retry past transient refused/aborted incoming handshakes (e.g. a
    // peer's 2s LAN discovery-retry loop cancelling an in-flight QUIC
    // dial right as the next attempt lands) instead of tearing down the
    // whole LAN listener.
    let conn = loop {
        let incoming = endpoint
            .accept()
            .await
            .ok_or_else(|| err("no incoming connection"))?;
        let connecting = match incoming.accept() {
            Ok(connecting) => connecting,
            Err(error) => {
                tracing::warn!(%error, "ignoring refused incoming LAN connection");
                continue;
            }
        };
        match connecting.await {
            Ok(conn) => break conn,
            Err(error) => {
                tracing::warn!(%error, "ignoring aborted incoming LAN handshake");
                continue;
            }
        }
    };
    if conn.alpn() != ALPN {
        return Err(err("sync connection on the wrong ALPN"));
    }
    run_session(conn, backend).await
}

/// Waits for one inbound connection on either registered ALPN and
/// routes it by `conn.alpn()`: `essencia-sync/v1` runs a full session,
/// `essencia-pair/v1` runs the vault-authenticated pair handshake
/// against `handler` (see [`handle_pair_connection`]). The LAN
/// listener loops on this so an accepted pair request is immediately
/// followed by the phone's sync session.
pub async fn accept_next<B: PeerSyncBackend, H: PairRequestHandler>(
    endpoint: &Endpoint,
    backend: &B,
    handler: &H,
    notify_os: bool,
) -> Result<AcceptedOutcome, PeerTransportError> {
    // Retry past transient refused/aborted incoming handshakes (e.g. a
    // peer's 2s LAN discovery-retry loop cancelling an in-flight QUIC
    // dial right as the next attempt lands) instead of tearing down the
    // whole LAN listener.
    let conn = loop {
        let incoming = endpoint
            .accept()
            .await
            .ok_or_else(|| err("no incoming connection"))?;
        let connecting = match incoming.accept() {
            Ok(connecting) => connecting,
            Err(error) => {
                tracing::warn!(%error, "ignoring refused incoming LAN connection");
                continue;
            }
        };
        match connecting.await {
            Ok(conn) => break conn,
            Err(error) => {
                tracing::warn!(%error, "ignoring aborted incoming LAN handshake");
                continue;
            }
        }
    };
    if conn.alpn() == PAIR_ALPN {
        let vault = backend.pair_vault();
        let (request, accepted) = handle_pair_connection(conn, &vault, handler, notify_os).await;
        return Ok(AcceptedOutcome::Pair { request, accepted });
    }
    if conn.alpn() != ALPN {
        return Err(err("incoming connection on an unknown ALPN"));
    }
    let stats = run_session(conn, backend).await?;
    Ok(AcceptedOutcome::Sync(stats))
}

/// Sends a vault-sealed pair request to `peer` on [`PAIR_ALPN`] and
/// waits up to [`PAIR_DECISION_TIMEOUT`] for the decision (dialing
/// retries for 20s while discovery resolves, mirroring mobile).
/// `payload.node_id` must be this endpoint's own id.
/// `Ok(false)` covers declines and silent unauthenticated rejections.
pub async fn send_pair_request(
    endpoint: &Endpoint,
    peer: EndpointId,
    payload: &PairRequestPayload,
    vault: &VaultKey,
) -> Result<bool, PeerTransportError> {
    let sealed =
        essencia_transport::seal_pair_request(payload, vault).map_err(|e| err(format!("{e}")))?;
    let frame =
        encode_pair_frame(&PairMessage::Request { sealed }).map_err(|e| err(format!("{e}")))?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    let conn = loop {
        let attempt = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            endpoint.connect(peer, PAIR_ALPN),
        )
        .await;
        match attempt {
            Ok(Ok(conn)) => break conn,
            Ok(Err(error)) => {
                if tokio::time::Instant::now() >= deadline {
                    return Err(err(format!("pair peer connect failed: {error}")));
                }
            }
            Err(_elapsed) => {
                if tokio::time::Instant::now() >= deadline {
                    return Err(err("pair peer unreachable after discovery retries"));
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    };
    if conn.remote_id() != peer {
        return Err(err("pair peer endpoint does not match the dialed node"));
    }
    let (mut send, mut recv) = conn
        .open_bi()
        .await
        .map_err(|e| err(format!("pair stream open failed: {e}")))?;
    send.write_all(&frame)
        .await
        .map_err(|e| err(format!("pair stream write failed: {e}")))?;
    // Half-close: the request is complete; the serving side keeps the
    // connection alive until we have read its response.
    send.finish()
        .map_err(|e| err(format!("pair stream finish failed: {e}")))?;
    let waited =
        tokio::time::timeout(PAIR_DECISION_TIMEOUT, read_one_pair_message(&mut recv)).await;
    match waited {
        Err(_elapsed) => Err(err("pair response timed out")),
        Ok(Err(error)) => Err(error),
        Ok(Ok(Some(PairMessage::Response { accepted }))) => Ok(accepted),
        Ok(Ok(Some(_))) => Err(err("unexpected pair message")),
        Ok(Ok(None)) => Err(err("peer closed without a pair response")),
    }
}

/// Handles one `essencia-pair/v1` connection: reads the sealed
/// request (60s bound), vault-opens it, requires
/// `payload.node_id == conn.remote_id()` and a well-formed 32-byte
/// public key, prompts `handler` (with a best-effort OS notification
/// when `notify_os`), waits up to 60s for the decision, persists via
/// `on_pair_accepted` on accept, and replies
/// `PairMessage::Response { accepted }`. Unauthenticatable requests
/// are silently replied `accepted: false` and return `(None, false)`
/// without ever prompting.
pub async fn handle_pair_connection<H: PairRequestHandler>(
    conn: Connection,
    vault: &VaultKey,
    handler: &H,
    notify_os: bool,
) -> (Option<IncomingPairRequest>, bool) {
    if conn.alpn() != PAIR_ALPN {
        return (None, false);
    }
    let remote = conn.remote_id();
    let (mut send, mut recv) = match conn.accept_bi().await {
        Ok(pair) => pair,
        Err(_) => return (None, false),
    };
    let message =
        match tokio::time::timeout(PAIR_DECISION_TIMEOUT, read_one_pair_message(&mut recv)).await {
            Ok(Ok(Some(message))) => message,
            // Timeout, closed-before-request, or undecodable frame: reply
            // false best-effort and never prompt.
            _ => {
                reply_pair(&mut send, false).await;
                wait_peer_gone(&conn).await;
                return (None, false);
            }
        };
    let sealed = match message {
        PairMessage::Request { sealed } => sealed,
        PairMessage::Response { .. } => {
            reply_pair(&mut send, false).await;
            wait_peer_gone(&conn).await;
            return (None, false);
        }
    };
    let payload = match open_pair_request(&sealed, vault) {
        Ok(payload) => payload,
        Err(_) => {
            reply_pair(&mut send, false).await;
            wait_peer_gone(&conn).await;
            return (None, false);
        }
    };
    if payload.node_id != remote.to_string() || !public_key_well_formed(&payload.public_key_b64) {
        reply_pair(&mut send, false).await;
        wait_peer_gone(&conn).await;
        return (None, false);
    }
    let request = IncomingPairRequest::from(payload);
    notify_pair_request_os(&request.label, notify_os);
    let (decision_tx, decision_rx) = tokio::sync::oneshot::channel::<bool>();
    handler.on_pair_request(request.clone(), decision_tx).await;
    let mut accepted = matches!(
        tokio::time::timeout(PAIR_DECISION_TIMEOUT, decision_rx).await,
        Ok(Ok(true))
    );
    if accepted && handler.on_pair_accepted(&request).await.is_err() {
        accepted = false;
    }
    reply_pair(&mut send, accepted).await;
    wait_peer_gone(&conn).await;
    (Some(request), accepted)
}

/// `true` when the base64 is URL-safe (padded or not) decoding to a
/// 32-byte X25519 public key.
fn public_key_well_formed(raw: &str) -> bool {
    decode_public_key(raw).is_some_and(|bytes| bytes.len() == 32)
}

/// Decodes a URL-safe base64 public key (unpadded preferred, padded
/// accepted). `None` for undecodable input.
pub fn decode_public_key(raw: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(raw.as_bytes()).ok().or_else(|| {
        base64::engine::general_purpose::URL_SAFE
            .decode(raw.as_bytes())
            .ok()
    })
}

/// Writes one pair response and finishes the send stream (best
/// effort — the decision may already be undeliverable).
async fn reply_pair(send: &mut iroh::endpoint::SendStream, accepted: bool) {
    if let Ok(frame) = encode_pair_frame(&PairMessage::Response { accepted }) {
        let _ = send.write_all(&frame).await;
    }
    let _ = send.finish();
}

/// Keeps the serving connection alive until the requester goes away
/// (it drops its connection after reading the response), so a
/// buffered reply is never reset by an early local drop. Bounded.
async fn wait_peer_gone(conn: &Connection) {
    let _ = tokio::time::timeout(std::time::Duration::from_secs(10), conn.closed()).await;
}

/// Reads exactly one pair message (or `None` on clean EOF).
async fn read_one_pair_message(
    recv: &mut RecvStream,
) -> Result<Option<PairMessage>, PeerTransportError> {
    let mut decoder = PairDecoder::default();
    let mut buf = vec![0u8; 8 * 1024];
    loop {
        match recv.read(&mut buf).await {
            Ok(Some(n)) => {
                let messages = decoder
                    .push(&buf[..n])
                    .map_err(|e| err(format!("pair frame decode failed: {e}")))?;
                if let Some(first) = messages.into_iter().next() {
                    return Ok(Some(first));
                }
            }
            Ok(None) => return Ok(None),
            Err(iroh::endpoint::ReadError::ConnectionLost(
                iroh::endpoint::ConnectionError::ApplicationClosed(_),
            )) => return Ok(None),
            Err(e) => return Err(err(format!("pair stream read failed: {e}"))),
        }
    }
}

fn frame_err(e: impl std::fmt::Display) -> PeerTransportError {
    err(format!("frame codec failed: {e}"))
}

/// Runs the role-symmetric session on an established connection:
/// `Hello`, batches (one in flight, ACK-gated), `BatchesDone`,
/// `BlobWant`, blobs (one in flight, ACK-gated, only hashes the peer
/// asked for), `BlobPhaseDone`, `Done`. The blob phase starts only
/// after *both* sides signal `BatchesDone`: the exchange is then
/// recomputed from the post-batch workspace via
/// [`PeerSyncBackend::blob_exchange`], so a capture synced in this
/// session receives its blob in the same session and a `SyncPrefs`
/// flip applies immediately. Termination requires the peer's `Done` +
/// `BlobPhaseDone`; EOFs normally confirm completion, with a short
/// grace period once the protocol is complete.
pub async fn run_session<B: PeerSyncBackend>(
    conn: Connection,
    backend: &B,
) -> Result<SessionStats, PeerTransportError> {
    let mut stats = SessionStats::default();
    // Stream we opened: our outbound + the Ack stream returning to us.
    let (mut send, ack_recv) = conn
        .open_bi()
        .await
        .map_err(|e| err(format!("stream open failed: {e}")))?;
    let device = backend.device_id();
    // Announce ourselves before waiting for the peer's stream: a QUIC
    // peer learns of an opened stream only when bytes arrive.
    send.write_all(
        &encode_frame(&Message::Hello {
            device: device.clone(),
        })
        .map_err(frame_err)?,
    )
    .await
    .map_err(|e| err(format!("stream write failed: {e}")))?;
    // Stream the peer opened: its inbound + our Ack write-back.
    let (mut ack_send, mut inbound) = conn
        .accept_bi()
        .await
        .map_err(|e| err(format!("stream accept failed: {e}")))?;

    let mut inbound_decoder = Decoder::default();
    let mut inbound_buf = vec![0u8; 64 * 1024];

    // The peer's first frame must be its Hello (names the cursor key).
    let mut pending: Vec<Message> = Vec::new();
    let peer_device: DeviceId = loop {
        let (messages, eof) =
            read_more(&mut inbound_decoder, &mut inbound, &mut inbound_buf).await?;
        if eof {
            return Err(err("peer closed before its Hello"));
        }
        let mut hello: Option<DeviceId> = None;
        for message in messages {
            match message {
                Message::Hello { device } if hello.is_none() => hello = Some(device),
                other => pending.push(other),
            }
        }
        if let Some(device) = hello {
            break device;
        }
    };

    // Authenticate before a single batch is applied (ADR-0003).
    let expected = backend.paired_node_id(&peer_device).await;
    authenticate_remote(&conn.remote_id(), expected.as_deref())?;

    // Reader tasks own the recv streams from here on; awaiting a
    // channel is cancellation-safe and never drops a pulled chunk.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<StreamItem, PeerTransportError>>(64);
    tokio::spawn(forward_stream(inbound, tx.clone(), true));
    tokio::spawn(forward_stream(ack_recv, tx, false));

    let mut outbound_done = false;
    let mut awaiting_ack = false;
    let mut peer_done = false;
    let mut acks_written_back = false;
    let mut inbound_eof = false;
    let mut acks_eof = false;
    let mut blob_receiver = BlobReceiver::default();
    let mut peer_wanted: Option<Vec<String>> = None;
    let mut send_queue: std::collections::VecDeque<BlobSender> = std::collections::VecDeque::new();
    let mut current_sender: Option<BlobSender> = None;
    let mut awaiting_blob: Option<String> = None;
    let mut want_sent = false;
    let mut blob_phase_done_sent = false;
    let mut peer_blob_phase_done = false;
    // Post-batch blob phase: `BatchesDone` both ways gates the dynamic
    // recomputation of offers/wants from the live workspace.
    let mut batches_done_sent = false;
    let mut peer_batches_done = false;
    let mut missing_marked = false;
    let mut queue_built = false;
    let mut effective_exchange: Option<BlobExchange> = None;

    loop {
        for message in pending.drain(..) {
            match message {
                Message::Done => peer_done = true,
                Message::BatchesDone => peer_batches_done = true,
                Message::Hello { .. } => {}
                Message::Batch { batch } => {
                    let outcome = backend.apply_events(&batch.events).await?;
                    stats.applied += outcome.applied;
                    stats.duplicate += outcome.duplicate;
                    stats.stale += outcome.stale;
                    stats.failed += outcome.failed;
                    if let Some(last) = batch.events.last() {
                        let ack = essencia_transport::Ack {
                            acked_by: device.clone(),
                            for_device: batch.from.clone(),
                            last_event_id: last.event_id.clone(),
                        };
                        ack_send
                            .write_all(&encode_frame(&Message::Ack { ack }).map_err(frame_err)?)
                            .await
                            .map_err(|e| err(format!("stream write failed: {e}")))?;
                    }
                }
                Message::Ack { ack } => {
                    if ack.for_device == device {
                        backend
                            .ack_event(&ack.acked_by, ack.last_event_id.as_str())
                            .await?;
                    }
                    awaiting_ack = false;
                }
                Message::BlobWant { hashes } => {
                    // Queue building is deferred until after the drain:
                    // the effective offer may only become computable
                    // once this drain's `BatchesDone` is processed.
                    if peer_wanted.is_none() {
                        peer_wanted = Some(hashes);
                    }
                }
                blob_message @ (Message::BlobBegin { .. }
                | Message::BlobChunk { .. }
                | Message::BlobEnd { .. }) => {
                    let ack = blob_receiver
                        .handle(&blob_message)
                        .map_err(|e| err(format!("blob protocol failed: {e}")))?;
                    if let Some(ack) = ack {
                        if let Message::BlobAck { ok: true, .. } = &ack {
                            stats.blobs_received += 1;
                            stats.blob_bytes_received += blob_receiver
                                .completed()
                                .last()
                                .map(|(_, bytes)| bytes.len() as u64)
                                .unwrap_or(0);
                        }
                        ack_send
                            .write_all(&encode_frame(&ack).map_err(frame_err)?)
                            .await
                            .map_err(|e| err(format!("stream write failed: {e}")))?;
                    }
                }
                Message::BlobAck { hash, ok } => {
                    if awaiting_blob.as_deref() == Some(hash.as_str()) {
                        awaiting_blob = None;
                        if ok {
                            stats.blobs_sent += 1;
                        } else {
                            stats.blob_failed += 1;
                        }
                    }
                }
                Message::BlobPhaseDone => {
                    // Missing-hash marking waits for the post-drain
                    // dynamic computation (see `missing_marked`).
                    peer_blob_phase_done = true;
                }
            }
        }
        // Post-batch recomputation: once both sides finished their
        // batches, re-derive offers/wants from the live workspace
        // (captures + SyncPrefs synced this session included).
        if effective_exchange.is_none() && batches_done_sent && peer_batches_done {
            effective_exchange = Some(backend.blob_exchange().await?);
        }
        if peer_blob_phase_done
            && !missing_marked
            && let Some(exchange) = &effective_exchange
        {
            stats.blob_failed += blob_receiver.mark_missing(&exchange.wanted);
            missing_marked = true;
        }
        // Build the send queue from the peer's want list once the
        // effective offer is known.
        if !queue_built
            && let Some(wanted) = &peer_wanted
            && let Some(exchange) = &effective_exchange
        {
            queue_built = true;
            for offer in &exchange.offer {
                if wanted.iter().any(|h| h == offer.hash()) {
                    match offer.sender() {
                        Ok(sender) => send_queue.push_back(sender),
                        Err(_) => stats.blob_failed += 1,
                    }
                }
            }
        }
        let inbound_blob_complete = peer_blob_phase_done
            && missing_marked
            && effective_exchange.as_ref().is_some_and(|exchange| {
                exchange.wanted.iter().all(|hash| {
                    blob_receiver.completed().iter().any(|(h, _)| h == hash)
                        || blob_receiver.failed().contains(hash)
                })
            });
        if peer_done && inbound_blob_complete && !acks_written_back {
            ack_send
                .finish()
                .map_err(|e| err(format!("stream finish failed: {e}")))?;
            acks_written_back = true;
        }
        // BlobWant goes out only in the post-batch phase.
        if !want_sent
            && batches_done_sent
            && peer_batches_done
            && let Some(exchange) = &effective_exchange
        {
            send.write_all(
                &encode_frame(&Message::BlobWant {
                    hashes: exchange.wanted.clone(),
                })
                .map_err(frame_err)?,
            )
            .await
            .map_err(|e| err(format!("stream write failed: {e}")))?;
            want_sent = true;
        }
        if !outbound_done && !awaiting_ack {
            let cursor = backend.cursor_for(&peer_device).await?;
            let events = backend
                .export_events(&peer_device, cursor, BATCH_LIMIT)
                .await?;
            if events.is_empty() {
                if !batches_done_sent {
                    send.write_all(&encode_frame(&Message::BatchesDone).map_err(frame_err)?)
                        .await
                        .map_err(|e| err(format!("stream write failed: {e}")))?;
                    batches_done_sent = true;
                }
            } else {
                stats.batches_sent += 1;
                stats.events_sent += events.len();
                let batch = EventBatch::new(device.clone(), events);
                send.write_all(&encode_frame(&Message::Batch { batch }).map_err(frame_err)?)
                    .await
                    .map_err(|e| err(format!("stream write failed: {e}")))?;
                awaiting_ack = true;
            }
        }
        // One blob frame per iteration, one blob in flight per
        // direction, and only inside the post-batch blob phase.
        let mut sent_blob_frame = false;
        if batches_done_sent
            && peer_batches_done
            && peer_wanted.is_some()
            && awaiting_blob.is_none()
            && !blob_phase_done_sent
        {
            if current_sender.is_none() {
                current_sender = send_queue.pop_front();
            }
            if let Some(sender) = &mut current_sender
                && let Some(message) = sender.next_message()
            {
                let is_end = matches!(message, Message::BlobEnd { .. });
                let hash = sender.hash().to_string();
                send.write_all(&encode_frame(&message).map_err(frame_err)?)
                    .await
                    .map_err(|e| err(format!("stream write failed: {e}")))?;
                sent_blob_frame = true;
                if is_end {
                    awaiting_blob = Some(hash);
                    current_sender = None;
                }
            }
        }
        // Blob phase completion (both `BatchesDone` seen, peer's wants
        // answered): signal phase end, then `Done` + FIN.
        let blob_send_complete = batches_done_sent
            && peer_batches_done
            && peer_wanted.is_some()
            && queue_built
            && send_queue.is_empty()
            && current_sender.is_none()
            && awaiting_blob.is_none();
        if blob_send_complete && !blob_phase_done_sent {
            send.write_all(&encode_frame(&Message::BlobPhaseDone).map_err(frame_err)?)
                .await
                .map_err(|e| err(format!("stream write failed: {e}")))?;
            blob_phase_done_sent = true;
        }
        if blob_send_complete && blob_phase_done_sent && !outbound_done {
            send.write_all(&encode_frame(&Message::Done).map_err(frame_err)?)
                .await
                .map_err(|e| err(format!("stream write failed: {e}")))?;
            send.finish()
                .map_err(|e| err(format!("stream finish failed: {e}")))?;
            outbound_done = true;
        }
        if inbound_eof && acks_eof {
            break;
        }
        // While a blob is mid-flight (Begin sent, End not yet), the
        // peer sends nothing until `BlobEnd`, so waiting for an inbound
        // item here would deadlock a one-directional blob flow. A frame
        // was just written: loop straight back to write the next one.
        if sent_blob_frame && awaiting_blob.is_none() {
            continue;
        }
        // Once protocol-complete, give EOFs a short grace period, then
        // break regardless (a peer dropping its endpoint may never FIN).
        let protocol_complete =
            peer_done && inbound_blob_complete && outbound_done && blob_phase_done_sent;
        let item = if protocol_complete {
            match tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv()).await {
                Ok(item) => item,
                Err(_elapsed) => break,
            }
        } else {
            rx.recv().await
        };
        match item {
            Some(Ok(StreamItem::Msg(message))) => pending.push(message),
            Some(Ok(StreamItem::InboundEof)) => inbound_eof = true,
            Some(Ok(StreamItem::AckEof)) => acks_eof = true,
            Some(Err(error)) => {
                if peer_done && peer_blob_phase_done {
                    inbound_eof = true;
                    acks_eof = true;
                } else {
                    return Err(error);
                }
            }
            None => {
                inbound_eof = true;
                acks_eof = true;
            }
        }
    }
    if !peer_done {
        return Err(err("peer closed without Done"));
    }
    if !peer_blob_phase_done {
        return Err(err("peer closed without BlobPhaseDone"));
    }
    let received = blob_receiver.take_completed();
    if !received.is_empty() {
        backend.store_blobs(received).await?;
    }
    Ok(stats)
}

/// One item from a reader task: a decoded frame, or which stream hit EOF.
#[derive(Debug)]
enum StreamItem {
    Msg(Message),
    InboundEof,
    AckEof,
}

async fn forward_stream(
    mut recv: RecvStream,
    tx: tokio::sync::mpsc::Sender<Result<StreamItem, PeerTransportError>>,
    is_inbound: bool,
) {
    let mut decoder = Decoder::default();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match read_more(&mut decoder, &mut recv, &mut buf).await {
            Ok((messages, eof)) => {
                for message in messages {
                    if tx.send(Ok(StreamItem::Msg(message))).await.is_err() {
                        return;
                    }
                }
                if eof {
                    let item = if is_inbound {
                        StreamItem::InboundEof
                    } else {
                        StreamItem::AckEof
                    };
                    let _ = tx.send(Ok(item)).await;
                    return;
                }
            }
            Err(error) => {
                let _ = tx.send(Err(error)).await;
                return;
            }
        }
    }
}

async fn read_more(
    decoder: &mut Decoder,
    recv: &mut RecvStream,
    buf: &mut [u8],
) -> Result<(Vec<Message>, bool), PeerTransportError> {
    match recv.read(buf).await {
        Ok(Some(n)) => Ok((decoder.push(&buf[..n]).map_err(frame_err)?, false)),
        Ok(None) => Ok((Vec::new(), true)),
        // A peer that finished drops its Connection, surfacing as an
        // application close racing stream FINs; the protocol's own
        // `Done` frame is what proves the peer sent everything.
        Err(iroh::endpoint::ReadError::ConnectionLost(
            iroh::endpoint::ConnectionError::ApplicationClosed(_),
        )) => Ok((Vec::new(), true)),
        Err(e) => Err(err(format!("stream read failed: {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use essencia_core::crypto::{VaultKey, content_hash};
    use essencia_core::hlc::Hlc;
    use essencia_core::ids::EntityId;
    use essencia_core::sync::{EntityKind, Op};
    use essencia_transport::BlobOffer;
    use std::collections::{HashMap, HashSet};
    use std::sync::Mutex;

    struct FakeBackend {
        device: DeviceId,
        vault: VaultKey,
        log: Mutex<Vec<SyncEvent>>,
        applied: Mutex<Vec<SyncEvent>>,
        cursors: Mutex<HashMap<String, i64>>,
        paired_nodes: Mutex<HashMap<String, String>>,
        blobs: Mutex<HashMap<String, Vec<u8>>>,
        wanted: Vec<String>,
        /// Hashes that only become wanted once a batch has been applied
        /// (post-batch dynamic exchange proof).
        wanted_after_apply: Vec<String>,
        received: Mutex<Vec<(String, Vec<u8>)>>,
    }

    impl Default for FakeBackend {
        fn default() -> Self {
            Self {
                device: DeviceId::generate(),
                vault: VaultKey::generate(),
                log: Mutex::new(Vec::new()),
                applied: Mutex::new(Vec::new()),
                cursors: Mutex::new(HashMap::new()),
                paired_nodes: Mutex::new(HashMap::new()),
                blobs: Mutex::new(HashMap::new()),
                wanted: Vec::new(),
                wanted_after_apply: Vec::new(),
                received: Mutex::new(Vec::new()),
            }
        }
    }

    impl FakeBackend {
        fn new(device: DeviceId, log: Vec<SyncEvent>) -> Self {
            Self {
                device,
                log: Mutex::new(log),
                wanted: Vec::new(),
                ..Self::default()
            }
        }

        fn seq_of(&self, event_id: &str) -> Option<i64> {
            self.log
                .lock()
                .unwrap()
                .iter()
                .position(|e| e.event_id.as_str() == event_id)
                .map(|idx| idx as i64 + 1)
        }
    }

    impl PeerSyncBackend for FakeBackend {
        fn device_id(&self) -> DeviceId {
            self.device.clone()
        }

        fn pair_vault(&self) -> VaultKey {
            self.vault.clone()
        }

        async fn paired_node_id(&self, peer: &DeviceId) -> Option<String> {
            self.paired_nodes
                .lock()
                .unwrap()
                .get(peer.as_str())
                .cloned()
        }

        async fn export_events(
            &self,
            peer: &DeviceId,
            after_seq: i64,
            limit: i64,
        ) -> Result<Vec<SyncEvent>, PeerTransportError> {
            let log = self.log.lock().unwrap();
            Ok(log
                .iter()
                .enumerate()
                .filter(|(idx, event)| *idx as i64 + 1 > after_seq && event.device_id != *peer)
                .take(limit.max(0) as usize)
                .map(|(_, event)| event.clone())
                .collect())
        }

        async fn apply_events(
            &self,
            events: &[SyncEvent],
        ) -> Result<InboundApplyStats, PeerTransportError> {
            let mut applied = self.applied.lock().unwrap();
            let mut fresh = 0;
            for event in events {
                if !applied.iter().any(|e| e.event_id == event.event_id) {
                    applied.push(event.clone());
                    fresh += 1;
                }
            }
            Ok(InboundApplyStats {
                applied: fresh,
                ..InboundApplyStats::default()
            })
        }

        async fn ack_event(
            &self,
            peer: &DeviceId,
            last_event_id: &str,
        ) -> Result<bool, PeerTransportError> {
            match self.seq_of(last_event_id) {
                Some(seq) => {
                    let mut cursors = self.cursors.lock().unwrap();
                    let entry = cursors.entry(peer.as_str().to_owned()).or_insert(0);
                    if seq > *entry {
                        *entry = seq;
                    }
                    Ok(true)
                }
                None => Ok(false),
            }
        }

        async fn cursor_for(&self, peer: &DeviceId) -> Result<i64, PeerTransportError> {
            Ok(self
                .cursors
                .lock()
                .unwrap()
                .get(peer.as_str())
                .copied()
                .unwrap_or(0))
        }

        async fn blob_exchange(&self) -> Result<BlobExchange, PeerTransportError> {
            let blobs = self.blobs.lock().unwrap();
            let offer = blobs
                .iter()
                .map(|(hash, data)| BlobOffer::memory(hash.clone(), data.clone()))
                .collect();
            // Dynamic post-batch wants appear only after a batch landed.
            let mut wanted = self.wanted.clone();
            if !self.applied.lock().unwrap().is_empty() {
                for hash in &self.wanted_after_apply {
                    if !wanted.contains(hash) {
                        wanted.push(hash.clone());
                    }
                }
            }
            Ok(BlobExchange {
                offer,
                wanted,
                blob_dir: None,
            })
        }

        async fn store_blobs(
            &self,
            blobs: Vec<(String, Vec<u8>)>,
        ) -> Result<(), PeerTransportError> {
            self.received.lock().unwrap().extend(blobs);
            Ok(())
        }
    }

    fn sealed_event(vault: &VaultKey, device: &DeviceId, title: &str) -> SyncEvent {
        SyncEvent::seal(
            vault,
            device.clone(),
            Hlc::ZERO,
            EntityKind::Capture,
            EntityId::new().to_string(),
            Op::Upsert,
            &serde_json::json!({ "title": title }),
        )
        .unwrap()
    }

    async fn bind_pair(a: &FakeBackend, b: &FakeBackend) -> (Endpoint, Endpoint, MemoryLookup) {
        let lookup = memory_lookup();
        let endpoint_a = bind_memory_endpoint(&lookup, Some(SecretKey::generate()))
            .await
            .unwrap();
        let endpoint_b = bind_memory_endpoint(&lookup, Some(SecretKey::generate()))
            .await
            .unwrap();
        advertise_endpoint(&lookup, &endpoint_a);
        advertise_endpoint(&lookup, &endpoint_b);
        a.paired_nodes
            .lock()
            .unwrap()
            .insert(b.device.as_str().to_owned(), endpoint_b.id().to_string());
        b.paired_nodes
            .lock()
            .unwrap()
            .insert(a.device.as_str().to_owned(), endpoint_a.id().to_string());
        (endpoint_a, endpoint_b, lookup)
    }

    #[tokio::test]
    async fn two_endpoints_exchange_events_and_blobs_then_resume_empty() {
        let vault = VaultKey::generate();
        let device_a = DeviceId::generate();
        let device_b = DeviceId::generate();
        let event_a = sealed_event(&vault, &device_a, "from a");
        let event_b = sealed_event(&vault, &device_b, "from b");
        let blob_bytes = b"two-endpoint blob payload".to_vec();
        let blob_hash = content_hash(&blob_bytes);

        let backend_a = FakeBackend::new(device_a.clone(), vec![event_a.clone()]);
        backend_a
            .blobs
            .lock()
            .unwrap()
            .insert(blob_hash.clone(), blob_bytes.clone());
        let mut backend_b = FakeBackend::new(device_b.clone(), vec![event_b.clone()]);
        backend_b.wanted = vec![blob_hash.clone()];
        let (endpoint_a, endpoint_b, _lookup) = bind_pair(&backend_a, &backend_b).await;
        assert_eq!(ALPN, b"essencia-sync/v1");

        let session = async {
            tokio::join!(
                accept_and_sync(&endpoint_a, &backend_a),
                dial_and_sync(&endpoint_b, endpoint_a.id(), &backend_b),
            )
        };
        let (serve, dial) = tokio::time::timeout(std::time::Duration::from_secs(30), session)
            .await
            .expect("session completes");
        let serve = serve.expect("serve session ok");
        let dial = dial.expect("dial session ok");
        assert_eq!(serve.events_sent, 1);
        assert_eq!(dial.events_sent, 1);
        assert_eq!(serve.applied, 1);
        assert_eq!(dial.applied, 1);
        assert_eq!(serve.blobs_sent, 1);
        assert_eq!(dial.blobs_received, 1);
        assert_eq!(
            backend_a.applied.lock().unwrap()[0].event_id,
            event_b.event_id
        );
        assert_eq!(
            backend_b.applied.lock().unwrap()[0].event_id,
            event_a.event_id
        );
        assert_eq!(
            backend_b.received.lock().unwrap().as_slice(),
            [(blob_hash.clone(), blob_bytes.clone())]
        );

        // Resume: cursors advanced on Ack, so a second session is empty.
        let session2 = async {
            tokio::join!(
                accept_and_sync(&endpoint_a, &backend_a),
                dial_and_sync(&endpoint_b, endpoint_a.id(), &backend_b),
            )
        };
        let (serve2, dial2) = tokio::time::timeout(std::time::Duration::from_secs(30), session2)
            .await
            .expect("second session completes");
        assert_eq!(serve2.expect("serve2 ok").events_sent, 0);
        assert_eq!(dial2.expect("dial2 ok").events_sent, 0);
    }

    #[tokio::test]
    async fn post_batch_dynamic_want_receives_blob_in_same_session() {
        let vault = VaultKey::generate();
        let device_a = DeviceId::generate();
        let device_b = DeviceId::generate();
        let event_a = sealed_event(&vault, &device_a, "from a");
        let blob_bytes = b"post-batch dynamic blob".to_vec();
        let blob_hash = content_hash(&blob_bytes);

        let backend_a = FakeBackend::new(device_a.clone(), vec![event_a.clone()]);
        backend_a
            .blobs
            .lock()
            .unwrap()
            .insert(blob_hash.clone(), blob_bytes.clone());
        // B wants nothing up front: the hash becomes wanted only after
        // A's event is applied (post-batch recomputation). A pre-session
        // exchange would miss the blob entirely.
        let mut backend_b = FakeBackend::new(device_b.clone(), Vec::new());
        backend_b.wanted_after_apply = vec![blob_hash.clone()];
        let (endpoint_a, endpoint_b, _lookup) = bind_pair(&backend_a, &backend_b).await;

        let session = async {
            tokio::join!(
                accept_and_sync(&endpoint_a, &backend_a),
                dial_and_sync(&endpoint_b, endpoint_a.id(), &backend_b),
            )
        };
        let (serve, dial) = tokio::time::timeout(std::time::Duration::from_secs(30), session)
            .await
            .expect("session completes");
        let serve = serve.expect("serve session ok");
        let dial = dial.expect("dial session ok");
        assert_eq!(dial.applied, 1, "batch landed first: {dial:?}");
        assert_eq!(serve.blobs_sent, 1, "dynamic want answered: {serve:?}");
        assert_eq!(dial.blobs_received, 1, "same-session delivery: {dial:?}");
        assert_eq!(
            backend_b.received.lock().unwrap().as_slice(),
            [(blob_hash.clone(), blob_bytes.clone())]
        );
    }

    #[tokio::test]
    async fn endpoint_mismatch_is_rejected_before_any_batch_applies() {
        let vault = VaultKey::generate();
        let device_a = DeviceId::generate();
        let device_b = DeviceId::generate();
        let backend_a = FakeBackend::new(
            device_a.clone(),
            vec![sealed_event(&vault, &device_a, "from a")],
        );
        let backend_b = FakeBackend::new(
            device_b.clone(),
            vec![sealed_event(&vault, &device_b, "from b")],
        );
        let (endpoint_a, endpoint_b, _lookup) = bind_pair(&backend_a, &backend_b).await;
        // Poison A's expectation of B's node id.
        backend_a
            .paired_nodes
            .lock()
            .unwrap()
            .insert(device_b.as_str().to_owned(), "not-the-real-node".to_owned());

        let session = async {
            tokio::join!(
                accept_and_sync(&endpoint_a, &backend_a),
                dial_and_sync(&endpoint_b, endpoint_a.id(), &backend_b),
            )
        };
        let (serve, _dial) = tokio::time::timeout(std::time::Duration::from_secs(30), session)
            .await
            .expect("session resolves");
        let error = serve.expect_err("mismatched endpoint must be rejected");
        assert!(
            error.0.contains("does not match the paired device"),
            "unexpected error: {error}"
        );
        assert!(
            backend_a.applied.lock().unwrap().is_empty(),
            "no batch may apply before authentication"
        );
    }

    #[tokio::test]
    async fn lan_bind_with_secret_has_stable_endpoint_id() {
        assert_eq!(MDNS_SERVICE_TYPE, "_essencia-sync._tcp.local.");
        let device = DeviceId::generate();
        let secret = SecretKey::generate();
        let (endpoint, _disc) = bind_lan_endpoint(&device, Some(secret.clone()))
            .await
            .unwrap();
        let first = endpoint.id();
        assert_eq!(first.to_string(), secret.public().to_string());
        drop(endpoint);
        drop(_disc);
        let (endpoint, _disc) = bind_lan_endpoint(&device, Some(secret)).await.unwrap();
        assert_eq!(endpoint.id(), first);
    }

    #[tokio::test]
    async fn relay_flag_binds_cleanly_with_stable_endpoint_id() {
        // Both presets share the dual-ALPN (`ALPN` + `PAIR_ALPN`) +
        // mDNS lookup wiring in `bind_lan_endpoint_with_relay`; relay
        // on/off must bind cleanly and keep the secret-derived
        // EndpointId stable (mirrors mobile's lan_discovery test).
        let device = DeviceId::generate();
        let secret = SecretKey::generate();
        for allow_relay in [false, true] {
            let (endpoint, _disc) =
                bind_lan_endpoint_with_relay(&device, Some(secret.clone()), allow_relay)
                    .await
                    .unwrap();
            assert_eq!(endpoint.id().to_string(), secret.public().to_string());
            drop(_disc);
            endpoint.close().await;
        }
        // The legacy wrapper is the LAN-only (`false`) path.
        let (endpoint, _disc) = bind_lan_endpoint(&device, Some(secret.clone()))
            .await
            .unwrap();
        assert_eq!(endpoint.id().to_string(), secret.public().to_string());
        drop(_disc);
        endpoint.close().await;
    }

    #[test]
    fn authenticate_remote_checks_exact_node_id() {
        let endpoint_id: EndpointId = SecretKey::generate().public();
        assert!(authenticate_remote(&endpoint_id, None).is_ok());
        assert!(authenticate_remote(&endpoint_id, Some(&endpoint_id.to_string())).is_ok());
        assert!(authenticate_remote(&endpoint_id, Some("someone-else")).is_err());
    }

    #[test]
    fn parse_resolved_rejects_malformed_announcements() {
        fn resolved_with_txt(entries: &[(&str, &str)]) -> mdns_sd::ResolvedService {
            let info = ServiceInfo::new(
                MDNS_SERVICE_TYPE,
                "x",
                "essencia-x.local.",
                &[] as &[IpAddr],
                9,
                entries,
            )
            .unwrap();
            info.as_resolved_service()
        }
        let device = DeviceId::generate();
        good_parse(&resolved_with_txt(&[
            ("device", device.as_str()),
            ("node", &SecretKey::generate().public().to_string()),
            ("addrs", "192.0.2.10:4000"),
        ]));
        assert!(
            parse_resolved(&resolved_with_txt(&[
                ("device", "nope"),
                ("node", "whatever"),
                ("addrs", "192.0.2.1:1"),
            ]))
            .is_none()
        );
        assert!(
            parse_resolved(&resolved_with_txt(&[
                ("device", device.as_str()),
                ("node", "!!"),
                ("addrs", "192.0.2.1:1"),
            ]))
            .is_none()
        );
    }

    fn good_parse(resolved: &mdns_sd::ResolvedService) {
        let (id, addrs) = parse_resolved(resolved).expect("well-formed parses");
        assert_eq!(addrs.len(), 1);
        assert!(addrs.contains(&"192.0.2.10:4000".parse().unwrap()));
        let _ = id;
        let _seen: HashSet<String> = addrs.iter().map(|a| a.to_string()).collect();
    }

    /// Test pair handler: records prompts, answers with a canned
    /// decision, and on accept mirrors services persistence by
    /// registering the peer's node id in the desktop backend (which
    /// is what authenticates the follow-up sync session).
    struct TestPairHandler {
        accept: bool,
        desktop: std::sync::Arc<FakeBackend>,
        prompts: Mutex<Vec<IncomingPairRequest>>,
        persisted: Mutex<Vec<IncomingPairRequest>>,
    }

    impl TestPairHandler {
        fn new(accept: bool, desktop: std::sync::Arc<FakeBackend>) -> Self {
            Self {
                accept,
                desktop,
                prompts: Mutex::new(Vec::new()),
                persisted: Mutex::new(Vec::new()),
            }
        }
    }

    impl PairRequestHandler for TestPairHandler {
        async fn on_pair_request(
            &self,
            request: IncomingPairRequest,
            decision: PairDecisionSender,
        ) {
            self.prompts.lock().unwrap().push(request);
            let _ = decision.send(self.accept);
        }

        async fn on_pair_accepted(
            &self,
            request: &IncomingPairRequest,
        ) -> Result<(), PeerTransportError> {
            self.persisted.lock().unwrap().push(request.clone());
            self.desktop.paired_nodes.lock().unwrap().insert(
                request.device_id.as_str().to_owned(),
                request.node_id.clone(),
            );
            Ok(())
        }
    }

    fn pair_payload(device: &DeviceId, node_id: String) -> essencia_transport::PairRequestPayload {
        essencia_transport::PairRequestPayload {
            device_id: device.clone(),
            label: "Essencia Mobile".to_owned(),
            public_key_b64: URL_SAFE_NO_PAD.encode([7u8; 32]),
            node_id,
        }
    }

    #[test]
    fn pair_alpn_is_the_frozen_wire_value_and_dual_registered() {
        assert_eq!(PAIR_ALPN, b"essencia-pair/v1");
        assert_eq!(PAIR_ALPN, essencia_transport::PAIR_ALPN);
        assert_eq!(PAIR_DECISION_TIMEOUT, std::time::Duration::from_secs(60));
    }

    /// Sibling `essencia-transport` sources, embedded so the two feature-
    /// gated wire constants can be cross-checked without turning `store`,
    /// `iroh` or `lan-discovery` on (all three would drag rusqlite into the
    /// sqlx desktop binary, which Cargo.toml deliberately avoids).
    const TRANSPORT_IROH_SRC: &str =
        include_str!("../../../essencia-mobile/crates/essencia-transport/src/iroh_transport.rs");
    const TRANSPORT_LAN_SRC: &str =
        include_str!("../../../essencia-mobile/crates/essencia-transport/src/lan_discovery.rs");

    /// Extracts the quoted literal on the right-hand side of
    /// `pub const <name>: … = <rhs>;`, dropping any `b` byte-string prefix, so
    /// the guard fails loudly if the sibling renames, re-types or re-values
    /// the constant.
    fn const_str_rhs(source: &str, name: &str) -> String {
        let marker = format!("pub const {name}:");
        let line = source
            .lines()
            .find(|line| line.starts_with(&marker))
            .unwrap_or_else(|| panic!("sibling transport crate no longer declares {marker}"));
        let rhs = line
            .split_once('=')
            .expect("const declaration has no '='")
            .1
            .trim()
            .trim_end_matches(';')
            .trim();
        let rhs = rhs.strip_prefix('b').unwrap_or(rhs);
        let inner = rhs
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or_else(|| panic!("sibling const {name} is not a string literal: {rhs:?}"));
        inner.to_owned()
    }

    #[test]
    fn frozen_sync_wire_values_match_the_sibling_transport_crate() {
        let sync_alpn = String::from_utf8(ALPN.to_vec()).expect("ALPN is UTF-8");
        assert_eq!(const_str_rhs(TRANSPORT_IROH_SRC, "ALPN"), sync_alpn);
        assert_eq!(
            const_str_rhs(TRANSPORT_LAN_SRC, "SERVICE_TYPE"),
            MDNS_SERVICE_TYPE
        );
        // Both ALPNs stay registered on the listener, or a peer that dials
        // the value we pin here would be refused outright.
        assert_eq!(ALPN, b"essencia-sync/v1");
    }

    #[test]
    fn os_notification_helper_never_spawns_under_test() {
        // Gate proof: returns immediately even when asked to notify —
        // cfg(test) short-circuits before any process spawn.
        notify_pair_request_os("Essencia Mobile", true);
        notify_pair_request_os("Essencia Mobile", false);
    }

    #[tokio::test]
    async fn pair_accept_then_immediate_follow_up_sync() {
        let vault = VaultKey::generate();
        let device_a = DeviceId::generate();
        let device_b = DeviceId::generate();
        let event_b = sealed_event(&vault, &device_b, "from phone");
        let mut desktop_owned = FakeBackend::new(device_a.clone(), Vec::new());
        desktop_owned.vault = vault.clone();
        let desktop = std::sync::Arc::new(desktop_owned);
        let mut phone_backend = FakeBackend::new(device_b.clone(), vec![event_b.clone()]);
        phone_backend.vault = vault.clone();
        let handler = std::sync::Arc::new(TestPairHandler::new(true, desktop.clone()));
        let (endpoint_a, endpoint_b, _lookup) = bind_pair(&desktop, &phone_backend).await;
        let desktop_id = endpoint_a.id();
        // Desktop must learn the pairing from the pair handshake, not
        // from the fixture: drop the pre-seeded entry so only the
        // handler's accept-time persistence can re-add it.
        desktop
            .paired_nodes
            .lock()
            .unwrap()
            .remove(device_b.as_str());
        let payload = pair_payload(&device_b, endpoint_b.id().to_string());

        let server_handler = handler.clone();
        let server_desktop = desktop.clone();
        let server = tokio::spawn(async move {
            let first = accept_next(&endpoint_a, &*server_desktop, &*server_handler, false)
                .await
                .expect("pair connection handled");
            let second = accept_next(&endpoint_a, &*server_desktop, &*server_handler, false)
                .await
                .expect("follow-up sync handled");
            (first, second)
        });
        let accepted = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            send_pair_request(&endpoint_b, desktop_id, &payload, &vault),
        )
        .await
        .expect("phone pair completes")
        .expect("pair request answered");
        assert!(accepted, "phone told accepted: true");
        // Mobile Slice 1 behavior: immediately dial the sync session.
        let sync = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            dial_and_sync(&endpoint_b, desktop_id, &phone_backend),
        )
        .await
        .expect("follow-up sync completes")
        .expect("sync ok");
        assert_eq!(sync.events_sent, 1, "phone sent its event");
        let (first, second) = tokio::time::timeout(std::time::Duration::from_secs(30), server)
            .await
            .expect("server loop completes")
            .expect("server task ok");
        match &first {
            AcceptedOutcome::Pair {
                request: Some(request),
                accepted: true,
            } => {
                assert_eq!(request.device_id, device_b);
                assert_eq!(request.label, "Essencia Mobile");
                assert_eq!(request.node_id, endpoint_b.id().to_string());
            }
            other => panic!("expected accepted pair outcome, got {other:?}"),
        }
        match &second {
            AcceptedOutcome::Sync(stats) => {
                assert_eq!(stats.applied, 1, "phone event crossed on follow-up sync");
            }
            other => panic!("expected sync outcome, got {other:?}"),
        }
        assert_eq!(handler.prompts.lock().unwrap().len(), 1);
        assert_eq!(handler.persisted.lock().unwrap().len(), 1);
        assert_eq!(
            desktop.applied.lock().unwrap()[0].event_id,
            event_b.event_id
        );
    }

    #[tokio::test]
    async fn pair_decline_is_replied_and_never_persisted() {
        let vault = VaultKey::generate();
        let device_a = DeviceId::generate();
        let device_b = DeviceId::generate();
        let mut desktop_owned = FakeBackend::new(device_a.clone(), Vec::new());
        desktop_owned.vault = vault.clone();
        let desktop = std::sync::Arc::new(desktop_owned);
        let mut phone_backend = FakeBackend::new(device_b.clone(), Vec::new());
        phone_backend.vault = vault.clone();
        let handler = std::sync::Arc::new(TestPairHandler::new(false, desktop.clone()));
        let (endpoint_a, endpoint_b, _lookup) = bind_pair(&desktop, &phone_backend).await;
        let desktop_id = endpoint_a.id();
        desktop
            .paired_nodes
            .lock()
            .unwrap()
            .remove(device_b.as_str());
        let payload = pair_payload(&device_b, endpoint_b.id().to_string());

        let server_handler = handler.clone();
        let server_desktop = desktop.clone();
        let server = tokio::spawn(async move {
            accept_next(&endpoint_a, &*server_desktop, &*server_handler, false)
                .await
                .expect("pair connection handled")
        });
        let accepted = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            send_pair_request(&endpoint_b, desktop_id, &payload, &vault),
        )
        .await
        .expect("phone pair completes")
        .expect("pair request answered");
        assert!(!accepted, "phone told accepted: false");
        let outcome = tokio::time::timeout(std::time::Duration::from_secs(30), server)
            .await
            .expect("server completes")
            .expect("server task ok");
        match &outcome {
            AcceptedOutcome::Pair {
                request: Some(request),
                accepted: false,
            } => assert_eq!(request.device_id, device_b),
            other => panic!("expected declined pair outcome, got {other:?}"),
        }
        assert_eq!(
            handler.prompts.lock().unwrap().len(),
            1,
            "user was prompted"
        );
        assert!(
            handler.persisted.lock().unwrap().is_empty(),
            "declined peer is never persisted"
        );
        assert!(
            desktop.paired_nodes.lock().unwrap().is_empty(),
            "declined peer stays unpaired"
        );
    }

    #[tokio::test]
    async fn pair_wrong_vault_and_spoofed_node_are_silently_rejected() {
        let vault = VaultKey::generate();
        let device_a = DeviceId::generate();
        let device_b = DeviceId::generate();
        let mut desktop_owned = FakeBackend::new(device_a.clone(), Vec::new());
        desktop_owned.vault = vault.clone();
        let desktop = std::sync::Arc::new(desktop_owned);
        let mut phone_backend = FakeBackend::new(device_b.clone(), Vec::new());
        phone_backend.vault = vault.clone();
        let handler = std::sync::Arc::new(TestPairHandler::new(true, desktop.clone()));
        let (endpoint_a, endpoint_b, _lookup) = bind_pair(&desktop, &phone_backend).await;
        let desktop_id = endpoint_a.id();

        // Wrong vault: sealed under a different key — never prompts.
        let wrong_vault = VaultKey::generate();
        let payload = pair_payload(&device_b, endpoint_b.id().to_string());
        let server_handler = handler.clone();
        let server_desktop = desktop.clone();
        let server_endpoint = endpoint_a.clone();
        let server = tokio::spawn(async move {
            accept_next(&server_endpoint, &*server_desktop, &*server_handler, false)
                .await
                .expect("pair connection handled")
        });
        let accepted = send_pair_request(&endpoint_b, desktop_id, &payload, &wrong_vault)
            .await
            .expect("pair request answered");
        assert!(!accepted, "wrong-vault request silently declined");
        let outcome = tokio::time::timeout(std::time::Duration::from_secs(30), server)
            .await
            .expect("server completes")
            .expect("server task ok");
        assert_eq!(
            outcome,
            AcceptedOutcome::Pair {
                request: None,
                accepted: false
            },
            "wrong vault never reaches the prompt"
        );

        // Spoofed node_id: correct vault, but claims desktop's own
        // endpoint id instead of the dialing phone endpoint.
        let spoofed = pair_payload(&device_b, desktop_id.to_string());
        let server_handler = handler.clone();
        let server_desktop = desktop.clone();
        let server = tokio::spawn(async move {
            accept_next(&endpoint_a, &*server_desktop, &*server_handler, false)
                .await
                .expect("pair connection handled")
        });
        let accepted = send_pair_request(&endpoint_b, desktop_id, &spoofed, &vault)
            .await
            .expect("pair request answered");
        assert!(!accepted, "spoofed node_id silently declined");
        let outcome = tokio::time::timeout(std::time::Duration::from_secs(30), server)
            .await
            .expect("server completes")
            .expect("server task ok");
        assert_eq!(
            outcome,
            AcceptedOutcome::Pair {
                request: None,
                accepted: false
            },
            "spoofed node_id never reaches the prompt"
        );
        assert!(
            handler.prompts.lock().unwrap().is_empty(),
            "unauthenticated requests never prompt"
        );
        assert!(
            handler.persisted.lock().unwrap().is_empty(),
            "unauthenticated requests never persist"
        );
    }
}
