//! Unit tests for `store_runtime.rs` — extracted verbatim
//! (Tier 3 split; `use super::*` resolves against the parent module).

use super::*;
use crate::app::{
    AppMessage, Capture, CaptureKind, CaptureMessage, GlobalHotkeyBindings, IconPack,
    LocalWorkspaceData, SidebarMode, StoreOpenTarget, ThemeMode,
};
use crate::test_support::unique_temp_dir;

fn sample_capture(id: &str, title: &str) -> Capture {
    Capture {
        id: id.to_owned(),
        kind: CaptureKind::Note,
        title: title.to_owned(),
        summary: title.to_owned(),
        body: "generic synthetic body".to_owned(),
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

fn loaded(message: AppMessage) -> LocalWorkspaceData {
    match message {
        AppMessage::WorkspaceLoaded(Ok(data)) => *data,
        AppMessage::WorkspaceLoaded(Err(err)) => panic!("workspace load failed: {err}"),
        other => panic!("expected WorkspaceLoaded, got {other:?}"),
    }
}

fn results(message: Option<AppMessage>) -> LocalSearchHits {
    match message {
        Some(AppMessage::SearchResultsReady {
            result: Ok(hits), ..
        }) => *hits,
        Some(AppMessage::SearchResultsReady {
            result: Err(err), ..
        }) => panic!("search failed: {err}"),
        other => panic!("expected SearchResultsReady, got {other:?}"),
    }
}

fn runtime() -> StoreRuntime {
    // Memory identity store: tests never touch the live OS keyring.
    StoreRuntime::with_secret_store(
        StoreOpenTarget::InMemory,
        Arc::new(crate::services::MemorySyncSecretStore::new()),
    )
}

async fn seeded_runtime() -> StoreRuntime {
    let runtime = runtime();
    runtime
        .store()
        .await
        .unwrap()
        .ensure_seeded()
        .await
        .unwrap();
    runtime
}

#[tokio::test]
async fn boot_load_starts_empty_and_reports_location() {
    let data = loaded(runtime().boot_load().await);
    assert!(data.captures.is_empty());
    assert!(data.tasks.is_empty());
    assert!(data.events.is_empty());
    assert!(data.collections.is_empty());
    assert_eq!(data.db_location, "in-memory");
    assert_eq!(data.theme, ThemeMode::Light);
    assert_eq!(data.sidebar_mode, SidebarMode::Docked);
    assert!(!data.reduced_motion);
    assert!(data.clipboard_preview.is_none());
}

#[tokio::test]
async fn clone_shares_one_lazily_opened_store() {
    let runtime = seeded_runtime().await;
    let first = runtime.clone().boot_load().await;
    assert_eq!(loaded(first).captures.len(), 28);
    // A second handle on the same Arc sees the same (seeded) store.
    let second = runtime.execute(AppEffect::StoreReloadWorkspace).await;
    assert_eq!(loaded(second.unwrap()).captures.len(), 28);
}

#[tokio::test]
async fn save_delete_and_toggle_round_trip_through_sqlite() {
    let runtime = seeded_runtime().await;
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreSaveCapture {
                capture: Box::new(sample_capture("cap-rt-1", "Round trip note")),
            }))
            .await,
        None
    );
    let data = loaded(runtime.clone().boot_load().await);
    assert_eq!(data.captures.len(), 29);
    let saved = data
        .captures
        .iter()
        .find(|c| c.id == "cap-rt-1")
        .expect("saved capture");
    assert_eq!(saved.title, "Round trip note");
    assert_eq!(saved.kind, CaptureKind::Note);

    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreDeleteCapture {
                capture_id: "cap-rt-1".to_owned(),
            }))
            .await,
        None
    );
    let data = loaded(runtime.clone().boot_load().await);
    assert_eq!(data.captures.len(), 28);
    assert!(!data.captures.iter().any(|c| c.id == "cap-rt-1"));

    // Task status toggle persists.
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreToggleTask {
                task_id: "task-1".to_owned(),
                status: crate::app::TaskStatus::Completed,
            }))
            .await,
        None
    );
    let data = loaded(runtime.clone().boot_load().await);
    assert_eq!(
        data.tasks
            .iter()
            .find(|t| t.id == "task-1")
            .expect("task-1")
            .status,
        crate::app::TaskStatus::Completed
    );

    // Collection membership toggle persists both sides.
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::Capture(
                CaptureEffect::StoreToggleCollectionMembership {
                    capture_id: "cap-web-1".to_owned(),
                    collection_id: "col-manual-1".to_owned(),
                }
            ))
            .await,
        None
    );
    let data = loaded(runtime.clone().boot_load().await);
    let manual = data
        .collections
        .iter()
        .find(|c| c.id == "col-manual-1")
        .expect("col-manual-1");
    assert!(manual.capture_ids.contains(&"cap-web-1".to_owned()));
}

#[tokio::test]
async fn unknown_ids_mutate_quietly() {
    let runtime = runtime();
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreToggleTask {
                task_id: "no-such-task".to_owned(),
                status: crate::app::TaskStatus::Completed,
            }))
            .await,
        None
    );
    assert_eq!(
        runtime
            .execute(AppEffect::Capture(CaptureEffect::StoreDeleteCapture {
                capture_id: "no-such-capture".to_owned(),
            }))
            .await,
        None
    );
}

