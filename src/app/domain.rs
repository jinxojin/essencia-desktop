//! Pure application domain models for the Essential Space core (Phase 4C).
//!
//! std + `crate::services` only — no UI toolkit, no database, and no
//! integration imports. All types are owned, `Clone`, `Debug`, `PartialEq`
//! and `Eq` so UI messages and unit tests stay simple.

use std::path::PathBuf;

use crate::services::{
    AiConfig, AiHealthStatus, CaptureDetailRecord, CapturePipelineOutput, CaptureRecord,
    ClipboardRecord, CollectionRecord, EventRecord, ExtractedLinkRecord, ExtractedTaskSpec,
    McpWorkspaceSnapshot, SearchHitIds, ServiceCaptureKind, ServiceTaskStatus, StoreOpenMode,
    SyncInfo, TaskRecord, TodoSuggestionRecord, TranscriptChunkRecord, WorkspaceData,
};

use super::{SidebarMode, ThemeMode};

pub use crate::services::WorkspaceCapabilities;

/// Top-level navigation destination of the Essential Space shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceView {
    /// Personalized overview: events, tasks, and recent captures.
    ForYou,
    /// Capture library with a detail inspector.
    Library,
    /// Manual and smart collections.
    Collections,
    /// Search across captures and tasks.
    Search,
    /// Application settings (including MCP connection and sync status).
    Settings,
}

/// The kind of a capture in the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureKind {
    /// Text note.
    Note,
    /// Voice memo with a transcript placeholder.
    Voice,
    /// Screenshot with a caption placeholder.
    Screenshot,
    /// Saved web page with extracted links.
    Web,
}

impl CaptureKind {
    /// Lowercase label used in filters and search.
    pub fn label(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Voice => "voice",
            Self::Screenshot => "screenshot",
            Self::Web => "web",
        }
    }
}

impl From<ServiceCaptureKind> for CaptureKind {
    fn from(kind: ServiceCaptureKind) -> Self {
        match kind {
            ServiceCaptureKind::Note => Self::Note,
            ServiceCaptureKind::Voice => Self::Voice,
            ServiceCaptureKind::Screenshot => Self::Screenshot,
            ServiceCaptureKind::Web => Self::Web,
        }
    }
}

/// A link extracted from a captured page or note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedLink {
    /// Generic sample URL such as `https://example.com/...`.
    pub url: String,
    /// Link title.
    pub title: String,
    /// Host domain.
    pub domain: String,
}

impl From<ExtractedLinkRecord> for ExtractedLink {
    fn from(record: ExtractedLinkRecord) -> Self {
        ExtractedLink {
            url: record.url,
            title: record.title,
            domain: record.domain,
        }
    }
}

/// A capture in the Essential Space library (synthetic sample data).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    /// Stable identifier.
    pub id: String,
    /// Capture kind.
    pub kind: CaptureKind,
    /// Display title.
    pub title: String,
    /// Short summary line.
    pub summary: String,
    /// Full body text (may be empty).
    pub body: String,
    /// Duration label for voice captures.
    pub audio_duration: Option<String>,
    /// Caption for screenshot captures.
    pub image_caption: Option<String>,
    /// Key of a synthetic sample image asset, if any.
    pub image_asset: Option<String>,
    /// Disk path of recorded audio media, if a recording exists.
    pub audio_path: Option<String>,
    /// ASR/vision transcript text, if a pipeline produced one.
    pub transcript: Option<String>,
    /// AI pipeline status label; `idle` until a later milestone fills it.
    pub ai_status: String,
    /// `true` when an AI pass discarded its image input.
    pub ai_discarded_image: bool,
    /// Links extracted from the capture.
    pub links: Vec<ExtractedLink>,
    /// Assigned collection identifiers.
    pub collection_ids: Vec<String>,
    /// Related capture identifiers.
    pub related_ids: Vec<String>,
    /// Human-readable creation time.
    pub created_label: String,
    /// Structured creation timestamp (`YYYY-MM-DDTHH:MM:SS`, floating local).
    pub created_at: Option<String>,
}

