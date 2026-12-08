//! Stateless HTTP JSON-RPC 2.0 client for all 13 Essential Space MCP v1.0
//! tools (`docs/MCP_SPEC.md`).
//!
//! Handles automatic OAuth token refresh (proactively before expiry and once on
//! HTTP `401`), optimistic-concurrency `409` conflict mapping, and forgiving
//! parsing of MCP `CallToolResult` payloads (`structuredContent` or JSON text
//! inside `content[]`).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::keyring::TokenStore;
use super::oauth;
use super::types::{
    CreateTodoRequest, DEFAULT_MCP_ENDPOINT, EssentialAttachmentMeta, EssentialNoteDetail,
    EssentialNoteItem, EssentialPage, EssentialRecordDetail, EssentialRecordItem,
    EssentialSearchHit, EssentialTodoItem, EssentialTodoSuggestion, EssentialTranscriptPage,
    GrantedScopes, HealthResult, MCP_PROTOCOL_VERSION, McpError, OAuthSession, SCOPE_NOTES_READ,
    SCOPE_RECORDS_READ, SCOPE_SEARCH_READ, SCOPE_TODOS_DELETE, SCOPE_TODOS_READ, SCOPE_TODOS_WRITE,
    ServerInfo, TodoPriority, UpdateTodoRequest, format_duration_secs, str_field, u64_field,
};

/// Seconds before token expiry at which we proactively refresh.
const REFRESH_LEEWAY_SECS: u64 = 60;

/// Live HTTP client for Essential Space MCP v1.0 (`https://mcp.essential.com/mcp`).
#[derive(Clone)]
pub struct EssentialMcpClient {
    http: reqwest::Client,
    endpoint: String,
    store: Arc<dyn TokenStore>,
    session: Arc<Mutex<Option<OAuthSession>>>,
    next_id: Arc<AtomicU64>,
}

impl EssentialMcpClient {
    /// Create a client bound to `DEFAULT_MCP_ENDPOINT` and the provided token store.
    pub fn new(store: Arc<dyn TokenStore>) -> Result<Self, McpError> {
        Self::with_endpoint(DEFAULT_MCP_ENDPOINT, store)
    }

    /// Create a client bound to a custom endpoint URL (e.g. local mock server).
    pub fn with_endpoint(
        endpoint: impl Into<String>,
        store: Arc<dyn TokenStore>,
    ) -> Result<Self, McpError> {
        let http = reqwest::Client::builder()
            .user_agent("open-essential/0.1.0")
            .timeout(std::time::Duration::from_secs(25))
            .build()
            .map_err(|err| McpError::Network(err.to_string()))?;

        // Load honestly: `Ok(None)` (keyring NoEntry) means signed out, but a
        // real keyring failure must surface instead of masquerading as one.
        let cached = store.load()?;
        Ok(Self {
            http,
            endpoint: endpoint.into(),
            store,
            session: Arc::new(Mutex::new(cached)),
            next_id: Arc::new(AtomicU64::new(1)),
        })
    }

