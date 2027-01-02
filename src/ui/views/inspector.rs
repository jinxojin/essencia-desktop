//! Right-side Detail Inspector: clean sentence-case pane header with
//! pack-aware action bar (`Edit`, `Copy`, `Share`, `Trash`) and uniform
//! `adw::preferences_group` sections for Summary, Tags, Original / Media /
//! Links, Tasks, Related, and Collections.
//!
//! Never renders fabricated screenshot pixels or fake audio playback — voice
//! memos show honest missing-audio fallback when the WAV file is unavailable,
//! screenshots show a clean unavailable-image panel when missing, and web
//! links include one-click copy buttons.

use std::collections::HashSet;
use std::path::Path;

use iced::ContentFit;
use iced::widget::scrollable::Direction as ScrollDirection;
use iced::widget::{
    Column, Row, Space, button, column, container, image, row, scrollable, slider, text, text_input,
};
use iced::{Alignment, Element, Length};

use crate::app::{
    self, AiRuntimeMode, AppMessage, AppState, Capture, CaptureKind, CaptureMessage, IconPack,
    InspectorTab, ProcessCaptureOverride, ShareFormat, TapeKindPreference, TaskStatus, ThemeMode,
    format_mm_ss,
};
use crate::ui::components::adw;
use crate::ui::components::controls::{
    ButtonVariant, COMPACT_BUTTON_HEIGHT, action_button, button_with_tooltip,
    checkbox_glyph_animated_pack, clickable_chip, labeled_input, pill_toggle_switch,
    split_action_button, svg_icon, svg_icon_button,
};
use crate::ui::components::feedback::{inspector_processing_display, processing_telemetry_card};
use crate::ui::components::surfaces::{
    adw_media_frame, divider_subtle, filter_rail_scroll_edges, horizontal_edge_faded_sidebar_rail,
};
use crate::ui::icons::UiIcon;
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};

use super::{AI_PROCESSING_STATUS, is_tape_capture, kind_title, meta_row, owned_row};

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

/// Pure action-bar gate for the Local AI job button: while the capture is
/// queued or actively being processed (`ai_status = processing`), the bar
/// offers Stop (cooperative cancellation + immediate idle reset); otherwise
/// it offers Process. Testable without widget introspection.
pub fn inspector_ai_action(capture: &Capture) -> AppMessage {
    if capture.ai_status == AI_PROCESSING_STATUS {
        AppMessage::Capture(CaptureMessage::StopAiProcessing(capture.id.clone()))
    } else {
        AppMessage::Capture(CaptureMessage::ProcessCaptureRequested(capture.id.clone()))
    }
}

/// Primary action label for the inspector split button: `"Reprocess"` for
/// completed captures, `"Process"` for idle, pending, or fallback captures.
pub fn inspector_process_label(capture: &Capture) -> &'static str {
    if capture.ai_status == "completed" {
        "Reprocess"
    } else {
        "Process"
    }
}

/// Button variant for the inspector split button: Essential Yellow (`Execute`)
/// for incomplete/fallback captures, calm monochrome (`Secondary`) for
/// completed captures.
pub fn inspector_process_variant(capture: &Capture) -> ButtonVariant {
    if capture.ai_status == "completed" {
        ButtonVariant::Secondary
    } else {
        ButtonVariant::Execute
    }
}

fn override_chip<'a>(
    mode: ThemeMode,
    label: impl Into<std::borrow::Cow<'a, str>>,
    selected: bool,
    on_press: Option<AppMessage>,
) -> Element<'a, AppMessage> {
    let btn = button(
        container(
            text(label.into())
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .height(Length::Fixed(COMPACT_BUTTON_HEIGHT))
    .padding([0.0, spacing::SMD])
    .style(styles::pill_button_style(mode, selected));
    match on_press {
        Some(message) => btn.on_press(message).into(),
        None => btn.into(),
    }
}

/// Inline one-time override panel rendered beneath `action_bar` while the
/// split-button chevron menu is open. Never mutates persisted AI or Tape
/// defaults.
fn inspector_process_override_panel(
    state: &AppState,
    capture: &Capture,
) -> Element<'static, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let menu = &state.inspector_process_menu;
    let is_tape = is_tape_capture(capture);
    let has_retranscribe = (capture.kind == CaptureKind::Voice || is_tape)
        && capture
            .transcript
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty());
    let external_configured = !state.managed_ai.ai_config.llm_base_url.trim().is_empty();

    let mut engine_chips: Vec<Element<'static, AppMessage>> = vec![
        override_chip(
            mode,
            "Built-in",
            menu.engine_mode == AiRuntimeMode::Managed,
            Some(AppMessage::Capture(
                CaptureMessage::SetInspectorProcessEngine(AiRuntimeMode::Managed),
            )),
        ),
        override_chip(
            mode,
            "External endpoint",
            external_configured && menu.engine_mode == AiRuntimeMode::External,
            external_configured.then_some(AppMessage::Capture(
                CaptureMessage::SetInspectorProcessEngine(AiRuntimeMode::External),
            )),
        ),
    ];
    if !external_configured {
        engine_chips.push(
            text("Not configured")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_muted))
                .into(),
        );
    }

    let mut body = Column::new().spacing(spacing::SM).push(
        column![
            text("Engine")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary)),
            Row::with_children(engine_chips)
                .spacing(spacing::XS)
                .align_y(Alignment::Center)
                .wrap(),
        ]
        .spacing(spacing::XS),
    );

    if has_retranscribe {
        body = body.push(
            row![
                text("Re-transcribe audio")
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill),
                pill_toggle_switch(mode, menu.retranscribe_audio, |_| {
                    AppMessage::Capture(CaptureMessage::ToggleInspectorRetranscribe)
                }),
            ]
            .align_y(Alignment::Center)
            .spacing(spacing::SM),
        );
    }

    if is_tape {
        let tape_chips: Vec<Element<'static, AppMessage>> = TapeKindPreference::ALL
            .into_iter()
            .map(|pref| {
                override_chip(
                    mode,
                    pref.label(),
                    menu.tape_kind == pref,
                    Some(AppMessage::Capture(
                        CaptureMessage::SetInspectorProcessTapeKind(pref),
                    )),
                )
            })
            .collect();
        body = body.push(
            column![
                text("Tape type")
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary)),
                Row::with_children(tape_chips)
                    .spacing(spacing::XS)
                    .align_y(Alignment::Center)
                    .wrap(),
            ]
            .spacing(spacing::XS),
        );
    }

    let submit_variant = if capture.ai_status == "completed" {
        ButtonVariant::Secondary
    } else {
        ButtonVariant::Primary
    };
    let submit_enabled = external_configured || menu.engine_mode != AiRuntimeMode::External;
    let submit_msg = submit_enabled.then(|| {
        AppMessage::Capture(CaptureMessage::ProcessCaptureWithOptions {
            capture_id: capture.id.clone(),
            options: ProcessCaptureOverride {
                engine_mode: Some(menu.engine_mode),
                retranscribe_audio: has_retranscribe && menu.retranscribe_audio,
                tape_kind_override: is_tape.then_some(menu.tape_kind),
            },
        })
    });
    body = body.push(divider_subtle(mode)).push(
        row![
            Space::new().width(Length::Fill),
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Cancel",
                Some(AppMessage::Capture(
                    CaptureMessage::CloseInspectorProcessMenu,
                )),
            ),
            action_button(
                mode,
                submit_variant,
                inspector_process_label(capture),
                submit_msg,
            ),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center),
    );

    container(
        container(body)
            .padding(spacing::MD)
            .width(Length::Fill)
            .style(styles::adw_floating_panel_style(mode)),
    )
    .padding([spacing::XS, spacing::MD])
    .width(Length::Fill)
    .into()
}

