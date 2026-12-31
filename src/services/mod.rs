//! Layer 5 — business services above persistence and integrations.
//!
//! [`SpaceService`] is the synchronous Essential Space facade the app core
//! uses in pure unit tests, while [`store::SpaceStore`] provides the async
//! SQLite + FTS5 persistence facade above `crate::database`, `crate::platform`,
//! and the offline integration layer. No `iced`, `ui`, or `app` imports.

#[cfg(test)]
use crate::integrations::mock;
use serde::{Deserialize, Serialize};

pub mod ai;
pub mod ai_catalog;
pub mod ai_meeting;
pub mod ai_supervisor;
pub mod backup;
pub mod blobs;
pub mod core;
pub mod datetime;
pub mod export;
pub mod media;
pub mod peer_sync;
pub mod store;

// Layer-5 re-export of the Layer-4 exports-dir resolution: consumers above
// this layer (app/ui/main) reach the backup folder root through here, the
// same way they reach the IPC channel through `crate::platform::ipc`'s
// re-export below.
pub use crate::platform::default_exports_dir;
pub use crate::platform::default_models_dir;

// Layer-5 re-export of the Layer-4 single-instance IPC channel: consumers
// above this layer (app/ui/main) reach Unix-socket triggers through here.
pub use crate::platform::ipc::{IpcServer, TriggerCommand, default_ipc_socket_path, send_trigger};

// Layer-5 re-export of the Layer-4 cross-platform desktop notifications.
pub use crate::platform::notifications::send_os_notification;

// Layer-5 re-export of the Layer-4 three-tier global hotkey runtime
// (ADR-0007): consumers above this layer reach the runtime, capability,
// handle, and shortcut specs through here without importing platform.
pub use crate::platform::global_hotkeys::{
    DesktopSession, GlobalHotkeyCapability, GlobalHotkeyHandle, GlobalHotkeyRuntime,
    GlobalShortcutSpec, PortalConfigOutcome, RebindOutcome, compositor_snippet,
    default_global_shortcuts, detect_desktop_session_live,
};

pub use crate::integrations::ai::catalog::{
    ComputeTarget, DIARIZATION_TOTAL_BYTES, DiarizationModelMode, ModelPreset,
    delete_diarization_models, diarization_artifacts, diarization_model_paths,
    diarization_models_installed,
};
pub use crate::integrations::peer_sync::{MemorySyncSecretStore, SyncIdentity, SyncSecretStore};
/// Transport session stats/error re-exported so Layer 1 (`src/app`)
/// maps outcomes without naming the integrations layer directly.
pub use crate::integrations::peer_transport::{PeerTransportError, SessionStats};
pub use ai::{
    AI_STATUS_COMPLETED, AI_STATUS_FALLBACK, AiConfig, AiHealthStatus, CapturePipeline,
    CapturePipelineInput, CapturePipelineOutput, CaptureProcessor, ExtractedTaskSpec,
    LocalAiProcessor, TapeBenchExtraction, check_ai_health, complete_tape_ask,
    discard_unneeded_image, extract_cluster_voiceprint, extract_voiceprint, fallback_process,
    run_meeting_map_reduce_bench, tasks_from_candidates, wav_duration_secs,
};
pub use ai_catalog::{
    GGUF_HEADER_WINDOW_BYTES, GgufKind, GgufProbe, classify_gguf_header, is_gguf_header,
    probe_gguf_header, probe_gguf_path,
};
pub use ai_meeting::TapeKind;
pub use ai_supervisor::{
    AiRuntimeMode, AiSupervisor, EngineRunState, ManagedAiConfig, ManagedAiSnapshot,
    PresetStatusSummary, llama_server_args, port_from_base_url, resolve_diarization_model_paths,
    resolve_ngl, whisper_server_args,
};
pub use backup::{
    BackupExportOptions, BackupExportSummary, BackupImportSummary, MEDIA_DIR,
    export_workspace_backup_with_media, import_backup_merge,
};
pub use blobs::{BlobError, BlobStore, is_blob_hash};
pub use datetime::{
    format_created_label, format_local_iso, format_relative_label, is_overdue, normalize_timestamp,
    now_local, parse_due_input, parse_local_iso,
};
pub use export::{
    ExportSummary, export_workspace_backup, render_capture_markdown, render_collections_markdown,
    render_json_backup, render_tasks_markdown, sanitize_filename,
};
pub use media::{
    AudioPlaybackTelemetry, AudioPlayerHandle, ClipboardMediaPayload, ClipboardProbePayload,
    CustomPathFilter, MeetingRecorderHandle, RecordedVoiceData, VoiceRecorderHandle,
    capture_screen_file, open_external_url, open_voice_player, open_voice_player_at,
    pick_backup_file, pick_custom_path_file, pick_recovery_key_file, pick_recovery_save_file,
    probe_clipboard, probe_clipboard_text, read_clipboard_media,
};
pub use peer_sync::{
    AcceptedOutcome, DEFAULT_BATCH_LIMIT, DEFAULT_DEVICE_LABEL, IncomingPairRequest,
    LanFirewallKind, LanFirewallProbe, PAIRING_QR_DARK_HEX, PAIRING_QR_LIGHT_HEX,
    PairDecisionSender, PairFromCodeOutcome, PairRequestHandler, PeerBatchFailure,
    PeerBatchOutcome, PeerSyncInfo, PeerSyncService, RecoveryRestoreProbe, VaultConflict,
    apply_lan_firewall, probe_lan_firewall,
};
pub use store::{
    DbSpeakerProfile, LOCAL_SOURCE_ID, SearchHitIds, SpaceStore, StoreError, StoreOpenMode,
    WorkspaceData, WorkspacePreferences, WorkspaceSnapshot,
};

