use super::*;

/// Minimal synthetic GGUF v3 header with the given tensor names (no KV
/// section) for on-disk probe tests through the app transition.
fn synthetic_gguf_header(tensors: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"GGUF");
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    for name in tensors {
        out.extend_from_slice(&(name.len() as u64).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes());
    }
    out
}

#[test]
fn managed_config_change_reprobes_custom_gguf_kinds_into_state() {
    let dir = std::env::temp_dir().join(format!("essencia-app-gguf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create gguf probe temp dir");
    let llm_path = dir.join("model.gguf");
    let mmproj_path = dir.join("mmproj.gguf");
    std::fs::write(&llm_path, synthetic_gguf_header(&["token_embd.weight"]))
        .expect("write text gguf fixture");
    std::fs::write(&mmproj_path, synthetic_gguf_header(&["v.conv.weight"]))
        .expect("write vision gguf fixture");

    let mut state = boot();
    assert_eq!(state.managed_ai.custom_llm_gguf_kind, None);
    assert_eq!(state.managed_ai.custom_mmproj_gguf_kind, None);
    let llm = llm_path.to_string_lossy().into_owned();
    let mmproj = mmproj_path.to_string_lossy().into_owned();
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
            ManagedAiConfigData {
                custom_llm_model: Some(llm.clone()),
                custom_mmproj_model: Some(mmproj.clone()),
                ..ManagedAiConfigData::default()
            },
        ))),
    );
    assert_eq!(
        state.managed_ai.custom_llm_gguf_kind,
        Some(GgufKindData::Text)
    );
    assert_eq!(
        state.managed_ai.custom_mmproj_gguf_kind,
        Some(GgufKindData::Vision)
    );

    // A missing configured file probes Unknown; clearing the path
    // clears the verdict entirely.
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
            ManagedAiConfigData {
                custom_llm_model: Some(dir.join("gone.gguf").to_string_lossy().into_owned()),
                custom_mmproj_model: None,
                ..ManagedAiConfigData::default()
            },
        ))),
    );
    assert_eq!(
        state.managed_ai.custom_llm_gguf_kind,
        Some(GgufKindData::Unknown)
    );
    assert_eq!(state.managed_ai.custom_mmproj_gguf_kind, None);

    let _ = (llm, mmproj);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn managed_custom_path_draft_buffers_spaces_without_persisting_or_probing() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
            ManagedAiConfigData {
                preset: ModelPreset::Custom,
                ..ManagedAiConfigData::default()
            },
        ))),
    );
    // Per-keystroke typing of a path containing spaces: every edit only
    // buffers raw text — zero SQLite saves, zero engine mirrors, zero
    // disk probes while typing.
    let typed = "/home/user/My Models/model.gguf";
    let mut partial = String::new();
    for ch in typed.chars() {
        partial.push(ch);
        let effects = update_with_effects(
            &mut state,
            AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
                field: AiCustomPathField::CustomLlmModel,
                value: partial.clone(),
            }),
        );
        assert!(effects.is_empty(), "keystroke must not persist or probe");
    }
    assert_eq!(
        state
            .managed_ai
            .ai_path_drafts
            .get(&AiCustomPathField::CustomLlmModel)
            .map(String::as_str),
        Some(typed)
    );
    assert_eq!(state.managed_ai.config.custom_llm_model, None);
    assert_eq!(state.managed_ai.custom_llm_gguf_kind, None);

    // Leading/trailing spaces are buffered verbatim too — no mid-edit
    // trim blocks typing or erases in-progress text.
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
            field: AiCustomPathField::CustomLlamaBin,
            value: " /opt/oe bin/llama-server  ".to_owned(),
        }),
    );
    assert_eq!(
        state
            .managed_ai
            .ai_path_drafts
            .get(&AiCustomPathField::CustomLlamaBin)
            .map(String::as_str),
        Some(" /opt/oe bin/llama-server  ")
    );
}

#[test]
fn managed_custom_path_draft_applies_trims_persists_and_probes_on_submit() {
    let dir = std::env::temp_dir().join(format!("essencia-app-draft-{}", std::process::id()));
    let spaced = dir.join("My Models");
    std::fs::create_dir_all(&spaced).expect("create spaced temp dir");
    let model = spaced.join("model.gguf");
    std::fs::write(&model, synthetic_gguf_header(&["token_embd.weight"]))
        .expect("write text gguf fixture");
    let path = model.to_string_lossy().into_owned();

    let mut state = boot();
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
            ManagedAiConfigData {
                preset: ModelPreset::Custom,
                ..ManagedAiConfigData::default()
            },
        ))),
    );
    let draft = format!("  {path}  ");
    let effects = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
            field: AiCustomPathField::CustomLlmModel,
            value: draft,
        }),
    );
    assert!(effects.is_empty());
    assert_eq!(state.managed_ai.custom_llm_gguf_kind, None);

    // Enter/Apply on the field: trim, persist, and probe in one pass.
    let effects = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftApplied(
            AiCustomPathField::CustomLlmModel,
        )),
    );
    assert_eq!(
        state.managed_ai.config.custom_llm_model.as_deref(),
        Some(path.as_str())
    );
    assert_eq!(
        state.managed_ai.custom_llm_gguf_kind,
        Some(GgufKindData::Text)
    );
    assert!(
        !state
            .managed_ai
            .ai_path_drafts
            .contains_key(&AiCustomPathField::CustomLlmModel)
    );
    assert!(effects.iter().any(|effect| matches!(
        effect,
        AppEffect::Ai(AiEffect::StoreSaveManagedAiConfig { .. })
    )));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, AppEffect::Ai(AiEffect::AiSetKeepWarm { .. })))
    );

    // An all-whitespace draft clears the field and its badge on apply.
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
            field: AiCustomPathField::CustomLlmModel,
            value: "   ".to_owned(),
        }),
    );
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftApplied(
            AiCustomPathField::CustomLlmModel,
        )),
    );
    assert_eq!(state.managed_ai.config.custom_llm_model, None);
    assert_eq!(state.managed_ai.custom_llm_gguf_kind, None);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn managed_custom_path_drafts_apply_all_persists_once_and_clears_drafts() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
            ManagedAiConfigData {
                preset: ModelPreset::Custom,
                custom_llm_model: Some("/keep/old.gguf".to_owned()),
                ..ManagedAiConfigData::default()
            },
        ))),
    );
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
            field: AiCustomPathField::CustomLlmModel,
            value: "/home/user/My Models/new model.gguf ".to_owned(),
        }),
    );
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
            field: AiCustomPathField::CustomWhisperModel,
            value: " /home/user/My Models/whisper.bin".to_owned(),
        }),
    );
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
            field: AiCustomPathField::CustomLlamaBin,
            value: "/opt/oe bin/llama-server".to_owned(),
        }),
    );
    let effects = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftsApplied),
    );
    assert_eq!(
        state.managed_ai.config.custom_llm_model.as_deref(),
        Some("/home/user/My Models/new model.gguf")
    );
    assert_eq!(
        state.managed_ai.config.custom_whisper_model.as_deref(),
        Some("/home/user/My Models/whisper.bin")
    );
    assert_eq!(
        state.managed_ai.config.custom_llama_bin.as_deref(),
        Some("/opt/oe bin/llama-server")
    );
    assert!(state.managed_ai.ai_path_drafts.is_empty());
    assert_eq!(
        effects
            .iter()
            .filter(|effect| matches!(
                effect,
                AppEffect::Ai(AiEffect::StoreSaveManagedAiConfig { .. })
            ))
            .count(),
        1,
        "Apply commits exactly one persistence save for all drafts"
    );
}

