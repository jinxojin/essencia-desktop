//! Layer 1 — pure application core for the Essential Space shell (Phase 4D).
//!
//! This module must never import `iced`, the database layer, or the
//! integrations layer. It holds application state, messages, and
//! state-transition logic in plain Rust, coordinating through
//! [`crate::services`] only. All data is synthetic sample data and the MCP
//! sync status is honestly offline until an Essential Space MCP server is
//! wired in.

pub mod domain;
pub mod mcp_runtime;

use std::collections::BTreeMap;

use tracing::debug;

pub use domain::{
    Capture, CaptureDetail, CaptureDetailData, CaptureKind, ClipboardPreview, Collection,
    ExtractedLink, McpAuthState, McpSyncData, PendingChange, QuickCaptureDraft, SpaceEvent,
    SpaceTask, SyncStatus, TaskStatus, TodoSuggestion, TranscriptChunkData, ViewLoadState,
    WorkspaceCapabilities, WorkspaceView,
};
pub use mcp_runtime::McpRuntime;

use crate::services::{MCP_CONNECTED_MODE_LABEL, MCP_CONNECTED_NOTE, SpaceService};

/// Presentation mode toggled by the user (Light / Dark).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
}

impl ThemeMode {
    /// The opposite of the current mode.
    pub fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }
}

/// Layout mode of the navigation sidebar (Phase 4M).
///
/// The UI layer maps Ctrl+B to [`AppMessage::ToggleSidebar`] (Docked <->
/// Undocked) and Esc to [`AppMessage::CloseOverlay`]; while undocked the
/// shell reveals Hidden -> Overlay on left-edge cursor hover. The core owns
/// the mode so overlay dismissal priority stays outside the iced layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarMode {
    /// Always-visible sidebar column occupying layout space.
    #[default]
    Docked,
    /// Slided away entirely (undocked): full-bleed canvas, hover-revealable.
    Hidden,
    /// Floating overlay above the content, dismissible with Esc.
    Overlay,
}

/// Which Quick Capture input field currently holds keyboard (Tab) focus.
///
/// The UI layer maps Tab / Shift+Tab inside the Quick Capture modal to
/// [`AppMessage::QuickCaptureCycleField`]; the core tracks the position so
/// focus dispatch stays outside the iced layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuickCaptureField {
    /// The title input (default focus when the modal opens).
    #[default]
    Title,
    /// The details/body textarea.
    Details,
    /// The optional due-date input.
    Due,
}

/// Messages the UI layer can send to the app core.
///
/// Phase 4D covers Essential Space navigation, quick capture, clipboard
/// capture, task toggles, collection membership and drafts, library
/// filtering, deletion, and simulated load/error/empty transitions. Search
/// typing is non-mutating; every state-changing action records a
/// [`PendingChange`] so the sync screen can honestly show what would be
/// sent once an MCP server exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppMessage {
    /// Switch between light and dark themes.
    ToggleTheme,
    /// Switch the top-level navigation view.
    SelectNav(WorkspaceView),
    /// Edit the quick-capture draft title.
    QuickCaptureTitleChanged(String),
    /// Edit the quick-capture draft body.
    QuickCaptureBodyChanged(String),
    /// Edit the optional task due label inside Quick Capture.
    QuickCaptureDueChanged(String),
    /// Save the quick-capture draft as a new local capture (and task if due set).
    QuickCaptureSave,
    /// Capture the current (synthetic) clipboard preview as a note.
    CaptureClipboard,
    /// Select a capture for the detail inspector (ignored when unknown).
    SelectCapture(String),
    /// Clear the selected capture.
    DeselectCapture,
    /// Toggle a task between completed and open (ignored when unknown).
    ToggleTaskComplete(String),
    /// Create a new manual collection with the given name.
    CreateCollection(String),
    /// Toggle a capture's membership in a collection (ignored when unknown).
    ToggleCollectionMembership {
        /// Capture identifier.
        capture_id: String,
        /// Collection identifier.
        collection_id: String,
    },
    /// Replace the search query.
    SearchQueryChanged(String),
    /// Delete a capture everywhere (ignored when unknown).
    DeleteCapture(String),
    /// Narrow the Library grid to a capture kind (`None` = All kinds).
    SelectLibraryFilter(Option<CaptureKind>),
    /// Open or close the Quick Capture modal dialog.
    ToggleQuickCapture,
    /// Cycle the focused Quick Capture input field (Tab forward, Shift+Tab
    /// reverse) while the modal is open: Title -> Details -> Due -> Title.
    /// Presentation-only: never records a pending sync change.
    QuickCaptureCycleField {
        /// Shift+Tab cycles backwards (Title -> Due -> Details -> Title).
        reverse: bool,
    },
    /// Open or close the centered Search command-palette dialog.
    ToggleSearch,
    /// Close the topmost overlay in three tiers: an active modal first,
    /// an Overlay sidebar second, the Detail Inspector third.
    CloseOverlay,
    /// Collapse the sidebar from Docked (or Overlay) to Hidden.
    /// Presentation-only: never records a pending sync change.
    HideSidebar,
    /// Raise the sidebar as a floating overlay above the content.
    /// Presentation-only: never records a pending sync change.
    OpenSidebarOverlay,
    /// Pin the sidebar back to the Docked layout. Presentation-only:
    /// never records a pending sync change.
    PinSidebar,
    /// Flip the sidebar Dock/Undock state (Ctrl+B): Docked -> Hidden
    /// (immediately undocks and slides away), Hidden or Overlay -> Docked
    /// (re-docks). Presentation-only: never records a pending sync change.
    ToggleSidebar,
    /// Flip the reduced-motion preference: when enabled, damped-spring
    /// animations collapse to instant 0ms snaps. Presentation-only:
    /// never records a pending sync change.
    ToggleReducedMotion,
    /// Select a capture from the Search overlay and close the overlay.
    OpenSearchResult(String),
    /// Move the Search overlay highlight by `delta` rows across the combined
    /// captures-then-tasks result list, clamping at the first row (0) and the
    /// last row (total - 1) instead of wrapping around. No-op when Search is
    /// closed or the query is empty; never records a pending sync change.
    SearchMoveSelection(i32),
    /// Activate the highlighted Search overlay row: opens the highlighted
    /// capture (closing Search) or toggles the highlighted task's completion.
    SearchActivateSelected,
    /// Hide the clipboard quick-add card without capturing it.
    DismissClipboardBanner,
    /// Select a collection in the Collections view (`None` clears the choice).
    SelectCollection(Option<String>),
    /// Edit the new-collection name draft.
    CollectionDraftChanged(String),
    /// Create a collection from the draft (falls back to the sample name).
    SubmitCollectionDraft,
    /// Simulate the current view entering the loading state.
    SimulateLoading,
    /// Simulate the current view entering an error state.
    SimulateError(String),
    /// Simulate the current view entering the empty state.
    SimulateEmpty,
    /// Return from an error state back to ready.
    DismissError,
    /// Restore the pristine synthetic sample data.
    ResetMockData,
    /// Begin Essential MCP OAuth 2.1 PKCE login using the desktop browser + loopback listener.
    McpConnectBrowser,
    /// Begin Essential MCP OAuth 2.1 PKCE login in manual callback-URL mode (remote/headless).
    McpConnectManual,
    /// OAuth discovery + client registration succeeded; display auth URL to user.
    McpOAuthStarted {
        auth_url: String,
        redirect_uri: String,
        loopback_active: bool,
    },
    /// OAuth discovery, registration, or loopback failed before code exchange.
    McpOAuthFailed(String),
    /// User edited the manual OAuth callback URL text field.
    McpCallbackDraftChanged(String),
    /// Submit the pasted OAuth callback URL to finish code exchange.
    McpSubmitManualCallback,
    /// Cancel an in-progress OAuth sign-in flow.
    McpCancelAuth,
    /// Refresh recordings, notes, and confirmed todos from Essential MCP.
    McpSyncRequested,
    /// Live workspace sync (or OAuth completion) returned from Essential MCP.
    McpWorkspaceSynced(Result<Box<McpSyncData>, String>),
    /// Run `essential_health` connection diagnostic.
    McpCheckHealth,
    /// Result of `essential_health`.
    McpHealthResult(Result<String, String>),
    /// Revoke OAuth tokens, clear OS keyring, and return to local mode.
    McpDisconnect,
    /// Result of disconnect + keyring clear.
    McpDisconnected(Result<(), String>),
    /// Lazy-loaded detail for a recording summary or full note.
    McpDetailLoaded {
        capture_id: String,
        result: Result<Box<CaptureDetailData>, String>,
    },
    /// Request the next (or first) paginated transcript passage for a recording.
    McpLoadTranscript(String),
    /// Paginated transcript passage returned by `essential_get_record_transcript`.
    McpTranscriptLoaded {
        capture_id: String,
        result: Result<TranscriptChunkData, String>,
    },
    /// Promote an AI-suggested action item on a recording into a confirmed todo.
    McpAcceptTodoSuggestion {
        record_id: String,
        suggestion_id: String,
    },
    /// Result of `essential_accept_todo_suggestion`.
    McpSuggestionAccepted {
        record_id: String,
        suggestion_id: String,
        result: Result<SpaceTask, String>,
    },
    /// Soft-delete a confirmed Essential todo (`todos_delete`).
    McpDeleteTodo(String),
    /// Result of `essential_create_todo` / `essential_complete_todo` / `essential_update_todo`.
    McpTodoMutated(Result<SpaceTask, String>),
    /// Result of `essential_delete_todo`.
    McpTodoDeleted {
        todo_id: String,
        result: Result<(), String>,
    },
    /// Remote search (`essential_search` + `essential_list_todos`) completed.
    McpSearchCompleted {
        seq: u64,
        query: String,
        result: Result<(Vec<Capture>, Vec<SpaceTask>), String>,
    },
    /// Dismiss any non-destructive Essential MCP error banner.
    McpDismissError,
}

