//! Pure application domain models for the Essential Space core (Phase 4C).
//!
//! std + `crate::services` only — no UI toolkit, no database, and no
//! integration imports. All types are owned, `Clone`, `Debug`, `PartialEq`
//! and `Eq` so UI messages and unit tests stay simple.

use crate::services::{
    CaptureDetailRecord, CaptureRecord, ClipboardRecord, CollectionRecord, EventRecord,
    ExtractedLinkRecord, McpWorkspaceSnapshot, ServiceCaptureKind, ServiceTaskStatus, SyncInfo,
    TaskRecord, TodoSuggestionRecord, TranscriptChunkRecord,
};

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
    /// Links extracted from the capture.
    pub links: Vec<ExtractedLink>,
    /// Assigned collection identifiers.
    pub collection_ids: Vec<String>,
    /// Related capture identifiers.
    pub related_ids: Vec<String>,
    /// Human-readable creation time.
    pub created_label: String,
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
            links: record.links.into_iter().map(ExtractedLink::from).collect(),
            collection_ids: record.collection_ids,
            related_ids: record.related_ids,
            created_label: record.created_label,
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

/// Draft body for a quick capture (with optional task due label).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuickCaptureDraft {
    /// Draft title text.
    pub title: String,
    /// Draft body text.
    pub body: String,
    /// Optional due label — when non-empty, also creates a linked task.
    pub due_label: String,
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
        };
        assert_eq!(draft.clone(), draft);
        assert_eq!(WorkspaceView::Settings, WorkspaceView::Settings);
    }
}