#[test]
fn managed_external_config_change_drops_pending_custom_path_drafts() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
            field: AiCustomPathField::CustomWhisperBin,
            value: "/typed/partial path".to_owned(),
        }),
    );
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
            ManagedAiConfigData {
                keep_warm: true,
                ..ManagedAiConfigData::default()
            },
        ))),
    );
    assert!(state.managed_ai.ai_path_drafts.is_empty());
    assert_eq!(state.managed_ai.config.custom_whisper_bin, None);
}

#[test]
fn external_whisper_cli_path_draft_buffers_spaces_and_persists_on_apply() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
            ManagedAiConfigData {
                mode: crate::services::AiRuntimeMode::External,
                ..ManagedAiConfigData::default()
            },
        ))),
    );
    let managed_before = state.managed_ai.config.clone();

    // Per-keystroke typing of a spaced path (trailing spaces included):
    // the draft is buffered verbatim with zero effects — no trim, no
    // `AiConfigChanged`, no SQLite save, and the managed config is
    // untouched.
    let typed = " /opt/oe bin/whisper cli  ";
    let mut partial = String::new();
    for ch in typed.chars() {
        partial.push(ch);
        let effects = update_with_effects(
            &mut state,
            AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
                field: AiCustomPathField::ExternalWhisperCli,
                value: partial.clone(),
            }),
        );
        assert!(effects.is_empty(), "keystroke must not persist or trim");
    }
    assert_eq!(
        state
            .managed_ai
            .ai_path_drafts
            .get(&AiCustomPathField::ExternalWhisperCli)
            .map(String::as_str),
        Some(typed)
    );
    assert_eq!(state.managed_ai.ai_config.whisper_cli_path, None);
    assert_eq!(state.managed_ai.config, managed_before);

    // Enter-submit on the field: trim into `state.ai_config` and save the
    // external configuration only — no managed save, no keep-warm mirror.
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
    assert_eq!(
        effects.len(),
        1,
        "the external path applies exactly one save, no managed effects"
    );
    assert!(matches!(
        effects[0],
        AppEffect::Ai(AiEffect::StoreSaveAiConfig { .. })
    ));

    // An all-whitespace draft clears the field on Apply.
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
            field: AiCustomPathField::ExternalWhisperCli,
            value: "   ".to_owned(),
        }),
    );
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftsApplied),
    );
    assert_eq!(state.managed_ai.ai_config.whisper_cli_path, None);
    assert!(state.managed_ai.ai_path_drafts.is_empty());
}

#[test]
fn path_drafts_apply_all_saves_external_and_managed_configs_once_each() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
            field: AiCustomPathField::ExternalWhisperCli,
            value: "/opt/oe bin/whisper cli ".to_owned(),
        }),
    );
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftEdited {
            field: AiCustomPathField::CustomWhisperBin,
            value: " /opt/oe bin/whisper server".to_owned(),
        }),
    );
    let effects = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCustomPathDraftsApplied),
    );
    assert_eq!(
        state.managed_ai.ai_config.whisper_cli_path.as_deref(),
        Some("/opt/oe bin/whisper cli")
    );
    assert_eq!(
        state.managed_ai.config.custom_whisper_bin.as_deref(),
        Some("/opt/oe bin/whisper server")
    );
    assert_eq!(
        effects
            .iter()
            .filter(|effect| matches!(effect, AppEffect::Ai(AiEffect::StoreSaveAiConfig { .. })))
            .count(),
        1,
        "one external save for the whisper-cli draft"
    );
    assert_eq!(
        effects
            .iter()
            .filter(|effect| matches!(
                effect,
                AppEffect::Ai(AiEffect::StoreSaveManagedAiConfig { .. })
            ))
            .count(),
        1,
        "one managed save for the custom binary draft"
    );
}

#[test]
fn ai_processed_updates_capture_and_persists_extracted_tasks() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
            "raw text".to_owned(),
        )),
    );
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
    );
    let capture_id = state.captures.last().unwrap().id.clone();
    let processed = AiProcessedCapture {
        capture_id: capture_id.clone(),
        title: "Buy coffee".to_owned(),
        summary: "Buy coffee tomorrow".to_owned(),
        body: "Buy coffee tomorrow".to_owned(),
        transcript: None,
        image_asset: None,
        ai_status: "completed".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: vec![AiExtractedTask {
            title: "Buy coffee".to_owned(),
            due_label: "tomorrow".to_owned(),
            due_at: None,
            status: TaskStatus::Upcoming,
        }],
        tags: Vec::new(),
        tape_segments: Vec::new(),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(processed))),
    );
    let capture = state
        .captures
        .iter()
        .find(|c| c.id == capture_id)
        .expect("processed capture");
    assert_eq!(capture.title, "Buy coffee");
    assert_eq!(capture.ai_status, "completed");
    let task = state
        .tasks
        .iter()
        .find(|t| t.capture_id.as_deref() == Some(capture_id.as_str()))
        .expect("extracted task");
    assert_eq!(task.title, "Buy coffee");
    assert_eq!(task.due_label, "tomorrow");
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Capture(CaptureEffect::StoreSaveAiResult { capture, tasks, .. })
            if capture.id == capture_id && tasks.len() == 1
    )));
}

#[test]
fn ai_processed_tape_tags_land_on_the_capture_with_tape_leading() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
            "[00:41] tape note".to_owned(),
        )),
    );
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
    );
    let capture_id = state.captures.last().unwrap().id.clone();
    let processed = AiProcessedCapture {
        capture_id: capture_id.clone(),
        title: "Tape note".to_owned(),
        summary: "Tape note.".to_owned(),
        body: "[00:41] tape note".to_owned(),
        transcript: None,
        image_asset: None,
        ai_status: "completed".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: Vec::new(),
        // Tape Mode slice 1: the canonical tag leads; the legacy spelling
        // never rides along.
        tags: vec!["tape".to_owned(), "roadmap".to_owned()],
        tape_segments: Vec::new(),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(processed))),
    );
    let capture = state
        .captures
        .iter()
        .find(|c| c.id == capture_id)
        .expect("processed capture");
    assert_eq!(
        capture.tags,
        vec!["tape".to_owned(), "roadmap".to_owned()],
        "the canonical tape tag survives into the capture"
    );
    assert_eq!(
        capture.body, "[00:41] tape note",
        "markers stay in the body"
    );
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Capture(CaptureEffect::StoreSaveAiResult { .. })
    )));
}

