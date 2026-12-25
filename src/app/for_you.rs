//! Layer 1 — pure For You derivations, the desktop mirror of mobile
//! `home/ForYouData.kt` (ADR-0017 as amended by mobile ADR-0070 and the
//! 2026-12-14 filter-pill rework).
//!
//! The hero counts *pending* tasks; the six pinned pills partition them by
//! the structured `due_at` local date relative to today — before (Overdue),
//! on (Today), exactly tomorrow (Tomorrow), after tomorrow (Future), without
//! a structured date (No date) — plus Past for completed tasks. The structured
//! timestamp is the only authority: freeform/unparseable dues are never due on
//! any date, so they live in No date alongside `due_at == None`, making the
//! five open buckets a complete disjoint partition of pending tasks. Tasks
//! whose source capture sits in the Trash stay hidden everywhere. Within a
//! bucket the rows are ordered by the *parsed* due datetime — raw `due_at`
//! strings only break ties — because wire-offset and space-separated forms do
//! not order by their characters.
//!
//! Row labels are derived live from `due_at` at `now` (mobile ADR-0069)
//! rather than the extraction-time `due_label` snapshot, so a task captured
//! yesterday as "Tomorrow 09:00" stops saying "Tomorrow" once today arrives.
//! Nothing here writes back — display derivation only.
//!
//! Imports only `std`, `chrono`, the parent [`crate::app`] types, and
//! [`crate::services`] datetime helpers: no `iced`, no database, no
//! integrations. Every partition takes an explicit `today`/`now` so unit
//! tests stay deterministic against a fixed wall clock.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use chrono::{Duration, NaiveDate, NaiveDateTime};

use crate::app::{AppState, SpaceTask, TaskStatus};
use crate::services::{format_relative_label, now_local, parse_local_iso};

/// Capture ids hidden from every For You derivation (the Trash).
pub type HiddenCaptureIds = BTreeSet<String>;

/// One pinned For You filter pill (mobile `ForYouScreen` bucket, 2026-12-14).
/// `None` in [`AppState::for_you_bucket`] means the full partitioned home;
/// a selected bucket shows only that bucket's section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForYouBucket {
    /// Pending tasks due before today (yesterday and earlier).
    Overdue,
    /// Pending tasks due today.
    Today,
    /// Pending tasks due exactly tomorrow.
    Tomorrow,
    /// Pending tasks due after tomorrow.
    Future,
    /// Pending tasks without a structured due date.
    NoDate,
    /// Completed tasks, most recently due first.
    Past,
}

impl ForYouBucket {
    /// The six pills, in the pinned left-to-right order mobile renders.
    pub const PILLS: [Self; 6] = [
        Self::Overdue,
        Self::Today,
        Self::Tomorrow,
        Self::Future,
        Self::NoDate,
        Self::Past,
    ];

    /// Pill label — title case, matching mobile `EssenciaPill`.
    pub fn pill_label(self) -> &'static str {
        match self {
            Self::Overdue => "Overdue",
            Self::Today => "Today",
            Self::Tomorrow => "Tomorrow",
            Self::Future => "Future",
            Self::NoDate => "No date",
            Self::Past => "Past",
        }
    }

    /// Section heading above the bucket's rows.
    pub fn section_title(self) -> &'static str {
        match self {
            Self::Overdue => "OVERDUE TASKS",
            Self::Today => "TODAY'S TASKS",
            Self::Tomorrow => "TOMORROW'S TASKS",
            Self::Future => "FUTURE TASKS",
            Self::NoDate => "NO DATE",
            Self::Past => "PAST TASKS",
        }
    }

    /// Heading of the bucket's empty state.
    pub fn empty_title(self) -> &'static str {
        match self {
            Self::Overdue => "Nothing overdue",
            Self::Today => "Nothing due today",
            Self::Tomorrow => "Nothing due tomorrow",
            Self::Future => "Nothing coming up",
            Self::NoDate => "Nothing undated",
            Self::Past => "Nothing completed yet",
        }
    }

    /// Body of the bucket's empty state.
    pub fn empty_body(self) -> &'static str {
        match self {
            Self::Overdue => "Overdue tasks will appear here.",
            Self::Today => "Tasks due today will appear here.",
            Self::Tomorrow => "Tasks due tomorrow will appear here.",
            Self::Future => "Tasks due after tomorrow will appear here.",
            Self::NoDate => "Tasks without a due date will appear here.",
            Self::Past => "Completed tasks will appear here.",
        }
    }
}

