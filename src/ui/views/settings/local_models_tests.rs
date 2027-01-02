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
        diarization_models_installed: false,
        diarization_builtin_installed: false,
    }
}

#[test]
fn settings_managed_mode_renders_hardware_download_progress_and_presets() {
    for theme in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let mut state = boot_with_theme(theme);
        state.settings_tab = Some(SettingsTab::LocalModels);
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
            LocalModelsSection::TextPicker,
            LocalModelsSection::SpeechPicker,
            LocalModelsSection::DiagnosticsDetails,
            LocalModelsSection::ManageFiles,
        ] {
            update(
                &mut state,
                AppMessage::Ai(AiMessage::ToggleLocalModelsSection(section)),
            );
        }
        let _ = settings(&state);

        state.managed_ai.ai_managed_error = Some("download failed: connection reset".to_owned());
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
        state.settings_tab = Some(SettingsTab::LocalModels);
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
        state.settings_tab = Some(SettingsTab::LocalModels);
        assert!(!state.managed_ai.text_picker_expanded);
        assert!(!state.managed_ai.speech_picker_expanded);
        assert!(!state.managed_ai.ai_advanced_expanded);
        assert!(!state.managed_ai.manage_files_expanded);

        update(
            &mut state,
            AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
                LocalModelsSection::TextPicker,
            )),
        );
        assert!(state.managed_ai.text_picker_expanded);
        assert!(!state.managed_ai.speech_picker_expanded);
        assert!(!state.managed_ai.ai_advanced_expanded);
        assert!(!state.managed_ai.manage_files_expanded);
        let _ = settings(&state);
        update(
            &mut state,
            AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
                LocalModelsSection::TextPicker,
            )),
        );
        assert!(!state.managed_ai.text_picker_expanded);

        update(
            &mut state,
            AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
                LocalModelsSection::SpeechPicker,
            )),
        );
        assert!(!state.managed_ai.text_picker_expanded);
        assert!(state.managed_ai.speech_picker_expanded);
        assert!(!state.managed_ai.ai_advanced_expanded);
        assert!(!state.managed_ai.manage_files_expanded);
        let _ = settings(&state);
        update(
            &mut state,
            AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
                LocalModelsSection::SpeechPicker,
            )),
        );
        assert!(!state.managed_ai.speech_picker_expanded);

        update(
            &mut state,
            AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
                LocalModelsSection::DiagnosticsDetails,
            )),
        );
        assert!(!state.managed_ai.text_picker_expanded);
        assert!(!state.managed_ai.speech_picker_expanded);
        assert!(state.managed_ai.ai_advanced_expanded);
        assert!(!state.managed_ai.manage_files_expanded);
        let _ = settings(&state);
        update(
            &mut state,
            AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
                LocalModelsSection::DiagnosticsDetails,
            )),
        );
        assert!(!state.managed_ai.ai_advanced_expanded);

        update(
            &mut state,
            AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
                LocalModelsSection::ManageFiles,
            )),
        );
        assert!(!state.managed_ai.text_picker_expanded);
        assert!(!state.managed_ai.speech_picker_expanded);
        assert!(!state.managed_ai.ai_advanced_expanded);
        assert!(state.managed_ai.manage_files_expanded);
        let _ = settings(&state);
        update(
            &mut state,
            AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
                LocalModelsSection::ManageFiles,
            )),
        );
        assert!(!state.managed_ai.manage_files_expanded);
    }
}

