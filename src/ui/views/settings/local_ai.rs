//! Settings → Local Models tab: compact 5-card hierarchy:
//! 1. Text / Vision model (Built-in only; clickable preset rows & custom GGUF)
//! 2. Speech recognition (Built-in only; expandable Whisper status & custom .bin)
//! 3. Engine (Built-in vs External pills; External endpoint controls inline)
//! 4. Engine check & diagnostics (Built-in only; actions + collapsible Details)
//! 5. Manage model files (Built-in only; collapsible header + confirm delete)

use crate::app::{
    AiConfigData, AiCustomPathField, AiMessage, AiRuntimeMode, AppMessage, AppState, ComputeTarget,
    EngineRunState, GgufKindData, LocalAiSection, ManagedAiConfigData, ModelPreset,
    PresetStatusSummary, ThemeMode,
};
use crate::ui::components::controls::{
    ButtonVariant, InputExtras, action_button, chip, labeled_input_advanced, model_selector_box,
    svg_icon, toggle_switch,
};
use crate::ui::components::feedback::{
    ai_processing_badge, compact_copy_button, confirmation_banner, copyable_error_banner,
};
use crate::ui::components::surfaces::{card_header, divider_subtle};
use crate::ui::icons::UiIcon;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{
    highlight_fill, highlight_ink, parse_hex, spacing, styles, tokens_for, typography,
};
use crate::ui::views::meta_pair;
use iced::widget::{Column, Row, Space, button, column, container, row, text};
use iced::{Alignment, Element, Length};
use std::path::Path;

use super::settings_card;

const DOWNLOAD_BAR_HEIGHT: f32 = 7.0;
const DOWNLOAD_BAR_PORTIONS: u16 = 200;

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
#[allow(dead_code)]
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
fn engine_status_pill_label(state: &AppState) -> &'static str {
    if state.managed_ai.config.mode == AiRuntimeMode::External {
        return match &state.managed_ai.ai_health {
            Some(health) if health.llm_ok && health.whisper_ok => "Ready",
            Some(health) if health.llm_ok || health.whisper_ok => "Partial",
            Some(_) => "Off",
            None => "External",
        };
    }
    match state.managed_ai.managed_ai_status.as_ref() {
        Some(status) => match (&status.snapshot.llm_state, &status.snapshot.whisper_state) {
            (EngineRunState::Error(_), _) | (_, EngineRunState::Error(_)) => "Error",
            (EngineRunState::Running { .. }, _) | (_, EngineRunState::Running { .. }) => "Ready",
            (EngineRunState::Starting, _) | (_, EngineRunState::Starting) => "Starting",
            _ => "Idle",
        },
        None => "Off",
    }
}

/// Equal-weight selector pill matching Appearance's `Light | Dark` control.
fn selector_pill<'a>(
    mode: ThemeMode,
    label: &'static str,
    selected: bool,
    padding: [f32; 2],
    on_press: Option<AppMessage>,
) -> Element<'a, AppMessage> {
    if selected {
        container(
            text(label)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .color(highlight_ink(mode))
                .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(padding)
        .align_x(Alignment::Center)
        .style(styles::state_badge_style(
            highlight_ink(mode),
            highlight_fill(mode),
        ))
        .into()
    } else {
        let btn = button(
            text(label)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(padding)
        .style(styles::pill_button_style(mode, false));
        match on_press {
            Some(msg) => btn.on_press(msg).into(),
            None => btn.into(),
        }
    }
}

/// Pack-aware disclosure chevron for full-row clickable section headers.
fn disclosure_chevron<'a>(
    mode: ThemeMode,
    pack: crate::app::IconPack,
    expanded: bool,
) -> Element<'a, AppMessage> {
    svg_icon(
        pack,
        if expanded {
            UiIcon::ChevronDown
        } else {
            UiIcon::ChevronRight
        },
        false,
        16.0,
        parse_hex(tokens_for(mode).text_muted),
    )
}

/// Install-status line for a curated preset (kept stable for unit tests).
#[allow(dead_code)]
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
#[allow(dead_code)]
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