#[test]
fn tape_fallback_raises_a_calm_toast_and_completed_stays_quiet() {
    // 1. A tape-tagged fallback pass raises the calm Tape fallback toast.
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
            "tape note".to_owned(),
        )),
    );
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
    );
    let capture_id = state.captures.last().unwrap().id.clone();
    state.captures.last_mut().unwrap().tags = vec!["tape".to_owned()];
    let processed = AiProcessedCapture {
        capture_id: capture_id.clone(),
        title: "Tape note".to_owned(),
        summary: "Tape note.".to_owned(),
        body: "tape note".to_owned(),
        transcript: Some("the spoken words".to_owned()),
        image_asset: None,
        ai_status: "fallback".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: Vec::new(),
        tags: Vec::new(),
        tape_segments: Vec::new(),
    };
    update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(processed))),
    );
    let toast = state.toast.as_ref().expect("the fallback toast pins");
    assert_eq!(
        toast.text,
        "Local Tape processing fell back — kept transcript and markers."
    );

    // 2. An untagged capture with a long (> 2400-char) transcript also toasts.
    let mut long_state = boot();
    update(
        &mut long_state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut long_state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
            "long voice note".to_owned(),
        )),
    );
    update_with_effects(
        &mut long_state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
    );
    let long_id = long_state.captures.last().unwrap().id.clone();
    let long_processed = AiProcessedCapture {
        capture_id: long_id,
        title: "Long voice note".to_owned(),
        summary: "Long voice note.".to_owned(),
        body: "long voice note".to_owned(),
        transcript: Some("word ".repeat(500)),
        image_asset: None,
        ai_status: "fallback".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: Vec::new(),
        tags: Vec::new(),
        tape_segments: Vec::new(),
    };
    update_with_effects(
        &mut long_state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(long_processed))),
    );
    let long_toast = long_state
        .toast
        .as_ref()
        .expect("long untagged transcript fallback toasts");
    assert_eq!(
        long_toast.text,
        "Local Tape processing fell back — kept transcript and markers."
    );

    // 3. A short untagged Quick Capture voice memo stays quiet on fallback.
    let mut short_state = boot();
    update(
        &mut short_state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut short_state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
            "quick memo".to_owned(),
        )),
    );
    update_with_effects(
        &mut short_state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
    );
    let short_id = short_state.captures.last().unwrap().id.clone();
    let short_processed = AiProcessedCapture {
        capture_id: short_id,
        title: "Quick memo".to_owned(),
        summary: "Quick memo.".to_owned(),
        body: "quick memo".to_owned(),
        transcript: Some("A short forty-character voice memo here.".to_owned()),
        image_asset: None,
        ai_status: "fallback".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: Vec::new(),
        tags: Vec::new(),
        tape_segments: Vec::new(),
    };
    update_with_effects(
        &mut short_state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(short_processed))),
    );
    assert!(
        short_state.toast.is_none(),
        "a short non-tape voice capture stays quiet on fallback"
    );

    // 4. A completed pass never toasts, even with a tape tag and transcript.
    let mut clean = boot();
    update(
        &mut clean,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut clean,
        AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged("note".to_owned())),
    );
    update_with_effects(
        &mut clean,
        AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
    );
    let clean_id = clean.captures.last().unwrap().id.clone();
    let processed = AiProcessedCapture {
        capture_id: clean_id,
        title: "Note".to_owned(),
        summary: "Note.".to_owned(),
        body: "note".to_owned(),
        transcript: Some("the spoken words".to_owned()),
        image_asset: None,
        ai_status: "completed".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: Vec::new(),
        tags: vec!["tape".to_owned()],
        tape_segments: Vec::new(),
    };
    update_with_effects(
        &mut clean,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(processed))),
    );
    assert!(clean.toast.is_none(), "a completed pass stays quiet");
}

#[test]
fn silent_tape_fallback_toasts_the_honest_no_speech_notice() {
    // A tape fallback with no transcript must never claim "kept transcript
    // and markers" (mobile parity): the no-speech label pins the recording
    // notice, and any other transcript-less fallback pins the
    // audio-and-markers notice.
    // 1. No transcript + the no-speech label → the recording notice.
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
            "silent tape".to_owned(),
        )),
    );
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
    );
    let capture_id = state.captures.last().unwrap().id.clone();
    state.captures.last_mut().unwrap().tags = vec!["tape".to_owned()];
    let processed = AiProcessedCapture {
        capture_id,
        title: crate::services::ai::VOICE_NO_SPEECH_LABEL.to_owned(),
        summary: crate::services::ai::VOICE_NO_SPEECH_LABEL.to_owned(),
        body: String::new(),
        transcript: None,
        image_asset: None,
        ai_status: "fallback".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: Vec::new(),
        tags: Vec::new(),
        tape_segments: Vec::new(),
    };
    update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(processed))),
    );
    let toast = state
        .toast
        .as_ref()
        .expect("the silent-tape no-speech toast pins");
    assert_eq!(toast.text, "No speech detected in this recording.");

    // 2. No transcript and no no-speech label (e.g. whisper unavailable,
    //    markers-only tape) → the audio-and-markers notice.
    let mut other_state = boot();
    update(
        &mut other_state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut other_state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
            "marker tape".to_owned(),
        )),
    );
    update_with_effects(
        &mut other_state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
    );
    let other_id = other_state.captures.last().unwrap().id.clone();
    other_state.captures.last_mut().unwrap().tags = vec!["tape".to_owned()];
    let other_processed = AiProcessedCapture {
        capture_id: other_id,
        title: "Tape".to_owned(),
        summary: "Tape".to_owned(),
        body: "[00:14]\n[00:39]".to_owned(),
        transcript: None,
        image_asset: None,
        ai_status: "fallback".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: Vec::new(),
        tags: Vec::new(),
        tape_segments: Vec::new(),
    };
    update_with_effects(
        &mut other_state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(other_processed))),
    );
    let other_toast = other_state
        .toast
        .as_ref()
        .expect("the transcript-less tape fallback toast pins");
    assert_eq!(
        other_toast.text,
        "No speech detected or transcription unavailable — kept audio and markers."
    );
}

#[test]
fn ai_config_change_persists_through_store_effect() {
    let mut state = boot();
    let config = AiConfigData {
        llm_base_url: "http://127.0.0.1:9999/v1".to_owned(),
        llm_model: "gemma-4-e2b-it".to_owned(),
        llm_api_key: String::new(),
        whisper_base_url: "http://127.0.0.1:18178/v1".to_owned(),
        whisper_model: "whisper-large-v3-turbo".to_owned(),
        whisper_cli_path: Some("/usr/local/bin/whisper-cli".to_owned()),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiConfigChanged(config.clone())),
    );
    assert_eq!(state.managed_ai.ai_config, config);
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Ai(AiEffect::StoreSaveAiConfig { .. })]
    ));
}

