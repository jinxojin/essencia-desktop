//! Layer 1 — opaque async SQLite + FTS5 SpaceStore handle exposed by
//! `src/app` so Layer 2 (`src/ui`) can drive local persistence through
//! [`AppEffect`]s without ever importing `crate::services`,
//! `crate::database`, or `sqlx`.
//!
//! Mirrors [`super::mcp_runtime`]: the handle is `Clone`, the underlying
//! [`SpaceStore`] is opened lazily exactly once (shared across clones via
//! `Arc<tokio::sync::OnceCell>`), and every return value is an app-domain
//! type — no store, sqlx, or database types leak out of this module.

use std::sync::Arc;

use tokio::sync::{Mutex, OnceCell};
use tracing::debug;

use crate::services::{
    AiConfig, CaptureRecord, CollectionRecord, LOCAL_SOURCE_ID, ManagedAiConfig, PeerSyncService,
    ServiceTaskStatus, SpaceStore, StoreOpenMode, SyncSecretStore, TaskRecord, default_exports_dir,
    export_workspace_backup, now_local,
};

use super::domain::{
    LocalSearchHits, LocalWorkspaceData, PairedDeviceSummary, PeerSyncInfoData, StoreOpenTarget,
};
use super::{AppEffect, AppMessage, EffectFamily};

/// FTS5 hit cap applied to local BM25 searches.
const SEARCH_LIMIT: i64 = 50;

/// Opaque async handle bridging local [`AppEffect`]s to [`SpaceStore`]
/// (SQLite + FTS5 persistence). MCP effects belong to [`super::McpRuntime`]
/// and are ignored here.
#[derive(Clone)]
pub struct StoreRuntime {
    mode: StoreOpenMode,
    store: Arc<OnceCell<Arc<SpaceStore>>>,
    write_gate: Arc<Mutex<()>>,
    secrets: Option<Arc<dyn SyncSecretStore>>,
}

