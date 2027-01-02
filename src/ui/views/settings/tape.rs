//! Settings → Tape tab (Desktop ADR-0011, cleaned up Pass 1.7): ships only
//! real, wired controls. Speaker-model download/import lives in Settings >
//! Local Models; this page keeps four crisp groups:
//! 1. Speaker separation: `Identify speakers` switch + the single Local
//!    Models jump (no duplicate links further down the page).
//! 2. Default tape type: `TapeKindPreference` pills directly in the card.
//! 3. Your voice: stacked full-width enrollment actions, honest counts, and
//!    Rename/Forget parity for the self profile via shared inline controls.
//! 4. Saved voices: live list over non-self `speaker_profiles` with inline
//!    Rename and confirmation-gated Forget. Zero inline `.style(` closures.

use crate::app::{AppMessage, AppState, SettingsTab, SpeakerProfileSummary, TapeKindPreference};
use crate::ui::components::adw;
use crate::ui::components::controls::{
    ButtonVariant, action_button, action_button_fill, clickable_chip, compact_action_button,
};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use iced::widget::{Column, Row, Space, column, container, text, text_input};
use iced::{Alignment, Element, Length};

use super::super::modals::{
    RMS_METER_SEGMENTS, RMS_SEGMENT_HEIGHT, RMS_SEGMENT_WIDTH, format_voice_duration,
    rms_active_segments,
};

pub(super) fn tape_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    let mut speaker_rows: Vec<Element<'a, AppMessage>> = vec![adw::switch_row(
        mode,
        "Identify speakers",
        None,
        state.tape_diarization_enabled,
        None,
        true,
        AppMessage::ToggleTapeDiarization,
    )];
    if !state.diarization_models_installed {
        speaker_rows.push(
            container(
                Row::with_children(vec![
                    text("Speaker models required")
                        .font(UI_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_secondary))
                        .width(Length::Fill)
                        .into(),
                    compact_action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "Local Models",
                        Some(AppMessage::SelectSettingsTab(Some(
                            SettingsTab::LocalModels,
                        ))),
                    )
                    .into(),
                ])
                .spacing(spacing::SM)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }
    let speaker_group =
        adw::preferences_group(mode, "Speaker separation", None, None, speaker_rows);

    let pills: Vec<Element<'a, AppMessage>> = TapeKindPreference::ALL
        .into_iter()
        .map(|pref| {
            clickable_chip(
                mode,
                pref.label(),
                state.tape_kind_default == pref,
                AppMessage::SetTapeKindDefault(pref),
            )
        })
        .collect();

    let processing_row = container(Row::with_children(pills).spacing(spacing::SM).wrap())
        .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
        .width(Length::Fill);

    let processing_group = adw::preferences_group(
        mode,
        "Default tape type",
        None,
        None,
        vec![processing_row.into()],
    );

    let your_voice_group = your_voice_section(state);

    // Saved voices lists every profile except the self profile: "Your voice"
    // above owns that row (with its own Rename/Forget parity), so the self
    // profile never appears twice with a redundant "You" chip.
    let other_profiles: Vec<&SpeakerProfileSummary> = state
        .speaker_profiles
        .iter()
        .filter(|profile| !profile.is_self)
        .collect();
    let voice_rows: Vec<Element<'a, AppMessage>> = if other_profiles.is_empty() {
        let empty_copy = if state.speaker_profiles.iter().any(|profile| profile.is_self) {
            "No other saved voices yet."
        } else {
            "No saved voices yet."
        };
        vec![
            container(
                text(empty_copy)
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary)),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        ]
    } else {
        other_profiles
            .into_iter()
            .map(|profile| {
                if let Some(inline) = speaker_profile_inline_row(state, profile) {
                    return inline;
                }
                container(
                    Row::with_children(vec![
                        text(profile.display_name.clone())
                            .font(UI_FONT)
                            .size(typography::BODY)
                            .color(parse_hex(tokens.text_primary))
                            .width(Length::Fill)
                            .into(),
                        compact_action_button(
                            mode,
                            ButtonVariant::Ghost,
                            "Rename",
                            Some(AppMessage::StartRenameSpeaker(profile.id.clone())),
                        )
                        .into(),
                        compact_action_button(
                            mode,
                            ButtonVariant::Ghost,
                            "Forget",
                            Some(AppMessage::RequestDeleteSpeaker(profile.id.clone())),
                        )
                        .into(),
                    ])
                    .spacing(spacing::XS)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into()
            })
            .collect()
    };

    let voices_group = adw::preferences_group(mode, "Saved voices", None, None, voice_rows);

    column![
        speaker_group,
        processing_group,
        your_voice_group,
        voices_group
    ]
    .spacing(spacing::LG)
    .width(Length::Fill)
    .into()
}

