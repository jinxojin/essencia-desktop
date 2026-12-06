//! For-you view: open-task hero, today's schedule, task checklist derived
//! from captures, and the most recent captures. No dev load-state controls.

use iced::widget::{Row, column, text};
use iced::{Alignment, Element, Length};

use crate::app::{AppMessage, AppState, TaskStatus};
use crate::ui::components::controls::checkbox_glyph_animated;
use crate::ui::components::surfaces::{divider_subtle, surface_panel, surface_raised_panel};
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};

use super::{capture_card, list_row_button, owned_row, scroll_body, section_label};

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

    let open_tasks = crate::app::open_task_count(state);
    let hero = surface_raised_panel(
        mode,
        column![
            section_label(mode, "FOR YOU"),
            text(format!(
                "You have {open_tasks} open task{}.",
                if open_tasks == 1 { "" } else { "s" }
            ))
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

    let schedule = surface_panel(
        mode,
        column(
            std::iter::once(section_label(mode, "TODAY'S SCHEDULE"))
                .chain(state.events.iter().map(|event| {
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
                }))
                .collect::<Vec<Element<AppMessage>>>(),
        )
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    let checklist = surface_panel(
        mode,
        column(
            std::iter::once(section_label(mode, "TASKS DERIVED FROM YOUR CAPTURES"))
                .chain(state.tasks.iter().enumerate().map(|(index, task)| {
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
                                } else {
                                    tokens.text_secondary
                                }))
                                .into(),
                        ])
                        .align_y(Alignment::Center)
                        .spacing(spacing::MD),
                        Some(AppMessage::ToggleTaskComplete(task.id.clone())),
                    );
                    if index > 0 {
                        column![divider_subtle(mode), row]
                            .spacing(spacing::XS)
                            .into()
                    } else {
                        row
                    }
                }))
                .collect::<Vec<Element<AppMessage>>>(),
        )
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    let recent = column(
        std::iter::once(section_label(mode, "MOST RECENT CAPTURES"))
            .chain(state.captures.iter().rev().take(3).map(|capture| {
                capture_card(
                    mode,
                    capture,
                    state.selected_capture.as_deref() == Some(capture.id.as_str()),
                )
            }))
            .collect::<Vec<Element<AppMessage>>>(),
    )
    .spacing(spacing::SM);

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
}
