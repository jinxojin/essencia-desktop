//! Wire types, scope metadata, redacted session credentials, and errors
//! for the Essential Space MCP v1.0 client (`docs/MCP_SPEC.md`).
//!
//! No `iced`, `ui`, `app`, `services`, or `database` imports.

use std::collections::BTreeSet;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Canonical Essential Space MCP endpoint.
pub const DEFAULT_MCP_ENDPOINT: &str = "https://mcp.essential.com/mcp";
/// RFC 9728 Protected Resource Metadata URL for Essential Space MCP.
pub const DEFAULT_RESOURCE_METADATA_URL: &str =
    "https://mcp.essential.com/.well-known/oauth-protected-resource/mcp";
/// Negotiated MCP protocol version advertised by Essential 1.0.
pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";

/// Advertised Essential Space OAuth scopes (`docs/MCP_SPEC.md`).
pub const SCOPE_SEARCH_READ: &str = "search_read";
pub const SCOPE_RECORDS_READ: &str = "records_read";
pub const SCOPE_NOTES_READ: &str = "notes_read";
pub const SCOPE_TODOS_READ: &str = "todos_read";
pub const SCOPE_TODOS_WRITE: &str = "todos_write";
pub const SCOPE_TODOS_DELETE: &str = "todos_delete";
pub const SCOPE_DEFAULT: &str = "__default__";

/// All non-default Essential Space OAuth scopes requested during login.
pub const ALL_ESSENTIAL_SCOPES: &[&str] = &[
    SCOPE_SEARCH_READ,
    SCOPE_RECORDS_READ,
    SCOPE_NOTES_READ,
    SCOPE_TODOS_READ,
    SCOPE_TODOS_WRITE,
    SCOPE_TODOS_DELETE,
];

/// Errors produced by OAuth, keyring storage, or MCP JSON-RPC tool calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpError {
    /// No active OAuth session is stored in the keyring.
    NotConnected,
    /// Access token rejected (`401`) and refresh failed or was unavailable.
    Unauthorized(String),
    /// Optimistic concurrency conflict (`409` on `expectedUpdatedAt`).
    Conflict409(String),
    /// Required OAuth scope was not granted for the requested operation.
    InsufficientScope(&'static str),
    /// OAuth discovery, registration, callback validation, or token exchange failed.
    OAuth(String),
    /// OS keyring access failed.
    Keyring(String),
    /// HTTP transport failure.
    Network(String),
    /// JSON-RPC / MCP protocol error or unexpected payload.
    Protocol(String),
}

impl fmt::Display for McpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConnected => write!(f, "Essential MCP is not connected"),
            Self::Unauthorized(msg) => write!(f, "Essential MCP authorization failed: {msg}"),
            Self::Conflict409(msg) => write!(
                f,
                "Todo changed on Essential server (409 conflict) — reload before retrying: {msg}"
            ),
            Self::InsufficientScope(scope) => {
                write!(f, "Missing Essential MCP scope: {scope}")
            }
            Self::OAuth(msg) => write!(f, "OAuth error: {msg}"),
            Self::Keyring(msg) => write!(f, "OS keyring error: {msg}"),
            Self::Network(msg) => write!(f, "Network error: {msg}"),
            Self::Protocol(msg) => write!(f, "MCP protocol error: {msg}"),
        }
    }
}

impl std::error::Error for McpError {}

/// Parsed OAuth scopes granted to the active Essential MCP session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantedScopes {
    scopes: BTreeSet<String>,
}

impl GrantedScopes {
    /// Parse a space-delimited OAuth `scope` string.
    pub fn from_scope_string(raw: &str) -> Self {
        let scopes = raw
            .split_whitespace()
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        Self { scopes }
    }

    /// True if a specific scope name is granted.
    pub fn has(&self, scope: &str) -> bool {
        self.scopes.contains(scope)
    }

    /// True if `search_read` is granted.
    pub fn can_search(&self) -> bool {
        self.has(SCOPE_SEARCH_READ)
    }

    /// True if `records_read` is granted.
    pub fn can_read_records(&self) -> bool {
        self.has(SCOPE_RECORDS_READ)
    }

    /// True if `notes_read` is granted.
    pub fn can_read_notes(&self) -> bool {
        self.has(SCOPE_NOTES_READ)
    }

    /// True if `todos_read` is granted.
    pub fn can_read_todos(&self) -> bool {
        self.has(SCOPE_TODOS_READ)
    }

