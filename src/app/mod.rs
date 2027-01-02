//! Layer 1 — pure application core for the Essential Space shell (Phase 4D).
//!
//! This module must never import `iced`, the database layer, or the
//! integrations layer. It holds application state, messages, and
//! state-transition logic in plain Rust, coordinating through
//! [`crate::services`] only. Everything is local-first: the honest sync
//! status never claims a cloud connection.

pub mod ai_runtime;
pub mod domain;
pub mod for_you;
pub mod handlers;
pub mod ipc_runtime;
pub mod lan_listener;
pub mod queries;
pub mod reminders;
pub mod store_runtime;
pub mod tape;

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
    BackupExportOutcome, BackupImportOutcome, Capture, CaptureKind, ClipboardAttach,
    ClipboardPreview, ClipboardPreviewKind, ClipboardProbeData, Collection, ContextMenuState,
    ContextMenuTarget, ExtractedLink, GgufKindData, GlobalHotkeyAction, GlobalHotkeyBackend,
    GlobalHotkeyBindings, GlobalHotkeyStatus, HotkeyAction, HotkeyBindings, HotkeyCombo,
    INFO_TOAST_TTL_MS, IconPack, ImageLightboxState, LanFirewallInfoData, LanFirewallKindData,
    LocalSearchHits, LocalWorkspaceData, ManagedAiConfigData, ManagedAiStatusData, NavDestination,
    NavEntry, PairedDeviceSummary, PeerSyncInfoData, PeerSyncLastSync, PeerSyncPairOutcome,
    PeerSyncRestoreChoice, PeerSyncRestoreOutcomeData, PeerSyncSection, PeerSyncState,
    PeerSyncSyncOutcome, PeerSyncVaultResolveOutcome, PendingPairRequest, QuickCaptureDraft,
    RecordedVoiceClip, SelfVoiceEnrollOutcome, SettingsTab, SpaceEvent, SpaceTask,
    SpeakerProfileSummary, StoreOpenTarget, SyncStatus, TapeKindPreference, TapeSegmentData,
    TapeSpeakerUpdatedData, TapeVoiceSample, TaskStatus, ToastState, ToastTone, VaultConflictData,
    ViewLoadState, VoiceCaptureMode, VoiceSampleState, WorkspaceCapabilities, WorkspaceView,
};
// ADR-0110 (mobile) recovery passphrase policy, re-exported through the
// Layer-5 gate so Layer 2 reaches the shared estimator/constants without
// importing `essencia_core` (the same floor mobile enforces in
// `seal_vault_recovery`).
pub use crate::services::core::vault_envelope::{
    MIN_ENTROPY_BITS, MIN_PASSPHRASE_CHARS, estimate_passphrase_entropy_bits,
};
pub use for_you::{
    ForYouBucket, ForYouSnapshot, HiddenCaptureIds, completed_tasks, for_you_now, for_you_snapshot,
    future_tasks, hidden_capture_ids, no_date_tasks, overdue_task_count, overdue_tasks,
    pending_task_count, pending_tasks, task_due_date, task_due_datetime, task_due_label,
    task_is_overdue, todays_tasks, tomorrows_tasks, upcoming_tasks,
};
pub use queries::{
    ScheduleEntry, ShareFormat, captures_in_collection, filtered_captures,
    format_capture_share_text, format_collection_share_text, library_filtered_captures,
    library_source_counts, open_task_count, related_captures, search_captures, search_tasks,
    selected_capture, tape_capture_count, task_hidden_by_trash, tasks_for_capture, todays_schedule,
    todays_schedule_for_state, trash_days_remaining, visible_tasks,
};
pub use reminders::{
    TASK_REMINDER_GRACE_MINUTES, TASK_REMINDER_LEAD_MINUTES, TASK_REMINDER_TICK_SECONDS,
    TaskReminder, fire_task_reminders, task_reminder_key, task_reminders_due,
    task_reminders_toast_text,
};
pub use store_runtime::StoreRuntime;

pub use tape::{MeetingPhase, MeetingState};
// Managed-AI vocabulary re-exported for Layer 2: the Settings Hardware &
// Model Manager (Milestone C3) dispatches preset/download messages whose
// payloads are these service enums, without importing `crate::services`.
pub use crate::services::{
    AiRuntimeMode, ComputeTarget, DIARIZATION_TOTAL_BYTES, DiarizationModelMode, EngineRunState,
    ManagedAiSnapshot, ModelPreset, PresetStatusSummary,
};

