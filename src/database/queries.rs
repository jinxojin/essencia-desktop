//! Typed persistence records and source-scoped CRUD for every entity table.
//!
//! All operations take an explicit `source_id`, so a local workspace and any
//! future MCP workspace (`mcp:<profile_id>`) never see each other's rows.
//! Generic MCP metadata (`remote_id`, `sync_state`, `remote_updated_at`,
//! `raw_payload_json`) is preserved verbatim on every entity. Queries are
//! runtime `sqlx::query` / `sqlx::query_as`-free (manual row decoding) because
//! there is no compile-time `DATABASE_URL`.
//!
//! No `iced`, `ui`, `app`, `services`, or `integrations` imports.

use super::{AI_STATUS_IDLE, Database, DbError, SYNC_STATE_LOCAL_ONLY};
use sqlx::Row;
use sqlx::sqlite::{SqliteConnection, SqlitePool, SqliteRow, SqliteTransaction};

// ---------------------------------------------------------------------------
// Workspace sources
// ---------------------------------------------------------------------------

/// A workspace source row (`workspace_sources`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSource {
    /// Stable source identifier, e.g. `"local"` or `"mcp:profile-1"`.
    pub source_id: String,
    /// Human-readable label.
    pub label: String,
    /// Source kind: `"local"` or `"mcp"`.
    pub kind: String,
    /// MCP profile identifier, if this is an MCP source.
    pub profile_id: Option<String>,
    /// `true` when this source is the active workspace source.
    pub active: bool,
    /// Creation timestamp (SQLite `datetime('now')`).
    pub created_at: String,
}

impl WorkspaceSource {
    /// The always-present local source descriptor.
    pub fn for_local() -> Self {
        Self {
            source_id: super::LOCAL_SOURCE_ID.to_owned(),
            label: "Local workspace".to_owned(),
            kind: "local".to_owned(),
            profile_id: None,
            active: true,
            created_at: String::new(),
        }
    }

    /// Descriptor for a future MCP workspace source.
    pub fn for_mcp(profile_id: &str, label: &str) -> Self {
        Self {
            source_id: format!("mcp:{profile_id}"),
            label: label.to_owned(),
            kind: "mcp".to_owned(),
            profile_id: Some(profile_id.to_owned()),
            active: false,
            created_at: String::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Captures
// ---------------------------------------------------------------------------

/// A link extracted from a capture (`capture_links`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbLink {
    /// Link URL.
    pub url: String,
    /// Link title.
    pub title: String,
    /// Host domain.
    pub domain: String,
}

/// New link to attach to a capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewLink {
    /// Link URL.
    pub url: String,
    /// Link title.
    pub title: String,
    /// Host domain.
    pub domain: String,
}

impl NewLink {
    /// A link with empty title/domain placeholders.
    pub fn new(url: &str) -> Self {
        Self {
            url: url.to_owned(),
            title: String::new(),
            domain: String::new(),
        }
    }
}

/// MCP sync metadata applied to one capture row by
/// [`Database::set_capture_sync_meta`].
#[derive(Debug, Clone, Copy)]
pub struct SyncMeta<'a> {
    /// Generic sync state (see `crate::database` constants).
    pub sync_state: &'a str,
    /// Remote identifier on an MCP source.
    pub remote_id: Option<&'a str>,
    /// Remote revision timestamp.
    pub remote_updated_at: Option<&'a str>,
    /// Lossless remote payload JSON.
    pub raw_payload_json: Option<&'a str>,
}

/// Fields for inserting a capture; defaults mirror local-first semantics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCapture {
    /// Stable capture identifier.
    pub capture_id: String,
    /// Owning workspace source.
    pub source_id: String,
    /// Capture kind (`note`/`voice`/`screenshot`/`web`).
    pub kind: String,
    /// Display title.
    pub title: String,
    /// Short summary line.
    pub summary: String,
    /// Full body text.
    pub body: String,
    /// Voice duration label.
    pub audio_duration: Option<String>,
    /// Screenshot caption.
    pub image_caption: Option<String>,
    /// Image asset key.
    pub image_asset: Option<String>,
    /// Disk path of recorded audio media (`None` until a recording exists).
    pub audio_path: Option<String>,
    /// ASR/vision transcript text (`None` until a pipeline produces one).
    pub transcript: Option<String>,
    /// AI pipeline status label (defaults to `idle`, see `AI_STATUS_IDLE`).
    pub ai_status: String,
    /// `true` when an AI pass discarded its image input.
    pub ai_discarded_image: bool,
    /// Human-readable creation label.
    pub created_label: String,
    /// Remote identifier on an MCP source.
    pub remote_id: Option<String>,
    /// Generic sync state (see `crate::database` constants).
    pub sync_state: String,
    /// Remote revision timestamp.
    pub remote_updated_at: Option<String>,
    /// Lossless remote payload JSON.
    pub raw_payload_json: Option<String>,
    /// Structured creation timestamp (`YYYY-MM-DDTHH:MM:SS`, floating local).
    pub created_at: Option<String>,
    /// Extracted links.
    pub links: Vec<NewLink>,
    /// Related capture identifiers.
    pub related_ids: Vec<String>,
    /// Normalized tag labels (see `normalize_tags`).
    pub tags: Vec<String>,
}

impl NewCapture {
    /// Minimal capture: local sync state, empty text fields.
    pub fn new(capture_id: &str, source_id: &str, kind: &str, title: &str) -> Self {
        Self {
            capture_id: capture_id.to_owned(),
            source_id: source_id.to_owned(),
            kind: kind.to_owned(),
            title: title.to_owned(),
            summary: String::new(),
            body: String::new(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            audio_path: None,
            transcript: None,
            ai_status: AI_STATUS_IDLE.to_owned(),
            ai_discarded_image: false,
            created_label: String::new(),
            created_at: None,
            remote_id: None,
            sync_state: SYNC_STATE_LOCAL_ONLY.to_owned(),
            remote_updated_at: None,
            raw_payload_json: None,
            links: Vec::new(),
            related_ids: Vec::new(),
            tags: Vec::new(),
        }
    }
}

/// A capture read back from the database, links and relations included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbCapture {
    /// Stable capture identifier.
    pub capture_id: String,
    /// Owning workspace source.
    pub source_id: String,
    /// Capture kind.
    pub kind: String,
    /// Display title.
    pub title: String,
    /// Short summary line.
    pub summary: String,
    /// Full body text.
    pub body: String,
    /// Voice duration label.
    pub audio_duration: Option<String>,
    /// Screenshot caption.
    pub image_caption: Option<String>,
    /// Image asset key.
    pub image_asset: Option<String>,
    /// Disk path of recorded audio media (`None` until a recording exists).
    pub audio_path: Option<String>,
    /// BLAKE3 content hash of the audio blob (D9, migration 0008). This is
    /// the only audio locator that travels in sealed sync payloads; the
    /// local `audio_path` stays device-private.
    pub audio_asset: Option<String>,
    /// ASR/vision transcript text (`None` until a pipeline produces one).
    pub transcript: Option<String>,
    /// AI pipeline status label (defaults to `idle`, see `AI_STATUS_IDLE`).
    pub ai_status: String,
    /// `true` when an AI pass discarded its image input.
    pub ai_discarded_image: bool,
    /// Human-readable creation label.
    pub created_label: String,
    /// Remote identifier on an MCP source.
    pub remote_id: Option<String>,
    /// Generic sync state.
    pub sync_state: String,
    /// Remote revision timestamp.
    pub remote_updated_at: Option<String>,
    /// Lossless remote payload JSON.
    pub raw_payload_json: Option<String>,
    /// Structured creation timestamp (`YYYY-MM-DDTHH:MM:SS`, floating local).
    pub created_at: Option<String>,
    /// Soft-delete timestamp (`YYYY-MM-DDTHH:MM:SS`, floating local);
    /// `None` while the capture is active, `Some` once moved to Trash.
    pub deleted_at: Option<String>,
    /// Extracted links, ordered by position.
    pub links: Vec<DbLink>,
    /// Related capture identifiers.
    pub related_ids: Vec<String>,
    /// Normalized tag labels, insertion-ordered.
    pub tags: Vec<String>,
}

// ---------------------------------------------------------------------------
// Tasks / events / collections
// ---------------------------------------------------------------------------

/// Fields for inserting a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTask {
    /// Stable task identifier.
    pub task_id: String,
    /// Owning workspace source.
    pub source_id: String,
    /// Task title.
    pub title: String,
    /// Due label.
    pub due_label: String,
    /// Status (`upcoming`/`overdue`/`completed`).
    pub status: String,
    /// Capture tied to the task.
    pub capture_id: Option<String>,
    /// Remote identifier on an MCP source.
    pub remote_id: Option<String>,
    /// Generic sync state.
    pub sync_state: String,
    /// Remote revision timestamp.
    pub remote_updated_at: Option<String>,
    /// Lossless remote payload JSON.
    pub raw_payload_json: Option<String>,
    /// Structured due timestamp (`YYYY-MM-DDTHH:MM:SS`, floating local).
    pub due_at: Option<String>,
}

impl NewTask {
    /// Minimal upcoming task with local sync state.
    pub fn new(task_id: &str, source_id: &str, title: &str) -> Self {
        Self {
            task_id: task_id.to_owned(),
            source_id: source_id.to_owned(),
            title: title.to_owned(),
            due_label: String::new(),
            status: "upcoming".to_owned(),
            capture_id: None,
            remote_id: None,
            sync_state: SYNC_STATE_LOCAL_ONLY.to_owned(),
            remote_updated_at: None,
            raw_payload_json: None,
            due_at: None,
        }
    }
}

/// A task row read back from the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbTask {
    /// Stable task identifier.
    pub task_id: String,
    /// Owning workspace source.
    pub source_id: String,
    /// Task title.
    pub title: String,
    /// Due label.
    pub due_label: String,
    /// Status.
    pub status: String,
    /// Capture tied to the task.
    pub capture_id: Option<String>,
    /// Remote identifier on an MCP source.
    pub remote_id: Option<String>,
    /// Generic sync state.
    pub sync_state: String,
    /// Remote revision timestamp.
    pub remote_updated_at: Option<String>,
    /// Lossless remote payload JSON.
    pub raw_payload_json: Option<String>,
    /// Structured due timestamp (`YYYY-MM-DDTHH:MM:SS`, floating local).
    pub due_at: Option<String>,
}

/// Fields for inserting an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvent {
    /// Stable event identifier.
    pub event_id: String,
    /// Owning workspace source.
    pub source_id: String,
    /// Event title.
    pub title: String,
    /// Time label.
    pub time_label: String,
    /// Location label.
    pub location: String,
    /// Remote identifier on an MCP source.
    pub remote_id: Option<String>,
    /// Generic sync state.
    pub sync_state: String,
    /// Remote revision timestamp.
    pub remote_updated_at: Option<String>,
    /// Lossless remote payload JSON.
    pub raw_payload_json: Option<String>,
}

impl NewEvent {
    /// Minimal event with local sync state.
    pub fn new(event_id: &str, source_id: &str, title: &str) -> Self {
        Self {
            event_id: event_id.to_owned(),
            source_id: source_id.to_owned(),
            title: title.to_owned(),
            time_label: String::new(),
            location: String::new(),
            remote_id: None,
            sync_state: SYNC_STATE_LOCAL_ONLY.to_owned(),
            remote_updated_at: None,
            raw_payload_json: None,
        }
    }
}

/// An event row read back from the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbEvent {
    /// Stable event identifier.
    pub event_id: String,
    /// Owning workspace source.
    pub source_id: String,
    /// Event title.
    pub title: String,
    /// Time label.
    pub time_label: String,
    /// Location label.
    pub location: String,
    /// Remote identifier on an MCP source.
    pub remote_id: Option<String>,
    /// Generic sync state.
    pub sync_state: String,
    /// Remote revision timestamp.
    pub remote_updated_at: Option<String>,
    /// Lossless remote payload JSON.
    pub raw_payload_json: Option<String>,
}

/// Fields for inserting a collection (with initial memberships).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCollection {
    /// Stable collection identifier.
    pub collection_id: String,
    /// Owning workspace source.
    pub source_id: String,
    /// Collection name.
    pub name: String,
    /// Kind (`manual`/`smart`).
    pub kind: String,
    /// Rule label for smart collections.
    pub rule: Option<String>,
    /// Remote identifier on an MCP source.
    pub remote_id: Option<String>,
    /// Generic sync state.
    pub sync_state: String,
    /// Remote revision timestamp.
    pub remote_updated_at: Option<String>,
    /// Lossless remote payload JSON.
    pub raw_payload_json: Option<String>,
    /// Initially assigned capture identifiers.
    pub capture_ids: Vec<String>,
}

