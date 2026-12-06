//! Right-side Detail Inspector (Task 4D): selected capture summary, original
//! content, honest media cues, extracted links, linked tasks, collection
//! membership toggles, related captures, and a destructive delete action.
//!
//! Never renders fabricated screenshot pixels or fake audio playback — voice
//! memos show a duration cue, screenshots show a bordered frame with the
//! caption text, web captures show real domains.

use iced::ContentFit;
use iced::widget::{Column, Row, button, column, container, image, text};
use iced::{Alignment, Element, Length};

use crate::app::{self, AppMessage, AppState, Capture, CaptureKind, TaskStatus};
use crate::ui::components::controls::{
    ButtonVariant, checkbox_glyph_animated, icon_button, toggle_switch,
};
use crate::ui::components::surfaces::{divider_subtle, surface_panel, surface_raised_panel};
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{DISPLAY_FONT, EDITORIAL_FONT, MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};

use super::{kind_title, list_row_button, meta_row, owned_row, scroll_body, section_label};

/// The inspector body for a selected capture. Settled-form delegation of
/// [`inspector_with_motion`] — checkbox endpoints render exactly as before.
pub fn inspector(state: &AppState, capture: &Capture) -> Element<'static, AppMessage> {
    inspector_with_motion(state, capture, &MotionState::from_state(state))
}