#[tokio::test]
async fn preference_effects_persist_and_reload() {
    let runtime = runtime();
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::StoreSaveTheme {
                theme: ThemeMode::Dark
            })
            .await,
        None
    );
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::StoreSaveSidebarMode {
                mode: SidebarMode::Hidden
            })
            .await,
        None
    );
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::StoreSaveReducedMotion { on: true })
            .await,
        None
    );
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::StoreSaveExtraDark { on: true })
            .await,
        None
    );
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::StoreSaveIconPack {
                pack: IconPack::DotMatrix
            })
            .await,
        None
    );
    let data = loaded(runtime.clone().boot_load().await);
    assert_eq!(data.theme, ThemeMode::Dark);
    assert!(data.extra_dark_preferred);
    assert_eq!(data.icon_pack, IconPack::DotMatrix);
    assert_eq!(data.sidebar_mode, SidebarMode::Hidden);
    assert!(data.reduced_motion);
    // The extra_dark label survives the theme round trip too.
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::StoreSaveTheme {
                theme: ThemeMode::ExtraDark
            })
            .await,
        None
    );
    let data = loaded(runtime.clone().boot_load().await);
    assert_eq!(data.theme, ThemeMode::ExtraDark);
    assert!(data.extra_dark_preferred);
    // Overlay is a hover peek: the store collapses it back to hidden.
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::StoreSaveSidebarMode {
                mode: SidebarMode::Overlay
            })
            .await,
        None
    );
    let data = loaded(runtime.boot_load().await);
    assert_eq!(data.sidebar_mode, SidebarMode::Hidden);
}

#[tokio::test]
async fn global_hotkey_table_persists_and_reloads_through_effects() {
    let runtime = runtime();
    let encoded = "capture=super+shift+e|voice=super+alt+r|search=super+alt+k";
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::Hotkey(HotkeyEffect::StoreSaveGlobalHotkeys {
                bindings: encoded.to_owned()
            }))
            .await,
        None,
        "silent success for a persisted global hotkey row"
    );
    let data = loaded(runtime.clone().boot_load().await);
    assert_eq!(data.global_hotkeys.encode(), encoded);
    // Re-saving (e.g. Reset to defaults) replaces the row.
    runtime
        .clone()
        .execute(AppEffect::Hotkey(HotkeyEffect::StoreSaveGlobalHotkeys {
            bindings: GlobalHotkeyBindings::default().encode(),
        }))
        .await;
    let data = loaded(runtime.boot_load().await);
    assert_eq!(data.global_hotkeys, GlobalHotkeyBindings::default());
}

#[tokio::test]
async fn fts_search_returns_bm25_hits_and_echoes_seq() {
    let runtime = seeded_runtime().await;
    let message = runtime
        .clone()
        .execute(AppEffect::StoreSearch {
            seq: 7,
            query: "sample".to_owned(),
        })
        .await;
    match &message {
        Some(AppMessage::SearchResultsReady { seq, query, .. }) => {
            assert_eq!(*seq, 7);
            assert_eq!(query, "sample");
        }
        other => panic!("expected SearchResultsReady, got {other:?}"),
    }
    let hits = results(message);
    assert!(!hits.capture_ids.is_empty());
    assert!(!hits.task_ids.is_empty());
    let noise = results(
        runtime
            .execute(AppEffect::StoreSearch {
                seq: 8,
                query: "!!! ???".to_owned(),
            })
            .await,
    );
    assert!(noise.capture_ids.is_empty() && noise.task_ids.is_empty());
}

fn runtime_with_identity(
    device_id: &str,
    vault: &crate::services::core::crypto::VaultKey,
) -> StoreRuntime {
    use crate::services::core::ids::DeviceId;
    StoreRuntime::with_secret_store(
        StoreOpenTarget::InMemory,
        Arc::new(crate::services::MemorySyncSecretStore::with_identity(
            crate::services::SyncIdentity::with_material(
                DeviceId::parse(device_id).unwrap(),
                vault.clone(),
            ),
        )),
    )
}

/// A phone-side pairing code under `vault` (own throwaway store).
async fn phone_code(
    device_id: &str,
    vault: &crate::services::core::crypto::VaultKey,
) -> (String, String) {
    use crate::services::core::ids::DeviceId;
    let store = Arc::new(
        SpaceStore::open_with(
            StoreOpenMode::InMemory,
            Arc::new(crate::services::MemorySyncSecretStore::with_identity(
                crate::services::SyncIdentity::with_material(
                    DeviceId::parse(device_id).unwrap(),
                    vault.clone(),
                ),
            )),
        )
        .await
        .unwrap(),
    );
    PeerSyncService::new(store).local_pairing_code().unwrap()
}