#[test]
fn engine_configuration_card_starts_collapsed_and_toggles_in_place() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let mut state = boot_with_theme(mode);
        state.settings_tab = Some(SettingsTab::LocalModels);
        assert!(!state.managed_ai.ai_advanced_expanded);
        let config = state.managed_ai.config.clone();
        let _ = settings(&state);

        update(
            &mut state,
            AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
                LocalModelsSection::DiagnosticsDetails,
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
            AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
                LocalModelsSection::DiagnosticsDetails,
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
        state.settings_tab = Some(SettingsTab::LocalModels);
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
fn speaker_custom_slot_status_is_honest_about_files_and_builtin_fallback() {
    let dir = std::env::temp_dir().join(format!(
        "essencia-speaker-slot-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.subsec_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let onnx = dir.join("seg.onnx");
    std::fs::write(&onnx, vec![0u8; 2_000_000]).expect("write onnx fixture");
    let not_onnx = dir.join("seg.bin");
    std::fs::write(&not_onnx, b"bin").expect("write wrong extension fixture");

    assert_eq!(
        speaker_custom_slot_status(None, false, "Pyannote 3.0"),
        "Not set — install built-in or choose .onnx"
    );
    assert_eq!(
        speaker_custom_slot_status(None, true, "Pyannote 3.0"),
        "Built-in (Pyannote 3.0)"
    );
    assert_eq!(
        speaker_custom_slot_status(None, true, "WeSpeaker"),
        "Built-in (WeSpeaker)"
    );
    assert_eq!(
        speaker_custom_slot_status(Some("  "), true, "WeSpeaker"),
        "Built-in (WeSpeaker)"
    );
    assert_eq!(
        speaker_custom_slot_status(Some(&onnx.to_string_lossy()), false, "Pyannote 3.0"),
        "seg.onnx · 2 MB"
    );
    assert_eq!(
        speaker_custom_slot_status(Some(&not_onnx.to_string_lossy()), false, "Pyannote 3.0"),
        "seg.bin · not an .onnx file"
    );
    assert_eq!(
        speaker_custom_slot_status(
            Some(&dir.join("gone.onnx").to_string_lossy()),
            true,
            "WeSpeaker"
        ),
        "gone.onnx · missing"
    );
    std::fs::remove_dir_all(&dir).expect("clean temp dir");
}

#[test]
fn speaker_custom_summary_covers_all_slot_and_fallback_states() {
    let dir = std::env::temp_dir().join(format!(
        "essencia-speaker-summary-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.subsec_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let seg = dir.join("seg.onnx");
    let emb = dir.join("emb.onnx");
    let bad = dir.join("seg.bin");
    std::fs::write(&seg, b"onnx-seg").expect("write seg");
    std::fs::write(&emb, b"onnx-emb").expect("write emb");
    std::fs::write(&bad, b"bin").expect("write bad ext");
    let seg_str = seg.to_string_lossy();
    let emb_str = emb.to_string_lossy();
    let bad_str = bad.to_string_lossy();
    let gone = dir.join("gone.onnx");
    let gone_str = gone.to_string_lossy();

    // Both blank: never reports "Custom ONNX · Ready".
    assert_eq!(
        speaker_custom_summary(None, None, false),
        "no custom models set"
    );
    assert_eq!(
        speaker_custom_summary(Some("  "), Some(""), false),
        "no custom models set"
    );
    assert_eq!(
        speaker_custom_summary(None, None, true),
        "no custom models set · fallback to Pyannote 3.0 + WeSpeaker"
    );
    assert!(!speaker_custom_ready(None, None, true));

    // Both custom valid.
    assert_eq!(
        speaker_custom_summary(Some(&seg_str), Some(&emb_str), false),
        "seg.onnx + emb.onnx · Ready"
    );
    assert!(speaker_custom_ready(Some(&seg_str), Some(&emb_str), false));

    // Seg-only + built-in fallback / no built-in.
    assert_eq!(
        speaker_custom_summary(Some(&seg_str), None, true),
        "seg.onnx · fallback to WeSpeaker · Ready"
    );
    assert!(speaker_custom_ready(Some(&seg_str), None, true));
    assert_eq!(
        speaker_custom_summary(Some(&seg_str), None, false),
        "seg.onnx · embedding not set"
    );
    assert!(!speaker_custom_ready(Some(&seg_str), None, false));

    // Emb-only + built-in fallback / no built-in.
    assert_eq!(
        speaker_custom_summary(None, Some(&emb_str), true),
        "emb.onnx · fallback to Pyannote 3.0 · Ready"
    );
    assert!(speaker_custom_ready(None, Some(&emb_str), true));
    assert_eq!(
        speaker_custom_summary(None, Some(&emb_str), false),
        "emb.onnx · segmentation not set"
    );
    assert!(!speaker_custom_ready(None, Some(&emb_str), false));

    // Missing .onnx.
    assert_eq!(
        speaker_custom_summary(Some(&gone_str), Some(&emb_str), false),
        "gone.onnx · missing · emb.onnx"
    );
    assert_eq!(
        speaker_custom_summary(Some(&gone_str), None, true),
        "gone.onnx · missing · fallback to WeSpeaker"
    );
    assert!(!speaker_custom_ready(Some(&gone_str), None, true));

    // Non-.onnx extension.
    assert_eq!(
        speaker_custom_summary(Some(&bad_str), None, true),
        "seg.bin · not an .onnx file · fallback to WeSpeaker"
    );
    assert_eq!(
        speaker_custom_summary(None, Some(&bad_str), false),
        "segmentation not set · seg.bin · not an .onnx file"
    );
    assert!(!speaker_custom_ready(Some(&bad_str), None, true));

    std::fs::remove_dir_all(&dir).expect("clean temp dir");
}

#[test]
fn manage_files_builtin_row_and_slot_copy_name_the_concrete_models() {
    let source = include_str!("local_models.rs");
    let card = &source[source
        .find("fn manage_files_card")
        .expect("manage_files_card present")
        ..source
            .find("fn local_models_section")
            .expect("local_models_section follows manage_files_card")];
    // The built-in speaker row is named after the concrete models, with the
    // SPEAKER · <size> · ONNX · license subtitle and matching delete banner.
    assert!(card.contains("\"Pyannote 3.0 + WeSpeaker\""));
    assert!(card.contains("SPEAKER · {} · ONNX · MIT / Apache-2.0"));
    assert!(card.contains("Delete Pyannote 3.0 + WeSpeaker?"));
    assert!(!card.contains("Delete speaker models?"));
    // Slot status copy names the built-in default per slot; the old generic
    // 'Uses built-in' / 'Required' strings are gone.
    let status = &source[source
        .find("fn speaker_custom_slot_status")
        .expect("speaker_custom_slot_status present")
        ..source
            .find("fn speaker_models_card")
            .expect("speaker_models_card follows the slot status")];
    assert!(status.contains("Built-in ({slot_default})"));
    assert!(status.contains("Not set — install built-in or choose .onnx"));
    assert!(!status.contains("Uses built-in"));
    assert!(!status.contains("\"Required\""));
    // Both picker slots pass their concrete default name.
    let picker = &source[source
        .find("fn speaker_models_card")
        .expect("speaker_models_card present")
        ..source
            .find("fn manage_files_card")
            .expect("manage_files_card follows the picker")];
    assert!(picker.contains("\"Pyannote 3.0\""));
    assert!(picker.contains("\"WeSpeaker\""));
    assert!(card.contains("\"SPEAKER SEG · ONNX\","));
    assert!(card.contains("\"SPEAKER EMB · ONNX\","));
}

#[test]
fn settings_speaker_models_renders_custom_download_and_external_states() {
    let dir = std::env::temp_dir().join(format!(
        "essencia-speaker-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.subsec_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let seg = dir.join("seg.onnx");
    let emb = dir.join("emb.onnx");
    std::fs::write(&seg, b"onnx-seg").expect("write seg");
    std::fs::write(&emb, b"onnx-emb").expect("write emb");

    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let mut state = boot_with_theme(mode);
        state.settings_tab = Some(SettingsTab::LocalModels);
        state.managed_ai.managed_ai_status = Some(crate::app::ManagedAiStatusData {
            snapshot: managed_snapshot_fixture(),
        });
        let _ = settings(&state);

        // Built-in installed + speaker picker expanded + delete confirmation.
        state.diarization_models_installed = true;
        state.diarization_download_active = Some(("Speaker models".to_owned(), 0.42));
        update(
            &mut state,
            AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
                LocalModelsSection::SpeakerPicker,
            )),
        );
        let _ = settings(&state);
        state.diarization_download_active = None;
        state.confirming_delete_diarization_models = true;
        let _ = settings(&state);
        state.confirming_delete_diarization_models = false;

        // Custom mode with both custom paths + errors.
        let base = state.managed_ai.config.clone();
        update(
            &mut state,
            AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
                ManagedAiConfigData {
                    custom_diarization_mode: DiarizationModelMode::Custom,
                    custom_diarization_seg_model: Some(seg.to_string_lossy().into_owned()),
                    custom_diarization_emb_model: Some(emb.to_string_lossy().into_owned()),
                    ..base
                },
            ))),
        );
        let _ = settings(&state);
        state.diarization_error = Some("Speaker embedding model must be .onnx".to_owned());
        let _ = settings(&state);
        state.diarization_error = None;

        // External engine mode still shows the standalone Models speaker card.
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
        let _ = settings(&state);
        update(
            &mut state,
            AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
                LocalModelsSection::ManageFiles,
            )),
        );
        let _ = settings(&state);

        // Built-in speaker pack installed: the External `Model files` group
        // grows the Speaker models row, its confirmation banner, and the
        // honest total (preset bytes + speaker pack bytes).
        if let Some(status) = state.managed_ai.managed_ai_status.as_mut() {
            status.snapshot.diarization_builtin_installed = true;
            status.snapshot.diarization_models_installed = true;
        }
        let _ = settings(&state);
        update(&mut state, AppMessage::RequestDeleteDiarizationModels);
        assert!(state.confirming_delete_diarization_models);
        let _ = settings(&state);
        update(&mut state, AppMessage::CancelDeleteDiarizationModels);
        assert!(!state.confirming_delete_diarization_models);
        let _ = settings(&state);
    }
    std::fs::remove_dir_all(&dir).expect("clean temp dir");
}

