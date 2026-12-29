//! Layer 2 — Tape Mode recorder overlay (mobile ADR-0111 parity, Tape Mode
//! slice 4 rebrand): a scrim-anchored card with the phase-gated status pill
//! (Signal Red strictly while recording, muted otherwise), sample-counted
//! clock, segmented RMS meter, title input, the read-only grouped `[MM:SS]`
//! timestamp pill strip (Tape Mode slice 3 pure markers — the free-text
//! NOTES field is gone), the clickable `Add marker` button beside the
//! `M` / `Ctrl+M` hint, and Pause / Save / Discard controls with a two-step
//! inline confirm for takes past the 5 s threshold. All widget styles come
//! from `theme::styles` — no inline closures or literals here.

use iced::widget::{Column, Container, Row, Space, container, text};
use iced::{Alignment, Color, Element, Length};

use crate::app::meeting::{body_marker_stamps, format_marker_stamp};
use crate::app::{AppMessage, AppState, CaptureMessage, MeetingPhase};
use crate::ui::components::controls::{
    ButtonVariant, action_button, compact_action_button, icon_label_button, label_for_input,
    labeled_input, svg_icon, svg_icon_button,
};
use crate::ui::icons::UiIcon;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};

use super::modals::{RMS_METER_SEGMENTS, format_voice_duration, rms_active_segments};

/// Width of the fixed recorder card.
const MEETING_CARD_WIDTH: f32 = 520.0;
/// Width of one live RMS meter segment (Quick Capture parity).
const MEETING_SEGMENT_WIDTH: f32 = 6.0;
/// Height of one live RMS meter segment (Quick Capture parity).
const MEETING_SEGMENT_HEIGHT: f32 = 14.0;

/// The Tape Mode overlay: mounted above every modal layer while
/// [`crate::app::MeetingState::open`]. The scrim deliberately does NOT
/// close on backdrop click — an active take is only ended by Save,
/// Discard, or the guarded Esc path (app layer).
pub fn meeting_overlay<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let scrim = container(
        container(card_column(state))
            .width(Length::Fixed(MEETING_CARD_WIDTH))
            .padding(spacing::LG)
            .style(styles::modal_card_style(mode)),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .style(styles::modal_scrim_style(mode));
    scrim.into()
}

fn card_column<'a>(state: &'a AppState) -> Column<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let meeting = &state.meeting;

    let header = Row::with_children(vec![
        text("Tape")
            .font(UI_FONT_SEMIBOLD)
            .size(typography::MD)
            .color(parse_hex(tokens.text_display))
            .width(Length::Fill)
            .align_y(Alignment::Center)
            .into(),
        svg_icon_button(
            mode,
            pack,
            UiIcon::Close,
            false,
            14.0,
            ButtonVariant::Ghost,
            Some(AppMessage::Capture(CaptureMessage::CloseMeetingRecorder)),
        ),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::SM);

    Column::new()
        .spacing(spacing::MD)
        .width(Length::Fill)
        .push(header)
        .push(telemetry_row(mode, pack, state))
        .push(labeled_input(
            mode,
            "TITLE",
            "Tape title",
            &meeting.title,
            |title| AppMessage::Capture(CaptureMessage::MeetingTitleChanged(title)),
            None,
            false,
        ))
        .push(marker_strip(mode, state))
        .push(marker_row(mode, state))
        .push(action_row(mode, pack, state))
}

/// Read-only grouped timestamp strip (Tape Mode slice 3/4): one `[MM:SS]`
/// pill per marker added via `Add marker` or `M` / `Ctrl+M`, parsed from the
/// body draft. Bare stamps and legacy `[MM:SS] label` lines both render
/// their stamp; the strip is display-only (the saved body keeps every line
/// verbatim), and the muted caption stands in while no marker exists yet.
fn marker_strip(mode: crate::app::ThemeMode, state: &AppState) -> Column<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let mut strip = Column::new().spacing(spacing::XS).width(Length::Fill);
    strip = strip.push(label_for_input(mode, "MARKERS"));
    let stamps = body_marker_stamps(&state.meeting.body);
    if stamps.is_empty() {
        strip = strip.push(
            text("No markers yet")
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted)),
        );
    } else {
        let pills: Vec<Element<'static, AppMessage>> = stamps
            .iter()
            .map(|ms| {
                container(
                    text(format_marker_stamp(*ms))
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_secondary))
                        .align_y(Alignment::Center),
                )
                .height(Length::Fixed(24.0))
                .padding([0.0, spacing::SM])
                .align_y(Alignment::Center)
                .style(styles::marker_stamp_style(mode))
                .into()
            })
            .collect();
        strip = strip.push(Row::with_children(pills).spacing(spacing::XS).wrap());
    }
    strip
}