#[test]
fn package_download_request_forwards_custom_engine_bins() {
    let mut state = boot();
    state.managed_ai.config.custom_llama_bin = Some("/opt/oe-bin/llama-server".to_owned());
    state.managed_ai.config.custom_whisper_bin = Some("/opt/oe-bin/whisper-cli".to_owned());
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiDownloadPresetRequested(
            crate::services::ModelPreset::Balanced,
        )),
    );
    assert!(state.managed_ai.ai_download_active.is_some());
    assert!(state.managed_ai.ai_managed_error.is_none());
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Ai(AiEffect::AiDownloadPreset{
            preset: crate::services::ModelPreset::Balanced,
            custom_llama_bin: Some(llama_path),
            custom_whisper_bin: Some(path),
        })] if llama_path == "/opt/oe-bin/llama-server" && path == "/opt/oe-bin/whisper-cli"
    ));
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiDownloadCompleted(Ok(()))),
    );
    assert_eq!(state.managed_ai.ai_download_active, None);
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Ai(AiEffect::AiRefreshManagedStatus { .. })]
    ));
}

#[test]
fn package_download_failure_surfaces_actionable_error() {
    let mut state = boot();
    update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiDownloadPresetRequested(
            crate::services::ModelPreset::Lite,
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiDownloadCompleted(Err(
            "cmake is not installed".to_owned(),
        ))),
    );
    assert_eq!(state.managed_ai.ai_download_active, None);
    assert_eq!(
        state.managed_ai.ai_managed_error.as_deref(),
        Some("cmake is not installed")
    );
    assert!(fx.is_empty());
}

#[test]
fn managed_runtime_defaults_to_managed_balanced_auto() {
    let state = boot();
    assert_eq!(state.managed_ai.config, ManagedAiConfigData::default());
    assert_eq!(
        state.managed_ai.config.mode,
        crate::services::AiRuntimeMode::Managed
    );
    assert_eq!(
        state.managed_ai.config.preset,
        crate::services::ModelPreset::Balanced
    );
    assert_eq!(
        state.managed_ai.config.compute_target,
        crate::services::ComputeTarget::Auto
    );
    assert!(!state.managed_ai.config.keep_warm);
    assert_eq!(state.managed_ai.managed_ai_status, None);
    assert_eq!(state.managed_ai.ai_download_active, None);
    assert_eq!(state.managed_ai.ai_managed_error, None);
}

#[test]
fn managed_config_change_persists_through_store_effect() {
    let mut state = boot();
    let config = ManagedAiConfigData {
        mode: crate::services::AiRuntimeMode::External,
        preset: crate::services::ModelPreset::Quality,
        keep_warm: true,
        custom_llama_bin: Some("/opt/llama-server".to_owned()),
        custom_whisper_model: Some("/home/user/models/whisper.ggml.bin".to_owned()),
        ..ManagedAiConfigData::default()
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(config.clone()))),
    );
    assert_eq!(state.managed_ai.config, config);
    assert_eq!(
        crate::services::ManagedAiConfig::from(&state.managed_ai.config)
            .custom_whisper_model
            .as_deref(),
        Some("/home/user/models/whisper.ggml.bin"),
        "custom STT path reaches the supervisor config"
    );
    assert!(matches!(
        fx.as_slice(),
        [
            AppEffect::Ai(AiEffect::StoreSaveManagedAiConfig { .. }),
            AppEffect::Ai(AiEffect::AiSetKeepWarm { .. })
        ]
    ));
}

#[test]
fn managed_keep_warm_toggle_reaches_the_live_supervisor_without_a_capture() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(
            ManagedAiConfigData {
                keep_warm: true,
                ..ManagedAiConfigData::default()
            },
        ))),
    );
    assert!(state.managed_ai.config.keep_warm);
    assert!(
        fx.iter().any(|effect| matches!(
            effect,
            AppEffect::Ai(AiEffect::AiSetKeepWarm { enabled: true })
        )),
        "the Settings keep_warm toggle must mirror into the supervisor immediately, \
         so a ticking idle watcher stops before the next capture"
    );
}

#[test]
fn managed_download_cancel_and_completion_lifecycle() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiDownloadPresetRequested(
            crate::services::ModelPreset::Lite,
        )),
    );
    assert_eq!(
        state
            .managed_ai
            .ai_download_active
            .as_ref()
            .map(|(label, _)| label.as_str()),
        Some("Lite")
    );
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Ai(AiEffect::AiDownloadPreset { .. })]
    ));
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCancelDownloadRequested),
    );
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Ai(AiEffect::AiCancelDownload)]
    ));
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiDownloadCompleted(Ok(()))),
    );
    assert_eq!(state.managed_ai.ai_download_active, None);
    assert_eq!(state.managed_ai.ai_managed_error, None);
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Ai(AiEffect::AiRefreshManagedStatus { .. })]
    ));
    update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiDownloadCompleted(Err(
            "download cancelled".to_owned()
        ))),
    );
    assert_eq!(state.managed_ai.ai_download_active, None);
    assert_eq!(
        state.managed_ai.ai_managed_error.as_deref(),
        Some("download cancelled")
    );
}

#[test]
fn ai_advanced_card_toggle_starts_collapsed_and_is_view_only() {
    let mut state = boot();
    // Mobile parity: the Engine configuration card leads collapsed.
    assert!(!state.managed_ai.ai_advanced_expanded);
    let config = state.managed_ai.config.clone();

    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::ToggleAiAdvancedExpanded),
    );
    assert!(fx.is_empty(), "disclosing the card must dispatch nothing");
    assert!(state.managed_ai.ai_advanced_expanded);
    assert_eq!(state.managed_ai.config, config, "no config write on toggle");

    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::ToggleAiAdvancedExpanded),
    );
    assert!(fx.is_empty());
    assert!(!state.managed_ai.ai_advanced_expanded);
}

#[test]
fn local_ai_sections_toggle_independently_and_preset_change_collapses_text_picker() {
    let mut state = boot();
    assert!(!state.managed_ai.text_picker_expanded);
    assert!(!state.managed_ai.speech_picker_expanded);
    assert!(!state.managed_ai.ai_advanced_expanded);
    assert!(!state.managed_ai.manage_files_expanded);

    // Toggling each section flips only itself and emits no effects.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
            LocalModelsSection::TextPicker,
        )),
    );
    assert!(fx.is_empty());
    assert!(state.managed_ai.text_picker_expanded);
    assert!(!state.managed_ai.speech_picker_expanded);
    assert!(!state.managed_ai.ai_advanced_expanded);
    assert!(!state.managed_ai.manage_files_expanded);

    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
            LocalModelsSection::SpeechPicker,
        )),
    );
    assert!(fx.is_empty());
    assert!(state.managed_ai.text_picker_expanded);
    assert!(state.managed_ai.speech_picker_expanded);
    assert!(!state.managed_ai.ai_advanced_expanded);
    assert!(!state.managed_ai.manage_files_expanded);

    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
            LocalModelsSection::DiagnosticsDetails,
        )),
    );
    assert!(fx.is_empty());
    assert!(state.managed_ai.text_picker_expanded);
    assert!(state.managed_ai.speech_picker_expanded);
    assert!(state.managed_ai.ai_advanced_expanded);
    assert!(!state.managed_ai.manage_files_expanded);

    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::ToggleLocalModelsSection(
            LocalModelsSection::ManageFiles,
        )),
    );
    assert!(fx.is_empty());
    assert!(state.managed_ai.text_picker_expanded);
    assert!(state.managed_ai.speech_picker_expanded);
    assert!(state.managed_ai.ai_advanced_expanded);
    assert!(state.managed_ai.manage_files_expanded);

    // Updating managed config without changing preset keeps text picker open.
    let mut same_preset = state.managed_ai.config.clone();
    same_preset.keep_warm = !same_preset.keep_warm;
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(same_preset))),
    );
    assert!(state.managed_ai.text_picker_expanded);

    // Changing preset collapses both text and speech pickers.
    let mut next_preset = state.managed_ai.config.clone();
    next_preset.preset = if next_preset.preset == ModelPreset::Custom {
        ModelPreset::Balanced
    } else {
        ModelPreset::Custom
    };
    update(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedConfigChanged(Box::new(next_preset))),
    );
    assert!(!state.managed_ai.text_picker_expanded);
    assert!(!state.managed_ai.speech_picker_expanded);
    assert!(state.managed_ai.ai_advanced_expanded);
    assert!(state.managed_ai.manage_files_expanded);
}