impl From<CaptureRecord> for Capture {
    fn from(record: CaptureRecord) -> Self {
        Capture {
            id: record.id,
            kind: CaptureKind::from(record.kind),
            title: record.title,
            summary: record.summary,
            body: record.body,
            audio_duration: record.audio_duration,
            image_caption: record.image_caption,
            image_asset: record.image_asset,
            audio_path: record.audio_path,
            transcript: record.transcript,
            ai_status: record.ai_status,
            ai_discarded_image: record.ai_discarded_image,
            links: record.links.into_iter().map(ExtractedLink::from).collect(),
            collection_ids: record.collection_ids,
            related_ids: record.related_ids,
            created_label: record.created_label,
            created_at: record.created_at,
        }
    }
}

/// Task status within the app domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    /// Ahead of the due time.
    Upcoming,
    /// Past the due time.
    Overdue,
    /// Finished.
    Completed,
}

impl From<ServiceTaskStatus> for TaskStatus {
    fn from(status: ServiceTaskStatus) -> Self {
        match status {
            ServiceTaskStatus::Upcoming => Self::Upcoming,
            ServiceTaskStatus::Overdue => Self::Overdue,
            ServiceTaskStatus::Completed => Self::Completed,
        }
    }
}

/// A task tied (optionally) to a capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceTask {
    /// Stable identifier.
    pub id: String,
    /// Task title.
    pub title: String,
    /// Due label such as `"Tomorrow 10:00"` or `"Done"`.
    pub due_label: String,
    /// Status.
    pub status: TaskStatus,
    /// Capture identifier tied to this task, if any.
    pub capture_id: Option<String>,
    /// Optional priority label (`HIGH`, `MEDIUM`, `LOW`) from Essential MCP.
    pub priority: Option<String>,
    /// Last remote `updatedAt` (RFC3339) copied verbatim for `expectedUpdatedAt`.
    pub updated_at: Option<String>,
    /// Structured due timestamp (`YYYY-MM-DDTHH:MM:SS`, floating local) — the
    /// source of truth for dynamic Overdue recomputation and label refresh.
    pub due_at: Option<String>,
}

impl From<TaskRecord> for SpaceTask {
    fn from(record: TaskRecord) -> Self {
        SpaceTask {
            id: record.id,
            title: record.title,
            due_label: record.due_label,
            status: TaskStatus::from(record.status),
            capture_id: record.capture_id,
            priority: record.priority,
            updated_at: record.updated_at,
            due_at: record.due_at,
        }
    }
}

/// A calendar-style event shown on the For-you view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceEvent {
    /// Stable identifier.
    pub id: String,
    /// Event title.
    pub title: String,
    /// Time label such as `"Today 13:00"`.
    pub time_label: String,
    /// Generic location label.
    pub location: String,
}

impl From<EventRecord> for SpaceEvent {
    fn from(record: EventRecord) -> Self {
        SpaceEvent {
            id: record.id,
            title: record.title,
            time_label: record.time_label,
            location: record.location,
        }
    }
}

/// A manual or smart collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    /// Stable identifier.
    pub id: String,
    /// Collection name.
    pub name: String,
    /// `true` for rule-driven smart collections.
    pub smart: bool,
    /// Rule label for smart collections.
    pub rule: Option<String>,
    /// Assigned capture identifiers.
    pub capture_ids: Vec<String>,
}

impl From<CollectionRecord> for Collection {
    fn from(record: CollectionRecord) -> Self {
        Collection {
            id: record.id,
            name: record.name,
            smart: record.smart,
            rule: record.rule,
            capture_ids: record.capture_ids,
        }
    }
}

/// Preview of the current (synthetic) clipboard content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardPreview {
    /// Placeholder clipboard text.
    pub text: String,
    /// Source label such as `"Clipboard · sample"`.
    pub source_label: String,
}

impl From<ClipboardRecord> for ClipboardPreview {
    fn from(record: ClipboardRecord) -> Self {
        ClipboardPreview {
            text: record.text,
            source_label: record.source_label,
        }
    }
}

/// Draft body for a quick capture (with optional task due label and the
/// media-capture state driven by the Essential key / media runtime).
///
/// `voice_rms` is an `f32`, so this struct is `PartialEq` only — the app
/// state that embeds it drops `Eq` accordingly.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QuickCaptureDraft {
    /// Draft title text.
    pub title: String,
    /// Draft body text.
    pub body: String,
    /// Optional due label — when non-empty, also creates a linked task.
    pub due_label: String,
    /// Path of the attached screenshot (screen capture or clipboard image).
    pub attached_image: Option<String>,
    /// `true` while a screen capture request is in flight.
    pub screen_capturing: bool,
    /// Voice capture lifecycle of the open draft.
    pub voice_mode: VoiceCaptureMode,
    /// Milliseconds elapsed on the active recording (telemetry).
    pub voice_elapsed_ms: u64,
    /// Live input RMS level `0.0..=1.0` of the active recording.
    pub voice_rms: f32,
}

