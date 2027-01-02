//! Layer 5 — async persistence facade for the Essential Space workspace.
//!
//! [`SpaceStore`] wraps [`crate::database::Database`] and bridges the
//! service-level record types to source-scoped SQLite queries. A brand-new
//! database opens completely empty, matching mobile first-run behavior;
//! test-only seeding lives in [`SpaceStore::ensure_seeded`].
//!
//! Source-scoped sync-state rule lives here: mutations on
//! [`LOCAL_SOURCE_ID`] keep rows at `sync_state = 'local_only'` while local
//! UUID-ID rows also dual-write sealed events into the peer-sync log;
//! mutations on any other (MCP) source row are marked
//! `sync_state = 'pending_push'`. Every query is strictly scoped by
//! `source_id`.
//!
//! Imports only `crate::database`, `crate::integrations`, `crate::platform`,
//! `serde`, and `sqlx` — never `iced`, `ui`, or `app`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use serde::{Deserialize, Serialize};
use sqlx::Row as _;

use crate::database::queries::{
    AiEnrichment, DbCapture, META_DEVICE_ID, META_LAST_HLC, NewCapture, NewCollection, NewEvent,
    NewLink, NewSyncEvent, NewTask, SyncMeta,
};
pub use crate::database::speakers::{DbSpeakerProfile, DbTapeSegment};
use crate::database::{Database, DbError, SYNC_STATE_LOCAL_ONLY, SYNC_STATE_PENDING_PUSH};
pub use crate::database::{DbError as StoreError, LOCAL_SOURCE_ID};
#[cfg(test)]
use crate::integrations::mock;
use crate::integrations::peer_sync::{
    MemorySyncSecretStore, OsSyncKeyringStore, PeerSyncError, SyncIdentity, SyncSecretStore,
};
use crate::platform::default_db_path;

#[cfg(test)]
use super::SpaceService;
use super::ai::AiConfig;
use super::ai_supervisor::ManagedAiConfig;
use super::blobs::{BlobStore, is_blob_hash};
use super::core::{
    diarization::{
        AttributedSegment, decode_embedding, encode_embedding, format_attributed_transcript,
        l2_normalize, merge_embedding_running_avg, merge_speaker_clusters,
        rename_speaker_in_segments,
    },
    domain::{
        AiStamp, Capture, CaptureKind, CaptureLink, Collection, CollectionKind, SpaceEvent,
        SyncPrefs, SyncStamp, Task, TaskStatus,
    },
    hlc::{Hlc, HlcClock},
    ids::{DeviceId, EntityId},
    sync::{EntityKind, SyncEvent},
    tape_ask::{TapeAskPrompt, TapeAskTurn, build_tape_ask_prompt},
};
use super::datetime;
use super::{
    CaptureRecord, ClipboardRecord, CollectionRecord, EventRecord, ExtractedLinkRecord,
    ServiceCaptureKind, ServiceTaskStatus, TaskRecord,
};

/// How many days a trashed capture survives before the auto-purge removes
/// it permanently (migration 0006 semantics).
pub const TRASH_RETENTION_DAYS: i64 = 30;

/// Settings key marking the synthetic workspace as seeded.
pub const SETTING_WORKSPACE_SEEDED: &str = "workspace_seeded";
/// Settings key for the persisted theme label.
pub const SETTING_THEME: &str = "theme";
/// Settings key for the persisted sidebar layout label.
pub const SETTING_SIDEBAR_MODE: &str = "sidebar_mode";
/// Settings key for the persisted reduced-motion flag.
pub const SETTING_REDUCED_MOTION: &str = "reduced_motion";
/// Settings key for the nested Extra Dark (OLED) preference.
pub const SETTING_EXTRA_DARK: &str = "extra_dark";
/// Settings key for the persisted icon pack label (`"classic"` / `"dot_matrix"`).
pub const SETTING_ICON_PACK: &str = "icon_pack";
/// Settings key for the persisted default tape type (`"auto"` / `"meeting"` /
/// `"lecture"` / `"interview"` / `"general"`).
pub const SETTING_TAPE_KIND_DEFAULT: &str = "tape_kind_default";
/// Settings key for automatic on-device speaker separation (`"1"` / `"0"`).
pub const SETTING_TAPE_DIARIZATION_ENABLED: &str = "tape_diarization_enabled";
/// Settings key for the clipboard auto-detect suggestion toggle.
pub const SETTING_CLIPBOARD_SUGGEST: &str = "clipboard_suggest_enabled";
/// Settings key for the opt-in task due reminders toggle (`"1"` / `"0"`;
/// unset rows read as off — mobile ADR-0099 parity, ADR-0010).
pub const SETTING_TASK_REMINDERS: &str = "task_reminders_enabled";
/// Settings key for the encoded customisable hotkey table (written by the
/// app layer's `HotkeyBindings::encode`; unset rows decode to defaults).
pub const SETTING_HOTKEYS: &str = "hotkey_bindings";
/// Settings key for the encoded OS global shortcut table (ADR-0007; written
/// by the app layer's `GlobalHotkeyBindings::encode`; unset rows decode to
/// the `Super+Alt+E/R/K` defaults).
pub const SETTING_GLOBAL_HOTKEYS: &str = "global_hotkey_bindings";
/// Settings key for the Local AI LLM base URL (includes `/v1`).
pub const SETTING_AI_LLM_BASE_URL: &str = "ai_llm_base_url";
/// Settings key for the Local AI LLM model name.
pub const SETTING_AI_LLM_MODEL: &str = "ai_llm_model";
/// Settings key for the Local AI Whisper base URL (includes `/v1`).
pub const SETTING_AI_WHISPER_BASE_URL: &str = "ai_whisper_base_url";
/// Settings key for the Local AI Whisper model name.
pub const SETTING_AI_WHISPER_MODEL: &str = "ai_whisper_model";
/// Settings key for the optional `whisper-cli` fallback binary path
/// (an empty string means "unset").
pub const SETTING_AI_WHISPER_CLI_PATH: &str = "ai_whisper_cli_path";
/// Settings key for the managed runtime mode (`"managed"` / `"external"`).
pub const SETTING_AI_RUNTIME_MODE: &str = "ai_runtime_mode";
/// Settings key for the curated model preset id.
pub const SETTING_AI_PRESET: &str = "ai_preset";
/// Settings key for the compute target id (`"auto"` / `"cpu"` / `"gpu"`).
pub const SETTING_AI_COMPUTE_TARGET: &str = "ai_compute_target";
/// Settings key for the keep-engines-warm flag (`"1"` / `"0"`).
pub const SETTING_AI_KEEP_WARM: &str = "ai_keep_warm";
/// Settings key for the low-effort reasoning flag (`"1"` / `"0"`, default `"0"`).
pub const SETTING_AI_REASONING: &str = "ai_reasoning";
/// Settings key for the optional custom `llama-server` path (empty = unset).
pub const SETTING_AI_LLAMA_BIN: &str = "ai_llama_bin";
/// Settings key for the optional custom `whisper-server` path (empty = unset).
pub const SETTING_AI_WHISPER_BIN: &str = "ai_whisper_bin";
/// Settings key for the optional Custom-preset LLM `.gguf` path (empty = unset).
pub const SETTING_AI_CUSTOM_LLM_MODEL: &str = "ai_custom_llm_model";
/// Settings key for the optional Custom-preset vision projector `.gguf`
/// path (empty = unset; unset means the Custom model runs text-only).
pub const SETTING_AI_CUSTOM_MMPROJ_MODEL: &str = "ai_custom_mmproj_model";
/// Settings key for the optional Custom-preset whisper.cpp GGML `.bin`
/// STT model path (empty = unset; unset means the Custom preset runs
/// without speech-to-text).
pub const SETTING_AI_CUSTOM_WHISPER_MODEL: &str = "ai_custom_whisper_model";
/// Settings key for the active speaker diarization model source
/// (`"built_in"` / `"custom"`).
pub const SETTING_AI_CUSTOM_DIARIZATION_MODE: &str = "ai_custom_diarization_mode";
/// Settings key for the optional custom speaker segmentation `.onnx` path.
pub const SETTING_AI_CUSTOM_DIARIZATION_SEG_MODEL: &str = "ai_custom_diarization_seg_model";
/// Settings key for the optional custom speaker embedding `.onnx` path.
pub const SETTING_AI_CUSTOM_DIARIZATION_EMB_MODEL: &str = "ai_custom_diarization_emb_model";

/// Default theme label when no setting exists.
pub const DEFAULT_THEME: &str = "light";
/// Default icon pack label when no setting exists.
pub const DEFAULT_ICON_PACK: &str = "classic";
/// Default tape kind preference when no setting exists.
pub const DEFAULT_TAPE_KIND: &str = "auto";
/// Default sidebar layout label when no setting exists.
pub const DEFAULT_SIDEBAR_MODE: &str = "docked";
/// Sidebar layout label for a fully collapsed sidebar.
pub const SIDEBAR_MODE_HIDDEN: &str = "hidden";
/// Sidebar layout label for a floating overlay sidebar.
pub const SIDEBAR_MODE_OVERLAY: &str = "overlay";

/// `vault_meta` key carrying the synced `SyncPrefs` toggles JSON
/// (mirrors mobile's `sync.prefs.json`).
pub const SYNC_PREFS_JSON_KEY: &str = "sync.prefs.json";
/// `vault_meta` key duplicating the `SyncPrefs` stamp HLC for cheap reads.
pub const SYNC_PREFS_HLC_KEY: &str = "sync.prefs.hlc";
/// `vault_meta` key duplicating the `SyncPrefs` stamp device.
pub const SYNC_PREFS_DEVICE_KEY: &str = "sync.prefs.device";

/// Collection kind label for rule-driven smart collections.
pub const COLLECTION_KIND_SMART: &str = "smart";
/// Collection kind label for hand-picked manual collections.
pub const COLLECTION_KIND_MANUAL: &str = "manual";

const COLLECTION_IDS_FOR_CAPTURE_SQL: &str =
    "SELECT collection_id FROM collection_captures WHERE capture_id = ? ORDER BY collection_id";
const MEMBERSHIP_EXISTS_SQL: &str =
    "SELECT COUNT(*) FROM collection_captures WHERE collection_id = ? AND capture_id = ?";
const TASK_SYNC_STATE_SQL: &str =
    "UPDATE tasks SET sync_state = ? WHERE source_id = ? AND task_id = ?";
const COLLECTION_SYNC_STATE_SQL: &str =
    "UPDATE collections SET sync_state = ? WHERE source_id = ? AND collection_id = ?";
const EVENT_SYNC_STATE_SQL: &str =
    "UPDATE events SET sync_state = ? WHERE source_id = ? AND event_id = ?";
const EVENT_UPDATE_SQL: &str = "UPDATE events SET title = ?, time_label = ?, location = ? WHERE source_id = ? AND event_id = ?";
const SETTINGS_SELECT_SQL: &str = "SELECT key, value FROM settings";

/// Capture mutation variants handled by the shared synced-mutation pipeline.
enum SyncedCaptureMutation<'a> {
    Trash {
        stamp: &'a str,
    },
    Restore,
    UpdateContent {
        title: &'a str,
        body: &'a str,
    },
    Tombstone,
    Save {
        record: &'a CaptureRecord,
        sync_state: &'a str,
    },
    ToggleMembership {
        collection_id: &'a str,
    },
}

/// Post-mutation payload recipe for [`SyncedCaptureMutation`].
enum CaptureSyncPayload<'a> {
    None,
    Row {
        trashed_at: Option<String>,
        title: String,
        body: String,
        collection_ids: Vec<String>,
        deleted: bool,
        stamp_row: bool,
    },
    Record {
        record: &'a CaptureRecord,
        audio_asset: Option<String>,
        image_asset: Option<String>,
    },
}

/// Task mutation variants handled by the shared synced-mutation pipeline.
enum SyncedTaskMutation<'a> {
    Save {
        record: &'a TaskRecord,
        sync_state: &'a str,
    },
    SetStatus {
        status: ServiceTaskStatus,
    },
    Delete,
}

/// Post-mutation payload recipe for [`SyncedTaskMutation`].
enum TaskSyncPayload<'a> {
    Record {
        record: &'a TaskRecord,
        status: &'static str,
    },
    Row {
        status: Option<String>,
        deleted: bool,
        stamp_row: bool,
    },
}

/// How a [`SpaceStore`] should be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreOpenMode {
    /// Open the OS-native default database file (`crate::platform`).
    DefaultFile,
    /// Open (creating if missing) a specific database file.
    File(PathBuf),
    /// Open a shared in-memory database (tests).
    InMemory,
}

/// Persisted UI preferences stored as `settings` rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspacePreferences {
    /// Theme label, e.g. `"light"`, `"dark"`, or `"extra_dark"`.
    pub theme: String,
    /// Nested Extra Dark (OLED) preference (`true` = OLED tier selected).
    pub extra_dark: bool,
    /// Icon pack label (`"classic"` or `"dot_matrix"`).
    /// Snapshots written before this field existed deserialize as `"classic"`.
    #[serde(default = "icon_pack_default")]
    pub icon_pack: String,
    /// Default tape type override (`"auto"` / `"meeting"` / `"lecture"` /
    /// `"interview"` / `"general"`). Snapshots written before this field
    /// existed deserialize as `"auto"`.
    #[serde(default = "tape_kind_default")]
    pub tape_kind_default: String,
    /// Automatic on-device speaker separation toggle (`Settings > Tape`).
    #[serde(default)]
    pub tape_diarization_enabled: bool,
    /// Sidebar layout label; `"overlay"` is collapsed to `"hidden"`.
    pub sidebar_mode: String,
    /// `true` when motion reduction is on.
    pub reduced_motion: bool,
    /// Clipboard auto-detect toggle (`true` = suggest capture on focus).
    /// Snapshots written before this field existed deserialize as `true`.
    #[serde(default = "clipboard_suggest_enabled_default")]
    pub clipboard_suggest_enabled: bool,
    /// Opt-in task due reminders toggle (mobile ADR-0099 parity, ADR-0010).
    /// Snapshots written before this field existed deserialize as `false`
    /// (default OFF — reminders never notify until the user opts in).
    #[serde(default)]
    pub task_reminders_enabled: bool,
    /// Encoded customisable hotkey table; unset rows and pre-feature
    /// snapshots deserialize as `""`, which the app layer decodes back to
    /// the bundled default bindings.
    #[serde(default)]
    pub hotkeys: String,
    /// Encoded OS global shortcut table (ADR-0007); unset rows and
    /// pre-feature snapshots deserialize as `""`, which the app layer
    /// decodes back to the `Super+Alt+E/R/K` defaults.
    #[serde(default)]
    pub global_hotkeys: String,
    /// OpenAI-compatible base URL for the local vision+text LLM.
    pub ai_llm_base_url: String,
    /// Model name sent to the local LLM (Gemma 4 E2B by default).
    pub ai_llm_model: String,
    /// OpenAI-compatible base URL for the local Whisper ASR server.
    pub ai_whisper_base_url: String,
    /// Model name sent to the Whisper server (large-v3-turbo by default).
    pub ai_whisper_model: String,
    /// Optional `whisper-cli` binary used when the ASR HTTP server is off.
    pub ai_whisper_cli_path: Option<String>,
    /// Managed runtime mode id (`"managed"` / `"external"`, Milestone C2).
    pub ai_runtime_mode: String,
    /// Curated model preset id (`"lite"` / `"balanced"` / `"quality"`).
    pub ai_preset: String,
    /// Compute target id (`"auto"` / `"cpu"` / `"gpu"`).
    pub ai_compute_target: String,
    /// Keep managed engines warm after use instead of auto-unloading (`1`).
    pub ai_keep_warm: bool,
    /// Enable low-effort reasoning for non-Lite managed presets (default `false`).
    pub ai_reasoning: bool,
    /// Optional custom `llama-server` path (empty row = unset).
    pub ai_llama_bin: Option<String>,
    /// Optional custom `whisper-server`/`whisper-cli` path (empty = unset).
    pub ai_whisper_bin: Option<String>,
    /// Optional Custom-preset LLM `.gguf` path (empty row = unset).
    pub ai_custom_llm_model: Option<String>,
    /// Optional Custom-preset vision projector `.gguf` path (empty = unset).
    pub ai_custom_mmproj_model: Option<String>,
    /// Optional Custom-preset whisper.cpp GGML `.bin` STT model path
    /// (empty row = unset; unset means the Custom preset runs without STT).
    pub ai_custom_whisper_model: Option<String>,
    /// Active speaker diarization model source (`"built_in"` / `"custom"`).
    #[serde(default = "diarization_mode_default")]
    pub ai_custom_diarization_mode: String,
    /// Optional custom speaker segmentation `.onnx` path.
    #[serde(default)]
    pub ai_custom_diarization_seg_model: Option<String>,
    /// Optional custom speaker embedding `.onnx` path.
    #[serde(default)]
    pub ai_custom_diarization_emb_model: Option<String>,
}