/// Placeholder registry for application services.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServiceRegistry;

impl ServiceRegistry {
    /// An empty registry — no services registered yet.
    pub fn new() -> Self {
        Self
    }
}

/// Service-level capture kind (mirrors the mock kind labels).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceCaptureKind {
    /// Text note.
    Note,
    /// Voice memo with a transcript placeholder.
    Voice,
    /// Screenshot with a caption placeholder.
    Screenshot,
    /// Saved web page with extracted links.
    Web,
}

/// Service-level extracted link record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedLinkRecord {
    /// Generic sample URL.
    pub url: String,
    /// Link title.
    pub title: String,
    /// Host domain.
    pub domain: String,
}

/// Default AI pipeline status for fresh captures (mirrors the SQL default
/// from migration 0003).
pub const DEFAULT_AI_STATUS: &str = crate::database::AI_STATUS_IDLE;

fn default_ai_status_string() -> String {
    DEFAULT_AI_STATUS.to_owned()
}

/// Service-level capture record handed to the app layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureRecord {
    /// Stable sample identifier.
    pub id: String,
    /// Capture kind.
    pub kind: ServiceCaptureKind,
    /// Display title.
    pub title: String,
    /// Short summary line.
    pub summary: String,
    /// Full body text (may be empty).
    pub body: String,
    /// Duration label for voice captures.
    pub audio_duration: Option<String>,
    /// Caption for screenshot captures.
    pub image_caption: Option<String>,
    /// Key of a synthetic sample image asset, if any.
    pub image_asset: Option<String>,
    /// Disk path of recorded audio media, if a recording exists.
    #[serde(default)]
    pub audio_path: Option<String>,
    /// ASR/vision transcript text, if a pipeline produced one.
    #[serde(default)]
    pub transcript: Option<String>,
    /// AI pipeline status label; `idle` until a later milestone fills it.
    #[serde(default = "default_ai_status_string")]
    pub ai_status: String,
    /// `true` when an AI pass discarded its image input.
    #[serde(default)]
    pub ai_discarded_image: bool,
    /// Normalized topical tags extracted by the AI pipeline.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Links extracted from the capture.
    pub links: Vec<ExtractedLinkRecord>,
    /// Assigned collection identifiers.
    pub collection_ids: Vec<String>,
    /// Related capture identifiers.
    pub related_ids: Vec<String>,
    /// Human-readable creation time.
    pub created_label: String,
    /// Structured creation timestamp (`YYYY-MM-DDTHH:MM:SS`, floating local).
    #[serde(default)]
    pub created_at: Option<String>,
    /// Trash stamp (`YYYY-MM-DDTHH:MM:SS`, floating local); `Some` means the
    /// capture sits in Trash and is hidden from active lists and search.
    #[serde(default)]
    pub deleted_at: Option<String>,
}