#[test]
fn custom_model_file_picker_routes_to_media_and_commits_selection() {
    let mut state = boot();
    let pick_effect = AppEffect::Ai(AiEffect::PickCustomModelFile {
        field: AiCustomPathField::CustomWhisperModel,
    });
    assert!(pick_effect.is_media());
    assert!(!pick_effect.is_store());
    assert!(!pick_effect.is_ai());

    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::BrowseCustomModelFileRequested(
            AiCustomPathField::CustomWhisperModel,
        )),
    );
    assert_eq!(
        state.managed_ai.browsing_custom_path,
        Some(AiCustomPathField::CustomWhisperModel)
    );
    assert_eq!(fx, vec![pick_effect]);

    // Second request while busy is a no-op.
    assert!(
        update_with_effects(
            &mut state,
            AppMessage::Ai(AiMessage::BrowseCustomModelFileRequested(
                AiCustomPathField::CustomLlmModel,
            )),
        )
        .is_empty()
    );

    // Selecting a file clears busy flag, commits path, and persists config.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::BrowseCustomModelFileFinished {
            field: AiCustomPathField::CustomWhisperModel,
            result: Ok(Some("/tmp/ggml-base.bin".to_owned())),
        }),
    );
    assert_eq!(state.managed_ai.browsing_custom_path, None);
    assert_eq!(
        state.managed_ai.config.custom_whisper_model.as_deref(),
        Some("/tmp/ggml-base.bin")
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Ai(AiEffect::StoreSaveManagedAiConfig { .. })
    )));
}

#[test]
fn managed_start_stop_and_delete_emit_ai_effects() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiStartManagedRequested),
    );
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Ai(AiEffect::AiStartManaged { .. })]
    ));
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiStopManagedRequested),
    );
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Ai(AiEffect::AiStopManaged { .. })]
    ));
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiDeletePresetRequested(
            crate::services::ModelPreset::Lite,
        )),
    );
    assert!(fx.is_empty(), "delete request only arms confirmation");
    assert_eq!(
        state.managed_ai.pending_delete_preset,
        Some(crate::services::ModelPreset::Lite)
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiDeletePresetCancelled),
    );
    assert!(fx.is_empty());
    assert_eq!(state.managed_ai.pending_delete_preset, None);
    assert_eq!(state.managed_ai.ai_download_active, None);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiDeletePresetConfirmed(
            crate::services::ModelPreset::Lite,
        )),
    );
    assert!(fx.is_empty(), "confirm without request is inert");

    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiDeletePresetRequested(
            crate::services::ModelPreset::Lite,
        )),
    );
    assert!(fx.is_empty());
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiDeletePresetConfirmed(
            crate::services::ModelPreset::Lite,
        )),
    );
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Ai(AiEffect::AiDeletePreset { .. })]
    ));
    assert_eq!(state.managed_ai.pending_delete_preset, None);
    assert_eq!(
        state
            .managed_ai
            .ai_download_active
            .as_ref()
            .map(|(label, _)| label.as_str()),
        Some("Deleting Lite")
    );
    update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiManagedStatusLoaded(Box::new(
            ManagedAiStatusData::from(crate::services::ManagedAiSnapshot {
                total_ram_mb: 16_000,
                available_ram_mb: 9_000,
                gpu_summary: "no GPU detected".to_owned(),
                free_vram_mb: 0,
                tier_label: "Constrained".to_owned(),
                suggested_preset_id: "balanced".to_owned(),
                recommendation_reason: "no usable GPU VRAM".to_owned(),
                llama_bin_found: false,
                whisper_bin_found: false,
                llm_state: crate::services::EngineRunState::Idle,
                whisper_state: crate::services::EngineRunState::Idle,
                presets: Vec::new(),
                custom_ready: false,
                diarization_models_installed: false,
                diarization_builtin_installed: false,
            }),
        ))),
    );
    assert_eq!(
        state
            .managed_ai
            .managed_ai_status
            .as_ref()
            .map(|s| s.snapshot.tier_label.as_str()),
        Some("Constrained")
    );
}

#[test]
fn ai_health_check_request_is_single_flight_and_clears_on_reply() {
    let mut state = boot();
    assert!(!state.managed_ai.ai_health_checking);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCheckHealthRequested),
    );
    assert!(state.managed_ai.ai_health_checking);
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Ai(AiEffect::AiCheckHealth { .. })]
    ));
    // Second request while in flight is ignored.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCheckHealthRequested),
    );
    assert!(fx.is_empty());
    update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiHealthChecked(Ok(Box::new(AiHealthData {
            llm_ok: true,
            llm_detail: "reachable".to_owned(),
            whisper_ok: false,
            whisper_detail: "connection refused".to_owned(),
        })))),
    );
    assert!(!state.managed_ai.ai_health_checking);
    let health = state
        .managed_ai
        .ai_health
        .as_ref()
        .expect("health recorded");
    assert!(health.llm_ok);
    assert!(!health.whisper_ok);
}

#[test]
fn effect_predicates_route_media_and_ai_effects() {
    assert!(
        AppEffect::Capture(CaptureEffect::MediaCaptureScreen {
            seq: 1,
            stem: "s".into()
        })
        .is_media()
    );
    assert!(AppEffect::Capture(CaptureEffect::MediaStopVoice { discard: false }).is_media());
    assert!(
        AppEffect::Ai(AiEffect::AiProcessCapture {
            capture_id: "c".into(),
            text: String::new(),
            image_path: None,
            audio_path: None,
            config: Box::new(AiConfigData::default()),
            managed: Box::new(ManagedAiConfigData::default()),
            is_meeting: false,
            existing_transcript: None,
            tape_kind_default: TapeKindPreference::Auto,
            tape_diarization_enabled: false,
        })
        .is_ai()
    );
    assert!(
        AppEffect::Ai(AiEffect::AiRefreshManagedStatus {
            config: Box::new(ManagedAiConfigData::default())
        })
        .is_ai()
    );
    assert!(AppEffect::Ai(AiEffect::AiCancelDownload).is_ai());
    assert!(
        AppEffect::Ai(AiEffect::AiStartManaged {
            managed: Box::new(ManagedAiConfigData::default()),
            base: Box::new(AiConfigData::default()),
        })
        .is_ai()
    );
    assert!(
        AppEffect::Ai(AiEffect::StoreSaveManagedAiConfig {
            config: Box::new(ManagedAiConfigData::default())
        })
        .is_store()
    );
    assert!(
        AppEffect::Ai(AiEffect::AiCheckHealth {
            config: Box::new(AiConfigData::default())
        })
        .is_ai()
    );
    assert!(AppEffect::StoreClearWorkspace.is_store());
}

