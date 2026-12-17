//! Layer 5 — async persistence facade for the Essential Space workspace.
//!
//! [`SpaceStore`] wraps [`crate::database::Database`] and bridges the
//! service-level record types to source-scoped SQLite queries. Opening a
//! store seeds the synthetic workspace from [`crate::integrations::mock`]
//! exactly once on brand-new databases (2-pass: captures first, relations
//! second so `foreign_keys = ON` is never violated), guarded by the
//! `workspace_seeded` setting.
//!
//! The quiet local-only outbox rule lives here: mutations on
//! [`LOCAL_SOURCE_ID`] keep rows at `sync_state = 'local_only'` and never
//! queue `pending_changes`; mutations on any other (MCP) source row are
//! marked `sync_state = 'pending_push'` and appended to that source's
//! outbox. Every query is strictly scoped by `source_id`.
//!
//! Imports only `crate::database`, `crate::integrations`, `crate::platform`,
//! `serde`, and `sqlx` — never `iced`, `ui`, or `app`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use serde::{Deserialize, Serialize};

use crate::database::queries::{
    AiEnrichment, DbCapture, META_DEVICE_ID, META_LAST_HLC, NewCapture, NewCollection, NewEvent,
    NewLink, NewSyncEvent, NewTask, SyncMeta,
};
use crate::database::{Database, DbError, SYNC_STATE_LOCAL_ONLY, SYNC_STATE_PENDING_PUSH};
pub use crate::database::{DbError as StoreError, LOCAL_SOURCE_ID};
use crate::integrations::mock;
use crate::integrations::peer_sync::{
    MemorySyncSecretStore, OsSyncKeyringStore, PeerSyncError, SyncIdentity, SyncSecretStore,
};
use crate::platform::default_db_path;

use super::ai::AiConfig;
use super::ai_supervisor::ManagedAiConfig;
use super::blobs::{BlobStore, is_blob_hash};
use super::core::{
    domain::{
        AiStamp, Capture, CaptureKind, CaptureLink, Collection, CollectionKind, SpaceEvent,
        SyncPrefs, SyncStamp, Task, TaskStatus,
    },
    hlc::{Hlc, HlcClock},
    ids::{DeviceId, EntityId},
    sync::{EntityKind, SyncEvent},
};
use super::datetime;
use super::{
    CaptureRecord, ClipboardRecord, CollectionRecord, EventRecord, ExtractedLinkRecord,
    ServiceCaptureKind, ServiceTaskStatus, SpaceService, TaskRecord,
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
/// Settings key for the low-effort reasoning flag (`"1"` / `"0"`, default `"1"`).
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

/// Default theme label when no setting exists.
pub const DEFAULT_THEME: &str = "light";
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
    /// Enable low-effort reasoning for non-Lite managed presets (default `true`).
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
}

/// Clipboard auto-detect defaults to on for preference payloads written
/// before the field existed.
fn clipboard_suggest_enabled_default() -> bool {
    true
}

impl Default for WorkspacePreferences {
    fn default() -> Self {
        let ai = AiConfig::default();
        let managed = ManagedAiConfig::default();
        Self {
            theme: DEFAULT_THEME.to_owned(),
            extra_dark: false,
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
/// workspace with a UUID entity id — sample/mock rows (`cap-note-1`…) and
/// MCP-sourced rows stay out of the event log.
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
        store.ensure_seeded().await?;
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
                    .bind(outbox_sync_state(source_id))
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
                    .bind(outbox_sync_state(source_id))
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

    /// Seed the synthetic workspace once; never again once the
    /// `workspace_seeded` setting is `"1"`. Seed rows and the seeded flag
    /// commit in ONE SQLite transaction: a crash mid-seed rolls everything
    /// back, so a future boot can never observe partial seed rows.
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

    /// 2-pass seeding: capture rows first (no relations), then relations and
    /// collection memberships once every referenced row exists — safe under
    /// `foreign_keys = ON`. Runs inside the caller's transaction so the seed
    /// is atomic end to end.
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
            .map(|t| {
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
            })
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

        Ok(WorkspaceData {
            captures,
            events,
            tasks,
            collections,
            clipboard: None,
            trashed_captures,
            preferences: self.load_preferences().await?,
        })
    }

    /// Insert-or-update a capture in `source_id`, reconciling collection
    /// memberships, relations, media fields, and links, honoring the quiet
    /// outbox rule. All statements commit or roll back as one transaction.
    pub async fn save_capture(
        &self,
        source_id: &str,
        record: &CaptureRecord,
    ) -> Result<(), DbError> {
        let sync_state = outbox_sync_state(source_id);
        self.mutate_capture_synced(
            source_id,
            &record.id,
            SyncedCaptureMutation::Save { record, sync_state },
        )
        .await?;
        self.record_outbox(source_id, "capture-save", &format!("capture {}", record.id))
            .await
    }

    /// Delete a capture within `source_id`; queues an outbox entry only for
    /// non-local sources. D8: local UUID-ID rows become tombstone stubs with
    /// an `op = delete` event instead of hard deletion (sample-id rows keep
    /// the historical hard-delete path).
    pub async fn delete_capture(&self, source_id: &str, capture_id: &str) -> Result<bool, DbError> {
        if dual_sync_target(source_id, capture_id) {
            let tombstoned = self.tombstone_capture(source_id, capture_id).await?;
            if tombstoned {
                self.record_outbox(
                    source_id,
                    "capture-delete",
                    &format!("capture {capture_id}"),
                )
                .await?;
            }
            return Ok(tombstoned);
        }
        let deleted = self.db.delete_capture(source_id, capture_id).await?;
        if deleted {
            self.record_outbox(
                source_id,
                "capture-delete",
                &format!("capture {capture_id}"),
            )
            .await?;
        }
        Ok(deleted)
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
        if dual_sync_target(source_id, capture_id) {
            let trashed = self
                .mutate_capture_synced(
                    source_id,
                    capture_id,
                    SyncedCaptureMutation::Trash { stamp: &stamp },
                )
                .await?;
            if trashed {
                self.record_outbox(source_id, "capture-trash", &format!("capture {capture_id}"))
                    .await?;
            }
            return Ok(trashed);
        }
        let trashed = self.db.trash_capture(source_id, capture_id, &stamp).await?;
        if trashed {
            self.record_outbox(source_id, "capture-trash", &format!("capture {capture_id}"))
                .await?;
        }
        Ok(trashed)
    }

    /// Take one trashed capture out of Trash, bringing it and its linked
    /// tasks back into the active lists and search.
    pub async fn restore_capture(
        &self,
        source_id: &str,
        capture_id: &str,
    ) -> Result<bool, DbError> {
        if dual_sync_target(source_id, capture_id) {
            let restored = self
                .mutate_capture_synced(source_id, capture_id, SyncedCaptureMutation::Restore)
                .await?;
            if restored {
                self.record_outbox(
                    source_id,
                    "capture-restore",
                    &format!("capture {capture_id}"),
                )
                .await?;
            }
            return Ok(restored);
        }
        let restored = self.db.restore_capture(source_id, capture_id).await?;
        if restored {
            self.record_outbox(
                source_id,
                "capture-restore",
                &format!("capture {capture_id}"),
            )
            .await?;
        }
        Ok(restored)
    }

    /// Permanently delete one capture (trashed or active): drops the
    /// capture's on-disk WAV media file, then removes sample-id rows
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
        if deleted {
            if let Some(record) = existing
                && let Some(path) = record.audio_path.as_deref()
            {
                let _ = std::fs::remove_file(path);
            }
            self.record_outbox(source_id, "capture-purge", &format!("capture {capture_id}"))
                .await?;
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
            let updated = self
                .mutate_capture_synced(
                    source_id,
                    capture_id,
                    SyncedCaptureMutation::UpdateContent { title, body },
                )
                .await?;
            if updated {
                self.record_outbox(source_id, "capture-edit", &format!("capture {capture_id}"))
                    .await?;
            }
            return Ok(updated);
        }
        let updated = self
            .db
            .update_capture_content(source_id, capture_id, title, body)
            .await?;
        if updated {
            self.record_outbox(source_id, "capture-edit", &format!("capture {capture_id}"))
                .await?;
        }
        Ok(updated)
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

    /// Insert-or-update a task in `source_id`, honoring the quiet outbox rule.
    pub async fn save_task(&self, source_id: &str, record: &TaskRecord) -> Result<(), DbError> {
        let sync_state = outbox_sync_state(source_id);
        if dual_sync_target(source_id, &record.id) {
            self.mutate_task_synced(
                source_id,
                &record.id,
                SyncedTaskMutation::Save { record, sync_state },
            )
            .await?;
            return self
                .record_outbox(source_id, "task-save", &format!("task {}", record.id))
                .await;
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
        self.record_outbox(source_id, "task-save", &format!("task {}", record.id))
            .await
    }

    /// Change only a task's status within `source_id`, honoring the rule.
    pub async fn set_task_status(
        &self,
        source_id: &str,
        task_id: &str,
        status: ServiceTaskStatus,
    ) -> Result<bool, DbError> {
        if dual_sync_target(source_id, task_id) {
            let updated = self
                .mutate_task_synced(source_id, task_id, SyncedTaskMutation::SetStatus { status })
                .await?;
            if updated {
                self.record_outbox(source_id, "task-status", &format!("task {task_id}"))
                    .await?;
            }
            return Ok(updated);
        }
        let updated = self
            .db
            .set_task_status(source_id, task_id, task_status_label(status))
            .await?;
        if updated {
            sqlx::query(TASK_SYNC_STATE_SQL)
                .bind(outbox_sync_state(source_id))
                .bind(source_id)
                .bind(task_id)
                .execute(self.db.pool())
                .await?;
            self.record_outbox(source_id, "task-status", &format!("task {task_id}"))
                .await?;
        }
        Ok(updated)
    }

    /// Delete a task within `source_id`; queues an outbox entry only for
    /// non-local sources (the quiet local-only rule). D8: local UUID-ID rows
    /// tombstone with an `op = delete` event; sample ids hard-delete as
    /// before.
    pub async fn delete_task(&self, source_id: &str, task_id: &str) -> Result<bool, DbError> {
        if dual_sync_target(source_id, task_id) {
            let deleted = self
                .mutate_task_synced(source_id, task_id, SyncedTaskMutation::Delete)
                .await?;
            if deleted {
                self.record_outbox(source_id, "task-delete", &format!("task {task_id}"))
                    .await?;
            }
            return Ok(deleted);
        }
        let deleted = self.db.delete_task(source_id, task_id).await?;
        if deleted {
            self.record_outbox(source_id, "task-delete", &format!("task {task_id}"))
                .await?;
        }
        Ok(deleted)
    }

    /// Insert-or-update a calendar event in `source_id`, honoring the
    /// quiet outbox rule. Local UUID-ID rows dual-write a sealed
    /// `space_event` upsert in the same transaction (ADR-0075 import-merge
    /// rides this path so imported events enter the sync log too).
    pub async fn save_event(&self, source_id: &str, record: &EventRecord) -> Result<(), DbError> {
        let sync_state = outbox_sync_state(source_id);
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
        self.record_outbox(source_id, "event-save", &format!("event {}", record.id))
            .await
    }

    /// Delete an event within `source_id`; queues an outbox entry only for
    /// non-local sources (the quiet local-only rule). D8: local UUID-ID rows
    /// tombstone with an `op = delete` event; sample ids hard-delete as
    /// before.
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
            self.record_outbox(source_id, "event-delete", &format!("event {event_id}"))
                .await?;
            return Ok(true);
        }
        let deleted = self.db.delete_event(source_id, event_id).await?;
        if deleted {
            self.record_outbox(source_id, "event-delete", &format!("event {event_id}"))
                .await?;
        }
        Ok(deleted)
    }