/// Service-level task status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceTaskStatus {
    /// Ahead of the due time.
    Upcoming,
    /// Past the due time.
    Overdue,
    /// Finished.
    Completed,
}

/// Service-level task record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRecord {
    /// Stable sample identifier.
    pub id: String,
    /// Task title.
    pub title: String,
    /// Due label.
    pub due_label: String,
    /// Status.
    pub status: ServiceTaskStatus,
    /// Capture identifier tied to the task, if any.
    pub capture_id: Option<String>,
    /// Optional priority label (`HIGH`, `MEDIUM`, `LOW`) for Essential todos.
    #[serde(default)]
    pub priority: Option<String>,
    /// Last remote `updatedAt` (RFC3339) copied verbatim for `expectedUpdatedAt`.
    #[serde(default)]
    pub updated_at: Option<String>,
    /// Structured due timestamp (`YYYY-MM-DDTHH:MM:SS`, floating local).
    #[serde(default)]
    pub due_at: Option<String>,
}

/// Service-level event record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventRecord {
    /// Stable sample identifier.
    pub id: String,
    /// Event title.
    pub title: String,
    /// Time label.
    pub time_label: String,
    /// Generic location label.
    pub location: String,
}

/// Service-level collection record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionRecord {
    /// Stable sample identifier.
    pub id: String,
    /// Collection name.
    pub name: String,
    /// `true` for smart (rule-driven) collections.
    pub smart: bool,
    /// Rule label for smart collections.
    pub rule: Option<String>,
    /// Assigned capture identifiers.
    pub capture_ids: Vec<String>,
}

/// Service-level clipboard preview.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardRecord {
    /// Placeholder clipboard text.
    pub text: String,
    /// Source label.
    pub source_label: String,
}

/// Honest sync status handed to the app layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncInfo {
    /// `false` in the local-first build: no cloud workspace source exists.
    pub connected: bool,
    /// Mode label, e.g. `"LOCAL · OFFLINE"`.
    pub mode_label: &'static str,
    /// Honest explanation note.
    pub note: &'static str,
    /// Capability flags for the current workspace source.
    pub capabilities: WorkspaceCapabilities,
}

/// Capability flags describing what the current workspace source allows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceCapabilities {
    /// Full read/write access to the local workspace persistence.
    pub local_full: bool,
    /// Active source has no write/delete capabilities at all.
    pub read_only: bool,
    /// Whether remote search is available for this source.
    #[serde(default)]
    pub can_search_remote: bool,
    /// Whether recordings/transcripts can be read from this source.
    #[serde(default)]
    pub can_read_records: bool,
    /// Whether notes can be read from this source.
    #[serde(default)]
    pub can_read_notes: bool,
    /// Whether confirmed todos can be read from this source.
    #[serde(default)]
    pub can_read_todos: bool,
    /// Whether todos can be created, edited, completed, or accepted.
    #[serde(default)]
    pub can_write_todos: bool,
    /// Whether confirmed todos can be soft-deleted.
    #[serde(default)]
    pub can_delete_todos: bool,
    /// Whether notes/captures can be created directly.
    #[serde(default)]
    pub can_create_capture: bool,
    /// Whether notes/captures can be deleted.
    #[serde(default)]
    pub can_delete_capture: bool,
}

impl WorkspaceCapabilities {
    /// Honest offline capabilities: local workspace is fully writable,
    /// no remote source exists to read from.
    pub fn offline_local() -> Self {
        Self {
            local_full: true,
            read_only: false,
            can_search_remote: false,
            can_read_records: true,
            can_read_notes: true,
            can_read_todos: true,
            can_write_todos: true,
            can_delete_todos: true,
            can_create_capture: true,
            can_delete_capture: true,
        }
    }
}

