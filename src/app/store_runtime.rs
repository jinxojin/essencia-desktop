//! Layer 1 — opaque async SQLite + FTS5 SpaceStore handle exposed by
//! `src/app` so Layer 2 (`src/ui`) can drive local persistence through
//! [`AppEffect`]s without ever importing `crate::services`,
//! `crate::database`, or `sqlx`.
//!
//! Mirrors [`super::mcp_runtime`]: the handle is `Clone`, the underlying
//! [`SpaceStore`] is opened lazily exactly once (shared across clones via
//! `Arc<tokio::sync::OnceCell>`), and every return value is an app-domain
//! type — no store, sqlx, or database types leak out of this module.

use std::collections::VecDeque;
use std::sync::Arc;

use tokio::sync::{Mutex, Notify, OnceCell};
use tracing::debug;

use crate::services::{
    AiConfig, CaptureRecord, CollectionRecord, LOCAL_SOURCE_ID, ManagedAiConfig,
    PairFromCodeOutcome, PeerSyncService, ServiceTaskStatus, SpaceStore, StoreOpenMode,
    SyncSecretStore, TaskRecord, default_exports_dir, export_workspace_backup_with_media,
    format_local_iso, import_backup_merge, now_local,
};

use super::domain::{
    BackupExportOutcome, BackupImportOutcome, LocalSearchHits, LocalWorkspaceData,
    PairedDeviceSummary, PeerSyncInfoData, PeerSyncPairOutcome, PeerSyncSyncOutcome,
    PeerSyncVaultResolveOutcome, StoreOpenTarget,
};
use super::lan_listener::{LanCancelToken, PendingPairDecision, is_local_write_effect};
use super::{
    AiEffect, AppEffect, AppMessage, BackupEffect, BackupMessage, CaptureEffect, HotkeyEffect,
    PeerSyncEffect, PeerSyncMessage,
};

/// FTS5 hit cap applied to local BM25 searches.
const SEARCH_LIMIT: i64 = 50;

#[derive(Clone)]
pub struct StoreRuntime {
    mode: StoreOpenMode,
    store: Arc<OnceCell<Arc<SpaceStore>>>,
    write_gate: Arc<Mutex<()>>,
    secrets: Option<Arc<dyn SyncSecretStore>>,
    /// Foreground LAN listener (B4b-2): current cancel token, spawned
    /// task handle, queued lane events (pair prompts, accepted-peer
    /// notices, session finishes), and completion wake. All shared
    /// across clones, exactly like the store cell.
    pub(super) lan_token: Arc<Mutex<Arc<LanCancelToken>>>,
    pub(super) lan_handle: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    pub(super) lan_events: Arc<Mutex<VecDeque<AppMessage>>>,
    pub(super) lan_done: Arc<Notify>,
    /// Outstanding pair prompt's decision sender (see
    /// [`PendingPairDecision`]).
    pub(super) pending_pair: Arc<Mutex<Option<PendingPairDecision>>>,
    /// Debounced silent auto-sync (after local writes): generation
    /// counter (only the newest timer may fire), the timer task handle,
    /// queued finished events, and the completion wake.
    pub(super) auto_sync_gen: Arc<Mutex<u64>>,
    pub(super) auto_sync_handle: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    pub(super) auto_events: Arc<Mutex<VecDeque<AppMessage>>>,
    pub(super) auto_done: Arc<Notify>,
    /// Best-effort OS (`notify-send`) prompt enabled. `true` for the
    /// live shell (`new`); `false` for injected-secret handles
    /// (tests) — and the transport helper additionally refuses under
    /// `cfg(test)`, so tests never pop real notifications.
    pub(super) pair_notifications_enabled: bool,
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
            lan_token: Arc::new(Mutex::new(Arc::new(LanCancelToken::new()))),
            lan_handle: Arc::new(Mutex::new(None)),
            lan_events: Arc::new(Mutex::new(VecDeque::new())),
            lan_done: Arc::new(Notify::new()),
            pending_pair: Arc::new(Mutex::new(None)),
            auto_sync_gen: Arc::new(Mutex::new(0)),
            auto_sync_handle: Arc::new(Mutex::new(None)),
            auto_events: Arc::new(Mutex::new(VecDeque::new())),
            auto_done: Arc::new(Notify::new()),
            pair_notifications_enabled: true,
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
            lan_token: Arc::new(Mutex::new(Arc::new(LanCancelToken::new()))),
            lan_handle: Arc::new(Mutex::new(None)),
            lan_events: Arc::new(Mutex::new(VecDeque::new())),
            lan_done: Arc::new(Notify::new()),
            pending_pair: Arc::new(Mutex::new(None)),
            auto_sync_gen: Arc::new(Mutex::new(0)),
            auto_sync_handle: Arc::new(Mutex::new(None)),
            auto_events: Arc::new(Mutex::new(VecDeque::new())),
            auto_done: Arc::new(Notify::new()),
            // Injected-secret handles are test handles: never spawn
            // real OS notifications from them.
            pair_notifications_enabled: false,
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
    pub(super) async fn store_arc(&self) -> Result<Arc<SpaceStore>, String> {
        Ok(Arc::clone(self.store_cell().await?))
    }

