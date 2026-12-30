//! Settings → Tape tab (Desktop ADR-0011): ships only real, wired controls.
//! 1. Speaker separation: `Identify speakers` switch + ~32 MB model pack
//!    download / progress / cancel / confirmation-gated delete.
//! 2. Processing: `Default tape type` pill selector (non-Auto skips
//!    `TAPE_CLASSIFY_PROMPT`).
//! 3. Your voice: voice-note enrollment + 10-second sample recorder
//!    (Slice 3, honest counts only).
//! 4. Saved voices: live list over `speaker_profiles` with inline Rename and
//!    confirmation-gated Forget. Zero inline `.style(` closures.

use crate::app::{AppMessage, AppState, TapeKindPreference};
use crate::ui::components::adw;
use crate::ui::components::controls::{
    ButtonVariant, action_button, chip, clickable_chip, compact_action_button,
};
use crate::ui::components::feedback::{confirmation_banner, copyable_error_banner};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use iced::widget::{Column, Row, Space, column, container, text, text_input};
use iced::{Alignment, Element, Length};

use super::super::modals::{
    RMS_METER_SEGMENTS, RMS_SEGMENT_HEIGHT, RMS_SEGMENT_WIDTH, format_voice_duration,
    rms_active_segments,
};
use super::download_progress_bar;

