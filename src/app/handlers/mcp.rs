//! Layer 1 — Essential MCP messages.

use super::super::*;

pub(super) fn update(state: &mut AppState, message: McpMessage) -> Vec<AppEffect> {
    let mut effects = Vec::new();
    match message {
        McpMessage::McpConnectBrowser => {
            state.mcp_auth = McpAuthState::StartingOAuth;
            state.mcp_error = None;
            state.confirming_mcp_disconnect = false;
            state.mcp_callback_draft.clear();
            effects.push(AppEffect::Mcp(McpEffect::McpStartOAuth {
                open_browser: true,
            }));
        }
        McpMessage::McpConnectManual => {
            state.mcp_auth = McpAuthState::StartingOAuth;
            state.mcp_error = None;
            state.confirming_mcp_disconnect = false;
            state.mcp_callback_draft.clear();
            effects.push(AppEffect::Mcp(McpEffect::McpStartOAuth {
                open_browser: false,
            }));
        }
        McpMessage::McpOAuthStarted {
            auth_url,
            redirect_uri,
            loopback_active,
        } => {
            state.mcp_auth = McpAuthState::AwaitingCallback {
                auth_url,
                redirect_uri,
                loopback_active,
            };
            state.mcp_error = None;
        }
        McpMessage::McpOAuthFailed(err) => {
            state.mcp_auth = McpAuthState::Disconnected;
            state.confirming_mcp_disconnect = false;
            state.mcp_error = Some(err);
        }
        McpMessage::McpCallbackDraftChanged(draft) => {
            state.mcp_callback_draft = draft;
        }
        McpMessage::McpSubmitManualCallback => {
            let trimmed = state.mcp_callback_draft.trim().to_owned();
            if trimmed.is_empty() {
                state.mcp_error = Some("Paste the full callback URL from your browser.".to_owned());
                return effects;
            }
            state.mcp_auth = McpAuthState::ExchangingCode;
            state.mcp_error = None;
            effects.push(AppEffect::Mcp(McpEffect::McpCompleteManualCallback(
                trimmed,
            )));
        }
        McpMessage::McpCancelAuth => {
            state.mcp_auth = McpAuthState::Disconnected;
            state.confirming_mcp_disconnect = false;
            state.mcp_callback_draft.clear();
            state.mcp_error = None;
            effects.push(AppEffect::Mcp(McpEffect::McpCancelOAuth));
        }
        McpMessage::McpSyncRequested => {
            if state.sync_status.connected {
                state.mcp_auth = McpAuthState::Syncing;
                state.mcp_error = None;
                effects.push(AppEffect::Mcp(McpEffect::McpSyncWorkspace));
            }
        }
        McpMessage::McpWorkspaceSynced(result) => match result {
            Ok(data) => {
                let data = *data;
                state.captures = data.captures;
                state.tasks = data.tasks;
                // C6 fix: Essential MCP v1.0 exposes no collections/events
                // endpoints, so a sync REPLACES captures/tasks but never
                // clears local events and collections — they survive a sync.
                state.clipboard_preview = None;
                state.capture_details.clear();
                state.mcp_callback_draft.clear();
                state.mcp_error = if data.warnings.is_empty() {
                    None
                } else {
                    Some(data.warnings.join(" · "))
                };
                state.load_state = ViewLoadState::Ready;
                if let Some(selected) = state.selected_capture.as_deref()
                    && !state.captures.iter().any(|c| c.id == selected)
                {
                    state.selected_capture = None;
                }
                state.sync_status = SyncStatus {
                    connected: true,
                    mode_label: MCP_CONNECTED_MODE_LABEL,
                    note: MCP_CONNECTED_NOTE,
                    capabilities: data.capabilities,
                };
                state.status = format!(
                    "Connected to {} — {} captures · {} todos",
                    data.server_label,
                    state.captures.len(),
                    state.tasks.len()
                );
                state.mcp_auth = McpAuthState::Connected {
                    server_label: data.server_label,
                    granted_scopes: data.granted_scopes,
                    health_note: None,
                };
            }
            Err(err) => {
                if !state.sync_status.connected {
                    state.mcp_auth = McpAuthState::Disconnected;
                    state.confirming_mcp_disconnect = false;
                } else if let McpAuthState::Syncing = state.mcp_auth {
                    state.mcp_auth = McpAuthState::Connected {
                        server_label: "Essential 1.0".to_owned(),
                        granted_scopes: Vec::new(),
                        health_note: None,
                    };
                }
                state.mcp_error = Some(err);
            }
        },
        McpMessage::McpCheckHealth => {
            if state.sync_status.connected {
                state.mcp_error = None;
                effects.push(AppEffect::Mcp(McpEffect::McpCheckHealth));
            }
        }
        McpMessage::McpHealthResult(result) => match result {
            Ok(note) => {
                state.mcp_error = None;
                if let McpAuthState::Connected {
                    ref mut health_note,
                    ..
                } = state.mcp_auth
                {
                    *health_note = Some(note);
                }
            }
            Err(err) => {
                state.mcp_error = Some(err);
            }
        },
        McpMessage::McpDisconnectRequested => {
            state.mcp_error = None;
            state.confirming_mcp_disconnect = true;
            debug!("MCP disconnect confirmation requested");
        }
        McpMessage::McpDisconnectConfirmed => {
            if !state.confirming_mcp_disconnect {
                return effects;
            }
            state.confirming_mcp_disconnect = false;
            state.mcp_error = None;
            debug!("MCP disconnect confirmed");
            effects.push(AppEffect::Mcp(McpEffect::McpDisconnect));
        }
        McpMessage::McpDisconnectCancelled => {
            state.confirming_mcp_disconnect = false;
        }
        McpMessage::McpDisconnected(result) => {
            state.confirming_mcp_disconnect = false;
            let err_note = result.err();
            // Honest return to local mode: reset only MCP-owned state and
            // never the workspace rows — persisted user rows survive a
            // disconnect and the store reload makes SQLite authoritative again.
            state.mcp_auth = McpAuthState::Disconnected;

            state.mcp_callback_draft.clear();
            state.capture_details.clear();
            state.search_overlay.search_seq = 0;
            state.search_overlay.mcp_search_captures = None;
            state.search_overlay.mcp_search_tasks = None;
            state.sync_status = SyncStatus::from(state.service.sync_status());
            state.status = INITIAL_STATUS.to_owned();
            state.mcp_error = err_note;
            effects.push(AppEffect::StoreReloadWorkspace);
        }
        McpMessage::McpDetailLoaded { capture_id, result } => match result {
            Ok(detail) => {
                let detail = *detail;
                if let Some(capture) = state.captures.iter_mut().find(|c| c.id == capture_id) {
                    if !detail.title.trim().is_empty() {
                        capture.title = detail.title;
                    }
                    if !detail.summary.trim().is_empty() {
                        capture.summary = detail.summary;
                    }
                    if !detail.body.trim().is_empty() {
                        capture.body = detail.body;
                    }
                    if detail.audio_duration.is_some() {
                        capture.audio_duration = detail.audio_duration;
                    }
                    if !detail.linked_capture_ids.is_empty() {
                        capture.related_ids = detail.linked_capture_ids;
                    }
                }
                for todo in detail.confirmed_todos {
                    upsert_task(&mut state.tasks, todo);
                }
                let entry = state.capture_details.entry(capture_id).or_default();
                entry.loading = false;
                entry.loaded = true;
                entry.key_points = detail.key_points;
                entry.attachments = detail.attachments;
                entry.todo_suggestions = detail.todo_suggestions;
            }
            Err(err) => {
                if let Some(entry) = state.capture_details.get_mut(&capture_id) {
                    entry.loading = false;
                }
                state.mcp_error = Some(err);
            }
        },
        McpMessage::McpLoadTranscript(capture_id) => {
            if !state.sync_status.connected || !state.sync_status.capabilities.can_read_records {
                return effects;
            }
            let entry = state.capture_details.entry(capture_id.clone()).or_default();
            if entry.loading_transcript {
                return effects;
            }
            let offset = entry.transcript_next_offset.unwrap_or(0);
            entry.loading_transcript = true;
            effects.push(AppEffect::Mcp(McpEffect::McpFetchTranscript {
                capture_id,
                offset,
            }));
        }
        McpMessage::McpTranscriptLoaded { capture_id, result } => match result {
            Ok(chunk) => {
                let entry = state.capture_details.entry(capture_id).or_default();
                entry.loading_transcript = false;
                match &mut entry.transcript {
                    Some(existing) => existing.push_str(&chunk.text),
                    None => entry.transcript = Some(chunk.text),
                }
                entry.transcript_next_offset = chunk.next_offset;
                entry.transcript_has_more = chunk.has_more;
            }
            Err(err) => {
                if let Some(entry) = state.capture_details.get_mut(&capture_id) {
                    entry.loading_transcript = false;
                }
                state.mcp_error = Some(err);
            }
        },
        McpMessage::McpAcceptTodoSuggestion {
            record_id,
            suggestion_id,
        } => {
            if !state.sync_status.connected || !state.sync_status.capabilities.can_write_todos {
                state.mcp_error =
                    Some("Cannot accept suggestion: todos_write scope was not granted.".to_owned());
                return effects;
            }
            effects.push(AppEffect::Mcp(McpEffect::McpAcceptSuggestion {
                record_id,
                suggestion_id,
            }));
        }
        McpMessage::McpSuggestionAccepted {
            record_id,
            suggestion_id,
            result,
        } => match result {
            Ok(task) => {
                upsert_task(&mut state.tasks, *task);
                if let Some(detail) = state.capture_details.get_mut(&record_id) {
                    detail
                        .todo_suggestions
                        .retain(|s| s.suggestion_id != suggestion_id);
                }
                state.mcp_error = None;
            }
            Err(err) => {
                state.mcp_error = Some(err);
            }
        },
        McpMessage::McpDeleteTodo(todo_id) => {
            if !state.sync_status.connected || !state.sync_status.capabilities.can_delete_todos {
                state.mcp_error =
                    Some("Cannot delete todo: todos_delete scope was not granted.".to_owned());
                return effects;
            }
            let expected_updated_at = state
                .tasks
                .iter()
                .find(|t| t.id == todo_id)
                .and_then(|t| t.updated_at.clone());
            effects.push(AppEffect::Mcp(McpEffect::McpDeleteTodo {
                todo_id,
                expected_updated_at,
            }));
        }
        McpMessage::McpTodoMutated(result) => match result {
            Ok(task) => {
                upsert_task(&mut state.tasks, *task);
                state.mcp_error = None;
            }
            Err(err) => {
                state.mcp_error = Some(err);
                if state.sync_status.connected {
                    // Resync on error (e.g. 409 conflict) so optimistic UI never diverges.
                    effects.push(AppEffect::Mcp(McpEffect::McpSyncWorkspace));
                }
            }
        },
        McpMessage::McpTodoDeleted { todo_id, result } => match result {
            Ok(()) => {
                state.tasks.retain(|t| t.id != todo_id);
                state.mcp_error = None;
            }
            Err(err) => {
                state.mcp_error = Some(err);
                if state.sync_status.connected {
                    effects.push(AppEffect::Mcp(McpEffect::McpSyncWorkspace));
                }
            }
        },
        McpMessage::McpSearchCompleted { seq, query, result } => {
            if seq != state.search_overlay.search_seq
                || query != state.search_overlay.search_query.trim()
            {
                return effects;
            }
            match result {
                Ok((captures, tasks)) => {
                    state.search_overlay.mcp_search_captures = Some(captures);
                    state.search_overlay.mcp_search_tasks = Some(tasks);
                }
                Err(err) => {
                    state.mcp_error = Some(err);
                }
            }
        }
        McpMessage::McpDismissError => {
            state.mcp_error = None;
        }
    }
    effects
}