#[tokio::test]
async fn vault_conflict_detected_then_merge_through_runtime() {
    let vault_a = crate::services::core::crypto::VaultKey::generate();
    let vault_c = crate::services::core::crypto::VaultKey::generate();
    let desktop = runtime_with_identity("a1a2a3a4a5a6a7a8", &vault_c);
    // Desktop holds a real UUID capture (sealed local data).
    let capture_id = uuid::Uuid::now_v7().to_string();
    assert_eq!(
        desktop
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreSaveCapture {
                capture: Box::new(sample_capture(&capture_id, "Desktop mine")),
            }))
            .await,
        None
    );
    let (code, fingerprint) = phone_code("b1b2b3b4b5b6b7b8", &vault_a).await;

    // Plain pairing surfaces the typed conflict, not an error.
    match desktop
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StorePairFromCode {
            code: code.clone(),
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultConflictDetected(conflict))) => {
            assert_eq!(conflict.device_id, "b1b2b3b4b5b6b7b8");
            assert_eq!(conflict.fingerprint, fingerprint);
        }
        other => panic!("expected vault conflict, got {other:?}"),
    }

    // Merge resolves it and pairs the phone.
    match desktop
        .clone()
        .execute(AppEffect::PeerSync(
            PeerSyncEffect::StoreMergeAndPairFromCode { code: code.clone() },
        ))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultResolveFinished(Ok(outcome)))) => {
            assert!(!outcome.erased);
            assert_eq!(outcome.device.device_id, "b1b2b3b4b5b6b7b8");
        }
        other => panic!("expected merge resolution, got {other:?}"),
    }

    // The desktop now lives under the phone vault: the same code
    // pairs directly, and the local capture survived the merge.
    match desktop
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StorePairFromCode {
            code,
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairFinished(Ok(outcome)))) => {
            assert!(!outcome.vault_adopted);
        }
        other => panic!("expected direct pairing after merge, got {other:?}"),
    }
    let data = loaded(desktop.boot_load().await);
    assert!(data.captures.iter().any(|c| c.title == "Desktop mine"));
}

#[tokio::test]
async fn erase_and_pair_through_runtime_wipes_and_adopts() {
    let vault_a = crate::services::core::crypto::VaultKey::generate();
    let vault_e = crate::services::core::crypto::VaultKey::generate();
    let desktop = runtime_with_identity("a1a2a3a4a5a6a7a8", &vault_e);
    let capture_id = uuid::Uuid::now_v7().to_string();
    assert_eq!(
        desktop
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreSaveCapture {
                capture: Box::new(sample_capture(&capture_id, "Desktop mine")),
            }))
            .await,
        None
    );
    let (code, _fingerprint) = phone_code("b1b2b3b4b5b6b7b8", &vault_a).await;

    match desktop
        .clone()
        .execute(AppEffect::PeerSync(
            PeerSyncEffect::StoreEraseAndPairFromCode { code: code.clone() },
        ))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultResolveFinished(Ok(outcome)))) => {
            assert!(outcome.erased);
            assert_eq!(outcome.device.device_id, "b1b2b3b4b5b6b7b8");
        }
        other => panic!("expected erase resolution, got {other:?}"),
    }
    let data = loaded(desktop.clone().boot_load().await);
    assert!(data.captures.is_empty(), "erase emptied the workspace");
    match desktop
        .execute(AppEffect::PeerSync(PeerSyncEffect::StorePairFromCode {
            code,
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairFinished(Ok(outcome)))) => {
            assert!(!outcome.vault_adopted, "peer vault already adopted");
        }
        other => panic!("expected direct pairing after erase, got {other:?}"),
    }
}

#[tokio::test]
async fn clear_workspace_empties_the_local_workspace() {
    let runtime = runtime();
    let data = loaded(
        runtime
            .clone()
            .execute(AppEffect::StoreClearWorkspace)
            .await
            .unwrap(),
    );
    assert!(data.captures.is_empty());
    assert!(data.tasks.is_empty());
    assert!(data.collections.is_empty());
}

#[tokio::test]
async fn delete_task_and_collection_persist_end_to_end() {
    let runtime = seeded_runtime().await;
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreDeleteTask {
                task_id: "task-1".to_owned(),
            }))
            .await,
        None
    );
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreDeleteCollection {
                collection_id: "col-manual-1".to_owned(),
            }))
            .await,
        None
    );
    let data = loaded(runtime.clone().boot_load().await);
    assert!(!data.tasks.iter().any(|t| t.id == "task-1"));
    assert!(!data.collections.iter().any(|c| c.id == "col-manual-1"));
    assert!(
        data.captures
            .iter()
            .all(|c| !c.collection_ids.iter().any(|cid| cid == "col-manual-1")),
        "memberships cascade on collection delete"
    );
}

#[tokio::test]
async fn unknown_task_and_collection_deletes_are_quiet() {
    let runtime = runtime();
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreDeleteTask {
                task_id: "no-such-task".to_owned(),
            }))
            .await,
        None
    );
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreDeleteEvent {
                event_id: "no-such-event".to_owned(),
            }))
            .await,
        None
    );
    assert_eq!(
        runtime
            .execute(AppEffect::Capture(CaptureEffect::StoreDeleteCollection {
                collection_id: "no-such-collection".to_owned(),
            }))
            .await,
        None
    );
}

