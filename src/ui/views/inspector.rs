//! Right-side Detail Inspector: clean sentence-case pane header with
//! pack-aware action bar (`Edit`, `Copy`, `Share`, `Trash`) and uniform
//! `adw::preferences_group` sections for Summary, Tags, Original / Media /
//! Links, Tasks, Related, and Collections.
//!
//! Never renders fabricated screenshot pixels or fake audio playback — voice
//! memos show honest missing-audio fallback when the WAV file is unavailable,
//! screenshots show a clean unavailable-image panel when missing, and web
//! links include one-click copy buttons.

use std::path::Path;

use iced::ContentFit;
use iced::widget::scrollable::Direction as ScrollDirection;
use iced::widget::{
    Column, Row, Space, button, column, container, image, scrollable, slider, text,
};
use iced::{Alignment, Element, Length};

use crate::app::{
    self, AppMessage, AppState, Capture, CaptureKind, CaptureMessage, IconPack, ShareFormat,
    TaskStatus, ThemeMode, format_mm_ss,
};
use crate::ui::components::adw;
use crate::ui::components::controls::{
    ButtonVariant, action_button, button_with_tooltip, checkbox_glyph_animated_pack,
    clickable_chip, icon_label_button, labeled_input, svg_icon, svg_icon_button,
};
use crate::ui::components::feedback::ai_processing_badge;
use crate::ui::components::surfaces::{adw_media_frame, divider_subtle};
use crate::ui::icons::UiIcon;
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};

use super::{AI_PROCESSING_STATUS, kind_title, meta_row, owned_row};

/// Fixed width for the Play/Pause button so toggling never shifts the row.
const AUDIO_TOGGLE_WIDTH: f32 = 96.0;

/// Sentence-case title fallback for untitled captures.
fn display_capture_title(title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        "(untitled)".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Pure trigger gate for Slice 2B: the screenshot preview button dispatches
/// `AppMessage::OpenImageLightbox` only when the capture carries an image
/// asset that resolves through `media::sample_image_handle` (embedded
/// sample key or readable disk path).
pub fn image_preview_trigger(capture: &Capture) -> Option<AppMessage> {
    let path = capture.image_asset.as_deref()?;
    super::media::sample_image_handle(path)?;
    Some(AppMessage::Capture(CaptureMessage::OpenImageLightbox {
        path: path.to_owned(),
        title: capture.title.clone(),
        caption: capture.image_caption.clone(),
    }))
}

/// The inspector body for a selected capture. Settled-form delegation of
/// [`inspector_with_motion`] — checkbox endpoints render exactly as before.
pub fn inspector<'a>(state: &'a AppState, capture: &Capture) -> Element<'a, AppMessage> {
    inspector_with_motion(state, capture, &MotionState::from_state(state))
}

/// Inline voice memo player stacked in two rows for the 340px inspector:
/// Row 1 carries a pack-aware `Play`/`Pause` button (fixed width, consistent
/// `Secondary` variant — zero weight flicker!) and monospace `MM:SS / MM:SS`,
/// Row 2 the full-width seek slider. Falls back honestly when the audio file
/// is missing and not currently loaded.
fn voice_memo_player(
    mode: ThemeMode,
    pack: IconPack,
    state: &AppState,
    capture: &Capture,
    path: &str,
) -> Column<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let loaded = state.audio_playback.path.as_deref() == Some(path)
        && state.audio_playback.capture_id.as_deref() == Some(capture.id.as_str());
    if !loaded && !Path::new(path).exists() {
        return Column::new().spacing(spacing::XS).width(Length::Fill).push(
            Row::with_children(vec![
                svg_icon(
                    pack,
                    UiIcon::Microphone,
                    false,
                    14.0,
                    parse_hex(tokens.text_muted),
                ),
                text("Audio file unavailable")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_muted))
                    .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::XS),
        );
    }
    let playing = loaded && state.audio_playback.is_playing();
    let fraction = if loaded {
        state.audio_playback.position_fraction()
    } else {
        0.0
    };
    let elapsed_label = format_mm_ss(if loaded {
        state.audio_playback.position_ms
    } else {
        0
    });
    let total_label = if loaded && state.audio_playback.duration_ms > 0 {
        format_mm_ss(state.audio_playback.duration_ms)
    } else {
        capture
            .audio_duration
            .clone()
            .unwrap_or_else(|| "00:00".to_owned())
    };
    Column::new()
        .spacing(spacing::SM)
        .width(Length::Fill)
        .push(
            Row::with_children(vec![
                icon_label_button(
                    mode,
                    pack,
                    if playing { UiIcon::Pause } else { UiIcon::Play },
                    if playing { "Pause" } else { "Play" },
                    ButtonVariant::Secondary,
                    Some(AppMessage::Capture(CaptureMessage::AudioTogglePlay {
                        capture_id: capture.id.clone(),
                        path: path.to_owned(),
                    })),
                )
                .width(Length::Fixed(AUDIO_TOGGLE_WIDTH))
                .into(),
                Space::new().width(Length::Fill).into(),
                text(format!("{elapsed_label} / {total_label}"))
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::SM),
        )
        .push(
            slider(0.0f32..=1.0f32, fraction, |fraction| {
                AppMessage::Capture(CaptureMessage::AudioSeek { fraction })
            })
            .step(0.001_f32)
            .style(styles::audio_seek_style(mode))
            .width(Length::Fill),
        )
}

