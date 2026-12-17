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
pub mod for_you;
pub mod ipc_runtime;
pub mod lan_listener;
pub mod mcp_runtime;
pub mod queries;
pub mod reminders;
pub mod store_runtime;

pub use ipc_runtime::{
    IpcServer, TriggerCommand, default_ipc_socket_path, send_trigger, trigger_to_app_message,
    voice_recording,
};

use std::collections::{BTreeMap, BTreeSet};

use tracing::debug;
use uuid::Uuid;

use queries::auto_related_captures;

pub use ai_runtime::AiRuntime;
pub use domain::{
    AiConfigData, AiCustomPathField, AiExtractedTask, AiHealthData, AiProcessedCapture,
    BackupExportOutcome, BackupImportOutcome, Capture, CaptureDetail, CaptureDetailData,
    CaptureKind, ClipboardAttach, ClipboardPreview, Collection, ContextMenuState,
    ContextMenuTarget, ExtractedLink, GgufKindData, GlobalHotkeyAction, GlobalHotkeyBackend,
    GlobalHotkeyBindings, GlobalHotkeyStatus, HotkeyAction, HotkeyBindings, HotkeyCombo,
    INFO_TOAST_TTL_MS, ImageLightboxState, LanFirewallInfoData, LanFirewallKindData,
    LocalSearchHits, LocalWorkspaceData, ManagedAiConfigData, ManagedAiStatusData, McpAuthState,
    McpSyncData, NavDestination, PairedDeviceSummary, PeerSyncInfoData, PeerSyncLastSync,
    PeerSyncPairOutcome, PeerSyncState, PeerSyncSyncOutcome, PeerSyncVaultResolveOutcome,
    PendingChange, PendingPairRequest, QuickCaptureDraft, RecordedVoiceClip, SettingsTab,
    SpaceEvent, SpaceTask, StoreOpenTarget, SyncStatus, TaskStatus, ToastState, ToastTone,
    TodoSuggestion, TranscriptChunkData, VaultConflictData, ViewLoadState, VoiceCaptureMode,
    WorkspaceCapabilities, WorkspaceView,
};
pub use for_you::{
    ForYouBucket, ForYouSnapshot, HiddenCaptureIds, completed_tasks, for_you_now, for_you_snapshot,
    future_tasks, hidden_capture_ids, overdue_task_count, overdue_tasks, pending_task_count,
    pending_tasks, task_due_date, task_due_datetime, task_due_label, task_is_overdue, todays_tasks,
    tomorrows_tasks, upcoming_tasks,
};
pub use mcp_runtime::McpRuntime;
pub use queries::{
    ScheduleEntry, ShareFormat, captures_in_collection, filtered_captures,
    format_capture_share_text, format_collection_share_text, library_filtered_captures,
    library_source_counts, open_task_count, related_captures, search_captures, search_tasks,
    selected_capture, task_hidden_by_trash, tasks_for_capture, todays_schedule,
    todays_schedule_for_state, trash_days_remaining, visible_tasks,
};
pub use reminders::{
    TASK_REMINDER_GRACE_MINUTES, TASK_REMINDER_LEAD_MINUTES, TASK_REMINDER_TICK_SECONDS,
    TaskReminder, fire_task_reminders, task_reminder_key, task_reminders_due,
    task_reminders_toast_text,
};
pub use store_runtime::StoreRuntime;
// Managed-AI vocabulary re-exported for Layer 2: the Settings Hardware &
// Model Manager (Milestone C3) dispatches preset/download messages whose
// payloads are these service enums, without importing `crate::services`.
pub use crate::services::{
    AiRuntimeMode, ComputeTarget, EngineRunState, ManagedAiSnapshot, ModelPreset,
    PresetStatusSummary,
};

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
///
/// `PartialEq` only (no `Eq`): [`AppMessage::AudioSeek`] carries an `f32`
/// scrub fraction, which is reflexive but not transitive under `Eq`.
#[derive(Debug, Clone, PartialEq)]
pub enum AppMessage {
    /// Switch between light and dark themes.
    ToggleTheme,
    /// Toggle the nested Extra Dark (OLED) tier: switches between Dark and
    /// Extra Dark while a dark tier is active, and only moves the persisted
    /// preference while Light mode is active.
    ToggleExtraDark,
    /// Switch the top-level navigation view.
    SelectNav(WorkspaceView),
    /// Switch the active sub-menu tab inside Settings (`None` = sub-menu index).
    SelectSettingsTab(Option<SettingsTab>),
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
    /// Move a capture to Trash (Slice 2 soft delete): hides it and every
    /// task linked to it from active lists and search for
    /// [`crate::services::store::TRASH_RETENTION_DAYS`] days, keeping
    /// collection memberships and related links for a clean restore.
    TrashCapture(String),
    /// Take a trashed capture out of Trash, making it and its linked tasks
    /// visible again (ignored when unknown).
    RestoreCapture(String),
    /// Permanently delete a capture right now — trashed or active — removing
    /// its linked tasks, memberships, and media file (ignored when unknown).
    PermanentlyDeleteCapture(String),
    /// Raise the "Empty Trash?" confirmation dialog. No-op when Trash is
    /// already empty.
    RequestEmptyTrash,
    /// Confirm the dialog: purge every trashed capture in one batch.
    ConfirmEmptyTrash,
    /// Dismiss the "Empty Trash?" confirmation dialog without purging.
    CancelEmptyTrash,
    /// Enter inline title/body editing mode for a capture in the Detail
    /// Inspector (ignored when unknown).
    StartEditCapture(String),
    /// Edit the inline title draft (ignored when not editing).
    EditTitleChanged(String),
    /// Edit the inline body draft (ignored when not editing).
    EditBodyChanged(String),
    /// Save the inline edit: apply the drafts to the capture and persist
    /// title/body, then leave edit mode.
    SaveCaptureEdit,
    /// Leave inline edit mode and discard the drafts.
    CancelCaptureEdit,
    /// Track the pointer position (viewport pixels) so a right-click can
    /// anchor the context menu. Presentation-only.
    CursorMoved {
        /// Viewport x in pixels.
        x: f32,
        /// Viewport y in pixels.
        y: f32,
    },
    /// Raise the right-click context menu for a capture or collection at the
    /// last cursor position (ignored when the target is unknown).
    OpenContextMenu(ContextMenuTarget),
    /// Toggle the Share submenu (Copy as Plain Text / Markdown) inside the
    /// open context menu; no-op when no menu is open.
    ToggleContextShareSubmenu,
    /// Close the context menu.
    CloseContextMenu,
    /// Copy a capture as plain text or Markdown. The formatted text is built
    /// by [`format_capture_share_text`] here in the pure core; the actual
    /// clipboard write runs in the UI shell via `iced::clipboard::write`.
    CopyCaptureAs {
        /// Capture identifier (active or trashed).
        capture_id: String,
        /// Share copy format.
        format: ShareFormat,
    },
    /// Copy a collection with its capture list as plain text or Markdown.
    CopyCollectionAs {
        /// Collection identifier.
        collection_id: String,
        /// Share copy format.
        format: ShareFormat,
    },
    /// Delete a task everywhere (ignored when unknown).
    DeleteTask(String),
    /// Delete a captured event everywhere (ignored when unknown).
    DeleteEvent(String),
    /// Delete a collection everywhere, cleaning its memberships (ignored
    /// when unknown).
    DeleteCollection(String),
    /// Narrow the Library grid to a capture kind (`None` = All kinds).
    SelectLibraryFilter(Option<CaptureKind>),
    /// Toggle one For You filter pill (mobile 2026-12-14 bucket style):
    /// selecting a bucket shows only that bucket's section, and re-tapping
    /// the selected pill clears back to the full partitioned home.
    /// Presentation-only: never records a pending sync change.
    ToggleForYouBucket(ForYouBucket),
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
    /// Open the Search overlay (if closed) and prefill it with the given tag
    /// query — the click target of the Detail Inspector tag chips. The open
    /// transition mirrors `ToggleSearch`; typing stays non-mutating.
    SearchByTag(String),
    /// Open the centered dark-scrim image lightbox over the current view
    /// (Slice 2B). Presentation-only: never records a pending sync change.
    OpenImageLightbox {
        /// Image asset path (or embedded sample key) to view full-size.
        path: String,
        /// Capture title shown in the lightbox header bar.
        title: String,
        /// Optional image caption shown in the footer bar.
        caption: Option<String>,
    },
    /// Close the image lightbox modal (backdrop click, `×`, or Esc).
    CloseImageLightbox,
    /// Close the topmost overlay in six tiers: an open context menu first,
    /// an open image lightbox second, an active inline capture edit third, an
    /// active modal fourth, an Overlay sidebar fifth, the Detail Inspector
    /// sixth.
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
    /// A window gained focus: probe the live OS clipboard for text to
    /// suggest. No-op (no effect emitted) while `clipboard_suggest_enabled`
    /// is off; the probe itself runs in the media runtime.
    ClipboardProbeRequested,
    /// Live clipboard text reply: a reply with a stale `seq` is dropped, and
    /// text that was already captured or dismissed stays deduplicated until
    /// the clipboard content actually changes.
    ClipboardProbeReady {
        /// Probe sequence id this reply answers.
        seq: u64,
        /// Probe result (`Ok(text)` is already trimmed and capped).
        result: Result<String, String>,
    },
    /// Turn clipboard auto-detect on/off; persisted via SQLite settings.
    /// Turning it off immediately clears any active suggestion banner.
    SetClipboardSuggestEnabled(bool),
    /// Turn opt-in task due reminders on/off (mobile ADR-0099 parity,
    /// ADR-0010); persisted via SQLite settings. Default OFF: nothing ever
    /// notifies until the user opts in, and turning the toggle off stops
    /// the shell's 30-second subscription immediately.
    SetTaskRemindersEnabled(bool),
    /// Shell timer tick (fires only while `task_reminders_enabled` is on):
    /// announces newly due tasks inside the T−30 minute window through the
    /// global info toast plus a best-effort [`AppEffect::NotifyTaskDue`]
    /// OS notification. `(task_id, due_at)` pairs already announced this
    /// session are never re-announced.
    TaskReminderTick,
    /// Click-to-rebind: open rebind capture mode for one customisable
    /// in-app hotkey (Settings → Hotkeys keycap click).
    BeginHotkeyRebind(HotkeyAction),
    /// A normalised Command/Alt combo emitted by the keyboard mapper. The
    /// shell resolves live dispatch against `hotkey_bindings`; app-core owns
    /// rebind capture: validate, reject reserved combos and conflicts with
    /// feedback copy, or save and persist. Inert while nothing rebinds.
    HotkeyCandidate {
        /// The captured combo (normalised key label + modifier flags).
        combo: HotkeyCombo,
    },
    /// Restore the bundled default hotkeys and persist them.
    ResetHotkeyBindings,
    /// Begin rebinding one OS global shortcut (Settings → Hotkeys, ADR-0007).
    /// Cancels any in-app rebind capture in progress.
    BeginGlobalHotkeyRebind(GlobalHotkeyAction),
    /// Validate and persist the captured combo for the global shortcut being
    /// rebound, or keep capture mode and show conflict/rejection feedback.
    /// Inert while no global rebind is active.
    CommitGlobalHotkeyRebind {
        /// The captured combo (normalised key label + modifier flags).
        combo: HotkeyCombo,
    },
    /// Cancel the global rebind capture without changes (Esc).
    CancelGlobalHotkeyRebind,
    /// Restore the bundled `Super+Alt+E/R/K` global defaults and persist them.
    ResetGlobalHotkeyBindings,
    /// The Layer-4 global hotkey runtime reported its active capability
    /// (ADR-0007 tier), surfaced as the Settings → Hotkeys status row.
    GlobalHotkeyStatusUpdated(GlobalHotkeyStatus),
    /// Ask the user to open the XDG portal's own GlobalShortcuts
    /// configuration dialog (Tier 2 rebinds are portal-owned; ADR-0007).
    OpenGlobalShortcutPortal,
    /// Opt-in Tier 3 action: write the global-hotkey bind block into the
    /// user's Niri config via the Layer-4 idempotent apply (ADR-0007).
    ApplyNiriGlobalHotkeys,
    /// Outcome of [`AppMessage::ApplyNiriGlobalHotkeys`], reported by the
    /// Layer-2 hotkey runtime once the Layer-4 apply finished.
    NiriConfigApplied {
        /// `true` when the config block was written (or already current).
        applied: bool,
        /// Optional detail (error copy or apply summary).
        detail: Option<String>,
    },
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
    /// Toggle Play/Pause of the inline Detail Inspector voice memo player
    /// for `path`; switching memos replaces the active player.
    AudioTogglePlay {
        /// Capture the memo belongs to (state bookkeeping).
        capture_id: String,
        /// WAV path to open when starting from idle.
        path: String,
    },
    /// Scrub the active voice memo playback to a `0.0..=1.0` fraction.
    AudioSeek {
        /// Target position as a fraction of the memo length.
        fraction: f32,
    },
    /// Stop inline voice memo playback (also auto-fired when the selected
    /// capture changes or the inspector closes).
    AudioStop,
    /// Result of `MediaAudioPlay`: the opened WAV's length in ms, or a
    /// failure reason that clears playback state honestly.
    AudioPlaybackReady(Result<u64, String>),
    /// Local AI capture pipeline finished for a capture.
    AiCaptureProcessed(Box<AiProcessedCapture>),
    /// User edited the Local AI endpoint configuration (persisted).
    AiConfigChanged(AiConfigData),
    /// Run the Local AI endpoint health probe.
    AiCheckHealthRequested,
    /// Result of the Local AI health probe.
    AiHealthChecked(Result<Box<AiHealthData>, String>),
    /// User edited the managed-AI configuration (persisted, Milestone C2).
    AiManagedConfigChanged(Box<ManagedAiConfigData>),
    /// Refresh the managed-AI status snapshot (hardware, binaries, presets).
    AiRefreshManagedStatus,
    /// Managed-AI status snapshot loaded.
    AiManagedStatusLoaded(Box<ManagedAiStatusData>),
    /// Download a full model+engine package: every missing preset
    /// artifact, then the Whisper engine build when no binary is found.
    AiDownloadPresetRequested(ModelPreset),
    /// Cancel the in-flight preset download.
    AiCancelDownloadRequested,
    /// Delete every installed file of a curated preset.
    AiDeletePresetRequested(ModelPreset),
    /// A managed preset operation (download / delete / start) completed.
    AiDownloadCompleted(Result<(), String>),
    /// Launch managed engines now (on-demand start).
    AiStartManagedRequested,
    /// Tear down every managed engine now.
    AiStopManagedRequested,
    /// Expand or collapse the Settings → Local AI "Engine configuration"
    /// advanced card (Mobile `SettingsLocalAiPage.kt` parity: collapsed by
    /// default). Pure view state — no effect, nothing is persisted.
    ToggleAiAdvancedExpanded,
    /// User typed into one custom-AI path field: buffer the raw text as-is
    /// (spaces included) in the session-only draft map. View-only — never
    /// persists, never probes disk, emits no effects per keystroke.
    AiCustomPathDraftEdited {
        /// Field being edited.
        field: AiCustomPathField,
        /// Raw input text, untrimmed.
        value: String,
    },
    /// Enter pressed inside one custom-AI path field: trim its draft, commit
    /// it into the managed configuration, persist once, and re-probe the
    /// Custom GGUF kinds. A blank draft clears the field.
    AiCustomPathDraftApplied(AiCustomPathField),
    /// "Apply paths" pressed: trim and commit every pending custom-AI path
    /// draft at once, persisting exactly one managed-config save.
    AiCustomPathDraftsApplied,
    /// 1-click workspace backup: export every capture (with tags,
    /// transcripts, links, and tasks), tasks, collections, and events to
    /// portable Markdown files plus a lossless `backup.json` inside a
    /// timestamped folder in the exports directory. The
    /// "Include media files" toggle (`backup_include_media`, default ON)
    /// also copies the verified `media/<hash>` sidecar (ADR-0096).
    ExportBackupRequested,
    /// Toggle the media sidecar on backup export (ADR-0096).
    BackupIncludeMediaToggled(bool),
    /// Backup export finished: `Ok(outcome)` on success or `Err(reason)`
    /// when the export could not be written.
    ExportBackupFinished(Result<BackupExportOutcome, String>),
    /// Edit the backup import path draft (backup folder or `backup.json`).
    BackupImportPathChanged(String),
    /// Import-merge the drafted backup path (ADR-0075): merges by id
    /// without wiping existing data, ingesting any `media/` sidecar.
    ImportBackupRequested,
    /// Import-merge finished: honest applied counts, or the failure.
    ImportBackupFinished(Result<BackupImportOutcome, String>),
    /// Load (or refresh) the peer-sync identity panel: device id,
    /// fingerprint, pairing code, paired devices, and sealed-event count.
    /// Separate from Essential MCP sync — never touches `sync_status`.
    PeerSyncInfoRequested,
    /// Peer-sync info reply from the [`StoreRuntime`].
    PeerSyncInfoLoaded(Result<Box<PeerSyncInfoData>, String>),
    /// Copy this device's `ESSA1:...` pairing code (the UI shell performs
    /// the actual clipboard write, mirroring [`AppMessage::CopyToClipboard`]).
    PeerSyncCopyCodeRequested,
    /// Edit the paste-to-pair draft.
    PeerSyncPasteDraftChanged(String),
    /// Pair with the device whose `ESSA1:...` code is in the paste draft.
    PeerSyncPairRequested,
    /// Paste-to-pair reply: the newly paired device (plus vault-adoption
    /// flag), or the failure reason.
    PeerSyncPairFinished(Result<Box<PeerSyncPairOutcome>, String>),
    /// ADR-0090: the pasted code carries a different vault while this
    /// device holds local user data — raises the resolution panel
    /// (Merge & pair / two-step Erase desktop & pair / Cancel) instead
    /// of an error banner.
    PeerSyncVaultConflictDetected(VaultConflictData),
    /// Merge & pair: re-seal the local log under the peer vault and pair.
    PeerSyncVaultMergeRequested,
    /// Erase desktop & pair: first click arms the destructive confirm,
    /// second click executes.
    PeerSyncVaultEraseRequested,
    /// Cancel the vault-conflict choice (nothing paired, nothing erased).
    PeerSyncVaultConflictCancelled,
    /// Merge/erase resolution reply: the newly paired device (plus how
    /// it resolved), or the failure reason (conflict stays up to retry).
    PeerSyncVaultResolveFinished(Result<Box<PeerSyncVaultResolveOutcome>, String>),
    /// Sync now: dial every paired device that announced a `node_id`
    /// over the direct iroh/LAN transport and exchange events + blobs.
    PeerSyncSyncNowRequested,
    /// Sync now reply: aggregate session stats, or the failure reason.
    /// `Ok` with `workspace_changed` triggers a workspace reload.
    PeerSyncSyncFinished(Result<Box<PeerSyncSyncOutcome>, String>),
    /// Toggle the foreground LAN listener (on-demand mDNS listen; never
    /// an ambient background daemon when off).
    PeerSyncListenToggleRequested,
    /// LAN listener toggle reply: `Ok(true)` = now listening,
    /// `Ok(false)` = stopped, or the failure reason.
    PeerSyncListenFinished(Result<bool, String>),
    /// A LAN-listener session finished (a peer connected while listening):
    /// stats land in `last_sync` and the workspace reloads when changed.
    /// The listener keeps running until toggled off.
    PeerSyncListenSessionFinished(Result<Box<PeerSyncSyncOutcome>, String>),
    /// A vault-authenticated `essencia-pair/v1` request arrived while
    /// listening on LAN: raises the global pair banner (any tab).
    /// Only ever delivered after transport vault + node-id checks.
    PeerSyncPairRequestReceived(PendingPairRequest),
    /// User answered the pair banner: `true` = Accept & sync,
    /// `false` = Decline. Clears the banner and emits the decision
    /// effect to the waiting transport task.
    PeerSyncPairRequestRespond {
        /// `true` accepts (persist + reply + immediate sync),
        /// `false` declines (reply only, nothing persisted).
        accepted: bool,
    },
    /// Runtime persisted an accepted peer into `paired_devices`:
    /// adds it to the paired list and refreshes the panel snapshot.
    PeerSyncPairRequestAccepted(PairedDeviceSummary),
    /// The pending pair request for this device expired unanswered
    /// (60s transport timeout): clears the banner if it still matches.
    PeerSyncPairRequestCleared(String),
    /// Unpair the device with this id.
    PeerSyncUnpairRequested(String),
    /// Unpair reply: `Ok(device_id)` or the failure reason.
    PeerSyncUnpairFinished(Result<String, String>),
    /// Dismiss the peer-sync error banner.
    PeerSyncDismissError,
    /// Opt-in: apply the previewed LAN firewall rule via `pkexec`
    /// (executed by [`StoreRuntime`] on a blocking thread). No-op while
    /// an apply is already in flight or no preview is available.
    PeerSyncApplyLanFirewallRequested,
    /// Firewall apply reply: `Ok(summary)` on success, or the failure
    /// reason (including Polkit cancel / missing-agent guidance).
    PeerSyncApplyLanFirewallFinished(Result<String, String>),
    /// Copy the exact firewall command preview to the clipboard (the UI
    /// shell performs the write, mirroring `PeerSyncCopyCodeRequested`).
    PeerSyncCopyLanFirewallCommandRequested,
    /// Settings → Peer Sync toggle: sync picture (image) blobs with peers.
    PeerSyncSyncImagesToggled(bool),
    /// Settings → Peer Sync toggle: sync voice-memo (audio) blobs with peers.
    PeerSyncSyncAudioToggled(bool),
    /// Settings → Peer Sync toggle: opt-in iroh relay (VPN & 5G) with peers.
    PeerSyncAllowRelayToggled(bool),
    /// `SyncPrefs` save reply: the persisted
    /// `(sync_images, sync_audio, allow_relay)` triple, or the failure
    /// reason (the panel reloads to the truth).
    PeerSyncSyncPrefsSaved(Result<(bool, bool, bool), String>),
    /// Silent debounced auto-sync finished after a local write. Failures
    /// are delivered here too and never raise an error banner (the phone
    /// may simply be offline).
    PeerSyncAutoSyncFinished(Result<Box<PeerSyncSyncOutcome>, String>),
    /// Copy the given text to the system clipboard. Inert in this pure core
    /// transition — the UI shell executes it via `iced::clipboard::write`
    /// in `crate::ui::update_app`, because iced text is not mouse-selectable
    /// and error banners are otherwise uncopiable.
    CopyToClipboard(String),
    /// Dismiss the global floating toast explicitly (its Dismiss action);
    /// the only way a pinned error toast leaves the screen.
    DismissToast,
    /// Deferred expiry for an info toast, armed by the shell when the
    /// toast appeared ([`INFO_TOAST_TTL_MS`]) and echoed back with the
    /// toast id: a stale id (toast replaced/dismissed) is dropped, and a
    /// pinned error toast ignores expiry entirely.
    ToastExpire(u64),
}