#[tokio::test]
async fn quick_capture_ordering_matches_sqlite_reload() {
    let runtime = seeded_runtime().await;
    let mut state = crate::app::boot();
    crate::app::update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged(
            "Parity ordering".to_owned(),
        )),
    );
    crate::app::update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureDueChanged(
            "Tomorrow 11:00".to_owned(),
        )),
    );
    let fx = crate::app::update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    assert_eq!(fx.len(), 2);
    for effect in fx {
        assert_eq!(runtime.clone().execute(effect).await, None);
    }
    let reloaded = loaded(runtime.clone().boot_load().await);
    let memory_tasks: Vec<&str> = state.tasks.iter().map(|t| t.id.as_str()).collect();
    let disk_tasks: Vec<&str> = reloaded.tasks.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(memory_tasks, disk_tasks, "task ordering must match reload");
    let memory_caps: Vec<&str> = state.captures.iter().map(|c| c.id.as_str()).collect();
    let disk_caps: Vec<&str> = reloaded.captures.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(memory_caps, disk_caps, "capture ordering must match reload");
    // The reloaded linked task carries the structured due timestamp and a
    // dynamic (non-label-frozen) status.
    let linked = reloaded
        .tasks
        .iter()
        .find(|t| t.title == "Parity ordering")
        .expect("linked task");
    assert_eq!(linked.status, crate::app::TaskStatus::Upcoming);
    assert!(linked.due_at.is_some());
}

#[tokio::test]
async fn quick_capture_with_due_persists_capture_and_linked_task_without_fk_error() {
    let runtime = runtime();
    let mut state = crate::app::boot();
    crate::app::update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged(
            "Ship FK ordering fix".to_owned(),
        )),
    );
    crate::app::update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureDueChanged(
            "Today 19:00".to_owned(),
        )),
    );
    let fx = crate::app::update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    assert_eq!(fx.len(), 2);

    for effect in fx {
        let reply = runtime.clone().execute(effect).await;
        assert_eq!(
            reply, None,
            "save capture + linked task must succeed cleanly"
        );
    }

    let reloaded = loaded(runtime.clone().boot_load().await);
    assert!(
        reloaded
            .captures
            .iter()
            .any(|c| c.title == "Ship FK ordering fix")
    );
    let linked_task = reloaded
        .tasks
        .iter()
        .find(|t| t.title == "Ship FK ordering fix")
        .expect("linked task persisted");
    assert!(linked_task.capture_id.is_some());

    let hits = results(
        runtime
            .execute(AppEffect::StoreSearch {
                seq: 99,
                query: "ordering".to_owned(),
            })
            .await,
    );
    assert!(!hits.capture_ids.is_empty());
    assert!(!hits.task_ids.is_empty());
}

#[tokio::test]
async fn backup_export_effect_writes_full_tree_into_isolated_tempdir() {
    let root = unique_temp_dir("runtime-export-ok");
    let message = seeded_runtime()
        .await
        .execute(AppEffect::Backup(BackupEffect::StoreExportBackup {
            exports_root: Some(root.display().to_string()),
            include_media: true,
        }))
        .await
        .expect("export reply");
    let path = match message {
        AppMessage::Backup(BackupMessage::ExportBackupFinished(Ok(outcome))) => outcome.folder,
        AppMessage::Backup(BackupMessage::ExportBackupFinished(Err(err))) => {
            panic!("export failed: {err}")
        }
        other => panic!("unexpected reply: {other:?}"),
    };
    let folder = std::path::Path::new(&path);
    assert!(path.starts_with(&root.display().to_string()));
    let folder_name = folder
        .file_name()
        .and_then(|name| name.to_str())
        .expect("utf-8 folder name");
    assert!(folder_name.starts_with("essencia-backup-"));
    assert!(folder.join("backup.json").exists());
    assert!(folder.join("TASKS.md").exists());
    assert!(folder.join("COLLECTIONS.md").exists());
    let capture_count = std::fs::read_dir(folder.join("captures"))
        .expect("captures dir")
        .count();
    assert_eq!(capture_count, 28, "one Markdown file per seeded capture");
    std::fs::remove_dir_all(&root).expect("cleanup tempdir");
}

#[tokio::test]
async fn backup_export_error_path_surfaces_the_failure_reason() {
    let root = unique_temp_dir("runtime-export-err");
    let blocker = root.join("not-a-directory");
    std::fs::write(&blocker, b"file").expect("blocker file");
    let message = runtime()
        .execute(AppEffect::Backup(BackupEffect::StoreExportBackup {
            exports_root: Some(blocker.display().to_string()),
            include_media: true,
        }))
        .await
        .expect("export reply");
    match message {
        AppMessage::Backup(BackupMessage::ExportBackupFinished(Err(err))) => {
            assert!(err.contains("create export folder failed"));
        }
        other => panic!("expected an export failure, got: {other:?}"),
    }
    std::fs::remove_dir_all(&root).expect("cleanup tempdir");
}

#[tokio::test]
async fn boot_load_starts_with_empty_trash() {
    let data = loaded(runtime().boot_load().await);
    assert!(data.trashed_captures.is_empty());
}