    /// Execute a peer-sync effect (Phase B4a / D11 + B4b-2 transport)
    /// through [`PeerSyncService`] and reply on the peer-sync channel.
    /// Pairing decodes `ESSA1:...` codes in the services layer (vault
    /// adoption on a pristine device is reported in the outcome);
    /// unpairing removes the paired device and prunes acked tombstones
    /// (ADR-0005 §5); Sync now dials paired `node_id`s over iroh/LAN;
    /// the LAN listener is a spawned foreground task (see
    /// [`Self::await_lan_listen`]).
    ///
    /// The write gate serializes quick local mutations only: loads,
    /// Sync now, and listen toggles run ungated so a minutes-long
    /// network session can never freeze workspace writes (the session
    /// applies through its own service transactions.
    async fn execute_peer_sync(self, effect: PeerSyncEffect) -> Option<AppMessage> {
        // Pair decisions need no store access: hand the answer straight
        // to the waiting transport task (persistence on accept happens
        // in `LanPairHandler::on_pair_accepted` before the reply).
        if let PeerSyncEffect::StoreRespondPairRequest { accepted } = effect {
            self.respond_pending_pair(accepted).await;
            return None;
        }
        let gated = matches!(
            effect,
            PeerSyncEffect::StorePairFromCode { .. }
                | PeerSyncEffect::StoreMergeAndPairFromCode { .. }
                | PeerSyncEffect::StoreEraseAndPairFromCode { .. }
                | PeerSyncEffect::StoreUnpairDevice { .. }
                | PeerSyncEffect::StoreSaveSyncPrefs { .. }
        );
        let _write_guard = if gated {
            Some(self.write_gate.lock().await)
        } else {
            None
        };
        let service = match self.store_arc().await {
            Ok(store) => PeerSyncService::new(store),
            Err(msg) => {
                return Some(match effect {
                    PeerSyncEffect::StoreLoadPeerSyncInfo => {
                        AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoLoaded(Err(msg)))
                    }
                    PeerSyncEffect::StorePairFromCode { .. } => {
                        AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairFinished(Err(msg)))
                    }
                    PeerSyncEffect::StoreMergeAndPairFromCode { .. }
                    | PeerSyncEffect::StoreEraseAndPairFromCode { .. } => AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncVaultResolveFinished(Err(msg)),
                    ),
                    PeerSyncEffect::StoreUnpairDevice { .. } => {
                        AppMessage::PeerSync(PeerSyncMessage::PeerSyncUnpairFinished(Err(msg)))
                    }
                    PeerSyncEffect::StoreSyncPeersNow => {
                        AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncFinished(Err(msg)))
                    }
                    PeerSyncEffect::StoreSetLanListening { .. } => {
                        AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Err(msg)))
                    }
                    PeerSyncEffect::StoreApplyLanFirewall { .. } => AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncApplyLanFirewallFinished(Err(msg)),
                    ),
                    PeerSyncEffect::StoreSaveSyncPrefs { .. } => {
                        AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncPrefsSaved(Err(msg)))
                    }
                    PeerSyncEffect::StoreRespondPairRequest { .. } => return None,
                });
            }
        };
        Some(match effect {
            PeerSyncEffect::StoreLoadPeerSyncInfo => {
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncInfoLoaded(
                    service
                        .load_info()
                        .await
                        .map(|info| Box::new(peer_info_data(info)))
                        .map_err(|err| err.to_string()),
                ))
            }
            PeerSyncEffect::StorePairFromCode { code } => {
                let vault_before = service.identity().vault().as_bytes().to_owned();
                match service.pair_from_pairing_code(&code).await {
                    Ok(PairFromCodeOutcome::Paired(row)) => AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncPairFinished(Ok(Box::new(PeerSyncPairOutcome {
                            vault_adopted: service.identity().vault().as_bytes()
                                != vault_before.as_slice(),
                            device: PairedDeviceSummary {
                                device_id: row.device_id,
                                label: row.label,
                                node_id: row.node_id,
                                server_url: row.server_url,
                            },
                        }))),
                    ),
                    // ADR-0090: both sides hold data under different
                    // vaults — raise the resolution panel, not an error.
                    Ok(PairFromCodeOutcome::VaultConflict(conflict)) => AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncVaultConflictDetected(conflict.into()),
                    ),
                    Err(err) => AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairFinished(Err(
                        err.to_string(),
                    ))),
                }
            }
            PeerSyncEffect::StoreMergeAndPairFromCode { code } => {
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultResolveFinished(
                    service
                        .merge_and_pair_from_code(&code)
                        .await
                        .map(|row| {
                            Box::new(PeerSyncVaultResolveOutcome {
                                erased: false,
                                device: PairedDeviceSummary {
                                    device_id: row.device_id,
                                    label: row.label,
                                    node_id: row.node_id,
                                    server_url: row.server_url,
                                },
                            })
                        })
                        .map_err(|err| err.to_string()),
                ))
            }
            PeerSyncEffect::StoreEraseAndPairFromCode { code } => {
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultResolveFinished(
                    service
                        .erase_and_pair_from_code(&code)
                        .await
                        .map(|row| {
                            Box::new(PeerSyncVaultResolveOutcome {
                                erased: true,
                                device: PairedDeviceSummary {
                                    device_id: row.device_id,
                                    label: row.label,
                                    node_id: row.node_id,
                                    server_url: row.server_url,
                                },
                            })
                        })
                        .map_err(|err| err.to_string()),
                ))
            }
            PeerSyncEffect::StoreUnpairDevice { device_id } => {
                let result = match service.unpair_device(&device_id).await {
                    Ok(_) => service
                        .prune_acked_tombstones()
                        .await
                        .map(|_| device_id.clone())
                        .map_err(|err| err.to_string()),
                    Err(err) => Err(err.to_string()),
                };
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncUnpairFinished(result))
            }
            PeerSyncEffect::StoreSaveSyncPrefs {
                sync_images,
                sync_audio,
                allow_relay,
            } => {
                let result = service
                    .save_sync_prefs(sync_images, sync_audio, allow_relay)
                    .await
                    .map(|prefs| (prefs.sync_images, prefs.sync_audio, prefs.allow_relay))
                    .map_err(|err| err.to_string());
                if result.is_ok() {
                    // The flip applies to peers immediately: debounced
                    // silent sync carries it (and any backfilled blobs).
                    self.schedule_auto_sync().await;
                }
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncSyncPrefsSaved(result))
            }
            PeerSyncEffect::StoreSyncPeersNow => AppMessage::PeerSync(
                PeerSyncMessage::PeerSyncSyncFinished(sync_peers_now(&service).await.map(Box::new)),
            ),
            PeerSyncEffect::StoreSetLanListening { on } => AppMessage::PeerSync(
                PeerSyncMessage::PeerSyncListenFinished(self.set_lan_listening(&service, on).await),
            ),
            PeerSyncEffect::StoreApplyLanFirewall { kind, lan_cidr } => {
                // `pkexec` blocks on the Polkit prompt: keep it off the
                // async runtime. Layer 4 re-validates the CIDR and runs
                // direct argv only — never a shell.
                let service_kind: crate::services::LanFirewallKind = kind.into();
                let cidr_for_apply = lan_cidr.clone();
                let joined = tokio::task::spawn_blocking(move || {
                    crate::services::apply_lan_firewall(service_kind, &cidr_for_apply)
                })
                .await;
                let result = match joined {
                    Ok(result) => result,
                    Err(err) => Err(format!("firewall apply task failed: {err}")),
                };
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncApplyLanFirewallFinished(result))
            }
            PeerSyncEffect::StoreRespondPairRequest { .. } => return None,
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
    pub(super) async fn reload_unlocked(&self) -> AppMessage {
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
        // Peer-sync effects reply on their own channel (never the MCP or
        // generic persistence banners) and need an owned store handle.
        let effect = match effect {
            AppEffect::PeerSync(effect) => return self.execute_peer_sync(effect).await,
            AppEffect::Mcp(_) | AppEffect::NotifyTaskDue { .. } => return None,
            AppEffect::Capture(effect) => match effect {
                CaptureEffect::MediaCaptureScreen { .. }
                | CaptureEffect::MediaPasteClipboard { .. }
                | CaptureEffect::ProbeClipboard { .. }
                | CaptureEffect::MediaStartVoice { .. }
                | CaptureEffect::MediaStopVoice { .. }
                | CaptureEffect::MediaAudioPlay { .. }
                | CaptureEffect::MediaAudioPause
                | CaptureEffect::MediaAudioResume
                | CaptureEffect::MediaAudioSeek { .. }
                | CaptureEffect::MediaAudioStop => return None,
                effect => AppEffect::Capture(effect),
            },
            AppEffect::Ai(effect) => match effect {
                AiEffect::AiProcessCapture { .. }
                | AiEffect::AiCheckHealth { .. }
                | AiEffect::AiRefreshManagedStatus { .. }
                | AiEffect::AiDownloadPreset { .. }
                | AiEffect::AiCancelDownload
                | AiEffect::AiDeletePreset { .. }
                | AiEffect::AiStartManaged { .. }
                | AiEffect::AiStopManaged { .. }
                | AiEffect::AiSetKeepWarm { .. } => return None,
                effect => AppEffect::Ai(effect),
            },
            AppEffect::Hotkey(effect) => match effect {
                HotkeyEffect::OpenGlobalShortcutPortal
                | HotkeyEffect::ApplyNiriGlobalHotkeys { .. } => return None,
                effect => AppEffect::Hotkey(effect),
            },
            effect => effect,
        };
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
        let schedule_auto_sync = is_local_write_effect(&effect);
        let reply = match effect {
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
            AppEffect::Capture(CaptureEffect::StoreSaveCapture { capture }) => quiet(
                store
                    .save_capture(LOCAL_SOURCE_ID, &CaptureRecord::from(&*capture))
                    .await
                    .map_err(|err| err.to_string()),
                "save capture",
            ),
            AppEffect::Capture(CaptureEffect::StoreSaveTask { task }) => quiet(
                store
                    .save_task(LOCAL_SOURCE_ID, &TaskRecord::from(&*task))
                    .await
                    .map_err(|err| err.to_string()),
                "save task",
            ),
            AppEffect::Capture(CaptureEffect::StoreToggleTask { task_id, status }) => quiet(
                store
                    .set_task_status(LOCAL_SOURCE_ID, &task_id, ServiceTaskStatus::from(status))
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "toggle task",
            ),
            AppEffect::Capture(CaptureEffect::StoreDeleteCapture { capture_id }) => quiet(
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
            AppEffect::Capture(CaptureEffect::StoreTrashCapture { capture_id }) => match store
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
            AppEffect::Capture(CaptureEffect::StoreRestoreCapture { capture_id }) => match store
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
            AppEffect::Capture(CaptureEffect::StorePermanentlyDeleteCapture { capture_id }) => {
                match store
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
                }
            }
            AppEffect::Capture(CaptureEffect::StoreEmptyTrash) => match store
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
            AppEffect::Capture(CaptureEffect::StoreUpdateCaptureContent {
                capture_id,
                title,
                body,
            }) => quiet(
                store
                    .update_capture_content(LOCAL_SOURCE_ID, &capture_id, &title, &body)
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "update capture content",
            ),
            AppEffect::Capture(CaptureEffect::StoreDeleteTask { task_id }) => quiet(
                store
                    .delete_task(LOCAL_SOURCE_ID, &task_id)
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "delete task",
            ),
            AppEffect::Capture(CaptureEffect::StoreDeleteEvent { event_id }) => quiet(
                store
                    .delete_event(LOCAL_SOURCE_ID, &event_id)
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "delete event",
            ),
            AppEffect::Capture(CaptureEffect::StoreSaveCollection { collection }) => quiet(
                store
                    .save_collection(LOCAL_SOURCE_ID, &CollectionRecord::from(&*collection))
                    .await
                    .map_err(|err| err.to_string()),
                "save collection",
            ),
            AppEffect::Capture(CaptureEffect::StoreToggleCollectionMembership {
                capture_id,
                collection_id,
            }) => quiet(
                store
                    .toggle_collection_membership(LOCAL_SOURCE_ID, &collection_id, &capture_id)
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                "toggle collection membership",
            ),
            AppEffect::Capture(CaptureEffect::StoreDeleteCollection { collection_id }) => quiet(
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
            AppEffect::Capture(CaptureEffect::StoreSaveClipboardSuggest { on }) => quiet(
                store
                    .save_clipboard_suggest(on)
                    .await
                    .map_err(|err| err.to_string()),
                "save clipboard suggest",
            ),
            AppEffect::StoreSaveTaskReminders { on } => quiet(
                store
                    .save_task_reminders(on)
                    .await
                    .map_err(|err| err.to_string()),
                "save task reminders",
            ),
            AppEffect::Hotkey(HotkeyEffect::StoreSaveHotkeys { bindings }) => quiet(
                store
                    .save_hotkeys(&bindings)
                    .await
                    .map_err(|err| err.to_string()),
                "save hotkeys",
            ),
            AppEffect::Hotkey(HotkeyEffect::StoreSaveGlobalHotkeys { bindings }) => quiet(
                store
                    .save_global_hotkeys(&bindings)
                    .await
                    .map_err(|err| err.to_string()),
                "save global hotkeys",
            ),
            AppEffect::Ai(AiEffect::StoreSaveAiConfig { config }) => quiet(
                store
                    .save_ai_config(&AiConfig::from(&*config))
                    .await
                    .map_err(|err| err.to_string()),
                "save local AI config",
            ),
            AppEffect::Ai(AiEffect::StoreSaveManagedAiConfig { config }) => quiet(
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
            AppEffect::Backup(BackupEffect::StoreExportBackup {
                exports_root,
                include_media,
            }) => {
                let root = exports_root
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(default_exports_dir);
                let result =
                    export_workspace_backup_with_media(store, &root, now_local(), include_media)
                        .await
                        .map(|summary| BackupExportOutcome {
                            folder: summary.export.folder.display().to_string(),
                            media_referenced: summary.media_referenced,
                            media_exported: summary.media_exported,
                            media_skipped: summary.media_skipped,
                        });
                Some(AppMessage::Backup(BackupMessage::ExportBackupFinished(
                    result,
                )))
            }
            AppEffect::Backup(BackupEffect::StoreImportBackup { path }) => {
                let result = import_backup_merge(store, std::path::Path::new(&path))
                    .await
                    .map(|summary| BackupImportOutcome {
                        captures: summary.captures,
                        trashed_captures: summary.trashed_captures,
                        tasks: summary.tasks,
                        collections: summary.collections,
                        events: summary.events,
                        media_referenced: summary.media_referenced,
                        media_imported: summary.media_imported,
                        media_skipped: summary.media_skipped,
                    });
                Some(AppMessage::Backup(BackupMessage::ImportBackupFinished(
                    result,
                )))
            }

            AppEffect::PeerSync(_) | AppEffect::Mcp(_) | AppEffect::NotifyTaskDue { .. } => None,
            AppEffect::Capture(
                CaptureEffect::MediaCaptureScreen { .. }
                | CaptureEffect::MediaPasteClipboard { .. }
                | CaptureEffect::ProbeClipboard { .. }
                | CaptureEffect::MediaStartVoice { .. }
                | CaptureEffect::MediaStopVoice { .. }
                | CaptureEffect::MediaAudioPlay { .. }
                | CaptureEffect::MediaAudioPause
                | CaptureEffect::MediaAudioResume
                | CaptureEffect::MediaAudioSeek { .. }
                | CaptureEffect::MediaAudioStop,
            )
            | AppEffect::Ai(
                AiEffect::AiProcessCapture { .. }
                | AiEffect::AiCheckHealth { .. }
                | AiEffect::AiRefreshManagedStatus { .. }
                | AiEffect::AiDownloadPreset { .. }
                | AiEffect::AiCancelDownload
                | AiEffect::AiDeletePreset { .. }
                | AiEffect::AiStartManaged { .. }
                | AiEffect::AiStopManaged { .. }
                | AiEffect::AiSetKeepWarm { .. },
            )
            | AppEffect::Hotkey(
                HotkeyEffect::OpenGlobalShortcutPortal
                | HotkeyEffect::ApplyNiriGlobalHotkeys { .. },
            ) => None,
        };
        // Debounced silent auto-sync after successful local writes
        // (`None` = quiet success; a workspace reload = landed write).
        let write_succeeded = matches!(reply, None | Some(AppMessage::WorkspaceLoaded(Ok(_))));
        if schedule_auto_sync && write_succeeded {
            self.schedule_auto_sync().await;
        }
        reply
    }
}

/// One Sync now pass: bind one LAN/mDNS endpoint, then dial every
/// paired device that announced a `node_id` in sequence, aggregating
/// transport stats. Per-peer failures are collected (honest summary);
/// the run errors only when no peer carries a node address or every
/// dial failed. Partial success is a successful aggregated outcome.
pub(super) async fn sync_peers_now(
    service: &PeerSyncService,
) -> Result<PeerSyncSyncOutcome, String> {
    let paired = service.list_paired().await.map_err(|err| err.to_string())?;
    let targets: Vec<String> = paired
        .iter()
        .filter_map(|row| row.node_id.as_ref().filter(|node| !node.trim().is_empty()))
        .cloned()
        .collect();
    if targets.is_empty() {
        return Err(
            "No paired devices with a node address to sync with — pair a device first (its pairing code carries its node id)."
                .to_owned(),
        );
    }
    let (endpoint, _discovery) = service
        .bind_lan_endpoint()
        .await
        .map_err(|err| format!("LAN bind failed: {err}"))?;
    let mut aggregate = PeerSyncSyncOutcome {
        applied: 0,
        stale: 0,
        failed: 0,
        events_sent: 0,
        batches_sent: 0,
        blobs_sent: 0,
        blobs_received: 0,
        blob_failed: 0,
        peers_contacted: 0,
        peers_failed: 0,
        summary: String::new(),
        at: format_local_iso(now_local()),
        workspace_changed: false,
    };
    let mut failures: Vec<String> = Vec::new();
    for node_id in &targets {
        match service.sync_with_peer_endpoint(&endpoint, node_id).await {
            Ok(stats) => {
                aggregate.peers_contacted += 1;
                aggregate.applied += stats.applied;
                aggregate.stale += stats.stale;
                aggregate.failed += stats.failed;
                aggregate.events_sent += stats.events_sent;
                aggregate.batches_sent += stats.batches_sent;
                aggregate.blobs_sent += stats.blobs_sent;
                aggregate.blobs_received += stats.blobs_received;
                aggregate.blob_failed += stats.blob_failed;
            }
            Err(err) => {
                aggregate.peers_failed += 1;
                failures.push(format!("{node_id}: {err}"));
            }
        }
    }
    if aggregate.peers_contacted == 0 {
        endpoint.close().await;
        return Err(format!(
            "Sync now reached no peers: {}",
            failures.join("; ")
        ));
    }
    aggregate.workspace_changed = aggregate.applied > 0 || aggregate.blobs_received > 0;
    aggregate.summary = format!(
        "Synced with {} peer(s): {} sent · {} applied · {} blob(s) sent · {} received{}",
        aggregate.peers_contacted,
        aggregate.events_sent,
        aggregate.applied,
        aggregate.blobs_sent,
        aggregate.blobs_received,
        if aggregate.peers_failed > 0 {
            format!(" · {} peer(s) unreachable", aggregate.peers_failed)
        } else {
            String::new()
        }
    );
    endpoint.close().await;
    Ok(aggregate)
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
        node_id: info.node_id,
        pairing_qr_svg: info.pairing_qr_svg,
        lan_firewall: info.lan_firewall.into(),
        sync_images: info.sync_images,
        sync_audio: info.sync_audio,
        allow_relay: info.allow_relay,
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
        AppMessage, Capture, CaptureKind, CaptureMessage, GlobalHotkeyBindings, LocalWorkspaceData,
        McpEffect, SidebarMode, StoreOpenTarget, ThemeMode,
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
            Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultConflictDetected(
                conflict,
            ))) => {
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
            Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultResolveFinished(Ok(
                outcome,
            )))) => {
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
            Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncVaultResolveFinished(Ok(
                outcome,
            )))) => {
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
        let runtime = runtime();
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
    async fn mcp_effects_are_ignored() {
        assert_eq!(
            runtime()
                .execute(AppEffect::Mcp(McpEffect::McpCheckHealth))
                .await,
            None
        );
        assert_eq!(
            runtime()
                .execute(AppEffect::Mcp(McpEffect::McpSyncWorkspace))
                .await,
            None
        );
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
        let root = isolated_exports_root("err");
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
        let runtime = runtime();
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
        let runtime = runtime();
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
        let runtime = runtime();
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
                    capture_id: "cap-note-1".to_owned(),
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
            Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenSessionFinished(Ok(
                outcome,
            )))) => {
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
                Some(AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestAccepted(
                    summary,
                ))) => {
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
        let runtime = runtime();
        assert_eq!(
            runtime
                .clone()
                .execute(AppEffect::Capture(
                    CaptureEffect::StoreUpdateCaptureContent {
                        capture_id: "cap-note-1".to_owned(),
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
            .find(|c| c.id == "cap-note-1")
            .expect("cap-note-1");
        assert_eq!(edited.title, "Edited inline");
        assert_eq!(edited.body, "Edited body");
    }
}
