//! Layer-5 Peer Sync service (Phase B2 / D6 + D8).
//!
//! The transport-facing engine on top of the Phase B1 machinery: outbound
//! event pages from the sealed `sync_events` log (peer-authored events are
//! never paged back), atomic inbound batches merged with the ADR-0005
//! dual-stamp rules (`essencia_core::sync::should_apply` for the user group,
//! header `ai_hlc`/`ai_device` for the AI group), per-peer resume cursors in
//! `vault_meta`, paired-device tracking, and tombstone garbage collection
//! gated on the unpair-quorum rule (ADR-0005 §5: a lost or unpaired peer can
//! never deadlock pruning).
//!
//! Like every Layer-5 consumer it shares the `SpaceStore`; it never touches
//! the MCP `SyncAdapter` / `pending_changes` machinery — inbound applies
//! write entity rows, stamps, cursors, and the event log only, and are quiet
//! by design (no outbox fan-out for peer writes).

use std::fmt;

use crate::database::DbError;
use crate::database::queries::{EntityStamp, META_LAST_HLC, PairedDeviceRow, SyncEventLogRow};
use crate::database::queries::{PeerCaptureRow, PeerCollectionRow, PeerEventRow, PeerTaskRow};
use crate::integrations::peer_sync::{PeerSyncError, SyncIdentity};
use crate::services::core::crypto::{DeviceIdentity, SealedEnvelope};
use crate::services::core::domain::{
    AiStamp, Capture, CaptureLink, Collection, SpaceEvent, SyncStamp, Task,
};
use crate::services::core::hlc::Hlc;
use crate::services::core::ids::{DeviceId, EntityId};
use crate::services::core::pairing::PairingPayload;
use crate::services::core::sync::{EntityKind, Op, SyncEvent, should_apply};
use crate::services::store::{LOCAL_SOURCE_ID, SpaceStore};

/// Default page size for outbound batches (matches the mobile transport's
/// `events_since` default).
pub const DEFAULT_BATCH_LIMIT: i64 = 256;

/// Human label carried by this desktop's pairing payloads (Phase B4a).
pub const DEFAULT_DEVICE_LABEL: &str = "Essencia desktop";

/// Everything the Settings -> Peer Sync panel needs in one snapshot
/// (Phase B4a / D11). `pairing_code` embeds vault material — never log it
/// (`Debug` redacts it; the app-layer mirror does the same).
#[derive(Clone, PartialEq, Eq)]
pub struct PeerSyncInfo {
    /// This device's 16-hex id.
    pub device_id: String,
    /// Human-comparable fingerprint (`abcd-ef01`).
    pub fingerprint: String,
    /// Copyable `ESSA1:...` pairing code for this device.
    pub pairing_code: String,
    /// Currently paired devices (public halves only).
    pub paired_devices: Vec<PairedDeviceRow>,
    /// Sealed sync events in the local log.
    pub sealed_event_count: i64,
}

impl fmt::Debug for PeerSyncInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PeerSyncInfo")
            .field("device_id", &self.device_id)
            .field("fingerprint", &self.fingerprint)
            .field("pairing_code", &"[redacted]")
            .field("paired_devices", &self.paired_devices)
            .field("sealed_event_count", &self.sealed_event_count)
            .finish()
    }
}

/// One inbound event that could not be applied because its payload failed
/// to open or its identity was inconsistent (never retried — the log entry
/// is still recorded).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerBatchFailure {
    /// Log event id.
    pub event_id: String,
    /// Human-readable rejection reason.
    pub reason: String,
}

/// Result of one atomic inbound batch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeerBatchOutcome {
    /// Events whose stamps won and merged row writes.
    pub applied: usize,
    /// Events whose stamps lost every group; logged but not merged.
    pub stale: usize,
    /// Events rejected at envelope/payload validation.
    pub rejected: usize,
    /// Per-event rejection details.
    pub failures: Vec<PeerBatchFailure>,
}

impl fmt::Display for PeerBatchOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} applied, {} stale, {} rejected",
            self.applied, self.stale, self.rejected
        )
    }
}

fn db_err(err: DbError) -> PeerSyncError {
    PeerSyncError(err.to_string())
}

fn sql_err(err: sqlx::Error) -> PeerSyncError {
    PeerSyncError(err.to_string())
}

/// Reads the persisted stamp triple of one entity row (`None` when absent).
fn local_stamp(stamp: Option<&EntityStamp>) -> Option<SyncStamp> {
    stamp.map(|row| SyncStamp {
        hlc: row
            .hlc
            .as_deref()
            .and_then(|raw| Hlc::decode(raw).ok())
            .unwrap_or(Hlc::ZERO),
        device: row
            .origin_device
            .as_deref()
            .and_then(|raw| DeviceId::parse(raw).ok())
            .unwrap_or_else(DeviceId::legacy),
        deleted: row.deleted,
    })
}

fn local_ai_stamp(stamp: Option<&EntityStamp>) -> AiStamp {
    match stamp {
        Some(row) => AiStamp {
            hlc: row
                .ai_hlc
                .as_deref()
                .and_then(|raw| Hlc::decode(raw).ok())
                .unwrap_or(Hlc::ZERO),
            device: row
                .ai_origin_device
                .as_deref()
                .and_then(|raw| DeviceId::parse(raw).ok())
                .unwrap_or_else(DeviceId::legacy),
        },
        None => AiStamp::legacy(),
    }
}

/// Rebuilds a sealed wire event from its `sync_events` log row so it can be
/// re-verified and re-encrypted toward another peer.
fn event_from_log_row(row: &SyncEventLogRow) -> Result<SyncEvent, PeerSyncError> {
    Ok(SyncEvent {
        event_id: EntityId::parse(row.event_id.clone())
            .map_err(|err| PeerSyncError(format!("stored sync event id invalid: {err}")))?,
        entity_kind: EntityKind::parse(&row.entity_kind).ok_or_else(|| {
            PeerSyncError(format!(
                "stored sync event kind invalid: {}",
                row.entity_kind
            ))
        })?,
        entity_id: row.entity_id.clone(),
        op: Op::parse(&row.op)
            .ok_or_else(|| PeerSyncError(format!("stored sync event op invalid: {}", row.op)))?,
        hlc: Hlc::decode(&row.hlc)
            .map_err(|err| PeerSyncError(format!("stored sync event hlc invalid: {err}")))?,
        ai_hlc: match row.ai_hlc.as_deref() {
            Some(raw) if !raw.is_empty() => Some(
                Hlc::decode(raw)
                    .map_err(|err| PeerSyncError(format!("stored ai hlc invalid: {err}")))?,
            ),
            _ => None,
        },
        ai_device: match row.ai_device.as_deref() {
            Some(raw) if !raw.is_empty() => Some(
                DeviceId::parse(raw)
                    .map_err(|err| PeerSyncError(format!("stored ai device invalid: {err}")))?,
            ),
            _ => None,
        },
        device_id: DeviceId::parse(row.device_id.clone())
            .map_err(|err| PeerSyncError(format!("stored sync event device invalid: {err}")))?,
        payload: serde_json::from_str::<SealedEnvelope>(&row.payload_json)
            .map_err(|err| PeerSyncError(format!("stored sync event payload invalid: {err}")))?,
        created_at: row
            .created_at
            .as_deref()
            .map(|raw| raw.to_owned())
            .filter(|raw| !raw.is_empty()),
    })
}

