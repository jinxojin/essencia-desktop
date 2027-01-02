//! Feedback widgets: status indicators, badges, segmented bars, metrics,
//! empty/loading states, and error banners.
//!
//! Red appears **only** in [`SegmentState::OverLimit`],
//! [`ComponentState::Error`], and [`error_banner`] — everywhere else the
//! palette stays monochrome (docs/DESIGN_SYSTEM.md).

use crate::app::{IconPack, ThemeMode, ToastTone};
use crate::ui::icons::{PicaPose, UiIcon, mascot_bytes};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::styles::{
    ADW_TOGGLE_RADIUS, adw_confirmation_banner_style, ai_badge_style, ai_dot_style,
    download_progress_fill_style, ghost_button, mascot_container_style, no_shadow,
    on_error_ghost_button, processing_telemetry_card_style, processing_telemetry_track_style,
    segment_cell_style, toast_container_style,
};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};

use iced::widget::{
    Row, Space, button, column, container, row, svg, svg::Handle as SvgHandle, text,
};
use iced::{Alignment, Background, Border, Color, Element, Length, Pixels, Theme};

use super::controls::{
    ButtonVariant, COMPACT_CLOSE_SIZE, action_button, svg_icon, svg_icon_button,
};
use super::state::{ComponentState, state_badge};

use std::borrow::Cow;

/// One segment of a [`segmented_bar`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentState {
    /// Segment consumed by the metric — solid monochrome ink.
    Filled,
    /// Remaining capacity — quiet hairline fill.
    Empty,
    /// The last consumed segment when the limit is exceeded — the only red.
    OverLimit,
}

/// Pure segment decomposition: splits `filled` of `total` into painted
/// segments. When `over_limit`, the last filled segment (or the first, if
/// nothing is filled) flips to [`SegmentState::OverLimit`].
pub fn segment_states(total: usize, filled: usize, over_limit: bool) -> Vec<SegmentState> {
    let filled = filled.min(total);
    let mut segments = vec![SegmentState::Empty; total];
    for segment in segments.iter_mut().take(filled) {
        *segment = SegmentState::Filled;
    }
    if over_limit && total > 0 {
        let marker = filled.saturating_sub(1);
        segments[marker] = SegmentState::OverLimit;
    }
    segments
}

/// Token color for a segment; red appears only on `OverLimit`.
pub fn segment_color(mode: ThemeMode, segment: SegmentState) -> Color {
    let tokens = tokens_for(mode);
    match segment {
        SegmentState::Filled => parse_hex(tokens.text_primary),
        SegmentState::Empty => parse_hex(tokens.divider_strong),
        SegmentState::OverLimit => parse_hex(tokens.error),
    }
}

/// Meter built from discrete flat segments — no gradients, no fills beyond
/// tokens. Build `segments` with [`segment_states`].
pub fn segmented_bar<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    segments: &[SegmentState],
) -> Element<'a, Message> {
    iced::widget::Row::with_children(
        segments
            .iter()
            .copied()
            .map(|segment| {
                let color = segment_color(mode, segment);
                container(iced::widget::Space::new())
                    .width(Pixels(12.0))
                    .height(Pixels(24.0))
                    .style(segment_cell_style(color))
                    .into()
            })
            .collect::<Vec<Element<'a, Message>>>(),
    )
    .spacing(spacing::XS)
    .align_y(Alignment::Center)
    .into()
}

/// Small glyph indicator for a [`ComponentState`] in its semantic color.
/// Purely presentational — it produces no messages of its own.
pub fn status_indicator<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    state: ComponentState,
) -> Element<'a, Message> {
    row![
        text(state.shape_glyph())
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(state.indicator_color(mode))
            .align_y(Alignment::Center),
        text(state.label())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::CAPTION)
            .color(state.indicator_color(mode))
            .align_y(Alignment::Center),
    ]
    .spacing(spacing::XS)
    .align_y(Alignment::Center)
    .into()
}

/// Inline pill badge for a [`ComponentState`] — glyph + uppercase label.
pub fn inline_status_badge<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    state: ComponentState,
) -> Element<'a, Message> {
    state_badge(mode, state)
}

/// Metric value size — Doto display face, at least 28px per the spec.
pub const METRIC_SIZE: f32 = typography::XL;

