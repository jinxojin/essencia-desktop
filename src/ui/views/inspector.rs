//! Right-side Detail Inspector (Task 4D): selected capture summary, original
//! content, honest media cues, extracted links, linked tasks, collection
//! membership toggles, related captures, and the neutral Edit/Trash icon
//! action pair (soft delete, never red).
//!
//! Never renders fabricated screenshot pixels or fake audio playback — voice
//! memos show a duration cue, screenshots show a bordered frame with the
//! caption text, web captures show real domains.

use iced::ContentFit;
use iced::widget::{Column, Row, Space, button, column, container, image, slider, text};
use iced::{Alignment, Element, Length};

use crate::app::{
    self, AppMessage, AppState, Capture, CaptureKind, CaptureMessage, McpMessage, TaskStatus,
    ThemeMode, format_mm_ss,
};
use crate::ui::components::controls::{
    ButtonVariant, action_button, button_with_tooltip, checkbox_glyph_animated, clickable_chip,
    edit_icon_button, icon_button, labeled_input, toggle_switch, trash_icon_button,
};
use crate::ui::components::feedback::ai_processing_badge;
use crate::ui::components::surfaces::{divider_subtle, surface_panel, surface_raised_panel};
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};

use super::{
    AI_PROCESSING_STATUS, kind_title, list_row_button, meta_row, owned_row, scroll_body,
    section_label,
};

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

/// Honest footer copy — never echoes `sync_status.mode_label`, which lives
/// only in the Sidebar brand header and Settings → Integrations
/// (DESIGN_SYSTEM rule 8). A connected MCP reports its own connection
/// truth; a store-backed local space persists immediately; an in-memory
/// local space states that changes stay in this session.
fn footer_note(state: &AppState) -> String {
    if state.sync_status.connected {
        return "Connected to Essential Space MCP".to_owned();
    }
    if state.store_backed {
        return "local SQLite · changes persist immediately".to_owned();
    }
    "local space · changes stay in this session".to_owned()
}

/// The inspector body for a selected capture. Settled-form delegation of
/// [`inspector_with_motion`] — checkbox endpoints render exactly as before.
/// The element borrows `state` because inline editing mounts `text_input`s
/// bound to the title/body drafts living in [`AppState`].
pub fn inspector<'a>(state: &'a AppState, capture: &Capture) -> Element<'a, AppMessage> {
    inspector_with_motion(state, capture, &MotionState::from_state(state))
}

