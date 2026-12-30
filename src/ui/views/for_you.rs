//! For-you workspace: the 1:1 desktop mirror of mobile `ForYouScreen.kt`.
//!
//! Pinned filter pills (Overdue / Today / Tomorrow / Future / No date / Past)
//! with superscript bucket counts sit above a scrollable body that opens with
//! the pending-task hero, then the pending tasks partitioned by structured due
//! date — OVERDUE (yesterday and earlier) only when present, TODAY'S TASKS
//! always with its empty state as the home anchor, UPCOMING (tomorrow and
//! later) only when present, and NO DATE (undated or freeform dues) only
//! when present. A selected pill shows just that bucket's section with its
//! own empty state.
//!
//! There is deliberately no in-app capture here, and no schedule, flat task
//! dump, or recent-captures list: capturing happens through the
//! shortcut/hotkey surfaces. Every label comes from [`crate::app`] state and
//! derivations — the view names no timestamp type and no sample copy.

use chrono::{Datelike, NaiveDate, NaiveDateTime};
use iced::widget::scrollable::{Direction as ScrollDirection, Scrollbar};
use iced::widget::{Row, button, column, container, scrollable, text};
use iced::{Alignment, Element, Length, Padding};

use crate::app::{
    AppMessage, AppState, CaptureMessage, ForYouBucket, ForYouSnapshot, IconPack, SpaceTask,
    TaskStatus, ThemeMode,
};
use crate::ui::components::adw;
use crate::ui::components::controls::{checkbox_glyph_animated_pack, clickable_pill_with_count};
use crate::ui::components::surfaces::{filter_rail_scroll_edges, horizontal_edge_faded_rail};
use crate::ui::icons::PicaPose;
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};

use super::{CONTENT_MAX_WIDTH, owned_row};

/// Heading of the combined tomorrow-and-later section in the unfiltered home
/// (mobile `ForYouScreen`): the Tomorrow/Future pill buckets split it.
const UPCOMING_SECTION_TITLE: &str = "UPCOMING TASKS";

/// Fallback title for a task row whose title is blank (mobile `DueTaskRow`).
const UNTITLED_TASK_LABEL: &str = "(untitled task)";

/// Reformat ISO/raw date stamps and full weekday names into concise human
/// labels (`"Dec 23 13:52"`, `"Thu 09:00"`, `"Today 17:00"`, `"Tomorrow 09:30"`).
/// Shared across For You and Library so timestamps read consistently.
pub(super) fn humanize_date_label(raw: &str) -> String {
    let trimmed = raw.trim();
    for fmt in [
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return format!("{} {} {}", dt.format("%b"), dt.day(), dt.format("%H:%M"));
        }
    }
    if let Ok(date) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        return format!("{} {}", date.format("%b"), date.day());
    }
    for (full, short) in [
        ("Monday ", "Mon "),
        ("Tuesday ", "Tue "),
        ("Wednesday ", "Wed "),
        ("Thursday ", "Thu "),
        ("Friday ", "Fri "),
        ("Saturday ", "Sat "),
        ("Sunday ", "Sun "),
    ] {
        if let Some(rest) = trimmed.strip_prefix(full) {
            return format!("{short}{rest}");
        }
    }
    trimmed.to_owned()
}

/// The For-you workspace. Settled-form delegation of
/// [`for_you_with_motion`] — checkbox endpoints render exactly as before.
pub fn for_you(state: &AppState) -> Element<'static, AppMessage> {
    for_you_with_motion(state, &MotionState::from_state(state))
}

/// The For-you workspace with spring-animated task checkboxes: every check
/// mark draws in along `MotionState::task_check_progress(task.id)`, so
/// toggling a task fades/fills instead of popping.
pub fn for_you_with_motion(state: &AppState, motion: &MotionState) -> Element<'static, AppMessage> {
    for_you_with_mascot(state, motion, 0)
}