#[test]
fn speaker_models_picker_never_deletes() {
    let source = include_str!("local_models.rs");
    // The picker sits directly above `manage_files_card`; slice its body so
    // the structural assertions stay scoped to the picker.
    let picker = &source[source
        .find("fn speaker_models_card")
        .expect("speaker_models_card present")
        ..source
            .find("fn manage_files_card")
            .expect("manage_files_card follows the picker")];
    // Pickers never delete: no Delete action, no confirmation banner, and no
    // reference to the delete-confirm state inside the picker.
    assert!(!picker.contains("\"Delete\""));
    assert!(!picker.contains("confirming_delete_diarization_models"));
    assert!(!picker.contains("RequestDeleteDiarizationModels"));
    // Delete lives in Manage model files only (exactly one site each).
    assert!(!picker.contains("\"Remove\""));
    assert_eq!(source.matches("RequestDeleteDiarizationModels").count(), 1);
    assert_eq!(source.matches("ConfirmDeleteDiarizationModels").count(), 1);
    assert_eq!(source.matches("CancelDeleteDiarizationModels").count(), 1);
    // Expanded picker groups options into Installed and Available to download.
    assert!(picker.contains("\"Installed\""));
    assert!(picker.contains("\"Available to download\""));
    assert!(picker.contains("speaker_custom_summary("));
    assert!(picker.contains("diarization_download_active.is_some()"));
    // The Built-in detail line reports honest install state.
    assert!(picker.contains("· Ready"));
    assert!(picker.contains("· Not installed"));
    // Active download progress + Download button stay while absent and idle.
    assert!(picker.contains("download_progress_bar"));
    assert!(picker.contains("DownloadDiarizationModelsRequested"));
}

