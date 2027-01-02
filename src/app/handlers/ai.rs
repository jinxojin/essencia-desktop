//! Layer 1 — Local AI and managed AI messages.

use super::super::*;

fn is_speaker_path_field(field: AiCustomPathField) -> bool {
    matches!(
        field,
        AiCustomPathField::CustomDiarizationSegModel | AiCustomPathField::CustomDiarizationEmbModel
    )
}

/// Re-evaluate the active speaker-model pair through the shared Pass 1.7
/// resolver after a Built-in/custom mode or path edit, surface an honest
/// validation error, turn Identify speakers off when nothing resolves, and
/// queue a live status refresh so the card and Tape tab stay in sync.
fn refresh_speaker_model_state(state: &mut AppState, effects: &mut Vec<AppEffect>) {
    let cfg = crate::services::ManagedAiConfig::from(&state.managed_ai.config);
    match crate::services::resolve_diarization_model_paths(
        &cfg,
        &crate::services::default_models_dir(),
    ) {
        Ok(Some(_)) => {
            state.diarization_models_installed = true;
            state.diarization_error = None;
        }
        Ok(None) => {
            state.diarization_models_installed = false;
            state.diarization_error = None;
        }
        Err(err) => {
            state.diarization_models_installed = false;
            state.diarization_error = Some(err);
        }
    }
    if !state.diarization_models_installed && state.tape_diarization_enabled {
        state.tape_diarization_enabled = false;
        effects.push(AppEffect::StoreSaveTapeDiarizationEnabled { enabled: false });
    }
    effects.push(AppEffect::Ai(AiEffect::AiRefreshManagedStatus {
        config: Box::new(state.managed_ai.config.clone()),
    }));
}

