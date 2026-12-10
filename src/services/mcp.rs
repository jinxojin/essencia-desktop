//! Layer 5 — live Essential Space MCP workspace service.
//!
//! Coordinates [`crate::integrations::mcp`] (OAuth 2.1 PKCE, OS keyring,
//! JSON-RPC 2.0) and translates real Essential recordings, notes, confirmed
//! todos, AI todo suggestions, and search hits into service-level records.
//! Never imports `iced`, `ui`, or `app`.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::integrations::mcp::{
    CreateTodoRequest, EssentialMcpClient, EssentialNoteDetail, EssentialNoteItem,
    EssentialRecordDetail, EssentialRecordItem, EssentialTodoItem, GrantedScopes,
    MANUAL_REDIRECT_URI, McpError, OsKeyringStore, PendingOAuthFlow, TodoPriority, TokenStore,
    UpdateTodoRequest, await_loopback_callback, begin_oauth_flow, bind_loopback_listener,
    exchange_code, open_browser_best_effort, parse_callback_input,
};

use super::datetime::normalize_timestamp;
use super::{
    CaptureRecord, ServiceCaptureKind, ServiceTaskStatus, SyncInfo, TaskRecord,
    WorkspaceCapabilities,
};

/// Mode label displayed while live Essential MCP is connected.
pub const MCP_CONNECTED_MODE_LABEL: &str = "ESSENTIAL MCP · LIVE";
/// Honest explanation note when connected to Essential Space MCP v1.0.
pub const MCP_CONNECTED_NOTE: &str = "Connected to Essential Space MCP (v1.0). Recordings and notes are read-only; confirmed todos sync per granted OAuth scopes.";

/// Pending AI-suggested action item attached to an Essential recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoSuggestionRecord {
    pub suggestion_id: String,
    pub record_id: String,
    pub content: String,
    pub priority: Option<String>,
    pub due_label: String,
}

/// Full live detail loaded lazily when selecting a recording or note in MCP mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureDetailRecord {
    pub capture_id: String,
    pub title: String,
    pub summary: String,
    pub body: String,
    pub key_points: Vec<String>,
    pub audio_duration: Option<String>,
    pub attachments: Vec<String>,
    pub linked_capture_ids: Vec<String>,
    pub todo_suggestions: Vec<TodoSuggestionRecord>,
    pub confirmed_todos: Vec<TaskRecord>,
}

/// Paginated transcript slice loaded on demand for an Essential recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptChunkRecord {
    pub capture_id: String,
    pub text: String,
    pub next_offset: Option<u64>,
    pub has_more: bool,
}

/// Complete live workspace snapshot synced from Essential MCP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpWorkspaceSnapshot {
    pub captures: Vec<CaptureRecord>,
    pub tasks: Vec<TaskRecord>,
    pub granted_scopes: Vec<String>,
    pub server_label: String,
    pub capabilities: WorkspaceCapabilities,
    /// Per-tool non-fatal errors (e.g. upstream regional/device gates) while
    /// keeping the OAuth session connected and preserving partial results.
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Live remote search payload from `essential_search` + `essential_list_todos`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpSearchPayload {
    pub query: String,
    pub captures: Vec<CaptureRecord>,
    pub tasks: Vec<TaskRecord>,
}

/// OAuth authorization URL handed to the UI while awaiting callback completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthPrompt {
    pub auth_url: String,
    pub redirect_uri: String,
    pub loopback_active: bool,
}

/// Derive exact UI/app capabilities from granted Essential MCP OAuth scopes.
pub fn capabilities_from_scopes(scopes: &GrantedScopes) -> WorkspaceCapabilities {
    WorkspaceCapabilities {
        local_full: false,
        read_only: !scopes.can_write_todos() && !scopes.can_delete_todos(),
        can_search_remote: scopes.can_search(),
        can_read_records: scopes.can_read_records(),
        can_read_notes: scopes.can_read_notes(),
        can_read_todos: scopes.can_read_todos(),
        can_write_todos: scopes.can_write_todos(),
        can_delete_todos: scopes.can_delete_todos(),
        // Essential MCP v1.0 does not expose create/delete tools for notes or recordings.
        can_create_capture: false,
        can_delete_capture: false,
    }
}