/// Voice capture lifecycle of the Quick Capture draft.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VoiceCaptureMode {
    /// No recording active.
    #[default]
    Idle,
    /// Recording held via the Essential key hold gesture until release.
    HoldRecording,
    /// Tap-to-toggle long recording.
    LongRecording,
}

/// Clipboard media attached to the Quick Capture draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardAttach {
    /// Path of the clipboard image PNG in the media directory.
    Image(String),
    /// Plain clipboard text (appended to the draft body).
    Text(String),
}

/// A finished voice recording kept after Quick Capture released/stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedVoiceClip {
    /// Path of the WAV file inside the media directory.
    pub path: String,
    /// Recording length in milliseconds.
    pub duration_ms: u64,
}

/// App-domain Local AI endpoint configuration (mirrors the service
/// [`AiConfig`] without exposing service/integration types to Layer 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiConfigData {
    /// OpenAI-compatible base URL for the local vision+text LLM.
    pub llm_base_url: String,
    /// Model name sent to the local LLM.
    pub llm_model: String,
    /// OpenAI-compatible base URL for the local Whisper ASR server.
    pub whisper_base_url: String,
    /// Model name sent to the Whisper server.
    pub whisper_model: String,
    /// Optional `whisper-cli` binary used when the ASR server is off.
    pub whisper_cli_path: Option<String>,
}

impl Default for AiConfigData {
    fn default() -> Self {
        AiConfig::default().into()
    }
}

impl From<&AiConfigData> for AiConfig {
    fn from(config: &AiConfigData) -> Self {
        AiConfig {
            llm_base_url: config.llm_base_url.clone(),
            llm_model: config.llm_model.clone(),
            whisper_base_url: config.whisper_base_url.clone(),
            whisper_model: config.whisper_model.clone(),
            whisper_cli_path: config.whisper_cli_path.clone(),
        }
    }
}

impl From<AiConfig> for AiConfigData {
    fn from(config: AiConfig) -> Self {
        AiConfigData {
            llm_base_url: config.llm_base_url,
            llm_model: config.llm_model,
            whisper_base_url: config.whisper_base_url,
            whisper_model: config.whisper_model,
            whisper_cli_path: config.whisper_cli_path,
        }
    }
}

/// App-domain Local AI health readout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiHealthData {
    /// `true` when the LLM `/models` endpoint answered.
    pub llm_ok: bool,
    /// Detail line for the LLM probe.
    pub llm_detail: String,
    /// `true` when the Whisper health endpoint answered.
    pub whisper_ok: bool,
    /// Detail line for the Whisper probe.
    pub whisper_detail: String,
}

impl From<AiHealthStatus> for AiHealthData {
    fn from(status: AiHealthStatus) -> Self {
        AiHealthData {
            llm_ok: status.llm_ok,
            llm_detail: status.llm_detail,
            whisper_ok: status.whisper_ok,
            whisper_detail: status.whisper_detail,
        }
    }
}

/// A task candidate extracted by the Local AI capture pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiExtractedTask {
    /// Task title.
    pub title: String,
    /// Relative due label, raw hint, or the no-due label.
    pub due_label: String,
    /// Structured floating-local due timestamp, when resolvable.
    pub due_at: Option<String>,
    /// Upcoming/overdue status evaluated at processing time.
    pub status: TaskStatus,
}

impl From<ExtractedTaskSpec> for AiExtractedTask {
    fn from(spec: ExtractedTaskSpec) -> Self {
        AiExtractedTask {
            title: spec.title,
            due_label: spec.due_label,
            due_at: spec.due_at,
            status: TaskStatus::from(spec.status),
        }
    }
}

/// App-domain payload of a fully processed capture (mapped from the
/// service-layer [`CapturePipelineOutput`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiProcessedCapture {
    /// Capture identifier this output belongs to.
    pub capture_id: String,
    /// Clean display title.
    pub title: String,
    /// Summary line.
    pub summary: String,
    /// Full body (user text plus transcript when present).
    pub body: String,
    /// Whisper transcript when audio was transcribed.
    pub transcript: Option<String>,
    /// Kept screenshot path; `None` when the image was discarded.
    pub image_asset: Option<String>,
    /// Pipeline status (`completed` or `fallback`).
    pub ai_status: String,
    /// `true` when the pipeline deleted an irrelevant screenshot.
    pub ai_discarded_image: bool,
    /// Structured task candidates with resolved due dates.
    pub extracted_tasks: Vec<AiExtractedTask>,
}

