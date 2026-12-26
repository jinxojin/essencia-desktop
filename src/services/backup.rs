//! Layer-5 workspace backup export/import-merge (ADR-0075, ADR-0096).
//!
//! Export extends the Markdown + `backup.json` tree from
//! [`super::export`] with an optional `media/<hash>` sidecar: every
//! BLAKE3 blob referenced by an active or trashed capture
//! (`image_asset` / `audio_asset`) that is present in the store's
//! [`BlobStore`] is verified against its content address and copied to
//! `<export_dir>/media/<hash>`. `include_media` defaults to `true`.
//!
//! Import-merge reads a `backup.json` folder (or the file itself),
//! accepting both the Desktop `WorkspaceSnapshot` schema and the
//! Mobile `essencia-core::backup` schema, and merges records by id
//! into the local workspace without ever wiping existing data.
//! Identical records are skipped (idempotent re-imports dual-write
//! nothing); changed or new records go through the store's normal
//! save paths, which dual-write sealed `sync_events` for UUID rows.
//! A sibling `media/` directory, when present, is ingested into the
//! blob store after BLAKE3 verification — corrupt or mismatched
//! files are skipped and reported, never stored.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;
use tokio::fs;

use super::blobs::is_blob_hash;
use super::core::backup::BackupSnapshot as MobileBackupSnapshot;
use super::core::domain::{
    Capture as CoreCapture, CaptureKind as CoreCaptureKind, CollectionKind as CoreCollectionKind,
    TaskStatus as CoreTaskStatus,
};
use super::datetime;
use super::export::ExportSummary;
use super::store::{SpaceStore, WorkspaceData, WorkspaceSnapshot};
use super::{
    CaptureRecord, CollectionRecord, EventRecord, ExtractedLinkRecord, ServiceCaptureKind,
    ServiceTaskStatus, TaskRecord,
};

/// Sidecar subdirectory of a backup folder holding `media/<hash>` blobs.
pub const MEDIA_DIR: &str = "media";

/// Whether an export also copies the `media/<hash>` sidecar (ADR-0096).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackupExportOptions {
    /// Copy every referenced, verifiable blob into `media/<hash>`.
    pub include_media: bool,
}

impl Default for BackupExportOptions {
    /// Media sidecar ON by default (ADR-0096).
    fn default() -> Self {
        Self {
            include_media: true,
        }
    }
}

/// Result counts of one backup export with its media sidecar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupExportSummary {
    /// The text-tree export (folder, captures, tasks, collections, events).
    pub export: ExportSummary,
    /// Distinct referenced media hashes in the workspace.
    pub media_referenced: usize,
    /// Blobs verified and copied into `media/<hash>`.
    pub media_exported: usize,
    /// Referenced blobs skipped (absent from the blob store, tampered,
    /// or media inclusion turned off).
    pub media_skipped: usize,
}

/// Export the workspace, optionally copying the `media/<hash>` sidecar.
/// Blobs are verified against their BLAKE3 content address before
/// copying; missing or tampered blobs are skipped and counted, never
/// copied. The text tree itself always matches
/// [`super::export::export_workspace_backup`].
pub async fn export_workspace_backup_with_media(
    store: &SpaceStore,
    exports_root: &Path,
    now: NaiveDateTime,
    include_media: bool,
) -> Result<BackupExportSummary, String> {
    let export = super::export::export_workspace_backup(store, exports_root, now).await?;
    let hashes = store
        .referenced_media_hashes()
        .await
        .map_err(|err| format!("collect referenced media failed: {err}"))?;
    let referenced = hashes.len();
    if !include_media {
        return Ok(BackupExportSummary {
            export,
            media_referenced: referenced,
            media_exported: 0,
            media_skipped: referenced,
        });
    }
    let mut exported = 0usize;
    let mut skipped = 0usize;
    if !hashes.is_empty() {
        let media_dir = export.folder.join(MEDIA_DIR);
        fs::create_dir_all(&media_dir)
            .await
            .map_err(|err| format!("create media folder failed: {err}"))?;
        for hash in &hashes {
            match store.blob_store().verify_and_read(hash) {
                Ok(bytes) => {
                    let path = media_dir.join(hash);
                    match fs::write(&path, &bytes).await {
                        Ok(()) => exported += 1,
                        Err(_) => skipped += 1,
                    }
                }
                Err(_) => skipped += 1,
            }
        }
    }
    Ok(BackupExportSummary {
        export,
        media_referenced: referenced,
        media_exported: exported,
        media_skipped: skipped,
    })
}

/// Per-kind counts of one import-merge: only records actually applied
/// (new or changed) are counted; identical re-imports count zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BackupImportSummary {
    /// Active captures applied.
    pub captures: usize,
    /// Trashed captures applied (restored into Trash).
    pub trashed_captures: usize,
    /// Tasks applied.
    pub tasks: usize,
    /// Collections applied.
    pub collections: usize,
    /// Calendar events applied.
    pub events: usize,
    /// Distinct media hashes referenced by the imported captures.
    pub media_referenced: usize,
    /// Blobs newly ingested into the blob store (verified).
    pub media_imported: usize,
    /// Referenced blobs skipped (missing sidecar file, corrupt bytes,
    /// or already present and verified).
    pub media_skipped: usize,
}

