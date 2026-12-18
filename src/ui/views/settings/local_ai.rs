//! Settings destination (Task 4D; split out of `secondary` in Task 4I-2):
//! card-based tabs mirroring Mobile's `Settings*Page.kt` rhythm — sentence-case
//! card titles (`card_title`/`card_description`), `divider_subtle` groupings,
//! and one subject per `surface_panel` card — while preserving every
//! Desktop-specific control: theme pills, Extra dark (OLED), Reduce motion,
//! Clipboard auto-detect, Task due reminders, hotkey/Global shortcut rebinds,
//! SQLite storage with backup/export/import and workspace reset, Peer Sync
//! pairing/LAN/UFW helpers, Essential MCP integration, and About licenses.
//! Load-state preview controls are showcase-only (examples/design_showcase.rs),
//! never rendered here. Styling is delegated to Layer 2 primitives and
//! `styles::*` — no inline style closures. The Extra dark (OLED) and Reduce
//! motion switches are spring-animated pills driven by
//! `MotionState::extra_dark_toggle` / `reduced_motion_toggle`; theme is a
//! Light/Dark pill selector that dispatches `ToggleTheme`.

use crate::app::{
    AiConfigData, AiCustomPathField, AiMessage, AiRuntimeMode, AppMessage, AppState, ComputeTarget,
    EngineRunState, GgufKindData, ManagedAiConfigData, ModelPreset, PresetStatusSummary, ThemeMode,
};
use crate::ui::components::controls::{
    ButtonVariant, InputExtras, action_button, clickable_chip, expand_collapse_button,
    labeled_input_advanced, toggle_switch,
};
use crate::ui::components::feedback::{
    ai_processing_badge, compact_copy_button, confirmation_banner, copyable_error_banner,
};
use crate::ui::components::surfaces::{divider_subtle, surface_panel};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use crate::ui::views::{meta_pair, section_label};
use iced::widget::{Column, Row, Space, column, container, row, text};
use iced::{Alignment, Element, Length};
use std::path::Path;

/// Height (px) of the Essential Yellow streaming-download bar and the
/// integer `FillPortion` division count used for its fill distribution.
const DOWNLOAD_BAR_HEIGHT: f32 = 7.0;
const DOWNLOAD_BAR_PORTIONS: u16 = 200;

/// Compact one-line label for a managed engine lifecycle state.
fn engine_state_label(engine: &EngineRunState) -> String {
    match engine {
        EngineRunState::Idle => "idle".to_owned(),
        EngineRunState::Starting => "starting".to_owned(),
        EngineRunState::Running { label, ngl } => format!("running · {label} · ngl {ngl}"),
        EngineRunState::Error(message) => format!("error · {message}"),
    }
}

/// Install-status line for a curated preset: `3 / 3 files · ready` when
/// every artifact is present, `0 / 3 files · 4074 MB` when the download
/// is pending.
/// `engine_missing` (the preset bundles Whisper STT but no engine binary
/// was discovered) is surfaced explicitly — `READY (NO WHISPER)` once the
/// files are on disk, `ENGINE MISSING` while the download is pending —
/// because the same Download action then rebuilds the engine in one step.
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

/// The four curated package tiers, in card order.
const PRESET_TIERS: [ModelPreset; 4] = [
    ModelPreset::Lite,
    ModelPreset::Balanced,
    ModelPreset::Quality,
    ModelPreset::Custom,
];

/// The three inference targets, in pill order (Mobile's Auto / CPU / GPU).
const COMPUTE_OPTIONS: [(ComputeTarget, &str); 3] = [
    (ComputeTarget::Auto, "Auto (Free VRAM)"),
    (ComputeTarget::CpuRam, "CPU / RAM"),
    (ComputeTarget::GpuVram, "GPU VRAM"),
];

/// Hardware-recommendation badge for a pack row: `Some("RECOMMENDED")` only
/// on the tier the live VRAM/RAM probe suggests (`suggested_preset_id`), so
/// the badge can never drift from the probe.
fn preset_recommendation_badge(
    preset: ModelPreset,
    recommended_id: Option<&str>,
) -> Option<&'static str> {
    (recommended_id == Some(preset.id())).then_some("RECOMMENDED")
}