use crate::services::{
    SpaceService, format_created_label, format_local_iso, format_relative_label, is_overdue,
    now_local, parse_due_input,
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
/// typing is non-mutating; every state-changing action persists to the local
/// SQLite workspace.
///
/// `PartialEq` only (no `Eq`): [`AppMessage::Capture`] carries an `f32`
/// scrub fraction, which is reflexive but not transitive under `Eq`.
/// Capture-domain message payloads.
#[derive(Debug, Clone, PartialEq)]
pub enum CaptureMessage {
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
    /// Select a capture AND land playback on `seek_ms` (ADR-0012, mobile
    /// ADR-0113 parity: an Ask Vault citation tap opens the tape at the
    /// answering moment). Ignored when unknown. Tape captures lazy-load
    /// their `tape_segments` like [`Self::SelectCapture`]; the seek rides
    /// the marker-open path (`MediaAudioPlayAt` seeds the cursor at open,
    /// so it never races audio startup) or seeks an already-loaded player
    /// of the same capture in place. Captures without a memo just select.
    SelectCaptureAt {
        /// Capture identifier.
        id: String,
        /// Seek offset in ms from the recording head.
        seek_ms: u64,
        /// `true` starts playback when the memo opens (and resumes a paused
        /// loaded player); `false` is seek-only — an unloaded memo opens
        /// paused at `seek_ms` and a loaded player keeps its play state.
        auto_play: bool,
    },
    /// Clear the selected capture.
    DeselectCapture,
    /// Toggle the inspector's collapsible transcript block (Show / Hide
    /// transcript). The flag resets to collapsed whenever the selected
    /// capture changes (select, replace, or clear).
    ToggleInspectorTranscript,
    /// Switch the inspector's Overview | Ask tab (ADR-0012 Slice 2 Option A
    /// layout). Resets to Overview whenever the selected capture changes.
    SelectInspectorTab(InspectorTab),
    /// Edit the inline "Ask this tape" question draft.
    TapeAskDraftChanged(String),
    /// Submit the current "Ask this tape" question against the selected tape.
    SubmitTapeAsk,
    /// Cooperatively cancel an in-flight "Ask this tape" request.
    CancelTapeAsk,
    /// Clear the ephemeral "Ask this tape" session (and cancel if busy).
    ClearTapeAsk,
    /// Live horizontal-scroll viewport edges for the inspector's tape-ask
    /// citation rail. Presentation-only: drives the sidebar-surface edge
    /// fades; reset on submit, clear, and finish.
    SetTapeAskCitationScrollEdges {
        /// Track can scroll toward the left edge.
        can_scroll_left: bool,
        /// Track can scroll toward the right edge.
        can_scroll_right: bool,
    },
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
    /// Re-run the Local AI pipeline for one capture from the Capture
    /// Inspector action bar: stamps `ai_status = processing`, persists, and
    /// queues [`AiEffect::AiProcessCapture`]. Ignored when unknown, trashed
    /// (`deleted_at` set), or already processing.
    ProcessCaptureRequested(String),
    /// Re-run Local AI with one-time per-run overrides (never mutating saved
    /// engine mode or default tape kind settings).
    ProcessCaptureWithOptions {
        capture_id: String,
        options: ProcessCaptureOverride,
    },
    /// Toggle the inspector split-button override panel (seeds from current
    /// saved defaults whenever opening).
    ToggleInspectorProcessMenu,
    /// Close the inspector split-button override panel without queueing a run.
    CloseInspectorProcessMenu,
    /// Pick the one-time engine override inside the inspector process panel.
    SetInspectorProcessEngine(AiRuntimeMode),
    /// Flip the one-time re-transcribe audio toggle inside the process panel.
    ToggleInspectorRetranscribe,
    /// Pick the one-time tape kind override inside the inspector process panel.
    SetInspectorProcessTapeKind(TapeKindPreference),
    /// Stop Local AI processing for one capture (Capture Inspector action
    /// bar): immediately resets `ai_status` to idle (persisted with a fresh
    /// HLC + sealed sync event), cancels the in-flight worker
    /// cooperatively, and marks the job so any late pipeline output is
    /// discarded instead of committed.
    StopAiProcessing(String),
    /// Request the inline confirmation before permanently deleting a capture.
    /// No-op when unknown.
    RequestPermanentlyDeleteCapture(String),
    /// Confirm the inline permanent-delete confirmation for this capture:
    /// remove it from active/trashed lists, linked tasks, memberships, and
    /// media file (ignored unless that capture is armed).
    ConfirmPermanentlyDeleteCapture(String),
    /// Dismiss the inline permanent-delete confirmation without deleting.
    CancelPermanentlyDeleteCapture,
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
    /// Arm the inline marker-label editor for the `[MM:SS]` marker line at
    /// `marker_ms` in the selected capture's body (seeded from the existing
    /// label). Ignored when the capture is unknown.
    StartEditMarker {
        /// Capture identifier.
        capture_id: String,
        /// Raw marker position in ms of the line being relabeled.
        marker_ms: u64,
    },
    /// Edit the inline marker-label draft.
    MarkerLabelDraftChanged(String),
    /// Save the inline marker label: rewrite the marker line via
    /// `update_marker_label_in_body` and persist the body.
    SaveMarkerLabel,
    /// Leave the inline marker-label editor and discard the draft.
    CancelMarkerLabel,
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
    /// Arm the inline delete confirmation for a manual collection.
    RequestDeleteCollection(String),
    /// Disarm the inline collection delete confirmation without deleting.
    CancelDeleteCollection,
    /// Delete a collection everywhere, cleaning its memberships (ignored
    /// when unknown).
    DeleteCollection(String),
    /// Narrow the Library grid to a capture kind (`None` = All kinds).
    /// Mutually exclusive with the Tape filter: picking a kind disarms it.
    SelectLibraryFilter(Option<CaptureKind>),
    /// Toggle the Library Tape filter (Tape Mode slice 4): keeps only
    /// captures carrying the invariant tape tag (canonical `tape` or the
    /// legacy `meeting` read-compat spelling). Mutually exclusive with the
    /// kind filter: arming it clears the kind selection.
    ToggleLibraryTapeFilter,
    /// Open or close the Quick Capture modal dialog.
    ToggleQuickCapture,
    /// Cycle the focused Quick Capture input field (Tab forward, Shift+Tab
    /// reverse) while the modal is open: Title -> Details -> Due -> Title.
    /// Presentation-only: never mutates workspace data.
    QuickCaptureCycleField {
        /// Shift+Tab cycles backwards (Title -> Due -> Details -> Title).
        reverse: bool,
    },
    /// Open the centered dark-scrim image lightbox over the current view
    /// (Slice 2B). Presentation-only: never mutates workspace data.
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
    /// Hide the clipboard quick-add card without capturing it.
    DismissClipboardBanner,
    /// A window gained focus: probe the live OS clipboard for text to
    /// suggest. No-op (no effect emitted) while `clipboard_suggest_enabled`
    /// is off; the probe itself runs in the media runtime.
    ClipboardProbeRequested,
    /// Live clipboard reply: a reply with a stale `seq` is dropped, and
    /// text or image fingerprints already captured or dismissed stay
    /// deduplicated until the clipboard content actually changes.
    ClipboardProbeReady {
        /// Probe sequence id this reply answers.
        seq: u64,
        /// Probe result (`Text` snippet or `Image` metadata).
        result: Result<ClipboardProbeData, String>,
    },
    /// Result of `CaptureClipboardImage` triggered from the image clipboard banner.
    ClipboardImageCaptured {
        /// Saved PNG path in the media directory, or failure reason.
        result: Result<ClipboardAttach, String>,
    },
    /// Turn clipboard auto-detect on/off; persisted via SQLite settings.
    /// Turning it off immediately clears any active suggestion banner.
    SetClipboardSuggestEnabled(bool),
    /// Select a collection in the Collections view (`None` clears the choice).
    SelectCollection(Option<String>),
    /// Edit the new-collection name draft.
    CollectionDraftChanged(String),
    /// Create a collection from the draft (falls back to the sample name).
    SubmitCollectionDraft,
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
    /// Open the Tape Mode overlay and start the streaming recorder
    /// immediately (emits `MediaMeetingStart`).
    OpenMeetingRecorder,
    /// Close the Tape overlay: an active recording past 5 s is never
    /// silently discarded (the close is ignored), a shorter take drops its
    /// draft; an idle session just unmounts the overlay.
    CloseMeetingRecorder,
    /// Toggle pause/resume of the active tape recording (`MediaMeetingPause`
    /// / `MediaMeetingResume`).
    ToggleMeetingPause,
    /// Append a bare `[MM:SS]` marker line at the current elapsed position
    /// to the tape body draft (M / Ctrl+M hotkeys).
    AddMeetingMarker,
    /// Ctrl+M context hotkey: drop a bare `[MM:SS]` marker while a take is
    /// live, otherwise open the Tape Mode overlay (cleanly dismissing any
    /// non-recording Quick Capture / Search modal first). The plain `M`
    /// form stays marker-only via [`Self::AddMeetingMarker`].
    TapeModeHotkey,
    /// Replace the tape title draft.
    MeetingTitleChanged(String),
    /// Replace the tape body draft (marker lines included; legacy free text
    /// still parses through the marker helpers).
    MeetingBodyChanged(String),
    /// Stop the tape recording, keep the draft, and create the tape
    /// capture queued for Map-Reduce AI processing.
    SaveMeetingRecording,
    /// Stop the tape recording and delete the draft (nothing is kept).
    /// Takes longer than 5 s arm a two-step confirmation first: the first
    /// press only sets `MeetingState::confirm_discard`; a second press
    /// (Confirm discard) executes the drop.
    DiscardMeetingRecording,
    /// Cancel the armed two-step discard confirmation (inline Cancel next
    /// to Confirm discard): the draft and the live recording are untouched.
    CancelMeetingDiscard,
    /// Result of `MediaMeetingStart`.
    MeetingRecordingStarted(Result<(), String>),
    /// Result of `MediaMeetingStop`: a kept draft starts AI processing.
    MeetingRecordingStopped {
        result: Result<Box<RecordedVoiceClip>, String>,
        discard: bool,
    },
    /// Jump the active voice memo playback to an absolute position — the
    /// clickable `[MM:SS]` marker path (emits `MediaAudioSeekMs` when a
    /// player is loaded, else `MediaAudioPlayAt`).
    AudioSeekToMs {
        /// Capture the memo belongs to (state bookkeeping).
        capture_id: String,
        /// Target position in ms from the start of the memo.
        position_ms: u64,
        /// `true` starts playback when an unloaded memo opens; `false` is
        /// seek-only — the memo opens paused at `position_ms` and a loaded
        /// player keeps its play state (marker pills never auto-play).
        auto_play: bool,
    },
    /// Relative seek (`-10_000` / `+10_000`) on the loaded voice memo player.
    AudioSeekRelativeMs {
        /// Relative offset in milliseconds (clamped to `0..=duration_ms`).
        delta_ms: i64,
    },
}

/// Layer-1 bridge to `essencia_core::tape_markers::resolve_marker_seek_ms`
/// so Layer 2 (`src/ui`) never imports `crate::services` directly.
pub fn resolve_marker_seek_ms(
    marker_ms: u64,
    has_label: bool,
    segments: &[TapeSegmentData],
) -> u64 {
    let mapped: Vec<crate::services::core::diarization::AttributedSegment> = segments
        .iter()
        .map(|s| crate::services::core::diarization::AttributedSegment {
            seq: s.seq,
            start_ms: s.start_ms,
            end_ms: s.end_ms,
            cluster_id: s.cluster_id,
            speaker_profile_id: s.speaker_profile_id.clone(),
            speaker_label: s.speaker_label.clone(),
            text: s.text.clone(),
        })
        .collect();
    crate::services::core::tape_markers::resolve_marker_seek_ms(marker_ms, has_label, &mapped)
}

/// Layer-1 bridge to `essencia_core::tape_markers::update_marker_label_in_body`
/// so Layer 2 (`src/ui`) never imports `crate::services` directly: rewrites
/// the label of the first marker line whose stamp parses to `marker_ms`,
/// preserving the original stamp token, every other line, and all line
/// endings verbatim (ADR-0111 Invariant 1).
pub fn update_marker_label_in_body(body: &str, marker_ms: u64, new_label: &str) -> String {
    crate::services::core::tape_markers::update_marker_label_in_body(body, marker_ms, new_label)
}

/// Ai-domain message payloads.
#[derive(Debug, Clone, PartialEq)]
pub enum AiMessage {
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
    /// Request the inline confirmation to delete an installed curated preset.
    AiDeletePresetRequested(ModelPreset),
    /// Confirm deletion of the armed curated preset package.
    AiDeletePresetConfirmed(ModelPreset),
    /// Dismiss the pending curated-preset delete confirmation.
    AiDeletePresetCancelled,
    /// A managed preset operation (download / delete / start) completed.
    AiDownloadCompleted(Result<(), String>),
    /// Launch managed engines now (on-demand start).
    AiStartManagedRequested,
    /// Tear down every managed engine now.
    AiStopManagedRequested,
    /// Expand or collapse the Settings → Local Models "Engine configuration"
    /// advanced card (Mobile `SettingsLocalAiPage.kt` parity: collapsed by
    /// default). Pure view state — no effect, nothing is persisted.
    ToggleAiAdvancedExpanded,
    /// Expand or collapse one independent section inside Settings → Local Models.
    /// Pure view state — no sibling change, no effect, nothing is persisted.
    ToggleLocalAiSection(LocalAiSection),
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
    /// Open the native OS file picker for one custom model path slot.
    BrowseCustomModelFileRequested(AiCustomPathField),
    /// Reply from the native OS file picker for a custom model path slot.
    BrowseCustomModelFileFinished {
        /// Target custom model slot.
        field: AiCustomPathField,
        /// Selected path, `Ok(None)` if cancelled, or failure reason.
        result: Result<Option<String>, String>,
    },
    /// Reply from an inline "Ask this tape" request (ADR-0012 Slice 2).
    TapeAskFinished {
        /// Capture id the question was asked about.
        capture_id: String,
        /// Monotonic request sequence (stale replies are discarded).
        seq: u64,
        /// Generated answer or honest error message.
        result: Result<String, String>,
    },
}

/// PeerSync-domain message payloads.
#[derive(Debug, Clone, PartialEq)]
pub enum PeerSyncMessage {
    /// Load (or refresh) the peer-sync identity panel: device id,
    /// fingerprint, pairing code, paired devices, and sealed-event count.
    /// Separate from cloud sync — never touches `sync_status`.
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
    /// Request the inline confirmation to unpair the device with this id.
    PeerSyncUnpairRequested(String),
    /// Confirm unpairing the armed device.
    PeerSyncUnpairConfirmed(String),
    /// Dismiss the pending unpair confirmation without unpairing.
    PeerSyncUnpairCancelled,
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
    // -- ADR-0110 (mobile) vault-key recovery & rotation --------------------
    /// Request the native save dialog for the `.essencia-key` export file
    /// (executed by [`AiRuntime`]; the user picks the location — the envelope
    /// never joins `backup.json`, invariant 1).
    PeerSyncRecoveryExportPickRequested,
    /// Save-dialog reply for the export: `Ok(Some(path))` arms the passphrase
    /// sheet, `Ok(None)`/cancel resets it, `Err` raises the error banner.
    PeerSyncRecoverySaveFilePicked(Result<Option<String>, String>),
    /// Edit the export passphrase draft (redacted in `Debug`; never persisted).
    PeerSyncRecoveryPassphraseChanged(String),
    /// Edit the export passphrase confirmation draft.
    PeerSyncRecoveryConfirmChanged(String),
    /// Seal & save: validate the floor (≥ [`MIN_PASSPHRASE_CHARS`] chars, ≥
    /// [`MIN_ENTROPY_BITS`] estimated bits, confirmation match), then emit the
    /// seal + write effect. Live entropy feedback lives in the view.
    PeerSyncRecoveryExportRequested,
    /// Export reply: honest summary (`wrote .essencia-key to …`) or the
    /// failure reason (weak passphrase, file write failure).
    PeerSyncRecoveryExported(Result<String, String>),
    /// Request the native open dialog for an existing `.essencia-key` file.
    PeerSyncRecoveryRestorePickRequested,
    /// Open-dialog reply for the restore: `Ok(Some(path))` arms the passphrase
    /// input, `Ok(None)`/cancel resets it.
    PeerSyncRecoveryFilePicked(Result<Option<String>, String>),
    /// Restore: read the picked file, open the envelope, and adopt on a
    /// pristine workspace — or raise the ADR-0090-style choice when this
    /// device holds local user data (invariant 5).
    PeerSyncRecoveryRestoreRequested,
    /// Restore probe/choice reply: direct adoption, the pending choice, the
    /// merge/erase resolution, or the single honest failure text (wrong
    /// passphrase and corrupt file are indistinguishable — no oracle).
    PeerSyncRecoveryRestoreFinished(Result<Box<PeerSyncRestoreOutcomeData>, String>),
    /// Restore choice (merge): re-seal this log under the restored key and adopt it.
    PeerSyncRecoveryMergeRequested,
    /// Restore choice (erase): first click arms the destructive confirm,
    /// second click wipes the workspace and adopts the restored key.
    PeerSyncRecoveryEraseRequested,
    /// Cancel the pending restore choice (nothing merged, nothing erased).
    PeerSyncRecoveryChoiceCancelled,
    /// Rotate vault key: first click arms the two-step confirm (the honest
    /// caveat is shown before), second click generates a fresh key, re-seals
    /// the log, persists it, and clears paired devices (invariant 3).
    PeerSyncRecoveryRotateRequested,
    /// Cancel the armed rotate confirmation (nothing rotated or cleared).
    PeerSyncRecoveryRotateCancelled,
    /// Rotation reply: resealed event count, or the failure reason. A success
    /// clears the paired list and reloads the panel (new pairing code).
    PeerSyncRecoveryRotated(Result<usize, String>),
    /// Dismiss the recovery feedback line (export/restore/rotate summary).
    PeerSyncRecoveryDismissNotice,
    /// Expand or collapse one collapsible card inside Settings → Sync.
    ToggleSection(PeerSyncSection),
}

/// Hotkey-domain message payloads.
#[derive(Debug, Clone, PartialEq)]
pub enum HotkeyMessage {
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
    /// Toggle the collapsible compositor CLI triggers & config snippet section
    /// inside Settings → Capture.
    ToggleCompositorSetup,
}

/// Backup-domain message payloads.
#[derive(Debug, Clone, PartialEq)]
pub enum BackupMessage {
    /// 1-click workspace backup: export every capture (with tags,
    /// transcripts, links, and tasks), tasks, collections, and events to
    /// portable Markdown files plus a lossless `backup.json` inside a
    /// timestamped folder in the exports directory. The
    /// "Include images and audio" toggle (`backup_include_media`, default ON)
    /// also copies the verified `media/<hash>` sidecar (ADR-0096).
    ExportBackupRequested,
    /// Toggle the media sidecar on backup export (ADR-0096).
    BackupIncludeMediaToggled(bool),
    /// Backup export finished: `Ok(outcome)` on success or `Err(reason)`
    /// when the export could not be written.
    ExportBackupFinished(Result<BackupExportOutcome, String>),
    /// Edit the backup import path draft (backup folder or `backup.json`).
    BackupImportPathChanged(String),
    /// Open the native OS file picker to select a backup folder or `backup.json`.
    BrowseBackupFileRequested,
    /// Native OS file picker finished for backup import.
    BrowseBackupFileFinished(Result<Option<String>, String>),
    /// Import-merge the drafted backup path (ADR-0075): merges by id
    /// without wiping existing data, ingesting any `media/` sidecar.
    ImportBackupRequested,
    /// Import-merge finished: honest applied counts, or the failure.
    ImportBackupFinished(Result<BackupImportOutcome, String>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum AppMessage {
    /// Switch between light and dark themes.
    ToggleTheme,
    /// Toggle the nested Extra Dark (OLED) tier: switches between Dark and
    /// Extra Dark while a dark tier is active, and only moves the persisted
    /// preference while Light mode is active.
    ToggleExtraDark,
    /// Switch the bundled UI icon pack (`Classic` / `DotMatrix`).
    SetIconPack(IconPack),
    /// Set the `Default tape type` override in `Settings > Tape` (ADR-0011).
    SetTapeKindDefault(TapeKindPreference),
    /// Toggle `Identify speakers` in `Settings > Tape` (ADR-0011 Slice 2).
    /// Toggling ON without installed models starts the ~32 MB download and
    /// enables ON only after SHA-256 verification succeeds.
    ToggleTapeDiarization(bool),
    /// Start downloading the standalone ~32 MB speaker model pack.
    DownloadDiarizationModelsRequested,
    /// Cancel the active speaker model download.
    CancelDiarizationDownloadRequested,
    /// Completion outcome of the speaker model pack download.
    DiarizationDownloadCompleted(Result<(), String>),
    /// Arm confirmation-gated deletion of speaker models.
    RequestDeleteDiarizationModels,
    /// Cancel pending speaker model deletion.
    CancelDeleteDiarizationModels,
    /// Confirm deletion of speaker models (resets `Identify speakers = false`).
    ConfirmDeleteDiarizationModels,
    /// Completion outcome of deleting speaker models.
    DiarizationDeleteCompleted(Result<(), String>),
    /// Reloaded active saved voice profiles from SQLite.
    SpeakerProfilesLoaded(Result<Vec<SpeakerProfileSummary>, String>),
    /// Begin inline rename for a saved voice profile.
    StartRenameSpeaker(String),
    /// Edit draft text for a saved voice profile rename.
    RenameSpeakerDraftChanged(String),
    /// Commit the active saved voice profile rename.
    CommitRenameSpeaker,
    /// Cancel inline rename for a saved voice profile.
    CancelRenameSpeaker,
    /// Arm confirmation before forgetting a saved voice profile.
    RequestDeleteSpeaker(String),
    /// Cancel pending saved voice profile forget confirmation.
    CancelDeleteSpeaker,
    /// Confirmed forget of a saved voice profile (zeroes `embedding_blob`).
    ConfirmDeleteSpeaker(String),
    /// "Enroll from voice notes" (ADR-0011 Slice 3): collects up to 8 recent
    /// non-Tape voice notes with local WAV audio and extracts their voiceprints
    /// on the AI runtime, then runs the enrollment consensus.
    EnrollSelfVoice,
    /// Outcome of the voice-note enrollment consensus: honest enrolled /
    /// skipped counts, or the reason the samples could not enroll.
    SelfVoiceEnrolled(Result<SelfVoiceEnrollOutcome, String>),
    /// Open the "Capture 10 seconds" sample recorder panel (`Settings > Tape`).
    OpenVoiceSampleRecorder,
    /// Close the sample recorder panel: a live recording is discarded first;
    /// a running voiceprint extraction is never interrupted.
    CloseVoiceSampleRecorder,
    /// Start / stop the 10-second sample recording (emits `MediaStartVoice` /
    /// `MediaStopVoice`); a stopped sample under 6 s is rejected honestly.
    ToggleVoiceSampleRecording,
    /// Result of the 10-second sample voiceprint extraction: the encoded
    /// 256-dim bytes ready for the self-profile save.
    VoiceSampleEmbedded(Result<Vec<u8>, String>),
    /// Select / deselect a speaker chip in the Tape inspector's chip strip.
    SelectSpeakerChip {
        /// Capture the strip belongs to.
        capture_id: String,
        /// Cluster the tapped chip represents.
        cluster_id: u32,
    },
    /// Edit the "Name for this tape" draft in the speaker actions panel.
    SpeakerRenameDraftChanged(String),
    /// Commit the rename for the selected tape speaker cluster.
    CommitSpeakerRename,
    /// "Remember this voice": extract the selected cluster's voiceprint from
    /// the tape audio, save it as a new profile, and link the cluster to it.
    RememberTapeSpeakerVoice,
    /// "Merge with another speaker": fold the selected cluster into `target`.
    MergeTapeSpeakerInto {
        /// Capture the strip belongs to.
        capture_id: String,
        /// Cluster receiving the selected cluster's segments.
        target_cluster_id: u32,
    },
    /// Attributed segments loaded for one capture (inspector chip strip).
    StoreTapeSegmentsLoaded {
        /// Capture the segments belong to.
        capture_id: String,
        /// Loaded segments (the capture may legitimately carry none).
        result: Result<Vec<TapeSegmentData>, String>,
    },
    /// A tape speaker write (rename / merge / link) landed: transcript and
    /// segments are re-materialized for the inspector.
    TapeSpeakerUpdated(Result<TapeSpeakerUpdatedData, String>),
    /// A speaker profile was saved via `remember_speaker_voice`.
    SpeakerProfileRemembered(Result<String, String>),
    /// Voiceprint for one tape cluster was extracted ("Remember this voice").
    TapeVoiceRemembered(Result<TapeVoiceSample, String>),
    /// Switch the top-level navigation view.
    SelectNav(WorkspaceView),
    /// Switch the active sub-menu tab inside Settings (`None` = sub-menu index).
    SelectSettingsTab(Option<SettingsTab>),
    /// Navigate backward through view / settings / selection history.
    NavigateBack,
    /// Navigate forward through view / settings / selection history.
    NavigateForward,
    /// Expand or collapse the open-source licenses card inside Settings → About.
    ToggleAboutLicenses,
    /// Replace the search query.
    SearchQueryChanged(String),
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
    /// Toggle one For You filter pill (mobile 2026-12-14 bucket style):
    /// selecting a bucket shows only that bucket's section, and re-tapping
    /// the selected pill clears back to the full partitioned home.
    /// Presentation-only: never mutates workspace data.
    ToggleForYouBucket(ForYouBucket),
    /// Live horizontal-scroll viewport edges for the For You filter rail.
    /// Presentation-only: drives the Pass 1.7 edge fades.
    SetForYouFilterScrollEdges {
        /// Track can scroll toward the left edge.
        can_scroll_left: bool,
        /// Track can scroll toward the right edge.
        can_scroll_right: bool,
    },
    /// Live horizontal-scroll viewport edges for the Library filter rail.
    /// Presentation-only: drives the Pass 1.7 edge fades.
    SetLibraryFilterScrollEdges {
        /// Track can scroll toward the left edge.
        can_scroll_left: bool,
        /// Track can scroll toward the right edge.
        can_scroll_right: bool,
    },
    /// Open or close the centered Search command-palette dialog.
    ToggleSearch,
    /// Open the Search overlay (if closed) and prefill it with the given tag
    /// query — the click target of the Detail Inspector tag chips. The open
    /// transition mirrors `ToggleSearch`; typing stays non-mutating.
    SearchByTag(String),
    /// Close the topmost overlay in six tiers: an open context menu first,
    /// an open image lightbox second, an active inline capture edit third, an
    /// active modal fourth, an Overlay sidebar fifth, the Detail Inspector
    /// sixth.
    CloseOverlay,
    /// Collapse the sidebar from Docked (or Overlay) to Hidden.
    /// Presentation-only: never mutates workspace data.
    HideSidebar,
    /// Raise the sidebar as a floating overlay above the content.
    /// Presentation-only: never mutates workspace data.
    OpenSidebarOverlay,
    /// Pin the sidebar back to the Docked layout. Presentation-only:
    /// never mutates workspace data.
    PinSidebar,
    /// Flip the sidebar Dock/Undock state (Ctrl+B): Docked -> Hidden
    /// (immediately undocks and slides away), Hidden or Overlay -> Docked
    /// (re-docks). Presentation-only: never mutates workspace data.
    ToggleSidebar,
    /// Flip the reduced-motion preference: when enabled, damped-spring
    /// animations collapse to instant 0ms snaps. Presentation-only:
    /// never mutates workspace data.
    ToggleReducedMotion,
    /// Select a capture from the Search overlay and close the overlay.
    OpenSearchResult(String),
    /// Move the Search overlay highlight by `delta` rows across the combined
    /// captures-then-tasks result list, clamping at the first row (0) and the
    /// last row (total - 1) instead of wrapping around. No-op when Search is
    /// closed or the query is empty; never mutates workspace data.
    SearchMoveSelection(i32),
    /// Activate the highlighted Search overlay row: opens the highlighted
    /// capture (closing Search) or toggles the highlighted task's completion.
    SearchActivateSelected,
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
    /// Full local SQLite workspace loaded by the [`StoreRuntime`] (Phase 5D).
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
    /// Request the inline confirmation to delete every local workspace row.
    RequestClearWorkspace,
    /// Confirm clearing the armed local workspace.
    ConfirmClearWorkspace,
    /// Dismiss the pending clear-workspace confirmation without deleting.
    CancelClearWorkspace,
    /// Copy the given text to the system clipboard. Inert in this pure core
    /// transition — the UI shell executes it via `iced::clipboard::write`
    /// in `crate::ui::update_app`, because iced text is not mouse-selectable
    /// and error banners are otherwise uncopiable.
    CopyToClipboard(String),
    /// Open an `http://` or `https://` URL in the user's default browser.
    OpenExternalUrl(String),
    /// Dismiss the global floating toast explicitly (its Dismiss action);
    /// the only way a pinned error toast leaves the screen.
    DismissToast,
    /// Deferred expiry for an info toast, armed by the shell when the
    /// toast appeared ([`INFO_TOAST_TTL_MS`]) and echoed back with the
    /// toast id: a stale id (toast replaced/dismissed) is dropped, and a
    /// pinned error toast ignores expiry entirely.
    ToastExpire(u64),
    /// Capture-domain message payloads.
    Capture(CaptureMessage),
    /// Ai-domain message payloads.
    Ai(AiMessage),
    /// PeerSync-domain message payloads.
    PeerSync(PeerSyncMessage),
    /// Hotkey-domain message payloads.
    Hotkey(HotkeyMessage),
    /// Backup-domain message payloads.
    Backup(BackupMessage),
}

/// Async side effects emitted by [`update_with_effects`] for the UI shell to run.
///
/// `PartialEq` only (no `Eq`): [`CaptureEffect::MediaAudioSeek`] carries an
/// `f32` scrub fraction.
/// Capture-domain effect payloads.
#[derive(Debug, Clone, PartialEq)]
pub enum CaptureEffect {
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
    /// Commit one Local AI result atomically: the capture's enriched fields
    /// AND its extracted tasks land in a single guarded SQLite transaction.
    /// The store re-checks `deleted || trashed_at` inside the transaction —
    /// a deleted or trashed capture rejects the whole write (late output is
    /// discarded, nothing is resurrected or partially committed).
    StoreSaveAiResult {
        /// Enriched capture to commit.
        capture: Box<Capture>,
        /// Tasks extracted by the pipeline (committed together).
        tasks: Vec<Box<SpaceTask>>,
        /// Optional speaker-attributed Tape segments from diarization.
        tape_segments: Vec<TapeSegmentData>,
        /// Open linked task ids replaced by a completed→completed reprocess.
        replaced_task_ids: Vec<String>,
        /// Clear stored diarization segments (e.g. re-transcribe / no-speech).
        clear_tape_segments: bool,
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
    /// Persist the clipboard auto-detect suggestion toggle.
    StoreSaveClipboardSuggest {
        /// `true` when focus-time clipboard probing should suggest captures.
        on: bool,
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
    /// Probe the live OS clipboard for text or image metadata (executed by
    /// [`AiRuntime`], never writing to disk). The reply arrives as
    /// [`CaptureMessage::ClipboardProbeReady`] carrying the same `seq`.
    ProbeClipboard {
        /// Probe sequence id echoed back in the reply.
        seq: u64,
    },
    /// Read the copied image from the OS clipboard into the media directory
    /// and save it as a `CaptureKind::Screenshot` capture.
    CaptureClipboardImage,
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
    MediaAudioPlay { path: String },
    /// Pause the inline voice memo player, keeping the loaded position.
    MediaAudioPause,
    /// Resume the inline voice memo player from the loaded position.
    MediaAudioResume,
    /// Scrub the inline voice memo player to a `0.0..=1.0` fraction.
    MediaAudioSeek { fraction: f32 },
    /// Stop and release the inline voice memo player (output device freed).
    MediaAudioStop,
    /// Start the streaming Tape recorder writing `<media dir>/{stem}.wav`
    /// (mobile ADR-0111 parity: pause/resume, crash-safe header).
    MediaMeetingStart {
        /// File stem for the produced WAV draft.
        stem: String,
    },
    /// Pause the active tape recording (header flushes, clock freezes).
    MediaMeetingPause,
    /// Resume the paused tape recording.
    MediaMeetingResume,
    /// Stop the tape recording; `discard` deletes the draft.
    MediaMeetingStop {
        /// `true` drops the draft instead of keeping it.
        discard: bool,
    },
    /// Open a saved WAV memo from `start_position_ms` — the marker-seek
    /// path that survives the open-race worker seed. `auto_play = false`
    /// opens the memo paused at the seed (seek-only marker taps).
    MediaAudioPlayAt {
        /// WAV path to open.
        path: String,
        /// Playback start position in ms.
        start_position_ms: u64,
        /// `true` starts output immediately; `false` opens paused.
        auto_play: bool,
    },
    /// Jump the active memo player to an absolute position in ms.
    MediaAudioSeekMs {
        /// Target position in ms from the start of the memo.
        position_ms: u64,
    },
}

/// Ai-domain effect payloads.
#[derive(Debug, Clone, PartialEq)]
pub enum AiEffect {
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
        /// Tape Mode capture (mobile ADR-0111 parity): forces the chunked
        /// Map-Reduce pipeline even for a short transcript.
        is_meeting: bool,
        /// Transcript from a previous run of this capture (re-process):
        /// non-blank, the pipeline reuses it verbatim instead of paying
        /// for Whisper again — the audio file never changes between runs.
        existing_transcript: Option<String>,
        /// `Default tape type` snapshot from `Settings > Tape` (ADR-0011).
        tape_kind_default: TapeKindPreference,
        /// `Identify speakers` snapshot from `Settings > Tape` (ADR-0011 Slice 2).
        tape_diarization_enabled: bool,
    },
    /// Cooperatively cancel the tracked Local AI job for one capture: the
    /// runtime flips the job's shared `Arc<AtomicBool>` cancellation flag so
    /// the pipeline stops at its next stage boundary and any late output is
    /// discarded before it can reach the store.
    AiCancelProcessing {
        /// Capture identifier whose processing job is cancelled.
        capture_id: String,
    },
    /// Run an ephemeral inline "Ask this tape" Q&A turn (ADR-0012 Slice 2).
    AiAskTape {
        /// Capture identifier being asked about.
        capture_id: String,
        /// Monotonic sequence number for stale-reply discard.
        seq: u64,
        /// User question.
        question: String,
        /// Up to 3 prior `(question, answer)` turns (prompt keeps last 2).
        prior_turns: Vec<(String, String)>,
        /// Endpoint configuration snapshot.
        config: Box<AiConfigData>,
        /// Managed runtime configuration snapshot.
        managed: Box<ManagedAiConfigData>,
    },
    /// Cancel any in-flight inline "Ask this tape" request.
    AiCancelTapeAsk,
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
    /// Cancel the active preset or speaker-model download.
    AiCancelDownload,
    /// Download the standalone ~32 MB speaker diarization model pack.
    AiDownloadDiarizationModels,
    /// Delete the standalone speaker diarization ONNX models.
    AiDeleteDiarizationModels,
    /// "Enroll from voice notes" (ADR-0011 Slice 3): extract one voiceprint
    /// per candidate WAV (>= 5 s of decoded audio) and run the enrollment
    /// consensus on the background thread.
    AiEnrollSelfVoice {
        /// `(capture_id, wav_path)` candidates in list order, max 8.
        candidates: Vec<(String, String)>,
        /// Managed AI configuration snapshot (speaker model resolution).
        managed: Box<ManagedAiConfigData>,
    },
    /// Extract the voiceprint of the just-recorded 10-second sample; the
    /// single-use WAV is deleted whatever the outcome.
    AiEmbedVoiceSample {
        /// WAV path of the recorded sample.
        path: String,
        /// Managed AI configuration snapshot (speaker model resolution).
        managed: Box<ManagedAiConfigData>,
    },
    /// "Remember this voice": extract one cluster voiceprint from the tape
    /// audio over the cluster's segment turns.
    AiRememberTapeSpeaker {
        /// Capture carrying the cluster.
        capture_id: String,
        /// Cluster whose segments define the slice window.
        cluster_id: u32,
        /// Chosen label (draft rename or existing cluster label).
        label: String,
        /// Linked profile id to update via running average (`None` mints a new id).
        existing_profile_id: Option<String>,
        /// Tape audio WAV path.
        wav_path: String,
        /// `(start_ms, end_ms)` of every segment in the cluster.
        turns: Vec<(u64, u64)>,
        /// Managed AI configuration snapshot (speaker model resolution).
        managed: Box<ManagedAiConfigData>,
    },
    /// Open the native OS file picker for a custom model path slot.
    PickCustomModelFile {
        /// Target custom model slot.
        field: AiCustomPathField,
    },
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
}

/// PeerSync-domain effect payloads.
#[derive(Debug, Clone, PartialEq)]
pub enum PeerSyncEffect {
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
    // -- ADR-0110 (mobile) vault-key recovery & rotation --------------------
    /// Open the native save dialog for the `.essencia-key` export file
    /// (executed by [`AiRuntime`] — media family, never [`StoreRuntime`]).
    PickRecoverySaveFile,
    /// Open the native open dialog for an existing `.essencia-key` file
    /// (executed by [`AiRuntime`] — media family).
    PickRecoveryKeyFile,
    /// Seal the current vault key under `passphrase` and write the ESSAKEY1
    /// envelope to the user-chosen `path` (executed by [`StoreRuntime`] via
    /// `PeerSyncService`; the passphrase never leaves this effect — it is
    /// not persisted or logged).
    StoreExportRecoveryKey {
        /// Passphrase for the Argon2id sealing (≥ floor, validated in-app).
        passphrase: String,
        /// User-chosen `.essencia-key` destination.
        path: String,
    },
    /// Read the picked `.essencia-key` file and open it under `passphrase`:
    /// adopt directly on a pristine workspace, or report the ADR-0090-style
    /// choice when local user data exists.
    StoreRestoreRecoveryKey {
        /// Picked `.essencia-key` file path.
        path: String,
        /// Passphrase for the Argon2id opening.
        passphrase: String,
    },
    /// Restore choice: `erase: false` re-seals the local log under the
    /// restored key and adopts it (merge); `erase: true` wipes the workspace
    /// first, then adopts (erase — armed two-step in-app).
    StoreRestoreRecoveryChoice {
        /// Picked `.essencia-key` file path.
        path: String,
        /// Passphrase for the Argon2id opening.
        passphrase: String,
        /// `true` = erase & adopt, `false` = merge & adopt.
        erase: bool,
    },
    /// Rotate the vault key: fresh 32-byte key, atomic re-seal of the sync
    /// log, keyring persistence, and `paired_devices` cleared (executed by
    /// [`StoreRuntime`] via `PeerSyncService`).
    StoreRotateVaultKey,
}

/// Hotkey-domain effect payloads.
#[derive(Debug, Clone, PartialEq)]
pub enum HotkeyEffect {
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
}

/// Backup-domain effect payloads.
#[derive(Debug, Clone, PartialEq)]
pub enum BackupEffect {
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
    /// Open the native OS file picker for choosing a backup import file
    /// (executed by [`AiRuntime::execute_media`]).
    PickBackupFile,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AppEffect {
    /// FTS5 BM25 search over local captures/tasks (Phase 5D), executed by
    /// the [`StoreRuntime`]; the reply echoes `seq` for staleness gating.
    StoreSearch {
        /// Search sequence number at emit time.
        seq: u64,
        /// Trimmed query text.
        query: String,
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
    /// Persist the selected UI icon pack.
    StoreSaveIconPack {
        /// Selected icon pack.
        pack: IconPack,
    },
    /// Persist the `Default tape type` override (ADR-0011).
    StoreSaveTapeKindDefault {
        /// Selected tape type preference.
        preference: TapeKindPreference,
    },
    /// Persist the `Identify speakers` toggle (ADR-0011 Slice 2).
    StoreSaveTapeDiarizationEnabled {
        /// `true` when automatic speaker separation is enabled.
        enabled: bool,
    },
    /// Load active saved voice profiles from SQLite (`Settings > Tape`).
    StoreLoadSpeakerProfiles,
    /// Rename an active saved voice profile in SQLite.
    StoreRenameSpeakerProfile {
        /// Profile id.
        id: String,
        /// Trimmed replacement display name.
        new_display_name: String,
    },
    /// Soft-delete a saved voice profile and zero its embedding blob.
    StoreDeleteSpeakerProfile {
        /// Profile id.
        id: String,
    },
    /// Save one voiceprint sample as a speaker profile ("Remember this voice"
    /// / single-sample "Capture 10 seconds"); replies with the profile id.
    StoreRememberTapeSpeaker {
        /// Existing profile to merge into (`None` mints a new id).
        existing_profile_id: Option<String>,
        /// Display name for the profile.
        display_name: String,
        /// `true` for the self ("You") profile.
        is_self: bool,
        /// L2-normalized 256-dim voiceprint (LE f32, 1024 bytes).
        embedding_bytes: Vec<u8>,
    },
    /// Save a consensus-enrolled self voice profile with its exact inlier
    /// `sample_count`, replacing any prior self centroid cleanly.
    StoreSaveSelfVoice {
        /// Existing self profile id (`None` mints a new id).
        existing_profile_id: Option<String>,
        /// Display name (preserves custom rename, defaults to "You").
        display_name: String,
        /// L2-normalized 256-dim centroid (LE f32, 1024 bytes).
        embedding_bytes: Vec<u8>,
        /// Exact number of inlier samples averaged into this centroid.
        sample_count: u32,
    },
    /// Link one tape cluster to a saved speaker profile (label + profile id).
    StoreLinkTapeSpeakerProfile {
        /// Capture carrying the cluster.
        capture_id: String,
        /// Cluster to relink.
        cluster_id: u32,
        /// Profile the cluster now belongs to.
        profile_id: String,
        /// Chosen label to persist onto `tape_segments` + `captures.transcript`.
        label: String,
    },
    /// Rename one tape speaker cluster for this tape only.
    StoreRenameTapeSpeaker {
        /// Capture carrying the cluster.
        capture_id: String,
        /// Cluster to rename.
        cluster_id: u32,
        /// New tape-local label.
        label: String,
    },
    /// Merge one tape speaker cluster into another for this tape.
    StoreMergeTapeSpeakers {
        /// Capture carrying both clusters.
        capture_id: String,
        /// Cluster whose segments fold into the target.
        source_cluster_id: u32,
        /// Cluster receiving the segments.
        target_cluster_id: u32,
    },
    /// Load attributed segments for one capture (inspector chip strip).
    StoreLoadTapeSegments {
        /// Capture to load segments for.
        capture_id: String,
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
    /// Reload the full local workspace and preferences from the store.
    StoreReloadWorkspace,
    /// Open an `http://` or `https://` URL in the user's default browser.
    OpenExternalUrl(String),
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
    /// Capture-domain effect payloads.
    Capture(CaptureEffect),
    /// Ai-domain effect payloads.
    Ai(AiEffect),
    /// PeerSync-domain effect payloads.
    PeerSync(PeerSyncEffect),
    /// Hotkey-domain effect payloads.
    Hotkey(HotkeyEffect),
    /// Backup-domain effect payloads.
    Backup(BackupEffect),
}

impl AppEffect {
    /// `true` when the effect belongs to [`StoreRuntime`] (local SQLite).
    pub fn is_store(&self) -> bool {
        match self {
            // Recovery file dialogs are media-family (native pickers via
            // `AiRuntime`), never store effects.
            Self::PeerSync(
                PeerSyncEffect::PickRecoverySaveFile | PeerSyncEffect::PickRecoveryKeyFile,
            ) => false,
            Self::PeerSync(_)
            | Self::Backup(
                BackupEffect::StoreExportBackup { .. } | BackupEffect::StoreImportBackup { .. },
            ) => true,
            Self::NotifyTaskDue { .. }
            | Self::OpenExternalUrl(_)
            | Self::Backup(BackupEffect::PickBackupFile)
            | Self::Ai(AiEffect::PickCustomModelFile { .. })
            | Self::Capture(
                CaptureEffect::MediaCaptureScreen { .. }
                | CaptureEffect::MediaPasteClipboard { .. }
                | CaptureEffect::ProbeClipboard { .. }
                | CaptureEffect::CaptureClipboardImage
                | CaptureEffect::MediaStartVoice { .. }
                | CaptureEffect::MediaStopVoice { .. }
                | CaptureEffect::MediaAudioPlay { .. }
                | CaptureEffect::MediaAudioPause
                | CaptureEffect::MediaAudioResume
                | CaptureEffect::MediaAudioSeek { .. }
                | CaptureEffect::MediaAudioStop
                | CaptureEffect::MediaMeetingStart { .. }
                | CaptureEffect::MediaMeetingPause
                | CaptureEffect::MediaMeetingResume
                | CaptureEffect::MediaMeetingStop { .. }
                | CaptureEffect::MediaAudioPlayAt { .. }
                | CaptureEffect::MediaAudioSeekMs { .. },
            )
            | Self::Ai(
                AiEffect::AiProcessCapture { .. }
                | AiEffect::AiCancelProcessing { .. }
                | AiEffect::AiAskTape { .. }
                | AiEffect::AiCancelTapeAsk
                | AiEffect::AiCheckHealth { .. }
                | AiEffect::AiRefreshManagedStatus { .. }
                | AiEffect::AiDownloadPreset { .. }
                | AiEffect::AiCancelDownload
                | AiEffect::AiDownloadDiarizationModels
                | AiEffect::AiDeleteDiarizationModels
                | AiEffect::AiDeletePreset { .. }
                | AiEffect::AiStartManaged { .. }
                | AiEffect::AiStopManaged { .. }
                | AiEffect::AiSetKeepWarm { .. }
                | AiEffect::AiEnrollSelfVoice { .. }
                | AiEffect::AiEmbedVoiceSample { .. }
                | AiEffect::AiRememberTapeSpeaker { .. },
            )
            | Self::Hotkey(
                HotkeyEffect::OpenGlobalShortcutPortal
                | HotkeyEffect::ApplyNiriGlobalHotkeys { .. },
            ) => false,
            Self::Capture(
                CaptureEffect::StoreSaveCapture { .. }
                | CaptureEffect::StoreSaveTask { .. }
                | CaptureEffect::StoreSaveAiResult { .. }
                | CaptureEffect::StoreToggleTask { .. }
                | CaptureEffect::StoreDeleteCapture { .. }
                | CaptureEffect::StoreTrashCapture { .. }
                | CaptureEffect::StoreRestoreCapture { .. }
                | CaptureEffect::StorePermanentlyDeleteCapture { .. }
                | CaptureEffect::StoreEmptyTrash
                | CaptureEffect::StoreUpdateCaptureContent { .. }
                | CaptureEffect::StoreDeleteTask { .. }
                | CaptureEffect::StoreDeleteEvent { .. }
                | CaptureEffect::StoreDeleteCollection { .. }
                | CaptureEffect::StoreSaveCollection { .. }
                | CaptureEffect::StoreToggleCollectionMembership { .. }
                | CaptureEffect::StoreSaveClipboardSuggest { .. },
            )
            | Self::Ai(
                AiEffect::StoreSaveAiConfig { .. } | AiEffect::StoreSaveManagedAiConfig { .. },
            )
            | Self::Hotkey(
                HotkeyEffect::StoreSaveHotkeys { .. } | HotkeyEffect::StoreSaveGlobalHotkeys { .. },
            )
            | Self::StoreSearch { .. }
            | Self::StoreSaveTheme { .. }
            | Self::StoreSaveExtraDark { .. }
            | Self::StoreSaveIconPack { .. }
            | Self::StoreSaveTapeKindDefault { .. }
            | Self::StoreSaveTapeDiarizationEnabled { .. }
            | Self::StoreLoadSpeakerProfiles
            | Self::StoreRenameSpeakerProfile { .. }
            | Self::StoreDeleteSpeakerProfile { .. }
            | Self::StoreRememberTapeSpeaker { .. }
            | Self::StoreSaveSelfVoice { .. }
            | Self::StoreLinkTapeSpeakerProfile { .. }
            | Self::StoreRenameTapeSpeaker { .. }
            | Self::StoreMergeTapeSpeakers { .. }
            | Self::StoreLoadTapeSegments { .. }
            | Self::StoreSaveSidebarMode { .. }
            | Self::StoreSaveReducedMotion { .. }
            | Self::StoreSaveTaskReminders { .. }
            | Self::StoreClearWorkspace
            | Self::StoreReloadWorkspace => true,
        }
    }

    /// `true` when the effect belongs to [`AiRuntime`] (media capture).
    pub fn is_media(&self) -> bool {
        matches!(
            self,
            Self::OpenExternalUrl(_)
                | Self::Backup(BackupEffect::PickBackupFile)
                | Self::PeerSync(
                    PeerSyncEffect::PickRecoverySaveFile | PeerSyncEffect::PickRecoveryKeyFile
                )
                | Self::Ai(AiEffect::PickCustomModelFile { .. })
                | Self::Capture(
                    CaptureEffect::MediaCaptureScreen { .. }
                        | CaptureEffect::MediaPasteClipboard { .. }
                        | CaptureEffect::ProbeClipboard { .. }
                        | CaptureEffect::CaptureClipboardImage
                        | CaptureEffect::MediaStartVoice { .. }
                        | CaptureEffect::MediaStopVoice { .. }
                        | CaptureEffect::MediaAudioPlay { .. }
                        | CaptureEffect::MediaAudioPause
                        | CaptureEffect::MediaAudioResume
                        | CaptureEffect::MediaAudioSeek { .. }
                        | CaptureEffect::MediaAudioStop
                        | CaptureEffect::MediaMeetingStart { .. }
                        | CaptureEffect::MediaMeetingPause
                        | CaptureEffect::MediaMeetingResume
                        | CaptureEffect::MediaMeetingStop { .. }
                        | CaptureEffect::MediaAudioPlayAt { .. }
                        | CaptureEffect::MediaAudioSeekMs { .. }
                )
        )
    }

    /// `true` when the effect belongs to [`AiRuntime`] (Local AI pipeline).
    pub fn is_ai(&self) -> bool {
        matches!(
            self,
            Self::Ai(
                AiEffect::AiProcessCapture { .. }
                    | AiEffect::AiCancelProcessing { .. }
                    | AiEffect::AiAskTape { .. }
                    | AiEffect::AiCancelTapeAsk
                    | AiEffect::AiCheckHealth { .. }
                    | AiEffect::AiRefreshManagedStatus { .. }
                    | AiEffect::AiDownloadPreset { .. }
                    | AiEffect::AiCancelDownload
                    | AiEffect::AiDownloadDiarizationModels
                    | AiEffect::AiDeleteDiarizationModels
                    | AiEffect::AiDeletePreset { .. }
                    | AiEffect::AiStartManaged { .. }
                    | AiEffect::AiStopManaged { .. }
                    | AiEffect::AiSetKeepWarm { .. }
            )
        )
    }

    /// `true` when the effect belongs to the Layer-2 hotkey runtime wiring
    /// (ADR-0007 OS global hotkey effects, executed via `crate::app::ipc_runtime`).
    pub fn is_hotkey(&self) -> bool {
        matches!(
            self,
            Self::Hotkey(
                HotkeyEffect::OpenGlobalShortcutPortal
                    | HotkeyEffect::ApplyNiriGlobalHotkeys { .. }
            )
        )
    }

    /// `true` when the effect is a best-effort OS notification executed
    /// directly by the Layer-2 shell (task due reminders, ADR-0010).
    pub fn is_notify(&self) -> bool {
        matches!(self, Self::NotifyTaskDue { .. })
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

/// Inline Detail Inspector capture edit state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InlineEditState {
    /// Capture whose Detail Inspector fields are in inline edit mode
    /// (`None` when not editing).
    pub editing_capture_id: Option<String>,
    /// Inline-edit title draft (seeded from the capture on edit start).
    pub edit_title_draft: String,
    /// Inline-edit body draft (seeded from the capture on edit start).
    pub edit_body_draft: String,
}

/// Workspace backup export/import state.
#[derive(Debug, Clone, PartialEq)]
pub struct BackupState {
    /// `true` while a workspace backup export is in flight; re-requests are
    /// ignored until [`AppMessage::ExportBackupFinished`] clears it.
    pub export_in_progress: bool,
    /// Last backup export outcome: the exported folder + media counts,
    /// or the failure reason (`None` until the first export).
    pub last_export_result: Option<Result<BackupExportOutcome, String>>,
    /// "Include images and audio" export toggle (ADR-0096), default ON.
    pub backup_include_media: bool,
    /// Backup import path draft (folder or `backup.json` file path).
    pub backup_import_path: String,
    /// `true` while a backup import-merge is in flight.
    pub import_in_progress: bool,
    /// `true` while the native OS file picker for backup import is open.
    pub browsing_import_file: bool,
    /// Last import-merge outcome: honest applied counts, or the failure
    /// reason (`None` until the first import is attempted).
    pub last_import_result: Option<Result<BackupImportOutcome, String>>,
}

impl Default for BackupState {
    fn default() -> Self {
        Self {
            export_in_progress: false,
            last_export_result: None,
            backup_include_media: true,
            backup_import_path: String::new(),
            import_in_progress: false,
            browsing_import_file: false,
            last_import_result: None,
        }
    }
}

/// In-app and global hotkey rebind capture state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HotkeyRebindState {
    /// Hotkey action whose keycap is currently recording a new combo
    /// (`None` = no rebind capture mode). Session-only: never persisted.
    pub rebinding_hotkey: Option<HotkeyAction>,
    /// Inline validation/conflict copy shown while rebinding (`None` = idle).
    pub hotkey_rebind_feedback: Option<String>,
    /// Global action whose keycap is currently recording a new combo
    /// (`None` = no global rebind capture mode). Session-only. Exactly one
    /// of `rebinding_hotkey` / `rebinding_global_hotkey` can be active.
    pub rebinding_global_hotkey: Option<GlobalHotkeyAction>,
    /// Inline validation/conflict copy for the global rebind row.
    pub global_hotkey_rebind_feedback: Option<String>,
    /// Whether the compositor CLI triggers & config snippet disclosure row in
    /// Settings → Capture is expanded (defaults to `false`).
    pub compositor_setup_expanded: bool,
}

/// Independent collapsible sections inside Settings → Local Models.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalAiSection {
    /// Text model preset picker dropdown.
    TextPicker,
    /// Speech model picker dropdown.
    SpeechPicker,
    /// Speaker models picker dropdown (Pass 1.7).
    SpeakerPicker,
    /// Engine configuration / diagnostics details card.
    DiagnosticsDetails,
    /// Manage downloaded model files section.
    ManageFiles,
}

/// Local and managed AI configuration, probe, and download state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ManagedAiState {
    /// Local AI endpoint configuration (editable in Settings).
    pub ai_config: AiConfigData,
    /// Last Local AI health probe result (`None` until first check).
    pub ai_health: Option<AiHealthData>,
    /// `true` while a health probe is in flight.
    pub ai_health_checking: bool,
    /// Managed-AI configuration (runtime mode, preset, compute target).
    pub config: ManagedAiConfigData,
    /// Last managed-AI status snapshot (`None` until first refresh).
    pub managed_ai_status: Option<ManagedAiStatusData>,
    /// Live preset download `(artifact label, fraction)` while one is active.
    pub ai_download_active: Option<(String, f32)>,
    /// Recoverable managed-AI operation error banner, if any.
    pub ai_managed_error: Option<String>,
    /// `true` while the Settings → Local Models "Engine configuration" /
    /// diagnostics details card is open. Collapsed by default.
    pub ai_advanced_expanded: bool,
    /// `true` while the text model preset picker dropdown is expanded.
    pub text_picker_expanded: bool,
    /// `true` while the speech model picker dropdown is expanded.
    pub speech_picker_expanded: bool,
    /// `true` while the speaker models picker dropdown is expanded.
    pub speaker_picker_expanded: bool,
    /// `true` while the manage downloaded model files section is expanded.
    pub manage_files_expanded: bool,
    /// Raw (untrimmed) text typed into a custom-AI path field while the user
    /// is mid-edit (`field -> draft`, `AiCustomPathField`). Session-only:
    /// never persisted, never disk-probed. Applying a draft trims it into
    /// [`AppState::managed_ai`] and removes the entry; an external
    /// `AiManagedConfigChanged` drops every pending draft.
    pub ai_path_drafts: BTreeMap<AiCustomPathField, String>,
    /// Probed kind of the Custom LLM `.gguf` (`None` until a path is set):
    /// refreshed by the Layer-5 probe whenever the managed-AI config
    /// changes or a workspace loads, then badged in Settings → Local AI.
    pub custom_llm_gguf_kind: Option<GgufKindData>,
    /// Probed kind of the Custom vision-projector `.gguf`, same lifecycle
    /// as [`AppState::custom_llm_gguf_kind`].
    pub custom_mmproj_gguf_kind: Option<GgufKindData>,
    /// Curated preset armed for deletion via the inline confirmation banner.
    pub pending_delete_preset: Option<ModelPreset>,
    /// Custom model path slot currently awaiting the native OS file picker.
    pub browsing_custom_path: Option<AiCustomPathField>,
}

/// Per-run override options for reprocessing a capture from the inspector.
/// Never mutates persisted settings (`managed_ai.config`, `tape_kind_default`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcessCaptureOverride {
    /// One-time engine runtime mode override (`None` uses saved default).
    pub engine_mode: Option<AiRuntimeMode>,
    /// When `true`, ignore stored transcript and re-run Whisper on audio.
    pub retranscribe_audio: bool,
    /// One-time tape kind override (`None` uses saved default).
    pub tape_kind_override: Option<TapeKindPreference>,
}

/// Transient state for the inspector split-button override panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectorProcessMenuState {
    /// Whether the inline override panel is currently open under `action_bar`.
    pub open: bool,
    /// Draft one-time engine selection.
    pub engine_mode: AiRuntimeMode,
    /// Draft one-time re-transcribe toggle.
    pub retranscribe_audio: bool,
    /// Draft one-time tape kind selection.
    pub tape_kind: TapeKindPreference,
}

impl Default for InspectorProcessMenuState {
    fn default() -> Self {
        Self {
            open: false,
            engine_mode: AiRuntimeMode::Managed,
            retranscribe_audio: false,
            tape_kind: TapeKindPreference::Auto,
        }
    }
}

/// Inspector content tab (ADR-0012 Slice 2 Option A): Overview shows the
/// standard capture sections; Ask shows the grounded tape Q&A. Resets to
/// Overview whenever the selected capture changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InspectorTab {
    /// Standard capture detail sections.
    #[default]
    Overview,
    /// Grounded "Ask this tape" conversation.
    Ask,
}

/// Inline marker-label editing state: which `(capture_id, marker position)`
/// pair is being relabeled and the current draft text. Resets whenever the
/// selected capture changes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MarkerEditState {
    /// Capture whose marker line is being edited (`None` when idle).
    pub editing_capture_id: Option<String>,
    /// Raw marker position in ms of the line being relabeled.
    pub editing_marker_ms: u64,
    /// Draft label text for the marker line.
    pub draft: String,
}

/// Ephemeral inline "Ask this tape" state inside the Tape Inspector
/// (ADR-0012 Slice 2). Resets whenever the selected capture changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TapeAskState {
    /// Current question input draft.
    pub draft: String,
    /// `true` while a generation request is in flight.
    pub busy: bool,
    /// Wall-clock anchor for the animated `Thinking…` indicator; `None`
    /// whenever settled (the animation only runs while [`Self::busy`]).
    pub busy_started: Option<std::time::Instant>,
    /// Monotonic sequence number used to discard stale or cancelled replies.
    pub seq: u64,
    /// Capture id the active session belongs to.
    pub capture_id: Option<String>,
    /// Submitted question for the in-flight request (recorded into `turns` on success).
    pub pending_question: Option<String>,
    /// Completed `(question, answer)` turns (capped at 3).
    pub turns: Vec<(String, String)>,
    /// Latest grounded answer.
    pub answer: Option<String>,
    /// Unique cited timestamps parsed from `answer`, in first-appearance order.
    pub cited_timestamps_ms: Vec<u64>,
    /// Citation rail viewport edges (mobile Pass 1.7 parity): drives the
    /// sidebar-surface edge fades on the inspector's citation strip. Reset
    /// on submit, clear, and finish — a stale fade over a short rail would
    /// hide chips that are fully visible.
    pub citation_can_scroll_left: bool,
    /// `true` when the citation rail can scroll toward the right edge.
    pub citation_can_scroll_right: bool,
    /// Honest failure message when the request fails.
    pub error: Option<String>,
}

