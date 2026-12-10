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
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::database::queries::{DbCapture, NewCapture, NewCollection, NewLink, NewTask, SyncMeta};
use crate::database::{Database, DbError, SYNC_STATE_LOCAL_ONLY, SYNC_STATE_PENDING_PUSH};
pub use crate::database::{DbError as StoreError, LOCAL_SOURCE_ID};
use crate::integrations::mock;
use crate::platform::default_db_path;

use super::ai::AiConfig;
use super::ai_supervisor::ManagedAiConfig;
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

/// Async persistence facade over [`Database`] for the local workspace.
#[derive(Debug, Clone)]
pub struct SpaceStore {
    db: Database,
}

impl SpaceStore {
    /// Open a store in the given mode and seed brand-new databases once.
    pub async fn open(mode: StoreOpenMode) -> Result<Self, DbError> {
        let db = match mode {
            StoreOpenMode::DefaultFile => Database::connect_file(default_db_path()).await?,
            StoreOpenMode::File(path) => Database::connect_file(path).await?,
            StoreOpenMode::InMemory => Database::connect_in_memory().await?,
        };
        let store = Self { db };
        store.ensure_seeded().await?;
        Ok(store)
    }

    /// The underlying database (for lower-level inspection in tests).
    pub fn database(&self) -> &Database {
        &self.db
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

        let to_record = |db_capture: DbCapture| CaptureRecord {
            id: db_capture.capture_id.clone(),
            kind: capture_kind_from_label(&db_capture.kind),
            title: db_capture.title,
            summary: db_capture.summary,
            body: db_capture.body,
            audio_duration: db_capture.audio_duration,
            image_caption: db_capture.image_caption,
            image_asset: db_capture.image_asset,
            audio_path: db_capture.audio_path,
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
        let capture = new_capture(source_id, record, sync_state);
        // Pre-read outside the transaction: the in-memory pool has a single
        // connection, so a pool read inside an open tx would deadlock.
        let existing = self.db.get_capture(source_id, &record.id).await?;
        let mut tx = self.db.pool().begin().await?;
        if let Some(existing) = existing {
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
        tx.commit().await?;
        self.record_outbox(source_id, "capture-save", &format!("capture {}", record.id))
            .await
    }

    /// Delete a capture within `source_id`; queues an outbox entry only for
    /// non-local sources.
    pub async fn delete_capture(&self, source_id: &str, capture_id: &str) -> Result<bool, DbError> {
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

    /// Move one capture to Trash: stamps `deleted_at` with the current local
    /// time, which hides it and every task linked to it from active lists
    /// and search until [`Self::restore_capture`] or a permanent purge.
    pub async fn trash_capture(&self, source_id: &str, capture_id: &str) -> Result<bool, DbError> {
        let stamp = datetime::format_local_iso(datetime::now_local());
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

    /// Permanently delete one capture (trashed or active): removes linked
    /// tasks and the capture row in the database, then drops the capture's
    /// on-disk WAV media file when it exists.
    pub async fn permanently_delete_capture(
        &self,
        source_id: &str,
        capture_id: &str,
    ) -> Result<bool, DbError> {
        let existing = self.db.get_capture(source_id, capture_id).await?;
        let deleted = self
            .db
            .permanently_delete_capture(source_id, capture_id)
            .await?;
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

    /// Insert-or-update a task in `source_id`, honoring the quiet outbox rule.
    pub async fn save_task(&self, source_id: &str, record: &TaskRecord) -> Result<(), DbError> {
        let sync_state = outbox_sync_state(source_id);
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
    /// non-local sources (the quiet local-only rule).
    pub async fn delete_task(&self, source_id: &str, task_id: &str) -> Result<bool, DbError> {
        let deleted = self.db.delete_task(source_id, task_id).await?;
        if deleted {
            self.record_outbox(source_id, "task-delete", &format!("task {task_id}"))
                .await?;
        }
        Ok(deleted)
    }

    /// Delete an event within `source_id`; queues an outbox entry only for
    /// non-local sources (the quiet local-only rule).
    pub async fn delete_event(&self, source_id: &str, event_id: &str) -> Result<bool, DbError> {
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
    /// update share one transaction.
    pub async fn toggle_collection_membership(
        &self,
        source_id: &str,
        collection_id: &str,
        capture_id: &str,
    ) -> Result<bool, DbError> {
        let mut tx = self.db.pool().begin().await?;
        let present = sqlx::query_scalar::<_, i64>(MEMBERSHIP_EXISTS_SQL)
            .bind(collection_id)
            .bind(capture_id)
            .fetch_one(&mut *tx)
            .await?
            > 0;
        let changed = if present {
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
        tx.commit().await?;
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

    /// Persist all five Local AI settings rows; an unset `whisper-cli` path
    /// is stored as the empty string and reads back as `None`.
    pub async fn save_ai_config(&self, config: &AiConfig) -> Result<(), DbError> {
        self.db
            .set_setting(SETTING_AI_LLM_BASE_URL, &config.llm_base_url)
            .await?;
        self.db
            .set_setting(SETTING_AI_LLM_MODEL, &config.llm_model)
            .await?;
        self.db
            .set_setting(SETTING_AI_WHISPER_BASE_URL, &config.whisper_base_url)
            .await?;
        self.db
            .set_setting(SETTING_AI_WHISPER_MODEL, &config.whisper_model)
            .await?;
        self.db
            .set_setting(
                SETTING_AI_WHISPER_CLI_PATH,
                config.whisper_cli_path.as_deref().unwrap_or(""),
            )
            .await
    }

    /// Persist the eight managed-AI settings rows (Milestone C2 + Custom
    /// LLM). Unset custom paths are stored as the empty string and read
    /// back as `None`; the keep-warm flag persists as `"1"` / `"0"`.
    pub async fn save_managed_ai_config(&self, config: &ManagedAiConfig) -> Result<(), DbError> {
        self.db
            .set_setting(SETTING_AI_RUNTIME_MODE, config.mode.id())
            .await?;
        self.db
            .set_setting(SETTING_AI_PRESET, config.preset.id())
            .await?;
        self.db
            .set_setting(SETTING_AI_COMPUTE_TARGET, config.compute_target.id())
            .await?;
        self.db
            .set_setting(
                SETTING_AI_KEEP_WARM,
                if config.keep_warm { "1" } else { "0" },
            )
            .await?;
        self.db
            .set_setting(
                SETTING_AI_LLAMA_BIN,
                config.custom_llama_bin.as_deref().unwrap_or(""),
            )
            .await?;
        self.db
            .set_setting(
                SETTING_AI_WHISPER_BIN,
                config.custom_whisper_bin.as_deref().unwrap_or(""),
            )
            .await?;
        self.db
            .set_setting(
                SETTING_AI_CUSTOM_LLM_MODEL,
                config.custom_llm_model.as_deref().unwrap_or(""),
            )
            .await?;
        self.db
            .set_setting(
                SETTING_AI_CUSTOM_MMPROJ_MODEL,
                config.custom_mmproj_model.as_deref().unwrap_or(""),
            )
            .await?;
        self.db
            .set_setting(
                SETTING_AI_CUSTOM_WHISPER_MODEL,
                config.custom_whisper_model.as_deref().unwrap_or(""),
            )
            .await
    }

    /// Read persisted preferences, falling back to Phase 4 defaults.
    pub async fn load_preferences(&self) -> Result<WorkspacePreferences, DbError> {
        let defaults = WorkspacePreferences::default();
        Ok(WorkspacePreferences {
            theme: self
                .db
                .get_setting(SETTING_THEME)
                .await?
                .unwrap_or(defaults.theme),
            extra_dark: self.db.get_setting(SETTING_EXTRA_DARK).await?.as_deref() == Some("1"),
            sidebar_mode: self
                .db
                .get_setting(SETTING_SIDEBAR_MODE)
                .await?
                .unwrap_or(defaults.sidebar_mode),
            reduced_motion: self
                .db
                .get_setting(SETTING_REDUCED_MOTION)
                .await?
                .as_deref()
                == Some("1"),
            clipboard_suggest_enabled: self
                .db
                .get_setting(SETTING_CLIPBOARD_SUGGEST)
                .await?
                .is_none_or(|value| value != "0"),
            hotkeys: self
                .db
                .get_setting(SETTING_HOTKEYS)
                .await?
                .unwrap_or(defaults.hotkeys),
            global_hotkeys: self
                .db
                .get_setting(SETTING_GLOBAL_HOTKEYS)
                .await?
                .unwrap_or(defaults.global_hotkeys),
            ai_llm_base_url: self
                .db
                .get_setting(SETTING_AI_LLM_BASE_URL)
                .await?
                .unwrap_or(defaults.ai_llm_base_url),
            ai_llm_model: self
                .db
                .get_setting(SETTING_AI_LLM_MODEL)
                .await?
                .unwrap_or(defaults.ai_llm_model),
            ai_whisper_base_url: self
                .db
                .get_setting(SETTING_AI_WHISPER_BASE_URL)
                .await?
                .unwrap_or(defaults.ai_whisper_base_url),
            ai_whisper_model: self
                .db
                .get_setting(SETTING_AI_WHISPER_MODEL)
                .await?
                .unwrap_or(defaults.ai_whisper_model),
            ai_whisper_cli_path: self
                .db
                .get_setting(SETTING_AI_WHISPER_CLI_PATH)
                .await?
                .filter(|value| !value.is_empty()),
            ai_runtime_mode: self
                .db
                .get_setting(SETTING_AI_RUNTIME_MODE)
                .await?
                .unwrap_or(defaults.ai_runtime_mode),
            ai_preset: self
                .db
                .get_setting(SETTING_AI_PRESET)
                .await?
                .unwrap_or(defaults.ai_preset),
            ai_compute_target: self
                .db
                .get_setting(SETTING_AI_COMPUTE_TARGET)
                .await?
                .unwrap_or(defaults.ai_compute_target),
            ai_keep_warm: self.db.get_setting(SETTING_AI_KEEP_WARM).await?.as_deref() == Some("1"),
            ai_llama_bin: self
                .db
                .get_setting(SETTING_AI_LLAMA_BIN)
                .await?
                .filter(|value| !value.is_empty()),
            ai_whisper_bin: self
                .db
                .get_setting(SETTING_AI_WHISPER_BIN)
                .await?
                .filter(|value| !value.is_empty()),
            ai_custom_llm_model: self
                .db
                .get_setting(SETTING_AI_CUSTOM_LLM_MODEL)
                .await?
                .filter(|value| !value.is_empty()),
            ai_custom_mmproj_model: self
                .db
                .get_setting(SETTING_AI_CUSTOM_MMPROJ_MODEL)
                .await?
                .filter(|value| !value.is_empty()),
            ai_custom_whisper_model: self
                .db
                .get_setting(SETTING_AI_CUSTOM_WHISPER_MODEL)
                .await?
                .filter(|value| !value.is_empty()),
        })
    }

    /// Delete all local workspace rows but keep the seeded flag, so a
    /// reopened store never re-seeds the synthetic workspace.
    pub async fn clear_workspace(&self) -> Result<(), DbError> {
        self.db.clear_source_data(LOCAL_SOURCE_ID).await?;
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
            "open-essential-store-test-{label}-{}-{}-{}",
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
            "open-essential-mig005-{}-{}",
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
}