/// Phase-gated status pill (Signal Red only while recording) + monospace
/// clock + segmented live RMS meter — the Quick Capture recording language,
/// mirrored for the tape draft.
fn telemetry_row(
    mode: crate::app::ThemeMode,
    pack: crate::app::IconPack,
    state: &AppState,
) -> Row<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let meeting = &state.meeting;
    let paused = meeting.phase == MeetingPhase::Paused;
    // Signal Red is a live-recording signal only: idle READY and PAUSED
    // render the muted pill, never the red accent.
    let pill: Element<'static, AppMessage> = match meeting.phase {
        MeetingPhase::Recording => recording_pill(mode, pack, "RECORDING").into(),
        MeetingPhase::Idle => muted_pill(mode, pack, "READY").into(),
        MeetingPhase::Paused => muted_pill(mode, pack, "PAUSED").into(),
    };

    let meter_lit = if paused {
        0
    } else {
        rms_active_segments(meeting.rms, RMS_METER_SEGMENTS)
    };
    let meter = Row::with_children(
        (0..RMS_METER_SEGMENTS)
            .map(|index| {
                container(
                    Space::new()
                        .width(Length::Fixed(MEETING_SEGMENT_WIDTH))
                        .height(Length::Fixed(MEETING_SEGMENT_HEIGHT)),
                )
                .style(styles::segment_cell_style(parse_hex(
                    if index < meter_lit {
                        tokens.accent
                    } else {
                        tokens.divider_strong
                    },
                )))
                .into()
            })
            .collect::<Vec<Element<'static, AppMessage>>>(),
    )
    .spacing(spacing::XS)
    .align_y(Alignment::Center);

    Row::with_children(vec![
        pill,
        text(format_voice_duration(meeting.elapsed_ms))
            .font(MONO_FONT)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_display))
            .into(),
        meter.into(),
        Space::new().width(Length::Fill).into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::SM)
    .width(Length::Fill)
}

/// Shared pill row: Microphone glyph + mono caption label tinted `ink`.
fn pill_row(
    pack: crate::app::IconPack,
    label: &'static str,
    ink: Color,
) -> Row<'static, AppMessage> {
    Row::with_children(vec![
        svg_icon(pack, UiIcon::Microphone, false, 14.0, ink),
        text(label)
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(ink)
            .align_y(Alignment::Center)
            .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::XS)
}

/// Live-recording pill: the solid Signal Red fill — the only red signal in
/// the overlay, strictly for `MeetingPhase::Recording`.
fn recording_pill(
    mode: crate::app::ThemeMode,
    pack: crate::app::IconPack,
    label: &'static str,
) -> Container<'static, AppMessage> {
    let ink = parse_hex(tokens_for(mode).accent_ink);
    container(pill_row(pack, label, ink))
        .height(Length::Fixed(24.0))
        .align_y(Alignment::Center)
        .padding([0.0, spacing::SM])
        .style(styles::recording_pill_style(mode))
}

/// Muted status pill for idle READY / PAUSED: elevated surface with
/// secondary ink — never the red recording accent.
fn muted_pill(
    mode: crate::app::ThemeMode,
    pack: crate::app::IconPack,
    label: &'static str,
) -> Container<'static, AppMessage> {
    let ink = parse_hex(tokens_for(mode).text_secondary);
    container(pill_row(pack, label, ink))
        .height(Length::Fixed(24.0))
        .align_y(Alignment::Center)
        .padding([0.0, spacing::SM])
        .style(styles::muted_pill_style(mode))
}

