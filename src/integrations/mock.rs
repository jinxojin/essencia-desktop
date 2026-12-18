//! Layer 4 — honest offline sample data for the Essential Space core.
//!
//! Every value produced here is 100% synthetic and generic: no personal
//! information, no real captures, and no implied cloud connection. MCP sync
//! metadata is deliberately honest — `connected: false` until an
//! Essential Space MCP server is actually released and wired in.

/// Sync mode label used while no MCP server exists.
pub const MOCK_SYNC_MODE_LABEL: &str = "LOCAL · MCP OFFLINE";

/// Honest explanation shown next to the sync mode label.
pub const MOCK_SYNC_NOTE: &str =
    "No Essential Space MCP server is connected yet; all data is synthetic local sample data.";

/// Placeholder clipboard text (fully synthetic).
pub const MOCK_CLIPBOARD_TEXT: &str =
    "Synthetic clipboard placeholder: a generic snippet with no personal content.";

/// Capture kind label: text note.
pub const KIND_NOTE: &str = "note";
/// Capture kind label: voice memo.
pub const KIND_VOICE: &str = "voice";
/// Capture kind label: screenshot.
pub const KIND_SCREENSHOT: &str = "screenshot";
/// Capture kind label: saved web page.
pub const KIND_WEB: &str = "web";

/// Task status label: ahead of the due time.
pub const TASK_STATUS_UPCOMING: &str = "upcoming";
/// Task status label: past the due time.
pub const TASK_STATUS_OVERDUE: &str = "overdue";
/// Task status label: finished.
pub const TASK_STATUS_COMPLETED: &str = "completed";

/// Sample image asset keys backed by `assets/samples/*.png`.
pub const IMAGE_KEYS: [&str; 5] = [
    "calendar_invite",
    "code_snippet",
    "espresso_recipe",
    "benchmark_chart",
    "desk_blueprint",
];

/// A link extracted from a web capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockExtractedLink {
    /// Generic sample URL (always on example.com).
    pub url: String,
    /// Link title.
    pub title: String,
    /// Host domain.
    pub domain: String,
}

/// A synthetic capture in the Essential Space library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockCapture {
    /// Stable sample identifier.
    pub id: String,
    /// One of the [`KIND_*`] labels.
    pub kind: &'static str,
    /// Display title.
    pub title: String,
    /// Short summary line.
    pub summary: String,
    /// Full body text (may be empty for screenshot captures).
    pub body: String,
    /// Duration label for voice captures, e.g. `"0:42"`.
    pub audio_duration: Option<String>,
    /// Caption for screenshot captures.
    pub image_caption: Option<String>,
    /// Key of a synthetic sample image asset (one of [`IMAGE_KEYS`]).
    pub image_asset: Option<String>,
    /// Links extracted from the capture.
    pub links: Vec<MockExtractedLink>,
    /// Collections this capture is assigned to.
    pub collection_ids: Vec<String>,
    /// Identifiers of related captures.
    pub related_ids: Vec<String>,
    /// Human-readable creation time such as `"Yesterday 16:20"`.
    pub created_label: String,
}

/// A synthetic calendar-style event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockSpaceEvent {
    /// Stable sample identifier.
    pub id: String,
    /// Event title.
    pub title: String,
    /// Time label such as `"Today 13:00"`.
    pub time_label: String,
    /// Generic location label.
    pub location: String,
}

/// A synthetic task with an explicit status label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockSpaceTask {
    /// Stable sample identifier.
    pub id: String,
    /// Task title.
    pub title: String,
    /// Due label such as `"Tomorrow 10:00"` or `"Done"`.
    pub due_label: String,
    /// One of the [`TASK_STATUS_*`] labels.
    pub status: &'static str,
    /// Capture this task is tied to, if any.
    pub capture_id: Option<String>,
}

/// A manual or smart collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockCollection {
    /// Stable sample identifier.
    pub id: String,
    /// Collection name.
    pub name: String,
    /// `"manual"` or `"smart"`.
    pub kind: &'static str,
    /// Rule label for smart collections (`None` for manual ones).
    pub rule: Option<String>,
    /// Captures currently assigned.
    pub capture_ids: Vec<String>,
}

/// A preview of the current (synthetic) clipboard content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockClipboardPreview {
    /// Placeholder clipboard text.
    pub text: String,
    /// Source label such as `"Clipboard · sample"`.
    pub source_label: String,
}

