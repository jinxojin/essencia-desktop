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
pub mod store_runtime;

pub use ipc_runtime::{
    IpcServer, TriggerCommand, default_ipc_socket_path, send_trigger, trigger_to_app_message,
    voice_recording,
};

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Duration, NaiveDateTime, Timelike};
use essencia_core::derive;
use tracing::debug;
use uuid::Uuid;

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
    parse_local_iso,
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

/// Number of tasks that are upcoming or overdue.
pub fn open_task_count(state: &AppState) -> usize {
    state
        .tasks
        .iter()
        .filter(|t| t.status != TaskStatus::Completed)
        .count()
}

/// One chronological row of For You -> Today's Schedule: a captured event
/// or an open task whose structured due time falls on today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleEntry {
    /// Display time: the event's own label, or `HH:MM` for a task row.
    pub time: String,
    /// Row title.
    pub title: String,
    /// Compact trailing label: the event location, or `Task` for tasks.
    pub label: String,
    /// The captured event's id on event rows; `None` on task rows, so the
    /// For-you schedule offers deletion only for real event rows.
    pub event_id: Option<String>,
}

/// Extract the `HH:MM` minutes-from-midnight out of a label such as
/// `Today 13:00`; `None` when no two-digit clock pair is present.
fn clock_minutes_in_label(label: &str) -> Option<u32> {
    let bytes = label.as_bytes();
    let digit_value = |b: u8| (b - b'0') as u32;
    for i in 0..bytes.len().saturating_sub(4) {
        if bytes[i].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
            && bytes[i + 2] == b':'
            && bytes[i + 3].is_ascii_digit()
            && bytes[i + 4].is_ascii_digit()
        {
            let hour = digit_value(bytes[i]) * 10 + digit_value(bytes[i + 1]);
            let minute = digit_value(bytes[i + 3]) * 10 + digit_value(bytes[i + 4]);
            if hour < 24 && minute < 60 {
                return Some(hour * 60 + minute);
            }
        }
    }
    None
}

/// Merge captured events with the open (non-completed) tasks whose
/// structured `due_at` lies on `now`'s local date, sorted chronologically;
/// events whose label carries no clock pair sort last. Pure: the explicit
/// `now` keeps unit tests deterministic against a fixed wall clock.
pub fn todays_schedule(
    events: &[SpaceEvent],
    tasks: &[SpaceTask],
    now: NaiveDateTime,
) -> Vec<ScheduleEntry> {
    let mut rows: Vec<(u32, ScheduleEntry)> = Vec::new();
    for event in events {
        rows.push((
            clock_minutes_in_label(&event.time_label).unwrap_or(u32::MAX),
            ScheduleEntry {
                time: event.time_label.clone(),
                title: event.title.clone(),
                label: event.location.clone(),
                event_id: Some(event.id.clone()),
            },
        ));
    }
    for task in tasks {
        if task.status == TaskStatus::Completed {
            continue;
        }
        let Some(due) = task.due_at.as_deref().and_then(parse_local_iso) else {
            continue;
        };
        if due.date() != now.date() {
            continue;
        }
        rows.push((
            due.time().num_seconds_from_midnight() / 60,
            ScheduleEntry {
                time: due.format("%H:%M").to_string(),
                title: task.title.clone(),
                label: "Task".to_owned(),
                event_id: None,
            },
        ));
    }
    rows.sort_by_key(|(minutes, _)| *minutes);
    rows.into_iter().map(|(_, entry)| entry).collect()
}

/// [`todays_schedule`] evaluated against the live local clock, for the
/// For-you view.
pub fn todays_schedule_for_state(state: &AppState) -> Vec<ScheduleEntry> {
    todays_schedule(&state.events, &state.tasks, now_local())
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

/// `true` while a task belongs to a trashed capture: active task lists hide
/// it until the capture is restored or purged (Slice 2 trash rule).
pub fn task_hidden_by_trash(state: &AppState, task: &SpaceTask) -> bool {
    task.capture_id
        .as_deref()
        .is_some_and(|cid| state.trashed_captures.iter().any(|c| c.id == cid))
}

/// Tasks active lists should show: every task except those tied to a
/// trashed capture.
pub fn visible_tasks(state: &AppState) -> Vec<&SpaceTask> {
    state
        .tasks
        .iter()
        .filter(|t| !task_hidden_by_trash(state, t))
        .collect()
}

/// Fixed lead time for task due reminders (mobile ADR-0099 parity,
/// ADR-0010): a qualifying task becomes announceable once `now` reaches
/// `due_at - 30min`.
pub const TASK_REMINDER_LEAD_MINUTES: i64 = 30;

/// Past-due grace: a task whose due time already passed stays announceable
/// up to this many minutes; past that it is never announced as upcoming.
pub const TASK_REMINDER_GRACE_MINUTES: i64 = 15;

/// Shell timer cadence while [`AppState::task_reminders_enabled`] is on:
/// one [`AppMessage::TaskReminderTick`] every 30 seconds, zero polling
/// while the toggle is off.
pub const TASK_REMINDER_TICK_SECONDS: u64 = 30;

/// One task eligible for a due-reminder announcement right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskReminder {
    /// Task identifier.
    pub task_id: String,
    /// Task title (toast + OS notification copy).
    pub title: String,
    /// Live relative due label, e.g. `Today 14:00`.
    pub due_label: String,
    /// Dedup key `(task_id, due_at)` — the same shape as the mobile
    /// persisted `task@due_at` notified marker.
    pub key: String,
}

/// Dedup key for a fired `(task_id, due_at)` pair: the raw stored
/// `due_at` string is part of the key, so a reschedule that changes
/// `due_at` is a different pair and may announce again.
pub fn task_reminder_key(task_id: &str, due_at: &str) -> String {
    format!("{task_id}@{due_at}")
}

/// Pure eligibility filter, deterministic against an explicit `now`
/// (same pattern as [`todays_schedule`]). A task qualifies when ALL of:
/// * `state.task_reminders_enabled` is on (disabled = never notifies);
/// * the task is open (`TaskStatus::Completed` never notifies);
/// * it is not hidden by Trash ([`task_hidden_by_trash`]);
/// * it carries a structured parseable `due_at` (untimed tasks never notify);
/// * `due_at` lies inside the announce window
///   `[now - TASK_REMINDER_GRACE_MINUTES, now + TASK_REMINDER_LEAD_MINUTES]`;
/// * its `(task_id, due_at)` key was not already announced
///   (`state.task_reminders_fired`).
pub fn task_reminders_due(state: &AppState, now: NaiveDateTime) -> Vec<TaskReminder> {
    if !state.task_reminders_enabled {
        return Vec::new();
    }
    let lower = now - Duration::minutes(TASK_REMINDER_GRACE_MINUTES);
    let upper = now + Duration::minutes(TASK_REMINDER_LEAD_MINUTES);
    let mut reminders = Vec::new();
    for task in &state.tasks {
        if task.status == TaskStatus::Completed || task_hidden_by_trash(state, task) {
            continue;
        }
        let Some(raw) = task.due_at.as_deref() else {
            continue;
        };
        let Some(due) = parse_local_iso(raw) else {
            continue;
        };
        if due < lower || due > upper {
            continue;
        }
        let key = task_reminder_key(&task.id, raw);
        if state.task_reminders_fired.contains(&key) {
            continue;
        }
        reminders.push(TaskReminder {
            task_id: task.id.clone(),
            title: task.title.clone(),
            due_label: format_relative_label(due, now),
            key,
        });
    }
    reminders
}

/// Evaluate [`task_reminders_due`] against `now` and mark every returned
/// pair as announced, so the next tick never re-announces it.
pub fn fire_task_reminders(state: &mut AppState, now: NaiveDateTime) -> Vec<TaskReminder> {
    let fired = task_reminders_due(state, now);
    for reminder in &fired {
        state.task_reminders_fired.insert(reminder.key.clone());
    }
    fired
}

/// Global-toast copy for fired reminders: one task reads
/// `Task due soon: Title (Today 14:00)`; several list up to three titles
/// and a `+N more` tail.
pub fn task_reminders_toast_text(reminders: &[TaskReminder]) -> String {
    const MAX_TITLES: usize = 3;
    if reminders.is_empty() {
        return String::new();
    }
    let names: Vec<String> = reminders
        .iter()
        .take(MAX_TITLES)
        .map(|reminder| format!("{} ({})", reminder.title, reminder.due_label))
        .collect();
    let extra = reminders.len().saturating_sub(MAX_TITLES);
    if reminders.len() == 1 {
        return format!("Task due soon: {}", names[0]);
    }
    let mut listed = names.join(", ");
    if extra > 0 {
        listed.push_str(&format!(", +{extra} more"));
    }
    format!("{} tasks due soon: {listed}", reminders.len())
}

/// Days remaining before a trashed capture auto-purges (30-day Trash),
/// clamped to `0..=TRASH_RETENTION_DAYS`. `None` when `deleted_at` is
/// missing or unparseable — the UI then shows no countdown rather than a
/// wrong one.
pub fn trash_days_remaining(deleted_at: Option<&str>, now: NaiveDateTime) -> Option<i64> {
    let deleted = parse_local_iso(deleted_at?)?;
    let elapsed_days = (now - deleted).num_days();
    Some(
        (crate::services::store::TRASH_RETENTION_DAYS - elapsed_days)
            .clamp(0, crate::services::store::TRASH_RETENTION_DAYS),
    )
}

/// Share-copy format offered by the capture/collection context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareFormat {
    /// Readable plain text.
    Plaintext,
    /// Markdown.
    Markdown,
}

impl ShareFormat {
    /// Menu/status label for the format.
    pub fn label(self) -> &'static str {
        match self {
            Self::Plaintext => "Plain Text",
            Self::Markdown => "Markdown",
        }
    }
}

/// Share-copy body: the capture body when non-empty, else the summary.
fn share_capture_body(capture: &Capture) -> &str {
    if capture.body.trim().is_empty() {
        capture.summary.as_str()
    } else {
        capture.body.as_str()
    }
}

/// Pure Plaintext/Markdown share copy of one capture (title, kind/time
/// meta line, body/summary, tags, and links).
pub fn format_capture_share_text(capture: &Capture, format: ShareFormat) -> String {
    let body = share_capture_body(capture);
    let meta = format!("{} · {}", capture.kind.label(), capture.created_label);
    let mut out = String::new();
    match format {
        ShareFormat::Plaintext => {
            out.push_str(&capture.title);
            out.push('\n');
            out.push_str(&meta);
            out.push_str("\n\n");
            out.push_str(body);
            if !capture.tags.is_empty() {
                out.push_str("\n\nTags: ");
                out.push_str(&capture.tags.join(", "));
            }
            if !capture.links.is_empty() {
                out.push_str("\n\nLinks:");
                for link in &capture.links {
                    out.push_str(&format!("\n- {} ({})", link.url, link.title));
                }
            }
        }
        ShareFormat::Markdown => {
            out.push_str(&format!("# {}\n\n*{}*\n\n", capture.title, meta));
            out.push_str(body);
            if !capture.tags.is_empty() {
                out.push_str("\n\n**Tags**: ");
                let tags: Vec<String> = capture.tags.iter().map(|t| format!("`{t}`")).collect();
                out.push_str(&tags.join(", "));
            }
            if !capture.links.is_empty() {
                out.push('\n');
                for link in &capture.links {
                    out.push_str(&format!("\n- [{}]({})", link.title, link.url));
                }
            }
        }
    }
    out
}