/// Clean Essential Yellow streaming-model download bar.
fn download_progress_bar(mode: ThemeMode, fraction: f32) -> Element<'static, AppMessage> {
    let filled = ((fraction.clamp(0.0, 1.0) * DOWNLOAD_BAR_PORTIONS as f32).round() as u16)
        .min(DOWNLOAD_BAR_PORTIONS);
    let remaining = DOWNLOAD_BAR_PORTIONS - filled;
    let mut children: Vec<Element<'static, AppMessage>> = Vec::new();
    if filled > 0 {
        children.push(
            container(
                Space::new()
                    .width(Length::Fill)
                    .height(Length::Fixed(DOWNLOAD_BAR_HEIGHT)),
            )
            .width(Length::FillPortion(filled))
            .height(Length::Fixed(DOWNLOAD_BAR_HEIGHT))
            .style(styles::download_progress_fill_style(mode))
            .into(),
        );
    }
    if remaining > 0 {
        children.push(
            container(
                Space::new()
                    .width(Length::Fill)
                    .height(Length::Fixed(DOWNLOAD_BAR_HEIGHT)),
            )
            .width(Length::FillPortion(remaining))
            .height(Length::Fixed(DOWNLOAD_BAR_HEIGHT))
            .into(),
        );
    }
    container(Row::with_children(children))
        .width(Length::Fill)
        .height(Length::Fixed(DOWNLOAD_BAR_HEIGHT))
        .style(styles::download_progress_track_style(mode))
        .into()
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
#[allow(dead_code)]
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
    container(labeled_input_advanced(
        mode,
        label,
        placeholder,
        custom_path_display(state, field, persisted),
        move |value| AppMessage::Ai(AiMessage::AiCustomPathDraftEdited { field, value }),
        InputExtras {
            hint: None,
            mono: true,
            id: None,
            on_submit: Some(AppMessage::Ai(AiMessage::AiCustomPathDraftApplied(field))),
        },
    ))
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
) -> Option<Element<'a, AppMessage>> {
    let entry = entry?;
    if preset_row_needs_download(entry.ready, llama_bin_found, whisper_bin_found) {
        Some(
            action_button(
                mode,
                ButtonVariant::Execute,
                "Download",
                Some(AppMessage::Ai(AiMessage::AiDownloadPresetRequested(preset))),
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

/// Card 1 — Text / Vision model (Built-in mode only): `model_selector_box`
/// expanding whole-row clickable compact preset tiers and Custom GGUF inputs.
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
    let active_badge = (recommended_id == Some(managed.preset.id())).then_some("Recommended");

    let mut card = column![
        card_header(mode, "Text / Vision model", None),
        model_selector_box(
            mode,
            pack,
            managed.preset.label(),
            active_subtitle,
            active_badge,
            Some(AppMessage::Ai(AiMessage::ToggleLocalAiSection(
                LocalAiSection::TextPicker,
            ))),
        ),
    ]
    .spacing(spacing::SM);

    if expanded {
        card = card.push(divider_subtle(mode));
        let mut picker_rows: Vec<Element<'a, AppMessage>> = Vec::new();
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
            let mut title_row = Row::new()
                .push(
                    text(preset.label())
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_primary)),
                )
                .align_y(Alignment::Center)
                .spacing(spacing::SM);
            if recommended {
                title_row = title_row.push(chip(mode, "Recommended", false));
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
            let detail_line = format!("{} · {}", preset.description(), meta);
            picker_rows.push(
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
                .padding([spacing::SM, spacing::SMD])
                .style(styles::model_selector_box_style(mode))
                .on_press(AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    next,
                ))))
                .into(),
            );
        }
        card = card.push(Column::with_children(picker_rows).spacing(spacing::SM));
    }

    if managed.preset == ModelPreset::Custom {
        card = card.push(divider_subtle(mode));
        card = card.push(draft_path_field(
            state,
            AiCustomPathField::CustomLlmModel,
            "LLM model (.gguf)",
            "/home/user/models/model.gguf",
            managed.custom_llm_model.as_ref(),
        ));
        if let Some(badge) = custom_gguf_kind_badge(state.managed_ai.custom_llm_gguf_kind, false) {
            card = card.push(mono_line(badge, mode));
        }
        card = card.push(draft_path_field(
            state,
            AiCustomPathField::CustomMmprojModel,
            "Vision projector (.gguf, optional)",
            "/home/user/models/mmproj.gguf",
            managed.custom_mmproj_model.as_ref(),
        ));
        if let Some(badge) = custom_gguf_kind_badge(state.managed_ai.custom_mmproj_gguf_kind, true)
        {
            card = card.push(mono_line(badge, mode));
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
            card = card.push(button);
        }
    }

    if let Some((label, fraction)) = &state.managed_ai.ai_download_active {
        card = card.push(divider_subtle(mode));
        card = card.push(ai_processing_badge(mode, "DOWNLOADING"));
        card = card.push(
            text(format!("{label} · {}%", (fraction * 100.0).round() as u32))
                .font(MONO_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill),
        );
        card = card.push(download_progress_bar(mode, *fraction));
        card = card.push(action_button(
            mode,
            ButtonVariant::Ghost,
            "Cancel",
            Some(AppMessage::Ai(AiMessage::AiCancelDownloadRequested)),
        ));
    }
    if let Some(err) = &state.managed_ai.ai_managed_error {
        card = card.push(copyable_error_banner(
            mode,
            err,
            AppMessage::CopyToClipboard(err.clone()),
        ));
    }

    settings_card(mode, card).into()
}

/// Card 2 — Speech recognition (Built-in mode only): `model_selector_box`
/// toggling `SpeechPicker` independently for Whisper status and Custom `.bin`.
fn speech_recognition_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let managed = &state.managed_ai.config;
    let expanded = state.managed_ai.speech_picker_expanded;
    let snapshot = state
        .managed_ai
        .managed_ai_status
        .as_ref()
        .map(|status| &status.snapshot);
    let whisper_bin_found = snapshot.is_some_and(|status| status.whisper_bin_found);

    let (title, subtitle, badge) = if managed.preset == ModelPreset::Custom {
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
        ("Custom Whisper", subtitle, None)
    } else {
        let subtitle = if !whisper_bin_found && snapshot.is_some() {
            format!("Bundled with {} · Engine missing", managed.preset.label())
        } else {
            format!("Bundled with {}", managed.preset.label())
        };
        let badge = (!whisper_bin_found && snapshot.is_some()).then_some("Missing");
        ("Whisper STT", subtitle, badge)
    };

    let mut card = column![
        card_header(mode, "Speech recognition", None),
        model_selector_box(
            mode,
            pack,
            title,
            subtitle,
            badge,
            Some(AppMessage::Ai(AiMessage::ToggleLocalAiSection(
                LocalAiSection::SpeechPicker,
            ))),
        ),
    ]
    .spacing(spacing::SM);

    if expanded && managed.preset != ModelPreset::Custom {
        card = card.push(divider_subtle(mode));
        let mut custom_next = managed.clone();
        custom_next.preset = ModelPreset::Custom;
        if !whisper_bin_found && snapshot.is_some() {
            card = card.push(
                text("Whisper engine binary is missing. Download the active pack to rebuild it.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill),
            );
            card = card.push(
                Row::with_children(vec![
                    action_button(
                        mode,
                        ButtonVariant::Execute,
                        "Download",
                        Some(AppMessage::Ai(AiMessage::AiDownloadPresetRequested(
                            managed.preset,
                        ))),
                    )
                    .into(),
                    action_button(
                        mode,
                        ButtonVariant::Ghost,
                        "Use custom .bin",
                        Some(AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                            custom_next,
                        )))),
                    )
                    .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .wrap(),
            );
        } else {
            card = card.push(
                text("Speech model is bundled with the active model pack.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_secondary))
                    .width(Length::Fill),
            );
            card = card.push(action_button(
                mode,
                ButtonVariant::Ghost,
                "Switch to Custom for a separate .bin",
                Some(AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    custom_next,
                )))),
            ));
        }
    }

    if managed.preset == ModelPreset::Custom {
        card = card.push(divider_subtle(mode));
        if expanded {
            card = card.push(
                text("Using a separate whisper.cpp GGML .bin model.")
                    .font(UI_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill),
            );
        }
        card = card.push(draft_path_field(
            state,
            AiCustomPathField::CustomWhisperModel,
            "STT model (.bin, whisper.cpp GGML, optional)",
            "/home/user/models/whisper.bin",
            managed.custom_whisper_model.as_ref(),
        ));
        if let Some(button) = apply_paths_button(
            state,
            "Apply custom paths",
            &[
                AiCustomPathField::CustomLlmModel,
                AiCustomPathField::CustomMmprojModel,
                AiCustomPathField::CustomWhisperModel,
            ],
        ) {
            card = card.push(button);
        }
    }

    settings_card(mode, card).into()
}

