//! Layer 1 — opaque async SQLite + FTS5 SpaceStore handle exposed by
//! `src/app` so Layer 2 (`src/ui`) can drive local persistence through
//! [`AppEffect`]s without ever importing `crate::services`,
//! `crate::database`, or `sqlx`.
//!
//! The handle is `Clone`, the underlying [`SpaceStore`] is opened lazily
//! exactly once (shared across clones via `Arc<tokio::sync::OnceCell>`), and
//! every return value is an app-domain type — no store, sqlx, or database
//! types leak out of this module.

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
    PairedDeviceSummary, PeerSyncInfoData, PeerSyncPairOutcome, PeerSyncRestoreOutcomeData,
    PeerSyncSyncOutcome, PeerSyncVaultResolveOutcome, StoreOpenTarget,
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
                | PeerSyncEffect::StoreExportRecoveryKey { .. }
                | PeerSyncEffect::StoreRestoreRecoveryKey { .. }
                | PeerSyncEffect::StoreRestoreRecoveryChoice { .. }
                | PeerSyncEffect::StoreRotateVaultKey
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
                    PeerSyncEffect::StoreExportRecoveryKey { .. } => {
                        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryExported(Err(msg)))
                    }
                    PeerSyncEffect::StoreRestoreRecoveryKey { .. }
                    | PeerSyncEffect::StoreRestoreRecoveryChoice { .. } => AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncRecoveryRestoreFinished(Err(msg)),
                    ),
                    PeerSyncEffect::StoreRotateVaultKey => {
                        AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRotated(Err(msg)))
                    }
                    PeerSyncEffect::PickRecoverySaveFile | PeerSyncEffect::PickRecoveryKeyFile => {
                        return None;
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
            // -- ADR-0110 (mobile) recovery & rotation ----------------------
            PeerSyncEffect::StoreExportRecoveryKey { passphrase, path } => {
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryExported(
                    service
                        .export_recovery_key(&passphrase, &path)
                        .await
                        .map_err(|err| err.to_string()),
                ))
            }
            PeerSyncEffect::StoreRestoreRecoveryKey { path, passphrase } => {
                let result = match read_recovery_envelope(&path).await {
                    Ok(envelope) => service
                        .restore_recovery_key(&envelope, &passphrase)
                        .await
                        .map(PeerSyncRestoreOutcomeData::from)
                        .map(Box::new)
                        .map_err(|err| err.to_string()),
                    Err(err) => Err(err),
                };
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRestoreFinished(result))
            }
            PeerSyncEffect::StoreRestoreRecoveryChoice {
                path,
                passphrase,
                erase,
            } => {
                let result = match read_recovery_envelope(&path).await {
                    Ok(envelope) if erase => service
                        .erase_and_adopt_recovery_key(&envelope, &passphrase)
                        .await
                        .map(|_| Box::new(PeerSyncRestoreOutcomeData::Erased))
                        .map_err(|err| err.to_string()),
                    Ok(envelope) => service
                        .merge_recovery_log(&envelope, &passphrase)
                        .await
                        .map(|resealed| Box::new(PeerSyncRestoreOutcomeData::Merged { resealed }))
                        .map_err(|err| err.to_string()),
                    Err(err) => Err(err),
                };
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRestoreFinished(result))
            }
            PeerSyncEffect::StoreRotateVaultKey => {
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncRecoveryRotated(
                    service
                        .rotate_vault_key()
                        .await
                        .map_err(|err| err.to_string()),
                ))
            }
            // Native file dialogs are owned by `AiRuntime` (media family);
            // reaching the store runtime for them is a wiring bug, never a
            // fallback action.
            PeerSyncEffect::PickRecoverySaveFile | PeerSyncEffect::PickRecoveryKeyFile => {
                return None;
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
    /// `None` is returned for effects owned by other runtimes and for
    /// successful mutations that need no UI feedback; failures surface as
    /// [`AppMessage::PersistenceFailed`].
    pub async fn execute(self, effect: AppEffect) -> Option<AppMessage> {
        // Peer-sync effects reply on their own channel (never the generic
        // persistence banners) and need an owned store handle.
        let effect = match effect {
            AppEffect::PeerSync(effect) => return self.execute_peer_sync(effect).await,
            AppEffect::NotifyTaskDue { .. } => return None,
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
                | AiEffect::AiCancelProcessing { .. }
                | AiEffect::AiAskTape { .. }
                | AiEffect::AiCancelTapeAsk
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
            AppEffect::Capture(CaptureEffect::StoreSaveAiResult {
                capture,
                tasks,
                tape_segments,
                replaced_task_ids,
                clear_tape_segments,
            }) => {
                let task_records: Vec<TaskRecord> =
                    tasks.iter().map(|task| TaskRecord::from(&**task)).collect();
                let res = store
                    .save_ai_result(
                        LOCAL_SOURCE_ID,
                        &CaptureRecord::from(&*capture),
                        &task_records,
                        &replaced_task_ids,
                    )
                    .await;
                let final_res = match res {
                    Ok(true) if !tape_segments.is_empty() => {
                        let mapped: Vec<crate::services::core::diarization::AttributedSegment> =
                            tape_segments
                                .into_iter()
                                .map(|s| crate::services::core::diarization::AttributedSegment {
                                    seq: s.seq,
                                    start_ms: s.start_ms,
                                    end_ms: s.end_ms,
                                    cluster_id: s.cluster_id,
                                    speaker_profile_id: s.speaker_profile_id,
                                    speaker_label: s.speaker_label,
                                    text: s.text,
                                })
                                .collect();
                        store
                            .replace_tape_segments(&capture.id, &mapped)
                            .await
                            .map_err(|err| err.to_string())
                    }
                    Ok(true) if clear_tape_segments => store
                        .replace_tape_segments(&capture.id, &[])
                        .await
                        .map_err(|err| err.to_string()),
                    Ok(_) => Ok(()),
                    Err(err) => Err(err.to_string()),
                };
                quiet(final_res, "save AI result")
            }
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
            AppEffect::StoreSaveIconPack { pack } => quiet(
                store
                    .save_icon_pack(pack.as_str())
                    .await
                    .map_err(|err| err.to_string()),
                "save icon pack",
            ),
            AppEffect::StoreSaveTapeKindDefault { preference } => quiet(
                store
                    .save_tape_kind_default(preference.as_str())
                    .await
                    .map_err(|err| err.to_string()),
                "save default tape type",
            ),
            AppEffect::StoreSaveTapeDiarizationEnabled { enabled } => quiet(
                store
                    .save_tape_diarization_enabled(enabled)
                    .await
                    .map_err(|err| err.to_string()),
                "save identify speakers",
            ),
            AppEffect::StoreLoadSpeakerProfiles => {
                let result = store
                    .list_speaker_profiles()
                    .await
                    .map(|profiles| {
                        profiles
                            .into_iter()
                            .map(|p| super::domain::SpeakerProfileSummary {
                                id: p.id,
                                display_name: p.display_name,
                                is_self: p.is_self,
                                sample_count: p.sample_count,
                                updated_at: p.updated_at,
                            })
                            .collect()
                    })
                    .map_err(|err| err.to_string());
                Some(AppMessage::SpeakerProfilesLoaded(result))
            }
            AppEffect::StoreRenameSpeakerProfile {
                id,
                new_display_name,
            } => {
                let now = format_local_iso(now_local());
                quiet(
                    store
                        .rename_speaker_profile(&id, &new_display_name, &now)
                        .await
                        .map(|_| ())
                        .map_err(|err| err.to_string()),
                    "rename speaker profile",
                )
            }
            AppEffect::StoreDeleteSpeakerProfile { id } => {
                let now = format_local_iso(now_local());
                quiet(
                    store
                        .delete_speaker_profile(&id, &now)
                        .await
                        .map(|_| ())
                        .map_err(|err| err.to_string()),
                    "delete speaker profile",
                )
            }
            AppEffect::StoreRememberTapeSpeaker {
                existing_profile_id,
                display_name,
                is_self,
                embedding_bytes,
            } => {
                let now = format_local_iso(now_local());
                let result = store
                    .remember_speaker_voice(
                        existing_profile_id.as_deref(),
                        &display_name,
                        is_self,
                        &embedding_bytes,
                        &now,
                    )
                    .await
                    .map_err(|err| err.to_string());
                Some(AppMessage::SpeakerProfileRemembered(result))
            }
            AppEffect::StoreRenameTapeSpeaker {
                capture_id,
                cluster_id,
                label,
            } => {
                let result = store
                    .rename_tape_speaker(&capture_id, cluster_id, &label, None)
                    .await;
                tape_write_message(store, capture_id.as_str(), result).await
            }
            AppEffect::StoreMergeTapeSpeakers {
                capture_id,
                source_cluster_id,
                target_cluster_id,
            } => {
                let result = store
                    .merge_tape_speakers(&capture_id, source_cluster_id, target_cluster_id)
                    .await;
                tape_write_message(store, capture_id.as_str(), result).await
            }
            AppEffect::StoreSaveSelfVoice {
                existing_profile_id,
                display_name,
                embedding_bytes,
                sample_count,
            } => {
                let now = format_local_iso(now_local());
                let result = store
                    .save_self_voice_profile(
                        existing_profile_id.as_deref(),
                        &display_name,
                        &embedding_bytes,
                        sample_count,
                        &now,
                    )
                    .await
                    .map_err(|err| err.to_string());
                Some(AppMessage::SpeakerProfileRemembered(result))
            }
            AppEffect::StoreLinkTapeSpeakerProfile {
                capture_id,
                cluster_id,
                profile_id,
                label,
            } => {
                let result = store
                    .link_tape_speaker_profile(&capture_id, cluster_id, &profile_id, Some(&label))
                    .await;
                tape_write_message(store, capture_id.as_str(), result).await
            }
            AppEffect::StoreLoadTapeSegments { capture_id } => {
                let result = store.list_tape_segments(&capture_id).await;
                let result = result
                    .map(|segments| {
                        segments
                            .into_iter()
                            .map(tape_segment_data)
                            .collect::<Vec<super::domain::TapeSegmentData>>()
                    })
                    .map_err(|err| err.to_string());
                Some(AppMessage::StoreTapeSegmentsLoaded { capture_id, result })
            }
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

            // Non-store effects (peer-sync, task notifications, media,
            // AI-runtime, and hotkey-runtime) already returned above.
            _ => None,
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

/// Read a user-picked `.essencia-key` recovery file (ADR-0110). The envelope
/// text is sealed ciphertext plus public KDF parameters — never log or copy
/// it, and never persist it anywhere but the user-chosen location.
async fn read_recovery_envelope(path: &str) -> Result<String, String> {
    tokio::fs::read_to_string(path)
        .await
        .map_err(|err| format!("recovery file could not be read: {err}"))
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

/// Map one core attributed segment onto the app-domain chip-strip payload.
fn tape_segment_data(
    segment: crate::services::core::diarization::AttributedSegment,
) -> super::domain::TapeSegmentData {
    super::domain::TapeSegmentData {
        seq: segment.seq,
        start_ms: segment.start_ms,
        end_ms: segment.end_ms,
        cluster_id: segment.cluster_id,
        speaker_profile_id: segment.speaker_profile_id,
        speaker_label: segment.speaker_label,
        text: segment.text,
    }
}

/// Build the inspector refresh message for one tape speaker write: on success
/// the re-materialized transcript plus updated segments; on failure the
/// honest error string so the UI keeps the actions panel open with the reason.
async fn tape_write_message(
    store: &SpaceStore,
    capture_id: &str,
    result: Result<String, crate::services::StoreError>,
) -> Option<AppMessage> {
    match result {
        Ok(transcript) => {
            let segments = store
                .list_tape_segments(capture_id)
                .await
                .map(|segments| segments.into_iter().map(tape_segment_data).collect())
                .unwrap_or_default();
            Some(AppMessage::TapeSpeakerUpdated(Ok(
                super::domain::TapeSpeakerUpdatedData {
                    capture_id: capture_id.to_owned(),
                    transcript,
                    segments,
                },
            )))
        }
        Err(err) => Some(AppMessage::TapeSpeakerUpdated(Err(err.to_string()))),
    }
}

#[cfg(test)]
#[path = "store_runtime_tests.rs"]
mod tests;