impl From<CapturePipelineOutput> for AiProcessedCapture {
    fn from(output: CapturePipelineOutput) -> Self {
        AiProcessedCapture {
            capture_id: output.capture_id,
            title: output.title,
            summary: output.summary,
            body: output.body,
            transcript: output.transcript,
            image_asset: output.image_asset,
            ai_status: output.ai_status,
            ai_discarded_image: output.ai_discarded_image,
            extracted_tasks: output
                .extracted_tasks
                .into_iter()
                .map(AiExtractedTask::from)
                .collect(),
        }
    }
}

/// Honest MCP sync status held in app state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncStatus {
    /// `true` while connected to a live Essential Space MCP server.
    pub connected: bool,
    /// Mode label such as `"LOCAL · MCP OFFLINE"` or `"ESSENTIAL MCP · LIVE"`.
    pub mode_label: &'static str,
    /// Honest explanation note.
    pub note: &'static str,
    /// Scope-gated capabilities of the active workspace source.
    pub capabilities: WorkspaceCapabilities,
}

impl From<SyncInfo> for SyncStatus {
    fn from(info: SyncInfo) -> Self {
        SyncStatus {
            connected: info.connected,
            mode_label: info.mode_label,
            note: info.note,
            capabilities: info.capabilities,
        }
    }
}

/// Pending AI-suggested action item on an Essential recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoSuggestion {
    pub suggestion_id: String,
    pub record_id: String,
    pub content: String,
    pub priority: Option<String>,
    pub due_label: String,
}

impl From<TodoSuggestionRecord> for TodoSuggestion {
    fn from(r: TodoSuggestionRecord) -> Self {
        Self {
            suggestion_id: r.suggestion_id,
            record_id: r.record_id,
            content: r.content,
            priority: r.priority,
            due_label: r.due_label,
        }
    }
}

/// Lazy-loaded detail for a live Essential MCP recording or note.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CaptureDetail {
    pub loading: bool,
    pub loaded: bool,
    pub key_points: Vec<String>,
    pub attachments: Vec<String>,
    pub todo_suggestions: Vec<TodoSuggestion>,
    pub transcript: Option<String>,
    pub transcript_next_offset: Option<u64>,
    pub transcript_has_more: bool,
    pub loading_transcript: bool,
}

/// Pure app-layer payload carrying a full synced Essential MCP workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSyncData {
    pub captures: Vec<Capture>,
    pub tasks: Vec<SpaceTask>,
    pub granted_scopes: Vec<String>,
    pub server_label: String,
    pub capabilities: WorkspaceCapabilities,
    pub warnings: Vec<String>,
}

impl From<McpWorkspaceSnapshot> for McpSyncData {
    fn from(snap: McpWorkspaceSnapshot) -> Self {
        Self {
            captures: snap.captures.into_iter().map(Capture::from).collect(),
            tasks: snap.tasks.into_iter().map(SpaceTask::from).collect(),
            granted_scopes: snap.granted_scopes,
            server_label: snap.server_label,
            capabilities: snap.capabilities,
            warnings: snap.warnings,
        }
    }
}

/// Pure app-layer payload for a lazily fetched recording or note detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureDetailData {
    pub capture_id: String,
    pub title: String,
    pub summary: String,
    pub body: String,
    pub key_points: Vec<String>,
    pub audio_duration: Option<String>,
    pub attachments: Vec<String>,
    pub linked_capture_ids: Vec<String>,
    pub todo_suggestions: Vec<TodoSuggestion>,
    pub confirmed_todos: Vec<SpaceTask>,
}

impl From<CaptureDetailRecord> for CaptureDetailData {
    fn from(r: CaptureDetailRecord) -> Self {
        Self {
            capture_id: r.capture_id,
            title: r.title,
            summary: r.summary,
            body: r.body,
            key_points: r.key_points,
            audio_duration: r.audio_duration,
            attachments: r.attachments,
            linked_capture_ids: r.linked_capture_ids,
            todo_suggestions: r
                .todo_suggestions
                .into_iter()
                .map(TodoSuggestion::from)
                .collect(),
            confirmed_todos: r.confirmed_todos.into_iter().map(SpaceTask::from).collect(),
        }
    }
}

