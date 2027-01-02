//! Unit tests for `store.rs` — extracted verbatim
//! (Tier 3 split; `use super::*` resolves against the parent module).

use super::*;
use crate::database::SYNC_STATE_PENDING_PUSH;
use crate::database::queries::{NewEvent, WorkspaceSource};
use crate::services::{AiRuntimeMode, ComputeTarget, ModelPreset};
use crate::test_support::{cleanup_db_files, unique_temp_dir, unique_temp_path};

async fn mem_store() -> SpaceStore {
    SpaceStore::open(StoreOpenMode::InMemory).await.unwrap()
}

async fn seeded_mem_store() -> SpaceStore {
    let store = mem_store().await;
    store.ensure_seeded().await.unwrap();
    store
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
async fn open_in_memory_starts_empty() {
    let store = mem_store().await;
    let data = store.load_workspace().await.unwrap();
    assert_eq!(data.captures.len(), 0);
    assert_eq!(data.tasks.len(), 0);
    assert_eq!(data.events.len(), 0);
    assert_eq!(data.collections.len(), 0);
    assert_eq!(store.database().count_sync_events().await.unwrap(), 0);
    assert_eq!(data.preferences, WorkspacePreferences::default());
    assert!(data.clipboard.is_none());
}

#[tokio::test]
async fn explicit_seed_populates_sample_workspace() {
    let store = seeded_mem_store().await;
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
    let store = seeded_mem_store().await;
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
    let path = unique_temp_path("reseed");
    let store = SpaceStore::open(StoreOpenMode::File(path.clone()))
        .await
        .unwrap();
    store.ensure_seeded().await.unwrap();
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
    let store = seeded_mem_store().await;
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

    store
        .set_task_status(LOCAL_SOURCE_ID, "task-1", ServiceTaskStatus::Completed)
        .await
        .unwrap();
    store
        .delete_capture(LOCAL_SOURCE_ID, "cap-local-new")
        .await
        .unwrap();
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
async fn mcp_mutation_marks_pending_push_without_sync_events() {
    let store = seeded_mem_store().await;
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
    assert_eq!(store.database().count_sync_events().await.unwrap(), 0);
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
    let store = seeded_mem_store().await;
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
    let store = seeded_mem_store().await;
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
    let store = seeded_mem_store().await;
    let fresh = CollectionRecord {
        id: "col-local-new".to_owned(),
        name: "Local pile".to_owned(),
        smart: false,
        rule: None,
        capture_ids: vec!["0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned()],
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
        capture_id: Some("0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned()),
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
    assert_eq!(
        loaded.capture_id.as_deref(),
        Some("0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    );
}

#[tokio::test]
async fn preferences_persist_and_overlay_collapses() {
    let path = unique_temp_path("prefs");
    let store = SpaceStore::open(StoreOpenMode::File(path.clone()))
        .await
        .unwrap();
    store.ensure_seeded().await.unwrap();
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
async fn icon_pack_defaults_classic_persists_and_survives_reopen() {
    let path = unique_temp_path("icon-pack");
    let store = SpaceStore::open(StoreOpenMode::File(path.clone()))
        .await
        .unwrap();
    assert_eq!(
        store.load_preferences().await.unwrap().icon_pack,
        DEFAULT_ICON_PACK
    );
    store.save_icon_pack("dot_matrix").await.unwrap();
    assert_eq!(
        store.load_preferences().await.unwrap().icon_pack,
        "dot_matrix"
    );
    store.close().await;

    let reopened = SpaceStore::open(StoreOpenMode::File(path.clone()))
        .await
        .unwrap();
    assert_eq!(
        reopened.load_preferences().await.unwrap().icon_pack,
        "dot_matrix"
    );
    reopened.save_icon_pack("classic").await.unwrap();
    assert_eq!(
        reopened.load_preferences().await.unwrap().icon_pack,
        "classic"
    );
    // Legacy preference snapshots without `icon_pack` deserialize to Classic.
    let prefs_json = serde_json::to_string(&WorkspacePreferences::default()).unwrap();
    let mut raw: serde_json::Value = serde_json::from_str(&prefs_json).unwrap();
    raw.as_object_mut().unwrap().remove("icon_pack");
    let decoded: WorkspacePreferences = serde_json::from_value(raw).unwrap();
    assert_eq!(decoded.icon_pack, DEFAULT_ICON_PACK);
    reopened.close().await;
    cleanup_db_files(&path);
}

#[tokio::test]
async fn clipboard_suggest_toggle_defaults_on_and_persists() {
    let path = unique_temp_path("clipboard-suggest");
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
    let path = unique_temp_path("task-reminders");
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
    let path = unique_temp_path("managed-ai-prefs");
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
    assert!(!fresh.ai_reasoning);
    assert_eq!(fresh.ai_llama_bin, None);
    assert_eq!(fresh.ai_whisper_bin, None);
    assert_eq!(fresh.ai_custom_llm_model, None);
    assert_eq!(fresh.ai_custom_mmproj_model, None);
    assert_eq!(fresh.ai_custom_whisper_model, None);
    assert_eq!(fresh.ai_custom_diarization_mode, "built_in");
    assert_eq!(fresh.ai_custom_diarization_seg_model, None);
    assert_eq!(fresh.ai_custom_diarization_emb_model, None);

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
        custom_diarization_mode: crate::services::DiarizationModelMode::Custom,
        custom_diarization_seg_model: Some("/models/seg.onnx".to_owned()),
        custom_diarization_emb_model: Some("/models/emb.onnx".to_owned()),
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
    assert_eq!(saved.ai_custom_diarization_mode, "custom");
    assert_eq!(
        saved.ai_custom_diarization_seg_model.as_deref(),
        Some("/models/seg.onnx")
    );
    assert_eq!(
        saved.ai_custom_diarization_emb_model.as_deref(),
        Some("/models/emb.onnx")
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
    let path = unique_temp_path("custom-gguf-prefs");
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
        llm_api_key: String::new(),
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
        ..ManagedAiConfig::default()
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
        ..ManagedAiConfig::default()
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
        llm_api_key: String::new(),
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
async fn save_capture_persists_created_at_and_refreshes_relative_label() {
    let store = mem_store().await;
    let now = datetime::now_local();
    let two_hours_ago = now - chrono::Duration::minutes(125);
    let mut record = sample_capture("cap-ts-1", ServiceCaptureKind::Note, "Timestamped note");
    record.created_at = Some(datetime::format_local_iso(two_hours_ago));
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
    let expected_two_hours = if two_hours_ago.date() == now.date() {
        "2 hr ago".to_owned()
    } else {
        datetime::format_relative_label(two_hours_ago, now)
    };
    assert_eq!(loaded.created_label, expected_two_hours);

    // Update path backfills a newer structured created_at.
    let one_hour_ago = now - chrono::Duration::minutes(65);
    let mut edited = record.clone();
    edited.created_at = Some(datetime::format_local_iso(one_hour_ago));
    store.save_capture(LOCAL_SOURCE_ID, &edited).await.unwrap();
    let data = store.load_workspace().await.unwrap();
    let loaded = data
        .captures
        .iter()
        .find(|c| c.id == "cap-ts-1")
        .expect("reloaded");
    assert_eq!(loaded.created_at, edited.created_at);
    let expected_one_hour = if one_hour_ago.date() == now.date() {
        "1 hr ago".to_owned()
    } else {
        datetime::format_relative_label(one_hour_ago, now)
    };
    assert_eq!(loaded.created_label, expected_one_hour);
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
async fn delete_task_deletes_locally_and_for_mcp_sources() {
    let store = seeded_mem_store().await;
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

    let mcp = open_mcp_source(&store, "desk").await;
    store
        .save_task(
            &mcp,
            &sample_task("task-mcp-1", "MCP todo", ServiceTaskStatus::Upcoming, None),
        )
        .await
        .unwrap();
    assert!(store.delete_task(&mcp, "task-mcp-1").await.unwrap());
    assert!(
        store
            .database()
            .get_task(&mcp, "task-mcp-1")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(store.database().count_sync_events().await.unwrap(), 0);
}

#[tokio::test]
async fn delete_collection_cascades_locally_and_for_mcp_sources() {
    let store = seeded_mem_store().await;
    let fresh = CollectionRecord {
        id: "col-del".to_owned(),
        name: "To delete".to_owned(),
        smart: false,
        rule: None,
        capture_ids: vec!["0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned()],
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
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        .expect("0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    assert!(!note.collection_ids.contains(&"col-del".to_owned()));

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
    assert_eq!(store.database().count_sync_events().await.unwrap(), 0);
}

#[tokio::test]
async fn capture_update_persists_media_links_and_prunes_relations() {
    let store = seeded_mem_store().await;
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
    let store = seeded_mem_store().await;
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
    let store = seeded_mem_store().await;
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
    assert_eq!(store.database().count_sync_events().await.unwrap(), 0);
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
        // Windows holds a file lock until the pool closes; an explicit
        // close makes the reopening below reliable on every OS.
        store.close().await;
    }
    // Reopening runs the embedded migration set: 0005 drops only the
    // seeded demo events, the user event survives.
    let store = SpaceStore::open(StoreOpenMode::File(path.clone()))
        .await
        .expect("open B applies migration 0005");
    let data = store.load_workspace().await.unwrap();
    assert_eq!(data.events.len(), 1, "only the user event survives");
    assert_eq!(data.events[0].id, "evt-user");
    store.close().await;
    cleanup_db_files(&path);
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

    let blob_root = unique_temp_dir("d9-blobs");
    let store = SpaceStore::open_with_blobs(
        StoreOpenMode::InMemory,
        Arc::new(MemorySyncSecretStore::new()),
        Arc::new(BlobStore::new(blob_root.clone())),
    )
    .await
    .unwrap();

    // Real local media files on this device.
    let media_dir = unique_temp_dir("d9-media");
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
    store.ensure_seeded().await.unwrap();
    let task_uuid = EntityId::new();
    let mut task = sample_task(
        task_uuid.as_str(),
        "Ship demo",
        ServiceTaskStatus::Upcoming,
        Some("2026-01-02T08:00:00".to_owned()),
    );
    task.capture_id = Some("cap-shot-1".to_owned()); // sample ref: travels as None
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
    let ids: std::collections::HashSet<&str> = all.iter().map(|r| r.event_id.as_str()).collect();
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
    let path = unique_temp_path("sync-hlc");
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

    // A UUID row on an MCP source must not touch the sync log either.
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
    let sync_state: String =
        sqlx::query_scalar("SELECT sync_state FROM captures WHERE source_id = ?")
            .bind(&mcp)
            .fetch_one(store.database().pool())
            .await
            .unwrap();
    assert_eq!(sync_state, SYNC_STATE_PENDING_PUSH);
    // The local sample rows stayed quiet (sync_state local_only, hlc NULL).
    let hlc: Option<String> = sqlx::query_scalar("SELECT hlc FROM captures WHERE capture_id = ?")
        .bind("cap-legacy-1")
        .fetch_one(store.database().pool())
        .await
        .unwrap();
    assert_eq!(hlc, None, "skipped rows carry no stamp");
}

#[tokio::test]
async fn guarded_ai_result_commits_capture_and_tasks_atomically() {
    // A live capture accepts the guarded AI write: the enriched fields AND
    // the extracted task commit together in one transaction.
    let store = mem_store().await;
    let capture_id = EntityId::new().as_str().to_owned();
    let task_id = EntityId::new().as_str().to_owned();
    let mut record = sample_capture(&capture_id, ServiceCaptureKind::Note, "Original");
    record.ai_status = "processing".to_owned();
    record.summary = "Original".to_owned();
    store.save_capture(LOCAL_SOURCE_ID, &record).await.unwrap();

    let mut enriched = record.clone();
    enriched.title = "Buy coffee".to_owned();
    enriched.summary = "Buy coffee tomorrow".to_owned();
    enriched.ai_status = "completed".to_owned();
    let task = TaskRecord {
        id: task_id.clone(),
        title: "Buy coffee".to_owned(),
        due_label: "tomorrow".to_owned(),
        status: ServiceTaskStatus::Upcoming,
        capture_id: Some(capture_id.clone()),
        priority: None,
        updated_at: None,
        due_at: None,
    };
    let committed = store
        .save_ai_result(LOCAL_SOURCE_ID, &enriched, std::slice::from_ref(&task), &[])
        .await
        .unwrap();
    assert!(committed, "a live capture accepts the guarded AI write");
    let row = store
        .database()
        .get_capture(LOCAL_SOURCE_ID, &capture_id)
        .await
        .unwrap()
        .expect("capture row");
    assert_eq!(row.title, "Buy coffee");
    assert_eq!(row.ai_status, "completed");
    assert!(
        store
            .database()
            .get_task(LOCAL_SOURCE_ID, &task_id)
            .await
            .unwrap()
            .is_some(),
        "the extracted task commits in the same transaction"
    );
}

#[tokio::test]
async fn guarded_ai_result_rejects_trashed_tombstoned_and_missing_captures() {
    let store = mem_store().await;
    let task = TaskRecord {
        id: EntityId::new().as_str().to_owned(),
        title: "Ghost task".to_owned(),
        due_label: "tomorrow".to_owned(),
        status: ServiceTaskStatus::Upcoming,
        capture_id: None,
        priority: None,
        updated_at: None,
        due_at: None,
    };

    // Trashed capture: the `deleted_at` stamp rejects the whole write and
    // the row keeps its pre-trash content (no overwrite, no orphan task).
    let capture_id = EntityId::new().as_str().to_owned();
    let mut record = sample_capture(&capture_id, ServiceCaptureKind::Note, "Original");
    record.ai_status = "processing".to_owned();
    store.save_capture(LOCAL_SOURCE_ID, &record).await.unwrap();
    store
        .trash_capture(LOCAL_SOURCE_ID, &capture_id)
        .await
        .unwrap();
    let mut enriched = record.clone();
    enriched.title = "Resurrected".to_owned();
    enriched.ai_status = "completed".to_owned();
    let trashed_task = TaskRecord {
        capture_id: Some(capture_id.clone()),
        ..task.clone()
    };
    let committed = store
        .save_ai_result(
            LOCAL_SOURCE_ID,
            &enriched,
            std::slice::from_ref(&trashed_task),
            &[],
        )
        .await
        .unwrap();
    assert!(!committed, "a trashed capture rejects late AI output");
    let row = store
        .database()
        .get_capture(LOCAL_SOURCE_ID, &capture_id)
        .await
        .unwrap()
        .expect("trashed row survives");
    assert_eq!(
        row.title, "Original",
        "the trashed row is never overwritten"
    );
    assert!(row.deleted_at.is_some());
    assert!(
        store
            .database()
            .get_task(LOCAL_SOURCE_ID, &trashed_task.id)
            .await
            .unwrap()
            .is_none(),
        "no orphan task commits with the rejected write"
    );

    // Tombstoned capture: the D8 delete tombstone rejects the write too.
    let tombstone_id = EntityId::new().as_str().to_owned();
    let mut doomed = sample_capture(&tombstone_id, ServiceCaptureKind::Note, "Doomed");
    doomed.ai_status = "processing".to_owned();
    store.save_capture(LOCAL_SOURCE_ID, &doomed).await.unwrap();
    store
        .delete_capture(LOCAL_SOURCE_ID, &tombstone_id)
        .await
        .unwrap();
    let mut resurrect = doomed.clone();
    resurrect.title = "Resurrected".to_owned();
    let committed = store
        .save_ai_result(LOCAL_SOURCE_ID, &resurrect, &[], &[])
        .await
        .unwrap();
    assert!(!committed, "a tombstoned capture rejects late AI output");
    let stamp = store
        .database()
        .get_entity_stamp("capture", LOCAL_SOURCE_ID, &tombstone_id)
        .await
        .unwrap()
        .expect("tombstone stamp");
    assert!(stamp.deleted, "the tombstone survives the rejected write");

    // Missing row: nothing to write onto.
    let missing = sample_capture(EntityId::new().as_str(), ServiceCaptureKind::Note, "Ghost");
    let committed = store
        .save_ai_result(LOCAL_SOURCE_ID, &missing, &[], &[])
        .await
        .unwrap();
    assert!(!committed, "a missing capture rejects the write");
}

#[tokio::test]
async fn save_ai_result_replaces_open_tasks_without_touching_completed() {
    let store = mem_store().await;
    let capture_id = EntityId::new().as_str().to_owned();
    let mut record = sample_capture(&capture_id, ServiceCaptureKind::Note, "Original");
    record.ai_status = "processing".to_owned();
    store.save_capture(LOCAL_SOURCE_ID, &record).await.unwrap();

    let uuid_open_id = EntityId::new().as_str().to_owned();
    let legacy_open_id = "legacy-open-task".to_owned();
    let completed_id = EntityId::new().as_str().to_owned();
    for task in [
        TaskRecord {
            id: uuid_open_id.clone(),
            title: "Open UUID".to_owned(),
            due_label: "today".to_owned(),
            status: ServiceTaskStatus::Upcoming,
            capture_id: Some(capture_id.clone()),
            priority: None,
            updated_at: None,
            due_at: None,
        },
        TaskRecord {
            id: legacy_open_id.clone(),
            title: "Open Legacy".to_owned(),
            due_label: "today".to_owned(),
            status: ServiceTaskStatus::Upcoming,
            capture_id: Some(capture_id.clone()),
            priority: None,
            updated_at: None,
            due_at: None,
        },
        TaskRecord {
            id: completed_id.clone(),
            title: "Already Done".to_owned(),
            due_label: "today".to_owned(),
            status: ServiceTaskStatus::Completed,
            capture_id: Some(capture_id.clone()),
            priority: None,
            updated_at: None,
            due_at: None,
        },
    ] {
        store.save_task(LOCAL_SOURCE_ID, &task).await.unwrap();
    }

    let mut enriched = record.clone();
    enriched.ai_status = "completed".to_owned();
    let replaced = vec![
        uuid_open_id.clone(),
        legacy_open_id.clone(),
        completed_id.clone(),
    ];
    let committed = store
        .save_ai_result(LOCAL_SOURCE_ID, &enriched, &[], &replaced)
        .await
        .unwrap();
    assert!(committed);

    let uuid_stamp = store
        .database()
        .get_entity_stamp("task", LOCAL_SOURCE_ID, &uuid_open_id)
        .await
        .unwrap()
        .expect("uuid task stamp");
    assert!(uuid_stamp.deleted, "open UUID replaced task is tombstoned");
    assert!(
        store
            .database()
            .get_task(LOCAL_SOURCE_ID, &legacy_open_id)
            .await
            .unwrap()
            .is_none(),
        "open legacy replaced task is deleted"
    );
    let done = store
        .database()
        .get_task(LOCAL_SOURCE_ID, &completed_id)
        .await
        .unwrap()
        .expect("completed task survives");
    assert_eq!(done.status, "completed");
}

#[tokio::test]
async fn speaker_profile_crud_and_rename_tape_speaker_updates_fts() {
    let store = mem_store().await;
    let blob = |seed: u8| vec![seed; crate::services::core::diarization::EMBEDDING_BYTES];

    store
        .upsert_speaker_profile("p-bob", "bob", false, &blob(2), 1, "2026-12-30T10:00:00")
        .await
        .unwrap();
    store
        .upsert_speaker_profile(
            "p-alice",
            "Alice",
            false,
            &blob(1),
            2,
            "2026-12-30T10:01:00",
        )
        .await
        .unwrap();
    store
        .upsert_speaker_profile("p-me1", "Me", true, &blob(3), 1, "2026-12-30T10:02:00")
        .await
        .unwrap();
    store
        .upsert_speaker_profile("p-me2", "You", true, &blob(4), 3, "2026-12-30T10:03:00")
        .await
        .unwrap();

    let listed = store.list_speaker_profiles().await.unwrap();
    let names: Vec<&str> = listed.iter().map(|p| p.display_name.as_str()).collect();
    assert_eq!(names, vec!["You", "Alice", "bob", "Me"]);
    assert_eq!(listed.iter().filter(|p| p.is_self).count(), 1);
    assert_eq!(listed[0].id, "p-me2");

    assert!(
        store
            .rename_speaker_profile("p-bob", "  Robert  ", "2026-12-30T10:04:00")
            .await
            .unwrap()
    );
    assert!(
        store
            .rename_speaker_profile("p-bob", "   ", "2026-12-30T10:05:00")
            .await
            .is_err()
    );
    assert!(
        store
            .list_speaker_profiles()
            .await
            .unwrap()
            .iter()
            .any(|p| p.id == "p-bob" && p.display_name == "Robert")
    );

    assert!(
        store
            .delete_speaker_profile("p-alice", "2026-12-30T10:06:00")
            .await
            .unwrap()
    );
    assert!(
        !store
            .list_speaker_profiles()
            .await
            .unwrap()
            .iter()
            .any(|p| p.id == "p-alice")
    );
    let blob_len: i64 = sqlx::query_scalar(
        "SELECT length(embedding_blob) FROM speaker_profiles WHERE id = 'p-alice'",
    )
    .fetch_one(store.database().pool())
    .await
    .unwrap();
    assert_eq!(
        blob_len, 0,
        "deleted profile voiceprint bytes must be zeroed"
    );

    // Create a capture and rename speaker cluster -> FTS5 matches immediately.
    let cap_id = EntityId::new().to_string();
    let cap = sample_capture(&cap_id, ServiceCaptureKind::Voice, "Weekly sync");
    store.save_capture(LOCAL_SOURCE_ID, &cap).await.unwrap();
    let segs = vec![
        crate::services::core::diarization::AttributedSegment {
            seq: 0,
            start_ms: 0,
            end_ms: 5_000,
            cluster_id: 1,
            speaker_profile_id: None,
            speaker_label: "Speaker 1".to_owned(),
            text: "Kickoff notes.".to_owned(),
        },
        crate::services::core::diarization::AttributedSegment {
            seq: 1,
            start_ms: 6_000,
            end_ms: 9_000,
            cluster_id: 2,
            speaker_profile_id: None,
            speaker_label: "Speaker 2".to_owned(),
            text: "Budget update.".to_owned(),
        },
    ];
    store.replace_tape_segments(&cap_id, &segs).await.unwrap();
    assert_eq!(store.list_tape_segments(&cap_id).await.unwrap(), segs);

    let transcript = store
        .rename_tape_speaker(&cap_id, 1, "Alice", Some("p-alice"))
        .await
        .unwrap();
    assert_eq!(
        transcript,
        "[00:00] Alice: Kickoff notes.\n[00:06] Speaker 2: Budget update."
    );
    let hits = store
        .database()
        .search_capture_ids(LOCAL_SOURCE_ID, "Alice", 10)
        .await
        .unwrap();
    assert_eq!(hits, vec![cap_id]);
}

#[tokio::test]
async fn merge_link_and_remember_speaker_voice_slice3() {
    let store = mem_store().await;
    let encode = |v: &[f32]| crate::services::core::diarization::encode_embedding(v).unwrap();
    let seg = |seq: u32, cluster: u32, label: &str, start_ms: u64, text: &str| {
        crate::services::core::diarization::AttributedSegment {
            seq,
            start_ms,
            end_ms: start_ms + 4_000,
            cluster_id: cluster,
            speaker_profile_id: None,
            speaker_label: label.to_owned(),
            text: text.to_owned(),
        }
    };
    let cap_id = EntityId::new().to_string();
    let cap = sample_capture(&cap_id, ServiceCaptureKind::Voice, "Tape");
    store.save_capture(LOCAL_SOURCE_ID, &cap).await.unwrap();
    // 35 s apart: beyond MERGE_MAX_GAP_MS so the merge never collapses turns.
    let segs = vec![
        seg(0, 1, "Speaker 1", 0, "alpha"),
        seg(1, 2, "Speaker 2", 35_000, "beta"),
    ];
    store.replace_tape_segments(&cap_id, &segs).await.unwrap();

    // Merge cluster 1 into cluster 2: source takes the target's identity.
    let transcript = store.merge_tape_speakers(&cap_id, 1, 2).await.unwrap();
    assert_eq!(
        transcript,
        "[00:00] Speaker 2: alpha\n[00:35] Speaker 2: beta"
    );
    let stored = store.list_tape_segments(&cap_id).await.unwrap();
    assert!(
        stored
            .iter()
            .all(|s| s.cluster_id == 2 && s.speaker_label == "Speaker 2")
    );
    // Validation: identical clusters and a source with no segments reject.
    assert!(store.merge_tape_speakers(&cap_id, 2, 2).await.is_err());
    assert!(store.merge_tape_speakers(&cap_id, 1, 2).await.is_err());

    // Remember a fresh voice profile (trimmed name, normalized unit vector).
    let mut basis = vec![0.0f32; crate::services::core::diarization::EMBEDDING_DIM];
    basis[0] = 1.0;
    let id = store
        .remember_speaker_voice(
            None,
            "  Nora  ",
            false,
            &encode(&basis),
            "2026-12-30T11:00:00",
        )
        .await
        .unwrap();
    let profile = store
        .list_speaker_profiles()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.id == id)
        .unwrap();
    assert_eq!(profile.display_name, "Nora");
    assert_eq!(profile.sample_count, 1);

    // Link the merged cluster to the new profile: label + profile id land on
    // every segment and the transcript re-materializes.
    let transcript = store
        .link_tape_speaker_profile(&cap_id, 2, &id, Some("Nora"))
        .await
        .unwrap();
    assert_eq!(transcript, "[00:00] Nora: alpha\n[00:35] Nora: beta");
    let stored = store.list_tape_segments(&cap_id).await.unwrap();
    assert!(stored.iter().all(|s| {
        s.speaker_profile_id.as_deref() == Some(id.as_str()) && s.speaker_label == "Nora"
    }));

    // A second sample merges into the existing profile (running average).
    let again = store
        .remember_speaker_voice(
            Some(&id),
            "Nora",
            false,
            &encode(&basis),
            "2026-12-30T11:01:00",
        )
        .await
        .unwrap();
    assert_eq!(again, id);
    let profile = store
        .list_speaker_profiles()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.id == id)
        .unwrap();
    assert_eq!(profile.sample_count, 2);

    // Honest rejections: blank name, malformed blob, unknown profile.
    assert!(
        store
            .remember_speaker_voice(None, "   ", false, &encode(&basis), "2026-12-30T11:02:00")
            .await
            .is_err()
    );
    assert!(
        store
            .remember_speaker_voice(None, "Nora", false, &[0u8; 4], "2026-12-30T11:03:00")
            .await
            .is_err()
    );
    assert!(
        store
            .link_tape_speaker_profile(&cap_id, 2, "ghost-profile", None)
            .await
            .is_err()
    );

    // Consensus self-voice save sets exact sample_count and replaces cleanly.
    let self_id = store
        .save_self_voice_profile(None, "You", &encode(&basis), 4, "2026-12-30T11:04:00")
        .await
        .unwrap();
    let self_id_2 = store
        .save_self_voice_profile(
            Some(&self_id),
            "You",
            &encode(&basis),
            3,
            "2026-12-30T11:05:00",
        )
        .await
        .unwrap();
    assert_eq!(self_id, self_id_2);
    let self_profile = store
        .list_speaker_profiles()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.id == self_id)
        .unwrap();
    assert!(self_profile.is_self);
    assert_eq!(self_profile.sample_count, 3);
}

#[tokio::test]
async fn build_tape_ask_prompt_grounds_on_speaker_turns_within_budget() {
    let store = mem_store().await;
    let cap_id = EntityId::new().to_string();
    let mut cap = sample_capture(&cap_id, ServiceCaptureKind::Voice, "Launch sync");
    cap.summary = "Weekly launch sync.".to_owned();
    cap.body = "Budget review with Robert.".to_owned();
    cap.created_at = Some("2026-12-30T10:00:00".to_owned());
    store.save_capture(LOCAL_SOURCE_ID, &cap).await.unwrap();
    let seg = |seq: u32, cluster: u32, label: &str, start_ms: u64, text: &str| {
        crate::services::core::diarization::AttributedSegment {
            seq,
            start_ms,
            end_ms: start_ms + 4_000,
            cluster_id: cluster,
            speaker_profile_id: None,
            speaker_label: label.to_owned(),
            text: text.to_owned(),
        }
    };
    let segs = vec![
        seg(0, 1, "Speaker 1", 0, "Kickoff notes."),
        seg(1, 2, "Robert", 300_000, "Launch budget is approved."),
    ];
    store.replace_tape_segments(&cap_id, &segs).await.unwrap();

    let prompt = store
        .build_tape_ask_prompt(
            &cap_id,
            "What did Robert say about the launch budget?",
            &[("First question".to_owned(), "First answer".to_owned())],
            4_000,
        )
        .await
        .unwrap();

    // The grounding rules ride verbatim from the shared core contract.
    assert_eq!(
        prompt.system_prompt,
        crate::services::core::tape_ask::TAPE_ASK_SYSTEM_PROMPT
    );
    assert!(prompt.user_prompt.contains("Tape: Launch sync"));
    assert!(prompt.user_prompt.contains("Date: 2026-12-30\n"));
    // Speaker-labeled turns from tape_segments land inside the budget.
    assert!(
        prompt
            .user_prompt
            .contains("[00:00] Speaker 1: Kickoff notes.")
    );
    assert!(
        prompt
            .user_prompt
            .contains("[05:00] Robert: Launch budget is approved.")
    );
    assert!(prompt.user_prompt.contains("Q: First question"));
    assert!(prompt.user_prompt.contains("Question: What did Robert say"));
    // The matched turn anchors the seek pills (Robert's turn wins the
    // speaker+topic boost; the turns are far apart, no dedup collapse).
    assert!(
        prompt
            .included_anchors
            .iter()
            .any(|anchor| anchor.speaker_label == "Robert")
    );

    // Unknown capture ids are honest errors.
    assert!(
        store
            .build_tape_ask_prompt("missing-capture", "q", &[], 1_000)
            .await
            .is_err()
    );
}