/// Large numeric metric in the Doto display face with an optional caption.
pub fn metric_display<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    value: &'a str,
    caption: Option<&'a str>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let mut stack = column![
        text(value)
            .font(crate::ui::theme::fonts::DISPLAY_FONT)
            .size(METRIC_SIZE)
            .color(parse_hex(tokens.text_display))
    ]
    .spacing(spacing::XS);
    if let Some(caption) = caption {
        stack = stack.push(
            text(caption)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_secondary)),
        );
    }
    stack.into()
}

/// Canonical width of the Pica dot-matrix mascot frame.
pub const PICA_MASCOT_WIDTH: f32 = 130.0;

/// Canonical height of the Pica dot-matrix mascot frame.
pub const PICA_MASCOT_HEIGHT: f32 = 120.0;

/// Multi-color Pica dot-matrix mascot rendered at `130×120` with `color: None`
/// so all four palette colors in the SVG stay intact.
pub fn pica_mascot<'a, Message: 'a>(
    mode: ThemeMode,
    pose: PicaPose,
    frame: u8,
) -> Element<'a, Message> {
    let bytes = mascot_bytes(pose, frame, mode == ThemeMode::Light);
    container(
        svg(SvgHandle::from_memory(bytes))
            .width(PICA_MASCOT_WIDTH)
            .height(PICA_MASCOT_HEIGHT),
    )
    .width(PICA_MASCOT_WIDTH)
    .height(PICA_MASCOT_HEIGHT)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .style(mascot_container_style(mode))
    .into()
}

/// Empty state featuring the animated `130×120` Pica mascot, centered Geist
/// title, centered Geist secondary hint, and an optional CTA button.
pub fn empty_state_with_mascot<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pose: PicaPose,
    frame: u8,
    title: impl Into<Cow<'a, str>>,
    hint: impl Into<Cow<'a, str>>,
    cta: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let mut stack = column![
        pica_mascot(mode, pose, frame),
        text(title.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_primary))
            .align_x(Alignment::Center),
        text(hint.into())
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .align_x(Alignment::Center),
    ]
    .spacing(spacing::MD)
    .align_x(Alignment::Center);
    if let Some(cta_el) = cta {
        stack = stack.push(cta_el);
    }
    container(stack)
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .padding([spacing::XL, spacing::MD])
        .into()
}

/// Calm empty placeholder: centered Geist title and secondary hint with
/// balanced token padding (no raw fallback glyphs or italic serif copy).
pub fn empty_state<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    title: &'a str,
    hint: &'a str,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    container(
        column![
            text(title)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_primary))
                .align_x(Alignment::Center),
            text(hint)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .align_x(Alignment::Center),
        ]
        .spacing(spacing::SM)
        .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .align_x(Alignment::Center)
    .padding([spacing::LG, spacing::MD])
    .into()
}

/// Calm loading indicator: minimal accent dot + bar with a clean label.
pub fn loading_state<'a, Message: Clone + 'a>(mode: ThemeMode) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let bar_color = parse_hex(tokens.divider_strong);
    row![
        container(Space::new().width(AI_DOT_SIZE).height(AI_DOT_SIZE)).style(ai_dot_style(mode)),
        container(Space::new().width(24.0).height(3.0)).style(segment_cell_style(bar_color)),
        text("Loading…")
            .font(UI_FONT_SEMIBOLD)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_secondary)),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .into()
}

/// Banner style for [`error_banner`]: `error` fill, `accent_ink` text.
pub fn error_banner_style(mode: ThemeMode) -> impl Fn(&Theme) -> container::Style + Copy + 'static {
    let tokens = tokens_for(mode);
    move |_| {
        let fill = parse_hex(tokens.error);
        container::Style {
            text_color: Some(parse_hex(tokens.accent_ink)),
            background: Some(Background::Color(fill)),
            border: Border {
                color: fill,
                width: 1.0,
                radius: ADW_TOGGLE_RADIUS.into(),
            },
            shadow: no_shadow(),
            snap: false,
        }
    }
}

/// Full-width red banner for failures the user must acknowledge.
pub fn error_banner<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    message: &'a str,
) -> Element<'a, Message> {
    container(
        row![
            text(ComponentState::Error.shape_glyph())
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .align_y(Alignment::Center),
            text(message)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .width(Length::Fill)
                .align_y(Alignment::Center),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([spacing::SMD, spacing::MD])
    .style(error_banner_style(mode))
    .into()
}

/// Compact pack-aware inline copy icon button (`UiIcon::Copy`, Ghost variant).
pub fn compact_copy_icon_button<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    on_copy: Option<Message>,
) -> Element<'a, Message> {
    svg_icon_button(
        mode,
        pack,
        UiIcon::Copy,
        false,
        16.0,
        ButtonVariant::Ghost,
        on_copy,
    )
}