/// Marker row: the clickable `Add marker` Secondary button beside the muted
/// `M` / `Ctrl+M` hotkey grammar. The button is inert while no take is live;
/// the hotkeys stay gated by the app handler either way.
fn marker_row(mode: crate::app::ThemeMode, state: &AppState) -> Row<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let marker_on_press = state
        .meeting
        .recording_active()
        .then_some(AppMessage::Capture(CaptureMessage::AddMeetingMarker));
    Row::with_children(vec![
        compact_action_button(
            mode,
            ButtonVariant::Secondary,
            "Add marker",
            marker_on_press,
        )
        .into(),
        text("Mark the current moment with M or Ctrl+M")
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .align_y(Alignment::Center)
            .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::SM)
}

/// Pause/Resume, Save & process, and Discard — the three honest endings.
/// A take past the 5 s threshold swaps the Discard slot to the inline
/// two-step confirm (Cancel Ghost + Confirm discard Destructive) until the
/// choice is resolved.
fn action_row(
    mode: crate::app::ThemeMode,
    pack: crate::app::IconPack,
    state: &AppState,
) -> Row<'static, AppMessage> {
    let paused = state.meeting.phase == MeetingPhase::Paused;
    let mut children: Vec<Element<'static, AppMessage>> = if state.meeting.confirm_discard {
        vec![
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Cancel",
                Some(AppMessage::Capture(CaptureMessage::CancelMeetingDiscard)),
            )
            .into(),
            action_button(
                mode,
                ButtonVariant::Destructive,
                "Confirm discard",
                Some(AppMessage::Capture(CaptureMessage::DiscardMeetingRecording)),
            )
            .into(),
        ]
    } else {
        vec![
            action_button(
                mode,
                ButtonVariant::Ghost,
                "Discard",
                Some(AppMessage::Capture(CaptureMessage::DiscardMeetingRecording)),
            )
            .into(),
        ]
    };
    children.push(Space::new().width(Length::Fill).into());
    children.push(
        icon_label_button(
            mode,
            pack,
            if paused { UiIcon::Play } else { UiIcon::Pause },
            if paused { "Resume" } else { "Pause" },
            ButtonVariant::Secondary,
            Some(AppMessage::Capture(CaptureMessage::ToggleMeetingPause)),
        )
        .width(Length::Fixed(116.0))
        .into(),
    );
    children.push(
        icon_label_button(
            mode,
            pack,
            UiIcon::Check,
            "Save & process",
            ButtonVariant::Execute,
            Some(AppMessage::Capture(CaptureMessage::SaveMeetingRecording)),
        )
        .width(Length::Fixed(164.0))
        .into(),
    );
    Row::with_children(children)
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .width(Length::Fill)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_renders_for_an_idle_session() {
        let state = crate::app::boot();
        let _element = meeting_overlay(&state);
    }

    #[test]
    fn overlay_renders_while_recording_with_live_telemetry() {
        let mut state = crate::app::boot();
        state.meeting.open = true;
        state.meeting.phase = MeetingPhase::Recording;
        state.meeting.elapsed_ms = 65_000;
        state.meeting.rms = 0.5;
        // Bare slice-3 stamps plus a legacy labelled line: the strip reads
        // both tolerantly.
        state.meeting.body = "[00:12] kickoff\n[01:05]\n".to_owned();
        let _element = meeting_overlay(&state);
    }

    #[test]
    fn overlay_renders_the_two_step_discard_confirm_and_muted_paused_pill() {
        let mut state = crate::app::boot();
        state.meeting.open = true;
        state.meeting.phase = MeetingPhase::Recording;
        state.meeting.elapsed_ms = 30_000;
        state.meeting.confirm_discard = true;
        let _element = meeting_overlay(&state);

        let mut paused = crate::app::boot();
        paused.meeting.open = true;
        paused.meeting.phase = MeetingPhase::Paused;
        paused.meeting.elapsed_ms = 30_000;
        let _element = meeting_overlay(&paused);
    }
}