/// Inline rename-draft / confirmation-gated Forget row shared by the
/// `Your voice` self profile and the `Saved voices` rows (Rename/Forget
/// parity). Both sections drive the single global `renaming_speaker_id` /
/// `confirming_delete_speaker_id` state, so at most one profile is ever
/// mid-edit. Returns `None` when this profile is neither being renamed nor
/// pending Forget, letting each section keep its own default row shape.
fn speaker_profile_inline_row<'a>(
    state: &'a AppState,
    profile: &SpeakerProfileSummary,
) -> Option<Element<'a, AppMessage>> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    if state.renaming_speaker_id.as_deref() == Some(profile.id.as_str()) {
        let input = text_input("Speaker name", &state.renaming_speaker_draft)
            .on_input(AppMessage::RenameSpeakerDraftChanged)
            .on_submit(AppMessage::CommitRenameSpeaker)
            .font(UI_FONT)
            .size(typography::BODY)
            .padding([spacing::XS, spacing::SMD])
            .style(styles::input_style(mode))
            .width(Length::Fill);
        let save_msg = (!state.renaming_speaker_draft.trim().is_empty())
            .then_some(AppMessage::CommitRenameSpeaker);
        return Some(
            container(
                Row::with_children(vec![
                    input.into(),
                    compact_action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "Close",
                        Some(AppMessage::CancelRenameSpeaker),
                    )
                    .into(),
                    compact_action_button(mode, ButtonVariant::Primary, "Save", save_msg).into(),
                ])
                .spacing(spacing::SM)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }
    if state.confirming_delete_speaker_id.as_deref() == Some(profile.id.as_str()) {
        let confirm_text = format!(
            "Forget saved voice for {}? Existing transcripts stay unchanged.",
            profile.display_name
        );
        return Some(
            container(
                column![
                    text(confirm_text)
                        .font(UI_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_secondary)),
                    Row::with_children(vec![
                        action_button(
                            mode,
                            ButtonVariant::Ghost,
                            "Close",
                            Some(AppMessage::CancelDeleteSpeaker),
                        )
                        .into(),
                        action_button(
                            mode,
                            ButtonVariant::Destructive,
                            "Forget",
                            Some(AppMessage::ConfirmDeleteSpeaker(profile.id.clone())),
                        )
                        .into(),
                    ])
                    .spacing(spacing::SM)
                    .align_y(Alignment::Center),
                ]
                .spacing(spacing::SM)
                .width(Length::Fill),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }
    None
}