/// Inline voice memo player (slice 2A), stacked in two rows for the narrow
/// 340px inspector: Row 1 carries the Play/Pause button and the monospace
/// `MM:SS / MM:SS` readout behind a Fill spacer, Row 2 the full-width seek
/// slider whose drags send [`AppMessage::AudioSeek`]. Rendered only for
/// captures with a locally saved WAV; position and total mirror
/// [`AppState::audio_playback`], which the frame loop reconciles against the
/// live cpal telemetry. Style comes exclusively from [`styles::audio_seek_style`]
/// — no inline style closures, hex literals, shadows, or gradients.
fn voice_memo_player(
    mode: ThemeMode,
    state: &AppState,
    capture: &Capture,
    path: &str,
) -> Column<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let loaded = state.audio_playback.path.as_deref() == Some(path)
        && state.audio_playback.capture_id.as_deref() == Some(capture.id.as_str());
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
                action_button(
                    mode,
                    if playing {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Primary
                    },
                    if playing { "Pause" } else { "Play" },
                    Some(AppMessage::Capture(CaptureMessage::AudioTogglePlay {
                        capture_id: capture.id.clone(),
                        path: path.to_owned(),
                    })),
                )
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
/// `MotionState::task_check_progress`. While `state.editing_capture_id`
/// matches this capture, the ORIGINAL panel becomes an inline editor: title
/// and body `text_input`s bound to the core drafts, Save (`Primary`) and
/// Cancel (`Ghost`) — no second Execute fill anywhere in the region.
pub fn inspector_with_motion<'a>(
    state: &'a AppState,
    capture: &Capture,
    motion: &MotionState,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let editing = state.inline_edit.editing_capture_id.as_deref() == Some(capture.id.as_str());

    let mut header_children: Vec<Element<'static, AppMessage>> =
        vec![section_label(mode, "DETAIL")];
    if capture.ai_status == AI_PROCESSING_STATUS {
        header_children.push(ai_processing_badge(mode, "AI PROCESSING"));
    }
    header_children.push(container(text("")).width(Length::Fill).into());
    header_children.push(icon_button(
        mode,
        ButtonVariant::Ghost,
        "×",
        "Close",
        Some(AppMessage::Capture(CaptureMessage::DeselectCapture)),
    ));
    let header = owned_row(header_children);

    let summary = surface_raised_panel(
        mode,
        text(capture.summary.clone().to_uppercase())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::MD)
            .color(parse_hex(tokens.text_display))
            .width(Length::Fill),
    )
    .width(Length::Fill);

    // Compact monochrome tag chip row (Slice 3B): clicking a chip opens the
    // Spotlight Search overlay prefilled with that tag. Empty tag lists
    // render nothing rather than an empty panel.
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
        Some(
            surface_panel(
                mode,
                column![
                    section_label(mode, "TAGS"),
                    Row::with_children(chips).spacing(spacing::XS).wrap()
                ]
                .spacing(spacing::XS),
            )
            .width(Length::Fill)
            .into(),
        )
    };

    // Inline edit mode (Slice 3): the ORIGINAL panel swaps to title/body
    // fields bound to the core drafts — Save applies + persists, Cancel
    // discards. No Execute fill: this is a routine edit, monochrome Primary.
    let original: Element<'a, AppMessage> = if editing {
        surface_panel(
            mode,
            column![
                section_label(mode, "EDIT CAPTURE"),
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
                    action_button(
                        mode,
                        ButtonVariant::Primary,
                        "Save",
                        Some(AppMessage::Capture(CaptureMessage::SaveCaptureEdit)),
                    )
                    .into(),
                    action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "Cancel",
                        Some(AppMessage::Capture(CaptureMessage::CancelCaptureEdit)),
                    )
                    .into(),
                ])
                .spacing(spacing::SM),
            ]
            .spacing(spacing::SM),
        )
        .width(Length::Fill)
        .into()
    } else {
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
                .font(UI_FONT_SEMIBOLD)
                .size(typography::MD)
                .color(parse_hex(tokens.text_display))
                .width(Length::Fill),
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
        if capture.ai_discarded_image {
            original = original.push(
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
            original = original.push(section_label(mode, "TRANSCRIPT"));
            original = original.push(
                text(transcript.to_owned())
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill),
            );
        }
        if let Some(duration) = &capture.audio_duration {
            // A local WAV memo copied into the media directory plays honestly:
            // say it is saved locally instead of blaming a missing MCP server.
            let cue = if capture.audio_path.is_some() {
                format!("{duration} voice memo · saved locally")
            } else if state.sync_status.connected {
                format!("{duration} recording · audio download not exposed by Essential MCP v1.0")
            } else {
                format!("{duration} voice memo · audio playback needs an MCP server")
            };
            original = original.push(
                text(cue)
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill),
            );
        }
        if let Some(path) = &capture.audio_path {
            original = original.push(voice_memo_player(mode, state, capture, path));
        }
        if let Some(trigger) = image_preview_trigger(capture)
            && let Some(handle) = capture
                .image_asset
                .as_deref()
                .and_then(super::media::sample_image_handle)
        {
            // Slice 2B: the preview is a clean ghost button — clicking it raises
            // the centered image lightbox. Zero inline Style closures: the frame
            // rides on `media_frame_style`, the button on `ghost_button`, and
            // Phase 7 adds the standard `View full image` hover tooltip so the
            // media-only control carries a text label like every icon button.
            let preview = container(
                image(handle)
                    .width(Length::Fill)
                    .height(Length::Fixed(220.0))
                    .content_fit(ContentFit::Contain),
            )
            .style(styles::media_frame_style(mode));
            original = original.push(button_with_tooltip(
                mode,
                button(preview)
                    .width(Length::Fill)
                    .padding(0)
                    .style(styles::ghost_button(mode))
                    .on_press(trigger)
                    .into(),
                "View full image",
            ));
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
                        .font(UI_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_secondary))
                        .width(Length::Fill),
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
        original.into()
    };

    let linked: Vec<&crate::app::SpaceTask> = app::tasks_for_capture(state, &capture.id);
    let can_delete_tasks = !state.sync_status.connected;
    // Narrow panel: an empty LINKED TASKS card populates a quiet honest line
    // instead of rendering a hollow header-only panel.
    let task_rows: Vec<Element<'static, AppMessage>> = if linked.is_empty() {
        vec![
            text("No tasks linked to this capture.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
        ]
    } else {
        linked
            .iter()
            .enumerate()
            .map(|(index, task)| {
                let completed = task.status == TaskStatus::Completed;
                let ink = parse_hex(if completed {
                    tokens.text_muted
                } else {
                    tokens.text_primary
                });
                // Narrow panel: the MONO due label stacks below the
                // checkbox+title line, indented one `md`, instead of
                // crowding the row's right edge.
                let row = list_row_button(
                    mode,
                    false,
                    Column::with_children(vec![
                        Row::with_children(vec![
                            checkbox_glyph_animated(mode, motion.task_check_progress(&task.id)),
                            text(task.title.clone())
                                .font(UI_FONT)
                                .size(typography::BODY)
                                .color(ink)
                                .width(Length::Fill)
                                .into(),
                        ])
                        .align_y(Alignment::Center)
                        .spacing(spacing::MD)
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
                            left: spacing::MD,
                        })
                        .into(),
                    ])
                    .spacing(spacing::XS),
                    Some(AppMessage::Capture(CaptureMessage::ToggleTaskComplete(
                        task.id.clone(),
                    ))),
                );
                let row = if can_delete_tasks {
                    owned_row(vec![
                        row,
                        icon_button(
                            mode,
                            ButtonVariant::Ghost,
                            "×",
                            "Delete task",
                            Some(AppMessage::Capture(CaptureMessage::DeleteTask(
                                task.id.clone(),
                            ))),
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
            })
            .collect()
    };
    let tasks = Column::with_children(
        std::iter::once(section_label(mode, "LINKED TASKS"))
            .chain(task_rows)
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
                .width(Length::Fill)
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
                    Some(AppMessage::Capture(CaptureMessage::SelectCapture(
                        other.id.clone(),
                    ))),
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
                if collection.smart {
                    // Rule-driven membership: no manual toggle to mislead —
                    // an honest status line with the live member count,
                    // stacked below the name for the narrow panel.
                    let members = app::captures_in_collection(state, &collection.id).len();
                    Column::with_children(vec![
                        text(collection.name.clone())
                            .font(UI_FONT_SEMIBOLD)
                            .size(typography::SMALL)
                            .color(parse_hex(tokens.text_primary))
                            .width(Length::Fill)
                            .into(),
                        text(format!(
                            "rule '{}' · {} live · read-only",
                            collection.rule.as_deref().unwrap_or("auto"),
                            members
                        ))
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted))
                        .width(Length::Fill)
                        .into(),
                    ])
                    .spacing(spacing::XS)
                    .width(Length::Fill)
                    .into()
                } else {
                    let capture_id = capture.id.clone();
                    let collection_id = collection.id.clone();
                    toggle_switch(
                        mode,
                        collection.name.clone(),
                        capture.collection_ids.iter().any(|id| id == &collection_id),
                        move |_| {
                            AppMessage::Capture(CaptureMessage::ToggleCollectionMembership {
                                capture_id: capture_id.clone(),
                                collection_id: collection_id.clone(),
                            })
                        },
                    )
                    .width(Length::Fill)
                    .into()
                }
            }))
            .collect::<Vec<Element<AppMessage>>>(),
    )
    .spacing(spacing::XS);
    let collections = surface_panel(mode, collections).width(Length::Fill);

    let detail_opt = state.capture_details.get(&capture.id);
    let mut mcp_panels: Vec<Element<'static, AppMessage>> = Vec::new();
    if let Some(detail) = detail_opt {
        if detail.loading {
            mcp_panels.push(
                surface_panel(
                    mode,
                    text("Loading full detail from Essential MCP…")
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted))
                        .width(Length::Fill),
                )
                .width(Length::Fill)
                .into(),
            );
        }
        if !detail.key_points.is_empty() {
            let mut items: Vec<Element<'static, AppMessage>> =
                vec![section_label(mode, "KEY POINTS")];
            items.extend(detail.key_points.iter().map(|pt| {
                text(format!("• {pt}"))
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill)
                    .into()
            }));
            mcp_panels.push(
                surface_panel(mode, Column::with_children(items).spacing(spacing::XS))
                    .width(Length::Fill)
                    .into(),
            );
        }
        if !detail.attachments.is_empty() {
            let mut items: Vec<Element<'static, AppMessage>> =
                vec![section_label(mode, "ATTACHMENTS")];
            items.extend(detail.attachments.iter().map(|att| {
                text(att.clone())
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill)
                    .into()
            }));
            mcp_panels.push(
                surface_panel(mode, Column::with_children(items).spacing(spacing::XS))
                    .width(Length::Fill)
                    .into(),
            );
        }
        if !detail.todo_suggestions.is_empty() {
            let can_write = state.sync_status.capabilities.can_write_todos;
            let mut items: Vec<Element<'static, AppMessage>> = vec![
                Row::with_children(vec![
                    section_label(mode, "SUGGESTED TASKS"),
                    ai_processing_badge(mode, "AI SUGGESTED"),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .into(),
            ];
            for sug in &detail.todo_suggestions {
                let row = Row::with_children(vec![
                    column![
                        text(sug.content.clone())
                            .font(UI_FONT)
                            .size(typography::SMALL)
                            .color(parse_hex(tokens.text_primary))
                            .width(Length::Fill),
                        text(sug.due_label.clone())
                            .font(MONO_FONT)
                            .size(typography::CAPTION)
                            .color(parse_hex(tokens.text_muted)),
                    ]
                    .spacing(spacing::XS)
                    .width(Length::Fill)
                    .into(),
                    action_button(
                        mode,
                        ButtonVariant::Primary,
                        "Accept",
                        if can_write {
                            Some(AppMessage::Mcp(McpMessage::McpAcceptTodoSuggestion {
                                record_id: sug.record_id.clone(),
                                suggestion_id: sug.suggestion_id.clone(),
                            }))
                        } else {
                            None
                        },
                    )
                    .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM);
                items.push(row.into());
            }
            mcp_panels.push(
                surface_panel(mode, Column::with_children(items).spacing(spacing::SM))
                    .width(Length::Fill)
                    .into(),
            );
        }
    }

    if state.sync_status.connected
        && capture.kind == CaptureKind::Voice
        && state.sync_status.capabilities.can_read_records
    {
        let mut items: Vec<Element<'static, AppMessage>> = vec![section_label(mode, "TRANSCRIPT")];
        let loading_tx = detail_opt.is_some_and(|d| d.loading_transcript);
        let has_more = detail_opt.is_some_and(|d| d.transcript_has_more);
        let existing = detail_opt.and_then(|d| d.transcript.as_ref());
        if let Some(tx) = existing {
            items.push(
                text(tx.clone())
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill)
                    .into(),
            );
        }
        if loading_tx {
            items.push(
                text("Loading transcript passage…")
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .into(),
            );
        } else if existing.is_none() || has_more {
            let label = if existing.is_none() {
                "Load transcript"
            } else {
                "Load next passage"
            };
            items.push(
                action_button(
                    mode,
                    ButtonVariant::Secondary,
                    label,
                    Some(AppMessage::Mcp(McpMessage::McpLoadTranscript(
                        capture.id.clone(),
                    ))),
                )
                .into(),
            );
        }
        mcp_panels.push(
            surface_panel(mode, Column::with_children(items).spacing(spacing::SM))
                .width(Length::Fill)
                .into(),
        );
    }

    // Slice 3 (UI polish): the soft-delete region is a neutral side-by-side
    // icon pair — pencil `Edit capture` on the LEFT, bin `Move to Trash`
    // beside it. Trash is reversible (`TrashCapture`, 30-day undo window;
    // permanent purge lives in the Trash view), so neither button carries
    // the red `Destructive` fill. Hidden while the inline editor is open
    // (don't trash mid-edit); a read-only MCP source swaps the bin for an
    // honest read-only note while Edit stays available (local editing).
    let mut action_children: Vec<Element<'static, AppMessage>> = vec![edit_icon_button(
        mode,
        Some(AppMessage::Capture(CaptureMessage::StartEditCapture(
            capture.id.clone(),
        ))),
    )];
    if state.sync_status.connected && !state.sync_status.capabilities.can_delete_capture {
        action_children.push(
            text("Recordings and notes are read-only in Essential MCP v1.0.")
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
        );
    } else {
        action_children.push(trash_icon_button(
            mode,
            Some(AppMessage::Capture(CaptureMessage::TrashCapture(
                capture.id.clone(),
            ))),
        ));
    }
    let delete_section: Element<'static, AppMessage> = container(
        Row::with_children(action_children)
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .into();

    // Quiet honesty footer: never echoes the sync mode label
    // (DESIGN_SYSTEM rule 8).
    let honesty = text(footer_note(state))
        .font(MONO_FONT)
        .size(typography::CAPTION)
        .color(parse_hex(tokens.text_muted))
        .width(Length::Fill);

    let mut sections: Vec<Element<'a, AppMessage>> = vec![header.into(), summary.into()];
    if let Some(tags) = tag_chips {
        sections.push(tags);
    }
    sections.push(original);
    sections.extend(mcp_panels);
    sections.push(tasks.into());
    sections.push(related.into());
    if !state.collections.is_empty() {
        sections.push(collections.into());
    }
    if !editing {
        sections.push(divider_subtle(mode).into());
        sections.push(delete_section);
    }
    sections.push(honesty.into());

    scroll_body(Column::with_children(sections).spacing(spacing::MD))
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

        // A locally saved memo shows the honest copy, not the MCP placeholder.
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
    fn inspector_renders_smart_collections_read_only_and_quiet_store_footer() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let state = with_selection(mode, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
            assert!(
                state.collections.iter().any(|c| c.smart),
                "sample workspace seeds a smart collection"
            );
            let _element: Element<'_, AppMessage> =
                inspector(&state, app::selected_capture(&state).unwrap());
        }

        // Store-backed local mode: SQLite footer cue.
        let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        state.store_backed = true;
        let note = footer_note(&state);
        assert!(note.contains("local SQLite"), "store footer: {note}");
        assert!(
            !note.contains("pending"),
            "store footer must be quiet: {note}"
        );
        let capture = app::selected_capture(&state).unwrap();
        let _element: Element<'_, AppMessage> = inspector(&state, capture);

        // Connected MCP: the footer states the connection truth without
        // echoing the sync mode label (rule 8); delete affordance hidden.
        let mut connected = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        connected.sync_status.connected = true;
        let connected_note = footer_note(&connected);
        assert_eq!(connected_note, "Connected to Essential Space MCP");
        assert!(
            !connected_note.contains(connected.sync_status.mode_label),
            "footer must not duplicate the sync mode label: {connected_note}"
        );
        let capture = app::selected_capture(&connected).unwrap();
        let _element: Element<'_, AppMessage> = inspector(&connected, capture);

        // In-memory local mode states that changes stay in this session.
        let memory = with_selection(ThemeMode::Dark, "cap-voice-1");
        assert_eq!(
            footer_note(&memory),
            "local space · changes stay in this session"
        );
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
    fn inspector_renders_mcp_key_points_suggestions_and_transcript() {
        use crate::app::{CaptureDetail, TodoSuggestion};
        let mut state = with_selection(ThemeMode::Dark, "cap-voice-1");
        state.sync_status.connected = true;
        state.sync_status.capabilities.can_read_records = true;
        state.sync_status.capabilities.can_write_todos = true;
        state.sync_status.capabilities.can_delete_capture = false;
        state.capture_details.insert(
            "cap-voice-1".to_owned(),
            CaptureDetail {
                loading: false,
                loaded: true,
                key_points: vec!["Ship OAuth PKCE".to_owned()],
                attachments: vec!["notes.pdf (application/pdf)".to_owned()],
                todo_suggestions: vec![TodoSuggestion {
                    suggestion_id: "sug-1".to_owned(),
                    record_id: "cap-voice-1".to_owned(),
                    content: "Accept AI suggestion".to_owned(),
                    priority: Some("HIGH".to_owned()),
                    due_label: "Tomorrow".to_owned(),
                }],
                transcript: Some("Sample transcript passage.".to_owned()),
                transcript_next_offset: Some(26),
                transcript_has_more: true,
                loading_transcript: false,
            },
        );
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