    /// Delete a collection within `source_id` (memberships cascade); queues
    /// an outbox entry only for non-local sources.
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
            self.record_outbox(
                source_id,
                "collection-delete",
                &format!("collection {collection_id}"),
            )
            .await?;
            return Ok(true);
        }
        let deleted = self.db.delete_collection(source_id, collection_id).await?;
        if deleted {
            self.record_outbox(
                source_id,
                "collection-delete",
                &format!("collection {collection_id}"),
            )
            .await?;
        }
        Ok(deleted)
    }

    /// Insert-or-update a collection in `source_id`, reconciling memberships,
    /// honoring the quiet outbox rule. All statements commit or roll back as
    /// one transaction.
    pub async fn save_collection(
        &self,
        source_id: &str,
        record: &CollectionRecord,
    ) -> Result<(), DbError> {
        let sync_state = outbox_sync_state(source_id);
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
        self.record_outbox(
            source_id,
            "collection-save",
            &format!("collection {}", record.id),
        )
        .await
    }

    /// Add the membership when absent, remove it when present, honoring the
    /// quiet outbox rule. The membership flip and the collection sync-state
    /// update share one transaction. For local UUID captures/collections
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
        let changed = self
            .mutate_capture_synced(
                source_id,
                capture_id,
                SyncedCaptureMutation::ToggleMembership { collection_id },
            )
            .await?;
        self.record_outbox(
            source_id,
            "collection-membership",
            &format!("membership {capture_id} in {collection_id}"),
        )
        .await?;
        Ok(changed)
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

    /// Persist the reduced-motion flag.
    pub async fn save_reduced_motion(&self, on: bool) -> Result<(), DbError> {
        self.db
            .set_setting(SETTING_REDUCED_MOTION, if on { "1" } else { "0" })
            .await
    }

    /// Persist the nested Extra Dark (OLED) preference.
    pub async fn save_extra_dark(&self, on: bool) -> Result<(), DbError> {
        self.db
            .set_setting(SETTING_EXTRA_DARK, if on { "1" } else { "0" })
            .await
    }

    /// Persist the clipboard auto-detect suggestion toggle.
    pub async fn save_clipboard_suggest(&self, on: bool) -> Result<(), DbError> {
        self.db
            .set_setting(SETTING_CLIPBOARD_SUGGEST, if on { "1" } else { "0" })
            .await
    }

    /// Persist the opt-in task due reminders toggle (mobile ADR-0099
    /// parity; default OFF lives in the unset-row read of `load_preferences`).
    pub async fn save_task_reminders(&self, on: bool) -> Result<(), DbError> {
        self.db
            .set_setting(SETTING_TASK_REMINDERS, if on { "1" } else { "0" })
            .await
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
            ai_reasoning: value(SETTING_AI_REASONING) != Some("0"),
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

    /// Clear local rows and reseed the pristine synthetic samples (seed rows
    /// and the seeded flag commit in one transaction).
    pub async fn reset_sample_data(&self) -> Result<(), DbError> {
        self.db.clear_source_data(LOCAL_SOURCE_ID).await?;
        let mut tx = self.db.pool().begin().await?;
        self.seed_rows_tx(&mut tx).await?;
        self.db
            .set_setting_tx(&mut tx, SETTING_WORKSPACE_SEEDED, "1")
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Export the current local workspace as a JSON snapshot.
    pub async fn snapshot(&self) -> Result<WorkspaceSnapshot, DbError> {
        Ok(WorkspaceSnapshot::new(self.load_workspace().await?))
    }

    /// Append an outbox entry only for non-local (MCP) sources; local
    /// mutations stay quiet.
    async fn record_outbox(
        &self,
        source_id: &str,
        kind: &str,
        summary: &str,
    ) -> Result<(), DbError> {
        if source_id == LOCAL_SOURCE_ID {
            return Ok(());
        }
        self.db
            .record_pending_change(source_id, kind, summary)
            .await?;
        Ok(())
    }
}

/// The sync state a mutation on `source_id` must carry: local writes stay
/// quiet, every other source queues a push.
fn outbox_sync_state(source_id: &str) -> &'static str {
    if source_id == LOCAL_SOURCE_ID {
        SYNC_STATE_LOCAL_ONLY
    } else {
        SYNC_STATE_PENDING_PUSH
    }
}

fn kind_label(kind: ServiceCaptureKind) -> &'static str {
    match kind {
        ServiceCaptureKind::Note => mock::KIND_NOTE,
        ServiceCaptureKind::Voice => mock::KIND_VOICE,
        ServiceCaptureKind::Screenshot => mock::KIND_SCREENSHOT,
        ServiceCaptureKind::Web => mock::KIND_WEB,
    }
}

fn capture_kind_from_label(label: &str) -> ServiceCaptureKind {
    match label {
        mock::KIND_NOTE => ServiceCaptureKind::Note,
        mock::KIND_VOICE => ServiceCaptureKind::Voice,
        mock::KIND_SCREENSHOT => ServiceCaptureKind::Screenshot,
        _ => ServiceCaptureKind::Web,
    }
}

fn task_status_label(status: ServiceTaskStatus) -> &'static str {
    match status {
        ServiceTaskStatus::Upcoming => mock::TASK_STATUS_UPCOMING,
        ServiceTaskStatus::Overdue => mock::TASK_STATUS_OVERDUE,
        ServiceTaskStatus::Completed => mock::TASK_STATUS_COMPLETED,
    }
}

