//! Task due-reminder helpers (mobile ADR-0099 / ADR-0010 parity).
//!
//! Extracted from `src/app/mod.rs` in Wave 3 Slice D7 (pure move, no
//! behavior change).

use chrono::{Duration, NaiveDateTime};

use super::queries::task_hidden_by_trash;
use super::{AppState, TaskStatus};
use crate::services::{format_relative_label, parse_local_iso};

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