/// Pure app-layer payload for one transcript passage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptChunkData {
    pub capture_id: String,
    pub text: String,
    pub next_offset: Option<u64>,
    pub has_more: bool,
}

impl From<TranscriptChunkRecord> for TranscriptChunkData {
    fn from(r: TranscriptChunkRecord) -> Self {
        Self {
            capture_id: r.capture_id,
            text: r.text,
            next_offset: r.next_offset,
            has_more: r.has_more,
        }
    }
}

/// How the local SQLite workspace store should be opened (Phase 5D).
///
/// Mirrors [`StoreOpenMode`] without exposing it: the UI layer only ever
/// sees this app-domain enum, never `crate::services` store types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreOpenTarget {
    /// Open the OS-native default database file.
    DefaultFile,
    /// Open (creating if missing) a specific database file.
    File(PathBuf),
    /// Open a shared in-memory database (tests).
    InMemory,
}

impl From<StoreOpenTarget> for StoreOpenMode {
    fn from(target: StoreOpenTarget) -> Self {
        match target {
            StoreOpenTarget::DefaultFile => StoreOpenMode::DefaultFile,
            StoreOpenTarget::File(path) => StoreOpenMode::File(path),
            StoreOpenTarget::InMemory => StoreOpenMode::InMemory,
        }
    }
}

/// Identifier-only FTS5 search hits in BM25 order (best match first).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalSearchHits {
    /// Matching capture ids, best match first.
    pub capture_ids: Vec<String>,
    /// Matching task ids, best match first.
    pub task_ids: Vec<String>,
}

impl From<SearchHitIds> for LocalSearchHits {
    fn from(hits: SearchHitIds) -> Self {
        LocalSearchHits {
            capture_ids: hits.capture_ids,
            task_ids: hits.task_ids,
        }
    }
}

/// The full local SQLite workspace as the app layer sees it (Phase 5D).
///
/// Carries the persisted rows plus the stored UI preferences, so a single
/// [`AppMessage::WorkspaceLoaded`](super::AppMessage::WorkspaceLoaded)
/// hydrates both content and presentation settings on boot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalWorkspaceData {
    /// Local captures with collection memberships populated.
    pub captures: Vec<Capture>,
    /// Local tasks.
    pub tasks: Vec<SpaceTask>,
    /// Local events.
    pub events: Vec<SpaceEvent>,
    /// Local collections with capture memberships.
    pub collections: Vec<Collection>,
    /// Clipboard preview, `None` when the active workspace source does not
    /// provide one (a loaded SQLite store never fabricates a mock banner).
    pub clipboard_preview: Option<ClipboardPreview>,
    /// Persisted theme.
    pub theme: ThemeMode,
    /// Persisted nested Extra Dark (OLED) preference.
    pub extra_dark_preferred: bool,
    /// Persisted sidebar layout (never `Overlay` — hover peeks are not stored).
    pub sidebar_mode: SidebarMode,
    /// Persisted reduced-motion preference.
    pub reduced_motion: bool,
    /// Persisted Local AI endpoint configuration.
    pub ai_config: AiConfigData,
    /// Human-readable database location (`<path>` or `"in-memory"`).
    pub db_location: String,
}

impl LocalWorkspaceData {
    /// Convert a service-layer [`WorkspaceData`] payload plus the store's
    /// location label into the app-domain workspace payload.
    pub fn from_store(data: WorkspaceData, db_location: String) -> Self {
        LocalWorkspaceData {
            captures: data.captures.into_iter().map(Capture::from).collect(),
            tasks: data.tasks.into_iter().map(SpaceTask::from).collect(),
            events: data.events.into_iter().map(SpaceEvent::from).collect(),
            collections: data.collections.into_iter().map(Collection::from).collect(),
            clipboard_preview: data.clipboard.map(ClipboardPreview::from),
            theme: ThemeMode::from_label(&data.preferences.theme),
            extra_dark_preferred: data.preferences.extra_dark,
            sidebar_mode: SidebarMode::from_label(&data.preferences.sidebar_mode),
            reduced_motion: data.preferences.reduced_motion,
            ai_config: AiConfigData {
                llm_base_url: data.preferences.ai_llm_base_url,
                llm_model: data.preferences.ai_llm_model,
                whisper_base_url: data.preferences.ai_whisper_base_url,
                whisper_model: data.preferences.ai_whisper_model,
                whisper_cli_path: data.preferences.ai_whisper_cli_path,
            },
            db_location,
        }
    }
}

