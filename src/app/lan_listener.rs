//! Layer 1 — LAN listener loop, pair-decision channel, and debounced
//! silent auto-sync scheduler extracted from [`super::store_runtime`].
//!
//! Keeps the foreground LAN listener (pair prompts, accepted-peer notices,
//! session finishes) and the write-triggered auto-sync debounce in one
//! focused module; the SQLite effect execution stays in `store_runtime`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::Notify;

use crate::services::{
    AcceptedOutcome, IncomingPairRequest, PairDecisionSender, PairRequestHandler, PeerSyncService,
    PeerTransportError, format_local_iso, now_local,
};

use super::domain::{PairedDeviceSummary, PeerSyncSyncOutcome, PendingPairRequest};
use super::store_runtime::{StoreRuntime, sync_peers_now};
use super::{AppEffect, AppMessage, CaptureEffect, PeerSyncMessage};

/// Debounce window for silent auto-sync after local writes: bursts of
/// edits collapse into one LAN sync ~2.5s after the last write.
const AUTO_SYNC_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(2500);

/// `true` for local workspace writes that should schedule a debounced
/// silent LAN auto-sync once persisted (capture/task/collection writes).
pub(super) fn is_local_write_effect(effect: &AppEffect) -> bool {
    matches!(
        effect,
        AppEffect::Capture(CaptureEffect::StoreSaveCapture { .. })
            | AppEffect::Capture(CaptureEffect::StoreSaveTask { .. })
            | AppEffect::Capture(CaptureEffect::StoreSaveAiResult { .. })
            | AppEffect::Capture(CaptureEffect::StoreToggleTask { .. })
            | AppEffect::Capture(CaptureEffect::StoreDeleteCapture { .. })
            | AppEffect::Capture(CaptureEffect::StoreTrashCapture { .. })
            | AppEffect::Capture(CaptureEffect::StoreRestoreCapture { .. })
            | AppEffect::Capture(CaptureEffect::StorePermanentlyDeleteCapture { .. })
            | AppEffect::Capture(CaptureEffect::StoreEmptyTrash)
            | AppEffect::Capture(CaptureEffect::StoreUpdateCaptureContent { .. })
            | AppEffect::Capture(CaptureEffect::StoreDeleteTask { .. })
            | AppEffect::Capture(CaptureEffect::StoreDeleteEvent { .. })
            | AppEffect::Capture(CaptureEffect::StoreSaveCollection { .. })
            | AppEffect::Capture(CaptureEffect::StoreToggleCollectionMembership { .. })
            | AppEffect::Capture(CaptureEffect::StoreDeleteCollection { .. })
    )
}

/// Opaque async handle bridging local [`AppEffect`]s to [`SpaceStore`]
/// (SQLite + FTS5 persistence). Effects owned by other runtimes are
/// ignored here.
/// Cooperative cancellation for the foreground LAN listener (Phase
/// B4b-2): the listen task selects on [`LanCancelToken::wait`] while
/// blocked accepting a peer, so toggling the listener off lands
/// promptly. Dropping the in-flight accept/session future is safe —
/// resume cursors only advance on Ack, so an aborted session retries.
#[derive(Debug, Default)]
pub(super) struct LanCancelToken {
    cancelled: AtomicBool,
    notify: Notify,
}