/// Honest MCP sync metadata — never claims a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockSyncInfo {
    /// Always `false`: no Essential Space MCP server is connected.
    pub connected: bool,
    /// Always [`MOCK_SYNC_MODE_LABEL`].
    pub mode_label: &'static str,
    /// Always [`MOCK_SYNC_NOTE`].
    pub note: &'static str,
}

/// Synthetic extracted link on example.com.
fn link(url_path: &str, title: &str) -> MockExtractedLink {
    MockExtractedLink {
        url: format!("https://example.com/{url_path}"),
        title: title.to_owned(),
        domain: "example.com".to_owned(),
    }
}

/// Sample captures (28) covering all four kinds with cross-links and
/// synthetic image assets. Screenshot captures reference the [`IMAGE_KEYS`]
/// sample images; two web captures embed a sample preview image as well.
pub fn sample_captures() -> Vec<MockCapture> {
    let ids: Vec<String> = [
        "0192f1a2-3b4c-4d5e-8f90-1234567890ab",
        "cap-voice-1",
        "cap-shot-1",
        "cap-web-1",
        "cap-note-2",
        "cap-voice-2",
        "cap-note-3",
        "cap-shot-2",
        "cap-web-2",
        "cap-voice-3",
        "cap-note-4",
        "cap-shot-3",
        "cap-web-3",
        "cap-voice-4",
        "cap-note-5",
        "cap-shot-4",
        "cap-web-4",
        "cap-voice-5",
        "cap-note-6",
        "cap-shot-5",
        "cap-web-5",
        "cap-voice-6",
        "cap-note-7",
        "cap-shot-6",
        "cap-web-6",
        "cap-note-8",
        "cap-shot-7",
        "cap-web-7",
    ]
    .iter()
    .map(|id| (*id).to_owned())
    .collect();

    let core = |index: usize| ids[index].clone();

    vec![
        MockCapture {
            id: core(0),
            kind: KIND_NOTE,
            title: "Sample planning note".to_owned(),
            summary: "Generic planning bullets (synthetic)".to_owned(),
            body: "Sample body: three generic bullet points about organizing a mock \
                   project. No personal content."
                .to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec!["col-manual-1".to_owned()],
            related_ids: vec![core(3), core(4)],
            created_label: "Yesterday 16:20".to_owned(),
        },
        MockCapture {
            id: core(1),
            kind: KIND_VOICE,
            title: "Sample voice memo".to_owned(),
            summary: "Short synthetic dictation".to_owned(),
            body: "Transcript placeholder: synthetic dictation text with no personal \
                   details."
                .to_owned(),
            audio_duration: Some("0:42".to_owned()),
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec!["col-smart-1".to_owned()],
            related_ids: vec![core(0)],
            created_label: "Today 09:12".to_owned(),
        },
        MockCapture {
            id: core(2),
            kind: KIND_SCREENSHOT,
            title: "Sample screenshot".to_owned(),
            summary: "Generic desktop UI capture".to_owned(),
            body: String::new(),
            audio_duration: None,
            image_caption: Some("Placeholder UI capture (synthetic)".to_owned()),
            image_asset: Some("desk_blueprint".to_owned()),
            links: vec![],
            collection_ids: vec![
                "col-manual-1".to_owned(),
                "col-smart-1".to_owned(),
                "col-smart-2".to_owned(),
            ],
            related_ids: vec![core(3)],
            created_label: "Today 10:05".to_owned(),
        },
        MockCapture {
            id: core(3),
            kind: KIND_WEB,
            title: "Sample article clip".to_owned(),
            summary: "Saved page excerpt from example.com".to_owned(),
            body: "Excerpt of a generic public page, paraphrased sample text with no \
                   personal content."
                .to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            links: vec![link("sample-article", "Example article")],
            collection_ids: vec!["col-smart-1".to_owned()],
            related_ids: vec![core(0), core(2)],
            created_label: "Yesterday 18:30".to_owned(),
        },
        MockCapture {
            id: core(4),
            kind: KIND_NOTE,
            title: "Sample reading-list note".to_owned(),
            summary: "Generic reading queue placeholder".to_owned(),
            body: "Sample body: a placeholder list of generic topics to read later.".to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec!["col-manual-1".to_owned()],
            related_ids: vec![core(0)],
            created_label: "Monday 11:00".to_owned(),
        },
        MockCapture {
            id: core(5),
            kind: KIND_VOICE,
            title: "Sample call recap".to_owned(),
            summary: "Synthetic recap of a mock call".to_owned(),
            body: "Transcript placeholder: generic recap text, fully synthetic.".to_owned(),
            audio_duration: Some("1:18".to_owned()),
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec![],
            related_ids: vec![core(1)],
            created_label: "Today 11:47".to_owned(),
        },
        MockCapture {
            id: core(6),
            kind: KIND_NOTE,
            title: "Sample project backlog note".to_owned(),
            summary: "Generic backlog items (synthetic)".to_owned(),
            body: "Sample body: four generic backlog placeholders with no real tasks.".to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec!["col-manual-3".to_owned()],
            related_ids: vec![core(0), core(6)],
            created_label: "Monday 14:05".to_owned(),
        },
        MockCapture {
            id: core(7),
            kind: KIND_SCREENSHOT,
            title: "Sample benchmark capture".to_owned(),
            summary: "Synthetic benchmark chart capture".to_owned(),
            body: String::new(),
            audio_duration: None,
            image_caption: Some("Monochrome bars with one red highlight".to_owned()),
            image_asset: Some("benchmark_chart".to_owned()),
            links: vec![],
            collection_ids: vec!["col-manual-2".to_owned(), "col-smart-2".to_owned()],
            related_ids: vec![core(2), core(22)],
            created_label: "Monday 16:40".to_owned(),
        },
        MockCapture {
            id: core(8),
            kind: KIND_WEB,
            title: "Sample event page clip".to_owned(),
            summary: "Generic event page saved from example.com".to_owned(),
            body: "Excerpt of a generic event page, paraphrased sample text only.".to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: Some("calendar_invite".to_owned()),
            links: vec![link("event-sample", "Example event page")],
            collection_ids: vec!["col-smart-1".to_owned(), "col-smart-2".to_owned()],
            related_ids: vec![core(3), core(19)],
            created_label: "Monday 18:10".to_owned(),
        },
        MockCapture {
            id: core(9),
            kind: KIND_VOICE,
            title: "Sample voice memo (walking)".to_owned(),
            summary: "Synthetic dictation while walking".to_owned(),
            body: "Transcript placeholder: generic walking memo text, fully synthetic.".to_owned(),
            audio_duration: Some("0:31".to_owned()),
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec!["col-manual-3".to_owned()],
            related_ids: vec![core(1), core(6)],
            created_label: "Tuesday 08:15".to_owned(),
        },
        MockCapture {
            id: core(10),
            kind: KIND_NOTE,
            title: "Sample shopping list (generic)".to_owned(),
            summary: "Generic household placeholders".to_owned(),
            body: "Sample body: six generic item placeholders, no personal content.".to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec![],
            related_ids: vec![core(4)],
            created_label: "Tuesday 09:30".to_owned(),
        },
        MockCapture {
            id: core(11),
            kind: KIND_SCREENSHOT,
            title: "Sample code snippet capture".to_owned(),
            summary: "Synthetic terminal snippet capture".to_owned(),
            body: String::new(),
            audio_duration: None,
            image_caption: Some("Dark code card with one red accent line".to_owned()),
            image_asset: Some("code_snippet".to_owned()),
            links: vec![],
            collection_ids: vec!["col-smart-2".to_owned()],
            related_ids: vec![core(2), core(16)],
            created_label: "Tuesday 10:20".to_owned(),
        },
        MockCapture {
            id: core(12),
            kind: KIND_WEB,
            title: "Sample docs page clip".to_owned(),
            summary: "Generic docs page saved from example.com".to_owned(),
            body: "Excerpt of a generic documentation page, paraphrased sample text.".to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            links: vec![link("docs-sample", "Example docs page")],
            collection_ids: vec!["col-smart-1".to_owned()],
            related_ids: vec![core(3), core(11)],
            created_label: "Tuesday 12:05".to_owned(),
        },
        MockCapture {
            id: core(13),
            kind: KIND_VOICE,
            title: "Sample idea burst".to_owned(),
            summary: "Synthetic rapid-fire ideas".to_owned(),
            body: "Transcript placeholder: generic idea burst text, fully synthetic.".to_owned(),
            audio_duration: Some("2:05".to_owned()),
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec![],
            related_ids: vec![core(1), core(9)],
            created_label: "Tuesday 15:40".to_owned(),
        },
        MockCapture {
            id: core(14),
            kind: KIND_NOTE,
            title: "Sample meeting minutes placeholder".to_owned(),
            summary: "Generic minutes skeleton (synthetic)".to_owned(),
            body: "Sample body: agenda, notes, and follow-up placeholders with no real \
                   attendees."
                .to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec![],
            related_ids: vec![core(0), core(6)],
            created_label: "Wednesday 09:00".to_owned(),
        },
        MockCapture {
            id: core(15),
            kind: KIND_SCREENSHOT,
            title: "Sample espresso card capture".to_owned(),
            summary: "Synthetic coffee dial-in card".to_owned(),
            body: String::new(),
            audio_duration: None,
            image_caption: Some("Monochrome recipe card with one red dial dot".to_owned()),
            image_asset: Some("espresso_recipe".to_owned()),
            links: vec![],
            collection_ids: vec!["col-manual-2".to_owned(), "col-smart-2".to_owned()],
            related_ids: vec![core(20)],
            created_label: "Wednesday 10:35".to_owned(),
        },
        MockCapture {
            id: core(16),
            kind: KIND_WEB,
            title: "Sample benchmark post clip".to_owned(),
            summary: "Generic benchmark post saved from example.com".to_owned(),
            body: "Excerpt of a generic benchmark post, paraphrased sample text.".to_owned(),
            audio_duration: None,
            image_caption: Some("Inline chart preview (synthetic)".to_owned()),
            image_asset: Some("benchmark_chart".to_owned()),
            links: vec![link("benchmark-post", "Example benchmark post")],
            collection_ids: vec![
                "col-smart-1".to_owned(),
                "col-manual-2".to_owned(),
                "col-smart-2".to_owned(),
            ],
            related_ids: vec![core(7), core(11)],
            created_label: "Wednesday 13:20".to_owned(),
        },
        MockCapture {
            id: core(17),
            kind: KIND_VOICE,
            title: "Sample interview snippet".to_owned(),
            summary: "Synthetic interview excerpt".to_owned(),
            body: "Transcript placeholder: generic interview snippet, fully synthetic.".to_owned(),
            audio_duration: Some("1:47".to_owned()),
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec!["col-smart-1".to_owned()],
            related_ids: vec![core(5), core(13)],
            created_label: "Wednesday 16:00".to_owned(),
        },
        MockCapture {
            id: core(18),
            kind: KIND_NOTE,
            title: "Sample quote collection note".to_owned(),
            summary: "Generic placeholder quotes (synthetic)".to_owned(),
            body: "Sample body: three invented placeholder quotes, no real sources.".to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec![],
            related_ids: vec![core(4), core(14)],
            created_label: "Thursday 08:45".to_owned(),
        },
        MockCapture {
            id: core(19),
            kind: KIND_SCREENSHOT,
            title: "Sample calendar invite capture".to_owned(),
            summary: "Synthetic calendar invite card".to_owned(),
            body: String::new(),
            audio_duration: None,
            image_caption: Some("Dark invite card with red marker dot".to_owned()),
            image_asset: Some("calendar_invite".to_owned()),
            links: vec![],
            collection_ids: vec!["col-manual-2".to_owned(), "col-smart-2".to_owned()],
            related_ids: vec![core(8), core(2)],
            created_label: "Thursday 10:10".to_owned(),
        },
        MockCapture {
            id: core(20),
            kind: KIND_WEB,
            title: "Sample recipe page clip".to_owned(),
            summary: "Generic recipe page saved from example.com".to_owned(),
            body: "Excerpt of a generic recipe page, paraphrased sample text only.".to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            links: vec![link("recipe-sample", "Example recipe page")],
            collection_ids: vec!["col-smart-1".to_owned(), "col-manual-3".to_owned()],
            related_ids: vec![core(15)],
            created_label: "Thursday 12:30".to_owned(),
        },
        MockCapture {
            id: core(21),
            kind: KIND_VOICE,
            title: "Sample nightly recap".to_owned(),
            summary: "Synthetic end-of-day recap".to_owned(),
            body: "Transcript placeholder: generic nightly recap, fully synthetic.".to_owned(),
            audio_duration: Some("0:58".to_owned()),
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec![],
            related_ids: vec![core(5), core(17)],
            created_label: "Thursday 21:15".to_owned(),
        },
        MockCapture {
            id: core(22),
            kind: KIND_NOTE,
            title: "Sample travel plan (generic)".to_owned(),
            summary: "Generic itinerary placeholders".to_owned(),
            body: "Sample body: generic day-by-day placeholders, no real trip.".to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec!["col-manual-3".to_owned()],
            related_ids: vec![core(4), core(25)],
            created_label: "Friday 09:20".to_owned(),
        },
        MockCapture {
            id: core(23),
            kind: KIND_SCREENSHOT,
            title: "Sample chart variant capture".to_owned(),
            summary: "Synthetic chart variant".to_owned(),
            body: String::new(),
            audio_duration: None,
            image_caption: Some("Same chart style, different highlight".to_owned()),
            image_asset: Some("benchmark_chart".to_owned()),
            links: vec![],
            collection_ids: vec!["col-smart-2".to_owned()],
            related_ids: vec![core(7), core(16)],
            created_label: "Friday 11:05".to_owned(),
        },
        MockCapture {
            id: core(24),
            kind: KIND_WEB,
            title: "Sample product page clip".to_owned(),
            summary: "Generic product page saved from example.com".to_owned(),
            body: "Excerpt of a generic product page, paraphrased sample text.".to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            links: vec![link("product-sample", "Example product page")],
            collection_ids: vec!["col-smart-1".to_owned()],
            related_ids: vec![core(3), core(26)],
            created_label: "Friday 14:40".to_owned(),
        },
        MockCapture {
            id: core(25),
            kind: KIND_NOTE,
            title: "Sample learning log note".to_owned(),
            summary: "Generic learning log entries".to_owned(),
            body: "Sample body: three generic learning-log placeholders, no personal details."
                .to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            links: vec![],
            collection_ids: vec![],
            related_ids: vec![core(4), core(14)],
            created_label: "Saturday 10:00".to_owned(),
        },
        MockCapture {
            id: core(26),
            kind: KIND_SCREENSHOT,
            title: "Sample desk layout capture".to_owned(),
            summary: "Synthetic desk blueprint wireframe".to_owned(),
            body: String::new(),
            audio_duration: None,
            image_caption: Some("Monochrome blueprint with red focal dot".to_owned()),
            image_asset: Some("desk_blueprint".to_owned()),
            links: vec![],
            collection_ids: vec!["col-smart-2".to_owned()],
            related_ids: vec![core(2), core(23)],
            created_label: "Saturday 11:30".to_owned(),
        },
        MockCapture {
            id: core(27),
            kind: KIND_WEB,
            title: "Sample changelog clip".to_owned(),
            summary: "Generic changelog saved from example.com".to_owned(),
            body: "Excerpt of a generic changelog, paraphrased sample entries only.".to_owned(),
            audio_duration: None,
            image_caption: None,
            image_asset: None,
            links: vec![link("changelog", "Example changelog")],
            collection_ids: vec!["col-smart-1".to_owned()],
            related_ids: vec![core(12), core(24)],
            created_label: "Saturday 15:20".to_owned(),
        },
    ]
}