    /// Underlying HTTP client (shared with OAuth helper calls).
    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Configured MCP endpoint URL.
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Return the currently stored session metadata (if connected).
    /// A token-store failure is logged, not silently reported as signed out.
    pub async fn current_session(&self) -> Option<OAuthSession> {
        let mut guard = self.session.lock().await;
        if guard.is_none() {
            match self.store.load() {
                Ok(Some(loaded)) => *guard = Some(loaded),
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(%err, "failed to load stored MCP session from token store");
                }
            }
        }
        guard.clone()
    }

    /// Store a newly authenticated OAuth session in memory and OS keyring.
    pub async fn set_session(&self, session: OAuthSession) -> Result<(), McpError> {
        self.store.save(&session)?;
        let mut guard = self.session.lock().await;
        *guard = Some(session);
        Ok(())
    }

    /// Revoke the active session (best-effort) and clear memory + OS keyring.
    pub async fn disconnect(&self) -> Result<(), McpError> {
        let existing = {
            let mut guard = self.session.lock().await;
            guard.take()
        };
        if let Some(session) = existing
            && let Err(err) = oauth::revoke_session(&self.http, &session).await
        {
            tracing::warn!(%err, "Essential MCP token revocation failed during disconnect");
        }
        self.store.clear()?;
        Ok(())
    }

    /// Granted scopes for the active session, if connected.
    pub async fn granted_scopes(&self) -> Option<GrantedScopes> {
        self.current_session().await.map(|s| s.scopes)
    }

    async fn require_scope(&self, scope: &'static str) -> Result<(), McpError> {
        let session = self.current_session().await.ok_or(McpError::NotConnected)?;
        if session.scopes.has(scope) {
            Ok(())
        } else {
            Err(McpError::InsufficientScope(scope))
        }
    }

    async fn valid_session(&self, force_refresh: bool) -> Result<OAuthSession, McpError> {
        let mut guard = self.session.lock().await;
        if guard.is_none() {
            *guard = self.store.load()?;
        }
        let current = guard.clone().ok_or(McpError::NotConnected)?;
        if !force_refresh && !current.is_expiring_within(REFRESH_LEEWAY_SECS) {
            return Ok(current);
        }
        let refreshed = oauth::refresh_session(&self.http, &current).await?;
        self.store.save(&refreshed)?;
        *guard = Some(refreshed.clone());
        Ok(refreshed)
    }

    /// Send one JSON-RPC 2.0 request to the MCP endpoint with automatic `401` retry.
    async fn jsonrpc(&self, method: &str, params: Value) -> Result<Value, McpError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let envelope = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });

        for attempt in 0..2 {
            let session = self.valid_session(attempt > 0).await?;
            let resp = self
                .http
                .post(&session.endpoint)
                .bearer_auth(&session.access_token)
                .header("Accept", "application/json, text/event-stream")
                .header("MCP-Protocol-Version", MCP_PROTOCOL_VERSION)
                .json(&envelope)
                .send()
                .await
                .map_err(|err| McpError::Network(err.to_string()))?;

            let status = resp.status();
            if status == reqwest::StatusCode::UNAUTHORIZED {
                if attempt == 0 && session.refresh_token.is_some() {
                    continue;
                }
                let body = resp.text().await.unwrap_or_default();
                return Err(McpError::Unauthorized(body));
            }
            if status == reqwest::StatusCode::CONFLICT {
                let body = resp.text().await.unwrap_or_default();
                return Err(McpError::Conflict409(body));
            }

            let raw_body = resp
                .text()
                .await
                .map_err(|err| McpError::Network(err.to_string()))?;
            if !status.is_success() {
                return Err(McpError::Protocol(format!(
                    "HTTP {} for {method}: {}",
                    status.as_u16(),
                    raw_body.chars().take(240).collect::<String>()
                )));
            }

            let parsed: Value = parse_jsonrpc_body(&raw_body)?;
            if let Some(err) = parsed.get("error") {
                let msg = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown JSON-RPC error");
                let code = err.get("code").and_then(Value::as_i64).unwrap_or(0);
                if msg.contains("409") || msg.to_ascii_lowercase().contains("conflict") {
                    return Err(McpError::Conflict409(msg.to_owned()));
                }
                return Err(McpError::Protocol(format!("JSON-RPC {code}: {msg}")));
            }

            return parsed
                .get("result")
                .cloned()
                .ok_or_else(|| McpError::Protocol(format!("missing result for {method}")));
        }

        Err(McpError::Unauthorized(
            "failed after token refresh retry".to_owned(),
        ))
    }

    /// Invoke one MCP tool via `tools/call` and extract its structured JSON payload.
    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<Value, McpError> {
        let result = self
            .jsonrpc(
                "tools/call",
                json!({
                    "name": name,
                    "arguments": arguments,
                }),
            )
            .await?;
        extract_tool_payload(&result)
    }

    // -----------------------------------------------------------------------
    // Handshake & diagnostics
    // -----------------------------------------------------------------------

    /// Run MCP `initialize` and return server info.
    pub async fn initialize(&self) -> Result<ServerInfo, McpError> {
        let result = self
            .jsonrpc(
                "initialize",
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": {
                        "name": "open-essential",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }),
            )
            .await?;
        let server_info = result.get("serverInfo").unwrap_or(&Value::Null);
        Ok(ServerInfo {
            name: str_field(server_info, &["name"]).unwrap_or_else(|| "Essential".to_owned()),
            version: str_field(server_info, &["version"]).unwrap_or_else(|| "1.0".to_owned()),
            protocol_version: str_field(&result, &["protocolVersion"])
                .unwrap_or_else(|| MCP_PROTOCOL_VERSION.to_owned()),
        })
    }

    /// Call `essential_health` to verify reachability and UTC server time.
    pub async fn health(&self) -> Result<HealthResult, McpError> {
        let payload = self.call_tool("essential_health", json!({})).await?;
        let server_time = str_field(
            &payload,
            &["serverTime", "server_time", "utcTime", "time", "timestamp"],
        );
        Ok(HealthResult {
            reachable: true,
            server_time,
            raw_json: payload.to_string(),
        })
    }

    // -----------------------------------------------------------------------
    // Search
    // -----------------------------------------------------------------------

    /// Call `essential_search` across recordings and/or notes (`search_read`).
    pub async fn search(
        &self,
        query: &str,
        item_type: &str,
        limit: u32,
        cursor: Option<&str>,
    ) -> Result<EssentialPage<EssentialSearchHit>, McpError> {
        self.require_scope(SCOPE_SEARCH_READ).await?;
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(EssentialPage::default());
        }
        let mut args = json!({
            "query": trimmed.chars().take(200).collect::<String>(),
            "type": item_type,
            "limit": limit.clamp(1, 50),
        });
        if let Some(c) = cursor {
            args["cursor"] = json!(c);
        }
        let payload = self.call_tool("essential_search", args).await?;
        Ok(parse_search_page(&payload))
    }

    // -----------------------------------------------------------------------
    // Recordings (read-only)
    // -----------------------------------------------------------------------

    /// Call `essential_list_records` (`records_read`).
    pub async fn list_records(
        &self,
        limit: u32,
        cursor: Option<&str>,
    ) -> Result<EssentialPage<EssentialRecordItem>, McpError> {
        self.require_scope(SCOPE_RECORDS_READ).await?;
        let mut args = json!({ "limit": limit.clamp(1, 50) });
        if let Some(c) = cursor {
            args["cursor"] = json!(c);
        }
        let payload = self.call_tool("essential_list_records", args).await?;
        Ok(parse_records_page(&payload))
    }

    /// Call `essential_get_record_summary` (`records_read`).
    pub async fn get_record_summary(
        &self,
        record_id: &str,
    ) -> Result<EssentialRecordDetail, McpError> {
        self.require_scope(SCOPE_RECORDS_READ).await?;
        let payload = self
            .call_tool(
                "essential_get_record_summary",
                json!({ "recordId": record_id }),
            )
            .await?;
        Ok(parse_record_detail(record_id, &payload))
    }

    /// Call `essential_get_record_transcript` (`records_read`).
    pub async fn get_record_transcript(
        &self,
        record_id: &str,
        offset: u64,
        max_chars: u32,
    ) -> Result<EssentialTranscriptPage, McpError> {
        self.require_scope(SCOPE_RECORDS_READ).await?;
        let payload = self
            .call_tool(
                "essential_get_record_transcript",
                json!({
                    "recordId": record_id,
                    "offset": offset,
                    "maxChars": max_chars.clamp(1, 20_000),
                }),
            )
            .await?;
        Ok(parse_transcript_page(record_id, offset, &payload))
    }

    // -----------------------------------------------------------------------
    // Notes (read-only)
    // -----------------------------------------------------------------------

    /// Call `essential_list_notes` (`notes_read`).
    pub async fn list_notes(
        &self,
        limit: u32,
        cursor: Option<&str>,
    ) -> Result<EssentialPage<EssentialNoteItem>, McpError> {
        self.require_scope(SCOPE_NOTES_READ).await?;
        let mut args = json!({ "limit": limit.clamp(1, 50) });
        if let Some(c) = cursor {
            args["cursor"] = json!(c);
        }
        let payload = self.call_tool("essential_list_notes", args).await?;
        Ok(parse_notes_page(&payload))
    }

    /// Call `essential_get_note` (`notes_read`).
    pub async fn get_note(&self, note_id: &str) -> Result<EssentialNoteDetail, McpError> {
        self.require_scope(SCOPE_NOTES_READ).await?;
        let payload = self
            .call_tool("essential_get_note", json!({ "noteId": note_id }))
            .await?;
        Ok(parse_note_detail(note_id, &payload))
    }

    // -----------------------------------------------------------------------
    // Todos (read + scoped write/delete)
    // -----------------------------------------------------------------------

    /// Call `essential_list_todos` (`todos_read`).
    pub async fn list_todos(
        &self,
        status: Option<&str>,
        query: Option<&str>,
        limit: u32,
        cursor: Option<&str>,
    ) -> Result<EssentialPage<EssentialTodoItem>, McpError> {
        self.require_scope(SCOPE_TODOS_READ).await?;
        let mut args = json!({ "limit": limit.clamp(1, 100) });
        if let Some(st) = status {
            args["status"] = json!(st);
        }
        if let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) {
            args["query"] = json!(q.chars().take(200).collect::<String>());
        }
        if let Some(c) = cursor {
            args["cursor"] = json!(c);
        }
        let payload = self.call_tool("essential_list_todos", args).await?;
        Ok(parse_todos_page(&payload))
    }

    /// Call `essential_create_todo` (`todos_write`).
    pub async fn create_todo(
        &self,
        req: &CreateTodoRequest,
    ) -> Result<EssentialTodoItem, McpError> {
        self.require_scope(SCOPE_TODOS_WRITE).await?;
        let mut args = json!({
            "content": req.content,
            "idempotencyKey": req.idempotency_key,
            "priority": req.priority.as_wire(),
        });
        if let Some(due_date) = &req.due_date {
            args["dueDate"] = json!(due_date);
        }
        if let Some(due_hint) = &req.due_hint {
            args["dueHint"] = json!(due_hint);
        }
        if let Some(record_id) = &req.record_id {
            args["recordId"] = json!(record_id);
        }
        let payload = self.call_tool("essential_create_todo", args).await?;
        let item_obj = payload.get("todo").unwrap_or(&payload);
        Ok(parse_todo_item(item_obj))
    }

    /// Call `essential_accept_todo_suggestion` (`todos_write`).
    pub async fn accept_todo_suggestion(
        &self,
        record_id: &str,
        suggestion_id: &str,
    ) -> Result<EssentialTodoItem, McpError> {
        self.require_scope(SCOPE_TODOS_WRITE).await?;
        let payload = self
            .call_tool(
                "essential_accept_todo_suggestion",
                json!({
                    "recordId": record_id,
                    "suggestionId": suggestion_id,
                }),
            )
            .await?;
        let item_obj = payload.get("todo").unwrap_or(&payload);
        Ok(parse_todo_item(item_obj))
    }

    /// Call `essential_complete_todo` (`todos_write`).
    pub async fn complete_todo(&self, todo_id: &str) -> Result<EssentialTodoItem, McpError> {
        self.require_scope(SCOPE_TODOS_WRITE).await?;
        let payload = self
            .call_tool("essential_complete_todo", json!({ "todoId": todo_id }))
            .await?;
        let item_obj = payload.get("todo").unwrap_or(&payload);
        Ok(parse_todo_item(item_obj))
    }

    /// Call `essential_update_todo` (`todos_write`, optimistic concurrency).
    pub async fn update_todo(
        &self,
        req: &UpdateTodoRequest,
    ) -> Result<EssentialTodoItem, McpError> {
        self.require_scope(SCOPE_TODOS_WRITE).await?;
        let mut args = json!({
            "todoId": req.todo_id,
            "expectedUpdatedAt": req.expected_updated_at,
        });
        if let Some(content) = &req.content {
            args["content"] = json!(content);
        }
        if let Some(priority) = req.priority {
            args["priority"] = json!(priority.as_wire());
        }
        if let Some(status) = &req.status {
            args["status"] = json!(status);
        }
        if let Some(due_date) = &req.due_date {
            args["dueDate"] = match due_date {
                Some(v) => json!(v),
                None => Value::Null,
            };
        }
        if let Some(due_hint) = &req.due_hint {
            args["dueHint"] = match due_hint {
                Some(v) => json!(v),
                None => Value::Null,
            };
        }
        let payload = self.call_tool("essential_update_todo", args).await?;
        let item_obj = payload.get("todo").unwrap_or(&payload);
        Ok(parse_todo_item(item_obj))
    }

    /// Call `essential_delete_todo` (`todos_delete`, optimistic concurrency).
    pub async fn delete_todo(
        &self,
        todo_id: &str,
        expected_updated_at: &str,
    ) -> Result<(), McpError> {
        self.require_scope(SCOPE_TODOS_DELETE).await?;
        let _ = self
            .call_tool(
                "essential_delete_todo",
                json!({
                    "todoId": todo_id,
                    "expectedUpdatedAt": expected_updated_at,
                }),
            )
            .await?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Resilient JSON-RPC & CallToolResult parsing
// ---------------------------------------------------------------------------

fn parse_jsonrpc_body(raw: &str) -> Result<Value, McpError> {
    if let Ok(v) = serde_json::from_str::<Value>(raw) {
        return Ok(v);
    }
    // Graceful fallback if the gateway ever responds with SSE `data:` frames.
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("data:") {
            let trimmed = rest.trim();
            if !trimmed.is_empty()
                && let Ok(v) = serde_json::from_str::<Value>(trimmed)
            {
                return Ok(v);
            }
        }
    }
    Err(McpError::Protocol(format!(
        "non-JSON response body: {}",
        raw.chars().take(200).collect::<String>()
    )))
}