/// App-domain capture → service record (used by the store runtime to
/// persist optimistic local writes).
impl From<&Capture> for CaptureRecord {
    fn from(capture: &Capture) -> Self {
        CaptureRecord {
            id: capture.id.clone(),
            kind: ServiceCaptureKind::from(capture.kind),
            title: capture.title.clone(),
            summary: capture.summary.clone(),
            body: capture.body.clone(),
            audio_duration: capture.audio_duration.clone(),
            image_caption: capture.image_caption.clone(),
            image_asset: capture.image_asset.clone(),
            audio_path: capture.audio_path.clone(),
            transcript: capture.transcript.clone(),
            ai_status: capture.ai_status.clone(),
            ai_discarded_image: capture.ai_discarded_image,
            links: capture
                .links
                .iter()
                .map(|link| ExtractedLinkRecord {
                    url: link.url.clone(),
                    title: link.title.clone(),
                    domain: link.domain.clone(),
                })
                .collect(),
            collection_ids: capture.collection_ids.clone(),
            related_ids: capture.related_ids.clone(),
            created_label: capture.created_label.clone(),
            created_at: capture.created_at.clone(),
        }
    }
}

impl From<CaptureKind> for ServiceCaptureKind {
    fn from(kind: CaptureKind) -> Self {
        match kind {
            CaptureKind::Note => ServiceCaptureKind::Note,
            CaptureKind::Voice => ServiceCaptureKind::Voice,
            CaptureKind::Screenshot => ServiceCaptureKind::Screenshot,
            CaptureKind::Web => ServiceCaptureKind::Web,
        }
    }
}

/// App-domain task → service record.
impl From<&SpaceTask> for TaskRecord {
    fn from(task: &SpaceTask) -> Self {
        TaskRecord {
            id: task.id.clone(),
            title: task.title.clone(),
            due_label: task.due_label.clone(),
            status: ServiceTaskStatus::from(task.status),
            capture_id: task.capture_id.clone(),
            priority: task.priority.clone(),
            updated_at: task.updated_at.clone(),
            due_at: task.due_at.clone(),
        }
    }
}

impl From<TaskStatus> for ServiceTaskStatus {
    fn from(status: TaskStatus) -> Self {
        match status {
            TaskStatus::Upcoming => ServiceTaskStatus::Upcoming,
            TaskStatus::Overdue => ServiceTaskStatus::Overdue,
            TaskStatus::Completed => ServiceTaskStatus::Completed,
        }
    }
}

/// App-domain collection → service record.
impl From<&Collection> for CollectionRecord {
    fn from(collection: &Collection) -> Self {
        CollectionRecord {
            id: collection.id.clone(),
            name: collection.name.clone(),
            smart: collection.smart,
            rule: collection.rule.clone(),
            capture_ids: collection.capture_ids.clone(),
        }
    }
}

/// Lifecycle state of the Essential Space MCP OAuth connection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum McpAuthState {
    /// No MCP session active (local standalone/sample mode).
    #[default]
    Disconnected,
    /// Discovering OAuth endpoints and registering public client.
    StartingOAuth,
    /// Waiting for browser redirect or pasted callback URL.
    AwaitingCallback {
        auth_url: String,
        redirect_uri: String,
        loopback_active: bool,
    },
    /// Exchanging authorization code for tokens and fetching initial workspace.
    ExchangingCode,
    /// Refreshing live workspace data from Essential MCP.
    Syncing,
    /// Connected to Essential Space MCP v1.0.
    Connected {
        server_label: String,
        granted_scopes: Vec<String>,
        health_note: Option<String>,
    },
}

/// A local change recorded by the app, waiting to sync once MCP exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingChange {
    /// Monotonic sequence number.
    pub seq: u32,
    /// Change kind label such as `"quick-capture"`.
    pub kind: &'static str,
    /// Human-readable summary.
    pub summary: String,
}