pub(super) fn update(state: &mut AppState, message: AiMessage) -> Vec<AppEffect> {
    let mut effects = Vec::new();
    match message {
        AiMessage::AiCaptureProcessed(processed) => {
            let processed = *processed;
            // The job's live stage-progress tick dies with it.
            state.live_ai_progress = None;
            // Cooperative-cancellation guard: a stopped job's late output is
            // discarded here (and again inside the runtime before it is ever
            // emitted), so cancelled results never reach the store.
            if state.ai_cancelled_jobs.remove(&processed.capture_id) {
                state.prior_ai_status.remove(&processed.capture_id);
                state.retranscribe_capture_ids.remove(&processed.capture_id);
                debug!(capture_id = %processed.capture_id, "cancelled AI output discarded");
                return effects;
            }
            let prior_status = state.prior_ai_status.remove(&processed.capture_id);
            let was_retranscribe = state.retranscribe_capture_ids.remove(&processed.capture_id);
            // Rank auto-links before taking the mutable borrow of captures.
            let auto_related =
                auto_related_captures(&state.captures, &processed.capture_id, &processed.tags);
            let Some(capture) = state
                .captures
                .iter_mut()
                .find(|c| c.id == processed.capture_id)
            else {
                return effects;
            };
            // Deleted/trashed guard: a capture moved to Trash (or deleted)
            // while the pipeline ran is never overwritten or resurrected by
            // late AI output — the store transaction re-checks this atomically.
            if capture.deleted_at.is_some() {
                debug!(capture_id = %processed.capture_id, "AI output dropped for trashed capture");
                return effects;
            }
            capture.title = processed.title;
            capture.summary = processed.summary;
            capture.body = processed.body;
            capture.transcript = processed.transcript;
            capture.image_asset = processed.image_asset;
            capture.ai_status = processed.ai_status;
            capture.ai_discarded_image = processed.ai_discarded_image;
            // A fallback pass carries no tags: keep whatever the capture had.
            if !processed.tags.is_empty() {
                capture.tags = processed.tags;
            }
            // Merge (never duplicate) the top-ranked shared-tag captures into
            // the related list; the store persists it as capture_relations.
            for related_id in auto_related {
                if !capture.related_ids.contains(&related_id) {
                    capture.related_ids.push(related_id);
                }
            }
            // Dedupe incoming extracted tasks by normalized title against
            // existing tasks linked to this capture. Completed tasks are never
            // duplicated or deleted; matching open tasks update in place; only
            // a completed -> completed reprocess removes obsolete open tasks.
            let mut completed_titles: BTreeSet<String> = BTreeSet::new();
            let mut open_existing: Vec<(String, String)> = Vec::new();
            for existing in state
                .tasks
                .iter()
                .filter(|t| t.capture_id.as_deref() == Some(processed.capture_id.as_str()))
            {
                let key = existing.title.trim().to_lowercase();
                if existing.status == TaskStatus::Completed {
                    completed_titles.insert(key);
                } else {
                    open_existing.push((existing.id.clone(), key));
                }
            }
            let mut seen_titles: BTreeSet<String> = BTreeSet::new();
            let mut matched_open_ids: BTreeSet<String> = BTreeSet::new();
            let mut tasks_to_save: Vec<SpaceTask> = Vec::new();
            for extracted in &processed.extracted_tasks {
                let key = extracted.title.trim().to_lowercase();
                if completed_titles.contains(&key) || !seen_titles.insert(key.clone()) {
                    continue;
                }
                if let Some((existing_id, _)) = open_existing.iter().find(|(id, existing_key)| {
                    existing_key == &key && !matched_open_ids.contains(id)
                }) {
                    matched_open_ids.insert(existing_id.clone());
                    if let Some(slot) = state.tasks.iter_mut().find(|t| t.id == *existing_id) {
                        slot.title = extracted.title.clone();
                        slot.due_label = extracted.due_label.clone();
                        slot.status = extracted.status;
                        slot.due_at = extracted.due_at.clone();
                        tasks_to_save.push(slot.clone());
                    }
                } else {
                    let task = SpaceTask {
                        id: new_local_id(),
                        title: extracted.title.clone(),
                        due_label: extracted.due_label.clone(),
                        status: extracted.status,
                        capture_id: Some(processed.capture_id.clone()),
                        priority: None,
                        updated_at: None,
                        due_at: extracted.due_at.clone(),
                    };
                    state.tasks.push(task.clone());
                    tasks_to_save.push(task);
                }
            }
            let replaced_task_ids: Vec<String> = if prior_status.as_deref() == Some("completed")
                && capture.ai_status == "completed"
            {
                open_existing
                    .into_iter()
                    .filter_map(|(id, _)| (!matched_open_ids.contains(&id)).then_some(id))
                    .collect()
            } else {
                Vec::new()
            };
            if !replaced_task_ids.is_empty() {
                let remove_set: BTreeSet<&str> =
                    replaced_task_ids.iter().map(String::as_str).collect();
                state.tasks.retain(|t| !remove_set.contains(t.id.as_str()));
            }
            // A Tape that fell back keeps its transcript + markers, but the
            // user deserves a calm, honest heads-up instead of a silent
            // status change. Only tape/meeting-tagged captures or long
            // (> TAPE_SINGLE_PASS_CHARS) transcripts raise the Tape
            // fallback toast so short Quick Capture voice memos stay quiet.
            let is_tape = capture
                .tags
                .iter()
                .any(|tag| crate::services::ai_tape::is_tape_tag(tag));
            let tape_fallback = capture.ai_status == "fallback"
                && (is_tape
                    || capture.transcript.as_deref().is_some_and(|text| {
                        text.chars().count() > crate::services::ai_tape::TAPE_SINGLE_PASS_CHARS
                    }));
            // One guarded transaction commits the enriched capture AND its
            // tasks together; a deleted/trashed row rejects the whole write.
            // The inspector's speaker chip strip reads segments from state,
            // so freshly diarized tape output lands here too (Slice 3).
            let mut clear_tape_segments = false;
            if !processed.tape_segments.is_empty() {
                state.tape_segments.insert(
                    processed.capture_id.clone(),
                    processed.tape_segments.clone(),
                );
            } else if was_retranscribe || (is_tape && capture.transcript.is_none()) {
                state.tape_segments.remove(&processed.capture_id);
                clear_tape_segments = true;
            }
            effects.push(AppEffect::Capture(CaptureEffect::StoreSaveAiResult {
                capture: Box::new(capture.clone()),
                tasks: tasks_to_save.into_iter().map(Box::new).collect(),
                tape_segments: processed.tape_segments,
                replaced_task_ids,
                clear_tape_segments,
            }));
            debug!(capture_id = %processed.capture_id, "AI capture processed");
            if tape_fallback {
                // Honest notice per state (mobile parity): only claim a kept
                // transcript when one exists — a silent tape must never say
                // "kept transcript and markers".
                let kept_transcript = capture
                    .transcript
                    .as_deref()
                    .is_some_and(|text| !text.trim().is_empty());
                let notice = if kept_transcript {
                    "Local Tape processing fell back — kept transcript and markers."
                } else if capture.title == crate::services::ai::VOICE_NO_SPEECH_LABEL {
                    "No speech detected in this recording."
                } else {
                    "No speech detected or transcription unavailable — kept audio and markers."
                };
                show_error_toast(state, notice.to_owned());
            }
        }
        AiMessage::AiConfigChanged(config) => {
            state.managed_ai.ai_config = config.clone();
            debug!("local AI configuration updated");
            effects.push(AppEffect::Ai(AiEffect::StoreSaveAiConfig {
                config: Box::new(config),
            }));
        }
        AiMessage::AiCheckHealthRequested => {
            if state.managed_ai.ai_health_checking {
                return effects;
            }
            state.managed_ai.ai_health_checking = true;
            effects.push(AppEffect::Ai(AiEffect::AiCheckHealth {
                config: Box::new(state.managed_ai.ai_config.clone()),
            }));
        }
        AiMessage::AiHealthChecked(result) => {
            state.managed_ai.ai_health_checking = false;
            state.managed_ai.ai_health = Some(match result {
                Ok(data) => *data,
                Err(err) => AiHealthData {
                    llm_ok: false,
                    llm_detail: err.clone(),
                    whisper_ok: false,
                    whisper_detail: err,
                },
            });
        }
        AiMessage::AiManagedConfigChanged(config) => {
            if config.preset != state.managed_ai.config.preset {
                state.managed_ai.text_picker_expanded = false;
                state.managed_ai.speech_picker_expanded = false;
            }
            let speaker_config_changed = config.custom_diarization_mode
                != state.managed_ai.config.custom_diarization_mode
                || config.custom_diarization_seg_model
                    != state.managed_ai.config.custom_diarization_seg_model
                || config.custom_diarization_emb_model
                    != state.managed_ai.config.custom_diarization_emb_model;
            state.managed_ai.config = *config;
            // Freshly persisted values supersede any half-typed draft text.
            state.managed_ai.ai_path_drafts.clear();
            persist_managed_ai_config(state, &mut effects);
            if speaker_config_changed {
                refresh_speaker_model_state(state, &mut effects);
            }
        }
        AiMessage::AiCustomPathDraftEdited { field, value } => {
            // Per-keystroke draft buffering: keep the raw text verbatim (so
            // paths containing spaces stay typeable) and emit zero effects —
            // no SQLite write and no disk probe until an explicit apply.
            state.managed_ai.ai_path_drafts.insert(field, value);
        }
        AiMessage::AiCustomPathDraftApplied(field) => {
            if let Some(draft) = state.managed_ai.ai_path_drafts.remove(&field) {
                commit_custom_path_draft(state, field, &draft);
                persist_committed_path_drafts(state, &[field], &mut effects);
                if is_speaker_path_field(field) {
                    refresh_speaker_model_state(state, &mut effects);
                }
            }
        }
        AiMessage::AiCustomPathDraftsApplied => {
            let drafts: Vec<(AiCustomPathField, String)> =
                std::mem::take(&mut state.managed_ai.ai_path_drafts)
                    .into_iter()
                    .collect();
            if !drafts.is_empty() {
                let fields: Vec<AiCustomPathField> =
                    drafts.iter().map(|(field, _)| *field).collect();
                let speaker_fields_changed =
                    fields.iter().any(|field| is_speaker_path_field(*field));
                for (field, draft) in drafts {
                    commit_custom_path_draft(state, field, &draft);
                }
                persist_committed_path_drafts(state, &fields, &mut effects);
                if speaker_fields_changed {
                    refresh_speaker_model_state(state, &mut effects);
                }
            }
        }
        AiMessage::BrowseCustomModelFileRequested(field) => {
            if state.managed_ai.browsing_custom_path.is_some() {
                return effects;
            }
            state.managed_ai.browsing_custom_path = Some(field);
            state.managed_ai.ai_managed_error = None;
            effects.push(AppEffect::Ai(AiEffect::PickCustomModelFile { field }));
        }
        AiMessage::BrowseCustomModelFileFinished { field, result } => {
            state.managed_ai.browsing_custom_path = None;
            match result {
                Ok(Some(path)) => {
                    state.managed_ai.ai_path_drafts.remove(&field);
                    commit_custom_path_draft(state, field, &path);
                    persist_committed_path_drafts(state, &[field], &mut effects);
                    if is_speaker_path_field(field) {
                        refresh_speaker_model_state(state, &mut effects);
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    state.managed_ai.ai_managed_error = Some(err);
                }
            }
        }
        AiMessage::AiRefreshManagedStatus => {
            effects.push(AppEffect::Ai(AiEffect::AiRefreshManagedStatus {
                config: Box::new(state.managed_ai.config.clone()),
            }));
        }
        AiMessage::AiManagedStatusLoaded(status) => {
            let diarization_installed = status.snapshot.diarization_models_installed;
            state.diarization_models_installed = diarization_installed;
            if !diarization_installed && state.tape_diarization_enabled {
                // Honesty rule (ADR-0011): missing models turn Identify speakers OFF.
                state.tape_diarization_enabled = false;
                effects.push(AppEffect::StoreSaveTapeDiarizationEnabled { enabled: false });
            }
            state.managed_ai.managed_ai_status = Some(*status);
        }
        AiMessage::AiDownloadPresetRequested(preset) => {
            state.managed_ai.ai_managed_error = None;
            state.managed_ai.ai_download_active = Some((preset.label().to_owned(), 0.0));
            debug!(preset = preset.id(), "managed package download requested");
            effects.push(AppEffect::Ai(AiEffect::AiDownloadPreset {
                preset,
                custom_llama_bin: state.managed_ai.config.custom_llama_bin.clone(),
                custom_whisper_bin: state.managed_ai.config.custom_whisper_bin.clone(),
            }));
        }
        AiMessage::AiCancelDownloadRequested => {
            effects.push(AppEffect::Ai(AiEffect::AiCancelDownload));
        }
        AiMessage::AiDeletePresetRequested(preset) => {
            state.managed_ai.ai_managed_error = None;
            state.managed_ai.pending_delete_preset = Some(preset);
            debug!(
                preset = preset.id(),
                "managed preset delete confirmation requested"
            );
        }
        AiMessage::AiDeletePresetConfirmed(preset) => {
            if state.managed_ai.pending_delete_preset != Some(preset) {
                return effects;
            }
            state.managed_ai.pending_delete_preset = None;
            state.managed_ai.ai_managed_error = None;
            state.managed_ai.ai_download_active =
                Some((format!("Deleting {}", preset.label()), 1.0));
            debug!(preset = preset.id(), "managed preset delete confirmed");
            effects.push(AppEffect::Ai(AiEffect::AiDeletePreset { preset }));
        }
        AiMessage::AiDeletePresetCancelled => {
            state.managed_ai.pending_delete_preset = None;
        }
        AiMessage::AiDownloadCompleted(result) => {
            state.managed_ai.ai_download_active = None;
            match result {
                Ok(()) => {
                    effects.push(AppEffect::Ai(AiEffect::AiRefreshManagedStatus {
                        config: Box::new(state.managed_ai.config.clone()),
                    }));
                }
                Err(err) => {
                    state.managed_ai.ai_managed_error = Some(err);
                }
            }
        }
        AiMessage::AiStartManagedRequested => {
            state.managed_ai.ai_managed_error = None;
            effects.push(AppEffect::Ai(AiEffect::AiStartManaged {
                managed: Box::new(state.managed_ai.config.clone()),
                base: Box::new(state.managed_ai.ai_config.clone()),
            }));
        }
        AiMessage::AiStopManagedRequested => {
            effects.push(AppEffect::Ai(AiEffect::AiStopManaged {
                config: Box::new(state.managed_ai.config.clone()),
            }));
        }
        AiMessage::ToggleAiAdvancedExpanded => {
            // View-only disclosure: flipping it must never touch the managed
            // configuration or dispatch an effect.
            state.managed_ai.ai_advanced_expanded = !state.managed_ai.ai_advanced_expanded;
        }
        AiMessage::ToggleLocalModelsSection(section) => {
            // View-only disclosure: flipping one section must never affect
            // sibling sections, the managed configuration, or dispatch an effect.
            match section {
                LocalModelsSection::TextPicker => {
                    state.managed_ai.text_picker_expanded = !state.managed_ai.text_picker_expanded;
                }
                LocalModelsSection::SpeechPicker => {
                    state.managed_ai.speech_picker_expanded =
                        !state.managed_ai.speech_picker_expanded;
                }
                LocalModelsSection::SpeakerPicker => {
                    state.managed_ai.speaker_picker_expanded =
                        !state.managed_ai.speaker_picker_expanded;
                }
                LocalModelsSection::DiagnosticsDetails => {
                    state.managed_ai.ai_advanced_expanded = !state.managed_ai.ai_advanced_expanded;
                }
                LocalModelsSection::ManageFiles => {
                    state.managed_ai.manage_files_expanded =
                        !state.managed_ai.manage_files_expanded;
                }
            }
        }
        AiMessage::TapeAskFinished {
            capture_id,
            seq,
            result,
        } => {
            if state.tape_ask.seq != seq
                || state.selected_capture.as_deref() != Some(capture_id.as_str())
            {
                return effects;
            }
            state.tape_ask.busy = false;
            state.tape_ask.busy_started = None;
            let pending_question = state.tape_ask.pending_question.take();
            match result {
                Ok(reply) => {
                    let cited =
                        crate::services::core::tape_ask::extract_cited_timestamps_ms(&reply);
                    if let Some(question) = pending_question {
                        state.tape_ask.turns.push((question, reply.clone()));
                        if state.tape_ask.turns.len() > 3 {
                            let drop_count = state.tape_ask.turns.len() - 3;
                            state.tape_ask.turns.drain(0..drop_count);
                        }
                    }
                    state.tape_ask.answer = Some(reply);
                    state.tape_ask.cited_timestamps_ms = cited;
                    // Fresh citations attach to a fresh rail: the scroll
                    // edges start un-faded until the viewport reports
                    // otherwise.
                    state.tape_ask.citation_can_scroll_left = false;
                    state.tape_ask.citation_can_scroll_right = false;
                    state.tape_ask.error = None;
                }
                Err(err) => {
                    state.tape_ask.error = Some(err);
                }
            }
        }
    }
    effects
}