pub(super) fn tape_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    let mut speaker_rows: Vec<Element<'a, AppMessage>> = vec![adw::switch_row(
        mode,
        "Identify speakers",
        Some("Separates voices into speakers locally on-device (~32 MB models).".into()),
        state.tape_diarization_enabled,
        None,
        true,
        AppMessage::ToggleTapeDiarization,
    )];

    let mut model_col = Column::new().spacing(spacing::SM).width(Length::Fill);
    let model_header = if let Some((_, fraction)) = &state.diarization_download_active {
        Row::with_children(vec![
            column![
                text("Speaker models")
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::BODY)
                    .color(parse_hex(tokens.text_primary)),
                text("pyannote-segmentation-3.0 + WeSpeaker ResNet34-LM (~32 MB)")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary)),
            ]
            .spacing(spacing::XS)
            .width(Length::Fill)
            .into(),
            text(format!(
                "{}%",
                (fraction.clamp(0.0, 1.0) * 100.0).round() as u32
            ))
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_secondary))
            .into(),
            compact_action_button(
                mode,
                ButtonVariant::Ghost,
                "Cancel",
                Some(AppMessage::CancelDiarizationDownloadRequested),
            )
            .into(),
        ])
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .width(Length::Fill)
    } else if state.diarization_models_installed {
        let mut right: Vec<Element<'a, AppMessage>> = vec![chip(mode, "Installed", false)];
        if !state.confirming_delete_diarization_models {
            right.push(
                compact_action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Delete",
                    Some(AppMessage::RequestDeleteDiarizationModels),
                )
                .into(),
            );
        }
        Row::with_children(vec![
            column![
                text("Speaker models")
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::BODY)
                    .color(parse_hex(tokens.text_primary)),
                text("pyannote-segmentation-3.0 + WeSpeaker ResNet34-LM (~32 MB)")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary)),
            ]
            .spacing(spacing::XS)
            .width(Length::Fill)
            .into(),
            Row::with_children(right)
                .spacing(spacing::XS)
                .align_y(Alignment::Center)
                .into(),
        ])
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .width(Length::Fill)
    } else {
        let dl_msg = state
            .managed_ai
            .ai_download_active
            .is_none()
            .then_some(AppMessage::DownloadDiarizationModelsRequested);
        Row::with_children(vec![
            column![
                text("Speaker models")
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::BODY)
                    .color(parse_hex(tokens.text_primary)),
                text("pyannote-segmentation-3.0 + WeSpeaker ResNet34-LM (~32 MB)")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary)),
            ]
            .spacing(spacing::XS)
            .width(Length::Fill)
            .into(),
            compact_action_button(mode, ButtonVariant::Secondary, "Download", dl_msg).into(),
        ])
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .width(Length::Fill)
    };
    model_col = model_col.push(model_header);
    if let Some((_, fraction)) = &state.diarization_download_active {
        model_col = model_col.push(download_progress_bar(mode, *fraction));
    }
    if state.confirming_delete_diarization_models {
        model_col = model_col.push(confirmation_banner(
            mode,
            "Delete speaker models?",
            "Removes the downloaded speaker models (~32 MB) and turns off Identify speakers. You can download them again later.",
            "Delete",
            AppMessage::ConfirmDeleteDiarizationModels,
            AppMessage::CancelDeleteDiarizationModels,
        ));
    }
    if let Some(err) = &state.diarization_error {
        model_col = model_col.push(copyable_error_banner(
            mode,
            err,
            AppMessage::CopyToClipboard(err.clone()),
        ));
    }
    speaker_rows.push(
        container(model_col)
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
    );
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

    let processing_row = container(
        column![
            text("Default tape type")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_primary)),
            text("Auto detects meetings, lectures, and interviews. Choose a fixed type to skip classification.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary)),
            Row::with_children(pills)
                .spacing(spacing::SM)
                .wrap(),
        ]
        .spacing(spacing::SM)
        .width(Length::Fill),
    )
    .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
    .width(Length::Fill);

    let processing_group =
        adw::preferences_group(mode, "Processing", None, None, vec![processing_row.into()]);

    let your_voice_group = your_voice_section(state);

    let voice_rows: Vec<Element<'a, AppMessage>> = if state.speaker_profiles.is_empty() {
        vec![
            container(
                text("No saved voices yet. Named speakers from your tapes appear here.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary)),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        ]
    } else {
        state
            .speaker_profiles
            .iter()
            .map(|profile| {
                let is_renaming = state.renaming_speaker_id.as_deref() == Some(profile.id.as_str());
                let is_confirming =
                    state.confirming_delete_speaker_id.as_deref() == Some(profile.id.as_str());

                if is_renaming {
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
                            compact_action_button(mode, ButtonVariant::Primary, "Save", save_msg)
                                .into(),
                        ])
                        .spacing(spacing::SM)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                    .width(Length::Fill)
                    .into()
                } else if is_confirming {
                    let confirm_text = format!(
                        "Forget saved voice for {}? Existing transcripts stay unchanged.",
                        profile.display_name
                    );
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
                    .into()
                } else {
                    let mut label_items: Vec<Element<'a, AppMessage>> = vec![
                        text(profile.display_name.clone())
                            .font(UI_FONT)
                            .size(typography::BODY)
                            .color(parse_hex(tokens.text_primary))
                            .into(),
                    ];
                    if profile.is_self {
                        label_items.push(chip(mode, "You", false));
                    }
                    let label_row = Row::with_children(label_items)
                        .spacing(spacing::SM)
                        .align_y(Alignment::Center)
                        .width(Length::Fill);
                    container(
                        Row::with_children(vec![
                            label_row.into(),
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
                }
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

/// "Your voice" enrollment card (ADR-0011 Slice 3, mobile
/// `SettingsTapePage.kt` parity): enroll from recent voice notes or capture
/// a 10-second sample. Honest counts only — the status line reports exactly
/// what the consensus enrolled and skipped, never a fake success.
fn your_voice_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    let mut col = Column::new().spacing(spacing::SM).width(Length::Fill);
    col = col.push(
        text("Teach Essencia your voice from recent voice notes, or capture a 10-second sample.")
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill),
    );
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
        let enrolled_chip = container(
            text("Enrolled")
                .font(UI_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_secondary)),
        )
        .padding([spacing::XS, spacing::SM])
        .style(styles::chip_style(mode));
        col = col.push(
            Row::with_children(vec![
                enrolled_chip.into(),
                text(count_label)
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_secondary))
                    .into(),
                Space::new().width(Length::Fill).into(),
                action_button(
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
        if state.diarization_models_installed {
            col = col.push(
                Row::with_children(vec![
                    action_button(
                        mode,
                        ButtonVariant::Secondary,
                        "Re-enroll",
                        Some(AppMessage::EnrollSelfVoice),
                    )
                    .into(),
                    action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "Capture again",
                        Some(AppMessage::OpenVoiceSampleRecorder),
                    )
                    .into(),
                ])
                .spacing(spacing::SM)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            );
        } else {
            col = col.push(
                text("Install the speaker models above to re-enroll.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill),
            );
        }
    } else if !state.diarization_models_installed {
        col = col.push(
            text("Install the speaker models above, then enroll your voice.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        );
    } else {
        col = col.push(
            Row::with_children(vec![
                action_button(
                    mode,
                    ButtonVariant::Primary,
                    "Enroll from voice notes",
                    Some(AppMessage::EnrollSelfVoice),
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Capture 10 seconds",
                    Some(AppMessage::OpenVoiceSampleRecorder),
                )
                .into(),
            ])
            .spacing(spacing::SM)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        );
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
                    .color(parse_hex(tokens.accent_ink))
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
    use crate::app::{SpeakerProfileSummary, ThemeMode, VoiceSampleState, boot_with_theme};

    #[test]
    fn tape_settings_constructs_in_all_themes_and_states() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            let _ = tape_section(&state);

            state.speaker_profiles = vec![SpeakerProfileSummary {
                id: "p-1".to_owned(),
                display_name: "Alice".to_owned(),
                is_self: true,
                sample_count: 2,
                updated_at: "2026-12-30T10:00:00".to_owned(),
            }];
            let _ = tape_section(&state);

            state.renaming_speaker_id = Some("p-1".to_owned());
            state.renaming_speaker_draft = "Alicia".to_owned();
            let _ = tape_section(&state);

            state.renaming_speaker_id = None;
            state.confirming_delete_speaker_id = Some("p-1".to_owned());
            let _ = tape_section(&state);

            state.diarization_download_active = Some(("Speaker models".to_owned(), 0.42));
            let _ = tape_section(&state);

            state.diarization_download_active = None;
            state.diarization_models_installed = true;
            state.tape_diarization_enabled = true;
            state.confirming_delete_diarization_models = true;
            let _ = tape_section(&state);

            // "Your voice" card states (Slice 3): busy, honest status line,
            // and the live sample recorder panel in both recording and busy
            // (error) shapes.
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
            state.diarization_models_installed = false;
            let _ = tape_section(&state);
            // Enrolled + models uninstalled stays honest (no dead re-enroll).
            state.speaker_profiles = vec![SpeakerProfileSummary {
                id: "self-1".to_owned(),
                display_name: "You".to_owned(),
                is_self: true,
                sample_count: 1,
                updated_at: "2026-12-30T10:00:00".to_owned(),
            }];
            let _ = tape_section(&state);
        }
    }
}
