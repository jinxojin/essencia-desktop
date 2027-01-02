//! Settings → Local Models tab: compact 5-card hierarchy:
//! 1. Text / Vision model (Built-in only; clickable preset rows & custom GGUF)
//! 2. Speech recognition (Built-in only; expandable Whisper status & custom .bin)
//! 3. Engine (Built-in vs External pills; External endpoint controls inline)
//! 4. Engine check & diagnostics (Built-in only; actions + collapsible Details)
//! 5. Manage model files (Built-in: last row of Diagnostics & storage;
//!    External: own `Model files` group; collapsible header + confirm delete)

use crate::app::{
    AiConfigData, AiCustomPathField, AiMessage, AiRuntimeMode, AppMessage, AppState, ComputeTarget,
    DIARIZATION_TOTAL_BYTES, DiarizationModelMode, EngineRunState, GgufKindData,
    LocalModelsSection, ManagedAiConfigData, ModelPreset, PresetStatusSummary, ThemeMode,
};
use crate::ui::components::adw;
use crate::ui::components::controls::{
    ACTION_BUTTON_HEIGHT, ButtonVariant, InputExtras, action_button, chip, compact_action_button,
    labeled_input_advanced, svg_icon,
};
use crate::ui::components::feedback::{
    ai_processing_badge, compact_copy_icon_button, confirmation_banner, copyable_error_banner,
};
use crate::ui::components::surfaces::divider_subtle;
use crate::ui::icons::UiIcon;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use crate::ui::views::{meta_pair, section_label};
use iced::widget::{Column, Row, Space, button, column, container, row, text, text_input};
use iced::{Alignment, Element, Length, Padding};
use std::path::Path;

use super::download_progress_bar;

/// The four curated package tiers, in card order.
const PRESET_TIERS: [ModelPreset; 4] = [
    ModelPreset::Lite,
    ModelPreset::Balanced,
    ModelPreset::Quality,
    ModelPreset::Custom,
];

/// The three inference targets, in compact pill order (`Auto` | `GPU` | `CPU`).
const COMPUTE_OPTIONS: [(ComputeTarget, &str); 3] = [
    (ComputeTarget::Auto, "Auto"),
    (ComputeTarget::GpuVram, "GPU"),
    (ComputeTarget::CpuRam, "CPU"),
];

/// Read-only Reasoning copy for the Lite pack (kept stable for unit tests).
#[cfg(test)]
const LITE_REASONING_READOUT: &str = "Off — disabled for the Lite (0.8B) pack.";

/// Compact muted copy rendered under Reasoning on the Lite pack.
const LITE_REASONING_COMPACT: &str = "Reasoning is unavailable on Lite.";

/// Compact one-line label for a managed engine lifecycle state.
fn engine_state_label(engine: &EngineRunState) -> String {
    match engine {
        EngineRunState::Idle => "idle".to_owned(),
        EngineRunState::Starting => "starting".to_owned(),
        EngineRunState::Running { label, ngl } => format!("running · {label} · ngl {ngl}"),
        EngineRunState::Error(message) => format!("error · {message}"),
    }
}

/// Calm sentence-case pill label for the engine status badge.
/// Returns `None` when External mode has not been probed yet so the header
/// does not repeat the already-selected `External` toggle option, or when
/// the built-in engine is resting (`Idle`) so the header stays quiet on the
/// happy path.
fn engine_status_pill_label(state: &AppState) -> Option<&'static str> {
    if state.managed_ai.config.mode == AiRuntimeMode::External {
        return match &state.managed_ai.ai_health {
            Some(health) if health.llm_ok && health.whisper_ok => Some("Running"),
            Some(health) if health.llm_ok || health.whisper_ok => Some("Partial"),
            Some(_) => Some("Off"),
            None => None,
        };
    }
    match state.managed_ai.managed_ai_status.as_ref() {
        Some(status) => match (&status.snapshot.llm_state, &status.snapshot.whisper_state) {
            (EngineRunState::Error(_), _) | (_, EngineRunState::Error(_)) => Some("Error"),
            (EngineRunState::Running { .. }, _) | (_, EngineRunState::Running { .. }) => {
                Some("Loaded")
            }
            (EngineRunState::Starting, _) | (_, EngineRunState::Starting) => Some("Starting"),
            _ => None,
        },
        None => Some("Off"),
    }
}

/// Clickable picker option card shared by Text / Vision and Speech recognition.
#[allow(clippy::too_many_arguments)]
fn picker_option_row<'a>(
    mode: ThemeMode,
    pack: crate::app::IconPack,
    label: &'static str,
    badge: Option<&'static str>,
    detail_line: String,
    selected: bool,
    corners: adw::RowCorners,
    on_press: Option<AppMessage>,
) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    let mut title_row = Row::new()
        .push(
            text(label)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_primary)),
        )
        .align_y(Alignment::Center)
        .spacing(spacing::SM);
    if let Some(badge_label) = badge {
        title_row = title_row.push(chip(mode, badge_label, false));
    }
    title_row = title_row.push(Space::new().width(Length::Fill));
    if selected {
        title_row = title_row.push(svg_icon(
            pack,
            UiIcon::Check,
            false,
            14.0,
            parse_hex(tokens.text_primary),
        ));
    }
    button(
        column![
            title_row,
            text(detail_line)
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill),
        ]
        .spacing(spacing::XS),
    )
    .width(Length::Fill)
    .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
    .style(styles::adw_nested_row_button_style(mode, selected, corners))
    .on_press_maybe(on_press)
    .into()
}

/// Install-status line for a curated preset (kept stable for unit tests).
#[cfg(test)]
fn preset_status_line(summary: &PresetStatusSummary, engine_missing: bool) -> String {
    if summary.ready {
        if engine_missing {
            "READY (NO WHISPER)".to_owned()
        } else {
            format!(
                "{} / {} files · ready",
                summary.installed_files, summary.total_files
            )
        }
    } else if engine_missing {
        format!(
            "{} / {} files · {} MB · ENGINE MISSING",
            summary.installed_files, summary.total_files, summary.total_size_mb
        )
    } else {
        format!(
            "{} / {} files · {} MB",
            summary.installed_files, summary.total_files, summary.total_size_mb
        )
    }
}

/// Calm display version of preset status for cards and selector boxes.
fn calm_preset_status_line(summary: &PresetStatusSummary, engine_missing: bool) -> String {
    if summary.ready {
        if engine_missing {
            "Ready (Whisper engine missing)".to_owned()
        } else {
            format!(
                "{} / {} files · Ready",
                summary.installed_files, summary.total_files
            )
        }
    } else if engine_missing {
        format!(
            "{} / {} files · {} MB · Engine missing",
            summary.installed_files, summary.total_files, summary.total_size_mb
        )
    } else {
        format!(
            "{} / {} files · {} MB",
            summary.installed_files, summary.total_files, summary.total_size_mb
        )
    }
}

/// Hardware-recommendation badge helper (kept stable for unit tests).
#[cfg(test)]
fn preset_recommendation_badge(
    preset: ModelPreset,
    recommended_id: Option<&str>,
) -> Option<&'static str> {
    (recommended_id == Some(preset.id())).then_some("RECOMMENDED")
}

/// Calm sentence-case size formatter for the Manage model files header.
fn format_bytes(bytes: u64) -> String {
    const MB: f64 = 1_000_000.0;
    const GB: f64 = 1_000_000_000.0;
    if bytes == 0 {
        "0 MB".to_owned()
    } else if bytes as f64 >= GB {
        format!("{:.1} GB", bytes as f64 / GB)
    } else {
        format!("{:.0} MB", (bytes as f64 / MB).max(1.0))
    }
}