/// Async side effects emitted by [`update_with_effects`] for the UI shell to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEffect {
    McpStartOAuth {
        open_browser: bool,
    },
    McpCompleteManualCallback(String),
    McpCancelOAuth,
    McpSyncWorkspace,
    McpCheckHealth,
    McpDisconnect,
    McpFetchDetail {
        capture_id: String,
        kind: CaptureKind,
    },
    McpFetchTranscript {
        capture_id: String,
        offset: u64,
    },
    McpSearchRemote {
        seq: u64,
        query: String,
    },
    McpCreateTodo {
        content: String,
        due_hint: Option<String>,
    },
    McpToggleTodo {
        todo_id: String,
        currently_completed: bool,
        expected_updated_at: Option<String>,
    },
    McpAcceptSuggestion {
        record_id: String,
        suggestion_id: String,
    },
    McpDeleteTodo {
        todo_id: String,
        expected_updated_at: Option<String>,
    },
}

/// Application state: presentation settings plus Essential Space domain data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppState {
    /// Current presentation mode.
    pub theme: ThemeMode,
    /// Honest status line shown in the shell.
    pub status: String,
    /// Currently selected navigation view.
    pub view: WorkspaceView,
    /// Load state of the currently selected view.
    pub load_state: ViewLoadState,
    /// Captures in the library (synthetic sample data).
    pub captures: Vec<Capture>,
    /// Capture selected for the detail inspector, if any.
    pub selected_capture: Option<String>,
    /// Tasks across upcoming, overdue, and completed.
    pub tasks: Vec<SpaceTask>,
    /// Events shown on the For-you view.
    pub events: Vec<SpaceEvent>,
    /// Manual and smart collections.
    pub collections: Vec<Collection>,
    /// Current clipboard preview (`None` after it has been captured).
    pub clipboard_preview: Option<ClipboardPreview>,
    /// Draft body for a quick capture about to be saved.
    pub quick_capture: QuickCaptureDraft,
    /// Which Quick Capture input field holds Tab focus while the modal is
    /// open (defaults to Title; resets when the modal opens, closes, saves,
    /// or mock data resets; synced with whichever input text changes).
    pub quick_capture_field: QuickCaptureField,
    /// Current search query.
    pub search_query: String,
    /// Highlighted row inside the Search overlay results, counted across
    /// captures first and then tasks (0 when nothing is highlighted yet).
    pub search_selected_index: usize,
    /// Library kind-filter chip (`None` shows every kind).
    pub library_filter: Option<CaptureKind>,
    /// Whether the Quick Capture modal dialog is open.
    pub quick_capture_open: bool,
    /// Whether the centered Search modal dialog is open.
    pub search_open: bool,
    /// Layout mode of the navigation sidebar (boots Docked).
    pub sidebar_mode: SidebarMode,
    /// Reduced-motion preference: when true, spring animations snap
    /// instantly at 0ms instead of animating (boots false).
    pub reduced_motion: bool,
    /// Collection selected in the Collections view, if any.
    pub selected_collection: Option<String>,
    /// Draft name for a new collection being created.
    pub collection_draft: String,
    /// Honest MCP sync status (never claims a connection).
    pub sync_status: SyncStatus,
    /// Locally recorded changes waiting to sync once MCP exists.
    pub pending_changes: Vec<PendingChange>,
    /// Services facade producing sample data and the sync boundary.
    pub service: SpaceService,
    /// Live Essential Space MCP OAuth lifecycle state.
    pub mcp_auth: McpAuthState,
    /// Draft input for pasting an OAuth callback URL manually.
    pub mcp_callback_draft: String,
    /// Recoverable inline Essential MCP error banner, if any.
    pub mcp_error: Option<String>,
    /// Lazy-loaded detail cache (key points, attachments, suggestions, transcript) keyed by capture id.
    pub capture_details: BTreeMap<String, CaptureDetail>,
    /// Monotonic sequence number for dropping stale async remote search replies.
    pub search_seq: u64,
    /// Latest live remote search captures (when connected to Essential MCP).
    pub mcp_search_captures: Option<Vec<Capture>>,
    /// Latest live remote search tasks (when connected to Essential MCP).
    pub mcp_search_tasks: Option<Vec<SpaceTask>>,
}

/// Initial honest status line for the offline space.
pub const INITIAL_STATUS: &str = "Local space — MCP offline · synthetic sample data";

/// Application window/shell title.
pub const APP_TITLE: &str = "Open Essential";

/// Title prefix given to freshly saved quick captures.
pub const QUICK_CAPTURE_TITLE: &str = "Quick capture (sample)";

/// Title prefix given to clipboard captures.
pub const CLIPBOARD_CAPTURE_TITLE: &str = "Clipboard capture (sample)";

/// Title given to freshly created collections.
pub const NEW_COLLECTION_FALLBACK: &str = "New collection (sample)";

/// Initial application state (light theme, synthetic sample data loaded).
pub fn boot() -> AppState {
    boot_with_theme(ThemeMode::Light)
}

/// Initial application state with an explicit theme and sample data.
pub fn boot_with_theme(theme: ThemeMode) -> AppState {
    let service = SpaceService::new();
    AppState {
        theme,
        status: INITIAL_STATUS.to_owned(),
        view: WorkspaceView::ForYou,
        load_state: ViewLoadState::Ready,
        captures: service.captures().into_iter().map(Capture::from).collect(),
        selected_capture: None,
        tasks: service.tasks().into_iter().map(SpaceTask::from).collect(),
        events: service.events().into_iter().map(SpaceEvent::from).collect(),
        collections: service
            .collections()
            .into_iter()
            .map(Collection::from)
            .collect(),
        clipboard_preview: Some(ClipboardPreview::from(service.clipboard_preview())),
        quick_capture: QuickCaptureDraft::default(),
        quick_capture_field: QuickCaptureField::Title,
        search_query: String::new(),
        search_selected_index: 0,
        library_filter: None,
        quick_capture_open: false,
        search_open: false,
        sidebar_mode: SidebarMode::Docked,
        reduced_motion: false,
        selected_collection: None,
        collection_draft: String::new(),
        sync_status: SyncStatus::from(service.sync_status()),
        pending_changes: Vec::new(),
        service,
        mcp_auth: McpAuthState::Disconnected,
        mcp_callback_draft: String::new(),
        mcp_error: None,
        capture_details: BTreeMap::new(),
        search_seq: 0,
        mcp_search_captures: None,
        mcp_search_tasks: None,
    }
}

/// Pure state transition driven by a UI message (discarding emitted async effects).
pub fn update(state: &mut AppState, message: AppMessage) {
    let _ = update_with_effects(state, message);
}

