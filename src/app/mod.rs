//! Layer 1 — pure application core for the Essential Space shell (Phase 4D).
//!
//! This module must never import `iced`, the database layer, or the
//! integrations layer. It holds application state, messages, and
//! state-transition logic in plain Rust, coordinating through
//! [`crate::services`] only. All data is synthetic sample data and the MCP
//! sync status is honestly offline until an Essential Space MCP server is
//! wired in.

pub mod ai_runtime;
pub mod domain;
pub mod mcp_runtime;
pub mod store_runtime;

use std::collections::BTreeMap;

use tracing::debug;

pub use ai_runtime::AiRuntime;
pub use domain::{
    AiConfigData, AiExtractedTask, AiHealthData, AiProcessedCapture, Capture, CaptureDetail,
    CaptureDetailData, CaptureKind, ClipboardAttach, ClipboardPreview, Collection, ExtractedLink,
    LocalSearchHits, LocalWorkspaceData, McpAuthState, McpSyncData, PendingChange,
    QuickCaptureDraft, RecordedVoiceClip, SpaceEvent, SpaceTask, StoreOpenTarget, SyncStatus,
    TaskStatus, TodoSuggestion, TranscriptChunkData, ViewLoadState, VoiceCaptureMode,
    WorkspaceCapabilities, WorkspaceView,
};
pub use mcp_runtime::McpRuntime;
pub use store_runtime::StoreRuntime;

use crate::services::{
    MCP_CONNECTED_MODE_LABEL, MCP_CONNECTED_NOTE, SpaceService, format_created_label,
    format_local_iso, format_relative_label, is_overdue, now_local, parse_due_input,
};

/// Presentation mode toggled by the user (Light / Dark / Extra Dark OLED).
///
/// Dark is Nothing's layered neutral gray tier; Extra Dark is the pure OLED
/// black tier persisted as a nested preference under Dark mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
    /// Pure-black OLED tier, nested under Dark mode.
    ExtraDark,
}

impl ThemeMode {
    /// `true` for either dark tier (Dark or Extra Dark OLED).
    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::ExtraDark)
    }

    /// The dark tier selected by the persisted extra-dark preference.
    pub fn dark_tier(extra_dark_preferred: bool) -> Self {
        if extra_dark_preferred {
            Self::ExtraDark
        } else {
            Self::Dark
        }
    }

    /// Settings label persisted by the local store.
    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::ExtraDark => "extra_dark",
        }
    }

    /// Parse a persisted settings label (unknown values fall back to light).
    pub fn from_label(label: &str) -> Self {
        match label {
            "dark" => Self::Dark,
            "extra_dark" => Self::ExtraDark,
            _ => Self::Light,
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

impl SidebarMode {
    /// Settings label persisted by the local store (`overlay` is collapsed
    /// to `hidden` at write time by the store; the label is still honest).
    pub fn label(self) -> &'static str {
        match self {
            Self::Docked => "docked",
            Self::Hidden => "hidden",
            Self::Overlay => "overlay",
        }
    }

    /// Parse a persisted settings label (unknown values fall back to docked).
    pub fn from_label(label: &str) -> Self {
        match label {
            "hidden" => Self::Hidden,
            "overlay" => Self::Overlay,
            _ => Self::Docked,
        }
    }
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
    /// Toggle the nested Extra Dark (OLED) tier: switches between Dark and
    /// Extra Dark while a dark tier is active, and only moves the persisted
    /// preference while Light mode is active.
    ToggleExtraDark,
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
    /// Delete a task everywhere (ignored when unknown).
    DeleteTask(String),
    /// Delete a collection everywhere, cleaning its memberships (ignored
    /// when unknown).
    DeleteCollection(String),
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
        /// Boxed to keep the enum variant size bounded.
        result: Result<Box<SpaceTask>, String>,
    },
    /// Soft-delete a confirmed Essential todo (`todos_delete`).
    McpDeleteTodo(String),
    /// Result of `essential_create_todo` / `essential_complete_todo` / `essential_update_todo`.
    McpTodoMutated(Result<Box<SpaceTask>, String>),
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
    /// Full local SQLite workspace loaded by the [`StoreRuntime`] (Phase 5D).
    /// Never overwrites live connected MCP captures/tasks.
    WorkspaceLoaded(Result<Box<LocalWorkspaceData>, String>),
    /// Local FTS5 BM25 search hits returned by the [`StoreRuntime`];
    /// replies with a stale `seq` or changed query are dropped.
    SearchResultsReady {
        /// Sequence number echoed from [`AppEffect::StoreSearch`].
        seq: u64,
        /// Query the hits belong to.
        query: String,
        /// BM25-ordered hit ids, or a persistence error.
        result: Result<Box<LocalSearchHits>, String>,
    },
    /// Recoverable local persistence failure shown as an inline banner.
    PersistenceFailed(String),
    /// Dismiss the local persistence error banner.
    DismissPersistenceError,
    /// Delete every local workspace row (store rows plus in-memory lists).
    ClearWorkspace,
    /// Essential key tap: open Quick Capture in text mode with a screen
    /// attachment (emits [`AppEffect::MediaCaptureScreen`]).
    EssentialKeyTapText,
    /// Essential key hold-down: open Quick Capture in `HoldRecording` mode
    /// (emits screen capture + `MediaStartVoice`).
    EssentialKeyHoldVoiceStart,
    /// Essential key release: stop the held recording
    /// (`MediaStopVoice { discard: false }`).
    EssentialKeyHoldVoiceRelease,
    /// Tap-to-toggle long voice recording: start when `Idle`, stop when
    /// `LongRecording`.
    ToggleLongVoice,
    /// Replace the Quick Capture body text (media-era unified text edit).
    QuickCaptureTextChanged(String),
    /// Drop the attached screenshot from the draft (non-destructive: the
    /// media file itself stays on disk until the AI pipeline decides).
    QuickCaptureDiscardImage,
    /// Paste clipboard media into the draft (emits `MediaPasteClipboard`).
    QuickCapturePasteClipboard,
    /// Submit the draft: create the local capture with `ai_status =
    /// "processing"` and run the Local AI pipeline on it.
    QuickCaptureSubmit,
    /// Screen capture reply; a reply with a stale `seq` is dropped.
    QuickCaptureScreenReady {
        seq: u64,
        result: Result<String, String>,
    },
    /// Clipboard media reply; a reply with a stale `seq` is dropped.
    QuickCaptureClipboardReady {
        seq: u64,
        result: Result<ClipboardAttach, String>,
    },
    /// Result of `MediaStartVoice`.
    VoiceRecordingStarted(Result<(), String>),
    /// Result of `MediaStopVoice`: a kept clip starts AI processing.
    VoiceRecordingStopped {
        result: Result<Box<RecordedVoiceClip>, String>,
        discard: bool,
    },
    /// Local AI capture pipeline finished for a capture.
    AiCaptureProcessed(Box<AiProcessedCapture>),
    /// User edited the Local AI endpoint configuration (persisted).
    AiConfigChanged(AiConfigData),
    /// Run the Local AI endpoint health probe.
    AiCheckHealthRequested,
    /// Result of the Local AI health probe.
    AiHealthChecked(Result<Box<AiHealthData>, String>),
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
    /// FTS5 BM25 search over local captures/tasks (Phase 5D), executed by
    /// the [`StoreRuntime`]; the reply echoes `seq` for staleness gating.
    StoreSearch {
        /// Search sequence number at emit time.
        seq: u64,
        /// Trimmed query text.
        query: String,
    },
    /// Persist a locally created capture (quick capture / clipboard).
    StoreSaveCapture {
        /// Capture to insert-or-update.
        capture: Box<Capture>,
    },
    /// Persist a locally created task.
    StoreSaveTask {
        /// Task to insert-or-update.
        task: Box<SpaceTask>,
    },
    /// Persist a task completion toggle.
    StoreToggleTask {
        /// Task identifier.
        task_id: String,
        /// New status.
        status: TaskStatus,
    },
    /// Persist a capture deletion.
    StoreDeleteCapture {
        /// Capture identifier.
        capture_id: String,
    },
    /// Persist a task deletion.
    StoreDeleteTask {
        /// Task identifier.
        task_id: String,
    },
    /// Persist a collection deletion (memberships cascade in the store).
    StoreDeleteCollection {
        /// Collection identifier.
        collection_id: String,
    },
    /// Persist a locally created collection.
    StoreSaveCollection {
        /// Collection to insert-or-update.
        collection: Box<Collection>,
    },
    /// Persist a collection membership toggle.
    StoreToggleCollectionMembership {
        /// Capture identifier.
        capture_id: String,
        /// Collection identifier.
        collection_id: String,
    },
    /// Persist the theme preference.
    StoreSaveTheme {
        /// Current theme mode.
        theme: ThemeMode,
    },
    /// Persist the Extra Dark (OLED) preference.
    StoreSaveExtraDark {
        /// `true` when the OLED tier is preferred under Dark mode.
        on: bool,
    },
    /// Persist the sidebar dock/hidden preference (Overlay hover peeks
    /// are never persisted).
    StoreSaveSidebarMode {
        /// Current sidebar layout.
        mode: SidebarMode,
    },
    /// Persist the reduced-motion preference.
    StoreSaveReducedMotion {
        /// `true` when motion reduction is on.
        on: bool,
    },
    /// Delete all local workspace rows (never re-seeding).
    StoreClearWorkspace,
    /// Restore the pristine synthetic samples inside the store.
    StoreResetSampleData,
    /// Reload the full local workspace and preferences from the store.
    StoreReloadWorkspace,
    /// Persist the five Local AI endpoint settings rows.
    StoreSaveAiConfig {
        /// Endpoint configuration to persist.
        config: Box<AiConfigData>,
    },
    /// Capture the current screen into `<media dir>/{stem}.png`; the reply
    /// echoes `seq` for staleness gating.
    MediaCaptureScreen {
        /// Media request sequence number at emit time.
        seq: u64,
        /// File stem for the produced PNG.
        stem: String,
    },
    /// Read clipboard media (image PNG or text) into the media directory.
    MediaPasteClipboard {
        /// Media request sequence number at emit time.
        seq: u64,
        /// File stem for a clipboard image PNG.
        stem: String,
    },
    /// Start the microphone recorder writing `<media dir>/{stem}.wav` on
    /// stop.
    MediaStartVoice {
        /// File stem for the produced WAV.
        stem: String,
    },
    /// Stop the active recording; `discard` cancels and deletes the file.
    MediaStopVoice {
        /// `true` drops the take instead of keeping it.
        discard: bool,
    },
    /// Run the Local AI capture pipeline (Whisper + Gemma extraction).
    AiProcessCapture {
        /// Capture identifier the result is written back to.
        capture_id: String,
        /// Typed quick-note text (may be empty for voice-only captures).
        text: String,
        /// Attached screenshot path, if any.
        image_path: Option<String>,
        /// Recorded WAV path, if any.
        audio_path: Option<String>,
        /// Endpoint configuration snapshot at emit time.
        config: Box<AiConfigData>,
    },
    /// Probe both Local AI endpoints for reachability.
    AiCheckHealth {
        /// Endpoint configuration to probe.
        config: Box<AiConfigData>,
    },
}

/// Which async runtime family owns an [`AppEffect`].
///
/// [`AppEffect::family`] matches EVERY variant explicitly: adding a new
/// variant (Media, AI, …) breaks that match until its family is declared,
/// so no catch-all can ever silently drop a future effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectFamily {
    /// Live Essential MCP effects, executed by [`McpRuntime`].
    Mcp,
    /// Local SQLite effects, executed by [`StoreRuntime`].
    Store,
    /// Screen/clipboard/voice capture effects, executed by [`AiRuntime`].
    Media,
    /// Local AI pipeline + health effects, executed by [`AiRuntime`].
    Ai,
}