/// Live wall clock the For You partitions and labels are evaluated against
/// (mobile re-reads `LocalDateTime.now()` on a 30-second foreground tick).
pub fn for_you_now() -> NaiveDateTime {
    now_local()
}

/// Capture ids hidden from For You: everything currently in the Trash.
pub fn hidden_capture_ids(state: &AppState) -> HiddenCaptureIds {
    state
        .trashed_captures
        .iter()
        .map(|capture| capture.id.clone())
        .collect()
}

/// Pending tasks: not completed, and their source capture is not hidden.
pub fn pending_tasks<'a>(tasks: &'a [SpaceTask], hidden: &HiddenCaptureIds) -> Vec<&'a SpaceTask> {
    tasks
        .iter()
        .filter(|task| {
            task.status != TaskStatus::Completed
                && !task
                    .capture_id
                    .as_deref()
                    .is_some_and(|id| hidden.contains(id))
        })
        .collect()
}

/// The hero's pending-task count.
pub fn pending_task_count(tasks: &[SpaceTask], hidden: &HiddenCaptureIds) -> usize {
    pending_tasks(tasks, hidden).len()
}

/// The structured due timestamp of a task (`None` when absent or freeform),
/// per `crate::services::datetime::parse_local_iso`'s parsing rules.
pub fn task_due_datetime(task: &SpaceTask) -> Option<NaiveDateTime> {
    task.due_at.as_deref().and_then(parse_local_iso)
}

/// The local date a task is due, or `None` when it carries no structured
/// timestamp. Undated tasks are never due on any date.
pub fn task_due_date(task: &SpaceTask) -> Option<NaiveDate> {
    task_due_datetime(task).map(|due| due.date())
}

/// The due label to *display* at `now`, derived live from the structured
/// `due_at`; the stored `due_label` is only the fallback for freeform dues
/// that carry no structured timestamp.
pub fn task_due_label(task: &SpaceTask, now: NaiveDateTime) -> String {
    match task_due_datetime(task) {
        Some(due) => format_relative_label(due, now),
        None => task.due_label.clone(),
    }
}

/// `true` when a task is overdue at `now`: stored status, or its structured
/// due time has passed. Unparseable dues are never overdue.
pub fn task_is_overdue(task: &SpaceTask, now: NaiveDateTime) -> bool {
    if task.status == TaskStatus::Overdue {
        return true;
    }
    task_due_datetime(task).is_some_and(|due| due < now)
}

/// Bucket ordering for pending rows: parsed due datetime ascending, undated
/// tasks last, and the raw `due_at` string only as the tie-breaker between
/// identical timestamps. Sorting the raw strings alone is wrong — a
/// space-separated form (`2026-12-07 14:30`) sorts before `T` forms, and an
/// RFC 3339 wire sorts by its characters rather than by the local instant it
/// converts to.
fn compare_due_ascending(a: &SpaceTask, b: &SpaceTask) -> Ordering {
    match (task_due_datetime(a), task_due_datetime(b)) {
        (Some(a_due), Some(b_due)) => a_due.cmp(&b_due).then_with(|| a.due_at.cmp(&b.due_at)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.due_at.cmp(&b.due_at),
    }
}

/// Bucket ordering for the Past rows: parsed due datetime descending (most
/// recently due first), undated completions last, raw `due_at` as the
/// tie-breaker.
fn compare_due_descending(a: &SpaceTask, b: &SpaceTask) -> Ordering {
    match (task_due_datetime(a), task_due_datetime(b)) {
        (Some(a_due), Some(b_due)) => b_due.cmp(&a_due).then_with(|| b.due_at.cmp(&a.due_at)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => b.due_at.cmp(&a.due_at),
    }
}

/// Pending tasks due on `today`, earliest due timestamp first.
pub fn todays_tasks<'a>(
    tasks: &'a [SpaceTask],
    today: NaiveDate,
    hidden: &HiddenCaptureIds,
) -> Vec<&'a SpaceTask> {
    let mut bucket: Vec<&SpaceTask> = pending_tasks(tasks, hidden)
        .into_iter()
        .filter(|task| task_due_date(task) == Some(today))
        .collect();
    bucket.sort_by(|a, b| compare_due_ascending(a, b));
    bucket
}