/// Normalized unified payload both backup schemas convert into.
#[derive(Debug, Default)]
struct ImportPayload {
    captures: Vec<CaptureRecord>,
    trashed_captures: Vec<CaptureRecord>,
    tasks: Vec<TaskRecord>,
    collections: Vec<CollectionRecord>,
    events: Vec<EventRecord>,
    media_hashes: Vec<String>,
}

/// The blob hash a media-bearing field value addresses, if any: a bare
/// hash, or a path whose file name is a hash (blob-store resolution).
fn media_hash_of(value: Option<&str>) -> Option<String> {
    let value = value?;
    if is_blob_hash(value) {
        return Some(value.to_owned());
    }
    let name = Path::new(value).file_name()?.to_str()?;
    is_blob_hash(name).then(|| name.to_owned())
}

/// Comparison key for a media field: its content hash when it has one,
/// otherwise the raw value (sample keys, device paths).
fn normalized_media(value: &Option<String>) -> Option<String> {
    media_hash_of(value.as_deref()).or_else(|| value.clone())
}

fn collect_media_hashes(records: &[CaptureRecord]) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut hashes = Vec::new();
    for record in records {
        for value in [record.image_asset.as_deref(), record.audio_path.as_deref()]
            .into_iter()
            .flatten()
        {
            if let Some(hash) = media_hash_of(Some(value))
                && seen.insert(hash.clone())
            {
                hashes.push(hash);
            }
        }
    }
    hashes
}

/// Convert a Desktop-format snapshot into the unified payload.
fn desktop_payload(data: WorkspaceData) -> ImportPayload {
    let mut hashes = collect_media_hashes(&data.captures);
    for hash in collect_media_hashes(&data.trashed_captures) {
        if !hashes.contains(&hash) {
            hashes.push(hash);
        }
    }
    ImportPayload {
        captures: data.captures,
        trashed_captures: data.trashed_captures,
        tasks: data.tasks,
        collections: data.collections,
        events: data.events,
        media_hashes: hashes,
    }
}

fn mobile_capture_kind(kind: CoreCaptureKind) -> ServiceCaptureKind {
    match kind {
        CoreCaptureKind::Note => ServiceCaptureKind::Note,
        CoreCaptureKind::Voice => ServiceCaptureKind::Voice,
        CoreCaptureKind::Screenshot => ServiceCaptureKind::Screenshot,
        CoreCaptureKind::Web => ServiceCaptureKind::Web,
    }
}

fn mobile_task_status(status: CoreTaskStatus) -> ServiceTaskStatus {
    match status {
        CoreTaskStatus::Upcoming => ServiceTaskStatus::Upcoming,
        CoreTaskStatus::Overdue => ServiceTaskStatus::Overdue,
        CoreTaskStatus::Completed => ServiceTaskStatus::Completed,
    }
}

fn mobile_capture(capture: &CoreCapture, trashed_fallback: Option<&str>) -> CaptureRecord {
    let now = datetime::now_local();
    let created_label = capture
        .created_at
        .as_deref()
        .and_then(datetime::parse_local_iso)
        .map(|created| datetime::format_created_label(created, now))
        .unwrap_or_default();
    CaptureRecord {
        id: capture.id.as_str().to_owned(),
        kind: mobile_capture_kind(capture.kind),
        title: capture.title.clone(),
        summary: capture.summary.clone(),
        body: capture.body.clone(),
        audio_duration: capture.audio_duration.clone(),
        image_caption: capture.image_caption.clone(),
        image_asset: capture.image_asset.clone(),
        // The BLAKE3 audio hash rides `audio_path` when present: the
        // store's ingest pipeline passes hash values through as the
        // `audio_asset` wire value, and resolves them back to local
        // blob paths on read.
        audio_path: capture
            .audio_asset
            .clone()
            .or_else(|| capture.audio_path.clone()),
        transcript: capture.transcript.clone(),
        ai_status: capture.ai_status.clone(),
        ai_discarded_image: capture.ai_discarded_image,
        tags: capture.tags.clone(),
        links: capture
            .links
            .iter()
            .map(|link| ExtractedLinkRecord {
                url: link.url.clone(),
                title: link.title.clone(),
                domain: link.domain.clone(),
            })
            .collect(),
        collection_ids: capture
            .collection_ids
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
        related_ids: Vec::new(),
        created_label,
        created_at: capture.created_at.clone(),
        deleted_at: capture
            .trashed_at
            .clone()
            .or_else(|| trashed_fallback.map(str::to_owned)),
    }
}