impl NewCollection {
    /// Minimal manual collection with local sync state.
    pub fn new(collection_id: &str, source_id: &str, name: &str) -> Self {
        Self {
            collection_id: collection_id.to_owned(),
            source_id: source_id.to_owned(),
            name: name.to_owned(),
            kind: "manual".to_owned(),
            rule: None,
            remote_id: None,
            sync_state: SYNC_STATE_LOCAL_ONLY.to_owned(),
            remote_updated_at: None,
            raw_payload_json: None,
            capture_ids: Vec::new(),
        }
    }
}

/// A collection row read back from the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbCollection {
    /// Stable collection identifier.
    pub collection_id: String,
    /// Owning workspace source.
    pub source_id: String,
    /// Collection name.
    pub name: String,
    /// Kind (`manual`/`smart`).
    pub kind: String,
    /// Rule label for smart collections.
    pub rule: Option<String>,
    /// Remote identifier on an MCP source.
    pub remote_id: Option<String>,
    /// Generic sync state.
    pub sync_state: String,
    /// Remote revision timestamp.
    pub remote_updated_at: Option<String>,
    /// Lossless remote payload JSON.
    pub raw_payload_json: Option<String>,
    /// Assigned capture identifiers.
    pub capture_ids: Vec<String>,
}

// ---------------------------------------------------------------------------
// Row decoding helpers
// ---------------------------------------------------------------------------

const CAPTURE_SELECT_ONE: &str = "SELECT capture_id, source_id, kind, title, summary, body, \
     audio_duration, image_caption, image_asset, created_label, remote_id, sync_state, \
     remote_updated_at, raw_payload_json, created_at, audio_path, transcript, ai_status, \
     ai_discarded_image, deleted_at, audio_asset FROM captures WHERE source_id = ? AND capture_id = ?";
const CAPTURE_SELECT_BY_SOURCE: &str = "SELECT capture_id, source_id, kind, title, summary, body, \
     audio_duration, image_caption, image_asset, created_label, remote_id, sync_state, \
     remote_updated_at, raw_payload_json, created_at, audio_path, transcript, ai_status, \
     ai_discarded_image, deleted_at, audio_asset FROM captures WHERE source_id = ? AND deleted_at IS NULL AND deleted = 0 \
     ORDER BY rowid";
const CAPTURE_SELECT_TRASHED: &str = "SELECT capture_id, source_id, kind, title, summary, body, \
     audio_duration, image_caption, image_asset, created_label, remote_id, sync_state, \
     remote_updated_at, raw_payload_json, created_at, audio_path, transcript, ai_status, \
     ai_discarded_image, deleted_at, audio_asset FROM captures WHERE source_id = ? AND deleted_at IS NOT NULL AND deleted = 0 \
     ORDER BY deleted_at DESC, rowid";
const TASK_SELECT_ONE: &str = "SELECT task_id, source_id, title, due_label, status, capture_id, \
     remote_id, sync_state, remote_updated_at, raw_payload_json, due_at FROM tasks WHERE source_id = ? \
     AND task_id = ?";
const TASK_SELECT_BY_SOURCE: &str = "SELECT task_id, source_id, title, due_label, status, \
     capture_id, remote_id, sync_state, remote_updated_at, raw_payload_json, due_at FROM tasks \
     WHERE source_id = ? AND tasks.deleted = 0 \
     AND NOT EXISTS (SELECT 1 FROM captures c WHERE c.source_id = tasks.source_id \
     AND c.capture_id = tasks.capture_id \
     AND (c.deleted_at IS NOT NULL OR c.deleted = 1)) ORDER BY rowid";
const TASK_SELECT_ALL_BY_SOURCE: &str = "SELECT task_id, source_id, title, due_label, status, \
     capture_id, remote_id, sync_state, remote_updated_at, raw_payload_json, due_at FROM tasks \
     WHERE source_id = ? AND deleted = 0 ORDER BY rowid";
const TASK_SELECT_BY_SOURCE_STATUS: &str = "SELECT task_id, source_id, title, due_label, status, \
     capture_id, remote_id, sync_state, remote_updated_at, raw_payload_json, due_at FROM tasks \
     WHERE source_id = ? AND status = ? AND tasks.deleted = 0 \
     AND NOT EXISTS (SELECT 1 FROM captures c \
     WHERE c.source_id = tasks.source_id AND c.capture_id = tasks.capture_id \
     AND (c.deleted_at IS NOT NULL OR c.deleted = 1)) ORDER BY rowid";
const EVENT_SELECT_BY_SOURCE: &str = "SELECT event_id, source_id, title, time_label, location, \
     remote_id, sync_state, remote_updated_at, raw_payload_json FROM events WHERE source_id = ? AND deleted = 0 \
     ORDER BY rowid";
const COLLECTION_SELECT_BY_SOURCE: &str = "SELECT collection_id, source_id, name, kind, rule, \
     remote_id, sync_state, remote_updated_at, raw_payload_json FROM collections \
     WHERE source_id = ? AND deleted = 0 ORDER BY rowid";

fn get_str(row: &SqliteRow, col: &str) -> Result<String, DbError> {
    Ok(row.try_get::<String, _>(col)?)
}

fn get_opt_str(row: &SqliteRow, col: &str) -> Result<Option<String>, DbError> {
    Ok(row.try_get::<Option<String>, _>(col)?)
}

fn get_i64(row: &SqliteRow, col: &str) -> Result<i64, DbError> {
    Ok(row.try_get::<i64, _>(col)?)
}

fn get_bool(row: &SqliteRow, col: &str) -> Result<bool, DbError> {
    Ok(row.try_get::<bool, _>(col)?)
}

async fn links_for(pool: &SqlitePool, capture_id: &str) -> Result<Vec<DbLink>, DbError> {
    let rows = sqlx::query(
        "SELECT url, title, domain FROM capture_links WHERE capture_id = ? \
         ORDER BY position, url",
    )
    .bind(capture_id)
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(DbLink {
                url: get_str(row, "url")?,
                title: get_str(row, "title")?,
                domain: get_str(row, "domain")?,
            })
        })
        .collect()
}

async fn relations_for(pool: &SqlitePool, capture_id: &str) -> Result<Vec<String>, DbError> {
    let rows = sqlx::query(
        "SELECT related_capture_id FROM capture_relations WHERE capture_id = ? \
         ORDER BY related_capture_id",
    )
    .bind(capture_id)
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|row| get_str(row, "related_capture_id"))
        .collect()
}

async fn tags_for(pool: &SqlitePool, capture_id: &str) -> Result<Vec<String>, DbError> {
    let rows = sqlx::query("SELECT tag FROM capture_tags WHERE capture_id = ? ORDER BY rowid")
        .bind(capture_id)
        .fetch_all(pool)
        .await?;
    rows.iter().map(|row| get_str(row, "tag")).collect()
}

/// Maximum number of tags persisted per capture.
pub const MAX_CAPTURE_TAGS: usize = 12;

/// Canonicalize raw tag labels: trim, lowercase, strip a leading `#`,
/// drop empty labels, deduplicate preserving first-seen order, and cap at
/// [`MAX_CAPTURE_TAGS`] entries.
pub fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let label = tag.trim().trim_start_matches('#').trim().to_lowercase();
        if label.is_empty() {
            continue;
        }
        if seen.iter().any(|existing| existing == &label) {
            continue;
        }
        if out.len() >= MAX_CAPTURE_TAGS {
            break;
        }
        seen.push(label.clone());
        out.push(label);
    }
    out
}

/// Replace every tag row of one capture (inside an open transaction),
/// normalizing `tags` first so duplicate or empty labels never reach the
/// table.
pub(crate) async fn replace_tags_conn(
    conn: &mut SqliteConnection,
    capture_id: &str,
    tags: &[String],
) -> Result<(), DbError> {
    sqlx::query("DELETE FROM capture_tags WHERE capture_id = ?")
        .bind(capture_id)
        .execute(&mut *conn)
        .await?;
    for tag in normalize_tags(tags) {
        sqlx::query("INSERT OR IGNORE INTO capture_tags (capture_id, tag) VALUES (?, ?)")
            .bind(capture_id)
            .bind(tag)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

async fn capture_from_row(pool: &SqlitePool, row: &SqliteRow) -> Result<DbCapture, DbError> {
    let capture_id = get_str(row, "capture_id")?;
    Ok(DbCapture {
        capture_id: capture_id.clone(),
        source_id: get_str(row, "source_id")?,
        kind: get_str(row, "kind")?,
        title: get_str(row, "title")?,
        summary: get_str(row, "summary")?,
        body: get_str(row, "body")?,
        audio_duration: get_opt_str(row, "audio_duration")?,
        image_caption: get_opt_str(row, "image_caption")?,
        image_asset: get_opt_str(row, "image_asset")?,
        audio_path: get_opt_str(row, "audio_path")?,
        audio_asset: get_opt_str(row, "audio_asset")?,
        transcript: get_opt_str(row, "transcript")?,
        ai_status: get_str(row, "ai_status")?,
        ai_discarded_image: get_bool(row, "ai_discarded_image")?,
        created_label: get_str(row, "created_label")?,
        remote_id: get_opt_str(row, "remote_id")?,
        sync_state: get_str(row, "sync_state")?,
        remote_updated_at: get_opt_str(row, "remote_updated_at")?,
        raw_payload_json: get_opt_str(row, "raw_payload_json")?,
        created_at: get_opt_str(row, "created_at")?,
        deleted_at: get_opt_str(row, "deleted_at")?,
        links: links_for(pool, &capture_id).await?,
        related_ids: relations_for(pool, &capture_id).await?,
        tags: tags_for(pool, &capture_id).await?,
    })
}

// ---------------------------------------------------------------------------
// Sync primitives (Phase B1 / D5) — primitive Rust types only, no
// `essencia_core` imports in this layer (ADR-0008 boundary).
// ---------------------------------------------------------------------------

/// `vault_meta` key holding the last HLC this device emitted or observed.
/// Value is the 24-char sortable HLC encoding; mirrors the mobile engine's
/// `META_LAST_HLC` so a shared DB upgrade path stays compatible.
pub const META_LAST_HLC: &str = "hlc.last";
/// `vault_meta` key holding this device's 16-hex id.
pub const META_DEVICE_ID: &str = "device_id";

/// Fields for appending one sealed event to the `sync_events` log.
/// `payload_json` is the serialized `SealedEnvelope` — the same JSON shape
/// mobile's `append_event` writes, so the log is byte-compatible with the
/// wire format. `entity_kind`/`op` carry the wire values (`capture`… and
/// `upsert`/`delete`); `hlc`/`ai_hlc` carry the 24-char encodings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSyncEvent {
    /// Unique event id (UUIDv7 text); the idempotency key on peers.
    pub event_id: String,
    /// Target table (`capture`/`task`/`event`/`collection`).
    pub entity_kind: String,
    /// Target row id (UUID text).
    pub entity_id: String,
    /// `upsert` or `delete`.
    pub op: String,
    /// User-group HLC encoding.
    pub hlc: String,
    /// AI-group HLC encoding (capture events only).
    pub ai_hlc: Option<String>,
    /// Device that produced the AI enrichment (capture events only).
    pub ai_device: Option<String>,
    /// Author device (16-hex).
    pub device_id: String,
    /// Serialized sealed envelope JSON.
    pub payload_json: String,
    /// Optional ISO display timestamp.
    pub created_at: Option<String>,
}

/// One `sync_events` log row read back with its monotonic `seq` cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncEventLogRow {
    /// Log sequence number (paging cursor).
    pub seq: i64,
    /// Unique event id (UUIDv7 text).
    pub event_id: String,
    /// Target table wire value.
    pub entity_kind: String,
    /// Target row id.
    pub entity_id: String,
    /// `upsert` or `delete`.
    pub op: String,
    /// User-group HLC encoding.
    pub hlc: String,
    /// AI-group HLC encoding (`None` when absent).
    pub ai_hlc: Option<String>,
    /// AI author device (`None` when absent).
    pub ai_device: Option<String>,
    /// Author device (16-hex).
    pub device_id: String,
    /// Serialized sealed envelope JSON.
    pub payload_json: String,
    /// Display timestamp (`None` when absent).
    pub created_at: Option<String>,
}

/// Sync stamp + tombstone status of one synced row, read raw (tombstones
/// included). List queries hide tombstones; apply/GC paths must still see
/// them so deletes stick. `None` stamp halves mean "never stamped";
/// `deleted` is the D8 tombstone flag from migration 0008.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityStamp {
    /// User-group HLC encoding (`None` when never stamped).
    pub hlc: Option<String>,
    /// Author device of the user stamp (`None` when never stamped).
    pub origin_device: Option<String>,
    /// AI-group HLC encoding (captures only; `None` = never enriched).
    pub ai_hlc: Option<String>,
    /// Device that produced the AI enrichment (captures only).
    pub ai_origin_device: Option<String>,
    /// `true` when the row is a tombstone stub (`deleted = 1`).
    pub deleted: bool,
}