/// Pure state transition returning any async [`AppEffect`]s to execute in the shell.
pub fn update_with_effects(state: &mut AppState, message: AppMessage) -> Vec<AppEffect> {
    let mut effects = Vec::new();
    match message {
        AppMessage::ToggleTheme => {
            state.theme = state.theme.toggled();
            debug!(theme = ?state.theme, "theme toggled");
        }
        AppMessage::SelectNav(view) => {
            state.view = view;
            debug!(view = ?view, "navigation view selected");
        }
        AppMessage::QuickCaptureTitleChanged(title) => {
            state.quick_capture.title = title;
            state.quick_capture_field = QuickCaptureField::Title;
        }
        AppMessage::QuickCaptureBodyChanged(body) => {
            state.quick_capture.body = body;
            state.quick_capture_field = QuickCaptureField::Details;
        }
        AppMessage::QuickCaptureDueChanged(due) => {
            state.quick_capture.due_label = due;
            state.quick_capture_field = QuickCaptureField::Due;
        }
        AppMessage::QuickCaptureCycleField { reverse } => {
            // Tab focus cycling inside the Quick Capture modal is pure
            // presentation state: it never records a pending sync change.
            if !state.quick_capture_open {
                return effects;
            }
            state.quick_capture_field = match (state.quick_capture_field, reverse) {
                (QuickCaptureField::Title, false) | (QuickCaptureField::Due, true) => {
                    QuickCaptureField::Details
                }
                (QuickCaptureField::Details, false) | (QuickCaptureField::Title, true) => {
                    QuickCaptureField::Due
                }
                (QuickCaptureField::Details, true) | (QuickCaptureField::Due, false) => {
                    QuickCaptureField::Title
                }
            };
            debug!(
                field = ?state.quick_capture_field,
                "quick capture tab focus cycled"
            );
        }
        AppMessage::QuickCaptureSave => {
            let title = state.quick_capture.title.trim().to_owned();
            let body = state.quick_capture.body.trim().to_owned();
            let due = state.quick_capture.due_label.trim().to_owned();
            if title.is_empty() && body.is_empty() {
                return effects;
            }
            if state.sync_status.connected {
                if !state.sync_status.capabilities.can_write_todos {
                    state.mcp_error = Some(
                        "Essential MCP is connected without todos_write scope; creating todos is disabled."
                            .to_owned(),
                    );
                    return effects;
                }
                let content = match (title.is_empty(), body.is_empty()) {
                    (false, false) => format!("{title} — {body}"),
                    (false, true) => title,
                    (true, false) => body,
                    (true, true) => return effects,
                };
                let due_hint = (!due.is_empty()).then_some(due);
                state.quick_capture = QuickCaptureDraft::default();
                state.quick_capture_field = QuickCaptureField::Title;
                state.quick_capture_open = false;
                state.mcp_error = None;
                effects.push(AppEffect::McpCreateTodo { content, due_hint });
                return effects;
            }
            let id = format!("cap-local-{}", state.captures.len() + 1);
            let final_title = if title.is_empty() {
                QUICK_CAPTURE_TITLE.to_owned()
            } else {
                title
            };
            let summary = if body.is_empty() {
                final_title.clone()
            } else {
                body.chars().take(60).collect()
            };
            state.captures.push(Capture {
                id: id.clone(),
                kind: CaptureKind::Note,
                title: final_title.clone(),
                summary,
                body,
                audio_duration: None,
                image_caption: None,
                image_asset: None,
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: "Just now".to_owned(),
            });
            if !due.is_empty() {
                let task_id = format!("task-local-{}", state.tasks.len() + 1);
                state.tasks.insert(
                    0,
                    SpaceTask {
                        id: task_id,
                        title: final_title,
                        due_label: due,
                        status: TaskStatus::Upcoming,
                        capture_id: Some(id.clone()),
                        priority: None,
                        updated_at: None,
                    },
                );
            }
            state.quick_capture = QuickCaptureDraft::default();
            state.quick_capture_field = QuickCaptureField::Title;
            state.quick_capture_open = false;
            state.selected_capture = Some(id.clone());
            record_change(state, "quick-capture", format!("Saved quick capture {id}"));
            debug!("quick capture saved");
        }
        AppMessage::CaptureClipboard => {
            let Some(preview) = state.clipboard_preview.take() else {
                return effects;
            };
            let id = format!("cap-clipboard-{}", state.captures.len() + 1);
            state.captures.push(Capture {
                id: id.clone(),
                kind: CaptureKind::Note,
                title: CLIPBOARD_CAPTURE_TITLE.to_owned(),
                summary: preview.text.chars().take(60).collect(),
                body: preview.text,
                audio_duration: None,
                image_caption: None,
                image_asset: None,
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: "Just now".to_owned(),
            });
            record_change(
                state,
                "clipboard-capture",
                format!("Captured clipboard to {id}"),
            );
            debug!("clipboard captured");
        }
        AppMessage::SelectCapture(id) => {
            if let Some(capture) = state.captures.iter().find(|c| c.id == id) {
                let kind = capture.kind;
                state.selected_capture = Some(id.clone());
                debug!("capture selected for inspector");
                if state.sync_status.connected
                    && matches!(kind, CaptureKind::Voice | CaptureKind::Note)
                {
                    let needs_fetch = state
                        .capture_details
                        .get(&id)
                        .is_none_or(|d| !d.loaded && !d.loading);
                    if needs_fetch {
                        let entry = state.capture_details.entry(id.clone()).or_default();
                        entry.loading = true;
                        effects.push(AppEffect::McpFetchDetail {
                            capture_id: id,
                            kind,
                        });
                    }
                }
            }
        }
        AppMessage::DeselectCapture => {
            state.selected_capture = None;
        }
        AppMessage::ToggleTaskComplete(id) => {
            if state.sync_status.connected {
                if !state.sync_status.capabilities.can_write_todos {
                    state.mcp_error =
                        Some("Cannot update todo: todos_write scope was not granted.".to_owned());
                    return effects;
                }
                if let Some(task) = state.tasks.iter_mut().find(|t| t.id == id) {
                    let currently_completed = task.status == TaskStatus::Completed;
                    let expected_updated_at = task.updated_at.clone();
                    task.status = if currently_completed {
                        TaskStatus::Upcoming
                    } else {
                        TaskStatus::Completed
                    };
                    if task.status == TaskStatus::Completed {
                        task.due_label = "Done".to_owned();
                    }
                    effects.push(AppEffect::McpToggleTodo {
                        todo_id: id,
                        currently_completed,
                        expected_updated_at,
                    });
                }
                return effects;
            }
            let mut toggled_title: Option<String> = None;
            if let Some(task) = state.tasks.iter_mut().find(|t| t.id == id) {
                task.status = match task.status {
                    TaskStatus::Completed => TaskStatus::Upcoming,
                    _ => TaskStatus::Completed,
                };
                task.due_label = match task.status {
                    TaskStatus::Completed => "Done".to_owned(),
                    _ => "Sample slot".to_owned(),
                };
                toggled_title = Some(task.title.clone());
            }
            if let Some(title) = toggled_title {
                record_change(state, "task-toggle", format!("Toggled task {title}"));
                debug!("task completion toggled");
            }
        }
        AppMessage::CreateCollection(name) => {
            create_collection(state, name);
        }
        AppMessage::ToggleCollectionMembership {
            capture_id,
            collection_id,
        } => {
            if state.collections.iter().any(|c| c.id == collection_id)
                && state.captures.iter().any(|c| c.id == capture_id)
            {
                if let Some(collection) =
                    state.collections.iter_mut().find(|c| c.id == collection_id)
                {
                    if collection.capture_ids.iter().any(|id| id == &capture_id) {
                        collection.capture_ids.retain(|id| id != &capture_id);
                    } else {
                        collection.capture_ids.push(capture_id.clone());
                    }
                }
                if let Some(capture) = state.captures.iter_mut().find(|c| c.id == capture_id) {
                    if capture.collection_ids.iter().any(|id| id == &collection_id) {
                        capture.collection_ids.retain(|id| id != &collection_id);
                    } else {
                        capture.collection_ids.push(collection_id.clone());
                    }
                }
                record_change(
                    state,
                    "collection-membership",
                    format!("Toggled {capture_id} in {collection_id}"),
                );
                debug!("collection membership toggled");
            }
        }
        AppMessage::SearchQueryChanged(query) => {
            // Non-mutating: typing a query never records a pending sync change.
            debug!(query_len = query.chars().count(), "search query changed");
            state.search_query = query;
            state.search_selected_index = 0;
            state.search_seq = state.search_seq.saturating_add(1);
            let trimmed = state.search_query.trim().to_owned();
            if trimmed.is_empty() {
                state.mcp_search_captures = None;
                state.mcp_search_tasks = None;
            } else if state.sync_status.connected
                && (state.sync_status.capabilities.can_search_remote
                    || state.sync_status.capabilities.can_read_todos)
            {
                effects.push(AppEffect::McpSearchRemote {
                    seq: state.search_seq,
                    query: trimmed,
                });
            }
        }
        AppMessage::SelectLibraryFilter(kind) => {
            state.library_filter = kind;
        }
        AppMessage::ToggleQuickCapture => {
            state.quick_capture_open = !state.quick_capture_open;
            if state.quick_capture_open {
                state.search_open = false;
                // A hover-revealed peeking sidebar steps out of the way of
                // the modal (Docked layouts are never touched).
                if state.sidebar_mode == SidebarMode::Overlay {
                    state.sidebar_mode = SidebarMode::Hidden;
                }
            }
            state.quick_capture_field = QuickCaptureField::Title;
        }
        AppMessage::ToggleSearch => {
            state.search_open = !state.search_open;
            if state.search_open {
                state.quick_capture_open = false;
                // Same auto-hide rule as Quick Capture: the peeking floating
                // sidebar never overlaps a freshly opened modal.
                if state.sidebar_mode == SidebarMode::Overlay {
                    state.sidebar_mode = SidebarMode::Hidden;
                }
            }
            state.search_selected_index = 0;
        }
        AppMessage::CloseOverlay => {
            state.search_selected_index = 0;
            state.quick_capture_field = QuickCaptureField::Title;
            if state.quick_capture_open || state.search_open {
                // First Esc tier: dismiss whichever modal is open, leaving
                // the sidebar layout and inspector selection untouched.
                state.quick_capture_open = false;
                state.search_open = false;
            } else if state.sidebar_mode == SidebarMode::Overlay {
                // Second Esc tier: no modal is open, so collapse the
                // floating sidebar overlay back to the hidden edge strip.
                state.sidebar_mode = SidebarMode::Hidden;
            } else {
                // Third Esc tier: neither modal nor sidebar overlay is
                // open, so dismiss the detail inspector instead.
                state.selected_capture = None;
            }
        }
        AppMessage::HideSidebar => {
            state.sidebar_mode = SidebarMode::Hidden;
            debug!("sidebar collapsed to hidden");
        }
        AppMessage::OpenSidebarOverlay => {
            state.sidebar_mode = SidebarMode::Overlay;
            debug!("sidebar raised as overlay");
        }
        AppMessage::PinSidebar => {
            state.sidebar_mode = SidebarMode::Docked;
            debug!("sidebar pinned back to docked");
        }
        AppMessage::ToggleSidebar => {
            state.sidebar_mode = match state.sidebar_mode {
                SidebarMode::Docked => SidebarMode::Hidden,
                SidebarMode::Hidden | SidebarMode::Overlay => SidebarMode::Docked,
            };
            debug!(sidebar_mode = ?state.sidebar_mode, "sidebar dock/undock toggled");
        }
        AppMessage::ToggleReducedMotion => {
            state.reduced_motion = !state.reduced_motion;
            debug!(
                reduced_motion = state.reduced_motion,
                "reduced-motion toggled"
            );
        }
        AppMessage::SearchMoveSelection(delta) => {
            // Keyboard navigation is pure presentation state: it never
            // records a pending sync change.
            if !state.search_open {
                return effects;
            }
            let query = state.search_query.trim().to_owned();
            if query.is_empty() {
                return effects;
            }
            let total = search_captures(state, &query).len() + search_tasks(state, &query).len();
            if total == 0 {
                state.search_selected_index = 0;
                return effects;
            }
            let current = state.search_selected_index.min(total - 1);
            let moved = (current as i32 + delta).clamp(0, total as i32 - 1);
            state.search_selected_index = moved as usize;
            debug!(
                index = state.search_selected_index,
                total, "search selection moved"
            );
        }
        AppMessage::SearchActivateSelected => {
            // Enter inside the Search overlay: resolve the highlighted row
            // against the live result lists, then delegate to the existing
            // transitions (capture open / task toggle).
            if !state.search_open {
                return effects;
            }
            let query = state.search_query.trim().to_owned();
            if query.is_empty() {
                return effects;
            }
            let activation = {
                let captures = search_captures(state, &query);
                let capture_count = captures.len();
                let total = capture_count + search_tasks(state, &query).len();
                if state.search_selected_index >= total {
                    None
                } else if state.search_selected_index < capture_count {
                    Some(AppMessage::OpenSearchResult(
                        captures[state.search_selected_index].id.clone(),
                    ))
                } else {
                    let tasks = search_tasks(state, &query);
                    Some(AppMessage::ToggleTaskComplete(
                        tasks[state.search_selected_index - capture_count]
                            .id
                            .clone(),
                    ))
                }
            };
            match activation {
                Some(message) => {
                    if matches!(message, AppMessage::ToggleTaskComplete(_)) {
                        state.search_open = false;
                        state.search_selected_index = 0;
                    }
                    effects.extend(update_with_effects(state, message));
                }
                None => {
                    state.search_selected_index = 0;
                }
            }
        }
        AppMessage::OpenSearchResult(id) => {
            state.search_selected_index = 0;
            if !state.captures.iter().any(|c| c.id == id)
                && let Some(hit) = state
                    .mcp_search_captures
                    .as_ref()
                    .and_then(|list| list.iter().find(|c| c.id == id))
                    .cloned()
            {
                state.captures.insert(0, hit);
            }
            if state.captures.iter().any(|c| c.id == id) {
                state.search_open = false;
                if matches!(state.view, WorkspaceView::Settings | WorkspaceView::Search) {
                    state.view = WorkspaceView::Library;
                }
                effects.extend(update_with_effects(state, AppMessage::SelectCapture(id)));
            }
        }
        AppMessage::DismissClipboardBanner => {
            state.clipboard_preview = None;
        }
        AppMessage::SelectCollection(id) => {
            state.selected_collection =
                id.filter(|id| state.collections.iter().any(|c| &c.id == id));
        }
        AppMessage::CollectionDraftChanged(value) => {
            state.collection_draft = value;
        }
        AppMessage::SubmitCollectionDraft => {
            let trimmed = state.collection_draft.trim();
            let name = if trimmed.is_empty() {
                NEW_COLLECTION_FALLBACK.to_owned()
            } else {
                trimmed.to_owned()
            };
            state.collection_draft = String::new();
            let id = create_collection(state, name);
            if !id.is_empty() {
                state.selected_collection = Some(id);
            }
        }
        AppMessage::DeleteCapture(id) => {
            if state.sync_status.connected && !state.sync_status.capabilities.can_delete_capture {
                state.mcp_error = Some(
                    "Essential MCP v1.0 does not expose recording or note deletion.".to_owned(),
                );
                return effects;
            }
            if !state.captures.iter().any(|c| c.id == id) {
                return effects;
            }
            state.captures.retain(|c| c.id != id);
            for collection in &mut state.collections {
                collection.capture_ids.retain(|cid| cid != &id);
            }
            for capture in &mut state.captures {
                capture.related_ids.retain(|rid| rid != &id);
            }
            for task in &mut state.tasks {
                if task.capture_id.as_deref() == Some(id.as_str()) {
                    task.capture_id = None;
                }
            }
            if state.selected_capture.as_deref() == Some(id.as_str()) {
                state.selected_capture = None;
            }
            record_change(state, "capture-delete", format!("Deleted capture {id}"));
            debug!("capture deleted across all references");
        }
        AppMessage::SimulateLoading => {
            state.load_state = ViewLoadState::Loading;
            debug!("view load state simulated: loading");
        }
        AppMessage::SimulateError(message) => {
            state.load_state = ViewLoadState::Error(message);
            debug!("view load state simulated: error");
        }
        AppMessage::SimulateEmpty => {
            state.load_state = ViewLoadState::Empty;
            debug!("view load state simulated: empty");
        }
        AppMessage::DismissError => {
            state.load_state = ViewLoadState::Ready;
            debug!("view error dismissed");
        }
        AppMessage::ResetMockData => {
            state.service.reset();
            state.captures = state
                .service
                .captures()
                .into_iter()
                .map(Capture::from)
                .collect();
            state.selected_capture = None;
            state.tasks = state
                .service
                .tasks()
                .into_iter()
                .map(SpaceTask::from)
                .collect();
            state.events = state
                .service
                .events()
                .into_iter()
                .map(SpaceEvent::from)
                .collect();
            state.collections = state
                .service
                .collections()
                .into_iter()
                .map(Collection::from)
                .collect();
            state.clipboard_preview =
                Some(ClipboardPreview::from(state.service.clipboard_preview()));
            state.quick_capture = QuickCaptureDraft::default();
            state.quick_capture_field = QuickCaptureField::Title;
            state.search_query = String::new();
            state.search_selected_index = 0;
            state.library_filter = None;
            state.quick_capture_open = false;
            state.search_open = false;
            state.sidebar_mode = SidebarMode::Docked;
            state.reduced_motion = false;
            state.selected_collection = None;
            state.collection_draft = String::new();
            state.sync_status = SyncStatus::from(state.service.sync_status());
            state.pending_changes.clear();
            state.load_state = ViewLoadState::Ready;
            state.mcp_auth = McpAuthState::Disconnected;
            state.mcp_callback_draft.clear();
            state.mcp_error = None;
            state.capture_details.clear();
            state.search_seq = 0;
            state.mcp_search_captures = None;
            state.mcp_search_tasks = None;
            debug!("synthetic sample data reset");
        }
        AppMessage::McpConnectBrowser => {
            state.mcp_auth = McpAuthState::StartingOAuth;
            state.mcp_error = None;
            state.mcp_callback_draft.clear();
            effects.push(AppEffect::McpStartOAuth { open_browser: true });
        }
        AppMessage::McpConnectManual => {
            state.mcp_auth = McpAuthState::StartingOAuth;
            state.mcp_error = None;
            state.mcp_callback_draft.clear();
            effects.push(AppEffect::McpStartOAuth {
                open_browser: false,
            });
        }
        AppMessage::McpOAuthStarted {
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
        AppMessage::McpOAuthFailed(err) => {
            state.mcp_auth = McpAuthState::Disconnected;
            state.mcp_error = Some(err);
        }
        AppMessage::McpCallbackDraftChanged(draft) => {
            state.mcp_callback_draft = draft;
        }
        AppMessage::McpSubmitManualCallback => {
            let trimmed = state.mcp_callback_draft.trim().to_owned();
            if trimmed.is_empty() {
                state.mcp_error = Some("Paste the full callback URL from your browser.".to_owned());
                return effects;
            }
            state.mcp_auth = McpAuthState::ExchangingCode;
            state.mcp_error = None;
            effects.push(AppEffect::McpCompleteManualCallback(trimmed));
        }
        AppMessage::McpCancelAuth => {
            state.mcp_auth = McpAuthState::Disconnected;
            state.mcp_callback_draft.clear();
            state.mcp_error = None;
            effects.push(AppEffect::McpCancelOAuth);
        }
        AppMessage::McpSyncRequested => {
            if state.sync_status.connected {
                state.mcp_auth = McpAuthState::Syncing;
                state.mcp_error = None;
                effects.push(AppEffect::McpSyncWorkspace);
            }
        }
        AppMessage::McpWorkspaceSynced(result) => match result {
            Ok(data) => {
                let data = *data;
                state.captures = data.captures;
                state.tasks = data.tasks;
                // Essential MCP v1.0 does not expose collections or events endpoints.
                state.events.clear();
                state.collections.clear();
                state.clipboard_preview = None;
                state.pending_changes.clear();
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
        AppMessage::McpCheckHealth => {
            if state.sync_status.connected {
                state.mcp_error = None;
                effects.push(AppEffect::McpCheckHealth);
            }
        }
        AppMessage::McpHealthResult(result) => match result {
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
        AppMessage::McpDisconnect => {
            state.mcp_error = None;
            effects.push(AppEffect::McpDisconnect);
        }
        AppMessage::McpDisconnected(result) => {
            let err_note = result.err();
            // Return cleanly to local sample/standalone mode.
            let _ = update_with_effects(state, AppMessage::ResetMockData);
            state.status = INITIAL_STATUS.to_owned();
            state.mcp_error = err_note;
        }
        AppMessage::McpDetailLoaded { capture_id, result } => match result {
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
        AppMessage::McpLoadTranscript(capture_id) => {
            if !state.sync_status.connected || !state.sync_status.capabilities.can_read_records {
                return effects;
            }
            let entry = state.capture_details.entry(capture_id.clone()).or_default();
            if entry.loading_transcript {
                return effects;
            }
            let offset = entry.transcript_next_offset.unwrap_or(0);
            entry.loading_transcript = true;
            effects.push(AppEffect::McpFetchTranscript { capture_id, offset });
        }
        AppMessage::McpTranscriptLoaded { capture_id, result } => match result {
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
        AppMessage::McpAcceptTodoSuggestion {
            record_id,
            suggestion_id,
        } => {
            if !state.sync_status.connected || !state.sync_status.capabilities.can_write_todos {
                state.mcp_error =
                    Some("Cannot accept suggestion: todos_write scope was not granted.".to_owned());
                return effects;
            }
            effects.push(AppEffect::McpAcceptSuggestion {
                record_id,
                suggestion_id,
            });
        }
        AppMessage::McpSuggestionAccepted {
            record_id,
            suggestion_id,
            result,
        } => match result {
            Ok(task) => {
                upsert_task(&mut state.tasks, task);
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
        AppMessage::McpDeleteTodo(todo_id) => {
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
            effects.push(AppEffect::McpDeleteTodo {
                todo_id,
                expected_updated_at,
            });
        }
        AppMessage::McpTodoMutated(result) => match result {
            Ok(task) => {
                upsert_task(&mut state.tasks, task);
                state.mcp_error = None;
            }
            Err(err) => {
                state.mcp_error = Some(err);
                if state.sync_status.connected {
                    // Resync on error (e.g. 409 conflict) so optimistic UI never diverges.
                    effects.push(AppEffect::McpSyncWorkspace);
                }
            }
        },
        AppMessage::McpTodoDeleted { todo_id, result } => match result {
            Ok(()) => {
                state.tasks.retain(|t| t.id != todo_id);
                state.mcp_error = None;
            }
            Err(err) => {
                state.mcp_error = Some(err);
                if state.sync_status.connected {
                    effects.push(AppEffect::McpSyncWorkspace);
                }
            }
        },
        AppMessage::McpSearchCompleted { seq, query, result } => {
            if seq != state.search_seq || query != state.search_query.trim() {
                return effects;
            }
            match result {
                Ok((captures, tasks)) => {
                    state.mcp_search_captures = Some(captures);
                    state.mcp_search_tasks = Some(tasks);
                }
                Err(err) => {
                    state.mcp_error = Some(err);
                }
            }
        }
        AppMessage::McpDismissError => {
            state.mcp_error = None;
        }
    }
    effects
}

fn upsert_task(tasks: &mut Vec<SpaceTask>, updated: SpaceTask) {
    if let Some(existing) = tasks.iter_mut().find(|t| t.id == updated.id) {
        *existing = updated;
    } else {
        tasks.insert(0, updated);
    }
}

/// Create a new manual collection; returns its id (empty when the name is
/// blank). Always records a pending change so the sync screen stays honest.
fn create_collection(state: &mut AppState, name: String) -> String {
    let name = name.trim().to_owned();
    if name.is_empty() {
        return String::new();
    }
    let id = format!("col-local-{}", state.collections.len() + 1);
    state.collections.push(Collection {
        id: id.clone(),
        name,
        smart: false,
        rule: None,
        capture_ids: Vec::new(),
    });
    record_change(
        state,
        "collection-create",
        format!("Created collection {id}"),
    );
    debug!("collection created");
    id
}

/// Record a local pending change through the service's sync boundary.
fn record_change(state: &mut AppState, kind: &'static str, summary: String) {
    let record = state.service.record_change(kind, summary);
    state.pending_changes.push(PendingChange {
        seq: record.seq,
        kind: record.kind,
        summary: record.summary,
    });
    state.sync_status = SyncStatus::from(state.service.sync_status());
}

/// Number of tasks that are upcoming or overdue.
pub fn open_task_count(state: &AppState) -> usize {
    state
        .tasks
        .iter()
        .filter(|t| t.status != TaskStatus::Completed)
        .count()
}

/// Capture counts per source kind, in kind order, for the library header.
pub fn library_source_counts(state: &AppState) -> Vec<(CaptureKind, usize)> {
    let kinds = [
        CaptureKind::Note,
        CaptureKind::Voice,
        CaptureKind::Screenshot,
        CaptureKind::Web,
    ];
    kinds
        .iter()
        .map(|kind| {
            (
                *kind,
                state.captures.iter().filter(|c| &c.kind == kind).count(),
            )
        })
        .collect()
}

/// Captures shown in the Library grid: search-filtered, then narrowed by the
/// selected kind chip (`None` keeps every kind).
pub fn library_filtered_captures(state: &AppState) -> Vec<&Capture> {
    filtered_captures(state)
        .into_iter()
        .filter(|capture| state.library_filter.is_none_or(|kind| capture.kind == kind))
        .collect()
}

/// Library captures matching the current search query (empty query = all).
pub fn filtered_captures(state: &AppState) -> Vec<&Capture> {
    let query = state.search_query.trim().to_lowercase();
    if query.is_empty() {
        return state.captures.iter().collect();
    }
    state
        .captures
        .iter()
        .filter(|c| capture_matches(c, &query))
        .collect()
}

/// The capture selected for the detail inspector, if any.
pub fn selected_capture(state: &AppState) -> Option<&Capture> {
    state
        .selected_capture
        .as_ref()
        .and_then(|id| state.captures.iter().find(|c| &c.id == id))
}

/// Tasks tied to a capture identifier.
pub fn tasks_for_capture<'a>(state: &'a AppState, capture_id: &str) -> Vec<&'a SpaceTask> {
    state
        .tasks
        .iter()
        .filter(|t| t.capture_id.as_deref() == Some(capture_id))
        .collect()
}

/// Captures linked as related to the given capture.
pub fn related_captures<'a>(state: &'a AppState, capture_id: &str) -> Vec<&'a Capture> {
    let Some(source) = state.captures.iter().find(|c| c.id == capture_id) else {
        return Vec::new();
    };
    source
        .related_ids
        .iter()
        .filter_map(|rid| state.captures.iter().find(|c| &c.id == rid))
        .collect()
}

/// Captures currently assigned to a collection.
pub fn captures_in_collection<'a>(state: &'a AppState, collection_id: &str) -> Vec<&'a Capture> {
    let Some(collection) = state.collections.iter().find(|c| c.id == collection_id) else {
        return Vec::new();
    };
    collection
        .capture_ids
        .iter()
        .filter_map(|cid| state.captures.iter().find(|c| &c.id == cid))
        .collect()
}

/// Search across capture titles, summaries, and bodies (or live Essential MCP
/// remote hits when connected).
pub fn search_captures<'a>(state: &'a AppState, query: &str) -> Vec<&'a Capture> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    if state.sync_status.connected
        && let Some(remote) = state.mcp_search_captures.as_ref()
    {
        return remote.iter().collect();
    }
    state
        .captures
        .iter()
        .filter(|c| capture_matches(c, &query))
        .collect()
}

