//! For-you view: open-task hero, today's schedule, task checklist derived
//! from captures, and the most recent captures. No dev load-state controls.

use iced::widget::{Row, column, text};
use iced::{Alignment, Element, Length};

use crate::app::{AppMessage, AppState, TaskStatus};
use crate::ui::components::controls::{ButtonVariant, checkbox_glyph_animated, icon_button};
use crate::ui::components::feedback::empty_state;
use crate::ui::components::surfaces::{divider_subtle, surface_panel, surface_raised_panel};
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};

use super::{capture_card, list_row_button, owned_row, scroll_body, section_label};

/// Task deletion is a local-store operation: hidden while Essential MCP is
/// connected, where the app layer rejects `AppMessage::DeleteTask` anyway.
fn allows_task_delete(state: &AppState) -> bool {
    !state.sync_status.connected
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
                "{} capture{} in this local space — {}.",
                state.captures.len(),
                if state.captures.len() == 1 { "" } else { "s" },
                state.sync_status.mode_label
            ))
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    let mut schedule_children: Vec<Element<AppMessage>> =
        vec![section_label(mode, "TODAY'S SCHEDULE")];
    if state.events.is_empty() {
        schedule_children.push(empty_state(
            mode,
            "Nothing scheduled today",
            "Events you capture will line up here in time order.",
        ));
    } else {
        schedule_children.extend(state.events.iter().map(|event| {
            owned_row(vec![
                text(event.time_label.clone())
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fixed(116.0))
                    .into(),
                text(event.title.clone())
                    .font(UI_FONT)
                    .size(typography::BODY)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill)
                    .into(),
                text(event.location.clone())
                    .font(UI_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .into(),
            ])
            .into()
        }));
    }
    let schedule =
        surface_panel(mode, column(schedule_children).spacing(spacing::SM)).width(Length::Fill);

    let mut checklist_children: Vec<Element<AppMessage>> =
        vec![section_label(mode, "TASKS DERIVED FROM YOUR CAPTURES")];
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
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::CAPTION)
                        .color(parse_hex(if task.status == TaskStatus::Overdue {
                            tokens.error
                        } else if completed {
                            tokens.text_muted
                        } else {
                            tokens.text_secondary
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
        vec![section_label(mode, "MOST RECENT CAPTURES")];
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

    scroll_body(
        column![hero, schedule, checklist, divider_subtle(mode), recent].spacing(spacing::MD),
    )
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
    fn for_you_task_delete_affordance_is_local_only() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        assert!(allows_task_delete(&state));
        state.sync_status.connected = true;
        assert!(!allows_task_delete(&state));
        let _element: Element<'static, AppMessage> = for_you(&state);
    }
}