/// Sample events for the For-you view.
pub fn sample_events() -> Vec<MockSpaceEvent> {
    vec![
        MockSpaceEvent {
            id: "evt-1".to_owned(),
            title: "Sample focus block".to_owned(),
            time_label: "Today 13:00".to_owned(),
            location: "Desk (sample)".to_owned(),
        },
        MockSpaceEvent {
            id: "evt-2".to_owned(),
            title: "Sample review slot".to_owned(),
            time_label: "Today 16:30".to_owned(),
            location: "Online (sample)".to_owned(),
        },
        MockSpaceEvent {
            id: "evt-3".to_owned(),
            title: "Sample wrap-up block".to_owned(),
            time_label: "Tomorrow 09:00".to_owned(),
            location: "Desk (sample)".to_owned(),
        },
        MockSpaceEvent {
            id: "evt-4".to_owned(),
            title: "Sample design slot".to_owned(),
            time_label: "Today 18:00".to_owned(),
            location: "Studio (sample)".to_owned(),
        },
        MockSpaceEvent {
            id: "evt-5".to_owned(),
            title: "Sample movement block".to_owned(),
            time_label: "Tomorrow 07:00".to_owned(),
            location: "Studio (sample)".to_owned(),
        },
        MockSpaceEvent {
            id: "evt-6".to_owned(),
            title: "Sample weekly review".to_owned(),
            time_label: "Friday 14:00".to_owned(),
            location: "Online (sample)".to_owned(),
        },
    ]
}