/// Total installed model bytes across the probed curated presets.
fn total_installed_bytes(presets: &[PresetStatusSummary]) -> u64 {
    presets.iter().map(|entry| entry.installed_size_bytes).sum()
}

/// Total bytes counted by `Manage model files`: installed preset bytes plus
/// the built-in speaker pack whenever it resolves (the pack is listed as a
/// row there, so the honest total must include it).
fn total_managed_file_bytes(
    presets: &[PresetStatusSummary],
    builtin_speaker_installed: bool,
) -> u64 {
    let mut total = total_installed_bytes(presets);
    if builtin_speaker_installed {
        total += DIARIZATION_TOTAL_BYTES;
    }
    total
}

/// One compact mono caption readout line.
fn mono_line<'a>(value: String, mode: ThemeMode) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    text(value)
        .font(MONO_FONT)
        .size(typography::CAPTION)
        .color(parse_hex(tokens.text_secondary))
        .width(Length::Fill)
        .into()
}

fn bin_flag(found: bool) -> &'static str {
    if found { "ok" } else { "missing" }
}

/// Pure preset-row action predicate for the unified model+engine package flow.
fn preset_row_needs_download(
    entry_ready: bool,
    llama_bin_found: bool,
    whisper_bin_found: bool,
) -> bool {
    !entry_ready || !llama_bin_found || !whisper_bin_found
}

fn preset_includes_whisper(preset: ModelPreset) -> bool {
    preset != ModelPreset::Custom
}

fn custom_model_paths_present(model: &Path, mmproj: Option<&Path>) -> bool {
    model.is_file() && mmproj.is_none_or(|projector| projector.is_file())
}

/// One-line readiness helper (kept stable for unit tests).
#[cfg(test)]
fn custom_model_status_line(
    llm_path: Option<&str>,
    paths_present: bool,
    stt_path: Option<&str>,
    stt_present: bool,
) -> String {
    let llm = if llm_path.map(str::trim).unwrap_or("").is_empty() {
        "SET LLM PATH"
    } else if paths_present {
        "READY"
    } else {
        "FILE NOT FOUND"
    };
    let stt = if stt_path.map(str::trim).unwrap_or("").is_empty() {
        None
    } else if stt_present {
        Some("STT READY")
    } else {
        Some("STT NOT FOUND")
    };
    match (llm, stt) {
        ("READY", Some(stt)) => format!("READY · {stt}"),
        (llm, _) => llm.to_owned(),
    }
}

/// Calm sentence-case status summary for Custom models inside selector boxes.
fn calm_custom_llm_subtitle(llm_path: Option<&str>, paths_present: bool) -> String {
    if llm_path.map(str::trim).unwrap_or("").is_empty() {
        "Set a local .gguf model path".to_owned()
    } else if paths_present {
        "Custom GGUF · Ready".to_owned()
    } else {
        "Custom GGUF · File not found".to_owned()
    }
}

fn custom_path_display<'a>(
    state: &'a AppState,
    field: AiCustomPathField,
    persisted: Option<&'a String>,
) -> &'a str {
    state
        .managed_ai
        .ai_path_drafts
        .get(&field)
        .map(String::as_str)
        .or(persisted.map(String::as_str))
        .unwrap_or("")
}

fn draft_path_field<'a>(
    state: &'a AppState,
    field: AiCustomPathField,
    label: &'static str,
    placeholder: &'static str,
    persisted: Option<&'a String>,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let browsing = state.managed_ai.browsing_custom_path.is_some();
    let browse_label = if state.managed_ai.browsing_custom_path == Some(field) {
        "Opening…"
    } else {
        "Browse…"
    };
    column![
        text(label)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill),
        Row::with_children(vec![
            container(
                text_input(placeholder, custom_path_display(state, field, persisted))
                    .on_input(move |value| {
                        AppMessage::Ai(AiMessage::AiCustomPathDraftEdited { field, value })
                    })
                    .on_submit(AppMessage::Ai(AiMessage::AiCustomPathDraftApplied(field)))
                    .font(MONO_FONT)
                    .size(typography::SMALL)
                    .padding([spacing::SM, spacing::SMD])
                    .style(styles::input_style(mode))
                    .width(Length::Fill),
            )
            .height(Length::Fixed(ACTION_BUTTON_HEIGHT))
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .into(),
            action_button(
                mode,
                ButtonVariant::Secondary,
                browse_label,
                if browsing {
                    None
                } else {
                    Some(AppMessage::Ai(AiMessage::BrowseCustomModelFileRequested(
                        field,
                    )))
                },
            )
            .height(Length::Fixed(ACTION_BUTTON_HEIGHT))
            .into(),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .width(Length::Fill),
    ]
    .spacing(spacing::XS)
    .width(Length::Fill)
    .into()
}

fn apply_paths_button<'a>(
    state: &'a AppState,
    label: &'static str,
    fields: &[AiCustomPathField],
) -> Option<Element<'a, AppMessage>> {
    let pending = fields
        .iter()
        .any(|field| state.managed_ai.ai_path_drafts.contains_key(field));
    if !pending {
        return None;
    }
    Some(
        action_button(
            state.theme,
            ButtonVariant::Primary,
            label,
            Some(AppMessage::Ai(AiMessage::AiCustomPathDraftsApplied)),
        )
        .into(),
    )
}

fn custom_gguf_kind_badge(kind: Option<GgufKindData>, mmproj_slot: bool) -> Option<String> {
    match kind {
        None => None,
        Some(GgufKindData::Text) => Some(
            if mmproj_slot {
                "TEXT GGUF · EXPECTED VISION / MMPROJ"
            } else {
                "TEXT GGUF"
            }
            .to_owned(),
        ),
        Some(GgufKindData::Vision) => Some(
            if mmproj_slot {
                "VISION GGUF · MMPROJ"
            } else {
                "VISION GGUF · EXPECTED TEXT"
            }
            .to_owned(),
        ),
        Some(GgufKindData::Unknown) => Some("NOT A VALID GGUF".to_owned()),
    }
}

fn engine_config_is_customised(state: &AppState) -> bool {
    let managed = &state.managed_ai.config;
    if managed.custom_llama_bin.is_some() || managed.custom_whisper_bin.is_some() {
        return true;
    }
    if managed.mode == AiRuntimeMode::External {
        return state.managed_ai.ai_config != AiConfigData::default();
    }
    reasoning_is_editable(managed.preset) && managed.reasoning
}

fn reasoning_is_editable(preset: ModelPreset) -> bool {
    preset != ModelPreset::Lite
}

fn preset_action<'a>(
    mode: ThemeMode,
    preset: ModelPreset,
    entry: Option<&PresetStatusSummary>,
    llama_bin_found: bool,
    whisper_bin_found: bool,
    download_busy: bool,
) -> Option<Element<'a, AppMessage>> {
    let entry = entry?;
    if preset_row_needs_download(entry.ready, llama_bin_found, whisper_bin_found) {
        Some(
            action_button(
                mode,
                ButtonVariant::Execute,
                "Download",
                (!download_busy)
                    .then_some(AppMessage::Ai(AiMessage::AiDownloadPresetRequested(preset))),
            )
            .into(),
        )
    } else {
        Some(
            action_button(
                mode,
                ButtonVariant::Destructive,
                "Delete",
                Some(AppMessage::Ai(AiMessage::AiDeletePresetRequested(preset))),
            )
            .into(),
        )
    }
}