fn task_status_from_label(label: &str) -> ServiceTaskStatus {
    match label {
        mock::TASK_STATUS_UPCOMING => ServiceTaskStatus::Upcoming,
        mock::TASK_STATUS_OVERDUE => ServiceTaskStatus::Overdue,
        _ => ServiceTaskStatus::Completed,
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
mod tests {
    use super::*;
    use crate::database::SYNC_STATE_PENDING_PUSH;
    use crate::database::queries::{NewEvent, WorkspaceSource};
    use crate::services::{AiRuntimeMode, ComputeTarget, ModelPreset};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn unique_temp_db_path(label: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "essencia-store-test-{label}-{}-{}-{}",
            std::process::id(),
            nanos,
            n
        ))
    }

    fn cleanup_db_files(path: &PathBuf) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
        // Never remove the parent directory: it is the shared temp dir.
    }

    async fn mem_store() -> SpaceStore {
        SpaceStore::open(StoreOpenMode::InMemory).await.unwrap()
    }

    async fn open_mcp_source(store: &SpaceStore, profile: &str) -> String {
        let source = WorkspaceSource::for_mcp(profile, "Sample MCP source");
        let id = source.source_id.clone();
        store
            .database()
            .upsert_workspace_source(&source)
            .await
            .unwrap();
        id
    }

    fn sample_capture(id: &str, kind: ServiceCaptureKind, title: &str) -> CaptureRecord {
        CaptureRecord {
            id: id.to_owned(),
            kind,
            title: title.to_owned(),
            summary: String::new(),
            body: String::new(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            audio_path: None,
            transcript: None,
            ai_status: crate::services::DEFAULT_AI_STATUS.to_owned(),
            ai_discarded_image: false,
            tags: Vec::new(),
            links: Vec::new(),
            collection_ids: Vec::new(),
            related_ids: Vec::new(),
            created_label: "just now".to_owned(),
            created_at: None,
            deleted_at: None,
        }
    }

    fn sample_task(
        id: &str,
        title: &str,
        status: ServiceTaskStatus,
        due_at: Option<String>,
    ) -> TaskRecord {
        TaskRecord {
            id: id.to_owned(),
            title: title.to_owned(),
            due_label: "tomorrow".to_owned(),
            status,
            capture_id: None,
            priority: None,
            updated_at: None,
            due_at,
        }
    }

    #[tokio::test]
    async fn open_in_memory_seeds_full_sample_workspace() {
        let store = mem_store().await;
        let data = store.load_workspace().await.unwrap();
        assert_eq!(data.captures.len(), 28);
        assert!(data.events.is_empty(), "demo events are no longer seeded");
        assert_eq!(data.tasks.len(), 12);
        assert_eq!(data.collections.len(), 3);
        assert!(
            data.collections.iter().all(|c| !c.smart),
            "sample smart collections are no longer seeded"
        );
        assert_eq!(
            store
                .database()
                .get_setting(SETTING_WORKSPACE_SEEDED)
                .await
                .unwrap()
                .as_deref(),
            Some("1")
        );
        let shot = data
            .captures
            .iter()
            .find(|c| c.id == "cap-shot-1")
            .expect("cap-shot-1 seeded");
        assert_eq!(shot.collection_ids.len(), 2);
        assert!(
            shot.related_ids
                .iter()
                .any(|r| data.captures.iter().any(|c| &c.id == r))
        );
        assert_eq!(data.preferences, WorkspacePreferences::default());
        // The local store never fabricates a mock clipboard preview: the app
        // must not render a ghost banner after a reload.
        assert!(data.clipboard.is_none());
    }

    #[tokio::test]
    async fn seeded_relations_and_tasks_survive_load() {
        let store = mem_store().await;
        let pristine = SpaceService::new();
        let data = store.load_workspace().await.unwrap();
        for expected in pristine.captures() {
            let loaded = data
                .captures
                .iter()
                .find(|c| c.id == expected.id)
                .unwrap_or_else(|| panic!("{} seeded", expected.id));
            assert_eq!(loaded.title, expected.title);
            assert_eq!(loaded.kind, expected.kind);
            let mut loaded_related = loaded.related_ids.clone();
            let mut expected_related = expected.related_ids.clone();
            loaded_related.sort();
            expected_related.sort();
            assert_eq!(loaded_related, expected_related);
        }
        // Membership is authoritative from the collection side: every
        // collection member must list the collection back on its capture.
        for col in &data.collections {
            for cid in &col.capture_ids {
                let cap = data
                    .captures
                    .iter()
                    .find(|c| c.id == *cid)
                    .unwrap_or_else(|| panic!("member {} of {}", cid, col.id));
                assert!(cap.collection_ids.contains(&col.id));
            }
        }
        let task_with_capture = data.tasks.iter().find(|t| t.capture_id.is_some());
        assert!(task_with_capture.is_some());
    }

    #[tokio::test]
    async fn reopen_never_reseeds_after_clear() {
        let path = unique_temp_db_path("reseed");
        let store = SpaceStore::open(StoreOpenMode::File(path.clone()))
            .await
            .unwrap();
        assert_eq!(store.load_workspace().await.unwrap().captures.len(), 28);
        store.clear_workspace().await.unwrap();
        assert!(store.load_workspace().await.unwrap().captures.is_empty());
        store.close().await;

        let reopened = SpaceStore::open(StoreOpenMode::File(path.clone()))
            .await
            .unwrap();
        let data = reopened.load_workspace().await.unwrap();
        assert!(data.captures.is_empty());
        assert!(data.tasks.is_empty());
        assert!(data.collections.is_empty());
        reopened.close().await;
        cleanup_db_files(&path);
    }

    #[tokio::test]
    async fn local_mutation_is_quiet_and_local_only() {
        let store = mem_store().await;
        store
            .save_capture(
                LOCAL_SOURCE_ID,
                &sample_capture(
                    "cap-local-new",
                    ServiceCaptureKind::Note,
                    "Local quiet note",
                ),
            )
            .await
            .unwrap();
        let stored = store
            .database()
            .get_capture(LOCAL_SOURCE_ID, "cap-local-new")
            .await
            .unwrap()
            .expect("saved");
        assert_eq!(stored.sync_state, SYNC_STATE_LOCAL_ONLY);
        assert!(
            store
                .database()
                .list_pending_changes(LOCAL_SOURCE_ID)
                .await
                .unwrap()
                .is_empty()
        );

        store
            .set_task_status(LOCAL_SOURCE_ID, "task-1", ServiceTaskStatus::Completed)
            .await
            .unwrap();
        store
            .delete_capture(LOCAL_SOURCE_ID, "cap-local-new")
            .await
            .unwrap();
        assert!(
            store
                .database()
                .list_pending_changes(LOCAL_SOURCE_ID)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store
                .database()
                .get_task(LOCAL_SOURCE_ID, "task-1")
                .await
                .unwrap()
                .map(|t| t.status),
            Some(mock::TASK_STATUS_COMPLETED.to_owned())
        );
    }

    #[tokio::test]
    async fn mcp_mutation_marks_pending_push_and_queues_outbox() {
        let store = mem_store().await;
        let mcp = open_mcp_source(&store, "desk").await;
        store
            .save_capture(
                &mcp,
                &sample_capture("cap-mcp-1", ServiceCaptureKind::Web, "MCP quarantine clip"),
            )
            .await
            .unwrap();
        let stored = store
            .database()
            .get_capture(&mcp, "cap-mcp-1")
            .await
            .unwrap()
            .expect("mcp capture saved");
        assert_eq!(stored.sync_state, SYNC_STATE_PENDING_PUSH);
        let outbox = store.database().list_pending_changes(&mcp).await.unwrap();
        assert_eq!(outbox.len(), 1);
        assert_eq!(outbox[0].kind, "capture-save");
        assert!(
            store
                .database()
                .list_pending_changes(LOCAL_SOURCE_ID)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store
                .database()
                .list_captures(LOCAL_SOURCE_ID)
                .await
                .unwrap()
                .len(),
            28
        );
    }

    #[tokio::test]
    async fn search_is_source_scoped() {
        let store = mem_store().await;
        let mcp = open_mcp_source(&store, "desk").await;
        store
            .save_capture(
                &mcp,
                &sample_capture("cap-mcp-2", ServiceCaptureKind::Web, "MCP quarantine clip"),
            )
            .await
            .unwrap();
        let local_hits = store
            .search(LOCAL_SOURCE_ID, "quarantine", 10)
            .await
            .unwrap();
        assert!(local_hits.capture_ids.is_empty());
        let mcp_hits = store.search(&mcp, "quarantine", 10).await.unwrap();
        assert_eq!(mcp_hits.capture_ids, vec!["cap-mcp-2".to_owned()]);
        let seeded = store.search(LOCAL_SOURCE_ID, "sample", 50).await.unwrap();
        assert!(!seeded.capture_ids.is_empty());
        assert!(!seeded.task_ids.is_empty());
        let noise = store.search(LOCAL_SOURCE_ID, "!!! ???", 10).await.unwrap();
        assert!(noise.capture_ids.is_empty() && noise.task_ids.is_empty());
    }

    #[tokio::test]
    async fn membership_toggle_round_trips() {
        let store = mem_store().await;
        let added = store
            .toggle_collection_membership(LOCAL_SOURCE_ID, "col-manual-1", "cap-web-1")
            .await
            .unwrap();
        assert!(added);
        let collections = store.load_workspace().await.unwrap().collections;
        let manual1 = collections
            .iter()
            .find(|c| c.id == "col-manual-1")
            .expect("col-manual-1");
        assert!(manual1.capture_ids.contains(&"cap-web-1".to_owned()));
        let cap = store
            .load_workspace()
            .await
            .unwrap()
            .captures
            .iter()
            .find(|c| c.id == "cap-web-1")
            .expect("cap-web-1")
            .collection_ids
            .clone();
        assert!(cap.contains(&"col-manual-1".to_owned()));
        let removed = store
            .toggle_collection_membership(LOCAL_SOURCE_ID, "col-manual-1", "cap-web-1")
            .await
            .unwrap();
        assert!(removed);
        let collections = store.load_workspace().await.unwrap().collections;
        let manual1 = collections
            .iter()
            .find(|c| c.id == "col-manual-1")
            .expect("col-manual-1");
        assert!(!manual1.capture_ids.contains(&"cap-web-1".to_owned()));
    }

    #[tokio::test]
    async fn toggle_collection_membership_dual_writes_capture_event() {
        let store = dual_store().await;
        let collection_id = EntityId::new();
        let capture_id = EntityId::new();
        store
            .save_collection(
                LOCAL_SOURCE_ID,
                &CollectionRecord {
                    id: collection_id.as_str().to_owned(),
                    name: "UUID pile".to_owned(),
                    smart: false,
                    rule: None,
                    capture_ids: Vec::new(),
                },
            )
            .await
            .unwrap();
        store
            .save_capture(
                LOCAL_SOURCE_ID,
                &sample_capture(capture_id.as_str(), ServiceCaptureKind::Note, "Member"),
            )
            .await
            .unwrap();
        let before = store.database().count_sync_events().await.unwrap();

        // Add: a sealed capture upsert carrying the new membership lands
        // in the same commit as the membership row.
        assert!(
            store
                .toggle_collection_membership(
                    LOCAL_SOURCE_ID,
                    collection_id.as_str(),
                    capture_id.as_str()
                )
                .await
                .unwrap()
        );
        let rows = store
            .database()
            .list_sync_events(0, None, 32)
            .await
            .unwrap();
        assert_eq!(rows.len(), before as usize + 1, "one dual-write event");
        let event = sync_event_from_row(rows.last().expect("toggle event"));
        assert_eq!(event.entity_kind, EntityKind::Capture);
        assert_eq!(event.entity_id, capture_id.as_str());
        let opened = event
            .open::<Capture>(store.sync.identity_snapshot().vault())
            .expect("toggle payload opens");
        assert_eq!(opened.collection_ids, vec![collection_id.clone()]);

        // Remove: the next capture event carries the emptied membership.
        assert!(
            store
                .toggle_collection_membership(
                    LOCAL_SOURCE_ID,
                    collection_id.as_str(),
                    capture_id.as_str()
                )
                .await
                .unwrap()
        );
        let rows = store
            .database()
            .list_sync_events(0, None, 32)
            .await
            .unwrap();
        let event = sync_event_from_row(rows.last().expect("toggle-off event"));
        let opened = event
            .open::<Capture>(store.sync.identity_snapshot().vault())
            .expect("toggle-off payload opens");
        assert!(opened.collection_ids.is_empty(), "membership removed");
    }

    #[tokio::test]
    async fn sync_prefs_default_save_and_sealed_event_round_trip() {
        let store = dual_store().await;
        let defaults = store.load_sync_prefs().await.unwrap();
        assert!(
            defaults.sync_images && defaults.sync_audio,
            "both default on"
        );
        assert!(!defaults.allow_relay, "relay is opt-in (default off)");
        assert_eq!(defaults.stamp, SyncStamp::legacy());

        let saved = store.save_sync_prefs(false, true, true).await.unwrap();
        assert!(!saved.sync_images && saved.sync_audio && saved.allow_relay);
        assert_ne!(saved.stamp.hlc, Hlc::ZERO);
        let loaded = store.load_sync_prefs().await.unwrap();
        assert_eq!(loaded, saved);
        let json = store
            .database()
            .get_vault_meta(SYNC_PREFS_JSON_KEY)
            .await
            .unwrap()
            .expect("toggles persisted");
        assert!(json.contains("\"sync_images\":false"), "got: {json}");
        assert!(json.contains("\"sync_audio\":true"), "got: {json}");
        assert!(json.contains("\"allow_relay\":true"), "got: {json}");

        let rows = store
            .database()
            .list_sync_events(0, None, 32)
            .await
            .unwrap();
        let event = sync_event_from_row(rows.last().expect("prefs event"));
        assert_eq!(event.entity_kind, EntityKind::SyncPrefs);
        assert_eq!(
            event.entity_id,
            crate::services::core::domain::SYNC_PREFS_ENTITY_ID
        );
        let opened = event
            .open::<SyncPrefs>(store.sync.identity_snapshot().vault())
            .expect("prefs payload opens");
        assert_eq!(opened, saved);

        // A second write stamps strictly newer (LWW-ready).
        let saved2 = store.save_sync_prefs(true, false, false).await.unwrap();
        assert!(saved2.stamp.hlc > saved.stamp.hlc);
        assert!(!saved2.allow_relay);
        assert_eq!(store.load_sync_prefs().await.unwrap(), saved2);

        // Backward compat: a pre-relay toggles payload (no `allow_relay`
        // key) loads as opt-in `false`, not an error.
        store
            .database()
            .set_vault_meta(
                SYNC_PREFS_JSON_KEY,
                r#"{"sync_images":true,"sync_audio":false}"#,
            )
            .await
            .unwrap();
        let legacy = store.load_sync_prefs().await.unwrap();
        assert!(legacy.sync_images && !legacy.sync_audio);
        assert!(!legacy.allow_relay, "missing allow_relay defaults to false");
    }

    #[tokio::test]
    async fn save_collection_and_task_update_paths() {
        let store = mem_store().await;
        let fresh = CollectionRecord {
            id: "col-local-new".to_owned(),
            name: "Local pile".to_owned(),
            smart: false,
            rule: None,
            capture_ids: vec!["cap-note-1".to_owned()],
        };
        store
            .save_collection(LOCAL_SOURCE_ID, &fresh)
            .await
            .unwrap();
        let mut renamed = fresh.clone();
        renamed.name = "Renamed pile".to_owned();
        renamed.smart = true;
        renamed.rule = Some("everything interesting".to_owned());
        renamed.capture_ids = vec!["cap-note-2".to_owned()];
        store
            .save_collection(LOCAL_SOURCE_ID, &renamed)
            .await
            .unwrap();
        let data = store.load_workspace().await.unwrap();
        let col = data
            .collections
            .iter()
            .find(|c| c.id == "col-local-new")
            .expect("col");
        assert_eq!(col.name, "Renamed pile");
        assert!(col.smart);
        assert_eq!(col.capture_ids, vec!["cap-note-2".to_owned()]);

        let task = TaskRecord {
            id: "task-local-new".to_owned(),
            title: "Local task".to_owned(),
            due_label: "tomorrow".to_owned(),
            status: ServiceTaskStatus::Upcoming,
            capture_id: Some("cap-note-1".to_owned()),
            priority: None,
            updated_at: None,
            due_at: None,
        };
        store.save_task(LOCAL_SOURCE_ID, &task).await.unwrap();
        let mut edited = task.clone();
        edited.status = ServiceTaskStatus::Overdue;
        store.save_task(LOCAL_SOURCE_ID, &edited).await.unwrap();
        let data = store.load_workspace().await.unwrap();
        let loaded = data
            .tasks
            .iter()
            .find(|t| t.id == "task-local-new")
            .expect("task");
        assert_eq!(loaded.status, ServiceTaskStatus::Overdue);
        assert_eq!(loaded.capture_id.as_deref(), Some("cap-note-1"));
    }

    #[tokio::test]
    async fn preferences_persist_and_overlay_collapses() {
        let path = unique_temp_db_path("prefs");
        let store = SpaceStore::open(StoreOpenMode::File(path.clone()))
            .await
            .unwrap();
        store.save_theme("dark").await.unwrap();
        store.save_sidebar_mode(SIDEBAR_MODE_OVERLAY).await.unwrap();
        store.save_reduced_motion(true).await.unwrap();
        store.save_extra_dark(true).await.unwrap();
        let prefs = store.load_preferences().await.unwrap();
        assert_eq!(prefs.theme, "dark");
        assert!(prefs.extra_dark);
        assert_eq!(prefs.sidebar_mode, SIDEBAR_MODE_HIDDEN);
        assert!(prefs.reduced_motion);
        store.close().await;

        let reopened = SpaceStore::open(StoreOpenMode::File(path.clone()))
            .await
            .unwrap();
        let prefs = reopened.load_preferences().await.unwrap();
        assert_eq!(prefs.theme, "dark");
        assert!(prefs.extra_dark);
        assert_eq!(prefs.sidebar_mode, SIDEBAR_MODE_HIDDEN);
        assert!(prefs.reduced_motion);
        assert_eq!(reopened.load_workspace().await.unwrap().captures.len(), 28);
        reopened.close().await;
        cleanup_db_files(&path);
    }

    #[tokio::test]
    async fn clipboard_suggest_toggle_defaults_on_and_persists() {
        let path = unique_temp_db_path("clipboard-suggest");
        let store = SpaceStore::open(StoreOpenMode::File(path.clone()))
            .await
            .unwrap();
        // Unset rows read back as the default (on).
        assert!(
            store
                .load_preferences()
                .await
                .unwrap()
                .clipboard_suggest_enabled
        );
        store.save_clipboard_suggest(false).await.unwrap();
        assert!(
            !store
                .load_preferences()
                .await
                .unwrap()
                .clipboard_suggest_enabled,
            "disabled toggle reads back before reopen"
        );
        store.close().await;

        let reopened = SpaceStore::open(StoreOpenMode::File(path.clone()))
            .await
            .unwrap();
        assert!(
            !reopened
                .load_preferences()
                .await
                .unwrap()
                .clipboard_suggest_enabled,
            "disabled toggle survives reopen"
        );
        reopened.save_clipboard_suggest(true).await.unwrap();
        assert!(
            reopened
                .load_preferences()
                .await
                .unwrap()
                .clipboard_suggest_enabled
        );
        reopened.close().await;
        cleanup_db_files(&path);
    }

    #[tokio::test]
    async fn task_reminders_toggle_defaults_off_and_persists() {
        let path = unique_temp_db_path("task-reminders");
        let store = SpaceStore::open(StoreOpenMode::File(path.clone()))
            .await
            .unwrap();
        // Unset rows read back as the default (OFF — opt-in reminders).
        assert!(
            !store
                .load_preferences()
                .await
                .unwrap()
                .task_reminders_enabled,
            "reminders default off on a fresh database"
        );
        store.save_task_reminders(true).await.unwrap();
        assert!(
            store
                .load_preferences()
                .await
                .unwrap()
                .task_reminders_enabled,
            "enabled toggle reads back before reopen"
        );
        store.close().await;

        let reopened = SpaceStore::open(StoreOpenMode::File(path.clone()))
            .await
            .unwrap();
        assert!(
            reopened
                .load_preferences()
                .await
                .unwrap()
                .task_reminders_enabled,
            "enabled toggle survives reopen"
        );
        reopened.save_task_reminders(false).await.unwrap();
        assert!(
            !reopened
                .load_preferences()
                .await
                .unwrap()
                .task_reminders_enabled,
            "disabling lands before and after reopen"
        );
        reopened.close().await;
        cleanup_db_files(&path);
    }

    #[tokio::test]
    async fn managed_ai_preferences_round_trip_with_safe_defaults() {
        let path = unique_temp_db_path("managed-ai-prefs");
        let store = SpaceStore::open(StoreOpenMode::File(path.clone()))
            .await
            .unwrap();
        // Safe defaults on a brand-new database: Managed / Balanced / Auto,
        // keep-warm off, no custom binaries.
        let fresh = store.load_preferences().await.unwrap();
        assert_eq!(fresh.ai_runtime_mode, "managed");
        assert_eq!(fresh.ai_preset, "balanced");
        assert_eq!(fresh.ai_compute_target, "auto");
        assert!(!fresh.ai_keep_warm);
        assert!(fresh.ai_reasoning);
        assert_eq!(fresh.ai_llama_bin, None);
        assert_eq!(fresh.ai_whisper_bin, None);
        assert_eq!(fresh.ai_custom_llm_model, None);
        assert_eq!(fresh.ai_custom_mmproj_model, None);
        assert_eq!(fresh.ai_custom_whisper_model, None);

        let cfg = ManagedAiConfig {
            mode: AiRuntimeMode::External,
            preset: ModelPreset::Lite,
            compute_target: ComputeTarget::GpuVram,
            keep_warm: true,
            reasoning: false,
            custom_llama_bin: Some("/opt/llama-server".to_owned()),
            custom_whisper_bin: None,
            custom_llm_model: Some("/home/user/models/custom.gguf".to_owned()),
            custom_mmproj_model: None,
            custom_whisper_model: Some("/home/user/models/stt.bin".to_owned()),
        };
        store.save_managed_ai_config(&cfg).await.unwrap();
        let saved = store.load_preferences().await.unwrap();
        assert_eq!(saved.ai_runtime_mode, "external");
        assert_eq!(saved.ai_preset, "lite");
        assert_eq!(saved.ai_compute_target, "gpu");
        assert!(saved.ai_keep_warm);
        assert!(!saved.ai_reasoning);
        assert_eq!(saved.ai_llama_bin.as_deref(), Some("/opt/llama-server"));
        assert_eq!(saved.ai_whisper_bin, None);
        assert_eq!(
            saved.ai_custom_llm_model.as_deref(),
            Some("/home/user/models/custom.gguf")
        );
        assert_eq!(saved.ai_custom_mmproj_model, None);
        assert_eq!(
            saved.ai_custom_whisper_model.as_deref(),
            Some("/home/user/models/stt.bin")
        );
        store.close().await;

        let reopened = SpaceStore::open(StoreOpenMode::File(path.clone()))
            .await
            .unwrap();
        let prefs = reopened.load_preferences().await.unwrap();
        assert_eq!(
            AiRuntimeMode::from_id(&prefs.ai_runtime_mode),
            AiRuntimeMode::External
        );
        assert_eq!(ModelPreset::from_id(&prefs.ai_preset), ModelPreset::Lite);
        assert_eq!(
            ComputeTarget::from_id(&prefs.ai_compute_target),
            ComputeTarget::GpuVram
        );
        assert!(prefs.ai_keep_warm);
        assert_eq!(prefs.ai_llama_bin.as_deref(), Some("/opt/llama-server"));
        assert_eq!(
            prefs.ai_custom_llm_model.as_deref(),
            Some("/home/user/models/custom.gguf")
        );
        assert_eq!(prefs.ai_custom_mmproj_model, None);
        assert_eq!(
            prefs.ai_custom_whisper_model.as_deref(),
            Some("/home/user/models/stt.bin")
        );
        reopened.close().await;
        cleanup_db_files(&path);
    }

    #[tokio::test]
    async fn custom_preset_gguf_paths_round_trip_across_reopen() {
        let path = unique_temp_db_path("custom-gguf-prefs");
        let store = SpaceStore::open(StoreOpenMode::File(path.clone()))
            .await
            .unwrap();
        let cfg = ManagedAiConfig {
            preset: ModelPreset::Custom,
            custom_llm_model: Some("/home/user/models/vision.gguf".to_owned()),
            custom_mmproj_model: Some("/home/user/models/mmproj.gguf".to_owned()),
            custom_whisper_model: Some("/home/user/models/whisper.ggml.bin".to_owned()),
            ..ManagedAiConfig::default()
        };
        store.save_managed_ai_config(&cfg).await.unwrap();
        store.close().await;

        let reopened = SpaceStore::open(StoreOpenMode::File(path.clone()))
            .await
            .unwrap();
        let prefs = reopened.load_preferences().await.unwrap();
        assert_eq!(ModelPreset::from_id(&prefs.ai_preset), ModelPreset::Custom);
        assert_eq!(
            prefs.ai_custom_llm_model.as_deref(),
            Some("/home/user/models/vision.gguf")
        );
        assert_eq!(
            prefs.ai_custom_mmproj_model.as_deref(),
            Some("/home/user/models/mmproj.gguf")
        );
        assert_eq!(
            prefs.ai_custom_whisper_model.as_deref(),
            Some("/home/user/models/whisper.ggml.bin")
        );

        // Saving the default config again stores empty rows that read back
        // as `None` — clearing a Custom path fully unset it.
        reopened
            .save_managed_ai_config(&ManagedAiConfig::default())
            .await
            .unwrap();
        let cleared = reopened.load_preferences().await.unwrap();
        assert_eq!(cleared.ai_custom_llm_model, None);
        assert_eq!(cleared.ai_custom_mmproj_model, None);
        assert_eq!(cleared.ai_custom_whisper_model, None);
        reopened.close().await;
        cleanup_db_files(&path);
    }

    #[tokio::test]
    async fn load_preferences_reads_single_settings_snapshot() {
        let store = mem_store().await;
        store.save_theme("dark").await.unwrap();
        store.save_sidebar_mode(SIDEBAR_MODE_OVERLAY).await.unwrap();
        store.save_reduced_motion(true).await.unwrap();
        store.save_extra_dark(true).await.unwrap();
        store.save_clipboard_suggest(false).await.unwrap();
        store.save_task_reminders(true).await.unwrap();
        store.save_hotkeys("essential=ctrl+space").await.unwrap();
        store
            .save_global_hotkeys("capture=super+alt+e")
            .await
            .unwrap();
        let ai = AiConfig {
            llm_base_url: "http://127.0.0.1:28080/v1".to_owned(),
            llm_model: "custom-llm".to_owned(),
            whisper_base_url: "http://127.0.0.1:28178/v1".to_owned(),
            whisper_model: "custom-whisper".to_owned(),
            whisper_cli_path: Some("/opt/whisper-cli".to_owned()),
            enable_thinking: false,
        };
        store.save_ai_config(&ai).await.unwrap();
        let managed = ManagedAiConfig {
            mode: AiRuntimeMode::External,
            preset: ModelPreset::Quality,
            compute_target: ComputeTarget::CpuRam,
            keep_warm: true,
            reasoning: false,
            custom_llama_bin: Some("/opt/llama-server".to_owned()),
            custom_whisper_bin: Some("/opt/whisper-server".to_owned()),
            custom_llm_model: Some("/models/llm.gguf".to_owned()),
            custom_mmproj_model: Some("/models/mmproj.gguf".to_owned()),
            custom_whisper_model: Some("/models/stt.bin".to_owned()),
        };
        store.save_managed_ai_config(&managed).await.unwrap();

        let prefs = store.load_preferences().await.unwrap();
        assert_eq!(prefs.theme, "dark");
        assert!(prefs.extra_dark);
        assert_eq!(prefs.sidebar_mode, SIDEBAR_MODE_HIDDEN);
        assert!(prefs.reduced_motion);
        assert!(!prefs.clipboard_suggest_enabled);
        assert!(prefs.task_reminders_enabled);
        assert_eq!(prefs.hotkeys, "essential=ctrl+space");
        assert_eq!(prefs.global_hotkeys, "capture=super+alt+e");
        assert_eq!(prefs.ai_llm_base_url, ai.llm_base_url);
        assert_eq!(prefs.ai_llm_model, ai.llm_model);
        assert_eq!(prefs.ai_whisper_base_url, ai.whisper_base_url);
        assert_eq!(prefs.ai_whisper_model, ai.whisper_model);
        assert_eq!(
            prefs.ai_whisper_cli_path.as_deref(),
            Some("/opt/whisper-cli")
        );
        assert_eq!(prefs.ai_runtime_mode, "external");
        assert_eq!(prefs.ai_preset, "quality");
        assert_eq!(prefs.ai_compute_target, "cpu");
        assert!(prefs.ai_keep_warm);
        assert!(!prefs.ai_reasoning);
        assert_eq!(prefs.ai_llama_bin.as_deref(), Some("/opt/llama-server"));
        assert_eq!(prefs.ai_whisper_bin.as_deref(), Some("/opt/whisper-server"));
        assert_eq!(
            prefs.ai_custom_llm_model.as_deref(),
            Some("/models/llm.gguf")
        );
        assert_eq!(
            prefs.ai_custom_mmproj_model.as_deref(),
            Some("/models/mmproj.gguf")
        );
        assert_eq!(
            prefs.ai_custom_whisper_model.as_deref(),
            Some("/models/stt.bin")
        );
    }

    #[tokio::test]
    async fn multi_key_preference_save_rolls_back_atomically() {
        let store = mem_store().await;
        let baseline = ManagedAiConfig {
            mode: AiRuntimeMode::External,
            preset: ModelPreset::Lite,
            compute_target: ComputeTarget::GpuVram,
            keep_warm: true,
            reasoning: false,
            custom_llama_bin: Some("/opt/llama-server".to_owned()),
            custom_whisper_bin: Some("/opt/whisper-server".to_owned()),
            custom_llm_model: Some("/tmp/llm.gguf".to_owned()),
            custom_mmproj_model: Some("/tmp/mmproj.gguf".to_owned()),
            custom_whisper_model: Some("/tmp/stt.bin".to_owned()),
        };
        store.save_managed_ai_config(&baseline).await.unwrap();
        let before = store.load_preferences().await.unwrap();

        // Force the final key write to abort so the transaction must roll
        // back every earlier multi-key update in the batch.
        let trigger_sql = format!(
            "CREATE TRIGGER fail_custom_whisper_model BEFORE UPDATE ON settings \
             WHEN NEW.key = '{SETTING_AI_CUSTOM_WHISPER_MODEL}' \
             BEGIN SELECT RAISE(ABORT, 'forced preference failure'); END"
        );
        sqlx::query(sqlx::AssertSqlSafe(trigger_sql))
            .execute(store.database().pool())
            .await
            .unwrap();
        let changed = ManagedAiConfig {
            mode: AiRuntimeMode::Managed,
            ..ManagedAiConfig::default()
        };
        assert!(store.save_managed_ai_config(&changed).await.is_err());
        assert_eq!(
            store.load_preferences().await.unwrap(),
            before,
            "failed multi-key save rolls back every earlier row"
        );
        sqlx::query("DROP TRIGGER fail_custom_whisper_model")
            .execute(store.database().pool())
            .await
            .unwrap();

        let baseline_ai = AiConfig {
            llm_base_url: "http://127.0.0.1:18080/v1".to_owned(),
            llm_model: "qwen3.5-2b".to_owned(),
            whisper_base_url: "http://127.0.0.1:18178/v1".to_owned(),
            whisper_model: "whisper-small".to_owned(),
            whisper_cli_path: Some("/opt/whisper-cli".to_owned()),
            enable_thinking: false,
        };
        store.save_ai_config(&baseline_ai).await.unwrap();
        let before_ai = store.load_preferences().await.unwrap();
        let trigger_sql = format!(
            "CREATE TRIGGER fail_ai_whisper_model BEFORE UPDATE ON settings \
             WHEN NEW.key = '{SETTING_AI_WHISPER_MODEL}' \
             BEGIN SELECT RAISE(ABORT, 'forced ai preference failure'); END"
        );
        sqlx::query(sqlx::AssertSqlSafe(trigger_sql))
            .execute(store.database().pool())
            .await
            .unwrap();
        let changed_ai = AiConfig {
            llm_base_url: "http://127.0.0.1:19999/v1".to_owned(),
            ..baseline_ai
        };
        assert!(store.save_ai_config(&changed_ai).await.is_err());
        assert_eq!(
            store.load_preferences().await.unwrap(),
            before_ai,
            "failed AiConfig save rolls back earlier rows"
        );
    }

    #[tokio::test]
    async fn snapshot_json_round_trips_losslessly() {
        let store = mem_store().await;
        store.save_theme("dark").await.unwrap();
        let snapshot = store.snapshot().await.unwrap();
        assert_eq!(snapshot.version, WorkspaceSnapshot::CURRENT_VERSION);
        assert_eq!(snapshot.data, store.load_workspace().await.unwrap());
        let json = snapshot.to_json().unwrap();
        let parsed = WorkspaceSnapshot::from_json(&json).unwrap();
        assert_eq!(parsed, snapshot);
        assert_eq!(parsed.to_json().unwrap(), json);
    }

    #[tokio::test]
    async fn reset_sample_data_restores_pristine_samples() {
        let store = mem_store().await;
        store
            .delete_capture(LOCAL_SOURCE_ID, "cap-note-1")
            .await
            .unwrap();
        store
            .toggle_collection_membership(LOCAL_SOURCE_ID, "col-manual-1", "cap-web-1")
            .await
            .unwrap();
        store.reset_sample_data().await.unwrap();
        let data = store.load_workspace().await.unwrap();
        assert_eq!(data.captures.len(), 28);
        assert!(data.captures.iter().any(|c| c.id == "cap-note-1"));
        let manual1 = data
            .collections
            .iter()
            .find(|c| c.id == "col-manual-1")
            .expect("col");
        assert!(!manual1.capture_ids.contains(&"cap-web-1".to_owned()));
    }

    #[tokio::test]
    async fn save_capture_persists_created_at_and_refreshes_relative_label() {
        let store = mem_store().await;
        let now = datetime::now_local();
        let mut record = sample_capture("cap-ts-1", ServiceCaptureKind::Note, "Timestamped note");
        record.created_at = Some(datetime::format_local_iso(now - chrono::Duration::hours(2)));
        store.save_capture(LOCAL_SOURCE_ID, &record).await.unwrap();
        let stored = store
            .database()
            .get_capture(LOCAL_SOURCE_ID, "cap-ts-1")
            .await
            .unwrap()
            .expect("saved");
        assert_eq!(stored.created_at, record.created_at);
        let loaded = store
            .load_workspace()
            .await
            .unwrap()
            .captures
            .iter()
            .find(|c| c.id == "cap-ts-1")
            .expect("loaded")
            .clone();
        assert_eq!(loaded.created_at, record.created_at);
        assert_eq!(loaded.created_label, "2 hr ago");

        // Update path backfills a newer structured created_at.
        let mut edited = record.clone();
        edited.created_at = Some(datetime::format_local_iso(
            now - chrono::Duration::minutes(90),
        ));
        store.save_capture(LOCAL_SOURCE_ID, &edited).await.unwrap();
        let data = store.load_workspace().await.unwrap();
        let loaded = data
            .captures
            .iter()
            .find(|c| c.id == "cap-ts-1")
            .expect("reloaded");
        assert_eq!(loaded.created_at, edited.created_at);
        assert_eq!(loaded.created_label, "1 hr ago");
    }

    #[tokio::test]
    async fn overdue_and_due_labels_evaluated_dynamically_on_load() {
        let store = mem_store().await;
        let now = datetime::now_local();
        let past = datetime::format_local_iso(
            (now.date() - chrono::Duration::days(1))
                .and_hms_opt(12, 0, 0)
                .unwrap(),
        );
        let future = datetime::format_local_iso(
            (now.date() + chrono::Duration::days(1))
                .and_hms_opt(12, 0, 0)
                .unwrap(),
        );
        store
            .save_task(
                LOCAL_SOURCE_ID,
                &sample_task(
                    "task-past-due",
                    "Past due task",
                    ServiceTaskStatus::Upcoming,
                    Some(past.clone()),
                ),
            )
            .await
            .unwrap();
        store
            .save_task(
                LOCAL_SOURCE_ID,
                &sample_task(
                    "task-future",
                    "Future task",
                    ServiceTaskStatus::Upcoming,
                    Some(future.clone()),
                ),
            )
            .await
            .unwrap();

        let data = store.load_workspace().await.unwrap();
        let past_task = data
            .tasks
            .iter()
            .find(|t| t.id == "task-past-due")
            .expect("past");
        assert_eq!(past_task.status, ServiceTaskStatus::Overdue);
        assert_eq!(past_task.due_at.as_deref(), Some(past.as_str()));
        assert!(past_task.due_label.starts_with("Yesterday "));
        let future_task = data
            .tasks
            .iter()
            .find(|t| t.id == "task-future")
            .expect("future");
        assert_eq!(future_task.status, ServiceTaskStatus::Upcoming);
        assert!(future_task.due_label.starts_with("Tomorrow "));

        // Completing keeps the structured due_at; the label stays relative and
        // the status no longer flips to Overdue.
        store
            .set_task_status(
                LOCAL_SOURCE_ID,
                "task-past-due",
                ServiceTaskStatus::Completed,
            )
            .await
            .unwrap();
        let data = store.load_workspace().await.unwrap();
        let done = data
            .tasks
            .iter()
            .find(|t| t.id == "task-past-due")
            .expect("done");
        assert_eq!(done.status, ServiceTaskStatus::Completed);
        assert_eq!(done.due_at.as_deref(), Some(past.as_str()));
        assert!(done.due_label.starts_with("Yesterday "));
    }

    #[tokio::test]
    async fn delete_task_is_quiet_locally_and_queues_mcp_outbox() {
        let store = mem_store().await;
        assert!(store.delete_task(LOCAL_SOURCE_ID, "task-1").await.unwrap());
        assert!(!store.delete_task(LOCAL_SOURCE_ID, "task-1").await.unwrap());
        assert!(
            store
                .database()
                .get_task(LOCAL_SOURCE_ID, "task-1")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .database()
                .list_pending_changes(LOCAL_SOURCE_ID)
                .await
                .unwrap()
                .is_empty()
        );

        let mcp = open_mcp_source(&store, "desk").await;
        store
            .save_task(
                &mcp,
                &sample_task("task-mcp-1", "MCP todo", ServiceTaskStatus::Upcoming, None),
            )
            .await
            .unwrap();
        assert!(store.delete_task(&mcp, "task-mcp-1").await.unwrap());
        let outbox = store.database().list_pending_changes(&mcp).await.unwrap();
        assert!(outbox.iter().any(|c| c.kind == "task-delete"));
        assert!(
            store
                .database()
                .list_pending_changes(LOCAL_SOURCE_ID)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn delete_collection_cascades_locally_and_queues_mcp_outbox() {
        let store = mem_store().await;
        let fresh = CollectionRecord {
            id: "col-del".to_owned(),
            name: "To delete".to_owned(),
            smart: false,
            rule: None,
            capture_ids: vec!["cap-note-1".to_owned()],
        };
        store
            .save_collection(LOCAL_SOURCE_ID, &fresh)
            .await
            .unwrap();
        assert!(
            store
                .delete_collection(LOCAL_SOURCE_ID, "col-del")
                .await
                .unwrap()
        );
        assert!(
            !store
                .delete_collection(LOCAL_SOURCE_ID, "col-del")
                .await
                .unwrap()
        );
        let data = store.load_workspace().await.unwrap();
        assert!(!data.collections.iter().any(|c| c.id == "col-del"));
        let note = data
            .captures
            .iter()
            .find(|c| c.id == "cap-note-1")
            .expect("cap-note-1");
        assert!(!note.collection_ids.contains(&"col-del".to_owned()));
        assert!(
            store
                .database()
                .list_pending_changes(LOCAL_SOURCE_ID)
                .await
                .unwrap()
                .is_empty()
        );

        let mcp = open_mcp_source(&store, "desk").await;
        let remote = CollectionRecord {
            id: "col-mcp-del".to_owned(),
            name: "MCP collection".to_owned(),
            smart: false,
            rule: None,
            capture_ids: Vec::new(),
        };
        store.save_collection(&mcp, &remote).await.unwrap();
        assert!(store.delete_collection(&mcp, "col-mcp-del").await.unwrap());
        let outbox = store.database().list_pending_changes(&mcp).await.unwrap();
        assert!(outbox.iter().any(|c| c.kind == "collection-delete"));
        assert!(
            store
                .database()
                .list_pending_changes(LOCAL_SOURCE_ID)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn capture_update_persists_media_links_and_prunes_relations() {
        let store = mem_store().await;
        let before = store
            .load_workspace()
            .await
            .unwrap()
            .captures
            .iter()
            .find(|c| c.id == "cap-shot-1")
            .expect("cap-shot-1 seeded")
            .clone();
        assert!(!before.related_ids.is_empty());
        assert!(before.image_asset.is_some());

        let updated = CaptureRecord {
            id: "cap-shot-1".to_owned(),
            kind: ServiceCaptureKind::Screenshot,
            title: "Edited shot".to_owned(),
            summary: "revised summary".to_owned(),
            body: "edited body".to_owned(),
            audio_duration: Some("00:30".to_owned()),
            image_caption: None,
            image_asset: None,
            audio_path: None,
            transcript: None,
            ai_status: crate::services::DEFAULT_AI_STATUS.to_owned(),
            ai_discarded_image: false,
            tags: Vec::new(),
            links: vec![ExtractedLinkRecord {
                url: "https://example.com/new".to_owned(),
                title: "New link".to_owned(),
                domain: "example.com".to_owned(),
            }],
            collection_ids: vec!["col-manual-1".to_owned()],
            related_ids: Vec::new(),
            created_label: "edited".to_owned(),
            created_at: None,
            deleted_at: None,
        };
        store.save_capture(LOCAL_SOURCE_ID, &updated).await.unwrap();

        let after = store
            .load_workspace()
            .await
            .unwrap()
            .captures
            .iter()
            .find(|c| c.id == "cap-shot-1")
            .expect("cap-shot-1 survives the update")
            .clone();
        assert_eq!(after.title, "Edited shot");
        assert_eq!(after.audio_duration.as_deref(), Some("00:30"));
        assert_eq!(after.image_caption, None);
        assert_eq!(after.image_asset, None);
        assert_eq!(after.links.len(), 1);
        assert_eq!(after.links[0].url, "https://example.com/new");
        assert!(after.related_ids.is_empty());
        assert_eq!(after.collection_ids, vec!["col-manual-1".to_owned()]);

        // The collection side must agree with the pruned membership.
        let collections = store.load_workspace().await.unwrap().collections;
        for col in &collections {
            if col.id == "col-manual-1" {
                assert!(col.capture_ids.contains(&"cap-shot-1".to_owned()));
            } else {
                assert!(!col.capture_ids.contains(&"cap-shot-1".to_owned()));
            }
        }
    }

    #[tokio::test]
    async fn save_capture_rolls_back_atomically_when_insert_fails() {
        let store = mem_store().await;
        let before = store
            .load_workspace()
            .await
            .unwrap()
            .captures
            .iter()
            .find(|c| c.id == "cap-shot-1")
            .expect("cap-shot-1 seeded")
            .title
            .clone();

        // `capture_id` is a global primary key: saving the seeded id into an
        // MCP source must fail on the capture INSERT inside the transaction.
        let mcp = open_mcp_source(&store, "desk").await;
        let clash = CaptureRecord {
            collection_ids: vec!["col-manual-1".to_owned()],
            ..sample_capture("cap-shot-1", ServiceCaptureKind::Note, "Cross-source clash")
        };
        assert!(store.save_capture(&mcp, &clash).await.is_err());

        // Rollback: nothing was written for the MCP source…
        assert!(
            store
                .database()
                .get_capture(&mcp, "cap-shot-1")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .database()
                .list_pending_changes(&mcp)
                .await
                .unwrap()
                .is_empty()
        );
        // …and the seeded local row is untouched.
        let local = store
            .database()
            .get_capture(LOCAL_SOURCE_ID, "cap-shot-1")
            .await
            .unwrap()
            .expect("local row survives rollback");
        assert_eq!(local.title, before);
    }

    #[tokio::test]
    async fn capture_tags_persist_normalized_and_replace_on_update() {
        let store = mem_store().await;
        let base = store
            .load_workspace()
            .await
            .unwrap()
            .captures
            .into_iter()
            .find(|capture| capture.id == "cap-shot-1")
            .expect("cap-shot-1 seeded");
        assert!(base.tags.is_empty(), "seeded samples start untagged");

        let tagged = CaptureRecord {
            tags: vec![
                "#Design".to_owned(),
                " studio ".to_owned(),
                "design".to_owned(),
                String::new(),
            ],
            ..base.clone()
        };
        store.save_capture(LOCAL_SOURCE_ID, &tagged).await.unwrap();
        let saved = store
            .load_workspace()
            .await
            .unwrap()
            .captures
            .into_iter()
            .find(|capture| capture.id == "cap-shot-1")
            .expect("capture survives save");
        assert_eq!(
            saved.tags,
            vec!["design".to_owned(), "studio".to_owned()],
            "tags round-trip through SQLite, normalized on write"
        );

        // A later save replaces the tag set instead of merging into it.
        let retagged = CaptureRecord {
            tags: vec!["office".to_owned()],
            ..saved.clone()
        };
        store
            .save_capture(LOCAL_SOURCE_ID, &retagged)
            .await
            .unwrap();
        let updated = store
            .load_workspace()
            .await
            .unwrap()
            .captures
            .into_iter()
            .find(|capture| capture.id == "cap-shot-1")
            .expect("capture survives update");
        assert_eq!(updated.tags, vec!["office".to_owned()]);

        // The snapshot JSON export keeps the tags through a round trip.
        let snapshot = store.snapshot().await.unwrap();
        let json = snapshot.to_json().unwrap();
        let parsed = WorkspaceSnapshot::from_json(&json).unwrap();
        assert_eq!(parsed, snapshot, "tags survive the JSON round trip");
    }

    fn demo_event(event_id: &str, location: &str) -> NewEvent {
        NewEvent {
            event_id: event_id.to_owned(),
            source_id: LOCAL_SOURCE_ID.to_owned(),
            title: format!("Sample {event_id}"),
            time_label: "Today 13:00".to_owned(),
            location: location.to_owned(),
            remote_id: None,
            sync_state: SYNC_STATE_LOCAL_ONLY.to_owned(),
            remote_updated_at: None,
            raw_payload_json: None,
        }
    }

    #[tokio::test]
    async fn delete_event_removes_a_single_local_event_and_stays_quiet() {
        let store = mem_store().await;
        store
            .database()
            .insert_event(&demo_event("evt-user-1", "Office"))
            .await
            .expect("insert");
        assert!(
            store
                .delete_event(LOCAL_SOURCE_ID, "evt-user-1")
                .await
                .unwrap()
        );
        assert!(
            !store
                .delete_event(LOCAL_SOURCE_ID, "evt-user-1")
                .await
                .unwrap()
        );
        assert!(store.load_workspace().await.unwrap().events.is_empty());
        // Local deletes stay quiet: no pending changes, no outbox entries.
        assert!(
            store
                .database()
                .list_pending_changes(LOCAL_SOURCE_ID)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn migration_0005_drops_seeded_demo_events_but_keeps_user_events() {
        let path = std::env::temp_dir().join(format!(
            "essencia-mig005-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("wall clock")
                .subsec_nanos(),
        ));
        {
            // A "pre-0005" database: demo-shaped seeded events (evt-1 ..
            // evt-6 with `(sample)` locations) plus one user-created event.
            let store = SpaceStore::open(StoreOpenMode::File(path.clone()))
                .await
                .expect("open A");
            store
                .database()
                .insert_event(&demo_event("evt-1", "Desk (sample)"))
                .await
                .expect("evt-1");
            store
                .database()
                .insert_event(&demo_event("evt-2", "Online (sample)"))
                .await
                .expect("evt-2");
            store
                .database()
                .insert_event(&demo_event("evt-3", "Studio (sample)"))
                .await
                .expect("evt-3");
            store
                .database()
                .insert_event(&demo_event("evt-user", "Studio"))
                .await
                .expect("user event");
            // Pretend the database predates migration 0005: removing its
            // bookkeeping row makes the next open re-run that migration.
            sqlx::query("DELETE FROM _sqlx_migrations WHERE version = 5")
                .execute(store.database().pool())
                .await
                .expect("reset migration bookkeeping");
        }
        // Reopening runs the embedded migration set: 0005 drops only the
        // seeded demo events, the user event survives.
        let store = SpaceStore::open(StoreOpenMode::File(path.clone()))
            .await
            .expect("open B applies migration 0005");
        let data = store.load_workspace().await.unwrap();
        assert_eq!(data.events.len(), 1, "only the user event survives");
        assert_eq!(data.events[0].id, "evt-user");
        std::fs::remove_file(&path).expect("temp db cleanup");
    }

    #[tokio::test]
    async fn trash_hides_capture_and_linked_task_and_restore_brings_both_back() {
        let store = mem_store().await;
        store.load_workspace().await.unwrap();
        store
            .save_capture(
                LOCAL_SOURCE_ID,
                &sample_capture("cap-tr1", ServiceCaptureKind::Voice, "quorandex notes"),
            )
            .await
            .unwrap();
        let mut task = sample_task(
            "task-tr1",
            "quorandex follow-up",
            ServiceTaskStatus::Upcoming,
            None,
        );
        task.capture_id = Some("cap-tr1".to_owned());
        store.save_task(LOCAL_SOURCE_ID, &task).await.unwrap();

        assert!(
            store
                .trash_capture(LOCAL_SOURCE_ID, "cap-tr1")
                .await
                .unwrap()
        );
        let data = store.load_workspace().await.unwrap();
        assert!(
            !data.captures.iter().any(|c| c.id == "cap-tr1"),
            "trashed capture leaves the active list"
        );
        assert!(
            !data.tasks.iter().any(|t| t.id == "task-tr1"),
            "linked task hidden while its capture is trashed"
        );
        assert_eq!(data.trashed_captures.len(), 1);
        assert_eq!(data.trashed_captures[0].id, "cap-tr1");
        assert!(data.trashed_captures[0].deleted_at.is_some());
        let hits = store
            .search(LOCAL_SOURCE_ID, "quorandex", 10)
            .await
            .unwrap();
        assert!(
            hits.capture_ids.is_empty() && hits.task_ids.is_empty(),
            "trashed capture and its linked task leave search"
        );

        assert!(
            store
                .restore_capture(LOCAL_SOURCE_ID, "cap-tr1")
                .await
                .unwrap()
        );
        let data = store.load_workspace().await.unwrap();
        assert!(data.captures.iter().any(|c| c.id == "cap-tr1"));
        assert!(data.tasks.iter().any(|t| t.id == "task-tr1"));
        assert!(data.trashed_captures.is_empty());
        let hits = store
            .search(LOCAL_SOURCE_ID, "quorandex", 10)
            .await
            .unwrap();
        assert!(hits.capture_ids.contains(&"cap-tr1".to_owned()));
        assert!(hits.task_ids.contains(&"task-tr1".to_owned()));
        assert!(
            !store
                .trash_capture(LOCAL_SOURCE_ID, "cap-missing")
                .await
                .unwrap(),
            "trashing an unknown capture is a no-op"
        );
    }

    #[tokio::test]
    async fn permanently_delete_capture_removes_linked_task_and_media_file() {
        let store = mem_store().await;
        store.load_workspace().await.unwrap();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock after epoch")
            .subsec_nanos();
        let wav_path =
            std::env::temp_dir().join(format!("oe-trash-wav-{}-{nanos}.wav", std::process::id()));
        std::fs::write(&wav_path, b"RIFF....WAVEfmt ").expect("write fake wav");

        let mut capture = sample_capture("cap-pg1", ServiceCaptureKind::Voice, "quorandex audio");
        capture.audio_path = Some(wav_path.display().to_string());
        store.save_capture(LOCAL_SOURCE_ID, &capture).await.unwrap();
        let mut task = sample_task(
            "task-pg1",
            "quorandex follow-up",
            ServiceTaskStatus::Upcoming,
            None,
        );
        task.capture_id = Some("cap-pg1".to_owned());
        store.save_task(LOCAL_SOURCE_ID, &task).await.unwrap();

        assert!(
            store
                .permanently_delete_capture(LOCAL_SOURCE_ID, "cap-pg1")
                .await
                .unwrap(),
            "permanent delete removes the capture"
        );
        assert!(!wav_path.exists(), "on-disk WAV media file removed");
        let data = store.load_workspace().await.unwrap();
        assert!(
            !data.captures.iter().any(|c| c.id == "cap-pg1"),
            "capture row gone"
        );
        assert!(
            !data.tasks.iter().any(|t| t.id == "task-pg1"),
            "linked task gone"
        );
        assert!(data.trashed_captures.is_empty());
        assert!(
            !store
                .permanently_delete_capture(LOCAL_SOURCE_ID, "cap-pg1")
                .await
                .unwrap(),
            "second permanent delete is a no-op"
        );
    }

    #[tokio::test]
    async fn expired_trash_auto_purges_on_load_and_empty_trash_purges_all() {
        let store = mem_store().await;
        store.load_workspace().await.unwrap();
        for id in ["cap-x1", "cap-x2"] {
            store
                .save_capture(
                    LOCAL_SOURCE_ID,
                    &sample_capture(id, ServiceCaptureKind::Note, "quorandex x"),
                )
                .await
                .unwrap();
        }
        // Fresh Trash stamp vs. one far older than the 30-day retention.
        assert!(
            store
                .trash_capture(LOCAL_SOURCE_ID, "cap-x1")
                .await
                .unwrap()
        );
        assert!(
            store
                .database()
                .trash_capture(LOCAL_SOURCE_ID, "cap-x2", "2020-01-02T08:00:00")
                .await
                .unwrap()
        );
        let cutoff = datetime::format_local_iso(datetime::now_local() - chrono::Duration::days(30));
        assert_eq!(
            store.purge_expired_trash(&cutoff).await.unwrap(),
            1,
            "only the expired capture purges"
        );
        // load_workspace auto-purges expired trash before lists read.
        let data = store.load_workspace().await.unwrap();
        assert!(!data.captures.iter().any(|c| c.id == "cap-x2"));
        assert_eq!(
            data.trashed_captures
                .iter()
                .map(|c| c.id.clone())
                .collect::<Vec<_>>(),
            vec!["cap-x1"],
            "fresh trashed capture survives the auto-purge"
        );
        assert_eq!(store.empty_trash(LOCAL_SOURCE_ID).await.unwrap(), 1);
        let data = store.load_workspace().await.unwrap();
        assert!(data.trashed_captures.is_empty());
        assert!(!data.captures.iter().any(|c| c.id == "cap-x1"));
    }

    #[tokio::test]
    async fn update_capture_content_edits_title_body_and_search() {
        let store = mem_store().await;
        store.load_workspace().await.unwrap();
        let mut capture = sample_capture("cap-ed1", ServiceCaptureKind::Note, "quorandex draft");
        capture.body = "quorandex prose".to_owned();
        store.save_capture(LOCAL_SOURCE_ID, &capture).await.unwrap();

        assert!(
            store
                .update_capture_content(
                    LOCAL_SOURCE_ID,
                    "cap-ed1",
                    "zephuroline edit",
                    "edited body text"
                )
                .await
                .unwrap(),
            "inline edit updates the row"
        );
        assert!(
            !store
                .update_capture_content(LOCAL_SOURCE_ID, "cap-ghost", "x", "y")
                .await
                .unwrap(),
            "editing an unknown capture is a no-op"
        );
        let data = store.load_workspace().await.unwrap();
        let record = data
            .captures
            .iter()
            .find(|c| c.id == "cap-ed1")
            .expect("edited capture present");
        assert_eq!(record.title, "zephuroline edit");
        assert_eq!(record.body, "edited body text");
        let hits = store
            .search(LOCAL_SOURCE_ID, "quorandex", 10)
            .await
            .unwrap();
        assert!(
            hits.capture_ids.is_empty(),
            "FTS rebuilt: pre-edit words no longer match"
        );
        let hits = store
            .search(LOCAL_SOURCE_ID, "zephuroline", 10)
            .await
            .unwrap();
        assert_eq!(hits.capture_ids, vec!["cap-ed1".to_owned()]);
    }

    #[tokio::test]
    async fn hotkey_binding_table_round_trips_through_settings() {
        let store = SpaceStore::open(StoreOpenMode::InMemory).await.unwrap();
        // Unset settings rows read as the empty string (defaults live in
        // the app layer's lenient decoder).
        let prefs = store.load_preferences().await.unwrap();
        assert_eq!(prefs.hotkeys, "");
        let encoded = "essential=ctrl+space|long_voice=ctrl+shift+r|paste=ctrl+v|search=ctrl+j|sidebar=ctrl+b|settings=alt+f12";
        store.save_hotkeys(encoded).await.unwrap();
        assert_eq!(store.load_preferences().await.unwrap().hotkeys, encoded);
        // Re-saving replaces the row rather than appending duplicates.
        store.save_hotkeys("essential=ctrl+n").await.unwrap();
        assert_eq!(
            store.load_preferences().await.unwrap().hotkeys,
            "essential=ctrl+n"
        );
    }

    #[tokio::test]
    async fn global_hotkey_binding_table_round_trips_through_settings() {
        let store = SpaceStore::open(StoreOpenMode::InMemory).await.unwrap();
        // Unset settings rows read as the empty string; the app layer's
        // lenient decoder turns that into the Super+Alt+E/R/K defaults.
        let prefs = store.load_preferences().await.unwrap();
        assert_eq!(prefs.global_hotkeys, "");
        let encoded = "capture=super+alt+e|voice=super+alt+r|search=super+alt+k";
        store.save_global_hotkeys(encoded).await.unwrap();
        assert_eq!(
            store.load_preferences().await.unwrap().global_hotkeys,
            encoded
        );
        // Re-saving replaces the row rather than appending duplicates, and
        // the in-app hotkey row is untouched.
        store
            .save_global_hotkeys("capture=super+shift+e|voice=super+alt+r|search=super+alt+k")
            .await
            .unwrap();
        let prefs = store.load_preferences().await.unwrap();
        assert_eq!(
            prefs.global_hotkeys,
            "capture=super+shift+e|voice=super+alt+r|search=super+alt+k"
        );
        assert_eq!(prefs.hotkeys, "");
    }

    // -- Phase B1 / D5: peer-sync dual write ---------------------------------

    use crate::database::queries::SyncEventLogRow;
    use crate::services::core::crypto::VaultKey;
    use crate::services::core::ids::DeviceId;
    use crate::services::core::sync::{EntityKind, Op};
    /// Rebuild a core `SyncEvent` from a `sync_events` log row so tests can
    /// open sealed payloads exactly like a peer would.
    fn sync_event_from_row(row: &SyncEventLogRow) -> SyncEvent {
        SyncEvent {
            event_id: EntityId::parse(&row.event_id).expect("event id is a UUID"),
            // Stored-kind mapping: the prefs singleton rides as
            // `collection` under migration 0008's frozen CHECK.
            entity_kind: if row.entity_id == crate::services::core::domain::SYNC_PREFS_ENTITY_ID {
                EntityKind::SyncPrefs
            } else {
                match row.entity_kind.as_str() {
                    "capture" => EntityKind::Capture,
                    "task" => EntityKind::Task,
                    "event" => EntityKind::SpaceEvent,
                    "collection" => EntityKind::Collection,
                    "sync_prefs" => EntityKind::SyncPrefs,
                    other => panic!("unknown entity kind: {other}"),
                }
            },
            entity_id: row.entity_id.clone(),
            op: Op::parse(&row.op).expect("op is upsert/delete"),
            hlc: Hlc::decode(&row.hlc).expect("hlc decodes"),
            ai_hlc: row.ai_hlc.as_deref().map(Hlc::decode).transpose().unwrap(),
            ai_device: row
                .ai_device
                .as_deref()
                .map(DeviceId::parse)
                .transpose()
                .unwrap(),
            device_id: DeviceId::parse(&row.device_id).expect("device id parses"),
            payload: serde_json::from_str(&row.payload_json).expect("sealed envelope JSON"),
            created_at: row.created_at.clone(),
        }
    }

    async fn dual_store() -> SpaceStore {
        SpaceStore::open_with(
            StoreOpenMode::InMemory,
            Arc::new(MemorySyncSecretStore::new()),
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn local_uuid_capture_seals_event_openable_by_vault_key() {
        let store = dual_store().await;
        let uuid = EntityId::new();
        let member = EntityId::new();
        let mut record = sample_capture(uuid.as_str(), ServiceCaptureKind::Voice, "Voice idea");
        record.audio_path = Some("/tmp/must-not-travel.wav".to_owned());
        record.audio_duration = Some("0:12".to_owned());
        record.transcript = Some("hello transcript".to_owned());
        record.tags = vec!["ideas".to_owned()];
        record.collection_ids = vec!["col-manual-1".to_owned(), member.as_str().to_owned()];
        record.links = vec![ExtractedLinkRecord {
            url: "https://example.com/x".to_owned(),
            title: "Example".to_owned(),
            domain: "example.com".to_owned(),
        }];
        store.save_capture(LOCAL_SOURCE_ID, &record).await.unwrap();

        let rows = store
            .database()
            .list_sync_events(0, None, 32)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1, "exactly one dual-write event");
        let row = &rows[0];
        assert_eq!(row.entity_kind, "capture");
        assert_eq!(row.entity_id, uuid.as_str());
        assert_eq!(row.op, "upsert");

        let event = sync_event_from_row(row);
        assert_eq!(event.entity_kind, EntityKind::Capture);
        assert_eq!(event.op, Op::Upsert);
        assert_eq!(
            event.device_id,
            store.sync.identity_snapshot().device_id().clone()
        );
        assert!(
            event.ai_hlc.is_some() && event.ai_device.is_some(),
            "ADR-0005 header stamps"
        );

        let opened = event
            .open::<Capture>(store.sync.identity_snapshot().vault())
            .expect("payload opens with the store vault key");
        assert!(opened.audio_path.is_none(), "audio_path stripped per D9");
        assert_eq!(opened.audio_duration.as_deref(), Some("0:12"));
        assert_eq!(opened.transcript.as_deref(), Some("hello transcript"));
        assert_eq!(opened.links[0].domain, "example.com");
        assert_eq!(opened.collection_ids, vec![member]);
        assert_eq!(opened.stamp.hlc, Hlc::decode(&row.hlc).unwrap());
        assert_eq!(
            opened.stamp.device.as_str(),
            store.sync.identity_snapshot().device_id().as_str()
        );
        assert!(!opened.stamp.deleted);

        // A foreign vault must not open the envelope.
        assert!(event.open::<Capture>(&VaultKey::generate()).is_err());

        // The row itself carries the stamp triple, and vault_meta persisted
        // the clock position + device registration.
        let pool = store.database().pool();
        let row_hlc: String = sqlx::query_scalar("SELECT hlc FROM captures WHERE capture_id = ?")
            .bind(uuid.as_str())
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(row_hlc, row.hlc);
        let row_device: String =
            sqlx::query_scalar("SELECT origin_device FROM captures WHERE capture_id = ?")
                .bind(uuid.as_str())
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(
            row_device,
            store.sync.identity_snapshot().device_id().as_str()
        );
        assert_eq!(
            store
                .database()
                .get_vault_meta(META_LAST_HLC)
                .await
                .unwrap()
                .as_deref(),
            Some(row.hlc.as_str())
        );
        assert_eq!(
            store
                .database()
                .get_vault_meta(META_DEVICE_ID)
                .await
                .unwrap()
                .as_deref(),
            Some(store.sync.identity_snapshot().device_id().as_str())
        );
    }

    #[tokio::test]
    async fn d9_dual_write_seals_only_hashes_and_preserves_sample_image_keys() {
        use crate::services::core::crypto::content_hash;

        let blob_root = unique_temp_db_path("d9-blobs");
        let store = SpaceStore::open_with_blobs(
            StoreOpenMode::InMemory,
            Arc::new(MemorySyncSecretStore::new()),
            Arc::new(BlobStore::new(blob_root.clone())),
        )
        .await
        .unwrap();

        // Real local media files on this device.
        let media_dir = unique_temp_db_path("d9-media");
        std::fs::create_dir_all(&media_dir).unwrap();
        let audio_file = media_dir.join("voice-memo.wav");
        let image_file = media_dir.join("screenshot.png");
        std::fs::write(&audio_file, b"d9 audio bytes").unwrap();
        std::fs::write(&image_file, b"d9 image bytes").unwrap();
        let audio_hash = content_hash(b"d9 audio bytes");
        let image_hash = content_hash(b"d9 image bytes");

        let uuid = EntityId::new();
        let mut record = sample_capture(uuid.as_str(), ServiceCaptureKind::Voice, "D9 voice");
        record.audio_path = Some(audio_file.display().to_string());
        record.image_asset = Some(image_file.display().to_string());
        store.save_capture(LOCAL_SOURCE_ID, &record).await.unwrap();

        // SQLite persists the audio hash (and the wire image hash).
        let row = store
            .database()
            .get_capture(LOCAL_SOURCE_ID, uuid.as_str())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.audio_asset.as_deref(), Some(audio_hash.as_str()));
        assert_eq!(row.image_asset.as_deref(), Some(image_hash.as_str()));
        assert_eq!(
            row.audio_path.as_deref(),
            Some(audio_file.to_string_lossy().as_ref()),
            "the local audio_path stays device-private in SQLite"
        );

        // Both blobs landed in the content-addressed store.
        assert_eq!(
            store.blob_store().verify_and_read(&audio_hash).unwrap(),
            b"d9 audio bytes"
        );
        assert_eq!(
            store.blob_store().verify_and_read(&image_hash).unwrap(),
            b"d9 image bytes"
        );

        // The sealed payload carries ONLY hashes: zero local paths anywhere.
        let rows = store
            .database()
            .list_sync_events(0, None, 16)
            .await
            .unwrap();
        let opened = sync_event_from_row(&rows[0])
            .open::<Capture>(store.sync.identity_snapshot().vault())
            .unwrap();
        assert_eq!(opened.audio_asset.as_deref(), Some(audio_hash.as_str()));
        assert_eq!(opened.image_asset.as_deref(), Some(image_hash.as_str()));
        assert!(opened.audio_path.is_none(), "audio_path stripped per D9");
        let wire_json = serde_json::to_string(&opened).unwrap();
        assert!(!wire_json.contains(&audio_file.display().to_string()));
        assert!(!wire_json.contains(&image_file.display().to_string()));
        assert!(!wire_json.contains(&media_dir.display().to_string()));

        // Read resolution: the image hash resolves to the local blob path,
        // the existing local audio file keeps serving as audio_path.
        let data = store.load_workspace().await.unwrap();
        let loaded = data
            .captures
            .iter()
            .find(|c| c.id == uuid.as_str())
            .expect("d9 capture loads");
        assert_eq!(
            loaded.audio_path.as_deref(),
            Some(audio_file.to_string_lossy().as_ref())
        );
        assert_eq!(
            loaded.image_asset.as_deref(),
            store.blob_store().get_path(&image_hash).unwrap().to_str()
        );

        // Sample image keys are not files and not hashes: preserved verbatim.
        let sample_uuid = EntityId::new();
        let mut sample = sample_capture(
            sample_uuid.as_str(),
            ServiceCaptureKind::Screenshot,
            "D9 sample shot",
        );
        sample.image_asset = Some("desk_blueprint".to_owned());
        store.save_capture(LOCAL_SOURCE_ID, &sample).await.unwrap();
        let rows = store
            .database()
            .list_sync_events(0, None, 16)
            .await
            .unwrap();
        let opened_sample = rows
            .iter()
            .map(sync_event_from_row)
            .find(|event| event.entity_id == sample_uuid.as_str())
            .unwrap()
            .open::<Capture>(store.sync.identity_snapshot().vault())
            .unwrap();
        assert_eq!(
            opened_sample.image_asset.as_deref(),
            Some("desk_blueprint"),
            "sample keys ride the wire unchanged"
        );
        assert_eq!(opened_sample.audio_asset, None);
        let data = store.load_workspace().await.unwrap();
        let loaded_sample = data
            .captures
            .iter()
            .find(|c| c.id == sample_uuid.as_str())
            .expect("sample capture loads");
        assert_eq!(loaded_sample.image_asset.as_deref(), Some("desk_blueprint"));

        let _ = std::fs::remove_dir_all(&media_dir);
        let _ = std::fs::remove_dir_all(&blob_root);
    }

    #[tokio::test]
    async fn task_save_status_change_and_collection_round_trip() {
        let store = dual_store().await;
        let task_uuid = EntityId::new();
        let mut task = sample_task(
            task_uuid.as_str(),
            "Ship demo",
            ServiceTaskStatus::Upcoming,
            Some("2026-01-02T08:00:00".to_owned()),
        );
        task.capture_id = Some("cap-note-1".to_owned()); // sample ref: travels as None
        store.save_task(LOCAL_SOURCE_ID, &task).await.unwrap();

        assert!(
            store
                .set_task_status(
                    LOCAL_SOURCE_ID,
                    task_uuid.as_str(),
                    ServiceTaskStatus::Completed
                )
                .await
                .unwrap()
        );

        let rows = store
            .database()
            .list_sync_events(0, None, 32)
            .await
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .all(|r| r.entity_kind == "task" && r.op == "upsert")
        );

        let first = sync_event_from_row(&rows[0])
            .open::<Task>(store.sync.identity_snapshot().vault())
            .unwrap();
        assert_eq!(first.id, task_uuid);
        assert_eq!(first.status, TaskStatus::Upcoming);
        assert_eq!(first.due_at.as_deref(), Some("2026-01-02T08:00:00"));
        assert_eq!(first.due_label, "tomorrow");
        assert_eq!(
            first.capture_id, None,
            "non-UUID capture ref stripped from payload"
        );
        assert!(
            rows[0].ai_hlc.is_none() && rows[0].ai_device.is_none(),
            "task events carry no AI header"
        );

        let second = sync_event_from_row(&rows[1])
            .open::<Task>(store.sync.identity_snapshot().vault())
            .unwrap();
        assert_eq!(second.status, TaskStatus::Completed);
        assert_eq!(second.title, "Ship demo");

        let col_uuid = EntityId::new();
        store
            .save_collection(
                LOCAL_SOURCE_ID,
                &CollectionRecord {
                    id: col_uuid.as_str().to_owned(),
                    name: "Reading list".to_owned(),
                    smart: false,
                    rule: None,
                    capture_ids: vec![],
                },
            )
            .await
            .unwrap();
        let rows = store
            .database()
            .list_sync_events(rows[1].seq, None, 32)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].entity_kind, "collection");
        let collection = sync_event_from_row(&rows[0])
            .open::<Collection>(store.sync.identity_snapshot().vault())
            .unwrap();
        assert_eq!(collection.id, col_uuid);
        assert_eq!(collection.name, "Reading list");
        assert_eq!(collection.kind, CollectionKind::Manual);
        assert_eq!(collection.rule, None);
    }

    #[tokio::test]
    async fn trash_restore_and_edit_emit_upsert_events() {
        let store = dual_store().await;
        let uuid = EntityId::new();
        store
            .save_capture(
                LOCAL_SOURCE_ID,
                &sample_capture(uuid.as_str(), ServiceCaptureKind::Note, "Original"),
            )
            .await
            .unwrap();

        assert!(
            store
                .trash_capture(LOCAL_SOURCE_ID, uuid.as_str())
                .await
                .unwrap()
        );
        let rows = store
            .database()
            .list_sync_events(1, None, 32)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].op, "upsert",
            "Trash is a soft hide, never a delete op"
        );
        let trashed = sync_event_from_row(&rows[0])
            .open::<Capture>(store.sync.identity_snapshot().vault())
            .unwrap();
        assert!(trashed.trashed_at.is_some(), "trashed_at rides the payload");
        assert!(!trashed.stamp.deleted);

        assert!(
            store
                .restore_capture(LOCAL_SOURCE_ID, uuid.as_str())
                .await
                .unwrap()
        );
        let rows = store
            .database()
            .list_sync_events(2, None, 32)
            .await
            .unwrap();
        let restored = sync_event_from_row(&rows[0])
            .open::<Capture>(store.sync.identity_snapshot().vault())
            .unwrap();
        assert_eq!(restored.trashed_at, None);

        assert!(
            store
                .update_capture_content(
                    LOCAL_SOURCE_ID,
                    uuid.as_str(),
                    "Edited title",
                    "Edited body"
                )
                .await
                .unwrap()
        );
        let rows = store
            .database()
            .list_sync_events(3, None, 32)
            .await
            .unwrap();
        let edited = sync_event_from_row(&rows[0])
            .open::<Capture>(store.sync.identity_snapshot().vault())
            .unwrap();
        assert_eq!(edited.title, "Edited title");
        assert_eq!(edited.body, "Edited body");

        // Every event got a fresh event id (seal mints a new UUIDv7).
        let all = store
            .database()
            .list_sync_events(0, None, 64)
            .await
            .unwrap();
        let ids: std::collections::HashSet<&str> =
            all.iter().map(|r| r.event_id.as_str()).collect();
        assert_eq!(ids.len(), 4, "four mutations, four unique event ids");

        // Trashing a missing UUID capture is a no-op: no stamp, no event.
        assert!(
            !store
                .trash_capture(LOCAL_SOURCE_ID, EntityId::new().as_str())
                .await
                .unwrap()
        );
        assert_eq!(store.database().count_sync_events().await.unwrap(), 4);
    }

    #[tokio::test]
    async fn hlc_is_monotonic_and_resumes_across_reopen() {
        let path = unique_temp_db_path("sync-hlc");
        let secrets = Arc::new(MemorySyncSecretStore::new());
        let store = SpaceStore::open_with(StoreOpenMode::File(path.clone()), secrets.clone())
            .await
            .unwrap();
        let capture_uuid = EntityId::new();
        let task_uuid = EntityId::new();
        store
            .save_capture(
                LOCAL_SOURCE_ID,
                &sample_capture(capture_uuid.as_str(), ServiceCaptureKind::Note, "First"),
            )
            .await
            .unwrap();
        store
            .save_task(
                LOCAL_SOURCE_ID,
                &sample_task(
                    task_uuid.as_str(),
                    "First task",
                    ServiceTaskStatus::Upcoming,
                    None,
                ),
            )
            .await
            .unwrap();
        let first_rows = store
            .database()
            .list_sync_events(0, None, 32)
            .await
            .unwrap();
        assert_eq!(first_rows.len(), 2);
        assert!(
            first_rows[0].hlc < first_rows[1].hlc,
            "HLC encoding is strictly sortable"
        );
        let device = store.sync.identity_snapshot().device_id().clone();
        store.close().await;

        let reopened = SpaceStore::open_with(StoreOpenMode::File(path.clone()), secrets.clone())
            .await
            .unwrap();
        assert_eq!(
            reopened.sync.identity_snapshot().device_id(),
            &device,
            "identity survives reopen"
        );
        let collection_uuid = EntityId::new();
        reopened
            .save_collection(
                LOCAL_SOURCE_ID,
                &CollectionRecord {
                    id: collection_uuid.as_str().to_owned(),
                    name: "Resumed".to_owned(),
                    smart: false,
                    rule: None,
                    capture_ids: vec![],
                },
            )
            .await
            .unwrap();
        let rows = reopened
            .database()
            .list_sync_events(0, None, 32)
            .await
            .unwrap();
        assert_eq!(rows.len(), 3, "the log persists across reopen");
        assert!(
            rows[2].hlc > first_rows[1].hlc,
            "clock resumes strictly past the persisted HLC"
        );
        reopened.close().await;
        cleanup_db_files(&path);
    }

    #[tokio::test]
    async fn sample_ids_and_mcp_rows_never_queue_sync_events() {
        let store = dual_store().await;

        // Sample/mock ids are not UUIDs: none of the dual-write paths fires.
        store
            .save_capture(
                LOCAL_SOURCE_ID,
                &sample_capture("cap-legacy-1", ServiceCaptureKind::Note, "Sample"),
            )
            .await
            .unwrap();
        store
            .save_task(
                LOCAL_SOURCE_ID,
                &sample_task(
                    "task-legacy-1",
                    "Sample task",
                    ServiceTaskStatus::Upcoming,
                    None,
                ),
            )
            .await
            .unwrap();
        store
            .save_collection(
                LOCAL_SOURCE_ID,
                &CollectionRecord {
                    id: "col-legacy-1".to_owned(),
                    name: "Sample collection".to_owned(),
                    smart: false,
                    rule: None,
                    capture_ids: vec![],
                },
            )
            .await
            .unwrap();
        assert!(
            store
                .trash_capture(LOCAL_SOURCE_ID, "cap-legacy-1")
                .await
                .unwrap()
        );
        assert!(
            store
                .restore_capture(LOCAL_SOURCE_ID, "cap-legacy-1")
                .await
                .unwrap()
        );
        assert!(
            store
                .update_capture_content(LOCAL_SOURCE_ID, "cap-legacy-1", "Sample edit", "body")
                .await
                .unwrap()
        );
        assert_eq!(
            store.database().count_sync_events().await.unwrap(),
            0,
            "sample-id mutations stay out of the sync log"
        );

        // A UUID row on an MCP source must not touch the sync log either, and
        // the MCP pending_changes machinery keeps working exactly as before.
        let mcp = open_mcp_source(&store, "b1-profile").await;
        store
            .save_capture(
                &mcp,
                &sample_capture(
                    EntityId::new().as_str(),
                    ServiceCaptureKind::Note,
                    "Remote row",
                ),
            )
            .await
            .unwrap();
        assert_eq!(
            store.database().count_sync_events().await.unwrap(),
            0,
            "non-local sources never dual-write"
        );
        let pending = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM pending_changes WHERE source_id = ?",
        )
        .bind(&mcp)
        .fetch_one(store.database().pool())
        .await
        .unwrap();
        assert_eq!(pending, 1, "MCP outbox entry still queued");
        let sync_state: String =
            sqlx::query_scalar("SELECT sync_state FROM captures WHERE source_id = ?")
                .bind(&mcp)
                .fetch_one(store.database().pool())
                .await
                .unwrap();
        assert_eq!(sync_state, SYNC_STATE_PENDING_PUSH);
        // The local sample rows stayed quiet (sync_state local_only, hlc NULL).
        let hlc: Option<String> =
            sqlx::query_scalar("SELECT hlc FROM captures WHERE capture_id = ?")
                .bind("cap-legacy-1")
                .fetch_one(store.database().pool())
                .await
                .unwrap();
        assert_eq!(hlc, None, "skipped rows carry no stamp");
    }
}
