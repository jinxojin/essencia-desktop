//! Modal + search destinations (Task 4D; split out of `secondary` in Task 4I-2):
//! the Search routing page, the Spotlight search dialog overlay, the Quick
//! Capture composer card, and the centered image lightbox. Dialog chrome comes
//! from Layer 2 (`components::*`, `styles::*`) — no inline style closures.

use crate::app::{
    self, AppMessage, AppState, Capture, CaptureKind, CaptureMessage, ImageLightboxState,
    SpaceTask, TaskStatus, VoiceCaptureMode,
};
use crate::ui::components::adw;
use crate::ui::components::controls::{
    ButtonVariant, action_button, button_with_tooltip, checkbox_glyph_animated_pack,
    clickable_chip, icon_label_button, labeled_input, modal_close_control_pack, quiet_text_button,
    search_icon_pack, svg_icon, svg_icon_button,
};
use crate::ui::components::feedback::empty_state_with_mascot;
use crate::ui::components::surfaces::{adw_media_frame, divider_subtle};
use crate::ui::icons::{PicaPose, UiIcon, pica_brand_bytes};
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use iced::widget::scrollable::Direction as ScrollDirection;
use iced::widget::{
    Column, Row, Space, column, container, image, mouse_area, opaque, scrollable, svg,
    svg::Handle as SvgHandle, text, text_input,
};
use iced::{Alignment, ContentFit, Element, Length, Padding};

use super::media;
use super::{CONTENT_MAX_WIDTH, kind_title, list_row_button, section_label};

/// Maps a capture kind to its pack-aware [`UiIcon`] glyph for search results.
fn capture_kind_icon(kind: CaptureKind) -> UiIcon {
    match kind {
        CaptureKind::Note => UiIcon::Edit,
        CaptureKind::Voice => UiIcon::Microphone,
        CaptureKind::Screenshot => UiIcon::ShareImage,
        CaptureKind::Web => UiIcon::Api,
    }
}

/// Display title for a capture, falling back to `"(untitled)"` when blank.
fn display_capture_title(title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        "(untitled)".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Search: one input filters captures and tasks across the local library.
/// Settled-frame delegation of [`search_with_mascot`].
pub fn search(state: &AppState) -> Element<'_, AppMessage> {
    search_with_mascot(state, 0)
}

/// Search view carrying the active Pica mascot animation frame (`0..=2`).
pub fn search_with_mascot(state: &AppState, mascot_frame: u8) -> Element<'_, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let query = state.search_overlay.search_query.clone();

    let input = container(labeled_input(
        mode,
        "SEARCH",
        "Search captures, notes, transcripts, tasks…",
        &state.search_overlay.search_query,
        AppMessage::SearchQueryChanged,
        None,
        true,
    ))
    .width(Length::Fill);

    let capture_hits = app::search_captures(state, &query);
    let task_hits = app::search_tasks(state, &query);

    let mut sections: Vec<Element<'static, AppMessage>> = Vec::new();
    if query.is_empty() {
        sections.push(adw::status_page(
            mode,
            PicaPose::Search,
            mascot_frame,
            "Search is idle",
            "Enter a few characters to filter your captures and tasks.",
            None,
        ));
    } else if capture_hits.is_empty() && task_hits.is_empty() {
        sections.push(adw::status_page(
            mode,
            PicaPose::Search,
            mascot_frame,
            "No matches",
            "Nothing matches that query. Try another word or capture kind.",
            None,
        ));
    } else {
        if !capture_hits.is_empty() {
            let cap_count = format!(
                "{} HIT{}",
                capture_hits.len(),
                if capture_hits.len() == 1 { "" } else { "S" }
            );
            let cap_total = capture_hits.len();
            let cap_rows: Vec<Element<'static, AppMessage>> = capture_hits
                .iter()
                .enumerate()
                .map(|(idx, capture)| {
                    let selected = state.selected_capture.as_deref() == Some(capture.id.as_str());
                    let subtitle = if capture.summary.trim().is_empty() {
                        None
                    } else {
                        Some(capture.summary.clone().into())
                    };
                    adw::action_row_button(
                        mode,
                        display_capture_title(&capture.title),
                        subtitle,
                        Some(svg_icon(
                            pack,
                            capture_kind_icon(capture.kind),
                            false,
                            15.0,
                            parse_hex(tokens.text_secondary),
                        )),
                        Some(
                            text(kind_title(capture.kind).to_uppercase())
                                .font(MONO_FONT)
                                .size(typography::CAPTION)
                                .color(parse_hex(tokens.text_muted))
                                .align_y(Alignment::Center)
                                .into(),
                        ),
                        selected,
                        adw::row_corners(idx, cap_total),
                        Some(AppMessage::OpenSearchResult(capture.id.clone())),
                    )
                })
                .collect();
            sections.push(adw::preferences_group(
                mode,
                "Captures",
                None,
                Some(
                    text(cap_count)
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted))
                        .into(),
                ),
                cap_rows,
            ));
        }

        if !task_hits.is_empty() {
            let task_count = format!(
                "{} HIT{}",
                task_hits.len(),
                if task_hits.len() == 1 { "" } else { "S" }
            );
            let task_total = task_hits.len();
            let task_rows: Vec<Element<'static, AppMessage>> = task_hits
                .iter()
                .enumerate()
                .map(|(idx, task)| {
                    let completed = task.status == TaskStatus::Completed;
                    let due_ink = parse_hex(if task.status == TaskStatus::Overdue {
                        tokens.error
                    } else {
                        tokens.text_muted
                    });
                    adw::action_row_button(
                        mode,
                        task.title.clone(),
                        None,
                        Some(svg_icon(
                            pack,
                            UiIcon::Check,
                            false,
                            14.0,
                            parse_hex(if completed {
                                tokens.text_primary
                            } else {
                                tokens.text_muted
                            }),
                        )),
                        Some(
                            text(task.due_label.clone())
                                .font(MONO_FONT)
                                .size(typography::CAPTION)
                                .color(due_ink)
                                .align_y(Alignment::Center)
                                .into(),
                        ),
                        false,
                        adw::row_corners(idx, task_total),
                        task.capture_id
                            .as_ref()
                            .map(|cid| AppMessage::OpenSearchResult(cid.clone())),
                    )
                })
                .collect();
            sections.push(adw::preferences_group(
                mode,
                "Tasks",
                None,
                Some(
                    text(task_count)
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted))
                        .into(),
                ),
                task_rows,
            ));
        }
    }

    column![
        adw::header_bar(mode, "Search", None, None),
        adw::clamp_scroll(
            mode,
            CONTENT_MAX_WIDTH,
            column![input, column(sections).spacing(spacing::LG)].spacing(spacing::LG),
        ),
    ]
    .spacing(0.0)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// Stable [`iced::widget::Id`] for the Quick Capture TITLE field. Iced keys