/// Extract structured JSON from an MCP `CallToolResult`.
pub(crate) fn extract_tool_payload(result: &Value) -> Result<Value, McpError> {
    let is_error = result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let text_joined = result
        .get("content")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();

    if is_error {
        let lower = text_joined.to_ascii_lowercase();
        if lower.contains("409") || lower.contains("conflict") {
            return Err(McpError::Conflict409(text_joined));
        }
        if lower.contains("401") || lower.contains("unauthorized") {
            return Err(McpError::Unauthorized(text_joined));
        }
        return Err(McpError::Protocol(if text_joined.is_empty() {
            "tool call returned isError=true".to_owned()
        } else {
            text_joined
        }));
    }

    if let Some(structured) = result.get("structuredContent")
        && !structured.is_null()
    {
        return Ok(structured.clone());
    }

    if !text_joined.trim().is_empty() {
        if let Ok(parsed) = serde_json::from_str::<Value>(text_joined.trim()) {
            return Ok(parsed);
        }
        return Ok(json!({ "text": text_joined }));
    }

    Ok(result.clone())
}

fn find_items_array<'a>(payload: &'a Value, keys: &[&str]) -> &'a [Value] {
    if let Some(arr) = payload.as_array() {
        return arr;
    }
    for key in keys {
        if let Some(arr) = payload.get(*key).and_then(Value::as_array) {
            return arr;
        }
    }
    &[]
}