/// The inspector body for a selected capture. Settled-form delegation of
/// [`inspector_with_motion`] — checkbox endpoints render exactly as before.
pub fn inspector<'a>(state: &'a AppState, capture: &'a Capture) -> Element<'a, AppMessage> {
    inspector_with_motion(state, capture, &MotionState::from_state(state))
}

/// Inline voice memo player stacked in two rows for the 340px inspector:
/// Row 1 the full-width seek slider, Row 2 a symmetric three-zone row —
/// the elapsed monospace `MM:SS` pinned far-left, the transport group
/// (`-10s`, pack-aware `Play`/`Pause` glyph button, `+10s`) centered, and
/// the total `MM:SS` pinned far-right (mobile parity). Falls back honestly
/// when the audio file is missing and not currently loaded.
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
        // Tightened row rhythm (2026-12-30 Pass 1.5): the seek rail and
        // the controls row sit 2px apart — one cohesive block inside the
        // 340px pane.
        .spacing(2.0)
        .width(Length::Fill)
        .push(
            slider(0.0f32..=1.0f32, fraction, |fraction| {
                AppMessage::Capture(CaptureMessage::AudioSeek { fraction })
            })
            .step(0.001_f32)
            .style(styles::audio_seek_style(mode))
            .width(Length::Fill),
        )
        .push(
            Row::with_children(vec![
                container(
                    text(elapsed_label.clone())
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted)),
                )
                .width(Length::Fill)
                .align_x(Alignment::Start)
                .into(),
                Row::with_children(vec![
                    action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "-10s",
                        (loaded && state.audio_playback.duration_ms > 0).then_some(
                            AppMessage::Capture(CaptureMessage::AudioSeekRelativeMs {
                                delta_ms: -10_000,
                            }),
                        ),
                    )
                    .into(),
                    button_with_tooltip(
                        mode,
                        svg_icon_button(
                            mode,
                            pack,
                            if playing { UiIcon::Pause } else { UiIcon::Play },
                            false,
                            14.0,
                            ButtonVariant::Secondary,
                            Some(AppMessage::Capture(CaptureMessage::AudioTogglePlay {
                                capture_id: capture.id.clone(),
                                path: path.to_owned(),
                            })),
                        ),
                        if playing { "Pause" } else { "Play" },
                    ),
                    action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "+10s",
                        (loaded && state.audio_playback.duration_ms > 0).then_some(
                            AppMessage::Capture(CaptureMessage::AudioSeekRelativeMs {
                                delta_ms: 10_000,
                            }),
                        ),
                    )
                    .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::XS)
                .into(),
                container(
                    text(total_label)
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted)),
                )
                .width(Length::Fill)
                .align_x(Alignment::End)
                .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::XS),
        )
}

/// Pure playback gate: the capture's audio counts as playable only when
/// its path is present AND either the inline player currently holds this
/// capture's memo at that exact path or the file exists on disk. Drives
/// the pinned voice memo player and the honest Overview audio cues so a
/// missing WAV never renders a dead player (the player itself falls back
/// to the same honest "Audio file unavailable" line).
fn capture_audio_playable<'a>(state: &AppState, capture: &'a Capture) -> Option<&'a str> {
    let path = capture.audio_path.as_deref()?;
    let loaded = state.audio_playback.path.as_deref() == Some(path)
        && state.audio_playback.capture_id.as_deref() == Some(capture.id.as_str());
    (loaded || Path::new(path).exists()).then_some(path)
}

/// Pure band gate: a pinned band rides below the action bar only when at
/// least one band exists (playable memo audio, the Overview | Ask
/// switcher, or the processing telemetry strip), so captures with none
/// never render a double divider.
fn inspector_has_pinned_band(playable_audio: bool, ask_available: bool, processing: bool) -> bool {
    playable_audio || ask_available || processing
}

/// Pure honest-audio caption for the Overview body: `None` while the pinned
/// player holds playable audio (the player already carries the local-copy
/// truth — a second "{duration} voice memo · saved locally" cue would be
/// redundant); otherwise the duration cue with an unavailable suffix, or a
/// bare missing-file line when no duration is stored.
fn audio_status_caption(
    playable: bool,
    audio_duration: Option<&str>,
    has_audio_path: bool,
) -> Option<String> {
    if playable {
        return None;
    }
    if let Some(duration) = audio_duration {
        return Some(format!("{duration} voice memo · audio unavailable"));
    }
    has_audio_path.then(|| "Audio file unavailable".to_owned())
}

/// Parse a `[MM:SS]` / `[H:MM:SS]` marker line into `(stamp, remainder,
/// position_ms)`. `None` for any line that is not a pure-digit stamp head —
/// the same grammar as the app-layer `body_marker_stamps`.
fn parse_marker_line(line: &str) -> Option<(String, String, u64)> {
    let rest = line.strip_prefix('[')?;
    let close = rest.find(']')?;
    let stamp = &rest[..close];
    if stamp.is_empty() || !stamp.chars().all(|c| c.is_ascii_digit() || c == ':') {
        return None;
    }
    let parts: Vec<&str> = stamp.split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let mut position_ms: u64 = 0;
    for part in &parts {
        position_ms = position_ms
            .saturating_mul(60)
            .saturating_add(part.parse::<u64>().ok()?);
    }
    Some((
        format!("[{stamp}]"),
        rest[close + 1..].trim().to_owned(),
        position_ms * 1000,
    ))
}

/// Render one body/transcript block: lines headed by a `[MM:SS]` stamp
/// become a clickable seek chip (emitting `AudioSeekToMs`) plus the rest of
/// the line; every other line renders as plain text. Captures without
/// playable audio keep every line plain — a seek chip with nowhere to seek
/// would lie. Used for the transcript block; the capture body renders
/// through [`body_marker_pills`] + [`body_without_marker_lines`] instead
/// (slice 4).
fn marker_button_lines(
    mode: ThemeMode,
    capture: &Capture,
    body: &str,
    size: f32,
    playable: bool,
) -> Column<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let seekable = playable;
    let mut column = Column::new().spacing(spacing::XS).width(Length::Fill);
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let marker = seekable.then(|| parse_marker_line(line)).flatten();
        match marker {
            Some((stamp, rest, position_ms)) => {
                column = column.push(
                    Row::with_children(vec![
                        clickable_chip(
                            mode,
                            stamp,
                            false,
                            AppMessage::Capture(CaptureMessage::AudioSeekToMs {
                                capture_id: capture.id.clone(),
                                position_ms,
                                auto_play: false,
                            }),
                        ),
                        text(rest)
                            .font(UI_FONT)
                            .size(size)
                            .color(parse_hex(tokens.text_primary))
                            .into(),
                    ])
                    .align_y(Alignment::Center)
                    .spacing(spacing::XS),
                )
            }
            None => {
                column = column.push(
                    text(line.to_owned())
                        .font(UI_FONT)
                        .size(size)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill),
                )
            }
        }
    }
    column
}