/// [`error_banner`] plus a pack-aware high-contrast copy icon button on the
/// red banner (`on_error_ghost_button` + `accent_ink` glyph).
pub fn copyable_error_banner_with_pack<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    message: &'a str,
    on_copy: Message,
) -> Element<'a, Message> {
    let ink = parse_hex(tokens_for(mode).accent_ink);
    let copy_btn = button(
        container(svg_icon(pack, UiIcon::Copy, false, 15.0, ink))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .width(COMPACT_CLOSE_SIZE)
    .height(COMPACT_CLOSE_SIZE)
    .padding(0)
    .style(on_error_ghost_button(mode))
    .on_press(on_copy);
    container(
        row![
            text(ComponentState::Error.shape_glyph())
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .align_y(Alignment::Center),
            text(message)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .width(Length::Fill)
                .align_y(Alignment::Center),
            copy_btn,
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([spacing::SMD, spacing::MD])
    .style(error_banner_style(mode))
    .into()
}

/// [`error_banner`] plus a compact "Copy" button that sends `on_copy`
/// (typically `AppMessage::CopyToClipboard`). `error_banner` itself stays
/// untouched for callers and tests that have no copy affordance.
pub fn copyable_error_banner<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    message: &'a str,
    on_copy: Message,
) -> Element<'a, Message> {
    copyable_error_banner_with_pack(mode, IconPack::default(), message, on_copy)
}

/// Shared inline two-step confirmation banner: warning title and copy above a
/// Ghost Cancel plus Destructive confirm pair, on a token-derived error-hairline
/// raised panel. No modal, no inline styles — callers own the Request/Confirm/
/// Cancel messages and AppState confirmation flag.
pub fn confirmation_banner<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    title: impl Into<Cow<'a, str>>,
    body: impl Into<Cow<'a, str>>,
    confirm_label: impl Into<Cow<'a, str>>,
    on_confirm: Message,
    on_cancel: Message,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let title = title.into();
    let body = body.into();
    let actions = row![
        action_button(mode, ButtonVariant::Ghost, "Cancel", Some(on_cancel)),
        action_button(
            mode,
            ButtonVariant::Destructive,
            confirm_label,
            Some(on_confirm),
        ),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);
    container(
        column![
            text(title)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill),
            text(body)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
            actions,
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill)
    .padding([spacing::SMD, spacing::MD])
    .style(adw_confirmation_banner_style(mode))
    .into()
}

/// Full-width red banner with leading icon, optional action button, and
/// optional dismiss icon button.
pub fn error_banner_with_actions<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    message: impl Into<Cow<'a, str>>,
    action: Option<(&'a str, Message)>,
    on_dismiss: Option<Message>,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let ink = parse_hex(tokens.accent_ink);
    let mut r = row![
        svg_icon(pack, UiIcon::Exposure, false, 16.0, ink),
        text(message.into())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .width(Length::Fill),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);
    if let Some((label, msg)) = action {
        r = r.push(
            button(
                container(
                    text(label)
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::CAPTION)
                        .color(ink)
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center),
                )
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            )
            .height(Length::Fixed(COMPACT_CLOSE_SIZE))
            .padding([0.0, spacing::SM])
            .style(on_error_ghost_button(mode))
            .on_press(msg),
        );
    }
    if let Some(dismiss_msg) = on_dismiss {
        r = r.push(
            button(
                container(svg_icon(pack, UiIcon::Close, false, 14.0, ink))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(COMPACT_CLOSE_SIZE)
            .height(COMPACT_CLOSE_SIZE)
            .padding(0)
            .style(on_error_ghost_button(mode))
            .on_press(dismiss_msg),
        );
    }
    container(r)
        .width(Length::Fill)
        .padding([spacing::SMD, spacing::MD])
        .style(error_banner_style(mode))
        .into()
}

/// Width of the floating toast card (multiple of 4, on the spacing grid).
pub const TOAST_WIDTH: f32 = 360.0;