/// focus by Id, so the same Id lets `operation::focus` place the caret in the
/// title the moment the drawer opens (`Ctrl+N`, sidebar button, or
/// `--overlay quick-capture`) and keeps typing focus across rebuilds.
pub const QUICK_CAPTURE_TITLE_ID: &str = "quick-capture-title-input";

/// The typed [`iced::widget::Id`] handle for [`QUICK_CAPTURE_TITLE_ID`].
pub fn quick_capture_title_id() -> iced::widget::Id {
    iced::widget::Id::new(QUICK_CAPTURE_TITLE_ID)
}

/// Stable [`iced::widget::Id`] for the Quick Capture DETAILS field, so
/// `Tab`/`Shift+Tab` focus cycling (`AppMessage::QuickCaptureCycleField`) can
/// place the caret in it across modal rebuilds.
pub const QUICK_CAPTURE_DETAILS_ID: &str = "quick-capture-details-input";

/// The typed [`iced::widget::Id`] handle for [`QUICK_CAPTURE_DETAILS_ID`].
pub fn quick_capture_details_id() -> iced::widget::Id {
    iced::widget::Id::new(QUICK_CAPTURE_DETAILS_ID)
}

/// Stable [`iced::widget::Id`] for the Quick Capture TASK DUE field — the
/// third `Tab`/`Shift+Tab` focus-cycling target.
pub const QUICK_CAPTURE_DUE_ID: &str = "quick-capture-due-input";

/// The typed [`iced::widget::Id`] handle for [`QUICK_CAPTURE_DUE_ID`].
pub fn quick_capture_due_id() -> iced::widget::Id {
    iced::widget::Id::new(QUICK_CAPTURE_DUE_ID)
}

/// Height of the Quick Capture screen-attachment preview thumbnail.
pub const QUICK_CAPTURE_THUMB_HEIGHT: f32 = 120.0;

/// Number of segments in the live voice RMS meter.
pub const RMS_METER_SEGMENTS: usize = 12;

/// Width of one RMS meter segment.
const RMS_SEGMENT_WIDTH: f32 = 6.0;

/// Height of one RMS meter segment.
const RMS_SEGMENT_HEIGHT: f32 = 14.0;

/// Lit segment count for a live input RMS level (`0.0..=1.0`). Pure and
/// total: out-of-range levels clamp, so the meter never over- or under-fills.
pub fn rms_active_segments(rms: f32, segments: usize) -> usize {
    (rms.clamp(0.0, 1.0) * segments as f32).ceil() as usize
}

/// `MM:SS` copy for elapsed recording milliseconds (frames poll live
/// telemetry, so this reads fresh every rebuild).
pub fn format_voice_duration(elapsed_ms: u64) -> String {
    let total_secs = elapsed_ms / 1000;
    format!("{:02}:{:02}", total_secs / 60, total_secs % 60)
}

/// Quick-date pill target body: appends the natural-language due word
/// (`"Today"`/`"Tomorrow"`) to the trimmed draft body, so the existing
/// Process → AI extraction path sees the due. Idempotent when the body
/// already ends with the word (case-insensitive) — a second tap re-sends
/// the body unchanged instead of duplicating the word.
fn quick_capture_body_with_due_word(body: &str, word: &str) -> String {
    let trimmed = body.trim();
    if trimmed.to_lowercase().ends_with(&word.to_lowercase()) {
        body.to_owned()
    } else if trimmed.is_empty() {
        word.to_owned()
    } else {
        format!("{trimmed} {word}")
    }
}