/// Search overlay query, selection, and result state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SearchOverlayState {
    /// Current search query.
    pub search_query: String,
    /// Highlighted row inside the Search overlay results, counted across
    /// captures first and then tasks (0 when nothing is highlighted yet).
    pub search_selected_index: usize,
    /// Whether the centered Search modal dialog is open.
    pub search_open: bool,
    /// Monotonic sequence number for dropping stale async search replies.
    pub search_seq: u64,
    /// Local FTS5 capture hit ids for the current query, BM25 order first
    /// (`None` until the store answers — falls back to substring filter).
    pub local_search_capture_ids: Option<Vec<String>>,
    /// Local FTS5 task hit ids for the current query, BM25 order first.
    pub local_search_task_ids: Option<Vec<String>>,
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
    /// Selected bundled icon pack (`Classic` by default), persisted in SQLite.
    pub icon_pack: IconPack,
    /// Persisted `Default tape type` override (`Auto` by default).
    pub tape_kind_default: TapeKindPreference,
    /// Persisted `Identify speakers` toggle (`false` by default).
    pub tape_diarization_enabled: bool,
    /// Live install state of the standalone ~32 MB speaker model pack.
    pub diarization_models_installed: bool,
    /// Live speaker model download `(label, fraction)` when active.
    pub diarization_download_active: Option<(String, f32)>,
    /// Auto-enable `Identify speakers` once the current download succeeds.
    pub diarization_enable_on_complete: bool,
    /// Copyable error message from the last speaker model download/delete.
    pub diarization_error: Option<String>,
    /// `true` while Delete speaker models awaits confirmation.
    pub confirming_delete_diarization_models: bool,
    /// Live active saved voice profiles (`Settings > Tape`).
    pub speaker_profiles: Vec<SpeakerProfileSummary>,
    /// Profile id currently being renamed inline in `Settings > Tape`.
    pub renaming_speaker_id: Option<String>,
    /// Draft text for the inline speaker rename input.
    pub renaming_speaker_draft: String,
    /// Profile id armed for confirmation-gated Forget in `Settings > Tape`.
    pub confirming_delete_speaker_id: Option<String>,
    /// Per-capture attributed tape segments powering the inspector's speaker
    /// chip strip (loaded lazily when a tape capture is selected).
    pub tape_segments: BTreeMap<String, Vec<TapeSegmentData>>,
    /// Selected `(capture_id, cluster_id)` speaker chip in the inspector.
    pub speaker_chip: Option<(String, u32)>,
    /// Draft for the "Name for this tape" rename input.
    pub speaker_rename_draft: String,
    /// `true` while a tape speaker write / voiceprint extraction runs.
    pub speaker_action_busy: bool,
    /// Honest error from the last failed tape speaker action.
    pub speaker_action_error: Option<String>,
    /// Pending `(capture_id, cluster_id, label)` awaiting its saved profile id
    /// ("Remember this voice" two-step: extract → save profile → link).
    pub pending_tape_link: Option<(String, u32, String)>,
    /// Honest status line of the last "Your voice" enrollment pass.
    pub self_voice_status: Option<String>,
    /// `true` while the voice-note enrollment consensus runs.
    pub self_voice_busy: bool,
    /// Live state of the "Capture 10 seconds" sample recorder panel
    /// (`None` = closed).
    pub voice_sample: Option<VoiceSampleState>,
    /// Honest status line shown in the shell.
    pub status: String,
    /// Currently selected navigation view.
    pub view: WorkspaceView,
    /// Currently selected sub-menu tab inside Settings (`None` = index list).
    pub settings_tab: Option<SettingsTab>,
    /// Back history stack for mouse Back button navigation.
    pub nav_back_stack: Vec<NavEntry>,
    /// Forward history stack for mouse Forward button navigation.
    pub nav_forward_stack: Vec<NavEntry>,
    /// `true` while Settings → About open-source licenses list is expanded.
    pub about_licenses_expanded: bool,
    /// Load state of the currently selected view.
    pub load_state: ViewLoadState,
    /// Captures in the library (synthetic sample data).
    pub captures: Vec<Capture>,
    /// Capture selected for the detail inspector, if any.
    pub selected_capture: Option<String>,
    /// `true` while the inspector's collapsible transcript block is
    /// expanded (`false` = collapsed default; reset whenever the selected
    /// capture changes, mobile inspector parity).
    pub inspector_transcript_expanded: bool,
    /// Active inspector content tab (ADR-0012 Slice 2 Option A): Overview
    /// shows the standard sections, Ask the grounded tape conversation.
    /// Resets to Overview whenever the selected capture changes.
    pub inspector_tab: InspectorTab,
    /// Transient state for the inspector split-button override panel.
    pub inspector_process_menu: InspectorProcessMenuState,
    /// Inline marker-label editor state (ADR-0111 Invariant 1 relabel):
    /// which marker line is armed and its draft text. Resets whenever the
    /// selected capture changes.
    pub marker_edit: MarkerEditState,
    /// Ephemeral inline "Ask this tape" session state (ADR-0012 Slice 2).
    pub tape_ask: TapeAskState,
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
    /// Grouped SearchOverlayState state.
    pub search_overlay: SearchOverlayState,
    /// Library kind-filter chip (`None` shows every kind). Mutually
    /// exclusive with `library_tape_filter`.
    pub library_filter: Option<CaptureKind>,
    /// Library Tape filter armed (Tape Mode slice 4): the grid keeps only
    /// captures whose tags match the invariant tape tag (`is_tape_tag` —
    /// canonical `tape` or the legacy `meeting` read-compat spelling).
    pub library_tape_filter: bool,
    /// Library filter rail can scroll toward the left (edge fade, Pass 1.7).
    pub library_can_scroll_left: bool,
    /// Library filter rail can scroll toward the right (edge fade, Pass 1.7).
    pub library_can_scroll_right: bool,
    /// For You filter pill (`None` = the full partitioned home: Overdue,
    /// Today, Upcoming). A selected bucket shows only that bucket's section.
    pub for_you_bucket: Option<ForYouBucket>,
    /// For You filter rail can scroll toward the left (edge fade, Pass 1.7).
    pub for_you_can_scroll_left: bool,
    /// For You filter rail can scroll toward the right (edge fade, Pass 1.7).
    pub for_you_can_scroll_right: bool,
    /// Whether the Quick Capture modal dialog is open.
    pub quick_capture_open: bool,
    /// Layout mode of the navigation sidebar (boots Docked).
    pub sidebar_mode: SidebarMode,
    /// Reduced-motion preference: when true, spring animations snap
    /// instantly at 0ms instead of animating (boots false).
    pub reduced_motion: bool,
    /// Collection selected in the Collections view, if any.
    pub selected_collection: Option<String>,
    /// Draft name for a new collection being created.
    pub collection_draft: String,
    /// Honest local sync status (never claims a cloud connection).
    pub sync_status: SyncStatus,
    /// Device-to-device peer-sync panel state (Phase B4a/D11) — separate
    /// from [`AppState::sync_status`].
    pub peer_sync: PeerSyncState,
    /// Services facade producing sample data and the sync boundary.
    pub service: SpaceService,
    /// Recoverable local persistence error banner, if any (Phase 5D).
    pub persistence_error: Option<String>,
    /// Human-readable local store location (empty until first load).
    pub db_location: String,
    /// `true` once a real SQLite workspace has been loaded via
    /// [`AppMessage::WorkspaceLoaded`]: local mutations persist to the store
    /// directly.
    pub store_backed: bool,
    /// Grouped ManagedAiState state.
    pub managed_ai: ManagedAiState,
    /// Monotonic sequence number for dropping stale media capture replies.
    pub media_request_seq: u64,
    /// Capture ids whose Local AI job the user stopped: the matching
    /// [`AiMessage::AiCaptureProcessed`] reply is discarded (late output
    /// never reaches the store) and the entry is cleared on discard or on
    /// the next processing run for the same capture.
    pub ai_cancelled_jobs: BTreeSet<String>,
    /// Capture `ai_status` recorded immediately before queueing a job so Stop
    /// restores prior state (e.g. `"completed"`) and reprocess dedupe knows
    /// whether the run started from `"completed"`.
    pub prior_ai_status: BTreeMap<String, String>,
    /// Capture ids queued with `retranscribe_audio = true` so empty diarization
    /// output clears stale `tape_segments`.
    pub retranscribe_capture_ids: BTreeSet<String>,
    /// Grouped BackupState state.
    pub backup: BackupState,
    /// Inline Detail Inspector voice memo player state.
    pub audio_playback: AudioPlaybackState,
    /// Opened image lightbox modal (Slice 2B), if any — rendered above
    /// every other overlay and dismissed by Esc/backdrop/`×`.
    pub image_lightbox: Option<ImageLightboxState>,
    /// Tape Mode overlay session (mobile ADR-0111 parity).
    pub meeting: MeetingState,
    /// Live Local AI stage progress `(stage, completed, total)` mirrored
    /// from [`AiRuntime`] per frame while a job runs (inspector
    /// telemetry strip).
    pub live_ai_progress: Option<(String, u64, u64)>,
    /// Trash captures (`deleted_at` set), newest trashed first — never part
    /// of [`AppState::captures`] (Slice 2).
    pub trashed_captures: Vec<Capture>,
    /// `true` while the "Empty Trash?" confirmation dialog is raised.
    pub confirming_empty_trash: bool,
    /// Capture id armed for the inline permanent-delete confirmation.
    pub confirming_permanent_delete_id: Option<String>,
    /// Collection id armed for the inline collection-delete confirmation.
    pub confirming_collection_delete_id: Option<String>,
    /// `true` while the inline "Clear workspace?" confirmation is raised.
    pub confirming_clear_workspace: bool,
    /// Grouped InlineEditState state.
    pub inline_edit: InlineEditState,
    /// Open right-click context menu on a capture or collection, if any.
    pub context_menu: Option<ContextMenuState>,
    /// Last pointer position `(x, y)` in viewport pixels — the anchor used
    /// when a right-click raises the context menu.
    pub cursor_position: (f32, f32),
    /// User-customisable in-app hotkeys, persisted in the SQLite settings
    /// table (same pattern as `theme` / `clipboard_suggest_enabled`).
    pub hotkey_bindings: HotkeyBindings,
    /// Grouped HotkeyRebindState state.
    pub hotkey_rebind: HotkeyRebindState,
    /// User-customisable OS global shortcuts (Settings → Hotkeys, ADR-0007),
    /// persisted in the SQLite settings row `global_hotkey_bindings`.
    pub global_hotkey_bindings: GlobalHotkeyBindings,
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
}
/// Initial honest status line for the offline space.
pub const INITIAL_STATUS: &str = "Local space · synthetic sample data";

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

