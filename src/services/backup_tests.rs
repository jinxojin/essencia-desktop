//! Unit tests for `backup.rs` — extracted verbatim
//! (Tier 3 split; `use super::*` resolves against the parent module).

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

    let summary = export_workspace_backup_with_media(&store, &root.join("exports"), now(), true)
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
    let exported = export_workspace_backup_with_media(&source, &root.join("exports"), now(), true)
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
            speaker_profiles: Vec::new(),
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

/// The import manifest read is bounded: a `backup.json` above the cap is
/// refused before parsing (here: a 64-byte cap against a real snapshot).
#[tokio::test]
async fn import_backup_merge_rejects_oversized_backup_json() {
    let root = temp_root("oversized-json");
    let (json, _image_hash, _audio_hash, _ids) = mobile_backup_json(false);
    let folder = root.join("big-backup");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("backup.json"), &json).expect("write backup.json");

    let dest = isolated_store(&root.join("blobs-dst")).await;
    let err = import_backup_merge_with_limits(&dest, &folder, 64, MAX_BACKUP_MEDIA_BYTES)
        .await
        .expect_err("oversized backup.json must be rejected");
    assert_eq!(
        err,
        "invalid backup: backup.json exceeds 64 MiB limit".to_owned()
    );
    // The refusal wrote nothing: no records, no sync events.
    assert_eq!(dest.database().count_sync_events().await.expect("count"), 0);

    let _ = std::fs::remove_dir_all(&root);
}

/// A sidecar above the per-media cap is skipped cleanly — even when its
/// bytes are a valid content address — and never enters the blob store.
#[tokio::test]
async fn import_backup_merge_skips_oversized_media_sidecar() {
    let root = temp_root("oversized-media");
    let (json, image_hash, _audio_hash, _ids) = mobile_backup_json(false);
    let folder = root.join("backup");
    std::fs::create_dir_all(folder.join(MEDIA_DIR)).expect("media dir");
    std::fs::write(folder.join("backup.json"), &json).expect("write backup.json");
    // Valid content for `image_hash`, but longer than the 8-byte cap.
    std::fs::write(folder.join(MEDIA_DIR).join(&image_hash), b"mobile-image")
        .expect("write oversized sidecar");

    let dest = isolated_store(&root.join("blobs-dst")).await;
    let summary = import_backup_merge_with_limits(&dest, &folder, MAX_BACKUP_JSON_BYTES, 8)
        .await
        .expect("import with tiny media cap");
    assert_eq!(summary.media_referenced, 2);
    assert_eq!(summary.media_imported, 0);
    assert_eq!(summary.media_skipped, 2, "oversized + missing both skipped");
    assert!(
        !dest.blob_store().exists(&image_hash),
        "oversized blob never entered the store"
    );
    // Records still merge; only the oversized media is refused.
    assert_eq!(summary.captures, 1);

    let _ = std::fs::remove_dir_all(&root);
}

/// A corrupt PRE-EXISTING blob at a referenced content address is replaced
/// atomically by the valid sidecar copy during import-merge — no temp-file
/// litter, and the repaired blob verifies against its hash.
#[tokio::test]
async fn import_backup_merge_replaces_corrupt_existing_blob_atomically() {
    let root = temp_root("corrupt-replace");
    let (json, image_hash, _audio_hash, _ids) = mobile_backup_json(false);
    let folder = root.join("backup");
    std::fs::create_dir_all(folder.join(MEDIA_DIR)).expect("media dir");
    std::fs::write(folder.join("backup.json"), &json).expect("write backup.json");
    let image_bytes = b"mobile-image";
    std::fs::write(folder.join(MEDIA_DIR).join(&image_hash), image_bytes)
        .expect("write valid sidecar");

    let dest = isolated_store(&root.join("blobs-dst")).await;
    // Pre-corrupt the destination at the same content address: the file
    // exists but no longer hashes to its name.
    let blob_root = dest.blob_store().root().to_path_buf();
    std::fs::create_dir_all(&blob_root).expect("blob root");
    std::fs::write(
        dest.blob_store().get_path(&image_hash).expect("path"),
        b"tampered",
    )
    .expect("corrupt existing blob");

    let summary = import_backup_merge(&dest, &folder).await.expect("import");
    assert_eq!(
        summary.media_imported, 1,
        "the valid sidecar repaired the blob"
    );
    assert_eq!(
        dest.blob_store()
            .verify_and_read(&image_hash)
            .expect("repaired blob"),
        image_bytes
    );
    // Atomic replacement leaves zero temp litter in the blob root.
    let litter: Vec<String> = std::fs::read_dir(&blob_root)
        .expect("read blob root")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.starts_with('.'))
        .collect();
    assert!(litter.is_empty(), "temp litter left behind: {litter:?}");

    let _ = std::fs::remove_dir_all(&root);
}

/// Recursive file-name listing (for the temp-litter audit below).
fn list_names_recursive(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            names.push(entry.file_name().to_string_lossy().into_owned());
            if path.is_dir() {
                stack.push(path);
            }
        }
    }
    names
}

/// The media export writes every file atomically (backup.json last):
/// the finished backup root and `media/` carry zero `.tmp` siblings.
#[tokio::test]
async fn export_with_media_leaves_no_temp_files() {
    let root = temp_root("export-no-tmp");
    let (store, _cap, _col, _task, _event, image_hash, audio_hash) =
        seeded_source(&root.join("blobs")).await;

    let summary = export_workspace_backup_with_media(&store, &root.join("exports"), now(), true)
        .await
        .expect("export with media");
    assert_eq!(summary.media_exported, 2);
    assert!(summary.export.folder.join("backup.json").exists());

    let litter: Vec<String> = list_names_recursive(&summary.export.folder)
        .into_iter()
        .filter(|name| name.starts_with('.'))
        .collect();
    assert!(litter.is_empty(), "temp litter left behind: {litter:?}");
    assert_eq!(
        std::fs::read(summary.export.folder.join(MEDIA_DIR).join(&image_hash)).expect("image"),
        b"image-bytes"
    );
    assert_eq!(
        std::fs::read(summary.export.folder.join(MEDIA_DIR).join(&audio_hash)).expect("audio"),
        b"audio-bytes"
    );

    let _ = std::fs::remove_dir_all(&root);
}