/// Convert a Mobile (`essencia-core::backup`) snapshot into the unified
/// payload. Collection membership is capture-side in the core schema,
/// so desktop `capture_ids` start empty and are reconciled after the
/// captures land.
fn mobile_payload(data: super::core::backup::WorkspaceBackup) -> ImportPayload {
    let stamp = datetime::format_local_iso(datetime::now_local());
    let captures: Vec<CaptureRecord> = data
        .captures
        .iter()
        .map(|capture| mobile_capture(capture, None))
        .collect();
    let trashed_captures: Vec<CaptureRecord> = data
        .trashed_captures
        .iter()
        .map(|capture| mobile_capture(capture, Some(stamp.as_str())))
        .collect();
    let mut hashes = collect_media_hashes(&captures);
    for hash in collect_media_hashes(&trashed_captures) {
        if !hashes.contains(&hash) {
            hashes.push(hash);
        }
    }
    // The core media list is authoritative (valid hashes only).
    if !data.media_hashes().is_empty() {
        hashes = data.media_hashes();
    }
    ImportPayload {
        captures,
        trashed_captures,
        tasks: data
            .tasks
            .iter()
            .map(|task| TaskRecord {
                id: task.id.as_str().to_owned(),
                title: task.title.clone(),
                due_label: task.due_label.clone(),
                status: mobile_task_status(task.status),
                capture_id: task.capture_id.as_ref().map(|id| id.as_str().to_owned()),
                priority: None,
                updated_at: None,
                due_at: task.due_at.clone(),
            })
            .collect(),
        collections: data
            .collections
            .iter()
            .map(|collection| CollectionRecord {
                id: collection.id.as_str().to_owned(),
                name: collection.name.clone(),
                smart: collection.kind == CoreCollectionKind::Smart,
                rule: collection.rule.clone(),
                capture_ids: Vec::new(),
            })
            .collect(),
        events: data
            .events
            .iter()
            .map(|event| EventRecord {
                id: event.id.as_str().to_owned(),
                title: event.title.clone(),
                time_label: event.time_label.clone(),
                location: event.location.clone(),
            })
            .collect(),
        media_hashes: hashes,
    }
}

/// Parse a `backup.json` payload in either schema. Desktop is tried
/// first (its `preferences` requirement makes it unambiguous); Mobile
/// snapshots then parse through the shared core types and validate
/// every entity id before anything is applied (ADR-0075).
fn parse_backup_json(json: &str) -> Result<ImportPayload, String> {
    if let Ok(snapshot) = serde_json::from_str::<WorkspaceSnapshot>(json) {
        if snapshot.version != WorkspaceSnapshot::CURRENT_VERSION {
            return Err(format!(
                "invalid backup: unsupported snapshot version {}",
                snapshot.version
            ));
        }
        return Ok(desktop_payload(snapshot.data));
    }
    let snapshot = MobileBackupSnapshot::from_json(json)
        .map_err(|err| format!("invalid backup: not a recognized backup.json: {err}"))?;
    snapshot
        .data
        .validate_ids()
        .map_err(|err| format!("invalid backup: {err}"))?;
    Ok(mobile_payload(snapshot.data))
}

fn sorted(values: &[String]) -> Vec<String> {
    let mut values = values.to_vec();
    values.sort();
    values
}

/// Content equivalence for import idempotency: creation labels and the
/// exact trash stamp are read-time derivations, so they never force a
/// re-apply; media fields compare by content hash.
fn captures_equivalent(a: &CaptureRecord, b: &CaptureRecord) -> bool {
    a.id == b.id
        && a.kind == b.kind
        && a.title == b.title
        && a.summary == b.summary
        && a.body == b.body
        && a.audio_duration == b.audio_duration
        && a.image_caption == b.image_caption
        && normalized_media(&a.image_asset) == normalized_media(&b.image_asset)
        && normalized_media(&a.audio_path) == normalized_media(&b.audio_path)
        && a.transcript == b.transcript
        && a.ai_status == b.ai_status
        && a.ai_discarded_image == b.ai_discarded_image
        && a.tags == b.tags
        && a.links == b.links
        && sorted(&a.collection_ids) == sorted(&b.collection_ids)
        && sorted(&a.related_ids) == sorted(&b.related_ids)
        && a.created_at == b.created_at
        && a.deleted_at.is_some() == b.deleted_at.is_some()
}

fn tasks_equivalent(a: &TaskRecord, b: &TaskRecord) -> bool {
    // Overdue is derived at read time from `due_at`; compare open vs
    // completed for dated tasks, the stored status otherwise.
    let status_key = |task: &TaskRecord| {
        if task.due_at.is_some() && task.status != ServiceTaskStatus::Completed {
            "open".to_owned()
        } else {
            format!("{:?}", task.status)
        }
    };
    let due_key = |task: &TaskRecord| {
        if task.due_at.is_some() {
            String::new()
        } else {
            task.due_label.clone()
        }
    };
    a.id == b.id
        && a.title == b.title
        && status_key(a) == status_key(b)
        && due_key(a) == due_key(b)
        && a.capture_id == b.capture_id
        && a.due_at == b.due_at
}