/// Async service facade for live Essential Space MCP operations.
#[derive(Clone)]
pub struct McpWorkspaceService {
    client: EssentialMcpClient,
    pending_oauth: Arc<Mutex<Option<PendingOAuthFlow>>>,
}

impl std::fmt::Debug for McpWorkspaceService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpWorkspaceService")
            .field("endpoint", &self.client.endpoint())
            .finish()
    }
}

impl McpWorkspaceService {
    /// Construct a live service backed by the OS credential store (`keyring`).
    pub fn new_default() -> Result<Self, String> {
        let store: Arc<dyn TokenStore> = Arc::new(OsKeyringStore::default());
        Self::with_token_store(store)
    }

    /// Construct a service backed by a custom [`TokenStore`] (used in tests).
    pub fn with_token_store(store: Arc<dyn TokenStore>) -> Result<Self, String> {
        let client = EssentialMcpClient::new(store).map_err(|err| err.to_string())?;
        Ok(Self {
            client,
            pending_oauth: Arc::new(Mutex::new(None)),
        })
    }

    /// True when an OAuth session exists in memory or the OS keyring.
    pub async fn is_connected(&self) -> bool {
        self.client.current_session().await.is_some()
    }

    /// Current sync status derived from the active OAuth session, if any.
    pub async fn sync_info(&self) -> Option<SyncInfo> {
        let session = self.client.current_session().await?;
        Some(SyncInfo {
            connected: true,
            mode_label: MCP_CONNECTED_MODE_LABEL,
            note: MCP_CONNECTED_NOTE,
            capabilities: capabilities_from_scopes(&session.scopes),
        })
    }

    /// Start an OAuth 2.1 PKCE login flow.
    ///
    /// Attempts to bind a local `127.0.0.1:0` loopback port and open the
    /// default browser; also stores the pending PKCE flow so pasting the
    /// callback URL manually always works (e.g. over remote control).
    pub async fn start_oauth(
        &self,
        open_browser: bool,
    ) -> Result<(McpOAuthPrompt, Option<tokio::net::TcpListener>), String> {
        let (listener, redirect_uri) = if open_browser {
            match bind_loopback_listener().await {
                Ok((l, uri)) => (Some(l), uri),
                Err(_) => (None, MANUAL_REDIRECT_URI.to_owned()),
            }
        } else {
            (None, MANUAL_REDIRECT_URI.to_owned())
        };

        let flow = begin_oauth_flow(self.client.http(), self.client.endpoint(), &redirect_uri)
            .await
            .map_err(|err| err.to_string())?;

        let auth_url = flow.auth_url.clone();
        let loopback_active = listener.is_some();
        {
            let mut guard = self.pending_oauth.lock().await;
            *guard = Some(flow);
        }

        if open_browser {
            open_browser_best_effort(&auth_url);
        }

        Ok((
            McpOAuthPrompt {
                auth_url,
                redirect_uri,
                loopback_active,
            },
            listener,
        ))
    }

    /// Wait on an active loopback listener and finish exchanging the code.
    pub async fn finish_loopback_oauth(
        &self,
        listener: tokio::net::TcpListener,
    ) -> Result<McpWorkspaceSnapshot, String> {
        let callback_url = await_loopback_callback(listener, Duration::from_secs(240))
            .await
            .map_err(|err| err.to_string())?;
        self.complete_oauth_callback(&callback_url).await
    }

    /// Complete an in-flight OAuth flow using a pasted callback URL or code.
    pub async fn complete_oauth_callback(
        &self,
        callback_input: &str,
    ) -> Result<McpWorkspaceSnapshot, String> {
        let flow = {
            let guard = self.pending_oauth.lock().await;
            guard.clone()
        }
        .ok_or_else(|| "No active OAuth sign-in flow — click Connect first".to_owned())?;

        let code = parse_callback_input(callback_input, &flow.state, &flow.issuer)
            .map_err(|err| err.to_string())?;

        let session = exchange_code(self.client.http(), &flow, &code)
            .await
            .map_err(|err| err.to_string())?;

        self.client
            .set_session(session)
            .await
            .map_err(|err| err.to_string())?;

        {
            let mut guard = self.pending_oauth.lock().await;
            *guard = None;
        }

        self.sync_workspace().await
    }