#[tokio::test]
async fn trash_reply_hides_capture_and_linked_tasks_restore_reveals_them() {
    let runtime = seeded_runtime().await;
    let reply = runtime
        .clone()
        .execute(AppEffect::Capture(CaptureEffect::StoreTrashCapture {
            capture_id: "cap-shot-1".to_owned(),
        }))
        .await
        .expect("reload reply");
    let data = loaded(reply);
    assert!(!data.captures.iter().any(|c| c.id == "cap-shot-1"));
    assert_eq!(data.trashed_captures.len(), 1);
    assert_eq!(data.trashed_captures[0].id, "cap-shot-1");
    assert!(data.trashed_captures[0].deleted_at.is_some());
    assert!(
        data.tasks
            .iter()
            .all(|t| t.capture_id.as_deref() != Some("cap-shot-1")),
        "linked tasks hidden while the capture is trashed"
    );

    let reply = runtime
        .clone()
        .execute(AppEffect::Capture(CaptureEffect::StoreRestoreCapture {
            capture_id: "cap-shot-1".to_owned(),
        }))
        .await
        .expect("reload reply");
    let data = loaded(reply);
    assert!(data.captures.iter().any(|c| c.id == "cap-shot-1"));
    assert!(data.trashed_captures.is_empty());
    assert!(
        data.tasks
            .iter()
            .any(|t| t.capture_id.as_deref() == Some("cap-shot-1")),
        "linked tasks reappear cleanly after restore"
    );
}

#[tokio::test]
async fn permanent_delete_and_empty_trash_purge_for_real() {
    let runtime = seeded_runtime().await;
    for id in ["cap-shot-1", "cap-web-1"] {
        runtime
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreTrashCapture {
                capture_id: id.to_owned(),
            }))
            .await
            .expect("reload reply");
    }
    let data = loaded(runtime.clone().boot_load().await);
    assert_eq!(data.trashed_captures.len(), 2);
    let reply = runtime
        .clone()
        .execute(AppEffect::Capture(
            CaptureEffect::StorePermanentlyDeleteCapture {
                capture_id: "cap-shot-1".to_owned(),
            },
        ))
        .await
        .expect("reload reply");
    let data = loaded(reply);
    assert_eq!(data.trashed_captures.len(), 1);
    assert_eq!(data.trashed_captures[0].id, "cap-web-1");

    let reply = runtime
        .execute(AppEffect::Capture(CaptureEffect::StoreEmptyTrash))
        .await
        .expect("reload reply");
    let data = loaded(reply);
    assert!(data.trashed_captures.is_empty());
    assert!(!data.captures.iter().any(|c| c.id == "cap-web-1"));
}

#[tokio::test]
async fn unknown_ids_and_untrashed_restores_stay_quiet() {
    let runtime = seeded_runtime().await;
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreTrashCapture {
                capture_id: "no-such-capture".to_owned(),
            }))
            .await,
        None
    );
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreRestoreCapture {
                capture_id: "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            }))
            .await,
        None,
        "restoring a capture that was never trashed is a quiet no-op"
    );
    assert_eq!(
        runtime
            .execute(AppEffect::Capture(
                CaptureEffect::StorePermanentlyDeleteCapture {
                    capture_id: "no-such-capture".to_owned(),
                }
            ))
            .await,
        None
    );
}

fn peer_info(message: Option<AppMessage>) -> PeerSyncInfoData {
    match message {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoLoaded(Ok(info)))) => *info,
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoLoaded(Err(err)))) => {
            panic!("peer info failed: {err}")
        }
        other => panic!("expected PeerSyncInfoLoaded, got {other:?}"),
    }
}

/// A second device's pairing code, minted through the real services
/// pairing helpers on an isolated in-memory store (memory identity —
/// the OS keyring is never touched).
async fn other_device_code() -> String {
    let store = Arc::new(
        SpaceStore::open_with(
            StoreOpenMode::InMemory,
            Arc::new(crate::services::MemorySyncSecretStore::new()),
        )
        .await
        .unwrap(),
    );
    PeerSyncService::new(store).local_pairing_code().unwrap().0
}