/// Async side effects emitted by [`update_with_effects`] for the UI shell to run.
///
/// `PartialEq` only (no `Eq`): [`AppEffect::MediaAudioSeek`] carries an
/// `f32` scrub fraction.
#[derive(Debug, Clone, PartialEq)]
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
    /// Persist moving a capture to Trash (`deleted_at` stamp). The reply is
    /// a full workspace reload so linked tasks disappear from the active
    /// lists and [`AppState::trashed_captures`] is repopulated.
    StoreTrashCapture {
        /// Capture identifier.
        capture_id: String,
    },
    /// Persist clearing a capture's Trash stamp; replies with a workspace
    /// reload so the capture and its linked tasks reappear.
    StoreRestoreCapture {
        /// Capture identifier.
        capture_id: String,
    },
    /// Persist a permanent capture purge (linked tasks + media included);
    /// replies with a workspace reload.
    StorePermanentlyDeleteCapture {
        /// Capture identifier.
        capture_id: String,
    },
    /// Persist purging every trashed capture; replies with a reload.
    StoreEmptyTrash,
    /// Persist an inline title/body edit (FTS index follows via trigger).
    StoreUpdateCaptureContent {
        /// Capture identifier.
        capture_id: String,
        /// Edited title (may be empty to keep the stored title).
        title: String,
        /// Edited body text.
        body: String,
    },
    /// Persist a task deletion.
    StoreDeleteTask {
        /// Task identifier.
        task_id: String,
    },
    /// Persist an event deletion.
    StoreDeleteEvent {
        /// Event identifier.
        event_id: String,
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
    /// Persist the clipboard auto-detect suggestion toggle.
    StoreSaveClipboardSuggest {
        /// `true` when focus-time clipboard probing should suggest captures.
        on: bool,
    },
    /// Persist the full customisable hotkey table (encoded settings string,
    /// see `HotkeyBindings::encode`).
    StoreSaveHotkeys {
        /// Encoded binding string.
        bindings: String,
    },
    /// Persist the full OS global shortcut table (encoded settings string,
    /// see `GlobalHotkeyBindings::encode`, ADR-0007).
    StoreSaveGlobalHotkeys {
        /// Encoded binding string.
        bindings: String,
    },
    /// Delete all local workspace rows (never re-seeding).
    StoreClearWorkspace,
    /// Restore the pristine synthetic samples inside the store.
    StoreResetSampleData,
    /// Reload the full local workspace and preferences from the store.
    StoreReloadWorkspace,
    /// Export the full local workspace as a timestamped Markdown + JSON
    /// backup folder (executed by [`StoreRuntime`]).
    StoreExportBackup {
        /// Override exports root; `None` = the OS-native default exports
        /// directory. Tests pass an isolated tempdir so the user's real
        /// exports folder is never touched.
        exports_root: Option<String>,
        /// Copy the verified `media/<hash>` sidecar (ADR-0096).
        include_media: bool,
    },
    /// Import-merge a backup folder / `backup.json` by path (ADR-0075).
    StoreImportBackup {
        /// Backup folder path, or a direct `backup.json` path.
        path: String,
    },
    /// Persist the five Local AI endpoint settings rows.
    StoreSaveAiConfig {
        /// Endpoint configuration to persist.
        config: Box<AiConfigData>,
    },
    /// Persist the six managed-AI settings rows (Milestone C2).
    StoreSaveManagedAiConfig {
        /// Managed configuration to persist.
        config: Box<ManagedAiConfigData>,
    },
    /// Load the peer-sync identity panel snapshot (device id, fingerprint,
    /// pairing code, paired devices, sealed-event count) — Phase B4a/D11.
    StoreLoadPeerSyncInfo,
    /// Decode a pasted `ESSA1:...` pairing code and register its device as
    /// paired (executed by [`StoreRuntime`] via `PeerSyncService`).
    StorePairFromCode {
        /// Raw pasted pairing code.
        code: String,
    },
    /// ADR-0090 merge: re-seal every sealed log payload under the peer
    /// code's vault (all-or-nothing), adopt that vault, and register
    /// the peer (executed by [`StoreRuntime`] via `PeerSyncService`).
    StoreMergeAndPairFromCode {
        /// Raw pasted pairing code (the conflicted draft).
        code: String,
    },
    /// ADR-0090 erase: wipe the local workspace, adopt the peer code's
    /// vault, and register the peer (executed by [`StoreRuntime`] via
    /// `PeerSyncService`).
    StoreEraseAndPairFromCode {
        /// Raw pasted pairing code (the conflicted draft).
        code: String,
    },
    /// Remove a paired device and prune acked tombstones (ADR-0005 §5).
    StoreUnpairDevice {
        /// Peer device id to remove.
        device_id: String,
    },
    /// Run one Sync now pass against every paired device with a
    /// `node_id` (direct iroh/LAN dial, executed by [`StoreRuntime`]).
    StoreSyncPeersNow,
    /// Start (`on: true`) or stop (`on: false`) the foreground LAN
    /// listener (mDNS register/browse + accept loop, `StoreRuntime`
    /// owned; cancelled cleanly on stop).
    StoreSetLanListening {
        /// `true` starts listening, `false` stops it.
        on: bool,
    },
    /// Answer the pending pair request: sends the user's decision to
    /// the transport task blocked in `handle_pair_connection`
    /// (executed by [`StoreRuntime`]; no reply message — the listener
    /// reports the outcome on its own channel).
    StoreRespondPairRequest {
        /// `true` accepts, `false` declines.
        accepted: bool,
    },
    /// Apply the previewed LAN firewall rule via direct-argv `pkexec`
    /// (executed by [`StoreRuntime`] via `spawn_blocking` through the
    /// Layer-5 peer-sync service). Carries the exact kind + subnet the
    /// user previewed; Layer 4 re-validates the CIDR before running.
    StoreApplyLanFirewall {
        /// Detected firewall kind at request time.
        kind: LanFirewallKindData,
        /// LAN subnet network CIDR at request time.
        lan_cidr: String,
    },
    /// Persist + seal-log the vault-synced `SyncPrefs` singleton
    /// (executed by [`StoreRuntime`] via `PeerSyncService`); success
    /// also schedules a debounced silent auto-sync.
    StoreSaveSyncPrefs {
        /// Sync image/screenshot blobs.
        sync_images: bool,
        /// Sync voice-memo audio blobs.
        sync_audio: bool,
        /// Opt-in iroh relay (VPN & 5G); `false` stays LAN-only.
        allow_relay: bool,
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
    /// Probe the live OS clipboard for text only (executed by [`AiRuntime`],
    /// never writing to disk). The reply arrives as
    /// [`AppMessage::ClipboardProbeReady`] carrying the same `seq`.
    ProbeClipboard {
        /// Probe sequence id echoed back in the reply.
        seq: u64,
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
    /// Open a saved WAV memo on the cpal default output device and start
    /// playback (replaces any previously opened memo player).
    MediaAudioPlay {
        path: String,
    },
    /// Pause the inline voice memo player, keeping the loaded position.
    MediaAudioPause,
    /// Resume the inline voice memo player from the loaded position.
    MediaAudioResume,
    /// Scrub the inline voice memo player to a `0.0..=1.0` fraction.
    MediaAudioSeek {
        fraction: f32,
    },
    /// Stop and release the inline voice memo player (output device freed).
    MediaAudioStop,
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
        /// Managed runtime configuration snapshot at emit time (C2).
        managed: Box<ManagedAiConfigData>,
    },
    /// Probe both Local AI endpoints for reachability.
    AiCheckHealth {
        /// Endpoint configuration to probe.
        config: Box<AiConfigData>,
    },
    /// Probe live hardware, engine binaries, presets, and engine states.
    AiRefreshManagedStatus {
        /// Managed configuration context (custom binary paths).
        config: Box<ManagedAiConfigData>,
    },
    /// Stream the missing artifacts of a curated preset and, when no
    /// llama.cpp or Whisper engine binary exists yet, build it from
    /// llama.cpp / whisper.cpp source as part of the same package download
    /// (unified model+engine flow).
    AiDownloadPreset {
        /// Preset to download.
        preset: ModelPreset,
        /// Custom `llama-server` path honoured before the automatic
        /// engine build kicks in.
        custom_llama_bin: Option<String>,
        /// Custom `whisper-server`/`whisper-cli` path honoured before the
        /// automatic engine build kicks in.
        custom_whisper_bin: Option<String>,
    },
    /// Cancel the active preset download.
    AiCancelDownload,
    /// Delete every file of a curated preset.
    AiDeletePreset {
        /// Preset to delete.
        preset: ModelPreset,
    },
    /// Launch managed engines ahead of upcoming captures.
    AiStartManaged {
        /// Managed configuration to apply.
        managed: Box<ManagedAiConfigData>,
        /// Base endpoint configuration the spawned engines serve on.
        base: Box<AiConfigData>,
    },
    /// Kill every managed engine process.
    AiStopManaged {
        /// Managed configuration context for the follow-up status refresh.
        config: Box<ManagedAiConfigData>,
    },
    /// Mirror the Settings `keep_warm` toggle into the live supervisor: an
    /// idle watcher already ticking must stop (or re-arm) the moment the flag
    /// changes, not only on the next capture.
    AiSetKeepWarm {
        /// `true` when engines stay loaded after use.
        enabled: bool,
    },
    /// Ask the user to open the XDG portal GlobalShortcuts configuration
    /// dialog (Tier 2; the portal keeps shortcuts user-owned — ADR-0007).
    OpenGlobalShortcutPortal,
    /// Render the encoded global bindings into a compositor snippet and
    /// apply it to the Niri config (Tier 3, opt-in — ADR-0007). Executed by
    /// the Layer-2 hotkey runtime wiring added in Slice 3.
    ApplyNiriGlobalHotkeys {
        /// Encoded global binding string (`GlobalHotkeyBindings::encode`).
        bindings: String,
    },
    /// Persist the opt-in task due reminders toggle.
    StoreSaveTaskReminders {
        /// `true` when due reminders are enabled.
        on: bool,
    },
    /// Best-effort OS notification for one fired task reminder (mobile
    /// ADR-0099 parity, ADR-0010): executed by the Layer-2 shell as a
    /// direct-argv `notify-send` on Linux, gated out under `cfg(test)` so
    /// unit tests never spawn real notifications. The in-app info toast is
    /// the authoritative announcement.
    NotifyTaskDue {
        /// Task title.
        title: String,
        /// Live relative due label, e.g. `Today 14:00`.
        due_label: String,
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
    /// OS global hotkey runtime effects (ADR-0007), executed by the
    /// Layer-2 hotkey runtime wiring that consumes [`crate::app::ipc_runtime`]
    /// bridge helpers; never routed through the Store/Media/AI runtimes.
    Hotkey,
    /// Best-effort OS notifications (task due reminders, ADR-0010), executed
    /// directly by the Layer-2 shell; never routed through any runtime.
    Notify,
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
            | Self::StoreTrashCapture { .. }
            | Self::StoreRestoreCapture { .. }
            | Self::StorePermanentlyDeleteCapture { .. }
            | Self::StoreEmptyTrash
            | Self::StoreUpdateCaptureContent { .. }
            | Self::StoreDeleteTask { .. }
            | Self::StoreDeleteEvent { .. }
            | Self::StoreDeleteCollection { .. }
            | Self::StoreSaveCollection { .. }
            | Self::StoreToggleCollectionMembership { .. }
            | Self::StoreSaveTheme { .. }
            | Self::StoreSaveExtraDark { .. }
            | Self::StoreSaveSidebarMode { .. }
            | Self::StoreSaveReducedMotion { .. }
            | Self::StoreSaveClipboardSuggest { .. }
            | Self::StoreSaveTaskReminders { .. }
            | Self::StoreSaveHotkeys { .. }
            | Self::StoreSaveGlobalHotkeys { .. }
            | Self::StoreClearWorkspace
            | Self::StoreResetSampleData
            | Self::StoreReloadWorkspace
            | Self::StoreExportBackup { .. }
            | Self::StoreImportBackup { .. }
            | Self::StoreSaveAiConfig { .. }
            | Self::StoreSaveManagedAiConfig { .. }
            | Self::StoreLoadPeerSyncInfo
            | Self::StorePairFromCode { .. }
            | Self::StoreMergeAndPairFromCode { .. }
            | Self::StoreEraseAndPairFromCode { .. }
            | Self::StoreUnpairDevice { .. }
            | Self::StoreSyncPeersNow
            | Self::StoreApplyLanFirewall { .. }
            | Self::StoreSaveSyncPrefs { .. }
            | Self::StoreRespondPairRequest { .. }
            | Self::StoreSetLanListening { .. } => EffectFamily::Store,
            Self::MediaCaptureScreen { .. }
            | Self::MediaPasteClipboard { .. }
            | Self::ProbeClipboard { .. }
            | Self::MediaStartVoice { .. }
            | Self::MediaStopVoice { .. }
            | Self::MediaAudioPlay { .. }
            | Self::MediaAudioPause
            | Self::MediaAudioResume
            | Self::MediaAudioSeek { .. }
            | Self::MediaAudioStop => EffectFamily::Media,
            Self::AiProcessCapture { .. }
            | Self::AiCheckHealth { .. }
            | Self::AiRefreshManagedStatus { .. }
            | Self::AiDownloadPreset { .. }
            | Self::AiCancelDownload
            | Self::AiDeletePreset { .. }
            | Self::AiStartManaged { .. }
            | Self::AiStopManaged { .. }
            | Self::AiSetKeepWarm { .. } => EffectFamily::Ai,
            Self::OpenGlobalShortcutPortal | Self::ApplyNiriGlobalHotkeys { .. } => {
                EffectFamily::Hotkey
            }
            Self::NotifyTaskDue { .. } => EffectFamily::Notify,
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

    /// `true` when the effect belongs to the Layer-2 hotkey runtime wiring
    /// (ADR-0007 OS global hotkey effects, executed via `crate::app::ipc_runtime`).
    pub fn is_hotkey(&self) -> bool {
        self.family() == EffectFamily::Hotkey
    }

    /// `true` when the effect is a best-effort OS notification executed
    /// directly by the Layer-2 shell (task due reminders, ADR-0010).
    pub fn is_notify(&self) -> bool {
        self.family() == EffectFamily::Notify
    }
}

/// Inline Detail Inspector voice memo playback state (core-owned; the
/// actual cpal stream lives in [`AiRuntime`], this is the pure mirror the
/// views render from and the frame loop reconciles against live
/// telemetry).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AudioPlaybackState {
    /// `true` while the user has requested playback (the engine may
    /// auto-pause at EOF, which the frame poll surfaces as `false`).
    pub playing: bool,
    /// Capture id whose memo is loaded (`None` when idle).
    pub capture_id: Option<String>,
    /// Loaded WAV path (`None` when idle).
    pub path: Option<String>,
    /// Last known playback position in ms.
    pub position_ms: u64,
    /// Loaded memo length in ms (`0` until a file is open).
    pub duration_ms: u64,
}

impl AudioPlaybackState {
    /// `true` while a memo is loaded (idle otherwise), regardless of the
    /// playing flag — drives the inspector's persistent scrub bar.
    pub fn is_active(&self) -> bool {
        self.path.is_some()
    }

    /// `true` while the inspector frame poll should stream frames at 60 fps.
    pub fn is_playing(&self) -> bool {
        self.playing && self.path.is_some()
    }

    /// Forget the loaded memo entirely (idle).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Scrub position as a clamped `0.0..=1.0` fraction for the slider.
    pub fn position_fraction(&self) -> f32 {
        if self.duration_ms == 0 {
            return 0.0;
        }
        (self.position_ms as f32 / self.duration_ms as f32).clamp(0.0, 1.0)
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
    /// Currently selected sub-menu tab inside Settings (`None` = index list).
    pub settings_tab: Option<SettingsTab>,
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
    /// Clipboard auto-detect toggle: when on, window focus triggers a
    /// text-only OS clipboard probe that suggests a capture. Persisted in
    /// SQLite settings (default `true`).
    pub clipboard_suggest_enabled: bool,
    /// Opt-in task due reminders (mobile ADR-0099 parity, ADR-0010):
    /// default `false`. While on, the shell subscribes to a 30-second
    /// timer and every [`AppMessage::TaskReminderTick` announces](
    /// AppMessage::TaskReminderTick) tasks inside the T−30 minute window.
    pub task_reminders_enabled: bool,
    /// `(task_id, due_at)` reminder keys already announced this session:
    /// the never-re-notify dedup. Session-only (zero migrations); a
    /// reschedule mints a new key, so the moved task may announce again.
    pub task_reminders_fired: BTreeSet<String>,
    /// Text of the last dismissed or captured clipboard snippet: the live
    /// probe never re-suggests identical content until the clipboard
    /// actually changes.
    pub clipboard_handled_text: Option<String>,
    /// Monotonic focus-probe id; replies carrying an older `seq` are dropped.
    pub clipboard_probe_seq: u64,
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
    /// For You filter pill (`None` = the full partitioned home: Overdue,
    /// Today, Upcoming). A selected bucket shows only that bucket's section.
    pub for_you_bucket: Option<ForYouBucket>,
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
    /// Device-to-device peer-sync panel state (Phase B4a/D11) — fully
    /// separate from MCP `sync_status` and `pending_changes`.
    pub peer_sync: PeerSyncState,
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
    /// Managed-AI configuration (runtime mode, preset, compute target).
    pub managed_ai: ManagedAiConfigData,
    /// Last managed-AI status snapshot (`None` until first refresh).
    pub managed_ai_status: Option<ManagedAiStatusData>,
    /// Live preset download `(artifact label, fraction)` while one is active.
    pub ai_download_active: Option<(String, f32)>,
    /// Recoverable managed-AI operation error banner, if any.
    pub ai_managed_error: Option<String>,
    /// `true` while the Settings → Local AI "Engine configuration" advanced
    /// card is open. Collapsed by default (Mobile `SettingsLocalAiPage.kt`):
    /// the runtime switches and model packs lead the tab, engine tuning stays
    /// one tap away.
    pub ai_advanced_expanded: bool,
    /// Raw (untrimmed) text typed into a custom-AI path field while the user
    /// is mid-edit (`field -> draft`, `AiCustomPathField`). Session-only:
    /// never persisted, never disk-probed. Applying a draft trims it into
    /// [`AppState::managed_ai`] and removes the entry; an external
    /// `AiManagedConfigChanged` drops every pending draft.
    pub ai_path_drafts: BTreeMap<AiCustomPathField, String>,
    /// Monotonic sequence number for dropping stale media capture replies.
    pub media_request_seq: u64,
    /// `true` while a workspace backup export is in flight; re-requests are
    /// ignored until [`AppMessage::ExportBackupFinished`] clears it.
    pub export_in_progress: bool,
    /// Last backup export outcome: the exported folder + media counts,
    /// or the failure reason (`None` until the first export).
    pub last_export_result: Option<Result<BackupExportOutcome, String>>,
    /// "Include media files" export toggle (ADR-0096), default ON.
    pub backup_include_media: bool,
    /// Backup import path draft (folder or `backup.json` file path).
    pub backup_import_path: String,
    /// `true` while a backup import-merge is in flight.
    pub import_in_progress: bool,
    /// Last import-merge outcome: honest applied counts, or the failure
    /// reason (`None` until the first import is attempted).
    pub last_import_result: Option<Result<BackupImportOutcome, String>>,
    /// Inline Detail Inspector voice memo player state.
    pub audio_playback: AudioPlaybackState,
    /// Opened image lightbox modal (Slice 2B), if any — rendered above
    /// every other overlay and dismissed by Esc/backdrop/`×`.
    pub image_lightbox: Option<ImageLightboxState>,
    /// Trash captures (`deleted_at` set), newest trashed first — never part
    /// of [`AppState::captures`] (Slice 2).
    pub trashed_captures: Vec<Capture>,
    /// `true` while the "Empty Trash?" confirmation dialog is raised.
    pub confirming_empty_trash: bool,
    /// Capture whose Detail Inspector fields are in inline edit mode
    /// (`None` when not editing).
    pub editing_capture_id: Option<String>,
    /// Inline-edit title draft (seeded from the capture on edit start).
    pub edit_title_draft: String,
    /// Inline-edit body draft (seeded from the capture on edit start).
    pub edit_body_draft: String,
    /// Open right-click context menu on a capture or collection, if any.
    pub context_menu: Option<ContextMenuState>,
    /// Last pointer position `(x, y)` in viewport pixels — the anchor used
    /// when a right-click raises the context menu.
    pub cursor_position: (f32, f32),
    /// User-customisable in-app hotkeys, persisted in the SQLite settings
    /// table (same pattern as `theme` / `clipboard_suggest_enabled`).
    pub hotkey_bindings: HotkeyBindings,
    /// Hotkey action whose keycap is currently recording a new combo
    /// (`None` = no rebind capture mode). Session-only: never persisted.
    pub rebinding_hotkey: Option<HotkeyAction>,
    /// Inline validation/conflict copy shown while rebinding (`None` = idle).
    pub hotkey_rebind_feedback: Option<String>,
    /// User-customisable OS global shortcuts (Settings → Hotkeys, ADR-0007),
    /// persisted in the SQLite settings row `global_hotkey_bindings`.
    pub global_hotkey_bindings: GlobalHotkeyBindings,
    /// Global action whose keycap is currently recording a new combo
    /// (`None` = no global rebind capture mode). Session-only. Exactly one
    /// of `rebinding_hotkey` / `rebinding_global_hotkey` can be active.
    pub rebinding_global_hotkey: Option<GlobalHotkeyAction>,
    /// Inline validation/conflict copy for the global rebind row.
    pub global_hotkey_rebind_feedback: Option<String>,
    /// Runtime-reported global hotkey backend (ADR-0007 tier) shown in
    /// Settings → Hotkeys; `Inactive` until the runtime reports otherwise.
    pub global_hotkey_status: GlobalHotkeyStatus,
    /// Desktop app version (`CARGO_PKG_VERSION`) shown in Settings →
    /// About alongside [`AppState::core_version`].
    pub app_version: &'static str,
    /// Shared `essencia-core` version (`CORE_VERSION` via Layer 5) shown
    /// in Settings → About; the single source of truth lives in the core
    /// crate, this field only carries it into the UI.
    pub core_version: &'static str,
    /// The global floating toast (§0: one pill above every tab): info
    /// toasts expire via the shell's deferred [`AppMessage::ToastExpire`],
    /// error toasts stay pinned until [`AppMessage::DismissToast`].
    pub toast: Option<ToastState>,
    /// Monotonic toast id source; incremented on every show so a deferred
    /// expiry for a replaced toast is recognised as stale and dropped.
    pub toast_seq: u64,
    /// Probed kind of the Custom LLM `.gguf` (`None` until a path is set):
    /// refreshed by the Layer-5 probe whenever the managed-AI config
    /// changes or a workspace loads, then badged in Settings → Local AI.
    pub custom_llm_gguf_kind: Option<GgufKindData>,
    /// Probed kind of the Custom vision-projector `.gguf`, same lifecycle
    /// as [`AppState::custom_llm_gguf_kind`].
    pub custom_mmproj_gguf_kind: Option<GgufKindData>,
}

/// Initial honest status line for the offline space.
pub const INITIAL_STATUS: &str = "Local space — MCP offline · synthetic sample data";

/// Application window/shell title.
pub const APP_TITLE: &str = "Essencia";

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

/// Starts Peer Sync's LAN listener when it is idle and the user has not
/// paused it.
///
/// Callers decide *when* a listener is wanted: the Peer Sync tab is opened
/// (so a phone can scan the pairing QR code even with zero paired devices),
/// or info loaded with paired devices present. Toggling Listen on LAN OFF
/// sets `lan_paused_by_user`, which wins until the user toggles it back on.
fn auto_start_lan_listen(state: &mut AppState, effects: &mut Vec<AppEffect>) {
    if state.peer_sync.lan_listening
        || state.peer_sync.lan_listen_pending
        || state.peer_sync.lan_paused_by_user
    {
        return;
    }
    state.peer_sync.lan_listen_pending = true;
    effects.push(AppEffect::StoreSetLanListening { on: true });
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
        settings_tab: None,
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
        clipboard_suggest_enabled: true,
        task_reminders_enabled: false,
        task_reminders_fired: BTreeSet::new(),
        clipboard_handled_text: None,
        clipboard_probe_seq: 0,
        quick_capture: QuickCaptureDraft::default(),
        quick_capture_field: QuickCaptureField::Title,
        search_query: String::new(),
        search_selected_index: 0,
        library_filter: None,
        for_you_bucket: None,
        quick_capture_open: false,
        search_open: false,
        sidebar_mode: SidebarMode::Docked,
        reduced_motion: false,
        selected_collection: None,
        collection_draft: String::new(),
        sync_status: SyncStatus::from(service.sync_status()),
        peer_sync: PeerSyncState::default(),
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
        managed_ai: ManagedAiConfigData::default(),
        managed_ai_status: None,
        ai_download_active: None,
        ai_managed_error: None,
        ai_advanced_expanded: false,
        ai_path_drafts: BTreeMap::new(),
        media_request_seq: 0,
        export_in_progress: false,
        last_export_result: None,
        backup_include_media: true,
        backup_import_path: String::new(),
        import_in_progress: false,
        last_import_result: None,
        audio_playback: AudioPlaybackState::default(),
        image_lightbox: None,
        trashed_captures: Vec::new(),
        confirming_empty_trash: false,
        editing_capture_id: None,
        edit_title_draft: String::new(),
        edit_body_draft: String::new(),
        context_menu: None,
        cursor_position: (0.0, 0.0),
        hotkey_bindings: HotkeyBindings::default(),
        rebinding_hotkey: None,
        hotkey_rebind_feedback: None,
        global_hotkey_bindings: GlobalHotkeyBindings::default(),
        rebinding_global_hotkey: None,
        global_hotkey_rebind_feedback: None,
        global_hotkey_status: GlobalHotkeyStatus::default(),
        app_version: env!("CARGO_PKG_VERSION"),
        core_version: crate::services::core::CORE_VERSION,
        toast: None,
        toast_seq: 0,
        custom_llm_gguf_kind: None,
        custom_mmproj_gguf_kind: None,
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
            if view == WorkspaceView::Settings {
                state.settings_tab = None;
            }
            debug!(view = ?view, "navigation view selected");
        }
        AppMessage::SelectSettingsTab(tab) => {
            state.settings_tab = tab;
            if tab == Some(SettingsTab::LocalAi) && state.managed_ai_status.is_none() {
                effects.push(AppEffect::AiRefreshManagedStatus {
                    config: Box::new(state.managed_ai.clone()),
                });
            }
            if tab == Some(SettingsTab::PeerSync)
                && !state.peer_sync.loaded
                && !state.peer_sync.loading
            {
                state.peer_sync.loading = true;
                effects.push(AppEffect::StoreLoadPeerSyncInfo);
            }
            // Opening Peer Sync wants a listener even before the first pair
            // so a phone can scan the QR code with zero paired devices.
            if tab == Some(SettingsTab::PeerSync) {
                auto_start_lan_listen(state, &mut effects);
            }
            debug!(tab = ?tab, "settings tab selected");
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
            let id = new_local_id();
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
                tags: Vec::new(),
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label,
                created_at,
                deleted_at: None,
            };
            state.captures.push(capture.clone());
            effects.push(AppEffect::StoreSaveCapture {
                capture: Box::new(capture),
            });
            if !due.is_empty() {
                let task_id = new_local_id();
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
            state.clipboard_handled_text = Some(preview.text.clone());
            let now = now_local();
            let id = new_local_id();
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
                tags: Vec::new(),
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: format_created_label(now, now),
                created_at: Some(format_local_iso(now)),
                deleted_at: None,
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
                // Switching to another capture always stops the inline
                // voice memo player: the inspector belongs to one capture.
                if state.audio_playback.is_active()
                    && state.audio_playback.capture_id.as_deref() != Some(id.as_str())
                {
                    state.audio_playback.clear();
                    effects.push(AppEffect::MediaAudioStop);
                }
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
            // Closing the inspector always releases the inline player and
            // any image lightbox opened from it.
            if state.audio_playback.is_active() {
                state.audio_playback.clear();
                effects.push(AppEffect::MediaAudioStop);
            }
            state.image_lightbox = None;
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
            apply_search_query(state, query, &mut effects);
        }
        AppMessage::SearchByTag(tag) => {
            // Tag-chip click: open the overlay when closed, then prefill the
            // query. Opening mirrors the `ToggleSearch` open branch.
            debug!(tag_len = tag.chars().count(), "search opened by tag chip");
            if !state.search_open {
                state.search_open = true;
                state.quick_capture_open = false;
                // Same auto-hide rule as ToggleSearch: the peeking floating
                // sidebar never overlaps a freshly opened modal.
                if state.sidebar_mode == SidebarMode::Overlay {
                    state.sidebar_mode = SidebarMode::Hidden;
                }
            }
            apply_search_query(state, tag, &mut effects);
        }
        AppMessage::SelectLibraryFilter(kind) => {
            state.library_filter = kind;
        }
        AppMessage::ToggleForYouBucket(bucket) => {
            // Mobile pill semantics: tapping the selected pill again clears
            // the filter back to the full partitioned home.
            state.for_you_bucket = if state.for_you_bucket == Some(bucket) {
                None
            } else {
                Some(bucket)
            };
            debug!(bucket = ?bucket, filtered = ?state.for_you_bucket, "for-you filter pill toggled");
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
            if state.rebinding_global_hotkey.take().is_some() {
                // Global rebind capture shares the top Esc tier with in-app
                // rebind: Esc cancels it before touching any overlay.
                state.global_hotkey_rebind_feedback = None;
                return effects;
            }
            if state.rebinding_hotkey.take().is_some() {
                // Esc cancels rebind capture before it touches any overlay
                // tier, so a stray Esc never closes Settings behind the row.
                state.hotkey_rebind_feedback = None;
                return effects;
            }
            state.search_selected_index = 0;
            state.quick_capture_field = QuickCaptureField::Title;
            if state.context_menu.is_some() {
                // Top Esc tier: a right-click context menu floats above every
                // other overlay, so the first Esc closes only the menu.
                state.context_menu = None;
            } else if state.image_lightbox.is_some() {
                // Second Esc tier: the image lightbox floats above every
                // remaining overlay, so Esc closes only the lightbox.
                state.image_lightbox = None;
            } else if state.editing_capture_id.is_some() {
                // Third Esc tier: inline capture editing is an in-place
                // overlay above the modal/sidebar tiers — Esc discards the
                // drafts without touching anything else.
                cancel_inline_edit(state);
            } else if state.quick_capture_open || state.search_open {
                // Fourth Esc tier: dismiss whichever modal is open, leaving
                // the sidebar layout and inspector selection untouched.
                state.quick_capture_open = false;
                if state.search_open {
                    close_search(state);
                }
            } else if state.sidebar_mode == SidebarMode::Overlay {
                // Fifth Esc tier: no modal or inline edit is open, so
                // collapse the floating sidebar overlay back to the hidden
                // edge strip.
                state.sidebar_mode = SidebarMode::Hidden;
            } else {
                // Sixth Esc tier: neither modal, inline edit, nor sidebar
                // overlay is open, so dismiss the detail inspector instead.
                if state.audio_playback.is_active() {
                    state.audio_playback.clear();
                    effects.push(AppEffect::MediaAudioStop);
                }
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
            state.clipboard_handled_text =
                state.clipboard_preview.take().map(|preview| preview.text);
        }
        AppMessage::ClipboardProbeRequested => {
            if !state.clipboard_suggest_enabled {
                return effects;
            }
            state.clipboard_probe_seq += 1;
            effects.push(AppEffect::ProbeClipboard {
                seq: state.clipboard_probe_seq,
            });
        }
        AppMessage::ClipboardProbeReady { seq, result } => {
            if seq != state.clipboard_probe_seq {
                return effects;
            }
            let Ok(text) = result else {
                return effects;
            };
            // Defensive trim: the platform probe already trims, but core
            // state must never show whitespace-only suggestions.
            let text = text.trim().to_owned();
            if text.is_empty() || Some(&text) == state.clipboard_handled_text.as_ref() {
                return effects;
            }
            state.clipboard_preview = Some(ClipboardPreview {
                text,
                source_label: "Clipboard".to_owned(),
            });
        }
        AppMessage::SetClipboardSuggestEnabled(on) => {
            state.clipboard_suggest_enabled = on;
            if !on {
                state.clipboard_preview = None;
            }
            debug!(
                clipboard_suggest_enabled = on,
                "clipboard auto-detect toggled"
            );
            effects.push(AppEffect::StoreSaveClipboardSuggest { on });
        }
        AppMessage::SetTaskRemindersEnabled(on) => {
            state.task_reminders_enabled = on;
            debug!(task_reminders_enabled = on, "task due reminders toggled");
            effects.push(AppEffect::StoreSaveTaskReminders { on });
        }
        AppMessage::TaskReminderTick => {
            // Inert while the toggle is off (the shell only subscribes to
            // the timer while enabled; a racing tick still must never fire).
            let fired = fire_task_reminders(state, now_local());
            if fired.is_empty() {
                return effects;
            }
            show_info_toast(state, task_reminders_toast_text(&fired));
            for reminder in &fired {
                effects.push(AppEffect::NotifyTaskDue {
                    title: reminder.title.clone(),
                    due_label: reminder.due_label.clone(),
                });
            }
            debug!(fired = fired.len(), "task due reminders announced");
        }
        AppMessage::BeginHotkeyRebind(action) => {
            // Exactly one rebind capture may be live at a time: starting an
            // in-app rebind cancels a pending global rebind and vice versa.
            state.rebinding_global_hotkey = None;
            state.global_hotkey_rebind_feedback = None;
            state.rebinding_hotkey = Some(action);
            state.hotkey_rebind_feedback = None;
        }
        AppMessage::HotkeyCandidate { combo } => {
            let Some(action) = state.rebinding_hotkey else {
                return effects;
            };
            match combo.validate() {
                Err(reason) => {
                    // Reserved or modifier-less combos: stay in rebind mode
                    // and surface the rejection copy on the row.
                    state.hotkey_rebind_feedback = Some(reason);
                }
                Ok(()) => {
                    if let Some(other) = state.hotkey_bindings.find_conflict(&combo, action) {
                        state.hotkey_rebind_feedback = Some(format!(
                            "{} is already bound to {} — pick another combo.",
                            combo.label(),
                            other.label(),
                        ));
                    } else {
                        state.hotkey_bindings.set(action, combo);
                        state.rebinding_hotkey = None;
                        state.hotkey_rebind_feedback = None;
                        effects.push(AppEffect::StoreSaveHotkeys {
                            bindings: state.hotkey_bindings.encode(),
                        });
                    }
                }
            }
        }
        AppMessage::ResetHotkeyBindings => {
            state.hotkey_bindings = HotkeyBindings::default();
            state.rebinding_hotkey = None;
            state.hotkey_rebind_feedback = None;
            effects.push(AppEffect::StoreSaveHotkeys {
                bindings: state.hotkey_bindings.encode(),
            });
        }
        AppMessage::BeginGlobalHotkeyRebind(action) => {
            // Mutually exclusive with in-app rebind capture, same as the
            // in-app begin path mirrored above.
            state.rebinding_hotkey = None;
            state.hotkey_rebind_feedback = None;
            state.rebinding_global_hotkey = Some(action);
            state.global_hotkey_rebind_feedback = None;
        }
        AppMessage::CommitGlobalHotkeyRebind { combo } => {
            let Some(action) = state.rebinding_global_hotkey else {
                return effects;
            };
            match GlobalHotkeyBindings::validate_combo(&combo) {
                Err(reason) => {
                    // Not Super-led, Ctrl-bearing, bare, or reserved: stay
                    // in capture mode and show the rejection copy on the row.
                    state.global_hotkey_rebind_feedback = Some(reason);
                }
                Ok(()) => {
                    if let Some(other) = state.global_hotkey_bindings.find_conflict(&combo, action)
                    {
                        state.global_hotkey_rebind_feedback = Some(format!(
                            "{} is already bound to {} — pick another combo.",
                            combo.label(),
                            other.label(),
                        ));
                    } else {
                        state.global_hotkey_bindings.set(action, combo);
                        state.rebinding_global_hotkey = None;
                        state.global_hotkey_rebind_feedback = None;
                        effects.push(AppEffect::StoreSaveGlobalHotkeys {
                            bindings: state.global_hotkey_bindings.encode(),
                        });
                    }
                }
            }
        }
        AppMessage::CancelGlobalHotkeyRebind => {
            state.rebinding_global_hotkey = None;
            state.global_hotkey_rebind_feedback = None;
        }
        AppMessage::ResetGlobalHotkeyBindings => {
            state.global_hotkey_bindings = GlobalHotkeyBindings::default();
            state.rebinding_global_hotkey = None;
            state.global_hotkey_rebind_feedback = None;
            effects.push(AppEffect::StoreSaveGlobalHotkeys {
                bindings: state.global_hotkey_bindings.encode(),
            });
        }
        AppMessage::GlobalHotkeyStatusUpdated(status) => {
            state.global_hotkey_status = status;
        }
        AppMessage::OpenGlobalShortcutPortal => {
            effects.push(AppEffect::OpenGlobalShortcutPortal);
        }
        AppMessage::ApplyNiriGlobalHotkeys => {
            effects.push(AppEffect::ApplyNiriGlobalHotkeys {
                bindings: state.global_hotkey_bindings.encode(),
            });
        }
        AppMessage::NiriConfigApplied { applied, detail } => {
            state.global_hotkey_rebind_feedback = Some(match (applied, detail) {
                (true, Some(detail)) => detail,
                (true, None) => "Niri global hotkey block applied — backup saved.".to_owned(),
                (false, Some(detail)) => detail,
                (false, None) => "Applying the Niri global hotkey block failed.".to_owned(),
            });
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
            // Deleting the capture whose memo is playing (or loaded) must
            // release the inline player before its file reference disappears.
            if state.audio_playback.capture_id.as_deref() == Some(id.as_str()) {
                state.audio_playback.clear();
                effects.push(AppEffect::MediaAudioStop);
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
        AppMessage::TrashCapture(id) => {
            if state.sync_status.connected && !state.sync_status.capabilities.can_delete_capture {
                state.mcp_error = Some(
                    "Essential MCP v1.0 does not expose recording or note deletion.".to_owned(),
                );
                return effects;
            }
            let Some(capture) = state.captures.iter().find(|c| c.id == id).cloned() else {
                return effects;
            };
            // The capture's loaded memo must release the player before its
            // file reference leaves the active library.
            if state.audio_playback.capture_id.as_deref() == Some(id.as_str()) {
                state.audio_playback.clear();
                effects.push(AppEffect::MediaAudioStop);
            }
            state.captures.retain(|c| c.id != id);
            let trashed = Capture {
                deleted_at: Some(format_local_iso(now_local())),
                ..capture
            };
            state.trashed_captures.insert(0, trashed);
            if state.selected_capture.as_deref() == Some(id.as_str()) {
                state.selected_capture = None;
            }
            cancel_inline_edit(state);
            close_context_menu_for(state, &ContextMenuTarget::Capture(id.clone()));
            // Trash keeps collection memberships and related-link edges
            // intact so a restore re-presents them; linked tasks stay in
            // state.tasks but are hidden via [`task_hidden_by_trash`] until
            // the store reload (and restore) rewrite the active lists.
            record_change(
                state,
                "capture-trash",
                format!("Moved capture {id} to Trash"),
            );
            effects.push(AppEffect::StoreTrashCapture { capture_id: id });
            debug!("capture moved to trash");
        }
        AppMessage::RestoreCapture(id) => {
            let Some(pos) = state.trashed_captures.iter().position(|c| c.id == id) else {
                return effects;
            };
            let trashed = state.trashed_captures.remove(pos);
            let restored = Capture {
                deleted_at: None,
                ..trashed
            };
            state.captures.insert(0, restored);
            if state.trashed_captures.is_empty() {
                state.confirming_empty_trash = false;
            }
            close_context_menu_for(state, &ContextMenuTarget::Capture(id.clone()));
            record_change(state, "capture-restore", format!("Restored capture {id}"));
            effects.push(AppEffect::StoreRestoreCapture { capture_id: id });
            debug!("capture restored from trash");
        }
        AppMessage::PermanentlyDeleteCapture(id) => {
            if state.sync_status.connected && !state.sync_status.capabilities.can_delete_capture {
                state.mcp_error = Some(
                    "Essential MCP v1.0 does not expose recording or note deletion.".to_owned(),
                );
                return effects;
            }
            let known = state.captures.iter().any(|c| c.id == id)
                || state.trashed_captures.iter().any(|c| c.id == id);
            if !known {
                return effects;
            }
            if state.audio_playback.capture_id.as_deref() == Some(id.as_str()) {
                state.audio_playback.clear();
                effects.push(AppEffect::MediaAudioStop);
            }
            state.captures.retain(|c| c.id != id);
            state.trashed_captures.retain(|c| c.id != id);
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
            cancel_inline_edit(state);
            if state.trashed_captures.is_empty() {
                state.confirming_empty_trash = false;
            }
            close_context_menu_for(state, &ContextMenuTarget::Capture(id.clone()));
            record_change(state, "capture-purge", format!("Purged capture {id}"));
            effects.push(AppEffect::StorePermanentlyDeleteCapture { capture_id: id });
            debug!("capture permanently deleted");
        }
        AppMessage::RequestEmptyTrash => {
            if state.trashed_captures.is_empty() {
                return effects;
            }
            state.confirming_empty_trash = true;
            debug!("empty-trash confirmation requested");
        }
        AppMessage::ConfirmEmptyTrash => {
            if !state.confirming_empty_trash {
                return effects;
            }
            state.confirming_empty_trash = false;
            state.trashed_captures.clear();
            cancel_inline_edit(state);
            state.context_menu = None;
            record_change(state, "trash-empty", "Emptied the Trash".to_owned());
            effects.push(AppEffect::StoreEmptyTrash);
            debug!("trash emptied");
        }
        AppMessage::CancelEmptyTrash => {
            state.confirming_empty_trash = false;
        }
        AppMessage::StartEditCapture(id) => {
            let Some(capture) = state.captures.iter().find(|c| c.id == id) else {
                return effects;
            };
            let title = capture.title.clone();
            let body = capture.body.clone();
            let kind = capture.kind;
            // Opening inline edit from the right-click context menu must also
            // open the detail inspector for that capture (and stop any audio
            // playing for a previously inspected capture).
            if state.audio_playback.is_active()
                && state.audio_playback.capture_id.as_deref() != Some(id.as_str())
            {
                state.audio_playback.clear();
                effects.push(AppEffect::MediaAudioStop);
            }
            state.selected_capture = Some(id.clone());
            state.editing_capture_id = Some(id.clone());
            state.edit_title_draft = title;
            state.edit_body_draft = body;
            state.context_menu = None;
            debug!("inline capture edit started");
            if state.sync_status.connected && matches!(kind, CaptureKind::Voice | CaptureKind::Note)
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
        AppMessage::EditTitleChanged(title) => {
            if state.editing_capture_id.is_some() {
                state.edit_title_draft = title;
            }
        }
        AppMessage::EditBodyChanged(body) => {
            if state.editing_capture_id.is_some() {
                state.edit_body_draft = body;
            }
        }
        AppMessage::SaveCaptureEdit => {
            let Some(id) = state.editing_capture_id.clone() else {
                return effects;
            };
            let title = state.edit_title_draft.trim().to_owned();
            let body = state.edit_body_draft.clone();
            let edited = if let Some(capture) = state.captures.iter_mut().find(|c| c.id == id) {
                // An empty title draft keeps the stored title honest.
                if !title.is_empty() {
                    capture.title = title.clone();
                }
                capture.body = body.clone();
                true
            } else {
                false
            };
            if edited {
                record_change(state, "capture-edit", format!("Edited capture {id}"));
                effects.push(AppEffect::StoreUpdateCaptureContent {
                    capture_id: id,
                    title,
                    body,
                });
            }
            cancel_inline_edit(state);
            debug!("inline capture edit saved");
        }
        AppMessage::CancelCaptureEdit => {
            cancel_inline_edit(state);
        }
        AppMessage::CursorMoved { x, y } => {
            state.cursor_position = (x, y);
        }
        AppMessage::OpenContextMenu(target) => {
            if !context_menu_target_present(state, &target) {
                return effects;
            }
            state.context_menu = Some(ContextMenuState {
                target,
                anchor: state.cursor_position,
                share_expanded: false,
            });
            debug!("context menu opened");
        }
        AppMessage::ToggleContextShareSubmenu => {
            if let Some(menu) = state.context_menu.as_mut() {
                menu.share_expanded = !menu.share_expanded;
            }
        }
        AppMessage::CloseContextMenu => {
            state.context_menu = None;
        }
        AppMessage::CopyCaptureAs { capture_id, format } => {
            let found = state
                .captures
                .iter()
                .chain(state.trashed_captures.iter())
                .find(|c| c.id == capture_id)
                .cloned();
            let Some(capture) = found else {
                return effects;
            };
            let text = format_capture_share_text(&capture, format);
            state.context_menu = None;
            state.status = format!("Copied '{}' as {}", capture.title, format.label());
            debug!(
                chars = text.chars().count(),
                share_format = format.label(),
                "capture share text formatted (clipboard write runs in the UI shell)"
            );
        }
        AppMessage::CopyCollectionAs {
            collection_id,
            format,
        } => {
            let collection = state
                .collections
                .iter()
                .find(|c| c.id == collection_id)
                .cloned();
            let Some(collection) = collection else {
                return effects;
            };
            let members: Vec<Capture> = captures_in_collection(state, &collection_id)
                .into_iter()
                .cloned()
                .collect();
            let text = format_collection_share_text(&collection, &members, format);
            state.context_menu = None;
            state.status = format!("Copied '{}' as {}", collection.name, format.label());
            debug!(
                chars = text.chars().count(),
                share_format = format.label(),
                "collection share text formatted (clipboard write runs in the UI shell)"
            );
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
        AppMessage::DeleteEvent(id) => {
            if state.sync_status.connected {
                state.mcp_error = Some(
                    "Event deletion while connected uses the Essential MCP event scopes."
                        .to_owned(),
                );
                return effects;
            }
            if !state.events.iter().any(|e| e.id == id) {
                return effects;
            }
            state.events.retain(|e| e.id != id);
            record_change(state, "event-delete", format!("Deleted event {id}"));
            effects.push(AppEffect::StoreDeleteEvent { event_id: id });
            debug!("event deleted");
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
            state.clipboard_handled_text = None;
            state.clipboard_probe_seq = 0;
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
                state.clipboard_suggest_enabled = true;
                state.task_reminders_enabled = false;
                state.task_reminders_fired.clear();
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
            state.trashed_captures.clear();
            state.confirming_empty_trash = false;
            cancel_inline_edit(state);
            state.context_menu = None;
            state.toast = None;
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
                state.trashed_captures = data.trashed_captures;
                state.clipboard_preview = data.clipboard_preview;
                state.theme = data.theme;
                state.extra_dark_preferred = data.extra_dark_preferred;
                state.sidebar_mode = data.sidebar_mode;
                state.reduced_motion = data.reduced_motion;
                state.clipboard_suggest_enabled = data.clipboard_suggest_enabled;
                state.task_reminders_enabled = data.task_reminders_enabled;
                state.hotkey_bindings = data.hotkeys;
                state.global_hotkey_bindings = data.global_hotkeys;
                state.ai_config = data.ai_config;
                state.managed_ai = data.managed_ai;
                refresh_custom_gguf_kinds(state);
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
                if state.trashed_captures.is_empty() {
                    state.confirming_empty_trash = false;
                }
                if let Some(editing) = state.editing_capture_id.clone()
                    && !state.captures.iter().any(|c| c.id == editing)
                {
                    cancel_inline_edit(state);
                }
                if let Some(menu) = state.context_menu.clone()
                    && !context_menu_target_present(state, &menu.target)
                {
                    state.context_menu = None;
                }
                state.load_state = ViewLoadState::Ready;
                // Boot-time peer-sync probe (once): with >= 1 paired
                // device the LAN listener auto-starts on the info reply.
                if !state.peer_sync.loaded && !state.peer_sync.loading {
                    state.peer_sync.loading = true;
                    effects.push(AppEffect::StoreLoadPeerSyncInfo);
                }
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
            let id = new_local_id();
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
                tags: Vec::new(),
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: format_created_label(now, now),
                created_at: Some(format_local_iso(now)),
                deleted_at: None,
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
                managed: Box::new(state.managed_ai.clone()),
            });
            debug!("voice recording stopped: capture queued for AI");
        }
        AppMessage::AudioTogglePlay { capture_id, path } => {
            if state.audio_playback.playing {
                state.audio_playback.playing = false;
                effects.push(AppEffect::MediaAudioPause);
                debug!("voice memo playback paused");
            } else if state.audio_playback.path.as_deref() == Some(path.as_str()) {
                // The same memo is already loaded: resume from position.
                state.audio_playback.playing = true;
                effects.push(AppEffect::MediaAudioResume);
                debug!("voice memo playback resumed");
            } else {
                // Different memo (or first play): replace the active player.
                if state.audio_playback.is_active() {
                    effects.push(AppEffect::MediaAudioStop);
                }
                state.audio_playback.clear();
                state.audio_playback.capture_id = Some(capture_id);
                state.audio_playback.path = Some(path.clone());
                state.audio_playback.playing = true;
                effects.push(AppEffect::MediaAudioPlay { path });
                debug!("voice memo playback started");
            }
        }
        AppMessage::AudioSeek { fraction } => {
            if state.audio_playback.is_active() {
                let fraction = fraction.clamp(0.0, 1.0);
                state.audio_playback.position_ms =
                    (fraction * state.audio_playback.duration_ms as f32) as u64;
                effects.push(AppEffect::MediaAudioSeek { fraction });
            }
        }
        AppMessage::AudioStop => {
            if state.audio_playback.is_active() {
                state.audio_playback.clear();
                effects.push(AppEffect::MediaAudioStop);
                debug!("voice memo playback stopped");
            }
        }
        AppMessage::OpenImageLightbox {
            path,
            title,
            caption,
        } => {
            // Presentation-only: raising the lightbox queues no sync change.
            state.image_lightbox = Some(ImageLightboxState {
                path,
                title,
                caption,
            });
            debug!("image lightbox opened");
        }
        AppMessage::CloseImageLightbox => {
            state.image_lightbox = None;
        }
        AppMessage::AudioPlaybackReady(result) => match result {
            Ok(duration_ms) => {
                state.audio_playback.duration_ms = duration_ms;
                state.audio_playback.playing = true;
            }
            Err(reason) => {
                state.audio_playback.clear();
                state.status = format!("Voice memo playback failed: {reason}");
                debug!("voice memo playback failed");
            }
        },
        AppMessage::QuickCaptureSubmit => {
            let title = state.quick_capture.title.trim().to_owned();
            let note = state.quick_capture.body.trim().to_owned();
            let attached = state.quick_capture.attached_image.clone();
            if title.is_empty() && note.is_empty() && attached.is_none() {
                return effects;
            }
            let now = now_local();
            let id = new_local_id();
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
                tags: Vec::new(),
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: format_created_label(now, now),
                created_at: Some(format_local_iso(now)),
                deleted_at: None,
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
                managed: Box::new(state.managed_ai.clone()),
            });
            debug!("quick capture submitted: capture queued for AI");
        }
        AppMessage::AiCaptureProcessed(processed) => {
            let processed = *processed;
            // Rank auto-links before taking the mutable borrow of captures.
            let auto_related =
                auto_related_captures(&state.captures, &processed.capture_id, &processed.tags);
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
            // A fallback pass carries no tags: keep whatever the capture had.
            if !processed.tags.is_empty() {
                capture.tags = processed.tags;
            }
            // Merge (never duplicate) the top-ranked shared-tag captures into
            // the related list; the store persists it as capture_relations.
            for related_id in auto_related {
                if !capture.related_ids.contains(&related_id) {
                    capture.related_ids.push(related_id);
                }
            }
            effects.push(AppEffect::StoreSaveCapture {
                capture: Box::new(capture.clone()),
            });
            // Auto-push extracted todos to Essential MCP only while a live
            // connection with write capability exists.
            let push_todos =
                state.sync_status.connected && state.sync_status.capabilities.can_write_todos;
            for extracted in processed.extracted_tasks {
                let task_id = new_local_id();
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
        AppMessage::AiManagedConfigChanged(config) => {
            state.managed_ai = *config;
            // Freshly persisted values supersede any half-typed draft text.
            state.ai_path_drafts.clear();
            persist_managed_ai_config(state, &mut effects);
        }
        AppMessage::AiCustomPathDraftEdited { field, value } => {
            // Per-keystroke draft buffering: keep the raw text verbatim (so
            // paths containing spaces stay typeable) and emit zero effects —
            // no SQLite write and no disk probe until an explicit apply.
            state.ai_path_drafts.insert(field, value);
        }
        AppMessage::AiCustomPathDraftApplied(field) => {
            if let Some(draft) = state.ai_path_drafts.remove(&field) {
                commit_custom_path_draft(state, field, &draft);
                persist_committed_path_drafts(state, &[field], &mut effects);
            }
        }
        AppMessage::AiCustomPathDraftsApplied => {
            let drafts: Vec<(AiCustomPathField, String)> =
                std::mem::take(&mut state.ai_path_drafts)
                    .into_iter()
                    .collect();
            if !drafts.is_empty() {
                let fields: Vec<AiCustomPathField> =
                    drafts.iter().map(|(field, _)| *field).collect();
                for (field, draft) in drafts {
                    commit_custom_path_draft(state, field, &draft);
                }
                persist_committed_path_drafts(state, &fields, &mut effects);
            }
        }
        AppMessage::AiRefreshManagedStatus => {
            effects.push(AppEffect::AiRefreshManagedStatus {
                config: Box::new(state.managed_ai.clone()),
            });
        }
        AppMessage::AiManagedStatusLoaded(status) => {
            state.managed_ai_status = Some(*status);
        }
        AppMessage::AiDownloadPresetRequested(preset) => {
            state.ai_managed_error = None;
            state.ai_download_active = Some((preset.label().to_owned(), 0.0));
            debug!(preset = preset.id(), "managed package download requested");
            effects.push(AppEffect::AiDownloadPreset {
                preset,
                custom_llama_bin: state.managed_ai.custom_llama_bin.clone(),
                custom_whisper_bin: state.managed_ai.custom_whisper_bin.clone(),
            });
        }
        AppMessage::AiCancelDownloadRequested => {
            effects.push(AppEffect::AiCancelDownload);
        }
        AppMessage::AiDeletePresetRequested(preset) => {
            state.ai_managed_error = None;
            state.ai_download_active = Some((format!("Deleting {}", preset.label()), 1.0));
            debug!(preset = preset.id(), "managed preset delete requested");
            effects.push(AppEffect::AiDeletePreset { preset });
        }
        AppMessage::AiDownloadCompleted(result) => {
            state.ai_download_active = None;
            match result {
                Ok(()) => {
                    effects.push(AppEffect::AiRefreshManagedStatus {
                        config: Box::new(state.managed_ai.clone()),
                    });
                }
                Err(err) => {
                    state.ai_managed_error = Some(err);
                }
            }
        }
        AppMessage::AiStartManagedRequested => {
            state.ai_managed_error = None;
            effects.push(AppEffect::AiStartManaged {
                managed: Box::new(state.managed_ai.clone()),
                base: Box::new(state.ai_config.clone()),
            });
        }
        AppMessage::AiStopManagedRequested => {
            effects.push(AppEffect::AiStopManaged {
                config: Box::new(state.managed_ai.clone()),
            });
        }
        AppMessage::ToggleAiAdvancedExpanded => {
            // View-only disclosure: flipping it must never touch the managed
            // configuration or dispatch an effect.
            state.ai_advanced_expanded = !state.ai_advanced_expanded;
        }
        AppMessage::ExportBackupRequested => {
            // Single-flight: a second click while an export is in flight is
            // ignored instead of racing two writers into the exports dir.
            if state.export_in_progress {
                debug!("backup export already in flight; ignoring duplicate request");
                return effects;
            }
            state.export_in_progress = true;
            state.last_export_result = None;
            debug!("workspace backup export requested");
            effects.push(AppEffect::StoreExportBackup {
                exports_root: None,
                include_media: state.backup_include_media,
            });
        }
        AppMessage::BackupIncludeMediaToggled(on) => {
            state.backup_include_media = on;
        }
        AppMessage::ExportBackupFinished(result) => {
            state.export_in_progress = false;
            match result {
                Ok(outcome) => {
                    state.status = format!(
                        "Workspace backup exported to {} · media {}/{} files",
                        outcome.folder, outcome.media_exported, outcome.media_referenced
                    );
                    debug!(folder = %outcome.folder, "workspace backup export finished");
                    show_info_toast(state, format!("Backup exported to {}", outcome.folder));
                    state.last_export_result = Some(Ok(outcome));
                }
                Err(err) => {
                    show_error_toast(state, format!("Backup export failed: {err}"));
                    state.last_export_result = Some(Err(err));
                    debug!("workspace backup export failed");
                }
            }
        }
        AppMessage::BackupImportPathChanged(path) => {
            state.backup_import_path = path;
        }
        AppMessage::ImportBackupRequested => {
            // Single-flight and path-gated: an empty draft never fires.
            if state.import_in_progress {
                debug!("backup import already in flight; ignoring duplicate request");
                return effects;
            }
            let path = state.backup_import_path.trim().to_owned();
            if path.is_empty() {
                return effects;
            }
            state.import_in_progress = true;
            state.last_import_result = None;
            debug!("workspace backup import requested");
            effects.push(AppEffect::StoreImportBackup { path });
        }
        AppMessage::ImportBackupFinished(result) => {
            state.import_in_progress = false;
            match result {
                Ok(outcome) => {
                    state.status = outcome.summary_line();
                    debug!("workspace backup import finished");
                    show_info_toast(state, outcome.summary_line());
                    state.last_import_result = Some(Ok(outcome));
                    // Merged rows must show immediately.
                    effects.push(AppEffect::StoreReloadWorkspace);
                }
                Err(err) => {
                    show_error_toast(state, format!("Backup import failed: {err}"));
                    state.last_import_result = Some(Err(err));
                    debug!("workspace backup import failed");
                }
            }
        }
        // -- Phase B4a / D11: peer sync (separate from MCP sync_status) -----
        AppMessage::PeerSyncInfoRequested => {
            if !state.peer_sync.loading {
                state.peer_sync.loading = true;
                effects.push(AppEffect::StoreLoadPeerSyncInfo);
            }
        }
        AppMessage::PeerSyncInfoLoaded(result) => {
            state.peer_sync.loading = false;
            match result {
                Ok(info) => {
                    state.peer_sync.loaded = true;
                    state.peer_sync.device_id = info.device_id;
                    state.peer_sync.fingerprint = info.fingerprint;
                    state.peer_sync.pairing_code = info.pairing_code;
                    state.peer_sync.pairing_code_copied = false;
                    state.peer_sync.paired_devices = info.paired_devices;
                    state.peer_sync.sealed_event_count = info.sealed_event_count;
                    state.peer_sync.node_id = info.node_id;
                    state.peer_sync.pairing_qr_svg = info.pairing_qr_svg;
                    state.peer_sync.lan_firewall = info.lan_firewall;
                    state.peer_sync.sync_images = info.sync_images;
                    state.peer_sync.sync_audio = info.sync_audio;
                    state.peer_sync.allow_relay = info.allow_relay;
                    // Auto-listen: paired devices exist, or the Peer Sync tab
                    // is open (pairing QR scan needs a listener) — start it
                    // unless the user paused it. Toggling OFF pauses via the
                    // flag, so it survives later info refreshes.
                    if !state.peer_sync.paired_devices.is_empty()
                        || state.settings_tab == Some(SettingsTab::PeerSync)
                    {
                        auto_start_lan_listen(state, &mut effects);
                    }
                    if !state.peer_sync.lan_firewall_applying {
                        state.peer_sync.lan_firewall_copied = false;
                    }
                    state.peer_sync.status = domain::peer_sync_status_line(
                        state.peer_sync.paired_devices.len(),
                        state.peer_sync.sealed_event_count,
                    );
                    state.peer_sync.error = None;
                }
                Err(err) => {
                    state.peer_sync.error = Some(err);
                }
            }
        }
        AppMessage::PeerSyncCopyCodeRequested => {
            if state.peer_sync.pairing_code.is_empty() {
                state.peer_sync.error = Some("Pairing code is not loaded yet.".to_owned());
            } else {
                // The clipboard write itself runs in the UI shell
                // (`crate::ui::update_app` intercepts this message).
                state.peer_sync.pairing_code_copied = true;
                state.peer_sync.error = None;
                state.peer_sync.status =
                    "Pairing code copied — share it only with a device you trust.".to_owned();
            }
        }
        AppMessage::PeerSyncPasteDraftChanged(draft) => {
            // Editing the draft invalidates any vault-conflict choice
            // made against the previous code.
            if draft != state.peer_sync.paste_draft {
                state.peer_sync.vault_conflict = None;
                state.peer_sync.vault_erase_armed = false;
            }
            state.peer_sync.paste_draft = draft;
        }
        AppMessage::PeerSyncPairRequested => {
            let code = state.peer_sync.paste_draft.trim().to_owned();
            if code.is_empty() {
                state.peer_sync.error =
                    Some("Paste a pairing code starting with ESSA: first.".to_owned());
                return effects;
            }
            if state.peer_sync.pairing_in_progress {
                return effects;
            }
            state.peer_sync.pairing_in_progress = true;
            state.peer_sync.error = None;
            state.peer_sync.vault_notice = None;
            state.peer_sync.vault_conflict = None;
            state.peer_sync.vault_erase_armed = false;
            effects.push(AppEffect::StorePairFromCode { code });
        }
        AppMessage::PeerSyncPairFinished(result) => {
            state.peer_sync.pairing_in_progress = false;
            match result {
                Ok(outcome) => {
                    let summary = outcome.device;
                    if outcome.vault_adopted {
                        state.peer_sync.vault_notice = Some(
                            "This device had no local user data yet, so it adopted the paired device's vault."
                                .to_owned(),
                        );
                    }
                    let status = domain::peer_sync_status_line(
                        state
                            .peer_sync
                            .paired_devices
                            .iter()
                            .filter(|d| d.device_id != summary.device_id)
                            .count()
                            + 1,
                        state.peer_sync.sealed_event_count,
                    );
                    if let Some(existing) = state
                        .peer_sync
                        .paired_devices
                        .iter_mut()
                        .find(|d| d.device_id == summary.device_id)
                    {
                        *existing = summary;
                    } else {
                        state.peer_sync.paired_devices.push(summary);
                    }
                    state.peer_sync.paste_draft = String::new();
                    state.peer_sync.error = None;
                    state.peer_sync.vault_conflict = None;
                    state.peer_sync.vault_erase_armed = false;
                    state.peer_sync.loaded = true;
                    state.peer_sync.status = status;
                    // Refresh counts/identity from the store.
                    state.peer_sync.loading = true;
                    effects.push(AppEffect::StoreLoadPeerSyncInfo);
                }
                Err(err) => {
                    state.peer_sync.error = Some(err);
                }
            }
        }
        // -- ADR-0090 vault conflict resolution ----------------------------
        AppMessage::PeerSyncVaultConflictDetected(conflict) => {
            state.peer_sync.pairing_in_progress = false;
            state.peer_sync.vault_conflict = Some(conflict);
            state.peer_sync.vault_erase_armed = false;
            state.peer_sync.vault_resolving = false;
            state.peer_sync.error = None;
            state.peer_sync.status =
                "This device's vault differs from the paired device's — choose how to resolve."
                    .to_owned();
        }
        AppMessage::PeerSyncVaultMergeRequested => {
            if state.peer_sync.vault_conflict.is_none() || state.peer_sync.vault_resolving {
                return effects;
            }
            let code = state.peer_sync.paste_draft.trim().to_owned();
            if code.is_empty() {
                state.peer_sync.error =
                    Some("Paste the pairing code again to merge vaults.".to_owned());
                return effects;
            }
            state.peer_sync.vault_resolving = true;
            state.peer_sync.error = None;
            state.peer_sync.status = "Merging vaults — re-sealing this device's log…".to_owned();
            effects.push(AppEffect::StoreMergeAndPairFromCode { code });
        }
        AppMessage::PeerSyncVaultEraseRequested => {
            if state.peer_sync.vault_conflict.is_none() || state.peer_sync.vault_resolving {
                return effects;
            }
            // Two-step arm: the first click only raises the warning.
            if !state.peer_sync.vault_erase_armed {
                state.peer_sync.vault_erase_armed = true;
                return effects;
            }
            let code = state.peer_sync.paste_draft.trim().to_owned();
            if code.is_empty() {
                state.peer_sync.error =
                    Some("Paste the pairing code again to erase and pair.".to_owned());
                state.peer_sync.vault_erase_armed = false;
                return effects;
            }
            state.peer_sync.vault_resolving = true;
            state.peer_sync.error = None;
            state.peer_sync.status = "Erasing this desktop and pairing…".to_owned();
            effects.push(AppEffect::StoreEraseAndPairFromCode { code });
        }
        AppMessage::PeerSyncVaultConflictCancelled => {
            if state.peer_sync.vault_resolving {
                return effects;
            }
            state.peer_sync.vault_conflict = None;
            state.peer_sync.vault_erase_armed = false;
            state.peer_sync.status = domain::peer_sync_status_line(
                state.peer_sync.paired_devices.len(),
                state.peer_sync.sealed_event_count,
            );
        }
        AppMessage::PeerSyncVaultResolveFinished(result) => {
            state.peer_sync.vault_resolving = false;
            match result {
                Ok(outcome) => {
                    let summary = outcome.device;
                    state.peer_sync.vault_notice = Some(if outcome.erased {
                        "This desktop's local workspace was erased and the paired device's vault was adopted."
                            .to_owned()
                    } else {
                        "This desktop's sync log was re-sealed under the paired device's vault — all local records were kept."
                            .to_owned()
                    });
                    let status = domain::peer_sync_status_line(
                        state
                            .peer_sync
                            .paired_devices
                            .iter()
                            .filter(|d| d.device_id != summary.device_id)
                            .count()
                            + 1,
                        state.peer_sync.sealed_event_count,
                    );
                    if let Some(existing) = state
                        .peer_sync
                        .paired_devices
                        .iter_mut()
                        .find(|d| d.device_id == summary.device_id)
                    {
                        *existing = summary;
                    } else {
                        state.peer_sync.paired_devices.push(summary);
                    }
                    state.peer_sync.paste_draft = String::new();
                    state.peer_sync.error = None;
                    state.peer_sync.vault_conflict = None;
                    state.peer_sync.vault_erase_armed = false;
                    state.peer_sync.loaded = true;
                    state.peer_sync.status = status;
                    // Erase emptied the workspace and merge swapped the
                    // vault identity: reload both from the store.
                    state.peer_sync.loading = true;
                    effects.push(AppEffect::StoreReloadWorkspace);
                    effects.push(AppEffect::StoreLoadPeerSyncInfo);
                }
                Err(err) => {
                    // The conflict stays up (merge aborts untouched);
                    // a failed erase must be re-armed before retrying.
                    state.peer_sync.vault_erase_armed = false;
                    state.peer_sync.error = Some(err);
                }
            }
        }
        AppMessage::PeerSyncUnpairRequested(device_id) => {
            if state.peer_sync.unpairing_device_id.is_some() {
                return effects;
            }
            state.peer_sync.unpairing_device_id = Some(device_id.clone());
            state.peer_sync.error = None;
            effects.push(AppEffect::StoreUnpairDevice { device_id });
        }
        AppMessage::PeerSyncUnpairFinished(result) => match result {
            Ok(device_id) => {
                state
                    .peer_sync
                    .paired_devices
                    .retain(|d| d.device_id != device_id);
                state.peer_sync.unpairing_device_id = None;
                state.peer_sync.error = None;
                state.peer_sync.status = domain::peer_sync_status_line(
                    state.peer_sync.paired_devices.len(),
                    state.peer_sync.sealed_event_count,
                );
                state.peer_sync.loading = true;
                effects.push(AppEffect::StoreLoadPeerSyncInfo);
            }
            Err(err) => {
                state.peer_sync.unpairing_device_id = None;
                state.peer_sync.error = Some(err);
            }
        },
        AppMessage::PeerSyncSyncNowRequested => {
            if state.peer_sync.syncing {
                return effects;
            }
            state.peer_sync.syncing = true;
            state.peer_sync.error = None;
            state.peer_sync.status = "Syncing with paired devices…".to_owned();
            effects.push(AppEffect::StoreSyncPeersNow);
        }
        AppMessage::PeerSyncSyncFinished(result) => {
            state.peer_sync.syncing = false;
            match result {
                Ok(outcome) => {
                    state.peer_sync.error = None;
                    state.peer_sync.status = outcome.summary.clone();
                    state.peer_sync.last_sync = Some(PeerSyncLastSync {
                        summary: outcome.summary.clone(),
                        applied: outcome.applied,
                        sent: outcome.events_sent,
                        blobs_sent: outcome.blobs_sent,
                        blobs_received: outcome.blobs_received,
                        at: outcome.at.clone(),
                    });
                    if outcome.workspace_changed {
                        // Inbound events/blobs landed: reload the workspace
                        // so captures reflect peer writes, then refresh the
                        // peer panel counts.
                        effects.push(AppEffect::StoreReloadWorkspace);
                        effects.push(AppEffect::StoreLoadPeerSyncInfo);
                    }
                }
                Err(err) => {
                    // Sync failures are pinned error toasts (visible on any
                    // tab) on top of the panel-local error copy. Silent
                    // auto-sync failures never reach this arm.
                    show_error_toast(state, format!("Sync failed: {err}"));
                    state.peer_sync.error = Some(err);
                }
            }
        }
        AppMessage::PeerSyncListenToggleRequested => {
            if state.peer_sync.lan_listen_pending {
                return effects;
            }
            state.peer_sync.lan_listen_pending = true;
            let on = !state.peer_sync.lan_listening;
            // Toggling OFF pauses auto-listen until toggled back on.
            state.peer_sync.lan_paused_by_user = !on;
            effects.push(AppEffect::StoreSetLanListening { on });
        }
        AppMessage::PeerSyncListenFinished(result) => {
            state.peer_sync.lan_listen_pending = false;
            match result {
                Ok(on) => {
                    state.peer_sync.lan_listening = on;
                    state.peer_sync.error = None;
                    state.peer_sync.status = if on {
                        "Listening on LAN for a peer — toggle off to stop.".to_owned()
                    } else {
                        domain::peer_sync_status_line(
                            state.peer_sync.paired_devices.len(),
                            state.peer_sync.sealed_event_count,
                        )
                    };
                }
                Err(err) => {
                    state.peer_sync.error = Some(err);
                }
            }
        }
        AppMessage::PeerSyncListenSessionFinished(result) => {
            // The listener stays up across sessions (auto-listen): a
            // finished session never flips `lan_listening` off — only
            // the user's toggle (or app exit) stops it.
            state.peer_sync.lan_listen_pending = false;
            match result {
                Ok(outcome) => {
                    state.peer_sync.error = None;
                    state.peer_sync.status = outcome.summary.clone();
                    state.peer_sync.last_sync = Some(PeerSyncLastSync {
                        summary: outcome.summary.clone(),
                        applied: outcome.applied,
                        sent: outcome.events_sent,
                        blobs_sent: outcome.blobs_sent,
                        blobs_received: outcome.blobs_received,
                        at: outcome.at.clone(),
                    });
                    if outcome.workspace_changed {
                        effects.push(AppEffect::StoreReloadWorkspace);
                        effects.push(AppEffect::StoreLoadPeerSyncInfo);
                    }
                }
                Err(err) => {
                    state.peer_sync.error = Some(err);
                }
            }
        }
        AppMessage::PeerSyncPairRequestReceived(request) => {
            // Vault-authenticated by the transport before this point;
            // a second concurrent request never displaces the first.
            if state.peer_sync.pending_pair_request.is_none() {
                state.peer_sync.pending_pair_request = Some(request);
                state.peer_sync.error = None;
            }
        }
        AppMessage::PeerSyncPairRequestRespond { accepted } => {
            if state.peer_sync.pending_pair_request.take().is_none() {
                return effects;
            }
            state.peer_sync.status = if accepted {
                "Pairing accepted — waiting for the device to sync…".to_owned()
            } else {
                domain::peer_sync_status_line(
                    state.peer_sync.paired_devices.len(),
                    state.peer_sync.sealed_event_count,
                )
            };
            effects.push(AppEffect::StoreRespondPairRequest { accepted });
        }
        AppMessage::PeerSyncPairRequestAccepted(device) => {
            let device_id = device.device_id.clone();
            if let Some(existing) = state
                .peer_sync
                .paired_devices
                .iter_mut()
                .find(|row| row.device_id == device_id)
            {
                *existing = device;
            } else {
                state.peer_sync.paired_devices.push(device);
            }
            if state
                .peer_sync
                .pending_pair_request
                .as_ref()
                .is_some_and(|pending| pending.device_id == device_id)
            {
                state.peer_sync.pending_pair_request = None;
            }
            state.peer_sync.loaded = true;
            state.peer_sync.error = None;
            state.peer_sync.status = domain::peer_sync_status_line(
                state.peer_sync.paired_devices.len(),
                state.peer_sync.sealed_event_count,
            );
            // Authoritative counts/identity refresh from the store.
            state.peer_sync.loading = true;
            effects.push(AppEffect::StoreLoadPeerSyncInfo);
        }
        AppMessage::PeerSyncPairRequestCleared(device_id) => {
            if state
                .peer_sync
                .pending_pair_request
                .as_ref()
                .is_some_and(|pending| pending.device_id == device_id)
            {
                state.peer_sync.pending_pair_request = None;
            }
        }
        AppMessage::PeerSyncSyncImagesToggled(on) => {
            state.peer_sync.sync_images = on;
            effects.push(AppEffect::StoreSaveSyncPrefs {
                sync_images: on,
                sync_audio: state.peer_sync.sync_audio,
                allow_relay: state.peer_sync.allow_relay,
            });
        }
        AppMessage::PeerSyncSyncAudioToggled(on) => {
            state.peer_sync.sync_audio = on;
            effects.push(AppEffect::StoreSaveSyncPrefs {
                sync_images: state.peer_sync.sync_images,
                sync_audio: on,
                allow_relay: state.peer_sync.allow_relay,
            });
        }
        AppMessage::PeerSyncAllowRelayToggled(on) => {
            let changed = state.peer_sync.allow_relay != on;
            state.peer_sync.allow_relay = on;
            effects.push(AppEffect::StoreSaveSyncPrefs {
                sync_images: state.peer_sync.sync_images,
                sync_audio: state.peer_sync.sync_audio,
                allow_relay: on,
            });
            // The relay preset is bound at endpoint-bind time, so a live
            // listener must restart to pick the new `Minimal`/`N0`
            // endpoint up. Store effects chain in emission order: save,
            // then stop, then start (the `Ok(true)` reply re-arms the
            // shell's LAN await). A pending (not yet listening) start
            // binds after this save in the same chain order only when
            // it was already queued ahead — restart only when live.
            if changed && state.peer_sync.lan_listening {
                state.peer_sync.lan_listen_pending = true;
                effects.push(AppEffect::StoreSetLanListening { on: false });
                effects.push(AppEffect::StoreSetLanListening { on: true });
            }
        }
        AppMessage::PeerSyncSyncPrefsSaved(result) => match result {
            Ok((sync_images, sync_audio, allow_relay)) => {
                state.peer_sync.sync_images = sync_images;
                state.peer_sync.sync_audio = sync_audio;
                state.peer_sync.allow_relay = allow_relay;
            }
            Err(err) => {
                state.peer_sync.error = Some(err);
                // Reload to the persisted truth (optimistic flips revert).
                state.peer_sync.loading = true;
                effects.push(AppEffect::StoreLoadPeerSyncInfo);
            }
        },
        AppMessage::PeerSyncAutoSyncFinished(result) => {
            // Silent debounced auto-sync: success records last_sync and
            // reloads on inbound change; failure (phone offline) never
            // raises an error banner or touches the visible status.
            if let Ok(outcome) = result {
                state.peer_sync.last_sync = Some(PeerSyncLastSync {
                    summary: outcome.summary.clone(),
                    applied: outcome.applied,
                    sent: outcome.events_sent,
                    blobs_sent: outcome.blobs_sent,
                    blobs_received: outcome.blobs_received,
                    at: outcome.at.clone(),
                });
                if outcome.workspace_changed {
                    effects.push(AppEffect::StoreReloadWorkspace);
                    effects.push(AppEffect::StoreLoadPeerSyncInfo);
                }
            }
        }
        AppMessage::PeerSyncDismissError => {
            state.peer_sync.error = None;
        }
        AppMessage::PeerSyncApplyLanFirewallRequested => {
            if state.peer_sync.lan_firewall_applying {
                return effects;
            }
            let probe = &state.peer_sync.lan_firewall;
            if !probe.can_apply() {
                let reason = if !probe.kind.is_supported() {
                    "No supported Linux firewall (UFW or firewalld) was detected on this system."
                } else if probe.lan_cidr.is_none() {
                    "No private LAN subnet was detected, so there is no firewall rule to apply."
                } else {
                    "The firewall command preview is not available yet."
                };
                state.peer_sync.error = Some(reason.to_owned());
                state.peer_sync.lan_firewall_feedback = None;
                return effects;
            }
            let Some(lan_cidr) = probe.lan_cidr.clone() else {
                return effects;
            };
            let kind = probe.kind;
            state.peer_sync.lan_firewall_applying = true;
            state.peer_sync.lan_firewall_copied = false;
            state.peer_sync.lan_firewall_feedback = None;
            state.peer_sync.error = None;
            state.peer_sync.status =
                "Applying the LAN firewall rule — approve the system prompt…".to_owned();
            effects.push(AppEffect::StoreApplyLanFirewall { kind, lan_cidr });
        }
        AppMessage::PeerSyncApplyLanFirewallFinished(result) => {
            state.peer_sync.lan_firewall_applying = false;
            match result {
                Ok(summary) => {
                    state.peer_sync.error = None;
                    state.peer_sync.lan_firewall_feedback = Some(summary.clone());
                    state.peer_sync.status = summary;
                }
                Err(err) => {
                    state.peer_sync.lan_firewall_feedback = None;
                    state.peer_sync.error = Some(err);
                }
            }
        }
        AppMessage::PeerSyncCopyLanFirewallCommandRequested => {
            match &state.peer_sync.lan_firewall.command_preview {
                Some(preview) if !preview.trim().is_empty() => {
                    // The clipboard write itself runs in the UI shell
                    // (`crate::ui::update_app` intercepts this message).
                    state.peer_sync.lan_firewall_copied = true;
                    state.peer_sync.lan_firewall_feedback = Some(
                        "Firewall command copied — paste it into a terminal to apply the rule manually."
                            .to_owned(),
                    );
                    state.peer_sync.error = None;
                }
                _ => {
                    state.peer_sync.lan_firewall_copied = false;
                    state.peer_sync.error =
                        Some("No firewall command preview is available to copy yet.".to_owned());
                }
            }
        }
        // Deliberately inert here: the clipboard write is a UI-shell side
        // effect executed via `iced::clipboard::write` in
        // `crate::ui::update_app`, which also raises the "Copied" info
        // toast — the core transition itself stays effect-free.
        AppMessage::CopyToClipboard(_) => {}
        AppMessage::DismissToast => {
            state.toast = None;
        }
        AppMessage::ToastExpire(id) => {
            // Only the live info toast expires: a stale id (the toast was
            // replaced or dismissed meanwhile) is dropped, and a pinned
            // error toast ignores expiry until explicitly dismissed.
            if state
                .toast
                .as_ref()
                .is_some_and(|toast| toast.id == id && !toast.is_pinned())
            {
                state.toast = None;
            }
        }
    }
    effects
}

/// Shows the one global info toast, replacing whatever is showing and
/// minting a fresh id so the shell's deferred expiry matches this toast.
pub fn show_info_toast(state: &mut AppState, text: String) {
    state.toast_seq += 1;
    state.toast = Some(ToastState {
        id: state.toast_seq,
        text,
        tone: ToastTone::Info,
    });
}

/// Shows the one global error toast, pinned until
/// [`AppMessage::DismissToast`] — expiry replies never clear it.
pub fn show_error_toast(state: &mut AppState, text: String) {
    state.toast_seq += 1;
    state.toast = Some(ToastState {
        id: state.toast_seq,
        text,
        tone: ToastTone::Error,
    });
}

/// Trim a pending path draft and commit it into the configuration that owns
/// the field: managed presets into `state.managed_ai`, the external-mode
/// Whisper CLI fallback into `state.ai_config`. A draft that is blank after
/// trimming clears the field (`None`). Trimming happens here — never
/// mid-keystroke — so interior spaces in real file paths survive while
/// leading/trailing whitespace is dropped.
fn commit_custom_path_draft(state: &mut AppState, field: AiCustomPathField, draft: &str) {
    let value = (!draft.trim().is_empty()).then(|| draft.trim().to_owned());
    match field {
        AiCustomPathField::CustomLlmModel => state.managed_ai.custom_llm_model = value,
        AiCustomPathField::CustomMmprojModel => state.managed_ai.custom_mmproj_model = value,
        AiCustomPathField::CustomWhisperModel => state.managed_ai.custom_whisper_model = value,
        AiCustomPathField::CustomLlamaBin => state.managed_ai.custom_llama_bin = value,
        AiCustomPathField::CustomWhisperBin => state.managed_ai.custom_whisper_bin = value,
        AiCustomPathField::ExternalWhisperCli => state.ai_config.whisper_cli_path = value,
    }
}

/// Persist whatever the just-committed `fields` wrote: managed paths go
/// through [`persist_managed_ai_config`] (SQLite save + GGUF probe + keep-warm
/// mirror), the external Whisper CLI path through the external `AiConfig`
/// save. Shared by the single-field and batch applies so a SQLite write
/// happens only on an explicit apply, and applying one tab's field never
/// rewrites the other tab's configuration.
fn persist_committed_path_drafts(
    state: &mut AppState,
    fields: &[AiCustomPathField],
    effects: &mut Vec<AppEffect>,
) {
    if fields.contains(&AiCustomPathField::ExternalWhisperCli) {
        debug!("external AI configuration updated");
        effects.push(AppEffect::StoreSaveAiConfig {
            config: Box::new(state.ai_config.clone()),
        });
    }
    if fields
        .iter()
        .any(|field| *field != AiCustomPathField::ExternalWhisperCli)
    {
        persist_managed_ai_config(state, effects);
    }
}

/// Single persistence/probing path for a committed managed-AI configuration:
/// re-probe the Custom GGUF kinds, clear the error banner, queue the SQLite
/// save, and mirror `keep_warm` into the live supervisor. Shared by
/// `AiManagedConfigChanged` and the custom-path draft applies so disk/SQLite
/// work happens only on explicit edits — never per keystroke.
fn persist_managed_ai_config(state: &mut AppState, effects: &mut Vec<AppEffect>) {
    state.ai_managed_error = None;
    refresh_custom_gguf_kinds(state);
    debug!("managed AI configuration updated");
    effects.push(AppEffect::StoreSaveManagedAiConfig {
        config: Box::new(state.managed_ai.clone()),
    });
    // Live mirror: an idle watcher ticking right now must respect the
    // new flag instead of unloading engines the user just warmed.
    effects.push(AppEffect::AiSetKeepWarm {
        enabled: state.managed_ai.keep_warm,
    });
}

/// Re-probes the Custom preset's GGUF files through Layer 5
/// (`crate::services::ai_catalog`) into the badge kinds carried by state.
/// A blank path clears the verdict (`None`); a configured path that is
/// missing or not a readable GGUF probes [`GgufKindData::Unknown`].
fn refresh_custom_gguf_kinds(state: &mut AppState) {
    state.custom_llm_gguf_kind = state
        .managed_ai
        .custom_llm_model
        .as_deref()
        .filter(|path| !path.trim().is_empty())
        .map(|path| {
            GgufKindData::from(crate::services::probe_gguf_path(std::path::Path::new(path)))
        });
    state.custom_mmproj_gguf_kind = state
        .managed_ai
        .custom_mmproj_model
        .as_deref()
        .filter(|path| !path.trim().is_empty())
        .map(|path| {
            GgufKindData::from(crate::services::probe_gguf_path(std::path::Path::new(path)))
        });
}

fn upsert_task(tasks: &mut Vec<SpaceTask>, updated: SpaceTask) {
    if let Some(existing) = tasks.iter_mut().find(|t| t.id == updated.id) {
        *existing = updated;
    } else {
        tasks.insert(0, updated);
    }
}

/// Mint a fresh local entity identifier (ADR-0008 §5): UUIDv7, so ids minted
/// across devices sort by creation time — the canonical id `essencia-core`
/// uses for new entities (`ids::new_entity_id()`). Seeded sample/mock ids
/// (`cap-note-1`, `task-1`, `evt-1`, …) are display fixtures and are never
/// re-minted; only newly created local entities get UUIDv7 ids.
fn new_local_id() -> String {
    Uuid::now_v7().to_string()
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

/// Monospace clock for the inline player's `MM:SS / MM:SS` readout: minutes
/// are zero-padded and keep counting past an hour (a scrub bar has fixed
/// width; the recorder never produces memos longer than a session anyway).
pub fn format_mm_ss(duration_ms: u64) -> String {
    let total_secs = duration_ms / 1000;
    format!("{:02}:{:02}", total_secs / 60, total_secs % 60)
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
    let id = new_local_id();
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

/// Discard inline capture-edit mode and its drafts.
fn cancel_inline_edit(state: &mut AppState) {
    state.editing_capture_id = None;
    state.edit_title_draft = String::new();
    state.edit_body_draft = String::new();
}

/// Close the context menu when it is open on the given target.
fn close_context_menu_for(state: &mut AppState, target: &ContextMenuTarget) {
    if state
        .context_menu
        .as_ref()
        .is_some_and(|menu| &menu.target == target)
    {
        state.context_menu = None;
    }
}

/// `true` when a context-menu target still exists in the workspace (active
/// or trashed captures and known collections).
fn context_menu_target_present(state: &AppState, target: &ContextMenuTarget) -> bool {
    match target {
        ContextMenuTarget::Capture(id) => {
            state.captures.iter().any(|c| c.id == *id)
                || state.trashed_captures.iter().any(|c| c.id == *id)
        }
        ContextMenuTarget::Collection(id) => state.collections.iter().any(|c| c.id == *id),
    }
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

/// Applies a new Spotlight query: resets the highlight and hit caches, bumps
/// the search sequence, and routes the lookup to the offline store (FTS5) or
/// the live MCP server. Shared by `SearchQueryChanged` and `SearchByTag`.
fn apply_search_query(state: &mut AppState, query: String, effects: &mut Vec<AppEffect>) {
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

#[cfg(test)]
mod tests;
