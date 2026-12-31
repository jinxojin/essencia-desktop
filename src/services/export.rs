//! Layer-5 local-first workspace backup exporter.
//!
//! The 1-click backup writes a timestamped folder under the exports root
//! containing a human-readable Markdown tree (`TASKS.md`, `COLLECTIONS.md`,
//! and one `captures/<slug>.md` per capture with YAML frontmatter, body,
//! transcript, links, and linked tasks) plus a lossless `backup.json`
//! versioned snapshot that round-trips via [`WorkspaceSnapshot::from_json`].
//! Formatters are pure; the only side effect is [`export_workspace_backup`],
//! which takes the exports root as a parameter so tests isolate into a
//! tempdir and never touch the user's real exports directory.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;
use tokio::fs;

use super::store::{SpaceStore, WorkspaceData, WorkspaceSnapshot};
use super::{CaptureRecord, CollectionRecord, ExtractedLinkRecord, ServiceCaptureKind, TaskRecord};

/// Filename of the backup folder inside the exports root, before the stamp.
pub const BACKUP_FOLDER_PREFIX: &str = "essencia-backup-";

/// `YYYYMMDD-HHMMSS` stamp appended to the backup folder name.
pub const BACKUP_STAMP_FORMAT: &str = "%Y%m%d-%H%M%S";

/// Lossless JSON snapshot filename inside the backup folder.
pub const BACKUP_JSON_FILENAME: &str = "backup.json";

/// Markdown roll-up filename for every local task.
pub const TASKS_FILENAME: &str = "TASKS.md";

/// Markdown roll-up filename for every local collection.
pub const COLLECTIONS_FILENAME: &str = "COLLECTIONS.md";

/// Subdirectory of the backup folder holding one Markdown file per capture.
pub const CAPTURES_DIR: &str = "captures";

/// Fallback slug used when a title sanitizes down to nothing.
pub const FALLBACK_SLUG: &str = "capture";

/// Hard cap on the sanitized filename slug so filesystems never see
/// name-too-long errors on pathological titles.
pub const MAX_SLUG_CHARS: usize = 64;

/// Result counts of one completed backup export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportSummary {
    /// The created timestamped backup folder.
    pub folder: PathBuf,
    /// Number of Markdown capture files written.
    pub captures: usize,
    /// Number of tasks rolled into `TASKS.md`.
    pub tasks: usize,
    /// Number of collections rolled into `COLLECTIONS.md`.
    pub collections: usize,
    /// Number of events embedded in `backup.json`.
    pub events: usize,
}

/// Stable ASCII slug for a human title: lowercase alphanumeric plus `-`/`_`,
/// trimmed of edge separators, capped at [`MAX_SLUG_CHARS`], and falling back
/// to [`FALLBACK_SLUG`] when nothing survives. Path separators, `.` and every
/// non-ASCII byte are dropped, so the result can never traverse a path.
pub fn sanitize_filename(raw: &str) -> String {
    let mut slug = String::with_capacity(raw.len().min(MAX_SLUG_CHARS));
    let mut pending_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !slug.is_empty() && slug.len() < MAX_SLUG_CHARS {
                slug.push('-');
            }
            if slug.len() >= MAX_SLUG_CHARS {
                break;
            }
            slug.push(ch.to_ascii_lowercase());
            pending_dash = false;
        } else if !slug.is_empty() {
            pending_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        FALLBACK_SLUG.to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// YAML-safe double-quoted scalar (the frontmatter form that never needs
/// block/fold reasoning): escapes `\`, `"`, and control characters.
fn yaml_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '\\' | '"' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{c:04x}", c = c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn kind_label(kind: ServiceCaptureKind) -> &'static str {
    match kind {
        ServiceCaptureKind::Note => "note",
        ServiceCaptureKind::Voice => "voice",
        ServiceCaptureKind::Screenshot => "screenshot",
        ServiceCaptureKind::Web => "web",
    }
}

fn status_label(task: &TaskRecord) -> &'static str {
    match task.status {
        super::ServiceTaskStatus::Upcoming => "upcoming",
        super::ServiceTaskStatus::Overdue => "overdue",
        super::ServiceTaskStatus::Completed => "completed",
    }
}