/// Row 1 inside `Models` (Built-in mode only): unified `adw::expander_row`
/// expanding compact clickable preset tiers and Custom GGUF inputs.
fn text_vision_model_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let managed = &state.managed_ai.config;
    let expanded = state.managed_ai.text_picker_expanded;
    let snapshot = state
        .managed_ai
        .managed_ai_status
        .as_ref()
        .map(|status| &status.snapshot);
    let recommended_id = snapshot.map(|status| status.suggested_preset_id.as_str());
    let whisper_bin_found = snapshot.is_some_and(|status| status.whisper_bin_found);

    let active_summary = snapshot.and_then(|status| {
        status
            .presets
            .iter()
            .find(|entry| entry.preset_id == managed.preset.id())
    });
    let active_subtitle = if managed.preset == ModelPreset::Custom {
        calm_custom_llm_subtitle(
            managed.custom_llm_model.as_deref(),
            custom_model_paths_present(
                Path::new(managed.custom_llm_model.as_deref().unwrap_or("")),
                managed.custom_mmproj_model.as_deref().map(Path::new),
            ),
        )
    } else if let Some(entry) = active_summary {
        calm_preset_status_line(
            entry,
            preset_includes_whisper(managed.preset) && !whisper_bin_found,
        )
    } else {
        managed.preset.description().to_owned()
    };
    let active_trailing = if recommended_id == Some(managed.preset.id()) {
        format!("{} · Recommended", managed.preset.label())
    } else {
        managed.preset.label().to_owned()
    };

    let mut nested: Vec<Element<'a, AppMessage>> = Vec::new();
    for preset in PRESET_TIERS {
        let mut next = managed.clone();
        next.preset = preset;
        let selected = managed.preset == preset;
        let recommended = recommended_id == Some(preset.id());
        let summary = snapshot.and_then(|status| {
            status
                .presets
                .iter()
                .find(|entry| entry.preset_id == preset.id())
        });
        let meta = match summary {
            Some(entry) => calm_preset_status_line(
                entry,
                preset_includes_whisper(preset) && !whisper_bin_found,
            ),
            None if preset == ModelPreset::Custom => calm_custom_llm_subtitle(
                managed.custom_llm_model.as_deref(),
                custom_model_paths_present(
                    Path::new(managed.custom_llm_model.as_deref().unwrap_or("")),
                    managed.custom_mmproj_model.as_deref().map(Path::new),
                ),
            ),
            None => "Awaiting status".to_owned(),
        };
        let detail_line = format!("{} · {}", preset.description(), meta);
        nested.push(picker_option_row(
            mode,
            pack,
            preset.label(),
            recommended.then_some("Recommended"),
            detail_line,
            selected,
            adw::RowCorners::None,
            Some(AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                next,
            )))),
        ));
    }

    let mut extras: Vec<Element<'a, AppMessage>> = Vec::new();
    if managed.preset == ModelPreset::Custom {
        let mut custom_fields: Vec<Element<'a, AppMessage>> = vec![draft_path_field(
            state,
            AiCustomPathField::CustomLlmModel,
            "LLM model (.gguf)",
            "/home/user/models/model.gguf",
            managed.custom_llm_model.as_ref(),
        )];
        if let Some(badge) = custom_gguf_kind_badge(state.managed_ai.custom_llm_gguf_kind, false) {
            custom_fields.push(mono_line(badge, mode));
        }
        custom_fields.push(draft_path_field(
            state,
            AiCustomPathField::CustomMmprojModel,
            "Vision projector (.gguf, optional)",
            "/home/user/models/mmproj.gguf",
            managed.custom_mmproj_model.as_ref(),
        ));
        if let Some(badge) = custom_gguf_kind_badge(state.managed_ai.custom_mmproj_gguf_kind, true)
        {
            custom_fields.push(mono_line(badge, mode));
        }
        if let Some(button) = apply_paths_button(
            state,
            "Apply custom paths",
            &[
                AiCustomPathField::CustomLlmModel,
                AiCustomPathField::CustomMmprojModel,
                AiCustomPathField::CustomWhisperModel,
            ],
        ) {
            custom_fields.push(button);
        }
        extras.push(
            container(Column::with_children(custom_fields).spacing(spacing::SM))
                .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into(),
        );
    }

    if let Some((label, fraction)) = &state.managed_ai.ai_download_active {
        extras.push(
            container(
                column![
                    ai_processing_badge(mode, "DOWNLOADING"),
                    text(format!("{label} · {}%", (fraction * 100.0).round() as u32))
                        .font(MONO_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill),
                    download_progress_bar(mode, *fraction),
                    action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "Cancel",
                        Some(AppMessage::Ai(AiMessage::AiCancelDownloadRequested)),
                    ),
                ]
                .spacing(spacing::SM),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }
    if let Some(err) = &state.managed_ai.ai_managed_error {
        extras.push(
            container(copyable_error_banner(
                mode,
                err,
                AppMessage::CopyToClipboard(err.clone()),
            ))
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }

    let expander = adw::expander_row(
        mode,
        pack,
        "Text / Vision model",
        Some(active_subtitle.into()),
        Some(active_trailing.into()),
        expanded,
        adw::RowCorners::Top,
        AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
            LocalModelsSection::TextPicker,
        )),
        nested,
    );
    if extras.is_empty() {
        return expander;
    }
    let mut rows = vec![expander];
    for extra in extras {
        rows.push(divider_subtle(mode).into());
        rows.push(extra);
    }
    Column::with_children(rows)
        .spacing(0.0)
        .width(Length::Fill)
        .into()
}