/// Pending tasks due before `today` (yesterday and earlier), earliest parsed
/// due datetime first (most overdue first). This is the hero's overdue count,
/// so the number and the section always agree; row redness is the
/// finer-grained [`task_is_overdue`] at `now`.
pub fn overdue_tasks<'a>(
    tasks: &'a [SpaceTask],
    today: NaiveDate,
    hidden: &HiddenCaptureIds,
) -> Vec<&'a SpaceTask> {
    let mut bucket: Vec<&SpaceTask> = pending_tasks(tasks, hidden)
        .into_iter()
        .filter(|task| task_due_date(task).is_some_and(|due| due < today))
        .collect();
    bucket.sort_by(|a, b| compare_due_ascending(a, b));
    bucket
}

/// Pending tasks due after `today` (tomorrow and later), earliest parsed due
/// datetime first.
pub fn upcoming_tasks<'a>(
    tasks: &'a [SpaceTask],
    today: NaiveDate,
    hidden: &HiddenCaptureIds,
) -> Vec<&'a SpaceTask> {
    let mut bucket: Vec<&SpaceTask> = pending_tasks(tasks, hidden)
        .into_iter()
        .filter(|task| task_due_date(task).is_some_and(|due| due > today))
        .collect();
    bucket.sort_by(|a, b| compare_due_ascending(a, b));
    bucket
}

/// The Tomorrow pill bucket: pending tasks due exactly `today` + 1, earliest
/// first.
pub fn tomorrows_tasks<'a>(
    tasks: &'a [SpaceTask],
    today: NaiveDate,
    hidden: &HiddenCaptureIds,
) -> Vec<&'a SpaceTask> {
    let Some(tomorrow) = today.checked_add_signed(Duration::days(1)) else {
        return Vec::new();
    };
    todays_tasks(tasks, tomorrow, hidden)
}

/// The Future pill bucket: pending tasks due after tomorrow, earliest first.
pub fn future_tasks<'a>(
    tasks: &'a [SpaceTask],
    today: NaiveDate,
    hidden: &HiddenCaptureIds,
) -> Vec<&'a SpaceTask> {
    let Some(tomorrow) = today.checked_add_signed(Duration::days(1)) else {
        return Vec::new();
    };
    upcoming_tasks(tasks, tomorrow, hidden)
}

/// The No date pill bucket: pending tasks without a structured due date
/// (either absent or unparseable freeform). Tasks whose capture is hidden
/// never show.
pub fn no_date_tasks<'a>(tasks: &'a [SpaceTask], hidden: &HiddenCaptureIds) -> Vec<&'a SpaceTask> {
    pending_tasks(tasks, hidden)
        .into_iter()
        .filter(|task| task_due_date(task).is_none())
        .collect()
}

/// The Past pill bucket: completed tasks, most recently due (parsed due
/// datetime) first; undated completions last. Tasks whose capture is hidden
/// never show.
pub fn completed_tasks<'a>(
    tasks: &'a [SpaceTask],
    hidden: &HiddenCaptureIds,
) -> Vec<&'a SpaceTask> {
    let mut bucket: Vec<&SpaceTask> = tasks
        .iter()
        .filter(|task| {
            task.status == TaskStatus::Completed
                && !task
                    .capture_id
                    .as_deref()
                    .is_some_and(|id| hidden.contains(id))
        })
        .collect();
    bucket.sort_by(|a, b| compare_due_descending(a, b));
    bucket
}

/// The hero's overdue count: identical to [`overdue_tasks`]'s length, so the
/// hero number and the OVERDUE TASKS section always agree.
pub fn overdue_task_count(
    tasks: &[SpaceTask],
    today: NaiveDate,
    hidden: &HiddenCaptureIds,
) -> usize {
    overdue_tasks(tasks, today, hidden).len()
}