fn collections_equivalent(a: &CollectionRecord, b: &CollectionRecord) -> bool {
    a.id == b.id && a.name == b.name && a.smart == b.smart && a.rule == b.rule
}

/// Resolve the import source: a backup folder (holding `backup.json`
/// plus an optional sibling `media/`) or a direct `backup.json` path.
fn resolve_import_source(source: &Path) -> Result<(PathBuf, PathBuf), String> {
    if source.is_file() {
        let folder = source
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        return Ok((source.to_path_buf(), folder.join(MEDIA_DIR)));
    }
    if source.is_dir() {
        return Ok((source.join("backup.json"), source.join(MEDIA_DIR)));
    }
    Err(format!(
        "invalid backup: {} does not exist",
        source.display()
    ))
}

/// Ingest verified sidecar blobs for every referenced hash. Already
/// present-and-verified blobs and corrupt/missing files are skipped
/// (counted, never stored).
async fn ingest_media(
    store: &SpaceStore,
    media_dir: &Path,
    hashes: &[String],
    summary: &mut BackupImportSummary,
) {
    let blobs = store.blob_store();
    for hash in hashes {
        // Idempotent: a blob already present and verifying needs no work.
        if blobs.exists(hash)
            && let Ok(bytes) = blobs.verify_and_read(hash)
            && super::core::crypto::content_hash(&bytes) == *hash
        {
            summary.media_skipped += 1;
            continue;
        }
        let candidate = media_dir.join(hash);
        let ingested = match fs::read(&candidate).await {
            Ok(bytes) if super::core::crypto::content_hash(&bytes) == *hash => {
                blobs.put_bytes(&bytes).is_ok_and(|stored| stored == *hash)
            }
            _ => false,
        };
        if ingested {
            summary.media_imported += 1;
        } else {
            summary.media_skipped += 1;
        }
    }
}