/// The For-you workspace with spring-animated task checkboxes and an explicit
/// Pica mascot animation frame (`0..=2`).
pub fn for_you_with_mascot(
    state: &AppState,
    motion: &MotionState,
    mascot_frame: u8,
) -> Element<'static, AppMessage> {
    let mode = state.theme;
    let icon_pack = state.icon_pack;
    let snapshot = crate::app::for_you_snapshot(state);

    let mut sections: Vec<Element<'static, AppMessage>> = Vec::new();
    sections.push(pending_tasks_hero(mode, &snapshot));
    match state.for_you_bucket {
        // The full partitioned home: overdue and upcoming ride along only
        // when they actually have tasks; Today is the always-present anchor.
        None => {
            if !snapshot.overdue.is_empty() {
                sections.push(due_tasks_section(
                    mode,
                    icon_pack,
                    motion,
                    mascot_frame,
                    &snapshot,
                    ForYouBucket::Overdue.section_title(),
                    &snapshot.overdue,
                    None,
                ));
            }
            sections.push(due_tasks_section(
                mode,
                icon_pack,
                motion,
                mascot_frame,
                &snapshot,
                ForYouBucket::Today.section_title(),
                &snapshot.todays,
                Some((
                    ForYouBucket::Today.empty_title(),
                    ForYouBucket::Today.empty_body(),
                )),
            ));
            if !snapshot.upcoming.is_empty() {
                sections.push(due_tasks_section(
                    mode,
                    icon_pack,
                    motion,
                    mascot_frame,
                    &snapshot,
                    UPCOMING_SECTION_TITLE,
                    &snapshot.upcoming,
                    None,
                ));
            }
            if !snapshot.no_date.is_empty() {
                sections.push(due_tasks_section(
                    mode,
                    icon_pack,
                    motion,
                    mascot_frame,
                    &snapshot,
                    ForYouBucket::NoDate.section_title(),
                    &snapshot.no_date,
                    None,
                ));
            }
        }
        // One bucket at a time: the selected filter's section, with its own
        // empty state.
        Some(bucket) => {
            sections.push(due_tasks_section(
                mode,
                icon_pack,
                motion,
                mascot_frame,
                &snapshot,
                bucket.section_title(),
                snapshot.bucket_tasks(bucket),
                Some((bucket.empty_title(), bucket.empty_body())),
            ));
        }
    }

    let pinned_pills = container(
        container(filter_pills(mode, state, &snapshot))
            .width(Length::Fill)
            .max_width(CONTENT_MAX_WIDTH),
    )
    .width(Length::Fill)
    .align_x(Alignment::Center)
    .padding(Padding {
        top: spacing::SM,
        right: spacing::LG,
        bottom: 0.0,
        left: spacing::LG,
    });

    column![
        adw::header_bar(mode, "For you", None, None),
        pinned_pills,
        adw::clamp_scroll(
            mode,
            CONTENT_MAX_WIDTH,
            column(sections).spacing(spacing::LG)
        ),
    ]
    .spacing(0.0)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// The pinned filter-pill row (mobile collapsing section + horizontal scroll):
/// six compact pills, each carrying its bucket count as a raised superscript,
/// scrolling sideways instead of wrapping. Re-tapping the selected pill clears
/// back to the full home — [`AppMessage::ToggleForYouBucket`] owns that rule.
fn filter_pills(
    mode: ThemeMode,
    state: &AppState,
    snapshot: &ForYouSnapshot<'_>,
) -> Element<'static, AppMessage> {
    let pills = Row::with_children(
        ForYouBucket::PILLS
            .iter()
            .map(|bucket| {
                clickable_pill_with_count(
                    mode,
                    bucket.pill_label().to_owned(),
                    snapshot.bucket_count(*bucket),
                    state.for_you_bucket == Some(*bucket),
                    AppMessage::ToggleForYouBucket(*bucket),
                )
            })
            .collect::<Vec<Element<AppMessage>>>(),
    )
    .align_y(Alignment::Center)
    .spacing(spacing::SM);
    let pills_row = container(pills).padding(Padding::ZERO.bottom(spacing::SM));
    let rail = scrollable(pills_row)
        .direction(ScrollDirection::Horizontal(
            Scrollbar::new().width(3).scroller_width(3).spacing(0),
        ))
        .width(Length::Fill)
        .height(Length::Shrink)
        .style(styles::scrollable_style(mode))
        .on_scroll(|viewport| {
            let bounds = viewport.bounds();
            let content = viewport.content_bounds();
            let relative = viewport.relative_offset();
            let (can_scroll_left, can_scroll_right) =
                filter_rail_scroll_edges(bounds.width, content.width, relative.x);
            AppMessage::SetForYouFilterScrollEdges {
                can_scroll_left,
                can_scroll_right,
            }
        });
    horizontal_edge_faded_rail(
        mode,
        rail,
        state.for_you_can_scroll_left,
        state.for_you_can_scroll_right,
    )
}

