//! Layer 2 — Tape Mode recorder overlay (mobile ADR-0111 parity, Tape Mode
//! slice 4 rebrand + EssenciaTapeDeck blueprint): a scrim-anchored card with
//! the single-line header ("Tape" left, live Signal Red / muted status dot +
//! label, compact × close right), the EssenciaTapeDeck telemetry card
//! (pack-aware twin reels, centered [Play/Pause] + `MM:SS` transport, the
//! 12-square RMS meter, and the Essential Yellow cue bridge — see
//! [`crate::ui::components::tape_deck`]), the always-visible MARKERS card
//! (count right, slot-0 `[+]` add pill, read-only mono `[MM:SS]` stamps),
//! and the single Execute Save above the guarded Ghost Discard. The middle
//! Pause / Add-marker row is fully retired: pause lives in the deck
//! transport, markers in the card. All widget styles come from
//! `theme::styles` — no inline closures or literals here.

use std::borrow::Cow;

use iced::widget::{Column, Container, Row, Space, container, text};
use iced::{Alignment, Element, Length};

use crate::app::meeting::{body_marker_stamps, format_marker_stamp};
use crate::app::{AppMessage, AppState, CaptureMessage, IconPack, MeetingPhase, ThemeMode};
use crate::ui::components::controls::{
    ButtonVariant, action_button_fill, compact_action_button, label_for_input, svg_icon_button,
};
use crate::ui::components::tape_deck::{TapeDeck, tape_deck};
use crate::ui::icons::UiIcon;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};

use super::modals::{RMS_METER_SEGMENTS, format_voice_duration, rms_active_segments};

/// Width of the fixed recorder card.
const MEETING_CARD_WIDTH: f32 = 520.0;
/// Deck SVG width: the card's inner width after the LG outer padding AND
/// the SMD card padding on both sides (the twin reels sit at its edges,
/// the cue bridge spans them — the deck must never overflow the panel).
const MEETING_DECK_WIDTH: f32 = MEETING_CARD_WIDTH - 2.0 * spacing::LG - 2.0 * spacing::SMD;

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
    Column::new()
        .spacing(spacing::MD)
        .width(Length::Fill)
        .push(header(mode, pack, state))
        .push(deck_card(mode, pack, state))
        .push(marker_card(mode, state))
        .push(action_column(mode, state))
}

/// Single-line header (mobile sheet parity): "Tape" leads, the live status
/// trails — a Signal Red dot strictly while recording, the muted dot for
/// paused/idle — and the compact × close button ends the row.
fn header(mode: ThemeMode, pack: IconPack, state: &AppState) -> Row<'static, AppMessage> {
    let tokens = tokens_for(mode);
    // Signal Red is a live-recording signal only: paused and idle render
    // the muted dot + label, never the red accent.
    let (dot_color, label) = match state.meeting.phase {
        MeetingPhase::Recording => (parse_hex(tokens.accent), "Recording"),
        MeetingPhase::Paused => (parse_hex(tokens.text_muted), "Paused"),
        MeetingPhase::Idle => (parse_hex(tokens.text_muted), "Not recording"),
        MeetingPhase::Starting => (parse_hex(tokens.text_muted), "Starting…"),
        MeetingPhase::Stopping => (parse_hex(tokens.text_muted), "Stopping"),
    };
    let dot = container(
        Space::new()
            .width(Length::Fixed(spacing::SM))
            .height(Length::Fixed(spacing::SM)),
    )
    .style(styles::tape_status_dot_style(dot_color));
    Row::with_children(vec![
        text("Tape")
            .font(UI_FONT_SEMIBOLD)
            .size(typography::MD)
            .color(parse_hex(tokens.text_display))
            .width(Length::Fill)
            .align_y(Alignment::Center)
            .into(),
        dot.into(),
        text(label)
            .font(MONO_FONT)
            .size(typography::SMALL)
            .color(dot_color)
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
    .spacing(spacing::SM)
}

/// The EssenciaTapeDeck telemetry card: twin pack-aware 48px reels, the
/// centered [Play/Pause] + `MM:SS` transport, the 12-square RMS meter,
/// and the Essential Yellow cue bridge — geometry and the marker glow
/// envelope live in [`crate::ui::components::tape_deck`]. The state-driven
/// reel angles advance via `MeetingState::step_tape_reels` (a pause coasts
/// them to rest), the marker drop pulses the envelope on both reels and
/// the bridge, and reduced motion keeps the angles at rest with an
/// opacity-only pulse.
fn deck_card(mode: ThemeMode, pack: IconPack, state: &AppState) -> Container<'static, AppMessage> {
    let paused = state.meeting.phase == MeetingPhase::Paused;
    let deck = TapeDeck {
        mode,
        pack,
        width: MEETING_DECK_WIDTH,
        left_angle_deg: state.meeting.left_angle_deg,
        right_angle_deg: state.meeting.right_angle_deg,
        // Wall-clock ms since the last marker drop — the envelope outlives
        // a pause (the elapsed clock freezes, the pulse does not).
        cue_elapsed_ms: state
            .meeting
            .marker_pulse_started
            .map(|start| start.elapsed().as_millis() as u64),
        reduced_motion: state.reduced_motion,
        paused,
        clock: Cow::Owned(format_voice_duration(state.meeting.elapsed_ms)),
        meter_lit: if paused {
            0
        } else {
            rms_active_segments(state.meeting.rms, RMS_METER_SEGMENTS)
        },
        on_toggle_play_pause: AppMessage::Capture(CaptureMessage::ToggleMeetingPause),
    };
    container(tape_deck(deck))
        .width(Length::Fill)
        .padding(spacing::SMD)
        .style(styles::surface_raised_panel(mode))
}