    /// Clear any pending uncompleted OAuth flow.
    pub async fn cancel_pending_oauth(&self) {
        let mut guard = self.pending_oauth.lock().await;
        *guard = None;
    }

    /// Revoke token (best-effort) and clear OS keyring credentials.
    pub async fn disconnect(&self) -> Result<(), String> {
        self.cancel_pending_oauth().await;
        self.client
            .disconnect()
            .await
            .map_err(|err| err.to_string())
    }

    /// Run `essential_health` and return a human-readable diagnostic line.
    pub async fn check_health(&self) -> Result<String, String> {
        let health = self.client.health().await.map_err(|err| err.to_string())?;
        Ok(match health.server_time {
            Some(t) => format!("Essential MCP reachable · server UTC {t}"),
            None => "Essential MCP reachable".to_owned(),
        })
    }

    /// Fetch live recordings, notes, and confirmed todos according to granted scopes.
    pub async fn sync_workspace(&self) -> Result<McpWorkspaceSnapshot, String> {
        let session = self
            .client
            .current_session()
            .await
            .ok_or_else(|| McpError::NotConnected.to_string())?;
        let scopes = session.scopes.clone();
        let capabilities = capabilities_from_scopes(&scopes);

        let mut warnings = Vec::new();
        let server_label = match self.client.initialize().await {
            Ok(info) => format!("{} {}", info.name, info.version),
            Err(McpError::Unauthorized(msg)) => {
                return Err(McpError::Unauthorized(msg).to_string());
            }
            Err(err) => {
                warnings.push(format!("initialize: {err}"));
                "Essential 1.0".to_owned()
            }
        };

        let mut captures = Vec::new();
        if scopes.can_read_records() {
            match self.client.list_records(50, None).await {
                Ok(page) => captures.extend(page.items.into_iter().map(record_item_to_capture)),
                Err(McpError::Unauthorized(msg)) => {
                    return Err(McpError::Unauthorized(msg).to_string());
                }
                Err(err) => warnings.push(format!("recordings: {err}")),
            }
        }
        if scopes.can_read_notes() {
            match self.client.list_notes(50, None).await {
                Ok(page) => captures.extend(page.items.into_iter().map(note_item_to_capture)),
                Err(McpError::Unauthorized(msg)) => {
                    return Err(McpError::Unauthorized(msg).to_string());
                }
                Err(err) => warnings.push(format!("notes: {err}")),
            }
        }

        let tasks = if scopes.can_read_todos() {
            match self.client.list_todos(None, None, 100, None).await {
                Ok(page) => page.items.into_iter().map(todo_item_to_task).collect(),
                Err(McpError::Unauthorized(msg)) => {
                    return Err(McpError::Unauthorized(msg).to_string());
                }
                Err(err) => {
                    warnings.push(format!("todos: {err}"));
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };

        Ok(McpWorkspaceSnapshot {
            captures,
            tasks,
            granted_scopes: scopes.display_list(),
            server_label,
            capabilities,
            warnings,
        })
    }

    /// Lazy-load full details for a selected recording or note.
    pub async fn fetch_capture_detail(
        &self,
        capture_id: &str,
        kind: ServiceCaptureKind,
    ) -> Result<CaptureDetailRecord, String> {
        match kind {
            ServiceCaptureKind::Voice => {
                let detail = self
                    .client
                    .get_record_summary(capture_id)
                    .await
                    .map_err(|err| err.to_string())?;
                Ok(record_detail_to_payload(detail))
            }
            ServiceCaptureKind::Note => {
                let detail = self
                    .client
                    .get_note(capture_id)
                    .await
                    .map_err(|err| err.to_string())?;
                Ok(note_detail_to_payload(detail))
            }
            ServiceCaptureKind::Screenshot | ServiceCaptureKind::Web => {
                Err("Capture kind is not backed by an Essential MCP detail endpoint".to_owned())
            }
        }
    }

    /// Load one paginated transcript chunk for a recording (`records_read`).
    pub async fn fetch_transcript(
        &self,
        record_id: &str,
        offset: u64,
    ) -> Result<TranscriptChunkRecord, String> {
        let page = self
            .client
            .get_record_transcript(record_id, offset, 12_000)
            .await
            .map_err(|err| err.to_string())?;
        Ok(TranscriptChunkRecord {
            capture_id: page.record_id,
            text: page.text,
            next_offset: page.next_offset,
            has_more: page.has_more,
        })
    }

    /// Run live remote search (`essential_search` + `essential_list_todos(query)`).
    pub async fn search_remote(&self, query: &str) -> Result<McpSearchPayload, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(McpSearchPayload {
                query: String::new(),
                captures: Vec::new(),
                tasks: Vec::new(),
            });
        }
        let scopes = self
            .client
            .granted_scopes()
            .await
            .ok_or_else(|| McpError::NotConnected.to_string())?;

        let captures = if scopes.can_search() {
            let page = self
                .client
                .search(trimmed, "all", 25, None)
                .await
                .map_err(|err| err.to_string())?;
            page.items
                .into_iter()
                .map(|hit| CaptureRecord {
                    id: hit.id,
                    kind: if hit.item_type.eq_ignore_ascii_case("note") {
                        ServiceCaptureKind::Note
                    } else {
                        ServiceCaptureKind::Voice
                    },
                    title: hit.title,
                    summary: hit.excerpt,
                    body: String::new(),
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
                    created_label: compact_timestamp(&hit.created_at),
                    created_at: normalize_timestamp(&hit.created_at),
                    deleted_at: None,
                })
                .collect()
        } else {
            Vec::new()
        };

        let tasks = if scopes.can_read_todos() {
            let page = self
                .client
                .list_todos(None, Some(trimmed), 25, None)
                .await
                .map_err(|err| err.to_string())?;
            page.items.into_iter().map(todo_item_to_task).collect()
        } else {
            Vec::new()
        };

        Ok(McpSearchPayload {
            query: trimmed.to_owned(),
            captures,
            tasks,
        })
    }