impl LanCancelToken {
    pub(super) fn new() -> Self {
        Self::default()
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    async fn wait(&self) {
        loop {
            if self.is_cancelled() {
                return;
            }
            let notified = self.notify.notified();
            tokio::pin!(notified);
            if notified.as_mut().enable() {
                return;
            }
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

/// The pair decision slot: the requesting device id plus the
/// transport's decision sender while a prompt is outstanding. The
/// user's Accept/Decline (`StoreRespondPairRequest`) takes and sends
/// on it; a slot still present after the transport returns means the
/// 60s decision window expired unanswered.
pub(super) struct PendingPairDecision {
    device_id: String,
    decision: Option<PairDecisionSender>,
}

/// Bridges transport pair requests to the pure app state and back:
/// prompts become `PeerSyncPairRequestReceived` lane events, and an
/// accepted decision persists the peer (Layer-5 service) before the
/// transport writes its `accepted: true` reply.
struct LanPairHandler {
    runtime: StoreRuntime,
    service: PeerSyncService,
}

impl PairRequestHandler for LanPairHandler {
    async fn on_pair_request(&self, request: IncomingPairRequest, decision: PairDecisionSender) {
        let pending = PendingPairRequest {
            device_id: request.device_id.as_str().to_owned(),
            label: request.label.clone(),
            node_id: request.node_id.clone(),
        };
        *self.runtime.pending_pair.lock().await = Some(PendingPairDecision {
            device_id: pending.device_id.clone(),
            decision: Some(decision),
        });
        self.runtime
            .push_lan_event(AppMessage::PeerSync(
                PeerSyncMessage::PeerSyncPairRequestReceived(pending),
            ))
            .await;
    }

    async fn on_pair_accepted(
        &self,
        request: &IncomingPairRequest,
    ) -> Result<(), PeerTransportError> {
        let row = self
            .service
            .accept_incoming_pair_request(request)
            .await
            .map_err(|err| PeerTransportError(err.0))?;
        self.runtime
            .push_lan_event(AppMessage::PeerSync(
                PeerSyncMessage::PeerSyncPairRequestAccepted(PairedDeviceSummary {
                    device_id: row.device_id,
                    label: row.label,
                    node_id: row.node_id,
                    server_url: row.server_url,
                }),
            ))
            .await;
        Ok(())
    }
}

impl StoreRuntime {
    /// Queues one LAN-listener lane event for `await_lan_listen` and
    /// wakes its waiter.
    async fn push_lan_event(&self, message: AppMessage) {
        self.lan_events.lock().await.push_back(message);
        self.lan_done.notify_waiters();
    }

    /// Queues one auto-sync event for [`Self::await_auto_sync_event`]
    /// and wakes its waiter.
    async fn push_auto_event(&self, message: AppMessage) {
        self.auto_events.lock().await.push_back(message);
        self.auto_done.notify_waiters();
    }

    /// (Re)arms the debounced silent auto-sync: any pending timer is
    /// superseded, and a fresh one fires after [`AUTO_SYNC_DEBOUNCE`]
    /// of quiet. On fire it syncs with paired peers (skipped quietly
    /// when none are paired) and queues a
    /// [`AppMessage::PeerSyncAutoSyncFinished`] — failures ride that
    /// same message and never become error banners.
    pub(super) async fn schedule_auto_sync(&self) {
        self.schedule_auto_sync_delayed(AUTO_SYNC_DEBOUNCE).await;
    }

    pub(super) async fn schedule_auto_sync_delayed(&self, delay: std::time::Duration) {
        let generation = {
            let mut guard = self.auto_sync_gen.lock().await;
            *guard += 1;
            *guard
        };
        if let Some(handle) = self.auto_sync_handle.lock().await.take() {
            handle.abort();
        }
        let runtime = self.clone();
        let handle = tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            if *runtime.auto_sync_gen.lock().await != generation {
                return;
            }
            let Ok(store) = runtime.store_arc().await else {
                return;
            };
            let service = PeerSyncService::new(store);
            match service.list_paired().await {
                Ok(paired) if paired.is_empty() => (),
                Ok(_) => {
                    let result = sync_peers_now(&service).await;
                    runtime
                        .push_auto_event(AppMessage::PeerSync(
                            PeerSyncMessage::PeerSyncAutoSyncFinished(result.map(Box::new)),
                        ))
                        .await;
                }
                Err(_) => (),
            }
        });
        *self.auto_sync_handle.lock().await = Some(handle);
    }

    /// Waits for the next auto-sync finished event (parks until one
    /// lands; the shell re-arms it per finished event, like the LAN
    /// listener await).
    pub async fn await_auto_sync_event(self) -> Option<AppMessage> {
        loop {
            if let Some(message) = self.auto_events.lock().await.pop_front() {
                return Some(message);
            }
            let notified = self.auto_done.notified();
            tokio::pin!(notified);
            if notified.as_mut().enable() {
                continue;
            }
            if let Some(message) = self.auto_events.lock().await.pop_front() {
                return Some(message);
            }
            notified.await;
        }
    }

    /// Sends the user's pair decision to the transport task blocked
    /// awaiting it. A missing slot (already answered or expired) is a
    /// quiet no-op.
    pub(super) async fn respond_pending_pair(&self, accepted: bool) {
        if let Some(pending) = self.pending_pair.lock().await.take()
            && let Some(decision) = pending.decision
        {
            let _ = decision.send(accepted);
        }
    }
}

impl StoreRuntime {
    /// Start the foreground LAN listener (`on: true`): bind a LAN/mDNS
    /// dual-ALPN endpoint from this device's persisted secret (bind
    /// errors surface synchronously), then spawn the accept loop. The
    /// loop routes each connection by ALPN: pair requests prompt via
    /// [`LanPairHandler`] lane events and the loop STAYS UP so the
    /// phone's immediate follow-up sync session is accepted next; a
    /// completed sync session (or a transport error) ends the loop
    /// with a `PeerSyncListenSessionFinished` lane event for
    /// [`Self::await_lan_listen`]. Idempotent while running.
    /// `on: false` cancels via the token and AWAITS the task, so its
    /// graceful `endpoint.close().await` + discovery drop finish before
    /// this returns — a following `on: true` (the relay-toggle restart)
    /// then rebinds a fresh endpoint with no stale task left to clear
    /// the new handle slot. No ambient daemon survives the toggle.
    pub(super) async fn set_lan_listening(
        &self,
        service: &PeerSyncService,
        on: bool,
    ) -> Result<bool, String> {
        if !on {
            let token = Arc::clone(&*self.lan_token.lock().await);
            token.cancel();
            let handle = self.lan_handle.lock().await.take();
            if let Some(handle) = handle {
                // Bounded: a wedged close must not hang the toggle
                // forever (dropping the handle detaches the task).
                let _ = tokio::time::timeout(std::time::Duration::from_secs(10), handle).await;
            }
            self.lan_events.lock().await.clear();
            *self.pending_pair.lock().await = None;
            self.lan_done.notify_waiters();
            return Ok(false);
        }
        {
            let handle = self.lan_handle.lock().await;
            if handle.as_ref().is_some_and(|task| !task.is_finished()) {
                return Ok(true);
            }
        }
        let (endpoint, discovery) = service
            .bind_lan_endpoint()
            .await
            .map_err(|err| format!("LAN listen bind failed: {err}"))?;
        let token = Arc::new(LanCancelToken::new());
        *self.lan_token.lock().await = Arc::clone(&token);
        self.lan_events.lock().await.clear();
        *self.pending_pair.lock().await = None;
        let task_store = self.store_arc().await?;
        let runtime = self.clone();
        let notify_os = self.pair_notifications_enabled;
        let handle = tokio::spawn(async move {
            let session_service = PeerSyncService::new(Arc::clone(&task_store));
            let handler = LanPairHandler {
                runtime: runtime.clone(),
                service: PeerSyncService::new(task_store),
            };
            loop {
                let next = tokio::select! {
                    biased;
                    _ = token.wait() => None,
                    result = session_service.serve_next_connection(
                        &endpoint, &handler, notify_os,
                    ) => Some(result),
                };
                let Some(result) = next else {
                    break;
                };
                match result {
                    Ok(AcceptedOutcome::Sync(stats)) => {
                        let outcome = single_session_outcome(&stats, "LAN listener session");
                        if outcome.workspace_changed {
                            let _ = runtime.reload_unlocked().await;
                        }
                        runtime
                            .push_lan_event(AppMessage::PeerSync(
                                PeerSyncMessage::PeerSyncListenSessionFinished(Ok(Box::new(
                                    outcome,
                                ))),
                            ))
                            .await;
                        // Auto-listen: stay up across sessions until the
                        // user toggles Listen on LAN off.
                        continue;
                    }
                    Ok(AcceptedOutcome::Pair { request, .. }) => {
                        // A decision slot still holding a sender means
                        // the 60s window expired unanswered: clear it
                        // and tell the shell to drop the banner. A
                        // answered prompt already took the slot.
                        let expired = match (&request, &*runtime.pending_pair.lock().await) {
                            (Some(request), Some(pending)) => Some((
                                request.device_id.as_str().to_owned(),
                                pending.device_id.clone(),
                            )),
                            _ => None,
                        };
                        if let Some((device_id, pending_id)) = expired
                            && device_id == pending_id
                        {
                            *runtime.pending_pair.lock().await = None;
                            runtime
                                .push_lan_event(AppMessage::PeerSync(
                                    PeerSyncMessage::PeerSyncPairRequestCleared(device_id),
                                ))
                                .await;
                        }
                        // Keep listening: an accepted phone dials its
                        // sync session immediately (Slice 1).
                        continue;
                    }
                    Err(error) => {
                        runtime
                            .push_lan_event(AppMessage::PeerSync(
                                PeerSyncMessage::PeerSyncListenSessionFinished(Err(
                                    error.to_string()
                                )),
                            ))
                            .await;
                        // Per-connection failures (wrong ALPN, aborted
                        // handshake) must not tear down auto-listen.
                        continue;
                    }
                }
            }
            // Graceful endpoint close (avoid iroh's
            // dropped-without-close abort log), then stop discovery.
            endpoint.close().await;
            // Keep the discovery (mDNS daemon) alive until the loop ends.
            drop(discovery);
            let mut slot = runtime.lan_handle.lock().await;
            *slot = None;
            drop(slot);
            runtime.lan_done.notify_waiters();
        });
        *self.lan_handle.lock().await = Some(handle);
        Ok(true)
    }

    /// Waits for the next LAN-listener lane event and delivers it
    /// (pair prompt, accepted-peer notice, expiry clear, or session
    /// finish). `None` when the listener was toggled off (or never
    /// started) with no events queued.
    pub async fn await_lan_listen(self) -> Option<AppMessage> {
        loop {
            if let Some(message) = self.lan_events.lock().await.pop_front() {
                return Some(message);
            }
            let active = self
                .lan_handle
                .lock()
                .await
                .as_ref()
                .is_some_and(|task| !task.is_finished());
            if !active {
                return None;
            }
            let notified = self.lan_done.notified();
            tokio::pin!(notified);
            if notified.as_mut().enable() {
                continue;
            }
            if let Some(message) = self.lan_events.lock().await.pop_front() {
                return Some(message);
            }
            let active = self
                .lan_handle
                .lock()
                .await
                .as_ref()
                .is_some_and(|task| !task.is_finished());
            if !active {
                // Final drain: the task may have queued an event after
                // the earlier check but before clearing its handle.
                return self.lan_events.lock().await.pop_front();
            }
            notified.await;
        }
    }

    /// Synchronous poll for tests/UI: `true` while a LAN listener task
    /// is spawned and not finished.
    pub async fn lan_listening_active(&self) -> bool {
        self.lan_handle
            .lock()
            .await
            .as_ref()
            .is_some_and(|task| !task.is_finished())
    }
}

/// Map one transport session's stats into the app-domain outcome.
fn single_session_outcome(
    stats: &crate::services::SessionStats,
    label: &str,
) -> PeerSyncSyncOutcome {
    PeerSyncSyncOutcome {
        applied: stats.applied,
        stale: stats.stale,
        failed: stats.failed,
        events_sent: stats.events_sent,
        batches_sent: stats.batches_sent,
        blobs_sent: stats.blobs_sent,
        blobs_received: stats.blobs_received,
        blob_failed: stats.blob_failed,
        peers_contacted: 1,
        peers_failed: 0,
        summary: format!(
            "{label}: {} sent · {} applied · {} blob(s) sent · {} received",
            stats.events_sent, stats.applied, stats.blobs_sent, stats.blobs_received
        ),
        at: format_local_iso(now_local()),
        workspace_changed: stats.applied > 0 || stats.blobs_received > 0,
    }
}