/// Primitive write projection of a peer-authored capture (Phase B2/D6).
/// `audio_path` is deliberately absent: it is a device-local locator and a
/// peer write must never clobber it (mobile merge keeps the local value).
#[derive(Debug, Clone)]
pub struct PeerCaptureRow<'a> {
    /// Capture row id (UUID text).
    pub capture_id: &'a str,
    /// Kind SQL value.
    pub kind: &'a str,
    /// Display title (USER group).
    pub title: &'a str,
    /// AI summary (AI group).
    pub summary: &'a str,
    /// Body text (USER group).
    pub body: &'a str,
    /// Structured creation timestamp.
    pub created_at: Option<&'a str>,
    /// Voice duration label.
    pub audio_duration: Option<&'a str>,
    /// Vision caption (AI group).
    pub image_caption: Option<&'a str>,
    /// Synthetic image asset key.
    pub image_asset: Option<&'a str>,
    /// Audio blob content hash (D9).
    pub audio_asset: Option<&'a str>,
    /// ASR transcript (AI group).
    pub transcript: Option<&'a str>,
    /// AI pipeline status label (AI group).
    pub ai_status: &'a str,
    /// Whether the AI pass discarded its image input (AI group).
    pub ai_discarded_image: bool,
    /// Trash stamp (`deleted_at`).
    pub trashed_at: Option<&'a str>,
    /// Winning user-stamp HLC encoding.
    pub hlc: &'a str,
    /// Winning user-stamp device.
    pub origin_device: &'a str,
    /// Winning AI-stamp HLC encoding.
    pub ai_hlc: Option<&'a str>,
    /// Winning AI-stamp device.
    pub ai_origin_device: Option<&'a str>,
    /// Tombstone flag to persist.
    pub deleted: bool,
    /// Tag labels (replace-set semantics).
    pub tags: &'a [String],
    /// `(url, title, domain)` link rows (replace-set semantics).
    pub links: &'a [(String, String, String)],
    /// Collection ids to (re-)attach (UUID ids only).
    pub collection_ids: &'a [String],
}

/// AI-only field projection for D7 enrichment writes (ADR-0005 AI group).
#[derive(Debug, Clone)]
pub struct AiEnrichment<'a> {
    /// Summary line (AI group).
    pub summary: &'a str,
    /// Transcript (AI group).
    pub transcript: Option<&'a str>,
    /// Vision caption (AI group).
    pub image_caption: Option<&'a str>,
    /// Pipeline status label (AI group).
    pub ai_status: &'a str,
    /// Image-discarded flag (AI group).
    pub ai_discarded_image: bool,
    /// Fresh AI-stamp HLC encoding.
    pub ai_hlc: &'a str,
    /// Enriching device id.
    pub ai_origin_device: &'a str,
}

/// Peer projection of a `tasks` row write (Phase B2/D6).
#[derive(Debug, Clone)]
pub struct PeerTaskRow<'a> {
    /// Task row id (UUID text).
    pub task_id: &'a str,
    /// Title.
    pub title: &'a str,
    /// Due label.
    pub due_label: &'a str,
    /// Status SQL value.
    pub status: &'a str,
    /// Structured due timestamp.
    pub due_at: Option<&'a str>,
    /// Linked capture id (`None` drops the link).
    pub capture_id: Option<&'a str>,
    /// Header user-stamp HLC encoding.
    pub hlc: &'a str,
    /// Header user-stamp device.
    pub origin_device: &'a str,
    /// Tombstone flag to persist.
    pub deleted: bool,
}

/// Peer projection of an `events` row write (Phase B2/D6).
#[derive(Debug, Clone)]
pub struct PeerEventRow<'a> {
    /// Event row id (UUID text).
    pub event_id: &'a str,
    /// Title.
    pub title: &'a str,
    /// Human time label.
    pub time_label: &'a str,
    /// Location label.
    pub location: &'a str,
    /// Header user-stamp HLC encoding.
    pub hlc: &'a str,
    /// Header user-stamp device.
    pub origin_device: &'a str,
    /// Tombstone flag to persist.
    pub deleted: bool,
}

/// Peer projection of a `collections` row write (Phase B2/D6).
#[derive(Debug, Clone)]
pub struct PeerCollectionRow<'a> {
    /// Collection row id (UUID text).
    pub collection_id: &'a str,
    /// Name.
    pub name: &'a str,
    /// Kind SQL value (`manual`/`smart`).
    pub kind: &'a str,
    /// Smart-collection rule label.
    pub rule: Option<&'a str>,
    /// Header user-stamp HLC encoding.
    pub hlc: &'a str,
    /// Header user-stamp device.
    pub origin_device: &'a str,
    /// Tombstone flag to persist.
    pub deleted: bool,
}

/// Public half of one paired peer (`paired_devices` row, Phase B2/D6).
/// Carries only public material — never vault or transport secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedDeviceRow {
    /// Peer device id (16-hex).
    pub device_id: String,
    /// Human label.
    pub label: String,
    /// Iroh-style node id, if announced.
    pub node_id: Option<String>,
    /// Self-hosted mailbox URL, if configured.
    pub server_url: Option<String>,
}

/// `vault_meta` key prefix for per-peer sync cursors; mirrors mobile's
/// `essencia-transport::cursor::CURSOR_PREFIX` so cursors stay compatible.
pub const CURSOR_PREFIX: &str = "sync.cursor.";

/// Table + id column for one sync entity kind (`sync_events.entity_kind`).
pub const ENTITY_TABLES: &[(&str, (&str, &str))] = &[
    ("capture", ("captures", "capture_id")),
    ("task", ("tasks", "task_id")),
    ("event", ("events", "event_id")),
    ("collection", ("collections", "collection_id")),
];

/// Resolve one entity kind to its `(table, id column)` pair.
pub fn entity_table(kind: &str) -> Option<(&'static str, &'static str)> {
    ENTITY_TABLES
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, v)| *v)
}

// ---------------------------------------------------------------------------
// CRUD
// ---------------------------------------------------------------------------

/// Which entity row a sync-stamp write targets. Each variant maps to one
/// fixed SQL statement — table and id column are never runtime data.
enum SyncStampTarget {
    Capture,
    Task,
    Collection,
    Event,
}

impl SyncStampTarget {
    fn stamp_sql(self) -> &'static str {
        match self {
            Self::Capture => {
                "UPDATE captures SET hlc = ?, origin_device = ? WHERE source_id = ? AND capture_id = ?"
            }
            Self::Task => {
                "UPDATE tasks SET hlc = ?, origin_device = ? WHERE source_id = ? AND task_id = ?"
            }
            Self::Collection => {
                "UPDATE collections SET hlc = ?, origin_device = ? WHERE source_id = ? AND collection_id = ?"
            }
            Self::Event => {
                "UPDATE events SET hlc = ?, origin_device = ? WHERE source_id = ? AND event_id = ?"
            }
        }
    }
}

impl Database {
    // -- workspace sources ---------------------------------------------------

