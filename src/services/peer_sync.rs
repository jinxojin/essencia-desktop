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
//! Like every Layer-5 consumer it shares the `SpaceStore`; inbound applies
//! write entity rows, stamps, cursors, and the event log only, and leave
//! local rows in the quiet local-only state.

use std::fmt;

use crate::database::DbError;
use crate::database::queries::{EntityStamp, META_LAST_HLC, PairedDeviceRow, SyncEventLogRow};
use crate::database::queries::{PeerCaptureRow, PeerCollectionRow, PeerEventRow, PeerTaskRow};
use crate::integrations::peer_sync::{PeerSyncError, SyncIdentity};

/// Layer-4 LAN firewall types, re-exported so `app`/`ui` reach the probe
/// only through this Layer-5 service, never the integrations layer.
pub use crate::integrations::lan_firewall::{LanFirewallKind, LanFirewallProbe};

/// Non-privileged LAN firewall probe (Layer 4), run off the async
/// runtime via `spawn_blocking` by callers that need it.
pub fn probe_lan_firewall() -> LanFirewallProbe {
    crate::integrations::lan_firewall::probe_lan_firewall()
}

/// Apply the LAN firewall rule via direct-argv `pkexec` (Layer 4).
/// Blocking — callers on async runtimes must use `spawn_blocking`.
pub fn apply_lan_firewall(kind: LanFirewallKind, cidr: &str) -> Result<String, String> {
    crate::integrations::lan_firewall::apply_lan_firewall(kind, cidr)
}
/// Layer-4 pair-request types, re-exported so `app`/`ui` reach the
/// pair handshake only through this Layer-5 service (never naming
/// `crate::integrations` or `essencia_transport` above Layer 5).
pub use crate::integrations::peer_transport::{
    AcceptedOutcome, IncomingPairRequest, PairDecisionSender, PairRequestHandler,
};
use crate::integrations::peer_transport::{
    InboundApplyStats, LanDiscovery, PeerEndpoint, PeerSyncBackend, PeerTransportError,
    SessionStats,
};
use crate::services::core::crypto::{SealedEnvelope, VaultKey};
use crate::services::core::domain::{
    AiStamp, Capture, CaptureLink, Collection, SYNC_PREFS_ENTITY_ID, SpaceEvent, SyncPrefs,
    SyncStamp, Task,
};
use crate::services::core::hlc::Hlc;
/// 24h remote HLC drift bound (mobile `engine.rs` parity), re-exported
/// through Layer 5 so app/ui can name the same constant without touching
/// `essencia_core` (ADR-0008 layer gate).
pub use crate::services::core::hlc::MAX_REMOTE_HLC_DRIFT_MS;
use crate::services::core::ids::{DeviceId, EntityId};
use crate::services::core::pairing::PairingPayload;
use crate::services::core::sync::{EntityKind, Op, SyncEvent, should_apply};
use crate::services::core::vault_envelope::{
    RecoveredVault, VaultEnvelopeError, Zeroizing, open_vault_recovery, seal_vault_recovery,
};
use crate::services::store::{
    LOCAL_SOURCE_ID, SYNC_PREFS_HLC_KEY, SYNC_PREFS_JSON_KEY, SpaceStore,
};
use essencia_transport::{BlobExchange, BlobOffer};

/// Default page size for outbound batches (matches the mobile transport's
/// `events_since` default).
pub const DEFAULT_BATCH_LIMIT: i64 = 256;

/// Human label carried by this desktop's pairing payloads (Phase B4a).
pub const DEFAULT_DEVICE_LABEL: &str = "Essencia desktop";

/// QR module ink for pairing-code SVGs: the design-token dark ink
/// (`#111111`, essential-yellow ink / text-display on Light). Kept here
/// in Layer 5 so view code never hardcodes hex literals (ADR-0009 §2:
/// `qrcode` renders in services, views only display bytes).
pub const PAIRING_QR_DARK_HEX: &str = "#111111";
/// QR field color for pairing-code SVGs: the design-token light surface
/// (`#FFFFFF`) — scannable in every theme because the SVG carries its
/// own light field regardless of the surrounding panel.
pub const PAIRING_QR_LIGHT_HEX: &str = "#FFFFFF";

/// Everything the Settings -> Peer Sync panel needs in one snapshot
/// (Phase B4a / D11). `pairing_code` embeds vault material — never log it
/// (`Debug` redacts it; the app-layer mirror does the same).
#[derive(Clone, PartialEq, Eq)]
pub struct PeerSyncInfo {
    /// This device's 16-hex id.
    pub device_id: String,
    /// Human-comparable fingerprint (`abcd-ef01`).
    pub fingerprint: String,
    /// Copyable `ESSA2:...` pairing code for this device (v1 `ESSA1:` codes still decode).
    pub pairing_code: String,
    /// Currently paired devices (public halves only).
    pub paired_devices: Vec<PairedDeviceRow>,
    /// Sealed sync events in the local log.
    pub sealed_event_count: i64,
    /// This device's stable iroh `EndpointId` string, when minted.
    pub node_id: Option<String>,
    /// QR rendering of `pairing_code` as SVG bytes (dark ink on the
    /// light field, [`PAIRING_QR_DARK_HEX`]/[`PAIRING_QR_LIGHT_HEX`]).
    pub pairing_qr_svg: Vec<u8>,
    /// Non-privileged Linux LAN firewall probe (detected firewall +
    /// LAN subnet + exact `pkexec` command preview).
    pub lan_firewall: LanFirewallProbe,
    /// Sync image/screenshot blobs (`image_asset` hashes); default `true`.
    pub sync_images: bool,
    /// Sync voice-memo audio blobs (`audio_asset` hashes); default `true`.
    pub sync_audio: bool,
    /// Opt-in iroh relay for VPN / 5G sync (`SyncPrefs.allow_relay`);
    /// default `false` (LAN-only).
    pub allow_relay: bool,
}