/// "Your voice" enrollment card (ADR-0011 Slice 3, mobile
/// `SettingsTapePage.kt` parity): enroll from recent voice notes or capture
/// a 10-second sample. Honest counts only — the status line reports exactly
/// what the consensus enrolled and skipped, never a fake success.
fn your_voice_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    let mut col = Column::new().spacing(spacing::SM).width(Length::Fill);
    let self_profile = state.speaker_profiles.iter().find(|p| p.is_self);
    if state.self_voice_busy {
        col = col.push(
            text("Enrolling…")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        );
    } else if let Some(profile) = self_profile {
        let count_label = if profile.sample_count == 1 {
            "1 sample".to_owned()
        } else {
            format!("{} samples", profile.sample_count)
        };
        // Rename/Forget parity with Saved voices: the shared inline controls
        // replace this header row while the self profile is mid-edit.
        if let Some(inline) = speaker_profile_inline_row(state, profile) {
            col = col.push(inline);
        } else {
            col = col.push(
                Row::with_children(vec![
                    text(format!("{} · {count_label}", profile.display_name))
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_secondary))
                        .into(),
                    Space::new().width(Length::Fill).into(),
                    compact_action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "Rename",
                        Some(AppMessage::StartRenameSpeaker(profile.id.clone())),
                    )
                    .into(),
                    compact_action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "Forget",
                        Some(AppMessage::RequestDeleteSpeaker(profile.id.clone())),
                    )
                    .into(),
                ])
                .spacing(spacing::SM)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            );
        }
        if state.diarization_models_installed {
            col = col.push(action_button_fill(
                mode,
                ButtonVariant::Secondary,
                "Re-enroll from voice notes",
                Some(AppMessage::EnrollSelfVoice),
            ));
            col = col.push(action_button_fill(
                mode,
                ButtonVariant::Ghost,
                "Record 10s sample again",
                Some(AppMessage::OpenVoiceSampleRecorder),
            ));
        } else {
            // The single Local Models jump lives in Speaker separation
            // above; this stays quiet secondary copy (no duplicate link).
            col = col.push(
                text("Install speaker models to re-enroll.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill),
            );
        }
    } else if !state.diarization_models_installed {
        // The single Local Models jump lives in Speaker separation above;
        // this stays quiet secondary copy (no duplicate link).
        col = col.push(
            text("Requires speaker models.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        );
    } else {
        col = col.push(action_button_fill(
            mode,
            ButtonVariant::Secondary,
            "Enroll from voice notes",
            Some(AppMessage::EnrollSelfVoice),
        ));
        col = col.push(action_button_fill(
            mode,
            ButtonVariant::Ghost,
            "Record 10s voice sample",
            Some(AppMessage::OpenVoiceSampleRecorder),
        ));
    }
    if let Some(status) = &state.self_voice_status {
        col = col.push(
            text(status.clone())
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        );
    }
    // The 10-second sample recorder panel (inline, never a silent mic):
    // live RMS meter + elapsed clock while recording, honest error/status
    // lines, and a Close that discards a live recording first.
    if let Some(sample) = &state.voice_sample {
        if sample.recording {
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
            col = col.push(
                Row::with_children(vec![
                    text(format_voice_duration(state.quick_capture.voice_elapsed_ms))
                        .font(MONO_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_secondary))
                        .into(),
                    meter.into(),
                ])
                .spacing(spacing::SM)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            );
        }
        if sample.busy {
            col = col.push(
                text("Working…")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill),
            );
        }
        if let Some(error) = &sample.error {
            col = col.push(
                text(error.clone())
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.error))
                    .width(Length::Fill),
            );
        }
        if let Some(status) = &sample.status {
            col = col.push(
                text(status.clone())
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill),
            );
        }
        let toggle_label = if sample.recording {
            "Stop"
        } else if sample.started {
            "Record again"
        } else {
            "Start"
        };
        col = col.push(
            Row::with_children(vec![
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Close",
                    Some(AppMessage::CloseVoiceSampleRecorder),
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Primary,
                    toggle_label,
                    (!sample.busy).then_some(AppMessage::ToggleVoiceSampleRecording),
                )
                .into(),
            ])
            .spacing(spacing::SM)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        );
    }

    let row = container(col)
        .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
        .width(Length::Fill);
    adw::preferences_group(mode, "Your voice", None, None, vec![row.into()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{SpeakerProfileSummary, ThemeMode, VoiceSampleState, boot_with_theme, update};

    fn profile(id: &str, name: &str, is_self: bool, samples: u32) -> SpeakerProfileSummary {
        SpeakerProfileSummary {
            id: id.to_owned(),
            display_name: name.to_owned(),
            is_self,
            sample_count: samples,
            updated_at: "2026-12-30T10:00:00".to_owned(),
        }
    }

    #[test]
    fn tape_page_is_cleaned_and_points_speaker_models_to_local_models() {
        let source = include_str!("tape.rs");
        let production = source
            .split("#[cfg(test)]")
            .next()
            .expect("tape.rs has a production section before tests");
        assert!(production.contains("Default tape type"));
        assert!(production.contains("Speaker models required"));
        assert!(production.contains("Record 10s voice sample"));
        assert!(production.contains("Enroll from voice notes"));
        // Single Local Models jump: only the Speaker separation row links
        // there; Your voice keeps quiet secondary copy instead.
        assert_eq!(production.matches("\"Local Models\"").count(), 1);
        assert!(!production.contains("Install speaker models in Local Models."));
        assert!(production.contains("Requires speaker models."));
        assert!(production.contains("Install speaker models to re-enroll."));
        // Saved voices excludes the self profile; no redundant "You" chip.
        assert!(!production.contains("chip(mode, \"You\""));
        assert!(production.contains("No saved voices yet."));
        assert!(production.contains("No other saved voices yet."));
        // Rename/Forget parity runs through one shared inline-control helper.
        assert!(production.contains("fn speaker_profile_inline_row"));
        // Voice sample errors render with the error signal token, never accent_ink.
        assert!(production.contains("parse_hex(tokens.error)"));
        assert!(!production.contains("tokens.accent_ink"));
        assert!(
            !production.contains("download_progress_bar"),
            "speaker download progress lives in Local Models now"
        );
        assert!(
            !production.contains("Teach Essencia your voice"),
            "old enrollment intro copy is replaced by direct actions"
        );
    }

    #[test]
    fn tape_settings_constructs_in_all_themes_and_states() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);

            // No profiles: plain empty copy under Saved voices.
            let _ = tape_section(&state);

            // Self only: "Your voice" owns the row; Saved voices shows the
            // self-aware empty copy.
            state.speaker_profiles = vec![profile("self-1", "You", true, 2)];
            let _ = tape_section(&state);

            // Rename self through the shared inline controls (real handler).
            update(
                &mut state,
                AppMessage::StartRenameSpeaker("self-1".to_owned()),
            );
            assert_eq!(state.renaming_speaker_id.as_deref(), Some("self-1"));
            update(
                &mut state,
                AppMessage::RenameSpeakerDraftChanged("Alex".to_owned()),
            );
            let _ = tape_section(&state);
            update(&mut state, AppMessage::CommitRenameSpeaker);
            assert!(state.renaming_speaker_id.is_none());
            assert_eq!(state.speaker_profiles[0].display_name, "Alex");

            // Forget self: confirmation gate, then deletion.
            update(
                &mut state,
                AppMessage::RequestDeleteSpeaker("self-1".to_owned()),
            );
            assert_eq!(
                state.confirming_delete_speaker_id.as_deref(),
                Some("self-1")
            );
            let _ = tape_section(&state);
            update(
                &mut state,
                AppMessage::ConfirmDeleteSpeaker("self-1".to_owned()),
            );
            assert!(state.speaker_profiles.is_empty());
            assert!(state.confirming_delete_speaker_id.is_none());
            let _ = tape_section(&state);

            // Other only: Saved voices lists it; rename + confirm parity.
            state.speaker_profiles = vec![profile("other-1", "Alice", false, 1)];
            let _ = tape_section(&state);
            update(
                &mut state,
                AppMessage::StartRenameSpeaker("other-1".to_owned()),
            );
            update(
                &mut state,
                AppMessage::RenameSpeakerDraftChanged("Alicia".to_owned()),
            );
            let _ = tape_section(&state);
            update(&mut state, AppMessage::CommitRenameSpeaker);
            assert_eq!(state.speaker_profiles[0].display_name, "Alicia");
            update(
                &mut state,
                AppMessage::RequestDeleteSpeaker("other-1".to_owned()),
            );
            let _ = tape_section(&state);
            update(&mut state, AppMessage::CancelDeleteSpeaker);
            assert!(state.confirming_delete_speaker_id.is_none());

            // Self + other: the self profile never leaks into Saved voices,
            // and each section drives its own inline controls.
            state.speaker_profiles = vec![
                profile("self-1", "You", true, 3),
                profile("other-1", "Alice", false, 1),
            ];
            let _ = tape_section(&state);
            update(
                &mut state,
                AppMessage::StartRenameSpeaker("self-1".to_owned()),
            );
            let _ = tape_section(&state);
            update(&mut state, AppMessage::CancelRenameSpeaker);
            update(
                &mut state,
                AppMessage::RequestDeleteSpeaker("other-1".to_owned()),
            );
            let _ = tape_section(&state);
            update(&mut state, AppMessage::CancelDeleteSpeaker);

            // Downloading + enabled states keep rendering honestly.
            state.diarization_download_active = Some(("Speaker models".to_owned(), 0.42));
            let _ = tape_section(&state);
            state.diarization_download_active = None;
            state.diarization_models_installed = true;
            state.tape_diarization_enabled = true;
            state.confirming_delete_diarization_models = true;
            let _ = tape_section(&state);

            // "Your voice" card states: busy, honest status line, and the
            // live sample recorder panel in both recording and busy (error)
            // shapes.
            state.self_voice_busy = true;
            state.self_voice_status = Some("Enrolled from 3 of 4 samples (1 skipped).".to_owned());
            let _ = tape_section(&state);

            state.self_voice_busy = false;
            state.voice_sample = Some(VoiceSampleState {
                recording: true,
                started: true,
                ..VoiceSampleState::default()
            });
            state.quick_capture.voice_rms = 0.45;
            let _ = tape_section(&state);

            state.voice_sample = Some(VoiceSampleState {
                busy: true,
                started: true,
                error: Some("Too short. Capture at least 6 seconds.".to_owned()),
                status: Some("Voice sample enrolled.".to_owned()),
                ..VoiceSampleState::default()
            });
            let _ = tape_section(&state);
            state.voice_sample = None;

            // Enrolled + models uninstalled stays honest (quiet re-enroll
            // copy, no dead button); not enrolled + uninstalled shows the
            // quiet "Requires speaker models." line.
            state.diarization_models_installed = false;
            state.speaker_profiles = vec![profile("self-1", "You", true, 1)];
            let _ = tape_section(&state);
            state.speaker_profiles = vec![];
            let _ = tape_section(&state);
        }
    }
}