/// The inspector body with spring-animated linked-task checkboxes driven by
/// `MotionState::task_check_progress`.
pub fn inspector_with_motion(
    state: &AppState,
    capture: &Capture,
    motion: &MotionState,
) -> Element<'static, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    let header = owned_row(vec![
        section_label(mode, "DETAIL"),
        container(text("")).width(Length::Fill).into(),
        icon_button(
            mode,
            ButtonVariant::Ghost,
            "×",
            "Close",
            Some(AppMessage::DeselectCapture),
        ),
    ]);

    let summary = surface_raised_panel(
        mode,
        text(capture.summary.clone().to_uppercase())
            .font(DISPLAY_FONT)
            .size(typography::MD)
            .color(parse_hex(tokens.text_display))
            .width(Length::Fill),
    )
    .width(Length::Fill);

    let mut original: Column<'static, AppMessage> = column![
        section_label(
            mode,
            match capture.kind {
                CaptureKind::Note => "ORIGINAL · TEXT",
                CaptureKind::Voice => "ORIGINAL · VOICE MEMO",
                CaptureKind::Screenshot => "ORIGINAL · SCREENSHOT",
                CaptureKind::Web => "ORIGINAL · WEB LINK",
            }
        ),
        text(capture.title.clone())
            .font(UI_FONT)
            .size(typography::LG)
            .color(parse_hex(tokens.text_display)),
    ];
    if !capture.body.is_empty() {
        original = original.push(
            text(capture.body.clone())
                .font(UI_FONT)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill),
        );
    }
    if let Some(duration) = &capture.audio_duration {
        original = original.push(
            text(format!(
                "{duration} voice memo · audio playback needs an MCP server"
            ))
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill),
        );
    }
    if let Some(handle) = capture
        .image_asset
        .as_deref()
        .and_then(super::media::sample_image_handle)
    {
        original = original.push(
            image(handle)
                .width(Length::Fill)
                .height(Length::Fixed(220.0))
                .content_fit(ContentFit::Contain),
        );
    }
    if capture.kind == CaptureKind::Screenshot {
        if capture.image_asset.is_none() {
            original = original.push(
                container(text("SNO — screen".to_owned()))
                    .width(Length::Fill)
                    .height(Length::Fixed(96.0))
                    .padding(spacing::MD)
                    .style(styles::media_frame_style(mode)),
            );
        }
        if let Some(caption) = &capture.image_caption {
            original = original.push(
                text(caption.clone())
                    .font(EDITORIAL_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary)),
            );
        }
    }
    if capture.kind == CaptureKind::Web {
        for link in &capture.links {
            original = original.push(
                text(format!("{} — {}", link.domain, link.title))
                    .font(MONO_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill),
            );
        }
    }
    let original = surface_panel(mode, original.spacing(spacing::SM)).width(Length::Fill);

    let linked: Vec<&crate::app::SpaceTask> = app::tasks_for_capture(state, &capture.id);
    let tasks = Column::with_children(
        std::iter::once(section_label(mode, "LINKED TASKS"))
            .chain(linked.iter().enumerate().map(|(index, task)| {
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
                            .size(typography::SMALL)
                            .color(ink)
                            .width(Length::Fill)
                            .into(),
                        text(task.due_label.clone())
                            .font(MONO_FONT)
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
    .spacing(spacing::XS);
    let tasks = surface_panel(mode, tasks).width(Length::Fill);

    let related_captures = app::related_captures(state, &capture.id);
    let mut related_children: Vec<Element<'static, AppMessage>> =
        vec![section_label(mode, "RELATED CAPTURES")];
    if related_captures.is_empty() {
        related_children.push(
            text("Nothing related yet.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_muted))
                .into(),
        );
    } else {
        // Narrow inspector: each related capture stacks its meta row (KIND …
        // timestamp) above the title instead of cramping them on one line.
        let rows: Vec<Element<AppMessage>> = related_captures
            .iter()
            .enumerate()
            .map(|(index, other)| {
                let row = list_row_button(
                    mode,
                    state.selected_capture.as_deref() == Some(other.id.as_str()),
                    Column::with_children(vec![
                        meta_row(mode, kind_title(other.kind), other.created_label.clone()).into(),
                        text(other.title.clone())
                            .font(UI_FONT_SEMIBOLD)
                            .size(typography::SMALL)
                            .color(parse_hex(tokens.text_primary))
                            .width(Length::Fill)
                            .into(),
                    ])
                    .spacing(spacing::XS),
                    Some(AppMessage::SelectCapture(other.id.clone())),
                );
                if index > 0 {
                    column![divider_subtle(mode), row]
                        .spacing(spacing::XS)
                        .into()
                } else {
                    row
                }
            })
            .collect();
        related_children.push(column(rows).spacing(spacing::XS).into());
    }
    let related = surface_panel(
        mode,
        Column::with_children(related_children).spacing(spacing::XS),
    )
    .width(Length::Fill);

    let collections = Column::with_children(
        std::iter::once(section_label(mode, "COLLECTIONS"))
            .chain(state.collections.iter().map(|collection| {
                let capture_id = capture.id.clone();
                let collection_id = collection.id.clone();
                toggle_switch(
                    mode,
                    collection.name.clone(),
                    capture.collection_ids.iter().any(|id| id == &collection_id),
                    move |_| AppMessage::ToggleCollectionMembership {
                        capture_id: capture_id.clone(),
                        collection_id: collection_id.clone(),
                    },
                )
                .width(Length::Fill)
                .into()
            }))
            .collect::<Vec<Element<AppMessage>>>(),
    )
    .spacing(spacing::XS);
    let collections = surface_panel(mode, collections).width(Length::Fill);

    // Full-width destructive button with the label cleanly centered inside.
    let delete = button(
        container(
            text("Delete capture".to_owned())
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([spacing::SM, spacing::MLG])
    .style(ButtonVariant::Destructive.style_fn(mode))
    .on_press(AppMessage::DeleteCapture(capture.id.clone()));

    let honesty = text(format!(
        "{} · {} pending local change{}",
        state.sync_status.mode_label,
        state.pending_changes.len(),
        if state.pending_changes.len() == 1 {
            ""
        } else {
            "s"
        }
    ))
    .font(MONO_FONT)
    .size(typography::CAPTION)
    .color(parse_hex(tokens.text_muted));

    scroll_body(
        column![
            header,
            summary,
            original,
            tasks,
            related,
            collections,
            divider_subtle(mode),
            delete,
            honesty
        ]
        .spacing(spacing::MD),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ThemeMode, boot_with_theme, update};

    fn with_selection(mode: ThemeMode, capture_id: &str) -> AppState {
        let mut state = boot_with_theme(mode);
        update(&mut state, AppMessage::SelectCapture(capture_id.to_owned()));
        state
    }

    #[test]
    fn inspector_constructs_for_every_capture_kind_across_both_themes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for id in ["cap-note-1", "cap-voice-1", "cap-shot-1", "cap-web-1"] {
                let state = with_selection(mode, id);
                let capture = app::selected_capture(&state).unwrap();
                let _element: Element<'static, AppMessage> = inspector(&state, capture);
            }
        }
    }

    #[test]
    fn inspector_renders_after_membership_and_task_changes() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        update(
            &mut state,
            AppMessage::SelectCapture("cap-voice-1".to_owned()),
        );
        let collection_id = state.collections[1].id.clone();
        update(
            &mut state,
            AppMessage::ToggleCollectionMembership {
                capture_id: "cap-voice-1".to_owned(),
                collection_id,
            },
        );
        let task_id = state.tasks[0].id.clone();
        update(&mut state, AppMessage::ToggleTaskComplete(task_id));
        let capture = app::selected_capture(&state).unwrap();
        let _element: Element<'static, AppMessage> = inspector(&state, capture);
    }

    #[test]
    fn inspector_with_motion_constructs_while_check_spring_draws_in() {
        let mut state = with_selection(ThemeMode::Light, "cap-note-1");
        let mut motion = MotionState::from_state(&state);
        if let Some(task) = app::tasks_for_capture(&state, "cap-note-1").first() {
            let task_id = task.id.clone();
            update(&mut state, AppMessage::ToggleTaskComplete(task_id.clone()));
            motion.sync_targets(&state);
            motion.tick_dt(1.0 / 60.0);
            assert!(
                motion.task_check_progress(&task_id) > 0.0,
                "linked-task check must be mid-draw-in"
            );
            let capture = app::selected_capture(&state).unwrap();
            let _element: Element<'static, AppMessage> =
                inspector_with_motion(&state, capture, &motion);
        }
        let capture = app::selected_capture(&state).unwrap();
        let _element: Element<'static, AppMessage> = inspector(&state, capture);
    }
}