/// AI pipeline status of a capture that is not being processed (fresh or
/// stopped jobs): mirrors `services::DEFAULT_AI_STATUS` without the app
/// layer reaching into the store for a constant.
pub const AI_STATUS_IDLE: &str = crate::services::DEFAULT_AI_STATUS;

/// Fallback title for a voice capture recorded without a typed title.
pub const VOICE_CAPTURE_TITLE: &str = "Voice memo";
/// Fallback title for a Tape Mode capture saved without a typed title
/// (Tape Mode slice 4 rebrand: the saved title reads "Tape").
pub const TAPE_CAPTURE_TITLE: &str = "Tape";

/// Honest status line once the real SQLite workspace has been loaded.
pub fn store_status(db_location: &str) -> String {
    format!("Local SQLite workspace · {db_location}")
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
    effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreSetLanListening {
        on: true,
    }));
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
        icon_pack: IconPack::default(),
        tape_kind_default: TapeKindPreference::default(),
        tape_diarization_enabled: false,
        diarization_models_installed: false,
        diarization_download_active: None,
        diarization_enable_on_complete: false,
        diarization_error: None,
        confirming_delete_diarization_models: false,
        speaker_profiles: Vec::new(),
        renaming_speaker_id: None,
        renaming_speaker_draft: String::new(),
        confirming_delete_speaker_id: None,
        tape_segments: BTreeMap::new(),
        speaker_chip: None,
        speaker_rename_draft: String::new(),
        speaker_action_busy: false,
        speaker_action_error: None,
        pending_tape_link: None,
        self_voice_status: None,
        self_voice_busy: false,
        voice_sample: None,
        status: INITIAL_STATUS.to_owned(),
        view: WorkspaceView::ForYou,
        settings_tab: None,
        nav_back_stack: Vec::new(),
        nav_forward_stack: Vec::new(),
        about_licenses_expanded: false,
        load_state: ViewLoadState::Ready,
        captures: service.captures().into_iter().map(Capture::from).collect(),
        selected_capture: None,
        inspector_transcript_expanded: false,
        inspector_tab: InspectorTab::default(),
        inspector_process_menu: InspectorProcessMenuState::default(),
        marker_edit: MarkerEditState::default(),
        tape_ask: TapeAskState::default(),
        tasks: service.tasks().into_iter().map(SpaceTask::from).collect(),
        events: service.events().into_iter().map(SpaceEvent::from).collect(),
        collections: service
            .collections()
            .into_iter()
            .map(Collection::from)
            .collect(),
        clipboard_preview: {
            let preview = ClipboardPreview::from(service.clipboard_preview());
            (!preview.text.trim().is_empty()).then_some(preview)
        },
        clipboard_suggest_enabled: true,
        task_reminders_enabled: false,
        task_reminders_fired: BTreeSet::new(),
        clipboard_handled_text: None,
        clipboard_probe_seq: 0,
        quick_capture: QuickCaptureDraft::default(),
        quick_capture_field: QuickCaptureField::Title,
        search_overlay: SearchOverlayState::default(),
        library_filter: None,
        library_tape_filter: false,
        library_can_scroll_left: false,
        library_can_scroll_right: false,
        for_you_bucket: None,
        for_you_can_scroll_left: false,
        for_you_can_scroll_right: false,
        quick_capture_open: false,
        sidebar_mode: SidebarMode::Docked,
        reduced_motion: false,
        selected_collection: None,
        collection_draft: String::new(),
        sync_status: SyncStatus::from(service.sync_status()),
        peer_sync: PeerSyncState::default(),
        service,
        persistence_error: None,
        db_location: String::new(),
        store_backed: false,
        managed_ai: ManagedAiState::default(),
        media_request_seq: 0,
        ai_cancelled_jobs: BTreeSet::new(),
        prior_ai_status: BTreeMap::new(),
        retranscribe_capture_ids: BTreeSet::new(),
        backup: BackupState::default(),
        audio_playback: AudioPlaybackState::default(),
        image_lightbox: None,
        meeting: MeetingState::default(),
        live_ai_progress: None,
        trashed_captures: Vec::new(),
        confirming_empty_trash: false,
        confirming_permanent_delete_id: None,
        confirming_collection_delete_id: None,
        confirming_clear_workspace: false,
        inline_edit: InlineEditState::default(),
        context_menu: None,
        cursor_position: (0.0, 0.0),
        hotkey_bindings: HotkeyBindings::default(),
        hotkey_rebind: HotkeyRebindState::default(),
        global_hotkey_bindings: GlobalHotkeyBindings::default(),
        global_hotkey_status: GlobalHotkeyStatus::default(),
        app_version: env!("CARGO_PKG_VERSION"),
        core_version: crate::services::core::CORE_VERSION,
        toast: None,
        toast_seq: 0,
    }
}