/// Clean Essential Yellow streaming-model download bar: a token-styled track
/// ([`styles::download_progress_track_style`]) hosting a fill portion child
/// ([`styles::download_progress_fill_style`]) sized via `FillPortion` widths
/// — zero layout hacks, zero inline styles, zero shadows.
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

/// One compact mono caption readout line (hardware and engine summaries).
fn mono_line<'a>(value: String, mode: ThemeMode) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    text(value)
        .font(MONO_FONT)
        .size(typography::CAPTION)
        .color(parse_hex(tokens.text_secondary))
        .width(Length::Fill)
        .into()
}

/// `ok` / `missing` for a discovered engine binary.
fn bin_flag(found: bool) -> &'static str {
    if found { "ok" } else { "missing" }
}

/// Compact hardware + engine summary bound to `state.managed_ai_status`: one
/// memory line, the probe's recommended pack, the engine binaries, the live
/// engine states, and the manual re-probe action. Engine errors get a copy
/// button because iced text is not selectable; `None` renders the honest
/// "Probing hardware…" line instead of stale numbers.
fn hardware_summary<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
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
    lines.push(
        action_button(
            mode,
            ButtonVariant::Ghost,
            "Refresh",
            Some(AppMessage::Ai(AiMessage::AiRefreshManagedStatus)),
        )
        .into(),
    );
    Column::with_children(lines).spacing(spacing::XS).into()
}

/// Card 1 of the Local AI tab (Mobile `SettingsLocalAiPage.kt`'s leading
/// switch card): the `Managed (Auto-Start)` / `External Server` mode
/// switcher, the "Keep AI engine always on" switch with Mobile's copy, the
/// compute-target pills, and the compact hardware summary. Every edit
/// persists through `AiManagedConfigChanged`; styling stays in `styles::*`.
fn runtime_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let managed = &state.managed_ai.config;

    let mut mode_chips: Vec<Element<'a, AppMessage>> = Vec::new();
    for (label, target_mode) in [
        ("Managed (Auto-Start)", AiRuntimeMode::Managed),
        ("External Server", AiRuntimeMode::External),
    ] {
        let mut next = managed.clone();
        next.mode = target_mode;
        mode_chips.push(clickable_chip(
            mode,
            label.to_owned(),
            managed.mode == target_mode,
            AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(next))),
        ));
    }

    let warm_config = managed.clone();
    let compute_config = managed.clone();

    surface_panel(
        mode,
        column![
            Row::with_children(mode_chips)
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .wrap(),
            divider_subtle(mode),
            toggle_switch(
                mode,
                "Keep AI engine always on",
                managed.keep_warm,
                move |on| {
                    AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                        ManagedAiConfigData {
                            keep_warm: on,
                            ..warm_config.clone()
                        },
                    )))
                }
            ),
            text("Never unload the models while Essencia is open. Off = unload after 120s idle.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
            divider_subtle(mode),
            section_label(mode, "COMPUTE TARGET"),
            Row::with_children(
                COMPUTE_OPTIONS
                    .iter()
                    .map(|(target, label)| {
                        let mut next = compute_config.clone();
                        next.compute_target = *target;
                        clickable_chip(
                            mode,
                            (*label).to_owned(),
                            managed.compute_target == *target,
                            AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(next))),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
            .align_y(Alignment::Center)
            .spacing(spacing::SM)
            .wrap(),
            divider_subtle(mode),
            hardware_summary(state),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill)
    .into()
}

/// Whether the advanced card's own controls differ from their defaults — the
/// desktop mirror of Mobile's `Customised` badge
/// (`SettingsLocalAiPage.kt`). Its scope is exactly what the card holds: an
/// explicit engine binary override, Reasoning opted in on a pack that
/// supports it, or edited external endpoints.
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

/// Card 2 of the Local AI tab: the collapsed-by-default "Engine
/// configuration" card (Mobile's advanced dropdown). The header row carries
/// the title, a mono `Advanced` / `Customised` badge, and the disclosure
/// toggle; expanding reveals Reasoning plus the engine Start/Stop/Test
/// controls and the binary overrides (managed mode) or the endpoint panel
/// with its live health readout (external mode). Collapsed, the card states
/// what is inside rather than hiding it silently.
fn engine_configuration_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let expanded = state.managed_ai.ai_advanced_expanded;
    let external = state.managed_ai.config.mode == AiRuntimeMode::External;

    let header = Row::with_children(vec![
        text("Engine configuration")
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
            .into(),
        text(if engine_config_is_customised(state) {
            "Customised"
        } else {
            "Advanced"
        })
        .font(MONO_FONT)
        .size(typography::CAPTION)
        .color(parse_hex(tokens.text_secondary))
        .into(),
        expand_collapse_button(
            mode,
            expanded,
            if expanded {
                "Hide engine configuration"
            } else {
                "Show engine configuration"
            },
            AppMessage::Ai(AiMessage::ToggleAiAdvancedExpanded),
        ),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD);

    let mut card: Column<'a, AppMessage> = column![header].spacing(spacing::SM);
    if expanded {
        card = card.push(container(divider_subtle(mode)).width(Length::Fill));
        let body: Element<'a, AppMessage> = if external {
            external_ai_body(state)
        } else {
            Column::with_children(managed_engine_body(state))
                .spacing(spacing::SM)
                .into()
        };
        card = card.push(body);
    } else {
        card = card.push(
            text(if external {
                "Collapsed — endpoints, health probe, and Test local AI."
            } else {
                "Collapsed — Reasoning, engine controls, and binary overrides."
            })
            .font(UI_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill),
        );
    }
    surface_panel(mode, card).width(Length::Fill).into()
}