impl std::fmt::Debug for StoreRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreRuntime")
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl StoreRuntime {
    /// Create a handle for the given open target. The database is opened
    /// lazily on first use, exactly once, and shared across clones.
    pub fn new(target: StoreOpenTarget) -> Self {
        Self {
            mode: target.into(),
            store: Arc::new(OnceCell::new()),
            write_gate: Arc::new(Mutex::new(())),
            secrets: None,
        }
    }

    /// Create a handle with an injected sync-identity store. Tests pass a
    /// `MemorySyncSecretStore` so the live OS keyring is never touched.
    pub fn with_secret_store(target: StoreOpenTarget, secrets: Arc<dyn SyncSecretStore>) -> Self {
        Self {
            mode: target.into(),
            store: Arc::new(OnceCell::new()),
            write_gate: Arc::new(Mutex::new(())),
            secrets: Some(secrets),
        }
    }

    async fn store_cell(&self) -> Result<&Arc<SpaceStore>, String> {
        self.store
            .get_or_try_init(|| async {
                let opened = match &self.secrets {
                    Some(secrets) => {
                        SpaceStore::open_with(self.mode.clone(), Arc::clone(secrets)).await
                    }
                    None => SpaceStore::open_with_os_keyring(self.mode.clone()).await,
                };
                opened.map(Arc::new)
            })
            .await
            .map_err(|err| format!("local store unavailable: {err}"))
    }

    /// The lazily opened shared store; error mapped to an opaque message.
    async fn store(&self) -> Result<&SpaceStore, String> {
        Ok(self.store_cell().await?.as_ref())
    }

    /// Shared `Arc` handle for services that take ownership (peer sync).
    async fn store_arc(&self) -> Result<Arc<SpaceStore>, String> {
        Ok(Arc::clone(self.store_cell().await?))
    }

    /// Execute a peer-sync effect (Phase B4a / D11) through
    /// [`PeerSyncService`] and reply on the peer-sync channel. Pairing
    /// decodes `ESSA1:...` codes in the services layer; unpairing removes
    /// the paired device and prunes acked tombstones (ADR-0005 §5).
    async fn execute_peer_sync(self, effect: AppEffect) -> Option<AppMessage> {
        let is_load = matches!(effect, AppEffect::StoreLoadPeerSyncInfo);
        let _write_guard = if is_load {
            None
        } else {
            Some(self.write_gate.lock().await)
        };
        let service = match self.store_arc().await {
            Ok(store) => PeerSyncService::new(store),
            Err(msg) => {
                return Some(match effect {
                    AppEffect::StoreLoadPeerSyncInfo => AppMessage::PeerSyncInfoLoaded(Err(msg)),
                    AppEffect::StorePairFromCode { .. } => {
                        AppMessage::PeerSyncPairFinished(Err(msg))
                    }
                    AppEffect::StoreUnpairDevice { .. } => {
                        AppMessage::PeerSyncUnpairFinished(Err(msg))
                    }
                    _ => unreachable!("checked by execute_peer_sync dispatch"),
                });
            }
        };
        Some(match effect {
            AppEffect::StoreLoadPeerSyncInfo => AppMessage::PeerSyncInfoLoaded(
                service
                    .load_info()
                    .await
                    .map(|info| Box::new(peer_info_data(info)))
                    .map_err(|err| err.to_string()),
            ),
            AppEffect::StorePairFromCode { code } => AppMessage::PeerSyncPairFinished(
                service
                    .pair_from_pairing_code(&code)
                    .await
                    .map(|row| {
                        Box::new(PairedDeviceSummary {
                            device_id: row.device_id,
                            label: row.label,
                            node_id: row.node_id,
                            server_url: row.server_url,
                        })
                    })
                    .map_err(|err| err.to_string()),
            ),
            AppEffect::StoreUnpairDevice { device_id } => {
                let result = match service.unpair_device(&device_id).await {
                    Ok(_) => service
                        .prune_acked_tombstones()
                        .await
                        .map(|_| device_id.clone())
                        .map_err(|err| err.to_string()),
                    Err(err) => Err(err.to_string()),
                };
                AppMessage::PeerSyncUnpairFinished(result)
            }
            _ => unreachable!("checked by execute_peer_sync dispatch"),
        })
    }

    /// Open the store once and load the full local workspace + preferences.
    /// Holds the same `write_gate` as [`Self::execute`] mutations so a boot
    /// reload can never read torn mid-write state.
    pub async fn boot_load(self) -> AppMessage {
        let _write_guard = self.write_gate.lock().await;
        self.reload_unlocked().await
    }

    async fn reload_message(&self) -> AppMessage {
        let _write_guard = self.write_gate.lock().await;
        self.reload_unlocked().await
    }

    /// Reload WITHOUT the gate: call only while the caller already holds
    /// `write_gate` (e.g. from [`Self::execute`] or [`Self::boot_load`]).
    async fn reload_unlocked(&self) -> AppMessage {
        match self.store().await {
            Ok(store) => match store.load_workspace().await {
                Ok(data) => AppMessage::WorkspaceLoaded(Ok(Box::new(
                    LocalWorkspaceData::from_store(data, store.location_label()),
                ))),
                Err(err) => AppMessage::WorkspaceLoaded(Err(err.to_string())),
            },
            Err(msg) => AppMessage::WorkspaceLoaded(Err(msg)),
        }
    }

    /// Execute one [`AppEffect`] asynchronously and map to an [`AppMessage`].
    /// `None` is returned for MCP effects (they belong to
    /// [`super::McpRuntime`]) and for successful mutations that need no UI
    /// feedback; failures surface as [`AppMessage::PersistenceFailed`].
    pub async fn execute(self, effect: AppEffect) -> Option<AppMessage> {
        if effect.family() != EffectFamily::Store {
            return None;
        }
        // Peer-sync effects reply on their own channel (never the MCP or
        // generic persistence banners) and need an owned store handle.
        if matches!(
            effect,
            AppEffect::StoreLoadPeerSyncInfo
                | AppEffect::StorePairFromCode { .. }
                | AppEffect::StoreUnpairDevice { .. }
        ) {
            return self.execute_peer_sync(effect).await;
        }
        let is_read_only = matches!(
            effect,
            AppEffect::StoreSearch { .. } | AppEffect::StoreReloadWorkspace
        );
        let _write_guard = if is_read_only {
            None
        } else {
            Some(self.write_gate.lock().await)
        };
        let store = match self.store().await {
            Ok(store) => store,
            Err(msg) => return Some(AppMessage::PersistenceFailed(msg)),
        };
        match effect {
            AppEffect::StoreSearch { seq, query } => {
                match store.search(LOCAL_SOURCE_ID, &query, SEARCH_LIMIT).await {
                    Ok(hits) => Some(AppMessage::SearchResultsReady {
                        seq,
                        query,
                        result: Ok(Box::new(LocalSearchHits::from(hits))),
                    }),
                    Err(err) => Some(AppMessage::SearchResultsReady {
                        seq,
                        query,
                        result: Err(err.to_string()),
                    }),
                }
            }
            AppEffect::StoreSaveCapture { capture } => quiet(
                store
                    .save_capture(LOCAL_SOURCE_ID, &CaptureRecord::from(&*capture))
                    .await
                    .map_err(|err| err.to_string()),
                "save capture",
            ),
            AppEffect::StoreSaveTask { task } => quiet(
                store
                    .save_task(LOCAL_SOURCE_ID, &TaskRecord::from(&*task))
                    .await
                    .map_err(|err| err.to_string()),
                "save task",
            ),
            AppEffect::StoreToggleTask { task_id, status } => quiet(
                store
                    .set_task_status(LOCAL_SOURCE_ID, &task_id, ServiceTaskStatus::from(status))
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "toggle task",
            ),
            AppEffect::StoreDeleteCapture { capture_id } => quiet(
                store
                    .delete_capture(LOCAL_SOURCE_ID, &capture_id)
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "delete capture",
            ),
            // Slice 2 Trash lifecycle: trash/restore/purge/empty reply with a
            // full workspace reload so linked tasks leave and re-enter the
            // active lists cleanly and `trashed_captures` stays authoritative.
            AppEffect::StoreTrashCapture { capture_id } => match store
                .trash_capture(LOCAL_SOURCE_ID, &capture_id)
                .await
                .map_err(|err| err.to_string())
            {
                Ok(true) => Some(self.reload_unlocked().await),
                Ok(false) => {
                    debug!(capture_id, "trash on unknown capture id; ignored");
                    None
                }
                Err(err) => Some(AppMessage::PersistenceFailed(format!(
                    "trash capture failed: {err}"
                ))),
            },
            AppEffect::StoreRestoreCapture { capture_id } => match store
                .restore_capture(LOCAL_SOURCE_ID, &capture_id)
                .await
                .map_err(|err| err.to_string())
            {
                Ok(true) => Some(self.reload_unlocked().await),
                Ok(false) => {
                    debug!(capture_id, "restore on untrashed capture id; ignored");
                    None
                }
                Err(err) => Some(AppMessage::PersistenceFailed(format!(
                    "restore capture failed: {err}"
                ))),
            },
            AppEffect::StorePermanentlyDeleteCapture { capture_id } => match store
                .permanently_delete_capture(LOCAL_SOURCE_ID, &capture_id)
                .await
                .map_err(|err| err.to_string())
            {
                Ok(true) => Some(self.reload_unlocked().await),
                Ok(false) => {
                    debug!(
                        capture_id,
                        "permanent delete on unknown capture id; ignored"
                    );
                    None
                }
                Err(err) => Some(AppMessage::PersistenceFailed(format!(
                    "permanently delete capture failed: {err}"
                ))),
            },
            AppEffect::StoreEmptyTrash => match store
                .empty_trash(LOCAL_SOURCE_ID)
                .await
                .map_err(|err| err.to_string())
            {
                Ok(purged) => {
                    debug!(purged, "trash emptied");
                    Some(self.reload_unlocked().await)
                }
                Err(err) => Some(AppMessage::PersistenceFailed(format!(
                    "empty trash failed: {err}"
                ))),
            },
            AppEffect::StoreUpdateCaptureContent {
                capture_id,
                title,
                body,
            } => quiet(
                store
                    .update_capture_content(LOCAL_SOURCE_ID, &capture_id, &title, &body)
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "update capture content",
            ),
            AppEffect::StoreDeleteTask { task_id } => quiet(
                store
                    .delete_task(LOCAL_SOURCE_ID, &task_id)
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "delete task",
            ),
            AppEffect::StoreDeleteEvent { event_id } => quiet(
                store
                    .delete_event(LOCAL_SOURCE_ID, &event_id)
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "delete event",
            ),
            AppEffect::StoreSaveCollection { collection } => quiet(
                store
                    .save_collection(LOCAL_SOURCE_ID, &CollectionRecord::from(&*collection))
                    .await
                    .map_err(|err| err.to_string()),
                "save collection",
            ),
            AppEffect::StoreToggleCollectionMembership {
                capture_id,
                collection_id,
            } => quiet(
                store
                    .toggle_collection_membership(LOCAL_SOURCE_ID, &collection_id, &capture_id)
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "toggle collection membership",
            ),
            AppEffect::StoreDeleteCollection { collection_id } => quiet(
                store
                    .delete_collection(LOCAL_SOURCE_ID, &collection_id)
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "delete collection",
            ),
            AppEffect::StoreSaveTheme { theme } => quiet(
                store
                    .save_theme(theme.label())
                    .await
                    .map_err(|err| err.to_string()),
                "save theme",
            ),
            AppEffect::StoreSaveExtraDark { on } => quiet(
                store
                    .save_extra_dark(on)
                    .await
                    .map_err(|err| err.to_string()),
                "save extra dark",
            ),
            AppEffect::StoreSaveSidebarMode { mode } => quiet(
                store
                    .save_sidebar_mode(mode.label())
                    .await
                    .map_err(|err| err.to_string()),
                "save sidebar mode",
            ),
            AppEffect::StoreSaveReducedMotion { on } => quiet(
                store
                    .save_reduced_motion(on)
                    .await
                    .map_err(|err| err.to_string()),
                "save reduced motion",
            ),
            AppEffect::StoreSaveClipboardSuggest { on } => quiet(
                store
                    .save_clipboard_suggest(on)
                    .await
                    .map_err(|err| err.to_string()),
                "save clipboard suggest",
            ),
            AppEffect::StoreSaveHotkeys { bindings } => quiet(
                store
                    .save_hotkeys(&bindings)
                    .await
                    .map_err(|err| err.to_string()),
                "save hotkeys",
            ),
            AppEffect::StoreSaveGlobalHotkeys { bindings } => quiet(
                store
                    .save_global_hotkeys(&bindings)
                    .await
                    .map_err(|err| err.to_string()),
                "save global hotkeys",
            ),
            AppEffect::StoreSaveAiConfig { config } => quiet(
                store
                    .save_ai_config(&AiConfig::from(&*config))
                    .await
                    .map_err(|err| err.to_string()),
                "save local AI config",
            ),
            AppEffect::StoreSaveManagedAiConfig { config } => quiet(
                store
                    .save_managed_ai_config(&ManagedAiConfig::from(&*config))
                    .await
                    .map_err(|err| err.to_string()),
                "save managed AI config",
            ),
            AppEffect::StoreClearWorkspace => {
                match store.clear_workspace().await.map_err(|err| err.to_string()) {
                    Ok(()) => Some(self.reload_unlocked().await),
                    Err(err) => Some(AppMessage::PersistenceFailed(format!(
                        "clear workspace failed: {err}"
                    ))),
                }
            }
            AppEffect::StoreResetSampleData => {
                match store
                    .reset_sample_data()
                    .await
                    .map_err(|err| err.to_string())
                {
                    Ok(()) => Some(self.reload_unlocked().await),
                    Err(err) => Some(AppMessage::PersistenceFailed(format!(
                        "reset sample data failed: {err}"
                    ))),
                }
            }
            AppEffect::StoreReloadWorkspace => Some(self.reload_message().await),
            AppEffect::StoreExportBackup { exports_root } => {
                let root = exports_root
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(default_exports_dir);
                let result = export_workspace_backup(store, &root, now_local())
                    .await
                    .map(|summary| summary.folder.display().to_string());
                Some(AppMessage::ExportBackupFinished(result))
            }
            // Peer-sync effects were dispatched to `execute_peer_sync`
            // above; they can never reach this match.
            AppEffect::StoreLoadPeerSyncInfo
            | AppEffect::StorePairFromCode { .. }
            | AppEffect::StoreUnpairDevice { .. } => {
                unreachable!("dispatched to execute_peer_sync above")
            }
            // MCP effects were filtered by the `EffectFamily::Store` gate
            // above; an exhaustive match with NO `_ =>` catch-all keeps a
            // future Media/AI variant a compile error until it is routed.
            AppEffect::McpStartOAuth { .. }
            | AppEffect::McpCompleteManualCallback(_)
            | AppEffect::McpCancelOAuth
            | AppEffect::McpSyncWorkspace
            | AppEffect::McpCheckHealth
            | AppEffect::McpDisconnect
            | AppEffect::McpFetchDetail { .. }
            | AppEffect::McpFetchTranscript { .. }
            | AppEffect::McpSearchRemote { .. }
            | AppEffect::McpCreateTodo { .. }
            | AppEffect::McpToggleTodo { .. }
            | AppEffect::McpAcceptSuggestion { .. }
            | AppEffect::McpDeleteTodo { .. }
            | AppEffect::MediaCaptureScreen { .. }
            | AppEffect::MediaPasteClipboard { .. }
            | AppEffect::ProbeClipboard { .. }
            | AppEffect::MediaStartVoice { .. }
            | AppEffect::MediaStopVoice { .. }
            | AppEffect::MediaAudioPlay { .. }
            | AppEffect::MediaAudioPause
            | AppEffect::MediaAudioResume
            | AppEffect::MediaAudioSeek { .. }
            | AppEffect::MediaAudioStop
            | AppEffect::AiProcessCapture { .. }
            | AppEffect::AiCheckHealth { .. }
            | AppEffect::AiRefreshManagedStatus { .. }
            | AppEffect::AiDownloadPreset { .. }
            | AppEffect::AiCancelDownload
            | AppEffect::AiDeletePreset { .. }
            | AppEffect::AiStartManaged { .. }
            | AppEffect::AiStopManaged { .. }
            | AppEffect::OpenGlobalShortcutPortal
            | AppEffect::ApplyNiriGlobalHotkeys { .. } => {
                unreachable!("checked by EffectFamily::Store")
            }
        }
    }
}

