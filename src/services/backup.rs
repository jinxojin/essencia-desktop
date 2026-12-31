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
use tokio::io::AsyncReadExt;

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

/// Hard cap on the `backup.json` manifest read during import-merge (64 MiB):
/// a hostile or corrupted folder can never drive an unbounded allocation.
pub const MAX_BACKUP_JSON_BYTES: u64 = 64 * 1024 * 1024;

/// Per-blob cap on `media/<hash>` sidecar reads during import-merge
/// (256 MiB); oversized files are skipped cleanly, never stored.
pub const MAX_BACKUP_MEDIA_BYTES: u64 = 256 * 1024 * 1024;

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
///
/// Write order is crash-safe: Markdown tree first, then the `media/`
/// sidecar (atomic writes), then `backup.json` LAST — a folder that
/// appears in the exports root always carries its manifest.
pub async fn export_workspace_backup_with_media(
    store: &SpaceStore,
    exports_root: &Path,
    now: NaiveDateTime,
    include_media: bool,
) -> Result<BackupExportSummary, String> {
    // 1. Markdown tree (folder + captures/ + TASKS.md + COLLECTIONS.md),
    //    with the rendered `backup.json` held back for the final step.
    let (export, backup_json) =
        super::export::export_markdown_tree(store, exports_root, now).await?;
    // 2. Referenced media hashes.
    let hashes = store
        .referenced_media_hashes()
        .await
        .map_err(|err| format!("collect referenced media failed: {err}"))?;
    let referenced = hashes.len();
    // 3. Verified sidecar copies (atomic), when media is included.
    let mut exported = 0usize;
    let mut skipped = 0usize;
    if include_media {
        if !hashes.is_empty() {
            let media_dir = export.folder.join(MEDIA_DIR);
            fs::create_dir_all(&media_dir)
                .await
                .map_err(|err| format!("create media folder failed: {err}"))?;
            for hash in &hashes {
                match store.blob_store().verify_and_read(hash) {
                    Ok(bytes) => {
                        match super::blobs::write_file_atomic_async(media_dir.join(hash), bytes)
                            .await
                        {
                            Ok(()) => exported += 1,
                            Err(_) => skipped += 1,
                        }
                    }
                    Err(_) => skipped += 1,
                }
            }
        }
    } else {
        skipped = referenced;
    }
    // 4. The manifest lands last, atomically.
    super::export::write_backup_json_atomic(&export.folder, &backup_json).await?;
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

/// Why a bounded backup read failed.
#[derive(Debug)]
enum BoundedReadError {
    /// The file is larger than the configured cap.
    TooLarge,
    /// Underlying filesystem failure.
    Io(std::io::Error),
}

/// Read `path` whole under a hard byte cap: a metadata pre-check plus a
/// `take(max_bytes + 1)` stream guard, so a lying or racing length can
/// never drive an unbounded allocation.
async fn read_file_bounded(path: &Path, max_bytes: u64) -> Result<Vec<u8>, BoundedReadError> {
    let meta = fs::metadata(path).await.map_err(BoundedReadError::Io)?;
    if meta.len() > max_bytes {
        return Err(BoundedReadError::TooLarge);
    }
    let file = fs::File::open(path).await.map_err(BoundedReadError::Io)?;
    let mut buf = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .await
        .map_err(BoundedReadError::Io)?;
    if buf.len() as u64 > max_bytes {
        return Err(BoundedReadError::TooLarge);
    }
    Ok(buf)
}

/// Ingest verified sidecar blobs for every referenced hash. Already
/// present-and-verified blobs and corrupt/missing files are skipped
/// (counted, never stored). Reads are capped at `max_media_bytes`; an
/// oversized sidecar is skipped cleanly. A corrupt PRE-EXISTING blob at
/// the content address is replaced atomically by the verified sidecar
/// copy (`BlobStore::put_bytes` temp + rename).
async fn ingest_media(
    store: &SpaceStore,
    media_dir: &Path,
    hashes: &[String],
    max_media_bytes: u64,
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
        let ingested = match read_file_bounded(&candidate, max_media_bytes).await {
            Ok(bytes) if super::core::crypto::content_hash(&bytes) == *hash => {
                blobs.put_bytes(&bytes).is_ok_and(|stored| stored == *hash)
            }
            // Corrupt bytes, oversized file, or missing sidecar: skip.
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
/// blobs are BLAKE3-verified before ingest. Reads are capped at
/// [`MAX_BACKUP_JSON_BYTES`] / [`MAX_BACKUP_MEDIA_BYTES`].
pub async fn import_backup_merge(
    store: &SpaceStore,
    source: &Path,
) -> Result<BackupImportSummary, String> {
    import_backup_merge_with_limits(store, source, MAX_BACKUP_JSON_BYTES, MAX_BACKUP_MEDIA_BYTES)
        .await
}

/// Import-merge with explicit byte caps — the production entry point uses
/// [`MAX_BACKUP_JSON_BYTES`] / [`MAX_BACKUP_MEDIA_BYTES`]; the caps are
/// parameters so tests can exercise the bounded-read paths at tiny sizes.
pub(crate) async fn import_backup_merge_with_limits(
    store: &SpaceStore,
    source: &Path,
    max_json_bytes: u64,
    max_media_bytes: u64,
) -> Result<BackupImportSummary, String> {
    let (json_path, media_dir) = resolve_import_source(source)?;
    let json_bytes = read_file_bounded(&json_path, max_json_bytes)
        .await
        .map_err(|err| match err {
            BoundedReadError::TooLarge => {
                "invalid backup: backup.json exceeds 64 MiB limit".to_owned()
            }
            BoundedReadError::Io(err) => {
                format!("read {} failed: {err}", json_path.display())
            }
        })?;
    let json = String::from_utf8(json_bytes)
        .map_err(|err| format!("read {} failed: {err}", json_path.display()))?;
    let payload = parse_backup_json(&json)?;
    let mut summary = BackupImportSummary {
        media_referenced: payload.media_hashes.len(),
        ..BackupImportSummary::default()
    };

    ingest_media(
        store,
        &media_dir,
        &payload.media_hashes,
        max_media_bytes,
        &mut summary,
    )
    .await;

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
#[path = "backup_tests.rs"]
mod tests;