/// Always-visible MARKERS card (mobile sheet parity — the row height never
/// jumps): the label leads, the marker count trails in mono, and slot 0 is
/// the `[+]` add pill followed by one read-only mono `[MM:SS]` stamp per
/// marker in a single horizontally scrolling row. The add pill is inert
/// while no take is live; the `M` / `Ctrl+M` hotkeys stay gated by the app
/// handler either way.
fn marker_card(mode: ThemeMode, state: &AppState) -> Container<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let stamps = body_marker_stamps(&state.meeting.body);
    let header = Row::with_children(vec![
        container(label_for_input(mode, "MARKERS"))
            .width(Length::Fill)
            .into(),
        text(stamps.len().to_string())
            .font(MONO_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .align_y(Alignment::Center)
            .into(),
    ])
    .align_y(Alignment::Center)
    .width(Length::Fill);
    let can_mark = state.meeting.recording_active()
        && !stamps
            .iter()
            .any(|&ms| ms / 1000 == state.meeting.elapsed_ms / 1000);
    let add = compact_action_button(
        mode,
        ButtonVariant::Secondary,
        "+",
        can_mark.then_some(AppMessage::Capture(CaptureMessage::AddMeetingMarker)),
    );
    let mut pills: Vec<Element<'static, AppMessage>> = vec![add.into()];
    // Read-only stamps (Tape Mode slice 3): display-only, the saved body
    // keeps every line verbatim.
    pills.extend(stamps.iter().map(|ms| {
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
    }));
    // Wrapping row (deep sweep): every marker stamp stays visible — the
    // horizontal scrollable that hid markers off-screen is retired.
    let pills_row = Row::with_children(pills)
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .wrap();
    container(
        Column::new()
            .spacing(spacing::SM)
            .width(Length::Fill)
            .push(header)
            .push(pills_row),
    )
    .width(Length::Fill)
    .padding(spacing::SMD)
    .style(styles::surface_raised_panel(mode))
}

/// The honest endings: Save is the overlay's single Execute (the middle
/// Pause / Add-marker row is retired), and Discard keeps the two-step
/// inline guard — a take past the 5 s threshold swaps the Ghost slot to
/// Cancel Ghost + Confirm discard Destructive until the choice resolves.
fn action_column(mode: ThemeMode, state: &AppState) -> Column<'static, AppMessage> {
    let mut column = Column::new().spacing(spacing::SM).width(Length::Fill);
    // No live take: Save/Discard are inert (the handler gates too, but the
    // buttons never offer a press that would do nothing).
    let live = state.meeting.recording_active();
    column = column.push(action_button_fill(
        mode,
        ButtonVariant::Execute,
        "Save",
        live.then_some(AppMessage::Capture(CaptureMessage::SaveMeetingRecording)),
    ));
    if state.meeting.confirm_discard {
        column = column.push(
            Row::with_children(vec![
                action_button_fill(
                    mode,
                    ButtonVariant::Ghost,
                    "Cancel",
                    Some(AppMessage::Capture(CaptureMessage::CancelMeetingDiscard)),
                )
                .into(),
                action_button_fill(
                    mode,
                    ButtonVariant::Destructive,
                    "Confirm discard",
                    Some(AppMessage::Capture(CaptureMessage::DiscardMeetingRecording)),
                )
                .into(),
            ])
            .spacing(spacing::SM)
            .width(Length::Fill),
        );
    } else {
        column = column.push(action_button_fill(
            mode,
            ButtonVariant::Ghost,
            "Discard",
            live.then_some(AppMessage::Capture(CaptureMessage::DiscardMeetingRecording)),
        ));
    }
    column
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
        // Bare slice-3 stamps plus a legacy labelled line: the card reads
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

    #[test]
    fn overlay_renders_the_live_marker_pulse_and_both_icon_packs() {
        let mut state = crate::app::boot();
        state.meeting.open = true;
        state.meeting.phase = MeetingPhase::Recording;
        state.meeting.elapsed_ms = 8_000;
        state.meeting.rms = 0.6;
        state.meeting.body = "[00:08]\n".to_owned();
        state.meeting.left_angle_deg = 42.0;
        state.meeting.right_angle_deg = 47.04;
        state.meeting.marker_pulse_started = Some(std::time::Instant::now());
        {
            let _element = meeting_overlay(&state);
        }

        // Dot Matrix pack: the deck swaps to the dot-ring reels.
        state.icon_pack = crate::app::IconPack::DotMatrix;
        let _element = meeting_overlay(&state);
    }
}