/// Row 2 inside `Models` (Built-in mode only): unified `adw::expander_row`
/// toggling `SpeechPicker` independently for Whisper status and Custom `.bin`.
fn speech_recognition_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let managed = &state.managed_ai.config;
    let expanded = state.managed_ai.speech_picker_expanded;
    let snapshot = state
        .managed_ai
        .managed_ai_status
        .as_ref()
        .map(|status| &status.snapshot);
    let whisper_bin_found = snapshot.is_some_and(|status| status.whisper_bin_found);

    let (title, subtitle, trailing) = if managed.preset == ModelPreset::Custom {
        let subtitle = match managed.custom_whisper_model.as_deref() {
            Some(path) if !path.trim().is_empty() => {
                if Path::new(path).is_file() {
                    "Custom .bin · Ready".to_owned()
                } else {
                    "Custom .bin · File not found".to_owned()
                }
            }
            _ => "Optional · set a whisper.cpp GGML .bin path".to_owned(),
        };
        ("Custom Whisper", subtitle, Some("Custom".into()))
    } else {
        let subtitle = if !whisper_bin_found && snapshot.is_some() {
            format!("Bundled with {} · Engine missing", managed.preset.label())
        } else {
            format!("Bundled with {}", managed.preset.label())
        };
        let trailing = (!whisper_bin_found && snapshot.is_some())
            .then(|| "Missing".into())
            .or_else(|| Some("Whisper STT".into()));
        ("Whisper STT", subtitle, trailing)
    };

    let is_custom = managed.preset == ModelPreset::Custom;
    let bundled_target = snapshot
        .and_then(|status| {
            PRESET_TIERS.into_iter().find(|preset| {
                *preset != ModelPreset::Custom && preset.id() == status.suggested_preset_id
            })
        })
        .unwrap_or(ModelPreset::Balanced);
    let bundled_detail = if is_custom {
        format!(
            "Bundled with {} · Switch back from Custom",
            bundled_target.label()
        )
    } else if !whisper_bin_found && snapshot.is_some() {
        format!("Bundled with {} · Engine missing", managed.preset.label())
    } else {
        format!("Bundled with {} · Ready", managed.preset.label())
    };
    let mut bundled_next = managed.clone();
    bundled_next.preset = bundled_target;
    let bundled_on_press = if is_custom {
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(bundled_next)))
    } else {
        AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
            LocalModelsSection::SpeechPicker,
        ))
    };

    let custom_detail = match managed.custom_whisper_model.as_deref() {
        Some(path) if !path.trim().is_empty() => {
            if Path::new(path).is_file() {
                "Separate whisper.cpp GGML .bin · Ready".to_owned()
            } else {
                "Separate whisper.cpp GGML .bin · File not found".to_owned()
            }
        }
        _ => "Separate whisper.cpp GGML .bin · Set a local .bin path".to_owned(),
    };
    let mut custom_next = managed.clone();
    custom_next.preset = ModelPreset::Custom;
    let custom_on_press = if is_custom {
        AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
            LocalModelsSection::SpeechPicker,
        ))
    } else {
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(custom_next)))
    };

    let speech_download_shown = !is_custom && !whisper_bin_found && snapshot.is_some();
    // The Speaker models card sits directly below in the same boxed list, so
    // this card keeps flat inner corners (concentric list: only the list's
    // first/last row carries radii).
    let speech_expander_corners = adw::RowCorners::None;
    let custom_whisper_corners = adw::RowCorners::None;

    let download_busy = state.diarization_download_active.is_some()
        || state.managed_ai.ai_download_active.is_some();
    let mut nested: Vec<Element<'a, AppMessage>> = vec![
        picker_option_row(
            mode,
            pack,
            "Whisper STT",
            speech_download_shown.then_some("Missing"),
            bundled_detail,
            !is_custom,
            adw::RowCorners::None,
            Some(bundled_on_press),
        ),
        picker_option_row(
            mode,
            pack,
            "Custom Whisper",
            None,
            custom_detail,
            is_custom,
            custom_whisper_corners,
            Some(custom_on_press),
        ),
    ];
    if speech_download_shown {
        nested.push(
            container(action_button(
                mode,
                ButtonVariant::Execute,
                "Download",
                (!download_busy).then_some(AppMessage::Ai(AiMessage::AiDownloadPresetRequested(
                    managed.preset,
                ))),
            ))
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }

    let expander = adw::expander_row(
        mode,
        pack,
        "Speech recognition",
        Some(subtitle.into()),
        trailing.or(Some(title.into())),
        expanded,
        speech_expander_corners,
        AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
            LocalModelsSection::SpeechPicker,
        )),
        nested,
    );

    if managed.preset != ModelPreset::Custom {
        return expander;
    }
    let mut custom_fields: Vec<Element<'a, AppMessage>> = vec![draft_path_field(
        state,
        AiCustomPathField::CustomWhisperModel,
        "STT model (.bin, whisper.cpp GGML, optional)",
        "/home/user/models/whisper.bin",
        managed.custom_whisper_model.as_ref(),
    )];
    if let Some(button) = apply_paths_button(
        state,
        "Apply custom paths",
        &[
            AiCustomPathField::CustomLlmModel,
            AiCustomPathField::CustomMmprojModel,
            AiCustomPathField::CustomWhisperModel,
        ],
    ) {
        custom_fields.push(button);
    }
    column![
        expander,
        divider_subtle(mode),
        container(Column::with_children(custom_fields).spacing(spacing::SM))
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill),
    ]
    .spacing(0.0)
    .width(Length::Fill)
    .into()
}

/// Group `Engine`: zero-jump `Built-in | External` `toggle_group` anchored
/// directly under the group header in both modes.
fn engine_hardware_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let managed = &state.managed_ai.config;

    let status_pill = engine_status_pill_label(state).map(|label| chip(mode, label, false));

    let mode_options = [
        ("Built-in", AiRuntimeMode::Managed),
        ("External", AiRuntimeMode::External),
    ]
    .into_iter()
    .map(|(label, target_mode)| {
        let selected = managed.mode == target_mode;
        let mut next = managed.clone();
        next.mode = target_mode;
        (
            label,
            selected,
            (!selected).then_some(AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                next,
            )))),
        )
    })
    .collect();

    let mut rows: Vec<Element<'a, AppMessage>> =
        vec![adw::segmented_row(mode, "Mode", None, mode_options)];

    if managed.mode == AiRuntimeMode::External {
        rows.push(
            container(external_ai_body(state))
                .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into(),
        );
        return adw::preferences_group(mode, "Engine", None, status_pill, rows);
    }

    let warm_config = managed.clone();
    let compute_config = managed.clone();
    let compute_options = COMPUTE_OPTIONS
        .iter()
        .map(|(target, label)| {
            let selected = managed.compute_target == *target;
            let mut next = compute_config.clone();
            next.compute_target = *target;
            (
                *label,
                selected,
                (!selected).then_some(AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    next,
                )))),
            )
        })
        .collect();

    rows.push(adw::switch_row(
        mode,
        "Keep engine loaded",
        Some("Unloads after 2 min idle when off.".into()),
        managed.keep_warm,
        None,
        true,
        move |on| {
            AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                ManagedAiConfigData {
                    keep_warm: on,
                    ..warm_config.clone()
                },
            )))
        },
    ));
    rows.push(adw::segmented_row(mode, "Compute", None, compute_options));

    if !reasoning_is_editable(managed.preset) {
        rows.push(adw::action_row(
            mode,
            "Reasoning",
            Some(LITE_REASONING_COMPACT.into()),
            None,
            None,
        ));
    } else {
        let reasoning_config = managed.clone();
        rows.push(adw::switch_row(
            mode,
            "Reasoning",
            None,
            managed.reasoning,
            None,
            true,
            move |on| {
                AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    ManagedAiConfigData {
                        reasoning: on,
                        ..reasoning_config.clone()
                    },
                )))
            },
        ));
    }

    adw::preferences_group(mode, "Engine", None, status_pill, rows)
}