/// The body's `[MM:SS]` markers (Tape Mode slice 4, mobile inspector
/// parity): `Some` only when the capture is seekable (playable audio — a
/// seek chip with nowhere to seek would lie) and its body carries at least
/// one marker line. Each marker rides as a `[MM:SS]` / `[MM:SS] label`
/// seek-only pill (tapping never auto-plays) plus a label affordance that
/// arms the inline relabel editor — labeled markers keep the tappable
/// text label, bare stamps get a muted edit icon — so every marker, bare
/// or labeled, can arm the editor; twin stamps in the same formatted
/// second collapse to the first via [`dedup_body_markers`]. When the armed
/// marker belongs to this capture, the inline editor (draft input +
/// Save/Cancel) renders under the pill row.
fn body_marker_pills(
    mode: ThemeMode,
    pack: IconPack,
    capture: &Capture,
    body: &str,
    segments: &[crate::app::TapeSegmentData],
    marker_edit: &crate::app::MarkerEditState,
    playable: bool,
) -> Option<Element<'static, AppMessage>> {
    if !playable {
        return None;
    }
    let mut pills: Vec<Element<'static, AppMessage>> = Vec::new();
    for (stamp, rest, position_ms) in dedup_body_markers(body) {
        let resolved_ms =
            crate::app::resolve_marker_seek_ms(position_ms, !rest.is_empty(), segments);
        let seek = AppMessage::Capture(CaptureMessage::AudioSeekToMs {
            capture_id: capture.id.clone(),
            position_ms: resolved_ms,
            auto_play: false,
        });
        let is_editing_this = marker_edit.editing_capture_id.as_deref()
            == Some(capture.id.as_str())
            && marker_edit.editing_marker_ms == position_ms;
        let mut row: Row<'static, AppMessage> =
            Row::new().spacing(spacing::XS).align_y(Alignment::Center);
        row = row.push(clickable_chip(mode, stamp, is_editing_this, seek));
        if !rest.is_empty() {
            let label: Element<'static, AppMessage> = button(
                text(rest.clone())
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens_for(mode).text_secondary)),
            )
            .padding([0.0, spacing::XS])
            .width(Length::Shrink)
            .style(styles::list_row_button_style(mode, false))
            .on_press(AppMessage::Capture(CaptureMessage::StartEditMarker {
                capture_id: capture.id.clone(),
                marker_ms: position_ms,
            }))
            .into();
            row = row.push(label);
        } else {
            // Bare `[MM:SS]` stamp: the muted edit icon arms the inline
            // label editor with an empty draft (a save of an empty draft
            // clears the label back to a bare stamp).
            row = row.push(button_with_tooltip(
                mode,
                button(svg_icon(
                    pack,
                    UiIcon::Edit,
                    false,
                    12.0,
                    parse_hex(tokens_for(mode).text_muted),
                ))
                .padding([2.0, spacing::XS])
                .width(Length::Shrink)
                .style(styles::list_row_button_style(mode, is_editing_this))
                .on_press(AppMessage::Capture(CaptureMessage::StartEditMarker {
                    capture_id: capture.id.clone(),
                    marker_ms: position_ms,
                }))
                .into(),
                "Label marker",
            ));
        }
        pills.push(row.into());
    }
    if pills.is_empty() {
        return None;
    }
    let mut column = Column::new().spacing(spacing::XS).width(Length::Fill).push(
        Row::with_children(pills)
            .spacing(spacing::SM)
            .wrap()
            .vertical_spacing(spacing::XS),
    );
    if marker_edit.editing_capture_id.as_deref() == Some(capture.id.as_str()) {
        column = column.push(marker_label_editor(mode, marker_edit));
    }
    Some(column.into())
}

/// Inline marker-label editor under the pill row: draft input (Enter
/// saves) and Save (Primary, always enabled — saving an empty draft
/// clears the label back to a bare stamp, matching Enter) plus Cancel.
/// Saving rewrites only the matched marker line's label through the core
/// `update_marker_label_in_body` contract (ADR-0111 Invariant 1).
fn marker_label_editor(
    mode: ThemeMode,
    marker_edit: &crate::app::MarkerEditState,
) -> Column<'static, AppMessage> {
    let save = Some(AppMessage::Capture(CaptureMessage::SaveMarkerLabel));
    Column::new()
        .spacing(spacing::XS)
        .width(Length::Fill)
        .push(
            text_input("Label for this marker", &marker_edit.draft)
                .font(UI_FONT)
                .size(typography::SMALL)
                .padding([spacing::XS, spacing::SM])
                .style(styles::input_style(mode))
                .on_input(|val| AppMessage::Capture(CaptureMessage::MarkerLabelDraftChanged(val)))
                .on_submit(AppMessage::Capture(CaptureMessage::SaveMarkerLabel))
                .width(Length::Fill),
        )
        .push(
            owned_row(vec![
                Space::new().width(Length::Fill).into(),
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Cancel",
                    Some(AppMessage::Capture(CaptureMessage::CancelMarkerLabel)),
                )
                .into(),
                action_button(mode, ButtonVariant::Primary, "Save", save).into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::SM)
            .width(Length::Fill),
        )
}

/// Display-only marker dedup (mobile `inspectorDisplayMarkers` parity):
/// legacy pre-patch tapes can carry twin `[MM:SS]` lines in the same
/// formatted second — the pill row keeps the first per formatted stamp
/// (order-preserving `HashSet` guard) so twins never render twice, while
/// the saved body keeps every line untouched (ADR-0111 invariant 1).
fn dedup_body_markers(body: &str) -> Vec<(String, String, u64)> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut markers: Vec<(String, String, u64)> = Vec::new();
    for line in body.lines() {
        let Some((stamp, rest, position_ms)) = parse_marker_line(line.trim()) else {
            continue;
        };
        if seen.insert(format_mm_ss(position_ms)) {
            markers.push((stamp, rest, position_ms));
        }
    }
    markers
}

/// The body with its marker lines removed (mobile `bodyWithoutMarkerLines`
/// parity): the pill row shows those takes as tappable time pills, so the
/// plain render skips the redundant marker lines while the saved data keeps
/// the invariant block verbatim (ADR-0111 invariant 1). Bare `[MM:SS]` and
/// legacy `[MM:SS] label` lines both strip; non-marker lines survive
/// trimmed-in-order.
fn body_without_marker_lines(body: &str) -> String {
    body.lines()
        .filter(|line| parse_marker_line(line.trim()).is_none())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Plain body lines: blank lines drop, every other line renders as text at
/// `size`.
fn plain_body_lines(mode: ThemeMode, body: &str, size: f32) -> Column<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let mut column = Column::new().spacing(spacing::XS).width(Length::Fill);
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        column = column.push(
            text(line.to_owned())
                .font(UI_FONT)
                .size(size)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill),
        )
    }
    column
}

