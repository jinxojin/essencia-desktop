//! For-you view: open-task hero, today's schedule, task checklist derived
//! from captures, and the most recent captures. No dev load-state controls.

use iced::widget::{Row, column, text};
use iced::{Alignment, Element, Length};

use crate::app::{AppMessage, AppState, ScheduleEntry, TaskStatus};
use crate::ui::components::controls::{ButtonVariant, checkbox_glyph_animated, icon_button};
use crate::ui::components::feedback::empty_state;
use crate::ui::components::surfaces::{divider_subtle, surface_panel, surface_raised_panel};
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};

use super::{
    capture_card, clipboard_banner, list_row_button, owned_row, scroll_body, section_label,
};

/// Task deletion is a local-store operation: hidden while Essential MCP is
/// connected, where the app layer rejects `AppMessage::DeleteTask` anyway.
fn allows_task_delete(state: &AppState) -> bool {
    !state.sync_status.connected
}

/// The schedule delete message for one row: only captured event rows carry
/// an `event_id`, and the affordance is local-store-only like task deletion.
fn schedule_delete_message(state: &AppState, entry: &ScheduleEntry) -> Option<AppMessage> {
    if allows_task_delete(state) {
        entry.event_id.clone().map(AppMessage::DeleteEvent)
    } else {
        None
    }
}

/// The For-you workspace body. Settled-form delegation of
/// [`for_you_with_motion`] — checkbox endpoints render exactly as before.
pub fn for_you(state: &AppState) -> Element<'static, AppMessage> {
    for_you_with_motion(state, &MotionState::from_state(state))
}