/// Hardware + binary + engine-state lines inside the collapsible Diagnostics details.
fn diagnostics_details_body<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let managed = &state.managed_ai.config;
    let mut lines: Vec<Element<'a, AppMessage>> = Vec::new();

    match &state.managed_ai.managed_ai_status {
        Some(status) => {
            let snapshot = &status.snapshot;
            let gpu = if snapshot.free_vram_mb >= 1024 {
                format!(
                    "{} · {:.1} GB VRAM free",
                    snapshot.gpu_summary,
                    snapshot.free_vram_mb as f32 / 1024.0
                )
            } else {
                format!(
                    "{} · {} MB VRAM free",
                    snapshot.gpu_summary, snapshot.free_vram_mb
                )
            };
            lines.push(mono_line(
                format!(
                    "RAM {:.1} / {:.1} GB free · {}",
                    snapshot.available_ram_mb as f32 / 1024.0,
                    snapshot.total_ram_mb as f32 / 1024.0,
                    gpu
                ),
                mode,
            ));
            lines.push(mono_line(
                format!(
                    "Recommended {} · {}",
                    ModelPreset::from_id(&snapshot.suggested_preset_id).label(),
                    snapshot.recommendation_reason
                ),
                mode,
            ));
            lines.push(mono_line(
                format!(
                    "Engines llama: {} · whisper: {}",
                    bin_flag(snapshot.llama_bin_found),
                    bin_flag(snapshot.whisper_bin_found)
                ),
                mode,
            ));
            let engine_line = format!(
                "LLM: {} · Whisper: {}",
                engine_state_label(&snapshot.llm_state),
                engine_state_label(&snapshot.whisper_state)
            );
            let engine_error = matches!(snapshot.llm_state, EngineRunState::Error(_))
                || matches!(snapshot.whisper_state, EngineRunState::Error(_));
            let engine_slot: Element<'a, AppMessage> = if engine_error {
                row![
                    mono_line(engine_line.clone(), mode),
                    compact_copy_icon_button(
                        mode,
                        state.icon_pack,
                        Some(AppMessage::CopyToClipboard(engine_line)),
                    ),
                ]
                .spacing(spacing::SM)
                .align_y(Alignment::Center)
                .into()
            } else {
                mono_line(engine_line, mode)
            };
            lines.push(engine_slot);
        }
        None => lines.push(mono_line("Probing hardware…".to_owned(), mode)),
    }

    lines.push(divider_subtle(mode).into());
    lines.push(
        text(if engine_config_is_customised(state) {
            "Engine binary overrides · Customized"
        } else {
            "Engine binary overrides"
        })
        .font(UI_FONT_SEMIBOLD)
        .size(typography::SMALL)
        .color(parse_hex(tokens.text_primary))
        .width(Length::Fill)
        .into(),
    );
    lines.push(draft_path_field(
        state,
        AiCustomPathField::CustomLlamaBin,
        "llama-server path (optional)",
        "/usr/bin/llama-server",
        managed.custom_llama_bin.as_ref(),
    ));
    lines.push(draft_path_field(
        state,
        AiCustomPathField::CustomWhisperBin,
        "Whisper path (optional)",
        "/usr/bin/whisper-server",
        managed.custom_whisper_bin.as_ref(),
    ));
    if let Some(button) = apply_paths_button(
        state,
        "Apply path overrides",
        &[
            AiCustomPathField::CustomLlamaBin,
            AiCustomPathField::CustomWhisperBin,
        ],
    ) {
        lines.push(button);
    }

    lines.push(divider_subtle(mode).into());
    lines.push(
        Row::with_children(vec![
            action_button(
                mode,
                ButtonVariant::Secondary,
                "Start",
                Some(AppMessage::Ai(AiMessage::AiStartManagedRequested)),
            )
            .into(),
            action_button(
                mode,
                ButtonVariant::Secondary,
                "Stop",
                Some(AppMessage::Ai(AiMessage::AiStopManagedRequested)),
            )
            .into(),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .into(),
    );

    Column::with_children(lines).spacing(spacing::SM).into()
}

/// External-server endpoint controls rendered inline inside Card 3.
fn external_ai_body<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let config = &state.managed_ai.ai_config;

    let mut body: Vec<Element<'a, AppMessage>> = vec![
        container(labeled_input_advanced(
            mode,
            "LLM endpoint",
            "http://127.0.0.1:18080/v1",
            &config.llm_base_url,
            |value| {
                AppMessage::Ai(AiMessage::AiConfigChanged(AiConfigData {
                    llm_base_url: value,
                    ..config.clone()
                }))
            },
            InputExtras {
                hint: None,
                mono: true,
                password: false,
                id: None,
                on_submit: None,
            },
        ))
        .width(Length::Fill)
        .into(),
        container(labeled_input_advanced(
            mode,
            "LLM model",
            "qwen3.5-2b",
            &config.llm_model,
            |value| {
                AppMessage::Ai(AiMessage::AiConfigChanged(AiConfigData {
                    llm_model: value,
                    ..config.clone()
                }))
            },
            InputExtras {
                hint: None,
                mono: true,
                password: false,
                id: None,
                on_submit: None,
            },
        ))
        .width(Length::Fill)
        .into(),
        container(labeled_input_advanced(
            mode,
            "API key (optional)",
            "sk-...",
            &config.llm_api_key,
            |value| {
                AppMessage::Ai(AiMessage::AiConfigChanged(AiConfigData {
                    llm_api_key: value,
                    ..config.clone()
                }))
            },
            InputExtras {
                hint: None,
                mono: true,
                password: true,
                id: None,
                on_submit: None,
            },
        ))
        .width(Length::Fill)
        .into(),
        container(labeled_input_advanced(
            mode,
            "Whisper endpoint",
            "http://127.0.0.1:18178/v1",
            &config.whisper_base_url,
            |value| {
                AppMessage::Ai(AiMessage::AiConfigChanged(AiConfigData {
                    whisper_base_url: value,
                    ..config.clone()
                }))
            },
            InputExtras {
                hint: None,
                mono: true,
                password: false,
                id: None,
                on_submit: None,
            },
        ))
        .width(Length::Fill)
        .into(),
        container(labeled_input_advanced(
            mode,
            "Whisper model",
            "whisper-small",
            &config.whisper_model,
            |value| {
                AppMessage::Ai(AiMessage::AiConfigChanged(AiConfigData {
                    whisper_model: value,
                    ..config.clone()
                }))
            },
            InputExtras {
                hint: None,
                mono: true,
                password: false,
                id: None,
                on_submit: None,
            },
        ))
        .width(Length::Fill)
        .into(),
        draft_path_field(
            state,
            AiCustomPathField::ExternalWhisperCli,
            "Whisper CLI path (optional)",
            "/usr/local/bin/whisper-cli",
            config.whisper_cli_path.as_ref(),
        ),
    ];

    if let Some(button) = apply_paths_button(
        state,
        "Apply path override",
        &[AiCustomPathField::ExternalWhisperCli],
    ) {
        body.push(button);
    }

    body.push(divider_subtle(mode).into());

    if state.managed_ai.ai_health_checking {
        body.push(ai_processing_badge(mode, "CHECKING LOCAL AI"));
    } else if let Some(health) = &state.managed_ai.ai_health {
        let llm_line = format!(
            "{} · {}",
            if health.llm_ok { "OK" } else { "Off" },
            health.llm_detail
        );
        let whisper_line = format!(
            "{} · {}",
            if health.whisper_ok { "OK" } else { "Off" },
            health.whisper_detail
        );
        body.push(meta_pair(mode, "LLM health".to_owned(), llm_line).into());
        body.push(meta_pair(mode, "Whisper health".to_owned(), whisper_line).into());
    } else {
        body.push(
            text("Health not checked yet.")
                .font(UI_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
        );
    }

    body.push(
        action_button(
            mode,
            ButtonVariant::Secondary,
            if state.managed_ai.ai_health_checking {
                "Testing…"
            } else {
                "Test connection"
            },
            (!state.managed_ai.ai_health_checking)
                .then_some(AppMessage::Ai(AiMessage::AiCheckHealthRequested)),
        )
        .into(),
    );

    Column::with_children(body).spacing(spacing::SM).into()
}