#[tokio::test]
async fn peer_sync_load_pair_and_unpair_round_trip() {
    let runtime = runtime();

    // Load: identity + fingerprint + ESSA2 code + empty paired list.
    let info = peer_info(
        runtime
            .clone()
            .execute(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo))
            .await,
    );
    assert_eq!(info.device_id.len(), 16);
    assert_eq!(info.fingerprint.len(), 9, "abcd-ef01 shape");
    assert!(info.fingerprint.contains('-'));
    assert!(info.pairing_code.starts_with("ESSA2:"));
    assert!(info.paired_devices.is_empty());
    assert_eq!(info.sealed_event_count, 0);

    // Pairing with this device's own code is rejected honestly.
    let own_code = info.pairing_code.clone();
    match runtime
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StorePairFromCode {
            code: own_code,
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairFinished(Err(err)))) => {
            assert!(err.contains("belongs to this device"), "got: {err}");
        }
        other => panic!("expected self-pair rejection, got {other:?}"),
    }

    // Invalid codes error on the peer channel and pair nothing.
    for bad in ["https://example.com", "ESSA1:!!!!", "ESSA1:not-json"] {
        match runtime
            .clone()
            .execute(AppEffect::PeerSync(PeerSyncEffect::StorePairFromCode {
                code: bad.to_owned(),
            }))
            .await
        {
            Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairFinished(Err(err)))) => {
                assert!(err.contains("invalid pairing code"), "got: {err}");
            }
            other => panic!("expected invalid-code rejection, got {other:?}"),
        }
    }
    let info = peer_info(
        runtime
            .clone()
            .execute(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo))
            .await,
    );
    assert!(info.paired_devices.is_empty(), "bad codes paired nothing");

    // A real ESSA1 code pairs its emitter; the pairing persists.
    let code = other_device_code().await;
    let peer_device_id = match runtime
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StorePairFromCode {
            code,
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairFinished(Ok(summary)))) => {
            assert_eq!(summary.device.label, "Essencia desktop");
            assert_ne!(summary.device.device_id, info.device_id);
            summary.device.device_id
        }
        other => panic!("expected pair success, got {other:?}"),
    };
    let info = peer_info(
        runtime
            .clone()
            .execute(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo))
            .await,
    );
    assert_eq!(info.paired_devices.len(), 1);
    assert_eq!(info.paired_devices[0].device_id, peer_device_id);

    // Unpair removes the device persistently (and prunes tombstones).
    match runtime
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StoreUnpairDevice {
            device_id: peer_device_id.clone(),
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncUnpairFinished(Ok(id)))) => {
            assert_eq!(id, peer_device_id)
        }
        other => panic!("expected unpair success, got {other:?}"),
    }
    let info = peer_info(
        runtime
            .clone()
            .execute(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo))
            .await,
    );
    assert!(
        info.paired_devices.is_empty(),
        "unpair persists across loads"
    );
}

#[tokio::test]
async fn peer_info_load_carries_node_id_and_qr_svg() {
    let runtime = runtime();
    let info = peer_info(
        runtime
            .clone()
            .execute(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo))
            .await,
    );
    let node_id = info
        .node_id
        .clone()
        .expect("persisted endpoint identity mints a node id");
    assert!(!node_id.is_empty());
    let svg = String::from_utf8(info.pairing_qr_svg.clone()).expect("qr svg is utf8");
    assert!(svg.starts_with("<?xml"), "svg prolog present");
    assert!(svg.contains("<svg"), "svg root present");
    assert!(svg.len() > 100, "qr svg is a real rendering, not a stub");
    // Debug redacts the pairing code (and never dumps the qr bytes).
    let debug = format!("{info:?}");
    assert!(!debug.contains(&info.pairing_code));
}

#[tokio::test]
async fn sync_now_without_paired_node_peers_errors_honestly() {
    let runtime = runtime();
    match runtime
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StoreSyncPeersNow))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncFinished(Err(err)))) => {
            assert!(err.contains("No paired devices"), "got: {err}");
        }
        other => panic!("expected honest no-peer sync error, got {other:?}"),
    }
}

#[tokio::test]
async fn sync_prefs_save_persists_and_info_carries_toggles() {
    let runtime = runtime();
    match runtime
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StoreSaveSyncPrefs {
            sync_images: false,
            sync_audio: true,
            allow_relay: true,
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncPrefsSaved(Ok((
            false,
            true,
            true,
        ))))) => {}
        other => panic!("expected prefs save reply, got {other:?}"),
    }
    let info = peer_info(
        runtime
            .clone()
            .execute(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo))
            .await,
    );
    assert!(
        !info.sync_images && info.sync_audio && info.allow_relay,
        "info carries toggles incl. relay"
    );
}

#[tokio::test]
async fn debounced_auto_sync_fires_once_and_fails_silently() {
    use crate::services::core::crypto::DeviceIdentity;
    use crate::services::core::ids::DeviceId;
    use crate::services::core::pairing::PairingPayload;

    let runtime = runtime();
    // Pair a fake peer whose node id can never be dialed: the
    // auto-sync must still finish (as a silent Err event), fast.
    let store = runtime.store_arc().await.unwrap();
    let service = PeerSyncService::new(store);
    let payload = PairingPayload::new(
        "Fake peer",
        DeviceId::generate(),
        &DeviceIdentity::generate(),
        service.identity().vault(),
        Some("not-a-node".to_owned()),
        None,
    );
    match runtime
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StorePairFromCode {
            code: payload.encode().unwrap(),
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairFinished(Ok(_)))) => {}
        other => panic!("expected fake pairing, got {other:?}"),
    }

    // Two rapid schedules debounce into ONE finished event.
    runtime
        .schedule_auto_sync_delayed(std::time::Duration::from_millis(200))
        .await;
    runtime
        .schedule_auto_sync_delayed(std::time::Duration::from_millis(200))
        .await;
    let event = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        runtime.clone().await_auto_sync_event(),
    )
    .await
    .expect("auto-sync event lands");
    match event {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncAutoSyncFinished(Err(_)))) => {}
        other => panic!("expected silent auto-sync failure, got {other:?}"),
    }
    // The superseded timer never fires a second event.
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(600),
            runtime.await_auto_sync_event(),
        )
        .await
        .is_err(),
        "debounce collapsed the burst into one sync"
    );
}