/// Compact floating Quick Capture composer card: `20×20` Pica brand mark +
/// sentence-case `"Quick capture"` header with `ESC` keycap and pack-aware
/// close icon, visual context row (calm screen-capture indicator or rounded
/// thumbnail with `UiIcon::Close` remove button), bordered input with concise
/// placeholder, integrated composer toolbar (`Today`/`Tomorrow` chips with
/// `UiIcon::Calendar`, `Paste`, `Voice` with `UiIcon::Microphone`, and
/// `Process` Execute CTA disabled when empty and no image is attached), or a
/// dedicated red recording pill (`styles::recording_pill_style`) while recording.
pub fn quick_capture_panel(state: &AppState) -> Element<'_, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let voice_mode = state.quick_capture.voice_mode;

    let brand_mark = svg(SvgHandle::from_memory(pica_brand_bytes(mode)))
        .width(20.0)
        .height(20.0);
    let header = Row::with_children(vec![
        brand_mark.into(),
        text("Quick capture")
            .font(UI_FONT_SEMIBOLD)
            .size(typography::MD)
            .color(parse_hex(tokens.text_display))
            .into(),
        Space::new().width(Length::Fill).into(),
        modal_close_control_pack(mode, pack).into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::SM);

    // Visual context row: calm capture-in-flight indicator and optional
    // rounded screen thumbnail with a compact `UiIcon::Close` remove button.
    let mut context_children: Vec<Element<'static, AppMessage>> = Vec::new();
    if state.quick_capture.screen_capturing {
        context_children.push(
            container(
                text("Capturing screen…")
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .align_y(Alignment::Center),
            )
            .height(Length::Fixed(24.0))
            .align_y(Alignment::Center)
            .padding([0.0, spacing::SM])
            .style(styles::chip_style(mode))
            .into(),
        );
    }
    if let Some(path) = state.quick_capture.attached_image.as_deref()
        && let Some(handle) = media::sample_image_handle(path)
    {
        context_children.push(
            Row::with_children(vec![
                adw_media_frame(
                    mode,
                    image(handle)
                        .width(Length::Fill)
                        .height(Length::Fixed(QUICK_CAPTURE_THUMB_HEIGHT))
                        .content_fit(ContentFit::Contain),
                )
                .width(Length::Fill)
                .into(),
                button_with_tooltip(
                    mode,
                    svg_icon_button(
                        mode,
                        pack,
                        UiIcon::Close,
                        false,
                        14.0,
                        ButtonVariant::Ghost,
                        Some(AppMessage::Capture(
                            CaptureMessage::QuickCaptureDiscardImage,
                        )),
                    ),
                    "Remove image",
                ),
            ])
            .align_y(Alignment::Start)
            .spacing(spacing::SM)
            .into(),
        );
    }

    let body: Element<'_, AppMessage> = if voice_mode == VoiceCaptureMode::Idle {
        // Text mode: crisp bordered input carrying the draft body with the
        // stable focus Id so `operation::focus` places the caret here on open.
        let input = text_input(
            "Write a note, link, or reminder…",
            &state.quick_capture.body,
        )
        .id(quick_capture_title_id())
        .on_input(|body| AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(body)))
        .on_submit(AppMessage::Capture(CaptureMessage::QuickCaptureSubmit))
        .font(UI_FONT)
        .size(typography::MD)
        .padding([spacing::SM, spacing::MD])
        .style(styles::input_style(mode))
        .width(Length::Fill);

        // Quick-date pills (Today / Tomorrow) paired with `UiIcon::Calendar`,
        // plus Paste and Voice controls neatly integrated on the same row.
        let body_trimmed = state.quick_capture.body.trim();
        let mut toolbar_children: Vec<Element<'_, AppMessage>> = vec![svg_icon(
            pack,
            UiIcon::Calendar,
            false,
            14.0,
            parse_hex(tokens.text_muted),
        )];
        for word in ["Today", "Tomorrow"] {
            toolbar_children.push(clickable_chip(
                mode,
                word,
                body_trimmed.to_lowercase().ends_with(&word.to_lowercase()),
                AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
                    quick_capture_body_with_due_word(&state.quick_capture.body, word),
                )),
            ));
        }
        toolbar_children.push(Space::new().width(Length::Fill).into());
        toolbar_children.push(
            action_button(
                mode,
                ButtonVariant::Secondary,
                "Paste",
                Some(AppMessage::Capture(
                    CaptureMessage::QuickCapturePasteClipboard,
                )),
            )
            .into(),
        );
        toolbar_children.push(
            icon_label_button(
                mode,
                pack,
                UiIcon::Microphone,
                "Voice",
                ButtonVariant::Secondary,
                Some(AppMessage::Capture(CaptureMessage::ToggleLongVoice)),
            )
            .width(Length::Fixed(96.0))
            .into(),
        );
        let toolbar = Row::with_children(toolbar_children)
            .align_y(Alignment::Center)
            .spacing(spacing::SM)
            .width(Length::Fill);

        let can_submit = !body_trimmed.is_empty() || state.quick_capture.attached_image.is_some();
        let submit_action =
            can_submit.then_some(AppMessage::Capture(CaptureMessage::QuickCaptureSubmit));
        let footer = Row::with_children(vec![
            Space::new().width(Length::Fill).into(),
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Cancel",
                Some(AppMessage::CloseOverlay),
            )
            .into(),
            icon_label_button(
                mode,
                pack,
                UiIcon::ArrowForward,
                "Process",
                ButtonVariant::Execute,
                submit_action,
            )
            .width(Length::Fixed(116.0))
            .into(),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .width(Length::Fill);

        column![input, toolbar, divider_subtle(mode), footer]
            .spacing(spacing::MD)
            .into()
    } else {
        // Dedicated red recording strip (`styles::recording_pill_style`) —
        // deliberately distinct from Essential Yellow AI processing badges.
        let hold = voice_mode == VoiceCaptureMode::HoldRecording;
        let strip_label = if hold {
            "RECORDING · HOLD"
        } else {
            "RECORDING · LONG"
        };
        let pill = container(
            Row::with_children(vec![
                svg_icon(
                    pack,
                    UiIcon::Microphone,
                    false,
                    14.0,
                    parse_hex(tokens.accent_ink),
                ),
                text(strip_label)
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.accent_ink))
                    .align_y(Alignment::Center)
                    .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::XS),
        )
        .height(Length::Fixed(24.0))
        .align_y(Alignment::Center)
        .padding([0.0, spacing::SM])
        .style(styles::recording_pill_style(mode));

        let lit = rms_active_segments(state.quick_capture.voice_rms, RMS_METER_SEGMENTS);
        let meter = Row::with_children(
            (0..RMS_METER_SEGMENTS)
                .map(|index| {
                    container(
                        Space::new()
                            .width(Length::Fixed(RMS_SEGMENT_WIDTH))
                            .height(Length::Fixed(RMS_SEGMENT_HEIGHT)),
                    )
                    .style(styles::segment_cell_style(parse_hex(if index < lit {
                        tokens.accent
                    } else {
                        tokens.divider_strong
                    })))
                    .into()
                })
                .collect::<Vec<Element<'static, AppMessage>>>(),
        )
        .spacing(spacing::XS)
        .align_y(Alignment::Center);
        let stop_message = if hold {
            AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceRelease)
        } else {
            AppMessage::Capture(CaptureMessage::ToggleLongVoice)
        };
        let telemetry = Row::with_children(vec![
            pill.into(),
            text(format_voice_duration(state.quick_capture.voice_elapsed_ms))
                .font(MONO_FONT)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_display))
                .into(),
            meter.into(),
            Space::new().width(Length::Fill).into(),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .width(Length::Fill);

        let actions = Row::with_children(vec![
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Discard",
                Some(AppMessage::CloseOverlay),
            )
            .into(),
            Space::new().width(Length::Fill).into(),
            icon_label_button(
                mode,
                pack,
                UiIcon::ArrowForward,
                "Stop & process",
                ButtonVariant::Execute,
                Some(stop_message),
            )
            .width(Length::Fixed(164.0))
            .into(),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .width(Length::Fill);
        column![telemetry, actions].spacing(spacing::MD).into()
    };

    let mut content = Column::new()
        .push(header)
        .push(divider_subtle(mode))
        .spacing(spacing::MD)
        .width(Length::Fill);
    if !context_children.is_empty() {
        content = content.push(
            column(context_children)
                .spacing(spacing::SM)
                .width(Length::Fill),
        );
    }
    content.push(body).into()
}