/// Expander row 1 inside `Diagnostics & storage` (Built-in mode only).
fn diagnostics_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let expanded = state.managed_ai.ai_advanced_expanded;

    let details_trailing = if engine_config_is_customised(state) {
        "Customized"
    } else {
        "Advanced"
    };

    adw::expander_row(
        mode,
        pack,
        "Engine check & diagnostics",
        Some("Hardware, binaries & path overrides".into()),
        Some(details_trailing.into()),
        expanded,
        adw::RowCorners::Top,
        AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
            LocalModelsSection::DiagnosticsDetails,
        )),
        vec![
            container(diagnostics_details_body(state))
                .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into(),
        ],
    )
}

enum CustomOnnxSlot<'a> {
    Empty,
    Valid { name: &'a str, path: &'a Path },
    Missing { name: &'a str },
    NotOnnx { name: &'a str },
}

fn classify_custom_onnx_slot(path: Option<&str>) -> CustomOnnxSlot<'_> {
    match path.map(str::trim).filter(|value| !value.is_empty()) {
        Some(raw) => {
            let path = Path::new(raw);
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(raw);
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("onnx"))
            {
                CustomOnnxSlot::NotOnnx { name }
            } else if !path.is_file() {
                CustomOnnxSlot::Missing { name }
            } else {
                CustomOnnxSlot::Valid { name, path }
            }
        }
        None => CustomOnnxSlot::Empty,
    }
}

fn speaker_custom_ready(
    seg_path: Option<&str>,
    emb_path: Option<&str>,
    builtin_installed: bool,
) -> bool {
    let seg = classify_custom_onnx_slot(seg_path);
    let emb = classify_custom_onnx_slot(emb_path);
    let has_custom = !matches!(seg, CustomOnnxSlot::Empty) || !matches!(emb, CustomOnnxSlot::Empty);
    if !has_custom {
        return false;
    }
    let seg_ok = matches!(seg, CustomOnnxSlot::Valid { .. })
        || (matches!(seg, CustomOnnxSlot::Empty) && builtin_installed);
    let emb_ok = matches!(emb, CustomOnnxSlot::Valid { .. })
        || (matches!(emb, CustomOnnxSlot::Empty) && builtin_installed);
    seg_ok && emb_ok
}

/// Pure summary line for custom speaker ONNX slots (mirrors Mobile's
/// `speakerCustomSummary`): names concrete configured basenames plus honest
/// missing / non-`.onnx` / built-in fallback / blank status so blank Custom
/// mode never reports `"Custom ONNX · Ready"`.
fn speaker_custom_summary(
    seg_path: Option<&str>,
    emb_path: Option<&str>,
    builtin_installed: bool,
) -> String {
    let seg = classify_custom_onnx_slot(seg_path);
    let emb = classify_custom_onnx_slot(emb_path);
    match (seg, emb) {
        (CustomOnnxSlot::Empty, CustomOnnxSlot::Empty) if builtin_installed => {
            "no custom models set · fallback to Pyannote 3.0 + WeSpeaker".to_owned()
        }
        (CustomOnnxSlot::Empty, CustomOnnxSlot::Empty) => "no custom models set".to_owned(),
        (CustomOnnxSlot::Valid { name: seg, .. }, CustomOnnxSlot::Valid { name: emb, .. }) => {
            format!("{seg} + {emb} · Ready")
        }
        (CustomOnnxSlot::Valid { name: seg, .. }, CustomOnnxSlot::Empty) if builtin_installed => {
            format!("{seg} · fallback to WeSpeaker · Ready")
        }
        (CustomOnnxSlot::Valid { name: seg, .. }, CustomOnnxSlot::Empty) => {
            format!("{seg} · embedding not set")
        }
        (CustomOnnxSlot::Empty, CustomOnnxSlot::Valid { name: emb, .. }) if builtin_installed => {
            format!("{emb} · fallback to Pyannote 3.0 · Ready")
        }
        (CustomOnnxSlot::Empty, CustomOnnxSlot::Valid { name: emb, .. }) => {
            format!("{emb} · segmentation not set")
        }
        (seg, emb) => {
            let slot_text =
                |slot: CustomOnnxSlot<'_>, default: &str, missing_label: &str| match slot {
                    CustomOnnxSlot::Valid { name, .. } => name.to_owned(),
                    CustomOnnxSlot::Missing { name } => format!("{name} · missing"),
                    CustomOnnxSlot::NotOnnx { name } => format!("{name} · not an .onnx file"),
                    CustomOnnxSlot::Empty if builtin_installed => format!("fallback to {default}"),
                    CustomOnnxSlot::Empty => missing_label.to_owned(),
                };
            format!(
                "{} · {}",
                slot_text(seg, "Pyannote 3.0", "segmentation not set"),
                slot_text(emb, "WeSpeaker", "embedding not set")
            )
        }
    }
}

/// Status line for one custom speaker ONNX slot (Pass 1.7): shows the
/// configured file name and size, an honest missing/wrong-extension verdict,
/// `Built-in (<slot_default>)` when blank and the built-in pack resolves, or
/// `Not set — install built-in or choose .onnx` when neither exists.
fn speaker_custom_slot_status(
    path: Option<&str>,
    builtin_installed: bool,
    slot_default: &str,
) -> String {
    match classify_custom_onnx_slot(path) {
        CustomOnnxSlot::NotOnnx { name } => format!("{name} · not an .onnx file"),
        CustomOnnxSlot::Missing { name } => format!("{name} · missing"),
        CustomOnnxSlot::Valid { name, path } => {
            let bytes = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
            format!("{name} · {}", format_bytes(bytes))
        }
        CustomOnnxSlot::Empty if builtin_installed => format!("Built-in ({slot_default})"),
        CustomOnnxSlot::Empty => "Not set — install built-in or choose .onnx".to_owned(),
    }
}