/// Pure Plaintext/Markdown share copy of a collection: header + capture
/// count + one bullet per member capture.
pub fn format_collection_share_text(
    collection: &Collection,
    captures: &[Capture],
    format: ShareFormat,
) -> String {
    let mut out = String::new();
    match format {
        ShareFormat::Plaintext => {
            out.push_str(&format!(
                "{}\n{} captures\n",
                collection.name,
                captures.len()
            ));
            for capture in captures {
                out.push_str(&format!(
                    "\n- {} ({}): {}\n",
                    capture.title,
                    capture.kind.label(),
                    capture.summary
                ));
            }
        }
        ShareFormat::Markdown => {
            out.push_str(&format!(
                "# {}\n\n{} captures\n",
                collection.name,
                captures.len()
            ));
            for capture in captures {
                out.push_str(&format!(
                    "- **{}** — {} · {}\n",
                    capture.title,
                    capture.kind.label(),
                    capture.summary
                ));
            }
        }
    }
    out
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
        if rule.contains("image")
            || rule.contains("web")
            || rule.contains("voice")
            || rule.contains("audio")
            || rule.contains("tag:")
            || rule.starts_with('#')
        {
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

/// Deterministic auto-link ranking (ADR-0008 Phase A3): delegates to the
/// shared `essencia_core::derive` ranker so desktop and mobile can never
/// drift. This adapter only maps the Layer-1 [`Capture`] onto the core's
/// borrowed [`derive::RelatedCandidate`] view.
fn auto_related_captures(captures: &[Capture], self_id: &str, tags: &[String]) -> Vec<String> {
    let candidates: Vec<derive::RelatedCandidate<'_>> = captures
        .iter()
        .map(|c| derive::RelatedCandidate {
            id: c.id.as_str(),
            tags: &c.tags,
        })
        .collect();
    derive::auto_related_captures(self_id, tags, &candidates)
}

/// Deterministic interpreter for the smart-collection rules (ADR-0008
/// Phase A3): delegates to `essencia_core::derive`. This adapter only maps
/// the Layer-1 [`Capture`] flags (voice kind, audio path, image asset, web
/// kind) onto the core's borrowed [`derive::SmartRuleSubject`] view and
/// provides the ids of every web capture for the related-web clause.
fn smart_rule_matches(rule: &str, capture: &Capture, all: &[Capture]) -> bool {
    let web_ids: Vec<&str> = all
        .iter()
        .filter(|c| c.kind == CaptureKind::Web)
        .map(|c| c.id.as_str())
        .collect();
    let subject = derive::SmartRuleSubject {
        tags: &capture.tags,
        is_voice: capture.kind == CaptureKind::Voice,
        has_audio: capture.audio_path.is_some(),
        has_image: capture.image_asset.is_some(),
        is_web: capture.kind == CaptureKind::Web,
        related_ids: &capture.related_ids,
    };
    derive::smart_rule_matches(rule, &subject, &web_ids)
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
        || capture
            .tags
            .iter()
            .any(|tag| tag.to_lowercase().contains(query_lower))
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

    fn sample_peer_info() -> PeerSyncInfoData {
        PeerSyncInfoData {
            device_id: "a1a2a3a4a5a6a7a8".to_owned(),
            fingerprint: "abcd-ef01".to_owned(),
            pairing_code: "ESSA1:secret-payload".to_owned(),
            paired_devices: Vec::new(),
            sealed_event_count: 3,
            node_id: Some("node-a".to_owned()),
            pairing_qr_svg: b"<svg>qr</svg>".to_vec(),
            lan_firewall: LanFirewallInfoData {
                kind: LanFirewallKindData::Ufw,
                lan_cidr: Some("192.168.1.0/24".to_owned()),
                command_preview: Some(
                    "pkexec ufw allow proto udp from 192.168.1.0/24 comment \"Essencia LAN sync\""
                        .to_owned(),
                ),
                pkexec_available: true,
                detail: "UFW detected · LAN subnet 192.168.1.0/24.".to_owned(),
            },
            sync_images: true,
            sync_audio: true,
            allow_relay: false,
        }
    }

    #[test]
    fn peer_sync_tab_sits_between_storage_and_integrations() {
        assert_eq!(SettingsTab::ALL.len(), 7);
        assert_eq!(SettingsTab::ALL[3], SettingsTab::Storage);
        assert_eq!(SettingsTab::ALL[4], SettingsTab::PeerSync);
        assert_eq!(SettingsTab::ALL[5], SettingsTab::Integrations);
        assert_eq!(SettingsTab::PeerSync.label(), "Peer Sync");
    }

    #[test]
    fn peer_sync_tab_open_auto_starts_lan_listen_with_no_paired_devices() {
        let mut state = boot();
        assert!(state.peer_sync.paired_devices.is_empty());

        // Opening Settings → Peer Sync with 0 paired devices starts the
        // listener so a phone can scan the pairing QR code immediately.
        let fx = update_with_effects(
            &mut state,
            AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)),
        );
        assert_eq!(
            fx,
            vec![
                AppEffect::StoreLoadPeerSyncInfo,
                AppEffect::StoreSetLanListening { on: true }
            ]
        );
        assert!(state.peer_sync.lan_listen_pending);
        update(&mut state, AppMessage::PeerSyncListenFinished(Ok(true)));
        assert!(state.peer_sync.lan_listening);
        assert!(!state.peer_sync.lan_listen_pending);

        // A later info refresh with 0 paired devices while on the tab does
        // not re-emit (already listening).
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncInfoLoaded(Ok(Box::new(sample_peer_info()))),
        );
        assert!(fx.is_empty(), "already listening needs no restart: {fx:?}");
        assert!(state.peer_sync.lan_listening);
    }

    #[test]
    fn peer_sync_tab_auto_listen_pause_survives_reopen_and_info_refresh() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)),
        );
        update(&mut state, AppMessage::PeerSyncListenFinished(Ok(true)));
        assert!(state.peer_sync.lan_listening);

        // Toggling Listen on LAN OFF stops the listener and pauses
        // auto-listen until the user toggles it back ON.
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncListenToggleRequested);
        assert_eq!(fx, vec![AppEffect::StoreSetLanListening { on: false }]);
        assert!(state.peer_sync.lan_paused_by_user);
        update(&mut state, AppMessage::PeerSyncListenFinished(Ok(false)));
        assert!(!state.peer_sync.lan_listening);
        assert!(!state.peer_sync.lan_listen_pending);

        // Reopening the tab does not auto-restart a paused listener.
        let fx = update_with_effects(
            &mut state,
            AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)),
        );
        assert!(
            fx.is_empty(),
            "paused listener must not restart on reopen: {fx:?}"
        );
        assert!(!state.peer_sync.lan_listen_pending);

        // Refreshing info (even with a paired device) also leaves it paused.
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncInfoLoaded(Ok(Box::new(sample_peer_info_with_pair()))),
        );
        assert!(
            fx.is_empty(),
            "paused listener must not restart on refresh: {fx:?}"
        );
        assert!(!state.peer_sync.lan_listening);

        // Toggling it back ON clears the pause and starts the listener.
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncListenToggleRequested);
        assert_eq!(fx, vec![AppEffect::StoreSetLanListening { on: true }]);
        assert!(!state.peer_sync.lan_paused_by_user);
        update(&mut state, AppMessage::PeerSyncListenFinished(Ok(true)));
        assert!(state.peer_sync.lan_listening);
    }

    #[test]
    fn peer_sync_info_loaded_with_paired_device_still_auto_starts_off_tab() {
        let mut state = boot();
        assert_eq!(state.settings_tab, None);

        // Existing boot auto-listen with a paired device stays intact even
        // when the Peer Sync tab is not open.
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncInfoLoaded(Ok(Box::new(sample_peer_info_with_pair()))),
        );
        assert_eq!(fx, vec![AppEffect::StoreSetLanListening { on: true }]);
        assert!(state.peer_sync.lan_listen_pending);
        update(&mut state, AppMessage::PeerSyncListenFinished(Ok(true)));
        assert!(state.peer_sync.lan_listening);
    }

    #[test]
    fn peer_sync_load_copy_pair_and_unpair_transitions_stay_off_mcp_status() {
        let mut state = boot();
        let mcp_before = state.sync_status.clone();

        // Selecting the tab loads info exactly once (and auto-starts the
        // LAN listener so a phone can scan the pairing QR code right away).
        let fx = update_with_effects(
            &mut state,
            AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)),
        );
        assert_eq!(
            fx,
            vec![
                AppEffect::StoreLoadPeerSyncInfo,
                AppEffect::StoreSetLanListening { on: true }
            ]
        );
        assert!(state.peer_sync.loading);
        assert!(state.peer_sync.lan_listen_pending);
        let fx = update_with_effects(
            &mut state,
            AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)),
        );
        assert!(fx.is_empty(), "in-flight load is not duplicated");

        // Copy before load: honest peer error, MCP untouched.
        update(&mut state, AppMessage::PeerSyncCopyCodeRequested);
        assert_eq!(
            state.peer_sync.error.as_deref(),
            Some("Pairing code is not loaded yet.")
        );
        assert_eq!(state.sync_status, mcp_before);
        assert!(state.mcp_error.is_none());
        assert!(state.pending_changes.is_empty());

        // Info load populates the panel; status is peer-only copy.
        update(
            &mut state,
            AppMessage::PeerSyncInfoLoaded(Ok(Box::new(sample_peer_info()))),
        );
        assert!(state.peer_sync.loaded);
        assert!(!state.peer_sync.loading);
        assert_eq!(state.peer_sync.device_id, "a1a2a3a4a5a6a7a8");
        assert_eq!(state.peer_sync.fingerprint, "abcd-ef01");
        assert!(state.peer_sync.status.contains("No paired devices"));
        assert!(state.peer_sync.status.contains("3 sealed events"));
        assert_eq!(state.peer_sync.error, None);
        assert_eq!(state.sync_status, mcp_before);

        // Debug must never leak the vault-bearing pairing code or draft.
        update(
            &mut state,
            AppMessage::PeerSyncPasteDraftChanged("ESSA1:draft-secret".to_owned()),
        );
        let debug = format!("{:?}", state.peer_sync);
        assert!(!debug.contains("secret-payload"));
        assert!(!debug.contains("draft-secret"));
        assert!(debug.contains("[redacted]"));

        // Copy now succeeds and flips only peer feedback.
        update(&mut state, AppMessage::PeerSyncCopyCodeRequested);
        assert!(state.peer_sync.pairing_code_copied);
        assert!(state.peer_sync.status.contains("copied"));
        assert_eq!(state.sync_status, mcp_before);

        // Empty paste is a peer error with no effect; a real paste emits a
        // trimmed pair effect and marks the request in flight.
        let mut blank = boot();
        update(
            &mut blank,
            AppMessage::SelectSettingsTab(Some(SettingsTab::PeerSync)),
        );
        let fx = update_with_effects(&mut blank, AppMessage::PeerSyncPairRequested);
        assert!(fx.is_empty());
        assert!(blank.peer_sync.error.as_deref().unwrap().contains("ESSA"));

        let fx = update_with_effects(&mut state, AppMessage::PeerSyncPairRequested);
        assert_eq!(
            fx,
            vec![AppEffect::StorePairFromCode {
                code: "ESSA1:draft-secret".to_owned()
            }]
        );
        assert!(state.peer_sync.pairing_in_progress);

        // Pair reply inserts the device, clears the draft, refreshes info.
        let summary = PairedDeviceSummary {
            device_id: "b1b2b3b4b5b6b7b8".to_owned(),
            label: "Pixel".to_owned(),
            node_id: Some("node-1".to_owned()),
            server_url: None,
        };
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncPairFinished(Ok(Box::new(PeerSyncPairOutcome {
                device: summary,
                vault_adopted: false,
            }))),
        );
        assert_eq!(fx, vec![AppEffect::StoreLoadPeerSyncInfo]);
        assert!(!state.peer_sync.pairing_in_progress);
        assert!(state.peer_sync.paste_draft.is_empty());
        assert_eq!(state.peer_sync.paired_devices.len(), 1);
        assert_eq!(state.sync_status, mcp_before);
        assert!(state.pending_changes.is_empty());

        // Unpair round-trip removes the device and refreshes.
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncUnpairRequested("b1b2b3b4b5b6b7b8".to_owned()),
        );
        assert_eq!(
            fx,
            vec![AppEffect::StoreUnpairDevice {
                device_id: "b1b2b3b4b5b6b7b8".to_owned()
            }]
        );
        assert_eq!(
            state.peer_sync.unpairing_device_id.as_deref(),
            Some("b1b2b3b4b5b6b7b8")
        );
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncUnpairFinished(Ok("b1b2b3b4b5b6b7b8".to_owned())),
        );
        assert_eq!(fx, vec![AppEffect::StoreLoadPeerSyncInfo]);
        assert!(state.peer_sync.paired_devices.is_empty());
        assert_eq!(state.peer_sync.unpairing_device_id, None);
        assert_eq!(state.sync_status, mcp_before);

        // Failures land in the peer channel only.
        update(
            &mut state,
            AppMessage::PeerSyncPairFinished(Err("invalid pairing code: bad".to_owned())),
        );
        assert_eq!(
            state.peer_sync.error.as_deref(),
            Some("invalid pairing code: bad")
        );
        assert!(state.mcp_error.is_none());
        assert!(state.persistence_error.is_none());
        update(&mut state, AppMessage::PeerSyncDismissError);
        assert_eq!(state.peer_sync.error, None);
        assert_eq!(state.sync_status, mcp_before);
    }

    #[test]
    fn peer_sync_vault_conflict_merge_erase_arm_and_cancel_transitions() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::PeerSyncPasteDraftChanged("ESSA2:conflict-code".to_owned()),
        );
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncPairRequested);
        assert_eq!(
            fx,
            vec![AppEffect::StorePairFromCode {
                code: "ESSA2:conflict-code".to_owned()
            }]
        );
        assert!(state.peer_sync.pairing_in_progress);

        // Conflict arrives: panel state only, no error banner.
        let conflict = VaultConflictData {
            label: "Pixel".to_owned(),
            device_id: "b1b2b3b4b5b6b7b8".to_owned(),
            fingerprint: "abcd-ef01".to_owned(),
        };
        update(
            &mut state,
            AppMessage::PeerSyncVaultConflictDetected(conflict.clone()),
        );
        assert_eq!(state.peer_sync.vault_conflict, Some(conflict.clone()));
        assert!(!state.peer_sync.pairing_in_progress);
        assert!(state.peer_sync.error.is_none());

        // Merge emits the merge effect with the conflicted draft.
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncVaultMergeRequested);
        assert_eq!(
            fx,
            vec![AppEffect::StoreMergeAndPairFromCode {
                code: "ESSA2:conflict-code".to_owned()
            }]
        );
        assert!(state.peer_sync.vault_resolving);

        // A failed merge leaves the conflict up for another choice.
        update(
            &mut state,
            AppMessage::PeerSyncVaultResolveFinished(Err("vault merge aborted".to_owned())),
        );
        assert!(!state.peer_sync.vault_resolving);
        assert_eq!(state.peer_sync.vault_conflict, Some(conflict.clone()));
        assert_eq!(
            state.peer_sync.error.as_deref(),
            Some("vault merge aborted")
        );
        update(&mut state, AppMessage::PeerSyncDismissError);

        // Erase is two-step: first click arms only, second executes.
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncVaultEraseRequested);
        assert!(fx.is_empty(), "first erase click only arms");
        assert!(state.peer_sync.vault_erase_armed);
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncVaultEraseRequested);
        assert_eq!(
            fx,
            vec![AppEffect::StoreEraseAndPairFromCode {
                code: "ESSA2:conflict-code".to_owned()
            }]
        );

        // Resolution clears the conflict and reloads workspace + panel.
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncVaultResolveFinished(Ok(Box::new(PeerSyncVaultResolveOutcome {
                device: PairedDeviceSummary {
                    device_id: "b1b2b3b4b5b6b7b8".to_owned(),
                    label: "Pixel".to_owned(),
                    node_id: None,
                    server_url: None,
                },
                erased: true,
            }))),
        );
        assert_eq!(
            fx,
            vec![
                AppEffect::StoreReloadWorkspace,
                AppEffect::StoreLoadPeerSyncInfo
            ]
        );
        assert!(state.peer_sync.vault_conflict.is_none());
        assert!(!state.peer_sync.vault_erase_armed);
        assert!(state.peer_sync.paste_draft.is_empty());
        assert_eq!(state.peer_sync.paired_devices.len(), 1);
        assert!(
            state
                .peer_sync
                .vault_notice
                .as_deref()
                .unwrap()
                .contains("erased")
        );

        // Cancel dismisses a fresh conflict; editing the draft clears it.
        update(
            &mut state,
            AppMessage::PeerSyncVaultConflictDetected(conflict.clone()),
        );
        update(&mut state, AppMessage::PeerSyncVaultConflictCancelled);
        assert!(state.peer_sync.vault_conflict.is_none());
        update(
            &mut state,
            AppMessage::PeerSyncVaultConflictDetected(conflict),
        );
        update(
            &mut state,
            AppMessage::PeerSyncPasteDraftChanged("ESSA2:other".to_owned()),
        );
        assert!(state.peer_sync.vault_conflict.is_none());
    }

    fn sample_sync_outcome(workspace_changed: bool) -> PeerSyncSyncOutcome {
        PeerSyncSyncOutcome {
            applied: 2,
            stale: 0,
            failed: 0,
            events_sent: 3,
            batches_sent: 1,
            blobs_sent: 1,
            blobs_received: 1,
            blob_failed: 0,
            peers_contacted: 1,
            peers_failed: 0,
            summary: "Synced with 1 peer(s): 3 sent · 2 applied".to_owned(),
            at: "2026-12-13 10:00:00".to_owned(),
            workspace_changed,
        }
    }

    #[test]
    fn peer_sync_sync_now_and_listen_transitions_stay_off_mcp_status() {
        let mut state = boot();
        let mcp_before = state.sync_status.clone();
        update(
            &mut state,
            AppMessage::PeerSyncInfoLoaded(Ok(Box::new(sample_peer_info()))),
        );
        assert_eq!(state.peer_sync.node_id.as_deref(), Some("node-a"));
        assert!(!state.peer_sync.pairing_qr_svg.is_empty());

        // Sync now: in-flight flag + effect exactly once.
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncSyncNowRequested);
        assert_eq!(fx, vec![AppEffect::StoreSyncPeersNow]);
        assert!(state.peer_sync.syncing);
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncSyncNowRequested);
        assert!(fx.is_empty(), "duplicate sync-now is a no-op");

        // Success with changed workspace: last_sync recorded, reload +
        // info refresh emitted, MCP status untouched.
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncSyncFinished(Ok(Box::new(sample_sync_outcome(true)))),
        );
        assert_eq!(
            fx,
            vec![
                AppEffect::StoreReloadWorkspace,
                AppEffect::StoreLoadPeerSyncInfo
            ]
        );
        assert!(!state.peer_sync.syncing);
        let last = state
            .peer_sync
            .last_sync
            .as_ref()
            .expect("last sync recorded");
        assert_eq!(last.applied, 2);
        assert_eq!(last.sent, 3);
        assert_eq!(last.blobs_received, 1);
        assert!(last.summary.contains("Synced with 1 peer(s)"));
        assert_eq!(state.sync_status, mcp_before);
        assert!(state.pending_changes.is_empty());

        // Failure lands only in the peer channel.
        update(&mut state, AppMessage::PeerSyncSyncNowRequested);
        assert!(state.peer_sync.syncing);
        update(
            &mut state,
            AppMessage::PeerSyncSyncFinished(Err("Sync now reached no peers".to_owned())),
        );
        assert!(!state.peer_sync.syncing);
        assert_eq!(
            state.peer_sync.error.as_deref(),
            Some("Sync now reached no peers")
        );
        assert_eq!(state.sync_status, mcp_before);
        update(&mut state, AppMessage::PeerSyncDismissError);

        // Listen toggle on -> effect, reply flips state; toggle off again.
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncListenToggleRequested);
        assert_eq!(fx, vec![AppEffect::StoreSetLanListening { on: true }]);
        assert!(state.peer_sync.lan_listen_pending);
        update(&mut state, AppMessage::PeerSyncListenFinished(Ok(true)));
        assert!(state.peer_sync.lan_listening);
        assert!(!state.peer_sync.lan_listen_pending);
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncListenToggleRequested);
        assert_eq!(fx, vec![AppEffect::StoreSetLanListening { on: false }]);
        update(&mut state, AppMessage::PeerSyncListenFinished(Ok(false)));
        assert!(!state.peer_sync.lan_listening);

        // A finished listen session records stats; the listener stays
        // up across sessions (auto-listen until toggled off).
        update(&mut state, AppMessage::PeerSyncListenFinished(Ok(true)));
        assert!(state.peer_sync.lan_listening);
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncListenSessionFinished(Ok(Box::new(sample_sync_outcome(false)))),
        );
        assert!(fx.is_empty(), "unchanged workspace needs no reload");
        assert!(
            state.peer_sync.lan_listening,
            "listener survives the session"
        );
        assert_eq!(
            state
                .peer_sync
                .last_sync
                .as_ref()
                .expect("recorded")
                .applied,
            2
        );
        assert_eq!(state.sync_status, mcp_before);
        assert!(state.pending_changes.is_empty());

        // Vault adoption feedback surfaces on the peer channel only.
        let summary = PairedDeviceSummary {
            device_id: "c1c2c3c4c5c6c7c8".to_owned(),
            label: "Phone".to_owned(),
            node_id: Some("node-c".to_owned()),
            server_url: None,
        };
        update(
            &mut state,
            AppMessage::PeerSyncPairFinished(Ok(Box::new(PeerSyncPairOutcome {
                device: summary,
                vault_adopted: true,
            }))),
        );
        assert!(
            state
                .peer_sync
                .vault_notice
                .as_deref()
                .is_some_and(|notice| notice.contains("adopted")),
            "adoption notice shown: {:?}",
            state.peer_sync.vault_notice
        );
        assert_eq!(state.sync_status, mcp_before);
        assert!(state.mcp_error.is_none());
    }

    #[test]
    fn peer_sync_auto_listen_sync_prefs_and_silent_auto_sync_transitions() {
        let mut state = boot();
        let mcp_before = state.sync_status.clone();
        let mut info = sample_peer_info();
        info.paired_devices = vec![PairedDeviceSummary {
            device_id: "b1b2b3b4b5b6b7b8".to_owned(),
            label: "Pixel".to_owned(),
            node_id: Some("node-b".to_owned()),
            server_url: None,
        }];
        info.sync_images = false;

        // Paired info load auto-starts the listener and adopts prefs.
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncInfoLoaded(Ok(Box::new(info))),
        );
        assert_eq!(fx, vec![AppEffect::StoreSetLanListening { on: true }]);
        assert!(state.peer_sync.lan_listen_pending);
        assert!(!state.peer_sync.sync_images);
        assert!(state.peer_sync.sync_audio);
        update(&mut state, AppMessage::PeerSyncListenFinished(Ok(true)));
        assert!(state.peer_sync.lan_listening);

        // Toggling Listen OFF pauses auto-listen: a later info refresh
        // does not restart it.
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncListenToggleRequested);
        assert_eq!(fx, vec![AppEffect::StoreSetLanListening { on: false }]);
        assert!(state.peer_sync.lan_paused_by_user);
        update(&mut state, AppMessage::PeerSyncListenFinished(Ok(false)));
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncInfoLoaded(Ok(Box::new(sample_peer_info_with_pair()))),
        );
        assert!(
            fx.is_empty(),
            "paused listener must not auto-restart: {fx:?}"
        );
        assert!(!state.peer_sync.lan_listening);

        // Sync pictures toggle persists the full prefs pair.
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncSyncAudioToggled(false));
        assert_eq!(
            fx,
            vec![AppEffect::StoreSaveSyncPrefs {
                sync_images: true,
                sync_audio: false,
                allow_relay: false,
            }]
        );
        assert!(!state.peer_sync.sync_audio);
        update(
            &mut state,
            AppMessage::PeerSyncSyncPrefsSaved(Ok((true, false, false))),
        );
        assert!(state.peer_sync.sync_images && !state.peer_sync.sync_audio);
        assert!(!state.peer_sync.allow_relay, "relay defaults off");

        // Relay toggle while NOT listening: save only, no restart.
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncAllowRelayToggled(true));
        assert_eq!(
            fx,
            vec![AppEffect::StoreSaveSyncPrefs {
                sync_images: true,
                sync_audio: false,
                allow_relay: true,
            }]
        );
        assert!(state.peer_sync.allow_relay);

        // Relay toggle while listening: save, then a clean stop/start
        // restart (chained in order) so the new preset binds at once.
        update(&mut state, AppMessage::PeerSyncListenFinished(Ok(true)));
        assert!(state.peer_sync.lan_listening);
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncAllowRelayToggled(false));
        assert_eq!(
            fx,
            vec![
                AppEffect::StoreSaveSyncPrefs {
                    sync_images: true,
                    sync_audio: false,
                    allow_relay: false,
                },
                AppEffect::StoreSetLanListening { on: false },
                AppEffect::StoreSetLanListening { on: true },
            ]
        );
        assert!(state.peer_sync.lan_listen_pending);
        update(&mut state, AppMessage::PeerSyncListenFinished(Ok(false)));
        assert!(!state.peer_sync.lan_listening);
        update(&mut state, AppMessage::PeerSyncListenFinished(Ok(true)));
        assert!(state.peer_sync.lan_listening && !state.peer_sync.allow_relay);

        // Silent auto-sync failure: no banner, no status change.
        let status_before = state.peer_sync.status.clone();
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncAutoSyncFinished(Err("peer unreachable".to_owned())),
        );
        assert!(fx.is_empty());
        assert_eq!(state.peer_sync.error, None);
        assert_eq!(state.peer_sync.status, status_before);
        assert_eq!(state.sync_status, mcp_before);

        // Silent auto-sync success with inbound change reloads quietly.
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncAutoSyncFinished(Ok(Box::new(sample_sync_outcome(true)))),
        );
        assert_eq!(
            fx,
            vec![
                AppEffect::StoreReloadWorkspace,
                AppEffect::StoreLoadPeerSyncInfo
            ]
        );
        assert_eq!(state.peer_sync.error, None);
    }

    fn sample_peer_info_with_pair() -> PeerSyncInfoData {
        let mut info = sample_peer_info();
        info.paired_devices = vec![PairedDeviceSummary {
            device_id: "b1b2b3b4b5b6b7b8".to_owned(),
            label: "Pixel".to_owned(),
            node_id: Some("node-b".to_owned()),
            server_url: None,
        }];
        info
    }

    #[test]
    fn peer_sync_pair_request_banner_transitions() {
        let mut state = boot();
        let mcp_before = state.sync_status.clone();
        update(
            &mut state,
            AppMessage::PeerSyncInfoLoaded(Ok(Box::new(sample_peer_info()))),
        );
        let pending = PendingPairRequest {
            device_id: "d1d2d3d4d5d6d7d8".to_owned(),
            label: "Essencia Mobile".to_owned(),
            node_id: "e".repeat(64),
        };

        // Received: banner state set, no effects, second request does
        // not displace the first.
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncPairRequestReceived(pending.clone()),
        );
        assert!(fx.is_empty());
        assert_eq!(state.peer_sync.pending_pair_request, Some(pending.clone()));
        update(
            &mut state,
            AppMessage::PeerSyncPairRequestReceived(PendingPairRequest {
                device_id: "ffffffffffffffff".to_owned(),
                ..pending.clone()
            }),
        );
        assert_eq!(state.peer_sync.pending_pair_request, Some(pending.clone()));

        // Accept: banner clears and the decision effect fires.
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncPairRequestRespond { accepted: true },
        );
        assert_eq!(
            fx,
            vec![AppEffect::StoreRespondPairRequest { accepted: true }]
        );
        assert!(state.peer_sync.pending_pair_request.is_none());
        assert!(state.peer_sync.status.contains("Pairing accepted"));

        // Runtime persisted the peer: it joins the paired list and an
        // authoritative info refresh is requested.
        let summary = PairedDeviceSummary {
            device_id: pending.device_id.clone(),
            label: pending.label.clone(),
            node_id: Some(pending.node_id.clone()),
            server_url: None,
        };
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncPairRequestAccepted(summary.clone()),
        );
        assert_eq!(fx, vec![AppEffect::StoreLoadPeerSyncInfo]);
        assert!(state.peer_sync.loading);
        assert!(
            state.peer_sync.paired_devices.contains(&summary),
            "accepted peer listed before refresh lands"
        );

        // Decline path: banner clears, decision effect fires, nothing
        // else changes.
        update(
            &mut state,
            AppMessage::PeerSyncPairRequestReceived(PendingPairRequest {
                device_id: "e1e2e3e4e5e6e7e8".to_owned(),
                ..pending.clone()
            }),
        );
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncPairRequestRespond { accepted: false },
        );
        assert_eq!(
            fx,
            vec![AppEffect::StoreRespondPairRequest { accepted: false }]
        );
        assert!(state.peer_sync.pending_pair_request.is_none());
        assert!(
            !state
                .peer_sync
                .paired_devices
                .iter()
                .any(|row| row.device_id == "e1e2e3e4e5e6e7e8")
        );

        // Respond with nothing pending is a no-op; expiry clear only
        // drops a matching banner.
        let fx = update_with_effects(
            &mut state,
            AppMessage::PeerSyncPairRequestRespond { accepted: true },
        );
        assert!(fx.is_empty());
        update(
            &mut state,
            AppMessage::PeerSyncPairRequestReceived(pending.clone()),
        );
        update(
            &mut state,
            AppMessage::PeerSyncPairRequestCleared("ffffffffffffffff".to_owned()),
        );
        assert_eq!(state.peer_sync.pending_pair_request, Some(pending.clone()));
        update(
            &mut state,
            AppMessage::PeerSyncPairRequestCleared(pending.device_id.clone()),
        );
        assert!(state.peer_sync.pending_pair_request.is_none());

        assert_eq!(state.sync_status, mcp_before, "MCP status untouched");
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn peer_sync_lan_firewall_apply_and_copy_transitions_stay_off_mcp_status() {
        let mut state = boot();
        let mcp_before = state.sync_status.clone();

        // Loaded probe: UFW + subnet + preview ride the info payload.
        update(
            &mut state,
            AppMessage::PeerSyncInfoLoaded(Ok(Box::new(sample_peer_info()))),
        );
        assert_eq!(state.peer_sync.lan_firewall.kind, LanFirewallKindData::Ufw);
        assert_eq!(
            state.peer_sync.lan_firewall.lan_cidr.as_deref(),
            Some("192.168.1.0/24")
        );
        assert!(state.peer_sync.lan_firewall.can_apply());
        assert!(state.peer_sync.lan_firewall.command_preview.is_some());

        // Apply: exactly one StoreApplyLanFirewall effect carrying the
        // previewed kind+cidr; duplicate requests are no-ops.
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncApplyLanFirewallRequested);
        assert_eq!(
            fx,
            vec![AppEffect::StoreApplyLanFirewall {
                kind: LanFirewallKindData::Ufw,
                lan_cidr: "192.168.1.0/24".to_owned(),
            }]
        );
        assert!(state.peer_sync.lan_firewall_applying);
        let fx = update_with_effects(&mut state, AppMessage::PeerSyncApplyLanFirewallRequested);
        assert!(fx.is_empty(), "duplicate apply is a no-op");

        // Success: feedback + status, applying cleared, MCP untouched.
        update(
            &mut state,
            AppMessage::PeerSyncApplyLanFirewallFinished(Ok(
                "Allowed incoming UDP from 192.168.1.0/24 for LAN sync via UFW (pkexec)."
                    .to_owned(),
            )),
        );
        assert!(!state.peer_sync.lan_firewall_applying);
        assert!(
            state
                .peer_sync
                .lan_firewall_feedback
                .as_deref()
                .is_some_and(|msg| msg.contains("Allowed incoming UDP"))
        );
        assert!(state.peer_sync.status.contains("Allowed incoming UDP"));
        assert_eq!(state.peer_sync.error, None);
        assert_eq!(state.sync_status, mcp_before);
        assert!(state.pending_changes.is_empty());

        // Copy fallback: marks copied + feedback (the shell writes the
        // clipboard); an empty preview is an honest peer error.
        update(
            &mut state,
            AppMessage::PeerSyncCopyLanFirewallCommandRequested,
        );
        assert!(state.peer_sync.lan_firewall_copied);
        assert!(
            state
                .peer_sync
                .lan_firewall_feedback
                .as_deref()
                .is_some_and(|msg| msg.contains("copied"))
        );
        assert_eq!(state.sync_status, mcp_before);

        // Failure (e.g. Polkit cancel 126) lands in the peer channel only.
        update(&mut state, AppMessage::PeerSyncApplyLanFirewallRequested);
        update(
            &mut state,
            AppMessage::PeerSyncApplyLanFirewallFinished(Err(
                "Firewall change cancelled (pkexec exit 126).".to_owned(),
            )),
        );
        assert!(!state.peer_sync.lan_firewall_applying);
        assert_eq!(
            state.peer_sync.error.as_deref(),
            Some("Firewall change cancelled (pkexec exit 126).")
        );
        assert_eq!(state.peer_sync.lan_firewall_feedback, None);
        assert_eq!(state.sync_status, mcp_before);
        update(&mut state, AppMessage::PeerSyncDismissError);

        // No detected firewall: apply and copy are honest errors, no effect.
        let mut bare = boot();
        let fx = update_with_effects(&mut bare, AppMessage::PeerSyncApplyLanFirewallRequested);
        assert!(fx.is_empty());
        assert!(
            bare.peer_sync
                .error
                .as_deref()
                .is_some_and(|err| err.contains("UFW or firewalld")),
            "honest no-firewall error: {:?}",
            bare.peer_sync.error
        );
        assert!(!bare.peer_sync.lan_firewall_applying);
        update(
            &mut bare,
            AppMessage::PeerSyncCopyLanFirewallCommandRequested,
        );
        assert!(!bare.peer_sync.lan_firewall_copied);
        assert!(
            bare.peer_sync
                .error
                .as_deref()
                .is_some_and(|err| err.contains("No firewall command preview"))
        );
        assert_eq!(bare.sync_status, mcp_before);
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
    fn copy_to_clipboard_is_inert_in_the_core_transition() {
        let mut state = boot();
        let fx = update_with_effects(&mut state, AppMessage::CopyToClipboard("boom".to_owned()));
        assert!(fx.is_empty());
        assert!(state.pending_changes.is_empty());
        // The shell raises the "Copied" toast around the write; the pure
        // core transition itself never shows one.
        assert!(state.toast.is_none());
    }

    #[test]
    fn info_toast_expires_on_matching_id_only_and_error_toast_stays_pinned() {
        let mut state = boot();
        show_info_toast(&mut state, "Backup exported".to_owned());
        let info = state.toast.clone().expect("info toast showing");
        assert_eq!(info.tone, ToastTone::Info);
        assert!(!info.is_pinned());
        // A stale expiry (wrong id) is dropped; the matching id expires it.
        update(&mut state, AppMessage::ToastExpire(info.id + 99));
        assert!(
            state.toast.is_some(),
            "stale expiry must not clear the toast"
        );
        update(&mut state, AppMessage::ToastExpire(info.id));
        assert!(
            state.toast.is_none(),
            "matching expiry clears an info toast"
        );

        show_error_toast(&mut state, "Sync failed: unreachable".to_owned());
        let error = state.toast.clone().expect("error toast showing");
        assert!(error.is_pinned());
        // Pinned: expiry — even with the matching id — and Esc-tier closes
        // never clear an error toast; only explicit Dismiss does.
        update(&mut state, AppMessage::ToastExpire(error.id));
        assert!(state.toast.is_some(), "pinned error ignores expiry");
        update(&mut state, AppMessage::CloseOverlay);
        assert!(state.toast.is_some(), "pinned error ignores CloseOverlay");
        update(&mut state, AppMessage::DismissToast);
        assert!(state.toast.is_none(), "Dismiss clears a pinned error");
    }

    #[test]
    fn backup_and_sync_outcomes_raise_global_toasts() {
        let mut state = boot();
        // Export success: info toast naming the folder.
        update(
            &mut state,
            AppMessage::ExportBackupFinished(Ok(BackupExportOutcome {
                folder: "/data/exports/essencia-backup-20261215-101500".to_owned(),
                media_referenced: 0,
                media_exported: 0,
                media_skipped: 0,
            })),
        );
        let toast = state.toast.clone().expect("export success toast");
        assert_eq!(toast.tone, ToastTone::Info);
        assert!(
            toast
                .text
                .contains("/data/exports/essencia-backup-20261215-101500")
        );
        update(&mut state, AppMessage::DismissToast);

        // Export failure: pinned error toast with the reason verbatim.
        update(
            &mut state,
            AppMessage::ExportBackupFinished(Err("disk full".to_owned())),
        );
        let toast = state.toast.clone().expect("export failure toast");
        assert_eq!(toast.tone, ToastTone::Error);
        assert!(toast.text.contains("disk full"));
        update(&mut state, AppMessage::DismissToast);

        // Import success: info toast with the honest counts summary.
        update(
            &mut state,
            AppMessage::ImportBackupFinished(Ok(BackupImportOutcome {
                captures: 2,
                trashed_captures: 0,
                tasks: 1,
                collections: 1,
                events: 0,
                media_referenced: 0,
                media_imported: 0,
                media_skipped: 0,
            })),
        );
        let toast = state.toast.clone().expect("import success toast");
        assert_eq!(toast.tone, ToastTone::Info);
        assert!(toast.text.contains("Imported 2 captures"));
        update(&mut state, AppMessage::DismissToast);

        // Import failure: pinned error toast.
        update(
            &mut state,
            AppMessage::ImportBackupFinished(Err("no backup.json found".to_owned())),
        );
        let toast = state.toast.clone().expect("import failure toast");
        assert_eq!(toast.tone, ToastTone::Error);
        assert!(toast.text.contains("no backup.json found"));
        update(&mut state, AppMessage::DismissToast);

        // Peer sync failure: pinned error toast over the panel copy.
        update(
            &mut state,
            AppMessage::PeerSyncSyncFinished(Err("Sync now reached no peers".to_owned())),
        );
        let toast = state.toast.clone().expect("sync failure toast");
        assert_eq!(toast.tone, ToastTone::Error);
        assert!(toast.text.contains("Sync now reached no peers"));
    }

    #[test]
    fn boot_state_carries_app_and_core_versions_in_parity() {
        let state = boot();
        assert_eq!(state.app_version, env!("CARGO_PKG_VERSION"));
        // Parity through Layer 5: state carries the shared core constant.
        assert_eq!(state.core_version, crate::services::core::CORE_VERSION);
        assert_eq!(state.core_version, "1.0.0");
    }

    /// Minimal synthetic GGUF v3 header with the given tensor names (no KV
    /// section) for on-disk probe tests through the app transition.
    fn synthetic_gguf_header(tensors: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"GGUF");
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes());
        for name in tensors {
            out.extend_from_slice(&(name.len() as u64).to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&0u64.to_le_bytes());
        }
        out
    }

    #[test]
    fn managed_config_change_reprobes_custom_gguf_kinds_into_state() {
        let dir = std::env::temp_dir().join(format!("essencia-app-gguf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create gguf probe temp dir");
        let llm_path = dir.join("model.gguf");
        let mmproj_path = dir.join("mmproj.gguf");
        std::fs::write(&llm_path, synthetic_gguf_header(&["token_embd.weight"]))
            .expect("write text gguf fixture");
        std::fs::write(&mmproj_path, synthetic_gguf_header(&["v.conv.weight"]))
            .expect("write vision gguf fixture");

        let mut state = boot();
        assert_eq!(state.custom_llm_gguf_kind, None);
        assert_eq!(state.custom_mmproj_gguf_kind, None);
        let llm = llm_path.to_string_lossy().into_owned();
        let mmproj = mmproj_path.to_string_lossy().into_owned();
        update(
            &mut state,
            AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                custom_llm_model: Some(llm.clone()),
                custom_mmproj_model: Some(mmproj.clone()),
                ..ManagedAiConfigData::default()
            })),
        );
        assert_eq!(state.custom_llm_gguf_kind, Some(GgufKindData::Text));
        assert_eq!(state.custom_mmproj_gguf_kind, Some(GgufKindData::Vision));

        // A missing configured file probes Unknown; clearing the path
        // clears the verdict entirely.
        update(
            &mut state,
            AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                custom_llm_model: Some(dir.join("gone.gguf").to_string_lossy().into_owned()),
                custom_mmproj_model: None,
                ..ManagedAiConfigData::default()
            })),
        );
        assert_eq!(state.custom_llm_gguf_kind, Some(GgufKindData::Unknown));
        assert_eq!(state.custom_mmproj_gguf_kind, None);

        let _ = (llm, mmproj);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn managed_custom_path_draft_buffers_spaces_without_persisting_or_probing() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                preset: ModelPreset::Custom,
                ..ManagedAiConfigData::default()
            })),
        );
        // Per-keystroke typing of a path containing spaces: every edit only
        // buffers raw text — zero SQLite saves, zero engine mirrors, zero
        // disk probes while typing.
        let typed = "/home/user/My Models/model.gguf";
        let mut partial = String::new();
        for ch in typed.chars() {
            partial.push(ch);
            let effects = update_with_effects(
                &mut state,
                AppMessage::AiCustomPathDraftEdited {
                    field: AiCustomPathField::CustomLlmModel,
                    value: partial.clone(),
                },
            );
            assert!(effects.is_empty(), "keystroke must not persist or probe");
        }
        assert_eq!(
            state
                .ai_path_drafts
                .get(&AiCustomPathField::CustomLlmModel)
                .map(String::as_str),
            Some(typed)
        );
        assert_eq!(state.managed_ai.custom_llm_model, None);
        assert_eq!(state.custom_llm_gguf_kind, None);

        // Leading/trailing spaces are buffered verbatim too — no mid-edit
        // trim blocks typing or erases in-progress text.
        update(
            &mut state,
            AppMessage::AiCustomPathDraftEdited {
                field: AiCustomPathField::CustomLlamaBin,
                value: " /opt/oe bin/llama-server  ".to_owned(),
            },
        );
        assert_eq!(
            state
                .ai_path_drafts
                .get(&AiCustomPathField::CustomLlamaBin)
                .map(String::as_str),
            Some(" /opt/oe bin/llama-server  ")
        );
    }

    #[test]
    fn managed_custom_path_draft_applies_trims_persists_and_probes_on_submit() {
        let dir = std::env::temp_dir().join(format!("essencia-app-draft-{}", std::process::id()));
        let spaced = dir.join("My Models");
        std::fs::create_dir_all(&spaced).expect("create spaced temp dir");
        let model = spaced.join("model.gguf");
        std::fs::write(&model, synthetic_gguf_header(&["token_embd.weight"]))
            .expect("write text gguf fixture");
        let path = model.to_string_lossy().into_owned();

        let mut state = boot();
        update(
            &mut state,
            AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                preset: ModelPreset::Custom,
                ..ManagedAiConfigData::default()
            })),
        );
        let draft = format!("  {path}  ");
        let effects = update_with_effects(
            &mut state,
            AppMessage::AiCustomPathDraftEdited {
                field: AiCustomPathField::CustomLlmModel,
                value: draft,
            },
        );
        assert!(effects.is_empty());
        assert_eq!(state.custom_llm_gguf_kind, None);

        // Enter/Apply on the field: trim, persist, and probe in one pass.
        let effects = update_with_effects(
            &mut state,
            AppMessage::AiCustomPathDraftApplied(AiCustomPathField::CustomLlmModel),
        );
        assert_eq!(
            state.managed_ai.custom_llm_model.as_deref(),
            Some(path.as_str())
        );
        assert_eq!(state.custom_llm_gguf_kind, Some(GgufKindData::Text));
        assert!(
            !state
                .ai_path_drafts
                .contains_key(&AiCustomPathField::CustomLlmModel)
        );
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, AppEffect::StoreSaveManagedAiConfig { .. }))
        );
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, AppEffect::AiSetKeepWarm { .. }))
        );

        // An all-whitespace draft clears the field and its badge on apply.
        update(
            &mut state,
            AppMessage::AiCustomPathDraftEdited {
                field: AiCustomPathField::CustomLlmModel,
                value: "   ".to_owned(),
            },
        );
        update(
            &mut state,
            AppMessage::AiCustomPathDraftApplied(AiCustomPathField::CustomLlmModel),
        );
        assert_eq!(state.managed_ai.custom_llm_model, None);
        assert_eq!(state.custom_llm_gguf_kind, None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn managed_custom_path_drafts_apply_all_persists_once_and_clears_drafts() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                preset: ModelPreset::Custom,
                custom_llm_model: Some("/keep/old.gguf".to_owned()),
                ..ManagedAiConfigData::default()
            })),
        );
        update(
            &mut state,
            AppMessage::AiCustomPathDraftEdited {
                field: AiCustomPathField::CustomLlmModel,
                value: "/home/user/My Models/new model.gguf ".to_owned(),
            },
        );
        update(
            &mut state,
            AppMessage::AiCustomPathDraftEdited {
                field: AiCustomPathField::CustomWhisperModel,
                value: " /home/user/My Models/whisper.bin".to_owned(),
            },
        );
        update(
            &mut state,
            AppMessage::AiCustomPathDraftEdited {
                field: AiCustomPathField::CustomLlamaBin,
                value: "/opt/oe bin/llama-server".to_owned(),
            },
        );
        let effects = update_with_effects(&mut state, AppMessage::AiCustomPathDraftsApplied);
        assert_eq!(
            state.managed_ai.custom_llm_model.as_deref(),
            Some("/home/user/My Models/new model.gguf")
        );
        assert_eq!(
            state.managed_ai.custom_whisper_model.as_deref(),
            Some("/home/user/My Models/whisper.bin")
        );
        assert_eq!(
            state.managed_ai.custom_llama_bin.as_deref(),
            Some("/opt/oe bin/llama-server")
        );
        assert!(state.ai_path_drafts.is_empty());
        assert_eq!(
            effects
                .iter()
                .filter(|effect| matches!(effect, AppEffect::StoreSaveManagedAiConfig { .. }))
                .count(),
            1,
            "Apply commits exactly one persistence save for all drafts"
        );
    }

    #[test]
    fn managed_external_config_change_drops_pending_custom_path_drafts() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::AiCustomPathDraftEdited {
                field: AiCustomPathField::CustomWhisperBin,
                value: "/typed/partial path".to_owned(),
            },
        );
        update(
            &mut state,
            AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                keep_warm: true,
                ..ManagedAiConfigData::default()
            })),
        );
        assert!(state.ai_path_drafts.is_empty());
        assert_eq!(state.managed_ai.custom_whisper_bin, None);
    }

    #[test]
    fn external_whisper_cli_path_draft_buffers_spaces_and_persists_on_apply() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                mode: crate::services::AiRuntimeMode::External,
                ..ManagedAiConfigData::default()
            })),
        );
        let managed_before = state.managed_ai.clone();

        // Per-keystroke typing of a spaced path (trailing spaces included):
        // the draft is buffered verbatim with zero effects — no trim, no
        // `AiConfigChanged`, no SQLite save, and the managed config is
        // untouched.
        let typed = " /opt/oe bin/whisper cli  ";
        let mut partial = String::new();
        for ch in typed.chars() {
            partial.push(ch);
            let effects = update_with_effects(
                &mut state,
                AppMessage::AiCustomPathDraftEdited {
                    field: AiCustomPathField::ExternalWhisperCli,
                    value: partial.clone(),
                },
            );
            assert!(effects.is_empty(), "keystroke must not persist or trim");
        }
        assert_eq!(
            state
                .ai_path_drafts
                .get(&AiCustomPathField::ExternalWhisperCli)
                .map(String::as_str),
            Some(typed)
        );
        assert_eq!(state.ai_config.whisper_cli_path, None);
        assert_eq!(state.managed_ai, managed_before);

        // Enter-submit on the field: trim into `state.ai_config` and save the
        // external configuration only — no managed save, no keep-warm mirror.
        let effects = update_with_effects(
            &mut state,
            AppMessage::AiCustomPathDraftApplied(AiCustomPathField::ExternalWhisperCli),
        );
        assert_eq!(
            state.ai_config.whisper_cli_path.as_deref(),
            Some("/opt/oe bin/whisper cli")
        );
        assert!(state.ai_path_drafts.is_empty());
        assert_eq!(
            effects.len(),
            1,
            "the external path applies exactly one save, no managed effects"
        );
        assert!(matches!(effects[0], AppEffect::StoreSaveAiConfig { .. }));

        // An all-whitespace draft clears the field on Apply.
        update(
            &mut state,
            AppMessage::AiCustomPathDraftEdited {
                field: AiCustomPathField::ExternalWhisperCli,
                value: "   ".to_owned(),
            },
        );
        update(&mut state, AppMessage::AiCustomPathDraftsApplied);
        assert_eq!(state.ai_config.whisper_cli_path, None);
        assert!(state.ai_path_drafts.is_empty());
    }

    #[test]
    fn path_drafts_apply_all_saves_external_and_managed_configs_once_each() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::AiCustomPathDraftEdited {
                field: AiCustomPathField::ExternalWhisperCli,
                value: "/opt/oe bin/whisper cli ".to_owned(),
            },
        );
        update(
            &mut state,
            AppMessage::AiCustomPathDraftEdited {
                field: AiCustomPathField::CustomWhisperBin,
                value: " /opt/oe bin/whisper server".to_owned(),
            },
        );
        let effects = update_with_effects(&mut state, AppMessage::AiCustomPathDraftsApplied);
        assert_eq!(
            state.ai_config.whisper_cli_path.as_deref(),
            Some("/opt/oe bin/whisper cli")
        );
        assert_eq!(
            state.managed_ai.custom_whisper_bin.as_deref(),
            Some("/opt/oe bin/whisper server")
        );
        assert_eq!(
            effects
                .iter()
                .filter(|effect| matches!(effect, AppEffect::StoreSaveAiConfig { .. }))
                .count(),
            1,
            "one external save for the whisper-cli draft"
        );
        assert_eq!(
            effects
                .iter()
                .filter(|effect| matches!(effect, AppEffect::StoreSaveManagedAiConfig { .. }))
                .count(),
            1,
            "one managed save for the custom binary draft"
        );
    }

    /// Attach a local WAV path to the boot voice memo.
    fn attach_memo(state: &mut AppState, path: &str) {
        let capture = state
            .captures
            .iter_mut()
            .find(|c| c.id == "cap-voice-1")
            .expect("boot has cap-voice-1");
        capture.audio_path = Some(path.to_owned());
    }

    #[test]
    fn audio_toggle_play_resume_seek_stop_state_machine() {
        let mut state = boot();
        attach_memo(&mut state, "/tmp/media/memo.wav");

        // First play: loads the take and emits exactly one play effect.
        let fx = update_with_effects(
            &mut state,
            AppMessage::AudioTogglePlay {
                capture_id: "cap-voice-1".to_owned(),
                path: "/tmp/media/memo.wav".to_owned(),
            },
        );
        assert_eq!(
            fx,
            vec![AppEffect::MediaAudioPlay {
                path: "/tmp/media/memo.wav".to_owned(),
            }]
        );
        assert!(state.audio_playback.is_active());
        assert!(state.audio_playback.is_playing());
        assert_eq!(
            state.audio_playback.capture_id.as_deref(),
            Some("cap-voice-1")
        );

        // Ready result adopts the decoded duration.
        update(&mut state, AppMessage::AudioPlaybackReady(Ok(12_000)));
        assert_eq!(state.audio_playback.duration_ms, 12_000);
        assert!((state.audio_playback.position_fraction() - 0.0).abs() < 1e-6);

        // Toggle while playing pauses the same take.
        let fx = update_with_effects(
            &mut state,
            AppMessage::AudioTogglePlay {
                capture_id: "cap-voice-1".to_owned(),
                path: "/tmp/media/memo.wav".to_owned(),
            },
        );
        assert_eq!(fx, vec![AppEffect::MediaAudioPause]);
        assert!(state.audio_playback.is_active());
        assert!(!state.audio_playback.is_playing());

        // Toggle again on the same path resumes without reloading.
        let fx = update_with_effects(
            &mut state,
            AppMessage::AudioTogglePlay {
                capture_id: "cap-voice-1".to_owned(),
                path: "/tmp/media/memo.wav".to_owned(),
            },
        );
        assert_eq!(fx, vec![AppEffect::MediaAudioResume]);
        assert!(state.audio_playback.is_playing());

        // Seek clamps and mirrors the position without touching play state.
        let fx = update_with_effects(&mut state, AppMessage::AudioSeek { fraction: 1.75 });
        assert_eq!(fx, vec![AppEffect::MediaAudioSeek { fraction: 1.0 }]);
        assert_eq!(state.audio_playback.position_ms, 12_000);

        // Seek while idle (nothing loaded) is inert.
        update(&mut state, AppMessage::AudioStop);
        assert!(!state.audio_playback.is_active());
        let fx = update_with_effects(&mut state, AppMessage::AudioSeek { fraction: 0.5 });
        assert!(fx.is_empty());
    }

    #[test]
    fn audio_failed_open_surfaces_honest_status_and_clears() {
        let mut state = boot();
        attach_memo(&mut state, "/tmp/media/broken.wav");
        update_with_effects(
            &mut state,
            AppMessage::AudioTogglePlay {
                capture_id: "cap-voice-1".to_owned(),
                path: "/tmp/media/broken.wav".to_owned(),
            },
        );
        update(
            &mut state,
            AppMessage::AudioPlaybackReady(Err("no output device".to_owned())),
        );
        assert!(!state.audio_playback.is_active());
        assert!(state.status.contains("no output device"));
    }

    #[test]
    fn playback_auto_stops_on_capture_switch_close_and_delete() {
        let mut state = boot();
        attach_memo(&mut state, "/tmp/media/memo.wav");
        update(
            &mut state,
            AppMessage::SelectCapture("cap-voice-1".to_owned()),
        );
        update_with_effects(
            &mut state,
            AppMessage::AudioTogglePlay {
                capture_id: "cap-voice-1".to_owned(),
                path: "/tmp/media/memo.wav".to_owned(),
            },
        );
        assert!(state.audio_playback.is_active());

        // Re-selecting the same capture must NOT stop playback.
        let fx = update_with_effects(
            &mut state,
            AppMessage::SelectCapture("cap-voice-1".to_owned()),
        );
        assert!(!fx.contains(&AppEffect::MediaAudioStop));
        assert!(state.audio_playback.is_active());

        // Switching to another capture stops the take.
        let fx = update_with_effects(
            &mut state,
            AppMessage::SelectCapture("cap-note-1".to_owned()),
        );
        assert!(fx.contains(&AppEffect::MediaAudioStop));
        assert!(!state.audio_playback.is_active());

        // Deselect stops even when a take is loaded.
        update_with_effects(
            &mut state,
            AppMessage::AudioTogglePlay {
                capture_id: "cap-note-1".to_owned(),
                path: "/tmp/media/memo.wav".to_owned(),
            },
        );
        // cap-note-1 has no audio_path, but the loaded take still belongs to
        // note-1's selection; deselect must release it.
        let fx = update_with_effects(&mut state, AppMessage::DeselectCapture);
        assert!(fx.contains(&AppEffect::MediaAudioStop));
        assert!(!state.audio_playback.is_active());

        // DeleteCapture on the owning capture stops; on others it is inert.
        update(
            &mut state,
            AppMessage::SelectCapture("cap-voice-1".to_owned()),
        );
        update_with_effects(
            &mut state,
            AppMessage::AudioTogglePlay {
                capture_id: "cap-voice-1".to_owned(),
                path: "/tmp/media/memo.wav".to_owned(),
            },
        );
        let fx = update_with_effects(
            &mut state,
            AppMessage::DeleteCapture("cap-note-1".to_owned()),
        );
        assert!(!fx.contains(&AppEffect::MediaAudioStop));
        assert!(state.audio_playback.is_active());
        let fx = update_with_effects(
            &mut state,
            AppMessage::DeleteCapture("cap-voice-1".to_owned()),
        );
        assert!(fx.contains(&AppEffect::MediaAudioStop));
        assert!(!state.audio_playback.is_active());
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
    fn todays_schedule_merges_events_and_open_tasks_due_today() {
        use chrono::{NaiveDate, NaiveTime};
        let now = NaiveDateTime::new(
            NaiveDate::from_ymd_opt(2026, 12, 7).expect("valid date"),
            NaiveTime::from_hms_opt(11, 0, 0).expect("valid time"),
        );
        let event = |id: &str, label: &str| SpaceEvent {
            id: id.to_owned(),
            title: format!("Event {id}"),
            time_label: label.to_owned(),
            location: "Studio".to_owned(),
        };
        let task = |id: &str, due_at: Option<&str>, status: TaskStatus| SpaceTask {
            id: id.to_owned(),
            title: format!("Task {id}"),
            due_label: String::new(),
            status,
            capture_id: None,
            priority: None,
            updated_at: None,
            due_at: due_at.map(str::to_owned),
        };
        let entries = todays_schedule(
            &[
                event("e-early", "Today 13:00"),
                event("e-late", "Today 16:30"),
                event("e-clockless", "Later"),
            ],
            &[
                task(
                    "t-morning",
                    Some("2026-12-07T08:30:00"),
                    TaskStatus::Upcoming,
                ),
                task(
                    "t-evening",
                    Some("2026-12-07T18:00:00"),
                    TaskStatus::Overdue,
                ),
                task("t-done", Some("2026-12-07T10:00:00"), TaskStatus::Completed),
                task(
                    "t-tomorrow",
                    Some("2026-12-08T09:00:00"),
                    TaskStatus::Upcoming,
                ),
                task("t-unstructured", None, TaskStatus::Upcoming),
            ],
            now,
        );
        let rows: Vec<(String, String, String)> = entries
            .iter()
            .map(|e| (e.time.clone(), e.title.clone(), e.label.clone()))
            .collect();
        assert_eq!(
            rows,
            vec![
                (
                    "08:30".to_owned(),
                    "Task t-morning".to_owned(),
                    "Task".to_owned()
                ),
                (
                    "Today 13:00".to_owned(),
                    "Event e-early".to_owned(),
                    "Studio".to_owned()
                ),
                (
                    "Today 16:30".to_owned(),
                    "Event e-late".to_owned(),
                    "Studio".to_owned()
                ),
                (
                    "18:00".to_owned(),
                    "Task t-evening".to_owned(),
                    "Task".to_owned()
                ),
                (
                    "Later".to_owned(),
                    "Event e-clockless".to_owned(),
                    "Studio".to_owned()
                ),
            ]
        );
        assert_eq!(
            entries
                .iter()
                .map(|e| e.event_id.clone())
                .collect::<Vec<Option<String>>>(),
            vec![
                None,
                Some("e-early".to_owned()),
                Some("e-late".to_owned()),
                None,
                Some("e-clockless".to_owned()),
            ],
            "event rows carry their event id; task rows do not"
        );
        assert!(todays_schedule(&[], &[], now).is_empty());
    }

    #[test]
    fn todays_schedule_for_state_uses_the_live_local_clock() {
        let state = boot();
        assert_eq!(
            todays_schedule_for_state(&state),
            todays_schedule(&state.events, &state.tasks, now_local())
        );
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
    fn live_clipboard_probe_flow_shows_banner_and_dedups_handled_text() {
        let mut state = boot();
        state.clipboard_preview = None;
        let fx = update_with_effects(&mut state, AppMessage::ClipboardProbeRequested);
        assert_eq!(fx, vec![AppEffect::ProbeClipboard { seq: 1 }]);
        update(
            &mut state,
            AppMessage::ClipboardProbeReady {
                seq: 1,
                result: Ok("  copied snippet \n".to_owned()),
            },
        );
        let preview = state.clipboard_preview.clone().expect("live banner");
        assert_eq!(preview.text, "copied snippet");
        assert_eq!(preview.source_label, "Clipboard");

        // Dismissed text stays gone while the clipboard content is unchanged.
        update(&mut state, AppMessage::DismissClipboardBanner);
        assert!(state.clipboard_preview.is_none());
        let _ = update_with_effects(&mut state, AppMessage::ClipboardProbeRequested);
        update(
            &mut state,
            AppMessage::ClipboardProbeReady {
                seq: 2,
                result: Ok("copied snippet".to_owned()),
            },
        );
        assert!(state.clipboard_preview.is_none(), "dismissed text dedups");

        // Changed clipboard content suggests again.
        let _ = update_with_effects(&mut state, AppMessage::ClipboardProbeRequested);
        update(
            &mut state,
            AppMessage::ClipboardProbeReady {
                seq: 3,
                result: Ok("new snippet".to_owned()),
            },
        );
        assert_eq!(
            state.clipboard_preview.as_ref().expect("new banner").text,
            "new snippet"
        );

        // Captured text dedups the same way.
        update(&mut state, AppMessage::CaptureClipboard);
        assert_eq!(state.clipboard_handled_text.as_deref(), Some("new snippet"));
        let _ = update_with_effects(&mut state, AppMessage::ClipboardProbeRequested);
        update(
            &mut state,
            AppMessage::ClipboardProbeReady {
                seq: 4,
                result: Ok("new snippet".to_owned()),
            },
        );
        assert!(state.clipboard_preview.is_none(), "captured text dedups");
    }

    #[test]
    fn stale_and_failed_clipboard_probe_replies_are_dropped() {
        let mut state = boot();
        state.clipboard_preview = None;
        state.clipboard_probe_seq = 5;
        update(
            &mut state,
            AppMessage::ClipboardProbeReady {
                seq: 4,
                result: Ok("stale".to_owned()),
            },
        );
        assert!(state.clipboard_preview.is_none(), "stale seq dropped");
        update(
            &mut state,
            AppMessage::ClipboardProbeReady {
                seq: 5,
                result: Err("no clipboard backend".to_owned()),
            },
        );
        assert!(
            state.clipboard_preview.is_none(),
            "probe failure stays quiet"
        );
    }

    #[test]
    fn focus_probe_is_skipped_while_auto_detect_is_off() {
        let mut state = boot();
        state.clipboard_suggest_enabled = false;
        let fx = update_with_effects(&mut state, AppMessage::ClipboardProbeRequested);
        assert!(fx.is_empty(), "no probe effect while disabled");
        assert_eq!(
            state.clipboard_probe_seq, 0,
            "disabled probe never advances seq"
        );
    }

    #[test]
    fn clipboard_auto_detect_toggle_persists_and_off_clears_banner() {
        let mut state = boot();
        assert!(state.clipboard_suggest_enabled, "toggle defaults on");
        let fx = update_with_effects(&mut state, AppMessage::SetClipboardSuggestEnabled(false));
        assert_eq!(fx, vec![AppEffect::StoreSaveClipboardSuggest { on: false }]);
        assert!(
            state.clipboard_preview.is_none(),
            "turning auto-detect off clears the banner"
        );
        let fx = update_with_effects(&mut state, AppMessage::SetClipboardSuggestEnabled(true));
        assert_eq!(fx, vec![AppEffect::StoreSaveClipboardSuggest { on: true }]);
        assert!(state.clipboard_suggest_enabled);
    }

    fn reminder_task(id: &str, due_at: Option<&str>, status: TaskStatus) -> SpaceTask {
        SpaceTask {
            id: id.to_owned(),
            title: format!("Remind {id}"),
            due_label: String::new(),
            status,
            capture_id: None,
            priority: None,
            updated_at: None,
            due_at: due_at.map(str::to_owned),
        }
    }

    /// Fixed wall clock for reminder tests (same pattern as
    /// [`todays_schedule`]'s explicit `now`): 2026-12-09 10:00 local.
    fn reminder_now() -> NaiveDateTime {
        parse_local_iso("2026-12-09T10:00:00").expect("fixed reminder now")
    }

    fn reminder_due_minutes(now: NaiveDateTime, minutes: i64) -> String {
        format_local_iso(now + Duration::minutes(minutes))
    }

    fn reminder_state(tasks: Vec<SpaceTask>) -> AppState {
        let mut state = boot();
        state.tasks = tasks;
        state.task_reminders_enabled = true;
        state
    }

    #[test]
    fn task_reminders_toggle_defaults_off_and_persists() {
        let mut state = boot();
        assert!(!state.task_reminders_enabled, "reminders default off");
        assert!(state.task_reminders_fired.is_empty());
        let fx = update_with_effects(&mut state, AppMessage::SetTaskRemindersEnabled(true));
        assert_eq!(fx, vec![AppEffect::StoreSaveTaskReminders { on: true }]);
        assert!(state.task_reminders_enabled);
        let fx = update_with_effects(&mut state, AppMessage::SetTaskRemindersEnabled(false));
        assert_eq!(fx, vec![AppEffect::StoreSaveTaskReminders { on: false }]);
        assert!(!state.task_reminders_enabled);
    }

    #[test]
    fn disabled_task_reminders_never_notify_even_with_due_task() {
        let now = reminder_now();
        let mut state = boot();
        state.tasks = vec![reminder_task(
            "t-due",
            Some(&reminder_due_minutes(now, 10)),
            TaskStatus::Upcoming,
        )];
        assert!(!state.task_reminders_enabled, "opt-in invariant");
        assert!(task_reminders_due(&state, now).is_empty());
        let fx = update_with_effects(&mut state, AppMessage::TaskReminderTick);
        assert!(fx.is_empty(), "disabled tick emits no effect");
        assert!(state.toast.is_none(), "disabled tick raises no toast");
        assert!(state.task_reminders_fired.is_empty());
    }

    #[test]
    fn task_reminder_window_spans_lead_30_and_grace_15_inclusive() {
        let now = reminder_now();
        let state = reminder_state(vec![
            reminder_task(
                "t-inside",
                Some(&reminder_due_minutes(now, 29)),
                TaskStatus::Upcoming,
            ),
            reminder_task(
                "t-lead-edge",
                Some(&reminder_due_minutes(now, 30)),
                TaskStatus::Upcoming,
            ),
            reminder_task(
                "t-too-early",
                Some(&reminder_due_minutes(now, 31)),
                TaskStatus::Upcoming,
            ),
            reminder_task(
                "t-grace-edge",
                Some(&reminder_due_minutes(now, -15)),
                TaskStatus::Overdue,
            ),
            reminder_task(
                "t-past-grace",
                Some(&reminder_due_minutes(now, -16)),
                TaskStatus::Overdue,
            ),
        ]);
        let ids: Vec<String> = task_reminders_due(&state, now)
            .into_iter()
            .map(|reminder| reminder.task_id)
            .collect();
        assert_eq!(ids, vec!["t-inside", "t-lead-edge", "t-grace-edge"]);
    }

    #[test]
    fn task_reminders_never_notify_completed_trashed_untimed_or_unparseable() {
        let now = reminder_now();
        let due = reminder_due_minutes(now, 10);
        let mut linked = reminder_task("t-linked", Some(&due), TaskStatus::Upcoming);
        linked.capture_id = Some("cap-dead".to_owned());
        let mut state = reminder_state(vec![
            reminder_task("t-done", Some(&due), TaskStatus::Completed),
            linked,
            reminder_task("t-untimed", None, TaskStatus::Upcoming),
            reminder_task("t-garbage", Some("someday soon"), TaskStatus::Upcoming),
            reminder_task("t-ok", Some(&due), TaskStatus::Upcoming),
        ]);
        state
            .trashed_captures
            .push(capture("cap-dead", "Trashed capture"));
        let ids: Vec<String> = task_reminders_due(&state, now)
            .into_iter()
            .map(|reminder| reminder.task_id)
            .collect();
        assert_eq!(
            ids,
            vec!["t-ok"],
            "only the open visible timed task qualifies"
        );
    }

    #[test]
    fn fired_task_reminder_pairs_never_reannounce_but_reschedules_may_fire() {
        let now = reminder_now();
        let due = reminder_due_minutes(now, 20);
        let mut state = reminder_state(vec![reminder_task("t", Some(&due), TaskStatus::Upcoming)]);
        let first = fire_task_reminders(&mut state, now);
        assert_eq!(first.len(), 1);
        assert!(
            state
                .task_reminders_fired
                .contains(&task_reminder_key("t", &due))
        );
        assert!(
            task_reminders_due(&state, now).is_empty(),
            "the same (task_id, due_at) pair never re-fires"
        );

        // A toggle round-trip keeps the fired key: re-enabling does not re-notify.
        update(&mut state, AppMessage::SetTaskRemindersEnabled(false));
        update(&mut state, AppMessage::SetTaskRemindersEnabled(true));
        assert!(
            task_reminders_due(&state, now).is_empty(),
            "off→on must not resurrect an announced pair"
        );

        // A reschedule is a new pair and announces again.
        let new_due = reminder_due_minutes(now, 5);
        state.tasks[0].due_at = Some(new_due.clone());
        let second = fire_task_reminders(&mut state, now);
        assert_eq!(second.len(), 1);
        assert!(
            state
                .task_reminders_fired
                .contains(&task_reminder_key("t", &new_due))
        );
    }

    #[test]
    fn task_reminder_tick_raises_info_toast_and_one_notify_effect_per_task() {
        // TaskReminderTick reads the live clock, so dues are placed relative
        // to `now_local()` — deterministic against any wall clock.
        let now = now_local();
        let mut state = reminder_state(vec![
            reminder_task(
                "t-a",
                Some(&reminder_due_minutes(now, 10)),
                TaskStatus::Upcoming,
            ),
            reminder_task(
                "t-b",
                Some(&reminder_due_minutes(now, 25)),
                TaskStatus::Overdue,
            ),
        ]);
        let fx = update_with_effects(&mut state, AppMessage::TaskReminderTick);
        assert_eq!(fx.len(), 2, "one OS notification effect per fired task");
        assert!(matches!(
            &fx[0],
            AppEffect::NotifyTaskDue { title, .. } if title == "Remind t-a"
        ));
        let toast = state.toast.clone().expect("global toast raised");
        assert_eq!(toast.tone, ToastTone::Info);
        assert!(toast.text.contains("2 tasks due soon"));
        assert_eq!(state.task_reminders_fired.len(), 2);

        // A second tick with nothing new: no effects and no toast replacement.
        let toast_id = state.toast.as_ref().expect("toast still up").id;
        let fx = update_with_effects(&mut state, AppMessage::TaskReminderTick);
        assert!(fx.is_empty(), "deduplicated tick emits nothing");
        assert_eq!(state.toast.as_ref().expect("toast unchanged").id, toast_id);
    }

    #[test]
    fn task_reminder_toast_copy_reads_single_and_multi() {
        assert_eq!(task_reminders_toast_text(&[]), "");
        let one = [TaskReminder {
            task_id: "t".to_owned(),
            title: "Pay rent".to_owned(),
            due_label: "Today 14:00".to_owned(),
            key: task_reminder_key("t", "2026-12-09T14:00:00"),
        }];
        assert_eq!(
            task_reminders_toast_text(&one),
            "Task due soon: Pay rent (Today 14:00)"
        );
        let many: Vec<TaskReminder> = (0..4)
            .map(|i| TaskReminder {
                task_id: format!("t{i}"),
                title: format!("Task {i}"),
                due_label: "Today 15:00".to_owned(),
                key: task_reminder_key(&format!("t{i}"), "2026-12-09T15:00:00"),
            })
            .collect();
        assert_eq!(
            task_reminders_toast_text(&many),
            "4 tasks due soon: Task 0 (Today 15:00), Task 1 (Today 15:00), Task 2 (Today 15:00), +1 more"
        );
    }

    #[test]
    fn workspace_loaded_hydrates_task_reminders_toggle() {
        let mut state = boot();
        let mut data = sample_local_data();
        data.task_reminders_enabled = true;
        let _ = update_with_effects(&mut state, AppMessage::WorkspaceLoaded(Ok(Box::new(data))));
        assert!(
            state.task_reminders_enabled,
            "persisted opt-in lands on load"
        );
        assert!(state.store_backed);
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
    fn image_lightbox_open_and_close_are_presentation_only() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::SelectCapture("cap-shot-1".to_owned()),
        );
        update(
            &mut state,
            AppMessage::OpenImageLightbox {
                path: "desk_blueprint".to_owned(),
                title: "Sample screenshot".to_owned(),
                caption: Some("Desk setup".to_owned()),
            },
        );
        let lightbox = state.image_lightbox.clone().expect("lightbox open");
        assert_eq!(lightbox.path, "desk_blueprint");
        assert_eq!(lightbox.title, "Sample screenshot");
        assert_eq!(lightbox.caption.as_deref(), Some("Desk setup"));
        // Presentation-only: raising the viewer queues no sync change.
        assert!(state.pending_changes.is_empty());
        update(&mut state, AppMessage::CloseImageLightbox);
        assert!(state.image_lightbox.is_none());
        // Closing the lightbox keeps the inspector selection intact.
        assert_eq!(state.selected_capture.as_deref(), Some("cap-shot-1"));
        assert!(!state.sync_status.connected);
    }

    #[test]
    fn close_overlay_closes_image_lightbox_before_every_other_tier() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::SelectCapture("cap-shot-1".to_owned()),
        );
        update(&mut state, AppMessage::ToggleQuickCapture);
        state.sidebar_mode = SidebarMode::Overlay;
        update(
            &mut state,
            AppMessage::OpenImageLightbox {
                path: "benchmark_chart".to_owned(),
                title: "Sample screenshot".to_owned(),
                caption: None,
            },
        );
        // Top tier: Esc closes ONLY the lightbox — modal, sidebar, and
        // inspector selection all survive.
        update(&mut state, AppMessage::CloseOverlay);
        assert!(state.image_lightbox.is_none());
        assert!(state.quick_capture_open);
        assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
        assert_eq!(state.selected_capture.as_deref(), Some("cap-shot-1"));
        // Second tier: the modal goes next.
        update(&mut state, AppMessage::CloseOverlay);
        assert!(!state.quick_capture_open);
        assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
        // Third tier: the sidebar overlay collapses.
        update(&mut state, AppMessage::CloseOverlay);
        assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
        // Fourth tier: the inspector is dismissed last.
        update(&mut state, AppMessage::CloseOverlay);
        assert_eq!(state.selected_capture, None);
        assert!(state.pending_changes.is_empty());
    }

    #[test]
    fn deselect_capture_clears_the_image_lightbox() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::SelectCapture("cap-shot-1".to_owned()),
        );
        update(
            &mut state,
            AppMessage::OpenImageLightbox {
                path: "desk_blueprint".to_owned(),
                title: "Sample screenshot".to_owned(),
                caption: Some("Desk setup".to_owned()),
            },
        );
        assert!(state.image_lightbox.is_some());
        update(&mut state, AppMessage::DeselectCapture);
        assert!(state.image_lightbox.is_none());
        assert_eq!(state.selected_capture, None);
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
                tags: Vec::new(),
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: "2026-12-07 10:00".to_owned(),
                created_at: Some("2026-12-07T10:00:00".to_owned()),
                deleted_at: None,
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
            tags: Vec::new(),
            links: Vec::new(),
            collection_ids: Vec::new(),
            related_ids: Vec::new(),
            created_label: "earlier".to_owned(),
            created_at: None,
            deleted_at: None,
        }
    }

    fn sample_local_data() -> LocalWorkspaceData {
        LocalWorkspaceData {
            hotkeys: HotkeyBindings::default(),
            global_hotkeys: GlobalHotkeyBindings::default(),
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
            trashed_captures: Vec::new(),
            clipboard_preview: Some(ClipboardPreview {
                text: "disk clipboard".to_owned(),
                source_label: "Clipboard · disk".to_owned(),
            }),
            theme: ThemeMode::Dark,
            extra_dark_preferred: false,
            sidebar_mode: SidebarMode::Hidden,
            reduced_motion: true,
            clipboard_suggest_enabled: true,
            task_reminders_enabled: false,
            ai_config: crate::app::AiConfigData::default(),
            managed_ai: crate::app::ManagedAiConfigData::default(),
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

    fn is_uuidv7(id: &str) -> bool {
        Uuid::parse_str(id).is_ok_and(|u| u.get_version() == Some(uuid::Version::SortRand))
    }

    #[test]
    fn new_local_entities_mint_uuidv7_ids() {
        // Every local mint path shares `new_local_id` (ADR-0008 §5):
        // notes, clipboard notes, voice captures, extracted/due tasks, and
        // manual collections all produce UUIDv7 (Version::SortRand).
        for _ in 0..8 {
            let id = super::new_local_id();
            assert!(is_uuidv7(&id), "{id} is not a UUIDv7 string");
        }

        let baseline = boot();
        let mut state = boot();
        // Quick capture with a due date mints a UUIDv7 capture and task.
        update(
            &mut state,
            AppMessage::QuickCaptureTitleChanged("Uuid idea".to_owned()),
        );
        update(
            &mut state,
            AppMessage::QuickCaptureDueChanged("tomorrow".to_owned()),
        );
        update(&mut state, AppMessage::QuickCaptureSave);
        let capture_id = state.captures.last().unwrap().id.clone();
        assert!(is_uuidv7(&capture_id), "capture id {capture_id}");
        assert!(
            state.tasks.iter().any(|t| is_uuidv7(&t.id)),
            "due task must carry a UUIDv7 id"
        );

        // Clipboard capture (mock handoff preview).
        update(&mut state, AppMessage::CaptureClipboard);
        assert!(is_uuidv7(&state.captures.last().unwrap().id.clone()));

        // Manual collection.
        update(
            &mut state,
            AppMessage::CreateCollection("Uuid pile".to_owned()),
        );
        let collection_id = state.collections.last().unwrap().id.clone();
        assert!(is_uuidv7(&collection_id), "collection id {collection_id}");

        // Sample/mock ids stay as they are — they are never re-minted, and
        // exactly the three new local entities were appended.
        assert!(!is_uuidv7(&state.captures[0].id));
        assert_eq!(state.captures.len(), baseline.captures.len() + 2);
        assert_eq!(state.tasks.len(), baseline.tasks.len() + 1);
        assert_eq!(state.collections.len(), baseline.collections.len() + 1);
        assert!(
            baseline
                .captures
                .iter()
                .all(|c| !is_uuidv7(&c.id) && c.collection_ids.iter().all(|id| !is_uuidv7(id)))
        );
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
        let quick_id = state.captures.last().unwrap().id.clone();
        assert!(is_uuidv7(&quick_id), "quick capture id {quick_id}");
        assert!(
            matches!(&fx[0], AppEffect::StoreSaveCapture { capture } if capture.id == quick_id)
        );

        let fx = update_with_effects(&mut state, AppMessage::CaptureClipboard);
        let clipboard_id = state.captures.last().unwrap().id.clone();
        assert!(
            is_uuidv7(&clipboard_id),
            "clipboard capture id {clipboard_id}"
        );
        assert!(
            matches!(&fx[0], AppEffect::StoreSaveCapture { capture } if capture.id == clipboard_id)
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

        let fx = update_with_effects(&mut state, AppMessage::DeleteCapture(quick_id.clone()));
        assert_eq!(
            fx,
            vec![AppEffect::StoreDeleteCapture {
                capture_id: quick_id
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
    fn delete_event_removes_from_state_and_refuses_when_connected() {
        let mut state = boot();
        let fx = update_with_effects(&mut state, AppMessage::DeleteEvent("evt-1".to_owned()));
        assert_eq!(
            fx,
            vec![AppEffect::StoreDeleteEvent {
                event_id: "evt-1".to_owned()
            }]
        );
        assert!(!state.events.iter().any(|e| e.id == "evt-1"));
        // Unknown ids are honest no-ops.
        assert!(
            update_with_effects(&mut state, AppMessage::DeleteEvent("nope".to_owned())).is_empty()
        );
        // Connected refusal: honest banner, no destructive local effect.
        state.sync_status.connected = true;
        let fx = update_with_effects(&mut state, AppMessage::DeleteEvent("evt-2".to_owned()));
        assert!(fx.is_empty());
        assert!(state.mcp_error.is_some());
        assert!(state.events.iter().any(|e| e.id == "evt-2"));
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
            tags: Vec::new(),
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
            tags: Vec::new(),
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
            whisper_base_url: "http://127.0.0.1:18178/v1".to_owned(),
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
    fn package_download_request_forwards_custom_engine_bins() {
        let mut state = boot();
        state.managed_ai.custom_llama_bin = Some("/opt/oe-bin/llama-server".to_owned());
        state.managed_ai.custom_whisper_bin = Some("/opt/oe-bin/whisper-cli".to_owned());
        let fx = update_with_effects(
            &mut state,
            AppMessage::AiDownloadPresetRequested(crate::services::ModelPreset::Balanced),
        );
        assert!(state.ai_download_active.is_some());
        assert!(state.ai_managed_error.is_none());
        assert!(matches!(
            fx.as_slice(),
            [AppEffect::AiDownloadPreset {
                preset: crate::services::ModelPreset::Balanced,
                custom_llama_bin: Some(llama_path),
                custom_whisper_bin: Some(path),
            }] if llama_path == "/opt/oe-bin/llama-server" && path == "/opt/oe-bin/whisper-cli"
        ));
        let fx = update_with_effects(&mut state, AppMessage::AiDownloadCompleted(Ok(())));
        assert_eq!(state.ai_download_active, None);
        assert!(matches!(
            fx.as_slice(),
            [AppEffect::AiRefreshManagedStatus { .. }]
        ));
    }

    #[test]
    fn package_download_failure_surfaces_actionable_error() {
        let mut state = boot();
        update_with_effects(
            &mut state,
            AppMessage::AiDownloadPresetRequested(crate::services::ModelPreset::Lite),
        );
        let fx = update_with_effects(
            &mut state,
            AppMessage::AiDownloadCompleted(Err("cmake is not installed".to_owned())),
        );
        assert_eq!(state.ai_download_active, None);
        assert_eq!(
            state.ai_managed_error.as_deref(),
            Some("cmake is not installed")
        );
        assert!(fx.is_empty());
    }

    #[test]
    fn managed_runtime_defaults_to_managed_balanced_auto() {
        let state = boot();
        assert_eq!(state.managed_ai, ManagedAiConfigData::default());
        assert_eq!(
            state.managed_ai.mode,
            crate::services::AiRuntimeMode::Managed
        );
        assert_eq!(
            state.managed_ai.preset,
            crate::services::ModelPreset::Balanced
        );
        assert_eq!(
            state.managed_ai.compute_target,
            crate::services::ComputeTarget::Auto
        );
        assert!(!state.managed_ai.keep_warm);
        assert_eq!(state.managed_ai_status, None);
        assert_eq!(state.ai_download_active, None);
        assert_eq!(state.ai_managed_error, None);
    }

    #[test]
    fn managed_config_change_persists_through_store_effect() {
        let mut state = boot();
        let config = ManagedAiConfigData {
            mode: crate::services::AiRuntimeMode::External,
            preset: crate::services::ModelPreset::Quality,
            keep_warm: true,
            custom_llama_bin: Some("/opt/llama-server".to_owned()),
            custom_whisper_model: Some("/home/user/models/whisper.ggml.bin".to_owned()),
            ..ManagedAiConfigData::default()
        };
        let fx = update_with_effects(
            &mut state,
            AppMessage::AiManagedConfigChanged(Box::new(config.clone())),
        );
        assert_eq!(state.managed_ai, config);
        assert_eq!(
            crate::services::ManagedAiConfig::from(&state.managed_ai)
                .custom_whisper_model
                .as_deref(),
            Some("/home/user/models/whisper.ggml.bin"),
            "custom STT path reaches the supervisor config"
        );
        assert!(matches!(
            fx.as_slice(),
            [
                AppEffect::StoreSaveManagedAiConfig { .. },
                AppEffect::AiSetKeepWarm { .. }
            ]
        ));
    }

    #[test]
    fn managed_keep_warm_toggle_reaches_the_live_supervisor_without_a_capture() {
        let mut state = boot();
        let fx = update_with_effects(
            &mut state,
            AppMessage::AiManagedConfigChanged(Box::new(ManagedAiConfigData {
                keep_warm: true,
                ..ManagedAiConfigData::default()
            })),
        );
        assert!(state.managed_ai.keep_warm);
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, AppEffect::AiSetKeepWarm { enabled: true })),
            "the Settings keep_warm toggle must mirror into the supervisor immediately, \
             so a ticking idle watcher stops before the next capture"
        );
    }

    #[test]
    fn managed_download_cancel_and_completion_lifecycle() {
        let mut state = boot();
        let fx = update_with_effects(
            &mut state,
            AppMessage::AiDownloadPresetRequested(crate::services::ModelPreset::Lite),
        );
        assert_eq!(
            state
                .ai_download_active
                .as_ref()
                .map(|(label, _)| label.as_str()),
            Some("Lite")
        );
        assert!(matches!(
            fx.as_slice(),
            [AppEffect::AiDownloadPreset { .. }]
        ));
        let fx = update_with_effects(&mut state, AppMessage::AiCancelDownloadRequested);
        assert!(matches!(fx.as_slice(), [AppEffect::AiCancelDownload]));
        let fx = update_with_effects(&mut state, AppMessage::AiDownloadCompleted(Ok(())));
        assert_eq!(state.ai_download_active, None);
        assert_eq!(state.ai_managed_error, None);
        assert!(matches!(
            fx.as_slice(),
            [AppEffect::AiRefreshManagedStatus { .. }]
        ));
        update_with_effects(
            &mut state,
            AppMessage::AiDownloadCompleted(Err("download cancelled".to_owned())),
        );
        assert_eq!(state.ai_download_active, None);
        assert_eq!(
            state.ai_managed_error.as_deref(),
            Some("download cancelled")
        );
    }

    #[test]
    fn ai_advanced_card_toggle_starts_collapsed_and_is_view_only() {
        let mut state = boot();
        // Mobile parity: the Engine configuration card leads collapsed.
        assert!(!state.ai_advanced_expanded);
        let config = state.managed_ai.clone();

        let fx = update_with_effects(&mut state, AppMessage::ToggleAiAdvancedExpanded);
        assert!(fx.is_empty(), "disclosing the card must dispatch nothing");
        assert!(state.ai_advanced_expanded);
        assert_eq!(state.managed_ai, config, "no config write on toggle");

        let fx = update_with_effects(&mut state, AppMessage::ToggleAiAdvancedExpanded);
        assert!(fx.is_empty());
        assert!(!state.ai_advanced_expanded);
    }

    #[test]
    fn managed_start_stop_and_delete_emit_ai_effects() {
        let mut state = boot();
        let fx = update_with_effects(&mut state, AppMessage::AiStartManagedRequested);
        assert!(matches!(fx.as_slice(), [AppEffect::AiStartManaged { .. }]));
        let fx = update_with_effects(&mut state, AppMessage::AiStopManagedRequested);
        assert!(matches!(fx.as_slice(), [AppEffect::AiStopManaged { .. }]));
        let fx = update_with_effects(
            &mut state,
            AppMessage::AiDeletePresetRequested(crate::services::ModelPreset::Lite),
        );
        assert!(matches!(fx.as_slice(), [AppEffect::AiDeletePreset { .. }]));
        assert_eq!(
            state
                .ai_download_active
                .as_ref()
                .map(|(label, _)| label.as_str()),
            Some("Deleting Lite")
        );
        update_with_effects(
            &mut state,
            AppMessage::AiManagedStatusLoaded(Box::new(ManagedAiStatusData::from(
                crate::services::ManagedAiSnapshot {
                    total_ram_mb: 16_000,
                    available_ram_mb: 9_000,
                    gpu_summary: "no GPU detected".to_owned(),
                    free_vram_mb: 0,
                    tier_label: "Constrained".to_owned(),
                    suggested_preset_id: "balanced".to_owned(),
                    recommendation_reason: "no usable GPU VRAM".to_owned(),
                    llama_bin_found: false,
                    whisper_bin_found: false,
                    llm_state: crate::services::EngineRunState::Idle,
                    whisper_state: crate::services::EngineRunState::Idle,
                    presets: Vec::new(),
                    custom_ready: false,
                },
            ))),
        );
        assert_eq!(
            state
                .managed_ai_status
                .as_ref()
                .map(|s| s.snapshot.tier_label.as_str()),
            Some("Constrained")
        );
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
                managed: Box::new(ManagedAiConfigData::default()),
            }
            .family(),
            EffectFamily::Ai
        );
        assert_eq!(
            AppEffect::AiRefreshManagedStatus {
                config: Box::new(ManagedAiConfigData::default())
            }
            .family(),
            EffectFamily::Ai
        );
        assert_eq!(AppEffect::AiCancelDownload.family(), EffectFamily::Ai);
        assert_eq!(
            AppEffect::AiStartManaged {
                managed: Box::new(ManagedAiConfigData::default()),
                base: Box::new(AiConfigData::default()),
            }
            .family(),
            EffectFamily::Ai
        );
        assert_eq!(
            AppEffect::StoreSaveManagedAiConfig {
                config: Box::new(ManagedAiConfigData::default())
            }
            .family(),
            EffectFamily::Store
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

    #[test]
    fn ai_capture_tags_propagate_and_auto_related_linking_ranks_top_three() {
        let mut state = boot();
        // Deterministic fixture: one double-tag candidate, two single-tag
        // candidates (id tie-broken into the top-3 slots), a third single-tag
        // candidate beyond the cap, an untagged distractor, and the target.
        let mut zeta = capture("cap-zeta", "Zeta");
        zeta.tags = vec!["design".to_owned(), "meeting".to_owned()];
        let mut alpha = capture("cap-alpha", "Alpha");
        alpha.tags = vec!["meeting".to_owned()];
        let mut beta = capture("cap-beta", "Beta");
        beta.tags = vec!["design".to_owned()];
        let mut gamma = capture("cap-gamma", "Gamma");
        gamma.tags = vec!["meeting".to_owned()];
        let untagged = capture("cap-delta", "Delta");
        let mut target = capture("cap-target", "Target");
        target.tags = vec!["stale".to_owned()];
        target.related_ids = vec!["cap-note-1".to_owned()];
        for candidate in [zeta, alpha, beta, gamma, untagged, target.clone()] {
            state.captures.push(candidate);
        }
        let processed = AiProcessedCapture {
            capture_id: "cap-target".to_owned(),
            title: "Design sync recap".to_owned(),
            summary: "Recap of the design sync.".to_owned(),
            body: "Recap of the design sync.".to_owned(),
            transcript: None,
            image_asset: None,
            ai_status: "completed".to_owned(),
            ai_discarded_image: false,
            extracted_tasks: Vec::new(),
            tags: vec!["design".to_owned(), "meeting".to_owned()],
        };
        let fx = update_with_effects(
            &mut state,
            AppMessage::AiCaptureProcessed(Box::new(processed)),
        );
        let target = state
            .captures
            .iter()
            .find(|c| c.id == "cap-target")
            .expect("target capture");
        assert_eq!(target.tags, vec!["design".to_owned(), "meeting".to_owned()]);
        // Ranking: cap-zeta (2 shared tags) first, then cap-alpha < cap-beta
        // by id; cap-gamma falls out of the cap, cap-delta never shares a tag,
        // and the pre-existing relation survives the merge.
        assert_eq!(
            target.related_ids,
            vec![
                "cap-note-1".to_owned(),
                "cap-zeta".to_owned(),
                "cap-alpha".to_owned(),
                "cap-beta".to_owned(),
            ]
        );
        // The store update carries tags + merged relations so capture_tags
        // and capture_relations persist exactly what the core decided.
        assert!(matches!(&fx[0], AppEffect::StoreSaveCapture { capture }
                if capture.tags == target.tags && capture.related_ids == target.related_ids));
    }

    #[test]
    fn ai_capture_fallback_tags_keep_existing_tags_and_add_no_links() {
        let mut state = boot();
        let mut keeper = capture("cap-keeper", "Keeper");
        keeper.tags = vec!["design".to_owned()];
        state.captures.push(keeper);
        let mut target = capture("cap-target", "Target");
        target.tags = vec!["meeting".to_owned()];
        state.captures.push(target);
        let processed = AiProcessedCapture {
            capture_id: "cap-target".to_owned(),
            title: "T".to_owned(),
            summary: "s".to_owned(),
            body: "b".to_owned(),
            transcript: None,
            image_asset: None,
            ai_status: "fallback".to_owned(),
            ai_discarded_image: true,
            extracted_tasks: Vec::new(),
            tags: Vec::new(),
        };
        update_with_effects(
            &mut state,
            AppMessage::AiCaptureProcessed(Box::new(processed)),
        );
        let target = state
            .captures
            .iter()
            .find(|c| c.id == "cap-target")
            .expect("target capture");
        assert_eq!(target.tags, vec!["meeting".to_owned()]);
        assert_eq!(target.related_ids, Vec::<String>::new());
    }

    #[test]
    fn smart_collections_match_tag_hash_and_voice_rules_case_insensitively() {
        let mut state = boot();
        for (id, tags) in [
            ("cap-note-1", vec!["Design".to_owned()]),
            ("cap-shot-1", vec!["meeting".to_owned()]),
        ] {
            if let Some(capture) = state.captures.iter_mut().find(|c| c.id == id) {
                capture.tags = tags;
            }
        }
        let mut audio = capture("cap-audio-x", "Voice memo with a recording path");
        audio.audio_path = Some("/tmp/voice-2.wav".to_owned());
        state.captures.push(audio);
        state.collections.push(Collection {
            id: "col-design".to_owned(),
            name: "Design".to_owned(),
            smart: true,
            rule: Some("tag:DESIGN".to_owned()),
            capture_ids: Vec::new(),
        });
        state.collections.push(Collection {
            id: "col-meet".to_owned(),
            name: "Meetings".to_owned(),
            smart: true,
            rule: Some("#meeting".to_owned()),
            capture_ids: Vec::new(),
        });
        state.collections.push(Collection {
            id: "col-voice".to_owned(),
            name: "Voice".to_owned(),
            smart: true,
            rule: Some("voice memos".to_owned()),
            capture_ids: Vec::new(),
        });
        let ids = |collection_id: &str| {
            captures_in_collection(&state, collection_id)
                .iter()
                .map(|c| c.id.clone())
                .collect::<Vec<_>>()
        };
        assert!(ids("col-design").contains(&"cap-note-1".to_owned()));
        assert!(ids("col-meet").contains(&"cap-shot-1".to_owned()));
        assert!(!ids("col-meet").contains(&"cap-note-1".to_owned()));
        let voice = ids("col-voice");
        assert!(voice.contains(&"cap-voice-1".to_owned()));
        assert!(voice.contains(&"cap-audio-x".to_owned()));
    }

    #[test]
    fn search_captures_matches_tag_substrings_case_insensitively() {
        let mut state = boot();
        if let Some(note) = state.captures.iter_mut().find(|c| c.id == "cap-note-1") {
            note.tags = vec!["gyrate".to_owned()];
        }
        let hits = search_captures(&state, "GYRAT");
        assert!(hits.iter().any(|c| c.id == "cap-note-1"));
        assert!(
            !search_captures(&state, "gyratnope")
                .iter()
                .any(|c| c.id == "cap-note-1")
        );
    }

    #[test]
    fn search_by_tag_opens_the_overlay_and_prefills_the_query() {
        let mut state = boot();
        let fx = update_with_effects(&mut state, AppMessage::SearchByTag("design".to_owned()));
        assert!(state.search_open);
        assert_eq!(state.search_query, "design");
        assert_eq!(state.search_selected_index, 0);
        assert!(matches!(&fx[0], AppEffect::StoreSearch { query, .. } if query == "design"));
        // Already open: the chip prefills without closing or toggling.
        let fx = update_with_effects(&mut state, AppMessage::SearchByTag("meeting".to_owned()));
        assert!(state.search_open);
        assert_eq!(state.search_query, "meeting");
        assert!(
            fx.iter()
                .any(|e| matches!(e, AppEffect::StoreSearch { .. }))
        );
    }

    #[test]
    fn export_backup_request_is_single_flight_until_finished() {
        let mut state = boot();
        assert!(!state.export_in_progress);
        assert!(state.last_export_result.is_none());
        let fx = update_with_effects(&mut state, AppMessage::ExportBackupRequested);
        assert!(state.export_in_progress);
        assert!(matches!(
            &fx[fx.len() - 1],
            AppEffect::StoreExportBackup { exports_root, include_media: true } if exports_root.is_none()
        ));
        assert!(state.backup_include_media, "media sidecar defaults ON");
        assert_eq!(fx.len(), 1);
        // Re-click while in flight: no duplicate effect, flag stays raised.
        let fx = update_with_effects(&mut state, AppMessage::ExportBackupRequested);
        assert!(fx.is_empty());
        assert!(state.export_in_progress);
    }

    #[test]
    fn export_backup_success_records_path_and_allows_retry() {
        let mut state = boot();
        update_with_effects(&mut state, AppMessage::ExportBackupRequested);
        let outcome = BackupExportOutcome {
            folder: "/data/exports/essencia-backup-20261209-101500".to_owned(),
            media_referenced: 3,
            media_exported: 2,
            media_skipped: 1,
        };
        update(
            &mut state,
            AppMessage::ExportBackupFinished(Ok(outcome.clone())),
        );
        assert!(!state.export_in_progress);
        assert_eq!(state.last_export_result, Some(Ok(outcome)));
        assert!(state.status.contains("essencia-backup-20261209-101500"));
        // Finished clears the guard so a new request is accepted again.
        let fx = update_with_effects(&mut state, AppMessage::ExportBackupRequested);
        assert_eq!(fx.len(), 1);
        assert!(state.export_in_progress);
        // The next attempt clears the previous outcome up front.
        assert!(state.last_export_result.is_none());
    }

    #[test]
    fn export_backup_failure_records_reason_and_clears_guard() {
        let mut state = boot();
        update_with_effects(&mut state, AppMessage::ExportBackupRequested);
        update(
            &mut state,
            AppMessage::ExportBackupFinished(Err(
                "create export folder failed: permission denied".to_owned()
            )),
        );
        assert!(!state.export_in_progress);
        assert_eq!(
            state.last_export_result,
            Some(Err(
                "create export folder failed: permission denied".to_owned()
            ))
        );
    }

    #[test]
    fn backup_import_request_gates_on_path_and_single_flight() {
        let mut state = boot();
        assert!(state.backup_include_media, "media sidecar defaults ON");
        // Empty path draft never fires an import effect.
        let fx = update_with_effects(&mut state, AppMessage::ImportBackupRequested);
        assert!(fx.is_empty());
        assert!(!state.import_in_progress);
        // Toggle round-trips.
        update(&mut state, AppMessage::BackupIncludeMediaToggled(false));
        assert!(!state.backup_include_media);
        update(&mut state, AppMessage::BackupIncludeMediaToggled(true));
        assert!(state.backup_include_media);
        // Path + request fires exactly one import effect; re-clicks are ignored.
        update(
            &mut state,
            AppMessage::BackupImportPathChanged("/data/backup".to_owned()),
        );
        let fx = update_with_effects(&mut state, AppMessage::ImportBackupRequested);
        assert!(state.import_in_progress);
        assert!(fx.iter().any(|e| matches!(
            e,
            AppEffect::StoreImportBackup { path } if path == "/data/backup"
        )));
        let fx = update_with_effects(&mut state, AppMessage::ImportBackupRequested);
        assert!(fx.is_empty());
        // Success records honest counts and schedules a workspace reload.
        let fx = update_with_effects(
            &mut state,
            AppMessage::ImportBackupFinished(Ok(BackupImportOutcome {
                captures: 2,
                trashed_captures: 0,
                tasks: 1,
                collections: 1,
                events: 0,
                media_referenced: 4,
                media_imported: 3,
                media_skipped: 1,
            })),
        );
        assert!(!state.import_in_progress);
        assert!(fx.contains(&AppEffect::StoreReloadWorkspace));
        assert!(state.status.contains("Imported 2 captures"));
        assert!(state.status.contains("media 3/4 files"));
    }

    #[test]
    fn trash_capture_hides_capture_and_linked_task_visibility() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::SelectCapture("cap-shot-1".to_owned()),
        );
        let fx = update_with_effects(
            &mut state,
            AppMessage::TrashCapture("cap-shot-1".to_owned()),
        );
        assert!(fx.contains(&AppEffect::StoreTrashCapture {
            capture_id: "cap-shot-1".to_owned()
        }));
        assert_eq!(state.captures.len(), 27);
        assert_eq!(state.trashed_captures.len(), 1);
        assert_eq!(state.trashed_captures[0].id, "cap-shot-1");
        assert!(state.trashed_captures[0].deleted_at.is_some());
        assert!(state.selected_capture.is_none());
        assert_eq!(state.pending_changes.last().unwrap().kind, "capture-trash");
        // Linked tasks stay in state.tasks but are hidden until restore.
        assert_eq!(state.tasks.len(), 12);
        assert_eq!(visible_tasks(&state).len(), 10);
        assert!(
            tasks_for_capture(&state, "cap-shot-1")
                .iter()
                .all(|t| task_hidden_by_trash(&state, t))
        );
        // Trash keeps memberships/related edges; only visibility drops out.
        assert!(
            state
                .collections
                .iter()
                .find(|c| c.id == "col-manual-1")
                .unwrap()
                .capture_ids
                .contains(&"cap-shot-1".to_owned())
        );
        assert_eq!(captures_in_collection(&state, "col-manual-1").len(), 2);
    }

    #[test]
    fn trash_unknown_capture_is_noop() {
        let mut state = boot();
        let before = state.clone();
        update(&mut state, AppMessage::TrashCapture("nope".to_owned()));
        assert_eq!(state, before);
    }

    #[test]
    fn restore_capture_reveals_capture_and_linked_tasks_again() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::TrashCapture("cap-shot-1".to_owned()),
        );
        update(
            &mut state,
            AppMessage::RestoreCapture("cap-shot-1".to_owned()),
        );
        assert_eq!(state.captures.len(), 28);
        assert!(state.trashed_captures.is_empty());
        assert!(state.captures.iter().any(|c| c.id == "cap-shot-1"));
        assert!(
            state
                .captures
                .iter()
                .find(|c| c.id == "cap-shot-1")
                .unwrap()
                .deleted_at
                .is_none()
        );
        assert_eq!(visible_tasks(&state).len(), 12);
        let fx = update_with_effects(&mut state, AppMessage::RestoreCapture("nope".to_owned()));
        assert!(fx.is_empty());
        assert_eq!(
            state.pending_changes.last().unwrap().kind,
            "capture-restore"
        );
    }

    #[test]
    fn permanently_delete_capture_purges_trashed_capture_everywhere() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::TrashCapture("cap-shot-1".to_owned()),
        );
        update(
            &mut state,
            AppMessage::PermanentlyDeleteCapture("cap-shot-1".to_owned()),
        );
        assert!(state.trashed_captures.is_empty());
        assert!(!state.captures.iter().any(|c| c.id == "cap-shot-1"));
        assert_eq!(state.tasks.len(), 10);
        for collection in &state.collections {
            assert!(!collection.capture_ids.iter().any(|id| id == "cap-shot-1"));
        }
        assert!(
            !state
                .captures
                .iter()
                .any(|c| c.related_ids.iter().any(|r| r == "cap-shot-1"))
        );
        let fx = update_with_effects(
            &mut state,
            AppMessage::PermanentlyDeleteCapture("cap-shot-1".to_owned()),
        );
        assert!(fx.is_empty(), "unknown purge stays quiet");
        assert_eq!(state.pending_changes.last().unwrap().kind, "capture-purge");
    }

    #[test]
    fn empty_trash_requires_confirmation() {
        let mut state = boot();
        update(&mut state, AppMessage::RequestEmptyTrash);
        assert!(
            !state.confirming_empty_trash,
            "empty Trash cannot raise the dialog"
        );
        update(
            &mut state,
            AppMessage::TrashCapture("cap-shot-1".to_owned()),
        );
        update(&mut state, AppMessage::TrashCapture("cap-web-1".to_owned()));
        assert_eq!(state.trashed_captures.len(), 2);
        update(&mut state, AppMessage::RequestEmptyTrash);
        assert!(state.confirming_empty_trash);
        update(&mut state, AppMessage::CancelEmptyTrash);
        assert!(!state.confirming_empty_trash);
        assert_eq!(state.trashed_captures.len(), 2, "cancel keeps Trash rows");
        update(&mut state, AppMessage::RequestEmptyTrash);
        let fx = update_with_effects(&mut state, AppMessage::ConfirmEmptyTrash);
        assert!(fx.contains(&AppEffect::StoreEmptyTrash));
        assert!(!state.confirming_empty_trash);
        assert!(state.trashed_captures.is_empty());
        assert_eq!(state.pending_changes.last().unwrap().kind, "trash-empty");
    }

    #[test]
    fn inline_edit_lifecycle_updates_and_persists_title_and_body() {
        let mut state = boot();
        let original = state
            .captures
            .iter()
            .find(|c| c.id == "cap-note-1")
            .unwrap()
            .title
            .clone();
        assert!(state.selected_capture.is_none());
        update(
            &mut state,
            AppMessage::StartEditCapture("cap-note-1".to_owned()),
        );
        assert_eq!(state.selected_capture.as_deref(), Some("cap-note-1"));
        assert_eq!(state.editing_capture_id.as_deref(), Some("cap-note-1"));
        assert!(state.edit_title_draft == original);
        update(&mut state, AppMessage::EditTitleChanged(String::new()));
        update(
            &mut state,
            AppMessage::EditBodyChanged("Draft only".to_owned()),
        );
        let fx = update_with_effects(&mut state, AppMessage::SaveCaptureEdit);
        // An empty title draft keeps the stored title.
        assert!(fx.contains(&AppEffect::StoreUpdateCaptureContent {
            capture_id: "cap-note-1".to_owned(),
            title: String::new(),
            body: "Draft only".to_owned(),
        }));
        let capture = state
            .captures
            .iter()
            .find(|c| c.id == "cap-note-1")
            .unwrap();
        assert_eq!(capture.title, original);
        assert_eq!(capture.body, "Draft only");
        assert!(state.editing_capture_id.is_none());
        assert!(state.edit_title_draft.is_empty() && state.edit_body_draft.is_empty());

        update(
            &mut state,
            AppMessage::StartEditCapture("cap-note-1".to_owned()),
        );
        update(
            &mut state,
            AppMessage::EditTitleChanged("Renamed note".to_owned()),
        );
        update(
            &mut state,
            AppMessage::EditBodyChanged("Edited body".to_owned()),
        );
        update(&mut state, AppMessage::SaveCaptureEdit);
        let capture = state
            .captures
            .iter()
            .find(|c| c.id == "cap-note-1")
            .unwrap();
        assert_eq!(capture.title, "Renamed note");
        assert_eq!(capture.body, "Edited body");
        assert_eq!(state.pending_changes.last().unwrap().kind, "capture-edit");
    }

    #[test]
    fn cancel_capture_edit_discards_drafts_and_unknown_start_is_noop() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::StartEditCapture("cap-note-1".to_owned()),
        );
        update(
            &mut state,
            AppMessage::EditTitleChanged("Never saved".to_owned()),
        );
        update(&mut state, AppMessage::CancelCaptureEdit);
        assert!(state.editing_capture_id.is_none());
        assert!(state.edit_title_draft.is_empty());
        assert!(
            state
                .captures
                .iter()
                .find(|c| c.id == "cap-note-1")
                .unwrap()
                .title
                != "Never saved"
        );
        let before = state.clone();
        update(&mut state, AppMessage::StartEditCapture("nope".to_owned()));
        assert_eq!(state, before);
        update(
            &mut state,
            AppMessage::EditTitleChanged("ignored".to_owned()),
        );
        assert_eq!(state, before);
    }

    #[test]
    fn context_menu_lifecycle_anchors_at_cursor_and_toggles_share() {
        let mut state = boot();
        update(&mut state, AppMessage::CursorMoved { x: 120.0, y: 80.0 });
        assert_eq!(state.cursor_position, (120.0, 80.0));
        update(
            &mut state,
            AppMessage::OpenContextMenu(ContextMenuTarget::Capture("cap-note-1".to_owned())),
        );
        let menu = state.context_menu.clone().expect("menu opened");
        assert_eq!(menu.anchor, (120.0, 80.0));
        assert!(!menu.share_expanded);
        update(&mut state, AppMessage::ToggleContextShareSubmenu);
        assert!(state.context_menu.as_ref().unwrap().share_expanded);
        update(&mut state, AppMessage::CloseContextMenu);
        assert!(state.context_menu.is_none());
        let before = state.clone();
        update(
            &mut state,
            AppMessage::OpenContextMenu(ContextMenuTarget::Collection("nope".to_owned())),
        );
        assert_eq!(state, before, "unknown collection target ignored");
        update(&mut state, AppMessage::ToggleContextShareSubmenu);
        assert_eq!(state, before, "share toggle is a no-op with no menu");
        update(
            &mut state,
            AppMessage::OpenContextMenu(ContextMenuTarget::Collection("col-manual-1".to_owned())),
        );
        assert!(state.context_menu.is_some());
        // A trashed capture can still be targeted (restore/purge menu).
        update(
            &mut state,
            AppMessage::TrashCapture("cap-shot-1".to_owned()),
        );
        update(
            &mut state,
            AppMessage::OpenContextMenu(ContextMenuTarget::Capture("cap-shot-1".to_owned())),
        );
        assert!(state.context_menu.is_some());
        // Trashing a targeted capture closes its menu.
        update(
            &mut state,
            AppMessage::OpenContextMenu(ContextMenuTarget::Capture("cap-web-1".to_owned())),
        );
        update(&mut state, AppMessage::TrashCapture("cap-web-1".to_owned()));
        assert!(state.context_menu.is_none());
    }

    #[test]
    fn copy_capture_and_collection_as_close_the_menu_and_report_status() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::OpenContextMenu(ContextMenuTarget::Capture("cap-note-1".to_owned())),
        );
        update(
            &mut state,
            AppMessage::CopyCaptureAs {
                capture_id: "cap-note-1".to_owned(),
                format: ShareFormat::Markdown,
            },
        );
        assert!(state.context_menu.is_none());
        assert!(state.status.contains("Markdown"));
        update(
            &mut state,
            AppMessage::OpenContextMenu(ContextMenuTarget::Collection("col-manual-1".to_owned())),
        );
        update(
            &mut state,
            AppMessage::CopyCollectionAs {
                collection_id: "col-manual-1".to_owned(),
                format: ShareFormat::Plaintext,
            },
        );
        assert!(state.context_menu.is_none());
        assert!(state.status.contains("Plain Text"));
        let before = state.clone();
        update(
            &mut state,
            AppMessage::CopyCaptureAs {
                capture_id: "nope".to_owned(),
                format: ShareFormat::Plaintext,
            },
        );
        assert_eq!(state, before, "unknown copy target is a noop");
    }

    fn share_capture() -> Capture {
        Capture {
            id: "cap-share".to_owned(),
            kind: CaptureKind::Web,
            title: "Launch checklist".to_owned(),
            summary: "Ship checklist".to_owned(),
            body: "Step 1\nStep 2".to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            audio_path: None,
            transcript: None,
            ai_status: crate::services::DEFAULT_AI_STATUS.to_owned(),
            ai_discarded_image: false,
            tags: vec!["launch".to_owned(), "ghoul".to_owned()],
            links: vec![ExtractedLink {
                url: "https://example.com/x".to_owned(),
                title: "Doc".to_owned(),
                domain: "example.com".to_owned(),
            }],
            collection_ids: Vec::new(),
            related_ids: Vec::new(),
            created_label: "2 hours ago".to_owned(),
            created_at: None,
            deleted_at: None,
        }
    }

    #[test]
    fn share_formatters_render_plaintext_and_markdown_for_captures() {
        let capture = share_capture();
        let plaintext = format_capture_share_text(&capture, ShareFormat::Plaintext);
        assert!(plaintext.starts_with("Launch checklist\nweb · 2 hours ago\n\nStep 1\nStep 2"));
        assert!(plaintext.contains("\n\nTags: launch, ghoul"));
        assert!(plaintext.contains("- https://example.com/x (Doc)"));
        let markdown = format_capture_share_text(&capture, ShareFormat::Markdown);
        assert!(
            markdown.starts_with("# Launch checklist\n\n*web · 2 hours ago*\n\nStep 1\nStep 2")
        );
        assert!(markdown.contains("**Tags**: `launch`, `ghoul`"));
        assert!(markdown.contains("- [Doc](https://example.com/x)"));

        // Empty body falls back to the summary; missing tags/links stay out.
        let bare = Capture {
            body: String::new(),
            tags: Vec::new(),
            links: Vec::new(),
            ..share_capture()
        };
        let plain_bare = format_capture_share_text(&bare, ShareFormat::Plaintext);
        assert!(plain_bare.contains("Ship checklist"));
        assert!(!plain_bare.contains("Tags:"));
        assert!(!plain_bare.contains("Links:"));
        assert!(!format_capture_share_text(&bare, ShareFormat::Markdown).contains("**Tags**"));
    }

    #[test]
    fn share_formatters_render_plaintext_and_markdown_for_collections() {
        let collection = Collection {
            id: "col-share".to_owned(),
            name: "Ghoul plans".to_owned(),
            smart: false,
            rule: None,
            capture_ids: vec!["cap-share".to_owned()],
        };
        let members = vec![share_capture()];
        let plaintext = format_collection_share_text(&collection, &members, ShareFormat::Plaintext);
        assert!(plaintext.starts_with("Ghoul plans\n1 captures\n"));
        assert!(plaintext.contains("- Launch checklist (web): Ship checklist"));
        let markdown = format_collection_share_text(&collection, &members, ShareFormat::Markdown);
        assert!(markdown.starts_with("# Ghoul plans\n\n1 captures\n"));
        assert!(markdown.contains("- **Launch checklist** — web · Ship checklist"));
        let empty = format_collection_share_text(&collection, &[], ShareFormat::Markdown);
        assert!(empty.contains("0 captures"));
        assert!(!empty.contains("- **"));
    }

    #[test]
    fn trash_days_remaining_counts_down_the_30_day_window() {
        let now = parse_local_iso("2026-12-09T10:00:00").expect("parse now");
        assert_eq!(
            trash_days_remaining(Some("2026-12-01T10:00:00"), now),
            Some(22)
        );
        assert_eq!(
            trash_days_remaining(Some("2026-12-09T16:00:00"), now),
            Some(30)
        );
        assert_eq!(
            trash_days_remaining(Some("2026-11-08T10:00:00"), now),
            Some(0)
        );
        assert_eq!(trash_days_remaining(None, now), None);
        assert_eq!(trash_days_remaining(Some("garbage"), now), None);
    }

    #[test]
    fn close_overlay_precedence_menu_then_lightbox_then_edit_then_modal() {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::SelectCapture("cap-note-1".to_owned()),
        );
        // The Quick Capture modal auto-collapses an Overlay sidebar when it
        // opens, so raise the sidebar overlay only after the modal is open.
        update(&mut state, AppMessage::ToggleQuickCapture);
        update(&mut state, AppMessage::OpenSidebarOverlay);
        update(
            &mut state,
            AppMessage::StartEditCapture("cap-note-1".to_owned()),
        );
        update(
            &mut state,
            AppMessage::OpenImageLightbox {
                path: "/tmp/shot.png".to_owned(),
                title: "Shot".to_owned(),
                caption: None,
            },
        );
        update(
            &mut state,
            AppMessage::OpenContextMenu(ContextMenuTarget::Collection("col-manual-1".to_owned())),
        );
        update(&mut state, AppMessage::CloseOverlay);
        assert!(state.context_menu.is_none());
        assert!(state.image_lightbox.is_some());
        update(&mut state, AppMessage::CloseOverlay);
        assert!(state.image_lightbox.is_none());
        assert!(state.editing_capture_id.is_some());
        update(&mut state, AppMessage::CloseOverlay);
        assert!(state.editing_capture_id.is_none());
        assert!(state.quick_capture_open);
        update(&mut state, AppMessage::CloseOverlay);
        assert!(!state.quick_capture_open);
        assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
        update(&mut state, AppMessage::CloseOverlay);
        assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
        assert!(state.selected_capture.is_some());
        update(&mut state, AppMessage::CloseOverlay);
        assert!(state.selected_capture.is_none());
    }

    #[test]
    fn hotkey_rebind_saves_valid_combos_and_persists_them() {
        let mut state = boot();
        let fx = update_with_effects(
            &mut state,
            AppMessage::BeginHotkeyRebind(HotkeyAction::Search),
        );
        assert_eq!(fx, Vec::new(), "entering rebind mode persists nothing");
        assert_eq!(state.rebinding_hotkey, Some(HotkeyAction::Search));
        let combo = HotkeyCombo {
            command: true,
            alt: false,
            super_key: false,
            shift: false,
            key: "j".to_owned(),
        };
        let fx = update_with_effects(&mut state, AppMessage::HotkeyCandidate { combo });
        assert_eq!(
            fx,
            vec![AppEffect::StoreSaveHotkeys {
                bindings: state.hotkey_bindings.encode(),
            }]
        );
        assert_eq!(state.hotkey_bindings.search.key, "j");
        assert_eq!(state.hotkey_bindings.search.label(), "CTRL+J");
        assert_eq!(
            state.rebinding_hotkey, None,
            "a successful rebind exits capture mode"
        );
        assert_eq!(state.hotkey_rebind_feedback, None);
    }

    #[test]
    fn hotkey_rebind_rejects_reserved_combos_and_conflicts_with_feedback() {
        let mut state = boot();
        // Ctrl+1 is reserved for workspace navigation.
        update_with_effects(
            &mut state,
            AppMessage::BeginHotkeyRebind(HotkeyAction::Search),
        );
        let digit = HotkeyCombo {
            command: true,
            alt: false,
            super_key: false,
            shift: false,
            key: "1".to_owned(),
        };
        let fx = update_with_effects(&mut state, AppMessage::HotkeyCandidate { combo: digit });
        assert_eq!(fx, Vec::new(), "a rejected combo persists nothing");
        let feedback = state
            .hotkey_rebind_feedback
            .clone()
            .expect("reserved combo feedback");
        assert!(
            feedback.contains("Ctrl+1"),
            "feedback names the reserved combo"
        );
        assert_eq!(
            state.rebinding_hotkey,
            Some(HotkeyAction::Search),
            "capture mode stays open"
        );
        // Esc is reserved.
        let esc = HotkeyCombo {
            command: true,
            alt: false,
            super_key: false,
            shift: false,
            key: "escape".to_owned(),
        };
        let _ = update_with_effects(&mut state, AppMessage::HotkeyCandidate { combo: esc });
        assert!(
            state
                .hotkey_rebind_feedback
                .as_deref()
                .unwrap()
                .contains("Esc")
        );
        // Ctrl+K collides with Spotlight Search itself while rebinding Long Voice.
        update_with_effects(
            &mut state,
            AppMessage::BeginHotkeyRebind(HotkeyAction::LongVoice),
        );
        let clash = HotkeyCombo {
            command: true,
            alt: false,
            super_key: false,
            shift: false,
            key: "k".to_owned(),
        };
        let _ = update_with_effects(&mut state, AppMessage::HotkeyCandidate { combo: clash });
        let feedback = state
            .hotkey_rebind_feedback
            .clone()
            .expect("conflict feedback");
        assert!(
            feedback.contains("Spotlight Search"),
            "conflict names the owning action"
        );
        assert_eq!(state.hotkey_rebind_feedback, Some(feedback));
        assert_eq!(
            state.hotkey_bindings.long_voice.key, "r",
            "a conflicting combo never overwrites the binding"
        );
    }

    #[test]
    fn escape_cancels_hotkey_rebind_before_touching_overlay_tiers() {
        let mut state = boot();
        update_with_effects(&mut state, AppMessage::ToggleSearch);
        assert!(state.search_open);
        update_with_effects(
            &mut state,
            AppMessage::BeginHotkeyRebind(HotkeyAction::Settings),
        );
        state.hotkey_rebind_feedback = Some("stale".to_owned());
        update_with_effects(&mut state, AppMessage::CloseOverlay);
        assert_eq!(state.rebinding_hotkey, None, "Esc cancels rebind capture");
        assert_eq!(
            state.hotkey_rebind_feedback, None,
            "conflict copy clears too"
        );
        assert!(state.search_open, "the pending overlay stays open");
    }

    #[test]
    fn reset_hotkey_bindings_restores_defaults_and_persists() {
        let mut state = boot();
        update_with_effects(
            &mut state,
            AppMessage::BeginHotkeyRebind(HotkeyAction::ToggleSidebar),
        );
        let combo = HotkeyCombo {
            command: false,
            alt: true,
            super_key: false,
            shift: false,
            key: "b".to_owned(),
        };
        update_with_effects(&mut state, AppMessage::HotkeyCandidate { combo });
        assert!(state.hotkey_bindings.sidebar.alt);
        let fx = update_with_effects(&mut state, AppMessage::ResetHotkeyBindings);
        assert_eq!(
            fx,
            vec![AppEffect::StoreSaveHotkeys {
                bindings: HotkeyBindings::default().encode(),
            }]
        );
        assert_eq!(state.hotkey_bindings, HotkeyBindings::default());
    }

    fn global_combo(key: &str, alt: bool, shift: bool) -> HotkeyCombo {
        HotkeyCombo {
            command: false,
            super_key: true,
            alt,
            shift,
            key: key.to_owned(),
        }
    }

    #[test]
    fn global_hotkey_rebind_saves_valid_combos_and_persists_them() {
        let mut state = boot();
        assert_eq!(state.global_hotkey_bindings.capture.label(), "SUPER+ALT+E");
        let fx = update_with_effects(
            &mut state,
            AppMessage::BeginGlobalHotkeyRebind(GlobalHotkeyAction::Search),
        );
        assert_eq!(fx, Vec::new(), "entering rebind mode persists nothing");
        assert_eq!(
            state.rebinding_global_hotkey,
            Some(GlobalHotkeyAction::Search)
        );
        let fx = update_with_effects(
            &mut state,
            AppMessage::CommitGlobalHotkeyRebind {
                combo: global_combo("k", false, true),
            },
        );
        assert_eq!(
            fx,
            vec![AppEffect::StoreSaveGlobalHotkeys {
                bindings: state.global_hotkey_bindings.encode(),
            }]
        );
        assert_eq!(state.global_hotkey_bindings.search.label(), "SUPER+SHIFT+K");
        assert_eq!(state.rebinding_global_hotkey, None);
        assert_eq!(state.global_hotkey_rebind_feedback, None);
    }

    #[test]
    fn global_hotkey_rebind_rejects_bad_combos_and_names_conflicts() {
        let mut state = boot();
        update_with_effects(
            &mut state,
            AppMessage::BeginGlobalHotkeyRebind(GlobalHotkeyAction::Capture),
        );
        // A Ctrl-bearing combo is unsupported by the global runtime.
        let ctrl = HotkeyCombo {
            command: true,
            super_key: true,
            alt: true,
            shift: false,
            key: "e".to_owned(),
        };
        let fx = update_with_effects(
            &mut state,
            AppMessage::CommitGlobalHotkeyRebind { combo: ctrl },
        );
        assert_eq!(fx, Vec::new(), "a rejected combo persists nothing");
        assert!(
            state
                .global_hotkey_rebind_feedback
                .as_deref()
                .unwrap()
                .contains("Ctrl"),
            "feedback names the unsupported modifier"
        );
        assert_eq!(
            state.rebinding_global_hotkey,
            Some(GlobalHotkeyAction::Capture),
            "capture mode stays open"
        );
        // Super+Alt+R already belongs to Global Voice Recording.
        let clash = global_combo("r", true, false);
        let _ = update_with_effects(
            &mut state,
            AppMessage::CommitGlobalHotkeyRebind { combo: clash },
        );
        let feedback = state
            .global_hotkey_rebind_feedback
            .clone()
            .expect("conflict feedback");
        assert!(
            feedback.contains("Global Voice Recording"),
            "conflict names the owning action"
        );
        assert_eq!(state.global_hotkey_bindings.capture.label(), "SUPER+ALT+E");
    }

    #[test]
    fn in_app_and_global_rebind_capture_are_mutually_exclusive() {
        let mut state = boot();
        update_with_effects(
            &mut state,
            AppMessage::BeginHotkeyRebind(HotkeyAction::Search),
        );
        update_with_effects(
            &mut state,
            AppMessage::BeginGlobalHotkeyRebind(GlobalHotkeyAction::Voice),
        );
        assert_eq!(
            state.rebinding_global_hotkey,
            Some(GlobalHotkeyAction::Voice),
            "the global begin wins"
        );
        assert_eq!(
            state.rebinding_hotkey, None,
            "the in-app capture was cancelled"
        );
        update_with_effects(
            &mut state,
            AppMessage::BeginHotkeyRebind(HotkeyAction::Search),
        );
        assert_eq!(state.rebinding_global_hotkey, None);
        assert_eq!(state.rebinding_hotkey, Some(HotkeyAction::Search));
    }

    #[test]
    fn esc_and_explicit_cancel_end_global_rebind_without_touching_overlays() {
        let mut state = boot();
        update_with_effects(&mut state, AppMessage::ToggleSearch);
        update_with_effects(
            &mut state,
            AppMessage::BeginGlobalHotkeyRebind(GlobalHotkeyAction::Search),
        );
        state.global_hotkey_rebind_feedback = Some("stale".to_owned());
        update_with_effects(&mut state, AppMessage::CloseOverlay);
        assert_eq!(
            state.rebinding_global_hotkey, None,
            "Esc cancels global capture"
        );
        assert_eq!(state.global_hotkey_rebind_feedback, None);
        assert!(state.search_open, "the pending overlay stays open");

        update_with_effects(
            &mut state,
            AppMessage::BeginGlobalHotkeyRebind(GlobalHotkeyAction::Capture),
        );
        update_with_effects(&mut state, AppMessage::CancelGlobalHotkeyRebind);
        assert_eq!(state.rebinding_global_hotkey, None);
    }

    #[test]
    fn reset_global_hotkey_bindings_restores_super_alt_defaults_and_persists() {
        let mut state = boot();
        update_with_effects(
            &mut state,
            AppMessage::BeginGlobalHotkeyRebind(GlobalHotkeyAction::Capture),
        );
        update_with_effects(
            &mut state,
            AppMessage::CommitGlobalHotkeyRebind {
                combo: global_combo("t", true, false),
            },
        );
        assert_eq!(state.global_hotkey_bindings.capture.label(), "SUPER+ALT+T");
        let fx = update_with_effects(&mut state, AppMessage::ResetGlobalHotkeyBindings);
        assert_eq!(
            fx,
            vec![AppEffect::StoreSaveGlobalHotkeys {
                bindings: GlobalHotkeyBindings::default().encode(),
            }]
        );
        assert_eq!(
            state.global_hotkey_bindings,
            GlobalHotkeyBindings::default()
        );
    }

    #[test]
    fn global_hotkey_status_portal_and_niri_messages_flow() {
        let mut state = boot();
        assert_eq!(state.global_hotkey_status.summary(), "Inactive");
        update_with_effects(
            &mut state,
            AppMessage::GlobalHotkeyStatusUpdated(GlobalHotkeyStatus {
                backend: GlobalHotkeyBackend::CompositorConfig,
                detail: Some("niri".to_owned()),
            }),
        );
        assert_eq!(
            state.global_hotkey_status.summary(),
            "Compositor config · niri"
        );

        let fx = update_with_effects(&mut state, AppMessage::OpenGlobalShortcutPortal);
        assert_eq!(fx, vec![AppEffect::OpenGlobalShortcutPortal]);

        let fx = update_with_effects(&mut state, AppMessage::ApplyNiriGlobalHotkeys);
        assert_eq!(
            fx,
            vec![AppEffect::ApplyNiriGlobalHotkeys {
                bindings: state.global_hotkey_bindings.encode(),
            }],
            "the apply effect carries the current encoded table"
        );

        update_with_effects(
            &mut state,
            AppMessage::NiriConfigApplied {
                applied: true,
                detail: Some("Niri config updated (backup at config.kdl.bak)".to_owned()),
            },
        );
        assert!(
            state
                .global_hotkey_rebind_feedback
                .as_deref()
                .unwrap()
                .contains("backup"),
            "apply success copy surfaces on the Hotkeys row"
        );
        update_with_effects(
            &mut state,
            AppMessage::NiriConfigApplied {
                applied: false,
                detail: None,
            },
        );
        assert!(
            state
                .global_hotkey_rebind_feedback
                .as_deref()
                .unwrap()
                .contains("failed"),
            "apply failure copy surfaces on the Hotkeys row"
        );
    }
}