#[test]
fn ai_capture_tags_propagate_and_auto_related_linking_ranks_top_three() {
    let mut state = boot();
    // Deterministic fixture: one double-tag candidate, two single-tag
    // candidates (id tie-broken into the top-3 slots), a third single-tag
    // candidate beyond the cap, an untagged distractor, and the target.
    let mut zeta = capture("cap-zeta", "Zeta");
    zeta.tags = vec!["design".to_owned(), "meeting".to_owned()];
    let mut alpha = capture("cap-alpha", "Alpha");
    alpha.tags = vec!["meeting".to_owned()];
    let mut beta = capture("cap-beta", "Beta");
    beta.tags = vec!["design".to_owned()];
    let mut gamma = capture("cap-gamma", "Gamma");
    gamma.tags = vec!["meeting".to_owned()];
    let untagged = capture("cap-delta", "Delta");
    let mut target = capture("cap-target", "Target");
    target.tags = vec!["stale".to_owned()];
    target.related_ids = vec!["0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned()];
    for candidate in [zeta, alpha, beta, gamma, untagged, target.clone()] {
        state.captures.push(candidate);
    }
    let processed = AiProcessedCapture {
        capture_id: "cap-target".to_owned(),
        title: "Design sync recap".to_owned(),
        summary: "Recap of the design sync.".to_owned(),
        body: "Recap of the design sync.".to_owned(),
        transcript: None,
        image_asset: None,
        ai_status: "completed".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: Vec::new(),
        tags: vec!["design".to_owned(), "meeting".to_owned()],
        tape_segments: Vec::new(),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(processed))),
    );
    let target = state
        .captures
        .iter()
        .find(|c| c.id == "cap-target")
        .expect("target capture");
    assert_eq!(target.tags, vec!["design".to_owned(), "meeting".to_owned()]);
    // Ranking: cap-zeta (2 shared tags) first, then cap-alpha < cap-beta
    // by id; cap-gamma falls out of the cap, cap-delta never shares a tag,
    // and the pre-existing relation survives the merge.
    assert_eq!(
        target.related_ids,
        vec![
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            "cap-zeta".to_owned(),
            "cap-alpha".to_owned(),
            "cap-beta".to_owned(),
        ]
    );
    // The store update carries tags + merged relations so capture_tags
    // and capture_relations persist exactly what the core decided.
    assert!(
        matches!(&fx[0], AppEffect::Capture(CaptureEffect::StoreSaveAiResult{ capture, .. })
            if capture.tags == target.tags && capture.related_ids == target.related_ids)
    );
}

#[test]
fn ai_capture_fallback_tags_keep_existing_tags_and_add_no_links() {
    let mut state = boot();
    let mut keeper = capture("cap-keeper", "Keeper");
    keeper.tags = vec!["design".to_owned()];
    state.captures.push(keeper);
    let mut target = capture("cap-target", "Target");
    target.tags = vec!["meeting".to_owned()];
    state.captures.push(target);
    let processed = AiProcessedCapture {
        capture_id: "cap-target".to_owned(),
        title: "T".to_owned(),
        summary: "s".to_owned(),
        body: "b".to_owned(),
        transcript: None,
        image_asset: None,
        ai_status: "fallback".to_owned(),
        ai_discarded_image: true,
        extracted_tasks: Vec::new(),
        tags: Vec::new(),
        tape_segments: Vec::new(),
    };
    update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(processed))),
    );
    let target = state
        .captures
        .iter()
        .find(|c| c.id == "cap-target")
        .expect("target capture");
    assert_eq!(target.tags, vec!["meeting".to_owned()]);
    assert_eq!(target.related_ids, Vec::<String>::new());
}

#[test]
fn stop_ai_processing_resets_to_idle_and_cancels_the_job() {
    // The Stop gate: an actively processing capture flips straight back to
    // idle (persisted via the store save effect, which ticks the HLC and
    // seals the sync event) and the in-flight worker is cancelled.
    let mut state = boot();
    let mut processing = capture("cap-stop", "Stopping");
    processing.ai_status = AI_STATUS_PROCESSING.to_owned();
    state.captures.push(processing);

    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::StopAiProcessing("cap-stop".to_owned())),
    );

    let capture = state
        .captures
        .iter()
        .find(|c| c.id == "cap-stop")
        .expect("stopped capture");
    assert_eq!(capture.ai_status, AI_STATUS_IDLE);
    assert!(
        state.ai_cancelled_jobs.contains("cap-stop"),
        "the job is tracked as cancelled so late output is discarded"
    );
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Capture(CaptureEffect::StoreSaveCapture { capture })
            if capture.id == "cap-stop" && capture.ai_status == AI_STATUS_IDLE
    )));
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Ai(AiEffect::AiCancelProcessing { capture_id }) if capture_id == "cap-stop"
    )));

    // Stopping an idle capture is inert (no phantom job, no extra write).
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::StopAiProcessing("cap-stop".to_owned())),
    );
    assert!(fx.is_empty(), "stopping a non-processing capture is inert");
}

#[test]
fn process_capture_requested_requeues_idle_captures_and_guards_the_rest() {
    let mut state = boot();
    state.captures.push(capture("cap-run", "Running"));

    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ProcessCaptureRequested(
            "cap-run".to_owned(),
        )),
    );

    let capture = state.captures.iter().find(|c| c.id == "cap-run").unwrap();
    assert_eq!(capture.ai_status, AI_STATUS_PROCESSING);
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Capture(CaptureEffect::StoreSaveCapture { capture })
            if capture.id == "cap-run" && capture.ai_status == AI_STATUS_PROCESSING
    )));
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Ai(AiEffect::AiProcessCapture { capture_id, .. }) if capture_id == "cap-run"
    )));

    // A second Process click while processing is inert (no double job).
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ProcessCaptureRequested(
            "cap-run".to_owned(),
        )),
    );
    assert!(fx.is_empty(), "re-processing an active job is inert");

    // Unknown captures are inert.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ProcessCaptureRequested(
            "cap-unknown".to_owned(),
        )),
    );
    assert!(fx.is_empty(), "unknown captures never queue AI work");
}