    /// Create a confirmed Essential todo (`todos_write`) with a fresh UUID idempotency key.
    pub async fn create_todo(
        &self,
        content: String,
        priority: Option<&str>,
        due_hint: Option<String>,
        record_id: Option<String>,
    ) -> Result<TaskRecord, String> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            return Err("Todo content cannot be empty".to_owned());
        }
        let req = CreateTodoRequest {
            content: trimmed.chars().take(500).collect(),
            idempotency_key: Uuid::new_v4().to_string(),
            priority: priority
                .map(TodoPriority::from_wire)
                .unwrap_or(TodoPriority::Medium),
            due_date: None,
            due_hint: due_hint
                .map(|s| s.trim().chars().take(200).collect::<String>())
                .filter(|s| !s.is_empty()),
            record_id,
        };
        let created = self
            .client
            .create_todo(&req)
            .await
            .map_err(|err| err.to_string())?;
        Ok(todo_item_to_task(created))
    }

    /// Accept one pending AI todo suggestion from a recording (`todos_write`).
    pub async fn accept_todo_suggestion(
        &self,
        record_id: &str,
        suggestion_id: &str,
    ) -> Result<TaskRecord, String> {
        let accepted = self
            .client
            .accept_todo_suggestion(record_id, suggestion_id)
            .await
            .map_err(|err| err.to_string())?;
        Ok(todo_item_to_task(accepted))
    }

    /// Complete or reopen a confirmed todo (`todos_write`).
    pub async fn toggle_todo(
        &self,
        todo_id: &str,
        currently_completed: bool,
        expected_updated_at: Option<String>,
    ) -> Result<TaskRecord, String> {
        let updated = if !currently_completed {
            self.client
                .complete_todo(todo_id)
                .await
                .map_err(|err| err.to_string())?
        } else {
            let expected = expected_updated_at.ok_or_else(|| {
                "Missing updatedAt timestamp needed to reopen todo — sync and retry".to_owned()
            })?;
            self.client
                .update_todo(&UpdateTodoRequest {
                    todo_id: todo_id.to_owned(),
                    expected_updated_at: expected,
                    content: None,
                    priority: None,
                    due_date: None,
                    due_hint: None,
                    status: Some("OPEN".to_owned()),
                })
                .await
                .map_err(|err| err.to_string())?
        };
        Ok(todo_item_to_task(updated))
    }

    /// Soft-delete a confirmed todo (`todos_delete`, requires `expectedUpdatedAt`).
    pub async fn delete_todo(
        &self,
        todo_id: &str,
        expected_updated_at: Option<String>,
    ) -> Result<(), String> {
        let expected = expected_updated_at.ok_or_else(|| {
            "Missing updatedAt timestamp needed to delete todo — sync and retry".to_owned()
        })?;
        self.client
            .delete_todo(todo_id, &expected)
            .await
            .map_err(|err| err.to_string())
    }
}