/// The pending-task hero (mobile `PendingTasksHero`): deliberately no section
/// label above it — the count line says it once. A big mono count beside the
/// pluralised label, `{n} overdue` in the error ink while anything is overdue,
/// and "Nothing open right now." when nothing is open at all.
fn pending_tasks_hero(
    mode: ThemeMode,
    snapshot: &ForYouSnapshot<'_>,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let count = snapshot.pending.len();
    let overdue = snapshot.overdue.len();

    let mut detail = column![
        text(if count == 1 {
            "pending task"
        } else {
            "pending tasks"
        })
        .font(UI_FONT_SEMIBOLD)
        .size(typography::MD)
        .color(parse_hex(tokens.text_primary))
        .width(Length::Fill)
    ]
    .spacing(spacing::XS);
    if overdue > 0 {
        detail = detail.push(
            text(format!("{overdue} overdue"))
                .font(MONO_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.error))
                .width(Length::Fill),
        );
    } else if count == 0 {
        detail = detail.push(
            text("Nothing open right now.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        );
    }

    container(
        owned_row(vec![
            text(count.to_string())
                .font(MONO_FONT)
                .size(typography::DISPLAY)
                .color(parse_hex(tokens.text_display))
                .into(),
            container(detail).width(Length::Fill).into(),
        ])
        .spacing(spacing::MD),
    )
    .padding([spacing::MD, spacing::LG])
    .width(Length::Fill)
    .style(styles::boxed_list_style(mode))
    .into()
}

/// One due-date section using `adw::preferences_group` + `adw::boxed_list`
/// so headings sit outside above crisp `12px`-radius cards with edge-to-edge
/// `1px` dividers. Empty sections show `adw::status_page`.
#[allow(clippy::too_many_arguments)]
fn due_tasks_section(
    mode: ThemeMode,
    icon_pack: IconPack,
    motion: &MotionState,
    mascot_frame: u8,
    snapshot: &ForYouSnapshot<'_>,
    title: &'static str,
    tasks: &[&SpaceTask],
    empty: Option<(&'static str, &'static str)>,
) -> Element<'static, AppMessage> {
    if tasks.is_empty() {
        return match empty {
            Some((empty_title, empty_body)) => adw::preferences_group(
                mode,
                title,
                None,
                None,
                vec![adw::status_page(
                    mode,
                    PicaPose::ForYou,
                    mascot_frame,
                    empty_title,
                    empty_body,
                    None,
                )],
            ),
            None => adw::preferences_group(mode, title, None, None, Vec::new()),
        };
    }

    let rows: Vec<Element<'static, AppMessage>> = tasks
        .iter()
        .map(|task| due_task_row(mode, icon_pack, motion, snapshot, task))
        .collect();

    adw::preferences_group(mode, title, None, None, rows)
}

/// Whether one row's due label takes the red error ink: overdue at the
/// snapshot's clock *and* not completed (mobile `DueTaskRow`) — a Past row is
/// never red, however long past its due time it is.
fn due_label_is_red(completed: bool, snapshot: &ForYouSnapshot<'_>, task: &SpaceTask) -> bool {
    !completed && snapshot.task_is_overdue(task)
}