/// Clipboard auto-detect defaults to on for preference payloads written
/// before the field existed.
fn clipboard_suggest_enabled_default() -> bool {
    true
}

/// Icon pack defaults to Classic for preference payloads written before the
/// field existed.
fn icon_pack_default() -> String {
    DEFAULT_ICON_PACK.to_owned()
}

/// Default tape type falls back to Auto for older preference payloads.
fn tape_kind_default() -> String {
    DEFAULT_TAPE_KIND.to_owned()
}

/// Speaker diarization mode defaults to Built-in for older preference payloads.
fn diarization_mode_default() -> String {
    crate::services::DiarizationModelMode::BuiltIn
        .id()
        .to_owned()
}

impl Default for WorkspacePreferences {
    fn default() -> Self {
        let ai = AiConfig::default();
        let managed = ManagedAiConfig::default();
        Self {
            theme: DEFAULT_THEME.to_owned(),
            extra_dark: false,
            icon_pack: DEFAULT_ICON_PACK.to_owned(),
            tape_kind_default: DEFAULT_TAPE_KIND.to_owned(),
            tape_diarization_enabled: false,
            sidebar_mode: DEFAULT_SIDEBAR_MODE.to_owned(),
            reduced_motion: false,
            clipboard_suggest_enabled: true,
            task_reminders_enabled: false,
            hotkeys: String::new(),
            global_hotkeys: String::new(),
            ai_llm_base_url: ai.llm_base_url,
            ai_llm_model: ai.llm_model,
            ai_whisper_base_url: ai.whisper_base_url,
            ai_whisper_model: ai.whisper_model,
            ai_whisper_cli_path: ai.whisper_cli_path,
            ai_runtime_mode: managed.mode.id().to_owned(),
            ai_preset: managed.preset.id().to_owned(),
            ai_compute_target: managed.compute_target.id().to_owned(),
            ai_keep_warm: managed.keep_warm,
            ai_reasoning: managed.reasoning,
            ai_llama_bin: managed.custom_llama_bin,
            ai_whisper_bin: managed.custom_whisper_bin,
            ai_custom_llm_model: managed.custom_llm_model,
            ai_custom_mmproj_model: managed.custom_mmproj_model,
            ai_custom_whisper_model: managed.custom_whisper_model,
            ai_custom_diarization_mode: managed.custom_diarization_mode.id().to_owned(),
            ai_custom_diarization_seg_model: managed.custom_diarization_seg_model,
            ai_custom_diarization_emb_model: managed.custom_diarization_emb_model,
        }
    }
}

/// The full local workspace as the service layer sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceData {
    /// Local captures with collection memberships populated.
    pub captures: Vec<CaptureRecord>,
    /// Local events.
    pub events: Vec<EventRecord>,
    /// Local tasks.
    pub tasks: Vec<TaskRecord>,
    /// Local collections with capture memberships.
    pub collections: Vec<CollectionRecord>,
    /// Clipboard preview. `None` for a loaded local workspace: the store
    /// never fabricates the mock clipboard, so no ghost banner on reload.
    pub clipboard: Option<ClipboardRecord>,
    /// Captures moved to Trash (`deleted_at` set), newest trashed first.
    /// Hidden from `captures` and from search until restored or purged.
    #[serde(default)]
    pub trashed_captures: Vec<CaptureRecord>,
    /// Active saved voice profiles for `Settings > Tape` (ADR-0011).
    #[serde(default)]
    pub speaker_profiles: Vec<DbSpeakerProfile>,
    /// Persisted UI preferences.
    pub preferences: WorkspacePreferences,
}

/// Identifier-only search results across both FTS indexes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHitIds {
    /// Matching capture ids, best match first.
    pub capture_ids: Vec<String>,
    /// Matching task ids, best match first.
    pub task_ids: Vec<String>,
}

/// Versioned JSON export of a [`WorkspaceData`] snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSnapshot {
    /// Snapshot format version.
    pub version: u32,
    /// The serialized workspace payload.
    pub data: WorkspaceData,
}

impl WorkspaceSnapshot {
    /// Current snapshot format version.
    pub const CURRENT_VERSION: u32 = 1;

    /// Wrap workspace data in the current snapshot version.
    pub fn new(data: WorkspaceData) -> Self {
        Self {
            version: Self::CURRENT_VERSION,
            data,
        }
    }

    /// Serialize to a compact JSON string (round-trips via [`Self::from_json`]).
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Parse a snapshot produced by [`Self::to_json`].
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }
}

/// Per-store sync state: this device's sealed identity plus the persisted
/// HLC clock (resumed from `vault_meta` on open, ticked per mutation, and
/// persisted inside the same transaction as the row stamp + log event).
struct SyncContext {
    /// Behind an `RwLock` so ADR-0007 §4 vault adoption can swap the vault
    /// key in place (same device/transport keys) without reopening the
    /// store; readers snapshot a clone via `identity_snapshot`.
    identity: RwLock<SyncIdentity>,
    clock: Arc<Mutex<HlcClock>>,
}

impl Clone for SyncContext {
    fn clone(&self) -> Self {
        Self {
            identity: RwLock::new(self.identity_snapshot()),
            clock: Arc::clone(&self.clock),
        }
    }
}

impl SyncContext {
    fn identity_snapshot(&self) -> SyncIdentity {
        self.identity
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl std::fmt::Debug for SyncContext {
    /// The identity's own redacted `Debug` keeps the vault key out of any
    /// store-level debug output.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncContext")
            .field("identity", &self.identity_snapshot())
            .finish_non_exhaustive()
    }
}

/// Async persistence facade over [`Database`] for the local workspace.
#[derive(Debug, Clone)]
pub struct SpaceStore {
    db: Database,
    sync: Arc<SyncContext>,
    blobs: Arc<BlobStore>,
    /// Retained so identity upgrades (minted transport keys) and vault
    /// adoption can be persisted back to the same secret store.
    secrets: Arc<dyn SyncSecretStore>,
}

/// Map an identity-store failure onto the store error surface without
/// letting vault material leak into the message (only the error text).
fn identity_db_error(err: PeerSyncError) -> DbError {
    DbError::from(sqlx::Error::Protocol(format!("peer-sync identity: {err}")))
}

/// A mutation qualifies for the sync dual write when it targets the local
/// workspace with a UUID entity id — legacy non-UUID rows and MCP-sourced
/// rows stay out of the event log.
fn dual_sync_target(source_id: &str, entity_id: &str) -> bool {
    source_id == LOCAL_SOURCE_ID && EntityId::parse(entity_id).is_ok()
}

/// Local path string of a BLAKE3 hash when the blob is present in `blobs`.
fn resolved_blob_path(blobs: &BlobStore, hash: Option<&str>) -> Option<String> {
    hash.and_then(|hash| blobs.resolve_local_path(hash))
        .map(|path| path.to_string_lossy().into_owned())
}

/// Per-device read resolution for audio (D9): an existing local `audio_path`
/// file wins; otherwise the synced `audio_asset` hash resolves against this
/// device's blob store. A not-yet-fetched blob degrades to the original
/// local path (or `None` for peer-authored rows) — never an error.
fn resolved_audio_path(blobs: &BlobStore, row: &DbCapture) -> Option<String> {
    if let Some(path) = row.audio_path.as_deref()
        && Path::new(path).is_file()
    {
        return Some(path.to_owned());
    }
    resolved_blob_path(blobs, row.audio_asset.as_deref()).or_else(|| row.audio_path.clone())
}

/// Per-device read resolution for images (D9): a BLAKE3 `image_asset` hash
/// resolves to the local blob path when present and stays the hash when the
/// blob has not been fetched yet; sample keys and plain paths pass through.
fn resolved_image_asset(blobs: &BlobStore, row: &DbCapture) -> Option<String> {
    let value = row.image_asset.as_ref()?;
    if is_blob_hash(value) {
        return Some(resolved_blob_path(blobs, Some(value)).unwrap_or_else(|| value.clone()));
    }
    Some(value.clone())
}

/// Borrowed field projection used to build a core `Task` payload from either
/// a `TaskRecord` or a stored `DbTask` row.
struct TaskPayload<'a> {
    task_id: &'a str,
    title: &'a str,
    due_at: Option<&'a str>,
    due_label: &'a str,
    status: &'a str,
    capture_id: Option<&'a str>,
}

impl SpaceStore {
    /// Open a store in the given mode and seed brand-new databases once.
    /// Uses an ephemeral in-memory identity (fresh device id + vault per
    /// process); production boots should call [`Self::open_with_os_keyring`]
    /// so the identity survives restarts.
    pub async fn open(mode: StoreOpenMode) -> Result<Self, DbError> {
        Self::open_with(mode, Arc::new(MemorySyncSecretStore::new())).await
    }

    /// Open with the OS keyring as identity store. Falls back to an
    /// ephemeral in-memory identity when the platform credential store is
    /// unavailable, so a headless or keyring-less host still boots.
    pub async fn open_with_os_keyring(mode: StoreOpenMode) -> Result<Self, DbError> {
        let keyring = OsSyncKeyringStore::default();
        match keyring.load() {
            Ok(_) => Self::open_with(mode, Arc::new(keyring)).await,
            Err(_) => Self::open_with(mode, Arc::new(MemorySyncSecretStore::new())).await,
        }
    }

    /// Open with an injected identity store (unit tests use
    /// [`MemorySyncSecretStore`]; the host keyring is never touched there).
    /// Loads the stored identity or generates+mints one, then resumes the
    /// HLC clock from the persisted `hlc.last` meta row.
    pub async fn open_with(
        mode: StoreOpenMode,
        secrets: Arc<dyn SyncSecretStore>,
    ) -> Result<Self, DbError> {
        Self::open_with_blobs(mode, secrets, Arc::new(BlobStore::at_default_dir())).await
    }

    /// Open with an injected identity store and blob store (tests point the
    /// blob store at a temp directory; production uses
    /// [`BlobStore::at_default_dir`]).
    pub async fn open_with_blobs(
        mode: StoreOpenMode,
        secrets: Arc<dyn SyncSecretStore>,
        blobs: Arc<BlobStore>,
    ) -> Result<Self, DbError> {
        let db = match mode {
            StoreOpenMode::DefaultFile => Database::connect_file(default_db_path()).await?,
            StoreOpenMode::File(path) => Database::connect_file(path).await?,
            StoreOpenMode::InMemory => Database::connect_in_memory().await?,
        };
        let identity = match secrets.load().map_err(identity_db_error)? {
            Some(identity) => {
                // ADR-0009 §3 backward-compatible upgrade: a pre-B4b entry
                // had its transport keys minted on load — persist them
                // once (best effort, like first-run minting below) so the
                // endpoint id / X25519 identity is stable from now on.
                if identity.needs_key_persist_upgrade() {
                    let _ = secrets.save(&identity);
                }
                identity
            }
            None => {
                let identity = SyncIdentity::generate();
                // A save failure (read-only keyring, locked secret service)
                // must not brick the app: this session runs on the fresh
                // identity and retries persistence on the next boot.
                let _ = secrets.save(&identity);
                identity
            }
        };
        let store = Self {
            db,
            sync: Arc::new(SyncContext {
                identity: RwLock::new(identity),
                clock: Arc::new(Mutex::new(HlcClock::new())),
            }),
            blobs,
            secrets,
        };
        let last = store
            .db
            .get_vault_meta(META_LAST_HLC)
            .await?
            .and_then(|raw| Hlc::decode(&raw).ok())
            .unwrap_or(Hlc::ZERO);
        *store
            .sync
            .clock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = HlcClock::resume_from(last);
        store
            .db
            .set_vault_meta(
                META_DEVICE_ID,
                store.sync.identity_snapshot().device_id().as_str(),
            )
            .await?;
        Ok(store)
    }

    /// The underlying database (for lower-level inspection in tests).
    pub fn database(&self) -> &Database {
        &self.db
    }

    /// This store's sealed sync identity (device id + vault key). Reserved
    /// for the Layer-5 peer-sync service; never surfaced to app/ui.
    /// Returns an owned snapshot (the live identity sits behind an
    /// `RwLock` so vault adoption can swap it in place).
    pub(crate) fn sync_identity(&self) -> SyncIdentity {
        self.sync.identity_snapshot()
    }

    /// ADR-0007 §4 vault adoption: replaces the vault key (device id and
    /// transport keys preserved), persisting the adopted identity first.
    /// Callers gate this on the no-local-user-data rule — sealed events
    /// under the old vault would otherwise be stranded.
    pub(crate) fn adopt_vault_key(
        &self,
        vault: crate::services::core::crypto::VaultKey,
    ) -> Result<(), PeerSyncError> {
        let adopted = self.sync.identity_snapshot().with_vault_key(vault);
        self.secrets.save(&adopted)?;
        *self
            .sync
            .identity
            .write()
            .map_err(|_| PeerSyncError("sync identity lock poisoned".to_owned()))? = adopted;
        Ok(())
    }

    /// This store's content-addressed media blob store (D9). Sync payloads
    /// carry only BLAKE3 hashes; this resolves them to per-device paths.
    pub fn blob_store(&self) -> &BlobStore {
        &self.blobs
    }

    /// Every distinct BLAKE3 media hash referenced by active or trashed
    /// local captures (ADR-0096 backup sidecar), first-seen order: the
    /// `audio_asset` / `image_asset` wire columns plus hash-shaped
    /// `audio_path` values and blob-store paths whose file name is a hash.
    /// Sample keys and plain device paths are not content addresses and
    /// are dropped.
    pub async fn referenced_media_hashes(&self) -> Result<Vec<String>, DbError> {
        fn hash_of(value: Option<&str>) -> Option<String> {
            let value = value?;
            if is_blob_hash(value) {
                return Some(value.to_owned());
            }
            let name = Path::new(value).file_name()?.to_str()?;
            is_blob_hash(name).then(|| name.to_owned())
        }
        let mut seen: Vec<String> = Vec::new();
        let mut rows = self.db.list_captures(LOCAL_SOURCE_ID).await?;
        rows.extend(self.db.list_trashed_captures(LOCAL_SOURCE_ID).await?);
        for row in &rows {
            for candidate in [
                hash_of(row.image_asset.as_deref()),
                hash_of(row.audio_asset.as_deref()),
                hash_of(row.audio_path.as_deref()),
            ]
            .into_iter()
            .flatten()
            {
                if !seen.contains(&candidate) {
                    seen.push(candidate);
                }
            }
        }
        Ok(seen)
    }

    /// Resolve a synced capture's `audio_asset` hash to this device's local
    /// blob path when the blob is present, persisting it as the row's local
    /// `audio_path`. Missing blobs are a graceful no-op (the blob may be
    /// fetched later; [`Self::load_workspace`] re-resolves on every read).
    pub(crate) async fn resolve_local_blob_paths(&self, capture_id: &str) -> Result<(), DbError> {
        let Some(row) = self.db.get_capture(LOCAL_SOURCE_ID, capture_id).await? else {
            return Ok(());
        };
        if let Some(path) = resolved_blob_path(&self.blobs, row.audio_asset.as_deref())
            && row.audio_path.as_deref() != Some(path.as_str())
        {
            self.db
                .set_capture_audio_path(LOCAL_SOURCE_ID, capture_id, Some(&path))
                .await?;
        }
        Ok(())
    }

    /// Observes remote stamps (user group + optional AI group) in the
    /// persisted clock and returns the encoded post-observation position to
    /// store as `vault_meta` `hlc.last` (same rule as mobile's engine: the
    /// observation commits with the row + log event in one transaction).
    pub(crate) fn observe_sync_clock(&self, user: Hlc, ai: Option<Hlc>) -> String {
        let mut guard = self
            .sync
            .clock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.observe(user);
        if let Some(ai) = ai {
            guard.observe(ai);
        }
        guard.last().encode()
    }