/// Sample tasks: upcoming, overdue, and completed.
pub fn sample_tasks() -> Vec<MockSpaceTask> {
    let ids = |index: usize| format!("task-{index}");
    vec![
        MockSpaceTask {
            id: ids(1),
            title: "Organize sample captures".to_owned(),
            due_label: "Today 17:00".to_owned(),
            status: TASK_STATUS_UPCOMING,
            capture_id: Some("cap-shot-1".to_owned()),
        },
        MockSpaceTask {
            id: ids(2),
            title: "Review sample voice memo".to_owned(),
            due_label: "Yesterday 09:00".to_owned(),
            status: TASK_STATUS_OVERDUE,
            capture_id: Some("cap-voice-1".to_owned()),
        },
        MockSpaceTask {
            id: ids(3),
            title: "Check the example.com clip".to_owned(),
            due_label: "Tomorrow 10:00".to_owned(),
            status: TASK_STATUS_UPCOMING,
            capture_id: Some("cap-web-1".to_owned()),
        },
        MockSpaceTask {
            id: ids(4),
            title: "Archive sample screenshot".to_owned(),
            due_label: "Done".to_owned(),
            status: TASK_STATUS_COMPLETED,
            capture_id: Some("cap-shot-1".to_owned()),
        },
        MockSpaceTask {
            id: ids(5),
            title: "Synthetic follow-up".to_owned(),
            due_label: "Friday 15:00".to_owned(),
            status: TASK_STATUS_UPCOMING,
            capture_id: None,
        },
        MockSpaceTask {
            id: ids(6),
            title: "Review sample benchmark capture".to_owned(),
            due_label: "Thursday 09:30".to_owned(),
            status: TASK_STATUS_UPCOMING,
            capture_id: Some("cap-shot-2".to_owned()),
        },
        MockSpaceTask {
            id: ids(7),
            title: "Listen to sample nightly recap".to_owned(),
            due_label: "Yesterday 22:00".to_owned(),
            status: TASK_STATUS_OVERDUE,
            capture_id: Some("cap-voice-6".to_owned()),
        },
        MockSpaceTask {
            id: ids(8),
            title: "File sample code snippet".to_owned(),
            due_label: "Done".to_owned(),
            status: TASK_STATUS_COMPLETED,
            capture_id: Some("cap-shot-3".to_owned()),
        },
        MockSpaceTask {
            id: ids(9),
            title: "Read the sample event clip".to_owned(),
            due_label: "Tomorrow 11:00".to_owned(),
            status: TASK_STATUS_UPCOMING,
            capture_id: Some("cap-web-2".to_owned()),
        },
        MockSpaceTask {
            id: ids(10),
            title: "Label sample image captures".to_owned(),
            due_label: "Done".to_owned(),
            status: TASK_STATUS_COMPLETED,
            capture_id: None,
        },
        MockSpaceTask {
            id: ids(11),
            title: "Skim the sample espresso card".to_owned(),
            due_label: "Saturday 18:00".to_owned(),
            status: TASK_STATUS_UPCOMING,
            capture_id: Some("cap-shot-4".to_owned()),
        },
        MockSpaceTask {
            id: ids(12),
            title: "Clear the sample backlog note".to_owned(),
            due_label: "Done".to_owned(),
            status: TASK_STATUS_COMPLETED,
            capture_id: Some("cap-note-3".to_owned()),
        },
    ]
}