#[test]
fn reprocessing_a_tape_capture_forces_map_reduce_and_reuses_the_transcript() {
    // Tape contract: the `tape` tag forces `is_meeting`, the bare marker
    // body is the user text (the title is never stacked on top), and a
    // stored transcript rides the effect so Whisper never re-runs.
    let mut state = boot();
    let mut tape = capture("cap-tape", "Tape title");
    tape.tags = vec![crate::services::ai_tape::TAPE_TAG.to_owned()];
    tape.body = "[00:12] kickoff\n[01:05] wrap-up".to_owned();
    tape.transcript = Some("[00:12] kickoff transcript".to_owned());
    state.captures.push(tape);

    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ProcessCaptureRequested(
            "cap-tape".to_owned(),
        )),
    );
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Ai(AiEffect::AiProcessCapture {
            capture_id,
            text,
            is_meeting,
            existing_transcript,
            ..
        }) if capture_id == "cap-tape"
            && *is_meeting
            && text == "[00:12] kickoff\n[01:05] wrap-up"
            && existing_transcript.as_deref() == Some("[00:12] kickoff transcript")
    )));

    // A plain untagged capture keeps the title+body stacking rule.
    let mut plain = capture("cap-plain", "Groceries");
    plain.body = "milk".to_owned();
    state.captures.push(plain);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ProcessCaptureRequested(
            "cap-plain".to_owned(),
        )),
    );
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Ai(AiEffect::AiProcessCapture { text, is_meeting, .. })
            if text == "Groceries\nmilk" && !*is_meeting
    )));
}

#[test]
fn cancelled_ai_output_is_discarded_and_untracked() {
    // A stopped job's late pipeline output never touches state or the store.
    let mut state = boot();
    let mut target = capture("cap-late", "Late");
    target.ai_status = AI_STATUS_PROCESSING.to_owned();
    state.captures.push(target);
    state.ai_cancelled_jobs.insert("cap-late".to_owned());
    let processed = AiProcessedCapture {
        capture_id: "cap-late".to_owned(),
        title: "Discarded".to_owned(),
        summary: "Discarded".to_owned(),
        body: "Discarded".to_owned(),
        transcript: None,
        image_asset: None,
        ai_status: "completed".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: vec![AiExtractedTask {
            title: "Ghost task".to_owned(),
            due_label: "tomorrow".to_owned(),
            due_at: None,
            status: TaskStatus::Upcoming,
        }],
        tags: Vec::new(),
        tape_segments: Vec::new(),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(processed))),
    );
    assert!(fx.is_empty(), "cancelled output emits no store effects");
    let capture = state.captures.iter().find(|c| c.id == "cap-late").unwrap();
    assert_eq!(
        capture.title, "Late",
        "cancelled output never overwrites fields"
    );
    assert_eq!(capture.ai_status, AI_STATUS_PROCESSING);
    assert!(
        state.tasks.iter().all(|t| t.title != "Ghost task"),
        "cancelled output never creates tasks"
    );
    assert!(
        !state.ai_cancelled_jobs.contains("cap-late"),
        "the cancelled marker clears once the late output is consumed"
    );
}

#[test]
fn trashed_capture_never_overwrites_late_ai_output() {
    // Soft-trash guard: a capture carrying a trash stamp rejects the AI
    // write at the app layer (the store transaction re-checks atomically).
    let mut state = boot();
    let mut target = capture("cap-trashed", "Trashed");
    target.ai_status = AI_STATUS_PROCESSING.to_owned();
    target.deleted_at = Some("2026-12-27T10:00:00".to_owned());
    state.captures.push(target);
    let processed = AiProcessedCapture {
        capture_id: "cap-trashed".to_owned(),
        title: "Resurrected".to_owned(),
        summary: "Resurrected".to_owned(),
        body: "Resurrected".to_owned(),
        transcript: None,
        image_asset: None,
        ai_status: "completed".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: Vec::new(),
        tags: Vec::new(),
        tape_segments: Vec::new(),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(processed))),
    );
    assert!(fx.is_empty(), "trashed captures reject late AI output");
    let capture = state
        .captures
        .iter()
        .find(|c| c.id == "cap-trashed")
        .unwrap();
    assert_eq!(capture.title, "Trashed");
    assert_eq!(capture.ai_status, AI_STATUS_PROCESSING);
}

#[test]
fn synced_unprocessed_captures_are_never_auto_reprocessed() {
    // Mobile -> Desktop sync safety: a workspace reload (which is how synced
    // rows land) never queues AI work for idle/unprocessed captures.
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::WorkspaceLoaded(Ok(Box::new(sample_local_data()))),
    );
    assert!(
        !fx.iter()
            .any(|e| matches!(e, AppEffect::Ai(AiEffect::AiProcessCapture { .. }))),
        "loaded captures are never auto-reprocessed"
    );
    let capture = state.captures.iter().find(|c| c.id == "cap-db-1").unwrap();
    assert_eq!(capture.ai_status, crate::services::DEFAULT_AI_STATUS);
}

#[test]
fn reprocess_dedupes_tasks_preserves_completed_and_replaces_obsolete_open() {
    let mut state = boot();
    let mut target = capture("cap-dedupe", "Sync");
    target.ai_status = "completed".to_owned();
    state.captures.push(target);
    state.tasks.push(SpaceTask {
        id: "task-open-keep".to_owned(),
        title: "Send slides".to_owned(),
        due_label: "today".to_owned(),
        status: TaskStatus::Upcoming,
        capture_id: Some("cap-dedupe".to_owned()),
        priority: None,
        updated_at: None,
        due_at: None,
    });
    state.tasks.push(SpaceTask {
        id: "task-open-drop".to_owned(),
        title: "Old follow-up".to_owned(),
        due_label: "tomorrow".to_owned(),
        status: TaskStatus::Upcoming,
        capture_id: Some("cap-dedupe".to_owned()),
        priority: None,
        updated_at: None,
        due_at: None,
    });
    state.tasks.push(SpaceTask {
        id: "task-done-keep".to_owned(),
        title: "Book room".to_owned(),
        due_label: "today".to_owned(),
        status: TaskStatus::Completed,
        capture_id: Some("cap-dedupe".to_owned()),
        priority: None,
        updated_at: None,
        due_at: None,
    });

    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ProcessCaptureRequested(
            "cap-dedupe".to_owned(),
        )),
    );
    let processed = AiProcessedCapture {
        capture_id: "cap-dedupe".to_owned(),
        title: "Sync".to_owned(),
        summary: "Summary.".to_owned(),
        body: "Body".to_owned(),
        transcript: None,
        image_asset: None,
        ai_status: "completed".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: vec![
            AiExtractedTask {
                title: "  send slides ".to_owned(),
                due_label: "Friday".to_owned(),
                due_at: Some("2027-01-08T09:00:00".to_owned()),
                status: TaskStatus::Upcoming,
            },
            AiExtractedTask {
                title: "Send Slides".to_owned(),
                due_label: "duplicate".to_owned(),
                due_at: None,
                status: TaskStatus::Upcoming,
            },
            AiExtractedTask {
                title: "book room".to_owned(),
                due_label: "tomorrow".to_owned(),
                due_at: None,
                status: TaskStatus::Upcoming,
            },
            AiExtractedTask {
                title: "Draft notes".to_owned(),
                due_label: "Monday".to_owned(),
                due_at: None,
                status: TaskStatus::Upcoming,
            },
        ],
        tags: Vec::new(),
        tape_segments: Vec::new(),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(processed))),
    );

    let linked: Vec<&SpaceTask> = state
        .tasks
        .iter()
        .filter(|t| t.capture_id.as_deref() == Some("cap-dedupe"))
        .collect();
    assert_eq!(linked.len(), 3, "open updated + completed kept + 1 new");
    let kept_open = linked.iter().find(|t| t.id == "task-open-keep").unwrap();
    assert_eq!(kept_open.due_label, "Friday");
    assert!(
        linked
            .iter()
            .any(|t| t.id == "task-done-keep" && t.status == TaskStatus::Completed)
    );
    assert!(linked.iter().all(|t| t.id != "task-open-drop"));
    assert!(linked.iter().any(|t| t.title == "Draft notes"));
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Capture(CaptureEffect::StoreSaveAiResult { replaced_task_ids, .. })
            if replaced_task_ids == &vec!["task-open-drop".to_owned()]
    )));
}