/// One structured block of a capture summary (mobile inspector parity):
/// Tape Mode summaries carry `Key decisions:`-style headings and
/// `- `/`• `/`* ` bullets; plain prose summaries are paragraphs. Parsing
/// is pure (no widget types) so the rules stay unit-testable.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SummaryBlock {
    Paragraph(String),
    Heading(String),
    Bullet(String),
}

/// The six canonical Tape Mode summary headings (mobile
/// `TAPE_SUMMARY_HEADINGS` parity), matched case-insensitively.
const TAPE_SUMMARY_HEADINGS: [&str; 6] = [
    "key decisions:",
    "key concepts:",
    "key answers:",
    "key points:",
    "open items:",
    "highlights:",
];

/// `- `, `• `, `* ` bullet lines — never `**...**` markdown-bold lines.
fn is_summary_bullet_line(line: &str) -> bool {
    if line.starts_with("**") {
        return false;
    }
    line.starts_with("- ") || line.starts_with("• ") || line.starts_with("* ")
}

/// Structured-summary heading gate (mobile parity): the six Tape Mode
/// headings match case-insensitively; any short 2..40-char line ending in
/// `:` counts as a heading only when the next non-blank line is a bullet —
/// a mid-sentence colon or a colon line followed by prose stays plain text.
fn is_structured_summary_heading(line: &str, next_non_blank: Option<&str>) -> bool {
    if TAPE_SUMMARY_HEADINGS
        .iter()
        .any(|heading| line.eq_ignore_ascii_case(heading))
    {
        return true;
    }
    line.chars().count() >= 2
        && line.chars().count() <= 40
        && !is_summary_bullet_line(line)
        && line.ends_with(':')
        && next_non_blank.is_some_and(is_summary_bullet_line)
}

/// Split a summary into structured blocks (mobile
/// `parseInspectorSummaryBlocks` parity): blank lines flush paragraphs,
/// heading lines stand alone, bullet lines strip their `- `/`• `/`* `
/// prefix, and every other line joins into a `\n`-separated paragraph.
fn parse_summary_blocks(summary: &str) -> Vec<SummaryBlock> {
    let lines: Vec<&str> = summary.lines().map(str::trim).collect();
    let mut blocks: Vec<SummaryBlock> = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();
    let flush_paragraph = |blocks: &mut Vec<SummaryBlock>, paragraph: &mut Vec<&str>| {
        if !paragraph.is_empty() {
            blocks.push(SummaryBlock::Paragraph(paragraph.join("\n")));
            paragraph.clear();
        }
    };
    for (index, line) in lines.iter().enumerate() {
        let next_non_blank = lines[index + 1..]
            .iter()
            .copied()
            .find(|next| !next.is_empty());
        if line.is_empty() {
            flush_paragraph(&mut blocks, &mut paragraph);
        } else if is_structured_summary_heading(line, next_non_blank) {
            flush_paragraph(&mut blocks, &mut paragraph);
            blocks.push(SummaryBlock::Heading((*line).to_owned()));
        } else if is_summary_bullet_line(line) {
            flush_paragraph(&mut blocks, &mut paragraph);
            let text = line
                .strip_prefix("- ")
                .or_else(|| line.strip_prefix("• "))
                .or_else(|| line.strip_prefix("* "))
                .unwrap_or(line);
            blocks.push(SummaryBlock::Bullet((*text).to_owned()));
        } else {
            paragraph.push(line);
        }
    }
    flush_paragraph(&mut blocks, &mut paragraph);
    blocks
}

/// Render parsed summary blocks with the mobile inspector typography
/// (2026-12-30 handout): primary-ink paragraphs, semibold headings with a
/// `SM` top gap (plus an `XS` tail gap so Heading -> Bullet never
/// double-spaces), and hanging-indent bullets — a `14px` muted `•` slot
/// with an `XS` gap before the text. The `•` glyph is covered by the
/// bundled Geist OFL font.
fn render_summary_blocks(mode: ThemeMode, blocks: &[SummaryBlock]) -> Column<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let mut column = Column::new().width(Length::Fill);
    for (index, block) in blocks.iter().enumerate() {
        match block {
            SummaryBlock::Paragraph(content) => {
                if index > 0 {
                    column = column.push(Space::new().height(spacing::SM));
                }
                column = column.push(
                    text(content.clone())
                        .font(UI_FONT)
                        .size(typography::BODY)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill),
                );
            }
            SummaryBlock::Heading(content) => {
                if index > 0 {
                    column = column.push(Space::new().height(spacing::SM));
                }
                column = column.push(
                    text(content.clone())
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::BODY)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill),
                );
                if index + 1 < blocks.len() {
                    column = column.push(Space::new().height(spacing::XS));
                }
            }
            SummaryBlock::Bullet(content) => {
                let previous_is_heading =
                    index > 0 && matches!(blocks[index - 1], SummaryBlock::Heading(_));
                if index > 0 && !previous_is_heading {
                    column = column.push(Space::new().height(spacing::XS));
                }
                column = column.push(
                    Row::with_children(vec![
                        container(
                            text("•")
                                .font(UI_FONT)
                                .size(typography::BODY)
                                .color(parse_hex(tokens.text_muted)),
                        )
                        .width(Length::Fixed(14.0))
                        .into(),
                        text(content.clone())
                            .font(UI_FONT)
                            .size(typography::BODY)
                            .color(parse_hex(tokens.text_primary))
                            .width(Length::Fill)
                            .into(),
                    ])
                    .align_y(Alignment::Start)
                    .spacing(spacing::XS)
                    .width(Length::Fill),
                );
            }
        }
    }
    column
}

/// Unique `(cluster_id, label)` pairs in cluster-id order, labels taken from
/// each cluster's first segment (mobile `tapeClusters` parity).
fn tape_clusters(segments: &[crate::app::TapeSegmentData]) -> Vec<(u32, String)> {
    let mut clusters: Vec<(u32, String)> = Vec::new();
    for seg in segments {
        if !clusters.iter().any(|(id, _)| *id == seg.cluster_id) {
            clusters.push((seg.cluster_id, seg.speaker_label.clone()));
        }
    }
    clusters.sort_by_key(|(cluster_id, _)| *cluster_id);
    clusters
}