/// Load state of the currently selected view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewLoadState {
    /// Content is available and rendered.
    Ready,
    /// The view has no content yet.
    Empty,
    /// Content is being fetched (simulated in Phase 4).
    Loading,
    /// A recoverable error message.
    Error(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::SpaceService;

    #[test]
    fn capture_record_converts_preserving_fields() {
        let record = SpaceService::new().captures().remove(0);
        let capture = Capture::from(record);
        assert_eq!(capture.id, "cap-note-1");
        assert_eq!(capture.kind, CaptureKind::Note);
        assert_eq!(capture.kind.label(), "note");
        assert!(capture.collection_ids.contains(&"col-manual-1".to_owned()));
        assert!(capture.related_ids.contains(&"cap-web-1".to_owned()));
    }

    #[test]
    fn web_capture_converts_with_extracted_links() {
        let mut records = SpaceService::new().captures();
        let web = records
            .iter()
            .position(|r| r.kind == ServiceCaptureKind::Web)
            .map(|i| records.remove(i))
            .expect("web sample capture");
        let capture = Capture::from(web);
        assert_eq!(capture.links.len(), 1);
        assert_eq!(capture.links[0].domain, "example.com");
    }

    #[test]
    fn task_status_conversion_covers_all_states() {
        let tasks: Vec<SpaceTask> = SpaceService::new()
            .tasks()
            .into_iter()
            .map(SpaceTask::from)
            .collect();
        assert!(tasks.iter().any(|t| t.status == TaskStatus::Upcoming));
        assert!(tasks.iter().any(|t| t.status == TaskStatus::Overdue));
        assert!(tasks.iter().any(|t| t.status == TaskStatus::Completed));
    }

    #[test]
    fn collection_conversion_marks_smart_rule() {
        let collections: Vec<Collection> = SpaceService::new()
            .collections()
            .into_iter()
            .map(Collection::from)
            .collect();
        let smart = collections.iter().find(|c| c.smart).expect("smart sample");
        assert!(smart.rule.is_some());
        let manual = collections
            .iter()
            .find(|c| !c.smart)
            .expect("manual sample");
        assert!(manual.rule.is_none());
    }

    #[test]
    fn sync_status_conversion_is_honestly_offline() {
        let status = SyncStatus::from(SpaceService::new().sync_status());
        assert!(!status.connected);
        assert_eq!(status.mode_label, "LOCAL · MCP OFFLINE");
    }

    #[test]
    fn load_state_error_carries_message() {
        let state = ViewLoadState::Error("sync server unreachable".to_owned());
        match &state {
            ViewLoadState::Error(msg) => assert_eq!(msg, "sync server unreachable"),
            other => panic!("expected error state, got {other:?}"),
        }
    }

    #[test]
    fn domain_types_are_clone_and_eq() {
        let draft = QuickCaptureDraft {
            title: "Sample".to_owned(),
            body: "Generic body".to_owned(),
            due_label: "Tomorrow 14:00".to_owned(),
            ..QuickCaptureDraft::default()
        };
        assert_eq!(draft.clone(), draft);
        assert_eq!(WorkspaceView::Settings, WorkspaceView::Settings);
    }

    #[test]
    fn capture_and_task_conversions_carry_structured_timestamps() {
        let service = SpaceService::new();

        let mut record = service.captures().remove(0);
        record.created_at = Some("2026-12-07T10:00:00".to_owned());
        let capture = Capture::from(record.clone());
        assert_eq!(capture.created_at, record.created_at);
        // App-domain → service record round trip must never drop the stamp.
        let back = CaptureRecord::from(&capture);
        assert_eq!(back.created_at, record.created_at);

        let mut task = service.tasks().remove(0);
        task.due_at = Some("2026-12-08T09:00:00".to_owned());
        let space = SpaceTask::from(task.clone());
        assert_eq!(space.due_at, task.due_at);
        let back = TaskRecord::from(&space);
        assert_eq!(back.due_at, task.due_at);
    }

    #[test]
    fn store_clipboard_maps_to_optional_preview() {
        // A loaded store workspace carries no clipboard → no ghost banner.
        let local =
            LocalWorkspaceData::from_store(WorkspaceData::default(), "in-memory".to_owned());
        assert!(local.clipboard_preview.is_none());

        let data = WorkspaceData {
            clipboard: Some(ClipboardRecord {
                text: "copied snippet".to_owned(),
                source_label: "Clipboard · store".to_owned(),
            }),
            ..WorkspaceData::default()
        };
        let local = LocalWorkspaceData::from_store(data, "in-memory".to_owned());
        assert_eq!(
            local.clipboard_preview.as_ref().map(|p| p.text.as_str()),
            Some("copied snippet")
        );
    }
}