/// Outcome of applying a single event (before batching).
enum ApplyStep {
    /// Stamps won at least one group; the row merged.
    Applied,
    /// Stamps lost every group; only cursor + log were written.
    Stale,
}

/// Transport-facing peer sync engine over a shared [`SpaceStore`].
pub struct PeerSyncService {
    store: std::sync::Arc<SpaceStore>,
}

impl PeerSyncService {
    /// Wraps an opened store (the store owns the identity from Phase B1).
    pub fn new(store: std::sync::Arc<SpaceStore>) -> Self {
        Self { store }
    }

    /// The shared workspace store.
    pub fn store(&self) -> &SpaceStore {
        self.store.as_ref()
    }

    /// This device's sync identity.
    pub fn identity(&self) -> &SyncIdentity {
        self.store.sync_identity()
    }

    /// This device's pairing payload (Phase B4a). The X25519 device identity
    /// is derived deterministically from the vault key bytes so the pairing
    /// code (and its fingerprint) is stable across loads; persisting a real
    /// keypair in the keyring is Phase B4b transport work. One scan of the
    /// resulting code is enough for the peer to join this vault (D11).
    pub fn local_pairing_payload(&self) -> Result<PairingPayload, PeerSyncError> {
        let identity = self.identity();
        let device_identity = DeviceIdentity::from_secret(*identity.vault().as_bytes());
        Ok(PairingPayload::new(
            DEFAULT_DEVICE_LABEL,
            identity.device_id().clone(),
            &device_identity,
            identity.vault(),
            None,
            None,
        ))
    }

    /// `(pairing_code, fingerprint)` for this device — the copyable
    /// `ESSA1:...` string and its human-comparable `abcd-ef01` fingerprint.
    pub fn local_pairing_code(&self) -> Result<(String, String), PeerSyncError> {
        let payload = self.local_pairing_payload()?;
        let code = payload
            .encode()
            .map_err(|err| PeerSyncError(format!("pairing code encode failed: {err}")))?;
        Ok((code, payload.fingerprint()))
    }

    /// Decode + validate a pasted/scanned pairing code. Errors are the
    /// core's honest `PairingError` texts (bad prefix, bad base64, bad
    /// vault/public key, unsupported version) — never a panic.
    pub fn decode_pairing_code(raw: &str) -> Result<PairingPayload, PeerSyncError> {
        PairingPayload::decode(raw.trim())
            .map_err(|err| PeerSyncError(format!("invalid pairing code: {err}")))
    }

    /// Fingerprint (`abcd-ef01`) of a pasted pairing code.
    pub fn fingerprint_for_code(raw: &str) -> Result<String, PeerSyncError> {
        Ok(Self::decode_pairing_code(raw)?.fingerprint())
    }

    /// Decode a pasted `ESSA1:...` code and register its emitter as a
    /// paired device (public key/node/server persisted; the local identity
    /// is never replaced — joining the peer's vault over the wire is
    /// transport work). Pairing with this device's own code is rejected.
    pub async fn pair_from_pairing_code(
        &self,
        raw: &str,
    ) -> Result<PairedDeviceRow, PeerSyncError> {
        let payload = Self::decode_pairing_code(raw)?;
        if payload.device_id == *self.identity().device_id() {
            return Err(PeerSyncError(
                "this pairing code belongs to this device".to_owned(),
            ));
        }
        let public = payload
            .peer_public()
            .map_err(|err| PeerSyncError(format!("invalid pairing code: {err}")))?;
        self.store
            .database()
            .upsert_paired_device(
                payload.device_id.as_str(),
                &payload.label,
                &public,
                payload.node_id.as_deref(),
                payload.server_url.as_deref(),
            )
            .await
            .map_err(db_err)?;
        Ok(PairedDeviceRow {
            device_id: payload.device_id.as_str().to_owned(),
            label: payload.label.clone(),
            node_id: payload.node_id.clone(),
            server_url: payload.server_url.clone(),
        })
    }

    /// Sealed sync events currently in the local log.
    pub async fn sealed_event_count(&self) -> Result<i64, PeerSyncError> {
        self.store
            .database()
            .count_sync_events()
            .await
            .map_err(db_err)
    }

    /// Full panel snapshot for Settings -> Peer Sync (D11).
    pub async fn load_info(&self) -> Result<PeerSyncInfo, PeerSyncError> {
        let (pairing_code, fingerprint) = self.local_pairing_code()?;
        Ok(PeerSyncInfo {
            device_id: self.identity().device_id().as_str().to_owned(),
            fingerprint,
            pairing_code,
            paired_devices: self.list_paired().await?,
            sealed_event_count: self.sealed_event_count().await?,
        })
    }