fn link_line(link: &ExtractedLinkRecord) -> String {
    if link.title.is_empty() {
        format!("- {}", link.url)
    } else {
        format!("- {} — {} ({})", link.url, link.title, link.domain)
    }
}

/// Lossless backup payload: the versioned [`WorkspaceSnapshot`] wrapping the
/// full [`WorkspaceData`], pretty-printed for human inspection while still
/// round-tripping byte-compatible through `WorkspaceSnapshot::from_json`.
pub fn render_json_backup(data: &WorkspaceData) -> Result<String, String> {
    serde_json::to_string_pretty(&WorkspaceSnapshot::new(data.clone()))
        .map_err(|err| format!("serialize backup.json failed: {err}"))
}

/// One capture as a Markdown file: YAML frontmatter (id, kind, title,
/// created_at, tags) followed by the summary, body, transcript section,
/// extracted links, and the tasks linked to this capture.
pub fn render_capture_markdown(capture: &CaptureRecord, linked_tasks: &[TaskRecord]) -> String {
    let mut out = String::from("---\n");
    let _ = writeln!(out, "id: {}", yaml_quote(&capture.id));
    let _ = writeln!(out, "kind: {}", kind_label(capture.kind));
    let _ = writeln!(out, "title: {}", yaml_quote(&capture.title));
    if let Some(created_at) = &capture.created_at {
        let _ = writeln!(out, "created_at: {}", yaml_quote(created_at));
    }
    let _ = write!(out, "tags: [");
    for (index, tag) in capture.tags.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        out.push_str(&yaml_quote(tag));
    }
    let _ = writeln!(out, "]");
    out.push_str("---\n\n");

    let _ = writeln!(out, "# {}", capture.title);
    let _ = writeln!(out);
    if !capture.summary.is_empty() {
        let _ = writeln!(out, "> {}", capture.summary);
        let _ = writeln!(out);
    }
    if !capture.body.is_empty() {
        let _ = writeln!(out, "{}", capture.body);
        let _ = writeln!(out);
    }
    if let Some(transcript) = &capture.transcript {
        let _ = writeln!(out, "## Transcript");
        let _ = writeln!(out);
        let _ = writeln!(out, "{transcript}");
        let _ = writeln!(out);
    }
    if !capture.links.is_empty() {
        let _ = writeln!(out, "## Links");
        let _ = writeln!(out);
        for link in &capture.links {
            let _ = writeln!(out, "{}", link_line(link));
        }
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "## Tasks");
    let _ = writeln!(out);
    if linked_tasks.is_empty() {
        let _ = writeln!(out, "_No linked tasks._");
    } else {
        for task in linked_tasks {
            let due = if task.due_label.is_empty() {
                String::new()
            } else {
                format!(" (due: {})", task.due_label)
            };
            let _ = writeln!(out, "- [{}] {}{due}", status_label(task), task.title);
        }
    }
    out
}

/// Markdown roll-up of every local task: status glyph, title, due label,
/// priority, and linked capture id.
pub fn render_tasks_markdown(tasks: &[TaskRecord]) -> String {
    let mut out = String::from("# Tasks\n\n");
    let _ = writeln!(out, "{total} exported tasks.", total = tasks.len());
    let _ = writeln!(out);
    for task in tasks {
        let due = if task.due_label.is_empty() {
            String::new()
        } else {
            format!(" — due {}", task.due_label)
        };
        let priority = task
            .priority
            .as_deref()
            .map(|p| format!(" [{p}]"))
            .unwrap_or_default();
        let capture = task
            .capture_id
            .as_deref()
            .map(|id| format!(" (capture: {id})"))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "- [{}] {}{}{}{}",
            status_label(task),
            task.title,
            priority,
            due,
            capture
        );
    }
    out
}