/// The inspector body with spring-animated linked-task checkboxes driven by
/// `MotionState::task_check_progress`. All sections use uniform
/// `surface_panel` cards with `card_header`s.
pub fn inspector_with_motion<'a>(
    state: &'a AppState,
    capture: &Capture,
    motion: &MotionState,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let editing = state.inline_edit.editing_capture_id.as_deref() == Some(capture.id.as_str());
    let title_text = display_capture_title(&capture.title);

    // Pinned `52px` header bar matching the shell header grammar.
    let mut trailing_items: Vec<Element<'static, AppMessage>> = Vec::new();
    if capture.ai_status == AI_PROCESSING_STATUS {
        trailing_items.push(ai_processing_badge(mode, "AI PROCESSING"));
    }
    trailing_items.push(button_with_tooltip(
        mode,
        svg_icon_button(
            mode,
            pack,
            UiIcon::Close,
            false,
            14.0,
            ButtonVariant::Ghost,
            Some(AppMessage::Capture(CaptureMessage::DeselectCapture)),
        ),
        "Close",
    ));
    let header = adw::pane_header_bar(
        mode,
        title_text.clone(),
        None,
        Some(
            Row::with_children(trailing_items)
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .into(),
        ),
    );

    // Top action bar: uniform 32x32 Edit · Copy · Share · Trash (hidden mid-edit).
    let action_bar = container(
        owned_row(vec![
            button_with_tooltip(
                mode,
                svg_icon_button(
                    mode,
                    pack,
                    UiIcon::Edit,
                    false,
                    16.0,
                    ButtonVariant::Ghost,
                    Some(AppMessage::Capture(CaptureMessage::StartEditCapture(
                        capture.id.clone(),
                    ))),
                ),
                "Edit capture",
            ),
            button_with_tooltip(
                mode,
                svg_icon_button(
                    mode,
                    pack,
                    UiIcon::Copy,
                    false,
                    16.0,
                    ButtonVariant::Ghost,
                    Some(AppMessage::Capture(CaptureMessage::CopyCaptureAs {
                        capture_id: capture.id.clone(),
                        format: ShareFormat::Plaintext,
                    })),
                ),
                "Copy",
            ),
            button_with_tooltip(
                mode,
                svg_icon_button(
                    mode,
                    pack,
                    UiIcon::ShareUpload,
                    false,
                    16.0,
                    ButtonVariant::Ghost,
                    Some(AppMessage::Capture(CaptureMessage::CopyCaptureAs {
                        capture_id: capture.id.clone(),
                        format: ShareFormat::Markdown,
                    })),
                ),
                "Share as Markdown",
            ),
            Space::new().width(Length::Fill).into(),
            button_with_tooltip(
                mode,
                svg_icon_button(
                    mode,
                    pack,
                    UiIcon::Delete,
                    false,
                    16.0,
                    ButtonVariant::Ghost,
                    Some(AppMessage::Capture(CaptureMessage::TrashCapture(
                        capture.id.clone(),
                    ))),
                ),
                "Move to Trash",
            ),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::XS)
        .width(Length::Fill),
    )
    .padding([spacing::XS, spacing::MD])
    .width(Length::Fill);

    // Summary group — omitted when blank or merely repeating the header title.
    let summary_trimmed = capture.summary.trim();
    let summary_card: Option<Element<'static, AppMessage>> =
        if !summary_trimmed.is_empty() && summary_trimmed != title_text.trim() {
            Some(adw::preferences_group_custom(
                mode,
                "Summary",
                None,
                None,
                text(summary_trimmed.to_owned())
                    .font(UI_FONT)
                    .size(typography::BODY)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill)
                    .into(),
            ))
        } else {
            None
        };

    // Compact monochrome tag chip group (omitted when untagged).
    let tag_chips: Option<Element<'static, AppMessage>> = if capture.tags.is_empty() {
        None
    } else {
        let chips: Vec<Element<'static, AppMessage>> = capture
            .tags
            .iter()
            .map(|tag| {
                clickable_chip(
                    mode,
                    format!("#{tag}"),
                    false,
                    AppMessage::SearchByTag(tag.clone()),
                )
            })
            .collect();
        Some(adw::preferences_group_custom(
            mode,
            "Tags",
            None,
            None,
            Row::with_children(chips).spacing(spacing::XS).wrap().into(),
        ))
    };

    // Inline edit mode: swaps Original group to title/body inputs; Save is
    // disabled when both title and body drafts are empty.
    let original: Element<'a, AppMessage> = if editing {
        let can_save = !state.inline_edit.edit_title_draft.trim().is_empty()
            || !state.inline_edit.edit_body_draft.trim().is_empty();
        let save_action = can_save.then_some(AppMessage::Capture(CaptureMessage::SaveCaptureEdit));
        adw::preferences_group_custom(
            mode,
            "Edit capture",
            None,
            None,
            column![
                labeled_input(
                    mode,
                    "TITLE",
                    "Capture title",
                    &state.inline_edit.edit_title_draft,
                    |title| AppMessage::Capture(CaptureMessage::EditTitleChanged(title)),
                    None,
                    false,
                ),
                labeled_input(
                    mode,
                    "BODY",
                    "Body text",
                    &state.inline_edit.edit_body_draft,
                    |body| AppMessage::Capture(CaptureMessage::EditBodyChanged(body)),
                    None,
                    false,
                ),
                owned_row(vec![
                    Space::new().width(Length::Fill).into(),
                    action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "Cancel",
                        Some(AppMessage::Capture(CaptureMessage::CancelCaptureEdit)),
                    )
                    .into(),
                    action_button(mode, ButtonVariant::Primary, "Save", save_action).into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .width(Length::Fill),
            ]
            .spacing(spacing::SM)
            .width(Length::Fill)
            .into(),
        )
    } else {
        let kind_badge = text(kind_title(capture.kind).to_uppercase())
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .into();
        let mut original_body: Column<'static, AppMessage> =
            Column::new().spacing(spacing::SM).width(Length::Fill);

        if !capture.body.trim().is_empty() {
            original_body = original_body.push(
                text(capture.body.clone())
                    .font(UI_FONT)
                    .size(typography::BODY)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill),
            );
        }
        if capture.ai_discarded_image {
            original_body = original_body.push(
                text("Screen discarded — unrelated to note")
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill),
            );
        }
        if let Some(transcript) = capture.transcript.as_deref()
            && !transcript.trim().is_empty()
        {
            original_body = original_body.push(divider_subtle(mode));
            original_body = original_body.push(
                text("Transcript")
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary)),
            );
            original_body = original_body.push(
                text(transcript.to_owned())
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill),
            );
        }
        if let Some(duration) = &capture.audio_duration {
            let cue = if capture.audio_path.is_some() {
                format!("{duration} voice memo · saved locally")
            } else {
                format!("{duration} voice memo · audio unavailable")
            };
            original_body = original_body.push(
                text(cue)
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill),
            );
        }
        if let Some(path) = &capture.audio_path {
            original_body = original_body.push(voice_memo_player(mode, pack, state, capture, path));
        }
        if let Some(trigger) = image_preview_trigger(capture)
            && let Some(handle) = capture
                .image_asset
                .as_deref()
                .and_then(super::media::sample_image_handle)
        {
            let preview = container(
                image(handle)
                    .width(Length::Fill)
                    .content_fit(ContentFit::Contain),
            )
            .padding(1.0)
            .clip(true);
            original_body = original_body.push(button_with_tooltip(
                mode,
                button(preview)
                    .width(Length::Fill)
                    .padding(0)
                    .style(styles::adw_card_button_style(mode, false))
                    .on_press(trigger)
                    .into(),
                "View full image",
            ));
        }
        if capture.kind == CaptureKind::Screenshot {
            if capture.image_asset.is_none()
                || capture
                    .image_asset
                    .as_deref()
                    .and_then(super::media::sample_image_handle)
                    .is_none()
            {
                original_body = original_body.push(
                    adw_media_frame(
                        mode,
                        container(
                            column![
                                svg_icon(
                                    pack,
                                    UiIcon::ShareImage,
                                    false,
                                    20.0,
                                    parse_hex(tokens.text_muted),
                                ),
                                text("Image unavailable")
                                    .font(UI_FONT)
                                    .size(typography::SMALL)
                                    .color(parse_hex(tokens.text_muted)),
                            ]
                            .spacing(spacing::XS)
                            .align_x(Alignment::Center),
                        )
                        .width(Length::Fill)
                        .height(Length::Fixed(96.0))
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center)
                        .padding(spacing::MD),
                    )
                    .width(Length::Fill),
                );
            }
            if let Some(caption) = &capture.image_caption {
                original_body = original_body.push(
                    text(caption.clone())
                        .font(UI_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_secondary))
                        .width(Length::Fill),
                );
            }
        }
        if capture.kind == CaptureKind::Web && !capture.links.is_empty() {
            for (index, link) in capture.links.iter().enumerate() {
                if index > 0 {
                    original_body = original_body.push(divider_subtle(mode));
                }
                original_body = original_body.push(
                    Row::with_children(vec![
                        column![
                            text(link.domain.clone())
                                .font(MONO_FONT)
                                .size(typography::CAPTION)
                                .color(parse_hex(tokens.text_muted))
                                .width(Length::Fill),
                            text(link.title.clone())
                                .font(UI_FONT_SEMIBOLD)
                                .size(typography::SMALL)
                                .color(parse_hex(tokens.text_primary))
                                .width(Length::Fill),
                        ]
                        .spacing(2.0)
                        .width(Length::Fill)
                        .into(),
                        button_with_tooltip(
                            mode,
                            svg_icon_button(
                                mode,
                                pack,
                                UiIcon::Copy,
                                false,
                                14.0,
                                ButtonVariant::Ghost,
                                Some(AppMessage::CopyToClipboard(link.url.clone())),
                            ),
                            "Copy link",
                        ),
                    ])
                    .align_y(Alignment::Center)
                    .spacing(spacing::SM)
                    .width(Length::Fill),
                );
            }
        }
        adw::preferences_group_custom(
            mode,
            "Original",
            None,
            Some(kind_badge),
            original_body.into(),
        )
    };

    let linked: Vec<&crate::app::SpaceTask> = app::tasks_for_capture(state, &capture.id);
    let task_rows: Vec<Element<'static, AppMessage>> = if linked.is_empty() {
        vec![
            container(
                text("No tasks linked to this capture.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        ]
    } else {
        linked
            .iter()
            .map(|task| {
                let completed = task.status == TaskStatus::Completed;
                let ink = parse_hex(if completed {
                    tokens.text_muted
                } else {
                    tokens.text_primary
                });
                let toggle = button(
                    Column::with_children(vec![
                        Row::with_children(vec![
                            checkbox_glyph_animated_pack(
                                mode,
                                pack,
                                motion.task_check_progress(&task.id),
                            ),
                            text(task.title.clone())
                                .font(UI_FONT)
                                .size(typography::BODY)
                                .color(ink)
                                .width(Length::Fill)
                                .into(),
                        ])
                        .align_y(Alignment::Center)
                        .spacing(spacing::SM)
                        .into(),
                        container(
                            text(task.due_label.clone())
                                .font(MONO_FONT)
                                .size(typography::CAPTION)
                                .color(parse_hex(if task.status == TaskStatus::Overdue {
                                    tokens.error
                                } else if completed {
                                    tokens.text_muted
                                } else {
                                    tokens.text_secondary
                                })),
                        )
                        .padding(iced::Padding {
                            top: 0.0,
                            right: 0.0,
                            bottom: 0.0,
                            left: 24.0,
                        })
                        .into(),
                    ])
                    .spacing(2.0)
                    .width(Length::Fill),
                )
                .padding([spacing::SM, spacing::SM])
                .width(Length::Fill)
                .style(styles::list_row_button_style(mode, false))
                .on_press(AppMessage::Capture(CaptureMessage::ToggleTaskComplete(
                    task.id.clone(),
                )));
                container(
                    owned_row(vec![
                        toggle.into(),
                        button_with_tooltip(
                            mode,
                            svg_icon_button(
                                mode,
                                pack,
                                UiIcon::Delete,
                                false,
                                15.0,
                                ButtonVariant::Ghost,
                                Some(AppMessage::Capture(CaptureMessage::DeleteTask(
                                    task.id.clone(),
                                ))),
                            ),
                            "Delete task",
                        ),
                    ])
                    .align_y(Alignment::Center)
                    .spacing(spacing::XS)
                    .width(Length::Fill),
                )
                .padding([spacing::XS, spacing::SM])
                .width(Length::Fill)
                .into()
            })
            .collect()
    };
    let tasks_count = if linked.is_empty() {
        None
    } else {
        Some(
            text(linked.len().to_string())
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .into(),
        )
    };
    let tasks = adw::preferences_group(mode, "Tasks", None, tasks_count, task_rows);

    let related_captures = app::related_captures(state, &capture.id);
    let related_rows: Vec<Element<'static, AppMessage>> = if related_captures.is_empty() {
        vec![
            container(
                text("Nothing related yet.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        ]
    } else {
        let total_related = related_captures.len();
        related_captures
            .iter()
            .enumerate()
            .map(|(idx, other)| {
                let is_sel = state.selected_capture.as_deref() == Some(other.id.as_str());
                button(
                    container(
                        Column::with_children(vec![
                            meta_row(mode, kind_title(other.kind), other.created_label.clone())
                                .into(),
                            text(display_capture_title(&other.title))
                                .font(UI_FONT_SEMIBOLD)
                                .size(typography::SMALL)
                                .color(parse_hex(tokens.text_primary))
                                .width(Length::Fill)
                                .into(),
                        ])
                        .spacing(2.0),
                    )
                    .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                    .width(Length::Fill),
                )
                .padding(0.0)
                .width(Length::Fill)
                .style(styles::adw_row_button_style_with_corners(
                    mode,
                    is_sel,
                    adw::row_corners(idx, total_related),
                ))
                .on_press(AppMessage::Capture(CaptureMessage::SelectCapture(
                    other.id.clone(),
                )))
                .into()
            })
            .collect()
    };
    let related = adw::preferences_group(mode, "Related", None, None, related_rows);

    let collection_rows: Vec<Element<'a, AppMessage>> = state
        .collections
        .iter()
        .map(|collection| {
            if collection.smart {
                let members = app::captures_in_collection(state, &collection.id).len();
                adw::action_row(
                    mode,
                    collection.name.clone(),
                    Some(
                        format!(
                            "rule '{}' · {} live · read-only",
                            collection.rule.as_deref().unwrap_or("auto"),
                            members
                        )
                        .into(),
                    ),
                    None,
                    None,
                )
            } else {
                let capture_id = capture.id.clone();
                let collection_id = collection.id.clone();
                adw::switch_row(
                    mode,
                    collection.name.clone(),
                    None,
                    capture.collection_ids.iter().any(|id| id == &collection_id),
                    None,
                    true,
                    move |_| {
                        AppMessage::Capture(CaptureMessage::ToggleCollectionMembership {
                            capture_id: capture_id.clone(),
                            collection_id: collection_id.clone(),
                        })
                    },
                )
            }
        })
        .collect();
    let collections = adw::preferences_group(mode, "Collections", None, None, collection_rows);

    let mut body_sections: Vec<Element<'a, AppMessage>> = Vec::new();
    if let Some(summary) = summary_card {
        body_sections.push(summary);
    }
    if let Some(tags) = tag_chips {
        body_sections.push(tags);
    }
    body_sections.push(original);
    body_sections.push(tasks);
    body_sections.push(related);
    if !state.collections.is_empty() {
        body_sections.push(collections);
    }

    let scroll = scrollable(
        container(Column::with_children(body_sections).spacing(spacing::MD))
            .padding(spacing::MD)
            .width(Length::Fill),
    )
    .direction(ScrollDirection::Vertical(styles::thin_scrollbar()))
    .style(styles::scrollable_style(mode))
    .width(Length::Fill)
    .height(Length::Fill);

    let mut shell = column![header].spacing(0.0);
    if !editing {
        shell = shell.push(action_bar).push(divider_subtle(mode));
    }
    shell
        .push(scroll)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ThemeMode, boot_with_theme, update};

    fn with_selection(mode: ThemeMode, capture_id: &str) -> AppState {
        let mut state = boot_with_theme(mode);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectCapture(capture_id.to_owned())),
        );
        state
    }

    #[test]
    fn inspector_constructs_for_every_capture_kind_across_both_themes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for id in [
                "0192f1a2-3b4c-4d5e-8f90-1234567890ab",
                "cap-voice-1",
                "cap-shot-1",
                "cap-web-1",
            ] {
                let state = with_selection(mode, id);
                let capture = app::selected_capture(&state).unwrap();
                let _element: Element<'_, AppMessage> = inspector(&state, capture);
            }
        }
    }

    #[test]
    fn inspector_preview_trigger_opens_lightbox_only_for_resolvable_assets() {
        // Slice 2B: the pure gate fires only when the capture's image asset
        // resolves, and dispatching the trigger raises the lightbox with the
        // capture's title and caption.
        let state = with_selection(ThemeMode::Light, "cap-shot-1");
        let capture = app::selected_capture(&state).expect("screenshot selected");
        let trigger = image_preview_trigger(capture).expect("preview trigger");
        let want_path = capture.image_asset.clone().expect("screenshot asset");
        let want_title = capture.title.clone();
        let want_caption = capture.image_caption.clone();
        let mut opened = state;
        update(&mut opened, trigger);
        let lightbox = opened
            .image_lightbox
            .clone()
            .expect("clicking the preview raises the lightbox");
        assert_eq!(lightbox.path, want_path);
        assert_eq!(lightbox.title, want_title);
        assert_eq!(lightbox.caption, want_caption);
        // A capture without an image asset offers no trigger at all.
        let voice = with_selection(ThemeMode::Light, "cap-voice-1");
        let voice_capture = app::selected_capture(&voice).unwrap();
        assert!(image_preview_trigger(voice_capture).is_none());
        // The clickable preview still constructs in both themes.
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let shot = with_selection(mode, "cap-shot-1");
            let shot_capture = app::selected_capture(&shot).unwrap();
            let _element: Element<'_, AppMessage> = inspector(&shot, shot_capture);
        }
    }

    #[test]
    fn inspector_surfaces_processing_discarded_screen_transcript_and_local_memo() {
        // AI-processing badge + discarded-screen caption + local transcript.
        let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        if let Some(capture) = state
            .captures
            .iter_mut()
            .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        {
            capture.ai_status = "processing".to_owned();
            capture.ai_discarded_image = true;
            capture.transcript = Some("  typed-once transcript line  ".to_owned());
        }
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut themed = with_selection(mode, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
            if let Some(capture) = themed
                .captures
                .iter_mut()
                .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
            {
                capture.ai_status = "processing".to_owned();
                capture.ai_discarded_image = true;
                capture.transcript = Some("  typed-once transcript line  ".to_owned());
            }
            let capture = app::selected_capture(&themed).unwrap();
            let _element: Element<'_, AppMessage> = inspector(&themed, capture);
        }
        assert!(state.captures.iter().any(|c| c.ai_discarded_image));

        // Whitespace-only transcripts stay hidden (no empty TRANSCRIPT panel).
        let mut blank = with_selection(ThemeMode::Light, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        if let Some(capture) = blank
            .captures
            .iter_mut()
            .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        {
            capture.transcript = Some("   ".to_owned());
        }
        let capture = app::selected_capture(&blank).unwrap();
        let _element: Element<'_, AppMessage> = inspector(&blank, capture);

        // A locally saved memo shows the honest local copy.
        let mut voice = with_selection(ThemeMode::Light, "cap-voice-1");
        if let Some(capture) = voice.captures.iter_mut().find(|c| c.id == "cap-voice-1") {
            capture.audio_path = Some("/tmp/media/memo.wav".to_owned());
            capture.audio_duration = Some("0:12".to_owned());
        }
        let capture = app::selected_capture(&voice).unwrap();
        assert!(capture.audio_path.is_some() && capture.audio_duration.is_some());
        let _element: Element<'_, AppMessage> = inspector(&voice, capture);
    }

    #[test]
    fn inspector_inline_player_constructs_across_idle_playing_and_paused_states() {
        // Slice 2A: the inline cpal player renders in all three transport
        // states (idle = nothing loaded, playing = live telemetry, paused =
        // held cursor, e.g. after EOF auto-pause) in both themes.
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut state = with_selection(mode, "cap-voice-1");
            if let Some(capture) = state.captures.iter_mut().find(|c| c.id == "cap-voice-1") {
                capture.audio_path = Some("/tmp/media/memo.wav".to_owned());
                capture.audio_duration = Some("0:12".to_owned());
            }
            let capture = app::selected_capture(&state).cloned().unwrap();

            // Idle: no take loaded.
            assert!(!state.audio_playback.is_active());
            let _: Element<'_, AppMessage> = inspector(&state, &capture);

            // Playing: the take is loaded and the frame poll advances it.
            state.audio_playback = app::AudioPlaybackState {
                playing: true,
                capture_id: Some("cap-voice-1".to_owned()),
                path: Some("/tmp/media/memo.wav".to_owned()),
                position_ms: 5_000,
                duration_ms: 12_000,
            };
            let _: Element<'_, AppMessage> = inspector(&state, &capture);

            // Paused at end of memo (EOF auto-pause keeps the cursor).
            state.audio_playback.playing = false;
            state.audio_playback.position_ms = 12_000;
            let _: Element<'_, AppMessage> = inspector(&state, &capture);

            // A different capture's take loaded: this memo shows idle state.
            state.audio_playback.capture_id =
                Some("0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned());
            let _: Element<'_, AppMessage> = inspector(&state, &capture);
        }
    }

    #[test]
    fn inspector_renders_after_membership_and_task_changes() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectCapture("cap-voice-1".to_owned())),
        );
        let collection_id = state.collections[1].id.clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleCollectionMembership {
                capture_id: "cap-voice-1".to_owned(),
                collection_id,
            }),
        );
        let task_id = state.tasks[0].id.clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleTaskComplete(task_id)),
        );
        let capture = app::selected_capture(&state).unwrap();
        let _element: Element<'_, AppMessage> = inspector(&state, capture);
    }

    #[test]
    fn inspector_with_motion_constructs_while_check_spring_draws_in() {
        let mut state = with_selection(ThemeMode::Light, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        let mut motion = MotionState::from_state(&state);
        if let Some(task) =
            app::tasks_for_capture(&state, "0192f1a2-3b4c-4d5e-8f90-1234567890ab").first()
        {
            let task_id = task.id.clone();
            update(
                &mut state,
                AppMessage::Capture(CaptureMessage::ToggleTaskComplete(task_id.clone())),
            );
            motion.sync_targets(&state);
            motion.tick_dt(1.0 / 60.0);
            assert!(
                motion.task_check_progress(&task_id) > 0.0,
                "linked-task check must be mid-draw-in"
            );
            let capture = app::selected_capture(&state).unwrap();
            let _element: Element<'_, AppMessage> = inspector_with_motion(&state, capture, &motion);
        }
        let capture = app::selected_capture(&state).unwrap();
        let _element: Element<'_, AppMessage> = inspector(&state, capture);
    }

    #[test]
    fn inspector_renders_smart_collections_read_only() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let state = with_selection(mode, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
            assert!(
                state.collections.iter().any(|c| c.smart),
                "sample workspace seeds a smart collection"
            );
            let _element: Element<'_, AppMessage> =
                inspector(&state, app::selected_capture(&state).unwrap());
        }

        // Untitled captures fall back to "(untitled)" and blank edit drafts
        // construct cleanly with Save disabled.
        let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        if let Some(capture) = state
            .captures
            .iter_mut()
            .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        {
            capture.title = "   ".to_owned();
        }
        assert_eq!(
            display_capture_title(&app::selected_capture(&state).unwrap().title),
            "(untitled)"
        );
        let capture = app::selected_capture(&state).unwrap();
        let _element: Element<'_, AppMessage> = inspector(&state, capture);
    }

    #[test]
    fn inspector_linked_task_delete_dispatch_removes_local_task() {
        let mut state = with_selection(ThemeMode::Dark, "cap-voice-1");
        let task = app::tasks_for_capture(&state, "cap-voice-1")
            .first()
            .expect("cap-voice-1 has a linked task")
            .id
            .clone();
        let capture = app::selected_capture(&state).unwrap();
        let _: Element<'_, AppMessage> = inspector(&state, capture);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::DeleteTask(task.clone())),
        );
        assert!(!state.tasks.iter().any(|t| t.id == task));
        let capture = app::selected_capture(&state).unwrap();
        let _element: Element<'_, AppMessage> = inspector(&state, capture);
    }

    #[test]
    fn inspector_tag_chips_render_in_every_theme_and_search_by_tag() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = with_selection(mode, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
            if let Some(capture) = state
                .captures
                .iter_mut()
                .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
            {
                capture.tags = vec!["design".to_owned(), "meeting".to_owned()];
            }
            let capture = app::selected_capture(&state).unwrap();
            let _element: Element<'_, AppMessage> = inspector(&state, capture);
        }
        // Untagged captures render without a chip row rather than an empty panel.
        let state = with_selection(ThemeMode::Light, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        let capture = app::selected_capture(&state).unwrap();
        assert!(capture.tags.is_empty(), "seeded captures start untagged");
        let _element: Element<'_, AppMessage> = inspector(&state, capture);
        // The chip's click message opens Spotlight prefilled with the tag.
        let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        update(&mut state, AppMessage::SearchByTag("design".to_owned()));
        assert!(state.search_overlay.search_open);
        assert_eq!(state.search_overlay.search_query, "design");
    }

    #[test]
    fn inspector_inline_edit_mode_constructs_saves_and_cancels() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut state = with_selection(mode, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
            update(
                &mut state,
                AppMessage::Capture(CaptureMessage::StartEditCapture(
                    "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
                )),
            );
            assert_eq!(
                state.inline_edit.editing_capture_id.as_deref(),
                Some("0192f1a2-3b4c-4d5e-8f90-1234567890ab")
            );
            let capture = app::selected_capture(&state).unwrap();
            let _element: Element<'_, AppMessage> = inspector(&state, capture);
        }

        // Typing edits the drafts; Save applies them to the capture.
        let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        let original_title = state
            .captures
            .iter()
            .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
            .unwrap()
            .title
            .clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::StartEditCapture(
                "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            )),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::EditTitleChanged("Renamed Note".to_owned())),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::EditBodyChanged("edited body".to_owned())),
        );
        let capture = app::selected_capture(&state).unwrap();
        let _: Element<'_, AppMessage> = inspector(&state, capture);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SaveCaptureEdit),
        );
        assert!(
            state.inline_edit.editing_capture_id.is_none(),
            "Save leaves edit mode"
        );
        let saved = state
            .captures
            .iter()
            .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
            .unwrap();
        assert_eq!(saved.title, "Renamed Note");
        assert_eq!(saved.body, "edited body");
        let _element: Element<'_, AppMessage> = inspector(&state, saved);

        // Cancel discards the drafts and exits edit mode untouched.
        let mut cancel = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        update(
            &mut cancel,
            AppMessage::Capture(CaptureMessage::StartEditCapture(
                "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            )),
        );
        update(
            &mut cancel,
            AppMessage::Capture(CaptureMessage::EditTitleChanged("Discarded".to_owned())),
        );
        update(
            &mut cancel,
            AppMessage::Capture(CaptureMessage::CancelCaptureEdit),
        );
        assert!(cancel.inline_edit.editing_capture_id.is_none());
        let untouched = cancel
            .captures
            .iter()
            .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
            .unwrap();
        assert_eq!(untouched.title, original_title);
        let _element: Element<'_, AppMessage> = inspector(&cancel, untouched);
    }

    #[test]
    fn inspector_move_to_trash_dispatches_trash_capture() {
        // The destructive row is the soft delete: Move to Trash -> TrashCapture.
        let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        let capture = app::selected_capture(&state).unwrap();
        let _: Element<'_, AppMessage> = inspector(&state, capture);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::TrashCapture(
                "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            )),
        );
        assert!(
            state
                .captures
                .iter()
                .all(|c| c.id != "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        );
        assert!(
            state
                .trashed_captures
                .iter()
                .any(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        );
        assert!(
            state
                .trashed_captures
                .iter()
                .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
                .unwrap()
                .deleted_at
                .is_some(),
            "Trash carries a deleted_at stamp for the 30-day countdown"
        );
    }
}