impl AppEffect {
    /// The runtime family this effect belongs to. Exhaustive on purpose:
    /// every [`AppEffect`] variant must name its family.
    pub fn family(&self) -> EffectFamily {
        match self {
            Self::McpStartOAuth { .. }
            | Self::McpCompleteManualCallback(_)
            | Self::McpCancelOAuth
            | Self::McpSyncWorkspace
            | Self::McpCheckHealth
            | Self::McpDisconnect
            | Self::McpFetchDetail { .. }
            | Self::McpFetchTranscript { .. }
            | Self::McpSearchRemote { .. }
            | Self::McpCreateTodo { .. }
            | Self::McpToggleTodo { .. }
            | Self::McpAcceptSuggestion { .. }
            | Self::McpDeleteTodo { .. } => EffectFamily::Mcp,
            Self::StoreSearch { .. }
            | Self::StoreSaveCapture { .. }
            | Self::StoreSaveTask { .. }
            | Self::StoreToggleTask { .. }
            | Self::StoreDeleteCapture { .. }
            | Self::StoreDeleteTask { .. }
            | Self::StoreDeleteCollection { .. }
            | Self::StoreSaveCollection { .. }
            | Self::StoreToggleCollectionMembership { .. }
            | Self::StoreSaveTheme { .. }
            | Self::StoreSaveExtraDark { .. }
            | Self::StoreSaveSidebarMode { .. }
            | Self::StoreSaveReducedMotion { .. }
            | Self::StoreClearWorkspace
            | Self::StoreResetSampleData
            | Self::StoreReloadWorkspace
            | Self::StoreSaveAiConfig { .. } => EffectFamily::Store,
            Self::MediaCaptureScreen { .. }
            | Self::MediaPasteClipboard { .. }
            | Self::MediaStartVoice { .. }
            | Self::MediaStopVoice { .. } => EffectFamily::Media,
            Self::AiProcessCapture { .. } | Self::AiCheckHealth { .. } => EffectFamily::Ai,
        }
    }

    /// `true` when the effect belongs to [`McpRuntime`] (live Essential MCP).
    pub fn is_mcp(&self) -> bool {
        self.family() == EffectFamily::Mcp
    }

    /// `true` when the effect belongs to [`StoreRuntime`] (local SQLite).
    pub fn is_store(&self) -> bool {
        self.family() == EffectFamily::Store
    }

    /// `true` when the effect belongs to [`AiRuntime`] (media capture).
    pub fn is_media(&self) -> bool {
        self.family() == EffectFamily::Media
    }

    /// `true` when the effect belongs to [`AiRuntime`] (Local AI pipeline).
    pub fn is_ai(&self) -> bool {
        self.family() == EffectFamily::Ai
    }
}