/// The For-you workspace with spring-animated task checkboxes: every check
/// mark draws in along `MotionState::task_check_progress(task.id)`, so
/// toggling a task fades/fills instead of popping.
pub fn for_you_with_motion(state: &AppState, motion: &MotionState) -> Element<'static, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let can_delete_tasks = allows_task_delete(state);

    let open_tasks = crate::app::open_task_count(state);
    let hero = surface_raised_panel(
        mode,
        column![
            section_label(mode, "FOR YOU"),
            text(if open_tasks == 0 {
                "Nothing open right now.".to_owned()
            } else {
                format!(
                    "You have {open_tasks} open task{}.",
                    if open_tasks == 1 { "" } else { "s" }
                )
            })
            .font(UI_FONT_SEMIBOLD)
            .size(typography::XL)
            .color(parse_hex(tokens.text_display))
            .width(Length::Fill),
            text(format!(
                "{} capture{} in this local space.",
                state.captures.len(),
                if state.captures.len() == 1 { "" } else { "s" },
            ))
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    let schedule_entries = crate::app::todays_schedule_for_state(state);
    let mut schedule_children: Vec<Element<AppMessage>> =
        vec![section_label(mode, "TODAY'S SCHEDULE")];
    if schedule_entries.is_empty() {
        schedule_children.push(empty_state(
            mode,
            "Nothing scheduled today",
            "Events you capture will line up here in time order.",
        ));
    } else {
        schedule_children.extend(schedule_entries.iter().enumerate().map(|(index, entry)| {
            // Same `list_row_button` geometry as the Tasks checklist rows
            // (COMPONENTS DataRow spec): identical horizontal padding.
            let row = list_row_button(
                mode,
                false,
                Row::with_children(vec![
                    text(entry.time.clone())
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted))
                        .width(Length::Fixed(116.0))
                        .into(),
                    text(entry.title.clone())
                        .font(UI_FONT)
                        .size(typography::BODY)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill)
                        .into(),
                    text(entry.label.clone())
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted))
                        .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::MD),
                None,
            );
            // Ghost × on event rows only; task rows keep their checklist
            // delete affordance.
            let row = if let Some(message) = schedule_delete_message(state, entry) {
                owned_row(vec![
                    row,
                    icon_button(
                        mode,
                        ButtonVariant::Ghost,
                        "×",
                        "Delete event",
                        Some(message),
                    ),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
            } else {
                owned_row(vec![row])
            };
            if index > 0 {
                column![divider_subtle(mode), row]
                    .spacing(spacing::XS)
                    .into()
            } else {
                row.into()
            }
        }));
    }
    let schedule =
        surface_panel(mode, column(schedule_children).spacing(spacing::SM)).width(Length::Fill);

    let mut checklist_children: Vec<Element<AppMessage>> = vec![section_label(mode, "TASKS")];
    if state.tasks.is_empty() {
        checklist_children.push(empty_state(
            mode,
            "No tasks yet",
            "Capture something and turn it into a task when you are ready.",
        ));
    } else {
        checklist_children.extend(state.tasks.iter().enumerate().map(|(index, task)| {
            let completed = task.status == TaskStatus::Completed;
            let ink = parse_hex(if completed {
                tokens.text_muted
            } else {
                tokens.text_primary
            });
            let row = list_row_button(
                mode,
                false,
                Row::with_children(vec![
                    checkbox_glyph_animated(mode, motion.task_check_progress(&task.id)),
                    text(task.title.clone())
                        .font(UI_FONT)
                        .size(typography::BODY)
                        .color(ink)
                        .width(Length::Fill)
                        .into(),
                    text(task.due_label.clone())
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(if task.status == TaskStatus::Overdue {
                            tokens.error
                        } else {
                            tokens.text_muted
                        }))
                        .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::MD),
                Some(AppMessage::ToggleTaskComplete(task.id.clone())),
            );
            let row = if can_delete_tasks {
                owned_row(vec![
                    row,
                    icon_button(
                        mode,
                        ButtonVariant::Ghost,
                        "×",
                        "Delete task",
                        Some(AppMessage::DeleteTask(task.id.clone())),
                    ),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
            } else {
                owned_row(vec![row])
            };
            if index > 0 {
                column![divider_subtle(mode), row]
                    .spacing(spacing::XS)
                    .into()
            } else {
                row.into()
            }
        }));
    }
    let checklist =
        surface_panel(mode, column(checklist_children).spacing(spacing::SM)).width(Length::Fill);

    let mut recent_children: Vec<Element<AppMessage>> =
        vec![section_label(mode, "RECENT CAPTURES")];
    if state.captures.is_empty() {
        recent_children.push(empty_state(
            mode,
            "No captures yet",
            "Quick capture is the fastest way to drop something in.",
        ));
    } else {
        recent_children.extend(state.captures.iter().rev().take(3).map(|capture| {
            capture_card(
                mode,
                capture,
                state.selected_capture.as_deref() == Some(capture.id.as_str()),
            )
        }));
    }
    let recent = column(recent_children).spacing(spacing::SM);

    let mut body: Vec<Element<'static, AppMessage>> = Vec::new();
    if let Some(preview) = &state.clipboard_preview {
        body.push(clipboard_banner(mode, preview));
    }
    body.push(hero.into());
    body.push(schedule.into());
    body.push(checklist.into());
    body.push(divider_subtle(mode).into());
    body.push(recent.into());

    scroll_body(column(body).spacing(spacing::MD))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ThemeMode;
    use crate::app::{boot_with_theme, update};

    #[test]
    fn for_you_constructs_for_both_themes_and_states() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let state = boot_with_theme(mode);
            let _element: Element<'static, AppMessage> = for_you(&state);
            let mut toggled = boot_with_theme(mode);
            let task_id = toggled.tasks[0].id.clone();
            update(&mut toggled, AppMessage::ToggleTaskComplete(task_id));
            update(
                &mut toggled,
                AppMessage::SelectCapture("cap-note-1".to_owned()),
            );
            let _element: Element<'static, AppMessage> = for_you(&toggled);
        }
    }

    #[test]
    fn for_you_shows_and_clears_the_shared_clipboard_banner() {
        let mut state = boot_with_theme(ThemeMode::Light);
        assert!(
            state.clipboard_preview.is_some(),
            "boot preview renders the shared banner on For You"
        );
        let _element: Element<'static, AppMessage> = for_you(&state);
        update(&mut state, AppMessage::DismissClipboardBanner);
        assert!(state.clipboard_preview.is_none());
        let _element: Element<'static, AppMessage> = for_you(&state);
        // Live probe text re-shows the banner branch on the next build.
        update(&mut state, AppMessage::ClipboardProbeRequested);
        update(
            &mut state,
            AppMessage::ClipboardProbeReady {
                seq: 1,
                result: Ok("fresh copy".to_owned()),
            },
        );
        let _element: Element<'static, AppMessage> = for_you(&state);
        assert_eq!(
            state
                .clipboard_preview
                .as_ref()
                .expect("re-shown banner")
                .text,
            "fresh copy"
        );
    }

    #[test]
    fn for_you_checkboxes_animate_along_task_springs() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut state = boot_with_theme(mode);
            let mut motion = MotionState::from_state(&state);
            let task_id = state.tasks[0].id.clone();

            // Mid-draw-in: the check spring is animating, tree still builds.
            update(&mut state, AppMessage::ToggleTaskComplete(task_id.clone()));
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
            update(&mut state, AppMessage::ClearWorkspace);
            assert!(state.events.is_empty() && state.tasks.is_empty() && state.captures.is_empty());
            let _element: Element<'static, AppMessage> = for_you(&state);
        }
    }

    #[test]
    fn for_you_keeps_due_label_visible_when_task_completed() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        let task = state.tasks[0].clone();
        assert!(
            !task.due_label.is_empty(),
            "sample task carries a due label"
        );
        update(&mut state, AppMessage::ToggleTaskComplete(task.id.clone()));
        let stored = state
            .tasks
            .iter()
            .find(|t| t.id == task.id)
            .expect("completed task is preserved");
        assert_eq!(stored.due_label, task.due_label);
        let _element: Element<'static, AppMessage> = for_you(&state);
    }

    #[test]
    fn todays_schedule_rows_include_open_tasks_due_today() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        state.quick_capture.title = "Standup notes".to_owned();
        state.quick_capture.due_label = "today 10:00".to_owned();
        update(&mut state, AppMessage::QuickCaptureSave);
        let entries = crate::app::todays_schedule_for_state(&state);
        assert!(
            entries
                .iter()
                .any(|entry| entry.title == "Standup notes" && entry.label == "Task"),
            "quick-captured task due today must appear in the schedule"
        );
        assert!(entries.iter().all(|entry| !entry.time.is_empty()));
        let _element: Element<'static, AppMessage> = for_you(&state);
    }

    #[test]
    fn for_you_task_delete_affordance_is_local_only() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        assert!(allows_task_delete(&state));
        state.sync_status.connected = true;
        assert!(!allows_task_delete(&state));
        let _element: Element<'static, AppMessage> = for_you(&state);
    }

    #[test]
    fn for_you_schedule_event_rows_are_deletable_and_task_rows_are_not() {
        let state = boot_with_theme(ThemeMode::Dark);
        let entries = crate::app::todays_schedule_for_state(&state);
        assert!(
            entries.iter().any(|e| e.event_id.is_some()),
            "sample events appear in today's schedule with an event id"
        );
        assert!(
            entries
                .iter()
                .filter(|e| e.event_id.is_some())
                .all(|e| schedule_delete_message(&state, e)
                    == Some(AppMessage::DeleteEvent(e.event_id.clone().unwrap()))),
            "event rows expose DeleteEvent while local"
        );
        assert!(
            entries
                .iter()
                .filter(|e| e.event_id.is_none())
                .all(|e| schedule_delete_message(&state, e).is_none()),
            "task rows never expose a schedule delete"
        );
        let mut connected = state.clone();
        connected.sync_status.connected = true;
        assert!(
            entries
                .iter()
                .all(|e| schedule_delete_message(&connected, e).is_none()),
            "the affordance is hidden while Essential MCP is connected"
        );
        let _element: Element<'static, AppMessage> = for_you(&connected);
    }

    #[test]
    fn delete_event_message_removes_event_from_state() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        update(&mut state, AppMessage::DeleteEvent("evt-1".to_owned()));
        assert!(!state.events.iter().any(|e| e.id == "evt-1"));
        let _element: Element<'static, AppMessage> = for_you(&state);
    }
}