/// Pure state transition driven by a UI message (discarding emitted async effects).
pub fn update(state: &mut AppState, message: AppMessage) {
    let _ = update_with_effects(state, message);
}

pub use handlers::update_with_effects;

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
        AiCustomPathField::CustomLlmModel => state.managed_ai.config.custom_llm_model = value,
        AiCustomPathField::CustomMmprojModel => state.managed_ai.config.custom_mmproj_model = value,
        AiCustomPathField::CustomWhisperModel => {
            state.managed_ai.config.custom_whisper_model = value
        }
        AiCustomPathField::CustomLlamaBin => state.managed_ai.config.custom_llama_bin = value,
        AiCustomPathField::CustomWhisperBin => state.managed_ai.config.custom_whisper_bin = value,
        AiCustomPathField::ExternalWhisperCli => {
            state.managed_ai.ai_config.whisper_cli_path = value
        }
        AiCustomPathField::CustomDiarizationSegModel => {
            state.managed_ai.config.custom_diarization_seg_model = value
        }
        AiCustomPathField::CustomDiarizationEmbModel => {
            state.managed_ai.config.custom_diarization_emb_model = value
        }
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
        effects.push(AppEffect::Ai(AiEffect::StoreSaveAiConfig {
            config: Box::new(state.managed_ai.ai_config.clone()),
        }));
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
    state.managed_ai.ai_managed_error = None;
    refresh_custom_gguf_kinds(state);
    debug!("managed AI configuration updated");
    effects.push(AppEffect::Ai(AiEffect::StoreSaveManagedAiConfig {
        config: Box::new(state.managed_ai.config.clone()),
    }));
    // Live mirror: an idle watcher ticking right now must respect the
    // new flag instead of unloading engines the user just warmed.
    effects.push(AppEffect::Ai(AiEffect::AiSetKeepWarm {
        enabled: state.managed_ai.config.keep_warm,
    }));
}