/// Read-only Reasoning copy for the Lite pack, verbatim Mobile wording
/// (`SettingsLocalAiPage.kt`): the 0.8B model never runs a reasoning pass, so
/// the card shows a statement instead of a disabled toggle.
const LITE_REASONING_READOUT: &str = "Off — disabled for the Lite (0.8B) pack.";

/// Whether the Reasoning control is live: Standard, Quality, and Custom all
/// support low-effort reasoning (opt-in, default OFF on desktop); Lite forces
/// it off, so its line is read-only rather than merely unchecked.
fn reasoning_is_editable(preset: ModelPreset) -> bool {
    preset != ModelPreset::Lite
}

/// Advanced controls revealed inside the Engine configuration card:
/// Reasoning (default OFF for Standard/Quality/Custom, opt-in; read-only
/// "Off — disabled for the Lite (0.8B) pack." for Lite), the engine
/// Start/Stop/Test controls, and the optional explicit engine binary
/// overrides. The managed error banner stays in the always-visible packs
/// card so a failure is never hidden behind a collapsed card.
fn managed_engine_body<'a>(state: &'a AppState) -> Vec<Element<'a, AppMessage>> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let managed = &state.managed_ai.config;
    let mut body: Vec<Element<'a, AppMessage>> = Vec::new();

    if !reasoning_is_editable(managed.preset) {
        body.push(section_label(mode, "REASONING"));
        body.push(
            text(LITE_REASONING_READOUT)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    } else {
        let reasoning_config = managed.clone();
        body.push(
            toggle_switch(mode, "Reasoning", managed.reasoning, move |on| {
                AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    ManagedAiConfigData {
                        reasoning: on,
                        ..reasoning_config.clone()
                    },
                )))
            })
            .into(),
        );
        body.push(
            text("Low-effort thinking before JSON output. Off by default on desktop.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }
    body.push(divider_subtle(mode).into());

    // Engine lifecycle controls + Test: failures (e.g. a llama-server build
    // missing libcudart) stay liftable and liftable-copyable in one click.
    body.push(
        Row::with_children(vec![
            action_button(
                mode,
                ButtonVariant::Primary,
                "Start engine",
                Some(AppMessage::Ai(AiMessage::AiStartManagedRequested)),
            )
            .into(),
            action_button(
                mode,
                ButtonVariant::Secondary,
                "Stop engine",
                Some(AppMessage::Ai(AiMessage::AiStopManagedRequested)),
            )
            .into(),
            action_button(
                mode,
                ButtonVariant::Secondary,
                "Test local AI",
                Some(AppMessage::Ai(AiMessage::AiCheckHealthRequested)),
            )
            .into(),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .wrap()
        .into(),
    );
    body.push(divider_subtle(mode).into());

    body.push(section_label(mode, "ENGINE BINARY OVERRIDES"));
    body.push(draft_path_field(
        state,
        AiCustomPathField::CustomLlamaBin,
        "LLAMA-SERVER PATH (OPTIONAL)",
        "/usr/bin/llama-server",
        managed.custom_llama_bin.as_ref(),
    ));
    body.push(draft_path_field(
        state,
        AiCustomPathField::CustomWhisperBin,
        "WHISPER PATH (OPTIONAL)",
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
        body.push(button);
    }
    body
}

/// Download / Delete action for one pack row: `Download` while any package
/// part is missing, `Delete` once the pack, `llama-server`, and Whisper are
/// all present. `None` (no probe yet) renders no action rather than a
/// promise the tab cannot keep.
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

/// Card 3 of the Local AI tab: the model packs. The active-pack pills pick
/// what the engines load; below them one row per curated tier carries the
/// hardware-recommendation badge, its install status/size, and the Download /
/// Delete package action. Custom resolves user-supplied GGUF files instead of
/// curated downloads, so its row shows the readiness line and — while it is
/// the active pack — the path fields with their kind badges. The Essential
/// Yellow streaming bar rides below the rows while a download is running.
fn model_packs_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let managed = &state.managed_ai.config;
    let snapshot = state
        .managed_ai
        .managed_ai_status
        .as_ref()
        .map(|status| &status.snapshot);
    let recommended_id = snapshot.map(|status| status.suggested_preset_id.as_str());
    let llama_bin_found = snapshot.is_some_and(|status| status.llama_bin_found);
    let whisper_bin_found = snapshot.is_some_and(|status| status.whisper_bin_found);

    let active_config = managed.clone();
    let pack_rows = Column::with_children(
        PRESET_TIERS
            .iter()
            .map(|preset| {
                let mut next = active_config.clone();
                next.preset = *preset;
                let summary = snapshot.and_then(|status| {
                    status
                        .presets
                        .iter()
                        .find(|entry| entry.preset_id == preset.id())
                });
                let engine_missing = preset_includes_whisper(*preset) && !whisper_bin_found;
                let status_line = match summary {
                    Some(entry) => preset_status_line(entry, engine_missing),
                    None if *preset == ModelPreset::Custom => custom_model_status_line(
                        managed.custom_llm_model.as_deref(),
                        custom_model_paths_present(
                            Path::new(managed.custom_llm_model.as_deref().unwrap_or("")),
                            managed.custom_mmproj_model.as_deref().map(Path::new),
                        ),
                        managed.custom_whisper_model.as_deref(),
                        managed
                            .custom_whisper_model
                            .as_deref()
                            .is_none_or(|path| Path::new(path).is_file()),
                    ),
                    None => "AWAITING STATUS".to_owned(),
                };

                let mut children: Vec<Element<'a, AppMessage>> = vec![
                    text(preset.label())
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::BODY)
                        .color(parse_hex(tokens.text_primary))
                        .width(Length::Fill)
                        .into(),
                ];
                if let Some(badge) = preset_recommendation_badge(*preset, recommended_id) {
                    children.push(
                        text(badge)
                            .font(MONO_FONT)
                            .size(typography::CAPTION)
                            .color(parse_hex(tokens.text_secondary))
                            .into(),
                    );
                }
                if managed.preset == *preset {
                    children.push(
                        text("IN USE")
                            .font(MONO_FONT)
                            .size(typography::CAPTION)
                            .color(parse_hex(tokens.text_muted))
                            .into(),
                    );
                }
                children.push(
                    text(status_line)
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_secondary))
                        .into(),
                );
                let confirming_delete =
                    state.managed_ai.pending_delete_preset == Some(*preset);
                if *preset != ModelPreset::Custom
                    && !confirming_delete
                    && let Some(action) =
                        preset_action(mode, *preset, summary, llama_bin_found, whisper_bin_found)
                {
                    children.push(action);
                }

                let mut pack = column![
                    Row::with_children(children)
                        .align_y(Alignment::Center)
                        .spacing(spacing::SM)
                        .wrap(),
                    text(preset.description())
                        .font(UI_FONT)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_muted))
                        .width(Length::Fill),
                ]
                .spacing(spacing::XS);
                if confirming_delete {
                    pack = pack.push(confirmation_banner(
                        mode,
                        format!("Delete {} package?", preset.label()),
                        "This permanently removes the downloaded model and engine files for this pack from this device. You can download it again later.",
                        "Delete package",
                        AppMessage::Ai(AiMessage::AiDeletePresetConfirmed(*preset)),
                        AppMessage::Ai(AiMessage::AiDeletePresetCancelled),
                    ));
                }
                pack.into()
            })
            .collect::<Vec<Element<'a, AppMessage>>>(),
    )
    .spacing(spacing::SMD);

    let mut card = column![
        section_label(mode, "ACTIVE PACK"),
        Row::with_children(
            PRESET_TIERS
                .iter()
                .map(|preset| {
                    let mut next = active_config.clone();
                    next.preset = *preset;
                    clickable_chip(
                        mode,
                        preset.label().to_owned(),
                        managed.preset == *preset,
                        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(next))),
                    )
                })
                .collect::<Vec<_>>(),
        )
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .wrap(),
        divider_subtle(mode),
        pack_rows,
    ]
    .spacing(spacing::SM);

    // Custom ships nothing curated: its paths are the pack. They appear only
    // while Custom is the active pack, each wired through the same persist
    // path as every other managed edit.
    if managed.preset == ModelPreset::Custom {
        card = card.push(container(divider_subtle(mode)).width(Length::Fill));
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

    // Active download progress (poll-driven; the shell ticks it per frame).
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

    surface_panel(mode, card).width(Length::Fill).into()
}