impl fmt::Debug for PeerSyncInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PeerSyncInfo")
            .field("device_id", &self.device_id)
            .field("fingerprint", &self.fingerprint)
            .field("pairing_code", &"[redacted]")
            .field("paired_devices", &self.paired_devices)
            .field("sealed_event_count", &self.sealed_event_count)
            .field("node_id", &self.node_id)
            .field(
                "pairing_qr_svg",
                &format!("[{} bytes]", self.pairing_qr_svg.len()),
            )
            .field("lan_firewall", &self.lan_firewall)
            .field("sync_images", &self.sync_images)
            .field("sync_audio", &self.sync_audio)
            .field("allow_relay", &self.allow_relay)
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

/// ADR-0090 vault conflict: a pasted pairing code carries a different
/// vault key while this device already holds local user data, so plain
/// pairing cannot proceed. Carries only the peer's public identity
/// (label, device id, fingerprint) for the resolution panel — never
/// vault material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultConflict {
    /// Human label carried by the peer's pairing payload.
    pub label: String,
    /// Peer device id (16-hex).
    pub device_id: String,
    /// Human-comparable fingerprint (`abcd-ef01`) of the peer's code.
    pub fingerprint: String,
}

/// Outcome of a paste-to-pair attempt. `VaultConflict` means nothing was
/// paired or adopted: the user resolves it via
/// [`PeerSyncService::merge_and_pair_from_code`] or
/// [`PeerSyncService::erase_and_pair_from_code`] with the same code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairFromCodeOutcome {
    /// The peer is registered in `paired_devices`.
    Paired(PairedDeviceRow),
    /// Both sides hold data under different vaults (ADR-0090).
    VaultConflict(VaultConflict),
}

/// Outcome of the first ADR-0110 restore step (mobile ADR-0110 §5
/// invariant 5): a pristine workspace adopts the restored key directly,
/// while a workspace holding local user data raises the ADR-0090-style
/// choice instead — nothing is overwritten until the user picks
/// [`PeerSyncService::merge_recovery_log`] or
/// [`PeerSyncService::erase_and_adopt_recovery_key`]. Carries only the
/// export's public metadata — never vault material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryRestoreProbe {
    /// The restored key was adopted (secret store + live identity).
    Adopted {
        /// Exporting device id (16-hex) from the recovery file.
        source_device: String,
        /// RFC 3339 UTC export timestamp from the recovery file.
        created_at: String,
    },
    /// Local user data exists — the user must choose merge or erase.
    NeedsChoice {
        /// Exporting device id (16-hex) from the recovery file.
        source_device: String,
        /// RFC 3339 UTC export timestamp from the recovery file.
        created_at: String,
        /// Sealed events a merge would re-seal under the restored key.
        sealed_events: i64,
    },
}