/// Card 3 — Engine: `Built-in` vs `External` segmented pills. In `Built-in`
/// mode shows keep-warm, compact Compute pills, and Reasoning; in `External`
/// mode renders endpoint inputs and Test connection inline.
fn engine_hardware_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let managed = &state.managed_ai.config;

    let status_pill = chip(mode, engine_status_pill_label(state), false);

    let mode_pills: Vec<Element<'a, AppMessage>> = [
        ("Built-in", AiRuntimeMode::Managed),
        ("External", AiRuntimeMode::External),
    ]
    .into_iter()
    .map(|(label, target_mode)| {
        let selected = managed.mode == target_mode;
        let mut next = managed.clone();
        next.mode = target_mode;
        selector_pill(
            mode,
            label,
            selected,
            [spacing::SM, spacing::MD],
            (!selected).then_some(AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                next,
            )))),
        )
    })
    .collect();

    let mut card = column![
        card_header(mode, "Engine", Some(status_pill)),
        Row::with_children(mode_pills)
            .align_y(Alignment::Center)
            .spacing(spacing::SM)
            .width(Length::Fill),
        divider_subtle(mode),
    ]
    .spacing(spacing::SM);

    if managed.mode == AiRuntimeMode::External {
        card = card.push(external_ai_body(state));
        return settings_card(mode, card).into();
    }

    let warm_config = managed.clone();
    let compute_config = managed.clone();
    let compute_pills: Vec<Element<'a, AppMessage>> = COMPUTE_OPTIONS
        .iter()
        .map(|(target, label)| {
            let selected = managed.compute_target == *target;
            let mut next = compute_config.clone();
            next.compute_target = *target;
            selector_pill(
                mode,
                label,
                selected,
                [spacing::XS, spacing::SM],
                (!selected).then_some(AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    next,
                )))),
            )
        })
        .collect();

    card = card
        .push(
            Row::with_children(vec![
                column![
                    text("Keep engine loaded")
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill),
                    text("Unloads after 2 min idle when off.")
                        .font(UI_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted))
                        .width(Length::Fill),
                ]
                .spacing(2.0)
                .width(Length::Fill)
                .into(),
                toggle_switch(mode, "", managed.keep_warm, move |on| {
                    AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                        ManagedAiConfigData {
                            keep_warm: on,
                            ..warm_config.clone()
                        },
                    )))
                })
                .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .width(Length::Fill),
        )
        .push(divider_subtle(mode))
        .push(
            Row::with_children(vec![
                text("Compute")
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill)
                    .into(),
                Row::with_children(compute_pills)
                    .align_y(Alignment::Center)
                    .spacing(spacing::XS)
                    .width(Length::Fixed(216.0))
                    .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .width(Length::Fill),
        )
        .push(divider_subtle(mode));

    if !reasoning_is_editable(managed.preset) {
        card = card.push(
            column![
                text("Reasoning")
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill),
                text(LITE_REASONING_COMPACT)
                    .font(UI_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .width(Length::Fill),
            ]
            .spacing(2.0)
            .width(Length::Fill),
        );
    } else {
        let reasoning_config = managed.clone();
        card = card.push(
            Row::with_children(vec![
                text("Reasoning")
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .width(Length::Fill)
                    .into(),
                toggle_switch(mode, "", managed.reasoning, move |on| {
                    AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                        ManagedAiConfigData {
                            reasoning: on,
                            ..reasoning_config.clone()
                        },
                    )))
                })
                .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .width(Length::Fill),
        );
    }

    settings_card(mode, card).into()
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
                    compact_copy_button(mode, AppMessage::CopyToClipboard(engine_line)),
                ]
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
            "Engine binary overrides · Customised"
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