/// Wrapped speaker chip strip + conditional actions panel for tape captures:
/// "Rename for this tape", "Save voice", and "Merge with another
/// speaker" (mobile `CaptureInspector.kt` speaker menu parity).
fn speaker_chip_strip<'a>(
    mode: ThemeMode,
    state: &'a AppState,
    capture: &'a Capture,
) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    let mut col = Column::new().spacing(spacing::SM).width(Length::Fill);
    col = col.push(
        text("Speakers")
            .font(UI_FONT_SEMIBOLD)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill),
    );
    let Some(segments) = state.tape_segments.get(&capture.id) else {
        return col.into();
    };
    let clusters = tape_clusters(segments);
    let chips: Vec<Element<'a, AppMessage>> = clusters
        .iter()
        .map(|(cluster_id, label)| {
            clickable_chip(
                mode,
                label.clone(),
                state
                    .speaker_chip
                    .as_ref()
                    .is_some_and(|(id, cluster)| *id == capture.id && *cluster == *cluster_id),
                AppMessage::SelectSpeakerChip {
                    capture_id: capture.id.clone(),
                    cluster_id: *cluster_id,
                },
            )
        })
        .collect();
    col = col.push(Row::with_children(chips).spacing(spacing::XS).wrap());
    if let Some((chip_capture, chip_cluster)) = &state.speaker_chip
        && *chip_capture == capture.id
    {
        col = col.push(speaker_actions(
            mode,
            state,
            capture,
            *chip_cluster,
            &clusters,
        ));
    }
    col.into()
}

/// Format a millisecond tape timestamp as `MM:SS` or `H:MM:SS`.
fn format_tape_ask_stamp(ms: u64) -> String {
    let total_seconds = ms / 1_000;
    let hours = total_seconds / 3_600;
    let minutes = (total_seconds % 3_600) / 60;
    let seconds = total_seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// Resolve a cited timestamp to `Speaker · MM:SS` when matched to a real
/// `tape_segments` turn, else plain `MM:SS`. Priority: (1) the segment whose
/// *start second* equals the cited second — a `12_000` ms cite belongs to
/// the speaker starting in that second, never the previous segment merely
/// ending there; (2) half-open containment `[start, end)`; (3) closest
/// segment start within 2,000 ms.
fn tape_citation_chip_label(ms: u64, segments: &[crate::app::TapeSegmentData]) -> String {
    let start_second = segments
        .iter()
        .find(|seg| seg.start_ms / 1_000 == ms / 1_000);
    let contained = segments
        .iter()
        .find(|seg| ms >= seg.start_ms && ms < seg.end_ms);
    let closest = segments
        .iter()
        .filter(|seg| seg.start_ms.abs_diff(ms) <= 2_000)
        .min_by_key(|seg| seg.start_ms.abs_diff(ms));
    let matched = start_second.or(contained).or(closest);
    let stamp = format_tape_ask_stamp(ms);
    match matched.map(|seg| seg.speaker_label.trim()) {
        Some(speaker) if !speaker.is_empty() => format!("{speaker} · {stamp}"),
        _ => stamp,
    }
}

/// Dot-cycle step for the busy `Thinking…` indicator: one dot advances
/// every 400 ms (mobile-parity pulse cadence).
const THINKING_DOT_STEP_MS: u64 = 400;

/// Pure busy-indicator phase: cycles `Thinking.` → `Thinking..` →
/// `Thinking...` one dot per [`THINKING_DOT_STEP_MS`], paired with a smooth
/// cosine pulse alpha in `0.45..=1.0` (peak at each step boundary, trough
/// mid-step) that drives the label's muted→primary ink interpolation.
fn thinking_indicator_text(elapsed_ms: u64) -> (&'static str, f32) {
    const DOTS: [&str; 3] = ["Thinking.", "Thinking..", "Thinking..."];
    let step = (elapsed_ms / THINKING_DOT_STEP_MS) % 3;
    let phase = (elapsed_ms % THINKING_DOT_STEP_MS) as f32 / THINKING_DOT_STEP_MS as f32
        * std::f32::consts::TAU;
    let pulse = 0.45 + 0.55 * 0.5 * (1.0 + phase.cos());
    (DOTS[step as usize], pulse)
}

/// Vocabulary parity with mobile (2026-12-30 Pass 1.6): resetting a tape
/// Ask session is `New`, never `Clear`.
const TAPE_ASK_NEW_LABEL: &str = "New";
/// Tooltip/label for the quiet under-answer Copy action.
const TAPE_ASK_COPY_TOOLTIP: &str = "Copy answer";

/// True once the tape Ask session holds a turn, answer, or error — gates
/// the bottom `New` ghost button so it never shows on an empty session.
fn tape_ask_has_chat(ask: &crate::app::TapeAskState) -> bool {
    ask.answer.is_some() || !ask.turns.is_empty() || ask.error.is_some()
}

/// Copy action gate (2026-12-30 Pass 1.6): hidden while busy/streaming and
/// for blank answers; only a settled non-blank answer can be copied.
fn tape_ask_copy_available(busy: bool, answer: &str) -> bool {
    !busy && !answer.trim().is_empty()
}

/// Quiet pack-aware Copy icon button under a settled tape answer.
fn tape_ask_copy_button<'a>(
    mode: ThemeMode,
    pack: IconPack,
    answer: String,
) -> Element<'a, AppMessage> {
    button_with_tooltip(
        mode,
        svg_icon_button(
            mode,
            pack,
            UiIcon::Copy,
            false,
            14.0,
            ButtonVariant::Ghost,
            Some(AppMessage::CopyToClipboard(answer)),
        ),
        TAPE_ASK_COPY_TOOLTIP,
    )
}