/// Pure preset-row action predicate for the unified model+engine package
/// flow: a row offers `Download` while its curated artifacts
/// (`entry_ready` false), the `llama-server` binary, or the Whisper
/// engine binary are missing — so a user who already downloaded the
/// preset can still trigger the missing engine installs with one click —
/// and `Delete` only once the model files, `llama-server`, and Whisper
/// are all present.
fn preset_row_needs_download(
    entry_ready: bool,
    llama_bin_found: bool,
    whisper_bin_found: bool,
) -> bool {
    !entry_ready || !llama_bin_found || !whisper_bin_found
}

/// Whether a curated preset bundles a Whisper STT artifact and therefore
/// needs an engine binary to actually work. Mirrors the curated catalog:
/// `Lite` / `Balanced` / `Quality` each ship a `ArtifactKind::Whisper`
/// model, `Custom` ships nothing.
fn preset_includes_whisper(preset: ModelPreset) -> bool {
    preset != ModelPreset::Custom
}

/// Whether a Custom preset's user-supplied `.gguf` files are present on
/// disk: the LLM model is required, and a configured vision projector
/// must also exist — a blank projector means the model runs text-only.
fn custom_model_paths_present(model: &Path, mmproj: Option<&Path>) -> bool {
    model.is_file() && mmproj.is_none_or(|projector| projector.is_file())
}