/// One task row (mobile `DueTaskRow`): the checkbox toggles completion, the
/// title taps through to its source capture when the task has one, and the due
/// label is derived live from the structured `due_at` — never the
/// extraction-time snapshot — formatted concisely and red only while genuinely
/// overdue and open.
fn due_task_row(
    mode: ThemeMode,
    icon_pack: IconPack,
    motion: &MotionState,
    snapshot: &ForYouSnapshot<'_>,
    task: &SpaceTask,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let completed = task.status == TaskStatus::Completed;
    let overdue = due_label_is_red(completed, snapshot, task);

    let checkbox: Element<'static, AppMessage> = button(checkbox_glyph_animated_pack(
        mode,
        icon_pack,
        motion.task_check_progress(&task.id),
    ))
    .padding([spacing::SM, spacing::SM])
    .style(styles::transparent_button_style())
    .on_press(AppMessage::Capture(CaptureMessage::ToggleTaskComplete(
        task.id.clone(),
    )))
    .into();

    let title = if task.title.trim().is_empty() {
        UNTITLED_TASK_LABEL.to_owned()
    } else {
        task.title.clone()
    };
    let title_region: Element<'static, AppMessage> = button(
        text(title)
            .font(UI_FONT)
            .size(typography::BODY)
            .color(parse_hex(if completed {
                tokens.text_secondary
            } else {
                tokens.text_primary
            }))
            .width(Length::Fill),
    )
    .padding([spacing::XS, spacing::XS])
    .style(styles::transparent_button_style())
    .on_press_maybe(
        task.capture_id
            .clone()
            .map(|id| AppMessage::Capture(CaptureMessage::SelectCapture(id))),
    )
    .into();

    let due_label: Element<'static, AppMessage> =
        text(humanize_date_label(&snapshot.task_due_label(task)))
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(if overdue {
                tokens.error
            } else {
                tokens.text_secondary
            }))
            .into();

    // Flat boxed-list row: completion belongs to the checkbox and opening to
    // the title, matching mobile `DueTaskRow`.
    container(
        owned_row(vec![
            checkbox,
            container(title_region).width(Length::Fill).into(),
            due_label,
        ])
        .spacing(spacing::SM),
    )
    .padding([spacing::XS, adw::ROW_PAD_X])
    .width(Length::Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{boot_with_theme, for_you_snapshot, update};

    // Clock-free fixtures: a due stamp far enough in the past that the live
    // clock can never catch it, and one far enough ahead that it can never
    // fall behind — so overdue behaviour stays deterministic while the view
    // never names a timestamp type.
    const PAST_DUE: &str = "2020-01-01T09:00:00";
    const FUTURE_DUE: &str = "2099-01-01T09:00:00";

    fn fixture_task(
        id: &str,
        title: &str,
        status: TaskStatus,
        due_at: Option<&str>,
        capture_id: Option<&str>,
    ) -> SpaceTask {
        SpaceTask {
            id: id.to_owned(),
            title: title.to_owned(),
            // An extraction-time snapshot the live derivation must override.
            due_label: "Tomorrow 09:00".to_owned(),
            status,
            capture_id: capture_id.map(str::to_owned),
            priority: None,
            updated_at: None,
            due_at: due_at.map(str::to_owned),
        }
    }

    fn fixture_state(mode: ThemeMode, tasks: Vec<SpaceTask>) -> AppState {
        let mut state = boot_with_theme(mode);
        state.tasks = tasks;
        state
    }

    fn bucket_ids<'a>(snapshot: &ForYouSnapshot<'a>, bucket: ForYouBucket) -> Vec<&'a str> {
        snapshot
            .bucket_tasks(bucket)
            .iter()
            .map(|task| task.id.as_str())
            .collect()
    }

    fn task_of<'a>(snapshot: &ForYouSnapshot<'a>, id: &str) -> &'a SpaceTask {
        snapshot
            .pending
            .iter()
            .chain(snapshot.completed.iter())
            .find(|task| task.id == id)
            .copied()
            .unwrap_or_else(|| panic!("fixture task {id} is in a bucket"))
    }

    #[test]
    fn for_you_constructs_for_both_themes_and_states() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let state = boot_with_theme(mode);
            let _element: Element<'static, AppMessage> = for_you(&state);
            let mut toggled = boot_with_theme(mode);
            let task_id = toggled.tasks[0].id.clone();
            update(
                &mut toggled,
                AppMessage::Capture(CaptureMessage::ToggleTaskComplete(task_id)),
            );
            update(
                &mut toggled,
                AppMessage::Capture(CaptureMessage::SelectCapture(
                    "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
                )),
            );
            let _element: Element<'static, AppMessage> = for_you(&toggled);
        }
    }

    #[test]
    fn every_filter_pill_selects_its_bucket_and_re_tapping_clears() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut state = boot_with_theme(mode);
            for bucket in ForYouBucket::PILLS {
                assert_eq!(state.for_you_bucket, None, "each pill starts unselected");
                update(&mut state, AppMessage::ToggleForYouBucket(bucket));
                assert_eq!(state.for_you_bucket, Some(bucket));
                let _element: Element<'static, AppMessage> = for_you(&state);
                update(&mut state, AppMessage::ToggleForYouBucket(bucket));
                assert_eq!(state.for_you_bucket, None, "re-tapping clears the filter");
                let _element: Element<'static, AppMessage> = for_you(&state);
            }
        }
    }

    #[test]
    fn pill_counts_track_the_six_bucket_partitions() {
        let state = fixture_state(
            ThemeMode::Dark,
            vec![
                fixture_task("past", "Overdue", TaskStatus::Overdue, Some(PAST_DUE), None),
                fixture_task(
                    "future",
                    "Coming up",
                    TaskStatus::Upcoming,
                    Some(FUTURE_DUE),
                    None,
                ),
                fixture_task(
                    "done",
                    "Finished",
                    TaskStatus::Completed,
                    Some(PAST_DUE),
                    None,
                ),
                fixture_task(
                    "undated",
                    "No structured due",
                    TaskStatus::Upcoming,
                    None,
                    None,
                ),
            ],
        );
        let snapshot = for_you_snapshot(&state);
        assert_eq!(snapshot.bucket_count(ForYouBucket::Overdue), 1);
        assert_eq!(snapshot.bucket_count(ForYouBucket::Today), 0);
        assert_eq!(snapshot.bucket_count(ForYouBucket::Tomorrow), 0);
        assert_eq!(snapshot.bucket_count(ForYouBucket::Future), 1);
        assert_eq!(snapshot.bucket_count(ForYouBucket::NoDate), 1);
        assert_eq!(bucket_ids(&snapshot, ForYouBucket::NoDate), ["undated"]);
        assert_eq!(snapshot.bucket_count(ForYouBucket::Past), 1);
        // The five open buckets partition all pending tasks.
        assert_eq!(snapshot.pending.len(), 3);

        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut filtered = state.clone();
            filtered.theme = mode;
            for bucket in ForYouBucket::PILLS {
                update(&mut filtered, AppMessage::ToggleForYouBucket(bucket));
                let _element: Element<'static, AppMessage> = for_you(&filtered);
            }
        }
    }

    #[test]
    fn past_bucket_lists_completed_tasks_newest_due_first() {
        let mut state = fixture_state(
            ThemeMode::Dark,
            vec![
                fixture_task(
                    "older",
                    "Older",
                    TaskStatus::Completed,
                    Some(PAST_DUE),
                    None,
                ),
                fixture_task(
                    "newer",
                    "Newer",
                    TaskStatus::Completed,
                    Some(FUTURE_DUE),
                    None,
                ),
                fixture_task("undated-done", "No due", TaskStatus::Completed, None, None),
                fixture_task(
                    "open",
                    "Still open",
                    TaskStatus::Upcoming,
                    Some(PAST_DUE),
                    None,
                ),
            ],
        );
        let snapshot = for_you_snapshot(&state);
        assert_eq!(
            bucket_ids(&snapshot, ForYouBucket::Past),
            ["newer", "older", "undated-done"]
        );
        assert_eq!(snapshot.bucket_count(ForYouBucket::Overdue), 1);
        update(
            &mut state,
            AppMessage::ToggleForYouBucket(ForYouBucket::Past),
        );
        assert_eq!(state.for_you_bucket, Some(ForYouBucket::Past));
        let _element: Element<'static, AppMessage> = for_you(&state);
    }

    #[test]
    fn hero_counts_open_tasks_and_the_cleared_workspace_shows_its_zero_copy() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        let snapshot = for_you_snapshot(&state);
        assert!(
            !snapshot.pending.is_empty(),
            "the sample workspace opens with pending tasks"
        );
        assert_eq!(
            snapshot.pending.len(),
            state
                .tasks
                .iter()
                .filter(|task| task.status != TaskStatus::Completed)
                .count()
        );
        assert!(snapshot.overdue.is_empty());
        let _element: Element<'static, AppMessage> = for_you(&state);

        update(&mut state, AppMessage::RequestClearWorkspace);
        update(&mut state, AppMessage::ConfirmClearWorkspace);
        let empty = for_you_snapshot(&state);
        assert!(empty.pending.is_empty());
        assert!(empty.overdue.is_empty());
        let _element: Element<'static, AppMessage> = for_you(&state);
    }

    #[test]
    fn trashed_captures_leave_the_hero_and_every_bucket() {
        let mut state = boot_with_theme(ThemeMode::Light);
        let before_pending = for_you_snapshot(&state).pending.len();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::TrashCapture("cap-shot-1".to_owned())),
        );
        let after = for_you_snapshot(&state);
        assert!(
            after.pending.len() < before_pending,
            "hiding a captured task drops it from the hero count"
        );
        assert!(
            after
                .pending
                .iter()
                .all(|task| task.capture_id.as_deref() != Some("cap-shot-1")),
            "no hidden-capture task survives in any bucket"
        );
        assert!(
            after
                .completed
                .iter()
                .all(|task| task.capture_id.as_deref() != Some("cap-shot-1")),
            "the Past bucket hides them too"
        );
        let _element: Element<'static, AppMessage> = for_you(&state);
    }

    #[test]
    fn row_labels_are_derived_live_from_due_at_not_the_stored_snapshot() {
        let state = fixture_state(
            ThemeMode::Dark,
            vec![fixture_task(
                "live",
                "Structured due",
                TaskStatus::Upcoming,
                Some(PAST_DUE),
                Some("0192f1a2-3b4c-4d5e-8f90-1234567890ab"),
            )],
        );
        let snapshot = for_you_snapshot(&state);
        let task = task_of(&snapshot, "live");
        // The stored snapshot still claims "Tomorrow 09:00"; the live
        // derivation stamps the real due date instead.
        assert_eq!(snapshot.task_due_label(task), "2020-01-01 09:00");
        assert_ne!(snapshot.task_due_label(task), task.due_label);
        let _element: Element<'static, AppMessage> = for_you(&state);
    }

    #[test]
    fn only_open_overdue_rows_take_the_error_ink() {
        let state = fixture_state(
            ThemeMode::Dark,
            vec![
                fixture_task(
                    "late-open",
                    "Past due, still open",
                    TaskStatus::Upcoming,
                    Some(PAST_DUE),
                    None,
                ),
                fixture_task(
                    "late-done",
                    "Past due, completed",
                    TaskStatus::Completed,
                    Some(PAST_DUE),
                    None,
                ),
                fixture_task(
                    "ahead",
                    "Due far ahead",
                    TaskStatus::Upcoming,
                    Some(FUTURE_DUE),
                    None,
                ),
                fixture_task(
                    "undated",
                    "No structured due",
                    TaskStatus::Upcoming,
                    None,
                    None,
                ),
            ],
        );
        let snapshot = for_you_snapshot(&state);
        assert!(due_label_is_red(
            false,
            &snapshot,
            task_of(&snapshot, "late-open")
        ));
        assert!(
            !due_label_is_red(true, &snapshot, task_of(&snapshot, "late-done")),
            "a Past row never renders red"
        );
        assert!(!due_label_is_red(
            false,
            &snapshot,
            task_of(&snapshot, "ahead")
        ));
        assert!(
            !due_label_is_red(false, &snapshot, task_of(&snapshot, "undated")),
            "freeform dues are never overdue"
        );
        let _element: Element<'static, AppMessage> = for_you(&state);
    }

    #[test]
    fn untitled_task_rows_fall_back_to_the_placeholder_title() {
        assert_eq!(UNTITLED_TASK_LABEL, "(untitled task)");
        let mut state = fixture_state(
            ThemeMode::Dark,
            vec![
                fixture_task(
                    "blank",
                    "",
                    TaskStatus::Upcoming,
                    Some(PAST_DUE),
                    Some("0192f1a2-3b4c-4d5e-8f90-1234567890ab"),
                ),
                fixture_task("spaces", "   ", TaskStatus::Completed, Some(PAST_DUE), None),
            ],
        );
        let snapshot = for_you_snapshot(&state);
        assert_eq!(
            snapshot.bucket_count(ForYouBucket::Overdue),
            1,
            "the blank-titled open task is still a row"
        );
        assert_eq!(snapshot.bucket_count(ForYouBucket::Past), 1);
        let _element: Element<'static, AppMessage> = for_you(&state);
        update(
            &mut state,
            AppMessage::ToggleForYouBucket(ForYouBucket::Past),
        );
        let _element: Element<'static, AppMessage> = for_you(&state);
    }

    #[test]
    fn for_you_checkboxes_animate_along_task_springs() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut state = boot_with_theme(mode);
            let mut motion = MotionState::from_state(&state);
            let task_id = state.tasks[0].id.clone();

            // Mid-draw-in: the check spring is animating, tree still builds.
            update(
                &mut state,
                AppMessage::Capture(CaptureMessage::ToggleTaskComplete(task_id.clone())),
            );
            motion.sync_targets(&state);
            motion.tick_dt(1.0 / 60.0);
            assert!(motion.task_check_progress(&task_id) > 0.0);
            assert!(
                motion.task_check_progress(&task_id) < 1.0,
                "must be mid-draw-in, not snapped"
            );
            let _ = for_you_with_motion(&state, &motion);

            // Settled endpoint renders the full check.
            for _ in 0..600 {
                motion.tick_dt(1.0 / 60.0);
            }
            assert_eq!(motion.task_check_progress(&task_id), 1.0);
            let _ = for_you_with_motion(&state, &motion);
        }
    }

    #[test]
    fn for_you_renders_calm_empty_states_after_workspace_clear() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut state = boot_with_theme(mode);
            update(&mut state, AppMessage::RequestClearWorkspace);
            update(&mut state, AppMessage::ConfirmClearWorkspace);
            assert!(state.events.is_empty() && state.tasks.is_empty() && state.captures.is_empty());
            let _element: Element<'static, AppMessage> = for_you(&state);
            for bucket in ForYouBucket::PILLS {
                update(&mut state, AppMessage::ToggleForYouBucket(bucket));
                let _element: Element<'static, AppMessage> = for_you(&state);
            }
            let motion = MotionState::from_state(&state);
            for frame in 0..=2 {
                let _element: Element<'static, AppMessage> =
                    for_you_with_mascot(&state, &motion, frame);
            }
        }
    }

    #[test]
    fn humanize_date_label_formats_dates_and_weekdays() {
        assert_eq!(humanize_date_label("2026-12-23 13:52"), "Dec 23 13:52");
        assert_eq!(humanize_date_label("2026-12-23T13:52:00"), "Dec 23 13:52");
        assert_eq!(humanize_date_label("2020-01-01 09:00"), "Jan 1 09:00");
        assert_eq!(humanize_date_label("2026-12-05"), "Dec 5");
        assert_eq!(humanize_date_label("Thursday 09:00"), "Thu 09:00");
        assert_eq!(humanize_date_label("Monday 11:30"), "Mon 11:30");
        assert_eq!(humanize_date_label("Today 17:00"), "Today 17:00");
        assert_eq!(humanize_date_label("Tomorrow 09:30"), "Tomorrow 09:30");
        assert_eq!(humanize_date_label("Yesterday 15:00"), "Yesterday 15:00");
        assert_eq!(humanize_date_label("just now"), "just now");
    }

    #[test]
    fn for_you_filter_scroll_edges_state_drives_edge_fades() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        assert!(!state.for_you_can_scroll_left && !state.for_you_can_scroll_right);
        update(
            &mut state,
            AppMessage::SetForYouFilterScrollEdges {
                can_scroll_left: false,
                can_scroll_right: true,
            },
        );
        assert!(!state.for_you_can_scroll_left);
        assert!(state.for_you_can_scroll_right);
        let _: Element<'static, AppMessage> = for_you(&state);
        update(
            &mut state,
            AppMessage::SetForYouFilterScrollEdges {
                can_scroll_left: true,
                can_scroll_right: false,
            },
        );
        let _: Element<'static, AppMessage> = for_you(&state);
    }
}