/// The dedicated "Ask" inspector tab (ADR-0012 Slice 2 Option A): the
/// grounded Q&A conversation in minimal chat grammar — right-aligned user
/// bubbles above frameless assistant replies, a `Thinking…` line under the
/// pending question while a request is in flight, a calm idle prompt while
/// the tape has no history yet, a single-row horizontal citation rail over
/// the latest answer (seek chips only when the memo audio is playable), an
/// honest error line, and the question input bar pinned at the bottom below
/// a divider. No "Open in Ask Vault" — Desktop has no separate full-screen
/// Ask Vault tab.
fn tape_ask_tab<'a>(
    mode: ThemeMode,
    pack: IconPack,
    state: &'a AppState,
    capture: &'a Capture,
    playable: bool,
) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    let mut history = Column::new().spacing(spacing::MD).width(Length::Fill);
    // Calm idle prompt while the tape has no turns, live request, answer,
    // or error yet.
    if state.tape_ask.turns.is_empty()
        && !state.tape_ask.busy
        && state.tape_ask.answer.is_none()
        && state.tape_ask.error.is_none()
    {
        history = history.push(
            text("Ask anything about this recording. Answers stay completely offline.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill),
        );
    }
    // Turns history: every completed `(question, answer)` pair, oldest
    // first (capped at 3 by the handler) — the question rides as a user
    // bubble above the frameless answer.
    let latest_answer = state.tape_ask.answer.as_deref();
    let latest_answer_in_history = latest_answer.is_some()
        && state
            .tape_ask
            .turns
            .last()
            .is_some_and(|(_, last)| Some(last.as_str()) == latest_answer);
    let citations_attach_to_latest =
        latest_answer.is_some() && !state.tape_ask.cited_timestamps_ms.is_empty();
    let turns_len = state.tape_ask.turns.len();
    for (index, (question, answer)) in state.tape_ask.turns.iter().enumerate() {
        let is_latest_settled_turn = latest_answer_in_history && index + 1 == turns_len;
        let copy_under_turn = tape_ask_copy_available(state.tape_ask.busy, answer)
            && !(is_latest_settled_turn && citations_attach_to_latest);
        let mut turn = Column::new()
            .spacing(spacing::XS)
            .width(Length::Fill)
            .push(ask_user_bubble(mode, question.clone()))
            .push(
                text(answer.clone())
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill),
            );
        if copy_under_turn {
            turn = turn.push(tape_ask_copy_button(mode, pack, answer.clone()));
        }
        history = history.push(turn);
    }
    // Live in-flight turn: the pending question bubble plus the animated
    // `Thinking…` line ride one spacing::XS column (matching the completed
    // turns' intra-turn gap). The dots cycle and the label breathes between
    // muted and primary ink only while busy — the settled form stays fully
    // deterministic for snapshot tests.
    if state.tape_ask.busy {
        let mut live = Column::new().spacing(spacing::XS).width(Length::Fill);
        if let Some(question) = state
            .tape_ask
            .pending_question
            .as_deref()
            .filter(|q| !q.trim().is_empty())
        {
            live = live.push(ask_user_bubble(mode, question.to_owned()));
        }
        let elapsed_ms = state
            .tape_ask
            .busy_started
            .map(|started| started.elapsed().as_millis())
            .unwrap_or(0);
        let (label, pulse) = thinking_indicator_text(elapsed_ms as u64);
        live = live.push(text(label).font(MONO_FONT).size(typography::CAPTION).color(
            styles::mix_colors(
                parse_hex(tokens.text_muted),
                parse_hex(tokens.text_primary),
                pulse,
            ),
        ));
        history = history.push(live);
    }
    if let Some(answer) = state.tape_ask.answer.as_deref() {
        // Skip re-rendering the latest answer when it already rides the
        // turns history (the common settled path).
        let in_history = state
            .tape_ask
            .turns
            .last()
            .is_some_and(|(_, last)| last == answer);
        let has_rail = !state.tape_ask.cited_timestamps_ms.is_empty();
        if !in_history || has_rail {
            let mut latest = Column::new().spacing(spacing::XS).width(Length::Fill);
            if !in_history {
                latest = latest.push(
                    text(answer)
                        .font(UI_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill),
                );
            }
            if has_rail {
                let segments = state
                    .tape_segments
                    .get(&capture.id)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let chips: Vec<Element<'a, AppMessage>> = state
                    .tape_ask
                    .cited_timestamps_ms
                    .iter()
                    .map(|&ms| {
                        let label = tape_citation_chip_label(ms, segments);
                        if playable {
                            clickable_chip(
                                mode,
                                label,
                                false,
                                AppMessage::Capture(CaptureMessage::AudioSeekToMs {
                                    capture_id: capture.id.clone(),
                                    position_ms: ms,
                                    auto_play: false,
                                }),
                            )
                        } else {
                            text(label)
                                .font(MONO_FONT)
                                .size(typography::CAPTION)
                                .color(parse_hex(tokens.text_muted))
                                .into()
                        }
                    })
                    .collect();
                // Citation rail: horizontal scroll with the sidebar-surface
                // edge fades (the inspector pane's own background, not the
                // page token) so clipped chips melt into the panel. The
                // viewport edges live in `tape_ask` and reset on
                // submit/clear/finish.
                let citations_rail = scrollable(
                    Row::with_children(chips)
                        .spacing(spacing::XS)
                        .align_y(Alignment::Center),
                )
                .direction(ScrollDirection::Horizontal(styles::thin_scrollbar()))
                .style(styles::scrollable_style(mode))
                .width(Length::Fill)
                .on_scroll(|viewport| {
                    let bounds = viewport.bounds();
                    let content = viewport.content_bounds();
                    let relative = viewport.relative_offset();
                    let (can_scroll_left, can_scroll_right) =
                        filter_rail_scroll_edges(bounds.width, content.width, relative.x);
                    AppMessage::Capture(CaptureMessage::SetTapeAskCitationScrollEdges {
                        can_scroll_left,
                        can_scroll_right,
                    })
                });
                latest = latest.push(horizontal_edge_faded_sidebar_rail(
                    mode,
                    citations_rail,
                    state.tape_ask.citation_can_scroll_left,
                    state.tape_ask.citation_can_scroll_right,
                ));
            }
            // Quiet Copy beneath the citation strip (or beneath the
            // standalone answer when no citations attach); never shown
            // while idle, busy, or for a blank answer (2026-12-30 Pass 1.6).
            if tape_ask_copy_available(state.tape_ask.busy, answer) {
                latest = latest.push(tape_ask_copy_button(mode, pack, answer.to_owned()));
            }
            history = history.push(latest);
        }
    }
    if let Some(err) = state.tape_ask.error.as_deref() {
        history = history.push(
            text(err)
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.error))
                .width(Length::Fill),
        );
    }
    // Question input bar: draft input + Ask/Stop, with New once a chat
    // exists (2026-12-30 Pass 1.6 vocabulary parity with mobile).
    let action_btn = if state.tape_ask.busy {
        action_button(
            mode,
            ButtonVariant::Secondary,
            "Stop",
            Some(AppMessage::Capture(CaptureMessage::CancelTapeAsk)),
        )
    } else {
        let submit = (!state.tape_ask.draft.trim().is_empty())
            .then_some(AppMessage::Capture(CaptureMessage::SubmitTapeAsk));
        action_button(mode, ButtonVariant::Primary, "Ask", submit)
    };
    let mut controls = Row::new()
        .spacing(spacing::XS)
        .align_y(Alignment::Center)
        .push(
            text_input("Ask about this tape…", &state.tape_ask.draft)
                .font(UI_FONT)
                .size(typography::SMALL)
                .padding([spacing::XS, spacing::SM])
                .style(styles::input_style(mode))
                .on_input(|val| AppMessage::Capture(CaptureMessage::TapeAskDraftChanged(val)))
                .on_submit(AppMessage::Capture(CaptureMessage::SubmitTapeAsk))
                .width(Length::Fill),
        )
        .push(action_btn);
    if tape_ask_has_chat(&state.tape_ask) {
        controls = controls.push(action_button(
            mode,
            ButtonVariant::Ghost,
            TAPE_ASK_NEW_LABEL,
            Some(AppMessage::Capture(CaptureMessage::ClearTapeAsk)),
        ));
    }
    Column::new()
        .spacing(0.0)
        .width(Length::Fill)
        .height(Length::Fill)
        .push(
            scrollable(container(history).padding(spacing::MD).width(Length::Fill))
                .direction(ScrollDirection::Vertical(styles::thin_scrollbar()))
                .style(styles::scrollable_style(mode))
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .push(divider_subtle(mode))
        .push(
            container(controls)
                .padding([spacing::SM, spacing::MD])
                .width(Length::Fill),
        )
        .into()
}

