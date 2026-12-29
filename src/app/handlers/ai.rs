//! Layer 1 — Local AI and managed AI messages.

use super::super::*;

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
                debug!(capture_id = %processed.capture_id, "cancelled AI output discarded");
                return effects;
            }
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
            // Appending mirrors the store's rowid order (see C-parity rule).
            let tasks: Vec<SpaceTask> = processed
                .extracted_tasks
                .iter()
                .map(|extracted| SpaceTask {
                    id: new_local_id(),
                    title: extracted.title.clone(),
                    due_label: extracted.due_label.clone(),
                    status: extracted.status,
                    capture_id: Some(processed.capture_id.clone()),
                    priority: None,
                    updated_at: None,
                    due_at: extracted.due_at.clone(),
                })
                .collect();
            state.tasks.extend(tasks.iter().cloned());
            // A Tape that fell back keeps its transcript + markers, but the
            // user deserves a calm, honest heads-up instead of a silent
            // status change. Only tape/meeting-tagged captures or long
            // (> MEETING_SINGLE_PASS_CHARS) transcripts raise the Tape
            // fallback toast so short Quick Capture voice memos stay quiet.
            let tape_fallback = capture.ai_status == "fallback"
                && (capture
                    .tags
                    .iter()
                    .any(|tag| crate::services::ai_meeting::is_tape_tag(tag))
                    || capture.transcript.as_deref().is_some_and(|text| {
                        text.chars().count()
                            > crate::services::ai_meeting::MEETING_SINGLE_PASS_CHARS
                    }));
            // One guarded transaction commits the enriched capture AND its
            // tasks together; a deleted/trashed row rejects the whole write.
            effects.push(AppEffect::Capture(CaptureEffect::StoreSaveAiResult {
                capture: Box::new(capture.clone()),
                tasks: tasks.into_iter().map(Box::new).collect(),
            }));
            debug!(capture_id = %processed.capture_id, "AI capture processed");
            if tape_fallback {
                show_error_toast(
                    state,
                    "Local Tape processing fell back — kept transcript and markers.".to_owned(),
                );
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
            state.managed_ai.config = *config;
            // Freshly persisted values supersede any half-typed draft text.
            state.managed_ai.ai_path_drafts.clear();
            persist_managed_ai_config(state, &mut effects);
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
                for (field, draft) in drafts {
                    commit_custom_path_draft(state, field, &draft);
                }
                persist_committed_path_drafts(state, &fields, &mut effects);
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
        AiMessage::ToggleLocalAiSection(section) => {
            // View-only disclosure: flipping one section must never affect
            // sibling sections, the managed configuration, or dispatch an effect.
            match section {
                LocalAiSection::TextPicker => {
                    state.managed_ai.text_picker_expanded = !state.managed_ai.text_picker_expanded;
                }
                LocalAiSection::SpeechPicker => {
                    state.managed_ai.speech_picker_expanded =
                        !state.managed_ai.speech_picker_expanded;
                }
                LocalAiSection::DiagnosticsDetails => {
                    state.managed_ai.ai_advanced_expanded = !state.managed_ai.ai_advanced_expanded;
                }
                LocalAiSection::ManageFiles => {
                    state.managed_ai.manage_files_expanded =
                        !state.managed_ai.manage_files_expanded;
                }
            }
        }
    }
    effects
}
