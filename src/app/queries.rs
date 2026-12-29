//! Pure read projections and derived views over [`AppState`].
//!
//! Extracted from `src/app/mod.rs` in Wave 3 Slice D7 (pure move, no
//! behavior change). Every function here is a read-only projection over the
//! pure Layer-1 state; mutations stay in the parent module.

use chrono::{NaiveDateTime, Timelike};
use essencia_core::derive;

use super::{AppState, Capture, CaptureKind, Collection, SpaceEvent, SpaceTask, TaskStatus};
use crate::services::ai_meeting::is_tape_tag;
use crate::services::{now_local, parse_local_iso};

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
/// selected kind chip (`None` keeps every kind) and the Tape filter (Tape
/// Mode slice 4: keeps only captures whose tags match the invariant tape tag
/// — canonical `tape` or the legacy `meeting` read-compat spelling).
pub fn library_filtered_captures(state: &AppState) -> Vec<&Capture> {
    filtered_captures(state)
        .into_iter()
        .filter(|capture| state.library_filter.is_none_or(|kind| capture.kind == kind))
        .filter(|capture| {
            !state.library_tape_filter || capture.tags.iter().any(|tag| is_tape_tag(tag))
        })
        .collect()
}

/// Captures carrying the invariant tape tag (canonical `tape` or the legacy
/// `meeting` read-compat spelling, case-insensitive): the Tape filter pill's
/// superscript count (Tape Mode slice 4, mobile `meetingNoteCount` parity).
pub fn tape_capture_count(state: &AppState) -> usize {
    state
        .captures
        .iter()
        .filter(|capture| capture.tags.iter().any(|tag| is_tape_tag(tag)))
        .count()
}

/// Library captures matching the current search query (empty query = all).
pub fn filtered_captures(state: &AppState) -> Vec<&Capture> {
    let query = state.search_overlay.search_query.trim().to_lowercase();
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
pub(super) fn auto_related_captures(
    captures: &[Capture],
    self_id: &str,
    tags: &[String],
) -> Vec<String> {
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
/// Captures matching the query: local FTS5 BM25-ordered hits when the store
/// has answered, and the substring filter as the fallback before it replies.
pub fn search_captures<'a>(state: &'a AppState, query: &str) -> Vec<&'a Capture> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    if let Some(ids) = state.search_overlay.local_search_capture_ids.as_ref() {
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

/// Tasks matching the query: local FTS5 BM25-ordered hits when the store
/// has answered, and the substring filter as the fallback before it replies.
pub fn search_tasks<'a>(state: &'a AppState, query: &str) -> Vec<&'a SpaceTask> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    if let Some(ids) = state.search_overlay.local_search_task_ids.as_ref() {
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