/// The actions panel under the selected chip: tape-local rename input,
/// "Save voice" (needs local tape audio), merge targets, honest
/// busy/error lines.
fn speaker_actions<'a>(
    mode: ThemeMode,
    state: &'a AppState,
    capture: &'a Capture,
    cluster_id: u32,
    clusters: &[(u32, String)],
) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    let mut col = Column::new().spacing(spacing::SM).width(Length::Fill);
    let input = text_input("Name for this speaker", &state.speaker_rename_draft)
        .on_input(AppMessage::SpeakerRenameDraftChanged)
        .on_submit(AppMessage::CommitSpeakerRename)
        .font(UI_FONT)
        .size(typography::BODY)
        .padding([spacing::XS, spacing::SMD])
        .style(styles::input_style(mode))
        .width(Length::Fill);
    col = col.push(input);
    let save_msg = (!state.speaker_rename_draft.trim().is_empty() && !state.speaker_action_busy)
        .then_some(AppMessage::CommitSpeakerRename);
    let remember_msg = (!state.speaker_action_busy
        && state.diarization_models_installed
        && capture.audio_path.is_some())
    .then_some(AppMessage::RememberTapeSpeakerVoice);
    col = col.push(
        Row::with_children(vec![
            action_button(mode, ButtonVariant::Primary, "Save name", save_msg).into(),
            action_button(mode, ButtonVariant::Secondary, "Save voice", remember_msg).into(),
        ])
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    );
    if state.speaker_action_busy {
        col = col.push(
            text("Working…")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        );
    }
    let others: Vec<(u32, String)> = clusters
        .iter()
        .filter(|(id, _)| *id != cluster_id)
        .cloned()
        .collect();
    if !others.is_empty() {
        col = col.push(
            text("Merge with another speaker")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill),
        );
        let merge_chips: Vec<Element<'a, AppMessage>> = others
            .iter()
            .map(|(id, label)| {
                clickable_chip(
                    mode,
                    label.clone(),
                    false,
                    AppMessage::MergeTapeSpeakerInto {
                        capture_id: capture.id.clone(),
                        target_cluster_id: *id,
                    },
                )
            })
            .collect();
        col = col.push(Row::with_children(merge_chips).spacing(spacing::SM).wrap());
    }
    if let Some(error) = &state.speaker_action_error {
        col = col.push(
            text(error.clone())
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.error))
                .width(Length::Fill),
        );
    }
    col.into()
}

/// One segment pill inside the stadium Overview | Ask capsule track
/// ([`styles::segmented_capsule_item_style`]) — compact height, shared
/// semibold-small grammar, pack-independent text ink from the style.
fn capsule_segment(
    mode: ThemeMode,
    label: &'static str,
    selected: bool,
    on_press: AppMessage,
) -> Element<'static, AppMessage> {
    button(
        container(
            text(label)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .width(Length::FillPortion(1))
    .height(Length::Fixed(COMPACT_BUTTON_HEIGHT))
    .padding([0.0, spacing::SMD])
    .style(styles::segmented_capsule_item_style(mode, selected))
    .on_press(on_press)
    .into()
}

/// Option A minimal chat grammar: the user's question rides as a
/// right-aligned monochrome bubble (padded [`styles::boxed_list_style`]
/// container, `240.0` max width) balanced by a leading fill space against
/// the assistant's frameless reply below.
fn ask_user_bubble<'a>(mode: ThemeMode, question: String) -> Element<'a, AppMessage> {
    Row::with_children(vec![
        Space::new().width(Length::Fill).into(),
        container(
            text(question)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens_for(mode).text_primary)),
        )
        .padding([spacing::XS, spacing::SM])
        .max_width(240.0)
        .style(styles::boxed_list_style(mode))
        .into(),
    ])
    .align_y(Alignment::Center)
    .into()
}