/// Stable [`iced::widget::Id`] for the Spotlight search input. Iced keys
/// widget state (including focus and caret) by Id, so a constant Id keeps the
/// input alive across idle → active rebuilds and never drops focus.
pub const SEARCH_INPUT_ID: &str = "spotlight-search-input";

/// Fixed height for the Spotlight search bar row so showing/hiding the
/// `Clear` button never changes row height or shifts the icon, input, `ESC`,
/// or `×` controls vertically.
const SEARCH_BAR_HEIGHT: f32 = 36.0;

/// The typed [`iced::widget::Id`] handle for [`SEARCH_INPUT_ID`].
pub fn search_input_id() -> iced::widget::Id {
    iced::widget::Id::new(SEARCH_INPUT_ID)
}

/// Stable [`iced::widget::Id`] for the Spotlight results scrollable. Iced keys
/// scroll state by Id, so `operation::snap_to` can keep the viewport pinned to
/// the highlighted row while `↑↓` walks the result list (`Task 4L-2`).
pub const SEARCH_RESULTS_SCROLL_ID: &str = "spotlight-search-results-scroll";

/// The typed [`iced::widget::Id`] handle for [`SEARCH_RESULTS_SCROLL_ID`].
pub fn search_results_scroll_id() -> iced::widget::Id {
    iced::widget::Id::new(SEARCH_RESULTS_SCROLL_ID)
}

/// Maximum height of the Spotlight results scrollable before it scrolls —
/// the spring-animated expansion target (`motion.search_results` × this).
pub const SEARCH_RESULTS_MAX_HEIGHT: f32 = 320.0;

/// Height cap for the spring-animated results slot: the slot grows toward
/// [`SEARCH_RESULTS_MAX_HEIGHT`] along the spring but as a `max_height`, so
/// a shorter result list stops at its own content height instead of forcing
/// a tall fixed box that snaps down when the spring settles (never below
/// 1px while animating).
pub fn results_slot_max_height(results_progress: f32) -> f32 {
    (SEARCH_RESULTS_MAX_HEIGHT * results_progress).max(1.0)
}

/// Spotlight / Zen-style floating search bar with ONE unified widget tree in
/// both idle and active states: a constant 4-slot bar Row (icon · input ·
/// clear slot · close) plus two constant Container slots (results · footer)
/// that collapse to zero height while idle and expand strictly downward with
/// a hairline divider, matching results (max height
/// [`SEARCH_RESULTS_MAX_HEIGHT`]), and a footer hint while typing. The
/// text_input is never recreated, so the first keystroke keeps focus, caret,
/// and selection. Settled-form delegation of [`search_dialog_with_motion`].
pub fn search_dialog(state: &AppState) -> Element<'_, AppMessage> {
    search_dialog_with_motion_and_mascot(state, &MotionState::from_state(state), 0)
}

/// Spotlight dialog with spring-animated downward results expansion.
/// Settled-mascot delegation of [`search_dialog_with_motion_and_mascot`].
pub fn search_dialog_with_motion<'a>(
    state: &'a AppState,
    motion: &MotionState,
) -> Element<'a, AppMessage> {
    search_dialog_with_motion_and_mascot(state, motion, 0)
}