fn next_cursor_field(payload: &Value) -> Option<String> {
    str_field(payload, &["nextCursor", "next_cursor", "cursor"])
}

fn extract_audio_duration(obj: &Value) -> Option<String> {
    if let Some(label) = str_field(
        obj,
        &[
            "audioDuration",
            "audio_duration",
            "durationLabel",
            "duration",
        ],
    ) {
        return Some(label);
    }
    if let Some(secs) = u64_field(
        obj,
        &[
            "durationSeconds",
            "duration_seconds",
            "audioDurationSeconds",
        ],
    ) {
        return Some(format_duration_secs(secs));
    }
    if let Some(ms) = u64_field(obj, &["durationMs", "duration_ms"]) {
        return Some(format_duration_secs(ms / 1000));
    }
    if let Some(audio) = obj.get("audio").or_else(|| obj.get("audioMetadata")) {
        return extract_audio_duration(audio);
    }
    None
}

pub(crate) fn parse_records_page(payload: &Value) -> EssentialPage<EssentialRecordItem> {
    let items = find_items_array(payload, &["records", "items", "results", "data"])
        .iter()
        .map(|obj| EssentialRecordItem {
            id: str_field(obj, &["recordId", "record_id", "id"]).unwrap_or_default(),
            title: str_field(obj, &["title", "name"])
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Untitled recording".to_owned()),
            summary_preview: str_field(
                obj,
                &[
                    "summaryPreview",
                    "summary_preview",
                    "summary",
                    "preview",
                    "excerpt",
                ],
            )
            .unwrap_or_default(),
            status: str_field(obj, &["status", "state"]),
            created_at: str_field(
                obj,
                &[
                    "createdAt",
                    "created_at",
                    "recordedAt",
                    "date",
                    "createdLabel",
                ],
            )
            .unwrap_or_default(),
            audio_duration: extract_audio_duration(obj),
            raw_json: obj.to_string(),
        })
        .filter(|r| !r.id.trim().is_empty())
        .collect();

    EssentialPage {
        items,
        next_cursor: next_cursor_field(payload),
    }
}