/// The inspector body with spring-animated linked-task checkboxes driven by
/// `MotionState::task_check_progress`. All sections use uniform
/// `surface_panel` cards with `card_header`s.
pub fn inspector_with_motion<'a>(
    state: &'a AppState,
    capture: &'a Capture,
    motion: &MotionState,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    // Single playability probe per render (the inspector re-renders at frame
    // rate during playback): the pinned band, the Overview audio cues, and
    // the trailing divider gate all share it.
    let playable_audio = capture_audio_playable(state, capture);
    let editing = state.inline_edit.editing_capture_id.as_deref() == Some(capture.id.as_str());
    let title_text = display_capture_title(&capture.title);

    // Pinned `52px` header bar matching the shell header grammar. The
    // processing telemetry strip lives in the pinned band below the
    // action bar (2027-01-01 mobile parity) — the 340px header stays
    // clean.
    let trailing_items: Vec<Element<'a, AppMessage>> = vec![button_with_tooltip(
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
    )];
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

    // Top action bar: the Local AI Process button at rest followed by
    // uniform 32x32 Edit · Copy · Share · Trash (hidden mid-edit). One
    // Stop affordance (2027-01-01 telemetry strip parity): while the
    // capture processes, the pinned-band telemetry card carries Stop
    // and the job button omits itself; `inspector_ai_action` stays the
    // pure gate (unit-tested).
    let processing = capture.ai_status == AI_PROCESSING_STATUS;
    // Element type stays inferred (`Element<'static, AppMessage>`, the
    // grammar `owned_row` requires) — no explicit `'a` annotation.
    let mut action_children = Vec::new();
    if !processing {
        action_children.push(split_action_button(
            mode,
            pack,
            UiIcon::Engine,
            inspector_process_label(capture),
            inspector_process_variant(capture),
            state.inspector_process_menu.open,
            Some(inspector_ai_action(capture)),
            Some(AppMessage::Capture(
                CaptureMessage::ToggleInspectorProcessMenu,
            )),
        ));
    }
    action_children.push(button_with_tooltip(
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
    ));
    action_children.push(button_with_tooltip(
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
    ));
    action_children.push(button_with_tooltip(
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
    ));
    action_children.push(Space::new().width(Length::Fill).into());
    action_children.push(button_with_tooltip(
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
    ));
    let action_bar = container(
        owned_row(action_children)
            .align_y(Alignment::Center)
            .spacing(spacing::XS)
            .width(Length::Fill),
    )
    .padding([spacing::XS, spacing::MD])
    .width(Length::Fill);

    // Summary group — omitted when blank or merely repeating the header title.
    // Structured rendering (mobile parity): Tape Mode `Key decisions:`-style
    // headings and bullets parse into primary-ink blocks; plain prose stays
    // one paragraph.
    let summary_trimmed = capture.summary.trim();
    let summary_card: Option<Element<'static, AppMessage>> =
        if !summary_trimmed.is_empty() && summary_trimmed != title_text.trim() {
            Some(adw::preferences_group_custom(
                mode,
                "Summary",
                None,
                None,
                render_summary_blocks(mode, &parse_summary_blocks(&capture.summary)).into(),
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
        let kind_badge_label = if is_tape_capture(capture) {
            "TAPE".to_owned()
        } else {
            kind_title(capture.kind).to_uppercase()
        };
        let kind_badge = text(kind_badge_label)
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .into();
        let mut original_body: Column<'a, AppMessage> =
            Column::new().spacing(spacing::SM).width(Length::Fill);
        // Tracks whether any content has already been pushed so the speaker
        // strip and transcript toggle never render an orphan top divider.
        let mut has_original_content = false;

        let body_text = capture.body.trim();
        if !body_text.is_empty() {
            // Tape Mode slice 4: the take's `[MM:SS]` markers ride above
            // the plain body as clickable seek pills, and the raw marker
            // lines strip out of the plain display (saved data keeps them
            // verbatim). Marker-less or audio-less captures keep every
            // line plain — no dead seek affordance.
            let marker_segments = state
                .tape_segments
                .get(&capture.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if let Some(pills) = body_marker_pills(
                mode,
                pack,
                capture,
                body_text,
                marker_segments,
                &state.marker_edit,
                playable_audio.is_some(),
            ) {
                original_body = original_body.push(
                    text("Markers")
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_secondary))
                        .width(Length::Fill),
                );
                original_body = original_body.push(pills);
                let plain = body_without_marker_lines(body_text);
                if !plain.trim().is_empty() {
                    original_body =
                        original_body.push(plain_body_lines(mode, &plain, typography::BODY));
                }
            } else {
                original_body =
                    original_body.push(plain_body_lines(mode, body_text, typography::BODY));
            }
            has_original_content = true;
        }
        if capture.ai_discarded_image {
            original_body = original_body.push(
                text("Screen discarded — unrelated to note")
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill),
            );
            has_original_content = true;
        }
        // Speaker chip strip (ADR-0011 Slice 3, mobile `CaptureInspector.kt`
        // parity): one chip per unique cluster on this tape; tapping opens
        // the actions panel (tape-local rename, "Save voice", merge with
        // another speaker). Segments load lazily on selection.
        if is_tape_capture(capture)
            && state
                .tape_segments
                .get(&capture.id)
                .is_some_and(|segments| !segments.is_empty())
        {
            if has_original_content {
                original_body = original_body.push(divider_subtle(mode));
            }
            original_body = original_body.push(speaker_chip_strip(mode, state, capture));
            has_original_content = true;
        }
        if let Some(transcript) = capture.transcript.as_deref()
            && !transcript.trim().is_empty()
        {
            if has_original_content {
                original_body = original_body.push(divider_subtle(mode));
            }
            has_original_content = true;
            // Collapsible transcript (mobile parity): collapsed by default,
            // toggled by the disclosure row; the flag resets whenever the
            // selected capture changes. Marker lines render only expanded.
            let transcript_expanded = state.inspector_transcript_expanded;
            original_body = original_body.push(
                button(
                    owned_row(vec![
                        text(if transcript_expanded {
                            "Hide transcript"
                        } else {
                            "Show transcript"
                        })
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill)
                        .into(),
                        svg_icon(
                            pack,
                            if transcript_expanded {
                                UiIcon::ChevronDown
                            } else {
                                UiIcon::ChevronRight
                            },
                            false,
                            14.0,
                            parse_hex(tokens.text_muted),
                        ),
                    ])
                    .align_y(Alignment::Center)
                    .spacing(spacing::XS)
                    .width(Length::Fill),
                )
                .padding([spacing::XS, spacing::SM])
                .width(Length::Fill)
                .style(styles::list_row_button_style(mode, false))
                .on_press(AppMessage::Capture(
                    CaptureMessage::ToggleInspectorTranscript,
                )),
            );
            if transcript_expanded {
                original_body = original_body.push(marker_button_lines(
                    mode,
                    capture,
                    transcript.trim(),
                    typography::SMALL,
                    playable_audio.is_some(),
                ));
            }
        }
        // The transcript toggle is the last divided section; keep the
        // content flag live after its assignment.
        let _ = has_original_content;
        // One honest audio caption (pure gate above): dropped entirely while
        // the pinned player holds playable audio; otherwise the duration cue
        // with an unavailable suffix, or the bare missing-file line when no
        // duration is stored.
        if let Some(cue) = audio_status_caption(
            playable_audio.is_some(),
            capture.audio_duration.as_deref(),
            capture.audio_path.is_some(),
        ) {
            original_body = original_body.push(
                text(cue)
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill),
            );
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
                            meta_row(
                                mode,
                                if is_tape_capture(other) {
                                    "Tape"
                                } else {
                                    kind_title(other.kind)
                                },
                                other.created_label.clone(),
                            )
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

    // Option A layout (ADR-0012 Slice 2): the voice memo player is pinned
    // below the action bar, and Tape captures with spoken content get an
    // Overview | Ask segment switcher — the Ask segment swaps the scroll
    // body for the dedicated grounded Q&A tab.
    let has_spoken_content = state
        .tape_segments
        .get(&capture.id)
        .is_some_and(|segments| !segments.is_empty())
        || capture
            .transcript
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty());
    let ask_available = is_tape_capture(capture) && has_spoken_content;
    let active_tab = if ask_available {
        state.inspector_tab
    } else {
        InspectorTab::Overview
    };
    let mut shell = column![header].spacing(0.0);
    if !editing {
        shell = shell.push(action_bar).push(divider_subtle(mode));
        if !processing && state.inspector_process_menu.open {
            shell = shell.push(inspector_process_override_panel(state, capture));
        }
        if processing {
            // Telemetry strip card (2027-01-01 mobile parity): the one
            // honest processing surface — stage label, counter, hairline,
            // and the single Stop affordance. The runtime tick is global
            // (`live_ai_progress`); a not-yet-polled job reads the honest
            // generic "Processing" label.
            shell = shell.push(
                container(processing_telemetry_card(
                    mode,
                    &inspector_processing_display(state.live_ai_progress.as_ref()),
                    Some(AppMessage::Capture(CaptureMessage::StopAiProcessing(
                        capture.id.clone(),
                    ))),
                ))
                .padding([spacing::SM, spacing::MD])
                .width(Length::Fill),
            );
        }
        let pinned_audio = playable_audio;
        if let Some(path) = pinned_audio {
            shell = shell.push(
                container(voice_memo_player(mode, pack, state, capture, path))
                    .padding([spacing::XS, spacing::MD])
                    .width(Length::Fill),
            );
        }
        if ask_available {
            shell = shell.push(
                container(
                    container(
                        owned_row(vec![
                            capsule_segment(
                                mode,
                                "Overview",
                                active_tab == InspectorTab::Overview,
                                AppMessage::Capture(CaptureMessage::SelectInspectorTab(
                                    InspectorTab::Overview,
                                )),
                            ),
                            capsule_segment(
                                mode,
                                "Ask",
                                active_tab == InspectorTab::Ask,
                                AppMessage::Capture(CaptureMessage::SelectInspectorTab(
                                    InspectorTab::Ask,
                                )),
                            ),
                        ])
                        .spacing(spacing::XS)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .padding(spacing::XS)
                    .width(Length::Fill)
                    .style(styles::segmented_capsule_track_style(mode)),
                )
                .padding([spacing::XS, spacing::MD])
                .width(Length::Fill),
            );
        }
        if inspector_has_pinned_band(pinned_audio.is_some(), ask_available, processing) {
            shell = shell.push(divider_subtle(mode));
        }
    }
    let body: Element<'a, AppMessage> = match active_tab {
        InspectorTab::Overview => scroll.into(),
        InspectorTab::Ask => tape_ask_tab(mode, pack, state, capture, playable_audio.is_some()),
    };
    shell
        .push(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
#[path = "inspector_tests.rs"]
mod tests;
