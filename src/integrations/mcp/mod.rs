//! Essential Space MCP v1.0 integration (OAuth 2.1 PKCE, OS keyring, JSON-RPC 2.0).
//!
//! Strictly Layer 4 (`src/integrations`): never imports `ui`, `app`, `services`,
//! `database`, or `iced`.

pub mod client;
pub mod keyring;
pub mod oauth;
pub mod types;

pub use client::EssentialMcpClient;
pub use keyring::{KEYRING_ACCOUNT, KEYRING_SERVICE, MemoryTokenStore, OsKeyringStore, TokenStore};
pub use oauth::{
    MANUAL_REDIRECT_URI, PendingOAuthFlow, await_loopback_callback, begin_oauth_flow,
    bind_loopback_listener, exchange_code, open_browser_best_effort, parse_callback_input,
    refresh_session, revoke_session,
};
pub use types::{
    ALL_ESSENTIAL_SCOPES, CreateTodoRequest, DEFAULT_MCP_ENDPOINT, EssentialAttachmentMeta,
    EssentialNoteDetail, EssentialNoteItem, EssentialPage, EssentialRecordDetail,
    EssentialRecordItem, EssentialSearchHit, EssentialTodoItem, EssentialTodoSuggestion,
    EssentialTranscriptPage, GrantedScopes, HealthResult, MCP_PROTOCOL_VERSION, McpError,
    OAuthSession, SCOPE_NOTES_READ, SCOPE_RECORDS_READ, SCOPE_SEARCH_READ, SCOPE_TODOS_DELETE,
    SCOPE_TODOS_READ, SCOPE_TODOS_WRITE, ServerInfo, TodoPriority, UpdateTodoRequest,
};