/// Row 3 inside `Models` (visible in Built-in and External modes): unified
/// `adw::expander_row` for speaker diarization models. Expanded options are
/// grouped into **Installed** and **Available to download** — pure selection
/// only (zero Delete/Remove buttons; deletion lives exclusively in
/// `Manage model files`). Competing picker/download triggers are gated while
/// a download is active.
fn speaker_models_card<'a>(
    state: &'a AppState,
    corners: adw::RowCorners,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let managed = &state.managed_ai.config;
    let expanded = state.managed_ai.speaker_picker_expanded;
    let snapshot = state
        .managed_ai
        .managed_ai_status
        .as_ref()
        .map(|status| &status.snapshot);
    let builtin_installed = snapshot.is_some_and(|status| status.diarization_builtin_installed);
    let resolved_installed = state.diarization_models_installed;
    let active_mode = managed.custom_diarization_mode;
    let seg_path = managed.custom_diarization_seg_model.as_deref();
    let emb_path = managed.custom_diarization_emb_model.as_deref();
    let custom_configured = !matches!(classify_custom_onnx_slot(seg_path), CustomOnnxSlot::Empty)
        || !matches!(classify_custom_onnx_slot(emb_path), CustomOnnxSlot::Empty);
    let custom_summary = speaker_custom_summary(seg_path, emb_path, builtin_installed);
    let custom_ready = speaker_custom_ready(seg_path, emb_path, builtin_installed);
    let busy = state.diarization_download_active.is_some()
        || state.managed_ai.ai_download_active.is_some();

    let (subtitle, trailing) = match active_mode {
        DiarizationModelMode::BuiltIn => {
            let subtitle = if let Some((_, fraction)) = &state.diarization_download_active {
                format!("Downloading {}%", (fraction * 100.0).round() as u32)
            } else if builtin_installed {
                "Pyannote 3.0 + WeSpeaker · Ready".to_owned()
            } else {
                "Not installed".to_owned()
            };
            let trailing = if resolved_installed {
                "Built-in"
            } else {
                "Off"
            };
            (subtitle, trailing.to_owned())
        }
        DiarizationModelMode::Custom => {
            let subtitle = if let Some((_, fraction)) = &state.diarization_download_active {
                format!("Downloading {}%", (fraction * 100.0).round() as u32)
            } else {
                custom_summary.clone()
            };
            let trailing = if custom_ready {
                "Custom"
            } else if custom_configured {
                "Missing"
            } else if builtin_installed {
                "Fallback"
            } else {
                "Off"
            };
            (subtitle, trailing.to_owned())
        }
    };

    let section_header = |label: &'static str| -> Element<'a, AppMessage> {
        container(section_label(mode, label))
            .padding(Padding {
                top: adw::ROW_PAD_Y,
                right: adw::ROW_PAD_X,
                bottom: spacing::XS,
                left: adw::ROW_PAD_X,
            })
            .width(Length::Fill)
            .into()
    };

    let mut builtin_next = managed.clone();
    builtin_next.custom_diarization_mode = DiarizationModelMode::BuiltIn;
    let builtin_on_press = (!busy).then_some(AppMessage::Ai(AiMessage::AiManagedConfigChanged(
        Box::new(builtin_next),
    )));

    let mut custom_next = managed.clone();
    custom_next.custom_diarization_mode = DiarizationModelMode::Custom;
    let custom_on_press = (!busy).then_some(AppMessage::Ai(AiMessage::AiManagedConfigChanged(
        Box::new(custom_next),
    )));

    let show_custom_in_installed = custom_configured || active_mode == DiarizationModelMode::Custom;
    let show_installed_section = builtin_installed || show_custom_in_installed;

    let make_download_progress = |label: &'a str, fraction: f32| -> Element<'a, AppMessage> {
        container(
            column![
                ai_processing_badge(mode, "DOWNLOADING"),
                text(format!("{label} · {}%", (fraction * 100.0).round() as u32))
                    .font(MONO_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill),
                download_progress_bar(mode, fraction),
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Cancel",
                    Some(AppMessage::CancelDiarizationDownloadRequested),
                ),
            ]
            .spacing(spacing::SM),
        )
        .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
        .width(Length::Fill)
        .into()
    };

    let mut nested: Vec<Element<'a, AppMessage>> = Vec::new();

    if show_installed_section {
        nested.push(section_header("Installed"));
        if builtin_installed {
            nested.push(picker_option_row(
                mode,
                pack,
                "Built-in",
                None,
                format!(
                    "Pyannote 3.0 + WeSpeaker · {} · Ready",
                    format_bytes(DIARIZATION_TOTAL_BYTES)
                ),
                active_mode == DiarizationModelMode::BuiltIn,
                adw::RowCorners::None,
                builtin_on_press.clone(),
            ));
            if let Some((label, fraction)) = &state.diarization_download_active {
                nested.push(make_download_progress(label, *fraction));
            }
        }
        if show_custom_in_installed {
            nested.push(picker_option_row(
                mode,
                pack,
                "Custom ONNX",
                None,
                custom_summary,
                active_mode == DiarizationModelMode::Custom,
                adw::RowCorners::None,
                custom_on_press.clone(),
            ));
        }
    }

    if !builtin_installed {
        nested.push(section_header("Available to download"));
        nested.push(picker_option_row(
            mode,
            pack,
            "Built-in",
            None,
            format!(
                "Pyannote 3.0 + WeSpeaker · {} · Not installed",
                format_bytes(DIARIZATION_TOTAL_BYTES)
            ),
            active_mode == DiarizationModelMode::BuiltIn,
            adw::RowCorners::None,
            builtin_on_press,
        ));
        if let Some((label, fraction)) = &state.diarization_download_active {
            nested.push(make_download_progress(label, *fraction));
        } else {
            // Pickers never delete: only the Download action stays here while
            // the built-in pack is absent; deletion lives in Manage model files.
            nested.push(
                container(action_button(
                    mode,
                    ButtonVariant::Secondary,
                    "Download",
                    (!busy).then_some(AppMessage::DownloadDiarizationModelsRequested),
                ))
                .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into(),
            );
        }
    }

    if !show_custom_in_installed {
        nested.push(divider_subtle(mode).into());
        nested.push(
            container(
                column![
                    action_button(mode, ButtonVariant::Ghost, "Custom ONNX", custom_on_press,),
                    mono_line(
                        "Swap segmentation or embedding · 256-dim float32".to_owned(),
                        mode,
                    ),
                ]
                .spacing(spacing::XS),
            )
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }

    if active_mode == DiarizationModelMode::Custom {
        let mut fields: Vec<Element<'a, AppMessage>> = vec![
            draft_path_field(
                state,
                AiCustomPathField::CustomDiarizationSegModel,
                "Segmentation model (.onnx)",
                "/home/user/models/segmentation.onnx",
                managed.custom_diarization_seg_model.as_ref(),
            ),
            mono_line(
                speaker_custom_slot_status(
                    managed.custom_diarization_seg_model.as_deref(),
                    builtin_installed,
                    "Pyannote 3.0",
                ),
                mode,
            ),
            draft_path_field(
                state,
                AiCustomPathField::CustomDiarizationEmbModel,
                "Embedding model (.onnx) · 256-dim float32 ONNX (WeSpeaker / ERes2Net)",
                "/home/user/models/embedding.onnx",
                managed.custom_diarization_emb_model.as_ref(),
            ),
            mono_line(
                speaker_custom_slot_status(
                    managed.custom_diarization_emb_model.as_deref(),
                    builtin_installed,
                    "WeSpeaker",
                ),
                mode,
            ),
        ];
        if let Some(button) = apply_paths_button(
            state,
            "Apply custom paths",
            &[
                AiCustomPathField::CustomDiarizationSegModel,
                AiCustomPathField::CustomDiarizationEmbModel,
            ],
        ) {
            fields.push(button);
        }
        nested.push(
            container(Column::with_children(fields).spacing(spacing::SM))
                .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into(),
        );
    }

    let mut extras: Vec<Element<'a, AppMessage>> = Vec::new();
    if let Some(err) = &state.diarization_error {
        extras.push(
            container(copyable_error_banner(
                mode,
                err,
                AppMessage::CopyToClipboard(err.clone()),
            ))
            .padding([adw::ROW_PAD_Y, adw::ROW_PAD_X])
            .width(Length::Fill)
            .into(),
        );
    }

    let expander = adw::expander_row(
        mode,
        pack,
        "Speaker models",
        Some(subtitle.into()),
        Some(trailing.into()),
        expanded,
        corners,
        AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
            LocalModelsSection::SpeakerPicker,
        )),
        nested,
    );
    if extras.is_empty() {
        return expander;
    }
    let mut rows = vec![expander];
    for extra in extras {
        rows.push(divider_subtle(mode).into());
        rows.push(extra);
    }
    Column::with_children(rows)
        .spacing(0.0)
        .width(Length::Fill)
        .into()
}