pub(crate) fn parse_record_detail(record_id: &str, payload: &Value) -> EssentialRecordDetail {
    let root = payload.get("record").unwrap_or(payload);
    let key_points = find_items_array(
        root,
        &["keyPoints", "key_points", "decisions", "highlights"],
    )
    .iter()
    .filter_map(|v| {
        v.as_str()
            .map(ToOwned::to_owned)
            .or_else(|| str_field(v, &["text", "content", "point", "title"]))
    })
    .collect();

    let todo_suggestions = find_items_array(
        root,
        &[
            "todoSuggestions",
            "todo_suggestions",
            "suggestedTodos",
            "suggestions",
        ],
    )
    .iter()
    .map(|obj| EssentialTodoSuggestion {
        suggestion_id: str_field(obj, &["suggestionId", "suggestion_id", "id"]).unwrap_or_default(),
        record_id: str_field(obj, &["recordId", "record_id"])
            .unwrap_or_else(|| record_id.to_owned()),
        content: str_field(obj, &["content", "title", "text"]).unwrap_or_default(),
        priority: str_field(obj, &["priority"]),
        due_hint: str_field(obj, &["dueHint", "due_hint"]),
        due_date: str_field(obj, &["dueDate", "due_date"]),
        status: str_field(obj, &["status"]),
    })
    .filter(|s| !s.suggestion_id.is_empty() && !s.content.is_empty())
    .collect();

    let confirmed_todos = find_items_array(
        root,
        &["todos", "confirmedTodos", "confirmed_todos", "actionItems"],
    )
    .iter()
    .map(parse_todo_item)
    .filter(|t| !t.id.is_empty())
    .collect();

    EssentialRecordDetail {
        record_id: str_field(root, &["recordId", "record_id", "id"])
            .unwrap_or_else(|| record_id.to_owned()),
        title: str_field(root, &["title", "name"])
            .unwrap_or_else(|| "Untitled recording".to_owned()),
        summary: str_field(root, &["summary", "aiSummary", "ai_summary", "overview"])
            .unwrap_or_default(),
        key_points,
        audio_duration: extract_audio_duration(root),
        created_at: str_field(root, &["createdAt", "created_at", "recordedAt", "date"])
            .unwrap_or_default(),
        todo_suggestions,
        confirmed_todos,
        raw_json: payload.to_string(),
    }
}