#[test]
fn reprocess_fallback_keeps_prior_tasks_and_initial_capture_keeps_user_task() {
    let mut state = boot();
    let mut completed = capture("cap-fb", "Completed");
    completed.ai_status = "completed".to_owned();
    state.captures.push(completed);
    state.tasks.push(SpaceTask {
        id: "task-prior".to_owned(),
        title: "Keep me".to_owned(),
        due_label: "today".to_owned(),
        status: TaskStatus::Upcoming,
        capture_id: Some("cap-fb".to_owned()),
        priority: None,
        updated_at: None,
        due_at: None,
    });
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ProcessCaptureRequested("cap-fb".to_owned())),
    );
    let fallback = AiProcessedCapture {
        capture_id: "cap-fb".to_owned(),
        title: "Completed".to_owned(),
        summary: "Fallback.".to_owned(),
        body: "Body".to_owned(),
        transcript: None,
        image_asset: None,
        ai_status: "fallback".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: Vec::new(),
        tags: Vec::new(),
        tape_segments: Vec::new(),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(fallback))),
    );
    assert!(state.tasks.iter().any(|t| t.id == "task-prior"));
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Capture(CaptureEffect::StoreSaveAiResult { replaced_task_ids, .. })
            if replaced_task_ids.is_empty()
    )));

    let mut initial = capture("cap-init", "Quick");
    initial.ai_status = "idle".to_owned();
    state.captures.push(initial);
    state.tasks.push(SpaceTask {
        id: "task-user".to_owned(),
        title: "User task".to_owned(),
        due_label: "today".to_owned(),
        status: TaskStatus::Upcoming,
        capture_id: Some("cap-init".to_owned()),
        priority: None,
        updated_at: None,
        due_at: None,
    });
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ProcessCaptureRequested(
            "cap-init".to_owned(),
        )),
    );
    let first_done = AiProcessedCapture {
        capture_id: "cap-init".to_owned(),
        title: "Quick".to_owned(),
        summary: "Done.".to_owned(),
        body: "Body".to_owned(),
        transcript: None,
        image_asset: None,
        ai_status: "completed".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: Vec::new(),
        tags: Vec::new(),
        tape_segments: Vec::new(),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(first_done))),
    );
    assert!(state.tasks.iter().any(|t| t.id == "task-user"));
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Capture(CaptureEffect::StoreSaveAiResult { replaced_task_ids, .. })
            if replaced_task_ids.is_empty()
    )));
}

#[test]
fn stop_reprocess_restores_completed_status_and_overrides_never_mutate_defaults() {
    let mut state = boot();
    state.managed_ai.config.mode = AiRuntimeMode::Managed;
    state.tape_kind_default = TapeKindPreference::Auto;
    let mut tape = capture("cap-reproc", "Tape");
    tape.tags = vec![crate::services::ai_tape::TAPE_TAG.to_owned()];
    tape.transcript = Some("Hello world".to_owned());
    tape.ai_status = "completed".to_owned();
    state.captures.push(tape);
    state.tape_segments.insert(
        "cap-reproc".to_owned(),
        vec![TapeSegmentData {
            seq: 0,
            start_ms: 0,
            end_ms: 1000,
            cluster_id: 0,
            speaker_profile_id: None,
            speaker_label: "Speaker 1".to_owned(),
            text: "Hello world".to_owned(),
        }],
    );

    // Menu opens seeded from defaults, Esc closes it before deselecting.
    state.selected_capture = Some("cap-reproc".to_owned());
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleInspectorProcessMenu),
    );
    assert!(state.inspector_process_menu.open);
    assert_eq!(
        state.inspector_process_menu.engine_mode,
        AiRuntimeMode::Managed
    );
    assert_eq!(
        state.inspector_process_menu.tape_kind,
        TapeKindPreference::Auto
    );
    update(&mut state, AppMessage::CloseOverlay);
    assert!(!state.inspector_process_menu.open);
    assert_eq!(state.selected_capture.as_deref(), Some("cap-reproc"));

    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ProcessCaptureWithOptions {
            capture_id: "cap-reproc".to_owned(),
            options: ProcessCaptureOverride {
                engine_mode: Some(AiRuntimeMode::External),
                retranscribe_audio: true,
                tape_kind_override: Some(TapeKindPreference::Interview),
            },
        }),
    );
    assert_eq!(state.managed_ai.config.mode, AiRuntimeMode::Managed);
    assert_eq!(state.tape_kind_default, TapeKindPreference::Auto);
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Ai(AiEffect::AiProcessCapture {
            managed,
            existing_transcript,
            tape_kind_default,
            ..
        }) if managed.mode == AiRuntimeMode::External
            && existing_transcript.is_none()
            && *tape_kind_default == TapeKindPreference::Interview
    )));

    // Stopping restores `"completed"` and late output is discarded.
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::StopAiProcessing("cap-reproc".to_owned())),
    );
    assert_eq!(
        state
            .captures
            .iter()
            .find(|c| c.id == "cap-reproc")
            .unwrap()
            .ai_status,
        "completed"
    );
    let late = AiProcessedCapture {
        capture_id: "cap-reproc".to_owned(),
        title: "Stale".to_owned(),
        summary: "Stale".to_owned(),
        body: "Stale".to_owned(),
        transcript: None,
        image_asset: None,
        ai_status: "fallback".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: Vec::new(),
        tags: Vec::new(),
        tape_segments: Vec::new(),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(late))),
    );
    assert!(fx.is_empty());
    assert!(state.tape_segments.contains_key("cap-reproc"));

    // A completed re-transcribe returning empty segments clears stale segments.
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ProcessCaptureWithOptions {
            capture_id: "cap-reproc".to_owned(),
            options: ProcessCaptureOverride {
                retranscribe_audio: true,
                ..ProcessCaptureOverride::default()
            },
        }),
    );
    let empty_segs = AiProcessedCapture {
        capture_id: "cap-reproc".to_owned(),
        title: "Tape".to_owned(),
        summary: "Done.".to_owned(),
        body: "Body".to_owned(),
        transcript: Some("Updated".to_owned()),
        image_asset: None,
        ai_status: "completed".to_owned(),
        ai_discarded_image: false,
        extracted_tasks: Vec::new(),
        tags: vec![crate::services::ai_tape::TAPE_TAG.to_owned()],
        tape_segments: Vec::new(),
    };
    let fx = update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::AiCaptureProcessed(Box::new(empty_segs))),
    );
    assert!(!state.tape_segments.contains_key("cap-reproc"));
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Capture(CaptureEffect::StoreSaveAiResult {
            clear_tape_segments: true,
            ..
        })
    )));
}