// ---------------------------------------------------------------------------
// Wire-to-service record mappers
// ---------------------------------------------------------------------------

fn record_item_to_capture(item: EssentialRecordItem) -> CaptureRecord {
    CaptureRecord {
        id: item.id,
        kind: ServiceCaptureKind::Voice,
        title: item.title,
        summary: item.summary_preview,
        body: String::new(),
        audio_duration: item.audio_duration,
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
        created_label: compact_timestamp(&item.created_at),
        created_at: normalize_timestamp(&item.created_at),
        deleted_at: None,
    }
}

fn note_item_to_capture(item: EssentialNoteItem) -> CaptureRecord {
    let attachment_note = if item.attachment_count > 0 {
        Some(format!(
            "{} attachment{} (metadata only)",
            item.attachment_count,
            if item.attachment_count == 1 { "" } else { "s" }
        ))
    } else {
        None
    };
    CaptureRecord {
        id: item.id,
        kind: ServiceCaptureKind::Note,
        title: item.title,
        summary: item.body_preview.clone(),
        body: item.body_preview,
        audio_duration: None,
        image_caption: attachment_note,
        image_asset: None,
        audio_path: None,
        transcript: None,
        ai_status: crate::services::DEFAULT_AI_STATUS.to_owned(),
        ai_discarded_image: false,
        tags: Vec::new(),
        links: Vec::new(),
        collection_ids: Vec::new(),
        related_ids: Vec::new(),
        created_label: compact_timestamp(&item.created_at),
        created_at: normalize_timestamp(&item.created_at),
        deleted_at: None,
    }
}

fn todo_item_to_task(item: EssentialTodoItem) -> TaskRecord {
    let status = if item.status.eq_ignore_ascii_case("DONE") {
        ServiceTaskStatus::Completed
    } else {
        ServiceTaskStatus::Upcoming
    };
    let due_at = item.due_date.as_deref().and_then(normalize_timestamp);
    let due_label = if status == ServiceTaskStatus::Completed {
        "Done".to_owned()
    } else if let Some(hint) = item.due_hint.filter(|s| !s.trim().is_empty()) {
        hint
    } else if let Some(date) = item.due_date.filter(|s| !s.trim().is_empty()) {
        compact_timestamp(&date)
    } else {
        "No due date".to_owned()
    };

    TaskRecord {
        id: item.id,
        title: item.content,
        due_label,
        status,
        capture_id: item.record_id,
        priority: Some(item.priority.as_wire().to_owned()),
        updated_at: item.updated_at,
        due_at,
    }
}