/// Spotlight dialog with spring-animated downward results expansion and the
/// active Pica mascot animation frame (`0..=2`). The results slot grows
/// toward [`SEARCH_RESULTS_MAX_HEIGHT`] along `motion.search_results`, and
/// `SEARCH_BAR_HEIGHT` stays `36.0` at every progress.
pub fn search_dialog_with_motion_and_mascot<'a>(
    state: &'a AppState,
    motion: &MotionState,
    mascot_frame: u8,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let query = state.search_overlay.search_query.trim();
    let idle = query.is_empty();

    // Constant 4-slot bar — icon · input · clear slot · close. Every slot is
    // always the same widget type, so the tree shape never changes on the
    // first keystroke; the clear slot collapses to zero size while idle.
    let clear_slot_content: Element<'_, AppMessage> = if idle {
        Space::new()
            .height(Length::Fixed(0.0))
            .width(Length::Fixed(0.0))
            .into()
    } else {
        quiet_text_button(
            mode,
            "Clear",
            Some(AppMessage::SearchQueryChanged(String::new())),
        )
        .into()
    };
    let clear_slot = container(clear_slot_content)
        .height(Length::Fixed(SEARCH_BAR_HEIGHT))
        .align_y(Alignment::Center);

    let search_bar = Row::with_children(vec![
        container(search_icon_pack(pack, false, parse_hex(tokens.text_muted))).into(),
        // Borderless and transparent: only the outer 1px modal frame shows —
        // never a second border inside the Spotlight bar.
        text_input(
            "Search captures, notes, transcripts, tasks…",
            &state.search_overlay.search_query,
        )
        .id(search_input_id())
        .on_input(AppMessage::SearchQueryChanged)
        .font(UI_FONT)
        .size(typography::MD)
        .padding([0.0, spacing::SM])
        .style(styles::borderless_input_style(mode))
        .width(Length::Fill)
        .into(),
        clear_slot.into(),
        modal_close_control_pack(mode, pack).into(),
    ])
    .height(Length::Fixed(SEARCH_BAR_HEIGHT))
    .align_y(Alignment::Center)
    .spacing(spacing::SM);

    let mut result_items: Vec<Element<'static, AppMessage>> = Vec::new();

    if !idle {
        let capture_list: Vec<&Capture> = app::search_captures(state, query);
        let task_list: Vec<&SpaceTask> = app::search_tasks(state, query);
        let selected = state.search_overlay.search_selected_index;

        if capture_list.is_empty() && task_list.is_empty() {
            result_items.push(empty_state_with_mascot(
                mode,
                PicaPose::Search,
                mascot_frame,
                "No matching captures or tasks",
                "Try another word, capture kind (note, voice, screenshot, web), or clear the query.",
                None,
            ));
        } else {
            if !capture_list.is_empty() {
                result_items.push(section_label(
                    mode,
                    format!("CAPTURES · {}", capture_list.len()),
                ));
                for (index, capture) in capture_list.iter().enumerate() {
                    let row_content = column![
                        Row::with_children(vec![
                            svg_icon(
                                pack,
                                capture_kind_icon(capture.kind),
                                false,
                                13.0,
                                parse_hex(tokens.text_muted),
                            ),
                            text(kind_title(capture.kind).to_uppercase())
                                .font(MONO_FONT)
                                .size(typography::CAPTION)
                                .color(parse_hex(tokens.text_muted))
                                .into(),
                            Space::new().width(Length::Fill).into(),
                            text(capture.created_label.clone())
                                .font(MONO_FONT)
                                .size(typography::CAPTION)
                                .color(parse_hex(tokens.text_muted))
                                .into(),
                        ])
                        .spacing(spacing::XS)
                        .align_y(Alignment::Center),
                        text(display_capture_title(&capture.title))
                            .font(UI_FONT_SEMIBOLD)
                            .size(typography::BODY)
                            .color(parse_hex(tokens.text_display))
                            .width(Length::Fill),
                        text(capture.summary.clone())
                            .font(UI_FONT)
                            .size(typography::SMALL)
                            .color(parse_hex(tokens.text_secondary))
                            .width(Length::Fill),
                    ]
                    .spacing(spacing::XS);
                    let row = container(list_row_button(
                        mode,
                        index == selected,
                        row_content,
                        Some(AppMessage::OpenSearchResult(capture.id.clone())),
                    ))
                    .padding([spacing::XS, 0.0])
                    .width(Length::Fill)
                    .into();
                    if index > 0 {
                        result_items.push(divider_subtle(mode).into());
                    }
                    result_items.push(row);
                }
            }

            if !task_list.is_empty() {
                result_items.push(
                    container(section_label(mode, format!("TASKS · {}", task_list.len())))
                        .padding(Padding {
                            top: spacing::SM,
                            right: 0.0,
                            bottom: spacing::XS,
                            left: 0.0,
                        })
                        .width(Length::Fill)
                        .into(),
                );
                for (index, task) in task_list.iter().enumerate() {
                    let completed = task.status == TaskStatus::Completed;
                    let ink = parse_hex(if completed {
                        tokens.text_muted
                    } else {
                        tokens.text_primary
                    });
                    let due_ink = parse_hex(if task.status == TaskStatus::Overdue {
                        tokens.error
                    } else {
                        tokens.text_muted
                    });
                    let row_content = Row::with_children(vec![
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
                        text(task.due_label.clone())
                            .font(MONO_FONT)
                            .size(typography::CAPTION)
                            .color(due_ink)
                            .into(),
                    ])
                    .align_y(Alignment::Center)
                    .spacing(spacing::SM);
                    // Clicking a task hit opens its parent capture instead of
                    // mutating completion status in place.
                    let row = container(list_row_button(
                        mode,
                        capture_list.len() + index == selected,
                        row_content,
                        task.capture_id
                            .as_ref()
                            .map(|cid| AppMessage::OpenSearchResult(cid.clone())),
                    ))
                    .padding([spacing::XS, 0.0])
                    .width(Length::Fill)
                    .into();
                    if index > 0 {
                        result_items.push(divider_subtle(mode).into());
                    }
                    result_items.push(row);
                }
            }
        }
    }

    // One unified root Column for idle and active: search_bar · results_slot
    // · footer_slot. Zero-height slots collapse the idle frame back to the
    // bar while keeping every widget — the text_input is never recreated.
    // Non-empty slots carry 8px (`spacing::SM`) top breathing room above
    // their hairline divider, and the scrollable column gets a 16px
    // (`spacing::MD`) right inset so timestamps stay clear of the scrollbar
    // rail.
    // Spring-animated downward expansion of the results slot: it keeps the
    // SAME constant Container slot widget at every progress — zero-size
    // while idle, animating toward the full height while the query becomes
    // (or stops being) active, and the settled `max_height` layout once the
    // spring lands. The bar row is never touched: `SEARCH_BAR_HEIGHT` stays
    // `36.0` at every progress.
    let results_progress = styles::progress_clamped(motion.search_results.value());
    let results_content = column![
        divider_subtle(mode),
        scrollable(
            Column::with_children(result_items)
                .spacing(0.0)
                .width(Length::Fill),
        )
        .id(search_results_scroll_id())
        .direction(ScrollDirection::Vertical(styles::thin_scrollbar()))
        .style(styles::scrollable_style(mode))
        .height(Length::Shrink),
    ]
    .spacing(spacing::SM);
    let results_slot = if idle {
        container(
            Space::new()
                .height(Length::Fixed(0.0))
                .width(Length::Fixed(0.0)),
        )
        .width(Length::Fill)
    } else if results_progress >= 1.0 {
        container(results_content)
            .max_height(SEARCH_RESULTS_MAX_HEIGHT)
            .width(Length::Fill)
            .padding(Padding {
                top: spacing::SM,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            })
    } else {
        container(results_content)
            .max_height(results_slot_max_height(results_progress))
            .width(Length::Fill)
            .padding(Padding {
                top: spacing::SM * results_progress,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            })
    };

    let footer = Row::with_children(vec![
        text("↑↓ NAVIGATE · ENTER OPEN · ESC CLOSE")
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .into(),
        Space::new().width(Length::Fill).into(),
        text(state.sync_status.mode_label)
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .into(),
    ])
    .align_y(Alignment::Center);

    let footer_slot = if idle {
        container(
            Space::new()
                .height(Length::Fixed(0.0))
                .width(Length::Fixed(0.0)),
        )
        .width(Length::Fill)
    } else {
        container(column![divider_subtle(mode), footer].spacing(spacing::SM))
            .width(Length::Fill)
            .padding(Padding {
                top: spacing::SM,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            })
    };

    column![search_bar, results_slot, footer_slot]
        .spacing(0)
        .width(Length::Fill)
        .into()
}