/// Layer-2 toast card matching Mobile's `AppToastHost`: tone-colored border
/// via [`toast_container_style`], leading [`UiIcon`] (`About` / `Check` /
/// `Exposure` / `Close`), optional action button `(label, msg)`, and a compact
/// `UiIcon::Close` dismiss button.
pub fn toast_card<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    pack: IconPack,
    tone: ToastTone,
    message: impl Into<Cow<'a, str>>,
    action: Option<(&'a str, Message)>,
    on_dismiss: Message,
) -> Element<'a, Message> {
    let tokens = tokens_for(mode);
    let (icon, signal_ink) = match tone {
        ToastTone::Info => (UiIcon::About, parse_hex(tokens.text_secondary)),
        ToastTone::Success => (UiIcon::Check, parse_hex(tokens.success)),
        ToastTone::Warning => (UiIcon::Exposure, parse_hex(tokens.warning)),
        ToastTone::Error => (UiIcon::Close, parse_hex(tokens.error)),
    };
    let mut header = row![
        svg_icon(pack, icon, false, 16.0, signal_ink),
        text(message.into())
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);

    if let Some((label, msg)) = action {
        header = header.push(
            button(
                container(
                    text(label)
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_primary))
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center),
                )
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            )
            .height(Length::Fixed(COMPACT_CLOSE_SIZE))
            .padding([0.0, spacing::SM])
            .style(ghost_button(mode))
            .on_press(msg),
        );
    }

    header = header.push(
        button(
            container(svg_icon(
                pack,
                UiIcon::Close,
                false,
                14.0,
                parse_hex(tokens.text_secondary),
            ))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        )
        .width(COMPACT_CLOSE_SIZE)
        .height(COMPACT_CLOSE_SIZE)
        .padding(0)
        .style(ghost_button(mode))
        .on_press(on_dismiss),
    );

    container(header)
        .width(Length::Fixed(TOAST_WIDTH))
        .padding([spacing::SMD, spacing::MD])
        .style(toast_container_style(mode, tone))
        .into()
}

/// Indicator-dot footprint inside [`ai_processing_badge`].
pub const AI_DOT_SIZE: f32 = 6.0;

/// The Essential Yellow "AI is working" pill badge: a tinted
/// `essential_yellow_surface` fill, `essential_yellow_text` hairline and
/// label, and a solid `essential_yellow` dot as the activity indicator.
/// Built purely from [`crate::ui::theme::styles::ai_badge_style`] /
/// [`crate::ui::theme::styles::ai_dot_style`] — no hex literals, no shadow,
/// radius `PILL`.
pub fn ai_processing_badge<'a, Message: Clone + 'a>(
    mode: ThemeMode,
    label: impl Into<std::borrow::Cow<'a, str>>,
) -> Element<'a, Message> {
    let label = label.into();
    container(
        row![
            container(Space::new().width(AI_DOT_SIZE).height(AI_DOT_SIZE))
                .style(ai_dot_style(mode)),
            text(label)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::CAPTION)
                .align_y(Alignment::Center),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    )
    .height(Length::Fixed(24.0))
    .align_y(Alignment::Center)
    .padding([0.0, spacing::SM])
    .style(ai_badge_style(mode))
    .into()
}

/// Pure display contract for the inspector processing telemetry strip
/// (mobile parity: `inspectorProcessingDisplay`, 2027-01-01): the same
/// stage table on both shells. Determinate progress renders ONLY when
/// the real fraction is known (`total > 1`); single-step stages
/// (`diarize`, `classify`, `reduce`) and not-yet-polled runs hide the
/// counter — never a fabricated "1 / 1" or a lone trailing ellipsis.
/// Pure — unit-tested.
#[derive(Debug, Clone, PartialEq)]
pub struct InspectorProcessingDisplay {
    pub label: String,
    pub counter: Option<String>,
    pub progress: Option<f32>,
}