/// Sample collections: three manual, two smart.
pub fn sample_collections() -> Vec<MockCollection> {
    let owned = |ids: &[&str]| {
        ids.iter()
            .map(|id| (*id).to_owned())
            .collect::<Vec<String>>()
    };
    vec![
        MockCollection {
            id: "col-manual-1".to_owned(),
            name: "Sample reading pile".to_owned(),
            kind: "manual",
            rule: None,
            capture_ids: owned(&[
                "0192f1a2-3b4c-4d5e-8f90-1234567890ab",
                "cap-shot-1",
                "cap-note-2",
            ]),
        },
        MockCollection {
            id: "col-manual-2".to_owned(),
            name: "Sample visuals".to_owned(),
            kind: "manual",
            rule: None,
            capture_ids: owned(&[
                "cap-shot-1",
                "cap-shot-2",
                "cap-shot-4",
                "cap-shot-5",
                "cap-web-4",
            ]),
        },
        MockCollection {
            id: "col-manual-3".to_owned(),
            name: "Sample quick pile".to_owned(),
            kind: "manual",
            rule: None,
            capture_ids: owned(&["cap-note-3", "cap-voice-3", "cap-web-5", "cap-note-7"]),
        },
        MockCollection {
            id: "col-smart-1".to_owned(),
            name: "Sample auto: linked captures".to_owned(),
            kind: "smart",
            rule: Some("web captures plus curated related items".to_owned()),
            capture_ids: owned(&[
                "cap-voice-1",
                "cap-shot-1",
                "cap-web-1",
                "cap-web-2",
                "cap-web-3",
                "cap-web-4",
                "cap-web-5",
                "cap-voice-5",
                "cap-web-6",
                "cap-web-7",
            ]),
        },
        MockCollection {
            id: "col-smart-2".to_owned(),
            name: "Sample auto: picture captures".to_owned(),
            kind: "smart",
            rule: Some("embeds a synthetic sample image".to_owned()),
            capture_ids: owned(&[
                "cap-shot-1",
                "cap-shot-2",
                "cap-shot-3",
                "cap-shot-4",
                "cap-shot-5",
                "cap-shot-6",
                "cap-shot-7",
                "cap-web-2",
                "cap-web-4",
            ]),
        },
    ]
}