/// Width ceiling for the Slice 2B image lightbox card — the card fills the
/// window up to this width so large screenshots view full-size.
pub const IMAGE_LIGHTBOX_MAX_WIDTH: f32 = 1_100.0;

/// Slice 2B: centered dark-scrim image lightbox layer. Returns the overlay
/// element (scrim + centered card) meant to be stacked ABOVE the base shell
/// and every other modal. Backdrop clicks anywhere outside the card and the
/// header `×` dispatch `AppMessage::CloseImageLightbox`; `Esc` reaches the
/// same transition through the app-layer `CloseOverlay` top tier. The image
/// renders fit-to-window with `ContentFit::Contain`; an unresolvable path
/// degrades to the honest empty state instead of fabricated pixels. The
/// footer bar carries the caption (when present) above the filename
/// basename. Zero inline Style closures — chrome comes from
/// `styles::modal_scrim_style`, `styles::modal_card_style`, and
/// `styles::media_frame_style`.
/// Settled-mascot delegation of [`image_lightbox_modal_with_mascot`].
pub fn image_lightbox_modal<'a>(
    state: &'a AppState,
    lightbox: &ImageLightboxState,
) -> Element<'a, AppMessage> {
    image_lightbox_modal_with_mascot(state, lightbox, 0)
}

/// Centered dark-scrim image lightbox carrying the active Pica mascot
/// animation frame (`0..=2`) for the missing-image empty state.
pub fn image_lightbox_modal_with_mascot<'a>(
    state: &'a AppState,
    lightbox: &ImageLightboxState,
    mascot_frame: u8,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);

    let header = Row::with_children(vec![
        text(lightbox.title.clone())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::MD)
            .color(parse_hex(tokens.text_display))
            .width(Length::Fill)
            .align_y(Alignment::Center)
            .into(),
        modal_close_control_pack(mode, pack).into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::SM);

    let image_slot: Element<'a, AppMessage> = match media::sample_image_handle(&lightbox.path) {
        Some(handle) => adw_media_frame(
            mode,
            image(handle)
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(ContentFit::Contain),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
        None => container(adw::status_page(
            mode,
            PicaPose::Library,
            mascot_frame,
            "Image unavailable",
            "The media file could not be loaded.",
            None,
        ))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into(),
    };

    let filename = std::path::Path::new(&lightbox.path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| lightbox.path.clone());
    let mut footer: Column<'a, AppMessage> = Column::new().spacing(spacing::XS);
    if let Some(caption) = &lightbox.caption {
        footer = footer.push(
            text(caption.clone())
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        );
    }
    footer = footer.push(
        text(filename)
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill),
    );

    let card = container(
        column![header, image_slot, footer]
            .spacing(spacing::MD)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .max_width(IMAGE_LIGHTBOX_MAX_WIDTH)
    .height(Length::Fill)
    .padding(spacing::MD)
    .style(styles::modal_card_style(mode));

    // `opaque()` wraps only the card: a click anywhere else on the scrim —
    // including the margins around the centered card — closes the lightbox.
    mouse_area(
        container(opaque(card))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .padding(spacing::LG)
            .style(styles::modal_scrim_style(mode)),
    )
    .on_press(AppMessage::Capture(CaptureMessage::CloseImageLightbox))
    .into()
}

/// Width of the standalone Quick Capture card inside the floating popup
/// window — the same 560px column `modal_overlay_animated` gives the in-app
/// modal, so the card layout is identical in both hosts.
pub const OVERLAY_CAPTURE_CARD_WIDTH: f32 = 560.0;

/// Standalone modal card for the floating popup window. Settled-mascot
/// delegation of [`overlay_window_view_with_mascot`].
pub fn overlay_window_view<'a>(
    state: &'a AppState,
    motion: &MotionState,
) -> Element<'a, AppMessage> {
    overlay_window_view_with_mascot(state, motion, 0)
}

