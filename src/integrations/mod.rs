//! Layer 4 — external integrations (HTTP, OS keyring, local AI servers,
//! device-to-device peer sync, and the offline synthetic [`mock`] provider).
//! `ui` and `app` must never import this layer directly.

pub mod ai;
pub mod lan_firewall;
#[cfg(test)]
pub mod mock;
pub mod peer_sync;
pub mod peer_transport;

pub use lan_firewall::{LanFirewallKind, LanFirewallProbe, apply_lan_firewall, probe_lan_firewall};

pub use peer_sync::{
    MemorySyncSecretStore, OsSyncKeyringStore, PEER_SYNC_KEYRING_ACCOUNT,
    PEER_SYNC_KEYRING_SERVICE, PeerSyncError, SyncIdentity, SyncSecretStore,
};

pub use peer_transport::{
    ALPN as PEER_SYNC_ALPN, AcceptedOutcome, InboundApplyStats, IncomingPairRequest, LanDiscovery,
    MDNS_SERVICE_TYPE, PAIR_ALPN as PEER_PAIR_ALPN, PairDecisionSender, PairRequestHandler,
    PeerEndpoint, PeerEndpointId, PeerSyncBackend, PeerTransportError, SessionStats,
    accept_and_sync, accept_next, advertise_endpoint as advertise_peer_endpoint,
    authenticate_remote, bind_lan_endpoint, bind_memory_endpoint, decode_public_key, dial_and_sync,
    handle_pair_connection, memory_lookup, notify_pair_request_os, parse_endpoint_id,
    send_pair_request,
};

#[cfg(test)]
pub use mock::{
    KIND_NOTE, KIND_SCREENSHOT, KIND_VOICE, KIND_WEB, MOCK_CLIPBOARD_TEXT, MockCapture,
    MockClipboardPreview, MockCollection, MockExtractedLink, MockSpaceEvent, MockSpaceTask,
    TASK_STATUS_COMPLETED, TASK_STATUS_OVERDUE, TASK_STATUS_UPCOMING, clipboard_preview,
    sample_captures, sample_collections, sample_events, sample_tasks,
};

/// Registry placeholder for enabled integrations.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntegrationRegistry {
    /// Names of enabled integrations (the local-first build enables none).
    pub enabled: Vec<&'static str>,
}

impl IntegrationRegistry {
    /// An empty registry — no integrations enabled.
    pub fn new() -> Self {
        Self::default()
    }
}