/// Synthetic clipboard preview for the quick-capture flow.
pub fn clipboard_preview() -> MockClipboardPreview {
    MockClipboardPreview {
        text: MOCK_CLIPBOARD_TEXT.to_owned(),
        source_label: "Clipboard · sample".to_owned(),
    }
}

/// Honest offline MCP sync metadata.
pub fn sync_info() -> MockSyncInfo {
    MockSyncInfo {
        connected: false,
        mode_label: MOCK_SYNC_MODE_LABEL,
        note: MOCK_SYNC_NOTE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_cover_all_four_kinds() {
        let kinds: Vec<&str> = sample_captures().iter().map(|c| c.kind).collect();
        assert!(kinds.contains(&KIND_NOTE));
        assert!(kinds.contains(&KIND_VOICE));
        assert!(kinds.contains(&KIND_SCREENSHOT));
        assert!(kinds.contains(&KIND_WEB));
    }

    #[test]
    fn kind_specific_fields_are_present() {
        let captures = sample_captures();
        let voice = captures.iter().find(|c| c.kind == KIND_VOICE).unwrap();
        assert!(voice.audio_duration.is_some());
        let shot = captures.iter().find(|c| c.kind == KIND_SCREENSHOT).unwrap();
        assert!(shot.image_caption.is_some());
        let web = captures.iter().find(|c| c.kind == KIND_WEB).unwrap();
        assert!(!web.links.is_empty());
        assert_eq!(web.links[0].domain, "example.com");
    }

    #[test]
    fn dataset_expands_to_28_captures_12_tasks_6_events_5_collections() {
        assert_eq!(sample_captures().len(), 28);
        assert_eq!(sample_tasks().len(), 12);
        assert_eq!(sample_events().len(), 6);
        let collections = sample_collections();
        assert_eq!(collections.len(), 5);
        assert_eq!(collections.iter().filter(|c| c.kind == "manual").count(), 3);
        assert_eq!(collections.iter().filter(|c| c.kind == "smart").count(), 2);
    }

    #[test]
    fn core_sample_ids_are_preserved() {
        let captures = sample_captures();
        let ids: Vec<&str> = captures.iter().map(|c| c.id.as_str()).collect();
        for id in [
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab",
            "cap-voice-1",
            "cap-shot-1",
            "cap-web-1",
            "cap-note-2",
            "cap-voice-2",
        ] {
            assert!(ids.contains(&id), "missing core capture id {id}");
        }
        assert!(sample_collections().iter().any(|c| c.id == "col-manual-1"));
        assert!(sample_collections().iter().any(|c| c.id == "col-smart-1"));
        let tasks = sample_tasks();
        let task_ids: Vec<&str> = tasks.iter().map(|t| t.id.as_str()).collect();
        for index in 1..=5 {
            assert!(task_ids.contains(&format!("task-{index}").as_str()));
        }
    }

    #[test]
    fn screenshots_reference_sample_image_assets() {
        let captures = sample_captures();
        let shots: Vec<&MockCapture> = captures
            .iter()
            .filter(|c| c.kind == KIND_SCREENSHOT)
            .collect();
        assert_eq!(shots.len(), 7);
        for shot in &shots {
            let asset = shot.image_asset.as_deref().unwrap();
            assert!(
                IMAGE_KEYS.contains(&asset),
                "unknown image asset {asset} on {}",
                shot.id
            );
        }
        let keys: Vec<&str> = shots
            .iter()
            .filter_map(|s| s.image_asset.as_deref())
            .collect();
        for key in IMAGE_KEYS {
            assert!(keys.contains(&key), "image key {key} unused");
        }
        assert_eq!(
            captures
                .iter()
                .find(|c| c.id == "cap-shot-1")
                .unwrap()
                .image_asset
                .as_deref(),
            Some("desk_blueprint")
        );
        let web_with_image = captures
            .iter()
            .filter(|c| c.kind == KIND_WEB && c.image_asset.is_some())
            .count();
        assert_eq!(web_with_image, 2);
    }

    #[test]
    fn only_kind_appropriate_fields_are_set() {
        for capture in sample_captures() {
            match capture.kind {
                KIND_VOICE => assert!(
                    capture.audio_duration.is_some(),
                    "voice {} must have a duration",
                    capture.id
                ),
                KIND_SCREENSHOT => assert!(
                    capture.image_caption.is_some() && capture.image_asset.is_some(),
                    "screenshot {} must have caption + asset",
                    capture.id
                ),
                KIND_WEB => assert!(
                    !capture.links.is_empty(),
                    "web {} must have links",
                    capture.id
                ),
                _ => assert!(capture.links.is_empty() && capture.image_asset.is_none()),
            }
        }
    }

    #[test]
    fn tasks_cover_upcoming_overdue_and_completed() {
        let tasks = sample_tasks();
        assert!(tasks.iter().any(|t| t.status == TASK_STATUS_UPCOMING));
        assert!(tasks.iter().any(|t| t.status == TASK_STATUS_OVERDUE));
        assert!(tasks.iter().any(|t| t.status == TASK_STATUS_COMPLETED));
    }

    #[test]
    fn collections_cover_manual_and_smart() {
        let collections = sample_collections();
        assert!(collections.iter().any(|c| c.kind == "manual"));
        let smart = collections.iter().find(|c| c.kind == "smart").unwrap();
        assert!(smart.rule.is_some());
    }

    #[test]
    fn capture_ids_unique_and_cross_references_resolve() {
        let captures = sample_captures();
        let ids: Vec<&str> = captures.iter().map(|c| c.id.as_str()).collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
        for capture in &captures {
            for related in &capture.related_ids {
                assert!(
                    captures.iter().any(|c| &c.id == related),
                    "dangling related id {related}"
                );
            }
            for collection_id in &capture.collection_ids {
                assert!(
                    sample_collections().iter().any(|c| &c.id == collection_id),
                    "dangling collection id {collection_id}"
                );
            }
        }
        for collection in sample_collections() {
            for member in &collection.capture_ids {
                assert!(
                    captures.iter().any(|c| &c.id == member),
                    "dangling collection member {member}"
                );
            }
        }
        for task in sample_tasks() {
            if let Some(capture_id) = &task.capture_id {
                assert!(
                    captures.iter().any(|c| &c.id == capture_id),
                    "dangling task capture id {capture_id}"
                );
            }
        }
    }

    #[test]
    fn sync_metadata_is_honestly_offline() {
        let info = sync_info();
        assert!(!info.connected);
        assert_eq!(info.mode_label, "LOCAL · MCP OFFLINE");
        assert!(info.note.contains("MCP"));
    }

    #[test]
    fn clipboard_preview_is_synthetic() {
        let preview = clipboard_preview();
        assert!(preview.text.contains("Synthetic"));
        assert!(preview.source_label.contains("sample"));
    }
}