/// First-character uppercase, matching mobile
/// `replaceFirstChar { it.uppercase() }` for unknown stages.
fn capitalize_first(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Map a live `(stage, completed, total)` runtime tick through the
/// shared stage table. `None` (not yet polled) renders the honest
/// generic "Processing" label with an indeterminate hairline.
pub fn inspector_processing_display(
    live: Option<&crate::app::ai_runtime::LiveAiProgress>,
) -> InspectorProcessingDisplay {
    let Some((stage, completed, total)) = live else {
        return InspectorProcessingDisplay {
            label: "Processing".to_owned(),
            counter: None,
            progress: None,
        };
    };
    let normalized = stage.to_ascii_lowercase();
    let label: String = match normalized.as_str() {
        "transcribe" => "Transcribing".to_owned(),
        "processing" => "Processing".to_owned(),
        "diarize" => "Identifying speakers".to_owned(),
        "classify" => "Classifying".to_owned(),
        "map" => "Summarizing".to_owned(),
        "reduce" => "Finalizing summary".to_owned(),
        _ => capitalize_first(stage),
    };
    // Single-step stages (processing, diarize, classify, reduce) never
    // carry a counter; every other stage shows the real fraction only
    // when the total is known (total > 1) — never a fabricated "1 / 1".
    let single_step = matches!(
        normalized.as_str(),
        "processing" | "diarize" | "classify" | "reduce"
    );
    if !single_step && *total > 1 {
        let completed = (*completed).min(*total);
        InspectorProcessingDisplay {
            label,
            counter: Some(format!("{completed} / {total}")),
            progress: Some((completed as f32) / (*total as f32)),
        }
    } else {
        InspectorProcessingDisplay {
            label,
            counter: None,
            progress: None,
        }
    }
}

/// The 2px honest hairline under the telemetry strip: Essential Yellow
/// at the real fraction, or a calm centered 28% segment when the
/// fraction is unknown. Deterministic — no animation, snapshot-safe.
/// `FillPortion` parts mirror the Settings download-bar grammar and skip
/// zero portions (empty track at 0.0, full fill at 1.0), so no
/// zero-portion layout can occur.
fn processing_hairline<Message: Clone + 'static>(
    mode: ThemeMode,
    progress: Option<f32>,
) -> Element<'static, Message> {
    const TELEMETRY_BAR_HEIGHT: f32 = 2.0;
    const TELEMETRY_BAR_PORTIONS: u16 = 100;
    const TELEMETRY_SEGMENT_PORTIONS: u16 = 28;

    let bar: Row<Message> = match progress {
        Some(fraction) => {
            let filled = ((fraction.clamp(0.0, 1.0) * TELEMETRY_BAR_PORTIONS as f32).round()
                as u16)
                .min(TELEMETRY_BAR_PORTIONS);
            let remaining = TELEMETRY_BAR_PORTIONS - filled;
            let mut children: Vec<Element<'static, Message>> = Vec::new();
            if filled > 0 {
                children.push(
                    container(Space::new().width(Length::Fill).height(Length::Fill))
                        .width(Length::FillPortion(filled))
                        .height(Length::Fixed(TELEMETRY_BAR_HEIGHT))
                        .style(download_progress_fill_style(mode))
                        .into(),
                );
            }
            if remaining > 0 {
                children.push(
                    container(Space::new().width(Length::Fill).height(Length::Fill))
                        .width(Length::FillPortion(remaining))
                        .height(Length::Fixed(TELEMETRY_BAR_HEIGHT))
                        .style(processing_telemetry_track_style(mode))
                        .into(),
                );
            }
            Row::with_children(children)
        }
        None => {
            // Calm centered 28% segment: 36 / 28 / 36 portions.
            let side = (TELEMETRY_BAR_PORTIONS - TELEMETRY_SEGMENT_PORTIONS) / 2;
            Row::with_children(vec![
                container(Space::new())
                    .width(Length::FillPortion(side))
                    .into(),
                container(Space::new().width(Length::Fill).height(Length::Fill))
                    .width(Length::FillPortion(TELEMETRY_SEGMENT_PORTIONS))
                    .height(Length::Fixed(TELEMETRY_BAR_HEIGHT))
                    .style(download_progress_fill_style(mode))
                    .into(),
                container(Space::new())
                    .width(Length::FillPortion(side))
                    .into(),
            ])
        }
    };
    let track = container(bar)
        .width(Length::Fill)
        .height(Length::Fixed(TELEMETRY_BAR_HEIGHT));
    if progress.is_none() {
        // The indeterminate segment rides on the continuous 2px
        // surface_raised track (same track style the determinate
        // remainder uses).
        track.style(processing_telemetry_track_style(mode)).into()
    } else {
        track.into()
    }
}