#[tokio::test]
async fn lan_listen_toggle_on_then_off() {
    let runtime = runtime();
    assert!(!runtime.lan_listening_active().await);
    match runtime
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: true,
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true)))) => {}
        other => panic!("expected listen-on success, got {other:?}"),
    }
    assert!(runtime.lan_listening_active().await, "listener task live");
    // Idempotent second start while already listening.
    match runtime
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: true,
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true)))) => {}
        other => panic!("expected idempotent listen-on, got {other:?}"),
    }
    match runtime
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: false,
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(false)))) => {}
        other => panic!("expected listen-off success, got {other:?}"),
    }
    // Cancellation lands promptly: await resolves to None (no session).
    let awaited = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        runtime.clone().await_lan_listen(),
    )
    .await
    .expect("await resolves after toggle-off");
    assert_eq!(awaited, None, "toggled-off listener delivers no session");
}

/// Live two-runtime sync over LAN/mDNS on localhost: B listens,
/// A pairs B and Syncs now; B's UUID capture (dual-written sealed
/// event) must cross to A. Memory identity stores only — the OS
/// keyring is never touched.
#[tokio::test]
async fn live_sync_now_between_two_runtimes_over_lan() {
    let runtime_a = runtime();
    let runtime_b = runtime();

    let info_b = peer_info(
        runtime_b
            .clone()
            .execute(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo))
            .await,
    );
    assert!(info_b.node_id.is_some());

    // A pairs from B's code (pristine A adopts B's vault).
    match runtime_a
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StorePairFromCode {
            code: info_b.pairing_code.clone(),
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairFinished(Ok(outcome)))) => {
            assert_eq!(outcome.device.device_id, info_b.device_id);
            assert!(outcome.vault_adopted, "pristine A adopts B vault");
        }
        other => panic!("expected pair success, got {other:?}"),
    }

    // B saves a UUID capture: dual-write seals a sync event for A.
    let capture_id = uuid::Uuid::now_v7().to_string();
    assert_eq!(
        runtime_b
            .clone()
            .execute(AppEffect::Capture(CaptureEffect::StoreSaveCapture {
                capture: Box::new(sample_capture(&capture_id, "From B over LAN")),
            }))
            .await,
        None
    );

    // B listens (foreground), A syncs now against the paired node.
    match runtime_b
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: true,
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true)))) => {}
        other => panic!("expected listen-on, got {other:?}"),
    }
    let sync = tokio::time::timeout(
        std::time::Duration::from_secs(120),
        runtime_a
            .clone()
            .execute(AppEffect::PeerSync(PeerSyncEffect::StoreSyncPeersNow)),
    )
    .await
    .expect("sync now completes within discovery retries");
    match sync {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncFinished(Ok(outcome)))) => {
            assert_eq!(outcome.peers_contacted, 1, "summary: {}", outcome.summary);
            assert!(outcome.applied >= 1, "B event applied on A: {outcome:?}");
            assert!(outcome.workspace_changed);
        }
        other => panic!("expected sync success, got {other:?}"),
    }

    // B's listener session completes with the same exchange.
    let listened = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        runtime_b.clone().await_lan_listen(),
    )
    .await
    .expect("listen session resolves");
    match listened {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenSessionFinished(Ok(outcome)))) => {
            assert!(outcome.events_sent >= 1, "B sent its event: {outcome:?}");
        }
        other => panic!("expected listen session success, got {other:?}"),
    }

    // A can now load B's capture from its workspace.
    let data = loaded(runtime_a.clone().boot_load().await);
    assert!(
        data.captures.iter().any(|c| c.id == capture_id),
        "B capture crossed to A"
    );
    // Auto-listen: the listener stays up after its session; the
    // toggle-off below stops it cleanly.
    assert!(
        runtime_b.lan_listening_active().await,
        "listener survives its first session"
    );
    match runtime_b
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: false,
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(false)))) => {}
        other => panic!("expected listen-off, got {other:?}"),
    }
}