fn recovery_err(err: VaultEnvelopeError) -> PeerSyncError {
    PeerSyncError(err.to_string())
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
    // Stored-kind mapping (see `SpaceStore::sync_event_row`): migration
    // 0008's CHECK constraint has no `sync_prefs`, so the singleton rides
    // the log as `collection` and is restored here on read.
    let stored_prefs_row =
        row.entity_kind == EntityKind::Collection.as_str() && row.entity_id == SYNC_PREFS_ENTITY_ID;
    Ok(SyncEvent {
        event_id: EntityId::parse(row.event_id.clone())
            .map_err(|err| PeerSyncError(format!("stored sync event id invalid: {err}")))?,
        entity_kind: (if stored_prefs_row {
            Some(EntityKind::SyncPrefs)
        } else {
            EntityKind::parse(&row.entity_kind)
        })
        .ok_or_else(|| {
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

/// This device's wall clock in Unix milliseconds. Saturating: a duration
/// beyond `u64::MAX` clamps to `u64::MAX`, and a clock before the epoch
/// reads `0` (never wraps).
fn current_wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// 24h drift bound (mobile `engine.rs` parity): a header stamp (user or AI
/// group) more than [`MAX_REMOTE_HLC_DRIFT_MS`] ahead of this device's wall
/// clock is rejected before any DB read/write, payload open, or
/// `observe_sync_clock` — a skewed peer can never poison the local sync
/// clock or the sealed log. Exactly at the bound is accepted; the
/// saturating addition keeps the limit from wrapping backwards for a
/// receiver clock near `u64::MAX`.
fn validate_remote_hlc_at(event: &SyncEvent, now_ms: u64) -> Result<(), String> {
    let limit = now_ms.saturating_add(MAX_REMOTE_HLC_DRIFT_MS);
    if event.hlc.wall_ms > limit || event.ai_hlc.is_some_and(|h| h.wall_ms > limit) {
        return Err("hlc too far in future".to_owned());
    }
    Ok(())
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

    /// This device's sync identity (owned snapshot; the live identity
    /// sits behind the store's lock so vault adoption can swap it).
    pub fn identity(&self) -> SyncIdentity {
        self.store.sync_identity()
    }

    /// This device's pairing payload (Phase B4b-1). Carries the real
    /// persisted X25519 device identity and the stable endpoint
    /// `node_id` derived from the persisted endpoint secret (ADR-0009
    /// §3), so one scan is enough for the peer to join this vault and
    /// dial this device directly (D11).
    pub fn local_pairing_payload(&self) -> Result<PairingPayload, PeerSyncError> {
        let identity = self.identity();
        let device_identity = identity.device_identity();
        Ok(PairingPayload::new(
            DEFAULT_DEVICE_LABEL,
            identity.device_id().clone(),
            &device_identity,
            identity.vault(),
            identity.node_id(),
            None,
        ))
    }

    /// QR rendering of this device's pairing code as SVG bytes
    /// (dark modules on a light field, or the caller's theme colors).
    /// `dark_hex`/`light_hex` accept `#rrggbb` or bare `rrggbb`.
    pub fn pairing_qr_svg(
        &self,
        dark_hex: &str,
        light_hex: &str,
    ) -> Result<Vec<u8>, PeerSyncError> {
        let (code, _fingerprint) = self.local_pairing_code()?;
        Self::qr_svg_for_code(&code, dark_hex, light_hex)
    }

    /// QR SVG bytes for an arbitrary pairing code (`ESSA2:`, or legacy `ESSA1:`).
    pub fn qr_svg_for_code(
        code: &str,
        dark_hex: &str,
        light_hex: &str,
    ) -> Result<Vec<u8>, PeerSyncError> {
        fn normalize(hex: &str) -> Result<String, PeerSyncError> {
            let bare = hex.trim().strip_prefix('#').unwrap_or_else(|| hex.trim());
            if bare.len() == 6 && bare.bytes().all(|b| b.is_ascii_hexdigit()) {
                Ok(format!("#{bare}"))
            } else {
                Err(PeerSyncError(format!(
                    "invalid QR color {hex:?}: expected #rrggbb"
                )))
            }
        }
        let dark = normalize(dark_hex)?;
        let light = normalize(light_hex)?;
        let qr = qrcode::QrCode::new(code.as_bytes())
            .map_err(|err| PeerSyncError(format!("pairing QR encode failed: {err}")))?;
        let svg = qr
            .render::<qrcode::render::svg::Color>()
            .dark_color(qrcode::render::svg::Color(&dark))
            .light_color(qrcode::render::svg::Color(&light))
            .build();
        Ok(svg.into_bytes())
    }

    /// `(pairing_code, fingerprint)` for this device — the copyable
    /// `ESSA2:...` string (compact binary, ADR-0091) and its human-comparable `abcd-ef01` fingerprint.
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

    /// `true` when this device holds any non-sample user data (a UUID
    /// capture row or any sealed sync event) — the ADR-0007 §4 gate for
    /// vault adoption. Seeded sample rows never count.
    async fn has_local_user_data(&self) -> Result<bool, PeerSyncError> {
        let captures = self
            .store
            .database()
            .list_captures(LOCAL_SOURCE_ID)
            .await
            .map_err(db_err)?;
        const LEGACY_SAMPLE_CAPTURE_UUID: &str = "0192f1a2-3b4c-4d5e-8f90-1234567890ab";
        if captures.iter().any(|capture| {
            EntityId::parse(&capture.capture_id).is_ok()
                && capture.capture_id != LEGACY_SAMPLE_CAPTURE_UUID
        }) {
            return Ok(true);
        }
        Ok(self.sealed_event_count().await? > 0)
    }

    /// Decode + validate a pasted pairing code for a pairing attempt:
    /// rejects this device's own code and undecodable public/vault
    /// material, returning the payload plus the decoded peer halves.
    /// Pure validation — no side effects, so merge/erase callers can
    /// validate BEFORE any destructive or vault-changing step.
    fn validate_pairing_code(
        &self,
        raw: &str,
    ) -> Result<(PairingPayload, Vec<u8>, VaultKey), PeerSyncError> {
        let payload = Self::decode_pairing_code(raw)?;
        if payload.device_id == *self.identity().device_id() {
            return Err(PeerSyncError(
                "this pairing code belongs to this device".to_owned(),
            ));
        }
        let public = payload
            .peer_public()
            .map_err(|err| PeerSyncError(format!("invalid pairing code: {err}")))?;
        let peer_vault = payload
            .vault()
            .map_err(|err| PeerSyncError(format!("invalid pairing code: {err}")))?;
        Ok((payload, public.to_vec(), peer_vault))
    }

    /// Register a validated peer in `paired_devices` (public halves
    /// only) and return its row.
    async fn register_peer(
        &self,
        payload: &PairingPayload,
        public: &[u8],
    ) -> Result<PairedDeviceRow, PeerSyncError> {
        self.store
            .database()
            .upsert_paired_device(
                payload.device_id.as_str(),
                &payload.label,
                public,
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

    /// Re-seal every `sync_events` payload from this device's current vault
    /// to `new_vault` (all-or-nothing, mirroring mobile's `rewrap_vault`):
    /// every payload is opened/resealed in memory first — one unopenable
    /// event aborts before any write, leaving the log and the vault
    /// untouched. Event ids, headers, and seq order are preserved, so peer
    /// cursors stay valid. Returns the number of resealed events (`0` when
    /// the target vault already matches).
    async fn reseal_log_under(&self, new_vault: &VaultKey) -> Result<usize, PeerSyncError> {
        let old_vault = self.identity().vault().clone();
        if new_vault.as_bytes() == old_vault.as_bytes() {
            return Ok(0);
        }
        let db = self.store.database();
        let rows = db.list_all_sync_events().await.map_err(db_err)?;
        let mut updates: Vec<(String, String)> = Vec::with_capacity(rows.len());
        for row in &rows {
            let event = event_from_log_row(row)?;
            let resealed = event.reseal(&old_vault, new_vault).map_err(|err| {
                PeerSyncError(format!(
                    "vault merge aborted — a sealed event could not be opened \
                     under this device's vault: {err}"
                ))
            })?;
            let payload_json = serde_json::to_string(&resealed.payload)
                .map_err(|err| PeerSyncError(format!("sealed payload encode failed: {err}")))?;
            updates.push((resealed.event_id.as_str().to_owned(), payload_json));
        }
        // One transaction: every payload swaps or none does.
        let mut tx = db.pool().begin().await.map_err(sql_err)?;
        db.update_sync_event_payloads_tx(&mut tx, &updates)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(sql_err)?;
        Ok(updates.len())
    }

    /// Decode a pasted pairing code (`ESSA2:...`, or legacy `ESSA1:...`) and register its emitter as a
    /// paired device (public key/node/server persisted). Vault rule
    /// (mobile ADR-0007 §4, desktop ADR-0009 §4, extended by ADR-0090):
    /// a code carrying a *different* vault key on a pristine device
    /// adopts the peer vault in place (device/transport keys preserved)
    /// before registering; when this device already has local user
    /// captures/events the attempt instead returns
    /// [`PairFromCodeOutcome::VaultConflict`] with no side effects, so
    /// the user can choose merge or erase. Pairing with this device's
    /// own code is rejected.
    pub async fn pair_from_pairing_code(
        &self,
        raw: &str,
    ) -> Result<PairFromCodeOutcome, PeerSyncError> {
        let (payload, public, peer_vault) = self.validate_pairing_code(raw)?;
        if peer_vault.as_bytes() != self.identity().vault().as_bytes() {
            if self.has_local_user_data().await? {
                return Ok(PairFromCodeOutcome::VaultConflict(VaultConflict {
                    label: payload.label.clone(),
                    device_id: payload.device_id.as_str().to_owned(),
                    fingerprint: payload.fingerprint(),
                }));
            }
            self.store.adopt_vault_key(peer_vault)?;
        }
        let row = self.register_peer(&payload, &public).await?;
        Ok(PairFromCodeOutcome::Paired(row))
    }

    /// ADR-0090 merge: re-seal every `sync_events` payload from this
    /// device's vault to the peer code's vault (all-or-nothing,
    /// mirroring mobile's `rewrap_vault`), adopt the peer vault
    /// (persisted to the secret store + live identity), and register
    /// the peer. A same-vault code simply registers the peer.
    pub async fn merge_and_pair_from_code(
        &self,
        raw: &str,
    ) -> Result<PairedDeviceRow, PeerSyncError> {
        let (payload, public, peer_vault) = self.validate_pairing_code(raw)?;
        if peer_vault.as_bytes() != self.identity().vault().as_bytes() {
            self.reseal_log_under(&peer_vault).await?;
            // Persist + swap the live identity only once the log opens
            // under the peer vault (adopt saves to the secret store
            // before swapping, so a save failure keeps the old vault).
            self.store.adopt_vault_key(peer_vault)?;
        }
        self.register_peer(&payload, &public).await
    }

    /// ADR-0090 erase: wipe the local workspace (rows, sealed log,
    /// cursors, and prior pairings — the desktop mirror of mobile's
    /// delete-DB erase), adopt the peer code's vault, and register
    /// the peer. The code is validated before anything destructive;
    /// local-only data is lost by design (the UI arms this behind a
    /// two-step confirm). Seeded samples never resurrect.
    pub async fn erase_and_pair_from_code(
        &self,
        raw: &str,
    ) -> Result<PairedDeviceRow, PeerSyncError> {
        let (payload, public, peer_vault) = self.validate_pairing_code(raw)?;
        self.store
            .clear_workspace_and_pairings()
            .await
            .map_err(db_err)?;
        self.store.adopt_vault_key(peer_vault)?;
        self.register_peer(&payload, &public).await
    }

    // -- ADR-0110 (mobile) vault-key recovery & rotation ------------------
    //
    // The ESSAKEY1 envelope codec lives in `essencia-core::vault_envelope`
    // (shared golden vectors, desktop parity per D12). These methods own the
    // desktop policy around it: where the sealed text goes (user-chosen file,
    // never `backup.json`), what adoption does to this workspace, and the
    // honest rotation caveat. A wrong passphrase, a tampered file, and a
    // malformed file all surface as the core's single `Invalid` text — the
    // UI never learns which happened (no oracle).

    /// Open an ESSAKEY1 recovery envelope (Argon2id KDF — CPU-heavy, so off
    /// the async workers via `spawn_blocking`). The recovered key stays inside
    /// this layer: callers use the higher-level methods below, and the key
    /// never crosses into `app`/`ui` messages.
    async fn open_recovery_blocking(
        envelope: &str,
        passphrase: &str,
    ) -> Result<RecoveredVault, PeerSyncError> {
        let envelope = envelope.to_owned();
        let passphrase = Zeroizing::new(passphrase.to_owned());
        tokio::task::spawn_blocking(move || open_vault_recovery(&envelope, &passphrase))
            .await
            .map_err(|err| PeerSyncError(format!("recovery open task failed: {err}")))?
            .map_err(recovery_err)
    }

    /// ADR-0110 export step 1: seal this device's vault key under
    /// `passphrase` into one ESSAKEY1 envelope text. The core enforces the
    /// floor (≥12 characters, ≥60 estimated bits) and fresh salt/nonce per
    /// export; the passphrase is never logged or persisted here. The caller
    /// decides where the text goes — never `backup.json` (invariant 1).
    pub async fn seal_recovery_envelope(&self, passphrase: &str) -> Result<String, PeerSyncError> {
        let identity = self.identity();
        let vault = identity.vault().clone();
        let device_id = identity.device_id().clone();
        let passphrase = Zeroizing::new(passphrase.to_owned());
        tokio::task::spawn_blocking(move || seal_vault_recovery(&vault, &passphrase, &device_id))
            .await
            .map_err(|err| PeerSyncError(format!("recovery seal task failed: {err}")))?
            .map_err(recovery_err)
    }

    /// ADR-0110 export end-to-end: seal the current vault key, then write the
    /// envelope to the user-chosen `path` (native save dialog). One
    /// `.essencia-key` file — nothing else ships (no sidecar), and the
    /// envelope never joins the backup folder (invariant 1).
    pub async fn export_recovery_key(
        &self,
        passphrase: &str,
        path: &str,
    ) -> Result<String, PeerSyncError> {
        let envelope = self.seal_recovery_envelope(passphrase).await?;
        tokio::fs::write(path, envelope.as_bytes())
            .await
            .map_err(|err| PeerSyncError(format!("recovery file write failed: {err}")))?;
        Ok(format!("wrote .essencia-key to {path}"))
    }

    /// ADR-0110 restore, first step: open the envelope and adopt the restored
    /// key on a pristine workspace. A workspace holding local user data is
    /// never silently overwritten (invariant 5) — the probe returns
    /// [`RecoveryRestoreProbe::NeedsChoice`] and the user picks
    /// [`Self::merge_recovery_log`] (re-seal this log under the restored key)
    /// or [`Self::erase_and_adopt_recovery_key`] (wipe, then adopt).
    pub async fn restore_recovery_key(
        &self,
        envelope: &str,
        passphrase: &str,
    ) -> Result<RecoveryRestoreProbe, PeerSyncError> {
        let recovered = Self::open_recovery_blocking(envelope, passphrase).await?;
        let source_device = recovered.device_id.as_str().to_owned();
        let created_at = recovered.created_at.clone();
        if self.has_local_user_data().await? {
            return Ok(RecoveryRestoreProbe::NeedsChoice {
                source_device,
                created_at,
                sealed_events: self.sealed_event_count().await?,
            });
        }
        self.store.adopt_vault_key(recovered.vault_key)?;
        Ok(RecoveryRestoreProbe::Adopted {
            source_device,
            created_at,
        })
    }

    /// ADR-0110 restore choice (merge): re-seal every `sync_events` payload
    /// under the restored key (all-or-nothing — the same atomic path as the
    /// ADR-0090 merge), adopt it, and keep every local record. Returns the
    /// number of resealed events.
    pub async fn merge_recovery_log(
        &self,
        envelope: &str,
        passphrase: &str,
    ) -> Result<usize, PeerSyncError> {
        let recovered = Self::open_recovery_blocking(envelope, passphrase).await?;
        let resealed = self.reseal_log_under(&recovered.vault_key).await?;
        self.store.adopt_vault_key(recovered.vault_key)?;
        Ok(resealed)
    }

    /// ADR-0110 restore choice (erase): validate the envelope first (a wrong
    /// passphrase aborts before anything destructive), wipe the local
    /// workspace + pairings (desktop mirror of the ADR-0090 erase), then adopt
    /// the restored key.
    pub async fn erase_and_adopt_recovery_key(
        &self,
        envelope: &str,
        passphrase: &str,
    ) -> Result<(), PeerSyncError> {
        let recovered = Self::open_recovery_blocking(envelope, passphrase).await?;
        self.store
            .clear_workspace_and_pairings()
            .await
            .map_err(db_err)?;
        self.store.adopt_vault_key(recovered.vault_key)?;
        Ok(())
    }

    /// ADR-0110 rotation: issue a fresh 32-byte vault key, atomically re-seal
    /// the whole `sync_events` log under it, persist it through the secret
    /// store (the OS keyring in production boots), and clear
    /// `paired_devices` — peers pair under the old key, so they must re-pair
    /// through the new pairing code. Honest caveat (invariant 3, surfaced by
    /// the UI before confirmation): events sealed earlier remain readable
    /// under the old key — rotation limits future exposure, it does not
    /// retroactively protect old events. Returns the resealed event count.
    pub async fn rotate_vault_key(&self) -> Result<usize, PeerSyncError> {
        let new_key = VaultKey::generate();
        let resealed = self.reseal_log_under(&new_key).await?;
        self.store.adopt_vault_key(new_key)?;
        self.store
            .database()
            .clear_all_paired_devices()
            .await
            .map_err(db_err)?;
        Ok(resealed)
    }

    /// The vault-synced sync preferences (defaults `true`/`true` until a
    /// prefs write lands locally or arrives from a peer).
    pub async fn load_sync_prefs(&self) -> Result<SyncPrefs, PeerSyncError> {
        self.store
            .load_sync_prefs()
            .await
            .map_err(|err| PeerSyncError(err.to_string()))
    }

    /// Stamp, persist, and seal-log new sync preferences (one transaction
    /// in the store; the event rides the next sync session).
    pub async fn save_sync_prefs(
        &self,
        sync_images: bool,
        sync_audio: bool,
        allow_relay: bool,
    ) -> Result<SyncPrefs, PeerSyncError> {
        self.store
            .save_sync_prefs(sync_images, sync_audio, allow_relay)
            .await
            .map_err(|err| PeerSyncError(err.to_string()))
    }

    /// Sealed sync events currently in the local log.
    pub async fn sealed_event_count(&self) -> Result<i64, PeerSyncError> {
        self.store
            .database()
            .count_sync_events()
            .await
            .map_err(db_err)
    }

    /// Full panel snapshot for Settings -> Peer Sync (D11 + B4b-2 QR).
    pub async fn load_info(&self) -> Result<PeerSyncInfo, PeerSyncError> {
        let (pairing_code, fingerprint) = self.local_pairing_code()?;
        let pairing_qr_svg = self.pairing_qr_svg(PAIRING_QR_DARK_HEX, PAIRING_QR_LIGHT_HEX)?;
        // The probe shells out to `ip` (non-privileged); keep it off the
        // async workers via `spawn_blocking`.
        let lan_firewall = tokio::task::spawn_blocking(probe_lan_firewall)
            .await
            .unwrap_or_else(|err| {
                LanFirewallProbe::unknown(format!("LAN firewall probe failed: {err}"))
            });
        let prefs = self
            .store
            .load_sync_prefs()
            .await
            .map_err(|err| PeerSyncError(err.to_string()))?;
        Ok(PeerSyncInfo {
            device_id: self.identity().device_id().as_str().to_owned(),
            fingerprint,
            pairing_code,
            paired_devices: self.list_paired().await?,
            sealed_event_count: self.sealed_event_count().await?,
            node_id: self.identity().node_id(),
            pairing_qr_svg,
            lan_firewall,
            sync_images: prefs.sync_images,
            sync_audio: prefs.sync_audio,
            allow_relay: prefs.allow_relay,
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
        // 24h drift bound first (mobile engine parity): a far-future header
        // stamp is rejected before any DB read/write, payload open, or
        // `observe_sync_clock`.
        validate_remote_hlc_at(event, current_wall_ms())?;
        let identity = self.store.sync_identity();
        let vault = identity.vault();
        let incoming_user = SyncStamp {
            hlc: event.hlc,
            device: event.device_id.clone(),
            deleted: event.op == Op::Delete,
        };
        // Header wins for the AI stamp too — except the legacy case: a ZERO
        // ai_hlc means "never enriched" and must normalize to the reserved
        // legacy stamp, or copies of one capture carry different
        // `(ZERO, author)` stamps that never compare equal and `ai_wins`
        // oscillates across sessions (`DeviceId::legacy()` sorts lowest).
        // Mirrors mobile `engine.rs` so both devices agree on AI ownership.
        let incoming_ai = match event.ai_hlc {
            Some(hlc) if hlc != Hlc::ZERO => AiStamp {
                hlc,
                device: event
                    .ai_device
                    .clone()
                    .unwrap_or_else(|| event.device_id.clone()),
            },
            _ => AiStamp::legacy(),
        };
        let db = self.store.database();
        // SyncPrefs singleton: no entity table backs it — the stamp lives
        // in `vault_meta` (`sync.prefs.*`), so it merges before the generic
        // stamp read. HLC LWW via `should_apply`, exactly like mobile.
        if event.entity_kind == EntityKind::SyncPrefs {
            if event.entity_id != SYNC_PREFS_ENTITY_ID {
                return Err(format!(
                    "sync-prefs payload id '{}' does not match the singleton '{}'",
                    event.entity_id, SYNC_PREFS_ENTITY_ID
                ));
            }
            let payload: SyncPrefs = event
                .open(vault)
                .map_err(|err| format!("sync-prefs payload invalid: {err}"))?;
            let user_stamp = SyncStamp {
                deleted: incoming_user.deleted || payload.stamp.deleted,
                ..incoming_user
            };
            let has_local = db
                .get_vault_meta(SYNC_PREFS_HLC_KEY)
                .await
                .map_err(|err| err.to_string())?
                .is_some()
                || db
                    .get_vault_meta(SYNC_PREFS_JSON_KEY)
                    .await
                    .map_err(|err| err.to_string())?
                    .is_some();
            let local_stamp = if has_local {
                Some(
                    self.store
                        .load_sync_prefs()
                        .await
                        .map_err(|err| err.to_string())?
                        .stamp,
                )
            } else {
                None
            };
            let user_wins = should_apply(local_stamp.as_ref(), &user_stamp);
            let mut tx = db.pool().begin().await.map_err(|err| err.to_string())?;
            if user_wins {
                let stored = SyncPrefs {
                    sync_images: payload.sync_images,
                    sync_audio: payload.sync_audio,
                    allow_relay: payload.allow_relay,
                    stamp: user_stamp,
                };
                self.store
                    .set_sync_prefs_tx(&mut tx, &stored)
                    .await
                    .map_err(|err| err.to_string())?;
            }
            self.commit_stamp_and_log(&mut tx, event, None).await?;
            tx.commit().await.map_err(|err| err.to_string())?;
            return Ok(if user_wins {
                ApplyStep::Applied
            } else {
                ApplyStep::Stale
            });
        }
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
            // Pre-tx validation (mobile engine parity): decode and verify the
            // sealed payload — including the header/payload id match — BEFORE
            // opening a transaction or consulting `user_wins`, so a malformed
            // or stale event is rejected without writing a stamp or a log row.
            enum NonCapturePayload {
                Task(Task),
                SpaceEvent(SpaceEvent),
                Collection(Collection),
            }
            let payload = match event.entity_kind {
                EntityKind::Task => NonCapturePayload::Task(
                    event
                        .open(vault)
                        .map_err(|err| format!("task payload invalid: {err}"))?,
                ),
                EntityKind::SpaceEvent => NonCapturePayload::SpaceEvent(
                    event
                        .open(vault)
                        .map_err(|err| format!("space-event payload invalid: {err}"))?,
                ),
                EntityKind::Collection => NonCapturePayload::Collection(
                    event
                        .open(vault)
                        .map_err(|err| format!("collection payload invalid: {err}"))?,
                ),
                EntityKind::Capture | EntityKind::SyncPrefs => {
                    unreachable!("handled above")
                }
            };
            let (kind_label, payload_id) = match &payload {
                NonCapturePayload::Task(task) => ("task", &task.id),
                NonCapturePayload::SpaceEvent(space_event) => ("space-event", &space_event.id),
                NonCapturePayload::Collection(collection) => ("collection", &collection.id),
            };
            if payload_id.as_str() != event.entity_id {
                return Err(format!(
                    "{kind_label} payload id '{}' does not match event entity '{}'",
                    payload_id.as_str(),
                    event.entity_id
                ));
            }
            let user_wins = should_apply(local_stamp(local.as_ref()).as_ref(), &incoming_user);
            let mut tx = db.pool().begin().await.map_err(|err| err.to_string())?;
            if user_wins {
                match payload {
                    NonCapturePayload::Task(payload) => {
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
                    NonCapturePayload::SpaceEvent(payload) => {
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
                    NonCapturePayload::Collection(payload) => {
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

    /// Blob phase plan for one session, recomputed from the post-batch
    /// local capture rows: hashes present in the blob store are offered
    /// (streamed from disk), hashes referenced by captures but missing
    /// locally are wanted — `image_asset` only when `SyncPrefs.sync_images`
    /// is on, `audio_asset` only when `sync_audio` is on (mirroring
    /// mobile's `dynamic_blob_exchange`). Trashed captures count too, so
    /// a restore never has to wait for a later sync.
    pub async fn compute_blob_exchange(&self) -> Result<BlobExchange, PeerSyncError> {
        let prefs = self
            .store
            .load_sync_prefs()
            .await
            .map_err(|err| PeerSyncError(err.to_string()))?;
        let db = self.store.database();
        let mut captures = db.list_captures(LOCAL_SOURCE_ID).await.map_err(db_err)?;
        captures.extend(
            db.list_trashed_captures(LOCAL_SOURCE_ID)
                .await
                .map_err(db_err)?,
        );
        let mut hashes: Vec<String> = Vec::new();
        for capture in &captures {
            let mut consider = |asset: &Option<String>| {
                if let Some(hash) = asset.as_deref()
                    && crate::services::blobs::is_blob_hash(hash)
                    && !hashes.iter().any(|seen| seen == hash)
                {
                    hashes.push(hash.to_owned());
                }
            };
            if prefs.sync_audio {
                consider(&capture.audio_asset);
            }
            if prefs.sync_images {
                consider(&capture.image_asset);
            }
        }
        let mut offer = Vec::new();
        let mut wanted = Vec::new();
        for hash in hashes {
            match self.store.blob_store().resolve_local_path(&hash) {
                Some(path) => {
                    let size = std::fs::metadata(&path)
                        .map_err(|err| PeerSyncError(format!("blob stat failed: {err}")))?
                        .len();
                    offer.push(BlobOffer::file(hash, path, size));
                }
                None => wanted.push(hash),
            }
        }
        Ok(BlobExchange {
            offer,
            wanted,
            blob_dir: None,
        })
    }

    /// Binds a LAN-discoverable endpoint from this device's persisted
    /// endpoint secret (stable `node_id`), registering + browsing
    /// `_essencia-sync._tcp.local.` (Layer-4 transport). Honors the
    /// opt-in `SyncPrefs.allow_relay`: when on, the endpoint binds the
    /// `presets::N0` relay preset (still mDNS-attached); when off it
    /// stays LAN-only `presets::Minimal`. Both the LAN listener and
    /// `sync_peers_now` bind through here, so both honor the toggle.
    /// Keep the returned discovery alive for the session; drop it to stop.
    pub async fn bind_lan_endpoint(
        &self,
    ) -> Result<(PeerEndpoint, LanDiscovery), PeerTransportError> {
        let allow_relay = self
            .store
            .load_sync_prefs()
            .await
            .map(|prefs| prefs.allow_relay)
            .unwrap_or(false);
        self.bind_lan_endpoint_with_relay(allow_relay).await
    }

    /// Binds a LAN-discoverable endpoint with an explicit relay flag
    /// (see [`Self::bind_lan_endpoint`]).
    pub async fn bind_lan_endpoint_with_relay(
        &self,
        allow_relay: bool,
    ) -> Result<(PeerEndpoint, LanDiscovery), PeerTransportError> {
        let identity = self.identity();
        crate::integrations::peer_transport::bind_lan_endpoint_with_relay(
            identity.device_id(),
            identity.iroh_secret_key(),
            allow_relay,
        )
        .await
    }

    /// Dials a paired peer by its `node_id` and runs one full symmetric
    /// sync + blob session (Layer-4 transport driving this service).
    pub async fn sync_with_peer_endpoint(
        &self,
        endpoint: &PeerEndpoint,
        peer_node_id: &str,
    ) -> Result<SessionStats, PeerTransportError> {
        let peer = crate::integrations::peer_transport::parse_endpoint_id(peer_node_id)?;
        crate::integrations::peer_transport::dial_and_sync(endpoint, peer, self).await
    }

    /// Waits for one inbound peer connection on `endpoint` and runs one
    /// full symmetric sync + blob session (the listen counterpart of
    /// [`Self::sync_with_peer_endpoint`]).
    pub async fn serve_peer_once(
        &self,
        endpoint: &PeerEndpoint,
    ) -> Result<SessionStats, PeerTransportError> {
        crate::integrations::peer_transport::accept_and_sync(endpoint, self).await
    }

    /// Persists a vault-authenticated, user-accepted pair request into
    /// `paired_devices` (device id, label, decoded X25519 public bytes,
    /// node id). Runs BEFORE the `accepted: true` reply is written
    /// (see `PairRequestHandler::on_pair_accepted`), so the phone's
    /// immediate follow-up sync session authenticates against the
    /// persisted row. Rejects own-device and malformed public keys.
    pub async fn accept_incoming_pair_request(
        &self,
        request: &IncomingPairRequest,
    ) -> Result<PairedDeviceRow, PeerSyncError> {
        if request.device_id == *self.identity().device_id() {
            return Err(PeerSyncError(
                "pair request belongs to this device".to_owned(),
            ));
        }
        let public =
            crate::integrations::peer_transport::decode_public_key(&request.public_key_b64)
                .ok_or_else(|| {
                    PeerSyncError("pair request public key is not valid base64".to_owned())
                })?;
        if public.len() != 32 {
            return Err(PeerSyncError(
                "pair request public key must be 32 bytes".to_owned(),
            ));
        }
        self.store
            .database()
            .upsert_paired_device(
                request.device_id.as_str(),
                &request.label,
                &public,
                Some(&request.node_id),
                None,
            )
            .await
            .map_err(db_err)?;
        Ok(PairedDeviceRow {
            device_id: request.device_id.as_str().to_owned(),
            label: request.label.clone(),
            node_id: Some(request.node_id.clone()),
            server_url: None,
        })
    }

    /// Waits for one inbound connection on the dual-ALPN endpoint
    /// (Layer-4 transport): a sync session, or a vault-authenticated
    /// pair request decided through `handler`. The LAN listener loops
    /// on this so an accepted pair is followed immediately by sync.
    pub async fn serve_next_connection<H: PairRequestHandler>(
        &self,
        endpoint: &PeerEndpoint,
        handler: &H,
        notify_os: bool,
    ) -> Result<AcceptedOutcome, PeerTransportError> {
        crate::integrations::peer_transport::accept_next(endpoint, self, handler, notify_os).await
    }

    /// Phone-side counterpart (Slice 1 interop + tests): dials the
    /// peer on `essencia-pair/v1` with this device's sealed pair
    /// request and waits for the decision. The payload carries this
    /// device's own id/label/X25519 public key and the endpoint's own
    /// id as `node_id` (the serving side rejects mismatches).
    pub async fn request_pairing(
        &self,
        endpoint: &PeerEndpoint,
        peer_node_id: &str,
        label: &str,
    ) -> Result<bool, PeerTransportError> {
        let identity = self.identity();
        // The claimed node id must be the dialing endpoint's own id
        // (the serving side compares it to the QUIC `remote_id`).
        let payload = essencia_transport::PairRequestPayload {
            device_id: identity.device_id().clone(),
            label: label.to_owned(),
            public_key_b64: identity.device_identity().public_base64(),
            node_id: endpoint.id().to_string(),
        };
        let peer = crate::integrations::peer_transport::parse_endpoint_id(peer_node_id)?;
        crate::integrations::peer_transport::send_pair_request(
            endpoint,
            peer,
            &payload,
            identity.vault(),
        )
        .await
    }

    /// Non-privileged LAN firewall probe (Layer 4; blocking — callers on
    /// async runtimes should `spawn_blocking` this).
    pub fn probe_lan_firewall(&self) -> LanFirewallProbe {
        probe_lan_firewall()
    }

    /// Apply the LAN firewall rule for `cidr` via direct-argv `pkexec`
    /// (Layer 4; blocking). The CIDR is re-validated in Layer 4.
    pub fn apply_lan_firewall(&self, kind: LanFirewallKind, cidr: &str) -> Result<String, String> {
        apply_lan_firewall(kind, cidr)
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

fn transport_err(err: PeerSyncError) -> PeerTransportError {
    PeerTransportError(err.0)
}

/// Layer-4 transport backend: the session driver in
/// `integrations::peer_transport` pages/applies/acks/blobs through this
/// service without the transport ever seeing SQL or plaintext.
impl PeerSyncBackend for PeerSyncService {
    fn device_id(&self) -> DeviceId {
        self.identity().device_id().clone()
    }

    fn pair_vault(&self) -> crate::services::core::crypto::VaultKey {
        self.identity().vault().clone()
    }

    async fn paired_node_id(&self, peer: &DeviceId) -> Option<String> {
        let paired = self.list_paired().await.ok()?;
        paired
            .into_iter()
            .find(|row| row.device_id == peer.as_str())
            .and_then(|row| row.node_id)
    }

    async fn export_events(
        &self,
        peer: &DeviceId,
        after_seq: i64,
        limit: i64,
    ) -> Result<Vec<SyncEvent>, PeerTransportError> {
        self.export_batch(after_seq, Some(peer.as_str()), limit)
            .await
            .map_err(transport_err)
    }

    async fn apply_events(
        &self,
        events: &[SyncEvent],
    ) -> Result<InboundApplyStats, PeerTransportError> {
        let outcome = self.apply_peer_batch(events).await.map_err(transport_err)?;
        Ok(InboundApplyStats {
            applied: outcome.applied,
            duplicate: 0,
            stale: outcome.stale,
            failed: outcome.rejected,
        })
    }

    async fn ack_event(
        &self,
        peer: &DeviceId,
        last_event_id: &str,
    ) -> Result<bool, PeerTransportError> {
        self.ack(peer.as_str(), last_event_id)
            .await
            .map_err(transport_err)
    }

    async fn cursor_for(&self, peer: &DeviceId) -> Result<i64, PeerTransportError> {
        self.cursor(peer.as_str()).await.map_err(transport_err)
    }

    async fn blob_exchange(&self) -> Result<BlobExchange, PeerTransportError> {
        self.compute_blob_exchange().await.map_err(transport_err)
    }

    async fn store_blobs(&self, blobs: Vec<(String, Vec<u8>)>) -> Result<(), PeerTransportError> {
        for (hash, bytes) in blobs {
            let stored = self
                .store
                .blob_store()
                .put_bytes(&bytes)
                .map_err(|err| PeerTransportError(format!("received blob rejected: {err}")))?;
            if stored != hash {
                return Err(PeerTransportError(
                    "received blob does not match its content hash".to_owned(),
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "peer_sync_tests.rs"]
mod tests;