/// Pluggable sync boundary: a remote workspace source adapter implements
/// this trait; [`LocalSyncAdapter`] is the honest local-first stub.
pub trait SyncAdapter {
    /// Current honest connection status.
    fn status(&self) -> SyncInfo;
}

/// Sync mode label used while no remote source exists.
pub const OFFLINE_SYNC_MODE_LABEL: &str = "LOCAL · OFFLINE";

/// Honest explanation shown next to the sync mode label.
pub const OFFLINE_SYNC_NOTE: &str = "All data stays on this device; Essencia has no cloud sync.";

/// The honest local-first adapter: never connected, changes stay local only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LocalSyncAdapter;

impl SyncAdapter for LocalSyncAdapter {
    fn status(&self) -> SyncInfo {
        SyncInfo {
            connected: false,
            mode_label: OFFLINE_SYNC_MODE_LABEL,
            note: OFFLINE_SYNC_NOTE,
            capabilities: WorkspaceCapabilities::offline_local(),
        }
    }
}

/// Essential Space facade: production opens an empty workspace; unit tests
/// seed captures, events, tasks, collections, and clipboard preview from the
/// honest mock layer, and the sync status flows through [`SyncAdapter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceService {
    adapter: LocalSyncAdapter,
    captures: Vec<CaptureRecord>,
    events: Vec<EventRecord>,
    tasks: Vec<TaskRecord>,
    collections: Vec<CollectionRecord>,
    clipboard: ClipboardRecord,
}

impl SpaceService {
    /// A fresh facade: empty in production, synthetic sample data in tests.
    pub fn new() -> Self {
        #[cfg(test)]
        {
            Self::seeded()
        }
        #[cfg(not(test))]
        {
            Self::empty()
        }
    }

    #[cfg(test)]
    fn seeded() -> Self {
        Self {
            adapter: LocalSyncAdapter,
            captures: mock::sample_captures()
                .into_iter()
                .map(Self::to_capture_record)
                .collect(),
            events: mock::sample_events()
                .into_iter()
                .map(|e| EventRecord {
                    id: e.id,
                    title: e.title,
                    time_label: e.time_label,
                    location: e.location,
                })
                .collect(),
            tasks: mock::sample_tasks()
                .into_iter()
                .map(Self::to_task_record)
                .collect(),
            collections: mock::sample_collections()
                .into_iter()
                .map(|c| CollectionRecord {
                    id: c.id,
                    name: c.name,
                    smart: c.kind == "smart",
                    rule: c.rule,
                    capture_ids: c.capture_ids,
                })
                .collect(),
            clipboard: ClipboardRecord {
                text: mock::clipboard_preview().text,
                source_label: mock::clipboard_preview().source_label,
            },
        }
    }

    #[cfg(not(test))]
    fn empty() -> Self {
        Self {
            adapter: LocalSyncAdapter,
            captures: Vec::new(),
            events: Vec::new(),
            tasks: Vec::new(),
            collections: Vec::new(),
            clipboard: ClipboardRecord::default(),
        }
    }

    /// Clone of the seeded synthetic captures.
    pub fn captures(&self) -> Vec<CaptureRecord> {
        self.captures.clone()
    }

    /// Clone of the seeded synthetic events.
    pub fn events(&self) -> Vec<EventRecord> {
        self.events.clone()
    }

    /// Clone of the seeded synthetic tasks.
    pub fn tasks(&self) -> Vec<TaskRecord> {
        self.tasks.clone()
    }

    /// Clone of the seeded synthetic collections.
    pub fn collections(&self) -> Vec<CollectionRecord> {
        self.collections.clone()
    }

    /// Clone of the synthetic clipboard preview.
    pub fn clipboard_preview(&self) -> ClipboardRecord {
        self.clipboard.clone()
    }

    /// Honest sync status from the adapter.
    pub fn sync_status(&self) -> SyncInfo {
        self.adapter.status()
    }