/// Card 4 — Engine check & diagnostics (Built-in mode only): `Run check`,
/// `Start`, `Stop`, `Refresh` + full-row clickable `Details`.
fn diagnostics_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let expanded = state.managed_ai.ai_advanced_expanded;

    let actions = vec![
        action_button(
            mode,
            ButtonVariant::Secondary,
            "Run check",
            Some(AppMessage::Ai(AiMessage::AiCheckHealthRequested)),
        )
        .into(),
        action_button(
            mode,
            ButtonVariant::Primary,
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
        action_button(
            mode,
            ButtonVariant::Secondary,
            "Refresh",
            Some(AppMessage::Ai(AiMessage::AiRefreshManagedStatus)),
        )
        .into(),
    ];

    let details_header = button(
        Row::with_children(vec![
            text("Details")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
            text(if engine_config_is_customised(state) {
                "Customised"
            } else {
                "Advanced"
            })
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .into(),
            disclosure_chevron(mode, pack, expanded),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM),
    )
    .width(Length::Fill)
    .padding([spacing::XS, spacing::SM])
    .style(styles::list_row_button_style(mode, false))
    .on_press(AppMessage::Ai(AiMessage::ToggleLocalAiSection(
        LocalAiSection::DiagnosticsDetails,
    )));

    let mut card = column![
        card_header(mode, "Engine check & diagnostics", None),
        Row::with_children(actions)
            .align_y(Alignment::Center)
            .spacing(spacing::SM)
            .wrap(),
        divider_subtle(mode),
        details_header,
    ]
    .spacing(spacing::SM);

    if expanded {
        card = card.push(diagnostics_details_body(state));
    }

    settings_card(mode, card).into()
}

/// Card 5 — Manage model files (Built-in mode only): full-row clickable header
/// showing total installed size + chevron, expanding per-pack Download / Delete.
fn manage_files_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let expanded = state.managed_ai.manage_files_expanded;
    let snapshot = state
        .managed_ai
        .managed_ai_status
        .as_ref()
        .map(|status| &status.snapshot);
    let llama_bin_found = snapshot.is_some_and(|status| status.llama_bin_found);
    let whisper_bin_found = snapshot.is_some_and(|status| status.whisper_bin_found);

    let total_size_label = snapshot
        .map(|s| format_bytes(total_installed_bytes(&s.presets)))
        .unwrap_or_else(|| "—".to_owned());

    let header = button(
        Row::with_children(vec![
            text("Manage model files")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::MD)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill)
                .into(),
            text(total_size_label)
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_secondary))
                .into(),
            disclosure_chevron(mode, pack, expanded),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM),
    )
    .width(Length::Fill)
    .padding([spacing::XS, spacing::SM])
    .style(styles::list_row_button_style(mode, false))
    .on_press(AppMessage::Ai(AiMessage::ToggleLocalAiSection(
        LocalAiSection::ManageFiles,
    )));

    let mut card = column![header].spacing(spacing::SM);

    if expanded {
        card = card.push(divider_subtle(mode));
        for (idx, preset) in [
            ModelPreset::Lite,
            ModelPreset::Balanced,
            ModelPreset::Quality,
        ]
        .into_iter()
        .enumerate()
        {
            if idx > 0 {
                card = card.push(divider_subtle(mode));
            }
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
            let mut row_items: Vec<Element<'a, AppMessage>> = vec![
                column![
                    text(preset.label())
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_primary)),
                    text(status_line)
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted)),
                ]
                .spacing(spacing::XS)
                .width(Length::Fill)
                .into(),
            ];
            if !confirming_delete
                && let Some(action) =
                    preset_action(mode, preset, summary, llama_bin_found, whisper_bin_found)
            {
                row_items.push(action);
            }
            card = card.push(
                Row::with_children(row_items)
                    .align_y(Alignment::Center)
                    .spacing(spacing::MD),
            );
            if confirming_delete {
                card = card.push(confirmation_banner(
                    mode,
                    format!("Delete {} package?", preset.label()),
                    "This permanently removes the downloaded model and engine files for this pack from this device. You can download it again later.",
                    "Delete package",
                    AppMessage::Ai(AiMessage::AiDeletePresetConfirmed(preset)),
                    AppMessage::Ai(AiMessage::AiDeletePresetCancelled),
                ));
            }
        }
    }

    settings_card(mode, card).into()
}