    /// True if `todos_write` is granted.
    pub fn can_write_todos(&self) -> bool {
        self.has(SCOPE_TODOS_WRITE)
    }

    /// True if `todos_delete` is granted.
    pub fn can_delete_todos(&self) -> bool {
        self.has(SCOPE_TODOS_DELETE)
    }

    /// Sorted list of user-facing granted scopes (excluding `__default__`).
    pub fn display_list(&self) -> Vec<String> {
        self.scopes
            .iter()
            .filter(|s| s.as_str() != SCOPE_DEFAULT)
            .cloned()
            .collect()
    }

    /// Space-delimited OAuth scope string.
    pub fn to_scope_string(&self) -> String {
        self.scopes.iter().cloned().collect::<Vec<_>>().join(" ")
    }
}

/// Persisted OAuth 2.1 session stored exclusively in the OS keyring.
///
/// Implements a redacted [`fmt::Debug`] so tokens can never leak into logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthSession {
    /// MCP resource endpoint (`https://mcp.essential.com/mcp`).
    pub endpoint: String,
    /// OAuth issuer (`https://mcp.nothing.tech`).
    pub issuer: String,
    /// Token endpoint for refresh grants.
    pub token_endpoint: String,
    /// Optional revocation endpoint used on disconnect.
    pub revocation_endpoint: Option<String>,
    /// Public client ID returned by RFC 7591 registration.
    pub client_id: String,
    /// Bearer access token.
    pub access_token: String,
    /// Optional refresh token for silent renewal.
    pub refresh_token: Option<String>,
    /// Unix timestamp (seconds) when `access_token` expires.
    pub expires_at_unix: u64,
    /// Scopes granted by the user.
    pub scopes: GrantedScopes,
}

impl OAuthSession {
    /// True if the access token is expired or within `leeway_secs` of expiry.
    pub fn is_expiring_within(&self, leeway_secs: u64) -> bool {
        now_unix_secs().saturating_add(leeway_secs) >= self.expires_at_unix
    }
}

impl fmt::Debug for OAuthSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthSession")
            .field("endpoint", &self.endpoint)
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("expires_at_unix", &self.expires_at_unix)
            .field("scopes", &self.scopes)
            .finish()
    }
}

/// Current UTC time as whole Unix seconds.
pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Server metadata returned by MCP `initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub protocol_version: String,
}

/// Output of `essential_health`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResult {
    pub reachable: bool,
    pub server_time: Option<String>,
    pub raw_json: String,
}

/// Summary list item returned by `essential_list_records`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EssentialRecordItem {
    pub id: String,
    pub title: String,
    pub summary_preview: String,
    pub status: Option<String>,
    pub created_at: String,
    pub audio_duration: Option<String>,
    pub raw_json: String,
}

/// Pending AI-suggested todo inside `essential_get_record_summary`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EssentialTodoSuggestion {
    pub suggestion_id: String,
    pub record_id: String,
    pub content: String,
    pub priority: Option<String>,
    pub due_hint: Option<String>,
    pub due_date: Option<String>,
    pub status: Option<String>,
}

/// Full recording summary returned by `essential_get_record_summary`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EssentialRecordDetail {
    pub record_id: String,
    pub title: String,
    pub summary: String,
    pub key_points: Vec<String>,
    pub audio_duration: Option<String>,
    pub created_at: String,
    pub todo_suggestions: Vec<EssentialTodoSuggestion>,
    pub confirmed_todos: Vec<EssentialTodoItem>,
    pub raw_json: String,
}

/// Paged transcript slice returned by `essential_get_record_transcript`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EssentialTranscriptPage {
    pub record_id: String,
    pub text: String,
    pub offset: u64,
    pub next_offset: Option<u64>,
    pub has_more: bool,
}

/// Summary list item returned by `essential_list_notes`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EssentialNoteItem {
    pub id: String,
    pub title: String,
    pub body_preview: String,
    pub attachment_count: u64,
    pub created_at: String,
    pub raw_json: String,
}

/// Attachment metadata returned by `essential_get_note` (never downloads binaries).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EssentialAttachmentMeta {
    pub name: String,
    pub mime_type: Option<String>,
    pub size_bytes: Option<u64>,
}

/// Full note detail returned by `essential_get_note`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EssentialNoteDetail {
    pub note_id: String,
    pub title: String,
    pub body: String,
    pub created_at: String,
    pub attachments: Vec<EssentialAttachmentMeta>,
    pub linked_record_ids: Vec<String>,
    pub raw_json: String,
}

/// Priority levels supported by Essential todos (`HIGH` | `MEDIUM` | `LOW`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TodoPriority {
    High,
    #[default]
    Medium,
    Low,
}

impl TodoPriority {
    /// Wire enum string expected by Essential MCP.
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::High => "HIGH",
            Self::Medium => "MEDIUM",
            Self::Low => "LOW",
        }
    }

    /// Parse case-insensitively from wire text.
    pub fn from_wire(raw: &str) -> Self {
        match raw.trim().to_ascii_uppercase().as_str() {
            "HIGH" => Self::High,
            "LOW" => Self::Low,
            _ => Self::Medium,
        }
    }
}

/// Confirmed todo returned by `essential_list_todos` and todo mutations.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EssentialTodoItem {
    pub id: String,
    pub content: String,
    pub status: String,
    pub priority: TodoPriority,
    pub due_date: Option<String>,
    pub due_hint: Option<String>,
    pub record_id: Option<String>,
    pub updated_at: Option<String>,
    pub created_at: Option<String>,
    pub raw_json: String,
}

/// Search hit returned by `essential_search`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EssentialSearchHit {
    pub id: String,
    pub item_type: String,
    pub title: String,
    pub excerpt: String,
    pub created_at: String,
}

/// Paginated response envelope.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EssentialPage<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

/// Request parameters for `essential_update_todo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateTodoRequest {
    pub todo_id: String,
    pub expected_updated_at: String,
    pub content: Option<String>,
    pub priority: Option<TodoPriority>,
    pub due_date: Option<Option<String>>,
    pub due_hint: Option<Option<String>>,
    pub status: Option<String>,
}

