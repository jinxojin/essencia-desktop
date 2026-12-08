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
    AiConfig, CaptureRecord, CollectionRecord, LOCAL_SOURCE_ID, ServiceTaskStatus, SpaceStore,
    StoreOpenMode, TaskRecord,
};

use super::domain::{LocalSearchHits, LocalWorkspaceData, StoreOpenTarget};
use super::{AppEffect, AppMessage, EffectFamily};

/// FTS5 hit cap applied to local BM25 searches.
const SEARCH_LIMIT: i64 = 50;

/// Opaque async handle bridging local [`AppEffect`]s to [`SpaceStore`]
/// (SQLite + FTS5 persistence). MCP effects belong to [`super::McpRuntime`]
/// and are ignored here.
#[derive(Debug, Clone)]
pub struct StoreRuntime {
    mode: StoreOpenMode,
    store: Arc<OnceCell<SpaceStore>>,
    write_gate: Arc<Mutex<()>>,
}

impl StoreRuntime {
    /// Create a handle for the given open target. The database is opened
    /// lazily on first use, exactly once, and shared across clones.
    pub fn new(target: StoreOpenTarget) -> Self {
        Self {
            mode: target.into(),
            store: Arc::new(OnceCell::new()),
            write_gate: Arc::new(Mutex::new(())),
        }
    }

    /// The lazily opened shared store; error mapped to an opaque message.
    async fn store(&self) -> Result<&SpaceStore, String> {
        self.store
            .get_or_try_init(|| SpaceStore::open(self.mode.clone()))
            .await
            .map_err(|err| format!("local store unavailable: {err}"))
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
            AppEffect::StoreDeleteTask { task_id } => quiet(
                store
                    .delete_task(LOCAL_SOURCE_ID, &task_id)
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "delete task",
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
            AppEffect::StoreSaveAiConfig { config } => quiet(
                store
                    .save_ai_config(&AiConfig::from(&*config))
                    .await
                    .map_err(|err| err.to_string()),
                "save local AI config",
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
            | AppEffect::MediaStartVoice { .. }
            | AppEffect::MediaStopVoice { .. }
            | AppEffect::AiProcessCapture { .. }
            | AppEffect::AiCheckHealth { .. } => {
                unreachable!("checked by EffectFamily::Store")
            }
        }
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
        AppMessage, Capture, CaptureKind, LocalWorkspaceData, SidebarMode, StoreOpenTarget,
        ThemeMode,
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
            links: Vec::new(),
            collection_ids: Vec::new(),
            related_ids: Vec::new(),
            created_label: "just now".to_owned(),
            created_at: None,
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
        StoreRuntime::new(StoreOpenTarget::InMemory)
    }

    #[tokio::test]
    async fn boot_load_seeds_and_reports_location() {
        let data = loaded(runtime().boot_load().await);
        assert_eq!(data.captures.len(), 28);
        assert_eq!(data.tasks.len(), 12);
        assert_eq!(data.events.len(), 6);
        assert_eq!(data.collections.len(), 5);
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
}