    /// Human-readable location label (`<path>` or `"in-memory"`).
    pub fn location_label(&self) -> String {
        self.db
            .path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "in-memory".to_owned())
    }

    /// Close the pool, flushing WAL sidecars.
    pub async fn close(&self) {
        self.db.close().await;
    }

    // -- sync dual-write helpers (Phase B1 / D5) -----------------------------

    /// Tick the persisted HLC clock and return the 24-char stamp encoding.
    /// The value is persisted via `vault_meta` inside the same transaction
    /// as the row stamp and the log event, so a failed transaction never
    /// leaves a stamped row without its event (or vice versa).
    fn tick_sync_hlc(&self) -> String {
        let mut guard = self
            .sync
            .clock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.tick().encode()
    }

    /// D9 ingest pipeline for one capture's media, returning the wire pair
    /// `(audio_asset hash, image_asset wire value)`. Existing local files are
    /// hashed into the blob store; already-hashed values pass through;
    /// sample keys (`"desk_blueprint"`…) are preserved verbatim. A path-like
    /// value whose file is missing never travels — it degrades to `None` for
    /// images (and to any previously persisted hash for audio) rather than
    /// leaking a device-local path into a sealed payload.
    fn blob_asset_pair(
        &self,
        audio_path: Option<&str>,
        existing_audio_asset: Option<&str>,
        image_asset: Option<&str>,
    ) -> (Option<String>, Option<String>) {
        (
            self.ingest_audio_asset(audio_path, existing_audio_asset),
            self.wire_image_asset(image_asset),
        )
    }

    fn ingest_audio_asset(
        &self,
        audio_path: Option<&str>,
        existing_audio_asset: Option<&str>,
    ) -> Option<String> {
        if let Some(path) = audio_path.filter(|path| !path.is_empty()) {
            if is_blob_hash(path) {
                return Some(path.to_owned());
            }
            let path = Path::new(path);
            if path.is_file()
                && let Ok(hash) = self.blobs.put_file(path)
            {
                return Some(hash);
            }
        }
        existing_audio_asset
            .filter(|hash| is_blob_hash(hash))
            .map(str::to_owned)
    }

    fn wire_image_asset(&self, image_asset: Option<&str>) -> Option<String> {
        let value = image_asset?;
        if value.is_empty() || is_blob_hash(value) {
            return Some(value.to_owned());
        }
        let path = Path::new(value);
        if path.is_file() {
            return self.blobs.put_file(path).ok();
        }
        if value.contains('/') || value.contains('\\') {
            return None;
        }
        Some(value.to_owned())
    }

    /// Build the sync stamp carried by a payload written by this device.
    fn sync_stamp(&self, hlc_enc: &str) -> SyncStamp {
        SyncStamp {
            hlc: Hlc::decode(hlc_enc).unwrap_or(Hlc::ZERO),
            device: self.sync.identity_snapshot().device_id().clone(),
            deleted: false,
        }
    }

    /// Project a service-level capture record into the shared core domain
    /// record. Non-UUID collection memberships (sample rows) are dropped:
    /// peers only ever resolve UUID memberships anyway.
    fn capture_payload_from_record(
        &self,
        record: &CaptureRecord,
        hlc_enc: &str,
        audio_asset: Option<String>,
        wire_image_asset: Option<String>,
    ) -> Result<Capture, DbError> {
        Ok(Capture {
            id: EntityId::parse(&record.id).map_err(|err| {
                DbError::from(sqlx::Error::Protocol(format!("capture id invalid: {err}")))
            })?,
            source_id: LOCAL_SOURCE_ID.to_owned(),
            kind: CaptureKind::parse(kind_label(record.kind)).unwrap_or(CaptureKind::Note),
            title: record.title.clone(),
            summary: record.summary.clone(),
            body: record.body.clone(),
            created_at: record.created_at.clone(),
            audio_path: record.audio_path.clone(),
            audio_duration: record.audio_duration.clone(),
            transcript: record.transcript.clone(),
            image_caption: record.image_caption.clone(),
            image_asset: wire_image_asset,
            ai_status: record.ai_status.clone(),
            ai_discarded_image: record.ai_discarded_image,
            tags: record.tags.clone(),
            ai_stamp: Default::default(),
            links: record
                .links
                .iter()
                .map(|link| CaptureLink {
                    url: link.url.clone(),
                    title: link.title.clone(),
                    domain: link.domain.clone(),
                })
                .collect(),
            audio_asset,
            collection_ids: record
                .collection_ids
                .iter()
                .filter_map(|id| EntityId::parse(id).ok())
                .collect(),
            trashed_at: record.deleted_at.clone(),
            stamp: self.sync_stamp(hlc_enc),
        })
    }

    /// Project a database capture row into the core domain record, with
    /// `title`/`body`/`trashed_at` overrides for the trash/restore/edit
    /// paths (the pre-read row carries the pre-mutation values).
    fn capture_payload_from_row(
        &self,
        row: &DbCapture,
        collection_ids: &[String],
        hlc_enc: &str,
        trashed_at: Option<String>,
        title: &str,
        body: &str,
    ) -> Result<Capture, DbError> {
        // D9: re-derive the wire hashes from the stored row — an existing
        // local audio file re-hashes to the same content address, a stored
        // hash passes through, and sample image keys are preserved.
        let (audio_asset, image_asset) = self.blob_asset_pair(
            row.audio_path.as_deref(),
            row.audio_asset.as_deref(),
            row.image_asset.as_deref(),
        );
        Ok(Capture {
            id: EntityId::parse(&row.capture_id).map_err(|err| {
                DbError::from(sqlx::Error::Protocol(format!("capture id invalid: {err}")))
            })?,
            source_id: LOCAL_SOURCE_ID.to_owned(),
            kind: CaptureKind::parse(&row.kind).unwrap_or(CaptureKind::Note),
            title: title.to_owned(),
            summary: row.summary.clone(),
            body: body.to_owned(),
            created_at: row.created_at.clone(),
            audio_path: row.audio_path.clone(),
            audio_duration: row.audio_duration.clone(),
            transcript: row.transcript.clone(),
            image_caption: row.image_caption.clone(),
            image_asset,
            ai_status: row.ai_status.clone(),
            ai_discarded_image: row.ai_discarded_image,
            tags: row.tags.clone(),
            ai_stamp: Default::default(),
            links: row
                .links
                .iter()
                .map(|link| CaptureLink {
                    url: link.url.clone(),
                    title: link.title.clone(),
                    domain: link.domain.clone(),
                })
                .collect(),
            audio_asset,
            collection_ids: collection_ids
                .iter()
                .filter_map(|id| EntityId::parse(id).ok())
                .collect(),
            trashed_at,
            stamp: self.sync_stamp(hlc_enc),
        })
    }

    /// Project a task row (or record) into the core domain record. A tied
    /// capture whose id is not a UUID (sample row) travels as `None`.
    /// Field projection for a task payload (keeps `task_payload` under
    /// clippy's argument budget).
    fn task_payload(&self, spec: TaskPayload<'_>, hlc_enc: &str) -> Result<Task, DbError> {
        Ok(Task {
            id: EntityId::parse(spec.task_id).map_err(|err| {
                DbError::from(sqlx::Error::Protocol(format!("task id invalid: {err}")))
            })?,
            source_id: LOCAL_SOURCE_ID.to_owned(),
            title: spec.title.to_owned(),
            due_at: spec.due_at.map(str::to_owned),
            due_label: spec.due_label.to_owned(),
            status: TaskStatus::parse(spec.status).unwrap_or(TaskStatus::Upcoming),
            capture_id: spec.capture_id.and_then(|id| EntityId::parse(id).ok()),
            stamp: self.sync_stamp(hlc_enc),
        })
    }

    /// Project a collection record into the core domain record.
    fn collection_payload(
        &self,
        record: &CollectionRecord,
        hlc_enc: &str,
    ) -> Result<Collection, DbError> {
        Ok(Collection {
            id: EntityId::parse(&record.id).map_err(|err| {
                DbError::from(sqlx::Error::Protocol(format!(
                    "collection id invalid: {err}"
                )))
            })?,
            source_id: LOCAL_SOURCE_ID.to_owned(),
            name: record.name.clone(),
            kind: CollectionKind::parse(collection_kind_label(record.smart))
                .unwrap_or(CollectionKind::Manual),
            rule: record.rule.clone(),
            stamp: self.sync_stamp(hlc_enc),
        })
    }

    /// Seal a domain payload into a `SyncEvent` (fresh UUIDv7 event id,
    /// AAD over `(device, event_id)`, `audio_path` stripped per D9).
    fn seal_capture_event(&self, capture: &Capture) -> Result<SyncEvent, DbError> {
        // D9 belt-and-braces: `capture_upsert` already strips `audio_path`,
        // but the local locator must never reach the sealer at all.
        let mut wire = capture.clone();
        wire.audio_path = None;
        SyncEvent::capture_upsert(self.sync.identity_snapshot().vault(), &wire)
            .map_err(|err| DbError::from(sqlx::Error::Protocol(err.to_string())))
    }

    fn seal_task_event(&self, task: &Task) -> Result<SyncEvent, DbError> {
        SyncEvent::task_upsert(self.sync.identity_snapshot().vault(), task)
            .map_err(|err| DbError::from(sqlx::Error::Protocol(err.to_string())))
    }

    fn seal_collection_event(&self, collection: &Collection) -> Result<SyncEvent, DbError> {
        SyncEvent::collection_upsert(self.sync.identity_snapshot().vault(), collection)
            .map_err(|err| DbError::from(sqlx::Error::Protocol(err.to_string())))
    }

    /// Toggles-only JSON stored under `sync.prefs.json` — byte-compatible
    /// with mobile's `upsert_sync_prefs_on` shape.
    fn sync_prefs_toggles_json(prefs: &SyncPrefs) -> String {
        serde_json::json!({
            "sync_images": prefs.sync_images,
            "sync_audio": prefs.sync_audio,
            "allow_relay": prefs.allow_relay,
        })
        .to_string()
    }

    /// Writes the three `vault_meta` sync-prefs keys inside `tx`
    /// (toggles JSON + stamp HLC/device duplicates, mirroring mobile).
    pub(crate) async fn set_sync_prefs_tx(
        &self,
        tx: &mut sqlx::sqlite::SqliteTransaction<'_>,
        prefs: &SyncPrefs,
    ) -> Result<(), DbError> {
        let toggles = Self::sync_prefs_toggles_json(prefs);
        self.db
            .set_vault_meta_tx(tx, SYNC_PREFS_JSON_KEY, &toggles)
            .await?;
        self.db
            .set_vault_meta_tx(tx, SYNC_PREFS_HLC_KEY, &prefs.stamp.hlc.encode())
            .await?;
        self.db
            .set_vault_meta_tx(tx, SYNC_PREFS_DEVICE_KEY, prefs.stamp.device.as_str())
            .await
    }

    /// The vault-synced sync preferences, or factory defaults (both media
    /// kinds on, legacy stamp) when no prefs write has landed yet.
    pub async fn load_sync_prefs(&self) -> Result<SyncPrefs, DbError> {
        let toggles = self.db.get_vault_meta(SYNC_PREFS_JSON_KEY).await?;
        let hlc = self.db.get_vault_meta(SYNC_PREFS_HLC_KEY).await?;
        let device = self.db.get_vault_meta(SYNC_PREFS_DEVICE_KEY).await?;
        if toggles.is_none() && hlc.is_none() {
            return Ok(SyncPrefs::defaults());
        }
        let mut prefs = SyncPrefs::defaults();
        if let Some(raw) = &toggles
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(raw)
        {
            prefs.sync_images = value
                .get("sync_images")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            prefs.sync_audio = value
                .get("sync_audio")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            // Pre-relay payloads have no key: opt-in defaults to `false`.
            prefs.allow_relay = value
                .get("allow_relay")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
        }
        prefs.stamp = SyncStamp {
            hlc: hlc
                .as_deref()
                .and_then(|raw| Hlc::decode(raw).ok())
                .unwrap_or(Hlc::ZERO),
            device: device
                .as_deref()
                .and_then(|raw| DeviceId::parse(raw).ok())
                .unwrap_or_else(DeviceId::legacy),
            deleted: false,
        };
        Ok(prefs)
    }

    /// Stamp, persist, and seal-log the `SyncPrefs` singleton in ONE
    /// transaction (meta keys + `hlc.last` + event commit together), so
    /// peers converge on the fixed singleton id by HLC last-writer-wins.
    pub async fn save_sync_prefs(
        &self,
        sync_images: bool,
        sync_audio: bool,
        allow_relay: bool,
    ) -> Result<SyncPrefs, DbError> {
        let hlc_enc = self.tick_sync_hlc();
        let prefs = SyncPrefs {
            sync_images,
            sync_audio,
            allow_relay,
            stamp: self.sync_stamp(&hlc_enc),
        };
        let event = SyncEvent::sync_prefs_upsert(self.sync.identity_snapshot().vault(), &prefs)
            .map_err(|err| DbError::from(sqlx::Error::Protocol(err.to_string())))?;
        let mut tx = self.db.pool().begin().await?;
        self.set_sync_prefs_tx(&mut tx, &prefs).await?;
        self.log_sync_event_tx(&mut tx, &hlc_enc, &event).await?;
        tx.commit().await?;
        Ok(prefs)
    }

    /// Serialize a sealed event into the primitive log-row shape.
    pub(crate) fn sync_event_row(event: &SyncEvent) -> Result<NewSyncEvent, DbError> {
        let payload_json = serde_json::to_string(&event.payload).map_err(|err| {
            DbError::from(sqlx::Error::Protocol(format!(
                "sealed payload encode failed: {err}"
            )))
        })?;
        // Migration 0008's frozen CHECK constraint lists only the four
        // classic kinds, and `INSERT OR IGNORE` would silently drop a
        // `sync_prefs` row. The singleton therefore rides the log under
        // `collection` (the same mapping mobile uses for its stamp
        // table) and is restored to `SyncPrefs` on read — entity id
        // `sync_prefs` can never name a real collection.
        let stored_kind = if event.entity_kind == EntityKind::SyncPrefs {
            EntityKind::Collection.as_str()
        } else {
            event.entity_kind.as_str()
        };
        Ok(NewSyncEvent {
            event_id: event.event_id.as_str().to_owned(),
            entity_kind: stored_kind.to_owned(),
            entity_id: event.entity_id.clone(),
            op: event.op.as_str().to_owned(),
            hlc: event.hlc.encode(),
            ai_hlc: event.ai_hlc.map(|hlc| hlc.encode()),
            ai_device: event.ai_device.as_ref().map(|d| d.as_str().to_owned()),
            device_id: event.device_id.as_str().to_owned(),
            created_at: event.created_at.clone(),
            payload_json,
        })
    }

    /// Persist the clock position + append the sealed event, both inside the
    /// caller's open transaction.
    pub(crate) async fn log_sync_event_tx(
        &self,
        tx: &mut sqlx::sqlite::SqliteTransaction<'_>,
        hlc_enc: &str,
        event: &SyncEvent,
    ) -> Result<(), DbError> {
        self.db
            .set_vault_meta_tx(tx, META_LAST_HLC, hlc_enc)
            .await?;
        self.db
            .append_sync_event_tx(tx, &Self::sync_event_row(event)?)
            .await
    }

    /// Manual collection memberships of one capture (pool read, before the
    /// write transaction opens — the in-memory pool is single-connection).
    pub(crate) async fn collection_ids_for_capture(
        &self,
        capture_id: &str,
    ) -> Result<Vec<String>, DbError> {
        Ok(
            sqlx::query_scalar::<_, String>(COLLECTION_IDS_FOR_CAPTURE_SQL)
                .bind(capture_id)
                .fetch_all(self.db.pool())
                .await?,
        )
    }

    /// Shared synced capture-mutation pipeline: pre-read outside the tx,
    /// tick the persisted HLC, open one transaction, apply the mutation,
    /// stamp the row, seal/log the upsert event, and commit atomically.
    async fn mutate_capture_synced(
        &self,
        source_id: &str,
        capture_id: &str,
        mutation: SyncedCaptureMutation<'_>,
    ) -> Result<bool, DbError> {
        let dual = match &mutation {
            SyncedCaptureMutation::ToggleMembership { collection_id } => {
                dual_sync_target(source_id, capture_id) && EntityId::parse(*collection_id).is_ok()
            }
            SyncedCaptureMutation::Save { record, .. } => dual_sync_target(source_id, &record.id),
            _ => dual_sync_target(source_id, capture_id),
        };
        let needs_existing = dual || matches!(&mutation, SyncedCaptureMutation::Save { .. });
        // Pre-read outside the transaction: the in-memory pool has a single
        // connection, so a pool read inside an open tx would deadlock.
        let existing = if needs_existing {
            self.db.get_capture(source_id, capture_id).await?
        } else {
            None
        };
        let linked_tasks = if matches!(&mutation, SyncedCaptureMutation::Tombstone) {
            self.db.tasks_for_capture(source_id, capture_id).await?
        } else {
            Vec::new()
        };
        let collection_ids = if dual && !matches!(&mutation, SyncedCaptureMutation::Save { .. }) {
            self.collection_ids_for_capture(capture_id).await?
        } else {
            Vec::new()
        };
        // D9: ingest existing local media files into the blob store BEFORE
        // the tx (filesystem reads must not run inside the single-connection
        // transaction). Only the resulting hashes ride the sealed payload.
        let blob_pair = match (&mutation, dual) {
            (SyncedCaptureMutation::Save { record, .. }, true) => self.blob_asset_pair(
                record.audio_path.as_deref(),
                existing.as_ref().and_then(|row| row.audio_asset.as_deref()),
                record.image_asset.as_deref(),
            ),
            _ => (None, None),
        };
        let hlc_enc = if dual {
            self.tick_sync_hlc()
        } else {
            String::new()
        };
        let device = self
            .sync
            .identity_snapshot()
            .device_id()
            .as_str()
            .to_owned();

        let mut tx = self.db.pool().begin().await?;
        let mut changed = true;
        let payload = match &mutation {
            SyncedCaptureMutation::Trash { stamp } => {
                changed = self
                    .db
                    .trash_capture_tx(&mut tx, source_id, capture_id, stamp)
                    .await?;
                if !changed {
                    tx.rollback().await?;
                    return Ok(false);
                }
                let row = existing.as_ref().ok_or_else(|| {
                    // Row vanished between the pre-read and the trash write
                    // (concurrent purge): no payload can be sealed.
                    DbError::from(sqlx::Error::RowNotFound)
                })?;
                CaptureSyncPayload::Row {
                    trashed_at: Some((*stamp).to_owned()),
                    title: row.title.clone(),
                    body: row.body.clone(),
                    collection_ids,
                    deleted: false,
                    stamp_row: true,
                }
            }
            SyncedCaptureMutation::Restore => {
                changed = self
                    .db
                    .restore_capture_tx(&mut tx, source_id, capture_id)
                    .await?;
                if !changed {
                    tx.rollback().await?;
                    return Ok(false);
                }
                let row = existing.as_ref().ok_or_else(|| {
                    // Row vanished between the pre-read and the restore write
                    // (concurrent purge): nothing to re-stamp.
                    DbError::from(sqlx::Error::RowNotFound)
                })?;
                CaptureSyncPayload::Row {
                    trashed_at: None,
                    title: row.title.clone(),
                    body: row.body.clone(),
                    collection_ids,
                    deleted: false,
                    stamp_row: true,
                }
            }
            SyncedCaptureMutation::UpdateContent { title, body } => {
                changed = self
                    .db
                    .update_capture_content_tx(&mut tx, source_id, capture_id, title, body)
                    .await?;
                if !changed {
                    tx.rollback().await?;
                    return Ok(false);
                }
                let row = existing.as_ref().ok_or_else(|| {
                    // Row vanished between the pre-read and the edit write
                    // (concurrent purge): nothing to re-stamp.
                    DbError::from(sqlx::Error::RowNotFound)
                })?;
                CaptureSyncPayload::Row {
                    trashed_at: row.deleted_at.clone(),
                    title: (*title).to_owned(),
                    body: (*body).to_owned(),
                    collection_ids,
                    deleted: false,
                    stamp_row: true,
                }
            }
            SyncedCaptureMutation::Tombstone => {
                let marked = self
                    .db
                    .mark_tombstone_tx(&mut tx, "capture", source_id, capture_id, &hlc_enc, &device)
                    .await?;
                if !marked {
                    tx.rollback().await?;
                    return Ok(false);
                }
                let row = existing.as_ref().ok_or_else(|| {
                    // Row vanished between the pre-read and the tombstone write
                    // (concurrent purge): no payload can be sealed.
                    DbError::from(sqlx::Error::RowNotFound)
                })?;
                for task in linked_tasks
                    .iter()
                    .filter(|task| dual_sync_target(source_id, task.task_id.as_str()))
                {
                    let task_marked = self
                        .db
                        .mark_tombstone_tx(
                            &mut tx,
                            "task",
                            source_id,
                            task.task_id.as_str(),
                            &hlc_enc,
                            &device,
                        )
                        .await?;
                    if !task_marked {
                        continue;
                    }
                    let mut payload = self.task_payload(
                        TaskPayload {
                            task_id: task.task_id.as_str(),
                            title: task.title.as_str(),
                            due_at: task.due_at.as_deref(),
                            due_label: task.due_label.as_str(),
                            status: task.status.as_str(),
                            capture_id: task.capture_id.as_deref(),
                        },
                        &hlc_enc,
                    )?;
                    payload.stamp.deleted = true;
                    let event = self.seal_task_event(&payload)?;
                    self.log_sync_event_tx(&mut tx, &hlc_enc, &event).await?;
                }
                CaptureSyncPayload::Row {
                    trashed_at: row.deleted_at.clone(),
                    title: row.title.clone(),
                    body: row.body.clone(),
                    collection_ids,
                    deleted: true,
                    stamp_row: false,
                }
            }
            SyncedCaptureMutation::Save { record, sync_state } => {
                let capture = new_capture(source_id, record, sync_state);
                if let Some(row) = existing.as_ref() {
                    self.db.update_capture_full_tx(&mut tx, &capture).await?;
                    self.db
                        .set_capture_sync_meta_tx(
                            &mut tx,
                            source_id,
                            &record.id,
                            &SyncMeta {
                                sync_state,
                                remote_id: row.remote_id.as_deref(),
                                remote_updated_at: row.remote_updated_at.as_deref(),
                                raw_payload_json: row.raw_payload_json.as_deref(),
                            },
                        )
                        .await?;
                    if let Some(created_at) = record.created_at.as_deref() {
                        self.db
                            .set_capture_created_at_tx(
                                &mut tx,
                                source_id,
                                &record.id,
                                Some(created_at),
                            )
                            .await?;
                    }
                    let current: Vec<String> =
                        sqlx::query_scalar::<_, String>(COLLECTION_IDS_FOR_CAPTURE_SQL)
                            .bind(&record.id)
                            .fetch_all(&mut *tx)
                            .await?;
                    for stale in current
                        .iter()
                        .filter(|c| !record.collection_ids.contains(c))
                    {
                        self.db
                            .remove_collection_capture_tx(&mut tx, source_id, stale, &record.id)
                            .await?;
                    }
                    for wanted in &record.collection_ids {
                        self.db
                            .add_collection_capture_tx(&mut tx, source_id, wanted, &record.id)
                            .await?;
                    }
                    let current_relations = self
                        .db
                        .list_capture_relations_tx(&mut tx, &record.id)
                        .await?;
                    for stale in current_relations
                        .iter()
                        .filter(|r| !record.related_ids.contains(r))
                    {
                        self.db
                            .remove_capture_relation_tx(&mut tx, &record.id, stale)
                            .await?;
                    }
                    for related in &record.related_ids {
                        self.db
                            .add_capture_relation_tx(&mut tx, source_id, &record.id, related)
                            .await?;
                    }
                } else {
                    self.db.insert_capture_tx(&mut tx, &capture).await?;
                    for wanted in &record.collection_ids {
                        self.db
                            .add_collection_capture_tx(&mut tx, source_id, wanted, &record.id)
                            .await?;
                    }
                    for related in &record.related_ids {
                        self.db
                            .add_capture_relation_tx(&mut tx, source_id, &record.id, related)
                            .await?;
                    }
                }
                if dual {
                    CaptureSyncPayload::Record {
                        record,
                        audio_asset: blob_pair.0,
                        image_asset: blob_pair.1,
                    }
                } else {
                    CaptureSyncPayload::None
                }
            }
            SyncedCaptureMutation::ToggleMembership { collection_id } => {
                let present = sqlx::query_scalar::<_, i64>(MEMBERSHIP_EXISTS_SQL)
                    .bind(collection_id)
                    .bind(capture_id)
                    .fetch_one(&mut *tx)
                    .await?
                    > 0;
                changed = if present {
                    self.db
                        .remove_collection_capture_tx(&mut tx, source_id, collection_id, capture_id)
                        .await?
                } else {
                    self.db
                        .add_collection_capture_tx(&mut tx, source_id, collection_id, capture_id)
                        .await?
                };
                sqlx::query(COLLECTION_SYNC_STATE_SQL)
                    .bind(mutation_sync_state(source_id))
                    .bind(source_id)
                    .bind(collection_id)
                    .execute(&mut *tx)
                    .await?;
                if dual
                    && changed
                    && let Some(row) = existing.as_ref()
                {
                    let mut updated = collection_ids;
                    if present {
                        updated.retain(|id| id != collection_id);
                    } else if !updated.iter().any(|id| id == collection_id) {
                        updated.push((*collection_id).to_owned());
                    }
                    CaptureSyncPayload::Row {
                        trashed_at: row.deleted_at.clone(),
                        title: row.title.clone(),
                        body: row.body.clone(),
                        collection_ids: updated,
                        deleted: false,
                        stamp_row: true,
                    }
                } else {
                    CaptureSyncPayload::None
                }
            }
        };

        match payload {
            CaptureSyncPayload::None => {}
            CaptureSyncPayload::Row {
                trashed_at,
                title,
                body,
                collection_ids,
                deleted,
                stamp_row,
            } => {
                let row = existing.ok_or_else(|| DbError::from(sqlx::Error::RowNotFound))?;
                if stamp_row {
                    self.db
                        .set_capture_sync_stamp_tx(
                            &mut tx, source_id, capture_id, &hlc_enc, &device,
                        )
                        .await?;
                }
                let mut payload = self.capture_payload_from_row(
                    &row,
                    &collection_ids,
                    &hlc_enc,
                    trashed_at,
                    &title,
                    &body,
                )?;
                if deleted {
                    payload.stamp.deleted = true;
                }
                let event = self.seal_capture_event(&payload)?;
                self.log_sync_event_tx(&mut tx, &hlc_enc, &event).await?;
            }
            CaptureSyncPayload::Record {
                record,
                audio_asset,
                image_asset,
            } => {
                self.db
                    .set_capture_sync_stamp_tx(&mut tx, source_id, capture_id, &hlc_enc, &device)
                    .await?;
                self.db
                    .set_capture_blob_assets_tx(
                        &mut tx,
                        source_id,
                        capture_id,
                        audio_asset.as_deref(),
                        image_asset.as_deref(),
                    )
                    .await?;
                let payload =
                    self.capture_payload_from_record(record, &hlc_enc, audio_asset, image_asset)?;
                let event = self.seal_capture_event(&payload)?;
                self.log_sync_event_tx(&mut tx, &hlc_enc, &event).await?;
            }
        }
        tx.commit().await?;
        Ok(changed)
    }

    /// Task counterpart of [`Self::mutate_capture_synced`]: one shared
    /// pre-read -> HLC tick -> transaction -> stamp -> payload seal/log ->
    /// commit path for synced task mutations.
    async fn mutate_task_synced(
        &self,
        source_id: &str,
        task_id: &str,
        mutation: SyncedTaskMutation<'_>,
    ) -> Result<bool, DbError> {
        // Pre-read outside the tx (single-connection in-memory pool).
        let existing = self.db.get_task(source_id, task_id).await?;
        let hlc_enc = self.tick_sync_hlc();
        let device = self
            .sync
            .identity_snapshot()
            .device_id()
            .as_str()
            .to_owned();
        let mut tx = self.db.pool().begin().await?;
        let payload = match &mutation {
            SyncedTaskMutation::Save { record, sync_state } => {
                let status = task_status_label(record.status);
                if existing.is_some() {
                    self.db
                        .update_task_tx(
                            &mut tx,
                            source_id,
                            &record.id,
                            &record.title,
                            &record.due_label,
                            status,
                        )
                        .await?;
                    if record.due_at.is_some() {
                        self.db
                            .set_task_due_at_tx(
                                &mut tx,
                                source_id,
                                &record.id,
                                record.due_at.as_deref(),
                            )
                            .await?;
                    }
                } else {
                    self.db
                        .insert_task_tx(&mut tx, &new_task(source_id, record, sync_state))
                        .await?;
                }
                sqlx::query(TASK_SYNC_STATE_SQL)
                    .bind(sync_state)
                    .bind(source_id)
                    .bind(&record.id)
                    .execute(&mut *tx)
                    .await?;
                TaskSyncPayload::Record { record, status }
            }
            SyncedTaskMutation::SetStatus { status } => {
                let status_label = task_status_label(*status);
                let updated = self
                    .db
                    .set_task_status_tx(&mut tx, source_id, task_id, status_label)
                    .await?;
                if !updated {
                    tx.rollback().await?;
                    return Ok(false);
                }
                sqlx::query(TASK_SYNC_STATE_SQL)
                    .bind(mutation_sync_state(source_id))
                    .bind(source_id)
                    .bind(task_id)
                    .execute(&mut *tx)
                    .await?;
                TaskSyncPayload::Row {
                    status: Some(status_label.to_owned()),
                    deleted: false,
                    stamp_row: true,
                }
            }
            SyncedTaskMutation::Delete => {
                let marked = self
                    .db
                    .mark_tombstone_tx(&mut tx, "task", source_id, task_id, &hlc_enc, &device)
                    .await?;
                if !marked {
                    tx.rollback().await?;
                    return Ok(false);
                }
                TaskSyncPayload::Row {
                    status: None,
                    deleted: true,
                    stamp_row: false,
                }
            }
        };

        match payload {
            TaskSyncPayload::Record { record, status } => {
                self.db
                    .set_task_sync_stamp_tx(&mut tx, source_id, &record.id, &hlc_enc, &device)
                    .await?;
                let payload = self.task_payload(
                    TaskPayload {
                        task_id: &record.id,
                        title: &record.title,
                        due_at: record.due_at.as_deref(),
                        due_label: &record.due_label,
                        status,
                        capture_id: record.capture_id.as_deref(),
                    },
                    &hlc_enc,
                )?;
                let event = self.seal_task_event(&payload)?;
                self.log_sync_event_tx(&mut tx, &hlc_enc, &event).await?;
            }
            TaskSyncPayload::Row {
                status,
                deleted,
                stamp_row,
            } => {
                let row = existing.ok_or_else(|| DbError::from(sqlx::Error::RowNotFound))?;
                if stamp_row {
                    self.db
                        .set_task_sync_stamp_tx(&mut tx, source_id, task_id, &hlc_enc, &device)
                        .await?;
                }
                let mut payload = self.task_payload(
                    TaskPayload {
                        task_id: row.task_id.as_str(),
                        title: row.title.as_str(),
                        due_at: row.due_at.as_deref(),
                        due_label: row.due_label.as_str(),
                        status: status.as_deref().unwrap_or(row.status.as_str()),
                        capture_id: row.capture_id.as_deref(),
                    },
                    &hlc_enc,
                )?;
                if deleted {
                    payload.stamp.deleted = true;
                }
                let event = self.seal_task_event(&payload)?;
                self.log_sync_event_tx(&mut tx, &hlc_enc, &event).await?;
            }
        }
        tx.commit().await?;
        Ok(true)
    }

    /// Test-only fixture seeding: populate the synthetic sample workspace
    /// once; never again once the `workspace_seeded` setting is `"1"`. Seed
    /// rows and the seeded flag commit in ONE SQLite transaction.
    #[cfg(test)]
    pub async fn ensure_seeded(&self) -> Result<(), DbError> {
        if self
            .db
            .get_setting(SETTING_WORKSPACE_SEEDED)
            .await?
            .as_deref()
            == Some("1")
        {
            return Ok(());
        }
        let mut tx = self.db.pool().begin().await?;
        self.seed_rows_tx(&mut tx).await?;
        self.db
            .set_setting_tx(&mut tx, SETTING_WORKSPACE_SEEDED, "1")
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// 2-pass test fixture seeding: capture rows first (no relations), then
    /// relations and collection memberships once every referenced row exists
    /// — safe under `foreign_keys = ON`. Runs inside the caller's transaction
    /// so the seed is atomic end to end.
    #[cfg(test)]
    async fn seed_rows_tx(
        &self,
        tx: &mut sqlx::sqlite::SqliteTransaction<'_>,
    ) -> Result<(), DbError> {
        let service = SpaceService::new();

        // Pass 1: capture rows only (relations would violate FKs mid-seed).
        for record in service.captures() {
            self.db
                .insert_capture_tx(
                    tx,
                    &new_capture(LOCAL_SOURCE_ID, &record, SYNC_STATE_LOCAL_ONLY),
                )
                .await?;
        }

        // Pass 2: memberships, relations, and tasks. Demo events and the
        // sample smart collections are no longer seeded — they stay
        // mock-only (`mock::sample_events()` and the smart entries of
        // `mock::sample_collections()`).
        for collection in service.collections().into_iter().filter(|c| !c.smart) {
            self.db
                .insert_collection_tx(tx, &new_collection(LOCAL_SOURCE_ID, &collection))
                .await?;
        }
        for record in service.captures() {
            for related in &record.related_ids {
                self.db
                    .add_capture_relation_tx(tx, LOCAL_SOURCE_ID, &record.id, related)
                    .await?;
            }
        }
        for task in service.tasks() {
            self.db
                .insert_task_tx(tx, &new_task(LOCAL_SOURCE_ID, &task, SYNC_STATE_LOCAL_ONLY))
                .await?;
        }
        Ok(())
    }

    /// Load the full local workspace, populating `collection_ids` on every
    /// capture from the collection membership rows.
    pub async fn load_workspace(&self) -> Result<WorkspaceData, DbError> {
        let now = datetime::now_local();
        // 30-day Trash auto-purge runs on every load: captures trashed
        // longer than TRASH_RETENTION_DAYS (plus their linked tasks and
        // on-disk media) leave the workspace permanently before lists read.
        let cutoff = datetime::format_local_iso(now - chrono::Duration::days(TRASH_RETENTION_DAYS));
        self.purge_expired_trash(cutoff.as_str()).await?;
        let collections_db = self.db.list_collections(LOCAL_SOURCE_ID).await?;
        let mut membership: HashMap<String, Vec<String>> = HashMap::new();
        for collection in &collections_db {
            for capture_id in &collection.capture_ids {
                membership
                    .entry(capture_id.clone())
                    .or_default()
                    .push(collection.collection_id.clone());
            }
        }

        // D9 read resolution: synced hashes resolve to this device's blob
        // paths when present; unfetched blobs degrade gracefully (below).
        let blobs = Arc::clone(&self.blobs);
        let to_record = |db_capture: DbCapture| {
            let image_asset = resolved_image_asset(&blobs, &db_capture);
            let audio_path = resolved_audio_path(&blobs, &db_capture);
            CaptureRecord {
                id: db_capture.capture_id.clone(),
                kind: capture_kind_from_label(&db_capture.kind),
                title: db_capture.title,
                summary: db_capture.summary,
                body: db_capture.body,
                audio_duration: db_capture.audio_duration,
                image_caption: db_capture.image_caption,
                image_asset,
                audio_path,
                transcript: db_capture.transcript,
                ai_status: db_capture.ai_status,
                ai_discarded_image: db_capture.ai_discarded_image,
                tags: db_capture.tags,
                links: db_capture
                    .links
                    .into_iter()
                    .map(|l| ExtractedLinkRecord {
                        url: l.url,
                        title: l.title,
                        domain: l.domain,
                    })
                    .collect(),
                collection_ids: membership
                    .get(&db_capture.capture_id)
                    .cloned()
                    .unwrap_or_default(),
                related_ids: db_capture.related_ids,
                created_label: db_capture
                    .created_at
                    .as_deref()
                    .and_then(datetime::parse_local_iso)
                    .map(|created| datetime::format_created_label(created, now))
                    .unwrap_or(db_capture.created_label),
                created_at: db_capture.created_at,
                deleted_at: db_capture.deleted_at,
            }
        };
        let captures: Vec<CaptureRecord> = self
            .db
            .list_captures(LOCAL_SOURCE_ID)
            .await?
            .into_iter()
            .map(&to_record)
            .collect();
        let trashed_captures: Vec<CaptureRecord> = self
            .db
            .list_trashed_captures(LOCAL_SOURCE_ID)
            .await?
            .into_iter()
            .map(to_record)
            .collect();

        let events = self
            .db
            .list_events(LOCAL_SOURCE_ID)
            .await?
            .into_iter()
            .map(|e| EventRecord {
                id: e.event_id,
                title: e.title,
                time_label: e.time_label,
                location: e.location,
            })
            .collect();

        let tasks = self
            .db
            .list_tasks(LOCAL_SOURCE_ID, None)
            .await?
            .into_iter()
            .map(|t| db_task_to_record(t, now))
            .collect();

        let collections = collections_db
            .into_iter()
            .map(|c| CollectionRecord {
                id: c.collection_id,
                name: c.name,
                smart: c.kind == COLLECTION_KIND_SMART,
                rule: c.rule,
                capture_ids: c.capture_ids,
            })
            .collect();

        let speaker_profiles = self.db.list_speaker_profiles().await?;

        Ok(WorkspaceData {
            captures,
            events,
            tasks,
            collections,
            clipboard: None,
            trashed_captures,
            speaker_profiles,
            preferences: self.load_preferences().await?,
        })
    }

    /// All non-deleted tasks in the local source, including tasks whose parent
    /// capture is currently trashed (used by backup merge idempotency).
    pub(crate) async fn load_all_tasks(&self) -> Result<Vec<TaskRecord>, DbError> {
        let now = datetime::now_local();
        Ok(self
            .db
            .list_all_tasks(LOCAL_SOURCE_ID)
            .await?
            .into_iter()
            .map(|t| db_task_to_record(t, now))
            .collect())
    }

    /// Insert-or-update a capture in `source_id`, reconciling collection
    /// memberships, relations, media fields, and links. All statements
    /// commit or roll back as one transaction.
    pub async fn save_capture(
        &self,
        source_id: &str,
        record: &CaptureRecord,
    ) -> Result<(), DbError> {
        let sync_state = mutation_sync_state(source_id);
        self.mutate_capture_synced(
            source_id,
            &record.id,
            SyncedCaptureMutation::Save { record, sync_state },
        )
        .await?;
        Ok(())
    }

    /// Commit one Local AI enrichment result atomically: the capture's
    /// enriched fields AND every extracted task land in a single
    /// transaction. The transaction first re-reads the row's live state —
    /// a missing row, a tombstone (`deleted`), or a trashed capture
    /// (`deleted_at` set) rejects the whole write, so late AI output is
    /// discarded, deleted/trashed captures are never overwritten or
    /// resurrected, and nothing commits partially. `Ok(false)` means the
    /// guard rejected the write; `Ok(true)` means capture + tasks landed.
    pub async fn save_ai_result(
        &self,
        source_id: &str,
        record: &CaptureRecord,
        tasks: &[TaskRecord],
        replaced_task_ids: &[String],
    ) -> Result<bool, DbError> {
        let sync_state = mutation_sync_state(source_id);
        let dual = dual_sync_target(source_id, &record.id);
        // Pre-reads run outside the transaction (single-connection pool).
        let existing = self.db.get_capture(source_id, &record.id).await?;
        // D9: ingest existing local media BEFORE the tx (filesystem reads
        // must not run inside the single-connection transaction).
        let blob_pair = if dual {
            self.blob_asset_pair(
                record.audio_path.as_deref(),
                existing.as_ref().and_then(|row| row.audio_asset.as_deref()),
                record.image_asset.as_deref(),
            )
        } else {
            (None, None)
        };
        let hlc_enc = if dual {
            self.tick_sync_hlc()
        } else {
            String::new()
        };
        let device = self
            .sync
            .identity_snapshot()
            .device_id()
            .as_str()
            .to_owned();
        // Per-task pre-reads + HLC ticks, all before the tx opens (the
        // persisted clock is a pool write and must not run mid-tx).
        let mut task_plan = Vec::with_capacity(tasks.len());
        for task in tasks {
            let exists = self.db.get_task(source_id, &task.id).await?.is_some();
            let task_hlc = if dual_sync_target(source_id, &task.id) {
                self.tick_sync_hlc()
            } else {
                String::new()
            };
            task_plan.push((task, exists, task_hlc));
        }
        // Pre-read + HLC ticks for every replaced open task BEFORE `begin()`
        // (single-connection SQLite pool deadlock rule).
        let mut replaced_plan = Vec::with_capacity(replaced_task_ids.len());
        for task_id in replaced_task_ids {
            let existing_task = self.db.get_task(source_id, task_id).await?;
            let replace_hlc = if existing_task
                .as_ref()
                .is_some_and(|row| row.status != TASK_STATUS_COMPLETED)
                && dual_sync_target(source_id, task_id)
            {
                self.tick_sync_hlc()
            } else {
                String::new()
            };
            replaced_plan.push((task_id, existing_task, replace_hlc));
        }

        let mut tx = self.db.pool().begin().await?;
        // GUARD (single transaction): re-read the row's live state at commit
        // time — tombstones and trashed captures win over any late AI write.
        let guard = sqlx::query(
            "SELECT deleted, deleted_at FROM captures WHERE source_id = ? AND capture_id = ?",
        )
        .bind(source_id)
        .bind(&record.id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(guard) = guard else {
            tx.rollback().await?;
            return Ok(false);
        };
        let tombstoned: bool = guard.get("deleted");
        let trashed: Option<String> = guard.get("deleted_at");
        if tombstoned || trashed.is_some() {
            tx.rollback().await?;
            return Ok(false);
        }
        let Some(existing) = existing else {
            // Row vanished between the pre-read and the guard: no sync meta
            // to preserve, nothing to stamp.
            tx.rollback().await?;
            return Ok(false);
        };
        // Capture write — mirrors the synced `Save` mutation exactly.
        let capture = new_capture(source_id, record, sync_state);
        self.db.update_capture_full_tx(&mut tx, &capture).await?;
        self.db
            .set_capture_sync_meta_tx(
                &mut tx,
                source_id,
                &record.id,
                &SyncMeta {
                    sync_state,
                    remote_id: existing.remote_id.as_deref(),
                    remote_updated_at: existing.remote_updated_at.as_deref(),
                    raw_payload_json: existing.raw_payload_json.as_deref(),
                },
            )
            .await?;
        if let Some(created_at) = record.created_at.as_deref() {
            self.db
                .set_capture_created_at_tx(&mut tx, source_id, &record.id, Some(created_at))
                .await?;
        }
        let current: Vec<String> = sqlx::query_scalar::<_, String>(COLLECTION_IDS_FOR_CAPTURE_SQL)
            .bind(&record.id)
            .fetch_all(&mut *tx)
            .await?;
        for stale in current
            .iter()
            .filter(|c| !record.collection_ids.contains(c))
        {
            self.db
                .remove_collection_capture_tx(&mut tx, source_id, stale, &record.id)
                .await?;
        }
        for wanted in &record.collection_ids {
            self.db
                .add_collection_capture_tx(&mut tx, source_id, wanted, &record.id)
                .await?;
        }
        let current_relations = self
            .db
            .list_capture_relations_tx(&mut tx, &record.id)
            .await?;
        for stale in current_relations
            .iter()
            .filter(|r| !record.related_ids.contains(r))
        {
            self.db
                .remove_capture_relation_tx(&mut tx, &record.id, stale)
                .await?;
        }
        for related in &record.related_ids {
            self.db
                .add_capture_relation_tx(&mut tx, source_id, &record.id, related)
                .await?;
        }
        if dual {
            self.db
                .set_capture_sync_stamp_tx(&mut tx, source_id, &record.id, &hlc_enc, &device)
                .await?;
            self.db
                .set_capture_blob_assets_tx(
                    &mut tx,
                    source_id,
                    &record.id,
                    blob_pair.0.as_deref(),
                    blob_pair.1.as_deref(),
                )
                .await?;
            let payload =
                self.capture_payload_from_record(record, &hlc_enc, blob_pair.0, blob_pair.1)?;
            let event = self.seal_capture_event(&payload)?;
            self.log_sync_event_tx(&mut tx, &hlc_enc, &event).await?;
        }
        // Tasks commit in the SAME transaction — no partial commit is
        // possible between the capture write and its extracted tasks.
        for (task, exists, task_hlc) in &task_plan {
            let status = task_status_label(task.status);
            if *exists {
                self.db
                    .update_task_tx(
                        &mut tx,
                        source_id,
                        &task.id,
                        &task.title,
                        &task.due_label,
                        status,
                    )
                    .await?;
                if task.due_at.is_some() {
                    self.db
                        .set_task_due_at_tx(&mut tx, source_id, &task.id, task.due_at.as_deref())
                        .await?;
                }
            } else {
                self.db
                    .insert_task_tx(&mut tx, &new_task(source_id, task, sync_state))
                    .await?;
            }
            sqlx::query(TASK_SYNC_STATE_SQL)
                .bind(sync_state)
                .bind(source_id)
                .bind(&task.id)
                .execute(&mut *tx)
                .await?;
            if dual_sync_target(source_id, &task.id) {
                self.db
                    .set_task_sync_stamp_tx(&mut tx, source_id, &task.id, task_hlc, &device)
                    .await?;
                let payload = self.task_payload(
                    TaskPayload {
                        task_id: &task.id,
                        title: &task.title,
                        due_at: task.due_at.as_deref(),
                        due_label: &task.due_label,
                        status,
                        capture_id: task.capture_id.as_deref(),
                    },
                    task_hlc,
                )?;
                let event = self.seal_task_event(&payload)?;
                self.log_sync_event_tx(&mut tx, task_hlc, &event).await?;
            }
        }
        // Obsolete open tasks replaced during a completed -> completed
        // reprocess are tombstoned (synced UUID rows) or deleted (legacy rows)
        // in the same transaction; completed tasks are never touched.
        for (task_id, existing_task, replace_hlc) in &replaced_plan {
            let live_status: Option<String> =
                sqlx::query_scalar("SELECT status FROM tasks WHERE source_id = ? AND task_id = ?")
                    .bind(source_id)
                    .bind(task_id.as_str())
                    .fetch_optional(&mut *tx)
                    .await?;
            let Some(live_status) = live_status else {
                continue;
            };
            if live_status == TASK_STATUS_COMPLETED {
                continue;
            }
            if dual_sync_target(source_id, task_id.as_str()) {
                let Some(row) = existing_task.as_ref() else {
                    continue;
                };
                if replace_hlc.is_empty() {
                    continue;
                }
                let marked = self
                    .db
                    .mark_tombstone_tx(
                        &mut tx,
                        "task",
                        source_id,
                        task_id.as_str(),
                        replace_hlc,
                        &device,
                    )
                    .await?;
                if !marked {
                    continue;
                }
                let mut payload = self.task_payload(
                    TaskPayload {
                        task_id: row.task_id.as_str(),
                        title: row.title.as_str(),
                        due_at: row.due_at.as_deref(),
                        due_label: row.due_label.as_str(),
                        status: live_status.as_str(),
                        capture_id: row.capture_id.as_deref(),
                    },
                    replace_hlc,
                )?;
                payload.stamp.deleted = true;
                let event = self.seal_task_event(&payload)?;
                self.log_sync_event_tx(&mut tx, replace_hlc, &event).await?;
            } else {
                sqlx::query(
                    "DELETE FROM tasks WHERE source_id = ? AND task_id = ? AND status != 'completed'",
                )
                .bind(source_id)
                .bind(task_id.as_str())
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        tracing::debug!(capture_id = %record.id, "guarded AI result committed");
        Ok(true)
    }

    /// Delete a capture within `source_id`. D8: local UUID-ID rows become
    /// tombstone stubs with an `op = delete` event instead of hard deletion
    /// (legacy non-UUID rows keep the historical hard-delete path).
    pub async fn delete_capture(&self, source_id: &str, capture_id: &str) -> Result<bool, DbError> {
        if dual_sync_target(source_id, capture_id) {
            return self.tombstone_capture(source_id, capture_id).await;
        }
        self.db.delete_capture(source_id, capture_id).await
    }

    /// D8 shared purge path: stamp a tombstone on the capture and on its
    /// linked UUID-ID tasks, sealing one `op = delete` event per row inside
    /// the same SQLx transaction (row + stamps + event commit together).
    /// Payload columns stay on the stub — mobile tombstones keep the payload
    /// too — and the stub survives until `PeerSyncService::prune_acked_
    /// tombstones` has seen the delete event acked by every paired peer.
    /// `false` when the capture is missing or already tombstoned.
    async fn tombstone_capture(&self, source_id: &str, capture_id: &str) -> Result<bool, DbError> {
        self.mutate_capture_synced(source_id, capture_id, SyncedCaptureMutation::Tombstone)
            .await
    }

    /// Move one capture to Trash: stamps `deleted_at` with the current local
    /// time, which hides it and every task linked to it from active lists
    /// and search until [`Self::restore_capture`] or a permanent purge.
    pub async fn trash_capture(&self, source_id: &str, capture_id: &str) -> Result<bool, DbError> {
        let stamp = datetime::format_local_iso(datetime::now_local());
        self.trash_capture_at(source_id, capture_id, &stamp).await
    }

    /// Same as [`Self::trash_capture`], but stamps `deleted_at` with a caller
    /// supplied local timestamp instead of "now". Backup import uses this to
    /// preserve the trashed capture's *original* trash stamp: re-stamping
    /// "now" would restart the 30-day auto-purge clock (purge compares
    /// `deleted_at < cutoff`) and would seal a wrong `trashed_at` into the
    /// capture's sync event, diverging from mobile which carries the payload
    /// stamp straight through.
    pub async fn trash_capture_at(
        &self,
        source_id: &str,
        capture_id: &str,
        stamp: &str,
    ) -> Result<bool, DbError> {
        if dual_sync_target(source_id, capture_id) {
            return self
                .mutate_capture_synced(
                    source_id,
                    capture_id,
                    SyncedCaptureMutation::Trash { stamp },
                )
                .await;
        }
        self.db.trash_capture(source_id, capture_id, stamp).await
    }

    /// Take one trashed capture out of Trash, bringing it and its linked
    /// tasks back into the active lists and search.
    pub async fn restore_capture(
        &self,
        source_id: &str,
        capture_id: &str,
    ) -> Result<bool, DbError> {
        if dual_sync_target(source_id, capture_id) {
            return self
                .mutate_capture_synced(source_id, capture_id, SyncedCaptureMutation::Restore)
                .await;
        }
        self.db.restore_capture(source_id, capture_id).await
    }

    /// Permanently delete one capture (trashed or active): drops the
    /// capture's on-disk WAV media file, then removes legacy non-UUID rows
    /// outright while local UUID-ID rows become D8 tombstone stubs with an
    /// `op = delete` event (linked UUID-ID tasks tombstone with them).
    pub async fn permanently_delete_capture(
        &self,
        source_id: &str,
        capture_id: &str,
    ) -> Result<bool, DbError> {
        let existing = self.db.get_capture(source_id, capture_id).await?;
        let deleted = if dual_sync_target(source_id, capture_id) {
            self.tombstone_capture(source_id, capture_id).await?
        } else {
            self.db
                .permanently_delete_capture(source_id, capture_id)
                .await?
        };
        if deleted
            && let Some(record) = existing
            && let Some(path) = record.audio_path.as_deref()
        {
            let _ = std::fs::remove_file(path);
        }
        Ok(deleted)
    }

    /// Permanently delete every trashed capture in `source_id`
    /// (media included). Returns how many captures were purged.
    pub async fn empty_trash(&self, source_id: &str) -> Result<usize, DbError> {
        let ids: Vec<String> = self
            .db
            .list_trashed_captures(source_id)
            .await?
            .into_iter()
            .map(|capture| capture.capture_id)
            .collect();
        let mut purged = 0;
        for capture_id in ids {
            if self
                .permanently_delete_capture(source_id, &capture_id)
                .await?
            {
                purged += 1;
            }
        }
        Ok(purged)
    }

    /// Auto-purge trashed captures stamped before `cutoff`
    /// (`YYYY-MM-DDTHH:MM:SS`) — the 30-day expiry invoked from
    /// [`Self::load_workspace`]. Returns how many captures were purged.
    pub async fn purge_expired_trash(&self, cutoff: &str) -> Result<usize, DbError> {
        let ids = self
            .db
            .list_expired_trash_ids(LOCAL_SOURCE_ID, cutoff)
            .await?;
        let mut purged = 0;
        for capture_id in ids {
            if self
                .permanently_delete_capture(LOCAL_SOURCE_ID, &capture_id)
                .await?
            {
                purged += 1;
            }
        }
        Ok(purged)
    }

    /// Inline edit: update a capture's title and body; the FTS index is
    /// rebuilt by the capture update trigger, so search follows the edit.
    pub async fn update_capture_content(
        &self,
        source_id: &str,
        capture_id: &str,
        title: &str,
        body: &str,
    ) -> Result<bool, DbError> {
        if dual_sync_target(source_id, capture_id) {
            return self
                .mutate_capture_synced(
                    source_id,
                    capture_id,
                    SyncedCaptureMutation::UpdateContent { title, body },
                )
                .await;
        }
        self.db
            .update_capture_content(source_id, capture_id, title, body)
            .await
    }

    /// D7 (ADR-0005): AI enrichment writes ONLY the AI-owned field group —
    /// `summary`, `transcript`, `image_caption`, `ai_status`,
    /// `ai_discarded_image` — under a freshly ticked AI stamp
    /// (`ai_hlc`/`ai_origin_device`). The USER stamp columns and every USER
    /// field stay untouched, and the sealed event rides BOTH stamps
    /// (`capture_ai_upsert`: header `hlc` = the capture's existing user
    /// stamp, header `ai_hlc` = the fresh enrichment stamp), so peers merge
    /// each group independently and a concurrent user edit never loses the
    /// enrichment (or vice versa). Sample ids, missing rows, and tombstone
    /// stubs return `false` — enrichment never resurrects deletes.
    #[allow(clippy::too_many_arguments)]
    pub async fn enrich_capture_ai(
        &self,
        source_id: &str,
        capture_id: &str,
        summary: &str,
        transcript: Option<&str>,
        image_caption: Option<&str>,
        ai_status: &str,
        ai_discarded_image: bool,
    ) -> Result<bool, DbError> {
        if !dual_sync_target(source_id, capture_id) {
            return Ok(false);
        }
        let state = match self
            .db
            .get_entity_stamp("capture", source_id, capture_id)
            .await?
        {
            Some(state) if !state.deleted => state,
            _ => return Ok(false),
        };
        let row = match self.db.get_capture(source_id, capture_id).await? {
            Some(row) => row,
            None => return Ok(false),
        };
        let collection_ids = self.collection_ids_for_capture(capture_id).await?;
        // D9: enrichment payloads carry the same wire hashes as user saves.
        let blob_pair = self.blob_asset_pair(
            row.audio_path.as_deref(),
            row.audio_asset.as_deref(),
            row.image_asset.as_deref(),
        );
        // The AI stamp ticks the persisted clock; `vault_meta` `hlc.last` is
        // advanced with the event inside the same transaction below.
        let ai_hlc_enc = self.tick_sync_hlc();
        let ai_stamp = AiStamp {
            hlc: Hlc::decode(&ai_hlc_enc).unwrap_or(Hlc::ZERO),
            device: self.sync.identity_snapshot().device_id().clone(),
        };
        let user_stamp = SyncStamp {
            hlc: state
                .hlc
                .as_deref()
                .and_then(|raw| Hlc::decode(raw).ok())
                .unwrap_or(Hlc::ZERO),
            device: state
                .origin_device
                .as_deref()
                .and_then(|raw| DeviceId::parse(raw).ok())
                .unwrap_or_else(|| self.sync.identity_snapshot().device_id().clone()),
            deleted: false,
        };
        let mut tx = self.db.pool().begin().await?;
        let updated = self
            .db
            .update_capture_ai_fields_tx(
                &mut tx,
                source_id,
                capture_id,
                &AiEnrichment {
                    summary,
                    transcript,
                    image_caption,
                    ai_status,
                    ai_discarded_image,
                    ai_hlc: &ai_hlc_enc,
                    ai_origin_device: self.sync.identity_snapshot().device_id().as_str(),
                },
            )
            .await?;
        if !updated {
            tx.rollback().await?;
            return Ok(false);
        }
        self.db
            .set_capture_blob_assets_tx(
                &mut tx,
                source_id,
                capture_id,
                blob_pair.0.as_deref(),
                blob_pair.1.as_deref(),
            )
            .await?;
        let payload = Capture {
            id: EntityId::parse(capture_id).map_err(|err| {
                DbError::from(sqlx::Error::Protocol(format!("capture id invalid: {err}")))
            })?,
            source_id: LOCAL_SOURCE_ID.to_owned(),
            kind: CaptureKind::parse(&row.kind).unwrap_or(CaptureKind::Note),
            title: row.title.clone(),
            summary: summary.to_owned(),
            body: row.body.clone(),
            created_at: row.created_at.clone(),
            audio_path: row.audio_path.clone(),
            audio_duration: row.audio_duration.clone(),
            transcript: transcript.map(str::to_owned),
            image_caption: image_caption.map(str::to_owned),
            image_asset: blob_pair.1.clone(),
            ai_status: ai_status.to_owned(),
            ai_discarded_image,
            tags: row.tags.clone(),
            ai_stamp,
            links: row
                .links
                .iter()
                .map(|link| CaptureLink {
                    url: link.url.clone(),
                    title: link.title.clone(),
                    domain: link.domain.clone(),
                })
                .collect(),
            audio_asset: blob_pair.0.clone(),
            collection_ids: collection_ids
                .iter()
                .filter_map(|id| EntityId::parse(id).ok())
                .collect(),
            trashed_at: row.deleted_at.clone(),
            stamp: user_stamp,
        };
        let event = SyncEvent::capture_ai_upsert(self.sync.identity_snapshot().vault(), &payload)
            .map_err(|err| DbError::from(sqlx::Error::Protocol(err.to_string())))?;
        debug_assert!(
            event.ai_hlc.is_some(),
            "capture_ai_upsert must carry the AI header"
        );
        self.log_sync_event_tx(&mut tx, &ai_hlc_enc, &event).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Insert-or-update a task in `source_id`.
    pub async fn save_task(&self, source_id: &str, record: &TaskRecord) -> Result<(), DbError> {
        let sync_state = mutation_sync_state(source_id);
        if dual_sync_target(source_id, &record.id) {
            self.mutate_task_synced(
                source_id,
                &record.id,
                SyncedTaskMutation::Save { record, sync_state },
            )
            .await?;
            return Ok(());
        }
        if self.db.get_task(source_id, &record.id).await?.is_some() {
            self.db
                .update_task(
                    source_id,
                    &record.id,
                    &record.title,
                    &record.due_label,
                    task_status_label(record.status),
                )
                .await?;
            if record.due_at.is_some() {
                self.db
                    .set_task_due_at(source_id, &record.id, record.due_at.as_deref())
                    .await?;
            }
        } else {
            self.db
                .insert_task(&new_task(source_id, record, sync_state))
                .await?;
        }
        sqlx::query(TASK_SYNC_STATE_SQL)
            .bind(sync_state)
            .bind(source_id)
            .bind(&record.id)
            .execute(self.db.pool())
            .await?;
        Ok(())
    }

    /// Change only a task's status within `source_id`, honoring the rule.
    pub async fn set_task_status(
        &self,
        source_id: &str,
        task_id: &str,
        status: ServiceTaskStatus,
    ) -> Result<bool, DbError> {
        if dual_sync_target(source_id, task_id) {
            return self
                .mutate_task_synced(source_id, task_id, SyncedTaskMutation::SetStatus { status })
                .await;
        }
        let updated = self
            .db
            .set_task_status(source_id, task_id, task_status_label(status))
            .await?;
        if updated {
            sqlx::query(TASK_SYNC_STATE_SQL)
                .bind(mutation_sync_state(source_id))
                .bind(source_id)
                .bind(task_id)
                .execute(self.db.pool())
                .await?;
        }
        Ok(updated)
    }

    /// Delete a task within `source_id`. D8: local UUID-ID rows tombstone
    /// with an `op = delete` event; legacy non-UUID rows hard-delete as
    /// before.
    pub async fn delete_task(&self, source_id: &str, task_id: &str) -> Result<bool, DbError> {
        if dual_sync_target(source_id, task_id) {
            return self
                .mutate_task_synced(source_id, task_id, SyncedTaskMutation::Delete)
                .await;
        }
        self.db.delete_task(source_id, task_id).await
    }

    /// Insert-or-update a calendar event in `source_id`. Local UUID-ID
    /// rows dual-write a sealed `space_event` upsert in the same
    /// transaction (ADR-0075 import-merge rides this path so imported
    /// events enter the sync log too).
    pub async fn save_event(&self, source_id: &str, record: &EventRecord) -> Result<(), DbError> {
        let sync_state = mutation_sync_state(source_id);
        let dual = dual_sync_target(source_id, &record.id);
        let hlc_enc = if dual {
            self.tick_sync_hlc()
        } else {
            String::new()
        };
        let existing = self
            .db
            .list_events(source_id)
            .await?
            .into_iter()
            .any(|row| row.event_id == record.id);
        let mut tx = self.db.pool().begin().await?;
        if existing {
            sqlx::query(EVENT_UPDATE_SQL)
                .bind(&record.title)
                .bind(&record.time_label)
                .bind(&record.location)
                .bind(source_id)
                .bind(&record.id)
                .execute(&mut *tx)
                .await?;
        } else {
            self.db
                .insert_event_tx(
                    &mut tx,
                    &NewEvent {
                        event_id: record.id.clone(),
                        source_id: source_id.to_owned(),
                        title: record.title.clone(),
                        time_label: record.time_label.clone(),
                        location: record.location.clone(),
                        remote_id: None,
                        sync_state: sync_state.to_owned(),
                        remote_updated_at: None,
                        raw_payload_json: None,
                    },
                )
                .await?;
        }
        sqlx::query(EVENT_SYNC_STATE_SQL)
            .bind(sync_state)
            .bind(source_id)
            .bind(&record.id)
            .execute(&mut *tx)
            .await?;
        if dual {
            let device = self.sync.identity_snapshot().device_id().clone();
            self.db
                .set_event_sync_stamp_tx(&mut tx, source_id, &record.id, &hlc_enc, device.as_str())
                .await?;
            let payload = SpaceEvent {
                id: EntityId::parse(&record.id).map_err(|err| {
                    DbError::from(sqlx::Error::Protocol(format!("event id invalid: {err}")))
                })?,
                source_id: LOCAL_SOURCE_ID.to_owned(),
                title: record.title.clone(),
                time_label: record.time_label.clone(),
                location: record.location.clone(),
                stamp: SyncStamp {
                    hlc: Hlc::decode(&hlc_enc).unwrap_or(Hlc::ZERO),
                    device,
                    deleted: false,
                },
            };
            let event =
                SyncEvent::space_event_upsert(self.sync.identity_snapshot().vault(), &payload)
                    .map_err(|err| DbError::from(sqlx::Error::Protocol(err.to_string())))?;
            self.log_sync_event_tx(&mut tx, &hlc_enc, &event).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Delete an event within `source_id`. D8: local UUID-ID rows
    /// tombstone with an `op = delete` event; legacy non-UUID rows
    /// hard-delete as before.
    pub async fn delete_event(&self, source_id: &str, event_id: &str) -> Result<bool, DbError> {
        if dual_sync_target(source_id, event_id) {
            let row = self
                .db
                .list_events(source_id)
                .await?
                .into_iter()
                .find(|row| row.event_id == event_id);
            let Some(row) = row else { return Ok(false) };
            let hlc_enc = self.tick_sync_hlc();
            let mut tx = self.db.pool().begin().await?;
            let marked = self
                .db
                .mark_tombstone_tx(
                    &mut tx,
                    "event",
                    source_id,
                    event_id,
                    &hlc_enc,
                    self.sync.identity_snapshot().device_id().as_str(),
                )
                .await?;
            if !marked {
                tx.rollback().await?;
                return Ok(false);
            }
            let payload = SpaceEvent {
                id: EntityId::parse(&row.event_id).map_err(|err| {
                    DbError::from(sqlx::Error::Protocol(format!("event id invalid: {err}")))
                })?,
                source_id: LOCAL_SOURCE_ID.to_owned(),
                title: row.title.clone(),
                time_label: row.time_label.clone(),
                location: row.location.clone(),
                stamp: SyncStamp {
                    hlc: Hlc::decode(&hlc_enc).unwrap_or(Hlc::ZERO),
                    device: self.sync.identity_snapshot().device_id().clone(),
                    deleted: true,
                },
            };
            let event =
                SyncEvent::space_event_upsert(self.sync.identity_snapshot().vault(), &payload)
                    .map_err(|err| DbError::from(sqlx::Error::Protocol(err.to_string())))?;
            self.log_sync_event_tx(&mut tx, &hlc_enc, &event).await?;
            tx.commit().await?;
            return Ok(true);
        }
        self.db.delete_event(source_id, event_id).await
    }

    /// Delete a collection within `source_id` (memberships cascade).
    pub async fn delete_collection(
        &self,
        source_id: &str,
        collection_id: &str,
    ) -> Result<bool, DbError> {
        if dual_sync_target(source_id, collection_id) {
            let row = self
                .db
                .list_collections(source_id)
                .await?
                .into_iter()
                .find(|row| row.collection_id == collection_id);
            let Some(row) = row else { return Ok(false) };
            let hlc_enc = self.tick_sync_hlc();
            let mut tx = self.db.pool().begin().await?;
            let marked = self
                .db
                .mark_tombstone_tx(
                    &mut tx,
                    "collection",
                    source_id,
                    collection_id,
                    &hlc_enc,
                    self.sync.identity_snapshot().device_id().as_str(),
                )
                .await?;
            if !marked {
                tx.rollback().await?;
                return Ok(false);
            }
            let payload = Collection {
                id: EntityId::parse(&row.collection_id).map_err(|err| {
                    DbError::from(sqlx::Error::Protocol(format!(
                        "collection id invalid: {err}"
                    )))
                })?,
                source_id: LOCAL_SOURCE_ID.to_owned(),
                name: row.name.clone(),
                kind: CollectionKind::parse(&row.kind).unwrap_or(CollectionKind::Manual),
                rule: row.rule.clone(),
                stamp: SyncStamp {
                    hlc: Hlc::decode(&hlc_enc).unwrap_or(Hlc::ZERO),
                    device: self.sync.identity_snapshot().device_id().clone(),
                    deleted: true,
                },
            };
            let event = self.seal_collection_event(&payload)?;
            self.log_sync_event_tx(&mut tx, &hlc_enc, &event).await?;
            tx.commit().await?;
            return Ok(true);
        }
        self.db.delete_collection(source_id, collection_id).await
    }

    /// Insert-or-update a collection in `source_id`, reconciling
    /// memberships. All statements commit or roll back as one transaction.
    pub async fn save_collection(
        &self,
        source_id: &str,
        record: &CollectionRecord,
    ) -> Result<(), DbError> {
        let sync_state = mutation_sync_state(source_id);
        let dual = dual_sync_target(source_id, &record.id);
        let hlc_enc = if dual {
            self.tick_sync_hlc()
        } else {
            String::new()
        };
        // Snapshot the current membership outside the write transaction.
        let existing = self
            .db
            .list_collections(source_id)
            .await?
            .into_iter()
            .find(|c| c.collection_id == record.id);
        let current = existing
            .as_ref()
            .map(|c| c.capture_ids.clone())
            .unwrap_or_default();
        let mut tx = self.db.pool().begin().await?;
        if existing.is_some() {
            self.db
                .update_collection_tx(
                    &mut tx,
                    source_id,
                    &record.id,
                    &record.name,
                    collection_kind_label(record.smart),
                    record.rule.as_deref(),
                )
                .await?;
            for stale in current.iter().filter(|c| !record.capture_ids.contains(c)) {
                self.db
                    .remove_collection_capture_tx(&mut tx, source_id, &record.id, stale)
                    .await?;
            }
            for wanted in &record.capture_ids {
                self.db
                    .add_collection_capture_tx(&mut tx, source_id, &record.id, wanted)
                    .await?;
            }
        } else {
            self.db
                .insert_collection_tx(&mut tx, &new_collection(source_id, record))
                .await?;
        }
        sqlx::query(COLLECTION_SYNC_STATE_SQL)
            .bind(sync_state)
            .bind(source_id)
            .bind(&record.id)
            .execute(&mut *tx)
            .await?;
        if dual {
            self.db
                .set_collection_sync_stamp_tx(
                    &mut tx,
                    source_id,
                    &record.id,
                    &hlc_enc,
                    self.sync.identity_snapshot().device_id().as_str(),
                )
                .await?;
            let payload = self.collection_payload(record, &hlc_enc)?;
            let event = self.seal_collection_event(&payload)?;
            self.log_sync_event_tx(&mut tx, &hlc_enc, &event).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Add the membership when absent, remove it when present. The
    /// membership flip and the collection sync-state update share one
    /// transaction. For local UUID captures/collections
    /// this dual-writes a sealed capture upsert carrying the post-toggle
    /// `collection_ids` (same USER-group edit mobile's
    /// `set_capture_collections` performs via `engine.save_capture`):
    /// the HLC tick, capture-row stamp, and the log event commit in the
    /// same transaction as the membership rows.
    pub async fn toggle_collection_membership(
        &self,
        source_id: &str,
        collection_id: &str,
        capture_id: &str,
    ) -> Result<bool, DbError> {
        self.mutate_capture_synced(
            source_id,
            capture_id,
            SyncedCaptureMutation::ToggleMembership { collection_id },
        )
        .await
    }

    /// Source-scoped BM25 FTS5 search over captures and tasks.
    pub async fn search(
        &self,
        source_id: &str,
        query: &str,
        limit: i64,
    ) -> Result<SearchHitIds, DbError> {
        Ok(SearchHitIds {
            capture_ids: self.db.search_capture_ids(source_id, query, limit).await?,
            task_ids: self.db.search_task_ids(source_id, query, limit).await?,
        })
    }

    /// Persist the theme label.
    pub async fn save_theme(&self, theme: &str) -> Result<(), DbError> {
        self.db.set_setting(SETTING_THEME, theme).await
    }

    /// Persist the sidebar layout label, collapsing `overlay` to `hidden`
    /// so a floating sidebar never persists as an open overlay.
    pub async fn save_sidebar_mode(&self, mode: &str) -> Result<(), DbError> {
        let persisted = if mode == SIDEBAR_MODE_OVERLAY {
            SIDEBAR_MODE_HIDDEN
        } else {
            mode
        };
        self.db.set_setting(SETTING_SIDEBAR_MODE, persisted).await
    }

    /// Persist a boolean settings row as `"1"` / `"0"`.
    async fn save_bool_setting(&self, key: &str, on: bool) -> Result<(), DbError> {
        self.db.set_setting(key, if on { "1" } else { "0" }).await
    }

    /// Persist the reduced-motion flag.
    pub async fn save_reduced_motion(&self, on: bool) -> Result<(), DbError> {
        self.save_bool_setting(SETTING_REDUCED_MOTION, on).await
    }

    /// Persist the nested Extra Dark (OLED) preference.
    pub async fn save_extra_dark(&self, on: bool) -> Result<(), DbError> {
        self.save_bool_setting(SETTING_EXTRA_DARK, on).await
    }

    /// Persist the icon pack label (`"classic"` / `"dot_matrix"`).
    pub async fn save_icon_pack(&self, pack: &str) -> Result<(), DbError> {
        self.db.set_setting(SETTING_ICON_PACK, pack).await
    }

    /// Persist the default tape type override (`"auto"` / `"meeting"` /
    /// `"lecture"` / `"interview"` / `"general"`).
    pub async fn save_tape_kind_default(&self, preference: &str) -> Result<(), DbError> {
        self.db
            .set_setting(SETTING_TAPE_KIND_DEFAULT, preference)
            .await
    }

    /// Persist the `Identify speakers` toggle (`Settings > Tape`, ADR-0011).
    pub async fn save_tape_diarization_enabled(&self, enabled: bool) -> Result<(), DbError> {
        self.db
            .set_setting(
                SETTING_TAPE_DIARIZATION_ENABLED,
                if enabled { "1" } else { "0" },
            )
            .await
    }

    // ---- Tape speaker profiles & attributed segments (ADR-0011) ----

    /// Lists active (`deleted = 0`) saved voice profiles.
    pub async fn list_speaker_profiles(&self) -> Result<Vec<DbSpeakerProfile>, DbError> {
        self.db.list_speaker_profiles().await
    }

    /// Inserts or updates a saved voice profile (clears prior `is_self` when
    /// `is_self` is true).
    pub async fn upsert_speaker_profile(
        &self,
        id: &str,
        display_name: &str,
        is_self: bool,
        embedding_bytes: &[u8],
        sample_count: u32,
        now: &str,
    ) -> Result<(), DbError> {
        self.db
            .upsert_speaker_profile(
                id,
                display_name,
                is_self,
                embedding_bytes,
                sample_count,
                now,
            )
            .await
    }

    /// Trims and updates an active speaker profile's display name.
    pub async fn rename_speaker_profile(
        &self,
        id: &str,
        new_display_name: &str,
        now: &str,
    ) -> Result<bool, DbError> {
        self.db
            .rename_speaker_profile(id, new_display_name, now)
            .await
    }

    /// Soft-deletes a speaker profile and zeroes its voiceprint bytes (`X''`).
    pub async fn delete_speaker_profile(&self, id: &str, now: &str) -> Result<bool, DbError> {
        self.db.delete_speaker_profile(id, now).await
    }

    /// Replaces all attributed segments for one capture transactionally.
    pub async fn replace_tape_segments(
        &self,
        capture_id: &str,
        segments: &[AttributedSegment],
    ) -> Result<(), DbError> {
        let rows: Vec<DbTapeSegment> = segments
            .iter()
            .map(|s| DbTapeSegment {
                seq: s.seq,
                start_ms: s.start_ms,
                end_ms: s.end_ms,
                cluster_id: s.cluster_id,
                speaker_profile_id: s.speaker_profile_id.clone(),
                speaker_label: s.speaker_label.clone(),
                text: s.text.clone(),
            })
            .collect();
        self.db.replace_tape_segments(capture_id, &rows).await
    }

    /// Lists attributed segments for one capture ordered by `seq ASC`.
    pub async fn list_tape_segments(
        &self,
        capture_id: &str,
    ) -> Result<Vec<AttributedSegment>, DbError> {
        Ok(self
            .db
            .list_tape_segments(capture_id)
            .await?
            .into_iter()
            .map(|s| AttributedSegment {
                seq: s.seq,
                start_ms: s.start_ms,
                end_ms: s.end_ms,
                cluster_id: s.cluster_id,
                speaker_profile_id: s.speaker_profile_id,
                speaker_label: s.speaker_label,
                text: s.text,
            })
            .collect())
    }

    /// Builds the tape-grounded Ask Vault prompt for one capture
    /// (ADR-0012, mobile ADR-0113 mirror): fetches the source-scoped
    /// capture row plus its speaker-attributed `tape_segments` and
    /// delegates excerpt selection, budgeting, and the honesty rule to
    /// the pure `essencia_core::tape_ask` contract. `prior_turns` are
    /// `(question, answer)` pairs of the live session — only the last
    /// two survive into the prompt. An unknown capture id is an honest
    /// error; no new query or schema surface is added.
    pub async fn build_tape_ask_prompt(
        &self,
        capture_id: &str,
        question: &str,
        prior_turns: &[(String, String)],
        max_context_chars: usize,
    ) -> Result<TapeAskPrompt, DbError> {
        let db_capture = self
            .db
            .get_capture(LOCAL_SOURCE_ID, capture_id)
            .await?
            .ok_or_else(|| {
                DbError::from(sqlx::Error::Protocol(format!(
                    "tape ask: unknown capture {capture_id}"
                )))
            })?;
        let segments = self.list_tape_segments(capture_id).await?;
        let turns: Vec<TapeAskTurn> = prior_turns
            .iter()
            .map(|(question, answer)| TapeAskTurn {
                question: question.clone(),
                answer: answer.clone(),
            })
            .collect();
        let date = db_capture
            .created_at
            .as_deref()
            .map(|stamp| stamp.chars().take(10).collect::<String>());
        Ok(build_tape_ask_prompt(
            question,
            &db_capture.title,
            date.as_deref(),
            &db_capture.summary,
            &db_capture.body,
            db_capture.transcript.as_deref(),
            &segments,
            &turns,
            max_context_chars,
        ))
    }

    /// Renames a speaker cluster on one capture, replaces `tape_segments`,
    /// re-materializes `captures.transcript`, and rebuilds its `0009` FTS5
    /// row inside a single transaction.
    pub async fn rename_tape_speaker(
        &self,
        capture_id: &str,
        cluster_id: u32,
        new_label: &str,
        profile_id: Option<&str>,
    ) -> Result<String, DbError> {
        let trimmed = new_label.trim();
        if trimmed.is_empty() {
            return Err(DbError::from(sqlx::Error::Protocol(
                "speaker label is blank".to_owned(),
            )));
        }
        let mut tx = self.db.pool().begin().await?;
        let mut segments: Vec<AttributedSegment> = self
            .db
            .list_tape_segments_tx(&mut tx, capture_id)
            .await?
            .into_iter()
            .map(|s| AttributedSegment {
                seq: s.seq,
                start_ms: s.start_ms,
                end_ms: s.end_ms,
                cluster_id: s.cluster_id,
                speaker_profile_id: s.speaker_profile_id,
                speaker_label: s.speaker_label,
                text: s.text,
            })
            .collect();
        rename_speaker_in_segments(
            &mut segments,
            cluster_id,
            trimmed,
            profile_id.map(str::to_owned),
        );
        let rows: Vec<DbTapeSegment> = segments
            .iter()
            .map(|s| DbTapeSegment {
                seq: s.seq,
                start_ms: s.start_ms,
                end_ms: s.end_ms,
                cluster_id: s.cluster_id,
                speaker_profile_id: s.speaker_profile_id.clone(),
                speaker_label: s.speaker_label.clone(),
                text: s.text.clone(),
            })
            .collect();
        self.db
            .replace_tape_segments_tx(&mut tx, capture_id, &rows)
            .await?;
        let transcript = format_attributed_transcript(&segments);
        self.db
            .set_capture_transcript_tx(&mut tx, capture_id, &transcript)
            .await?;
        tx.commit().await?;
        Ok(transcript)
    }

    /// Merges one speaker cluster on one capture into another: source segments
    /// take the target's cluster id, label, and profile id (core
    /// `merge_speaker_clusters` semantics), then `tape_segments`,
    /// `captures.transcript`, and the `0009` FTS5 row commit atomically.
    pub async fn merge_tape_speakers(
        &self,
        capture_id: &str,
        source_cluster_id: u32,
        target_cluster_id: u32,
    ) -> Result<String, DbError> {
        if source_cluster_id == target_cluster_id {
            return Err(DbError::from(sqlx::Error::Protocol(
                "source and target cluster are the same".to_owned(),
            )));
        }
        let mut segments = self.list_tape_segments(capture_id).await?;
        if !segments
            .iter()
            .any(|seg| seg.cluster_id == source_cluster_id)
        {
            return Err(DbError::from(sqlx::Error::Protocol(
                "source cluster has no segments on this capture".to_owned(),
            )));
        }
        if !segments
            .iter()
            .any(|seg| seg.cluster_id == target_cluster_id)
        {
            return Err(DbError::from(sqlx::Error::Protocol(
                "target cluster has no segments on this capture".to_owned(),
            )));
        }
        merge_speaker_clusters(&mut segments, source_cluster_id, target_cluster_id);
        let transcript = format_attributed_transcript(&segments);
        let rows: Vec<DbTapeSegment> = segments
            .iter()
            .map(|s| DbTapeSegment {
                seq: s.seq,
                start_ms: s.start_ms,
                end_ms: s.end_ms,
                cluster_id: s.cluster_id,
                speaker_profile_id: s.speaker_profile_id.clone(),
                speaker_label: s.speaker_label.clone(),
                text: s.text.clone(),
            })
            .collect();
        self.db
            .replace_tape_segments_with_transcript(capture_id, &rows, &transcript)
            .await?;
        Ok(transcript)
    }

    /// Links one tape cluster to a saved voice profile: renames every segment
    /// of the cluster to `label` (or the profile's display name when blank/omitted)
    /// and records the profile id (the second step of "Remember this voice",
    /// ADR-0011 Slice 3/3.1).
    pub async fn link_tape_speaker_profile(
        &self,
        capture_id: &str,
        cluster_id: u32,
        profile_id: &str,
        label: Option<&str>,
    ) -> Result<String, DbError> {
        let profile = self
            .db
            .list_speaker_profiles()
            .await?
            .into_iter()
            .find(|p| p.id == profile_id)
            .ok_or_else(|| {
                DbError::from(sqlx::Error::Protocol(
                    "speaker profile not found".to_owned(),
                ))
            })?;
        let target_label = label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&profile.display_name);
        self.rename_tape_speaker(capture_id, cluster_id, target_label, Some(&profile.id))
            .await
    }

    /// Saves a consensus-enrolled self voice profile with its exact inlier
    /// `sample_count`, replacing any prior self centroid cleanly (ADR-0011
    /// Slice 3.1). Returns the profile id.
    pub async fn save_self_voice_profile(
        &self,
        existing_profile_id: Option<&str>,
        display_name: &str,
        embedding_bytes: &[u8],
        sample_count: u32,
        now: &str,
    ) -> Result<String, DbError> {
        let trimmed = display_name.trim();
        if trimmed.is_empty() {
            return Err(DbError::from(sqlx::Error::Protocol(
                "speaker display name is blank".to_owned(),
            )));
        }
        let sample = decode_embedding(embedding_bytes)
            .map_err(|e| DbError::from(sqlx::Error::Protocol(e.to_string())))?;
        let sample = l2_normalize(&sample)
            .ok_or_else(|| DbError::from(sqlx::Error::Protocol("embedding is zero".to_owned())))?;
        let blob = encode_embedding(&sample)
            .map_err(|e| DbError::from(sqlx::Error::Protocol(e.to_string())))?;
        let id = match existing_profile_id.map(str::trim) {
            Some(id) if !id.is_empty() => id.to_owned(),
            _ => EntityId::new().to_string(),
        };
        self.db
            .upsert_speaker_profile(&id, trimmed, true, &blob, sample_count.max(1), now)
            .await?;
        Ok(id)
    }

    /// Saves one voiceprint sample as a speaker profile (ADR-0011 Slice 3
    /// "Remember this voice" / "Your voice" enrollment): decodes and
    /// L2-normalizes the 256-dim sample, merges it into an existing active
    /// profile with the running-average centroid when `existing_profile_id`
    /// resolves, and upserts the profile. Returns the profile id.
    pub async fn remember_speaker_voice(
        &self,
        existing_profile_id: Option<&str>,
        display_name: &str,
        is_self: bool,
        embedding_bytes: &[u8],
        now: &str,
    ) -> Result<String, DbError> {
        let trimmed = display_name.trim();
        if trimmed.is_empty() {
            return Err(DbError::from(sqlx::Error::Protocol(
                "speaker display name is blank".to_owned(),
            )));
        }
        let sample = decode_embedding(embedding_bytes)
            .map_err(|e| DbError::from(sqlx::Error::Protocol(e.to_string())))?;
        let sample = l2_normalize(&sample)
            .ok_or_else(|| DbError::from(sqlx::Error::Protocol("embedding is zero".to_owned())))?;
        let id = match existing_profile_id.map(str::trim) {
            Some(id) if !id.is_empty() => id.to_owned(),
            _ => EntityId::new().to_string(),
        };
        let mut sample_count = 1_u32;
        let mut centroid = sample;
        if let Some(existing) = self
            .db
            .list_speaker_profiles()
            .await?
            .into_iter()
            .find(|p| p.id == id)
            && let Ok(existing_vec) = decode_embedding(&existing.embedding_blob)
            && let Some(merged) =
                merge_embedding_running_avg(&existing_vec, existing.sample_count, &centroid)
        {
            centroid = merged;
            sample_count = existing.sample_count.saturating_add(1);
        }
        let blob = encode_embedding(&centroid)
            .map_err(|e| DbError::from(sqlx::Error::Protocol(e.to_string())))?;
        self.db
            .upsert_speaker_profile(&id, trimmed, is_self, &blob, sample_count, now)
            .await?;
        Ok(id)
    }

    /// Persist the clipboard auto-detect suggestion toggle.
    pub async fn save_clipboard_suggest(&self, on: bool) -> Result<(), DbError> {
        self.save_bool_setting(SETTING_CLIPBOARD_SUGGEST, on).await
    }

    /// Persist the opt-in task due reminders toggle (mobile ADR-0099
    /// parity; default OFF lives in the unset-row read of `load_preferences`).
    pub async fn save_task_reminders(&self, on: bool) -> Result<(), DbError> {
        self.save_bool_setting(SETTING_TASK_REMINDERS, on).await
    }

    /// Persist the encoded customisable hotkey table (opaque settings string
    /// produced by the app layer's `HotkeyBindings::encode`).
    pub async fn save_hotkeys(&self, bindings: &str) -> Result<(), DbError> {
        self.db.set_setting(SETTING_HOTKEYS, bindings).await
    }

    /// Persist the encoded OS global shortcut table (opaque settings string
    /// produced by the app layer's `GlobalHotkeyBindings::encode`, ADR-0007).
    pub async fn save_global_hotkeys(&self, bindings: &str) -> Result<(), DbError> {
        self.db.set_setting(SETTING_GLOBAL_HOTKEYS, bindings).await
    }

    /// Write several settings rows inside one SQLite transaction so a
    /// multi-key preference save commits or rolls back as a unit.
    async fn save_settings_batch(&self, entries: &[(&str, &str)]) -> Result<(), DbError> {
        let mut tx = self.db.pool().begin().await?;
        for (key, value) in entries {
            self.db.set_setting_tx(&mut tx, key, value).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Persist all five Local AI settings rows atomically; an unset
    /// `whisper-cli` path is stored as the empty string and reads back as
    /// `None`.
    pub async fn save_ai_config(&self, config: &AiConfig) -> Result<(), DbError> {
        self.save_settings_batch(&[
            (SETTING_AI_LLM_BASE_URL, config.llm_base_url.as_str()),
            (SETTING_AI_LLM_MODEL, config.llm_model.as_str()),
            (
                SETTING_AI_WHISPER_BASE_URL,
                config.whisper_base_url.as_str(),
            ),
            (SETTING_AI_WHISPER_MODEL, config.whisper_model.as_str()),
            (
                SETTING_AI_WHISPER_CLI_PATH,
                config.whisper_cli_path.as_deref().unwrap_or(""),
            ),
        ])
        .await
    }

    /// Persist the ten managed-AI settings rows atomically (Milestone C2 +
    /// Custom LLM). Unset custom paths are stored as the empty string and
    /// read back as `None`; the keep-warm flag persists as `"1"` / `"0"`.
    pub async fn save_managed_ai_config(&self, config: &ManagedAiConfig) -> Result<(), DbError> {
        self.save_settings_batch(&[
            (SETTING_AI_RUNTIME_MODE, config.mode.id()),
            (SETTING_AI_PRESET, config.preset.id()),
            (SETTING_AI_COMPUTE_TARGET, config.compute_target.id()),
            (
                SETTING_AI_KEEP_WARM,
                if config.keep_warm { "1" } else { "0" },
            ),
            (
                SETTING_AI_REASONING,
                if config.reasoning { "1" } else { "0" },
            ),
            (
                SETTING_AI_LLAMA_BIN,
                config.custom_llama_bin.as_deref().unwrap_or(""),
            ),
            (
                SETTING_AI_WHISPER_BIN,
                config.custom_whisper_bin.as_deref().unwrap_or(""),
            ),
            (
                SETTING_AI_CUSTOM_LLM_MODEL,
                config.custom_llm_model.as_deref().unwrap_or(""),
            ),
            (
                SETTING_AI_CUSTOM_MMPROJ_MODEL,
                config.custom_mmproj_model.as_deref().unwrap_or(""),
            ),
            (
                SETTING_AI_CUSTOM_WHISPER_MODEL,
                config.custom_whisper_model.as_deref().unwrap_or(""),
            ),
            (
                SETTING_AI_CUSTOM_DIARIZATION_MODE,
                config.custom_diarization_mode.id(),
            ),
            (
                SETTING_AI_CUSTOM_DIARIZATION_SEG_MODEL,
                config.custom_diarization_seg_model.as_deref().unwrap_or(""),
            ),
            (
                SETTING_AI_CUSTOM_DIARIZATION_EMB_MODEL,
                config.custom_diarization_emb_model.as_deref().unwrap_or(""),
            ),
        ])
        .await
    }

    /// Read persisted preferences from one `settings` snapshot, falling back
    /// to Phase 4 defaults for unset rows.
    pub async fn load_preferences(&self) -> Result<WorkspacePreferences, DbError> {
        let defaults = WorkspacePreferences::default();
        let settings: HashMap<String, String> =
            sqlx::query_as::<_, (String, String)>(SETTINGS_SELECT_SQL)
                .fetch_all(self.db.pool())
                .await?
                .into_iter()
                .collect();
        let value = |key: &str| settings.get(key).map(String::as_str);
        Ok(WorkspacePreferences {
            theme: value(SETTING_THEME)
                .map(str::to_owned)
                .unwrap_or(defaults.theme),
            extra_dark: value(SETTING_EXTRA_DARK) == Some("1"),
            icon_pack: value(SETTING_ICON_PACK)
                .map(str::to_owned)
                .unwrap_or(defaults.icon_pack),
            tape_kind_default: value(SETTING_TAPE_KIND_DEFAULT)
                .map(str::to_owned)
                .unwrap_or(defaults.tape_kind_default),
            tape_diarization_enabled: value(SETTING_TAPE_DIARIZATION_ENABLED) == Some("1"),
            sidebar_mode: value(SETTING_SIDEBAR_MODE)
                .map(str::to_owned)
                .unwrap_or(defaults.sidebar_mode),
            reduced_motion: value(SETTING_REDUCED_MOTION) == Some("1"),
            clipboard_suggest_enabled: value(SETTING_CLIPBOARD_SUGGEST)
                .is_none_or(|setting| setting != "0"),
            task_reminders_enabled: value(SETTING_TASK_REMINDERS) == Some("1"),
            hotkeys: value(SETTING_HOTKEYS)
                .map(str::to_owned)
                .unwrap_or(defaults.hotkeys),
            global_hotkeys: value(SETTING_GLOBAL_HOTKEYS)
                .map(str::to_owned)
                .unwrap_or(defaults.global_hotkeys),
            ai_llm_base_url: value(SETTING_AI_LLM_BASE_URL)
                .map(str::to_owned)
                .unwrap_or(defaults.ai_llm_base_url),
            ai_llm_model: value(SETTING_AI_LLM_MODEL)
                .map(str::to_owned)
                .unwrap_or(defaults.ai_llm_model),
            ai_whisper_base_url: value(SETTING_AI_WHISPER_BASE_URL)
                .map(str::to_owned)
                .unwrap_or(defaults.ai_whisper_base_url),
            ai_whisper_model: value(SETTING_AI_WHISPER_MODEL)
                .map(str::to_owned)
                .unwrap_or(defaults.ai_whisper_model),
            ai_whisper_cli_path: value(SETTING_AI_WHISPER_CLI_PATH)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            ai_runtime_mode: value(SETTING_AI_RUNTIME_MODE)
                .map(str::to_owned)
                .unwrap_or(defaults.ai_runtime_mode),
            ai_preset: value(SETTING_AI_PRESET)
                .map(str::to_owned)
                .unwrap_or(defaults.ai_preset),
            ai_compute_target: value(SETTING_AI_COMPUTE_TARGET)
                .map(str::to_owned)
                .unwrap_or(defaults.ai_compute_target),
            ai_keep_warm: value(SETTING_AI_KEEP_WARM) == Some("1"),
            ai_reasoning: value(SETTING_AI_REASONING) == Some("1"),
            ai_llama_bin: value(SETTING_AI_LLAMA_BIN)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            ai_whisper_bin: value(SETTING_AI_WHISPER_BIN)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            ai_custom_llm_model: value(SETTING_AI_CUSTOM_LLM_MODEL)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            ai_custom_mmproj_model: value(SETTING_AI_CUSTOM_MMPROJ_MODEL)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            ai_custom_whisper_model: value(SETTING_AI_CUSTOM_WHISPER_MODEL)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            ai_custom_diarization_mode: value(SETTING_AI_CUSTOM_DIARIZATION_MODE)
                .map(str::to_owned)
                .unwrap_or_else(diarization_mode_default),
            ai_custom_diarization_seg_model: value(SETTING_AI_CUSTOM_DIARIZATION_SEG_MODEL)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            ai_custom_diarization_emb_model: value(SETTING_AI_CUSTOM_DIARIZATION_EMB_MODEL)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
        })
    }

    /// Delete all local workspace rows but keep the seeded flag, so a
    /// reopened store never re-seeds the synthetic workspace.
    pub async fn clear_workspace(&self) -> Result<(), DbError> {
        self.db.clear_source_data(LOCAL_SOURCE_ID).await?;
        self.db.set_setting(SETTING_WORKSPACE_SEEDED, "1").await
    }

    /// ADR-0090 erase-and-pair wipe: clear the local workspace (entity
    /// rows, sealed log, and per-peer cursors via
    /// [`Database::clear_source_data`]) AND every paired-device row, so
    /// the workspace reopens fresh under the peer vault with only the
    /// new pairing — the desktop mirror of mobile's delete-DB erase.
    /// The seeded flag stays set, so samples never resurrect.
    pub(crate) async fn clear_workspace_and_pairings(&self) -> Result<(), DbError> {
        self.db.clear_source_data(LOCAL_SOURCE_ID).await?;
        self.db.clear_all_paired_devices().await?;
        self.db.set_setting(SETTING_WORKSPACE_SEEDED, "1").await
    }

    /// Export the current local workspace as a JSON snapshot.
    pub async fn snapshot(&self) -> Result<WorkspaceSnapshot, DbError> {
        Ok(WorkspaceSnapshot::new(self.load_workspace().await?))
    }
}

/// The sync state a mutation on `source_id` must carry: local writes stay
/// quiet, every other source queues a push.
fn mutation_sync_state(source_id: &str) -> &'static str {
    if source_id == LOCAL_SOURCE_ID {
        SYNC_STATE_LOCAL_ONLY
    } else {
        SYNC_STATE_PENDING_PUSH
    }
}

const KIND_NOTE: &str = "note";
const KIND_VOICE: &str = "voice";
const KIND_SCREENSHOT: &str = "screenshot";
const KIND_WEB: &str = "web";

const TASK_STATUS_UPCOMING: &str = "upcoming";
const TASK_STATUS_OVERDUE: &str = "overdue";
const TASK_STATUS_COMPLETED: &str = "completed";

fn kind_label(kind: ServiceCaptureKind) -> &'static str {
    match kind {
        ServiceCaptureKind::Note => KIND_NOTE,
        ServiceCaptureKind::Voice => KIND_VOICE,
        ServiceCaptureKind::Screenshot => KIND_SCREENSHOT,
        ServiceCaptureKind::Web => KIND_WEB,
    }
}

fn capture_kind_from_label(label: &str) -> ServiceCaptureKind {
    match label {
        KIND_NOTE => ServiceCaptureKind::Note,
        KIND_VOICE => ServiceCaptureKind::Voice,
        KIND_SCREENSHOT => ServiceCaptureKind::Screenshot,
        _ => ServiceCaptureKind::Web,
    }
}

fn task_status_label(status: ServiceTaskStatus) -> &'static str {
    match status {
        ServiceTaskStatus::Upcoming => TASK_STATUS_UPCOMING,
        ServiceTaskStatus::Overdue => TASK_STATUS_OVERDUE,
        ServiceTaskStatus::Completed => TASK_STATUS_COMPLETED,
    }
}

fn task_status_from_label(label: &str) -> ServiceTaskStatus {
    match label {
        TASK_STATUS_UPCOMING => ServiceTaskStatus::Upcoming,
        TASK_STATUS_OVERDUE => ServiceTaskStatus::Overdue,
        _ => ServiceTaskStatus::Completed,
    }
}

fn db_task_to_record(
    t: crate::database::queries::DbTask,
    now: chrono::NaiveDateTime,
) -> TaskRecord {
    let stored_status = task_status_from_label(&t.status);
    // Overdue is evaluated dynamically against the current local
    // clock; completed tasks keep their stored status and due label.
    let structured_due = t.due_at.as_deref().and_then(datetime::parse_local_iso);
    let status = if stored_status == ServiceTaskStatus::Completed {
        ServiceTaskStatus::Completed
    } else if let Some(due) = structured_due {
        if due < now {
            ServiceTaskStatus::Overdue
        } else {
            ServiceTaskStatus::Upcoming
        }
    } else {
        stored_status
    };
    let due_label = structured_due
        .map(|due| datetime::format_relative_label(due, now))
        .unwrap_or(t.due_label);
    TaskRecord {
        id: t.task_id,
        title: t.title,
        due_label,
        status,
        capture_id: t.capture_id,
        priority: None,
        updated_at: t.remote_updated_at,
        due_at: t.due_at,
    }
}

fn collection_kind_label(smart: bool) -> &'static str {
    if smart {
        COLLECTION_KIND_SMART
    } else {
        COLLECTION_KIND_MANUAL
    }
}

fn new_capture(source_id: &str, record: &CaptureRecord, sync_state: &str) -> NewCapture {
    NewCapture {
        capture_id: record.id.clone(),
        source_id: source_id.to_owned(),
        kind: kind_label(record.kind).to_owned(),
        title: record.title.clone(),
        summary: record.summary.clone(),
        body: record.body.clone(),
        audio_duration: record.audio_duration.clone(),
        image_caption: record.image_caption.clone(),
        image_asset: record.image_asset.clone(),
        audio_path: record.audio_path.clone(),
        transcript: record.transcript.clone(),
        ai_status: record.ai_status.clone(),
        ai_discarded_image: record.ai_discarded_image,
        tags: record.tags.clone(),
        created_label: record.created_label.clone(),
        created_at: record.created_at.clone(),
        remote_id: None,
        sync_state: sync_state.to_owned(),
        remote_updated_at: None,
        raw_payload_json: None,
        links: record
            .links
            .iter()
            .map(|l| NewLink {
                url: l.url.clone(),
                title: l.title.clone(),
                domain: l.domain.clone(),
            })
            .collect(),
        // Relations are written in a second pass so FK-safe 2-pass seeding
        // never references a not-yet-inserted capture.
        related_ids: Vec::new(),
    }
}

fn new_task(source_id: &str, record: &TaskRecord, sync_state: &str) -> NewTask {
    NewTask {
        task_id: record.id.clone(),
        source_id: source_id.to_owned(),
        title: record.title.clone(),
        due_label: record.due_label.clone(),
        status: task_status_label(record.status).to_owned(),
        capture_id: record.capture_id.clone(),
        due_at: record.due_at.clone(),
        remote_id: None,
        sync_state: sync_state.to_owned(),
        remote_updated_at: None,
        raw_payload_json: None,
    }
}

fn new_collection(source_id: &str, record: &CollectionRecord) -> NewCollection {
    NewCollection {
        collection_id: record.id.clone(),
        source_id: source_id.to_owned(),
        name: record.name.clone(),
        kind: collection_kind_label(record.smart).to_owned(),
        rule: record.rule.clone(),
        remote_id: None,
        sync_state: SYNC_STATE_LOCAL_ONLY.to_owned(),
        remote_updated_at: None,
        raw_payload_json: None,
        capture_ids: record.capture_ids.clone(),
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