/// Search across task titles (or live Essential MCP remote todo hits when connected).
pub fn search_tasks<'a>(state: &'a AppState, query: &str) -> Vec<&'a SpaceTask> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    if state.sync_status.connected
        && let Some(remote) = state.mcp_search_tasks.as_ref()
    {
        return remote.iter().collect();
    }
    state
        .tasks
        .iter()
        .filter(|t| t.title.to_lowercase().contains(&query))
        .collect()
}

fn capture_matches(capture: &Capture, query_lower: &str) -> bool {
    capture.title.to_lowercase().contains(query_lower)
        || capture.summary.to_lowercase().contains(query_lower)
        || capture.body.to_lowercase().contains(query_lower)
        || capture.kind.label().contains(query_lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boots_with_light_theme_and_honest_status() {
        let state = boot();
        assert_eq!(state.theme, ThemeMode::Light);
        assert_eq!(state.status, INITIAL_STATUS);
        assert_eq!(state.view, WorkspaceView::ForYou);
        assert_eq!(state.load_state, ViewLoadState::Ready);
    }

    #[test]
    fn boot_with_theme_respects_requested_theme() {
        let state = boot_with_theme(ThemeMode::Dark);
        assert_eq!(state.theme, ThemeMode::Dark);
        assert_eq!(state.status, INITIAL_STATUS);
    }

    #[test]
    fn boot_seeds_synthetic_space_data() {
        let state = boot();
        assert_eq!(state.captures.len(), 28);
        assert_eq!(state.tasks.len(), 12);
        assert_eq!(state.events.len(), 6);
        assert_eq!(state.collections.len(), 5);
        assert!(state.clipboard_preview.is_some());
        assert!(state.pending_changes.is_empty());
        assert!(!state.sync_status.connected);
        assert_eq!(state.sync_status.mode_label, "LOCAL · MCP OFFLINE");
    }

    #[test]
    fn theme_toggles_and_survive_data_transitions() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleTheme);
        assert_eq!(state.theme, ThemeMode::Dark);
        update(&mut state, AppMessage::ToggleTheme);
        assert_eq!(state.theme, ThemeMode::Light);
        update(&mut state, AppMessage::ToggleTheme);
        update(&mut state, AppMessage::QuickCaptureSave);
        assert_eq!(state.theme, ThemeMode::Dark);
        assert_eq!(state.status, INITIAL_STATUS);
    }

    #[test]
    fn select_nav_switches_all_views() {
        let mut state = boot();
        for view in [
            WorkspaceView::ForYou,
            WorkspaceView::Library,
            WorkspaceView::Collections,
            WorkspaceView::Search,
            WorkspaceView::Settings,
        ] {
            update(&mut state, AppMessage::SelectNav(view));
            assert_eq!(state.view, view);
        }
    }

    #[test]
    fn quick_capture_save_creates_note_and_records_change() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::QuickCaptureTitleChanged("Sample idea".to_owned()),
        );
        update(
            &mut state,
            AppMessage::QuickCaptureBodyChanged("Generic synthetic body".to_owned()),
        );
        update(&mut state, AppMessage::QuickCaptureSave);
        assert_eq!(state.captures.len(), 29);
        let saved = state.captures.last().expect("saved capture");
        assert_eq!(saved.kind, CaptureKind::Note);
        assert_eq!(saved.title, "Sample idea");
        assert_eq!(saved.created_label, "Just now");
        assert_eq!(state.quick_capture, QuickCaptureDraft::default());
        assert_eq!(state.pending_changes.len(), 1);
        assert_eq!(state.pending_changes[0].kind, "quick-capture");
    }

    #[test]
    fn quick_capture_save_ignores_empty_draft() {
        let mut state = boot();
        let before = state.captures.len();
        update(&mut state, AppMessage::QuickCaptureSave);
        assert_eq!(state.captures.len(), before);
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn clipboard_capture_consumes_preview() {
        let mut state = boot();
        update(&mut state, AppMessage::CaptureClipboard);
        assert_eq!(state.captures.len(), 29);
        assert_eq!(
            state.captures.last().unwrap().title,
            CLIPBOARD_CAPTURE_TITLE
        );
        assert!(state.clipboard_preview.is_none());
        update(&mut state, AppMessage::CaptureClipboard);
        assert_eq!(state.captures.len(), 29);
        assert_eq!(state.pending_changes.len(), 1);
        assert_eq!(state.pending_changes[0].kind, "clipboard-capture");
    }

    #[test]
    fn select_capture_sets_inspector_target() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::SelectCapture("cap-web-1".to_owned()),
        );
        assert_eq!(
            selected_capture(&state).map(|c| c.id.as_str()),
            Some("cap-web-1")
        );
        update(
            &mut state,
            AppMessage::SelectCapture("nonexistent".to_owned()),
        );
        assert_eq!(
            selected_capture(&state).map(|c| c.id.as_str()),
            Some("cap-web-1")
        );
        update(&mut state, AppMessage::DeselectCapture);
        assert!(selected_capture(&state).is_none());
    }

    #[test]
    fn task_toggle_flips_completion_and_counts_open_tasks() {
        let mut state = boot();
        assert_eq!(open_task_count(&state), 8);
        update(
            &mut state,
            AppMessage::ToggleTaskComplete("task-1".to_owned()),
        );
        assert_eq!(state.tasks[0].status, TaskStatus::Completed);
        assert_eq!(open_task_count(&state), 7);
        update(
            &mut state,
            AppMessage::ToggleTaskComplete("task-1".to_owned()),
        );
        assert_eq!(state.tasks[0].status, TaskStatus::Upcoming);
        assert_eq!(open_task_count(&state), 8);
        assert_eq!(state.pending_changes.len(), 2);
        assert_eq!(state.pending_changes[0].kind, "task-toggle");
    }

    #[test]
    fn collection_create_and_membership_toggle_round_trip() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::CreateCollection("Sample pile".to_owned()),
        );
        let created_id = state.collections.last().unwrap().id.clone();
        assert!(!state.collections.last().unwrap().smart);
        update(
            &mut state,
            AppMessage::ToggleCollectionMembership {
                capture_id: "cap-note-1".to_owned(),
                collection_id: created_id.clone(),
            },
        );
        assert!(
            captures_in_collection(&state, &created_id)
                .iter()
                .any(|c| c.id == "cap-note-1")
        );
        update(
            &mut state,
            AppMessage::ToggleCollectionMembership {
                capture_id: "cap-note-1".to_owned(),
                collection_id: created_id.clone(),
            },
        );
        assert!(captures_in_collection(&state, &created_id).is_empty());
        update(
            &mut state,
            AppMessage::ToggleCollectionMembership {
                capture_id: "cap-note-1".to_owned(),
                collection_id: "no-such-collection".to_owned(),
            },
        );
        assert_eq!(
            state
                .pending_changes
                .iter()
                .filter(|p| p.kind == "collection-membership")
                .count(),
            2
        );
    }

    #[test]
    fn empty_collection_name_is_ignored() {
        let mut state = boot();
        update(&mut state, AppMessage::CreateCollection("   ".to_owned()));
        assert_eq!(state.collections.len(), 5);
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn search_queries_match_captures_and_tasks() {
        let state = boot();
        assert_eq!(search_captures(&state, "example").len(), 7);
        assert_eq!(search_captures(&state, "VOICE").len(), 6);
        assert_eq!(search_captures(&state, "").len(), 0);
        assert_eq!(search_tasks(&state, "sample").len(), 10);
        let mut state = boot();
        update(
            &mut state,
            AppMessage::SearchQueryChanged("screenshot".to_owned()),
        );
        assert_eq!(filtered_captures(&state).len(), 7);
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn delete_capture_cleans_all_references() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::SelectCapture("cap-shot-1".to_owned()),
        );
        update(
            &mut state,
            AppMessage::DeleteCapture("cap-shot-1".to_owned()),
        );
        assert_eq!(state.captures.len(), 27);
        assert!(state.selected_capture.is_none());
        assert!(
            !state
                .captures
                .iter()
                .any(|c| c.related_ids.iter().any(|r| r == "cap-shot-1"))
        );
        for collection in &state.collections {
            assert!(!collection.capture_ids.iter().any(|id| id == "cap-shot-1"));
        }
        for task in &state.tasks {
            assert_ne!(task.capture_id.as_deref(), Some("cap-shot-1"));
        }
        assert_eq!(state.pending_changes.last().unwrap().kind, "capture-delete");
    }

    #[test]
    fn delete_unknown_capture_is_noop() {
        let mut state = boot();
        let before = state.clone();
        update(&mut state, AppMessage::DeleteCapture("nope".to_owned()));
        assert_eq!(state, before);
    }

    #[test]
    fn capture_related_and_task_queries_resolve() {
        let state = boot();
        assert_eq!(related_captures(&state, "cap-note-1").len(), 2);
        assert!(related_captures(&state, "nonexistent").is_empty());
        assert_eq!(tasks_for_capture(&state, "cap-shot-1").len(), 2);
        assert_eq!(captures_in_collection(&state, "col-manual-1").len(), 3);
        assert!(captures_in_collection(&state, "nope").is_empty());
    }

    #[test]
    fn library_source_counts_cover_all_kinds() {
        let state = boot();
        let counts = library_source_counts(&state);
        assert_eq!(counts.len(), 4);
        assert_eq!(counts.iter().map(|(_, n)| n).sum::<usize>(), 28);
        assert!(
            counts
                .iter()
                .any(|(k, n)| *k == CaptureKind::Web && *n == 7)
        );
    }

    #[test]
    fn load_state_simulations_transition_correctly() {
        let mut state = boot();
        update(&mut state, AppMessage::SimulateLoading);
        assert_eq!(state.load_state, ViewLoadState::Loading);
        update(&mut state, AppMessage::SimulateError("boom".to_owned()));
        assert_eq!(state.load_state, ViewLoadState::Error("boom".to_owned()));
        update(&mut state, AppMessage::DismissError);
        assert_eq!(state.load_state, ViewLoadState::Ready);
        update(&mut state, AppMessage::SimulateEmpty);
        assert_eq!(state.load_state, ViewLoadState::Empty);
    }

    #[test]
    fn reset_mock_data_restores_pristine_state() {
        let mut state = boot();
        let pristine = boot();
        update(
            &mut state,
            AppMessage::QuickCaptureTitleChanged("x".to_owned()),
        );
        update(&mut state, AppMessage::QuickCaptureSave);
        update(&mut state, AppMessage::CaptureClipboard);
        update(
            &mut state,
            AppMessage::ToggleTaskComplete("task-2".to_owned()),
        );
        update(&mut state, AppMessage::CreateCollection("Temp".to_owned()));
        update(
            &mut state,
            AppMessage::DeleteCapture("cap-note-2".to_owned()),
        );
        update(&mut state, AppMessage::SimulateError("bad".to_owned()));
        update(&mut state, AppMessage::ResetMockData);
        assert_eq!(state.captures, pristine.captures);
        assert_eq!(state.tasks, pristine.tasks);
        assert_eq!(state.events, pristine.events);
        assert_eq!(state.collections, pristine.collections);
        assert_eq!(state.clipboard_preview, pristine.clipboard_preview);
        assert!(state.pending_changes.is_empty());
        assert_eq!(state.load_state, ViewLoadState::Ready);
        assert!(!state.sync_status.connected);
    }

    #[test]
    fn pending_changes_stay_honestly_offline() {
        let mut state = boot();
        update(&mut state, AppMessage::QuickCaptureSave); // empty -> ignored
        update(
            &mut state,
            AppMessage::QuickCaptureBodyChanged("body".to_owned()),
        );
        update(&mut state, AppMessage::QuickCaptureSave);
        assert_eq!(state.pending_changes.len(), 1);
        assert!(!state.sync_status.connected);
        assert_eq!(state.sync_status.mode_label, "LOCAL · MCP OFFLINE");
        assert!(state.pending_changes[0].seq > 0);
    }

    #[test]
    fn search_typing_records_no_pending_changes() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::SearchQueryChanged("voice".to_owned()),
        );
        update(&mut state, AppMessage::SearchQueryChanged(String::new()));
        assert!(state.pending_changes.is_empty());
        assert!(!state.sync_status.connected);
    }

    #[test]
    fn library_filter_narrows_the_grid_with_live_counts() {
        let mut state = boot();
        assert_eq!(
            library_filtered_captures(&state).len(),
            state.captures.len()
        );
        update(
            &mut state,
            AppMessage::SelectLibraryFilter(Some(CaptureKind::Voice)),
        );
        let voices = library_filtered_captures(&state);
        assert_eq!(voices.len(), 6);
        assert!(voices.iter().all(|c| c.kind == CaptureKind::Voice));
        update(&mut state, AppMessage::SelectLibraryFilter(None));
        assert_eq!(
            library_filtered_captures(&state).len(),
            state.captures.len()
        );
    }

    #[test]
    fn quick_capture_drawer_toggles_without_mutating() {
        let mut state = boot();
        assert!(!state.quick_capture_open);
        assert!(!state.search_open);
        update(&mut state, AppMessage::ToggleQuickCapture);
        assert!(state.quick_capture_open);
        assert!(!state.search_open);
        update(&mut state, AppMessage::ToggleSearch);
        assert!(state.search_open);
        assert!(!state.quick_capture_open);
        update(&mut state, AppMessage::CloseOverlay);
        assert!(!state.quick_capture_open);
        assert!(!state.search_open);
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn quick_capture_with_due_creates_linked_task_and_closes_overlay() {
        let mut state = boot();
        let tasks_before = state.tasks.len();
        update(&mut state, AppMessage::ToggleQuickCapture);
        update(
            &mut state,
            AppMessage::QuickCaptureTitleChanged("Sample task title".to_owned()),
        );
        update(
            &mut state,
            AppMessage::QuickCaptureDueChanged("Tomorrow 14:00".to_owned()),
        );
        update(&mut state, AppMessage::QuickCaptureSave);
        assert!(!state.quick_capture_open);
        assert_eq!(state.tasks.len(), tasks_before + 1);
        assert_eq!(state.tasks[0].title, "Sample task title");
        assert_eq!(state.tasks[0].due_label, "Tomorrow 14:00");
        assert!(state.tasks[0].capture_id.is_some());
    }

    #[test]
    fn open_search_result_selects_capture_and_closes_search_overlay() {
        let mut state = boot();
        update(&mut state, AppMessage::SelectNav(WorkspaceView::Settings));
        update(&mut state, AppMessage::ToggleSearch);
        assert!(state.search_open);
        update(
            &mut state,
            AppMessage::OpenSearchResult("cap-note-1".to_owned()),
        );
        assert!(!state.search_open);
        assert_eq!(state.selected_capture.as_deref(), Some("cap-note-1"));
        assert_eq!(state.view, WorkspaceView::Library);
    }

    #[test]
    fn clipboard_banner_can_be_dismissed_without_capturing() {
        let mut state = boot();
        assert!(state.clipboard_preview.is_some());
        update(&mut state, AppMessage::DismissClipboardBanner);
        assert!(state.clipboard_preview.is_none());
        assert!(state.pending_changes.is_empty());
        assert_eq!(state.captures.len(), 28);
    }

    #[test]
    fn collection_draft_submit_creates_and_selects_with_fallback() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::CollectionDraftChanged("  Sample pile  ".to_owned()),
        );
        update(&mut state, AppMessage::SubmitCollectionDraft);
        let created = state.collections.last().unwrap().clone();
        assert_eq!(created.name, "Sample pile");
        assert_eq!(
            state.selected_collection.as_deref(),
            Some(created.id.as_str())
        );
        assert_eq!(state.collection_draft, "");
        assert_eq!(
            state.pending_changes.last().unwrap().kind,
            "collection-create"
        );

        update(
            &mut state,
            AppMessage::CollectionDraftChanged("   ".to_owned()),
        );
        update(&mut state, AppMessage::SubmitCollectionDraft);
        assert_eq!(
            state.collections.last().unwrap().name,
            NEW_COLLECTION_FALLBACK
        );

        update(
            &mut state,
            AppMessage::SelectCollection(Some("missing".to_owned())),
        );
        assert_eq!(state.selected_collection.as_deref(), None);
        update(
            &mut state,
            AppMessage::SelectCollection(Some(created.id.clone())),
        );
        assert_eq!(
            state.selected_collection.as_deref(),
            Some(created.id.as_str())
        );
    }

    #[test]
    fn reset_clears_new_ui_state_fields() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::SelectLibraryFilter(Some(CaptureKind::Web)),
        );
        update(&mut state, AppMessage::ToggleQuickCapture);
        update(&mut state, AppMessage::DismissClipboardBanner);
        update(
            &mut state,
            AppMessage::CollectionDraftChanged("Sample pile".to_owned()),
        );
        update(&mut state, AppMessage::SubmitCollectionDraft);
        update(&mut state, AppMessage::ResetMockData);
        assert_eq!(state, boot());
    }

    #[test]
    fn search_selection_starts_at_zero_and_resets_on_refresh() {
        let mut state = boot();
        assert_eq!(state.search_selected_index, 0);
        update(&mut state, AppMessage::ToggleSearch);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        update(&mut state, AppMessage::SearchMoveSelection(2));
        assert_eq!(state.search_selected_index, 2);
        // Re-running the result list (typing) resets the highlight.
        update(
            &mut state,
            AppMessage::SearchQueryChanged("sampl".to_owned()),
        );
        assert_eq!(state.search_selected_index, 0);
        // Toggling Search resets the highlight on both open and close.
        update(&mut state, AppMessage::SearchMoveSelection(1));
        assert_eq!(state.search_selected_index, 1);
        update(&mut state, AppMessage::ToggleSearch);
        assert_eq!(state.search_selected_index, 0);
        // CloseOverlay and ResetMockData reset the highlight too.
        update(&mut state, AppMessage::ToggleSearch);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        update(&mut state, AppMessage::SearchMoveSelection(3));
        update(&mut state, AppMessage::CloseOverlay);
        assert_eq!(state.search_selected_index, 0);
        update(&mut state, AppMessage::ToggleSearch);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        update(&mut state, AppMessage::SearchMoveSelection(3));
        update(&mut state, AppMessage::ResetMockData);
        assert_eq!(state.search_selected_index, 0);
        assert_eq!(state, boot());
    }

    #[test]
    fn search_move_selection_clamps_at_top_and_bottom() {
        let mut state = boot();
        let query = "sample";
        let capture_count = search_captures(&state, query).len();
        let task_count = search_tasks(&state, query).len();
        assert!(capture_count > 0 && task_count > 0);
        let total = capture_count + task_count;
        update(&mut state, AppMessage::ToggleSearch);
        update(&mut state, AppMessage::SearchQueryChanged(query.to_owned()));
        // Up at the first row stays at the first row (no wraparound).
        update(&mut state, AppMessage::SearchMoveSelection(-1));
        assert_eq!(state.search_selected_index, 0);
        update(&mut state, AppMessage::SearchMoveSelection(-5));
        assert_eq!(state.search_selected_index, 0);
        // Down past the last row clamps at the last row (no wraparound).
        update(&mut state, AppMessage::SearchMoveSelection(total as i32));
        assert_eq!(state.search_selected_index, total - 1);
        update(&mut state, AppMessage::SearchMoveSelection(1));
        assert_eq!(state.search_selected_index, total - 1);
        update(&mut state, AppMessage::SearchMoveSelection(-1));
        assert_eq!(state.search_selected_index, total - 2);
        // In-range multi-step moves still land exactly (captures then tasks).
        update(
            &mut state,
            AppMessage::SearchMoveSelection(-((total - 2) as i32)),
        );
        assert_eq!(state.search_selected_index, 0);
        update(
            &mut state,
            AppMessage::SearchMoveSelection(capture_count as i32),
        );
        assert_eq!(state.search_selected_index, capture_count);
        // Overshooting forward from mid-list clamps at the bottom instead of
        // wrapping across captures and tasks.
        update(
            &mut state,
            AppMessage::SearchMoveSelection(total as i32 + 2),
        );
        assert_eq!(state.search_selected_index, total - 1);
        // Navigation never records a pending sync change.
        assert!(state.pending_changes.is_empty());
        assert!(!state.sync_status.connected);
    }

    #[test]
    fn quick_capture_cycle_field_walks_fields_forward_and_back() {
        let mut state = boot();
        assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
        // Closed modal: cycling is a no-op with zero recorded changes.
        let before = state.clone();
        update(
            &mut state,
            AppMessage::QuickCaptureCycleField { reverse: false },
        );
        assert_eq!(state, before);
        update(&mut state, AppMessage::ToggleQuickCapture);
        assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
        update(
            &mut state,
            AppMessage::QuickCaptureCycleField { reverse: false },
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Details);
        update(
            &mut state,
            AppMessage::QuickCaptureCycleField { reverse: false },
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Due);
        // Forward cycle wraps back to the first field.
        update(
            &mut state,
            AppMessage::QuickCaptureCycleField { reverse: false },
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
        // Shift+Tab walks backwards: Title -> Due -> Details -> Title.
        update(
            &mut state,
            AppMessage::QuickCaptureCycleField { reverse: true },
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Due);
        update(
            &mut state,
            AppMessage::QuickCaptureCycleField { reverse: true },
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Details);
        update(
            &mut state,
            AppMessage::QuickCaptureCycleField { reverse: true },
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
        // Tab cycling never records a pending sync change.
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn quick_capture_field_syncs_with_text_changes_and_resets() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleQuickCapture);
        update(
            &mut state,
            AppMessage::QuickCaptureCycleField { reverse: false },
        );
        update(
            &mut state,
            AppMessage::QuickCaptureCycleField { reverse: false },
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Due);
        // Typing in an input syncs the tracked field to that input.
        update(
            &mut state,
            AppMessage::QuickCaptureTitleChanged("Idea".to_owned()),
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
        update(
            &mut state,
            AppMessage::QuickCaptureBodyChanged("Body".to_owned()),
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Details);
        update(
            &mut state,
            AppMessage::QuickCaptureDueChanged("Tomorrow".to_owned()),
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Due);
        // Saving resets to Title and closes the modal.
        update(&mut state, AppMessage::QuickCaptureSave);
        assert!(!state.quick_capture_open);
        assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
        // CloseOverlay resets to Title.
        update(&mut state, AppMessage::ToggleQuickCapture);
        update(
            &mut state,
            AppMessage::QuickCaptureCycleField { reverse: true },
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Due);
        update(&mut state, AppMessage::CloseOverlay);
        assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
        // ResetMockData resets to Title and the pristine sample state.
        update(&mut state, AppMessage::ToggleQuickCapture);
        update(
            &mut state,
            AppMessage::QuickCaptureCycleField { reverse: false },
        );
        assert_eq!(state.quick_capture_field, QuickCaptureField::Details);
        update(&mut state, AppMessage::ResetMockData);
        assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
        assert_eq!(state, boot());
    }

    #[test]
    fn search_move_selection_is_noop_outside_the_overlay() {
        let mut state = boot();
        let before = state.clone();
        update(&mut state, AppMessage::SearchMoveSelection(1));
        assert_eq!(state, before);
        update(&mut state, AppMessage::ToggleSearch);
        // Open but empty query: still a no-op with zero recorded changes.
        update(&mut state, AppMessage::SearchMoveSelection(1));
        assert_eq!(state.search_selected_index, 0);
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn search_activate_selected_opens_highlighted_capture() {
        let mut state = boot();
        update(&mut state, AppMessage::SelectNav(WorkspaceView::Settings));
        update(&mut state, AppMessage::ToggleSearch);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("voice".to_owned()),
        );
        let captures = search_captures(&state, "voice");
        assert!(captures.len() >= 2);
        let wanted = captures[1].id.clone();
        drop(captures);
        update(&mut state, AppMessage::SearchMoveSelection(1));
        update(&mut state, AppMessage::SearchActivateSelected);
        assert!(!state.search_open);
        assert_eq!(state.selected_capture.as_deref(), Some(wanted.as_str()));
        assert_eq!(state.view, WorkspaceView::Library);
        assert_eq!(state.search_selected_index, 0);
        // Opening a search result is presentation-only: nothing queued to sync.
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn search_activate_selected_toggles_highlighted_task() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleSearch);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        let capture_count = search_captures(&state, "sample").len();
        let tasks = search_tasks(&state, "sample");
        assert!(!tasks.is_empty());
        let wanted = tasks[0].id.clone();
        let status_before = tasks[0].status;
        assert_ne!(status_before, TaskStatus::Completed);
        drop(tasks);
        update(
            &mut state,
            AppMessage::SearchMoveSelection(capture_count as i32),
        );
        assert_eq!(state.search_selected_index, capture_count);
        update(&mut state, AppMessage::SearchActivateSelected);
        assert!(!state.search_open);
        assert_eq!(state.search_selected_index, 0);
        let toggled = state
            .tasks
            .iter()
            .find(|t| t.id == wanted)
            .expect("highlighted task");
        assert_eq!(toggled.status, TaskStatus::Completed);
        assert_eq!(state.pending_changes.len(), 1);
        assert_eq!(state.pending_changes[0].kind, "task-toggle");
    }

    #[test]
    fn search_activate_selected_is_noop_when_out_of_range_or_closed() {
        let mut state = boot();
        let before = state.clone();
        update(&mut state, AppMessage::SearchActivateSelected);
        assert_eq!(state, before);
        update(&mut state, AppMessage::ToggleSearch);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("example".to_owned()),
        );
        let total =
            search_captures(&state, "example").len() + search_tasks(&state, "example").len();
        assert!(total > 0);
        // Move always keeps the highlight in range, so activation resolves a
        // capture; verify the out-of-range path by moving beyond the total
        // repeatedly and checking the highlight stays valid.
        update(&mut state, AppMessage::SearchMoveSelection(total as i32));
        assert!(state.search_selected_index < total);
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn close_overlay_dismisses_modal_first_then_inspector() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::SelectCapture("cap-note-1".to_owned()),
        );
        update(&mut state, AppMessage::ToggleQuickCapture);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("note".to_owned()),
        );
        update(&mut state, AppMessage::SearchMoveSelection(2));
        // Tier 1: a modal is open, so CloseOverlay closes it and keeps the
        // inspector selection.
        update(&mut state, AppMessage::CloseOverlay);
        assert!(!state.quick_capture_open);
        assert!(!state.search_open);
        assert_eq!(state.selected_capture.as_deref(), Some("cap-note-1"));
        assert_eq!(state.search_selected_index, 0);
        // Tier 2: no modal open, so CloseOverlay dismisses the inspector.
        update(&mut state, AppMessage::CloseOverlay);
        assert_eq!(state.selected_capture, None);
        // Neither Esc tier records a pending sync change.
        assert!(state.pending_changes.is_empty());
        assert!(!state.sync_status.connected);
    }

    #[test]
    fn sidebar_and_reduced_motion_boot_with_defaults() {
        let state = boot();
        assert_eq!(state.sidebar_mode, SidebarMode::Docked);
        assert_eq!(SidebarMode::default(), SidebarMode::Docked);
        assert!(!state.reduced_motion);
    }

    #[test]
    fn toggle_sidebar_flips_docked_to_hidden_and_back() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleSidebar);
        assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
        update(&mut state, AppMessage::ToggleSidebar);
        assert_eq!(state.sidebar_mode, SidebarMode::Docked);
        // Re-docking from the hover-revealed Overlay position docks too.
        update(&mut state, AppMessage::OpenSidebarOverlay);
        assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
        update(&mut state, AppMessage::ToggleSidebar);
        assert_eq!(state.sidebar_mode, SidebarMode::Docked);
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn opening_search_or_quick_capture_auto_hides_a_peeking_overlay() {
        let mut state = boot();
        update(&mut state, AppMessage::OpenSidebarOverlay);
        update(&mut state, AppMessage::ToggleSearch);
        assert!(state.search_open);
        assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
        // Closing the modal leaves the sidebar Hidden (hover can peek again).
        update(&mut state, AppMessage::ToggleSearch);
        assert!(!state.search_open);
        assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
        update(&mut state, AppMessage::OpenSidebarOverlay);
        update(&mut state, AppMessage::ToggleQuickCapture);
        assert!(state.quick_capture_open);
        assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
        // A Docked layout is never auto-hidden by opening a modal, and no
        // sidebar transition records a pending sync change.
        let mut docked = boot();
        update(&mut docked, AppMessage::ToggleSearch);
        assert_eq!(docked.sidebar_mode, SidebarMode::Docked);
        assert!(docked.pending_changes.is_empty());
    }

    #[test]
    fn sidebar_explicit_transitions_and_reduced_motion_record_no_pending_changes() {
        let mut state = boot();
        update(&mut state, AppMessage::OpenSidebarOverlay);
        assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
        update(&mut state, AppMessage::PinSidebar);
        assert_eq!(state.sidebar_mode, SidebarMode::Docked);
        update(&mut state, AppMessage::HideSidebar);
        assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
        update(&mut state, AppMessage::PinSidebar);
        assert_eq!(state.sidebar_mode, SidebarMode::Docked);
        update(&mut state, AppMessage::ToggleReducedMotion);
        assert!(state.reduced_motion);
        update(&mut state, AppMessage::ToggleReducedMotion);
        assert!(!state.reduced_motion);
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn close_overlay_esc_chain_prefers_modal_then_sidebar_overlay_then_inspector() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::SelectCapture("cap-note-1".to_owned()),
        );
        update(&mut state, AppMessage::OpenSidebarOverlay);
        update(&mut state, AppMessage::ToggleSearch);
        // Round 4N: opening Search auto-hides the peeking Overlay sidebar.
        assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
        // Re-peek the sidebar via hover so the Esc tiers stay exercised.
        update(&mut state, AppMessage::OpenSidebarOverlay);
        // Tier 1: modal wins over everything.
        update(&mut state, AppMessage::CloseOverlay);
        assert!(!state.search_open);
        assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
        assert_eq!(state.selected_capture.as_deref(), Some("cap-note-1"));
        // Tier 2: the overlay sidebar collapses before the inspector.
        update(&mut state, AppMessage::CloseOverlay);
        assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
        assert_eq!(state.selected_capture.as_deref(), Some("cap-note-1"));
        // Tier 3: with no modal and no overlay sidebar, the inspector goes.
        update(&mut state, AppMessage::CloseOverlay);
        assert_eq!(state.selected_capture, None);
        // No Esc tier records a pending sync change.
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn reset_restores_sidebar_and_reduced_motion_defaults() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleSidebar);
        update(&mut state, AppMessage::ToggleSidebar);
        update(&mut state, AppMessage::ToggleReducedMotion);
        update(&mut state, AppMessage::ResetMockData);
        assert_eq!(state.sidebar_mode, SidebarMode::Docked);
        assert!(!state.reduced_motion);
        assert_eq!(state, boot());
    }

    #[test]
    fn mcp_connect_sync_detail_suggestion_and_disconnect_flow() {
        let mut state = boot();
        let start_fx = update_with_effects(&mut state, AppMessage::McpConnectManual);
        assert_eq!(state.mcp_auth, McpAuthState::StartingOAuth);
        assert_eq!(
            start_fx,
            vec![AppEffect::McpStartOAuth {
                open_browser: false
            }]
        );

        let sync = McpSyncData {
            captures: vec![Capture {
                id: "rec-1".to_owned(),
                kind: CaptureKind::Voice,
                title: "Weekly standup".to_owned(),
                summary: "Discussed MCP client".to_owned(),
                body: String::new(),
                audio_duration: Some("03:20".to_owned()),
                image_caption: None,
                image_asset: None,
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: "2026-12-07 10:00".to_owned(),
            }],
            tasks: vec![SpaceTask {
                id: "todo-1".to_owned(),
                title: "Ship Essential MCP".to_owned(),
                due_label: "Tomorrow".to_owned(),
                status: TaskStatus::Upcoming,
                capture_id: Some("rec-1".to_owned()),
                priority: Some("HIGH".to_owned()),
                updated_at: Some("2026-12-07T10:00:00Z".to_owned()),
            }],
            granted_scopes: vec![
                "search_read".to_owned(),
                "records_read".to_owned(),
                "todos_read".to_owned(),
                "todos_write".to_owned(),
            ],
            server_label: "Essential 1.0".to_owned(),
            capabilities: WorkspaceCapabilities {
                local_full: false,
                read_only: false,
                can_search_remote: true,
                can_read_records: true,
                can_read_notes: false,
                can_read_todos: true,
                can_write_todos: true,
                can_delete_todos: false,
                can_create_capture: false,
                can_delete_capture: false,
            },
            warnings: vec!["recordings: upstream device gate".to_owned()],
        };
        let _ = update_with_effects(
            &mut state,
            AppMessage::McpWorkspaceSynced(Ok(Box::new(sync))),
        );
        assert!(state.sync_status.connected);
        assert!(
            state
                .mcp_error
                .as_deref()
                .is_some_and(|e| e.contains("upstream device gate"))
        );
        assert_eq!(state.captures.len(), 1);
        assert!(state.collections.is_empty());

        // Selecting a live recording lazily fetches its full summary/suggestions.
        let fx = update_with_effects(&mut state, AppMessage::SelectCapture("rec-1".to_owned()));
        assert_eq!(
            fx,
            vec![AppEffect::McpFetchDetail {
                capture_id: "rec-1".to_owned(),
                kind: CaptureKind::Voice,
            }]
        );

        // Deleting captures is refused honestly in Essential MCP v1.0.
        let _ = update_with_effects(&mut state, AppMessage::DeleteCapture("rec-1".to_owned()));
        assert_eq!(state.captures.len(), 1);
        assert!(state.mcp_error.is_some());

        // Disconnecting restores local mode cleanly.
        let disc_fx = update_with_effects(&mut state, AppMessage::McpDisconnect);
        assert_eq!(disc_fx, vec![AppEffect::McpDisconnect]);
        let _ = update_with_effects(&mut state, AppMessage::McpDisconnected(Ok(())));
        assert!(!state.sync_status.connected);
        assert_eq!(state.mcp_auth, McpAuthState::Disconnected);
    }

    #[test]
    fn mcp_search_drops_stale_sequence_numbers() {
        let mut state = boot();
        state.sync_status.connected = true;
        state.sync_status.capabilities.can_search_remote = true;

        let fx1 = update_with_effects(
            &mut state,
            AppMessage::SearchQueryChanged("alpha".to_owned()),
        );
        let fx2 = update_with_effects(
            &mut state,
            AppMessage::SearchQueryChanged("beta".to_owned()),
        );
        assert_eq!(
            fx1,
            vec![AppEffect::McpSearchRemote {
                seq: 1,
                query: "alpha".to_owned()
            }]
        );
        assert_eq!(
            fx2,
            vec![AppEffect::McpSearchRemote {
                seq: 2,
                query: "beta".to_owned()
            }]
        );

        // Stale seq=1 response must be ignored.
        let _ = update_with_effects(
            &mut state,
            AppMessage::McpSearchCompleted {
                seq: 1,
                query: "alpha".to_owned(),
                result: Ok((Vec::new(), Vec::new())),
            },
        );
        assert!(state.mcp_search_captures.is_none());

        // Matching seq=2 response is accepted.
        let _ = update_with_effects(
            &mut state,
            AppMessage::McpSearchCompleted {
                seq: 2,
                query: "beta".to_owned(),
                result: Ok((Vec::new(), Vec::new())),
            },
        );
        assert!(state.mcp_search_captures.is_some());
    }
}