/// Re-probes the Custom preset's GGUF files through Layer 5
/// (`crate::services::ai_catalog`) into the badge kinds carried by state.
/// A blank path clears the verdict (`None`); a configured path that is
/// missing or not a readable GGUF probes [`GgufKindData::Unknown`].
fn refresh_custom_gguf_kinds(state: &mut AppState) {
    state.managed_ai.custom_llm_gguf_kind = state
        .managed_ai
        .config
        .custom_llm_model
        .as_deref()
        .filter(|path| !path.trim().is_empty())
        .map(|path| {
            GgufKindData::from(crate::services::probe_gguf_path(std::path::Path::new(path)))
        });
    state.managed_ai.custom_mmproj_gguf_kind = state
        .managed_ai
        .config
        .custom_mmproj_model
        .as_deref()
        .filter(|path| !path.trim().is_empty())
        .map(|path| {
            GgufKindData::from(crate::services::probe_gguf_path(std::path::Path::new(path)))
        });
}

/// Mint a fresh local entity identifier (ADR-0008 §5): UUIDv7, so ids minted
/// across devices sort by creation time — the canonical id `essencia-core`
/// uses for new entities (`ids::new_entity_id()`). Seeded sample/mock ids
/// (`0192f1a2-3b4c-4d5e-8f90-1234567890ab`, `task-1`, `evt-1`, …) are display fixtures and are never
/// re-minted; only newly created local entities get UUIDv7 ids.
fn new_local_id() -> String {
    Uuid::now_v7().to_string()
}