/// One-line readiness shown under the preset block when
/// `ModelPreset::Custom` is selected: `SET LLM PATH` until a model path
/// is configured, `READY` when every configured `.gguf` exists on disk,
/// and `FILE NOT FOUND` while a configured path is missing. Once the
/// LLM side is ready, a configured STT `.bin` is reflected as
/// `READY · STT READY` / `READY · STT NOT FOUND`; a blank STT path keeps
/// the plain `READY` (text-only Custom runs without speech-to-text).
/// Mirrors the supervisor's `custom_ready` gate for `llama-server`
/// launch and `resolve_custom_whisper_path` for STT startup.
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

/// Text shown by a custom-AI path field: the pending raw draft while the
/// user is mid-edit, else the persisted (already trimmed) value. The draft
/// keeps interior/trailing spaces exactly as typed — trimming happens only
/// when the draft is applied.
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

/// Draft-backed custom path field: every keystroke buffers the raw text in
/// `AppState::ai_path_drafts` (no trim, no persistence, no disk probe), and
/// Enter submits just this field through `AiCustomPathDraftApplied`.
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

/// "Apply paths" action, rendered only while at least one of `fields` still
/// has a pending draft: the explicit submit is the single moment custom
/// paths are trimmed, persisted to SQLite, and (for GGUF paths) probed.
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

