//! OS Keyring token store for Essential Space MCP OAuth sessions.
//!
//! Credentials live strictly inside the platform credential store (Secret
//! Service on Linux, Keychain on macOS, Credential Manager on Windows) via
//! `keyring 4.2`. Tokens are never written to SQLite, config files, or logs.

use std::sync::Mutex;

use super::types::{McpError, OAuthSession};

/// Service name registered in the OS credential store.
pub const KEYRING_SERVICE: &str = "open-essential";
/// Account name for the active Essential Space MCP OAuth session.
pub const KEYRING_ACCOUNT: &str = "essential-mcp-oauth-v1";

/// Persistence interface for Essential Space OAuth sessions.
pub trait TokenStore: Send + Sync {
    /// Load the stored session, returning `Ok(None)` when disconnected.
    fn load(&self) -> Result<Option<OAuthSession>, McpError>;
    /// Persist a new or refreshed session.
    fn save(&self, session: &OAuthSession) -> Result<(), McpError>;
    /// Remove any stored session (idempotent when already absent).
    fn clear(&self) -> Result<(), McpError>;
}

/// Platform OS keyring implementation backed by `keyring::Entry`.
#[derive(Debug, Clone)]
pub struct OsKeyringStore {
    service: String,
    account: String,
}

impl Default for OsKeyringStore {
    fn default() -> Self {
        Self::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
    }
}

impl OsKeyringStore {
    /// Construct a keyring store for a specific `(service, account)` entry.
    pub fn new(service: impl Into<String>, account: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
        }
    }

    fn entry(&self) -> Result<keyring::Entry, McpError> {
        keyring::Entry::new(&self.service, &self.account)
            .map_err(|err| McpError::Keyring(err.to_string()))
    }
}

impl TokenStore for OsKeyringStore {
    fn load(&self) -> Result<Option<OAuthSession>, McpError> {
        let entry = self.entry()?;
        match entry.get_password() {
            Ok(raw) => {
                let session: OAuthSession = serde_json::from_str(&raw).map_err(|err| {
                    McpError::Keyring(format!("stored session JSON invalid: {err}"))
                })?;
                Ok(Some(session))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(McpError::Keyring(err.to_string())),
        }
    }

    fn save(&self, session: &OAuthSession) -> Result<(), McpError> {
        let entry = self.entry()?;
        let serialized = serde_json::to_string(session)
            .map_err(|err| McpError::Keyring(format!("cannot serialize session: {err}")))?;
        entry
            .set_password(&serialized)
            .map_err(|err| McpError::Keyring(err.to_string()))
    }

    fn clear(&self) -> Result<(), McpError> {
        let entry = self.entry()?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(McpError::Keyring(err.to_string())),
        }
    }
}

/// In-memory token store for isolated unit tests (never touches host keyring).
#[derive(Debug, Default)]
pub struct MemoryTokenStore {
    slot: Mutex<Option<OAuthSession>>,
}

impl MemoryTokenStore {
    /// Empty in-memory store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Store pre-populated with a session.
    pub fn with_session(session: OAuthSession) -> Self {
        Self {
            slot: Mutex::new(Some(session)),
        }
    }
}

impl TokenStore for MemoryTokenStore {
    fn load(&self) -> Result<Option<OAuthSession>, McpError> {
        let guard = self
            .slot
            .lock()
            .map_err(|_| McpError::Keyring("memory token store lock poisoned".to_owned()))?;
        Ok(guard.clone())
    }

    fn save(&self, session: &OAuthSession) -> Result<(), McpError> {
        let mut guard = self
            .slot
            .lock()
            .map_err(|_| McpError::Keyring("memory token store lock poisoned".to_owned()))?;
        *guard = Some(session.clone());
        Ok(())
    }

    fn clear(&self) -> Result<(), McpError> {
        let mut guard = self
            .slot
            .lock()
            .map_err(|_| McpError::Keyring("memory token store lock poisoned".to_owned()))?;
        *guard = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrations::mcp::types::{DEFAULT_MCP_ENDPOINT, GrantedScopes};

    fn sample_session() -> OAuthSession {
        OAuthSession {
            endpoint: DEFAULT_MCP_ENDPOINT.to_owned(),
            issuer: "https://mcp.nothing.tech".to_owned(),
            token_endpoint: "https://mcp.nothing.tech/oauth2/token".to_owned(),
            revocation_endpoint: Some("https://mcp.nothing.tech/oauth2/revoke".to_owned()),
            client_id: "mcpc-test".to_owned(),
            access_token: "tok-access".to_owned(),
            refresh_token: Some("tok-refresh".to_owned()),
            expires_at_unix: 1_900_000_000,
            scopes: GrantedScopes::from_scope_string("records_read todos_read"),
        }
    }

    #[test]
    fn memory_token_store_round_trips_and_clears() {
        let store = MemoryTokenStore::new();
        assert_eq!(store.load().unwrap(), None);

        let session = sample_session();
        store.save(&session).unwrap();
        assert_eq!(store.load().unwrap(), Some(session));

        store.clear().unwrap();
        assert_eq!(store.load().unwrap(), None);
        // Clearing an empty store stays idempotent.
        store.clear().unwrap();
    }
}