    /// Insert (or replace) a workspace source descriptor.
    pub async fn upsert_workspace_source(&self, source: &WorkspaceSource) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO workspace_sources (source_id, label, kind, profile_id, active) \
             VALUES (?, ?, ?, ?, ?) \
             ON CONFLICT(source_id) DO UPDATE SET label = excluded.label, \
             kind = excluded.kind, profile_id = excluded.profile_id",
        )
        .bind(&source.source_id)
        .bind(&source.label)
        .bind(&source.kind)
        .bind(source.profile_id.as_deref())
        .bind(source.active)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// All workspace sources, newest first.
    pub async fn list_workspace_sources(&self) -> Result<Vec<WorkspaceSource>, DbError> {
        let rows = sqlx::query(
            "SELECT source_id, label, kind, profile_id, active, created_at \
             FROM workspace_sources ORDER BY created_at, source_id",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(WorkspaceSource {
                    source_id: get_str(row, "source_id")?,
                    label: get_str(row, "label")?,
                    kind: get_str(row, "kind")?,
                    profile_id: get_opt_str(row, "profile_id")?,
                    active: get_bool(row, "active")?,
                    created_at: get_str(row, "created_at")?,
                })
            })
            .collect()
    }

    /// The active workspace source, if one is flagged.
    pub async fn active_workspace_source(&self) -> Result<Option<WorkspaceSource>, DbError> {
        let row = sqlx::query(
            "SELECT source_id, label, kind, profile_id, active, created_at \
             FROM workspace_sources WHERE active = 1 ORDER BY source_id LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else { return Ok(None) };
        Ok(Some(WorkspaceSource {
            source_id: get_str(&row, "source_id")?,
            label: get_str(&row, "label")?,
            kind: get_str(&row, "kind")?,
            profile_id: get_opt_str(&row, "profile_id")?,
            active: get_bool(&row, "active")?,
            created_at: get_str(&row, "created_at")?,
        }))
    }

    /// Make `source_id` the only active workspace source.
    pub async fn set_active_workspace_source(&self, source_id: &str) -> Result<bool, DbError> {
        let result = sqlx::query("UPDATE workspace_sources SET active = (source_id = ?)")
            .bind(source_id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    // -- captures ------------------------------------------------------------

    /// Insert a capture plus its links and relations in one transaction.
    pub async fn insert_capture(&self, capture: &NewCapture) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        self.insert_capture_tx(&mut tx, capture).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Insert capture row + links + relations inside an open transaction so
    /// multi-statement store writes (and seeding) commit or roll back as a unit.
    pub async fn insert_capture_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        capture: &NewCapture,
    ) -> Result<(), DbError> {
        let conn = tx.as_mut();
        sqlx::query(
            "INSERT INTO captures (capture_id, source_id, kind, title, summary, body, \
             audio_duration, image_caption, image_asset, created_label, remote_id, sync_state, \
             remote_updated_at, raw_payload_json, created_at, audio_path, transcript, ai_status, \
             ai_discarded_image) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&capture.capture_id)
        .bind(&capture.source_id)
        .bind(&capture.kind)
        .bind(&capture.title)
        .bind(&capture.summary)
        .bind(&capture.body)
        .bind(capture.audio_duration.as_deref())
        .bind(capture.image_caption.as_deref())
        .bind(capture.image_asset.as_deref())
        .bind(&capture.created_label)
        .bind(capture.remote_id.as_deref())
        .bind(&capture.sync_state)
        .bind(capture.remote_updated_at.as_deref())
        .bind(capture.raw_payload_json.as_deref())
        .bind(capture.created_at.as_deref())
        .bind(capture.audio_path.as_deref())
        .bind(capture.transcript.as_deref())
        .bind(&capture.ai_status)
        .bind(capture.ai_discarded_image)
        .execute(&mut *conn)
        .await?;
        for (position, link) in capture.links.iter().enumerate() {
            sqlx::query(
                "INSERT OR IGNORE INTO capture_links (capture_id, url, title, domain, position) \
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(&capture.capture_id)
            .bind(&link.url)
            .bind(&link.title)
            .bind(&link.domain)
            .bind(position as i64)
            .execute(&mut *conn)
            .await?;
        }
        for related in &capture.related_ids {
            sqlx::query("INSERT OR IGNORE INTO capture_relations (capture_id, related_capture_id) VALUES (?, ?)")
                .bind(&capture.capture_id)
                .bind(related)
                .execute(&mut *conn)
                .await?;
        }
        replace_tags_conn(conn, &capture.capture_id, &capture.tags).await?;
        // ADR-0109 Phase 1: rebuild the expanded FTS row once tags/links are
        // final, inside this same transaction (0009 dropped the triggers).
        self.refresh_capture_fts_tx(tx, &capture.capture_id).await?;
        Ok(())
    }

    /// Read one capture within `source_id`; `None` when absent or foreign-sourced.
    pub async fn get_capture(
        &self,
        source_id: &str,
        capture_id: &str,
    ) -> Result<Option<DbCapture>, DbError> {
        let row = sqlx::query(CAPTURE_SELECT_ONE)
            .bind(source_id)
            .bind(capture_id)
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else { return Ok(None) };
        Ok(Some(capture_from_row(&self.pool, &row).await?))
    }

    /// All captures in `source_id`, insertion-ordered.
    pub async fn list_captures(&self, source_id: &str) -> Result<Vec<DbCapture>, DbError> {
        let rows = sqlx::query(CAPTURE_SELECT_BY_SOURCE)
            .bind(source_id)
            .fetch_all(&self.pool)
            .await?;
        let mut captures = Vec::with_capacity(rows.len());
        for row in &rows {
            captures.push(capture_from_row(&self.pool, row).await?);
        }
        Ok(captures)
    }

    /// Update capture text; the expanded FTS row (ADR-0109 Phase 1) is
    /// rebuilt transactionally in the same commit.
    pub async fn update_capture(
        &self,
        source_id: &str,
        capture_id: &str,
        title: &str,
        summary: &str,
        body: &str,
    ) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query(
            "UPDATE captures SET title = ?, summary = ?, body = ? \
             WHERE source_id = ? AND capture_id = ?",
        )
        .bind(title)
        .bind(summary)
        .bind(body)
        .bind(source_id)
        .bind(capture_id)
        .execute(tx.as_mut())
        .await?;
        let changed = result.rows_affected() > 0;
        if changed {
            self.refresh_capture_fts_tx(&mut tx, capture_id).await?;
        }
        tx.commit().await?;
        Ok(changed)
    }

    /// Update capture text AND media fields (`audio_duration`,
    /// `image_caption`, `image_asset`) and replace the capture's links, all
    /// inside an open transaction. The expanded FTS row (ADR-0109 Phase 1)
    /// is rebuilt from the new state in the same transaction. Returns `false`
    /// when the row is absent or foreign.
    pub async fn update_capture_full_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        capture: &NewCapture,
    ) -> Result<bool, DbError> {
        let conn = tx.as_mut();
        let result = sqlx::query(
            "UPDATE captures SET title = ?, summary = ?, body = ?, audio_duration = ?, \
             image_caption = ?, image_asset = ?, audio_path = ?, transcript = ?, \
             ai_status = ?, ai_discarded_image = ? WHERE source_id = ? AND capture_id = ?",
        )
        .bind(&capture.title)
        .bind(&capture.summary)
        .bind(&capture.body)
        .bind(capture.audio_duration.as_deref())
        .bind(capture.image_caption.as_deref())
        .bind(capture.image_asset.as_deref())
        .bind(capture.audio_path.as_deref())
        .bind(capture.transcript.as_deref())
        .bind(&capture.ai_status)
        .bind(capture.ai_discarded_image)
        .bind(&capture.source_id)
        .bind(&capture.capture_id)
        .execute(&mut *conn)
        .await?;
        if result.rows_affected() == 0 {
            return Ok(false);
        }
        sqlx::query("DELETE FROM capture_links WHERE capture_id = ?")
            .bind(&capture.capture_id)
            .execute(&mut *conn)
            .await?;
        for (position, link) in capture.links.iter().enumerate() {
            sqlx::query(
                "INSERT OR IGNORE INTO capture_links (capture_id, url, title, domain, position) \
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(&capture.capture_id)
            .bind(&link.url)
            .bind(&link.title)
            .bind(&link.domain)
            .bind(position as i64)
            .execute(&mut *conn)
            .await?;
        }
        replace_tags_conn(conn, &capture.capture_id, &capture.tags).await?;
        // ADR-0109 Phase 1: the expanded FTS row mirrors the final
        // text/media/tags/links state inside this same transaction.
        self.refresh_capture_fts_tx(tx, &capture.capture_id).await?;
        Ok(true)
    }

    /// Replace every tag row of one capture inside an open transaction,
    /// normalizing `tags` (see [`normalize_tags`]) before writing, then
    /// refresh the capture's expanded FTS row (tags are indexed; ADR-0109
    /// Phase 1).
    pub async fn replace_capture_tags_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        capture_id: &str,
        tags: &[String],
    ) -> Result<(), DbError> {
        replace_tags_conn(tx.as_mut(), capture_id, tags).await?;
        self.refresh_capture_fts_tx(tx, capture_id).await
    }

    /// Same as [`Self::replace_capture_tags_tx`] in its own transaction.
    pub async fn replace_capture_tags(
        &self,
        capture_id: &str,
        tags: &[String],
    ) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        replace_tags_conn(tx.as_mut(), capture_id, tags).await?;
        self.refresh_capture_fts_tx(&mut tx, capture_id).await?;
        Ok(tx.commit().await?)
    }

    /// Tag labels of `capture_id` inside an open transaction, in
    /// insertion order.
    pub async fn list_capture_tags_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        capture_id: &str,
    ) -> Result<Vec<String>, DbError> {
        let rows = sqlx::query("SELECT tag FROM capture_tags WHERE capture_id = ? ORDER BY rowid")
            .bind(capture_id)
            .fetch_all(tx.as_mut())
            .await?;
        rows.iter().map(|row| get_str(row, "tag")).collect()
    }

    /// Tag labels of `capture_id`, in insertion order (batch hydration
    /// reads per-row tags through [`capture_from_row`], mirroring the
    /// existing links/relations loading pattern).
    pub async fn list_capture_tags(&self, capture_id: &str) -> Result<Vec<String>, DbError> {
        tags_for(&self.pool, capture_id).await
    }

    /// Update generic MCP sync metadata for one capture.
    pub async fn set_capture_sync_meta(
        &self,
        source_id: &str,
        capture_id: &str,
        sync_state: &str,
        remote_id: Option<&str>,
        remote_updated_at: Option<&str>,
        raw_payload_json: Option<&str>,
    ) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let meta = SyncMeta {
            sync_state,
            remote_id,
            remote_updated_at,
            raw_payload_json,
        };
        let result = self
            .set_capture_sync_meta_tx(&mut tx, source_id, capture_id, &meta)
            .await?;
        tx.commit().await?;
        Ok(result)
    }

    /// Same as [`Self::set_capture_sync_meta`] but runs inside an open transaction.
    pub async fn set_capture_sync_meta_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        capture_id: &str,
        meta: &SyncMeta<'_>,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "UPDATE captures SET sync_state = ?, remote_id = ?, remote_updated_at = ?, \
             raw_payload_json = ? WHERE source_id = ? AND capture_id = ?",
        )
        .bind(meta.sync_state)
        .bind(meta.remote_id)
        .bind(meta.remote_updated_at)
        .bind(meta.raw_payload_json)
        .bind(source_id)
        .bind(capture_id)
        .execute(tx.as_mut())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Backfill or clear the structured `created_at` timestamp of one capture.
    pub async fn set_capture_created_at(
        &self,
        source_id: &str,
        capture_id: &str,
        created_at: Option<&str>,
    ) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let result = self
            .set_capture_created_at_tx(&mut tx, source_id, capture_id, created_at)
            .await?;
        tx.commit().await?;
        Ok(result)
    }

    /// Same as [`Self::set_capture_created_at`] but runs inside an open transaction.
    pub async fn set_capture_created_at_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        capture_id: &str,
        created_at: Option<&str>,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "UPDATE captures SET created_at = ? WHERE source_id = ? AND capture_id = ?",
        )
        .bind(created_at)
        .bind(source_id)
        .bind(capture_id)
        .execute(tx.as_mut())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Persist the D9 blob hashes of one capture: `audio_asset` (BLAKE3 hex
    /// of the audio blob) and the wire `image_asset` value (BLAKE3 hex for a
    /// real local image file, or the preserved sample key). Primitive strings
    /// only — hashing itself lives in the services layer. Runs inside an open
    /// transaction so the hashes commit with the row stamp + sealed event.
    pub async fn set_capture_blob_assets_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        capture_id: &str,
        audio_asset: Option<&str>,
        image_asset: Option<&str>,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "UPDATE captures SET audio_asset = ?, image_asset = ? \
             WHERE source_id = ? AND capture_id = ?",
        )
        .bind(audio_asset)
        .bind(image_asset)
        .bind(source_id)
        .bind(capture_id)
        .execute(tx.as_mut())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Same as [`Self::set_capture_blob_assets_tx`] in its own transaction.
    pub async fn set_capture_blob_assets(
        &self,
        source_id: &str,
        capture_id: &str,
        audio_asset: Option<&str>,
        image_asset: Option<&str>,
    ) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let result = self
            .set_capture_blob_assets_tx(&mut tx, source_id, capture_id, audio_asset, image_asset)
            .await?;
        tx.commit().await?;
        Ok(result)
    }

    /// Replace only the device-local `audio_path` locator of one capture
    /// (D9 per-device resolution: a synced `audio_asset` hash resolves to this
    /// device's blob path here, never on the wire).
    pub async fn set_capture_audio_path(
        &self,
        source_id: &str,
        capture_id: &str,
        audio_path: Option<&str>,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "UPDATE captures SET audio_path = ? WHERE source_id = ? AND capture_id = ?",
        )
        .bind(audio_path)
        .bind(source_id)
        .bind(capture_id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Link two captures inside the same `source_id` (`false` if either
    /// capture is missing from `source_id`). Safe for 2-pass seeding and
    /// bidirectional relations when `foreign_keys = ON`.
    pub async fn add_capture_relation(
        &self,
        source_id: &str,
        capture_id: &str,
        related_capture_id: &str,
    ) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let result = self
            .add_capture_relation_tx(&mut tx, source_id, capture_id, related_capture_id)
            .await?;
        tx.commit().await?;
        Ok(result)
    }

    /// Same as [`Self::add_capture_relation`] but runs inside an open transaction.
    pub async fn add_capture_relation_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        capture_id: &str,
        related_capture_id: &str,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "INSERT OR IGNORE INTO capture_relations (capture_id, related_capture_id) \
             SELECT c1.capture_id, c2.capture_id \
             FROM captures c1 \
             JOIN captures c2 ON c2.source_id = c1.source_id \
             WHERE c1.source_id = ? AND c1.capture_id = ? AND c2.capture_id = ?",
        )
        .bind(source_id)
        .bind(capture_id)
        .bind(related_capture_id)
        .execute(tx.as_mut())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Drop one capture relation inside an open transaction.
    pub async fn remove_capture_relation_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        capture_id: &str,
        related_capture_id: &str,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "DELETE FROM capture_relations WHERE capture_id = ? AND related_capture_id = ?",
        )
        .bind(capture_id)
        .bind(related_capture_id)
        .execute(tx.as_mut())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Related capture ids of `capture_id` inside an open transaction.
    pub async fn list_capture_relations_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        capture_id: &str,
    ) -> Result<Vec<String>, DbError> {
        let rows = sqlx::query(
            "SELECT related_capture_id FROM capture_relations WHERE capture_id = ? \
             ORDER BY rowid",
        )
        .bind(capture_id)
        .fetch_all(tx.as_mut())
        .await?;
        rows.iter()
            .map(|row| get_str(row, "related_capture_id"))
            .collect()
    }

    /// Delete one capture within `source_id` along with any linked tasks
    /// (links/relations cascade). The expanded FTS row (ADR-0109 Phase 1) is
    /// removed in the same transaction — the migration's AFTER DELETE trigger
    /// covers the same cleanup for any foreign key cascade.
    pub async fn delete_capture(&self, source_id: &str, capture_id: &str) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM tasks WHERE source_id = ? AND capture_id = ?")
            .bind(source_id)
            .bind(capture_id)
            .execute(tx.as_mut())
            .await?;
        let result = sqlx::query("DELETE FROM captures WHERE source_id = ? AND capture_id = ?")
            .bind(source_id)
            .bind(capture_id)
            .execute(tx.as_mut())
            .await?;
        self.delete_capture_fts_tx(&mut tx, capture_id).await?;
        tx.commit().await?;
        Ok(result.rows_affected() > 0)
    }

    /// Active-only captures plus trashed captures are separate views;
    /// [`Self::list_captures`] never returns rows whose `deleted_at` is set.
    /// Trashed captures, newest trashed first (`deleted_at DESC`), within
    /// `source_id`.
    pub async fn list_trashed_captures(&self, source_id: &str) -> Result<Vec<DbCapture>, DbError> {
        let rows = sqlx::query(CAPTURE_SELECT_TRASHED)
            .bind(source_id)
            .fetch_all(&self.pool)
            .await?;
        let mut captures = Vec::with_capacity(rows.len());
        for row in &rows {
            captures.push(capture_from_row(&self.pool, row).await?);
        }
        Ok(captures)
    }

    /// Soft-delete one active capture within `source_id` by stamping
    /// `deleted_at` (`YYYY-MM-DDTHH:MM:SS`); hides it and every task linked
    /// to it from the active lists and search. The capture's expanded FTS row
    /// (ADR-0109 Phase 1) is removed in the same transaction. `false` when
    /// the row is absent, foreign-sourced, or already trashed.
    pub async fn trash_capture(
        &self,
        source_id: &str,
        capture_id: &str,
        deleted_at: &str,
    ) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let changed = self
            .trash_capture_tx(&mut tx, source_id, capture_id, deleted_at)
            .await?;
        if changed {
            self.delete_capture_fts_tx(&mut tx, capture_id).await?;
        }
        tx.commit().await?;
        Ok(changed)
    }

    /// Clear the soft-delete stamp of one trashed capture within
    /// `source_id`, bringing it and its linked tasks back into the active
    /// lists and search. The capture's expanded FTS row (ADR-0109 Phase 1)
    /// is rebuilt in the same transaction. `false` when the row is absent or
    /// not trashed.
    pub async fn restore_capture(
        &self,
        source_id: &str,
        capture_id: &str,
    ) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let changed = self
            .restore_capture_tx(&mut tx, source_id, capture_id)
            .await?;
        if changed {
            self.refresh_capture_fts_tx(&mut tx, capture_id).await?;
        }
        tx.commit().await?;
        Ok(changed)
    }

    /// Permanently remove one capture (trashed or not) within `source_id`
    /// along with its linked tasks; same semantics as [`Self::delete_capture`],
    /// kept as the explicit Trash-purge entry point.
    pub async fn permanently_delete_capture(
        &self,
        source_id: &str,
        capture_id: &str,
    ) -> Result<bool, DbError> {
        self.delete_capture(source_id, capture_id).await
    }

    /// Capture ids whose Trash stamp is older than `cutoff`
    /// (lexicographic `YYYY-MM-DDTHH:MM:SS` comparison), oldest first.
    pub async fn list_expired_trash_ids(
        &self,
        source_id: &str,
        cutoff: &str,
    ) -> Result<Vec<String>, DbError> {
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT capture_id FROM captures WHERE source_id = ? AND deleted_at IS NOT NULL \
             AND deleted_at < ? AND deleted = 0 ORDER BY deleted_at, capture_id",
        )
        .bind(source_id)
        .bind(cutoff)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    /// Update a capture's title and body within `source_id`; the expanded FTS
    /// row (ADR-0109 Phase 1) is rebuilt in the same transaction. `false` when
    /// the row is absent or foreign-sourced.
    pub async fn update_capture_content(
        &self,
        source_id: &str,
        capture_id: &str,
        title: &str,
        body: &str,
    ) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let changed = self
            .update_capture_content_tx(&mut tx, source_id, capture_id, title, body)
            .await?;
        if changed {
            self.refresh_capture_fts_tx(&mut tx, capture_id).await?;
        }
        tx.commit().await?;
        Ok(changed)
    }

    // -- tasks ---------------------------------------------------------------

    /// Insert a task.
    pub async fn insert_task(&self, task: &NewTask) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        self.insert_task_tx(&mut tx, task).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Same as [`Self::insert_task`] but runs inside an open transaction.
    pub async fn insert_task_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        task: &NewTask,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO tasks (task_id, source_id, title, due_label, status, capture_id, \
             remote_id, sync_state, remote_updated_at, raw_payload_json, due_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&task.task_id)
        .bind(&task.source_id)
        .bind(&task.title)
        .bind(&task.due_label)
        .bind(&task.status)
        .bind(task.capture_id.as_deref())
        .bind(task.remote_id.as_deref())
        .bind(&task.sync_state)
        .bind(task.remote_updated_at.as_deref())
        .bind(task.raw_payload_json.as_deref())
        .bind(task.due_at.as_deref())
        .execute(tx.as_mut())
        .await?;
        Ok(())
    }

    /// Read one task within `source_id`.
    pub async fn get_task(
        &self,
        source_id: &str,
        task_id: &str,
    ) -> Result<Option<DbTask>, DbError> {
        let row = sqlx::query(TASK_SELECT_ONE)
            .bind(source_id)
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else { return Ok(None) };
        Ok(Some(DbTask {
            task_id: get_str(&row, "task_id")?,
            source_id: get_str(&row, "source_id")?,
            title: get_str(&row, "title")?,
            due_label: get_str(&row, "due_label")?,
            status: get_str(&row, "status")?,
            capture_id: get_opt_str(&row, "capture_id")?,
            remote_id: get_opt_str(&row, "remote_id")?,
            sync_state: get_str(&row, "sync_state")?,
            remote_updated_at: get_opt_str(&row, "remote_updated_at")?,
            raw_payload_json: get_opt_str(&row, "raw_payload_json")?,
            due_at: get_opt_str(&row, "due_at")?,
        }))
    }

    fn row_to_task(row: &SqliteRow) -> Result<DbTask, DbError> {
        Ok(DbTask {
            task_id: get_str(row, "task_id")?,
            source_id: get_str(row, "source_id")?,
            title: get_str(row, "title")?,
            due_label: get_str(row, "due_label")?,
            status: get_str(row, "status")?,
            capture_id: get_opt_str(row, "capture_id")?,
            remote_id: get_opt_str(row, "remote_id")?,
            sync_state: get_str(row, "sync_state")?,
            remote_updated_at: get_opt_str(row, "remote_updated_at")?,
            raw_payload_json: get_opt_str(row, "raw_payload_json")?,
            due_at: get_opt_str(row, "due_at")?,
        })
    }

    /// All tasks in `source_id`, optional status filter, insertion-ordered.
    pub async fn list_tasks(
        &self,
        source_id: &str,
        status: Option<&str>,
    ) -> Result<Vec<DbTask>, DbError> {
        let sql = match status {
            Some(_) => TASK_SELECT_BY_SOURCE_STATUS,
            None => TASK_SELECT_BY_SOURCE,
        };
        let mut query = sqlx::query(sql).bind(source_id);
        if let Some(status) = status {
            query = query.bind(status);
        }
        let rows = query.fetch_all(&self.pool).await?;
        rows.iter().map(Self::row_to_task).collect()
    }

    /// All non-deleted tasks in `source_id`, including tasks whose parent
    /// capture is currently trashed.
    pub async fn list_all_tasks(&self, source_id: &str) -> Result<Vec<DbTask>, DbError> {
        let rows = sqlx::query(TASK_SELECT_ALL_BY_SOURCE)
            .bind(source_id)
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(Self::row_to_task).collect()
    }

    /// Update task title/due/status; `due_at` is preserved untouched and the
    /// FTS trigger rebuilds the search row.
    pub async fn update_task(
        &self,
        source_id: &str,
        task_id: &str,
        title: &str,
        due_label: &str,
        status: &str,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "UPDATE tasks SET title = ?, due_label = ?, status = ? \
             WHERE source_id = ? AND task_id = ?",
        )
        .bind(title)
        .bind(due_label)
        .bind(status)
        .bind(source_id)
        .bind(task_id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Change only the task status.
    pub async fn set_task_status(
        &self,
        source_id: &str,
        task_id: &str,
        status: &str,
    ) -> Result<bool, DbError> {
        let result = sqlx::query("UPDATE tasks SET status = ? WHERE source_id = ? AND task_id = ?")
            .bind(status)
            .bind(source_id)
            .bind(task_id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Backfill or clear the structured `due_at` timestamp of one task.
    pub async fn set_task_due_at(
        &self,
        source_id: &str,
        task_id: &str,
        due_at: Option<&str>,
    ) -> Result<bool, DbError> {
        let result = sqlx::query("UPDATE tasks SET due_at = ? WHERE source_id = ? AND task_id = ?")
            .bind(due_at)
            .bind(source_id)
            .bind(task_id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Delete one task within `source_id`.
    pub async fn delete_task(&self, source_id: &str, task_id: &str) -> Result<bool, DbError> {
        let result = sqlx::query("DELETE FROM tasks WHERE source_id = ? AND task_id = ?")
            .bind(source_id)
            .bind(task_id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    // -- events --------------------------------------------------------------

    /// Insert an event.
    pub async fn insert_event(&self, event: &NewEvent) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        self.insert_event_tx(&mut tx, event).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Same as [`Self::insert_event`] but runs inside an open transaction.
    pub async fn insert_event_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        event: &NewEvent,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO events (event_id, source_id, title, time_label, location, remote_id, \
             sync_state, remote_updated_at, raw_payload_json) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&event.event_id)
        .bind(&event.source_id)
        .bind(&event.title)
        .bind(&event.time_label)
        .bind(&event.location)
        .bind(event.remote_id.as_deref())
        .bind(&event.sync_state)
        .bind(event.remote_updated_at.as_deref())
        .bind(event.raw_payload_json.as_deref())
        .execute(tx.as_mut())
        .await?;
        Ok(())
    }

    /// All events in `source_id`, insertion-ordered.
    pub async fn list_events(&self, source_id: &str) -> Result<Vec<DbEvent>, DbError> {
        let rows = sqlx::query(EVENT_SELECT_BY_SOURCE)
            .bind(source_id)
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|row| {
                Ok(DbEvent {
                    event_id: get_str(row, "event_id")?,
                    source_id: get_str(row, "source_id")?,
                    title: get_str(row, "title")?,
                    time_label: get_str(row, "time_label")?,
                    location: get_str(row, "location")?,
                    remote_id: get_opt_str(row, "remote_id")?,
                    sync_state: get_str(row, "sync_state")?,
                    remote_updated_at: get_opt_str(row, "remote_updated_at")?,
                    raw_payload_json: get_opt_str(row, "raw_payload_json")?,
                })
            })
            .collect()
    }

    /// Delete one event within `source_id`.
    pub async fn delete_event(&self, source_id: &str, event_id: &str) -> Result<bool, DbError> {
        let result = sqlx::query("DELETE FROM events WHERE source_id = ? AND event_id = ?")
            .bind(source_id)
            .bind(event_id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    // -- collections ---------------------------------------------------------

    /// Insert a collection plus its initial memberships in one transaction.
    pub async fn insert_collection(&self, collection: &NewCollection) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        self.insert_collection_tx(&mut tx, collection).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Same as [`Self::insert_collection`] but runs inside an open transaction.
    pub async fn insert_collection_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        collection: &NewCollection,
    ) -> Result<(), DbError> {
        let conn = tx.as_mut();
        sqlx::query(
            "INSERT INTO collections (collection_id, source_id, name, kind, rule, remote_id, \
             sync_state, remote_updated_at, raw_payload_json) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&collection.collection_id)
        .bind(&collection.source_id)
        .bind(&collection.name)
        .bind(&collection.kind)
        .bind(collection.rule.as_deref())
        .bind(collection.remote_id.as_deref())
        .bind(&collection.sync_state)
        .bind(collection.remote_updated_at.as_deref())
        .bind(collection.raw_payload_json.as_deref())
        .execute(&mut *conn)
        .await?;
        for capture_id in &collection.capture_ids {
            sqlx::query(
                "INSERT OR IGNORE INTO collection_captures (collection_id, capture_id) \
                 SELECT ?, ? WHERE EXISTS (SELECT 1 FROM captures WHERE capture_id = ? \
                 AND source_id = ?)",
            )
            .bind(&collection.collection_id)
            .bind(capture_id)
            .bind(capture_id)
            .bind(&collection.source_id)
            .execute(&mut *conn)
            .await?;
        }
        Ok(())
    }

    /// All collections in `source_id`, insertion-ordered, memberships included.
    pub async fn list_collections(&self, source_id: &str) -> Result<Vec<DbCollection>, DbError> {
        let rows = sqlx::query(COLLECTION_SELECT_BY_SOURCE)
            .bind(source_id)
            .fetch_all(&self.pool)
            .await?;
        let mut collections = Vec::with_capacity(rows.len());
        for row in &rows {
            let collection_id = get_str(row, "collection_id")?;
            let member_rows = sqlx::query(
                "SELECT capture_id FROM collection_captures WHERE collection_id = ? \
                 ORDER BY rowid",
            )
            .bind(&collection_id)
            .fetch_all(&self.pool)
            .await?;
            let capture_ids = member_rows
                .iter()
                .map(|row| get_str(row, "capture_id"))
                .collect::<Result<Vec<_>, DbError>>()?;
            collections.push(DbCollection {
                collection_id,
                source_id: get_str(row, "source_id")?,
                name: get_str(row, "name")?,
                kind: get_str(row, "kind")?,
                rule: get_opt_str(row, "rule")?,
                remote_id: get_opt_str(row, "remote_id")?,
                sync_state: get_str(row, "sync_state")?,
                remote_updated_at: get_opt_str(row, "remote_updated_at")?,
                raw_payload_json: get_opt_str(row, "raw_payload_json")?,
                capture_ids,
            });
        }
        Ok(collections)
    }

    /// Assign a capture to a collection; both must belong to `source_id`.
    pub async fn add_collection_capture(
        &self,
        source_id: &str,
        collection_id: &str,
        capture_id: &str,
    ) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let result = self
            .add_collection_capture_tx(&mut tx, source_id, collection_id, capture_id)
            .await?;
        tx.commit().await?;
        Ok(result)
    }

    /// Same as [`Self::add_collection_capture`] but runs inside an open transaction.
    pub async fn add_collection_capture_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        collection_id: &str,
        capture_id: &str,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "INSERT OR IGNORE INTO collection_captures (collection_id, capture_id) \
             SELECT ?, ? WHERE EXISTS (SELECT 1 FROM collections WHERE collection_id = ? \
             AND source_id = ?) AND EXISTS (SELECT 1 FROM captures WHERE capture_id = ? \
             AND source_id = ?)",
        )
        .bind(collection_id)
        .bind(capture_id)
        .bind(collection_id)
        .bind(source_id)
        .bind(capture_id)
        .bind(source_id)
        .execute(tx.as_mut())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Unassign a capture from a collection (both scoped to `source_id`).
    pub async fn remove_collection_capture(
        &self,
        source_id: &str,
        collection_id: &str,
        capture_id: &str,
    ) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let result = self
            .remove_collection_capture_tx(&mut tx, source_id, collection_id, capture_id)
            .await?;
        tx.commit().await?;
        Ok(result)
    }

    /// Same as [`Self::remove_collection_capture`] but runs inside an open transaction.
    pub async fn remove_collection_capture_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        collection_id: &str,
        capture_id: &str,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "DELETE FROM collection_captures WHERE collection_id = ? AND capture_id = ? \
             AND EXISTS (SELECT 1 FROM collections WHERE collection_id = ? AND source_id = ?) \
             AND EXISTS (SELECT 1 FROM captures WHERE capture_id = ? AND source_id = ?)",
        )
        .bind(collection_id)
        .bind(capture_id)
        .bind(collection_id)
        .bind(source_id)
        .bind(capture_id)
        .bind(source_id)
        .execute(tx.as_mut())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Update collection name/kind/rule within `source_id`.
    pub async fn update_collection(
        &self,
        source_id: &str,
        collection_id: &str,
        name: &str,
        kind: &str,
        rule: Option<&str>,
    ) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let result = self
            .update_collection_tx(&mut tx, source_id, collection_id, name, kind, rule)
            .await?;
        tx.commit().await?;
        Ok(result)
    }

    /// Same as [`Self::update_collection`] but runs inside an open transaction.
    pub async fn update_collection_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        collection_id: &str,
        name: &str,
        kind: &str,
        rule: Option<&str>,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "UPDATE collections SET name = ?, kind = ?, rule = ? \
             WHERE source_id = ? AND collection_id = ?",
        )
        .bind(name)
        .bind(kind)
        .bind(rule)
        .bind(source_id)
        .bind(collection_id)
        .execute(tx.as_mut())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Delete a collection within `source_id` (memberships cascade).
    pub async fn delete_collection(
        &self,
        source_id: &str,
        collection_id: &str,
    ) -> Result<bool, DbError> {
        let result =
            sqlx::query("DELETE FROM collections WHERE source_id = ? AND collection_id = ?")
                .bind(source_id)
                .bind(collection_id)
                .execute(&self.pool)
                .await?;
        Ok(result.rows_affected() > 0)
    }

    // -- settings ------------------------------------------------------------

    /// Insert or replace a setting (settings are global, not per-source).
    pub async fn set_setting(&self, key: &str, value: &str) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        self.set_setting_tx(&mut tx, key, value).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Same as [`Self::set_setting`] but runs inside an open transaction.
    pub async fn set_setting_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        key: &str,
        value: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        )
        .bind(key)
        .bind(value)
        .execute(tx.as_mut())
        .await?;
        Ok(())
    }

    /// Read a setting value.
    pub async fn get_setting(&self, key: &str) -> Result<Option<String>, DbError> {
        let value = sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?;
        Ok(value)
    }

    /// Delete a setting.
    pub async fn delete_setting(&self, key: &str) -> Result<bool, DbError> {
        let result = sqlx::query("DELETE FROM settings WHERE key = ?")
            .bind(key)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// All settings, key-ordered.
    pub async fn list_settings(&self) -> Result<Vec<(String, String)>, DbError> {
        let rows = sqlx::query("SELECT key, value FROM settings ORDER BY key")
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|row| Ok((get_str(row, "key")?, get_str(row, "value")?)))
            .collect()
    }

    // -- source cleanup --------------------------------------------------------

    /// Delete every entity row and queued change belonging to `source_id`
    /// (expanded FTS rows are cleared explicitly for the source, then again
    /// by the migration's AFTER DELETE trigger; settings and workspace
    /// sources stay). When clearing the local workspace, also wipe the
    /// peer-sync event log and per-peer resume cursors (`sync.cursor.*`) so a
    /// subsequent sync re-applies peer history instead of skipping everything
    /// as duplicates (`device_id` and `hlc.last` stay intact).
    pub async fn clear_source_data(&self, source_id: &str) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "DELETE FROM captures_fts WHERE capture_id IN \
             (SELECT capture_id FROM captures WHERE source_id = ?)",
        )
        .bind(source_id)
        .execute(tx.as_mut())
        .await?;
        for sql in [
            "DELETE FROM captures WHERE source_id = ?",
            "DELETE FROM tasks WHERE source_id = ?",
            "DELETE FROM events WHERE source_id = ?",
            "DELETE FROM collections WHERE source_id = ?",
        ] {
            sqlx::query(sql)
                .bind(source_id)
                .execute(tx.as_mut())
                .await?;
        }
        if source_id == super::LOCAL_SOURCE_ID {
            sqlx::query("DELETE FROM sync_events")
                .execute(tx.as_mut())
                .await?;
            sqlx::query("DELETE FROM vault_meta WHERE key LIKE ?")
                .bind(format!("{CURSOR_PREFIX}%"))
                .execute(tx.as_mut())
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    // -- sync dual-write primitives (Phase B1 / D5) --------------------------

    /// Read a small local setting from `vault_meta` (`None` when absent).
    pub async fn get_vault_meta(&self, key: &str) -> Result<Option<String>, DbError> {
        let value = sqlx::query_scalar::<_, String>("SELECT value FROM vault_meta WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?;
        Ok(value)
    }

    /// Upsert a small local setting in `vault_meta` (device label, last HLC,
    /// sync cursor…) inside an open transaction.
    pub async fn set_vault_meta_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        key: &str,
        value: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO vault_meta (key, value) VALUES (?, ?) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(key)
        .bind(value)
        .execute(tx.as_mut())
        .await?;
        Ok(())
    }

    /// Upsert a `vault_meta` setting outside any transaction (boot-time
    /// device-id registration).
    pub async fn set_vault_meta(&self, key: &str, value: &str) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO vault_meta (key, value) VALUES (?, ?) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(key)
        .bind(value)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Stamp the sync triple (`hlc`, `origin_device`) on one entity row
    /// inside an open transaction. The tombstone column `deleted` stays 0:
    /// Desktop Trash (`deleted_at`) is a soft hide, not a sync tombstone.
    async fn set_entity_sync_stamp_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        target: SyncStampTarget,
        source_id: &str,
        entity_id: &str,
        hlc: &str,
        origin_device: &str,
    ) -> Result<(), DbError> {
        sqlx::query(target.stamp_sql())
            .bind(hlc)
            .bind(origin_device)
            .bind(source_id)
            .bind(entity_id)
            .execute(tx.as_mut())
            .await?;
        Ok(())
    }

    /// Stamp the sync triple on one capture row inside an open transaction.
    pub async fn set_capture_sync_stamp_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        capture_id: &str,
        hlc: &str,
        origin_device: &str,
    ) -> Result<(), DbError> {
        self.set_entity_sync_stamp_tx(
            tx,
            SyncStampTarget::Capture,
            source_id,
            capture_id,
            hlc,
            origin_device,
        )
        .await
    }

    /// Stamp the sync triple on one task row inside an open transaction.
    pub async fn set_task_sync_stamp_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        task_id: &str,
        hlc: &str,
        origin_device: &str,
    ) -> Result<(), DbError> {
        self.set_entity_sync_stamp_tx(
            tx,
            SyncStampTarget::Task,
            source_id,
            task_id,
            hlc,
            origin_device,
        )
        .await
    }

    /// Stamp the sync triple on one collection row inside an open transaction.
    pub async fn set_collection_sync_stamp_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        collection_id: &str,
        hlc: &str,
        origin_device: &str,
    ) -> Result<(), DbError> {
        self.set_entity_sync_stamp_tx(
            tx,
            SyncStampTarget::Collection,
            source_id,
            collection_id,
            hlc,
            origin_device,
        )
        .await
    }

    /// Stamp the sync triple on one event row inside an open transaction.
    pub async fn set_event_sync_stamp_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        event_id: &str,
        hlc: &str,
        origin_device: &str,
    ) -> Result<(), DbError> {
        self.set_entity_sync_stamp_tx(
            tx,
            SyncStampTarget::Event,
            source_id,
            event_id,
            hlc,
            origin_device,
        )
        .await
    }

    /// Append one sealed event to the append-only `sync_events` log inside an
    /// open transaction. Duplicate `event_id`s are ignored, matching mobile's
    /// `append_event` idempotency rule.
    pub async fn append_sync_event_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        event: &NewSyncEvent,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT OR IGNORE INTO sync_events \
             (event_id, entity_kind, entity_id, op, hlc, ai_hlc, ai_device, device_id, payload_json, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, datetime('now')))",
        )
        .bind(&event.event_id)
        .bind(&event.entity_kind)
        .bind(&event.entity_id)
        .bind(&event.op)
        .bind(&event.hlc)
        .bind(event.ai_hlc.as_deref())
        .bind(event.ai_device.as_deref())
        .bind(&event.device_id)
        .bind(&event.payload_json)
        .bind(event.created_at.as_deref())
        .execute(tx.as_mut())
        .await?;
        Ok(())
    }

    /// Read log rows with `seq > after_seq` in ascending cursor order,
    /// optionally excluding one author device (so a peer is never paged its
    /// own events). Same paging contract as mobile's `events_since`.
    pub async fn list_sync_events(
        &self,
        after_seq: i64,
        exclude_device: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SyncEventLogRow>, DbError> {
        let sql = match exclude_device {
            Some(_) => {
                "SELECT seq, event_id, entity_kind, entity_id, op, hlc, \
                       COALESCE(ai_hlc, '') AS ai_hlc, COALESCE(ai_device, '') AS ai_device, \
                       COALESCE(created_at, '') AS created_at, device_id, payload_json \
                       FROM sync_events WHERE seq > ? AND device_id != ? ORDER BY seq ASC LIMIT ?"
            }
            None => {
                "SELECT seq, event_id, entity_kind, entity_id, op, hlc, \
                    COALESCE(ai_hlc, '') AS ai_hlc, COALESCE(ai_device, '') AS ai_device, \
                    COALESCE(created_at, '') AS created_at, device_id, payload_json \
                    FROM sync_events WHERE seq > ? ORDER BY seq ASC LIMIT ?"
            }
        };
        let rows = match exclude_device {
            Some(device) => {
                sqlx::query(sql)
                    .bind(after_seq)
                    .bind(device)
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await?
            }
            None => {
                sqlx::query(sql)
                    .bind(after_seq)
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await?
            }
        };
        rows.iter()
            .map(|row| {
                let ai_hlc = get_str(row, "ai_hlc")?;
                let ai_device = get_str(row, "ai_device")?;
                let created_at = get_str(row, "created_at")?;
                Ok(SyncEventLogRow {
                    seq: row.try_get::<i64, _>("seq")?,
                    event_id: get_str(row, "event_id")?,
                    entity_kind: get_str(row, "entity_kind")?,
                    entity_id: get_str(row, "entity_id")?,
                    op: get_str(row, "op")?,
                    hlc: get_str(row, "hlc")?,
                    ai_hlc: (!ai_hlc.is_empty()).then_some(ai_hlc),
                    ai_device: (!ai_device.is_empty()).then_some(ai_device),
                    device_id: get_str(row, "device_id")?,
                    payload_json: get_str(row, "payload_json")?,
                    created_at: (!created_at.is_empty()).then_some(created_at),
                })
            })
            .collect()
    }

    /// Total rows in the local event log (unit-test/assertion helper).
    pub async fn count_sync_events(&self) -> Result<i64, DbError> {
        let count = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM sync_events")
            .fetch_one(&self.pool)
            .await?;
        Ok(count)
    }

    /// Every row in the local event log in ascending `seq` order (ADR-0090
    /// vault merge: the whole log is re-read so each payload can be
    /// re-sealed before anything is written). Primitive rows only — this
    /// layer never opens a payload or names `essencia_core` types.
    pub async fn list_all_sync_events(&self) -> Result<Vec<SyncEventLogRow>, DbError> {
        self.list_sync_events(0, None, i64::MAX).await
    }

    /// Atomically replace `payload_json` for `(event_id, payload_json)`
    /// pairs inside the caller's open transaction (ADR-0090 vault merge).
    /// A pair naming an unknown event aborts the whole update with an
    /// error, so the caller can roll the transaction back untouched.
    /// Returns the number of payloads updated.
    pub async fn update_sync_event_payloads_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        updates: &[(String, String)],
    ) -> Result<usize, DbError> {
        let mut updated = 0usize;
        for (event_id, payload_json) in updates {
            let result = sqlx::query("UPDATE sync_events SET payload_json = ? WHERE event_id = ?")
                .bind(payload_json)
                .bind(event_id)
                .execute(tx.as_mut())
                .await?;
            if result.rows_affected() != 1 {
                return Err(DbError::from(sqlx::Error::Protocol(format!(
                    "sync event '{event_id}' missing during payload update"
                ))));
            }
            updated += 1;
        }
        Ok(updated)
    }

    /// Transaction-scoped variant of [`Self::trash_capture`], so the Trash
    /// stamp, the sync stamp, the HLC meta write, the log event, and the
    /// expanded FTS row removal (ADR-0109 Phase 1) commit atomically.
    pub async fn trash_capture_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        capture_id: &str,
        deleted_at: &str,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "UPDATE captures SET deleted_at = ? WHERE source_id = ? AND capture_id = ? \
             AND deleted_at IS NULL",
        )
        .bind(deleted_at)
        .bind(source_id)
        .bind(capture_id)
        .execute(tx.as_mut())
        .await?;
        let changed = result.rows_affected() > 0;
        if changed {
            self.delete_capture_fts_tx(tx, capture_id).await?;
        }
        Ok(changed)
    }

    /// Transaction-scoped variant of [`Self::restore_capture`]; rebuilds the
    /// capture's expanded FTS row (ADR-0109 Phase 1) in the same transaction.
    pub async fn restore_capture_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        capture_id: &str,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "UPDATE captures SET deleted_at = NULL WHERE source_id = ? AND capture_id = ? \
             AND deleted_at IS NOT NULL",
        )
        .bind(source_id)
        .bind(capture_id)
        .execute(tx.as_mut())
        .await?;
        let changed = result.rows_affected() > 0;
        if changed {
            self.refresh_capture_fts_tx(tx, capture_id).await?;
        }
        Ok(changed)
    }

    /// Transaction-scoped variant of [`Self::update_capture_content`];
    /// rebuilds the capture's expanded FTS row (ADR-0109 Phase 1) in the
    /// same transaction.
    pub async fn update_capture_content_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        capture_id: &str,
        title: &str,
        body: &str,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "UPDATE captures SET title = ?, body = ? WHERE source_id = ? AND capture_id = ?",
        )
        .bind(title)
        .bind(body)
        .bind(source_id)
        .bind(capture_id)
        .execute(tx.as_mut())
        .await?;
        let changed = result.rows_affected() > 0;
        if changed {
            self.refresh_capture_fts_tx(tx, capture_id).await?;
        }
        Ok(changed)
    }

    /// Transaction-scoped variant of [`Self::update_task`].
    pub async fn update_task_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        task_id: &str,
        title: &str,
        due_label: &str,
        status: &str,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "UPDATE tasks SET title = ?, due_label = ?, status = ? \
             WHERE source_id = ? AND task_id = ?",
        )
        .bind(title)
        .bind(due_label)
        .bind(status)
        .bind(source_id)
        .bind(task_id)
        .execute(tx.as_mut())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Transaction-scoped variant of [`Self::set_task_status`].
    pub async fn set_task_status_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        task_id: &str,
        status: &str,
    ) -> Result<bool, DbError> {
        let result = sqlx::query("UPDATE tasks SET status = ? WHERE source_id = ? AND task_id = ?")
            .bind(status)
            .bind(source_id)
            .bind(task_id)
            .execute(tx.as_mut())
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Transaction-scoped variant of [`Self::set_task_due_at`].
    pub async fn set_task_due_at_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        source_id: &str,
        task_id: &str,
        due_at: Option<&str>,
    ) -> Result<(), DbError> {
        sqlx::query("UPDATE tasks SET due_at = ? WHERE source_id = ? AND task_id = ?")
            .bind(due_at)
            .bind(source_id)
            .bind(task_id)
            .execute(tx.as_mut())
            .await?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Phase B2 primitives: entity stamp reads, tombstone marking, peer row
// upserts, paired devices, cursors, and tombstone GC. Primitive types only
// (ADR-0008 boundary) — the merge logic lives in `services/peer_sync.rs`.
// ---------------------------------------------------------------------------

impl Database {
    /// Read the stamp triple (+ AI stamp for captures) of one row, raw —
    /// tombstones included. `None` when the row does not exist.
    pub async fn get_entity_stamp(
        &self,
        kind: &str,
        source_id: &str,
        entity_id: &str,
    ) -> Result<Option<EntityStamp>, DbError> {
        let (table, id_col) = entity_table(kind).ok_or_else(|| {
            DbError::from(sqlx::Error::Protocol(format!(
                "unknown entity kind: {kind}"
            )))
        })?;
        let ai_cols = if kind == "capture" {
            ", ai_hlc, ai_origin_device"
        } else {
            ""
        };
        let sql = format!(
            "SELECT hlc, origin_device, deleted{ai_cols} FROM {table}              WHERE source_id = ? AND {id_col} = ?"
        );
        let row = sqlx::query(sqlx::AssertSqlSafe(sql.clone()))
            .bind(source_id)
            .bind(entity_id)
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else { return Ok(None) };
        Ok(Some(EntityStamp {
            hlc: get_opt_str(&row, "hlc")?,
            origin_device: get_opt_str(&row, "origin_device")?,
            ai_hlc: if kind == "capture" {
                get_opt_str(&row, "ai_hlc")?
            } else {
                None
            },
            ai_origin_device: if kind == "capture" {
                get_opt_str(&row, "ai_origin_device")?
            } else {
                None
            },
            deleted: get_bool(&row, "deleted")?,
        }))
    }

    /// Mark a row as a D8 tombstone stub (payload columns stay, matching
    /// mobile tombstones). `false` when the row is missing or already a
    /// tombstone, so purge paths are idempotent. Capture tombstones also
    /// drop the expanded FTS row (ADR-0109 Phase 1) in the same transaction.
    pub async fn mark_tombstone_tx(
        &self,
        tx: &mut sqlx::sqlite::SqliteTransaction<'_>,
        kind: &str,
        source_id: &str,
        entity_id: &str,
        hlc: &str,
        origin_device: &str,
    ) -> Result<bool, DbError> {
        let (table, id_col) = entity_table(kind).ok_or_else(|| {
            DbError::from(sqlx::Error::Protocol(format!(
                "unknown entity kind: {kind}"
            )))
        })?;
        let sql = format!(
            "UPDATE {table} SET deleted = 1, hlc = ?, origin_device = ?              WHERE source_id = ? AND {id_col} = ? AND deleted = 0"
        );
        let result = sqlx::query(sqlx::AssertSqlSafe(sql.clone()))
            .bind(hlc)
            .bind(origin_device)
            .bind(source_id)
            .bind(entity_id)
            .execute(tx.as_mut())
            .await?;
        let marked = result.rows_affected() > 0;
        if marked && kind == "capture" {
            self.delete_capture_fts_tx(tx, entity_id).await?;
        }
        Ok(marked)
    }

    /// D7 (ADR-0005): write ONLY the AI-owned field group plus the fresh AI
    /// stamp. The USER stamp columns (`hlc`, `origin_device`) and all USER
    /// fields stay untouched. The indexed AI fields (`summary`, `transcript`,
    /// `image_caption`) refresh the capture's expanded FTS row (ADR-0109
    /// Phase 1) in the same transaction. `false` for missing or tombstoned
    /// rows.
    pub async fn update_capture_ai_fields_tx(
        &self,
        tx: &mut sqlx::sqlite::SqliteTransaction<'_>,
        source_id: &str,
        capture_id: &str,
        spec: &AiEnrichment<'_>,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            "UPDATE captures SET summary = ?, transcript = ?, image_caption = ?,              ai_status = ?, ai_discarded_image = ?, ai_hlc = ?, ai_origin_device = ?              WHERE source_id = ? AND capture_id = ? AND deleted = 0",
        )
        .bind(spec.summary)
        .bind(spec.transcript)
        .bind(spec.image_caption)
        .bind(spec.ai_status)
        .bind(spec.ai_discarded_image)
        .bind(spec.ai_hlc)
        .bind(spec.ai_origin_device)
        .bind(source_id)
        .bind(capture_id)
        .execute(tx.as_mut())
        .await?;
        let updated = result.rows_affected() > 0;
        if updated {
            self.refresh_capture_fts_tx(tx, capture_id).await?;
        }
        Ok(updated)
    }

    /// Apply a peer-merged capture row (Phase B2/D6, ADR-0005 groups).
    /// `audio_path` is never touched — the local media locator survives every
    /// peer write. `user_wins` gates the USER-group columns (kind, title,
    /// body, trash, audio duration, image asset, audio asset, created_at,
    /// tags, links, collection memberships, and the user stamp columns);
    /// `ai_wins` gates the AI-group columns (summary, transcript,
    /// image_caption, ai_status, ai_discarded_image, and the AI stamp
    /// columns) so a stale AI enrichment can never clobber a newer one (and
    /// vice versa). When a group loses, the local columns survive untouched.
    /// The expanded FTS row (ADR-0109 Phase 1) is rebuilt in the same
    /// transaction, so inbound peer applies are searchable immediately.
    pub async fn upsert_peer_capture_tx(
        &self,
        tx: &mut sqlx::sqlite::SqliteTransaction<'_>,
        spec: &PeerCaptureRow<'_>,
        user_wins: bool,
        ai_wins: bool,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO captures (capture_id, source_id, kind, title, summary, body,              audio_duration, image_caption, image_asset, created_label, remote_id,              sync_state, remote_updated_at, raw_payload_json, created_at, audio_path,              transcript, ai_status, ai_discarded_image, deleted_at, hlc, origin_device,              deleted, ai_hlc, ai_origin_device, audio_asset)              VALUES (?, 'local', ?, ?, ?, ?, ?, ?, ?, '', NULL, 'local_only', NULL, NULL,              ?, NULL, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)              ON CONFLICT(capture_id) DO UPDATE SET              kind = CASE WHEN ? THEN excluded.kind ELSE captures.kind END,              title = CASE WHEN ? THEN excluded.title ELSE captures.title END,              body = CASE WHEN ? THEN excluded.body ELSE captures.body END,              audio_duration = CASE WHEN ? THEN excluded.audio_duration ELSE captures.audio_duration END,              image_asset = CASE WHEN ? THEN excluded.image_asset ELSE captures.image_asset END,              audio_asset = CASE WHEN ? THEN excluded.audio_asset ELSE captures.audio_asset END,              created_at = CASE WHEN ? THEN excluded.created_at ELSE captures.created_at END,              deleted_at = CASE WHEN ? THEN excluded.deleted_at ELSE captures.deleted_at END,              hlc = CASE WHEN ? THEN excluded.hlc ELSE captures.hlc END,              origin_device = CASE WHEN ? THEN excluded.origin_device ELSE captures.origin_device END,              deleted = CASE WHEN ? THEN excluded.deleted ELSE captures.deleted END,              summary = CASE WHEN ? THEN excluded.summary ELSE captures.summary END,              transcript = CASE WHEN ? THEN excluded.transcript ELSE captures.transcript END,              image_caption = CASE WHEN ? THEN excluded.image_caption ELSE captures.image_caption END,              ai_status = CASE WHEN ? THEN excluded.ai_status ELSE captures.ai_status END,              ai_discarded_image = CASE WHEN ? THEN excluded.ai_discarded_image ELSE captures.ai_discarded_image END,              ai_hlc = CASE WHEN ? THEN excluded.ai_hlc ELSE captures.ai_hlc END,              ai_origin_device = CASE WHEN ? THEN excluded.ai_origin_device ELSE captures.ai_origin_device END",
        )
        .bind(spec.capture_id)
        .bind(spec.kind)
        .bind(spec.title)
        .bind(spec.summary)
        .bind(spec.body)
        .bind(spec.audio_duration)
        .bind(spec.image_caption)
        .bind(spec.image_asset)
        .bind(spec.created_at)
        .bind(spec.transcript)
        .bind(spec.ai_status)
        .bind(spec.ai_discarded_image)
        .bind(spec.trashed_at)
        .bind(spec.hlc)
        .bind(spec.origin_device)
        .bind(spec.deleted)
        .bind(spec.ai_hlc)
        .bind(spec.ai_origin_device)
        .bind(spec.audio_asset)
        // USER-group flags (VALUES order mirrored above).
        .bind(user_wins)
        .bind(user_wins)
        .bind(user_wins)
        .bind(user_wins)
        .bind(user_wins)
        .bind(user_wins)
        .bind(user_wins)
        .bind(user_wins)
        .bind(user_wins)
        .bind(user_wins)
        .bind(user_wins)
        // AI-group flags.
        .bind(ai_wins)
        .bind(ai_wins)
        .bind(ai_wins)
        .bind(ai_wins)
        .bind(ai_wins)
        .bind(ai_wins)
        .bind(ai_wins)
        .execute(tx.as_mut())
        .await?;
        if user_wins {
            replace_tags_conn(tx.as_mut(), spec.capture_id, spec.tags).await?;
            sqlx::query("DELETE FROM capture_links WHERE capture_id = ?")
                .bind(spec.capture_id)
                .execute(tx.as_mut())
                .await?;
            for (position, (url, title, domain)) in spec.links.iter().enumerate() {
                sqlx::query(
                    "INSERT OR IGNORE INTO capture_links (capture_id, url, title, domain,                      position) VALUES (?, ?, ?, ?, ?)",
                )
                .bind(spec.capture_id)
                .bind(url)
                .bind(title)
                .bind(domain)
                .bind(position as i64)
                .execute(tx.as_mut())
                .await?;
            }
            sqlx::query("DELETE FROM collection_captures WHERE capture_id = ?")
                .bind(spec.capture_id)
                .execute(tx.as_mut())
                .await?;
            for collection_id in spec.collection_ids {
                sqlx::query(
                    "INSERT INTO collection_captures (collection_id, capture_id)                      SELECT ?, ? WHERE EXISTS (SELECT 1 FROM collections WHERE collection_id = ?)",
                )
                .bind(collection_id)
                .bind(spec.capture_id)
                .bind(collection_id)
                .execute(tx.as_mut())
                .await?;
            }
        }
        // ADR-0109 Phase 1: the peer row (user OR AI group, trash/tombstone
        // state included) lands in the expanded FTS index in the same
        // transaction, so inbound PeerSync updates are searchable immediately.
        self.refresh_capture_fts_tx(tx, spec.capture_id).await?;
        Ok(())
    }

    /// Apply a peer-authored task row. A payload `capture_id` whose capture
    /// row has not arrived yet is written as `NULL` instead of violating FK.
    pub async fn upsert_peer_task_tx(
        &self,
        tx: &mut sqlx::sqlite::SqliteTransaction<'_>,
        source_id: &str,
        spec: &PeerTaskRow<'_>,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO tasks (task_id, source_id, title, due_label, status, capture_id,              remote_id, sync_state, remote_updated_at, raw_payload_json, due_at, hlc,              origin_device, deleted)              SELECT ?, ?, ?, ?, ?, CASE WHEN EXISTS              (SELECT 1 FROM captures WHERE capture_id = ?) THEN ? ELSE NULL END,              NULL, 'local_only', NULL, NULL, ?, ?, ?, ?              ON CONFLICT(task_id) DO UPDATE SET              title = excluded.title, due_label = excluded.due_label, status = excluded.status,              capture_id = excluded.capture_id, due_at = excluded.due_at, hlc = excluded.hlc,              origin_device = excluded.origin_device, deleted = excluded.deleted",
        )
        .bind(spec.task_id)
        .bind(source_id)
        .bind(spec.title)
        .bind(spec.due_label)
        .bind(spec.status)
        .bind(spec.capture_id)
        .bind(spec.capture_id)
        .bind(spec.due_at)
        .bind(spec.hlc)
        .bind(spec.origin_device)
        .bind(spec.deleted)
        .execute(tx.as_mut())
        .await?;
        Ok(())
    }

    /// Apply a peer-authored event row.
    pub async fn upsert_peer_event_tx(
        &self,
        tx: &mut sqlx::sqlite::SqliteTransaction<'_>,
        source_id: &str,
        spec: &PeerEventRow<'_>,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO events (event_id, source_id, title, time_label, location,              remote_id, sync_state, remote_updated_at, raw_payload_json, hlc,              origin_device, deleted)              VALUES (?, ?, ?, ?, ?, NULL, 'local_only', NULL, NULL, ?, ?, ?)              ON CONFLICT(event_id) DO UPDATE SET              title = excluded.title, time_label = excluded.time_label,              location = excluded.location, hlc = excluded.hlc,              origin_device = excluded.origin_device, deleted = excluded.deleted",
        )
        .bind(spec.event_id)
        .bind(source_id)
        .bind(spec.title)
        .bind(spec.time_label)
        .bind(spec.location)
        .bind(spec.hlc)
        .bind(spec.origin_device)
        .bind(spec.deleted)
        .execute(tx.as_mut())
        .await?;
        Ok(())
    }

    /// Apply a peer-authored collection row (memberships ride the capture
    /// payloads, so this writes only the row itself).
    pub async fn upsert_peer_collection_tx(
        &self,
        tx: &mut sqlx::sqlite::SqliteTransaction<'_>,
        source_id: &str,
        spec: &PeerCollectionRow<'_>,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO collections (collection_id, source_id, name, kind, rule,              remote_id, sync_state, remote_updated_at, raw_payload_json, hlc,              origin_device, deleted)              VALUES (?, ?, ?, ?, ?, NULL, 'local_only', NULL, NULL, ?, ?, ?)              ON CONFLICT(collection_id) DO UPDATE SET              name = excluded.name, kind = excluded.kind, rule = excluded.rule,              hlc = excluded.hlc, origin_device = excluded.origin_device,              deleted = excluded.deleted",
        )
        .bind(spec.collection_id)
        .bind(source_id)
        .bind(spec.name)
        .bind(spec.kind)
        .bind(spec.rule)
        .bind(spec.hlc)
        .bind(spec.origin_device)
        .bind(spec.deleted)
        .execute(tx.as_mut())
        .await?;
        Ok(())
    }

    /// Whether one event id is already in the `sync_events` log (the
    /// per-event idempotency key mobile's `event_exists` mirrors).
    pub async fn sync_event_exists(&self, event_id: &str) -> Result<bool, DbError> {
        let count =
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM sync_events WHERE event_id = ?")
                .bind(event_id)
                .fetch_one(&self.pool)
                .await?;
        Ok(count > 0)
    }

    /// Log `seq` of one event id (`None` when the event is not in the log).
    /// Cursors are `seq` values and only the log's author knows them, so the
    /// receiver turns an ACKed event id back into a cursor with this.
    pub async fn sync_event_seq(&self, event_id: &str) -> Result<Option<i64>, DbError> {
        let seq = sqlx::query_scalar::<_, i64>("SELECT seq FROM sync_events WHERE event_id = ?")
            .bind(event_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(seq)
    }

    /// Every tombstone-stub id of one kind in `source_id` (GC candidates).
    pub async fn tombstoned_ids(
        &self,
        kind: &str,
        source_id: &str,
    ) -> Result<Vec<String>, DbError> {
        let (table, id_col) = entity_table(kind).ok_or_else(|| {
            DbError::from(sqlx::Error::Protocol(format!(
                "unknown entity kind: {kind}"
            )))
        })?;
        let sql = format!(
            "SELECT {id_col} FROM {table} WHERE source_id = ? AND deleted = 1 ORDER BY rowid"
        );
        let rows = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql.clone()))
            .bind(source_id)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows)
    }

    /// The newest `op = delete` log entry for one entity, as
    /// `(seq, author_device)` — the GC quorum target peers must have acked.
    pub async fn latest_delete_op(
        &self,
        kind: &str,
        entity_id: &str,
    ) -> Result<Option<(i64, String)>, DbError> {
        let row = sqlx::query(
            "SELECT seq, device_id FROM sync_events WHERE entity_kind = ? AND entity_id = ?              AND op = 'delete' ORDER BY seq DESC LIMIT 1",
        )
        .bind(kind)
        .bind(entity_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else { return Ok(None) };
        Ok(Some((get_i64(&row, "seq")?, get_str(&row, "device_id")?)))
    }

    /// Hard-remove one tombstone-stub row after its GC quorum is complete
    /// (Phase B2/D8). Membership/link/relation children cascade via FK. The
    /// expanded FTS row (ADR-0109 Phase 1) is removed in the same
    /// transaction for captures; the migration's AFTER DELETE trigger covers
    /// the same cleanup.
    pub async fn delete_purged_tx(
        &self,
        tx: &mut sqlx::sqlite::SqliteTransaction<'_>,
        kind: &str,
        source_id: &str,
        entity_id: &str,
    ) -> Result<bool, DbError> {
        let (table, id_col) = entity_table(kind).ok_or_else(|| {
            DbError::from(sqlx::Error::Protocol(format!(
                "unknown entity kind: {kind}"
            )))
        })?;
        let sql =
            format!("DELETE FROM {table} WHERE source_id = ? AND {id_col} = ? AND deleted = 1");
        let result = sqlx::query(sqlx::AssertSqlSafe(sql.clone()))
            .bind(source_id)
            .bind(entity_id)
            .execute(tx.as_mut())
            .await?;
        let purged = result.rows_affected() > 0;
        if purged && kind == "capture" {
            self.delete_capture_fts_tx(tx, entity_id).await?;
        }
        Ok(purged)
    }

    /// Register or refresh one paired peer (public material only).
    pub async fn upsert_paired_device(
        &self,
        device_id: &str,
        label: &str,
        x25519_public: &[u8],
        node_id: Option<&str>,
        server_url: Option<&str>,
    ) -> Result<(), DbError> {
        sqlx::query(
            "INSERT INTO paired_devices (device_id, label, x25519_public, node_id, server_url)              VALUES (?, ?, ?, ?, ?)              ON CONFLICT(device_id) DO UPDATE SET label = excluded.label,              x25519_public = excluded.x25519_public, node_id = excluded.node_id,              server_url = excluded.server_url",
        )
        .bind(device_id)
        .bind(label)
        .bind(x25519_public)
        .bind(node_id)
        .bind(server_url)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// All paired peers, pairing order.
    pub async fn list_paired_devices(&self) -> Result<Vec<PairedDeviceRow>, DbError> {
        let rows = sqlx::query(
            "SELECT device_id, label, node_id, server_url FROM paired_devices              ORDER BY paired_at, device_id",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(PairedDeviceRow {
                    device_id: get_str(row, "device_id")?,
                    label: get_str(row, "label")?,
                    node_id: get_opt_str(row, "node_id")?,
                    server_url: get_opt_str(row, "server_url")?,
                })
            })
            .collect()
    }

    /// Paired peer device ids — the GC quorum set for tombstone pruning.
    pub async fn paired_device_ids(&self) -> Result<Vec<String>, DbError> {
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT device_id FROM paired_devices ORDER BY device_id",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    /// Remove one peer from the pairing (and thus from the GC quorum, so a
    /// lost phone can never deadlock tombstone pruning — ADR-0005 §5). Also
    /// clears that peer's resume cursor so re-pairing after a wipe replays
    /// full history from seq 0.
    pub async fn remove_paired_device(&self, device_id: &str) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query("DELETE FROM paired_devices WHERE device_id = ?")
            .bind(device_id)
            .execute(tx.as_mut())
            .await?;
        sqlx::query("DELETE FROM vault_meta WHERE key = ?")
            .bind(format!("{CURSOR_PREFIX}{device_id}"))
            .execute(tx.as_mut())
            .await?;
        tx.commit().await?;
        Ok(result.rows_affected() > 0)
    }

    /// Remove every paired peer (ADR-0090 erase-and-pair: the fresh
    /// workspace under the peer vault starts with no pairings, mirroring
    /// mobile's delete-and-reopen). Per-peer cursors are dropped by
    /// [`Self::clear_source_data`] for the local source.
    pub async fn clear_all_paired_devices(&self) -> Result<(), DbError> {
        sqlx::query("DELETE FROM paired_devices")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The per-peer sync cursor from `vault_meta` (`0` when absent). A
    /// non-integer stored value is reported, never silently zeroed — same
    /// rule as mobile's `essencia-transport::cursor::get_cursor`.
    pub async fn get_cursor(&self, peer_id: &str) -> Result<i64, DbError> {
        let raw = self
            .get_vault_meta(&format!("{CURSOR_PREFIX}{peer_id}"))
            .await?;
        match raw {
            None => Ok(0),
            Some(raw) => raw.parse::<i64>().map_err(|_| {
                DbError::from(sqlx::Error::Protocol(format!(
                    "corrupt sync cursor for peer '{peer_id}'"
                )))
            }),
        }
    }

    /// Move one peer's cursor forward, monotonically. ACKs of older events
    /// are ignored (`false`), so a replayed ack can never rewind a peer.
    pub async fn advance_cursor(&self, peer_id: &str, seq: i64) -> Result<bool, DbError> {
        let current = self.get_cursor(peer_id).await?;
        if seq <= current {
            return Ok(false);
        }
        self.set_vault_meta(&format!("{CURSOR_PREFIX}{peer_id}"), &seq.to_string())
            .await?;
        Ok(true)
    }

    /// Raw task rows linked to one capture, tombstones included (D8 purge
    /// pre-read: linked UUID-ID tasks are tombstoned alongside the capture).
    pub async fn tasks_for_capture(
        &self,
        source_id: &str,
        capture_id: &str,
    ) -> Result<Vec<DbTask>, DbError> {
        let rows = sqlx::query(
            "SELECT task_id, source_id, title, due_label, status, capture_id, remote_id,              sync_state, remote_updated_at, raw_payload_json, due_at FROM tasks              WHERE source_id = ? AND capture_id = ? ORDER BY rowid",
        )
        .bind(source_id)
        .bind(capture_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(DbTask {
                    task_id: get_str(row, "task_id")?,
                    source_id: get_str(row, "source_id")?,
                    title: get_str(row, "title")?,
                    due_label: get_str(row, "due_label")?,
                    status: get_str(row, "status")?,
                    capture_id: get_opt_str(row, "capture_id")?,
                    remote_id: get_opt_str(row, "remote_id")?,
                    sync_state: get_str(row, "sync_state")?,
                    remote_updated_at: get_opt_str(row, "remote_updated_at")?,
                    raw_payload_json: get_opt_str(row, "raw_payload_json")?,
                    due_at: get_opt_str(row, "due_at")?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "queries_tests.rs"]
mod tests;