/// Inspector processing telemetry strip (mobile parity:
/// `EssenciaProcessingCard`, 2027-01-01): stage label + optional
/// tabular counter on top, a compact monochrome Stop, and the honest
/// 2px hairline below. Essential Yellow carries progress (the fill /
/// the centered segment); the Stop control stays calm monochrome —
/// never a second Execute. Deterministic: no animation, snapshot-safe.
/// Owns its strings so callers may build it from a per-frame display
/// temporary.
pub fn processing_telemetry_card<Message: Clone + 'static>(
    mode: ThemeMode,
    display: &InspectorProcessingDisplay,
    on_stop: Option<Message>,
) -> Element<'static, Message> {
    let tokens = tokens_for(mode);
    let mut top = row![
        text(display.label.clone())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_primary))
            .align_y(Alignment::Center),
    ];
    if let Some(counter) = display.counter.as_deref() {
        top = top.push(
            text(counter.to_owned())
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_secondary))
                .align_y(Alignment::Center),
        );
    }
    let top = top
        .push(Space::new().width(Length::Fill))
        .push(action_button(
            mode,
            ButtonVariant::Secondary,
            "Stop",
            on_stop,
        ))
        .spacing(spacing::SM)
        .align_y(Alignment::Center);
    container(
        column![top, processing_hairline::<Message>(mode, display.progress)].spacing(spacing::SMD),
    )
    .width(Length::Fill)
    .padding([spacing::SM, spacing::MD])
    .style(processing_telemetry_card_style(mode))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{AppMessage, CaptureMessage};
    use crate::ui::theme::{radius, theme_for};

    const MODES: [ThemeMode; 3] = [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark];

    #[test]
    fn ai_processing_badge_is_essential_yellow_and_shadowless_in_all_modes() {
        for mode in MODES {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let _badge: Element<'static, AppMessage> = ai_processing_badge(mode, "Summarizing…");

            let badge_style = ai_badge_style(mode)(&theme);
            assert_eq!(
                badge_style.background,
                Some(Background::Color(parse_hex(
                    tokens.essential_yellow_surface
                )))
            );
            assert_eq!(
                badge_style.border.color,
                parse_hex(tokens.essential_yellow_text)
            );
            assert_eq!(
                badge_style.text_color,
                Some(parse_hex(tokens.essential_yellow_text))
            );
            assert_eq!(badge_style.border.radius, radius::PILL.into());
            assert_eq!(badge_style.shadow, no_shadow());

            let dot_style = ai_dot_style(mode)(&theme);
            assert_eq!(
                dot_style.background,
                Some(Background::Color(parse_hex(tokens.essential_yellow)))
            );
            assert_eq!(dot_style.shadow, no_shadow());
            assert_eq!(AI_DOT_SIZE, 6.0);
        }
    }

    /// Shared stage contract (mobile parity: `inspectorProcessingDisplay`,
    /// 2027-01-01): identical labels on both shells; the counter +
    /// fraction render only for multi-step stages with a known total.
    #[test]
    fn inspector_processing_display_covers_every_stage() {
        use crate::app::ai_runtime::LiveAiProgress;
        // Not-yet-polled: honest generic label, indeterminate.
        assert_eq!(
            inspector_processing_display(None),
            InspectorProcessingDisplay {
                label: "Processing".to_owned(),
                counter: None,
                progress: None,
            }
        );
        // Multi-step stages with a known total carry counter + fraction.
        let live: LiveAiProgress = ("transcribe".to_owned(), 3, 12);
        let display = inspector_processing_display(Some(&live));
        assert_eq!(display.label, "Transcribing");
        assert_eq!(display.counter.as_deref(), Some("3 / 12"));
        assert_eq!(display.progress, Some(0.25));
        let live: LiveAiProgress = ("map".to_owned(), 2, 4);
        let display = inspector_processing_display(Some(&live));
        assert_eq!(display.label, "Summarizing");
        assert_eq!(display.counter.as_deref(), Some("2 / 4"));
        assert_eq!(display.progress, Some(0.5));
        // Generic processing stage (case-insensitive) maps to
        // "Processing" with no counter and no fraction.
        for stage in ["processing", "Processing", "PROCESSING"] {
            let live: LiveAiProgress = (stage.to_owned(), 0, 1);
            assert_eq!(
                inspector_processing_display(Some(&live)),
                InspectorProcessingDisplay {
                    label: "Processing".to_owned(),
                    counter: None,
                    progress: None,
                },
                "processing stage {stage}"
            );
            let live: LiveAiProgress = (stage.to_owned(), 3, 9);
            assert_eq!(
                inspector_processing_display(Some(&live)),
                InspectorProcessingDisplay {
                    label: "Processing".to_owned(),
                    counter: None,
                    progress: None,
                },
                "processing stage {stage} stays indeterminate"
            );
        }
        // Single-step stages never carry a counter, even with a total.
        for (stage, label) in [
            ("diarize", "Identifying speakers"),
            ("classify", "Classifying"),
            ("reduce", "Finalizing summary"),
        ] {
            let live: LiveAiProgress = (stage.to_owned(), 2, 4);
            assert_eq!(
                inspector_processing_display(Some(&live)),
                InspectorProcessingDisplay {
                    label: label.to_owned(),
                    counter: None,
                    progress: None,
                },
                "single-step stage {stage}"
            );
        }
        // total == 1 suppression for multi-step stages: no "1 / 1".
        let live: LiveAiProgress = ("transcribe".to_owned(), 1, 1);
        assert_eq!(
            inspector_processing_display(Some(&live)),
            InspectorProcessingDisplay {
                label: "Transcribing".to_owned(),
                counter: None,
                progress: None,
            }
        );
        // Unknown stage: capitalized as-is; counter only when total > 1.
        let live: LiveAiProgress = ("embed".to_owned(), 3, 9);
        let display = inspector_processing_display(Some(&live));
        assert_eq!(display.label, "Embed");
        assert_eq!(display.counter.as_deref(), Some("3 / 9"));
        assert_eq!(display.progress, Some(3.0 / 9.0));
        // Out-of-bounds completed clamps into the fraction.
        let live: LiveAiProgress = ("transcribe".to_owned(), 15, 12);
        assert_eq!(
            inspector_processing_display(Some(&live)).progress,
            Some(1.0)
        );
    }

    /// The telemetry strip constructs cleanly across all three themes
    /// for determinate (0.0 / 0.25 / 1.0) and indeterminate states —
    /// zero-portion FillPortion layout never panics.
    #[test]
    fn processing_telemetry_card_constructs_in_all_modes_and_states() {
        for mode in MODES {
            for progress in [Some(0.0), Some(0.25), Some(1.0), None] {
                let display = InspectorProcessingDisplay {
                    label: "Transcribing".to_owned(),
                    counter: Some("3 / 12".to_owned()),
                    progress,
                };
                let _card: Element<'static, AppMessage> = processing_telemetry_card(
                    mode,
                    &display,
                    Some(AppMessage::Capture(CaptureMessage::StopAiProcessing(
                        "cap-1".to_owned(),
                    ))),
                );
            }
        }
    }

    #[test]
    fn segment_states_partitions_correctly() {
        assert_eq!(
            segment_states(5, 3, false),
            vec![
                SegmentState::Filled,
                SegmentState::Filled,
                SegmentState::Filled,
                SegmentState::Empty,
                SegmentState::Empty,
            ]
        );
        assert_eq!(segment_states(4, 0, false), vec![SegmentState::Empty; 4]);
        assert_eq!(segment_states(3, 9, false), vec![SegmentState::Filled; 3]);
        assert_eq!(
            segment_states(4, 2, true),
            vec![
                SegmentState::Filled,
                SegmentState::OverLimit,
                SegmentState::Empty,
                SegmentState::Empty,
            ]
        );
        assert_eq!(
            segment_states(3, 0, true),
            vec![
                SegmentState::OverLimit,
                SegmentState::Empty,
                SegmentState::Empty,
            ]
        );
        assert_eq!(segment_states(0, 0, true), Vec::<SegmentState>::new());
    }

    #[test]
    fn red_only_appears_for_over_limit_segments() {
        for mode in MODES {
            let red = parse_hex(tokens_for(mode).error);
            assert_eq!(segment_color(mode, SegmentState::OverLimit), red);
            assert_ne!(segment_color(mode, SegmentState::Filled), red);
            assert_ne!(segment_color(mode, SegmentState::Empty), red);

            for segment in segment_states(6, 4, false) {
                assert_ne!(segment_color(mode, segment), red);
            }
            let _bar: Element<'static, AppMessage> =
                segmented_bar(mode, &segment_states(6, 4, true));
        }
    }

    #[test]
    fn metric_display_uses_doto_at_28px_or_more() {
        const { assert!(METRIC_SIZE >= 28.0) };
        for mode in MODES {
            let _metric: Element<'static, AppMessage> =
                metric_display(mode, "1,024", Some("TASKS"));
            let _bare: Element<'static, AppMessage> = metric_display(mode, "42", None);
        }
    }

    #[test]
    fn confirmation_banner_is_token_derived_and_constructs_in_all_modes() {
        for mode in MODES {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let style = crate::ui::theme::styles::confirmation_banner_style(mode)(&theme);
            assert_eq!(
                style.background,
                Some(Background::Color(parse_hex(tokens.surface_raised)))
            );
            assert_eq!(style.border.color, parse_hex(tokens.error));
            assert_eq!(style.border.radius, radius::MEDIUM.into());
            assert_eq!(style.text_color, Some(parse_hex(tokens.text_primary)));
            let _banner: Element<'static, AppMessage> = confirmation_banner(
                mode,
                "Clear the local workspace?",
                "This cannot be undone.",
                "Clear workspace",
                AppMessage::ConfirmClearWorkspace,
                AppMessage::CancelClearWorkspace,
            );
        }
    }

    #[test]
    fn error_banner_is_the_red_signal_with_ink_text() {
        for mode in MODES {
            let theme = theme_for(mode);
            let tokens = tokens_for(mode);
            let style = error_banner_style(mode)(&theme);
            assert_eq!(
                style.background,
                Some(Background::Color(parse_hex(tokens.error)))
            );
            assert_eq!(style.text_color, Some(parse_hex(tokens.accent_ink)));
            let _banner: Element<'static, AppMessage> = error_banner(mode, "Sync failed");
        }
    }

    #[test]
    fn feedback_states_construct_in_both_modes() {
        for mode in MODES {
            for state in [
                ComponentState::Idle,
                ComponentState::Running,
                ComponentState::NeedsInput,
                ComponentState::Done,
                ComponentState::Error,
            ] {
                let _badge: Element<'static, AppMessage> = inline_status_badge(mode, state);
                let _indicator: Element<'static, AppMessage> = status_indicator(mode, state);
            }
            let _empty: Element<'static, AppMessage> =
                empty_state(mode, "Nothing here", "Add the first item to begin.");
            let _loading: Element<'static, AppMessage> = loading_state(mode);
        }
    }

    #[test]
    fn backgroundless_indicators_use_indicator_color_in_both_modes() {
        for mode in MODES {
            let tokens = tokens_for(mode);
            // Running/Error must never reuse the pill-foreground colours that
            // are invisible without a fill (background / accent_ink).
            assert_eq!(
                ComponentState::Running.indicator_color(mode),
                parse_hex(tokens.text_primary)
            );
            assert_ne!(
                ComponentState::Running.indicator_color(mode),
                parse_hex(tokens.background)
            );
            assert_eq!(
                ComponentState::Error.indicator_color(mode),
                parse_hex(tokens.accent_text)
            );
            assert_ne!(
                ComponentState::Error.indicator_color(mode),
                parse_hex(tokens.accent_ink)
            );
            assert_ne!(
                ComponentState::Error.indicator_color(mode),
                parse_hex(tokens.background)
            );
        }
    }

    #[test]
    fn mascot_toast_and_error_banner_actions_construct_in_all_modes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            for frame in 0..3 {
                let _mascot: Element<'static, AppMessage> =
                    pica_mascot(mode, PicaPose::ForYou, frame);
                let _empty: Element<'static, AppMessage> = empty_state_with_mascot(
                    mode,
                    PicaPose::Library,
                    frame,
                    "No captures",
                    "Save something to see it here.",
                    None,
                );
            }
            for tone in [
                ToastTone::Info,
                ToastTone::Success,
                ToastTone::Warning,
                ToastTone::Error,
            ] {
                let _toast: Element<'static, AppMessage> = toast_card(
                    mode,
                    IconPack::Classic,
                    tone,
                    "Saved.",
                    Some(("Undo", AppMessage::DismissToast)),
                    AppMessage::DismissToast,
                );
                let _toast_plain: Element<'static, AppMessage> = toast_card(
                    mode,
                    IconPack::DotMatrix,
                    tone,
                    "Done.",
                    None,
                    AppMessage::DismissToast,
                );
            }
            let _banner: Element<'static, AppMessage> = error_banner_with_actions(
                mode,
                IconPack::Classic,
                "Disk full",
                Some(("Retry", AppMessage::DismissToast)),
                Some(AppMessage::DismissToast),
            );
        }
        assert_eq!(PICA_MASCOT_WIDTH, 130.0);
        assert_eq!(PICA_MASCOT_HEIGHT, 120.0);
    }
}
