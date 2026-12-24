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
use crate::services::core::ids::{DeviceId, EntityId};
use crate::services::core::pairing::PairingPayload;
use crate::services::core::sync::{EntityKind, Op, SyncEvent, should_apply};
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
    /// the peer. Every payload is opened/resealed in memory first:
    /// one unopenable event aborts before any write, leaving the log,
    /// the vault, and the pairing untouched. Event ids, headers, and
    /// seq order are preserved, so peer cursors stay valid; plaintext
    /// entity rows need no migration. A same-vault code simply
    /// registers the peer.
    pub async fn merge_and_pair_from_code(
        &self,
        raw: &str,
    ) -> Result<PairedDeviceRow, PeerSyncError> {
        let (payload, public, peer_vault) = self.validate_pairing_code(raw)?;
        let old_vault = self.identity().vault().clone();
        if peer_vault.as_bytes() != old_vault.as_bytes() {
            let db = self.store.database();
            let rows = db.list_all_sync_events().await.map_err(db_err)?;
            let mut updates: Vec<(String, String)> = Vec::with_capacity(rows.len());
            for row in &rows {
                let event = event_from_log_row(row)?;
                let resealed = event.reseal(&old_vault, &peer_vault).map_err(|err| {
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
                    EntityKind::Capture | EntityKind::SyncPrefs => {
                        unreachable!("handled above")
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
mod tests {
    use super::*;
    use crate::integrations::peer_sync::MemorySyncSecretStore;
    use crate::services::core::domain::{CaptureKind, TaskStatus};
    use crate::services::store::StoreOpenMode;
    use crate::services::{CaptureRecord, DEFAULT_AI_STATUS};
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
        // Keep the two enrichments in distinct wall-clock milliseconds:
        // the AI-stamp merge is a strict `>`, so stamps landing in the
        // same millisecond tie and the incoming enrichment is stale
        // (observed on the fast CI runner, 2026-12-24 run 51642826346).
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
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
    async fn zero_ai_hlc_normalizes_to_legacy_and_never_outranks_local() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let capture_id = EntityId::new();
        let (a, b) = pair_of(&vault).await;
        let capture = sample_capture(&capture_id, "Title", "body");
        // A never-enriched capture carries the reserved legacy AI stamp, and
        // mobile always populates the header from it — so `ai_hlc` arrives as
        // `Some(Hlc::ZERO)`, never `None`.
        assert_eq!(capture.ai_stamp.hlc, Hlc::ZERO);
        // Author the capture locally on A so the export carries A's own real
        // device id (the vault-only seed above signs as the reserved legacy
        // device, which would make both branches of the match identical).
        let record = CaptureRecord {
            id: capture_id.as_str().to_owned(),
            kind: crate::services::ServiceCaptureKind::Note,
            title: "Title".to_owned(),
            summary: "body".to_owned(),
            body: String::new(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            audio_path: None,
            transcript: None,
            ai_status: DEFAULT_AI_STATUS.to_owned(),
            ai_discarded_image: false,
            tags: Vec::new(),
            links: Vec::new(),
            collection_ids: Vec::new(),
            related_ids: Vec::new(),
            created_label: String::new(),
            created_at: None,
            deleted_at: None,
        };
        a.store
            .save_capture(LOCAL_SOURCE_ID, &record)
            .await
            .expect("save capture on A");
        let a_events = export_all(&a, &b.device).await;
        assert!(!a_events.is_empty(), "A exports the never-enriched capture");
        assert_eq!(a_events[0].ai_hlc, Some(Hlc::ZERO));
        assert_eq!(a_events[0].device_id.as_str(), "a1a2a3a4a5a6a7a8");
        // B has never seen the capture, so this lands as an insert and takes
        // the incoming AI stamp verbatim.
        b.service.apply_peer_batch(&a_events).await.unwrap();
        // Before normalization this compared `AiStamp { ZERO, author }` >
        // `AiStamp { ZERO, legacy }` (the legacy device id sorts lowest), so
        // the incoming stamp "won" and the row recorded the *author* as the
        // AI origin. Normalized, it must resolve to the reserved legacy stamp.
        let stamp = stamp_of(b.store.as_ref(), "capture", capture_id.as_str())
            .await
            .expect("capture stamp");
        let legacy_device = DeviceId::legacy().as_str().to_owned();
        assert_eq!(
            stamp.ai_origin_device.as_deref(),
            Some(legacy_device.as_str()),
            "a ZERO ai_hlc must normalize to the legacy AI stamp, not the author: {stamp:?}"
        );
        let zero_hlc = Hlc::ZERO.encode();
        assert_eq!(
            stamp.ai_hlc.as_deref(),
            Some(zero_hlc.as_str()),
            "the normalized AI stamp shares the legacy epoch encoding"
        );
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
        let vault_a = a.service.identity().vault().clone();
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
        let delete_event = SyncEvent::capture_upsert(&vault_a, &emptied).unwrap();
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

        // Local code: stable across loads, ESSA2-prefixed (compact v2; v1 still decodes), 8-hex fingerprint.
        let (code, fingerprint) = a.service.local_pairing_code().unwrap();
        let (code2, fingerprint2) = a.service.local_pairing_code().unwrap();
        assert_eq!(code, code2, "pairing code is stable for one identity");
        assert_eq!(fingerprint, fingerprint2);
        assert!(code.starts_with("ESSA2:"));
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
        let PairFromCodeOutcome::Paired(row) =
            b.service.pair_from_pairing_code(&code).await.unwrap()
        else {
            panic!("same-vault pairing must register the peer");
        };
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
        let PairFromCodeOutcome::Paired(row) =
            b.service.pair_from_pairing_code(&crafted).await.unwrap()
        else {
            panic!("crafted same-vault pairing must register the peer");
        };
        assert_eq!(row.label, "Pixel 8");
        assert_eq!(row.node_id.as_deref(), Some("node-xyz"));
        assert_eq!(row.server_url.as_deref(), Some("https://sync.example.com"));
        let paired = b.service.list_paired().await.unwrap();
        assert!(paired.iter().any(|p| p.device_id == row.device_id));

        // load_info aggregates identity, code, paired list, and event count.
        let info = b.service.load_info().await.unwrap();
        assert_eq!(info.device_id, b.device);
        assert!(info.pairing_code.starts_with("ESSA2:"));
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
    async fn inbound_apply_keeps_local_rows_quietly_local() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let (a, b) = pair_of(&vault).await;
        let capture_id = EntityId::new();
        let capture_id_str = capture_id.as_str().to_owned();
        let seed = SyncEvent::capture_upsert(&vault, &sample_capture(&capture_id, "Title", "body"))
            .unwrap();
        a.service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        b.service.apply_peer_batch(&[seed]).await.unwrap();
        let sync_state: String =
            sqlx::query_scalar("SELECT sync_state FROM captures WHERE capture_id = ?")
                .bind(&capture_id_str)
                .fetch_one(b.store.database().pool())
                .await
                .unwrap();
        assert_eq!(
            sync_state,
            crate::database::SYNC_STATE_LOCAL_ONLY,
            "peer applies stay quiet locally"
        );
    }

    #[tokio::test]
    async fn pairing_payload_carries_persisted_node_id_and_real_x25519() {
        use crate::services::core::crypto::DeviceIdentity;

        let vault = crate::services::core::crypto::VaultKey::generate();
        let (a, _b) = pair_of(&vault).await;
        let payload = a.service.local_pairing_payload().unwrap();
        let identity = a.service.identity();
        assert!(payload.node_id.is_some());
        assert_eq!(payload.node_id, identity.node_id());
        assert_eq!(
            payload.peer_public().unwrap(),
            identity.device_identity().public_bytes(),
            "payload carries the real persisted X25519 public key"
        );
        assert_ne!(
            payload.peer_public().unwrap(),
            DeviceIdentity::from_secret(*vault.as_bytes()).public_bytes(),
            "X25519 identity is persisted per device, not derived from the vault"
        );
    }

    #[tokio::test]
    async fn pairing_qr_svg_emits_valid_svg_with_theme_colors() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let (a, _b) = pair_of(&vault).await;
        let svg = a.service.pairing_qr_svg("#111111", "#ffffff").unwrap();
        let text = String::from_utf8(svg).unwrap();
        assert!(text.starts_with("<?xml"), "svg prolog: {text:.40}");
        assert!(text.contains("<svg"));
        assert!(text.contains("#111111"), "dark color used: {text:.120}");
        assert!(text.contains("#ffffff"), "light color used");
        // Bare rrggbb (no '#') is accepted too.
        assert!(a.service.pairing_qr_svg("000000", "eeeeee").is_ok());
        // Garbage colors are honest errors, never panics.
        assert!(a.service.pairing_qr_svg("#gggggg", "#ffffff").is_err());
        assert!(a.service.pairing_qr_svg("red", "#ffffff").is_err());
    }

    fn peer_of(store: Arc<SpaceStore>) -> Peer {
        Peer {
            device: store.sync_identity().device_id().as_str().to_owned(),
            service: PeerSyncService::new(Arc::clone(&store)),
            store,
        }
    }

    #[tokio::test]
    async fn vault_mismatch_adopts_peer_vault_on_pristine_device() {
        let vault_a = crate::services::core::crypto::VaultKey::generate();
        let vault_b = crate::services::core::crypto::VaultKey::generate();
        let a = peer_of(open_store(test_identity("a1a2a3a4a5a6a7a8", &vault_a)).await);
        let b = peer_of(open_store(test_identity("b1b2b3b4b5b6b7b8", &vault_b)).await);
        let node_before = b.service.identity().node_id();
        let code = a.service.local_pairing_code().unwrap().0;

        // B has only seeded samples: adoption is allowed (ADR-0007 §4).
        let PairFromCodeOutcome::Paired(row) =
            b.service.pair_from_pairing_code(&code).await.unwrap()
        else {
            panic!("empty-device adoption must register the peer");
        };
        assert_eq!(row.device_id, a.device);
        assert_eq!(
            b.service.identity().vault().as_bytes(),
            vault_a.as_bytes(),
            "peer vault adopted in place"
        );
        assert_eq!(
            b.service.identity().node_id(),
            node_before,
            "device endpoint identity survives adoption"
        );
        assert_eq!(
            b.service
                .local_pairing_payload()
                .unwrap()
                .vault()
                .unwrap()
                .as_bytes(),
            vault_a.as_bytes()
        );
    }

    #[tokio::test]
    async fn vault_mismatch_with_user_data_reports_conflict() {
        let vault_a = crate::services::core::crypto::VaultKey::generate();
        let vault_c = crate::services::core::crypto::VaultKey::generate();
        let a = peer_of(open_store(test_identity("a1a2a3a4a5a6a7a8", &vault_a)).await);
        let c = peer_of(open_store(test_identity("c1c2c3c4c5c6c7c8", &vault_c)).await);
        // C holds a real (UUID) user capture + sealed sync event.
        let capture_id = EntityId::new();
        let seed =
            SyncEvent::capture_upsert(&vault_c, &sample_capture(&capture_id, "Mine", "body"))
                .unwrap();
        c.service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        let (code, fingerprint) = a.service.local_pairing_code().unwrap();

        // Both sides hold data: a typed conflict, no side effects.
        let outcome = c.service.pair_from_pairing_code(&code).await.unwrap();
        assert_eq!(
            outcome,
            PairFromCodeOutcome::VaultConflict(VaultConflict {
                label: DEFAULT_DEVICE_LABEL.to_owned(),
                device_id: a.device.clone(),
                fingerprint,
            })
        );
        assert_eq!(c.service.identity().vault().as_bytes(), vault_c.as_bytes());
        assert!(c.service.list_paired().await.unwrap().is_empty());
    }

    /// ADR-0090 merge fixture: desktop C (`vault_c`) holds a sealed user
    /// capture; peer A offers its code under `vault_a`.
    async fn vault_conflict_fixture() -> (Peer, Peer, EntityId, String) {
        let vault_a = crate::services::core::crypto::VaultKey::generate();
        let vault_c = crate::services::core::crypto::VaultKey::generate();
        let a = peer_of(open_store(test_identity("a1a2a3a4a5a6a7a8", &vault_a)).await);
        let c = peer_of(open_store(test_identity("c1c2c3c4c5c6c7c8", &vault_c)).await);
        let capture_id = EntityId::new();
        let seed =
            SyncEvent::capture_upsert(&vault_c, &sample_capture(&capture_id, "Mine", "body"))
                .unwrap();
        c.service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        let code = a.service.local_pairing_code().unwrap().0;
        (a, c, capture_id, code)
    }

    #[tokio::test]
    async fn vault_merge_reseals_log_and_pairs_under_peer_vault() {
        let (a, c, capture_id, code) = vault_conflict_fixture().await;
        let vault_a = a.service.identity().vault().clone();
        let vault_c_before = c.service.identity().vault().clone();
        let payloads_before: Vec<(String, String)> = c
            .store
            .database()
            .list_all_sync_events()
            .await
            .unwrap()
            .into_iter()
            .map(|row| (row.event_id, row.payload_json))
            .collect();
        assert_eq!(payloads_before.len(), 1);
        let count_before = c.service.sealed_event_count().await.unwrap();

        let row = c.service.merge_and_pair_from_code(&code).await.unwrap();
        assert_eq!(row.device_id, a.device);
        assert_eq!(
            c.service.identity().vault().as_bytes(),
            vault_a.as_bytes(),
            "peer vault adopted after the re-seal"
        );
        let paired = c.service.list_paired().await.unwrap();
        assert_eq!(paired.len(), 1);
        assert_eq!(paired[0].device_id, a.device);

        // Records kept; only envelopes changed (same ids, same count).
        assert_eq!(
            title_of(c.store.as_ref(), capture_id.as_str()).await,
            Some("Mine".to_owned())
        );
        assert_eq!(c.service.sealed_event_count().await.unwrap(), count_before);
        let rows_after = c.store.database().list_all_sync_events().await.unwrap();
        assert_eq!(rows_after.len(), payloads_before.len());
        for (before, after) in payloads_before.iter().zip(rows_after.iter()) {
            assert_eq!(before.0, after.event_id, "event ids preserved");
            assert_ne!(before.1, after.payload_json, "envelope re-sealed");
        }

        // Every logged payload now opens under the peer vault (and not
        // the retired one).
        let events = c.service.export_batch(0, None, 1024).await.unwrap();
        assert_eq!(events.len(), 1);
        let opened: Capture = events[0].open(&vault_a).unwrap();
        assert_eq!(opened.title, "Mine");
        assert!(events[0].open::<Capture>(&vault_c_before).is_err());
    }

    #[tokio::test]
    async fn vault_merge_rollback_on_corrupt_event_leaves_everything_untouched() {
        let (_a, c, capture_id, code) = vault_conflict_fixture().await;
        let vault_c = c.service.identity().vault().clone();
        // Corrupt the sole payload's ciphertext (valid envelope JSON,
        // unopenable under any vault): the merge must abort untouched.
        let rows = c.store.database().list_all_sync_events().await.unwrap();
        sqlx::query(
            "UPDATE sync_events SET payload_json = \
             '{\"v\":1,\"nonce\":\"AAAAAAAAAAAAAAAA\",\"ciphertext\":\"AAAA\"}' \
             WHERE event_id = ?",
        )
        .bind(&rows[0].event_id)
        .execute(c.store.database().pool())
        .await
        .unwrap();
        let baseline: Vec<(String, String)> = c
            .store
            .database()
            .list_all_sync_events()
            .await
            .unwrap()
            .into_iter()
            .map(|row| (row.event_id, row.payload_json))
            .collect();

        let err = c.service.merge_and_pair_from_code(&code).await.unwrap_err();
        assert!(
            err.to_string().contains("vault merge aborted"),
            "honest abort: {err}"
        );
        assert_eq!(c.service.identity().vault().as_bytes(), vault_c.as_bytes());
        assert!(c.service.list_paired().await.unwrap().is_empty());
        let after: Vec<(String, String)> = c
            .store
            .database()
            .list_all_sync_events()
            .await
            .unwrap()
            .into_iter()
            .map(|row| (row.event_id, row.payload_json))
            .collect();
        assert_eq!(after, baseline, "log untouched on abort");
        assert_eq!(
            title_of(c.store.as_ref(), capture_id.as_str()).await,
            Some("Mine".to_owned())
        );
    }

    #[tokio::test]
    async fn erase_and_pair_wipes_workspace_and_adopts_peer_vault() {
        let (a, c, capture_id, code) = vault_conflict_fixture().await;
        let vault_a = a.service.identity().vault().clone();
        // A pre-existing pairing from the old vault must not survive.
        c.service
            .pair_device(&PairedDeviceRow {
                device_id: "d1d2d3d4d5d6d7d8".to_owned(),
                label: "Old phone".to_owned(),
                node_id: None,
                server_url: None,
            })
            .await
            .unwrap();

        let row = c.service.erase_and_pair_from_code(&code).await.unwrap();
        assert_eq!(row.device_id, a.device);
        assert_eq!(
            c.service.identity().vault().as_bytes(),
            vault_a.as_bytes(),
            "peer vault adopted"
        );
        assert_eq!(
            title_of(c.store.as_ref(), capture_id.as_str()).await,
            None,
            "local user capture wiped"
        );
        assert_eq!(c.service.sealed_event_count().await.unwrap(), 0);
        let data = c.store.load_workspace().await.unwrap();
        assert!(data.captures.is_empty(), "workspace empty after erase");
        assert!(data.tasks.is_empty());
        assert!(data.collections.is_empty());
        let paired = c.service.list_paired().await.unwrap();
        assert_eq!(paired.len(), 1, "only the new peer is paired");
        assert_eq!(paired[0].device_id, a.device);
    }

    async fn bind_live_pair(
        a: &Peer,
        b: &Peer,
    ) -> (
        crate::integrations::peer_transport::PeerEndpoint,
        crate::integrations::peer_transport::PeerEndpoint,
    ) {
        use crate::integrations::peer_transport::{
            advertise_endpoint, bind_memory_endpoint, memory_lookup,
        };
        let lookup = memory_lookup();
        let endpoint_a = bind_memory_endpoint(&lookup, a.service.identity().iroh_secret_key())
            .await
            .unwrap();
        let endpoint_b = bind_memory_endpoint(&lookup, b.service.identity().iroh_secret_key())
            .await
            .unwrap();
        assert_eq!(
            endpoint_a.id().to_string(),
            a.service.identity().node_id().unwrap()
        );
        assert_eq!(
            endpoint_b.id().to_string(),
            b.service.identity().node_id().unwrap()
        );
        advertise_endpoint(&lookup, &endpoint_a);
        advertise_endpoint(&lookup, &endpoint_b);
        a.service
            .pair_device(&PairedDeviceRow {
                device_id: b.device.clone(),
                label: "peer b".to_owned(),
                node_id: Some(endpoint_b.id().to_string()),
                server_url: None,
            })
            .await
            .unwrap();
        b.service
            .pair_device(&PairedDeviceRow {
                device_id: a.device.clone(),
                label: "peer a".to_owned(),
                node_id: Some(endpoint_a.id().to_string()),
                server_url: None,
            })
            .await
            .unwrap();
        (endpoint_a, endpoint_b)
    }

    #[tokio::test]
    async fn live_two_endpoint_iroh_sync_exchanges_events_and_blobs() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let a_root = temp_blob_root("live-a");
        let b_root = temp_blob_root("live-b");
        let (a, b) = pair_of_with_blob_roots(&vault, a_root.clone(), b_root.clone()).await;

        // A holds a blob; a capture referencing it is seeded on both
        // devices (B's row carries the hash, B lacks the bytes).
        let blob_bytes = b"live iroh sync audio bytes".to_vec();
        let blob_hash = a.store.blob_store().put_bytes(&blob_bytes).unwrap();
        let capture_id = EntityId::new();
        let mut capture = sample_capture(&capture_id, "Title", "body");
        capture.audio_asset = Some(blob_hash.clone());
        let seed = SyncEvent::capture_upsert(&vault, &capture).unwrap();
        a.service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        b.service.apply_peer_batch(&[seed]).await.unwrap();
        assert!(!b.store.blob_store().exists(&blob_hash));

        // A edits locally: a fresh sealed event for the wire.
        a.store
            .update_capture_content(
                LOCAL_SOURCE_ID,
                capture_id.as_str(),
                "Title",
                "edited over iroh",
            )
            .await
            .unwrap();

        let (endpoint_a, endpoint_b) = bind_live_pair(&a, &b).await;
        let node_a = endpoint_a.id().to_string();
        let session = async {
            tokio::join!(
                a.service.serve_peer_once(&endpoint_a),
                b.service.sync_with_peer_endpoint(&endpoint_b, &node_a),
            )
        };
        let (serve, dial) = tokio::time::timeout(std::time::Duration::from_secs(60), session)
            .await
            .expect("live session completes");
        let serve = serve.expect("serve session ok");
        let dial = dial.expect("dial session ok");
        assert!(serve.events_sent >= 1, "serve sent events: {serve:?}");
        assert!(dial.applied >= 1, "dial applied events: {dial:?}");
        assert_eq!(serve.blobs_sent, 1);
        assert_eq!(dial.blobs_received, 1);

        let row = b
            .store
            .database()
            .get_capture(LOCAL_SOURCE_ID, capture_id.as_str())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.body, "edited over iroh", "sealed edit crossed the wire");
        assert_eq!(
            b.store.blob_store().verify_and_read(&blob_hash).unwrap(),
            blob_bytes,
            "BLAKE3 blob crossed the wire and verified"
        );

        // Resume: cursors advanced on Ack, second session sends nothing.
        let session2 = async {
            tokio::join!(
                a.service.serve_peer_once(&endpoint_a),
                b.service.sync_with_peer_endpoint(&endpoint_b, &node_a),
            )
        };
        let (serve2, dial2) = tokio::time::timeout(std::time::Duration::from_secs(60), session2)
            .await
            .expect("second live session completes");
        assert_eq!(serve2.expect("serve2 ok").events_sent, 0);
        assert_eq!(dial2.expect("dial2 ok").events_sent, 0);

        let _ = std::fs::remove_dir_all(&a_root);
        let _ = std::fs::remove_dir_all(&b_root);
    }

    #[tokio::test]
    async fn sync_prefs_lww_converges_and_stale_write_is_logged_not_applied() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let (a, b) = pair_of(&vault).await;

        // Defaults on both sides before any write lands.
        assert_eq!(
            a.service.load_sync_prefs().await.unwrap(),
            SyncPrefs::defaults()
        );
        assert_eq!(
            b.service.load_sync_prefs().await.unwrap(),
            SyncPrefs::defaults()
        );

        // A turns images off and opts into relay; the singleton event
        // converges B (relay included).
        a.store.save_sync_prefs(false, true, true).await.unwrap();
        let first = export_all(&a, &b.device).await;
        assert!(
            first.iter().any(|e| e.entity_kind == EntityKind::SyncPrefs),
            "prefs event is in the outbound log"
        );
        let outcome = b.service.apply_peer_batch(&first).await.unwrap();
        assert!(outcome.applied >= 1, "prefs applied: {outcome:?}");
        let prefs_b = b.service.load_sync_prefs().await.unwrap();
        assert!(
            !prefs_b.sync_images && prefs_b.sync_audio && prefs_b.allow_relay,
            "B converged incl. relay opt-in"
        );

        // B turns audio off and relay back off (its clock observed A's
        // stamp, so this write is newer); A converges on the way back.
        b.store.save_sync_prefs(false, false, false).await.unwrap();
        let second = export_all(&b, &a.device).await;
        a.service.apply_peer_batch(&second).await.unwrap();
        let prefs_a = a.service.load_sync_prefs().await.unwrap();
        assert!(
            !prefs_a.sync_images && !prefs_a.sync_audio && !prefs_a.allow_relay,
            "A converged incl. relay opt-out"
        );

        // Re-delivering A's older write is stale: logged, not applied.
        let stale = first
            .iter()
            .filter(|e| e.entity_kind == EntityKind::SyncPrefs)
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(stale.len(), 1);
        let outcome = b.service.apply_peer_batch(&stale).await.unwrap();
        assert_eq!(outcome.stale, 1, "older prefs write loses LWW");
        let prefs_b = b.service.load_sync_prefs().await.unwrap();
        assert!(
            !prefs_b.sync_images && !prefs_b.sync_audio,
            "newer write kept"
        );

        // load_info carries the toggles for the settings panel.
        let info = b.service.load_info().await.unwrap();
        assert!(!info.sync_images && !info.sync_audio && !info.allow_relay);
    }

    #[tokio::test]
    async fn live_post_batch_media_sync_honors_sync_prefs_toggles() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let a_root = temp_blob_root("postbatch-a");
        let b_root = temp_blob_root("postbatch-b");
        let (a, b) = pair_of_with_blob_roots(&vault, a_root.clone(), b_root.clone()).await;
        let (endpoint_a, endpoint_b) = bind_live_pair(&a, &b).await;
        let node_a = endpoint_a.id().to_string();

        // Stage 1: capture + blob exist ONLY on A. One session must
        // deliver both (post-batch dynamic exchange): B learns the
        // capture reference from the batch, then wants/receives the
        // blob in the same session.
        let blob_bytes = b"post-batch audio bytes".to_vec();
        let blob_hash = a.store.blob_store().put_bytes(&blob_bytes).unwrap();
        let capture_id = EntityId::new();
        let mut capture = sample_capture(&capture_id, "Media", "body");
        capture.audio_asset = Some(blob_hash.clone());
        let seed = SyncEvent::capture_upsert(&vault, &capture).unwrap();
        a.service
            .apply_peer_batch(std::slice::from_ref(&seed))
            .await
            .unwrap();
        assert!(!b.store.blob_store().exists(&blob_hash));

        let session = async {
            tokio::join!(
                a.service.serve_peer_once(&endpoint_a),
                b.service.sync_with_peer_endpoint(&endpoint_b, &node_a),
            )
        };
        let (serve, dial) = tokio::time::timeout(std::time::Duration::from_secs(60), session)
            .await
            .expect("stage-1 session completes");
        let serve = serve.expect("stage-1 serve ok");
        let dial = dial.expect("stage-1 dial ok");
        assert_eq!(
            serve.blobs_sent, 1,
            "blob sent in the same session: {serve:?}"
        );
        assert_eq!(
            dial.blobs_received, 1,
            "blob received in the same session: {dial:?}"
        );
        assert_eq!(
            b.store.blob_store().verify_and_read(&blob_hash).unwrap(),
            blob_bytes
        );

        // Stage 2: A turns audio sync OFF and adds a second capture+blob.
        // The prefs flip and the capture cross, but the blob is skipped.
        a.store.save_sync_prefs(true, false, false).await.unwrap();
        let blob2_bytes = b"skipped audio bytes".to_vec();
        let blob2_hash = a.store.blob_store().put_bytes(&blob2_bytes).unwrap();
        let capture2_id = EntityId::new();
        let mut capture2 = sample_capture(&capture2_id, "Media 2", "body 2");
        capture2.audio_asset = Some(blob2_hash.clone());
        let seed2 = SyncEvent::capture_upsert(&vault, &capture2).unwrap();
        a.service
            .apply_peer_batch(std::slice::from_ref(&seed2))
            .await
            .unwrap();

        let session2 = async {
            tokio::join!(
                a.service.serve_peer_once(&endpoint_a),
                b.service.sync_with_peer_endpoint(&endpoint_b, &node_a),
            )
        };
        let (_serve2, dial2) = tokio::time::timeout(std::time::Duration::from_secs(60), session2)
            .await
            .expect("stage-2 session completes");
        let dial2 = dial2.expect("stage-2 dial ok");
        assert_eq!(
            dial2.blobs_received, 0,
            "audio off skips the blob: {dial2:?}"
        );
        assert!(
            !b.store.blob_store().exists(&blob2_hash),
            "skipped blob never landed"
        );
        let prefs_b = b.service.load_sync_prefs().await.unwrap();
        assert!(!prefs_b.sync_audio, "prefs flip crossed in stage 2");

        // Stage 3: toggling audio back ON backfills the skipped blob.
        a.store.save_sync_prefs(true, true, false).await.unwrap();
        let session3 = async {
            tokio::join!(
                a.service.serve_peer_once(&endpoint_a),
                b.service.sync_with_peer_endpoint(&endpoint_b, &node_a),
            )
        };
        let (_serve3, dial3) = tokio::time::timeout(std::time::Duration::from_secs(60), session3)
            .await
            .expect("stage-3 session completes");
        let dial3 = dial3.expect("stage-3 dial ok");
        assert_eq!(dial3.blobs_received, 1, "toggle-on backfills: {dial3:?}");
        assert_eq!(
            b.store.blob_store().verify_and_read(&blob2_hash).unwrap(),
            blob2_bytes
        );

        let _ = std::fs::remove_dir_all(&a_root);
        let _ = std::fs::remove_dir_all(&b_root);
    }

    #[tokio::test]
    async fn live_endpoint_mismatch_is_rejected() {
        let vault = crate::services::core::crypto::VaultKey::generate();
        let (a, b) = pair_of(&vault).await;
        let (endpoint_a, endpoint_b) = bind_live_pair(&a, &b).await;
        // Poison B's expectation of A's node id, then dial the real A.
        b.service
            .pair_device(&PairedDeviceRow {
                device_id: a.device.clone(),
                label: "peer a".to_owned(),
                node_id: Some("not-the-real-node".to_owned()),
                server_url: None,
            })
            .await
            .unwrap();
        let node_a = endpoint_a.id().to_string();
        let session = async {
            tokio::join!(
                a.service.serve_peer_once(&endpoint_a),
                b.service.sync_with_peer_endpoint(&endpoint_b, &node_a),
            )
        };
        let (_serve, dial) = tokio::time::timeout(std::time::Duration::from_secs(30), session)
            .await
            .expect("mismatch session resolves");
        let error = dial.expect_err("mismatched endpoint must be rejected");
        assert!(
            error.0.contains("does not match the paired device"),
            "unexpected error: {error}"
        );
    }

    #[tokio::test]
    async fn accept_incoming_pair_request_persists_decoded_public_key() {
        use base64::Engine;
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let vault = crate::services::core::crypto::VaultKey::generate();
        let (a, b) = pair_of(&vault).await;
        let public = [9u8; 32];
        let request = IncomingPairRequest {
            device_id: DeviceId::parse(&b.device).unwrap(),
            label: "Essencia Mobile".to_owned(),
            public_key_b64: URL_SAFE_NO_PAD.encode(public),
            node_id: "f".repeat(64),
        };
        let row = a
            .service
            .accept_incoming_pair_request(&request)
            .await
            .unwrap();
        assert_eq!(row.device_id, b.device);
        assert_eq!(row.label, "Essencia Mobile");
        assert_eq!(row.node_id.as_deref(), Some("f".repeat(64).as_str()));
        let paired = a.service.list_paired().await.unwrap();
        assert_eq!(paired.len(), 1, "accepted peer appears in the paired list");
        assert_eq!(paired[0].device_id, b.device);
        // The decoded X25519 public bytes landed in `paired_devices`.
        let stored: Vec<u8> =
            sqlx::query_scalar("SELECT x25519_public FROM paired_devices WHERE device_id = ?")
                .bind(&b.device)
                .fetch_one(a.store.database().pool())
                .await
                .unwrap();
        assert_eq!(stored, public.to_vec());

        // Malformed public keys reject and persist nothing new.
        let bad = IncomingPairRequest {
            public_key_b64: "not!base64!".to_owned(),
            ..request.clone()
        };
        let err = a
            .service
            .accept_incoming_pair_request(&bad)
            .await
            .expect_err("malformed public key must reject");
        assert!(err.0.contains("not valid base64"), "got: {err}");
        let short = IncomingPairRequest {
            public_key_b64: URL_SAFE_NO_PAD.encode([1u8; 16]),
            ..request
        };
        let err = a
            .service
            .accept_incoming_pair_request(&short)
            .await
            .expect_err("short public key must reject");
        assert!(err.0.contains("must be 32 bytes"), "got: {err}");
        assert_eq!(a.service.list_paired().await.unwrap().len(), 1);
    }
}
