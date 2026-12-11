//! Layer 4 — external integrations (Essential Space MCP, HTTP, OS keyring,
//! local AI servers, and the offline synthetic [`mock`] provider). `ui` and
//! `app` must never import this layer directly.

pub mod ai;
pub mod mcp;
pub mod mock;
pub mod peer_sync;

pub use peer_sync::{
    MemorySyncSecretStore, OsSyncKeyringStore, PEER_SYNC_KEYRING_ACCOUNT,
    PEER_SYNC_KEYRING_SERVICE, PeerSyncError, SyncIdentity, SyncSecretStore,
};

pub use mock::{
    KIND_NOTE, KIND_SCREENSHOT, KIND_VOICE, KIND_WEB, MOCK_CLIPBOARD_TEXT, MOCK_SYNC_MODE_LABEL,
    MOCK_SYNC_NOTE, MockCapture, MockClipboardPreview, MockCollection, MockExtractedLink,
    MockSpaceEvent, MockSpaceTask, MockSyncInfo, TASK_STATUS_COMPLETED, TASK_STATUS_OVERDUE,
    TASK_STATUS_UPCOMING, clipboard_preview, sample_captures, sample_collections, sample_events,
    sample_tasks, sync_info,
};

/// Registry placeholder for enabled integrations.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntegrationRegistry {
    /// Names of enabled integrations (empty until an MCP server connects).
    pub enabled: Vec<&'static str>,
}

impl IntegrationRegistry {
    /// An empty registry — no integrations enabled while MCP is offline.
    pub fn new() -> Self {
        Self::default()
    }
}
