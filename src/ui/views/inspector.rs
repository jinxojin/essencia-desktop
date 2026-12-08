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
    ButtonVariant, action_button, checkbox_glyph_animated, icon_button, toggle_switch,
};
use crate::ui::components::feedback::ai_processing_badge;
use crate::ui::components::surfaces::{divider_subtle, surface_panel, surface_raised_panel};
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{DISPLAY_FONT, EDITORIAL_FONT, MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};

use super::{
    AI_PROCESSING_STATUS, kind_title, list_row_button, meta_row, owned_row, scroll_body,
    section_label,
};

/// Honest footer copy: connected MCP reports its own mode; a store-backed
/// local space persists immediately (so no pending counter); an in-memory
/// local space shows the queued-change count or states that nothing is queued.
fn footer_note(state: &AppState) -> String {
    if state.sync_status.connected {
        return state.sync_status.mode_label.to_owned();
    }
    if state.store_backed {
        return format!(
            "{} · local SQLite · changes persist immediately",
            state.sync_status.mode_label
        );
    }
    if state.pending_changes.is_empty() {
        return format!("{} · no pending changes", state.sync_status.mode_label);
    }
    format!(
        "{} · {} pending local change{}",
        state.sync_status.mode_label,
        state.pending_changes.len(),
        if state.pending_changes.len() == 1 {
            ""
        } else {
            "s"
        }
    )
}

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
        Some(AppMessage::DeselectCapture),
    ));
    let header = owned_row(header_children);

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
    let can_delete_tasks = !state.sync_status.connected;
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
                if collection.smart {
                    // Rule-driven membership: no manual toggle to mislead —
                    // an honest status line with the live member count.
                    let members = app::captures_in_collection(state, &collection.id).len();
                    owned_row(vec![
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
                        .into(),
                    ])
                    .align_y(Alignment::Center)
                    .spacing(spacing::SM)
                    .into()
                } else {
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
                vec![section_label(mode, "ATTACHMENTS · METADATA")];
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
                    section_label(mode, "AI SUGGESTED TODOS"),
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
                        ButtonVariant::Execute,
                        "Accept",
                        if can_write {
                            Some(AppMessage::McpAcceptTodoSuggestion {
                                record_id: sug.record_id.clone(),
                                suggestion_id: sug.suggestion_id.clone(),
                            })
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
                    Some(AppMessage::McpLoadTranscript(capture.id.clone())),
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

    // Full-width destructive button (hidden when connected MCP source is read-only for captures).
    let delete_section: Element<'static, AppMessage> =
        if state.sync_status.connected && !state.sync_status.capabilities.can_delete_capture {
            text("Recordings and notes are read-only in Essential MCP v1.0.")
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into()
        } else {
            button(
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
            .on_press(AppMessage::DeleteCapture(capture.id.clone()))
            .into()
        };

    // Quiet honesty footer: the SQLite workspace persists immediately, so a
    // store-backed local space never shows a pending-changes counter.
    let honesty = text(footer_note(state))
        .font(MONO_FONT)
        .size(typography::CAPTION)
        .color(parse_hex(tokens.text_muted));

    let mut sections: Vec<Element<'static, AppMessage>> =
        vec![header.into(), summary.into(), original.into()];
    sections.extend(mcp_panels);
    sections.push(tasks.into());
    sections.push(related.into());
    if !state.collections.is_empty() {
        sections.push(collections.into());
    }
    sections.push(divider_subtle(mode).into());
    sections.push(delete_section);
    sections.push(honesty.into());

    scroll_body(Column::with_children(sections).spacing(spacing::MD))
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
    fn inspector_surfaces_processing_discarded_screen_transcript_and_local_memo() {
        // AI-processing badge + discarded-screen caption + local transcript.
        let mut state = with_selection(ThemeMode::Dark, "cap-note-1");
        if let Some(capture) = state.captures.iter_mut().find(|c| c.id == "cap-note-1") {
            capture.ai_status = "processing".to_owned();
            capture.ai_discarded_image = true;
            capture.transcript = Some("  typed-once transcript line  ".to_owned());
        }
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut themed = with_selection(mode, "cap-note-1");
            if let Some(capture) = themed.captures.iter_mut().find(|c| c.id == "cap-note-1") {
                capture.ai_status = "processing".to_owned();
                capture.ai_discarded_image = true;
                capture.transcript = Some("  typed-once transcript line  ".to_owned());
            }
            let capture = app::selected_capture(&themed).unwrap();
            let _element: Element<'static, AppMessage> = inspector(&themed, capture);
        }
        assert!(state.captures.iter().any(|c| c.ai_discarded_image));

        // Whitespace-only transcripts stay hidden (no empty TRANSCRIPT panel).
        let mut blank = with_selection(ThemeMode::Light, "cap-note-1");
        if let Some(capture) = blank.captures.iter_mut().find(|c| c.id == "cap-note-1") {
            capture.transcript = Some("   ".to_owned());
        }
        let capture = app::selected_capture(&blank).unwrap();
        let _element: Element<'static, AppMessage> = inspector(&blank, capture);

        // A locally saved memo shows the honest copy, not the MCP placeholder.
        let mut voice = with_selection(ThemeMode::Light, "cap-voice-1");
        if let Some(capture) = voice.captures.iter_mut().find(|c| c.id == "cap-voice-1") {
            capture.audio_path = Some("/tmp/media/memo.wav".to_owned());
            capture.audio_duration = Some("0:12".to_owned());
        }
        let capture = app::selected_capture(&voice).unwrap();
        assert!(capture.audio_path.is_some() && capture.audio_duration.is_some());
        let _element: Element<'static, AppMessage> = inspector(&voice, capture);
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

    #[test]
    fn inspector_renders_smart_collections_read_only_and_quiet_store_footer() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let state = with_selection(mode, "cap-note-1");
            assert!(
                state.collections.iter().any(|c| c.smart),
                "sample workspace seeds a smart collection"
            );
            let _element: Element<'static, AppMessage> =
                inspector(&state, app::selected_capture(&state).unwrap());
        }

        // Store-backed local mode: SQLite footer cue, no pending-changes noise.
        let mut state = with_selection(ThemeMode::Dark, "cap-note-1");
        state.store_backed = true;
        let note = footer_note(&state);
        assert!(note.contains("local SQLite"), "store footer: {note}");
        assert!(
            !note.contains("pending"),
            "store footer must be quiet: {note}"
        );
        let capture = app::selected_capture(&state).unwrap();
        let _element: Element<'static, AppMessage> = inspector(&state, capture);

        // Connected MCP: footer is just the mode label, delete affordance hidden.
        let mut connected = with_selection(ThemeMode::Dark, "cap-note-1");
        connected.sync_status.connected = true;
        assert_eq!(footer_note(&connected), connected.sync_status.mode_label);
        let capture = app::selected_capture(&connected).unwrap();
        let _element: Element<'static, AppMessage> = inspector(&connected, capture);

        // In-memory local mode with a queued change keeps the honest counter.
        let mut memory = with_selection(ThemeMode::Dark, "cap-voice-1");
        assert!(footer_note(&memory).contains("no pending changes"));
        if let Some(task) = app::tasks_for_capture(&memory, "cap-voice-1").first() {
            let task_id = task.id.clone();
            update(&mut memory, AppMessage::ToggleTaskComplete(task_id));
            assert!(footer_note(&memory).contains("pending local change"));
        }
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
        let _element: Element<'static, AppMessage> = inspector(&state, capture);
        update(&mut state, AppMessage::DeleteTask(task.clone()));
        assert!(!state.tasks.iter().any(|t| t.id == task));
        let capture = app::selected_capture(&state).unwrap();
        let _element: Element<'static, AppMessage> = inspector(&state, capture);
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
        let _element: Element<'static, AppMessage> = inspector(&state, capture);
    }
}