/// Request parameters for `essential_create_todo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateTodoRequest {
    pub content: String,
    pub idempotency_key: String,
    pub priority: TodoPriority,
    pub due_date: Option<String>,
    pub due_hint: Option<String>,
    pub record_id: Option<String>,
}

/// Extract a string from the first matching key in a JSON object.
pub(crate) fn str_field(obj: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(val) = obj.get(*key)
            && let Some(s) = val.as_str()
        {
            return Some(s.to_owned());
        }
    }
    None
}

/// Extract an unsigned integer from the first matching key in a JSON object.
pub(crate) fn u64_field(obj: &Value, keys: &[&str]) -> Option<u64> {
    for key in keys {
        if let Some(val) = obj.get(*key)
            && let Some(n) = val.as_u64()
        {
            return Some(n);
        }
    }
    None
}

/// Format an audio duration in seconds as `MM:SS` or `HH:MM:SS`.
pub(crate) fn format_duration_secs(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oauth_session_debug_redacts_all_tokens() {
        let session = OAuthSession {
            endpoint: DEFAULT_MCP_ENDPOINT.to_owned(),
            issuer: "https://mcp.nothing.tech".to_owned(),
            token_endpoint: "https://mcp.nothing.tech/oauth2/token".to_owned(),
            revocation_endpoint: Some("https://mcp.nothing.tech/oauth2/revoke".to_owned()),
            client_id: "mcpc-1234".to_owned(),
            access_token: "super-secret-access-token".to_owned(),
            refresh_token: Some("super-secret-refresh-token".to_owned()),
            expires_at_unix: 9_999_999_999,
            scopes: GrantedScopes::from_scope_string("records_read todos_write __default__"),
        };
        let rendered = format!("{session:?}");
        assert!(!rendered.contains("super-secret-access-token"));
        assert!(!rendered.contains("super-secret-refresh-token"));
        assert!(rendered.contains("[REDACTED]"));
    }

    #[test]
    fn granted_scopes_parse_and_filter_default() {
        let scopes = GrantedScopes::from_scope_string(
            "search_read records_read notes_read todos_read todos_write __default__",
        );
        assert!(scopes.can_search());
        assert!(scopes.can_read_records());
        assert!(scopes.can_read_notes());
        assert!(scopes.can_read_todos());
        assert!(scopes.can_write_todos());
        assert!(!scopes.can_delete_todos());
        assert!(!scopes.display_list().contains(&"__default__".to_owned()));
        assert_eq!(scopes.display_list().len(), 5);
    }

    #[test]
    fn format_duration_handles_minutes_and_hours() {
        assert_eq!(format_duration_secs(65), "01:05");
        assert_eq!(format_duration_secs(3661), "01:01:01");
    }
}