/// Import-merge a backup folder/file into `store` (ADR-0075): records
/// merge by id through the store's save paths (dual-writing sealed
/// `sync_events` for UUID rows), existing workspace data is never
/// wiped, and identical re-imports apply nothing. Media sidecar
/// blobs are BLAKE3-verified before ingest.
pub async fn import_backup_merge(
    store: &SpaceStore,
    source: &Path,
) -> Result<BackupImportSummary, String> {
    let (json_path, media_dir) = resolve_import_source(source)?;
    let json = fs::read_to_string(&json_path)
        .await
        .map_err(|err| format!("read {} failed: {err}", json_path.display()))?;
    let payload = parse_backup_json(&json)?;
    let mut summary = BackupImportSummary {
        media_referenced: payload.media_hashes.len(),
        ..BackupImportSummary::default()
    };

    ingest_media(store, &media_dir, &payload.media_hashes, &mut summary).await;

    let load = || store.load_workspace();
    let err = |context: &str| {
        let context = context.to_owned();
        move |e: super::StoreError| format!("{context} failed: {e}")
    };

    // Collections first (empty memberships): captures reference them.
    let existing = load().await.map_err(err("load workspace"))?;
    for collection in &payload.collections {
        if existing
            .collections
            .iter()
            .any(|current| collections_equivalent(current, collection))
        {
            continue;
        }
        let mut shell = collection.clone();
        shell.capture_ids.clear();
        store
            .save_collection(super::LOCAL_SOURCE_ID, &shell)
            .await
            .map_err(err("save collection"))?;
        summary.collections += 1;
    }

    // Captures (active, then trashed).
    let existing = load().await.map_err(err("load workspace"))?;
    for capture in &payload.captures {
        if existing
            .captures
            .iter()
            .any(|current| captures_equivalent(current, capture))
        {
            continue;
        }
        store
            .save_capture(super::LOCAL_SOURCE_ID, capture)
            .await
            .map_err(err("save capture"))?;
        summary.captures += 1;
    }
    let existing = load().await.map_err(err("load workspace"))?;
    for capture in &payload.trashed_captures {
        if existing
            .trashed_captures
            .iter()
            .any(|current| captures_equivalent(current, capture))
        {
            continue;
        }
        store
            .save_capture(super::LOCAL_SOURCE_ID, capture)
            .await
            .map_err(err("save capture"))?;
        // `save_capture` stores rows active; trash stamps the row into
        // Trash (a no-op when the row is already trashed). Keep the backup's
        // original stamp so the 30-day purge clock and the sealed
        // `trashed_at` sync event match what mobile would have written.
        let stamp = capture.deleted_at.clone();
        let ok = match &stamp {
            Some(stamp) => {
                store
                    .trash_capture_at(super::LOCAL_SOURCE_ID, &capture.id, stamp)
                    .await
            }
            None => {
                store
                    .trash_capture(super::LOCAL_SOURCE_ID, &capture.id)
                    .await
            }
        };
        // A failed re-trash would silently leave an "imported trashed"
        // capture active in Library and search, so surface it.
        ok.map_err(err("trash imported capture"))?;
        summary.trashed_captures += 1;
    }

    // Tasks, then events.
    let existing_tasks = store
        .load_all_tasks()
        .await
        .map_err(err("load all tasks"))?;
    for task in &payload.tasks {
        if existing_tasks
            .iter()
            .any(|current| tasks_equivalent(current, task))
        {
            continue;
        }
        store
            .save_task(super::LOCAL_SOURCE_ID, task)
            .await
            .map_err(err("save task"))?;
        summary.tasks += 1;
    }
    let existing = load().await.map_err(err("load workspace"))?;
    for event in &payload.events {
        if existing.events.iter().any(|current| current == event) {
            continue;
        }
        store
            .save_event(super::LOCAL_SOURCE_ID, event)
            .await
            .map_err(err("save event"))?;
        summary.events += 1;
    }

    // Memberships last: desktop lists are authoritative when present,
    // otherwise membership derives from the captures' `collection_ids`.
    let existing = load().await.map_err(err("load workspace"))?;
    for collection in &payload.collections {
        let desired = if collection.capture_ids.is_empty() {
            payload
                .captures
                .iter()
                .chain(payload.trashed_captures.iter())
                .filter(|capture| capture.collection_ids.contains(&collection.id))
                .map(|capture| capture.id.clone())
                .collect::<Vec<_>>()
        } else {
            collection.capture_ids.clone()
        };
        let current = existing
            .collections
            .iter()
            .find(|current| current.id == collection.id)
            .map(|current| sorted(&current.capture_ids))
            .unwrap_or_default();
        if sorted(&desired) == current {
            continue;
        }
        let mut record = collection.clone();
        record.capture_ids = desired;
        store
            .save_collection(super::LOCAL_SOURCE_ID, &record)
            .await
            .map_err(err("save collection memberships"))?;
    }

    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::blobs::BlobStore;
    use crate::services::core::domain::{CaptureKind, Collection, CollectionKind, SyncStamp};
    use crate::services::core::ids::EntityId;
    use crate::services::store::StoreOpenMode;
    use crate::services::{DEFAULT_AI_STATUS, MemorySyncSecretStore, ServiceTaskStatus};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_root(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .subsec_nanos();
        let dir = std::env::temp_dir().join(format!(
            "oe-backup-{tag}-{}-{nanos}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp root");
        dir
    }

    async fn isolated_store(blob_root: &Path) -> SpaceStore {
        SpaceStore::open_with_blobs(
            StoreOpenMode::InMemory,
            Arc::new(MemorySyncSecretStore::new()),
            Arc::new(BlobStore::new(blob_root.to_path_buf())),
        )
        .await
        .expect("isolated store")
    }

    fn now() -> NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(2026, 12, 12)
            .expect("fixture date")
            .and_hms_opt(9, 30, 0)
            .expect("fixture time")
    }

    fn fixture_capture(id: &str, image_hash: &str, audio_hash: &str) -> CaptureRecord {
        CaptureRecord {
            id: id.to_owned(),
            kind: ServiceCaptureKind::Voice,
            title: "Backup merge voice note".to_owned(),
            summary: "Merge me".to_owned(),
            body: "Body survives the merge.".to_owned(),
            audio_duration: Some("0:42".to_owned()),
            image_caption: None,
            image_asset: Some(image_hash.to_owned()),
            audio_path: Some(audio_hash.to_owned()),
            transcript: Some("hello merge".to_owned()),
            ai_status: DEFAULT_AI_STATUS.to_owned(),
            ai_discarded_image: false,
            tags: vec!["merge".to_owned()],
            links: Vec::new(),
            collection_ids: Vec::new(),
            related_ids: Vec::new(),
            created_label: "today".to_owned(),
            created_at: Some("2026-12-12T09:00:00".to_owned()),
            deleted_at: None,
        }
    }

    /// Seed a source store holding one capture with two blobs, one
    /// collection, one task, and one event; returns their ids/hashes.
    async fn seeded_source(
        blob_root: &Path,
    ) -> (SpaceStore, String, String, String, String, String, String) {
        let store = isolated_store(blob_root).await;
        let image_hash = store
            .blob_store()
            .put_bytes(b"image-bytes")
            .expect("put image");
        let audio_hash = store
            .blob_store()
            .put_bytes(b"audio-bytes")
            .expect("put audio");
        let capture_id = EntityId::new().as_str().to_owned();
        let collection_id = EntityId::new().as_str().to_owned();
        let task_id = EntityId::new().as_str().to_owned();
        let event_id = EntityId::new().as_str().to_owned();

        store
            .save_collection(
                super::super::LOCAL_SOURCE_ID,
                &CollectionRecord {
                    id: collection_id.clone(),
                    name: "Merge box".to_owned(),
                    smart: false,
                    rule: None,
                    capture_ids: Vec::new(),
                },
            )
            .await
            .expect("save collection");
        let mut capture = fixture_capture(&capture_id, &image_hash, &audio_hash);
        capture.collection_ids = vec![collection_id.clone()];
        store
            .save_capture(super::super::LOCAL_SOURCE_ID, &capture)
            .await
            .expect("save capture");
        store
            .save_task(
                super::super::LOCAL_SOURCE_ID,
                &TaskRecord {
                    id: task_id.clone(),
                    title: "Merge task".to_owned(),
                    due_label: String::new(),
                    status: ServiceTaskStatus::Upcoming,
                    capture_id: Some(capture_id.clone()),
                    priority: None,
                    updated_at: None,
                    due_at: None,
                },
            )
            .await
            .expect("save task");
        store
            .save_event(
                super::super::LOCAL_SOURCE_ID,
                &EventRecord {
                    id: event_id.clone(),
                    title: "Merge event".to_owned(),
                    time_label: "10:00".to_owned(),
                    location: "Room B".to_owned(),
                },
            )
            .await
            .expect("save event");
        (
            store,
            capture_id,
            collection_id,
            task_id,
            event_id,
            image_hash,
            audio_hash,
        )
    }

    #[tokio::test]
    async fn export_with_media_copies_verified_sidecar_blobs() {
        let root = temp_root("export-media");
        let (store, _cap, _col, _task, _event, image_hash, audio_hash) =
            seeded_source(&root.join("blobs")).await;

        let summary =
            export_workspace_backup_with_media(&store, &root.join("exports"), now(), true)
                .await
                .expect("export with media");
        assert_eq!(summary.media_referenced, 2);
        assert_eq!(summary.media_exported, 2);
        assert_eq!(summary.media_skipped, 0);
        let media = summary.export.folder.join(MEDIA_DIR);
        assert_eq!(
            std::fs::read(media.join(&image_hash)).expect("image sidecar"),
            b"image-bytes"
        );
        assert_eq!(
            std::fs::read(media.join(&audio_hash)).expect("audio sidecar"),
            b"audio-bytes"
        );
        assert!(summary.export.folder.join("backup.json").exists());

        // Media off: no sidecar directory, honest zero.
        let off = export_workspace_backup_with_media(
            &store,
            &root.join("exports-off"),
            now() + chrono::Duration::seconds(1),
            false,
        )
        .await
        .expect("export without media");
        assert_eq!(off.media_referenced, 2);
        assert_eq!(off.media_exported, 0);
        assert_eq!(off.media_skipped, 2);
        assert!(!off.export.folder.join(MEDIA_DIR).exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn import_merge_is_idempotent_and_never_wipes_existing_data() {
        let root = temp_root("merge");
        let (source, capture_id, collection_id, _task, _event, image_hash, audio_hash) =
            seeded_source(&root.join("blobs-src")).await;
        let exported =
            export_workspace_backup_with_media(&source, &root.join("exports"), now(), true)
                .await
                .expect("export");

        let dest = isolated_store(&root.join("blobs-dst")).await;
        // Pre-existing local-only record must survive the merge.
        let keep_id = EntityId::new().as_str().to_owned();
        let mut keep = fixture_capture(&keep_id, "ignored-image-key", "ignored-audio");
        keep.title = "Keep local only".to_owned();
        keep.image_asset = None;
        keep.audio_path = None;
        dest.save_capture(super::super::LOCAL_SOURCE_ID, &keep)
            .await
            .expect("save keep capture");
        let events_before = dest.database().count_sync_events().await.expect("count");

        let summary = import_backup_merge(&dest, &exported.export.folder)
            .await
            .expect("import merge");
        assert_eq!(summary.captures, 1);
        assert_eq!(summary.collections, 1);
        assert_eq!(summary.tasks, 1);
        assert_eq!(summary.events, 1);
        assert_eq!(summary.media_referenced, 2);
        assert_eq!(summary.media_imported, 2);
        assert_eq!(summary.media_skipped, 0);

        let workspace = dest.load_workspace().await.expect("load dest");
        assert!(
            workspace.captures.iter().any(|c| c.id == keep_id),
            "existing local data survived"
        );
        let merged = workspace
            .captures
            .iter()
            .find(|c| c.id == capture_id)
            .expect("merged capture present");
        assert_eq!(merged.title, "Backup merge voice note");
        assert_eq!(merged.collection_ids, vec![collection_id.clone()]);
        let merged_collection = workspace
            .collections
            .iter()
            .find(|c| c.name == "Merge box")
            .expect("merged collection");
        assert_eq!(merged_collection.id, collection_id);
        assert_eq!(merged_collection.capture_ids, vec![capture_id.clone()]);
        assert_eq!(
            dest.blob_store()
                .verify_and_read(&image_hash)
                .expect("image blob"),
            b"image-bytes"
        );
        assert_eq!(
            dest.blob_store()
                .verify_and_read(&audio_hash)
                .expect("audio blob"),
            b"audio-bytes"
        );
        let events_after = dest.database().count_sync_events().await.expect("count");
        assert!(
            events_after > events_before,
            "import dual-wrote sealed sync_events ({events_before} -> {events_after})"
        );

        // Idempotent re-import: nothing applied, nothing re-stored.
        let again = import_backup_merge(&dest, &exported.export.folder)
            .await
            .expect("re-import");
        assert_eq!(again.captures, 0);
        assert_eq!(again.trashed_captures, 0);
        assert_eq!(again.tasks, 0);
        assert_eq!(again.collections, 0);
        assert_eq!(again.events, 0);
        assert_eq!(again.media_imported, 0);
        assert_eq!(
            dest.database().count_sync_events().await.expect("count"),
            events_after,
            "re-import dual-wrote nothing"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    fn mobile_backup_json(corrupt_media: bool) -> (String, String, String, String) {
        let image_bytes = b"mobile-image".to_vec();
        let image_hash = super::super::core::crypto::content_hash(&image_bytes);
        let mut capture = CoreCapture::note("Mobile note", "from mobile", SyncStamp::legacy());
        capture.kind = CaptureKind::Voice;
        capture.image_asset = Some(image_hash.clone());
        capture.audio_asset = Some(super::super::core::crypto::content_hash(b"mobile-audio"));
        let audio_hash = capture.audio_asset.clone().expect("audio hash");
        let collection = Collection {
            id: EntityId::new(),
            source_id: "local".to_owned(),
            name: "Mobile box".to_owned(),
            kind: CollectionKind::Manual,
            rule: None,
            stamp: SyncStamp::legacy(),
        };
        capture.collection_ids = vec![collection.id.clone()];
        let capture_id = capture.id.as_str().to_owned();
        let collection_id = collection.id.as_str().to_owned();
        let task = super::super::core::domain::Task {
            id: EntityId::new(),
            source_id: "local".to_owned(),
            title: "Mobile task".to_owned(),
            due_at: None,
            due_label: String::new(),
            status: CoreTaskStatus::Upcoming,
            capture_id: Some(capture.id.clone()),
            stamp: SyncStamp::legacy(),
        };
        let backup = super::super::core::backup::WorkspaceBackup {
            captures: vec![capture],
            events: Vec::new(),
            tasks: vec![task],
            collections: vec![collection],
            trashed_captures: Vec::new(),
        };
        let json = backup.to_json().expect("mobile backup json");
        let _ = corrupt_media;
        (
            json,
            image_hash,
            audio_hash,
            format!("{capture_id}:{collection_id}"),
        )
    }

    #[tokio::test]
    async fn import_merge_accepts_mobile_backup_json_with_sidecar() {
        let root = temp_root("mobile");
        let (json, image_hash, _audio_hash, ids) = mobile_backup_json(false);
        let (capture_id, _collection_id) = {
            let mut parts = ids.split(':');
            (
                parts.next().expect("capture id").to_owned(),
                parts.next().expect("collection id").to_owned(),
            )
        };
        let folder = root.join("mobile-backup");
        std::fs::create_dir_all(folder.join(MEDIA_DIR)).expect("media dir");
        std::fs::write(folder.join("backup.json"), &json).expect("write backup.json");
        std::fs::write(folder.join(MEDIA_DIR).join(&image_hash), b"mobile-image")
            .expect("write image sidecar");
        // Audio sidecar deliberately absent: skipped, not fatal.

        let dest = isolated_store(&root.join("blobs-dst")).await;
        let summary = import_backup_merge(&dest, &folder)
            .await
            .expect("mobile import");
        assert_eq!(summary.captures, 1);
        assert_eq!(summary.tasks, 1);
        assert_eq!(summary.collections, 1);
        assert_eq!(summary.events, 0);
        assert_eq!(summary.media_referenced, 2);
        assert_eq!(summary.media_imported, 1);
        assert_eq!(summary.media_skipped, 1);

        let workspace = dest.load_workspace().await.expect("load dest");
        let merged = workspace
            .captures
            .iter()
            .find(|c| c.id == capture_id)
            .expect("mobile capture merged");
        assert_eq!(merged.title, "Mobile note");
        assert_eq!(merged.collection_ids.len(), 1);
        assert_eq!(
            dest.blob_store()
                .verify_and_read(&image_hash)
                .expect("image"),
            b"mobile-image"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn import_merge_preserves_the_original_trash_stamp() {
        let root = temp_root("trash-stamp");
        // A mobile-shaped backup whose trashed capture was binned long ago.
        let mut capture = CoreCapture::note("Old trash", "stamped weeks ago", SyncStamp::legacy());
        capture.trashed_at = Some("2026-11-01T08:00:00".to_owned());
        let capture_id = capture.id.as_str().to_owned();
        let backup = super::super::core::backup::WorkspaceBackup {
            captures: Vec::new(),
            events: Vec::new(),
            tasks: Vec::new(),
            collections: Vec::new(),
            trashed_captures: vec![capture],
        };
        let folder = root.join("trash-backup");
        std::fs::create_dir_all(&folder).expect("backup dir");
        std::fs::write(folder.join("backup.json"), backup.to_json().expect("json"))
            .expect("write backup.json");

        let dest = isolated_store(&root.join("blobs-dst")).await;
        let summary = import_backup_merge(&dest, &folder).await.expect("import");
        assert_eq!(summary.trashed_captures, 1);

        // Re-stamping "now" would restart the 30-day auto-purge clock and seal
        // a wrong `trashed_at` into the sync event, so the payload stamp must
        // survive the import verbatim (mobile carries it straight through).
        let row = dest
            .database()
            .get_capture(super::super::LOCAL_SOURCE_ID, &capture_id)
            .await
            .expect("get capture")
            .expect("trashed capture stored");
        assert_eq!(
            row.deleted_at.as_deref(),
            Some("2026-11-01T08:00:00"),
            "the backup's original trash stamp must be preserved"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn import_backup_merge_is_idempotent_for_tasks_on_trashed_captures() {
        let root = temp_root("trash-task-idempotent");
        let capture_id = EntityId::new().as_str().to_owned();
        let task_id = EntityId::new().as_str().to_owned();
        let mut capture = fixture_capture(&capture_id, "unused-image", "unused-audio");
        capture.title = "Trashed with task".to_owned();
        capture.image_asset = None;
        capture.audio_path = None;
        capture.deleted_at = Some(super::super::datetime::format_local_iso(
            super::super::datetime::now_local() - chrono::Duration::days(1),
        ));
        let backup = WorkspaceSnapshot {
            version: WorkspaceSnapshot::CURRENT_VERSION,
            data: WorkspaceData {
                captures: Vec::new(),
                trashed_captures: vec![capture],
                events: Vec::new(),
                tasks: vec![TaskRecord {
                    id: task_id.clone(),
                    title: "Task under trashed capture".to_owned(),
                    due_label: String::new(),
                    status: ServiceTaskStatus::Upcoming,
                    capture_id: Some(capture_id.clone()),
                    priority: None,
                    updated_at: None,
                    due_at: None,
                }],
                collections: Vec::new(),
                clipboard: None,
                preferences: crate::services::WorkspacePreferences::default(),
            },
        };
        let folder = root.join("trash-task-backup");
        std::fs::create_dir_all(&folder).expect("backup dir");
        std::fs::write(folder.join("backup.json"), backup.to_json().expect("json"))
            .expect("write backup.json");

        let dest = isolated_store(&root.join("blobs-dst")).await;
        let first = import_backup_merge(&dest, &folder)
            .await
            .expect("first import");
        assert_eq!(first.trashed_captures, 1);
        assert_eq!(first.tasks, 1);
        let events_after_first = dest
            .database()
            .count_sync_events()
            .await
            .expect("count sync events after first");

        let second = import_backup_merge(&dest, &folder)
            .await
            .expect("second import");
        assert_eq!(second.trashed_captures, 0);
        assert_eq!(second.tasks, 0);
        assert_eq!(
            dest.database()
                .count_sync_events()
                .await
                .expect("count sync events after second"),
            events_after_first,
            "re-importing a backup must not re-save tasks under trashed captures"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn import_merge_rejects_corrupt_media_sidecar() {
        let root = temp_root("corrupt");
        let (json, image_hash, _audio_hash, _ids) = mobile_backup_json(true);
        let folder = root.join("bad-backup");
        std::fs::create_dir_all(folder.join(MEDIA_DIR)).expect("media dir");
        std::fs::write(folder.join("backup.json"), &json).expect("write backup.json");
        std::fs::write(folder.join(MEDIA_DIR).join(&image_hash), b"tampered")
            .expect("write corrupt sidecar");

        let dest = isolated_store(&root.join("blobs-dst")).await;
        let summary = import_backup_merge(&dest, &folder).await.expect("import");
        assert_eq!(summary.media_imported, 0);
        assert_eq!(summary.media_skipped, 2, "corrupt + missing both skipped");
        assert!(
            !dest.blob_store().exists(&image_hash),
            "corrupt bytes never entered the blob store"
        );
        // Records still merge; only the bad media is refused.
        assert_eq!(summary.captures, 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn import_merge_rejects_unknown_backup_json() {
        let root = temp_root("unknown");
        let folder = root.join("nope");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("backup.json"), "{\"hello\": true}").expect("write junk");
        let dest = isolated_store(&root.join("blobs")).await;
        let err = import_backup_merge(&dest, &folder)
            .await
            .expect_err("junk backup must be rejected");
        assert!(err.contains("invalid backup"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