/// Format a recording length as `MM:SS` (or `H:MM:SS` past an hour)
/// from raw milliseconds.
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
    state.search_overlay.search_open = false;
    if state.sidebar_mode == SidebarMode::Overlay {
        state.sidebar_mode = SidebarMode::Hidden;
    }
}

/// Create a new manual collection; returns its id (empty when the name is
/// blank).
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
    debug!("collection created");
    id
}

/// Discard inline capture-edit mode and its drafts.
fn cancel_inline_edit(state: &mut AppState) {
    state.inline_edit.editing_capture_id = None;
    state.inline_edit.edit_title_draft = String::new();
    state.inline_edit.edit_body_draft = String::new();
}

/// The label of the first `[MM:SS]` / `[H:MM:SS]` marker line whose stamp
/// parses to `marker_ms` (trimmed; empty for bare stamps), or `""` when no
/// line matches. Same stamp grammar as [`crate::app::tape::
/// body_marker_stamps`] — used to seed the inline marker-label editor.
fn marker_label_at(body: &str, marker_ms: u64) -> String {
    for line in body.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix('[') else {
            continue;
        };
        let Some(close) = rest.find(']') else {
            continue;
        };
        let stamp = &rest[..close];
        if stamp.is_empty() || !stamp.chars().all(|c| c.is_ascii_digit() || c == ':') {
            continue;
        }
        let parts: Vec<&str> = stamp.split(':').collect();
        if parts.is_empty() || parts.len() > 3 {
            continue;
        }
        let mut ms: u64 = 0;
        let mut valid = true;
        for part in &parts {
            let Ok(value) = part.parse::<u64>() else {
                valid = false;
                break;
            };
            ms = ms.saturating_mul(60).saturating_add(value);
        }
        if valid && ms * 1000 == marker_ms {
            return rest[close + 1..].trim().to_owned();
        }
    }
    String::new()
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
/// state: empty query, zero highlight, and no cached local hits.
/// Any in-flight async search reply is dropped later because its query no
/// longer matches the (now empty) live query.
fn close_search(state: &mut AppState) {
    state.search_overlay.search_open = false;
    state.search_overlay.search_query.clear();
    state.search_overlay.search_selected_index = 0;
    state.search_overlay.local_search_capture_ids = None;
    state.search_overlay.local_search_task_ids = None;
}

/// Applies a new Spotlight query: resets the highlight and hit caches, bumps
/// the search sequence, and routes the lookup to the local store (FTS5).
/// Shared by `SearchQueryChanged` and `SearchByTag`.
fn apply_search_query(state: &mut AppState, query: String, effects: &mut Vec<AppEffect>) {
    state.search_overlay.search_query = query;
    state.search_overlay.search_selected_index = 0;
    state.search_overlay.search_seq = state.search_overlay.search_seq.saturating_add(1);
    state.search_overlay.local_search_capture_ids = None;
    state.search_overlay.local_search_task_ids = None;
    let trimmed = state.search_overlay.search_query.trim().to_owned();
    if !trimmed.is_empty() {
        // FTS5 BM25 answers the local query (Phase 5D).
        effects.push(AppEffect::StoreSearch {
            seq: state.search_overlay.search_seq,
            query: trimmed,
        });
    }
}

#[cfg(test)]
mod tests;