/// Map the services peer-sync snapshot into the app-domain payload. The
/// paired-row fields are read by inference from the services return type —
/// this layer never names database types.
fn peer_info_data(info: crate::services::PeerSyncInfo) -> PeerSyncInfoData {
    PeerSyncInfoData {
        device_id: info.device_id,
        fingerprint: info.fingerprint,
        pairing_code: info.pairing_code,
        paired_devices: info
            .paired_devices
            .into_iter()
            .map(|row| PairedDeviceSummary {
                device_id: row.device_id,
                label: row.label,
                node_id: row.node_id,
                server_url: row.server_url,
            })
            .collect(),
        sealed_event_count: info.sealed_event_count,
    }
}

/// Successful local mutation needs no UI message; failures become
/// [`AppMessage::PersistenceFailed`].
fn quiet(result: Result<(), String>, action: &str) -> Option<AppMessage> {
    match result {
        Ok(()) => {
            debug!(action, "store mutation persisted");
            None
        }
        Err(err) => Some(AppMessage::PersistenceFailed(format!(
            "{action} failed: {err}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        AppMessage, Capture, CaptureKind, GlobalHotkeyBindings, LocalWorkspaceData, SidebarMode,
        StoreOpenTarget, ThemeMode,
    };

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

    #[tokio::test]
    async fn boot_load_seeds_and_reports_location() {
        let data = loaded(runtime().boot_load().await);
        assert_eq!(data.captures.len(), 28);
        assert_eq!(data.tasks.len(), 12);
        assert!(data.events.is_empty(), "demo events are no longer seeded");
        assert_eq!(data.collections.len(), 3);
        assert_eq!(data.db_location, "in-memory");
        assert_eq!(data.theme, ThemeMode::Light);
        assert_eq!(data.sidebar_mode, SidebarMode::Docked);
        assert!(!data.reduced_motion);
        assert!(data.clipboard_preview.is_none());
        assert!(data.captures.iter().any(|c| c.id == "cap-note-1"));
    }

    #[tokio::test]
    async fn clone_shares_one_lazily_opened_store() {
        let runtime = runtime();
        let first = runtime.clone().boot_load().await;
        assert_eq!(loaded(first).captures.len(), 28);
        // A second handle on the same Arc sees the same (seeded) store.
        let second = runtime.execute(AppEffect::StoreReloadWorkspace).await;
        assert_eq!(loaded(second.unwrap()).captures.len(), 28);
    }

    #[tokio::test]
    async fn save_delete_and_toggle_round_trip_through_sqlite() {
        let runtime = runtime();
        assert_eq!(
            runtime
                .clone()
                .execute(AppEffect::StoreSaveCapture {
                    capture: Box::new(sample_capture("cap-rt-1", "Round trip note")),
                })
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
                .execute(AppEffect::StoreDeleteCapture {
                    capture_id: "cap-rt-1".to_owned(),
                })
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
                .execute(AppEffect::StoreToggleTask {
                    task_id: "task-1".to_owned(),
                    status: crate::app::TaskStatus::Completed,
                })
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
                .execute(AppEffect::StoreToggleCollectionMembership {
                    capture_id: "cap-web-1".to_owned(),
                    collection_id: "col-manual-1".to_owned(),
                })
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
                .execute(AppEffect::StoreToggleTask {
                    task_id: "no-such-task".to_owned(),
                    status: crate::app::TaskStatus::Completed,
                })
                .await,
            None
        );
        assert_eq!(
            runtime
                .execute(AppEffect::StoreDeleteCapture {
                    capture_id: "no-such-capture".to_owned(),
                })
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
        let data = loaded(runtime.clone().boot_load().await);
        assert_eq!(data.theme, ThemeMode::Dark);
        assert!(data.extra_dark_preferred);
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
                .execute(AppEffect::StoreSaveGlobalHotkeys {
                    bindings: encoded.to_owned()
                })
                .await,
            None,
            "silent success for a persisted global hotkey row"
        );
        let data = loaded(runtime.clone().boot_load().await);
        assert_eq!(data.global_hotkeys.encode(), encoded);
        // Re-saving (e.g. Reset to defaults) replaces the row.
        runtime
            .clone()
            .execute(AppEffect::StoreSaveGlobalHotkeys {
                bindings: GlobalHotkeyBindings::default().encode(),
            })
            .await;
        let data = loaded(runtime.boot_load().await);
        assert_eq!(data.global_hotkeys, GlobalHotkeyBindings::default());
    }

    #[tokio::test]
    async fn fts_search_returns_bm25_hits_and_echoes_seq() {
        let runtime = runtime();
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

    #[tokio::test]
    async fn clear_workspace_then_reset_sample_data() {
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
        let data = loaded(
            runtime
                .execute(AppEffect::StoreResetSampleData)
                .await
                .unwrap(),
        );
        assert_eq!(data.captures.len(), 28);
        assert_eq!(data.tasks.len(), 12);
    }

    #[tokio::test]
    async fn delete_task_and_collection_persist_end_to_end() {
        let runtime = runtime();
        assert_eq!(
            runtime
                .clone()
                .execute(AppEffect::StoreDeleteTask {
                    task_id: "task-1".to_owned(),
                })
                .await,
            None
        );
        assert_eq!(
            runtime
                .clone()
                .execute(AppEffect::StoreDeleteCollection {
                    collection_id: "col-manual-1".to_owned(),
                })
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
                .execute(AppEffect::StoreDeleteTask {
                    task_id: "no-such-task".to_owned(),
                })
                .await,
            None
        );
        assert_eq!(
            runtime
                .clone()
                .execute(AppEffect::StoreDeleteEvent {
                    event_id: "no-such-event".to_owned(),
                })
                .await,
            None
        );
        assert_eq!(
            runtime
                .execute(AppEffect::StoreDeleteCollection {
                    collection_id: "no-such-collection".to_owned(),
                })
                .await,
            None
        );
    }

    #[tokio::test]
    async fn quick_capture_ordering_matches_sqlite_reload() {
        let runtime = runtime();
        let mut state = crate::app::boot();
        crate::app::update(
            &mut state,
            AppMessage::QuickCaptureTitleChanged("Parity ordering".to_owned()),
        );
        crate::app::update(
            &mut state,
            AppMessage::QuickCaptureDueChanged("Tomorrow 11:00".to_owned()),
        );
        let fx = crate::app::update_with_effects(&mut state, AppMessage::QuickCaptureSave);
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
    async fn mcp_effects_are_ignored() {
        assert_eq!(runtime().execute(AppEffect::McpCheckHealth).await, None);
        assert_eq!(runtime().execute(AppEffect::McpSyncWorkspace).await, None);
    }

    #[tokio::test]
    async fn quick_capture_with_due_persists_capture_and_linked_task_without_fk_error() {
        let runtime = runtime();
        let mut state = crate::app::boot();
        crate::app::update(
            &mut state,
            AppMessage::QuickCaptureTitleChanged("Ship FK ordering fix".to_owned()),
        );
        crate::app::update(
            &mut state,
            AppMessage::QuickCaptureDueChanged("Today 19:00".to_owned()),
        );
        let fx = crate::app::update_with_effects(&mut state, AppMessage::QuickCaptureSave);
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

    /// Isolated tempdir under the OS temp root — never the user's real
    /// `~/.local/share/essencia/exports` directory.
    fn isolated_exports_root(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock after epoch")
            .subsec_nanos();
        let dir = std::env::temp_dir().join(format!(
            "oe-runtime-export-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create test tempdir");
        dir
    }

    #[tokio::test]
    async fn backup_export_effect_writes_full_tree_into_isolated_tempdir() {
        let root = isolated_exports_root("ok");
        let message = runtime()
            .execute(AppEffect::StoreExportBackup {
                exports_root: Some(root.display().to_string()),
            })
            .await
            .expect("export reply");
        let path = match message {
            AppMessage::ExportBackupFinished(Ok(path)) => path,
            AppMessage::ExportBackupFinished(Err(err)) => panic!("export failed: {err}"),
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
        let root = isolated_exports_root("err");
        let blocker = root.join("not-a-directory");
        std::fs::write(&blocker, b"file").expect("blocker file");
        let message = runtime()
            .execute(AppEffect::StoreExportBackup {
                exports_root: Some(blocker.display().to_string()),
            })
            .await
            .expect("export reply");
        match message {
            AppMessage::ExportBackupFinished(Err(err)) => {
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
        let runtime = runtime();
        let reply = runtime
            .clone()
            .execute(AppEffect::StoreTrashCapture {
                capture_id: "cap-shot-1".to_owned(),
            })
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
            .execute(AppEffect::StoreRestoreCapture {
                capture_id: "cap-shot-1".to_owned(),
            })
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
        let runtime = runtime();
        for id in ["cap-shot-1", "cap-web-1"] {
            runtime
                .clone()
                .execute(AppEffect::StoreTrashCapture {
                    capture_id: id.to_owned(),
                })
                .await
                .expect("reload reply");
        }
        let data = loaded(runtime.clone().boot_load().await);
        assert_eq!(data.trashed_captures.len(), 2);
        let reply = runtime
            .clone()
            .execute(AppEffect::StorePermanentlyDeleteCapture {
                capture_id: "cap-shot-1".to_owned(),
            })
            .await
            .expect("reload reply");
        let data = loaded(reply);
        assert_eq!(data.trashed_captures.len(), 1);
        assert_eq!(data.trashed_captures[0].id, "cap-web-1");

        let reply = runtime
            .execute(AppEffect::StoreEmptyTrash)
            .await
            .expect("reload reply");
        let data = loaded(reply);
        assert!(data.trashed_captures.is_empty());
        assert!(!data.captures.iter().any(|c| c.id == "cap-web-1"));
    }

    #[tokio::test]
    async fn unknown_ids_and_untrashed_restores_stay_quiet() {
        let runtime = runtime();
        assert_eq!(
            runtime
                .clone()
                .execute(AppEffect::StoreTrashCapture {
                    capture_id: "no-such-capture".to_owned(),
                })
                .await,
            None
        );
        assert_eq!(
            runtime
                .clone()
                .execute(AppEffect::StoreRestoreCapture {
                    capture_id: "cap-note-1".to_owned(),
                })
                .await,
            None,
            "restoring a capture that was never trashed is a quiet no-op"
        );
        assert_eq!(
            runtime
                .execute(AppEffect::StorePermanentlyDeleteCapture {
                    capture_id: "no-such-capture".to_owned(),
                })
                .await,
            None
        );
    }

    fn peer_info(message: Option<AppMessage>) -> PeerSyncInfoData {
        match message {
            Some(AppMessage::PeerSyncInfoLoaded(Ok(info))) => *info,
            Some(AppMessage::PeerSyncInfoLoaded(Err(err))) => panic!("peer info failed: {err}"),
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

        // Load: identity + fingerprint + ESSA1 code + empty paired list.
        let info = peer_info(
            runtime
                .clone()
                .execute(AppEffect::StoreLoadPeerSyncInfo)
                .await,
        );
        assert_eq!(info.device_id.len(), 16);
        assert_eq!(info.fingerprint.len(), 9, "abcd-ef01 shape");
        assert!(info.fingerprint.contains('-'));
        assert!(info.pairing_code.starts_with("ESSA1:"));
        assert!(info.paired_devices.is_empty());
        assert_eq!(info.sealed_event_count, 0);

        // Pairing with this device's own code is rejected honestly.
        let own_code = info.pairing_code.clone();
        match runtime
            .clone()
            .execute(AppEffect::StorePairFromCode { code: own_code })
            .await
        {
            Some(AppMessage::PeerSyncPairFinished(Err(err))) => {
                assert!(err.contains("belongs to this device"), "got: {err}");
            }
            other => panic!("expected self-pair rejection, got {other:?}"),
        }

        // Invalid codes error on the peer channel and pair nothing.
        for bad in ["https://example.com", "ESSA1:!!!!", "ESSA1:not-json"] {
            match runtime
                .clone()
                .execute(AppEffect::StorePairFromCode {
                    code: bad.to_owned(),
                })
                .await
            {
                Some(AppMessage::PeerSyncPairFinished(Err(err))) => {
                    assert!(err.contains("invalid pairing code"), "got: {err}");
                }
                other => panic!("expected invalid-code rejection, got {other:?}"),
            }
        }
        let info = peer_info(
            runtime
                .clone()
                .execute(AppEffect::StoreLoadPeerSyncInfo)
                .await,
        );
        assert!(info.paired_devices.is_empty(), "bad codes paired nothing");

        // A real ESSA1 code pairs its emitter; the pairing persists.
        let code = other_device_code().await;
        let peer_device_id = match runtime
            .clone()
            .execute(AppEffect::StorePairFromCode { code })
            .await
        {
            Some(AppMessage::PeerSyncPairFinished(Ok(summary))) => {
                assert_eq!(summary.label, "Essencia desktop");
                assert_ne!(summary.device_id, info.device_id);
                summary.device_id
            }
            other => panic!("expected pair success, got {other:?}"),
        };
        let info = peer_info(
            runtime
                .clone()
                .execute(AppEffect::StoreLoadPeerSyncInfo)
                .await,
        );
        assert_eq!(info.paired_devices.len(), 1);
        assert_eq!(info.paired_devices[0].device_id, peer_device_id);

        // Unpair removes the device persistently (and prunes tombstones).
        match runtime
            .clone()
            .execute(AppEffect::StoreUnpairDevice {
                device_id: peer_device_id.clone(),
            })
            .await
        {
            Some(AppMessage::PeerSyncUnpairFinished(Ok(id))) => assert_eq!(id, peer_device_id),
            other => panic!("expected unpair success, got {other:?}"),
        }
        let info = peer_info(
            runtime
                .clone()
                .execute(AppEffect::StoreLoadPeerSyncInfo)
                .await,
        );
        assert!(
            info.paired_devices.is_empty(),
            "unpair persists across loads"
        );
    }

    #[tokio::test]
    async fn update_capture_content_persists_inline_edit() {
        let runtime = runtime();
        assert_eq!(
            runtime
                .clone()
                .execute(AppEffect::StoreUpdateCaptureContent {
                    capture_id: "cap-note-1".to_owned(),
                    title: "Edited inline".to_owned(),
                    body: "Edited body".to_owned(),
                })
                .await,
            None,
            "inline edit persists quietly"
        );
        let data = loaded(runtime.clone().boot_load().await);
        let edited = data
            .captures
            .iter()
            .find(|c| c.id == "cap-note-1")
            .expect("cap-note-1");
        assert_eq!(edited.title, "Edited inline");
        assert_eq!(edited.body, "Edited body");
    }
}