/// Standalone modal card carrying the active Pica mascot animation frame
/// (`0..=2`). Anchors Spotlight in the top third of the floating frame and
/// centers Quick Capture.
pub fn overlay_window_view_with_mascot<'a>(
    state: &'a AppState,
    motion: &MotionState,
    mascot_frame: u8,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let is_search = state.search_overlay.search_open;
    let card: Element<'_, AppMessage> = if is_search {
        search_dialog_with_motion_and_mascot(state, motion, mascot_frame)
    } else {
        quick_capture_panel(state)
    };
    let card_padding = if is_search {
        super::SEARCH_MODAL_PADDING
    } else {
        Padding::from(spacing::LG)
    };
    let card_slot: Element<'_, AppMessage> = container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(card_padding)
        .style(styles::adw_floating_panel_style(mode))
        .into();
    if is_search {
        container(
            container(card_slot)
                .width(Length::Fill)
                .max_width(super::SEARCH_MODAL_WIDTH)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Start)
        .padding(spacing::SM)
        .style(styles::shell_panel_style(mode))
        .into()
    } else {
        container(
            container(card_slot)
                .width(Length::Fill)
                .max_width(OVERLAY_CAPTURE_CARD_WIDTH)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .padding(spacing::SM)
        .style(styles::shell_panel_style(mode))
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ThemeMode, boot_with_theme, update};

    const MODES: [ThemeMode; 2] = [ThemeMode::Light, ThemeMode::Dark];

    #[test]
    fn overlay_window_view_constructs_capture_and_search_cards_in_both_themes() {
        for mode in MODES {
            // Quick Capture / Voice trigger state: standalone capture card.
            let mut capture_state = boot_with_theme(mode);
            update(
                &mut capture_state,
                AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
            );
            let motion = MotionState::from_state(&capture_state);
            let _ = overlay_window_view(&capture_state, &motion);
            // Spotlight trigger: standalone search card, zero scrim.
            let mut search_state = boot_with_theme(mode);
            update(&mut search_state, AppMessage::ToggleSearch);
            update(
                &mut search_state,
                AppMessage::SearchQueryChanged("voice".to_owned()),
            );
            let motion = MotionState::from_state(&search_state);
            let _ = overlay_window_view(&search_state, &motion);
        }
    }

    #[test]
    fn image_lightbox_modal_constructs_in_all_three_theme_tiers() {
        const TIERS: [ThemeMode; 3] = [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark];
        for mode in TIERS {
            // Embedded sample key resolves to a cached handle: full
            // fit-to-window image + caption + filename bar renders.
            let mut state = boot_with_theme(mode);
            update(
                &mut state,
                AppMessage::Capture(CaptureMessage::OpenImageLightbox {
                    path: "desk_blueprint".to_owned(),
                    title: "Sample screenshot".to_owned(),
                    caption: Some("Placeholder UI capture (synthetic)".to_owned()),
                }),
            );
            let lightbox = state.image_lightbox.clone().expect("lightbox open");
            let _ = image_lightbox_modal(&state, &lightbox);
            // Unresolvable path degrades to the honest empty state, never
            // fabricated pixels.
            update(
                &mut state,
                AppMessage::Capture(CaptureMessage::CloseImageLightbox),
            );
            update(
                &mut state,
                AppMessage::Capture(CaptureMessage::OpenImageLightbox {
                    path: "/nonexistent/media/capture.png".to_owned(),
                    title: "Missing capture".to_owned(),
                    caption: None,
                }),
            );
            let missing = state.image_lightbox.clone().expect("lightbox open");
            let _ = image_lightbox_modal(&state, &missing);
        }
    }

    #[test]
    fn search_constructs_for_idle_typing_and_no_match() {
        for mode in MODES {
            let idle = boot_with_theme(mode);
            let _ = search(&idle);
            let mut typing = boot_with_theme(mode);
            update(
                &mut typing,
                AppMessage::SearchQueryChanged("launch".to_owned()),
            );
            let _ = search(&typing);
            update(
                &mut typing,
                AppMessage::SearchQueryChanged("zzz-no-match".to_owned()),
            );
            let _ = search(&typing);
        }
    }

    #[test]
    fn quick_capture_bar_constructs_in_text_hold_and_long_modes() {
        for mode in MODES {
            // Text mode: fresh Essential tap (auto screen capture in flight).
            let mut text_mode = boot_with_theme(mode);
            update(
                &mut text_mode,
                AppMessage::Capture(CaptureMessage::EssentialKeyTapText),
            );
            update(
                &mut text_mode,
                AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
                    "Remind me about this".to_owned(),
                )),
            );
            let _ = quick_capture_panel(&text_mode);
            // Hold mode: recording strip with live telemetry + landed image.
            let mut hold = boot_with_theme(mode);
            update(
                &mut hold,
                AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceStart),
            );
            hold.quick_capture.voice_rms = 0.45;
            hold.quick_capture.voice_elapsed_ms = 4_200;
            hold.quick_capture.screen_capturing = false;
            hold.quick_capture.attached_image = Some("desk_blueprint".to_owned());
            let _ = quick_capture_panel(&hold);
            // Long mode.
            let mut long = boot_with_theme(mode);
            update(
                &mut long,
                AppMessage::Capture(CaptureMessage::ToggleLongVoice),
            );
            let _ = quick_capture_panel(&long);
        }
    }

    #[test]
    fn capture_line_helper_is_reachable() {
        let state = boot_with_theme(ThemeMode::Light);
        let _ = super::super::capture_line(state.theme, &state.captures[0]);
    }

    #[test]
    fn search_dialog_constructs_while_keyboard_cursor_walks_results() {
        for mode in MODES {
            let mut typing = boot_with_theme(mode);
            update(&mut typing, AppMessage::ToggleSearch);
            update(
                &mut typing,
                AppMessage::SearchQueryChanged("sample".to_owned()),
            );
            let total = app::search_captures(&typing, "sample").len()
                + app::search_tasks(&typing, "sample").len();
            assert!(total > 1, "'sample' must hit several sample results");
            // Keyboard cursor down through the flattened capture/task rows.
            update(&mut typing, AppMessage::SearchMoveSelection(1));
            let _ = search_dialog(&typing);
            // Up past the first row wraps to the last row and still renders.
            update(&mut typing, AppMessage::SearchMoveSelection(-1));
            let _ = search_dialog(&typing);
            update(&mut typing, AppMessage::SearchMoveSelection(-1));
            let _ = search_dialog(&typing);
        }
    }

    #[test]
    fn quick_capture_single_input_carries_stable_id_and_submit_closes() {
        let mut state = boot_with_theme(ThemeMode::Light);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::EssentialKeyTapText),
        );
        let _ = quick_capture_panel(&state);
        assert_eq!(
            quick_capture_title_id(),
            iced::widget::Id::new(QUICK_CAPTURE_TITLE_ID)
        );
        // Enter on an empty draft submits but app-core ignores the save.
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
        );
        assert!(state.quick_capture_open);
        // The single input binds the draft BODY — the exact field
        // QuickCaptureTextChanged/QuickCaptureSubmit use.
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
                "Ship it".to_owned(),
            )),
        );
        assert_eq!(state.quick_capture.body, "Ship it");
        assert_eq!(state.quick_capture.title, "");
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
        );
        assert!(!state.quick_capture_open);
        let submitted = state
            .captures
            .last()
            .expect("submission appended a capture");
        assert_eq!(submitted.body, "Ship it");
        assert_eq!(submitted.ai_status, "processing");
    }

    #[test]
    fn quick_capture_date_pills_append_due_word_idempotently() {
        // Pure helper: append the due word to the trimmed body, never
        // duplicate it (case-insensitive idempotence).
        assert_eq!(
            quick_capture_body_with_due_word("Remind me about this", "Tomorrow"),
            "Remind me about this Tomorrow"
        );
        assert_eq!(
            quick_capture_body_with_due_word("  Buy milk  ", "Today"),
            "Buy milk Today"
        );
        assert_eq!(quick_capture_body_with_due_word("", "Today"), "Today");
        assert_eq!(
            quick_capture_body_with_due_word("Call dad tomorrow", "Tomorrow"),
            "Call dad tomorrow"
        );

        // The pill row rides the exact QuickCaptureTextChanged binding the
        // Process button uses, and the panel constructs with a due set.
        let mut state = boot_with_theme(ThemeMode::Light);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::EssentialKeyTapText),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
                "Remind me about this".to_owned(),
            )),
        );
        let _ = quick_capture_panel(&state);
        let due_body = quick_capture_body_with_due_word(&state.quick_capture.body, "Today");
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(due_body)),
        );
        assert_eq!(state.quick_capture.body, "Remind me about this Today");
        let _ = quick_capture_panel(&state);
    }

    #[test]
    fn rms_meter_and_duration_helpers_are_pure_and_clamped() {
        assert_eq!(rms_active_segments(0.0, RMS_METER_SEGMENTS), 0);
        assert_eq!(rms_active_segments(0.01, RMS_METER_SEGMENTS), 1);
        assert_eq!(rms_active_segments(0.5, RMS_METER_SEGMENTS), 6);
        assert_eq!(
            rms_active_segments(1.0, RMS_METER_SEGMENTS),
            RMS_METER_SEGMENTS
        );
        assert_eq!(
            rms_active_segments(1.5, RMS_METER_SEGMENTS),
            RMS_METER_SEGMENTS
        );
        assert_eq!(rms_active_segments(-0.5, RMS_METER_SEGMENTS), 0);
        assert_eq!(format_voice_duration(0), "00:00");
        assert_eq!(format_voice_duration(4_200), "00:04");
        assert_eq!(format_voice_duration(65_000), "01:05");
        assert_eq!(format_voice_duration(3_600_000), "60:00");
    }

    #[test]
    fn search_dialog_stays_minimal_idle_bar_and_expands_when_typing() {
        for mode in MODES {
            // Idle: the Spotlight-style single bar renders with no query.
            let idle = boot_with_theme(mode);
            let _ = search_dialog(&idle);
            // Whitespace-only queries are still the idle bar.
            let mut blank = boot_with_theme(mode);
            update(&mut blank, AppMessage::SearchQueryChanged("   ".to_owned()));
            let _ = search_dialog(&blank);
            // Typing expands into related captures/tasks results.
            let mut typing = boot_with_theme(mode);
            update(&mut typing, AppMessage::ToggleSearch);
            update(
                &mut typing,
                AppMessage::SearchQueryChanged("launch".to_owned()),
            );
            let _ = search_dialog(&typing);
            // A non-matching query renders the concise empty-match state.
            update(
                &mut typing,
                AppMessage::SearchQueryChanged("zzz-no-match".to_owned()),
            );
            let _ = search_dialog(&typing);
        }
    }

    #[test]
    fn search_results_expand_and_retract_along_the_spring_without_touching_the_bar() {
        for mode in MODES {
            let mut typing = boot_with_theme(mode);
            let mut motion = MotionState::from_state(&typing);

            // Open + type: the results spring expands downward mid-flight.
            update(&mut typing, AppMessage::ToggleSearch);
            motion.sync_targets(&typing);
            update(
                &mut typing,
                AppMessage::SearchQueryChanged("sample".to_owned()),
            );
            motion.sync_targets(&typing);
            assert_eq!(motion.search_results.target(), 1.0);
            assert!(motion.search_results.is_animating());
            let _ = search_dialog_with_motion(&typing, &motion); // progress 0
            motion.tick_dt(1.0 / 60.0);
            let mid = styles::progress_clamped(motion.search_results.value());
            assert!(mid > 0.0 && mid < 1.0, "must be mid-expansion");
            let _ = search_dialog_with_motion(&typing, &motion);

            // Overshoot-safe: progress clamps even above 1.0.
            for _ in 0..600 {
                motion.tick_dt(1.0 / 60.0);
            }
            assert_eq!(styles::progress_clamped(motion.search_results.value()), 1.0);
            let _ = search_dialog_with_motion(&typing, &motion);

            // Close: the slot retracts while the dialog is still rendered.
            update(&mut typing, AppMessage::CloseOverlay);
            motion.sync_targets(&typing);
            motion.tick_dt(1.0 / 60.0);
            assert!(
                motion.search_results.value() < 1.0,
                "results slot must be mid-retract"
            );
            let _ = search_dialog_with_motion(&typing, &motion);

            // Bar invariant: the constant 36.0 height survives every phase.
            assert_eq!(SEARCH_BAR_HEIGHT, 36.0);
        }
    }

    #[test]
    fn animated_results_slot_never_overshoots_its_content_height() {
        // The animating slot is capped via max_height, so a short result
        // list stops at its own height instead of snapping down from a
        // fixed 320px box once the spring settles.
        assert_eq!(results_slot_max_height(0.0), 1.0);
        assert_eq!(
            results_slot_max_height(0.5),
            SEARCH_RESULTS_MAX_HEIGHT * 0.5
        );
        assert_eq!(results_slot_max_height(1.0), SEARCH_RESULTS_MAX_HEIGHT);
        for progress in [0.0, 0.1, 0.25, 0.5, 0.75, 0.99, 1.0] {
            let cap = results_slot_max_height(progress);
            assert!(cap >= 1.0, "slot stays visible while animating");
            assert!(
                cap <= SEARCH_RESULTS_MAX_HEIGHT,
                "slot never overshoots the cap at progress {progress}"
            );
        }
    }
}
