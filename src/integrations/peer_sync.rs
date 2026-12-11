//! OS keyring identity store for the Peer Sync engine (Phase B1 / D5).
//!
//! A device's peer-sync identity is the pair `(DeviceId, VaultKey)` that the
//! sync engine signs and seals its event log with. Following the MCP OAuth
//! token rule (`crate::integrations::mcp::keyring`), this material lives
//! strictly inside the platform credential store (Secret Service on Linux,
//! Keychain on macOS, Credential Manager on Windows) via `keyring 4.2` —
//! the vault key is never written to SQLite, config files, or logs.
//!
//! The wire types themselves (`essencia_core::ids::DeviceId`,
//! `essencia_core::crypto::VaultKey`) come from the shared core so a paired
//! phone and this desktop resolve to the same vault and device space.

use std::fmt;
use std::sync::Mutex;

use essencia_core::crypto::VaultKey;
use essencia_core::ids::DeviceId;
use serde::{Deserialize, Serialize};

/// Service name registered in the OS credential store (shared with MCP).
pub const PEER_SYNC_KEYRING_SERVICE: &str = "essencia";
/// Account name for the active peer-sync identity entry.
pub const PEER_SYNC_KEYRING_ACCOUNT: &str = "peer-sync-identity-v1";

/// Persisted keyring payload: device id plus URL-safe unpadded base64 vault
/// key — exactly the encoding `essencia_core::crypto::VaultKey::to_base64`
/// uses for the pairing payload, so a shared vault survives app restarts.
#[derive(Serialize, Deserialize)]
struct IdentityPayload {
    device_id: String,
    vault_b64: String,
}

/// One device's peer-sync identity: its id and the symmetric vault key.
///
/// `Debug` is deliberately redacted — the vault key must never reach a log,
/// a panic message, or a crash report.
pub struct SyncIdentity {
    device_id: DeviceId,
    vault: VaultKey,
}

impl SyncIdentity {
    /// Generates a fresh identity (first device in a vault).
    pub fn generate() -> Self {
        Self {
            device_id: DeviceId::generate(),
            vault: VaultKey::generate(),
        }
    }

    /// Build an identity from explicit material — used by pairing bootstrap
    /// (a second device joining an existing vault) and by cross-device
    /// convergence tests that must share one vault key.
    pub fn with_material(device_id: DeviceId, vault: VaultKey) -> Self {
        Self { device_id, vault }
    }

    /// This device's 16-hex id.
    pub fn device_id(&self) -> &DeviceId {
        &self.device_id
    }

    /// The symmetric vault key used to seal and open sync events.
    pub fn vault(&self) -> &VaultKey {
        &self.vault
    }

    fn to_payload(&self) -> IdentityPayload {
        IdentityPayload {
            device_id: self.device_id.as_str().to_owned(),
            vault_b64: self.vault.to_base64(),
        }
    }

    fn from_payload(payload: IdentityPayload) -> Result<Self, PeerSyncError> {
        let device_id = DeviceId::parse(payload.device_id)
            .map_err(|err| PeerSyncError(format!("stored peer-sync identity invalid: {err}")))?;
        let vault = VaultKey::from_base64(&payload.vault_b64)
            .map_err(|err| PeerSyncError(format!("stored peer-sync identity invalid: {err}")))?;
        Ok(Self { device_id, vault })
    }
}

impl fmt::Debug for SyncIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncIdentity")
            .field("device_id", &self.device_id)
            .field("vault", &"[redacted]")
            .finish()
    }
}

impl Clone for SyncIdentity {
    /// `VaultKey` is `Clone` (zeroized on drop); cloning is needed because
    /// the store facade is shared across clones.
    fn clone(&self) -> Self {
        Self {
            device_id: self.device_id.clone(),
            vault: self.vault.clone(),
        }
    }
}

/// Errors surfaced while loading, saving, or parsing a peer-sync identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerSyncError(pub String);

impl fmt::Display for PeerSyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PeerSyncError {}

/// Persistence interface for the peer-sync identity.
pub trait SyncSecretStore: Send + Sync {
    /// Load the stored identity, returning `Ok(None)` when not yet paired.
    fn load(&self) -> Result<Option<SyncIdentity>, PeerSyncError>;
    /// Persist an identity (first run, or after re-pairing).
    fn save(&self, identity: &SyncIdentity) -> Result<(), PeerSyncError>;
    /// Remove any stored identity (idempotent when already absent).
    fn clear(&self) -> Result<(), PeerSyncError>;
}

/// Platform OS keyring implementation backed by `keyring::Entry`.
#[derive(Debug, Clone)]
pub struct OsSyncKeyringStore {
    service: String,
    account: String,
}

impl Default for OsSyncKeyringStore {
    fn default() -> Self {
        Self::new(PEER_SYNC_KEYRING_SERVICE, PEER_SYNC_KEYRING_ACCOUNT)
    }
}