/// Application state: presentation settings plus Essential Space domain data.
///
/// `PartialEq` only (no `Eq`): the embedded [`QuickCaptureDraft`] carries an
/// `f32` live RMS level, which is reflexive but not transitive under `Eq`.
#[derive(Debug, Clone, PartialEq)]
pub struct AppState {
    /// Current presentation mode.
    pub theme: ThemeMode,
    /// Nested Extra Dark (OLED) preference, persisted in SQLite; it selects
    /// the dark tier and only takes visible effect while a dark tier is on.
    pub extra_dark_preferred: bool,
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
    /// Recoverable local persistence error banner, if any (Phase 5D).
    pub persistence_error: Option<String>,
    /// Local FTS5 capture hit ids for the current query, BM25 order first
    /// (`None` until the store answers — falls back to substring filter).
    pub local_search_capture_ids: Option<Vec<String>>,
    /// Local FTS5 task hit ids for the current query, BM25 order first.
    pub local_search_task_ids: Option<Vec<String>>,
    /// Human-readable local store location (empty until first load).
    pub db_location: String,
    /// `true` once a real SQLite workspace has been loaded via
    /// [`AppMessage::WorkspaceLoaded`]: local mutations persist to the store
    /// directly, so they must never queue phantom MCP pending changes.
    pub store_backed: bool,
    /// Local AI endpoint configuration (editable in Settings).
    pub ai_config: AiConfigData,
    /// Last Local AI health probe result (`None` until first check).
    pub ai_health: Option<AiHealthData>,
    /// `true` while a health probe is in flight.
    pub ai_health_checking: bool,
    /// Monotonic sequence number for dropping stale media capture replies.
    pub media_request_seq: u64,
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

/// Store-backed fallback title for a capture saved without a title.
pub const UNTITLED_NOTE_TITLE: &str = "Untitled note";

/// Store-backed fallback title for a clipboard capture.
pub const CLIPBOARD_NOTE_TITLE: &str = "Clipboard note";

/// Store-backed fallback name for a collection created without a name.
pub const UNTITLED_COLLECTION_NAME: &str = "Untitled collection";

/// AI pipeline status for a capture awaiting Local AI processing.
pub const AI_STATUS_PROCESSING: &str = "processing";

/// Fallback title for a voice capture recorded without a typed title.
pub const VOICE_CAPTURE_TITLE: &str = "Voice memo";

/// Extracted-task due label meaning "no due date" (mirrors the service
/// pipeline's no-due label); never sent as an MCP `due_hint`.
const AI_NO_DUE_LABEL: &str = "No due date";

/// Honest status line once the real SQLite workspace has been loaded.
pub fn store_status(db_location: &str) -> String {
    format!("Local SQLite workspace · {db_location} · MCP offline")
}

/// Initial application state (light theme, synthetic sample data loaded).
pub fn boot() -> AppState {
    boot_with_theme(ThemeMode::Light)
}

/// Initial application state with an explicit theme and sample data.
pub fn boot_with_theme(theme: ThemeMode) -> AppState {
    let service = SpaceService::new();
    AppState {
        theme,
        extra_dark_preferred: theme == ThemeMode::ExtraDark,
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
        persistence_error: None,
        local_search_capture_ids: None,
        local_search_task_ids: None,
        db_location: String::new(),
        store_backed: false,
        ai_config: AiConfigData::default(),
        ai_health: None,
        ai_health_checking: false,
        media_request_seq: 0,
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
            state.theme = if state.theme.is_dark() {
                ThemeMode::Light
            } else {
                ThemeMode::dark_tier(state.extra_dark_preferred)
            };
            debug!(theme = ?state.theme, "theme toggled");
            effects.push(AppEffect::StoreSaveTheme { theme: state.theme });
        }
        AppMessage::ToggleExtraDark => {
            state.extra_dark_preferred = !state.extra_dark_preferred;
            if state.theme.is_dark() {
                state.theme = ThemeMode::dark_tier(state.extra_dark_preferred);
                effects.push(AppEffect::StoreSaveTheme { theme: state.theme });
            }
            debug!(
                extra_dark = state.extra_dark_preferred,
                "extra-dark preference toggled"
            );
            effects.push(AppEffect::StoreSaveExtraDark {
                on: state.extra_dark_preferred,
            });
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
            let id = next_unique_id(
                "cap-local-",
                state.captures.len() + 1,
                state.captures.iter().map(|c| c.id.as_str()),
            );
            let now = now_local();
            let created_at = Some(format_local_iso(now));
            let created_label = format_created_label(now, now);
            let final_title = if title.is_empty() {
                if state.store_backed {
                    UNTITLED_NOTE_TITLE.to_owned()
                } else {
                    QUICK_CAPTURE_TITLE.to_owned()
                }
            } else {
                title
            };
            let summary = if body.is_empty() {
                final_title.clone()
            } else {
                body.chars().take(60).collect()
            };
            let capture = Capture {
                id: id.clone(),
                kind: CaptureKind::Note,
                title: final_title.clone(),
                summary,
                body,
                audio_duration: None,
                image_caption: None,
                image_asset: None,
                audio_path: None,
                transcript: None,
                ai_status: crate::services::DEFAULT_AI_STATUS.to_owned(),
                ai_discarded_image: false,
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label,
                created_at,
            };
            state.captures.push(capture.clone());
            effects.push(AppEffect::StoreSaveCapture {
                capture: Box::new(capture),
            });
            if !due.is_empty() {
                let task_id = next_unique_id(
                    "task-local-",
                    state.tasks.len() + 1,
                    state.tasks.iter().map(|t| t.id.as_str()),
                );
                // Parse the natural due input (both word orders) against the
                // local clock; a due that already lies in the past opens as
                // Overdue immediately instead of pretending to be upcoming.
                let parsed_due = parse_due_input(&due, now);
                let (status, due_label, due_at) = match parsed_due {
                    Some(due_at) => (
                        if due_at < now {
                            TaskStatus::Overdue
                        } else {
                            TaskStatus::Upcoming
                        },
                        format_relative_label(due_at, now),
                        Some(format_local_iso(due_at)),
                    ),
                    None => (TaskStatus::Upcoming, due.clone(), None),
                };
                let task = SpaceTask {
                    id: task_id,
                    title: final_title,
                    due_label,
                    status,
                    capture_id: Some(id.clone()),
                    priority: None,
                    updated_at: None,
                    due_at,
                };
                // Appending mirrors the store's rowid order so the optimistic
                // in-memory ordering matches the SQLite reload ordering.
                state.tasks.push(task.clone());
                effects.push(AppEffect::StoreSaveTask {
                    task: Box::new(task),
                });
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
            let now = now_local();
            let id = next_unique_id(
                "cap-clipboard-",
                state.captures.len() + 1,
                state.captures.iter().map(|c| c.id.as_str()),
            );
            let capture = Capture {
                id: id.clone(),
                kind: CaptureKind::Note,
                title: if state.store_backed {
                    CLIPBOARD_NOTE_TITLE.to_owned()
                } else {
                    CLIPBOARD_CAPTURE_TITLE.to_owned()
                },
                summary: preview.text.chars().take(60).collect(),
                body: preview.text,
                audio_duration: None,
                image_caption: None,
                image_asset: None,
                audio_path: None,
                transcript: None,
                ai_status: crate::services::DEFAULT_AI_STATUS.to_owned(),
                ai_discarded_image: false,
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: format_created_label(now, now),
                created_at: Some(format_local_iso(now)),
            };
            state.captures.push(capture.clone());
            effects.push(AppEffect::StoreSaveCapture {
                capture: Box::new(capture),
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
                    // The due label is never rewritten with the completion
                    // status: tasks keep their real due timestamp display.
                    effects.push(AppEffect::McpToggleTodo {
                        todo_id: id,
                        currently_completed,
                        expected_updated_at,
                    });
                }
                return effects;
            }
            let mut toggled_title: Option<String> = None;
            let mut toggled_status: Option<TaskStatus> = None;
            if let Some(task) = state.tasks.iter_mut().find(|t| t.id == id) {
                task.status = match task.status {
                    TaskStatus::Completed => {
                        // Re-opening recomputes Overdue vs Upcoming from the
                        // structured due timestamp instead of blindly claiming
                        // Upcoming; the due label is never overwritten.
                        match task.due_at.as_deref() {
                            Some(due_at) if is_overdue(due_at, now_local()) => TaskStatus::Overdue,
                            _ => TaskStatus::Upcoming,
                        }
                    }
                    _ => TaskStatus::Completed,
                };
                toggled_title = Some(task.title.clone());
                toggled_status = Some(task.status);
            }
            if let Some(status) = toggled_status {
                effects.push(AppEffect::StoreToggleTask {
                    task_id: id,
                    status,
                });
            }
            if let Some(title) = toggled_title {
                record_change(state, "task-toggle", format!("Toggled task {title}"));
                debug!("task completion toggled");
            }
        }
        AppMessage::CreateCollection(name) => {
            let id = create_collection(state, name);
            if let Some(collection) = state.collections.iter().find(|c| c.id == id).cloned() {
                effects.push(AppEffect::StoreSaveCollection {
                    collection: Box::new(collection),
                });
            }
        }
        AppMessage::ToggleCollectionMembership {
            capture_id,
            collection_id,
        } => {
            // Smart collections are rule-driven: a manual membership toggle
            // would fight the rule, so it is refused.
            if state
                .collections
                .iter()
                .any(|c| c.id == collection_id && c.smart)
            {
                debug!("manual membership toggle refused on smart collection");
                return effects;
            }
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
                effects.push(AppEffect::StoreToggleCollectionMembership {
                    capture_id,
                    collection_id,
                });
            }
        }
        AppMessage::SearchQueryChanged(query) => {
            // Non-mutating: typing a query never records a pending sync change.
            debug!(query_len = query.chars().count(), "search query changed");
            state.search_query = query;
            state.search_selected_index = 0;
            state.search_seq = state.search_seq.saturating_add(1);
            state.local_search_capture_ids = None;
            state.local_search_task_ids = None;
            let trimmed = state.search_query.trim().to_owned();
            if trimmed.is_empty() {
                state.mcp_search_captures = None;
                state.mcp_search_tasks = None;
            } else if !state.sync_status.connected {
                // Offline: FTS5 BM25 answers the local query (Phase 5D).
                effects.push(AppEffect::StoreSearch {
                    seq: state.search_seq,
                    query: trimmed,
                });
            } else if state.sync_status.capabilities.can_search_remote
                || state.sync_status.capabilities.can_read_todos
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
            if state.search_open {
                // Closing Search always resets it to the clean idle state.
                close_search(state);
            } else {
                state.search_open = true;
                state.quick_capture_open = false;
                // Same auto-hide rule as Quick Capture: the peeking floating
                // sidebar never overlaps a freshly opened modal.
                if state.sidebar_mode == SidebarMode::Overlay {
                    state.sidebar_mode = SidebarMode::Hidden;
                }
                state.search_selected_index = 0;
            }
        }
        AppMessage::CloseOverlay => {
            state.search_selected_index = 0;
            state.quick_capture_field = QuickCaptureField::Title;
            if state.quick_capture_open || state.search_open {
                // First Esc tier: dismiss whichever modal is open, leaving
                // the sidebar layout and inspector selection untouched.
                state.quick_capture_open = false;
                if state.search_open {
                    close_search(state);
                }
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
            effects.push(AppEffect::StoreSaveSidebarMode {
                mode: SidebarMode::Hidden,
            });
        }
        AppMessage::OpenSidebarOverlay => {
            // Hover-revealed peek: presentation-only, never persisted.
            state.sidebar_mode = SidebarMode::Overlay;
            debug!("sidebar raised as overlay");
        }
        AppMessage::PinSidebar => {
            state.sidebar_mode = SidebarMode::Docked;
            debug!("sidebar pinned back to docked");
            effects.push(AppEffect::StoreSaveSidebarMode {
                mode: SidebarMode::Docked,
            });
        }
        AppMessage::ToggleSidebar => {
            state.sidebar_mode = match state.sidebar_mode {
                SidebarMode::Docked => SidebarMode::Hidden,
                SidebarMode::Hidden | SidebarMode::Overlay => SidebarMode::Docked,
            };
            debug!(sidebar_mode = ?state.sidebar_mode, "sidebar dock/undock toggled");
            effects.push(AppEffect::StoreSaveSidebarMode {
                mode: state.sidebar_mode,
            });
        }
        AppMessage::ToggleReducedMotion => {
            state.reduced_motion = !state.reduced_motion;
            debug!(
                reduced_motion = state.reduced_motion,
                "reduced-motion toggled"
            );
            effects.push(AppEffect::StoreSaveReducedMotion {
                on: state.reduced_motion,
            });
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
                    // Activating a row always closes Search and resets it.
                    close_search(state);
                    effects.extend(update_with_effects(state, message));
                }
                None => {
                    state.search_selected_index = 0;
                }
            }
        }
        AppMessage::OpenSearchResult(id) => {
            // Materialise a remote hit into the library BEFORE the reset
            // below clears Search's cached hits.
            let remote_hit = if state.captures.iter().any(|c| c.id == id) {
                None
            } else {
                state
                    .mcp_search_captures
                    .as_ref()
                    .and_then(|list| list.iter().find(|c| c.id == id))
                    .cloned()
            };
            close_search(state);
            if let Some(hit) = remote_hit {
                state.captures.insert(0, hit);
            }
            if state.captures.iter().any(|c| c.id == id) {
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
                if state.store_backed {
                    UNTITLED_COLLECTION_NAME.to_owned()
                } else {
                    NEW_COLLECTION_FALLBACK.to_owned()
                }
            } else {
                trimmed.to_owned()
            };
            state.collection_draft = String::new();
            let id = create_collection(state, name);
            if !id.is_empty() {
                if let Some(collection) = state.collections.iter().find(|c| c.id == id).cloned() {
                    effects.push(AppEffect::StoreSaveCollection {
                        collection: Box::new(collection),
                    });
                }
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
            state
                .tasks
                .retain(|task| task.capture_id.as_deref() != Some(id.as_str()));
            if state.selected_capture.as_deref() == Some(id.as_str()) {
                state.selected_capture = None;
            }
            record_change(state, "capture-delete", format!("Deleted capture {id}"));
            effects.push(AppEffect::StoreDeleteCapture { capture_id: id });
            debug!("capture deleted across all references");
        }
        AppMessage::DeleteTask(id) => {
            if state.sync_status.connected {
                state.mcp_error = Some(
                    "Todo deletion while connected uses the Essential MCP todos_delete scope."
                        .to_owned(),
                );
                return effects;
            }
            if !state.tasks.iter().any(|t| t.id == id) {
                return effects;
            }
            state.tasks.retain(|t| t.id != id);
            record_change(state, "task-delete", format!("Deleted task {id}"));
            effects.push(AppEffect::StoreDeleteTask { task_id: id });
            debug!("task deleted");
        }
        AppMessage::DeleteCollection(id) => {
            if state.sync_status.connected {
                state.mcp_error =
                    Some("Essential MCP v1.0 does not expose collection endpoints.".to_owned());
                return effects;
            }
            if !state.collections.iter().any(|c| c.id == id) {
                return effects;
            }
            state.collections.retain(|c| c.id != id);
            for capture in &mut state.captures {
                capture.collection_ids.retain(|cid| cid != &id);
            }
            if state.selected_collection.as_deref() == Some(id.as_str()) {
                state.selected_collection = None;
            }
            record_change(
                state,
                "collection-delete",
                format!("Deleted collection {id}"),
            );
            effects.push(AppEffect::StoreDeleteCollection { collection_id: id });
            debug!("collection deleted across all references");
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
            let store_backed = state.store_backed;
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
            state.clipboard_preview = if store_backed {
                // The store reload triggered by StoreResetSampleData supplies
                // the real clipboard state; never show the mock banner in
                // store-backed mode.
                None
            } else {
                Some(ClipboardPreview::from(state.service.clipboard_preview()))
            };
            state.quick_capture = QuickCaptureDraft::default();
            state.quick_capture_field = QuickCaptureField::Title;
            close_search(state);
            state.library_filter = None;
            state.quick_capture_open = false;
            if !store_backed {
                // Sample mode resets to pristine defaults. Store-backed mode
                // only restores workspace rows: the user's persisted prefs
                // (sidebar mode, motion, db location) survive the reset.
                state.sidebar_mode = SidebarMode::Docked;
                state.reduced_motion = false;
                state.db_location = String::new();
            }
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
            state.persistence_error = None;
            state.local_search_capture_ids = None;
            state.local_search_task_ids = None;
            effects.push(AppEffect::StoreResetSampleData);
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
                // C6 fix: Essential MCP v1.0 exposes no collections/events
                // endpoints, so a sync REPLACES captures/tasks but never
                // clears local events and collections — they survive a sync.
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
            // Honest return to local mode: reset only MCP-owned state and
            // never the workspace rows. Sample-data reset is NOT emitted —
            // persisted user rows survive a disconnect — and the store
            // reload makes SQLite authoritative again.
            state.mcp_auth = McpAuthState::Disconnected;

            state.mcp_callback_draft.clear();
            state.capture_details.clear();
            state.search_seq = 0;
            state.mcp_search_captures = None;
            state.mcp_search_tasks = None;
            state.service.reset_sync();
            state.pending_changes.clear();
            state.sync_status = SyncStatus::from(state.service.sync_status());
            state.status = INITIAL_STATUS.to_owned();
            state.mcp_error = err_note;
            effects.push(AppEffect::StoreReloadWorkspace);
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
                upsert_task(&mut state.tasks, *task);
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
        AppMessage::WorkspaceLoaded(result) => match result {
            Ok(data) => {
                if state.sync_status.connected {
                    // MCP priority: live connected captures/tasks are never
                    // overwritten by local store rows.
                    state.load_state = ViewLoadState::Ready;
                    state.persistence_error = None;
                    return effects;
                }
                let data = *data;
                state.captures = data.captures;
                state.tasks = data.tasks;
                state.events = data.events;
                state.collections = data.collections;
                state.clipboard_preview = data.clipboard_preview;
                state.theme = data.theme;
                state.extra_dark_preferred = data.extra_dark_preferred;
                state.sidebar_mode = data.sidebar_mode;
                state.reduced_motion = data.reduced_motion;
                state.ai_config = data.ai_config;
                state.db_location = data.db_location;
                state.store_backed = true;
                // Honest status: the SQLite workspace is live, MCP is not.
                state.status = store_status(&state.db_location);
                if let Some(selected) = state.selected_capture.as_deref()
                    && !state.captures.iter().any(|c| c.id == selected)
                {
                    state.selected_capture = None;
                }
                state.selected_collection = state
                    .selected_collection
                    .take()
                    .filter(|cid| state.collections.iter().any(|c| &c.id == cid));
                state.load_state = ViewLoadState::Ready;
                // persistence_error deliberately survives a successful reload:
                // the banner stays visible until DismissPersistenceError.
                debug!("local workspace loaded from store");
            }
            Err(err) => {
                state.persistence_error = Some(err);
            }
        },
        AppMessage::SearchResultsReady { seq, query, result } => {
            // Drop stale replies: only the current query's hits may reorder.
            if seq != state.search_seq || query != state.search_query.trim() {
                return effects;
            }
            match result {
                Ok(hits) => {
                    state.local_search_capture_ids = Some(hits.capture_ids);
                    state.local_search_task_ids = Some(hits.task_ids);
                }
                Err(err) => {
                    state.persistence_error = Some(err);
                }
            }
        }
        AppMessage::PersistenceFailed(err) => {
            state.persistence_error = Some(err);
            debug!("local persistence error recorded");
            // Re-sync in-memory state from the store so the UI never keeps
            // optimistic rows that failed to persist; the banner remains
            // visible until explicitly dismissed.
            effects.push(AppEffect::StoreReloadWorkspace);
        }
        AppMessage::DismissPersistenceError => {
            state.persistence_error = None;
        }
        AppMessage::ClearWorkspace => {
            if state.sync_status.connected {
                state.mcp_error = Some(
                    "Cannot clear the local workspace while Essential MCP is connected.".to_owned(),
                );
                return effects;
            }
            state.captures.clear();
            state.tasks.clear();
            state.events.clear();
            state.collections.clear();
            state.selected_capture = None;
            state.selected_collection = None;
            state.local_search_capture_ids = None;
            state.local_search_task_ids = None;
            record_change(
                state,
                "workspace-clear",
                "Cleared the local workspace".to_owned(),
            );
            effects.push(AppEffect::StoreClearWorkspace);
            debug!("local workspace cleared");
        }
        AppMessage::EssentialKeyTapText => {
            open_quick_capture_media(state);
            state.quick_capture.screen_capturing = true;
            state.media_request_seq += 1;
            let seq = state.media_request_seq;
            effects.push(AppEffect::MediaCaptureScreen {
                seq,
                stem: format!("capture-{seq}"),
            });
            debug!("essential key tap: text capture with screen attachment");
        }
        AppMessage::EssentialKeyHoldVoiceStart => {
            open_quick_capture_media(state);
            state.quick_capture.voice_mode = VoiceCaptureMode::HoldRecording;
            state.quick_capture.screen_capturing = true;
            state.media_request_seq += 1;
            let seq = state.media_request_seq;
            effects.push(AppEffect::MediaCaptureScreen {
                seq,
                stem: format!("capture-{seq}"),
            });
            effects.push(AppEffect::MediaStartVoice {
                stem: format!("voice-{seq}"),
            });
            debug!("essential key hold: hold-recording voice capture started");
        }
        AppMessage::EssentialKeyHoldVoiceRelease => {
            if state.quick_capture.voice_mode != VoiceCaptureMode::HoldRecording {
                return effects;
            }
            state.quick_capture.voice_mode = VoiceCaptureMode::Idle;
            state.quick_capture.voice_rms = 0.0;
            state.quick_capture.voice_elapsed_ms = 0;
            effects.push(AppEffect::MediaStopVoice { discard: false });
            debug!("essential key release: held recording stopped");
        }
        AppMessage::ToggleLongVoice => {
            match state.quick_capture.voice_mode {
                VoiceCaptureMode::Idle => {
                    open_quick_capture_media(state);
                    state.quick_capture.voice_mode = VoiceCaptureMode::LongRecording;
                    state.media_request_seq += 1;
                    let seq = state.media_request_seq;
                    effects.push(AppEffect::MediaStartVoice {
                        stem: format!("voice-{seq}"),
                    });
                }
                VoiceCaptureMode::LongRecording => {
                    state.quick_capture.voice_mode = VoiceCaptureMode::Idle;
                    state.quick_capture.voice_rms = 0.0;
                    state.quick_capture.voice_elapsed_ms = 0;
                    effects.push(AppEffect::MediaStopVoice { discard: false });
                }
                VoiceCaptureMode::HoldRecording => {}
            }
            debug!("long-voice toggle applied");
        }
        AppMessage::QuickCaptureTextChanged(body) => {
            state.quick_capture.body = body;
            state.quick_capture_field = QuickCaptureField::Details;
        }
        AppMessage::QuickCaptureDiscardImage => {
            state.quick_capture.attached_image = None;
            state.quick_capture.screen_capturing = false;
        }
        AppMessage::QuickCapturePasteClipboard => {
            state.media_request_seq += 1;
            let seq = state.media_request_seq;
            effects.push(AppEffect::MediaPasteClipboard {
                seq,
                stem: format!("clipboard-{seq}"),
            });
        }
        AppMessage::QuickCaptureScreenReady { seq, result } => {
            // Drop stale replies: only the latest media request attaches.
            if seq != state.media_request_seq {
                return effects;
            }
            state.quick_capture.screen_capturing = false;
            if let Ok(path) = result {
                state.quick_capture.attached_image = Some(path);
            }
        }
        AppMessage::QuickCaptureClipboardReady { seq, result } => {
            if seq != state.media_request_seq {
                return effects;
            }
            match result {
                Ok(ClipboardAttach::Image(path)) => {
                    state.quick_capture.attached_image = Some(path);
                }
                Ok(ClipboardAttach::Text(text)) => {
                    if state.quick_capture.body.trim().is_empty() {
                        state.quick_capture.body = text;
                    } else {
                        state.quick_capture.body.push('\n');
                        state.quick_capture.body.push_str(&text);
                    }
                }
                Err(_) => {}
            }
        }
        AppMessage::VoiceRecordingStarted(result) => {
            if result.is_err() {
                state.quick_capture.voice_mode = VoiceCaptureMode::Idle;
                state.quick_capture.voice_rms = 0.0;
                state.quick_capture.voice_elapsed_ms = 0;
            }
        }
        AppMessage::VoiceRecordingStopped { result, discard } => {
            state.quick_capture.voice_mode = VoiceCaptureMode::Idle;
            state.quick_capture.voice_rms = 0.0;
            state.quick_capture.voice_elapsed_ms = 0;
            if discard {
                return effects;
            }
            let Ok(clip) = result else {
                return effects;
            };
            let clip = *clip;
            let now = now_local();
            let note = state.quick_capture.body.trim().to_owned();
            let attached = state.quick_capture.attached_image.clone();
            let title = {
                let typed = state.quick_capture.title.trim().to_owned();
                if typed.is_empty() {
                    VOICE_CAPTURE_TITLE.to_owned()
                } else {
                    typed
                }
            };
            let id = next_unique_id(
                "cap-voice-",
                state.captures.len() + 1,
                state.captures.iter().map(|c| c.id.as_str()),
            );
            let summary = if note.is_empty() {
                title.clone()
            } else {
                note.chars().take(60).collect()
            };
            let capture = Capture {
                id: id.clone(),
                kind: CaptureKind::Voice,
                title,
                summary,
                body: note.clone(),
                audio_duration: Some(format_duration_ms(clip.duration_ms)),
                image_caption: None,
                image_asset: attached.clone(),
                audio_path: Some(clip.path.clone()),
                transcript: None,
                ai_status: AI_STATUS_PROCESSING.to_owned(),
                ai_discarded_image: false,
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: format_created_label(now, now),
                created_at: Some(format_local_iso(now)),
            };
            state.captures.push(capture.clone());
            effects.push(AppEffect::StoreSaveCapture {
                capture: Box::new(capture),
            });
            state.quick_capture = QuickCaptureDraft::default();
            state.quick_capture_field = QuickCaptureField::Title;
            state.quick_capture_open = false;
            state.selected_capture = Some(id.clone());
            record_change(state, "voice-capture", format!("Saved voice capture {id}"));
            effects.push(AppEffect::AiProcessCapture {
                capture_id: id,
                text: note,
                image_path: attached,
                audio_path: Some(clip.path),
                config: Box::new(state.ai_config.clone()),
            });
            debug!("voice recording stopped: capture queued for AI");
        }
        AppMessage::QuickCaptureSubmit => {
            let title = state.quick_capture.title.trim().to_owned();
            let note = state.quick_capture.body.trim().to_owned();
            let attached = state.quick_capture.attached_image.clone();
            if title.is_empty() && note.is_empty() && attached.is_none() {
                return effects;
            }
            let now = now_local();
            let id = next_unique_id(
                "cap-local-",
                state.captures.len() + 1,
                state.captures.iter().map(|c| c.id.as_str()),
            );
            let final_title = if title.is_empty() {
                if state.store_backed {
                    UNTITLED_NOTE_TITLE.to_owned()
                } else {
                    QUICK_CAPTURE_TITLE.to_owned()
                }
            } else {
                title
            };
            let summary = if note.is_empty() {
                final_title.clone()
            } else {
                note.chars().take(60).collect()
            };
            let capture = Capture {
                id: id.clone(),
                kind: CaptureKind::Note,
                title: final_title,
                summary,
                body: note.clone(),
                audio_duration: None,
                image_caption: None,
                image_asset: attached.clone(),
                audio_path: None,
                transcript: None,
                ai_status: AI_STATUS_PROCESSING.to_owned(),
                ai_discarded_image: false,
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: format_created_label(now, now),
                created_at: Some(format_local_iso(now)),
            };
            state.captures.push(capture.clone());
            effects.push(AppEffect::StoreSaveCapture {
                capture: Box::new(capture),
            });
            state.quick_capture = QuickCaptureDraft::default();
            state.quick_capture_field = QuickCaptureField::Title;
            state.quick_capture_open = false;
            state.selected_capture = Some(id.clone());
            record_change(
                state,
                "quick-capture",
                format!("Submitted quick capture {id}"),
            );
            effects.push(AppEffect::AiProcessCapture {
                capture_id: id,
                text: note,
                image_path: attached,
                audio_path: None,
                config: Box::new(state.ai_config.clone()),
            });
            debug!("quick capture submitted: capture queued for AI");
        }
        AppMessage::AiCaptureProcessed(processed) => {
            let processed = *processed;
            let Some(capture) = state
                .captures
                .iter_mut()
                .find(|c| c.id == processed.capture_id)
            else {
                return effects;
            };
            capture.title = processed.title;
            capture.summary = processed.summary;
            capture.body = processed.body;
            capture.transcript = processed.transcript;
            capture.image_asset = processed.image_asset;
            capture.ai_status = processed.ai_status;
            capture.ai_discarded_image = processed.ai_discarded_image;
            effects.push(AppEffect::StoreSaveCapture {
                capture: Box::new(capture.clone()),
            });
            // Auto-push extracted todos to Essential MCP only while a live
            // connection with write capability exists.
            let push_todos =
                state.sync_status.connected && state.sync_status.capabilities.can_write_todos;
            for extracted in processed.extracted_tasks {
                let task_id = next_unique_id(
                    "task-local-",
                    state.tasks.len() + 1,
                    state.tasks.iter().map(|t| t.id.as_str()),
                );
                let task = SpaceTask {
                    id: task_id,
                    title: extracted.title.clone(),
                    due_label: extracted.due_label.clone(),
                    status: extracted.status,
                    capture_id: Some(processed.capture_id.clone()),
                    priority: None,
                    updated_at: None,
                    due_at: extracted.due_at.clone(),
                };
                // Appending mirrors the store's rowid order (see C-parity rule).
                state.tasks.push(task.clone());
                effects.push(AppEffect::StoreSaveTask {
                    task: Box::new(task),
                });
                if push_todos {
                    let due_hint = (extracted.due_label != AI_NO_DUE_LABEL)
                        .then(|| extracted.due_label.clone());
                    effects.push(AppEffect::McpCreateTodo {
                        content: extracted.title,
                        due_hint,
                    });
                }
            }
            debug!(capture_id = %processed.capture_id, "AI capture processed");
        }
        AppMessage::AiConfigChanged(config) => {
            state.ai_config = config.clone();
            debug!("local AI configuration updated");
            effects.push(AppEffect::StoreSaveAiConfig {
                config: Box::new(config),
            });
        }
        AppMessage::AiCheckHealthRequested => {
            if state.ai_health_checking {
                return effects;
            }
            state.ai_health_checking = true;
            effects.push(AppEffect::AiCheckHealth {
                config: Box::new(state.ai_config.clone()),
            });
        }
        AppMessage::AiHealthChecked(result) => {
            state.ai_health_checking = false;
            state.ai_health = Some(match result {
                Ok(data) => *data,
                Err(err) => AiHealthData {
                    llm_ok: false,
                    llm_detail: err.clone(),
                    whisper_ok: false,
                    whisper_detail: err,
                },
            });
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

/// Allocate a deterministic, collision-free local identifier (`<prefix><n>`),
/// skipping any id already present after deletions or reloads.
fn next_unique_id<'a>(
    prefix: &str,
    start: usize,
    existing: impl Iterator<Item = &'a str> + Clone,
) -> String {
    let mut n = start.max(1);
    loop {
        let candidate = format!("{prefix}{n}");
        if !existing.clone().any(|id| id == candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Format a recording length as `MM:SS` (or `H:MM:SS` past an hour),
/// mirroring the MCP layer's duration labels from raw milliseconds.
fn format_duration_ms(duration_ms: u64) -> String {
    let total_secs = duration_ms / 1000;
    let secs = total_secs % 60;
    let mins = (total_secs / 60) % 60;
    let hours = total_secs / 3600;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// Open the Quick Capture modal on a clean draft for a media-driven capture
/// (Essential key tap / hold): closes Search and steps a hover-revealed
/// peeking sidebar out of the way, exactly like [`AppMessage::ToggleQuickCapture`].
fn open_quick_capture_media(state: &mut AppState) {
    state.quick_capture = QuickCaptureDraft::default();
    state.quick_capture_field = QuickCaptureField::Title;
    state.quick_capture_open = true;
    state.search_open = false;
    if state.sidebar_mode == SidebarMode::Overlay {
        state.sidebar_mode = SidebarMode::Hidden;
    }
}

/// Create a new manual collection; returns its id (empty when the name is
/// blank). Always records a pending change so the sync screen stays honest.
fn create_collection(state: &mut AppState, name: String) -> String {
    let name = name.trim().to_owned();
    if name.is_empty() {
        return String::new();
    }
    let id = next_unique_id(
        "col-local-",
        state.collections.len() + 1,
        state.collections.iter().map(|c| c.id.as_str()),
    );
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
    if state.store_backed {
        // SQLite is authoritative locally: mutations persist immediately and
        // nothing is queued for an MCP sync, so no phantom pending change.
        debug!("local store mutation persisted without queueing a sync change");
        return;
    }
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
    if collection.smart {
        let rule = collection.rule.as_deref().unwrap_or("").to_lowercase();
        if rule.contains("image") || rule.contains("web") {
            // Smart membership is evaluated live from the rule so it tracks
            // the current library contents instead of a frozen row set.
            return state
                .captures
                .iter()
                .filter(|c| smart_rule_matches(&rule, c, &state.captures))
                .collect();
        }
        // Unknown rule label: honest fallback to the stored membership.
    }
    collection
        .capture_ids
        .iter()
        .filter_map(|cid| state.captures.iter().find(|c| &c.id == cid))
        .collect()
}

/// Deterministic interpreter for the synthetic smart-collection rules:
/// * an `image` rule matches captures embedding a sample image asset,
/// * a `web` rule matches web captures plus curated captures related to one.
fn smart_rule_matches(rule: &str, capture: &Capture, all: &[Capture]) -> bool {
    if rule.contains("image") {
        return capture.image_asset.is_some();
    }
    if rule.contains("web") {
        if capture.kind == CaptureKind::Web {
            return true;
        }
        return capture.related_ids.iter().any(|rid| {
            all.iter()
                .any(|c| &c.id == rid && c.kind == CaptureKind::Web)
        });
    }
    false
}

/// Closes the Search overlay and wipes it back to the clean idle Spotlight
/// state: empty query, zero highlight, and no cached local or remote hits.
/// Any in-flight async search reply is dropped later because its query no
/// longer matches the (now empty) live query.
fn close_search(state: &mut AppState) {
    state.search_open = false;
    state.search_query.clear();
    state.search_selected_index = 0;
    state.local_search_capture_ids = None;
    state.local_search_task_ids = None;
    state.mcp_search_captures = None;
    state.mcp_search_tasks = None;
}

/// Captures matching the query: live Essential MCP remote hits when
/// connected, local FTS5 BM25-ordered hits when the store has answered, and
/// the substring filter as the fallback before the store replies.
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
    if let Some(ids) = state.local_search_capture_ids.as_ref() {
        return ids
            .iter()
            .filter_map(|id| state.captures.iter().find(|c| &c.id == id))
            .collect();
    }
    state
        .captures
        .iter()
        .filter(|c| capture_matches(c, &query))
        .collect()
}

/// Tasks matching the query: live Essential MCP remote todo hits when
/// connected, local FTS5 BM25-ordered hits when the store has answered, and
/// the substring filter as the fallback before the store replies.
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
    if let Some(ids) = state.local_search_task_ids.as_ref() {
        return ids
            .iter()
            .filter_map(|id| state.tasks.iter().find(|t| &t.id == id))
            .collect();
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
    fn theme_labels_round_trip_and_is_dark_covers_both_tiers() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            assert_eq!(ThemeMode::from_label(mode.label()), mode);
        }
        assert_eq!(ThemeMode::from_label("nonsense"), ThemeMode::Light);
        assert!(!ThemeMode::Light.is_dark());
        assert!(ThemeMode::Dark.is_dark());
        assert!(ThemeMode::ExtraDark.is_dark());
        assert_eq!(ThemeMode::dark_tier(true), ThemeMode::ExtraDark);
        assert_eq!(ThemeMode::dark_tier(false), ThemeMode::Dark);
    }

    #[test]
    fn extra_dark_tier_switches_under_dark_and_persists_both() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleTheme);
        assert_eq!(state.theme, ThemeMode::Dark);

        let effects = update_with_effects(&mut state, AppMessage::ToggleExtraDark);
        assert!(state.extra_dark_preferred);
        assert_eq!(state.theme, ThemeMode::ExtraDark);
        assert!(effects.contains(&AppEffect::StoreSaveTheme {
            theme: ThemeMode::ExtraDark
        }));
        assert!(effects.contains(&AppEffect::StoreSaveExtraDark { on: true }));

        let effects = update_with_effects(&mut state, AppMessage::ToggleExtraDark);
        assert!(!state.extra_dark_preferred);
        assert_eq!(state.theme, ThemeMode::Dark);
        assert!(effects.contains(&AppEffect::StoreSaveExtraDark { on: false }));
    }

    #[test]
    fn extra_dark_in_light_mode_moves_only_the_preference() {
        let mut state = boot();
        let effects = update_with_effects(&mut state, AppMessage::ToggleExtraDark);
        assert_eq!(state.theme, ThemeMode::Light, "light must not flip dark");
        assert!(state.extra_dark_preferred);
        assert_eq!(effects, vec![AppEffect::StoreSaveExtraDark { on: true }]);

        // Re-entering dark from light honours the persisted tier selection.
        update(&mut state, AppMessage::ToggleTheme);
        assert_eq!(state.theme, ThemeMode::ExtraDark);
    }

    #[test]
    fn toggle_theme_from_light_respects_extra_dark_preference() {
        let mut state = boot();
        state.extra_dark_preferred = true;
        update(&mut state, AppMessage::ToggleTheme);
        assert_eq!(state.theme, ThemeMode::ExtraDark);
        update(&mut state, AppMessage::ToggleTheme);
        assert_eq!(state.theme, ThemeMode::Light);
        assert!(state.extra_dark_preferred, "preference survives light mode");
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
        assert_eq!(saved.created_label, "just now");
        assert!(
            saved.created_at.is_some(),
            "capture must carry the real structured created_at stamp"
        );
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
        // Deleting `cap-shot-1` also removes its two linked tasks (`task-1`, `task-4`).
        assert_eq!(state.tasks.len(), 10);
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
        // The linked task appends (matching the store's rowid order) instead
        // of jumping to the front.
        let linked = state.tasks.last().expect("linked task");
        assert_eq!(linked.title, "Sample task title");
        assert_eq!(linked.due_label, "Tomorrow 14:00");
        assert!(linked.capture_id.is_some());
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
    fn search_close_paths_reset_query_selection_and_cached_hits() {
        let mut state = boot();

        // Seed an open Search with a query, a highlight, and cached hits.
        update(&mut state, AppMessage::ToggleSearch);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        update(&mut state, AppMessage::SearchMoveSelection(2));
        state.local_search_capture_ids = Some(vec!["cap-note-1".to_owned()]);
        state.local_search_task_ids = Some(vec!["task-1".to_owned()]);
        state.mcp_search_captures = Some(Vec::new());
        state.mcp_search_tasks = Some(Vec::new());

        // ToggleSearch (close) wipes everything back to the idle state.
        update(&mut state, AppMessage::ToggleSearch);
        assert!(!state.search_open);
        assert!(state.search_query.is_empty());
        assert_eq!(state.search_selected_index, 0);
        assert!(state.local_search_capture_ids.is_none());
        assert!(state.local_search_task_ids.is_none());
        assert!(state.mcp_search_captures.is_none());
        assert!(state.mcp_search_tasks.is_none());

        // CloseOverlay wipes the same state.
        update(&mut state, AppMessage::ToggleSearch);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        update(&mut state, AppMessage::SearchMoveSelection(1));
        state.local_search_capture_ids = Some(vec!["cap-note-1".to_owned()]);
        update(&mut state, AppMessage::CloseOverlay);
        assert!(!state.search_open);
        assert!(state.search_query.is_empty());
        assert_eq!(state.search_selected_index, 0);
        assert!(state.local_search_capture_ids.is_none());

        // OpenSearchResult wipes it too, while still materialising the
        // remote hit into the library before the cache clears.
        update(&mut state, AppMessage::ToggleSearch);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        let remote = state.captures[0].clone();
        state.mcp_search_captures = Some(vec![remote.clone()]);
        update(&mut state, AppMessage::OpenSearchResult(remote.id.clone()));
        assert!(!state.search_open);
        assert!(state.search_query.is_empty());
        assert_eq!(state.search_selected_index, 0);
        assert!(state.mcp_search_captures.is_none());
        assert!(state.captures.iter().any(|c| c.id == remote.id));

        // SearchActivateSelected (Enter on the highlighted row) wipes it too.
        update(&mut state, AppMessage::ToggleSearch);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        update(&mut state, AppMessage::SearchActivateSelected);
        assert!(!state.search_open);
        assert!(state.search_query.is_empty());
        assert_eq!(state.search_selected_index, 0);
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

        let collections_before = state.collections.len();
        assert!(collections_before > 0, "mock boots with sample collections");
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
                audio_path: None,
                transcript: None,
                ai_status: crate::services::DEFAULT_AI_STATUS.to_owned(),
                ai_discarded_image: false,
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: "2026-12-07 10:00".to_owned(),
                created_at: Some("2026-12-07T10:00:00".to_owned()),
            }],
            tasks: vec![SpaceTask {
                id: "todo-1".to_owned(),
                title: "Ship Essential MCP".to_owned(),
                due_label: "Tomorrow".to_owned(),
                status: TaskStatus::Upcoming,
                capture_id: Some("rec-1".to_owned()),
                priority: Some("HIGH".to_owned()),
                updated_at: Some("2026-12-07T10:00:00Z".to_owned()),
                due_at: None,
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
        assert_eq!(
            state.collections.len(),
            collections_before,
            "C6: a workspace sync must never clear local collections"
        );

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

    fn capture(id: &str, title: &str) -> Capture {
        Capture {
            id: id.to_owned(),
            kind: CaptureKind::Note,
            title: title.to_owned(),
            summary: title.to_owned(),
            body: String::new(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            audio_path: None,
            transcript: None,
            ai_status: crate::services::DEFAULT_AI_STATUS.to_owned(),
            ai_discarded_image: false,
            links: Vec::new(),
            collection_ids: Vec::new(),
            related_ids: Vec::new(),
            created_label: "earlier".to_owned(),
            created_at: None,
        }
    }

    fn sample_local_data() -> LocalWorkspaceData {
        LocalWorkspaceData {
            captures: vec![capture("cap-db-1", "From disk")],
            tasks: vec![SpaceTask {
                id: "task-db-1".to_owned(),
                title: "From disk".to_owned(),
                due_label: "Tomorrow 09:00".to_owned(),
                status: TaskStatus::Upcoming,
                capture_id: None,
                priority: None,
                updated_at: None,
                due_at: Some("2026-12-08T09:00:00".to_owned()),
            }],
            events: Vec::new(),
            collections: Vec::new(),
            clipboard_preview: Some(ClipboardPreview {
                text: "disk clipboard".to_owned(),
                source_label: "Clipboard · disk".to_owned(),
            }),
            theme: ThemeMode::Dark,
            extra_dark_preferred: false,
            sidebar_mode: SidebarMode::Hidden,
            reduced_motion: true,
            ai_config: crate::app::AiConfigData::default(),
            db_location: "in-memory".to_owned(),
        }
    }

    #[test]
    fn preference_effects_emit_for_theme_sidebar_and_motion() {
        let mut state = boot();
        assert_eq!(
            update_with_effects(&mut state, AppMessage::ToggleTheme),
            vec![AppEffect::StoreSaveTheme {
                theme: ThemeMode::Dark
            }]
        );
        assert_eq!(
            update_with_effects(&mut state, AppMessage::ToggleSidebar),
            vec![AppEffect::StoreSaveSidebarMode {
                mode: SidebarMode::Hidden
            }]
        );
        assert_eq!(
            update_with_effects(&mut state, AppMessage::PinSidebar),
            vec![AppEffect::StoreSaveSidebarMode {
                mode: SidebarMode::Docked
            }]
        );
        assert_eq!(
            update_with_effects(&mut state, AppMessage::HideSidebar),
            vec![AppEffect::StoreSaveSidebarMode {
                mode: SidebarMode::Hidden
            }]
        );
        assert_eq!(
            update_with_effects(&mut state, AppMessage::ToggleReducedMotion),
            vec![AppEffect::StoreSaveReducedMotion { on: true }]
        );
        // Overlay is a hover peek: it is never persisted.
        assert!(update_with_effects(&mut state, AppMessage::OpenSidebarOverlay).is_empty());
        assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
    }

    #[test]
    fn local_mutations_emit_store_effects() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::QuickCaptureTitleChanged("Persist me".to_owned()),
        );
        let fx = update_with_effects(&mut state, AppMessage::QuickCaptureSave);
        assert_eq!(fx.len(), 1);
        assert!(
            matches!(&fx[0], AppEffect::StoreSaveCapture { capture } if capture.id == "cap-local-29")
        );

        let fx = update_with_effects(&mut state, AppMessage::CaptureClipboard);
        assert!(
            matches!(&fx[0], AppEffect::StoreSaveCapture { capture } if capture.id == "cap-clipboard-30")
        );

        let fx = update_with_effects(
            &mut state,
            AppMessage::ToggleTaskComplete("task-1".to_owned()),
        );
        assert_eq!(
            fx,
            vec![AppEffect::StoreToggleTask {
                task_id: "task-1".to_owned(),
                status: TaskStatus::Completed
            }]
        );

        let fx = update_with_effects(&mut state, AppMessage::CreateCollection("Pile".to_owned()));
        assert!(
            matches!(&fx[0], AppEffect::StoreSaveCollection { collection } if collection.name == "Pile")
        );
        let col_id = state.collections.last().unwrap().id.clone();
        let fx = update_with_effects(
            &mut state,
            AppMessage::ToggleCollectionMembership {
                capture_id: "cap-note-1".to_owned(),
                collection_id: col_id.clone(),
            },
        );
        assert_eq!(
            fx,
            vec![AppEffect::StoreToggleCollectionMembership {
                capture_id: "cap-note-1".to_owned(),
                collection_id: col_id
            }]
        );

        let fx = update_with_effects(
            &mut state,
            AppMessage::DeleteCapture("cap-local-29".to_owned()),
        );
        assert_eq!(
            fx,
            vec![AppEffect::StoreDeleteCapture {
                capture_id: "cap-local-29".to_owned()
            }]
        );

        let fx = update_with_effects(&mut state, AppMessage::ResetMockData);
        assert_eq!(fx, vec![AppEffect::StoreResetSampleData]);
    }

    #[test]
    fn quick_capture_with_due_persists_capture_and_task() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::QuickCaptureTitleChanged("Due note".to_owned()),
        );
        update(
            &mut state,
            AppMessage::QuickCaptureDueChanged("Tomorrow 14:00".to_owned()),
        );
        let fx = update_with_effects(&mut state, AppMessage::QuickCaptureSave);
        assert_eq!(fx.len(), 2);
        assert!(matches!(&fx[0], AppEffect::StoreSaveCapture { .. }));
        assert!(
            matches!(&fx[1], AppEffect::StoreSaveTask { task } if task.due_label == "Tomorrow 14:00")
        );
    }

    #[test]
    fn search_effect_prefers_mcp_when_connected_and_store_when_offline() {
        let mut state = boot();
        let fx = update_with_effects(
            &mut state,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        assert_eq!(
            fx,
            vec![AppEffect::StoreSearch {
                seq: 1,
                query: "sample".to_owned()
            }]
        );
        // Connected: MCP remote search wins and no local effect is emitted.
        state.sync_status.connected = true;
        state.sync_status.capabilities.can_search_remote = true;
        let fx = update_with_effects(
            &mut state,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        assert_eq!(
            fx,
            vec![AppEffect::McpSearchRemote {
                seq: 2,
                query: "sample".to_owned()
            }]
        );
    }

    #[test]
    fn fts_hits_reorder_results_and_stale_seq_replies_are_dropped() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleSearch);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        update(
            &mut state,
            AppMessage::SearchQueryChanged("sampl".to_owned()),
        );
        assert_eq!(state.search_seq, 2);
        // Stale seq=1 reply (and mismatched query) must be ignored.
        let _ = update_with_effects(
            &mut state,
            AppMessage::SearchResultsReady {
                seq: 1,
                query: "sample".to_owned(),
                result: Ok(Box::new(LocalSearchHits {
                    capture_ids: vec!["cap-note-1".to_owned()],
                    task_ids: Vec::new(),
                })),
            },
        );
        assert!(state.local_search_capture_ids.is_none());
        // Matching seq + query is accepted and reorders by BM25 ids.
        let _ = update_with_effects(
            &mut state,
            AppMessage::SearchResultsReady {
                seq: 2,
                query: "sampl".to_owned(),
                result: Ok(Box::new(LocalSearchHits {
                    capture_ids: vec!["cap-web-1".to_owned(), "cap-note-1".to_owned()],
                    task_ids: vec!["task-1".to_owned()],
                })),
            },
        );
        let capture_ids: Vec<&str> = search_captures(&state, "sampl")
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(capture_ids, vec!["cap-web-1", "cap-note-1"]);
        let task_ids: Vec<&str> = search_tasks(&state, "sampl")
            .iter()
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(task_ids, vec!["task-1"]);
        // Unknown ids in the hit list resolve to nothing.
        let _ = update_with_effects(
            &mut state,
            AppMessage::SearchResultsReady {
                seq: 2,
                query: "sampl".to_owned(),
                result: Ok(Box::new(LocalSearchHits {
                    capture_ids: vec!["cap-ghost-9".to_owned()],
                    task_ids: Vec::new(),
                })),
            },
        );
        assert!(search_captures(&state, "sampl").is_empty());
        // Typing a fresh query drops the ordering back to the substring
        // filter and records no pending sync change.
        update(
            &mut state,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        assert!(state.local_search_capture_ids.is_none());
        assert!(!search_captures(&state, "sample").is_empty());
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn workspace_loaded_hydrates_local_mode_but_never_overwrites_live_mcp() {
        // Local mode: full hydration including preferences.
        let mut state = boot();
        update(&mut state, AppMessage::HideSidebar);
        let _ = update_with_effects(
            &mut state,
            AppMessage::WorkspaceLoaded(Ok(Box::new(sample_local_data()))),
        );
        assert_eq!(state.captures.len(), 1);
        assert_eq!(state.captures[0].id, "cap-db-1");
        assert_eq!(state.tasks.len(), 1);
        assert_eq!(state.theme, ThemeMode::Dark);
        assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
        assert!(state.reduced_motion);
        assert_eq!(state.db_location, "in-memory");
        assert_eq!(state.load_state, ViewLoadState::Ready);

        // Connected: live MCP captures/tasks are preserved untouched.
        let mut connected = boot();
        connected.sync_status.connected = true;
        connected.captures = vec![capture("rec-live-1", "Live recording")];
        connected.tasks = vec![SpaceTask {
            id: "todo-live-1".to_owned(),
            title: "Live todo".to_owned(),
            due_label: "Tomorrow".to_owned(),
            status: TaskStatus::Upcoming,
            capture_id: None,
            priority: Some("HIGH".to_owned()),
            updated_at: Some("2026-12-07T10:00:00Z".to_owned()),
            due_at: None,
        }];
        let captures_before = connected.captures.clone();
        let tasks_before = connected.tasks.clone();
        let _ = update_with_effects(
            &mut connected,
            AppMessage::WorkspaceLoaded(Ok(Box::new(sample_local_data()))),
        );
        assert_eq!(connected.captures, captures_before);
        assert_eq!(connected.tasks, tasks_before);

        // Error path lands in the persistence banner and can be dismissed.
        let _ = update_with_effects(
            &mut connected,
            AppMessage::WorkspaceLoaded(Err("db locked".to_owned())),
        );
        assert_eq!(connected.persistence_error.as_deref(), Some("db locked"));
        update(&mut connected, AppMessage::DismissPersistenceError);
        assert!(connected.persistence_error.is_none());
        let _ = update_with_effects(
            &mut connected,
            AppMessage::PersistenceFailed("write failed".to_owned()),
        );
        assert_eq!(connected.persistence_error.as_deref(), Some("write failed"));
        let fx = update_with_effects(&mut connected, AppMessage::DismissPersistenceError);
        assert!(fx.is_empty());
        assert!(connected.persistence_error.is_none());
    }

    #[test]
    fn mcp_disconnect_resets_only_mcp_state_and_never_sample_data() {
        let mut state = boot();
        state.sync_status.connected = true;
        state.captures = vec![capture("rec-live-1", "Live recording")];
        let fx = update_with_effects(&mut state, AppMessage::McpDisconnected(Ok(())));
        assert!(
            !fx.iter()
                .any(|e| matches!(e, AppEffect::StoreResetSampleData)),
            "disconnect must never wipe persisted workspace rows via sample reset"
        );
        assert_eq!(fx, vec![AppEffect::StoreReloadWorkspace]);
        assert!(!state.sync_status.connected);
        assert!(state.pending_changes.is_empty());
        assert_eq!(state.status, INITIAL_STATUS);
        // The store reload reply then restores honest local hydration.
    }

    #[test]
    fn clear_workspace_clears_local_lists_and_refuses_when_connected() {
        let mut state = boot();
        let fx = update_with_effects(&mut state, AppMessage::ClearWorkspace);
        assert_eq!(fx, vec![AppEffect::StoreClearWorkspace]);
        assert!(state.captures.is_empty());
        assert!(state.tasks.is_empty());
        assert!(state.events.is_empty());
        assert!(state.collections.is_empty());
        assert!(state.selected_capture.is_none());
        assert_eq!(
            state.pending_changes.last().unwrap().kind,
            "workspace-clear"
        );
        // Connected refusal: no destructive effect, honest banner instead.
        state.sync_status.connected = true;
        let fx = update_with_effects(&mut state, AppMessage::ClearWorkspace);
        assert!(fx.is_empty());
        assert!(state.mcp_error.is_some());
    }

    #[test]
    fn effect_routing_helpers_split_mcp_and_store_families() {
        assert!(AppEffect::McpCheckHealth.is_mcp());
        assert!(!AppEffect::McpCheckHealth.is_store());
        assert!(
            AppEffect::McpSearchRemote {
                seq: 1,
                query: "x".to_owned()
            }
            .is_mcp()
        );
        assert!(AppEffect::StoreReloadWorkspace.is_store());
        assert!(!AppEffect::StoreReloadWorkspace.is_mcp());
        assert!(
            AppEffect::StoreSearch {
                seq: 1,
                query: "x".to_owned()
            }
            .is_store()
        );
    }

    #[test]
    fn reset_still_restores_pristine_state_with_new_persistence_fields() {
        let mut state = boot();
        let _ = update_with_effects(&mut state, AppMessage::PersistenceFailed("boom".to_owned()));
        state.local_search_capture_ids = Some(vec!["cap-note-1".to_owned()]);
        state.db_location = "in-memory".to_owned();
        update(&mut state, AppMessage::ResetMockData);
        assert_eq!(state, boot());
    }

    #[test]
    fn quick_capture_sets_real_created_at_and_structured_due() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::QuickCaptureTitleChanged("Due both orders".to_owned()),
        );
        update(
            &mut state,
            AppMessage::QuickCaptureDueChanged("Tomorrow 16:00".to_owned()),
        );
        update(&mut state, AppMessage::QuickCaptureSave);
        let capture = state.captures.last().expect("saved capture");
        assert!(capture.created_at.is_some());
        assert_eq!(capture.created_label, "just now");
        let task = state.tasks.last().expect("linked task");
        assert_eq!(task.status, TaskStatus::Upcoming);
        assert_eq!(task.due_label, "Tomorrow 16:00");
        let due_at = task.due_at.as_deref().expect("structured due timestamp");
        assert_eq!(due_at.len(), 19, "expected YYYY-MM-DDTHH:MM:SS: {due_at}");
    }

    #[test]
    fn past_due_opens_immediately_overdue_in_both_word_orders() {
        for input in ["Yesterday 09:00", "09:00 yesterday", "2026-01-02T08:00:00"] {
            let mut state = boot();
            update(
                &mut state,
                AppMessage::QuickCaptureTitleChanged("Late work".to_owned()),
            );
            update(
                &mut state,
                AppMessage::QuickCaptureDueChanged(input.to_owned()),
            );
            update(&mut state, AppMessage::QuickCaptureSave);
            let task = state.tasks.last().expect("linked task");
            assert_eq!(task.status, TaskStatus::Overdue, "due input: {input}");
            assert!(task.due_at.is_some(), "structured due for: {input}");
        }
    }

    #[test]
    fn toggle_never_overwrites_due_label_and_recomputes_overdue_on_uncheck() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::QuickCaptureTitleChanged("Late task".to_owned()),
        );
        update(
            &mut state,
            AppMessage::QuickCaptureDueChanged("Yesterday 09:00".to_owned()),
        );
        update(&mut state, AppMessage::QuickCaptureSave);
        let id = state.tasks.last().expect("linked task").id.clone();
        let label_before = state.tasks.last().unwrap().due_label.clone();
        update(&mut state, AppMessage::ToggleTaskComplete(id.clone()));
        let task = state.tasks.iter().find(|t| t.id == id).expect("task");
        assert_eq!(task.status, TaskStatus::Completed);
        assert_eq!(
            task.due_label, label_before,
            "completion must not rewrite the label"
        );
        // Unchecking a past-due task recomputes Overdue from due_at.
        update(&mut state, AppMessage::ToggleTaskComplete(id.clone()));
        let task = state.tasks.iter().find(|t| t.id == id).expect("task");
        assert_eq!(task.status, TaskStatus::Overdue);
        assert_eq!(task.due_label, label_before);
        // A task without a structured due reopens as Upcoming, label intact.
        update(
            &mut state,
            AppMessage::ToggleTaskComplete("task-1".to_owned()),
        );
        update(
            &mut state,
            AppMessage::ToggleTaskComplete("task-1".to_owned()),
        );
        let plain = state
            .tasks
            .iter()
            .find(|t| t.id == "task-1")
            .expect("task-1");
        assert_eq!(plain.status, TaskStatus::Upcoming);
        assert_eq!(plain.due_label, "Today 17:00");
    }

    #[test]
    fn store_mode_is_quiet_honest_and_task_delete_wired() {
        let mut state = boot();
        let _ = update_with_effects(
            &mut state,
            AppMessage::WorkspaceLoaded(Ok(Box::new(sample_local_data()))),
        );
        assert!(state.store_backed);
        assert!(state.status.contains("SQLite"));
        assert!(!state.status.contains("synthetic sample data"));
        // Real store clipboard state, not the mock ghost banner.
        assert_eq!(
            state
                .clipboard_preview
                .as_ref()
                .expect("store clipboard")
                .source_label,
            "Clipboard · disk"
        );
        // Local mutations persist directly: zero phantom pending changes.
        update(
            &mut state,
            AppMessage::QuickCaptureBodyChanged("quiet body".to_owned()),
        );
        let fx = update_with_effects(&mut state, AppMessage::QuickCaptureSave);
        assert!(matches!(&fx[0], AppEffect::StoreSaveCapture { .. }));
        let fx = update_with_effects(&mut state, AppMessage::DeleteTask("task-db-1".to_owned()));
        assert_eq!(
            fx,
            vec![AppEffect::StoreDeleteTask {
                task_id: "task-db-1".to_owned()
            }]
        );
        assert!(!state.tasks.iter().any(|t| t.id == "task-db-1"));
        assert!(
            state.pending_changes.is_empty(),
            "store mode must stay quiet"
        );
    }

    #[test]
    fn store_workspace_without_clipboard_clears_ghost_banner() {
        let mut data = sample_local_data();
        data.clipboard_preview = None;
        let mut state = boot();
        assert!(state.clipboard_preview.is_some());
        let _ = update_with_effects(&mut state, AppMessage::WorkspaceLoaded(Ok(Box::new(data))));
        assert!(
            state.clipboard_preview.is_none(),
            "no ghost clipboard after reload"
        );
    }

    #[test]
    fn persistence_failure_reloads_and_keeps_banner_until_dismissed() {
        let mut state = boot();
        let fx = update_with_effects(
            &mut state,
            AppMessage::PersistenceFailed("write failed".to_owned()),
        );
        assert_eq!(fx, vec![AppEffect::StoreReloadWorkspace]);
        assert_eq!(state.persistence_error.as_deref(), Some("write failed"));
        // A successful reload must not silently hide the failure banner.
        let _ = update_with_effects(
            &mut state,
            AppMessage::WorkspaceLoaded(Ok(Box::new(sample_local_data()))),
        );
        assert_eq!(state.persistence_error.as_deref(), Some("write failed"));
        update(&mut state, AppMessage::DismissPersistenceError);
        assert!(state.persistence_error.is_none());
    }

    #[test]
    fn reset_in_store_mode_preserves_persisted_prefs_and_drops_ghost_clipboard() {
        let mut state = boot();
        let _ = update_with_effects(
            &mut state,
            AppMessage::WorkspaceLoaded(Ok(Box::new(sample_local_data()))),
        );
        assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
        assert!(state.reduced_motion);
        assert_eq!(state.db_location, "in-memory");
        let fx = update_with_effects(&mut state, AppMessage::ResetMockData);
        assert_eq!(fx, vec![AppEffect::StoreResetSampleData]);
        assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
        assert!(state.reduced_motion);
        assert_eq!(state.db_location, "in-memory");
        assert!(state.clipboard_preview.is_none());
        assert_eq!(state.theme, ThemeMode::Dark);
    }

    #[test]
    fn store_mode_fallback_labels_drop_sample_suffix() {
        let mut state = boot();
        let _ = update_with_effects(
            &mut state,
            AppMessage::WorkspaceLoaded(Ok(Box::new(sample_local_data()))),
        );
        update(
            &mut state,
            AppMessage::QuickCaptureBodyChanged("body only".to_owned()),
        );
        update(&mut state, AppMessage::QuickCaptureSave);
        assert_eq!(state.captures.last().unwrap().title, UNTITLED_NOTE_TITLE);
        update(&mut state, AppMessage::CaptureClipboard);
        assert_eq!(state.captures.last().unwrap().title, CLIPBOARD_NOTE_TITLE);
        update(&mut state, AppMessage::SubmitCollectionDraft);
        assert_eq!(
            state.collections.last().unwrap().name,
            UNTITLED_COLLECTION_NAME
        );
    }

    #[test]
    fn delete_task_and_collection_are_wired_end_to_end() {
        let mut state = boot();
        state.selected_collection = Some("col-manual-1".to_owned());
        let fx = update_with_effects(
            &mut state,
            AppMessage::DeleteCollection("col-manual-1".to_owned()),
        );
        assert_eq!(
            fx,
            vec![AppEffect::StoreDeleteCollection {
                collection_id: "col-manual-1".to_owned()
            }]
        );
        assert!(!state.collections.iter().any(|c| c.id == "col-manual-1"));
        assert!(
            state
                .captures
                .iter()
                .all(|c| !c.collection_ids.iter().any(|cid| cid == "col-manual-1")),
            "memberships must be cleaned from every capture"
        );
        assert!(state.selected_collection.is_none());
        let fx = update_with_effects(&mut state, AppMessage::DeleteTask("task-2".to_owned()));
        assert_eq!(
            fx,
            vec![AppEffect::StoreDeleteTask {
                task_id: "task-2".to_owned()
            }]
        );
        assert!(!state.tasks.iter().any(|t| t.id == "task-2"));
        // Unknown ids are honest no-ops.
        assert!(
            update_with_effects(&mut state, AppMessage::DeleteTask("nope".to_owned())).is_empty()
        );
        assert!(
            update_with_effects(&mut state, AppMessage::DeleteCollection("nope".to_owned()))
                .is_empty()
        );
        // Connected refusal: honest banner, no destructive local effect.
        state.sync_status.connected = true;
        let fx = update_with_effects(&mut state, AppMessage::DeleteTask("task-1".to_owned()));
        assert!(fx.is_empty());
        assert!(state.mcp_error.is_some());
    }

    #[test]
    fn smart_collections_refuse_manual_toggles_and_evaluate_rules_live() {
        let mut state = boot();
        let fx = update_with_effects(
            &mut state,
            AppMessage::ToggleCollectionMembership {
                capture_id: "cap-note-1".to_owned(),
                collection_id: "col-smart-1".to_owned(),
            },
        );
        assert!(
            fx.is_empty(),
            "manual toggles on smart collections are refused"
        );
        let web_total = state
            .captures
            .iter()
            .filter(|c| c.kind == CaptureKind::Web)
            .count();
        assert!(web_total > 0);
        let smart_web = captures_in_collection(&state, "col-smart-1");
        assert_eq!(
            smart_web
                .iter()
                .filter(|c| c.kind == CaptureKind::Web)
                .count(),
            web_total,
            "the web rule must match every current web capture"
        );
        let img_total = state
            .captures
            .iter()
            .filter(|c| c.image_asset.is_some())
            .count();
        assert!(img_total > 0);
        assert_eq!(
            captures_in_collection(&state, "col-smart-2").len(),
            img_total,
            "the image rule must match every current image capture"
        );
    }

    #[test]
    fn essential_key_tap_opens_quick_capture_with_screen_capture() {
        let mut state = boot();
        let fx = update_with_effects(&mut state, AppMessage::EssentialKeyTapText);
        assert!(state.quick_capture_open);
        assert!(state.quick_capture.screen_capturing);
        assert!(matches!(
            fx.as_slice(),
            [AppEffect::MediaCaptureScreen { seq: 1, .. }]
        ));
    }

    #[test]
    fn essential_key_hold_starts_and_releases_hold_recording() {
        let mut state = boot();
        let fx = update_with_effects(&mut state, AppMessage::EssentialKeyHoldVoiceStart);
        assert_eq!(
            state.quick_capture.voice_mode,
            VoiceCaptureMode::HoldRecording
        );
        assert!(state.quick_capture.screen_capturing);
        assert_eq!(fx.len(), 2, "screen capture + voice start");
        assert!(matches!(fx[1], AppEffect::MediaStartVoice { .. }));
        let fx = update_with_effects(&mut state, AppMessage::EssentialKeyHoldVoiceRelease);
        assert_eq!(state.quick_capture.voice_mode, VoiceCaptureMode::Idle);
        assert!(matches!(
            fx.as_slice(),
            [AppEffect::MediaStopVoice { discard: false }]
        ));
    }

    #[test]
    fn toggle_long_voice_toggles_between_start_and_stop() {
        let mut state = boot();
        let fx = update_with_effects(&mut state, AppMessage::ToggleLongVoice);
        assert_eq!(
            state.quick_capture.voice_mode,
            VoiceCaptureMode::LongRecording
        );
        assert!(matches!(fx.as_slice(), [AppEffect::MediaStartVoice { .. }]));
        let fx = update_with_effects(&mut state, AppMessage::ToggleLongVoice);
        assert_eq!(state.quick_capture.voice_mode, VoiceCaptureMode::Idle);
        assert!(matches!(
            fx.as_slice(),
            [AppEffect::MediaStopVoice { discard: false }]
        ));
    }

    #[test]
    fn stale_media_replies_are_dropped_by_sequence_gate() {
        let mut state = boot();
        update(&mut state, AppMessage::EssentialKeyTapText);
        let fx = update_with_effects(
            &mut state,
            AppMessage::QuickCaptureScreenReady {
                seq: 1,
                result: Ok("/tmp/capture-1.png".to_owned()),
            },
        );
        assert!(fx.is_empty());
        assert_eq!(
            state.quick_capture.attached_image.as_deref(),
            Some("/tmp/capture-1.png")
        );
        // A second request supersedes the first; its stale reply is ignored.
        update(&mut state, AppMessage::QuickCapturePasteClipboard);
        update_with_effects(
            &mut state,
            AppMessage::QuickCaptureScreenReady {
                seq: 1,
                result: Ok("/tmp/stale.png".to_owned()),
            },
        );
        assert_eq!(
            state.quick_capture.attached_image.as_deref(),
            Some("/tmp/capture-1.png"),
            "stale media replies must never overwrite the newest attachment"
        );
    }

    #[test]
    fn clipboard_text_pastes_into_quick_capture_body() {
        let mut state = boot();
        update(&mut state, AppMessage::EssentialKeyTapText);
        update_with_effects(
            &mut state,
            AppMessage::QuickCaptureClipboardReady {
                seq: 1,
                result: Ok(ClipboardAttach::Text("pasted note".to_owned())),
            },
        );
        assert_eq!(state.quick_capture.body, "pasted note");
    }

    #[test]
    fn quick_capture_submit_creates_processing_capture_and_ai_effect() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleQuickCapture);
        update(
            &mut state,
            AppMessage::QuickCaptureTextChanged("buy coffee".to_owned()),
        );
        update(
            &mut state,
            AppMessage::QuickCaptureTitleChanged("Coffee run".to_owned()),
        );
        let fx = update_with_effects(&mut state, AppMessage::QuickCaptureSubmit);
        assert_eq!(state.captures.len(), 29);
        let saved = state.captures.last().expect("submitted capture");
        assert_eq!(saved.title, "Coffee run");
        assert_eq!(saved.ai_status, AI_STATUS_PROCESSING);
        assert_eq!(saved.audio_path, None);
        assert!(!state.quick_capture_open);
        assert_eq!(state.selected_capture.as_deref(), Some(saved.id.as_str()));
        assert!(matches!(
            fx.as_slice(),
            [
                AppEffect::StoreSaveCapture { .. },
                AppEffect::AiProcessCapture { .. }
            ]
        ));
        assert!(
            state
                .pending_changes
                .iter()
                .any(|c| c.kind == "quick-capture")
        );
    }

    #[test]
    fn quick_capture_submit_ignores_empty_draft() {
        let mut state = boot();
        let before = state.captures.len();
        let fx = update_with_effects(&mut state, AppMessage::QuickCaptureSubmit);
        assert_eq!(state.captures.len(), before);
        assert!(fx.is_empty());
    }

    #[test]
    fn voice_stop_creates_voice_capture_and_queues_ai_processing() {
        let mut state = boot();
        update(&mut state, AppMessage::EssentialKeyHoldVoiceStart);
        let fx = update_with_effects(
            &mut state,
            AppMessage::VoiceRecordingStopped {
                result: Ok(Box::new(RecordedVoiceClip {
                    path: "/tmp/voice-1.wav".to_owned(),
                    duration_ms: 65_400,
                })),
                discard: false,
            },
        );
        let saved = state.captures.last().expect("voice capture");
        assert_eq!(saved.kind, CaptureKind::Voice);
        assert_eq!(saved.title, VOICE_CAPTURE_TITLE);
        assert_eq!(saved.audio_duration.as_deref(), Some("01:05"));
        assert_eq!(saved.audio_path.as_deref(), Some("/tmp/voice-1.wav"));
        assert_eq!(saved.ai_status, AI_STATUS_PROCESSING);
        assert_eq!(state.quick_capture.voice_mode, VoiceCaptureMode::Idle);
        assert!(!state.quick_capture_open);
        assert!(
            fx.iter()
                .any(|e| matches!(e, AppEffect::StoreSaveCapture { .. }))
        );
        assert!(
            fx.iter()
                .any(|e| matches!(e, AppEffect::AiProcessCapture { .. }))
        );
    }

    #[test]
    fn discarded_voice_creates_no_capture() {
        let mut state = boot();
        update(&mut state, AppMessage::EssentialKeyHoldVoiceStart);
        let before = state.captures.len();
        let fx = update_with_effects(
            &mut state,
            AppMessage::VoiceRecordingStopped {
                result: Ok(Box::new(RecordedVoiceClip {
                    path: "/tmp/voice-discard.wav".to_owned(),
                    duration_ms: 1_000,
                })),
                discard: true,
            },
        );
        assert_eq!(state.captures.len(), before);
        assert!(fx.is_empty());
    }

    #[test]
    fn failed_voice_stop_creates_no_capture() {
        let mut state = boot();
        update(&mut state, AppMessage::EssentialKeyHoldVoiceStart);
        let before = state.captures.len();
        let fx = update_with_effects(
            &mut state,
            AppMessage::VoiceRecordingStopped {
                result: Err("recorder died".to_owned()),
                discard: false,
            },
        );
        assert_eq!(state.captures.len(), before);
        assert!(fx.is_empty());
        assert_eq!(state.quick_capture.voice_mode, VoiceCaptureMode::Idle);
    }

    #[test]
    fn ai_processed_updates_capture_and_persists_extracted_tasks() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleQuickCapture);
        update(
            &mut state,
            AppMessage::QuickCaptureTextChanged("raw text".to_owned()),
        );
        update_with_effects(&mut state, AppMessage::QuickCaptureSubmit);
        let capture_id = state.captures.last().unwrap().id.clone();
        let processed = AiProcessedCapture {
            capture_id: capture_id.clone(),
            title: "Buy coffee".to_owned(),
            summary: "Buy coffee tomorrow".to_owned(),
            body: "Buy coffee tomorrow".to_owned(),
            transcript: None,
            image_asset: None,
            ai_status: "completed".to_owned(),
            ai_discarded_image: false,
            extracted_tasks: vec![AiExtractedTask {
                title: "Buy coffee".to_owned(),
                due_label: "tomorrow".to_owned(),
                due_at: None,
                status: TaskStatus::Upcoming,
            }],
        };
        let fx = update_with_effects(
            &mut state,
            AppMessage::AiCaptureProcessed(Box::new(processed)),
        );
        let capture = state
            .captures
            .iter()
            .find(|c| c.id == capture_id)
            .expect("processed capture");
        assert_eq!(capture.title, "Buy coffee");
        assert_eq!(capture.ai_status, "completed");
        let task = state
            .tasks
            .iter()
            .find(|t| t.capture_id.as_deref() == Some(capture_id.as_str()))
            .expect("extracted task");
        assert_eq!(task.title, "Buy coffee");
        assert_eq!(task.due_label, "tomorrow");
        assert!(
            fx.iter()
                .any(|e| matches!(e, AppEffect::StoreSaveCapture { .. }))
        );
        assert!(
            fx.iter()
                .any(|e| matches!(e, AppEffect::StoreSaveTask { .. }))
        );
        // Offline MCP: no todo push.
        assert!(
            !fx.iter()
                .any(|e| matches!(e, AppEffect::McpCreateTodo { .. }))
        );
    }

    #[test]
    fn ai_processed_pushes_todos_only_while_mcp_is_connected() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleQuickCapture);
        update(
            &mut state,
            AppMessage::QuickCaptureTextChanged("raw".to_owned()),
        );
        let sub_fx = update_with_effects(&mut state, AppMessage::QuickCaptureSubmit);
        assert!(
            sub_fx
                .iter()
                .any(|e| matches!(e, AppEffect::AiProcessCapture { .. })),
            "submit queues the AI pipeline"
        );
        let capture_id = state.captures.last().unwrap().id.clone();
        // A live MCP connection with `todos_write` (as established by a
        // successful workspace sync) makes the processed todos auto-push.
        state.sync_status = SyncStatus {
            connected: true,
            mode_label: crate::app::MCP_CONNECTED_MODE_LABEL,
            note: crate::app::MCP_CONNECTED_NOTE,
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
        };
        let processed = AiProcessedCapture {
            capture_id,
            title: "File receipt".to_owned(),
            summary: "File receipt".to_owned(),
            body: "File receipt".to_owned(),
            transcript: None,
            image_asset: None,
            ai_status: "completed".to_owned(),
            ai_discarded_image: false,
            extracted_tasks: vec![
                AiExtractedTask {
                    title: "File receipt".to_owned(),
                    due_label: "No due date".to_owned(),
                    due_at: None,
                    status: TaskStatus::Upcoming,
                },
                AiExtractedTask {
                    title: "Pay invoice".to_owned(),
                    due_label: "friday".to_owned(),
                    due_at: None,
                    status: TaskStatus::Upcoming,
                },
            ],
        };
        let fx = update_with_effects(
            &mut state,
            AppMessage::AiCaptureProcessed(Box::new(processed)),
        );
        let todos: Vec<&AppEffect> = fx
            .iter()
            .filter(|e| matches!(e, AppEffect::McpCreateTodo { .. }))
            .collect();
        assert_eq!(todos.len(), 2, "every extracted task pushes an MCP todo");
        assert!(
            matches!(
                todos[0],
                AppEffect::McpCreateTodo { content, due_hint: None }
                    if content == "File receipt"
            ),
            "no-due label must not leak into the due hint"
        );
        assert!(
            matches!(
                todos[1],
                AppEffect::McpCreateTodo { due_hint: Some(hint), .. } if hint == "friday"
            ),
            "real due hints ride along"
        );
    }

    #[test]
    fn mcp_workspace_sync_keeps_local_events_and_collections() {
        let mut state = boot();
        let events_before = state.events.len();
        let collections_before = state.collections.len();
        assert!(events_before > 0 && collections_before > 0);
        update(
            &mut state,
            AppMessage::McpWorkspaceSynced(Ok(Box::new(crate::app::McpSyncData {
                captures: Vec::new(),
                tasks: Vec::new(),
                granted_scopes: Vec::new(),
                server_label: "sync-test".to_owned(),
                capabilities: Default::default(),
                warnings: Vec::new(),
            }))),
        );
        assert_eq!(
            state.events.len(),
            events_before,
            "events must survive sync"
        );
        assert_eq!(
            state.collections.len(),
            collections_before,
            "local collections must survive sync"
        );
    }

    #[test]
    fn ai_config_change_persists_through_store_effect() {
        let mut state = boot();
        let config = AiConfigData {
            llm_base_url: "http://127.0.0.1:9999/v1".to_owned(),
            llm_model: "gemma-4-e2b-it".to_owned(),
            whisper_base_url: "http://127.0.0.1:8178/v1".to_owned(),
            whisper_model: "whisper-large-v3-turbo".to_owned(),
            whisper_cli_path: Some("/usr/local/bin/whisper-cli".to_owned()),
        };
        let fx = update_with_effects(&mut state, AppMessage::AiConfigChanged(config.clone()));
        assert_eq!(state.ai_config, config);
        assert!(matches!(
            fx.as_slice(),
            [AppEffect::StoreSaveAiConfig { .. }]
        ));
    }

    #[test]
    fn ai_health_check_request_is_single_flight_and_clears_on_reply() {
        let mut state = boot();
        assert!(!state.ai_health_checking);
        let fx = update_with_effects(&mut state, AppMessage::AiCheckHealthRequested);
        assert!(state.ai_health_checking);
        assert!(matches!(fx.as_slice(), [AppEffect::AiCheckHealth { .. }]));
        // Second request while in flight is ignored.
        let fx = update_with_effects(&mut state, AppMessage::AiCheckHealthRequested);
        assert!(fx.is_empty());
        update_with_effects(
            &mut state,
            AppMessage::AiHealthChecked(Ok(Box::new(AiHealthData {
                llm_ok: true,
                llm_detail: "reachable".to_owned(),
                whisper_ok: false,
                whisper_detail: "connection refused".to_owned(),
            }))),
        );
        assert!(!state.ai_health_checking);
        let health = state.ai_health.as_ref().expect("health recorded");
        assert!(health.llm_ok);
        assert!(!health.whisper_ok);
    }

    #[test]
    fn effect_family_routes_media_and_ai_effects() {
        assert_eq!(
            AppEffect::MediaCaptureScreen {
                seq: 1,
                stem: "s".into()
            }
            .family(),
            EffectFamily::Media
        );
        assert_eq!(
            AppEffect::MediaStopVoice { discard: false }.family(),
            EffectFamily::Media
        );
        assert_eq!(
            AppEffect::AiProcessCapture {
                capture_id: "c".into(),
                text: String::new(),
                image_path: None,
                audio_path: None,
                config: Box::new(AiConfigData::default()),
            }
            .family(),
            EffectFamily::Ai
        );
        assert_eq!(
            AppEffect::AiCheckHealth {
                config: Box::new(AiConfigData::default())
            }
            .family(),
            EffectFamily::Ai
        );
        assert_eq!(AppEffect::StoreClearWorkspace.family(), EffectFamily::Store);
        assert_eq!(AppEffect::McpSyncWorkspace.family(), EffectFamily::Mcp);
    }
}
