//! Opaque async Essential MCP handle exposed by Layer 1 (`src/app`) so
//! Layer 2 (`src/ui`) can drive live MCP tasks via `iced::Task::perform`
//! without ever importing `crate::services`, `crate::integrations`, or `tokio`.

use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::sync::Mutex;

use crate::services::{McpWorkspaceService, ServiceCaptureKind};

use super::domain::{
    Capture, CaptureDetailData, CaptureKind, McpSyncData, SpaceTask, TranscriptChunkData,
};
use super::{AppEffect, AppMessage, McpEffect, McpMessage};

/// Opaque async handle bridging [`AppEffect`]s to [`McpWorkspaceService`].
#[derive(Debug, Clone)]
pub struct McpRuntime {
    service: McpWorkspaceService,
    loopback_listener: Arc<Mutex<Option<TcpListener>>>,
}

impl McpRuntime {
    /// Initialize the default OS-keyring-backed Essential MCP runtime.
    pub fn new_default() -> Result<Self, String> {
        let service = McpWorkspaceService::new_default()?;
        Ok(Self {
            service,
            loopback_listener: Arc::new(Mutex::new(None)),
        })
    }

    /// On boot, check if an OS keyring session already exists and sync live data.
    pub async fn boot_auto_sync(self) -> Option<AppMessage> {
        if !self.service.is_connected().await {
            return None;
        }
        let result = self
            .service
            .sync_workspace()
            .await
            .map(|snap| Box::new(McpSyncData::from(snap)));
        Some(AppMessage::Mcp(McpMessage::McpWorkspaceSynced(result)))
    }

    /// Wait on the stashed desktop loopback callback listener (if active) and complete sign-in.
    pub async fn await_loopback(self) -> Option<AppMessage> {
        let listener = {
            let mut guard = self.loopback_listener.lock().await;
            guard.take()
        }?;
        let result = self
            .service
            .finish_loopback_oauth(listener)
            .await
            .map(|snap| Box::new(McpSyncData::from(snap)));
        Some(AppMessage::Mcp(McpMessage::McpWorkspaceSynced(result)))
    }

    /// Execute one [`AppEffect`] asynchronously and map to [`AppMessage`].
    ///
    /// Local `Store*` effects belong to [`super::StoreRuntime`]: they are
    /// acknowledged here with the harmless [`AppMessage::DismissPersistenceError`]
    /// no-op so a shell that forwards every effect through this runtime
    /// keeps compiling and never misroutes a store effect into MCP state.
    pub async fn execute(self, effect: AppEffect) -> AppMessage {
        let AppEffect::Mcp(effect) = effect else {
            return AppMessage::DismissPersistenceError;
        };
        match effect {
            McpEffect::McpStartOAuth { open_browser } => {
                match self.service.start_oauth(open_browser).await {
                    Ok((prompt, listener)) => {
                        let mut guard = self.loopback_listener.lock().await;
                        *guard = listener;
                        AppMessage::Mcp(McpMessage::McpOAuthStarted {
                            auth_url: prompt.auth_url,
                            redirect_uri: prompt.redirect_uri,
                            loopback_active: prompt.loopback_active,
                        })
                    }
                    Err(err) => AppMessage::Mcp(McpMessage::McpOAuthFailed(err)),
                }
            }
            McpEffect::McpCompleteManualCallback(callback_input) => {
                {
                    let mut guard = self.loopback_listener.lock().await;
                    *guard = None;
                }
                let result = self
                    .service
                    .complete_oauth_callback(&callback_input)
                    .await
                    .map(|snap| Box::new(McpSyncData::from(snap)));
                AppMessage::Mcp(McpMessage::McpWorkspaceSynced(result))
            }
            McpEffect::McpCancelOAuth => {
                {
                    let mut guard = self.loopback_listener.lock().await;
                    *guard = None;
                }
                self.service.cancel_pending_oauth().await;
                AppMessage::Mcp(McpMessage::McpDismissError)
            }
            McpEffect::McpSyncWorkspace => {
                let result = self
                    .service
                    .sync_workspace()
                    .await
                    .map(|snap| Box::new(McpSyncData::from(snap)));
                AppMessage::Mcp(McpMessage::McpWorkspaceSynced(result))
            }
            McpEffect::McpCheckHealth => AppMessage::Mcp(McpMessage::McpHealthResult(
                self.service.check_health().await,
            )),
            McpEffect::McpDisconnect => {
                {
                    let mut guard = self.loopback_listener.lock().await;
                    *guard = None;
                }
                AppMessage::Mcp(McpMessage::McpDisconnected(self.service.disconnect().await))
            }
            McpEffect::McpFetchDetail { capture_id, kind } => {
                let service_kind = match kind {
                    CaptureKind::Note => ServiceCaptureKind::Note,
                    CaptureKind::Voice => ServiceCaptureKind::Voice,
                    CaptureKind::Screenshot => ServiceCaptureKind::Screenshot,
                    CaptureKind::Web => ServiceCaptureKind::Web,
                };
                let result = self
                    .service
                    .fetch_capture_detail(&capture_id, service_kind)
                    .await
                    .map(|d| Box::new(CaptureDetailData::from(d)));
                AppMessage::Mcp(McpMessage::McpDetailLoaded { capture_id, result })
            }
            McpEffect::McpFetchTranscript { capture_id, offset } => {
                let result = self
                    .service
                    .fetch_transcript(&capture_id, offset)
                    .await
                    .map(TranscriptChunkData::from);
                AppMessage::Mcp(McpMessage::McpTranscriptLoaded { capture_id, result })
            }
            McpEffect::McpSearchRemote { seq, query } => {
                let result = self.service.search_remote(&query).await.map(|payload| {
                    (
                        payload.captures.into_iter().map(Capture::from).collect(),
                        payload.tasks.into_iter().map(SpaceTask::from).collect(),
                    )
                });
                AppMessage::Mcp(McpMessage::McpSearchCompleted { seq, query, result })
            }
            McpEffect::McpCreateTodo { content, due_hint } => {
                let result = self
                    .service
                    .create_todo(content, None, due_hint, None)
                    .await
                    .map(|task| Box::new(SpaceTask::from(task)));
                AppMessage::Mcp(McpMessage::McpTodoMutated(result))
            }
            McpEffect::McpToggleTodo {
                todo_id,
                currently_completed,
                expected_updated_at,
            } => {
                let result = self
                    .service
                    .toggle_todo(&todo_id, currently_completed, expected_updated_at)
                    .await
                    .map(|task| Box::new(SpaceTask::from(task)));
                AppMessage::Mcp(McpMessage::McpTodoMutated(result))
            }
            McpEffect::McpAcceptSuggestion {
                record_id,
                suggestion_id,
            } => {
                let result = self
                    .service
                    .accept_todo_suggestion(&record_id, &suggestion_id)
                    .await
                    .map(|task| Box::new(SpaceTask::from(task)));
                AppMessage::Mcp(McpMessage::McpSuggestionAccepted {
                    record_id,
                    suggestion_id,
                    result,
                })
            }
            McpEffect::McpDeleteTodo {
                todo_id,
                expected_updated_at,
            } => {
                let result = self
                    .service
                    .delete_todo(&todo_id, expected_updated_at)
                    .await;
                AppMessage::Mcp(McpMessage::McpTodoDeleted { todo_id, result })
            }
        }
    }
}