/// Collapsible model-file inventory: the only place built-in speaker models
/// are deleted. Built-in mode anchors it last inside `Diagnostics & storage`
/// (`RowCorners::Bottom`); External mode renders it alone in a `Model files`
/// group (`RowCorners::Both`).
fn manage_files_card<'a>(state: &'a AppState, corners: adw::RowCorners) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let expanded = state.managed_ai.manage_files_expanded;
    let snapshot = state
        .managed_ai
        .managed_ai_status
        .as_ref()
        .map(|status| &status.snapshot);
    let llama_bin_found = snapshot.is_some_and(|status| status.llama_bin_found);
    let whisper_bin_found = snapshot.is_some_and(|status| status.whisper_bin_found);
    let builtin_speaker_installed =
        snapshot.is_some_and(|status| status.diarization_builtin_installed);
    let download_busy = state.diarization_download_active.is_some()
        || state.managed_ai.ai_download_active.is_some();

    // Honest total: installed preset bytes plus the built-in speaker pack
    // whenever it resolves (mirrors the rows listed below).
    let total_size_label = snapshot
        .map(|s| {
            format_bytes(total_managed_file_bytes(
                &s.presets,
                builtin_speaker_installed,
            ))
        })
        .unwrap_or_else(|| "—".to_owned());

    let mut nested: Vec<Element<'a, AppMessage>> = Vec::new();
    for preset in [
        ModelPreset::Lite,
        ModelPreset::Balanced,
        ModelPreset::Quality,
    ] {
        let summary = snapshot.and_then(|status| {
            status
                .presets
                .iter()
                .find(|entry| entry.preset_id == preset.id())
        });
        let engine_missing = preset_includes_whisper(preset) && !whisper_bin_found;
        let status_line = match summary {
            Some(entry) => calm_preset_status_line(entry, engine_missing),
            None => "Awaiting status".to_owned(),
        };
        let confirming_delete = state.managed_ai.pending_delete_preset == Some(preset);
        let action = if confirming_delete {
            None
        } else {
            preset_action(
                mode,
                preset,
                summary,
                llama_bin_found,
                whisper_bin_found,
                download_busy,
            )
        };
        let row = adw::action_row(mode, preset.label(), Some(status_line.into()), None, action);
        if confirming_delete {
            nested.push(
                column![
                    row,
                    container(confirmation_banner(
                        mode,
                        format!("Delete {} package?", preset.label()),
                        "This permanently removes the downloaded model and engine files for this pack from this device. You can download it again later.",
                        "Delete package",
                        AppMessage::Ai(AiMessage::AiDeletePresetConfirmed(preset)),
                        AppMessage::Ai(AiMessage::AiDeletePresetCancelled),
                    ))
                    .padding(Padding {
                        top: 0.0,
                        right: adw::ROW_PAD_X,
                        bottom: adw::ROW_PAD_Y,
                        left: adw::ROW_PAD_X,
                    })
                    .width(Length::Fill),
                ]
                .spacing(0.0)
                .width(Length::Fill)
                .into(),
            );
        } else {
            nested.push(row);
        }
    }

    if builtin_speaker_installed {
        let confirming_delete = state.confirming_delete_diarization_models;
        let action = if confirming_delete {
            None
        } else {
            Some(
                action_button(
                    mode,
                    ButtonVariant::Destructive,
                    "Delete",
                    Some(AppMessage::RequestDeleteDiarizationModels),
                )
                .into(),
            )
        };
        let row = adw::action_row(
            mode,
            "Pyannote 3.0 + WeSpeaker",
            Some(
                format!(
                    "SPEAKER · {} · ONNX · MIT / Apache-2.0",
                    format_bytes(DIARIZATION_TOTAL_BYTES)
                )
                .into(),
            ),
            None,
            action,
        );
        if confirming_delete {
            nested.push(
                column![
                    row,
                    container(confirmation_banner(
                        mode,
                        "Delete Pyannote 3.0 + WeSpeaker?",
                        "Removes the downloaded built-in speaker models (~32 MB). Identify speakers turns off until you download or import them again.",
                        "Delete",
                        AppMessage::ConfirmDeleteDiarizationModels,
                        AppMessage::CancelDeleteDiarizationModels,
                    ))
                    .padding(Padding {
                        top: 0.0,
                        right: adw::ROW_PAD_X,
                        bottom: adw::ROW_PAD_Y,
                        left: adw::ROW_PAD_X,
                    })
                    .width(Length::Fill),
                ]
                .spacing(0.0)
                .width(Length::Fill)
                .into(),
            );
        } else {
            nested.push(row);
        }
    }
    let managed = &state.managed_ai.config;
    for (meta_prefix, path, clear_seg, slot_default) in [
        (
            "SPEAKER SEG · ONNX",
            managed.custom_diarization_seg_model.as_deref(),
            true,
            "Pyannote 3.0",
        ),
        (
            "SPEAKER EMB · ONNX",
            managed.custom_diarization_emb_model.as_deref(),
            false,
            "WeSpeaker",
        ),
    ] {
        let Some(raw) = path.map(str::trim).filter(|value| !value.is_empty()) else {
            continue;
        };
        let name = Path::new(raw)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(raw)
            .to_owned();
        let status = speaker_custom_slot_status(Some(raw), false, slot_default);
        let detail = status
            .strip_prefix(&format!("{name} · "))
            .unwrap_or(&status)
            .to_owned();
        let mut next = managed.clone();
        if clear_seg {
            next.custom_diarization_seg_model = None;
        } else {
            next.custom_diarization_emb_model = None;
        }
        let action = Some(
            compact_action_button(
                mode,
                ButtonVariant::Ghost,
                "Remove",
                Some(AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    next,
                )))),
            )
            .into(),
        );
        nested.push(adw::action_row(
            mode,
            name,
            Some(format!("{meta_prefix} · {detail}").into()),
            None,
            action,
        ));
    }

    adw::expander_row(
        mode,
        pack,
        "Manage model files",
        None,
        Some(total_size_label.into()),
        expanded,
        corners,
        AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
            LocalModelsSection::ManageFiles,
        )),
        nested,
    )
}

/// Settings → Local Models tab: `Engine` group is anchored first in both
/// `Built-in` and `External` modes so switching never shifts the mode toggle.
pub(super) fn local_models_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    if state.managed_ai.config.mode == AiRuntimeMode::External {
        let models_group = adw::preferences_group(
            mode,
            "Models",
            None,
            None,
            vec![speaker_models_card(state, adw::RowCorners::Both)],
        );
        // External mode still manages local speaker files (built-in pack +
        // custom `.onnx` slots), so the inventory gets its own group.
        let files_group = adw::preferences_group(
            mode,
            "Model files",
            None,
            None,
            vec![manage_files_card(state, adw::RowCorners::Both)],
        );
        return column![engine_hardware_card(state), models_group, files_group]
            .spacing(spacing::LG)
            .width(Length::Fill)
            .into();
    }
    let models_group = adw::preferences_group(
        mode,
        "Models",
        None,
        None,
        vec![
            text_vision_model_card(state),
            speech_recognition_card(state),
            speaker_models_card(state, adw::RowCorners::Bottom),
        ],
    );
    let run_check = compact_action_button(
        mode,
        ButtonVariant::Secondary,
        "Run check",
        Some(AppMessage::Ai(AiMessage::AiRefreshManagedStatus)),
    );
    let diagnostics_group = adw::preferences_group(
        mode,
        "Diagnostics & storage",
        None,
        Some(run_check.into()),
        vec![
            diagnostics_card(state),
            manage_files_card(state, adw::RowCorners::Bottom),
        ],
    );
    column![engine_hardware_card(state), models_group, diagnostics_group]
        .spacing(spacing::LG)
        .width(Length::Fill)
        .into()
}

#[cfg(test)]
#[path = "local_models_tests.rs"]
mod tests;