    #[cfg(test)]
    fn to_capture_record(capture: mock::MockCapture) -> CaptureRecord {
        CaptureRecord {
            id: capture.id,
            kind: match capture.kind {
                mock::KIND_NOTE => ServiceCaptureKind::Note,
                mock::KIND_VOICE => ServiceCaptureKind::Voice,
                mock::KIND_SCREENSHOT => ServiceCaptureKind::Screenshot,
                _ => ServiceCaptureKind::Web,
            },
            title: capture.title,
            summary: capture.summary,
            body: capture.body,
            audio_duration: capture.audio_duration.clone(),
            image_caption: capture.image_caption.clone(),
            image_asset: capture.image_asset.clone(),
            audio_path: None,
            transcript: None,
            ai_status: DEFAULT_AI_STATUS.to_owned(),
            ai_discarded_image: false,
            tags: Vec::new(),
            links: capture
                .links
                .into_iter()
                .map(|l| ExtractedLinkRecord {
                    url: l.url,
                    title: l.title,
                    domain: l.domain,
                })
                .collect(),
            collection_ids: capture.collection_ids,
            related_ids: capture.related_ids,
            created_label: capture.created_label,
            created_at: None,
            deleted_at: None,
        }
    }

    #[cfg(test)]
    fn to_task_record(task: mock::MockSpaceTask) -> TaskRecord {
        TaskRecord {
            id: task.id,
            title: task.title,
            due_label: task.due_label,
            status: match task.status {
                mock::TASK_STATUS_UPCOMING => ServiceTaskStatus::Upcoming,
                mock::TASK_STATUS_OVERDUE => ServiceTaskStatus::Overdue,
                _ => ServiceTaskStatus::Completed,
            },
            capture_id: task.capture_id,
            priority: None,
            updated_at: None,
            due_at: None,
        }
    }
}

impl Default for SpaceService {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_seeds_all_record_types() {
        let service = SpaceService::new();
        assert_eq!(service.captures().len(), 28);
        assert_eq!(service.events().len(), 6);
        assert_eq!(service.tasks().len(), 12);
        assert_eq!(service.collections().len(), 5);
        assert_eq!(service.collections().iter().filter(|c| c.smart).count(), 2);
        assert!(service.clipboard_preview().text.contains("Synthetic"));
    }

    #[test]
    fn capture_kind_mapping_covers_all_kinds() {
        let kinds: Vec<ServiceCaptureKind> = service_kinds(&SpaceService::new().captures());
        assert!(kinds.contains(&ServiceCaptureKind::Note));
        assert!(kinds.contains(&ServiceCaptureKind::Voice));
        assert!(kinds.contains(&ServiceCaptureKind::Screenshot));
        assert!(kinds.contains(&ServiceCaptureKind::Web));
    }

    fn service_kinds(records: &[CaptureRecord]) -> Vec<ServiceCaptureKind> {
        records.iter().map(|r| r.kind).collect()
    }

    #[test]
    fn offline_adapter_status_is_honest() {
        let service = SpaceService::new();
        let status = service.sync_status();
        assert!(!status.connected);
        assert_eq!(status.mode_label, "LOCAL · OFFLINE");
        assert!(status.note.contains("cloud sync"));
        assert!(status.capabilities.local_full);
        assert!(!status.capabilities.read_only);
    }

    #[test]
    fn sync_adapter_trait_is_object_safe_and_pluggable() {
        let adapter: Box<dyn SyncAdapter> = Box::new(LocalSyncAdapter);
        assert!(!adapter.status().connected);
    }

    #[test]
    fn service_registry_stays_inert() {
        assert_eq!(ServiceRegistry::new(), ServiceRegistry);
    }

    #[test]
    fn records_carry_sample_image_assets() {
        let service = SpaceService::new();
        let captures = service.captures();
        let shot = captures
            .iter()
            .find(|c| c.kind == ServiceCaptureKind::Screenshot)
            .expect("sample screenshot");
        assert_eq!(shot.image_asset.as_deref(), Some("desk_blueprint"));
        let with_image = service
            .captures()
            .iter()
            .filter(|c| c.image_asset.is_some())
            .count();
        assert_eq!(with_image, 9);
    }
}