/// Markdown roll-up of every local collection (manual or smart) with its
/// capture membership, resolved to capture titles where available.
pub fn render_collections_markdown(
    collections: &[CollectionRecord],
    captures: &[CaptureRecord],
) -> String {
    let titles: HashMap<&str, &str> = captures
        .iter()
        .map(|c| (c.id.as_str(), c.title.as_str()))
        .collect();
    let mut out = String::from("# Collections\n\n");
    let _ = writeln!(
        out,
        "{total} exported collections.",
        total = collections.len()
    );
    let _ = writeln!(out);
    for collection in collections {
        let kind = if collection.smart { "smart" } else { "manual" };
        let _ = writeln!(out, "## {} ({kind})", collection.name);
        let _ = writeln!(out);
        if let Some(rule) = &collection.rule {
            let _ = writeln!(out, "Rule: {rule}");
            let _ = writeln!(out);
        }
        if collection.capture_ids.is_empty() {
            let _ = writeln!(out, "_No members._");
        } else {
            for capture_id in &collection.capture_ids {
                let title = titles
                    .get(capture_id.as_str())
                    .copied()
                    .unwrap_or(capture_id.as_str());
                let _ = writeln!(out, "- {title} ({capture_id})");
            }
        }
        let _ = writeln!(out);
    }
    out
}

/// Next collision-free slug for `base`: appends `-2`, `-3`, … until unused.
fn unique_slug(used: &mut HashMap<String, u32>, base: String) -> String {
    let count = used.entry(base.clone()).or_insert(0);
    *count += 1;
    if *count == 1 {
        base
    } else {
        format!("{base}-{}", *count)
    }
}

/// Run the full 1-click backup: load the workspace from `store`, then write
/// `<exports_root>/essencia-backup-YYYYMMDD-HHMMSS/` containing
/// `backup.json`, `TASKS.md`, `COLLECTIONS.md`, and one Markdown file per
/// capture under `captures/`. `exports_root` is a parameter so callers (and
/// tests) decide where backups land; the app shell passes
/// [`crate::platform::default_exports_dir`].
///
/// `backup.json` is written LAST and atomically (temp + fsync + rename via
/// [`super::blobs::write_file_atomic_async`]), so a crash mid-export can
/// never leave a truncated manifest behind.
pub async fn export_workspace_backup(
    store: &SpaceStore,
    exports_root: &Path,
    now: NaiveDateTime,
) -> Result<ExportSummary, String> {
    let (summary, backup_json) = export_markdown_tree(store, exports_root, now).await?;
    write_backup_json_atomic(&summary.folder, &backup_json).await?;
    Ok(summary)
}

/// The Markdown tree half of the export: folder + `captures/` + `TASKS.md` +
/// `COLLECTIONS.md` + one Markdown file per capture, and the rendered
/// `backup.json` text — WITHOUT writing `backup.json` itself, so callers
/// (the media sidecar export) can order the manifest last.
pub(crate) async fn export_markdown_tree(
    store: &SpaceStore,
    exports_root: &Path,
    now: NaiveDateTime,
) -> Result<(ExportSummary, String), String> {
    let folder = exports_root.join(format!(
        "{BACKUP_FOLDER_PREFIX}{}",
        now.format(BACKUP_STAMP_FORMAT)
    ));
    let data = store
        .load_workspace()
        .await
        .map_err(|err| format!("load workspace failed: {err}"))?;
    let backup_json = render_json_backup(&data)?;
    fs::create_dir_all(&folder)
        .await
        .map_err(|err| format!("create export folder failed: {err}"))?;
    let captures_dir = folder.join(CAPTURES_DIR);
    fs::create_dir_all(&captures_dir)
        .await
        .map_err(|err| format!("create captures folder failed: {err}"))?;

    fs::write(
        folder.join(TASKS_FILENAME),
        render_tasks_markdown(&data.tasks),
    )
    .await
    .map_err(|err| format!("write TASKS.md failed: {err}"))?;
    fs::write(
        folder.join(COLLECTIONS_FILENAME),
        render_collections_markdown(&data.collections, &data.captures),
    )
    .await
    .map_err(|err| format!("write COLLECTIONS.md failed: {err}"))?;

    let mut used_slugs: HashMap<String, u32> = HashMap::new();
    let mut capture_count = 0usize;
    for capture in &data.captures {
        let linked: Vec<TaskRecord> = data
            .tasks
            .iter()
            .filter(|t| t.capture_id.as_deref() == Some(capture.id.as_str()))
            .cloned()
            .collect();
        let slug = unique_slug(&mut used_slugs, sanitize_filename(&capture.title));
        fs::write(
            captures_dir.join(format!("{slug}.md")),
            render_capture_markdown(capture, &linked),
        )
        .await
        .map_err(|err| format!("write captures/{slug}.md failed: {err}"))?;
        capture_count += 1;
    }

    Ok((
        ExportSummary {
            folder,
            captures: capture_count,
            tasks: data.tasks.len(),
            collections: data.collections.len(),
            events: data.events.len(),
        },
        backup_json,
    ))
}