/// Everything the For You tab renders, derived once against one live clock.
#[derive(Debug, Clone, PartialEq)]
pub struct ForYouSnapshot<'a> {
    /// The wall clock every bucket and label was derived at.
    pub now: NaiveDateTime,
    /// `now`'s local date.
    pub today: NaiveDate,
    /// Hero pending tasks (undated ones included).
    pub pending: Vec<&'a SpaceTask>,
    /// Overdue pill bucket.
    pub overdue: Vec<&'a SpaceTask>,
    /// Today pill bucket.
    pub todays: Vec<&'a SpaceTask>,
    /// Tomorrow pill bucket.
    pub tomorrows: Vec<&'a SpaceTask>,
    /// Future pill bucket.
    pub future: Vec<&'a SpaceTask>,
    /// No date pill bucket.
    pub no_date: Vec<&'a SpaceTask>,
    /// Combined tomorrow-and-later partition shown when no pill is selected.
    pub upcoming: Vec<&'a SpaceTask>,
    /// Past pill bucket.
    pub completed: Vec<&'a SpaceTask>,
}

impl<'a> ForYouSnapshot<'a> {
    /// The rows of one pill bucket.
    pub fn bucket_tasks(&self, bucket: ForYouBucket) -> &[&'a SpaceTask] {
        match bucket {
            ForYouBucket::Overdue => self.overdue.as_slice(),
            ForYouBucket::Today => self.todays.as_slice(),
            ForYouBucket::Tomorrow => self.tomorrows.as_slice(),
            ForYouBucket::Future => self.future.as_slice(),
            ForYouBucket::NoDate => self.no_date.as_slice(),
            ForYouBucket::Past => self.completed.as_slice(),
        }
    }

    /// The superscript count on one pill.
    pub fn bucket_count(&self, bucket: ForYouBucket) -> usize {
        self.bucket_tasks(bucket).len()
    }

    /// The row's live due label for one task, evaluated at the snapshot's
    /// clock. Keeps the Layer-2 view free of any timestamp type.
    pub fn task_due_label(&self, task: &SpaceTask) -> String {
        task_due_label(task, self.now)
    }

    /// Whether one task reads as overdue at the snapshot's clock.
    pub fn task_is_overdue(&self, task: &SpaceTask) -> bool {
        task_is_overdue(task, self.now)
    }
}