pub(crate) fn parse_transcript_page(
    record_id: &str,
    offset: u64,
    payload: &Value,
) -> EssentialTranscriptPage {
    let text =
        str_field(payload, &["transcript", "text", "content", "passage"]).unwrap_or_default();
    let has_more = payload
        .get("hasMore")
        .or_else(|| payload.get("has_more"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let next_offset = u64_field(payload, &["nextOffset", "next_offset"]);
    EssentialTranscriptPage {
        record_id: record_id.to_owned(),
        text,
        offset,
        next_offset,
        has_more,
    }
}

pub(crate) fn parse_notes_page(payload: &Value) -> EssentialPage<EssentialNoteItem> {
    let items = find_items_array(payload, &["notes", "items", "results", "data"])
        .iter()
        .map(|obj| EssentialNoteItem {
            id: str_field(obj, &["noteId", "note_id", "id"]).unwrap_or_default(),
            title: str_field(obj, &["title", "name"])
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Untitled note".to_owned()),
            body_preview: str_field(
                obj,
                &[
                    "bodyPreview",
                    "body_preview",
                    "preview",
                    "content",
                    "body",
                    "excerpt",
                ],
            )
            .unwrap_or_default(),
            attachment_count: u64_field(obj, &["attachmentCount", "attachment_count"]).unwrap_or(0),
            created_at: str_field(obj, &["createdAt", "created_at", "updatedAt", "date"])
                .unwrap_or_default(),
            raw_json: obj.to_string(),
        })
        .filter(|n| !n.id.trim().is_empty())
        .collect();

    EssentialPage {
        items,
        next_cursor: next_cursor_field(payload),
    }
}

pub(crate) fn parse_note_detail(note_id: &str, payload: &Value) -> EssentialNoteDetail {
    let root = payload.get("note").unwrap_or(payload);
    let attachments = find_items_array(root, &["attachments", "attachmentMetadata"])
        .iter()
        .map(|obj| EssentialAttachmentMeta {
            name: str_field(obj, &["name", "filename", "fileName", "title"])
                .unwrap_or_else(|| "Attachment".to_owned()),
            mime_type: str_field(obj, &["mimeType", "mime_type", "contentType", "type"]),
            size_bytes: u64_field(obj, &["sizeBytes", "size_bytes", "size"]),
        })
        .collect();

    let linked_record_ids = find_items_array(
        root,
        &[
            "linkedRecordIds",
            "linked_record_ids",
            "recordIds",
            "recordingIds",
        ],
    )
    .iter()
    .filter_map(|v| {
        v.as_str()
            .map(ToOwned::to_owned)
            .or_else(|| str_field(v, &["recordId", "id"]))
    })
    .collect();

    EssentialNoteDetail {
        note_id: str_field(root, &["noteId", "note_id", "id"])
            .unwrap_or_else(|| note_id.to_owned()),
        title: str_field(root, &["title", "name"])
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Untitled note".to_owned()),
        body: str_field(root, &["content", "body", "text"]).unwrap_or_default(),
        created_at: str_field(root, &["createdAt", "created_at", "updatedAt", "date"])
            .unwrap_or_default(),
        attachments,
        linked_record_ids,
        raw_json: payload.to_string(),
    }
}

pub(crate) fn parse_todo_item(obj: &Value) -> EssentialTodoItem {
    let priority = str_field(obj, &["priority"])
        .map(|p| TodoPriority::from_wire(&p))
        .unwrap_or(TodoPriority::Medium);
    EssentialTodoItem {
        id: str_field(obj, &["todoId", "todo_id", "id"]).unwrap_or_default(),
        content: str_field(obj, &["content", "title", "text"]).unwrap_or_default(),
        status: str_field(obj, &["status"]).unwrap_or_else(|| "OPEN".to_owned()),
        priority,
        due_date: str_field(obj, &["dueDate", "due_date"]),
        due_hint: str_field(obj, &["dueHint", "due_hint"]),
        record_id: str_field(obj, &["recordId", "record_id"]),
        updated_at: str_field(obj, &["updatedAt", "updated_at"]),
        created_at: str_field(obj, &["createdAt", "created_at"]),
        raw_json: obj.to_string(),
    }
}

pub(crate) fn parse_todos_page(payload: &Value) -> EssentialPage<EssentialTodoItem> {
    let items = find_items_array(payload, &["todos", "items", "results", "data"])
        .iter()
        .map(parse_todo_item)
        .filter(|t| !t.id.trim().is_empty())
        .collect();
    EssentialPage {
        items,
        next_cursor: next_cursor_field(payload),
    }
}

pub(crate) fn parse_search_page(payload: &Value) -> EssentialPage<EssentialSearchHit> {
    let items = find_items_array(payload, &["results", "hits", "items", "matches", "data"])
        .iter()
        .map(|obj| {
            let item_type = str_field(obj, &["type", "kind", "entityType"]).unwrap_or_else(|| {
                if obj.get("noteId").is_some() {
                    "note".to_owned()
                } else {
                    "record".to_owned()
                }
            });
            let id = str_field(obj, &["id", "recordId", "noteId", "entityId"]).unwrap_or_default();
            EssentialSearchHit {
                id,
                item_type,
                title: str_field(obj, &["title", "name"]).unwrap_or_else(|| "Match".to_owned()),
                excerpt: str_field(obj, &["excerpt", "snippet", "preview", "summary"])
                    .unwrap_or_default(),
                created_at: str_field(obj, &["createdAt", "created_at", "date"])
                    .unwrap_or_default(),
            }
        })
        .filter(|h| !h.id.is_empty())
        .collect();
    EssentialPage {
        items,
        next_cursor: next_cursor_field(payload),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrations::mcp::keyring::MemoryTokenStore;

    #[test]
    fn extract_tool_payload_handles_text_json_structured_and_errors() {
        let text_envelope = json!({
            "content": [{"type": "text", "text": "{\"serverTime\":\"2026-12-07T11:00:00Z\"}"}],
            "isError": false
        });
        let extracted = extract_tool_payload(&text_envelope).unwrap();
        assert_eq!(extracted["serverTime"], "2026-12-07T11:00:00Z");

        let structured = json!({
            "structuredContent": {"records": []},
            "content": []
        });
        assert!(extract_tool_payload(&structured).unwrap()["records"].is_array());

        let conflict = json!({
            "isError": true,
            "content": [{"type": "text", "text": "409 Conflict: expectedUpdatedAt mismatch"}]
        });
        assert!(matches!(
            extract_tool_payload(&conflict),
            Err(McpError::Conflict409(_))
        ));
    }

    #[test]
    fn parses_records_notes_todos_and_record_detail_resiliently() {
        let records = parse_records_page(&json!({
            "records": [{
                "recordId": "rec-1",
                "title": "Design sync",
                "summaryPreview": "Reviewed spring motion",
                "durationSeconds": 125,
                "createdAt": "2026-12-07T09:00:00Z"
            }],
            "nextCursor": "cur-2"
        }));
        assert_eq!(records.items.len(), 1);
        assert_eq!(records.items[0].audio_duration.as_deref(), Some("02:05"));
        assert_eq!(records.next_cursor.as_deref(), Some("cur-2"));

        let detail = parse_record_detail(
            "rec-1",
            &json!({
                "recordId": "rec-1",
                "title": "Design sync",
                "summary": "Full AI summary",
                "keyPoints": ["Keep monochrome", "Ship OAuth PKCE"],
                "todoSuggestions": [{
                    "suggestionId": "sug-1",
                    "content": "Wire keyring",
                    "priority": "HIGH"
                }],
                "todos": [{
                    "todoId": "todo-1",
                    "content": "Ship discovery",
                    "status": "DONE",
                    "updatedAt": "2026-12-07T10:00:00Z"
                }]
            }),
        );
        assert_eq!(detail.key_points.len(), 2);
        assert_eq!(detail.todo_suggestions.len(), 1);
        assert_eq!(detail.confirmed_todos.len(), 1);
        assert_eq!(
            detail.confirmed_todos[0].updated_at.as_deref(),
            Some("2026-12-07T10:00:00Z")
        );

        let notes = parse_notes_page(&json!({
            "notes": [{
                "noteId": "note-1",
                "title": "Coffee notes",
                "bodyPreview": "18g in, 36g out",
                "attachmentCount": 2,
                "createdAt": "2026-12-07T08:00:00Z"
            }]
        }));
        assert_eq!(notes.items[0].attachment_count, 2);
    }

    #[tokio::test]
    async fn client_enforces_required_scopes_before_network() {
        let session = OAuthSession {
            endpoint: DEFAULT_MCP_ENDPOINT.to_owned(),
            issuer: "https://mcp.nothing.tech".to_owned(),
            token_endpoint: "https://mcp.nothing.tech/oauth2/token".to_owned(),
            revocation_endpoint: None,
            client_id: "mcpc-test".to_owned(),
            access_token: "tok".to_owned(),
            refresh_token: None,
            expires_at_unix: 9_999_999_999,
            scopes: GrantedScopes::from_scope_string("records_read todos_read"),
        };
        let client = EssentialMcpClient::new(Arc::new(MemoryTokenStore::with_session(session)))
            .expect("client");

        assert!(matches!(
            client.delete_todo("todo-1", "2026-12-07T00:00:00Z").await,
            Err(McpError::InsufficientScope(SCOPE_TODOS_DELETE))
        ));
        assert!(matches!(
            client.list_notes(10, None).await,
            Err(McpError::InsufficientScope(SCOPE_NOTES_READ))
        ));
    }

    #[test]
    fn pages_reject_items_with_missing_or_blank_ids() {
        let records = parse_records_page(&json!({
            "records": [
                {"title": "no id at all"},
                {"id": "   ", "title": "whitespace-only id"},
                {"recordId": "rec-ok", "title": "kept"}
            ]
        }));
        assert_eq!(records.items.len(), 1);
        assert_eq!(records.items[0].id, "rec-ok");

        let todos = parse_todos_page(&json!({
            "todos": [
                {"content": "no id at all"},
                {"id": " \t ", "content": "whitespace-only id"},
                {"todoId": "todo-ok", "content": "kept"}
            ]
        }));
        assert_eq!(todos.items.len(), 1);
        assert_eq!(todos.items[0].id, "todo-ok");

        let notes = parse_notes_page(&json!({
            "notes": [
                {"title": "no id at all"},
                {"id": "", "title": "empty id"},
                {"noteId": "note-ok", "title": "kept"}
            ]
        }));
        assert_eq!(notes.items.len(), 1);
        assert_eq!(notes.items[0].id, "note-ok");
    }
}