/// Kind badge line under a Custom GGUF path field, from the Layer-5 header
/// probe verdict carried in state: `None` (no path set) renders nothing,
/// a slot/kind mismatch names the expected kind, and an unprobeable file
/// reads as invalid instead of silently passing as a model.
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

/// External-server mode body (Milestone B2b, preserved for `External`):
/// editable Gemma 4 E2B / Whisper endpoints, the optional `whisper-cli`
/// fallback path (draft-buffered like the managed paths: trimmed and
/// persisted only on submit/Apply), the live health readout (badge while
/// probing), and the `Test local AI` action. Endpoint/model edits persist
/// via `AiConfigChanged`.
fn external_ai_body<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let config = &state.managed_ai.ai_config;

    let mut body: Vec<Element<'a, AppMessage>> = vec![
        container(labeled_input_advanced(
            mode,
            "LLM ENDPOINT",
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
            "LLM MODEL",
            "gemma-4-e2b",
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
            "WHISPER ENDPOINT",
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
            "WHISPER MODEL",
            "whisper-large-v3-turbo",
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
            "WHISPER CLI PATH (OPTIONAL)",
            "/usr/local/bin/whisper-cli",
            config.whisper_cli_path.as_ref(),
        ),
    ];

    // Same buffering as the managed/Custom path fields: raw typing (spaces
    // included) stays in `ai_path_drafts`, and only Enter-submit or this
    // Apply button trims and persists the `whisper-cli` fallback path.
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
            if health.llm_ok { "OK" } else { "OFF" },
            health.llm_detail
        );
        let whisper_line = format!(
            "{} · {}",
            if health.whisper_ok { "OK" } else { "OFF" },
            health.whisper_detail
        );
        body.push(meta_pair(mode, "LLM HEALTH".to_owned(), llm_line).into());
        body.push(meta_pair(mode, "WHISPER HEALTH".to_owned(), whisper_line).into());
    } else {
        body.push(
            text("Health not checked yet — run “Test local AI” to probe both endpoints.")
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
            "Test local AI",
            Some(AppMessage::Ai(AiMessage::AiCheckHealthRequested)),
        )
        .into(),
    );

    Column::with_children(body).spacing(spacing::SM).into()
}