/// [`ForYouSnapshot`] for the current app state, evaluated at the live clock.
pub fn for_you_snapshot(state: &AppState) -> ForYouSnapshot<'_> {
    let now = for_you_now();
    let today = now.date();
    let hidden = hidden_capture_ids(state);
    let tasks = state.tasks.as_slice();
    ForYouSnapshot {
        pending: pending_tasks(tasks, &hidden),
        overdue: overdue_tasks(tasks, today, &hidden),
        todays: todays_tasks(tasks, today, &hidden),
        tomorrows: tomorrows_tasks(tasks, today, &hidden),
        future: future_tasks(tasks, today, &hidden),
        no_date: no_date_tasks(tasks, &hidden),
        upcoming: upcoming_tasks(tasks, today, &hidden),
        completed: completed_tasks(tasks, &hidden),
        now,
        today,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{AppMessage, CaptureMessage, ThemeMode, boot, boot_with_theme, update};
    use chrono::NaiveTime;

    fn now() -> NaiveDateTime {
        // Monday, 2026-12-07, 11:00:00 local.
        NaiveDateTime::new(
            NaiveDate::from_ymd_opt(2026, 12, 7).expect("valid date"),
            NaiveTime::from_hms_opt(11, 0, 0).expect("valid time"),
        )
    }

    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).expect("valid date")
    }

    fn task(id: &str, title: &str, status: TaskStatus, due_at: Option<&str>) -> SpaceTask {
        SpaceTask {
            id: id.to_owned(),
            title: title.to_owned(),
            due_label: match due_at {
                Some(_) => "stored snapshot".to_owned(),
                None => "no structured due".to_owned(),
            },
            status,
            capture_id: None,
            priority: None,
            updated_at: None,
            due_at: due_at.map(str::to_owned),
        }
    }

    fn hidden(ids: &[&str]) -> HiddenCaptureIds {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    fn ids<'a>(tasks: &[&'a SpaceTask]) -> Vec<&'a str> {
        tasks.iter().map(|task| task.id.as_str()).collect()
    }

    #[test]
    fn pending_tasks_excludes_completed_and_trashed_capture_tasks() {
        let tasks = vec![
            task(
                "t-1",
                "Open",
                TaskStatus::Upcoming,
                Some("2026-12-07T18:00:00"),
            ),
            task(
                "t-2",
                "Done",
                TaskStatus::Completed,
                Some("2026-12-07T18:00:00"),
            ),
            SpaceTask {
                capture_id: Some("cap-trash".to_owned()),
                ..task("t-3", "Trashed source", TaskStatus::Upcoming, None)
            },
            task("t-4", "Undated", TaskStatus::Overdue, None),
        ];
        let hidden = hidden(&["cap-trash"]);
        assert_eq!(ids(&pending_tasks(&tasks, &hidden)), ["t-1", "t-4"]);
        assert_eq!(pending_task_count(&tasks, &hidden), 2);
        assert_eq!(pending_task_count(&tasks, &HiddenCaptureIds::new()), 3);
    }

    #[test]
    fn buckets_partition_pending_tasks_by_structured_due_date() {
        let tasks = vec![
            task(
                "past",
                "Yesterday",
                TaskStatus::Overdue,
                Some("2026-12-06T09:00:00"),
            ),
            task(
                "today",
                "Today",
                TaskStatus::Upcoming,
                Some("2026-12-07T18:00:00"),
            ),
            task(
                "tomorrow",
                "Tomorrow",
                TaskStatus::Upcoming,
                Some("2026-12-08T09:00:00"),
            ),
            task(
                "later",
                "Next week",
                TaskStatus::Upcoming,
                Some("2026-12-11T15:00:00"),
            ),
            task("undated", "Freeform", TaskStatus::Upcoming, None),
            task(
                "done",
                "Completed",
                TaskStatus::Completed,
                Some("2026-12-05T09:00:00"),
            ),
        ];
        let empty = HiddenCaptureIds::new();
        let today = day(2026, 12, 7);
        assert_eq!(ids(&overdue_tasks(&tasks, today, &empty)), ["past"]);
        assert_eq!(ids(&todays_tasks(&tasks, today, &empty)), ["today"]);
        assert_eq!(ids(&tomorrows_tasks(&tasks, today, &empty)), ["tomorrow"]);
        assert_eq!(ids(&future_tasks(&tasks, today, &empty)), ["later"]);
        assert_eq!(ids(&no_date_tasks(&tasks, &empty)), ["undated"]);
        assert_eq!(
            ids(&upcoming_tasks(&tasks, today, &empty)),
            ["tomorrow", "later"]
        );
        assert_eq!(ids(&completed_tasks(&tasks, &empty)), ["done"]);
        // The five open buckets partition every pending task without overlap.
        assert_eq!(ids(&pending_tasks(&tasks, &empty)).len(), 5);
        assert_eq!(overdue_task_count(&tasks, today, &empty), 1);
    }

    #[test]
    fn no_date_tasks_includes_open_undated_and_excludes_completed_and_trashed() {
        let tasks = vec![
            task("none", "No due", TaskStatus::Upcoming, None),
            task(
                "freeform",
                "Unparseable due",
                TaskStatus::Upcoming,
                Some("sometime soon"),
            ),
            task(
                "dated",
                "Has due",
                TaskStatus::Upcoming,
                Some("2026-12-07T18:00:00"),
            ),
            task(
                "done-undated",
                "Completed undated",
                TaskStatus::Completed,
                None,
            ),
            SpaceTask {
                capture_id: Some("cap-trash".to_owned()),
                ..task("trashed", "Trashed source", TaskStatus::Upcoming, None)
            },
        ];
        let hidden = hidden(&["cap-trash"]);
        assert_eq!(ids(&no_date_tasks(&tasks, &hidden)), ["none", "freeform"]);
    }

    #[test]
    fn trashed_capture_tasks_leave_every_bucket() {
        let tasks = vec![
            SpaceTask {
                capture_id: Some("cap-trash".to_owned()),
                ..task(
                    "t-1",
                    "Trash source",
                    TaskStatus::Overdue,
                    Some("2026-12-06T09:00:00"),
                )
            },
            SpaceTask {
                capture_id: Some("cap-trash".to_owned()),
                ..task(
                    "t-2",
                    "Trash source done",
                    TaskStatus::Completed,
                    Some("2026-12-06T09:00:00"),
                )
            },
            task(
                "t-3",
                "Kept",
                TaskStatus::Upcoming,
                Some("2026-12-06T09:00:00"),
            ),
        ];
        let hidden = hidden(&["cap-trash"]);
        let today = day(2026, 12, 7);
        assert_eq!(ids(&overdue_tasks(&tasks, today, &hidden)), ["t-3"]);
        assert_eq!(ids(&completed_tasks(&tasks, &hidden)), [] as [&str; 0]);
        assert_eq!(pending_task_count(&tasks, &hidden), 1);
    }

    #[test]
    fn buckets_sort_earliest_due_first_and_completed_newest_first() {
        let tasks = vec![
            task(
                "late",
                "Later today",
                TaskStatus::Upcoming,
                Some("2026-12-07T20:00:00"),
            ),
            task(
                "early",
                "Early today",
                TaskStatus::Upcoming,
                Some("2026-12-07T07:30:00"),
            ),
            task(
                "far-past",
                "Older",
                TaskStatus::Overdue,
                Some("2026-12-01T09:00:00"),
            ),
            task(
                "near-past",
                "Recent past",
                TaskStatus::Overdue,
                Some("2026-12-06T09:00:00"),
            ),
            task("undated-done", "No due", TaskStatus::Completed, None),
            task(
                "done-old",
                "Completed, due earlier",
                TaskStatus::Completed,
                Some("2026-12-02T09:00:00"),
            ),
            task(
                "done-recent",
                "Completed, due later",
                TaskStatus::Completed,
                Some("2026-12-05T09:00:00"),
            ),
        ];
        let empty = HiddenCaptureIds::new();
        let today = day(2026, 12, 7);
        assert_eq!(ids(&todays_tasks(&tasks, today, &empty)), ["early", "late"]);
        assert_eq!(
            ids(&overdue_tasks(&tasks, today, &empty)),
            ["far-past", "near-past"]
        );
        assert_eq!(
            ids(&completed_tasks(&tasks, &empty)),
            ["done-recent", "done-old", "undated-done"]
        );
    }

    #[test]
    fn buckets_order_by_parsed_due_datetime_not_the_raw_string() {
        // Raw `due_at` is not an ordering: space-separated forms sort before
        // `T` forms, and RFC 3339 wires sort by characters rather than by the
        // local instant they convert to. Both buckets below therefore come out
        // in the wrong order if the rows are compared as strings.
        let tasks = vec![
            task(
                "space-form",
                "14:30 today",
                TaskStatus::Upcoming,
                Some("2026-12-07 14:30"),
            ),
            task(
                "bare-date",
                "Midnight today",
                TaskStatus::Upcoming,
                Some("2026-12-07"),
            ),
            task(
                "evening",
                "20:00 today",
                TaskStatus::Upcoming,
                Some("2026-12-07T20:00:00"),
            ),
            task(
                "tie-seconds",
                "09:00 today, full form",
                TaskStatus::Upcoming,
                Some("2026-12-07T09:00:00"),
            ),
            task(
                "tie-minutes",
                "09:00 today, short form",
                TaskStatus::Upcoming,
                Some("2026-12-07T09:00"),
            ),
            task(
                "up-space",
                "Tomorrow 07:00",
                TaskStatus::Upcoming,
                Some("2026-12-08 07:00"),
            ),
            task(
                "up-t",
                "Tomorrow 06:00",
                TaskStatus::Upcoming,
                Some("2026-12-08T06:00:00"),
            ),
            // Wire dues: `+09:00` at 20:00 is an earlier instant than
            // `-05:00` at 08:00 on the same date, whichever local zone runs.
            task(
                "wire-east",
                "Overdue, east of UTC",
                TaskStatus::Overdue,
                Some("2026-12-03T20:00:00+09:00"),
            ),
            task(
                "wire-west",
                "Overdue, west of UTC",
                TaskStatus::Overdue,
                Some("2026-12-03T08:00:00-05:00"),
            ),
            task(
                "naive-past",
                "Overdue, floating local",
                TaskStatus::Overdue,
                Some("2026-12-04T09:00:00"),
            ),
            task(
                "done-tie-t",
                "Completed, T form",
                TaskStatus::Completed,
                Some("2026-12-05T09:00"),
            ),
            task(
                "done-tie-space",
                "Completed, space form",
                TaskStatus::Completed,
                Some("2026-12-05 09:00:00"),
            ),
            task(
                "done-wire-late-clock",
                "Completed, looks late",
                TaskStatus::Completed,
                Some("2026-12-06T20:00:00+09:00"),
            ),
            task(
                "done-wire-early-clock",
                "Completed, looks early",
                TaskStatus::Completed,
                Some("2026-12-06T08:00:00-05:00"),
            ),
            task(
                "done-older",
                "Completed, older",
                TaskStatus::Completed,
                Some("2026-12-04T09:00:00"),
            ),
            task(
                "done-undated",
                "Completed, no due",
                TaskStatus::Completed,
                None,
            ),
        ];
        let empty = HiddenCaptureIds::new();
        let today = day(2026, 12, 7);

        assert_eq!(
            ids(&todays_tasks(&tasks, today, &empty)),
            [
                "bare-date",
                "tie-minutes",
                "tie-seconds",
                "space-form",
                "evening"
            ],
            "equal instants tie-break on the raw string"
        );
        assert_eq!(
            ids(&upcoming_tasks(&tasks, today, &empty)),
            ["up-t", "up-space"]
        );
        assert_eq!(
            ids(&overdue_tasks(&tasks, today, &empty)),
            ["wire-east", "wire-west", "naive-past"],
            "wire instants order by instant, not by characters"
        );
        assert_eq!(overdue_task_count(&tasks, today, &empty), 3);
        assert_eq!(
            ids(&completed_tasks(&tasks, &empty)),
            [
                "done-wire-early-clock",
                "done-wire-late-clock",
                "done-tie-t",
                "done-tie-space",
                "done-older",
                "done-undated",
            ],
            "Past is most recently due first, undated last"
        );
    }

    #[test]
    fn task_due_datetime_parses_structured_forms_only() {
        let parsed = |raw: &str| task("t", "t", TaskStatus::Upcoming, Some(raw));
        assert_eq!(
            task_due_datetime(&parsed("2026-12-07T18:00:00")),
            Some(NaiveDateTime::new(
                day(2026, 12, 7),
                NaiveTime::from_hms_opt(18, 0, 0).unwrap()
            ))
        );
        // A bare date lands on midnight, exactly like mobile `taskDueDate`.
        assert_eq!(
            task_due_datetime(&parsed("2026-12-07")).map(|due| due.date()),
            Some(day(2026, 12, 7))
        );
        // RFC 3339 wires convert to the local wall clock through `parse_local_iso`.
        assert_eq!(
            task_due_datetime(&parsed("2026-12-07T11:10:11Z")),
            parse_local_iso("2026-12-07T11:10:11Z")
        );
        assert_eq!(task_due_datetime(&parsed("sometime soon")), None);
        assert_eq!(
            task_due_datetime(&task("t", "t", TaskStatus::Upcoming, None)),
            None
        );
    }

    #[test]
    fn task_due_label_derives_live_and_falls_back_to_the_stored_label() {
        let due_today = task(
            "t-1",
            "Today",
            TaskStatus::Upcoming,
            Some("2026-12-07T18:00:00"),
        );
        assert_eq!(task_due_label(&due_today, now()), "Today 18:00");
        // A stale "Tomorrow" snapshot stops showing once the day rolls over.
        let stale = SpaceTask {
            due_label: "Tomorrow 09:00".to_owned(),
            ..due_today.clone()
        };
        assert_eq!(task_due_label(&stale, now()), "Today 18:00");
        assert_eq!(
            task_due_label(&stale, now() - Duration::days(1)),
            "Tomorrow 18:00"
        );
        let freeform = task("t-2", "Freeform", TaskStatus::Upcoming, None);
        assert_eq!(task_due_label(&freeform, now()), "no structured due");
    }

    #[test]
    fn task_is_overdue_uses_status_then_structured_due_time() {
        let past = task(
            "t-1",
            "Past",
            TaskStatus::Upcoming,
            Some("2026-12-07T10:59:59"),
        );
        assert!(task_is_overdue(&past, now()));
        let ahead = task(
            "t-2",
            "Ahead",
            TaskStatus::Upcoming,
            Some("2026-12-07T11:00:01"),
        );
        assert!(!task_is_overdue(&ahead, now()));
        let flagged = task(
            "t-3",
            "Flagged",
            TaskStatus::Overdue,
            Some("2026-12-11T09:00:00"),
        );
        assert!(task_is_overdue(&flagged, now()));
        let undated = task("t-4", "Undated", TaskStatus::Upcoming, None);
        assert!(!task_is_overdue(&undated, now()));
    }

    #[test]
    fn bucket_copy_matches_the_mobile_screen() {
        assert_eq!(
            ForYouBucket::PILLS
                .iter()
                .map(|bucket| bucket.pill_label())
                .collect::<Vec<_>>(),
            ["Overdue", "Today", "Tomorrow", "Future", "No date", "Past"]
        );
        assert_eq!(
            ForYouBucket::PILLS
                .iter()
                .map(|bucket| bucket.section_title())
                .collect::<Vec<_>>(),
            [
                "OVERDUE TASKS",
                "TODAY'S TASKS",
                "TOMORROW'S TASKS",
                "FUTURE TASKS",
                "NO DATE",
                "PAST TASKS"
            ]
        );
        assert_eq!(
            ForYouBucket::PILLS
                .iter()
                .map(|bucket| bucket.empty_title())
                .collect::<Vec<_>>(),
            [
                "Nothing overdue",
                "Nothing due today",
                "Nothing due tomorrow",
                "Nothing coming up",
                "Nothing undated",
                "Nothing completed yet"
            ]
        );
        assert_eq!(
            ForYouBucket::PILLS
                .iter()
                .map(|bucket| bucket.empty_body())
                .collect::<Vec<_>>(),
            [
                "Overdue tasks will appear here.",
                "Tasks due today will appear here.",
                "Tasks due tomorrow will appear here.",
                "Tasks due after tomorrow will appear here.",
                "Tasks without a due date will appear here.",
                "Completed tasks will appear here."
            ]
        );
    }

    #[test]
    fn toggle_for_you_bucket_selects_a_bucket_and_re_tapping_clears_it() {
        let mut state = boot();
        assert_eq!(state.for_you_bucket, None);
        update(
            &mut state,
            AppMessage::ToggleForYouBucket(ForYouBucket::Today),
        );
        assert_eq!(state.for_you_bucket, Some(ForYouBucket::Today));
        update(
            &mut state,
            AppMessage::ToggleForYouBucket(ForYouBucket::Past),
        );
        assert_eq!(state.for_you_bucket, Some(ForYouBucket::Past));
        update(
            &mut state,
            AppMessage::ToggleForYouBucket(ForYouBucket::Past),
        );
        assert_eq!(state.for_you_bucket, None);
    }

    #[test]
    fn for_you_snapshot_uses_the_live_clock_and_hides_trashed_tasks() {
        let mut state = boot_with_theme(ThemeMode::Light);
        state.tasks = vec![
            task(
                "t-1",
                "Due today",
                TaskStatus::Upcoming,
                Some("2026-12-07T18:00:00"),
            ),
            task("t-2", "Undated", TaskStatus::Upcoming, None),
        ];
        let snapshot = for_you_snapshot(&state);
        assert_eq!(snapshot.today, snapshot.now.date());
        assert_eq!(ids(&snapshot.pending), ["t-1", "t-2"]);
        assert_eq!(snapshot.bucket_count(ForYouBucket::Today), 0);
        assert_eq!(snapshot.bucket_count(ForYouBucket::NoDate), 1);
        assert_eq!(snapshot.bucket_tasks(ForYouBucket::Past).len(), 0);

        // A capture moved to the Trash takes its tasks out of every bucket.
        state.tasks.push(SpaceTask {
            capture_id: Some("cap-shot-1".to_owned()),
            ..task(
                "t-3",
                "Trashed source",
                TaskStatus::Completed,
                Some("2026-12-07T18:00:00"),
            )
        });
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::TrashCapture("cap-shot-1".to_owned())),
        );
        let snapshot = for_you_snapshot(&state);
        assert_eq!(ids(&snapshot.pending), ["t-1", "t-2"]);
        assert_eq!(snapshot.bucket_count(ForYouBucket::Past), 0);
        assert_eq!(hidden_capture_ids(&state).len(), 1);
    }
}
