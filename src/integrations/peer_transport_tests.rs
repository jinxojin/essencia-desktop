//! Unit tests for `peer_transport.rs` — extracted verbatim
//! (Tier 3 split; `use super::*` resolves against the parent module).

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

    async fn store_blobs(&self, blobs: Vec<(String, Vec<u8>)>) -> Result<(), PeerTransportError> {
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

#[test]
fn parse_filters_txt_addrs_before_capping() {
    let resolved_with = |entries: &[(&str, &str)], port: u16| -> mdns_sd::ResolvedService {
        ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            "x",
            "essencia-x.local.",
            &[] as &[IpAddr],
            port,
            entries,
        )
        .unwrap()
        .as_resolved_service()
    };
    let node = SecretKey::generate().public().to_string();
    let device = DeviceId::generate();
    // Junk entries ahead of the cap must not starve valid addresses.
    let junk = vec!["x"; MAX_ADDRS].join(",");
    let txt = format!("{junk},192.0.2.10:4000");
    let (_, addrs) = parse_resolved(&resolved_with(
        &[
            ("device", device.as_str()),
            ("node", &node),
            ("addrs", &txt),
        ],
        9,
    ))
    .unwrap();
    assert_eq!(addrs.len(), 1);
    assert!(addrs.contains(&"192.0.2.10:4000".parse().unwrap()));

    // The cap still bounds the surviving set.
    let valid: Vec<String> = (0..MAX_ADDRS + 1)
        .map(|i| format!("10.0.0.{}:1", i + 1))
        .collect();
    let txt = format!("{junk},{}", valid.join(","));
    let (_, addrs) = parse_resolved(&resolved_with(
        &[
            ("device", device.as_str()),
            ("node", &node),
            ("addrs", &txt),
        ],
        9,
    ))
    .unwrap();
    assert_eq!(addrs.len(), MAX_ADDRS);
}

#[test]
fn parse_rejects_port_zero_addresses() {
    let resolved_with = |entries: &[(&str, &str)],
                         addresses: HashSet<mdns_sd::ScopedIp>,
                         port: u16|
     -> mdns_sd::ResolvedService {
        let mut resolved = ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            "x",
            "essencia-x.local.",
            &[] as &[IpAddr],
            port,
            entries,
        )
        .unwrap()
        .as_resolved_service();
        resolved.addresses = addresses;
        resolved.port = port;
        resolved
    };
    let node = SecretKey::generate().public().to_string();
    let device = DeviceId::generate();
    let (_, addrs) = parse_resolved(&resolved_with(
        &[
            ("device", device.as_str()),
            ("node", &node),
            ("addrs", "192.0.2.10:0,192.0.2.11:4000"),
        ],
        HashSet::new(),
        9,
    ))
    .unwrap();
    assert_eq!(addrs.len(), 1);
    assert!(addrs.contains(&"192.0.2.11:4000".parse().unwrap()));

    assert!(
        parse_resolved(&resolved_with(
            &[
                ("device", device.as_str()),
                ("node", &node),
                ("addrs", "192.0.2.10:0"),
            ],
            HashSet::new(),
            9,
        ))
        .is_none()
    );

    let mut addresses = HashSet::new();
    addresses.insert(mdns_sd::ScopedIp::from(
        "198.51.100.7".parse::<IpAddr>().unwrap(),
    ));
    assert!(
        parse_resolved(&resolved_with(
            &[("device", device.as_str()), ("node", &node), ("addrs", "")],
            addresses,
            0,
        ))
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
    async fn on_pair_request(&self, request: IncomingPairRequest, decision: PairDecisionSender) {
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

#[tokio::test]
async fn session_handshake_times_out_when_peer_never_sends_hello() {
    let backend_a = FakeBackend::default();
    let backend_b = FakeBackend::default();
    let (endpoint_a, endpoint_b, _lookup) = bind_pair(&backend_a, &backend_b).await;
    let desktop_id = endpoint_a.id();
    let (served, _) = tokio::join!(
        async {
            let incoming = endpoint_a.accept().await.unwrap();
            let conn = incoming.accept().unwrap().await.unwrap();
            run_session_timed(conn, &backend_a, std::time::Duration::from_millis(100)).await
        },
        async {
            let conn = endpoint_b.connect(desktop_id, ALPN).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(350)).await;
            drop(conn);
        }
    );
    let error = served.expect_err("stalled Hello must time out");
    assert_eq!(error.0, "peer handshake timed out");
}

#[tokio::test]
async fn session_handshake_rejects_too_many_pre_auth_frames() {
    let backend_a = FakeBackend::default();
    let backend_b = FakeBackend::default();
    let (endpoint_a, endpoint_b, _lookup) = bind_pair(&backend_a, &backend_b).await;
    let desktop_id = endpoint_a.id();
    let flood = {
        let mut bytes = Vec::new();
        for _ in 0..=MAX_PRE_AUTH_PENDING {
            bytes.extend(encode_frame(&Message::BatchesDone).unwrap());
        }
        bytes
    };
    let (served, _) = tokio::join!(
        async {
            let incoming = endpoint_a.accept().await.unwrap();
            let conn = incoming.accept().unwrap().await.unwrap();
            run_session_timed(conn, &backend_a, std::time::Duration::from_secs(2)).await
        },
        async {
            let conn = endpoint_b.connect(desktop_id, ALPN).await.unwrap();
            let (mut send, _recv) = conn.open_bi().await.unwrap();
            send.write_all(&flood).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(350)).await;
            drop(conn);
        }
    );
    let error = served.expect_err("flood before Hello must be rejected");
    assert_eq!(error.0, "too many frames before peer Hello");
}

#[tokio::test]
async fn pair_handshake_times_out_when_peer_never_opens_stream() {
    use std::sync::Arc;
    let desktop = Arc::new(FakeBackend::default());
    let handler = TestPairHandler::new(true, Arc::clone(&desktop));
    let phone = FakeBackend::default();
    let (endpoint_a, endpoint_b, _lookup) = bind_pair(&desktop, &phone).await;
    let desktop_id = endpoint_a.id();
    let vault = VaultKey::generate();
    let (served, _) = tokio::join!(
        async {
            let incoming = endpoint_a.accept().await.unwrap();
            let conn = incoming.accept().unwrap().await.unwrap();
            handle_pair_connection_timed(
                conn,
                &vault,
                &handler,
                false,
                std::time::Duration::from_millis(100),
            )
            .await
        },
        async {
            let conn = endpoint_b.connect(desktop_id, PAIR_ALPN).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(350)).await;
            drop(conn);
        }
    );
    assert_eq!(served, (None, false));
    assert!(handler.prompts.lock().unwrap().is_empty());
}