/// Settings → Local AI tab, mirroring Mobile `SettingsLocalAiPage.kt`'s
/// three-card hierarchy: (1) runtime behaviour — the Managed/External mode
/// switcher, "Keep AI engine always on", the compute-target pills, and the
/// compact hardware summary; (2) the collapsed-by-default "Engine
/// configuration" advanced card; (3) the model packs card with the Essential
/// Yellow download bar. All status copy binds to `AppState`; styling stays in
/// Layer-2 primitives and `styles::*` — no inline style closures.
pub(super) fn local_ai_section<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    column![
        section_label(mode, "LOCAL AI"),
        text("Local-first capture intelligence: Whisper transcribes, the configured local model extracts tasks and titles. Nothing leaves this machine.")
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill),
        runtime_card(state),
        engine_configuration_card(state),
        model_packs_card(state),
    ]
    .spacing(spacing::MD)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::SettingsTab;
    use crate::app::{ThemeMode, boot_with_theme, update};
    use crate::ui::views::settings::settings;
    #[test]
    fn preset_row_download_rule_covers_missing_engine_bins() {
        // Download while any package part is missing; Delete only when
        // the preset artifacts, `llama-server`, AND the Whisper binary
        // are all present.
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
                label: "gemma-4-e2b-it-q4_k_m.gguf".to_owned(),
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
                    description: "Gemma 4 E2B Q4_K_M + vision + Whisper turbo".to_owned(),
                    installed_files: 0,
                    total_files: 3,
                    total_size_mb: 4_074,
                    installed_size_bytes: 0,
                    ready: false,
                },
                PresetStatusSummary {
                    preset_id: "quality".to_owned(),
                    label: "Quality".to_owned(),
                    description: "Gemma 4 E2B Q8_K_M quant + vision + Whisper turbo Q8".to_owned(),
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
            state.managed_ai.ai_download_active =
                Some(("gemma-4-e2b-it-q4_k_m.gguf".to_owned(), 0.42));
            // Collapsed advanced card first, then expanded: both render.
            let _ = settings(&state);
            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleAiAdvancedExpanded),
            );
            let _ = settings(&state);

            // The managed error banner renders alongside the readout.
            state.managed_ai.ai_managed_error =
                Some("download failed: connection reset".to_owned());
            let _ = settings(&state);
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiCancelDownloadRequested),
            );
            let _ = settings(&state);

            // Probe-incomplete state still constructs (Probing hardware… path).
            state.managed_ai.managed_ai_status = None;
            state.managed_ai.ai_managed_error = None;
            let _ = settings(&state);
            state.managed_ai.managed_ai_status = Some(crate::app::ManagedAiStatusData {
                snapshot: managed_snapshot_fixture(),
            });

            // Selector controls dispatch through the app core exactly as the
            // chips/toggle wire them.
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

            // Downloading a preset surfaces the live progress bar immediately.
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiDownloadPresetRequested(ModelPreset::Balanced)),
            );
            assert!(state.managed_ai.ai_download_active.is_some());
            let _ = settings(&state);

            // A ready pack with delete armed renders the inline confirmation
            // banner instead of the Delete button.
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
            // Collapsed first (the endpoint panel is inside the advanced
            // card), then expanded so endpoints and Test actually render.
            let _ = settings(&state);
            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleAiAdvancedExpanded),
            );
            assert!(state.managed_ai.ai_advanced_expanded);
            let _ = settings(&state);

            // Badge while probing, health readout after a probe, and the
            // quiet "not checked yet" copy all render in external mode.
            state.managed_ai.ai_health_checking = true;
            let _ = settings(&state);
            state.managed_ai.ai_health_checking = false;
            state.managed_ai.ai_health = Some(crate::app::AiHealthData {
                llm_ok: true,
                llm_detail: "1 model · gemma-4-e2b".to_owned(),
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
        // No hardware probe yet: no pack row is badged.
        for preset in PRESET_TIERS {
            assert_eq!(preset_recommendation_badge(preset, None), None);
        }
        // The VRAM/RAM probe suggests "balanced": exactly one row is badged,
        // keyed on the catalog id rather than the display label.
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
    fn engine_configuration_card_starts_collapsed_and_toggles_in_place() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            state.settings_tab = Some(SettingsTab::LocalAi);
            // Mobile parity: the advanced card leads collapsed.
            assert!(!state.managed_ai.ai_advanced_expanded);
            let config = state.managed_ai.config.clone();
            let _ = settings(&state);

            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleAiAdvancedExpanded),
            );
            assert!(state.managed_ai.ai_advanced_expanded);
            assert_eq!(
                state.managed_ai.config, config,
                "disclosure never edits config"
            );
            let _ = settings(&state);

            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleAiAdvancedExpanded),
            );
            assert!(!state.managed_ai.ai_advanced_expanded);
            let _ = settings(&state);
        }
    }

    #[test]
    fn engine_configuration_badge_reports_customised_only_for_off_default_tuning() {
        let mut state = boot_with_theme(ThemeMode::Light);
        // Managed defaults (Reasoning OFF, no binary overrides) read "Advanced".
        assert!(!engine_config_is_customised(&state));

        // Reasoning on a pack that supports it is a deliberate opt-in change.
        state.managed_ai.config.reasoning = true;
        assert!(engine_config_is_customised(&state));

        // Lite always runs Reasoning off: that is its fixed behaviour, not a
        // user customisation, so the badge stays "Advanced".
        state.managed_ai.config.preset = ModelPreset::Lite;
        assert!(!engine_config_is_customised(&state));

        state.managed_ai.config.preset = ModelPreset::Quality;
        state.managed_ai.config.reasoning = false;
        assert!(!engine_config_is_customised(&state));

        // An explicit engine binary override is customised in either mode.
        state.managed_ai.config.custom_llama_bin = Some("/opt/llama-server".to_owned());
        assert!(engine_config_is_customised(&state));
        state.managed_ai.config.custom_llama_bin = None;
        state.managed_ai.config.custom_whisper_bin = Some("/opt/whisper-server".to_owned());
        assert!(engine_config_is_customised(&state));
        state.managed_ai.config.custom_whisper_bin = None;
        assert!(!engine_config_is_customised(&state));

        // External mode badges its own endpoint edits.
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

        // Both branches render in every theme: Standard shows the live toggle
        // (default OFF), Lite shows the read-only line.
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
        // No path configured: no badge line at all.
        assert_eq!(custom_gguf_kind_badge(None, false), None);
        assert_eq!(custom_gguf_kind_badge(None, true), None);
        // Correct slots badge plainly.
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Text), false).as_deref(),
            Some("TEXT GGUF")
        );
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Vision), true).as_deref(),
            Some("VISION GGUF · MMPROJ")
        );
        // Swapped files name the expected kind instead of passing silently.
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Vision), false).as_deref(),
            Some("VISION GGUF · EXPECTED TEXT")
        );
        assert_eq!(
            custom_gguf_kind_badge(Some(GgufKindData::Text), true).as_deref(),
            Some("TEXT GGUF · EXPECTED VISION / MMPROJ")
        );
        // Unprobeable files are invalid, never a silent pass.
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

            // Vision wiring: the optional projector persists alongside the
            // model path through the same message.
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

            // STT wiring: the optional whisper.cpp GGML `.bin` persists
            // alongside the model paths through the same message.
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

            // Cleared paths keep the block constructing (SET LLM PATH state).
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
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                    ManagedAiConfigData {
                        preset: ModelPreset::Custom,
                        ..ManagedAiConfigData::default()
                    },
                ))),
            );
            // Typing a path containing spaces character by character: every
            // keystroke buffers the raw draft only — no trim, no SQLite save,
            // no disk probe while typing.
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

            // Apply: the draft is trimmed, persisted, and probed once — now.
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

            // Engine-binary override drafts render the pending raw text in
            // the expanded engine card and clear trailing spaces on apply.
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
            state.managed_ai.ai_advanced_expanded = true;
            let persisted = "/usr/local/bin/whisper-cli".to_owned();
            let base = state.managed_ai.ai_config.clone();
            update(
                &mut state,
                AppMessage::Ai(AiMessage::AiConfigChanged(AiConfigData {
                    whisper_cli_path: Some(persisted.clone()),
                    ..base
                })),
            );

            // Typing a spaced path character by character in External mode:
            // raw text only — no trim, no `AiConfigChanged`, no SQLite save,
            // and the persisted value stays untouched while typing.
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
            // The expanded external card builds with the pending raw draft
            // and offers the Apply affordance.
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

            // Enter-submit: the draft is trimmed and persisted exactly once.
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