    /// One outbound page: log events with `seq > after_seq`, skipping events
    /// authored by `peer_device` (a peer is never sent its own events), in
    /// ascending cursor order. `limit <= 0` falls back to
    /// [`DEFAULT_BATCH_LIMIT`].
    pub async fn export_batch(
        &self,
        after_seq: i64,
        peer_device: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SyncEvent>, PeerSyncError> {
        let limit = if limit <= 0 {
            DEFAULT_BATCH_LIMIT
        } else {
            limit
        };
        let rows = self
            .store
            .database()
            .list_sync_events(after_seq, peer_device, limit)
            .await
            .map_err(db_err)?;
        rows.iter().map(event_from_log_row).collect()
    }

    /// Applies one inbound batch atomically per event (row + stamps + log
    /// entry + persisted-clock observation commit together — same invariant
    /// as mobile's `apply_event`). Payloads sealed under a different vault
    /// are rejected per event; a rejected event still advances nothing.
    pub async fn apply_peer_batch(
        &self,
        events: &[SyncEvent],
    ) -> Result<PeerBatchOutcome, PeerSyncError> {
        let mut outcome = PeerBatchOutcome::default();
        for event in events {
            match self.apply_one(event).await {
                Ok(ApplyStep::Applied) => outcome.applied += 1,
                Ok(ApplyStep::Stale) => outcome.stale += 1,
                Err(reason) => {
                    outcome.rejected += 1;
                    outcome.failures.push(PeerBatchFailure {
                        event_id: event.event_id.as_str().to_owned(),
                        reason,
                    });
                }
            }
        }
        Ok(outcome)
    }

    async fn apply_one(&self, event: &SyncEvent) -> Result<ApplyStep, String> {
        let vault = self.store.sync_identity().vault();
        let incoming_user = SyncStamp {
            hlc: event.hlc,
            device: event.device_id.clone(),
            deleted: event.op == Op::Delete,
        };
        let incoming_ai = match event.ai_hlc {
            Some(hlc) => AiStamp {
                hlc,
                device: event
                    .ai_device
                    .clone()
                    .unwrap_or_else(|| event.device_id.clone()),
            },
            None => AiStamp::legacy(),
        };
        let db = self.store.database();
        let kind = event.entity_kind.as_str();
        let local = db
            .get_entity_stamp(kind, LOCAL_SOURCE_ID, &event.entity_id)
            .await
            .map_err(|err| err.to_string())?;

        if event.entity_kind == EntityKind::Capture {
            let payload: Capture = event
                .open(vault)
                .map_err(|err| format!("capture payload invalid: {err}"))?;
            if payload.id.as_str() != event.entity_id {
                return Err(format!(
                    "capture payload id '{}' does not match event entity '{}'",
                    payload.id.as_str(),
                    event.entity_id
                ));
            }
            let deleted = incoming_user.deleted || payload.stamp.deleted;
            let user_stamp = SyncStamp {
                deleted,
                ..incoming_user
            };
            let user_wins = should_apply(local_stamp(local.as_ref()).as_ref(), &user_stamp);
            let ai_wins = incoming_ai > local_ai_stamp(local.as_ref());
            let mut tx = db.pool().begin().await.map_err(|err| err.to_string())?;
            if user_wins || ai_wins {
                let links: Vec<(String, String, String)> = payload
                    .links
                    .iter()
                    .map(|CaptureLink { url, title, domain }| {
                        (url.clone(), title.clone(), domain.clone())
                    })
                    .collect();
                let collection_ids: Vec<String> = payload
                    .collection_ids
                    .iter()
                    .map(|id| id.as_str().to_owned())
                    .collect();
                let hlc_enc = event.hlc.encode();
                let ai_hlc_enc = event.ai_hlc.map(|hlc| hlc.encode());
                let spec = PeerCaptureRow {
                    capture_id: &event.entity_id,
                    kind: payload.kind.as_str(),
                    title: &payload.title,
                    summary: &payload.summary,
                    body: &payload.body,
                    created_at: payload.created_at.as_deref(),
                    audio_duration: payload.audio_duration.as_deref(),
                    image_caption: payload.image_caption.as_deref(),
                    image_asset: payload.image_asset.as_deref(),
                    audio_asset: payload.audio_asset.as_deref(),
                    transcript: payload.transcript.as_deref(),
                    ai_status: &payload.ai_status,
                    ai_discarded_image: payload.ai_discarded_image,
                    trashed_at: payload.trashed_at.as_deref(),
                    hlc: &hlc_enc,
                    origin_device: event.device_id.as_str(),
                    ai_hlc: ai_hlc_enc.as_deref(),
                    ai_origin_device: event.ai_device.as_ref().map(DeviceId::as_str),
                    deleted,
                    tags: &payload.tags,
                    links: &links,
                    collection_ids: &collection_ids,
                };
                db.upsert_peer_capture_tx(&mut tx, &spec, user_wins, ai_wins)
                    .await
                    .map_err(|err| err.to_string())?;
            }
            self.commit_stamp_and_log(&mut tx, event, Some(incoming_ai.hlc))
                .await?;
            tx.commit().await.map_err(|err| err.to_string())?;
            if user_wins || ai_wins {
                // D9: resolve synced hashes against THIS device's blob store
                // (present -> local audio_path; absent -> graceful no-op,
                // re-resolved on every later read).
                let _ = self.store.resolve_local_blob_paths(&event.entity_id).await;
            }
            Ok(if user_wins || ai_wins {
                ApplyStep::Applied
            } else {
                ApplyStep::Stale
            })
        } else {
            let user_wins = should_apply(local_stamp(local.as_ref()).as_ref(), &incoming_user);
            let mut tx = db.pool().begin().await.map_err(|err| err.to_string())?;
            if user_wins {
                match event.entity_kind {
                    EntityKind::Task => {
                        let payload: Task = event
                            .open(vault)
                            .map_err(|err| format!("task payload invalid: {err}"))?;
                        if payload.id.as_str() != event.entity_id {
                            return Err(format!(
                                "task payload id '{}' does not match event entity '{}'",
                                payload.id.as_str(),
                                event.entity_id
                            ));
                        }
                        let hlc_enc = event.hlc.encode();
                        let spec = PeerTaskRow {
                            task_id: &event.entity_id,
                            title: &payload.title,
                            due_label: &payload.due_label,
                            status: payload.status.as_str(),
                            due_at: payload.due_at.as_deref(),
                            capture_id: payload.capture_id.as_ref().map(EntityId::as_str),
                            hlc: &hlc_enc,
                            origin_device: event.device_id.as_str(),
                            deleted: incoming_user.deleted,
                        };
                        db.upsert_peer_task_tx(&mut tx, LOCAL_SOURCE_ID, &spec)
                            .await
                            .map_err(|err| err.to_string())?;
                    }
                    EntityKind::SpaceEvent => {
                        let payload: SpaceEvent = event
                            .open(vault)
                            .map_err(|err| format!("space-event payload invalid: {err}"))?;
                        if payload.id.as_str() != event.entity_id {
                            return Err(format!(
                                "space-event payload id '{}' does not match event entity '{}'",
                                payload.id.as_str(),
                                event.entity_id
                            ));
                        }
                        let hlc_enc = event.hlc.encode();
                        let spec = PeerEventRow {
                            event_id: &event.entity_id,
                            title: &payload.title,
                            time_label: &payload.time_label,
                            location: &payload.location,
                            hlc: &hlc_enc,
                            origin_device: event.device_id.as_str(),
                            deleted: incoming_user.deleted,
                        };
                        db.upsert_peer_event_tx(&mut tx, LOCAL_SOURCE_ID, &spec)
                            .await
                            .map_err(|err| err.to_string())?;
                    }
                    EntityKind::Collection => {
                        let payload: Collection = event
                            .open(vault)
                            .map_err(|err| format!("collection payload invalid: {err}"))?;
                        if payload.id.as_str() != event.entity_id {
                            return Err(format!(
                                "collection payload id '{}' does not match event entity '{}'",
                                payload.id.as_str(),
                                event.entity_id
                            ));
                        }
                        let hlc_enc = event.hlc.encode();
                        let spec = PeerCollectionRow {
                            collection_id: &event.entity_id,
                            name: &payload.name,
                            kind: payload.kind.as_str(),
                            rule: payload.rule.as_deref(),
                            hlc: &hlc_enc,
                            origin_device: event.device_id.as_str(),
                            deleted: incoming_user.deleted,
                        };
                        db.upsert_peer_collection_tx(&mut tx, LOCAL_SOURCE_ID, &spec)
                            .await
                            .map_err(|err| err.to_string())?;
                    }
                    EntityKind::Capture => unreachable!("handled above"),
                }
            }
            self.commit_stamp_and_log(&mut tx, event, None).await?;
            tx.commit().await.map_err(|err| err.to_string())?;
            Ok(if user_wins {
                ApplyStep::Applied
            } else {
                ApplyStep::Stale
            })
        }
    }

    /// Advances the persisted HLC clock past the incoming stamps and appends
    /// the log entry inside the caller's transaction (observe-then-write, in
    /// the same commit — the mobile engine's invariant).
    async fn commit_stamp_and_log(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        event: &SyncEvent,
        ai_hlc: Option<Hlc>,
    ) -> Result<(), String> {
        let last = self.store.observe_sync_clock(event.hlc, ai_hlc);
        self.store
            .database()
            .set_vault_meta_tx(tx, META_LAST_HLC, &last)
            .await
            .map_err(|err| err.to_string())?;
        self.store
            .database()
            .append_sync_event_tx(
                tx,
                &SpaceStore::sync_event_row(event).map_err(|err| err.to_string())?,
            )
            .await
            .map_err(|err| err.to_string())?;
        Ok(())
    }

    /// Registers (or re-registers) a paired peer. Only public material is
    /// stored; the transport key handshake fills `x25519_public` later.
    pub async fn pair_device(&self, peer: &PairedDeviceRow) -> Result<(), PeerSyncError> {
        self.store
            .database()
            .upsert_paired_device(
                &peer.device_id,
                &peer.label,
                &[],
                peer.node_id.as_deref(),
                peer.server_url.as_deref(),
            )
            .await
            .map_err(db_err)
    }

    /// All paired peers (public halves only).
    pub async fn list_paired(&self) -> Result<Vec<PairedDeviceRow>, PeerSyncError> {
        self.store
            .database()
            .list_paired_devices()
            .await
            .map_err(db_err)
    }

    /// Drops a peer from the pairing — and from the tombstone GC quorum, so
    /// a lost phone can never pin tombstones forever (ADR-0005 §5).
    pub async fn unpair_device(&self, device_id: &str) -> Result<bool, PeerSyncError> {
        self.store
            .database()
            .remove_paired_device(device_id)
            .await
            .map_err(db_err)
    }

    /// Resume cursor for one peer (`vault_meta` key `cursor.<device>`).
    pub async fn cursor(&self, peer_id: &str) -> Result<i64, PeerSyncError> {
        self.store
            .database()
            .get_cursor(peer_id)
            .await
            .map_err(db_err)
    }

    /// Records that `peer_id` received log event `event_id` by advancing the
    /// peer's resume cursor to that event's sequence. `false` when the event
    /// id is not in the log.
    pub async fn ack(&self, peer_id: &str, event_id: &str) -> Result<bool, PeerSyncError> {
        let seq = self
            .store
            .database()
            .sync_event_seq(event_id)
            .await
            .map_err(db_err)?;
        match seq {
            Some(seq) => self
                .store
                .database()
                .advance_cursor(peer_id, seq)
                .await
                .map_err(db_err),
            None => Ok(false),
        }
    }

    /// D8 GC: permanently prunes tombstone stubs whose latest `op = delete`
    /// log event has been acked (cursor reached) by every paired peer other
    /// than the delete's author — the unpair quorum. Peers never paired for
    /// the vault, or unpaired ones, do not block pruning. Returns the number
    /// of pruned stubs across all four entity kinds.
    pub async fn prune_acked_tombstones(&self) -> Result<usize, PeerSyncError> {
        let db = self.store.database();
        let paired = db.paired_device_ids().await.map_err(db_err)?;
        let mut cursors = Vec::with_capacity(paired.len());
        for peer in &paired {
            cursors.push((peer.clone(), db.get_cursor(peer).await.map_err(db_err)?));
        }
        let mut pruned = 0usize;
        for kind in ["capture", "task", "event", "collection"] {
            let ids = db
                .tombstoned_ids(kind, LOCAL_SOURCE_ID)
                .await
                .map_err(db_err)?;
            for id in ids {
                let Some((delete_seq, author)) =
                    db.latest_delete_op(kind, &id).await.map_err(db_err)?
                else {
                    continue;
                };
                let quorum = paired
                    .iter()
                    .filter(|peer| peer.as_str() != author)
                    .all(|peer| {
                        cursors
                            .iter()
                            .find(|(name, _)| name == peer)
                            .is_some_and(|(_, cursor)| *cursor >= delete_seq)
                    });
                if !quorum {
                    continue;
                }
                let mut tx = db.pool().begin().await.map_err(sql_err)?;
                if db
                    .delete_purged_tx(&mut tx, kind, LOCAL_SOURCE_ID, &id)
                    .await
                    .map_err(db_err)?
                {
                    tx.commit().await.map_err(sql_err)?;
                    pruned += 1;
                } else {
                    tx.rollback().await.map_err(sql_err)?;
                }
            }
        }
        Ok(pruned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrations::peer_sync::MemorySyncSecretStore;
    use crate::services::core::domain::{CaptureKind, TaskStatus};
    use crate::services::store::StoreOpenMode;
    use std::sync::Arc;

    fn test_identity(
        device_hex: &str,
        vault: &crate::services::core::crypto::VaultKey,
    ) -> SyncIdentity {
        SyncIdentity::with_material(DeviceId::parse(device_hex).unwrap(), vault.clone())
    }

    async fn open_store(identity: SyncIdentity) -> Arc<SpaceStore> {
        Arc::new(
            SpaceStore::open_with(
                StoreOpenMode::InMemory,
                Arc::new(MemorySyncSecretStore::with_identity(identity)),
            )
            .await
            .unwrap(),
        )
    }

    fn sample_capture(id: &EntityId, title: &str, body: &str) -> Capture {
        Capture {
            id: id.clone(),
            source_id: LOCAL_SOURCE_ID.to_owned(),
            kind: CaptureKind::Note,
            title: title.to_owned(),
            summary: String::new(),
            body: body.to_owned(),
            created_at: Some("2026-12-01T09:00:00".to_owned()),
            audio_path: None,
            audio_duration: None,
            transcript: None,
            image_caption: None,
            image_asset: None,
            ai_status: "idle".to_owned(),
            ai_discarded_image: false,
            tags: Vec::new(),
            ai_stamp: AiStamp::legacy(),
            links: Vec::new(),
            audio_asset: None,
            collection_ids: Vec::new(),
            trashed_at: None,
            stamp: SyncStamp::legacy(),
        }
    }

    struct Peer {
        store: Arc<SpaceStore>,
        service: PeerSyncService,
        device: String,
    }

    fn temp_blob_root(tag: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "essencia-peer-d9-{tag}-{}-{nanos}-{n}",
            std::process::id()
        ))
    }

    async fn open_store_with_blobs(
        identity: SyncIdentity,
        blob_root: std::path::PathBuf,
    ) -> Arc<SpaceStore> {
        Arc::new(
            SpaceStore::open_with_blobs(
                StoreOpenMode::InMemory,
                Arc::new(MemorySyncSecretStore::with_identity(identity)),
                Arc::new(crate::services::blobs::BlobStore::new(blob_root)),
            )
            .await
            .unwrap(),
        )
    }

    async fn pair_of_with_blob_roots(
        vault: &crate::services::core::crypto::VaultKey,
        a_root: std::path::PathBuf,
        b_root: std::path::PathBuf,
    ) -> (Peer, Peer) {
        let a = open_store_with_blobs(test_identity("a1a2a3a4a5a6a7a8", vault), a_root).await;
        let b = open_store_with_blobs(test_identity("b1b2b3b4b5b6b7b8", vault), b_root).await;
        let pair_a = Peer {
            device: a.sync_identity().device_id().as_str().to_owned(),
            service: PeerSyncService::new(Arc::clone(&a)),
            store: a,
        };
        let pair_b = Peer {
            device: b.sync_identity().device_id().as_str().to_owned(),
            service: PeerSyncService::new(Arc::clone(&b)),
            store: b,
        };
        (pair_a, pair_b)
    }

    async fn pair_of(vault: &crate::services::core::crypto::VaultKey) -> (Peer, Peer) {
        let a = open_store(test_identity("a1a2a3a4a5a6a7a8", vault)).await;
        let b = open_store(test_identity("b1b2b3b4b5b6b7b8", vault)).await;
        let pair_a = Peer {
            device: a.sync_identity().device_id().as_str().to_owned(),
            service: PeerSyncService::new(Arc::clone(&a)),
            store: a,
        };
        let pair_b = Peer {
            device: b.sync_identity().device_id().as_str().to_owned(),
            service: PeerSyncService::new(Arc::clone(&b)),
            store: b,
        };
        (pair_a, pair_b)
    }

    async fn export_all(peer: &Peer, other_device: &str) -> Vec<SyncEvent> {
        peer.service
            .export_batch(0, Some(other_device), 1024)
            .await
            .unwrap()
    }

    async fn title_of(store: &SpaceStore, capture_id: &str) -> Option<String> {
        store
            .database()
            .get_capture(LOCAL_SOURCE_ID, capture_id)
            .await
            .unwrap()
            .map(|row| row.title)
    }

    async fn stamp_of(store: &SpaceStore, kind: &str, entity_id: &str) -> Option<EntityStamp> {
        store
            .database()
            .get_entity_stamp(kind, LOCAL_SOURCE_ID, entity_id)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn dual_stamp_converges_in_both_delivery_orders() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let capture_id = EntityId::new();

        // Order 1: user edit lands before AI enrichment.
        let (a1, b1) = pair_of(&vault).await;
        let seed =
            SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body v1"))
                .unwrap();
        a1.service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        b1.service.apply_peer_batch(&[seed]).await.unwrap();
        a1.store
            .update_capture_content(LOCAL_SOURCE_ID, capture_id.as_str(), "Title", "user edit")
            .await
            .unwrap();
        a1.store
            .enrich_capture_ai(
                LOCAL_SOURCE_ID,
                capture_id.as_str(),
                "AI summary",
                Some("AI transcript"),
                None,
                "done",
                false,
            )
            .await
            .unwrap();
        let a_events = export_all(&a1, &b1.device).await;
        let b_events = export_all(&b1, &a1.device).await;
        let mut got = b1.service.apply_peer_batch(&a_events).await.unwrap();
        assert_eq!(got.applied, 2, "user edit + ai enrich both merge");
        got = a1.service.apply_peer_batch(&b_events).await.unwrap();
        assert_eq!(got.applied, 0);
        for peer in [&a1, &b1] {
            let row = peer
                .store
                .database()
                .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(row.body, "user edit", "user group wins on both");
            assert_eq!(row.summary, "AI summary", "AI group survives on both");
            assert_eq!(row.transcript.as_deref(), Some("AI transcript"));
            assert_eq!(row.ai_status, "done");
        }

        // Order 2: AI enrichment lands before the user edit.
        let capture_id = EntityId::new();
        let (a2, b2) = pair_of(&vault).await;
        let seed =
            SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body v1"))
                .unwrap();
        a2.service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        b2.service.apply_peer_batch(&[seed]).await.unwrap();
        a2.store
            .enrich_capture_ai(
                LOCAL_SOURCE_ID,
                capture_id.as_str(),
                "AI summary",
                None,
                Some("AI caption"),
                "done",
                true,
            )
            .await
            .unwrap();
        a2.store
            .update_capture_content(LOCAL_SOURCE_ID, capture_id.as_str(), "Title", "user edit")
            .await
            .unwrap();
        let a_events = export_all(&a2, &b2.device).await;
        let b_events = export_all(&b2, &a2.device).await;
        // AI-first delivery order: hand B the enrichment event, then the
        // later user-edit event (the reverse of this pair's creation order).
        let mine: Vec<SyncEvent> = a_events
            .iter()
            .filter(|e| {
                e.device_id.as_str() == a2.device
                    || e.ai_device
                        .as_ref()
                        .is_some_and(|d| d.as_str() == a2.device)
            })
            .cloned()
            .collect();
        assert_eq!(mine.len(), 2);
        // Export order is `seq` order = creation order: enrichment first.
        assert!(mine[0].ai_hlc.is_some());
        assert!(mine[1].hlc > mine[0].hlc);
        let ai_events = vec![mine[0].clone()];
        let user_events = vec![mine[1].clone()];
        let out_ai = b2.service.apply_peer_batch(&ai_events).await.unwrap();
        let out_edit = b2.service.apply_peer_batch(&user_events).await.unwrap();
        assert_eq!(out_ai.applied, 1);
        assert_eq!(out_edit.applied, 1);
        a2.service.apply_peer_batch(&b_events).await.unwrap();
        for peer in [&a2, &b2] {
            let row = peer
                .store
                .database()
                .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(row.body, "user edit");
            assert_eq!(row.summary, "AI summary");
            assert_eq!(row.image_caption.as_deref(), Some("AI caption"));
            assert!(row.ai_discarded_image);
        }
    }

    #[tokio::test]
    async fn stale_ai_enrichment_never_clobbers_newer_local_ai() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let capture_id = EntityId::new();
        let (a, b) = pair_of(&vault).await;
        let seed = SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body"))
            .unwrap();
        a.service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        b.service.apply_peer_batch(&[seed]).await.unwrap();
        // B enriches locally (newest AI stamp).
        b.store
            .enrich_capture_ai(
                LOCAL_SOURCE_ID,
                capture_id.as_str(),
                "B summary",
                None,
                None,
                "done",
                false,
            )
            .await
            .unwrap();
        // B-authored events are never paged back to B.
        let a_events = export_all(&a, &b.device).await;
        assert!(a_events.iter().all(|e| e.device_id.as_str() != b.device));
        // A enriches now too (its AI stamp is newer than B's).
        a.store
            .enrich_capture_ai(
                LOCAL_SOURCE_ID,
                capture_id.as_str(),
                "A summary",
                None,
                None,
                "done",
                false,
            )
            .await
            .unwrap();
        let a_events = export_all(&a, &b.device).await;
        let outcome = b.service.apply_peer_batch(&a_events).await.unwrap();
        assert_eq!(outcome.applied, 1);
        let row = b
            .store
            .database()
            .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.summary, "A summary", "newer AI stamp wins");
    }

    #[tokio::test]
    async fn tag_deletion_propagates_and_links_keep_user_ownership() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let capture_id = EntityId::new();
        let (a, b) = pair_of(&vault).await;
        let mut capture = sample_capture(&capture_id, "Title", "body");
        capture.tags = vec!["alpha".to_owned(), "beta".to_owned()];
        capture.links = vec![CaptureLink {
            url: "https://example.com".to_owned(),
            title: "User link".to_owned(),
            domain: "example.com".to_owned(),
        }];
        let seed = SyncEvent::capture_upsert(&vault, &capture).unwrap();
        a.service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        b.service.apply_peer_batch(&[seed]).await.unwrap();
        // A deletes the tag set (USER group), then enriches (AI group).
        a.store
            .update_capture_content(LOCAL_SOURCE_ID, capture_id.as_str(), "Title", "body")
            .await
            .unwrap();
        // Re-seal with empty tags directly to isolate the tag-delete path.
        let vault_a = a.service.identity().vault();
        let mut emptied = sample_capture(&capture_id, "Title", "body");
        emptied.links = capture.links.clone();
        let stamp = stamp_of(a.store.as_ref(), "capture", capture_id.as_str())
            .await
            .unwrap();
        emptied.stamp = SyncStamp {
            hlc: Hlc::decode(stamp.hlc.as_deref().unwrap()).unwrap(),
            device: DeviceId::parse(stamp.origin_device.as_deref().unwrap()).unwrap(),
            deleted: false,
        };
        let delete_event = SyncEvent::capture_upsert(vault_a, &emptied).unwrap();
        let outcome = b.service.apply_peer_batch(&[delete_event]).await.unwrap();
        assert_eq!(outcome.applied, 1);
        let row = b
            .store
            .database()
            .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
            .await
            .unwrap()
            .unwrap();
        assert!(
            row.tags.is_empty(),
            "tag deletion converges (no union-merge)"
        );
        assert_eq!(row.links.len(), 1, "links ride the user stamp");
        assert_eq!(row.links[0].title, "User link");
    }

    #[tokio::test]
    async fn local_audio_path_survives_peer_apply() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let capture_id = EntityId::new();
        let (a, b) = pair_of(&vault).await;
        let mut capture = sample_capture(&capture_id, "Title", "body");
        capture.audio_path = Some("/remote/phone/voice.wav".to_owned());
        let seed = SyncEvent::capture_upsert(&vault, &capture).unwrap();
        a.service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        b.service.apply_peer_batch(&[seed]).await.unwrap();
        // B holds a local media file path on the same row.
        sqlx::query("UPDATE captures SET audio_path = ? WHERE capture_id = ?")
            .bind("/home/user/local/voice.wav")
            .bind(capture_id.as_str())
            .execute(b.store.database().pool())
            .await
            .unwrap();
        // A sends a user edit and an AI enrichment.
        a.store
            .update_capture_content(LOCAL_SOURCE_ID, capture_id.as_str(), "Title", "edited")
            .await
            .unwrap();
        a.store
            .enrich_capture_ai(
                LOCAL_SOURCE_ID,
                capture_id.as_str(),
                "sum",
                Some("transcript"),
                None,
                "done",
                false,
            )
            .await
            .unwrap();
        let a_events = export_all(&a, &b.device).await;
        b.service.apply_peer_batch(&a_events).await.unwrap();
        let row = b
            .store
            .database()
            .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.body, "edited");
        assert_eq!(row.summary, "sum");
        assert_eq!(
            row.audio_path.as_deref(),
            Some("/home/user/local/voice.wav"),
            "audio_path is device-local and never travels"
        );
    }

    #[tokio::test]
    async fn peer_receive_resolves_hashes_to_local_blob_paths_when_present() {
        use crate::services::core::crypto::content_hash;

        let vault = crate::services::core::crypto::VaultKey::generate();
        let capture_id = EntityId::new();
        let a_root = temp_blob_root("present-a");
        let b_root = temp_blob_root("present-b");
        let (_a, b) = pair_of_with_blob_roots(&vault, a_root, b_root.clone()).await;

        // B already holds both blobs locally (fetched out of band earlier).
        let audio_hash = b.store.blob_store().put_bytes(b"peer audio bytes").unwrap();
        let image_hash = b.store.blob_store().put_bytes(b"peer image bytes").unwrap();
        assert_eq!(audio_hash, content_hash(b"peer audio bytes"));
        assert_eq!(image_hash, content_hash(b"peer image bytes"));

        // A capture arrives carrying ONLY hashes (no device-local paths).
        let mut capture = sample_capture(&capture_id, "Title", "body");
        capture.audio_path = Some("/remote/phone/voice.wav".to_owned());
        capture.audio_asset = Some(audio_hash.clone());
        capture.image_asset = Some(image_hash.clone());
        let seed = SyncEvent::capture_upsert(&vault, &capture).unwrap();
        let outcome = b
            .service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        assert_eq!(outcome.applied, 1);

        // The DB row holds the hashes plus this device's resolved audio path
        // (the remote locator never lands).
        let row = b
            .store
            .database()
            .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.audio_asset.as_deref(), Some(audio_hash.as_str()));
        assert_eq!(row.image_asset.as_deref(), Some(image_hash.as_str()));
        let audio_blob = b.store.blob_store().get_path(&audio_hash).unwrap();
        let image_blob = b.store.blob_store().get_path(&image_hash).unwrap();
        assert_eq!(
            row.audio_path.as_deref(),
            audio_blob.to_str(),
            "peer's audio_path stripped; local blob path resolved instead"
        );

        // Reads resolve both hashes to local blob paths.
        let data = b.store.load_workspace().await.unwrap();
        let loaded = data
            .captures
            .iter()
            .find(|c| c.id == capture_id.as_str())
            .expect("peer capture loads");
        assert_eq!(loaded.audio_path.as_deref(), audio_blob.to_str());
        assert_eq!(loaded.image_asset.as_deref(), image_blob.to_str());

        let _ = std::fs::remove_dir_all(&b_root);
    }

    #[tokio::test]
    async fn peer_receive_without_local_blobs_degrades_gracefully() {
        use crate::services::core::crypto::content_hash;

        let vault = crate::services::core::crypto::VaultKey::generate();
        let capture_id = EntityId::new();
        let a_root = temp_blob_root("missing-a");
        let b_root = temp_blob_root("missing-b");
        let (_a, b) = pair_of_with_blob_roots(&vault, a_root, b_root.clone()).await;

        let audio_hash = content_hash(b"unfetched audio");
        let image_hash = content_hash(b"unfetched image");
        let mut capture = sample_capture(&capture_id, "Title", "body");
        capture.audio_asset = Some(audio_hash.clone());
        capture.image_asset = Some(image_hash.clone());
        let seed = SyncEvent::capture_upsert(&vault, &capture).unwrap();
        let outcome = b
            .service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        assert_eq!(outcome.applied, 1, "missing blobs never reject the sync");

        let row = b
            .store
            .database()
            .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.audio_asset.as_deref(), Some(audio_hash.as_str()));
        assert_eq!(row.audio_path, None, "no fabricated local path");

        let data = b.store.load_workspace().await.unwrap();
        let loaded = data
            .captures
            .iter()
            .find(|c| c.id == capture_id.as_str())
            .expect("peer capture loads without blobs");
        assert_eq!(loaded.audio_path, None);
        assert_eq!(
            loaded.image_asset.as_deref(),
            Some(image_hash.as_str()),
            "unfetched image stays the hash instead of erroring"
        );

        // Once the blob is fetched locally, the very next read resolves it.
        b.store.blob_store().put_bytes(b"unfetched audio").unwrap();
        let data = b.store.load_workspace().await.unwrap();
        let loaded = data
            .captures
            .iter()
            .find(|c| c.id == capture_id.as_str())
            .expect("peer capture still loads");
        let audio_blob = b.store.blob_store().get_path(&audio_hash).unwrap();
        assert_eq!(loaded.audio_path.as_deref(), audio_blob.to_str());

        let _ = std::fs::remove_dir_all(&b_root);
    }

    #[tokio::test]
    async fn pairing_code_is_stable_round_trips_and_pairs_the_peer() {
        use crate::services::core::crypto::DeviceIdentity;
        use crate::services::core::pairing::PairingPayload;

        let vault = crate::services::core::crypto::VaultKey::generate();
        let (a, b) = pair_of(&vault).await;

        // Local code: stable across loads, ESSA1-prefixed, 8-hex fingerprint.
        let (code, fingerprint) = a.service.local_pairing_code().unwrap();
        let (code2, fingerprint2) = a.service.local_pairing_code().unwrap();
        assert_eq!(code, code2, "pairing code is stable for one identity");
        assert_eq!(fingerprint, fingerprint2);
        assert!(code.starts_with("ESSA1:"));
        assert_eq!(fingerprint.len(), 9);
        assert_eq!(
            PeerSyncService::fingerprint_for_code(&code).unwrap(),
            fingerprint
        );

        // The payload decodes back to A's device and vault.
        let payload = PeerSyncService::decode_pairing_code(&code).unwrap();
        assert_eq!(payload.device_id.as_str(), a.device);
        assert_eq!(payload.label, DEFAULT_DEVICE_LABEL);
        assert_eq!(
            payload.vault().unwrap().as_bytes(),
            vault.as_bytes(),
            "one scan carries the shared vault"
        );

        // B pairs from A's pasted code; the registration lists A.
        let row = b.service.pair_from_pairing_code(&code).await.unwrap();
        assert_eq!(row.device_id, a.device);
        let paired = b.service.list_paired().await.unwrap();
        assert_eq!(paired.len(), 1);
        assert_eq!(paired[0].device_id, a.device);

        // Self-pairing is rejected; garbage codes decode-error honestly.
        let own = b.service.local_pairing_code().unwrap().0;
        let err = b.service.pair_from_pairing_code(&own).await.unwrap_err();
        assert!(err.to_string().contains("belongs to this device"));
        for bad in ["https://example.com", "ESSA1:!!!!", ""] {
            let err = PeerSyncService::decode_pairing_code(bad).unwrap_err();
            assert!(
                err.to_string().contains("invalid pairing code"),
                "{bad:?} -> {err}"
            );
        }

        // A hand-built payload with node/server coordinates persists them.
        let crafted = PairingPayload::new(
            "Pixel 8",
            DeviceId::parse("c1c2c3c4c5c6c7c8").unwrap(),
            &DeviceIdentity::generate(),
            &vault,
            Some("node-xyz".to_owned()),
            Some("https://sync.example.com".to_owned()),
        )
        .encode()
        .unwrap();
        let row = b.service.pair_from_pairing_code(&crafted).await.unwrap();
        assert_eq!(row.label, "Pixel 8");
        assert_eq!(row.node_id.as_deref(), Some("node-xyz"));
        assert_eq!(row.server_url.as_deref(), Some("https://sync.example.com"));
        let paired = b.service.list_paired().await.unwrap();
        assert!(paired.iter().any(|p| p.device_id == row.device_id));

        // load_info aggregates identity, code, paired list, and event count.
        let info = b.service.load_info().await.unwrap();
        assert_eq!(info.device_id, b.device);
        assert!(info.pairing_code.starts_with("ESSA1:"));
        assert_eq!(info.paired_devices.len(), 2);
        assert!(info.sealed_event_count >= 0);
        let debug = format!("{info:?}");
        assert!(
            !debug.contains(&info.pairing_code),
            "Debug redacts pairing code"
        );
        assert!(debug.contains("[redacted]"));
    }

    #[tokio::test]
    async fn task_delete_tombstones_and_query_filters_hide_it() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let (a, b) = pair_of(&vault).await;
        let task_id = EntityId::new();
        let task = Task {
            id: task_id.clone(),
            source_id: LOCAL_SOURCE_ID.to_owned(),
            title: "Buy milk".to_owned(),
            due_at: None,
            due_label: "tomorrow".to_owned(),
            status: TaskStatus::Upcoming,
            capture_id: None,
            stamp: SyncStamp::legacy(),
        };
        let seed = SyncEvent::task_upsert(&vault, &task).unwrap();
        a.service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        b.service.apply_peer_batch(&[seed]).await.unwrap();
        // A permanently removes the task (UUID id → D8 tombstone + delete op).
        assert!(
            a.store
                .delete_task(LOCAL_SOURCE_ID, task_id.as_str())
                .await
                .unwrap()
        );
        let stamp = stamp_of(a.store.as_ref(), "task", task_id.as_str())
            .await
            .unwrap();
        assert!(stamp.deleted, "local purge leaves a tombstone stub");
        let visible = a
            .store
            .database()
            .list_tasks(LOCAL_SOURCE_ID, None)
            .await
            .unwrap();
        assert!(
            visible.iter().all(|task| task.task_id != task_id.as_str()),
            "tombstone=0 filtering hides the stub from queries"
        );
        let a_events = export_all(&a, &b.device).await;
        b.service.apply_peer_batch(&a_events).await.unwrap();
        let stamp = stamp_of(b.store.as_ref(), "task", task_id.as_str())
            .await
            .unwrap();
        assert!(
            stamp.deleted,
            "peer tombstones the row instead of hard-deleting"
        );
        let visible = b
            .store
            .database()
            .list_tasks(LOCAL_SOURCE_ID, None)
            .await
            .unwrap();
        assert!(visible.iter().all(|task| task.task_id != task_id.as_str()));
    }

    #[tokio::test]
    async fn tombstone_gc_requires_quorum_until_ack_or_unpair() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let (a, b) = pair_of(&vault).await;
        let capture_id = EntityId::new();
        let seed = SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body"))
            .unwrap();
        a.service.apply_peer_batch(&[seed]).await.unwrap();
        assert!(
            a.store
                .delete_capture(LOCAL_SOURCE_ID, capture_id.as_str())
                .await
                .unwrap()
        );
        let delete_event_id = a_events_delete_id(&a).await;

        // Peer B is paired but has not acked the delete: quorum unmet.
        a.service
            .pair_device(&PairedDeviceRow {
                device_id: b.device.clone(),
                label: "phone".to_owned(),
                node_id: None,
                server_url: None,
            })
            .await
            .unwrap();
        assert_eq!(a.service.prune_acked_tombstones().await.unwrap(), 0);
        assert!(
            stamp_of(a.store.as_ref(), "capture", capture_id.as_str())
                .await
                .is_some()
        );

        // B acks the delete event: the quorum is met and the stub is pruned.
        assert!(a.service.ack(&b.device, &delete_event_id).await.unwrap());
        assert!(a.service.cursor(&b.device).await.unwrap() > 0);
        assert_eq!(a.service.prune_acked_tombstones().await.unwrap(), 1);
        assert!(
            stamp_of(a.store.as_ref(), "capture", capture_id.as_str())
                .await
                .is_none()
        );

        // Unpair quorum: a second tombstone with an unpaired peer prunes
        // immediately (a lost phone cannot pin tombstones forever).
        let capture_id = EntityId::new();
        let seed = SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body"))
            .unwrap();
        a.service.apply_peer_batch(&[seed]).await.unwrap();
        assert!(
            a.store
                .delete_capture(LOCAL_SOURCE_ID, capture_id.as_str())
                .await
                .unwrap()
        );
        assert_eq!(a.service.prune_acked_tombstones().await.unwrap(), 0);
        assert!(a.service.unpair_device(&b.device).await.unwrap());
        assert_eq!(a.service.prune_acked_tombstones().await.unwrap(), 1);
        assert!(
            stamp_of(a.store.as_ref(), "capture", capture_id.as_str())
                .await
                .is_none()
        );
    }

    async fn a_events_delete_id(a: &Peer) -> String {
        let events = export_all(a, "nonexistent-peer").await;
        events
            .iter()
            .find(|event| event.op == Op::Delete)
            .expect("delete event in log")
            .event_id
            .as_str()
            .to_owned()
    }

    #[tokio::test]
    async fn wrong_vault_events_are_rejected_without_touching_rows() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let other_vault = crate::services::core::crypto::VaultKey::generate();
        let capture_id = EntityId::new();
        let (a, b) = pair_of(&vault).await;
        let seed = SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body"))
            .unwrap();
        a.service.apply_peer_batch(&[seed]).await.unwrap();
        // A foreign vault's device tries to push a capture under another key.
        let foreign = SyncEvent::capture_upsert(
            &other_vault,
            &sample_capture(&capture_id, "Foreign", "injected"),
        )
        .unwrap();
        let foreign_event_id = foreign.event_id.as_str().to_owned();
        let outcome = b
            .service
            .apply_peer_batch(std::slice::from_ref(&foreign))
            .await
            .unwrap();
        assert_eq!(outcome.rejected, 1);
        assert_eq!(outcome.applied, 0);
        assert_eq!(outcome.stale, 0);
        assert_eq!(outcome.failures[0].event_id, foreign_event_id);
        assert_eq!(title_of(b.store.as_ref(), capture_id.as_str()).await, None);
    }

    #[tokio::test]
    async fn inbound_apply_leaves_mcp_pending_changes_untouched() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let (a, b) = pair_of(&vault).await;
        let capture_id = EntityId::new();
        let seed = SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body"))
            .unwrap();
        a.service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        let before: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM pending_changes WHERE source_id = 'local'")
                .fetch_one(b.store.database().pool())
                .await
                .unwrap();
        b.service.apply_peer_batch(&[seed]).await.unwrap();
        let after: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM pending_changes WHERE source_id = 'local'")
                .fetch_one(b.store.database().pool())
                .await
                .unwrap();
        assert_eq!(
            before, after,
            "peer applies never fan out into the MCP outbox"
        );
    }
}