fn record_detail_to_payload(detail: EssentialRecordDetail) -> CaptureDetailRecord {
    CaptureDetailRecord {
        capture_id: detail.record_id,
        title: detail.title,
        summary: detail.summary,
        body: String::new(),
        key_points: detail.key_points,
        audio_duration: detail.audio_duration,
        attachments: Vec::new(),
        linked_capture_ids: Vec::new(),
        todo_suggestions: detail
            .todo_suggestions
            .into_iter()
            .map(|s| TodoSuggestionRecord {
                suggestion_id: s.suggestion_id,
                record_id: s.record_id,
                content: s.content,
                priority: s.priority,
                due_label: s
                    .due_hint
                    .or(s.due_date)
                    .unwrap_or_else(|| "Suggested".to_owned()),
            })
            .collect(),
        confirmed_todos: detail
            .confirmed_todos
            .into_iter()
            .map(todo_item_to_task)
            .collect(),
    }
}

fn note_detail_to_payload(detail: EssentialNoteDetail) -> CaptureDetailRecord {
    let attachments = detail
        .attachments
        .into_iter()
        .map(|a| match a.mime_type {
            Some(mime) => format!("{} ({mime})", a.name),
            None => a.name,
        })
        .collect();
    CaptureDetailRecord {
        capture_id: detail.note_id,
        title: detail.title,
        summary: String::new(),
        body: detail.body,
        key_points: Vec::new(),
        audio_duration: None,
        attachments,
        linked_capture_ids: detail.linked_record_ids,
        todo_suggestions: Vec::new(),
        confirmed_todos: Vec::new(),
    }
}

fn compact_timestamp(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Essential".to_owned();
    }
    // Trim ISO-8601 `2026-12-07T11:10:11Z` into `2026-12-07 11:10` for calm display.
    if trimmed.len() >= 16 && trimmed.as_bytes().get(10) == Some(&b'T') {
        format!("{} {}", &trimmed[..10], &trimmed[11..16])
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_reflect_exact_essential_oauth_scopes() {
        let read_only =
            capabilities_from_scopes(&GrantedScopes::from_scope_string("records_read notes_read"));
        assert!(read_only.read_only);
        assert!(!read_only.local_full);
        assert!(read_only.can_read_records);
        assert!(read_only.can_read_notes);
        assert!(!read_only.can_write_todos);
        assert!(!read_only.can_delete_todos);
        assert!(!read_only.can_create_capture);
        assert!(!read_only.can_delete_capture);

        let with_todos = capabilities_from_scopes(&GrantedScopes::from_scope_string(
            "search_read records_read notes_read todos_read todos_write todos_delete",
        ));
        assert!(!with_todos.read_only);
        assert!(with_todos.can_search_remote);
        assert!(with_todos.can_write_todos);
        assert!(with_todos.can_delete_todos);
        // Notes/recordings stay read-only even with all scopes granted.
        assert!(!with_todos.can_create_capture);
        assert!(!with_todos.can_delete_capture);
    }

    #[test]
    fn todo_mapper_preserves_updated_at_priority_and_status() {
        let task = todo_item_to_task(EssentialTodoItem {
            id: "todo-1".to_owned(),
            content: "Review Essential MCP".to_owned(),
            status: "OPEN".to_owned(),
            priority: TodoPriority::High,
            due_date: Some("2026-12-08T14:30:00".to_owned()),
            due_hint: None,
            record_id: Some("rec-1".to_owned()),
            updated_at: Some("2026-12-07T11:00:00Z".to_owned()),
            created_at: None,
            raw_json: "{}".to_owned(),
        });
        assert_eq!(task.status, ServiceTaskStatus::Upcoming);
        assert_eq!(task.due_label, "2026-12-08 14:30");
        assert_eq!(task.priority.as_deref(), Some("HIGH"));
        assert_eq!(task.updated_at.as_deref(), Some("2026-12-07T11:00:00Z"));
        assert_eq!(task.due_at.as_deref(), Some("2026-12-08T14:30:00"));
    }

    #[test]
    fn compact_timestamp_formats_iso_cleanly() {
        assert_eq!(
            compact_timestamp("2026-12-07T11:10:11Z"),
            "2026-12-07 11:10"
        );
        assert_eq!(compact_timestamp(""), "Essential");
    }
}