#[test]
fn manage_files_totals_and_external_group() {
    // Honest total: installed preset bytes plus the speaker pack whenever the
    // built-in pack resolves.
    let fixture = managed_snapshot_fixture();
    let preset_bytes: u64 = fixture
        .presets
        .iter()
        .map(|entry| entry.installed_size_bytes)
        .sum();
    assert_eq!(total_installed_bytes(&fixture.presets), preset_bytes);
    assert_eq!(
        total_managed_file_bytes(&fixture.presets, false),
        preset_bytes
    );
    assert_eq!(
        total_managed_file_bytes(&fixture.presets, true),
        preset_bytes + DIARIZATION_TOTAL_BYTES
    );

    // Manage model files renders in Built-in mode (Diagnostics & storage,
    // Bottom corners) and External mode (own `Model files` group, Both).
    let source = include_str!("local_models.rs");
    let section = &source[source
        .find("fn local_models_section")
        .expect("local_models_section present")
        ..source.rfind("#[cfg(test)]").expect("test module anchor")];
    assert!(section.contains("\"Model files\""));
    assert!(section.contains("manage_files_card(state, adw::RowCorners::Both)"));
    assert!(section.contains("manage_files_card(state, adw::RowCorners::Bottom)"));

    // The speech card keeps flat inner corners: the speaker models card sits
    // directly below it in the same boxed list.
    let speech = &source[source
        .find("fn speech_recognition_card")
        .expect("speech_recognition_card present")
        ..source
            .find("fn engine_hardware_card")
            .expect("engine_hardware_card follows the speech card")];
    assert!(speech.contains("speech_expander_corners = adw::RowCorners::None"));
    assert!(speech.contains("custom_whisper_corners = adw::RowCorners::None"));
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
        state.settings_tab = Some(SettingsTab::LocalModels);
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
        state.settings_tab = Some(SettingsTab::LocalModels);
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
        state.settings_tab = Some(SettingsTab::LocalModels);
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
            effects
                .iter()
                .any(|effect| matches!(effect, AppEffect::Ai(AiEffect::StoreSaveAiConfig { .. })))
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

#[test]
fn engine_status_pill_omits_redundant_external_label_until_probed() {
    let mut state = boot_with_theme(ThemeMode::Dark);
    state.managed_ai.config.mode = AiRuntimeMode::External;
    state.managed_ai.ai_health = None;
    assert_eq!(engine_status_pill_label(&state), None);

    state.managed_ai.ai_health = Some(crate::app::AiHealthData {
        llm_ok: true,
        llm_detail: "ok".to_owned(),
        whisper_ok: true,
        whisper_detail: "ok".to_owned(),
    });
    assert_eq!(engine_status_pill_label(&state), Some("Running"));

    state.managed_ai.config.mode = AiRuntimeMode::Managed;
    let mut snap = managed_snapshot_fixture();
    state.managed_ai.managed_ai_status = Some(crate::app::ManagedAiStatusData {
        snapshot: snap.clone(),
    });
    assert_eq!(engine_status_pill_label(&state), Some("Loaded"));
    snap.llm_state = EngineRunState::Idle;
    snap.whisper_state = EngineRunState::Idle;
    state.managed_ai.managed_ai_status = Some(crate::app::ManagedAiStatusData { snapshot: snap });
    assert_eq!(engine_status_pill_label(&state), None);
}