/// Settings → Local Models tab: compact cards with independent disclosure state.
/// In `External` mode only the `Engine` card (with endpoint inputs inline) renders.
pub(super) fn local_ai_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    if state.managed_ai.config.mode == AiRuntimeMode::External {
        return column![engine_hardware_card(state)]
            .spacing(spacing::SMD)
            .into();
    }
    column![
        text_vision_model_card(state),
        speech_recognition_card(state),
        engine_hardware_card(state),
        diagnostics_card(state),
        manage_files_card(state),
    ]
    .spacing(spacing::SMD)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{SettingsTab, ThemeMode, boot_with_theme, update};
    use crate::ui::views::settings::settings;

    #[test]
    fn preset_row_download_rule_covers_missing_engine_bins() {
        assert!(preset_row_needs_download(false, false, false));
        assert!(preset_row_needs_download(false, true, true));
        assert!(preset_row_needs_download(true, false, true));
        assert!(preset_row_needs_download(true, true, false));
        assert!(!preset_row_needs_download(true, true, true));
    }

    #[test]
    fn preset_status_line_surfaces_missing_whisper_engine() {
        let ready = PresetStatusSummary {
            preset_id: "balanced".to_owned(),
            label: "Balanced".to_owned(),
            description: String::new(),
            installed_files: 3,
            total_files: 3,
            total_size_mb: 4_074,
            installed_size_bytes: 4_074_000_000,
            ready: true,
        };
        let pending = PresetStatusSummary {
            ready: false,
            installed_files: 1,
            installed_size_bytes: 0,
            ..ready.clone()
        };
        assert_eq!(preset_status_line(&ready, false), "3 / 3 files · ready");
        assert_eq!(preset_status_line(&ready, true), "READY (NO WHISPER)");
        assert_eq!(preset_status_line(&pending, false), "1 / 3 files · 4074 MB");
        assert_eq!(
            preset_status_line(&pending, true),
            "1 / 3 files · 4074 MB · ENGINE MISSING"
        );
        assert!(preset_includes_whisper(ModelPreset::Lite));
        assert!(preset_includes_whisper(ModelPreset::Quality));
        assert!(!preset_includes_whisper(ModelPreset::Custom));
    }

    fn managed_snapshot_fixture() -> crate::app::ManagedAiSnapshot {
        crate::app::ManagedAiSnapshot {
            total_ram_mb: 32_768,
            available_ram_mb: 24_000,
            gpu_summary: "NVIDIA RTX 4070".to_owned(),
            free_vram_mb: 8_192,
            tier_label: "Quality".to_owned(),
            suggested_preset_id: "quality".to_owned(),
            recommendation_reason: "8 GB+ free VRAM detected".to_owned(),
            llama_bin_found: true,
            whisper_bin_found: false,
            llm_state: EngineRunState::Running {
                label: "Qwen3.5-2B-Q4_K_M.gguf".to_owned(),
                ngl: 99,
            },
            whisper_state: EngineRunState::Idle,
            presets: vec![
                PresetStatusSummary {
                    preset_id: "lite".to_owned(),
                    label: "Lite".to_owned(),
                    description: "Qwen 3.5 0.8B Q6_K + Whisper base".to_owned(),
                    installed_files: 3,
                    total_files: 3,
                    total_size_mb: 863,
                    installed_size_bytes: 863_000_000,
                    ready: true,
                },
                PresetStatusSummary {
                    preset_id: "balanced".to_owned(),
                    label: "Balanced".to_owned(),
                    description: "Qwen 3.5 2B Q4_K_M + vision + Whisper small".to_owned(),
                    installed_files: 0,
                    total_files: 3,
                    total_size_mb: 4_074,
                    installed_size_bytes: 0,
                    ready: false,
                },
                PresetStatusSummary {
                    preset_id: "quality".to_owned(),
                    label: "Quality".to_owned(),
                    description: "Qwen 3.5 4B Q4_K_M + vision + Whisper turbo Q8".to_owned(),
                    installed_files: 1,
                    total_files: 3,
                    total_size_mb: 5_540,
                    installed_size_bytes: 1_200_000_000,
                    ready: false,
                },
            ],
            custom_ready: false,
        }
    }

    #[test]
    fn settings_managed_mode_renders_hardware_download_progress_and_presets() {
        for theme in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(theme);
            state.settings_tab = Some(SettingsTab::LocalAi);
            state.managed_ai.config = ManagedAiConfigData {
                mode: AiRuntimeMode::Managed,
                preset: ModelPreset::Balanced,
                compute_target: ComputeTarget::Auto,
                keep_warm: true,
                ..ManagedAiConfigData::default()
            };
            state.managed_ai.managed_ai_status = Some(crate::app::ManagedAiStatusData {
                snapshot: managed_snapshot_fixture(),
            });
            state.managed_ai.ai_download_active = Some(("Qwen3.5-4B-Q4_K_M.gguf".to_owned(), 0.42));
            let _ = settings(&state);
            for section in [
                LocalAiSection::TextPicker,
                LocalAiSection::SpeechPicker,
                LocalAiSection::DiagnosticsDetails,
                LocalAiSection::ManageFiles,
            ] {
                update(
                    &mut state,
                    AppMessage::Ai(AiMessage::ToggleLocalAiSection(section)),
                );
            }
            let _ = settings(&state);

            state.managed_ai.ai_managed_error =
                Some("download failed: connection reset".to_owned());
            let _ = settings(&state);
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiCancelDownloadRequested),
            );
            let _ = settings(&state);

            state.managed_ai.managed_ai_status = None;
            state.managed_ai.ai_managed_error = None;
            let _ = settings(&state);
            state.managed_ai.managed_ai_status = Some(crate::app::ManagedAiStatusData {
                snapshot: managed_snapshot_fixture(),
            });

            let base = state.managed_ai.config.clone();
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    ManagedAiConfigData {
                        compute_target: ComputeTarget::GpuVram,
                        ..base
                    },
                ))),
            );
            assert_eq!(
                state.managed_ai.config.compute_target,
                ComputeTarget::GpuVram
            );
            let base = state.managed_ai.config.clone();
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    ManagedAiConfigData {
                        keep_warm: false,
                        ..base
                    },
                ))),
            );
            assert!(!state.managed_ai.config.keep_warm);
            let base = state.managed_ai.config.clone();
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    ManagedAiConfigData {
                        preset: ModelPreset::Quality,
                        ..base
                    },
                ))),
            );
            assert_eq!(state.managed_ai.config.preset, ModelPreset::Quality);
            let _ = settings(&state);

            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiDownloadPresetRequested(ModelPreset::Balanced)),
            );
            assert!(state.managed_ai.ai_download_active.is_some());
            let _ = settings(&state);

            let mut ready = managed_snapshot_fixture();
            ready.whisper_bin_found = true;
            state.managed_ai.managed_ai_status =
                Some(crate::app::ManagedAiStatusData { snapshot: ready });
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiDeletePresetRequested(ModelPreset::Lite)),
            );
            assert_eq!(
                state.managed_ai.pending_delete_preset,
                Some(ModelPreset::Lite)
            );
            let _ = settings(&state);
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiDeletePresetCancelled),
            );
            assert_eq!(state.managed_ai.pending_delete_preset, None);
            let _ = settings(&state);
        }
    }

    #[test]
    fn settings_external_mode_renders_endpoints_health_and_test_action() {
        for theme in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(theme);
            state.settings_tab = Some(SettingsTab::LocalAi);
            let base = state.managed_ai.config.clone();
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    ManagedAiConfigData {
                        mode: AiRuntimeMode::External,
                        ..base
                    },
                ))),
            );
            assert_eq!(state.managed_ai.config.mode, AiRuntimeMode::External);
            assert!(!state.managed_ai.ai_advanced_expanded);
            assert!(!state.managed_ai.text_picker_expanded);
            assert!(!state.managed_ai.speech_picker_expanded);
            assert!(!state.managed_ai.manage_files_expanded);
            // External mode renders endpoint inputs immediately without expanding Details.
            let _ = external_ai_body(&state);
            let _ = settings(&state);

            state.managed_ai.ai_health_checking = true;
            let _ = settings(&state);
            state.managed_ai.ai_health_checking = false;
            state.managed_ai.ai_health = Some(crate::app::AiHealthData {
                llm_ok: true,
                llm_detail: "1 model · qwen3.5-4b".to_owned(),
                whisper_ok: false,
                whisper_detail: "connection refused".to_owned(),
            });
            let _ = settings(&state);
            state.managed_ai.ai_health = None;
            let _ = settings(&state);
        }
    }

    #[test]
    fn preset_recommendation_badge_marks_only_the_probed_tier() {
        for preset in PRESET_TIERS {
            assert_eq!(preset_recommendation_badge(preset, None), None);
        }
        for preset in PRESET_TIERS {
            let expected = (preset.id() == "balanced").then_some("RECOMMENDED");
            assert_eq!(
                preset_recommendation_badge(preset, Some("balanced")),
                expected,
                "{preset:?} badge must track the probe, never the label"
            );
        }
        assert_eq!(
            preset_recommendation_badge(ModelPreset::Lite, Some("")),
            None
        );
    }

    #[test]
    fn local_ai_sections_toggle_independently() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            state.settings_tab = Some(SettingsTab::LocalAi);
            assert!(!state.managed_ai.text_picker_expanded);
            assert!(!state.managed_ai.speech_picker_expanded);
            assert!(!state.managed_ai.ai_advanced_expanded);
            assert!(!state.managed_ai.manage_files_expanded);

            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleLocalAiSection(LocalAiSection::TextPicker)),
            );
            assert!(state.managed_ai.text_picker_expanded);
            assert!(!state.managed_ai.speech_picker_expanded);
            assert!(!state.managed_ai.ai_advanced_expanded);
            assert!(!state.managed_ai.manage_files_expanded);
            let _ = settings(&state);
            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleLocalAiSection(LocalAiSection::TextPicker)),
            );
            assert!(!state.managed_ai.text_picker_expanded);

            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleLocalAiSection(
                    LocalAiSection::SpeechPicker,
                )),
            );
            assert!(!state.managed_ai.text_picker_expanded);
            assert!(state.managed_ai.speech_picker_expanded);
            assert!(!state.managed_ai.ai_advanced_expanded);
            assert!(!state.managed_ai.manage_files_expanded);
            let _ = settings(&state);
            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleLocalAiSection(
                    LocalAiSection::SpeechPicker,
                )),
            );
            assert!(!state.managed_ai.speech_picker_expanded);

            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleLocalAiSection(
                    LocalAiSection::DiagnosticsDetails,
                )),
            );
            assert!(!state.managed_ai.text_picker_expanded);
            assert!(!state.managed_ai.speech_picker_expanded);
            assert!(state.managed_ai.ai_advanced_expanded);
            assert!(!state.managed_ai.manage_files_expanded);
            let _ = settings(&state);
            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleLocalAiSection(
                    LocalAiSection::DiagnosticsDetails,
                )),
            );
            assert!(!state.managed_ai.ai_advanced_expanded);

            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleLocalAiSection(LocalAiSection::ManageFiles)),
            );
            assert!(!state.managed_ai.text_picker_expanded);
            assert!(!state.managed_ai.speech_picker_expanded);
            assert!(!state.managed_ai.ai_advanced_expanded);
            assert!(state.managed_ai.manage_files_expanded);
            let _ = settings(&state);
            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleLocalAiSection(LocalAiSection::ManageFiles)),
            );
            assert!(!state.managed_ai.manage_files_expanded);
        }
    }

    #[test]
    fn engine_configuration_card_starts_collapsed_and_toggles_in_place() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            state.settings_tab = Some(SettingsTab::LocalAi);
            assert!(!state.managed_ai.ai_advanced_expanded);
            let config = state.managed_ai.config.clone();
            let _ = settings(&state);

            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleLocalAiSection(
                    LocalAiSection::DiagnosticsDetails,
                )),
            );
            assert!(state.managed_ai.ai_advanced_expanded);
            assert_eq!(
                state.managed_ai.config, config,
                "disclosure never edits config"
            );
            let _ = settings(&state);

            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleLocalAiSection(
                    LocalAiSection::DiagnosticsDetails,
                )),
            );
            assert!(!state.managed_ai.ai_advanced_expanded);
            let _ = settings(&state);
        }
    }

    #[test]
    fn engine_configuration_badge_reports_customised_only_for_off_default_tuning() {
        let mut state = boot_with_theme(ThemeMode::Light);
        assert!(!engine_config_is_customised(&state));

        state.managed_ai.config.reasoning = true;
        assert!(engine_config_is_customised(&state));

        state.managed_ai.config.preset = ModelPreset::Lite;
        assert!(!engine_config_is_customised(&state));

        state.managed_ai.config.preset = ModelPreset::Quality;
        state.managed_ai.config.reasoning = false;
        assert!(!engine_config_is_customised(&state));

        state.managed_ai.config.custom_llama_bin = Some("/opt/llama-server".to_owned());
        assert!(engine_config_is_customised(&state));
        state.managed_ai.config.custom_llama_bin = None;
        state.managed_ai.config.custom_whisper_bin = Some("/opt/whisper-server".to_owned());
        assert!(engine_config_is_customised(&state));
        state.managed_ai.config.custom_whisper_bin = None;
        assert!(!engine_config_is_customised(&state));

        state.managed_ai.config.mode = AiRuntimeMode::External;
        assert!(!engine_config_is_customised(&state));
        state.managed_ai.ai_config.llm_model = "custom-gguf".to_owned();
        assert!(engine_config_is_customised(&state));
    }

    #[test]
    fn reasoning_is_read_only_for_lite_and_editable_for_every_other_pack() {
        assert!(!reasoning_is_editable(ModelPreset::Lite));
        assert_eq!(
            LITE_REASONING_READOUT,
            "Off — disabled for the Lite (0.8B) pack."
        );
        for preset in [
            ModelPreset::Balanced,
            ModelPreset::Quality,
            ModelPreset::Custom,
        ] {
            assert!(
                reasoning_is_editable(preset),
                "{preset:?} supports reasoning"
            );
        }

        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            state.settings_tab = Some(SettingsTab::LocalAi);
            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleAiAdvancedExpanded),
            );

            state.managed_ai.config.preset = ModelPreset::Balanced;
            state.managed_ai.config.reasoning = false;
            assert!(
                !engine_config_is_customised(&state),
                "Standard defaults OFF"
            );
            let _ = settings(&state);

            state.managed_ai.config.preset = ModelPreset::Lite;
            state.managed_ai.config.reasoning = false;
            assert!(
                !engine_config_is_customised(&state),
                "Lite's forced-off reasoning is not a customisation"
            );
            let _ = settings(&state);
        }
    }

    #[test]
    fn custom_gguf_kind_badge_names_slot_mismatches_and_invalid_files() {
        assert_eq!(custom_gguf_kind_badge(None, false), None);
        assert_eq!(custom_gguf_kind_badge(None, true), None);
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Text), false).as_deref(),
            Some("TEXT GGUF")
        );
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Vision), true).as_deref(),
            Some("VISION GGUF · MMPROJ")
        );
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Vision), false).as_deref(),
            Some("VISION GGUF · EXPECTED TEXT")
        );
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Text), true).as_deref(),
            Some("TEXT GGUF · EXPECTED VISION / MMPROJ")
        );
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Unknown), false).as_deref(),
            Some("NOT A VALID GGUF")
        );
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Unknown), true).as_deref(),
            Some("NOT A VALID GGUF")
        );
    }

    #[test]
    fn custom_model_status_line_reports_ready_set_path_and_missing() {
        assert_eq!(
            custom_model_status_line(None, false, None, false),
            "SET LLM PATH"
        );
        assert_eq!(
            custom_model_status_line(Some("  "), false, None, false),
            "SET LLM PATH"
        );
        assert_eq!(
            custom_model_status_line(Some("/models/m.gguf"), true, None, false),
            "READY"
        );
        assert_eq!(
            custom_model_status_line(Some("/models/m.gguf"), true, Some("  "), true),
            "READY"
        );
        assert_eq!(
            custom_model_status_line(Some("/models/m.gguf"), true, Some("/models/w.bin"), true),
            "READY · STT READY"
        );
        assert_eq!(
            custom_model_status_line(Some("/models/m.gguf"), true, Some("/models/w.bin"), false),
            "READY · STT NOT FOUND"
        );
        assert_eq!(
            custom_model_status_line(Some("/models/m.gguf"), false, Some("/models/w.bin"), true),
            "FILE NOT FOUND"
        );
    }

    #[test]
    fn custom_model_paths_present_requires_model_and_optional_mmproj() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.subsec_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "essencia-custom-fields-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let model = dir.join("model.gguf");
        let mmproj = dir.join("mmproj.gguf");
        std::fs::write(&model, b"gguf").expect("write model");
        std::fs::write(&mmproj, b"mmproj").expect("write mmproj");
        assert!(custom_model_paths_present(&model, None));
        assert!(custom_model_paths_present(&model, Some(&mmproj)));
        assert!(!custom_model_paths_present(&dir.join("missing.gguf"), None));
        assert!(!custom_model_paths_present(
            &model,
            Some(&dir.join("gone.gguf"))
        ));
        std::fs::remove_dir_all(&dir).expect("clean temp dir");
    }

    #[test]
    fn settings_custom_preset_renders_model_fields_and_status() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            state.settings_tab = Some(SettingsTab::LocalAi);
            let base = state.managed_ai.config.clone();
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    ManagedAiConfigData {
                        preset: ModelPreset::Custom,
                        custom_llm_model: Some("/home/user/models/custom.gguf".to_owned()),
                        ..base
                    },
                ))),
            );
            assert_eq!(state.managed_ai.config.preset, ModelPreset::Custom);
            assert_eq!(
                state.managed_ai.config.custom_llm_model.as_deref(),
                Some("/home/user/models/custom.gguf")
            );
            state.managed_ai.managed_ai_status = Some(crate::app::ManagedAiStatusData {
                snapshot: managed_snapshot_fixture(),
            });
            let _ = settings(&state);

            let base = state.managed_ai.config.clone();
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    ManagedAiConfigData {
                        custom_mmproj_model: Some("/home/user/models/mmproj.gguf".to_owned()),
                        ..base
                    },
                ))),
            );
            assert_eq!(
                state.managed_ai.config.custom_mmproj_model.as_deref(),
                Some("/home/user/models/mmproj.gguf")
            );
            let _ = settings(&state);

            let base = state.managed_ai.config.clone();
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    ManagedAiConfigData {
                        custom_whisper_model: Some("/home/user/models/whisper.bin".to_owned()),
                        ..base
                    },
                ))),
            );
            assert_eq!(
                state.managed_ai.config.custom_whisper_model.as_deref(),
                Some("/home/user/models/whisper.bin")
            );
            let _ = settings(&state);

            let base = state.managed_ai.config.clone();
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    ManagedAiConfigData {
                        custom_llm_model: None,
                        custom_mmproj_model: None,
                        custom_whisper_model: None,
                        ..base
                    },
                ))),
            );
            let _ = settings(&state);
        }
    }

    #[test]
    fn settings_custom_path_drafts_type_spaces_and_apply_persists_once() {
        use crate::app::{AiEffect, AppEffect, update_with_effects};
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            state.settings_tab = Some(SettingsTab::LocalAi);
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    ManagedAiConfigData {
                        preset: ModelPreset::Custom,
                        ..ManagedAiConfigData::default()
                    },
                ))),
            );
            let mut typed = String::new();
            for ch in "/home/user/My Models/model.gguf".chars() {
                typed.push(ch);
                let effects = update_with_effects(
                    &mut state,
                    AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
                        field: AiCustomPathField::CustomLlmModel,
                        value: typed.clone(),
                    }),
                );
                assert!(effects.is_empty(), "no SQLite/disk I/O per keystroke");
            }
            assert_eq!(state.managed_ai.config.custom_llm_model, None);
            assert_eq!(state.managed_ai.custom_llm_gguf_kind, None);
            let _ = settings(&state);

            let effects = update_with_effects(
                &mut state,
                AppMessage::Ai(AiMessage::AiCustomPathDraftsApplied),
            );
            assert_eq!(
                state.managed_ai.config.custom_llm_model.as_deref(),
                Some("/home/user/My Models/model.gguf")
            );
            assert!(state.managed_ai.ai_path_drafts.is_empty());
            assert!(effects.iter().any(|effect| matches!(
                effect,
                AppEffect::Ai(AiEffect::StoreSaveManagedAiConfig { .. })
            )));
            let _ = settings(&state);

            state.managed_ai.ai_advanced_expanded = true;
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
                    field: AiCustomPathField::CustomWhisperBin,
                    value: "/opt/oe bin/whisper server  ".to_owned(),
                }),
            );
            let _ = settings(&state);
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiCustomPathDraftsApplied),
            );
            assert_eq!(
                state.managed_ai.config.custom_whisper_bin.as_deref(),
                Some("/opt/oe bin/whisper server")
            );
        }
    }

    #[test]
    fn settings_external_whisper_cli_path_buffers_draft_while_typing_and_applies_on_submit() {
        use crate::app::{AiEffect, AppEffect, update_with_effects};
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    ManagedAiConfigData {
                        mode: AiRuntimeMode::External,
                        ..ManagedAiConfigData::default()
                    },
                ))),
            );
            state.settings_tab = Some(SettingsTab::LocalAi);
            assert!(
                !state.managed_ai.ai_advanced_expanded,
                "External mode renders Whisper CLI path directly in Card 3 without expanding Details"
            );
            let persisted = "/usr/local/bin/whisper-cli".to_owned();
            let base = state.managed_ai.ai_config.clone();
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiConfigChanged(AiConfigData {
                    whisper_cli_path: Some(persisted.clone()),
                    ..base
                })),
            );

            let mut typed = String::new();
            for ch in "/opt/oe bin/whisper cli  ".chars() {
                typed.push(ch);
                let effects = update_with_effects(
                    &mut state,
                    AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
                        field: AiCustomPathField::ExternalWhisperCli,
                        value: typed.clone(),
                    }),
                );
                assert!(
                    effects.is_empty(),
                    "no trim, persistence, or AiConfigChanged per keystroke"
                );
            }
            assert_eq!(
                state.managed_ai.ai_config.whisper_cli_path.as_deref(),
                Some(persisted.as_str())
            );
            assert_eq!(
                state
                    .managed_ai
                    .ai_path_drafts
                    .get(&AiCustomPathField::ExternalWhisperCli)
                    .map(String::as_str),
                Some("/opt/oe bin/whisper cli  ")
            );
            assert!(
                apply_paths_button(
                    &state,
                    "Apply path override",
                    &[AiCustomPathField::ExternalWhisperCli],
                )
                .is_some(),
                "a pending external draft shows Apply"
            );
            let _ = settings(&state);

            let effects = update_with_effects(
                &mut state,
                AppMessage::Ai(AiMessage::AiCustomPathDraftApplied(
                    AiCustomPathField::ExternalWhisperCli,
                )),
            );
            assert_eq!(
                state.managed_ai.ai_config.whisper_cli_path.as_deref(),
                Some("/opt/oe bin/whisper cli")
            );
            assert!(state.managed_ai.ai_path_drafts.is_empty());
            assert!(
                effects.iter().any(|effect| matches!(
                    effect,
                    AppEffect::Ai(AiEffect::StoreSaveAiConfig { .. })
                ))
            );
            assert!(
                apply_paths_button(
                    &state,
                    "Apply path override",
                    &[AiCustomPathField::ExternalWhisperCli],
                )
                .is_none(),
                "no Apply once the draft is committed"
            );
            let _ = settings(&state);
        }
    }
}