impl OsSyncKeyringStore {
    /// Construct a keyring store for a specific `(service, account)` entry.
    pub fn new(service: impl Into<String>, account: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
        }
    }

    fn entry(&self) -> Result<keyring::Entry, PeerSyncError> {
        keyring::Entry::new(&self.service, &self.account)
            .map_err(|err| PeerSyncError(err.to_string()))
    }
}

impl SyncSecretStore for OsSyncKeyringStore {
    fn load(&self) -> Result<Option<SyncIdentity>, PeerSyncError> {
        let entry = self.entry()?;
        match entry.get_password() {
            Ok(raw) => {
                let payload: IdentityPayload = serde_json::from_str(&raw).map_err(|err| {
                    PeerSyncError(format!("stored peer-sync identity JSON invalid: {err}"))
                })?;
                Ok(Some(SyncIdentity::from_payload(payload)?))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(PeerSyncError(err.to_string())),
        }
    }

    fn save(&self, identity: &SyncIdentity) -> Result<(), PeerSyncError> {
        let entry = self.entry()?;
        let serialized = serde_json::to_string(&identity.to_payload())
            .map_err(|err| PeerSyncError(format!("cannot serialize peer-sync identity: {err}")))?;
        entry
            .set_password(&serialized)
            .map_err(|err| PeerSyncError(err.to_string()))
    }

    fn clear(&self) -> Result<(), PeerSyncError> {
        let entry = self.entry()?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(PeerSyncError(err.to_string())),
        }
    }
}

/// In-memory identity store for isolated unit tests (never touches the host
/// keyring). A shared `Arc<MemorySyncSecretStore>` across two `SpaceStore`
/// opens simulates the same vault surviving an app restart.
#[derive(Debug, Default)]
pub struct MemorySyncSecretStore {
    slot: Mutex<Option<SyncIdentity>>,
}

impl MemorySyncSecretStore {
    /// Empty in-memory store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Store pre-populated with an identity.
    pub fn with_identity(identity: SyncIdentity) -> Self {
        Self {
            slot: Mutex::new(Some(identity)),
        }
    }

    fn lock_slot(&self) -> Result<std::sync::MutexGuard<'_, Option<SyncIdentity>>, PeerSyncError> {
        self.slot
            .lock()
            .map_err(|_| PeerSyncError("memory sync secret store lock poisoned".to_owned()))
    }
}

impl SyncSecretStore for MemorySyncSecretStore {
    fn load(&self) -> Result<Option<SyncIdentity>, PeerSyncError> {
        Ok(self.lock_slot()?.clone())
    }

    fn save(&self, identity: &SyncIdentity) -> Result<(), PeerSyncError> {
        *self.lock_slot()? = Some(identity.clone());
        Ok(())
    }

    fn clear(&self) -> Result<(), PeerSyncError> {
        *self.lock_slot()? = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trips_and_clears() {
        let store = MemorySyncSecretStore::new();
        assert!(store.load().unwrap().is_none());

        let identity = SyncIdentity::generate();
        store.save(&identity).unwrap();
        let loaded = store.load().unwrap().expect("identity stored");
        assert_eq!(loaded.device_id(), identity.device_id());
        assert_eq!(loaded.vault().as_bytes(), identity.vault().as_bytes());

        store.clear().unwrap();
        assert!(store.load().unwrap().is_none());
        // Clearing an empty store stays idempotent.
        store.clear().unwrap();
    }

    #[test]
    fn debug_never_leaks_the_vault_key() {
        let identity = SyncIdentity::generate();
        let rendered = format!("{identity:?}");
        assert!(
            !rendered.contains(identity.vault().to_base64().as_str()),
            "Debug output must not contain the vault key"
        );
        assert!(rendered.contains("[redacted]"));
        assert!(rendered.contains(identity.device_id().as_str()));
    }

    #[test]
    fn os_store_entry_names_are_the_frozen_pair() {
        let store = OsSyncKeyringStore::default();
        assert_eq!(store.service, PEER_SYNC_KEYRING_SERVICE);
        assert_eq!(store.account, PEER_SYNC_KEYRING_ACCOUNT);
        assert_eq!(PEER_SYNC_KEYRING_SERVICE, "essencia");
        assert_eq!(PEER_SYNC_KEYRING_ACCOUNT, "peer-sync-identity-v1");
    }

    #[test]
    fn identity_payload_parses_back_rejecting_garbage() {
        let identity = SyncIdentity::generate();
        let payload = identity.to_payload();
        let restored = SyncIdentity::from_payload(payload).unwrap();
        assert_eq!(restored.device_id(), identity.device_id());
        assert_eq!(restored.vault().as_bytes(), identity.vault().as_bytes());

        let bad = IdentityPayload {
            device_id: "nope".to_owned(),
            vault_b64: identity.vault().to_base64(),
        };
        assert!(SyncIdentity::from_payload(bad).is_err());
    }
}