/// Live dual-ALPN pair + immediate sync over LAN/mDNS: the phone
/// dials `essencia-pair/v1`, Desktop surfaces the prompt lane
/// event, Accept persists the peer and replies, and the phone's
/// follow-up `essencia-sync/v1` session crosses on the still-live
/// listener. Memory identity stores only (no OS keyring, no OS
/// notifications under test).
#[tokio::test]
async fn lan_pair_request_accept_then_immediate_sync() {
    use crate::services::core::ids::DeviceId;

    let vault = crate::services::core::crypto::VaultKey::generate();
    let desktop_runtime = StoreRuntime::with_secret_store(
        StoreOpenTarget::InMemory,
        Arc::new(crate::services::MemorySyncSecretStore::with_identity(
            crate::services::SyncIdentity::with_material(
                DeviceId::parse("a1a2a3a4a5a6a7a8").unwrap(),
                vault.clone(),
            ),
        )),
    );
    let desktop_info = peer_info(
        desktop_runtime
            .clone()
            .execute(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo))
            .await,
    );
    let desktop_node = desktop_info.node_id.clone().expect("desktop node id");

    // Phone peer: same vault, own device/endpoint identity, one
    // UUID capture queued as a sealed sync event.
    let phone_store = Arc::new(
        SpaceStore::open_with(
            StoreOpenMode::InMemory,
            Arc::new(crate::services::MemorySyncSecretStore::with_identity(
                crate::services::SyncIdentity::with_material(
                    DeviceId::parse("b1b2b3b4b5b6b7b8").unwrap(),
                    vault.clone(),
                ),
            )),
        )
        .await
        .unwrap(),
    );
    let capture_id = uuid::Uuid::now_v7().to_string();
    phone_store
        .save_capture(
            LOCAL_SOURCE_ID,
            &CaptureRecord::from(&sample_capture(&capture_id, "From phone pair")),
        )
        .await
        .unwrap();
    let phone_service = Arc::new(PeerSyncService::new(phone_store));
    // Bind (and start browsing) before Desktop announces.
    let (phone_endpoint, _phone_discovery) = phone_service.bind_lan_endpoint().await.unwrap();
    let phone_node = phone_endpoint.id().to_string();

    match desktop_runtime
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: true,
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true)))) => {}
        other => panic!("expected listen-on, got {other:?}"),
    }

    let pair_service = phone_service.clone();
    let pair_endpoint = phone_endpoint.clone();
    let pair_node = desktop_node.clone();
    let pair_task = tokio::spawn(async move {
        pair_service
            .request_pairing(&pair_endpoint, &pair_node, "Essencia Mobile")
            .await
    });

    // The prompt arrives as a lane event while the listener stays up.
    let first = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        desktop_runtime.clone().await_lan_listen(),
    )
    .await
    .expect("pair prompt lane event lands");
    match first {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestReceived(pending))) => {
            assert_eq!(pending.label, "Essencia Mobile");
            assert_eq!(pending.device_id, "b1b2b3b4b5b6b7b8");
            assert_eq!(pending.node_id, phone_node);
        }
        other => panic!("expected pair request prompt, got {other:?}"),
    }

    assert_eq!(
        desktop_runtime
            .clone()
            .execute(AppEffect::PeerSync(
                PeerSyncEffect::StoreRespondPairRequest { accepted: true }
            ))
            .await,
        None
    );
    let accepted = tokio::time::timeout(std::time::Duration::from_secs(30), pair_task)
        .await
        .expect("phone receives its decision")
        .expect("phone task ok")
        .expect("phone pair request answered");
    assert!(accepted, "phone told accepted: true");

    // Desktop persisted the peer before replying.
    let info = peer_info(
        desktop_runtime
            .clone()
            .execute(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo))
            .await,
    );
    assert!(
        info.paired_devices
            .iter()
            .any(|row| row.device_id == "b1b2b3b4b5b6b7b8" && row.label == "Essencia Mobile"),
        "accepted phone persisted in paired_devices: {:?}",
        info.paired_devices
    );

    // Immediately sync, as mobile Slice 1 does after acceptance.
    let stats = tokio::time::timeout(
        std::time::Duration::from_secs(120),
        phone_service.sync_with_peer_endpoint(&phone_endpoint, &desktop_node),
    )
    .await
    .expect("follow-up sync completes")
    .expect("follow-up sync ok");
    assert_eq!(stats.events_sent, 1, "phone event sent on follow-up sync");

    // Lane events: accepted-peer notice, then the session finish.
    let mut saw_accepted = false;
    loop {
        let event = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            desktop_runtime.clone().await_lan_listen(),
        )
        .await
        .expect("lane event lands");
        match event {
            Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestAccepted(summary))) => {
                saw_accepted = true;
                assert_eq!(summary.device_id, "b1b2b3b4b5b6b7b8");
            }
            Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenSessionFinished(Ok(
                outcome,
            )))) => {
                assert!(outcome.applied >= 1, "phone event applied: {outcome:?}");
                break;
            }
            other => panic!("unexpected lane event {other:?}"),
        }
    }
    assert!(saw_accepted, "accepted-peer lane event delivered");

    let data = loaded(desktop_runtime.clone().boot_load().await);
    assert!(
        data.captures.iter().any(|c| c.id == capture_id),
        "phone capture crossed to Desktop on the follow-up sync"
    );
    assert!(
        desktop_runtime.lan_listening_active().await,
        "auto-listen survives the follow-up sync session"
    );
    match desktop_runtime
        .clone()
        .execute(AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
            on: false,
        }))
        .await
    {
        Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(false)))) => {}
        other => panic!("expected listen-off, got {other:?}"),
    }
}

#[tokio::test]
async fn update_capture_content_persists_inline_edit() {
    let runtime = seeded_runtime().await;
    assert_eq!(
        runtime
            .clone()
            .execute(AppEffect::Capture(
                CaptureEffect::StoreUpdateCaptureContent {
                    capture_id: "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
                    title: "Edited inline".to_owned(),
                    body: "Edited body".to_owned(),
                }
            ))
            .await,
        None,
        "inline edit persists quietly"
    );
    let data = loaded(runtime.clone().boot_load().await);
    let edited = data
        .captures
        .iter()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        .expect("0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    assert_eq!(edited.title, "Edited inline");
    assert_eq!(edited.body, "Edited body");
}