/// Write `backup.json` into `folder` atomically (unique temp sibling +
/// fsync + rename): the manifest always lands whole or not at all.
pub(crate) async fn write_backup_json_atomic(folder: &Path, json: &str) -> Result<(), String> {
    super::blobs::write_file_atomic_async(
        folder.join(BACKUP_JSON_FILENAME),
        json.as_bytes().to_vec(),
    )
    .await
    .map_err(|err| format!("write backup.json failed: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::store::StoreOpenMode;
    use crate::services::{DEFAULT_AI_STATUS, ServiceCaptureKind, ServiceTaskStatus};
    use chrono::NaiveDate;

    fn fixture_capture() -> CaptureRecord {
        CaptureRecord {
            id: "cap-1".to_owned(),
            kind: ServiceCaptureKind::Voice,
            title: "Meeting with Ana — road  map?!".to_owned(),
            summary: "Roadmap sync".to_owned(),
            body: "Discussed the \"export\" plan & next steps.".to_owned(),
            audio_duration: Some("2:41".to_owned()),
            image_caption: None,
            image_asset: None,
            audio_path: Some("/media/rec.wav".to_owned()),
            transcript: Some("We agreed on a portable backup.".to_owned()),
            ai_status: DEFAULT_AI_STATUS.to_owned(),
            ai_discarded_image: false,
            tags: vec!["meetings".to_owned(), "roadmap".to_owned()],
            links: vec![ExtractedLinkRecord {
                url: "https://example.com/plan".to_owned(),
                title: "Plan doc".to_owned(),
                domain: "example.com".to_owned(),
            }],
            collection_ids: vec!["col-1".to_owned()],
            related_ids: Vec::new(),
            created_label: "2 hours ago".to_owned(),
            created_at: Some("2026-12-09T10:15:00".to_owned()),
            deleted_at: None,
        }
    }

    fn fixture_task() -> TaskRecord {
        TaskRecord {
            id: "task-1".to_owned(),
            title: "Send follow-up".to_owned(),
            due_label: "Tomorrow 11:00".to_owned(),
            status: ServiceTaskStatus::Upcoming,
            capture_id: Some("cap-1".to_owned()),
            priority: Some("HIGH".to_owned()),
            updated_at: None,
            due_at: Some("2026-12-10T11:00:00".to_owned()),
        }
    }

    fn fixture_collection() -> CollectionRecord {
        CollectionRecord {
            id: "col-1".to_owned(),
            name: "Work trips".to_owned(),
            smart: false,
            rule: None,
            capture_ids: vec!["cap-1".to_owned(), "cap-missing".to_owned()],
        }
    }

    fn fixture_data() -> WorkspaceData {
        WorkspaceData {
            captures: vec![fixture_capture()],
            events: vec![crate::services::EventRecord {
                id: "ev-1".to_owned(),
                title: "Standup".to_owned(),
                time_label: "09:00".to_owned(),
                location: "Room A".to_owned(),
            }],
            tasks: vec![fixture_task()],
            collections: vec![fixture_collection()],
            clipboard: None,
            trashed_captures: Vec::new(),
            speaker_profiles: Vec::new(),
            preferences: Default::default(),
        }
    }

    fn tempdir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock after epoch")
            .subsec_nanos();
        let dir =
            std::env::temp_dir().join(format!("oe-export-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create test tempdir");
        dir
    }

    #[test]
    fn render_json_backup_round_trips_losslessly() {
        let data = fixture_data();
        let json = render_json_backup(&data).expect("pretty backup.json");
        assert!(json.contains("\"version\": 1"));
        assert!(json.contains("Send follow-up"));
        let restored = WorkspaceSnapshot::from_json(&json).expect("backup.json round trip");
        assert_eq!(restored.version, WorkspaceSnapshot::CURRENT_VERSION);
        assert_eq!(restored.data, data);
    }

    #[test]
    fn render_capture_markdown_has_frontmatter_body_transcript_links_tasks() {
        let capture = fixture_capture();
        let markdown = render_capture_markdown(&capture, &[fixture_task()]);
        let head = markdown
            .split("---")
            .nth(1)
            .expect("YAML frontmatter block");
        assert!(head.contains("id: \"cap-1\""));
        assert!(head.contains("kind: voice"));
        assert!(head.contains("title: \"Meeting with Ana"));
        assert!(head.contains("created_at: \"2026-12-09T10:15:00\""));
        assert!(head.contains("tags: [\"meetings\", \"roadmap\"]"));
        assert!(markdown.contains("# Meeting with Ana"));
        assert!(markdown.contains("> Roadmap sync"));
        assert!(markdown.contains("Discussed the \"export\" plan"));
        assert!(markdown.contains("## Transcript"));
        assert!(markdown.contains("We agreed on a portable backup."));
        assert!(markdown.contains("## Links"));
        assert!(markdown.contains("- https://example.com/plan — Plan doc (example.com)"));
        assert!(markdown.contains("## Tasks"));
        assert!(markdown.contains("- [upcoming] Send follow-up (due: Tomorrow 11:00)"));
    }

    #[test]
    fn render_capture_markdown_minimal_and_escaping() {
        let mut capture = fixture_capture();
        capture.transcript = None;
        capture.links.clear();
        capture.tags.clear();
        capture.created_at = None;
        capture.body.clear();
        capture.summary.clear();
        let markdown = render_capture_markdown(&capture, &[]);
        let head = markdown.split("---").nth(1).expect("frontmatter");
        assert!(!head.contains("created_at:"));
        assert!(head.contains("tags: []"));
        assert!(markdown.contains("_No linked tasks._"));
        assert!(!markdown.contains("## Transcript"));
        assert!(!markdown.contains("## Links"));

        let tricky = CaptureRecord {
            title: "line\nbreak \"quote\" \u{7}".to_owned(),
            ..fixture_capture()
        };
        let escaped_head = render_capture_markdown(&tricky, &[])
            .split("---")
            .nth(1)
            .unwrap()
            .to_owned();
        assert!(escaped_head.contains("\\n"));
        assert!(escaped_head.contains("\\\""));
        assert!(escaped_head.contains("\\u0007"));
    }

    #[test]
    fn render_tasks_markdown_covers_statuses_due_and_capture_links() {
        let mut done = fixture_task();
        done.id = "task-2".to_owned();
        done.status = ServiceTaskStatus::Completed;
        done.due_label.clear();
        done.priority = None;
        done.capture_id = None;
        let markdown = render_tasks_markdown(&[fixture_task(), done]);
        assert!(markdown.contains("# Tasks"));
        assert!(markdown.contains("2 exported tasks"));
        assert!(
            markdown.contains(
                "- [upcoming] Send follow-up [HIGH] — due Tomorrow 11:00 (capture: cap-1)"
            )
        );
        assert!(markdown.contains("- [completed] Send follow-up"));
    }

    #[test]
    fn render_collections_markdown_resolves_member_titles() {
        let mut smart = fixture_collection();
        smart.id = "col-2".to_owned();
        smart.name = "Recent".to_owned();
        smart.smart = true;
        smart.rule = Some("added this week".to_owned());
        smart.capture_ids.clear();
        let markdown =
            render_collections_markdown(&[fixture_collection(), smart], &[fixture_capture()]);
        assert!(markdown.contains("## Work trips (manual)"));
        assert!(markdown.contains("- Meeting with Ana — road  map?! (cap-1)"));
        assert!(markdown.contains("- cap-missing (cap-missing)"));
        assert!(markdown.contains("## Recent (smart)"));
        assert!(markdown.contains("Rule: added this week"));
        assert!(markdown.contains("_No members._"));
    }

    #[test]
    fn sanitize_filename_is_safe_ascii_slug_without_traversal() {
        assert_eq!(sanitize_filename("Meeting with Ana?!"), "meeting-with-ana");
        assert_eq!(sanitize_filename("../../etc/passwd"), "etc-passwd");
        assert_eq!(
            sanitize_filename("..\\..\\windows\\system32"),
            "windows-system32"
        );
        assert_eq!(sanitize_filename("日本語"), "capture");
        assert_eq!(sanitize_filename(""), "capture");
        assert_eq!(sanitize_filename("___---___"), "capture");
        assert_eq!(sanitize_filename("  Spaces  "), "spaces");
        let long = sanitize_filename(&"x".repeat(500));
        assert_eq!(long.len(), MAX_SLUG_CHARS);
        for candidate in ["../evil", "..", "/", "%n000m%"] {
            let slug = sanitize_filename(candidate);
            assert!(!slug.contains('/') && !slug.contains('\\') && !slug.contains('.'));
            assert!(!slug.is_empty());
        }
    }

    #[test]
    fn unique_slug_appends_collision_suffix() {
        let mut used = HashMap::new();
        assert_eq!(unique_slug(&mut used, "note".to_owned()), "note");
        assert_eq!(unique_slug(&mut used, "note".to_owned()), "note-2");
        assert_eq!(unique_slug(&mut used, "note".to_owned()), "note-3");
    }

    #[tokio::test]
    async fn export_writes_full_tree_from_sqlite_into_tempdir() {
        let root = tempdir("e2e");
        let store = SpaceStore::open(StoreOpenMode::InMemory)
            .await
            .expect("in-memory store");
        store.ensure_seeded().await.expect("seed sample workspace");
        let now = NaiveDate::from_ymd_opt(2026, 12, 9)
            .expect("fixture date")
            .and_hms_opt(10, 15, 0)
            .expect("fixture time");
        let summary = export_workspace_backup(&store, &root, now)
            .await
            .expect("backup export");

        assert_eq!(summary.folder, root.join("essencia-backup-20261209-101500"));
        assert_eq!(summary.captures, 28);
        assert_eq!(summary.tasks, 12);
        assert_eq!(summary.collections, 3);
        assert_eq!(summary.events, 0);

        let backup_json = std::fs::read_to_string(summary.folder.join(BACKUP_JSON_FILENAME))
            .expect("backup.json");
        let snapshot = WorkspaceSnapshot::from_json(&backup_json).expect("lossless snapshot");
        assert_eq!(snapshot.data.captures.len(), 28);
        assert_eq!(snapshot.data.tasks.len(), 12);

        let tasks_md =
            std::fs::read_to_string(summary.folder.join(TASKS_FILENAME)).expect("TASKS.md");
        assert!(tasks_md.contains("# Tasks"));
        let collections_md = std::fs::read_to_string(summary.folder.join(COLLECTIONS_FILENAME))
            .expect("COLLECTIONS.md");
        assert!(collections_md.contains("# Collections"));

        let files: Vec<PathBuf> = std::fs::read_dir(summary.folder.join(CAPTURES_DIR))
            .expect("captures dir")
            .map(|entry| entry.expect("capture entry").path())
            .collect();
        assert_eq!(files.len(), 28, "one Markdown file per capture");
        for path in &files {
            assert_eq!(path.extension().and_then(|e| e.to_str()), Some("md"));
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .expect("slug stem");
            assert_eq!(stem, sanitize_filename(stem), "slug is already sanitized");
        }
        let note = files
            .iter()
            .map(|p| std::fs::read_to_string(p).expect("capture md"))
            .find(|md| md.contains("id: \"0192f1a2-3b4c-4d5e-8f90-1234567890ab\""))
            .expect("0192f1a2-3b4c-4d5e-8f90-1234567890ab exported");
        assert!(note.contains("---"));
        assert!(note.contains("## Tasks"));

        std::fs::remove_dir_all(&root).expect("cleanup tempdir");
    }

    #[tokio::test]
    async fn export_fails_when_exports_root_is_not_a_directory() {
        let root = tempdir("blocked");
        let blocker = root.join("not-a-directory");
        std::fs::write(&blocker, b"file").expect("blocker file");
        let store = SpaceStore::open(StoreOpenMode::InMemory)
            .await
            .expect("in-memory store");
        store.ensure_seeded().await.expect("seed");
        let now = NaiveDate::from_ymd_opt(2026, 12, 9)
            .expect("fixture date")
            .and_hms_opt(10, 15, 0)
            .expect("fixture time");
        let err = export_workspace_backup(&store, &blocker, now)
            .await
            .expect_err("create_dir_all under a regular file must fail");
        assert!(err.contains("create export folder failed"));
        std::fs::remove_dir_all(&root).expect("cleanup tempdir");
    }
}
