//! Layer 1 — pure app message dispatch split by domain handler.

use super::*;

mod ai;
mod backup;
mod captures;
mod hotkeys;
mod peer_sync;
mod tape;

const MAX_NAV_HISTORY: usize = 64;

/// Most recent voice notes one "Enroll from voice notes" pass may read
/// (mobile `ENROLL_MAX_NOTES` parity, ADR-0011 Slice 3).
const ENROLL_MAX_NOTES: usize = 8;

/// Default display name for the self voice profile (ADR-0011 Slice 3.1;
/// mobile `SettingsTapePage.kt` `"You"` parity).
const SELF_VOICE_DISPLAY_NAME: &str = "You";

fn self_voice_target(state: &AppState) -> (Option<String>, String) {
    match state
        .speaker_profiles
        .iter()
        .find(|profile| profile.is_self)
    {
        Some(profile) => {
            let name = if profile.display_name.trim().is_empty() {
                SELF_VOICE_DISPLAY_NAME.to_owned()
            } else {
                profile.display_name.clone()
            };
            (Some(profile.id.clone()), name)
        }
        None => (None, SELF_VOICE_DISPLAY_NAME.to_owned()),
    }
}

/// Minimum recorded length (ms) for a 10-second enrollment sample; shorter
/// takes are rejected honestly, never silently enrolled (mobile
/// `submitRecording` parity).
pub(super) const VOICE_SAMPLE_MIN_ACTIVE_MS: u64 = 6_000;

fn current_nav_entry(state: &AppState) -> NavEntry {
    NavEntry {
        view: state.view,
        settings_tab: state.settings_tab,
        selected_collection: state.selected_collection.clone(),
        selected_capture: state.selected_capture.clone(),
    }
}

/// Snapshot the current view / settings tab / selection onto the back stack
/// before changing destination, skipping consecutive duplicates and clearing
/// the forward stack.
pub(super) fn push_nav_history(state: &mut AppState) {
    let entry = current_nav_entry(state);
    if state.nav_back_stack.last() != Some(&entry) {
        if state.nav_back_stack.len() >= MAX_NAV_HISTORY {
            state.nav_back_stack.remove(0);
        }
        state.nav_back_stack.push(entry);
    }
    state.nav_forward_stack.clear();
}

/// Lazy-load side effects triggered whenever Settings enters `tab`
/// (via direct click or Back / Forward navigation).
fn on_enter_settings_tab(
    state: &mut AppState,
    tab: Option<SettingsTab>,
    effects: &mut Vec<AppEffect>,
) {
    if tab == Some(SettingsTab::LocalAi) && state.managed_ai.managed_ai_status.is_none() {
        effects.push(AppEffect::Ai(AiEffect::AiRefreshManagedStatus {
            config: Box::new(state.managed_ai.config.clone()),
        }));
    }
    if tab == Some(SettingsTab::PeerSync) && !state.peer_sync.loaded && !state.peer_sync.loading {
        state.peer_sync.loading = true;
        effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
    }
    if tab == Some(SettingsTab::Tape) {
        effects.push(AppEffect::StoreLoadSpeakerProfiles);
    }
    // Opening Peer Sync wants a listener even before the first pair
    // so a phone can scan the QR code with zero paired devices.
    if tab == Some(SettingsTab::PeerSync) {
        auto_start_lan_listen(state, effects);
    }
}

fn restore_nav_entry(state: &mut AppState, entry: NavEntry, effects: &mut Vec<AppEffect>) {
    let next_capture = entry
        .selected_capture
        .filter(|id| state.captures.iter().any(|c| &c.id == id));
    let next_collection = entry
        .selected_collection
        .filter(|id| state.collections.iter().any(|c| &c.id == id));
    if state.audio_playback.is_active()
        && state.audio_playback.capture_id.as_deref() != next_capture.as_deref()
    {
        state.audio_playback.clear();
        effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
    }
    state.view = entry.view;
    state.settings_tab = if entry.view == WorkspaceView::Settings {
        entry.settings_tab
    } else {
        None
    };
    state.selected_capture = next_capture;
    state.selected_collection = next_collection;
    reset_inspector_disclosure(state, effects);
    clear_pending_confirmations(state);
    if state.view == WorkspaceView::Settings {
        on_enter_settings_tab(state, state.settings_tab, effects);
    }
}

/// Drop every pending inline destructive confirmation when the user leaves
/// the current view or settings tab, so no stale confirm survives navigation.
fn clear_pending_confirmations(state: &mut AppState) {
    state.confirming_empty_trash = false;
    state.confirming_permanent_delete_id = None;
    state.confirming_collection_delete_id = None;
    state.confirming_clear_workspace = false;
    state.peer_sync.pending_unpair_device_id = None;
    state.peer_sync.vault_erase_armed = false;
    state.managed_ai.pending_delete_preset = None;
    state.confirming_delete_speaker_id = None;
    state.renaming_speaker_id = None;
    state.renaming_speaker_draft.clear();
}

/// Reset the inspector's transcript disclosure, tab, marker editor, and
/// speaker-chip state whenever the selected capture changes (select,
/// replace, or clear), so a freshly inspected capture never inherits the
/// previous capture's expanded transcript, open speaker actions, or armed
/// marker label (mobile parity).
pub(super) fn reset_inspector_disclosure(state: &mut AppState, effects: &mut Vec<AppEffect>) {
    if state.tape_ask.busy {
        effects.push(AppEffect::Ai(AiEffect::AiCancelTapeAsk));
    }
    state.inspector_transcript_expanded = false;
    state.inspector_tab = InspectorTab::default();
    state.inspector_process_menu.open = false;
    state.marker_edit = MarkerEditState::default();
    state.speaker_chip = None;
    state.speaker_rename_draft.clear();
    state.speaker_action_error = None;
    let next_seq = state.tape_ask.seq.wrapping_add(1);
    state.tape_ask = TapeAskState {
        seq: next_seq,
        ..TapeAskState::default()
    };
}

/// Tape badge gate (mobile `isTapeCapture` parity): a voice capture tagged
/// with the canonical `tape` tag (legacy `meeting` spelling stays
/// read-compatible; trimmed, case-insensitive).
pub(super) fn is_tape_capture(capture: &Capture) -> bool {
    capture.kind == CaptureKind::Voice
        && capture.tags.iter().any(|tag| {
            let trimmed = tag.trim();
            trimmed.eq_ignore_ascii_case("tape") || trimmed.eq_ignore_ascii_case("meeting")
        })
}

/// Pure state transition returning any async [`AppEffect`]s to execute in
/// the shell. Domain payloads are delegated to their focused handler modules.
pub fn update_with_effects(state: &mut AppState, message: AppMessage) -> Vec<AppEffect> {
    let mut effects = Vec::new();
    match message {
        AppMessage::Capture(message) => {
            if tape::is_meeting_message(&message) {
                return tape::update(state, message);
            }
            return captures::update(state, message);
        }
        AppMessage::Ai(message) => return ai::update(state, message),
        AppMessage::PeerSync(message) => return peer_sync::update(state, message),
        AppMessage::Hotkey(message) => return hotkeys::update(state, message),
        AppMessage::Backup(message) => return backup::update(state, message),
        AppMessage::ToggleTheme => {
            state.theme = if state.theme.is_dark() {
                ThemeMode::Light
            } else {
                ThemeMode::dark_tier(state.extra_dark_preferred)
            };
            debug!(theme = ?state.theme, "theme toggled");
            effects.push(AppEffect::StoreSaveTheme { theme: state.theme });
        }
        AppMessage::ToggleExtraDark => {
            state.extra_dark_preferred = !state.extra_dark_preferred;
            if state.theme.is_dark() {
                state.theme = ThemeMode::dark_tier(state.extra_dark_preferred);
                effects.push(AppEffect::StoreSaveTheme { theme: state.theme });
            }
            debug!(
                extra_dark = state.extra_dark_preferred,
                "extra-dark preference toggled"
            );
            effects.push(AppEffect::StoreSaveExtraDark {
                on: state.extra_dark_preferred,
            });
        }
        AppMessage::SetIconPack(pack) => {
            state.icon_pack = pack;
            debug!(icon_pack = pack.as_str(), "icon pack changed");
            effects.push(AppEffect::StoreSaveIconPack { pack });
        }
        AppMessage::SetTapeKindDefault(preference) => {
            state.tape_kind_default = preference;
            debug!(
                tape_kind_default = preference.as_str(),
                "default tape type changed"
            );
            effects.push(AppEffect::StoreSaveTapeKindDefault { preference });
        }
        AppMessage::ToggleTapeDiarization(enabled) => {
            state.diarization_error = None;
            if enabled && !state.diarization_models_installed {
                // Honesty rule (ADR-0011): stay OFF until the ~32 MB pack
                // downloads and passes SHA-256 verification.
                if state.diarization_download_active.is_none()
                    && state.managed_ai.ai_download_active.is_none()
                {
                    state.diarization_enable_on_complete = true;
                    state.diarization_download_active = Some(("Speaker models".to_owned(), 0.0));
                    effects.push(AppEffect::Ai(AiEffect::AiDownloadDiarizationModels));
                }
            } else {
                state.tape_diarization_enabled = enabled;
                effects.push(AppEffect::StoreSaveTapeDiarizationEnabled { enabled });
            }
        }
        AppMessage::DownloadDiarizationModelsRequested => {
            if state.diarization_download_active.is_none()
                && state.managed_ai.ai_download_active.is_none()
            {
                state.diarization_error = None;
                state.diarization_enable_on_complete = false;
                state.diarization_download_active = Some(("Speaker models".to_owned(), 0.0));
                effects.push(AppEffect::Ai(AiEffect::AiDownloadDiarizationModels));
            }
        }
        AppMessage::CancelDiarizationDownloadRequested => {
            effects.push(AppEffect::Ai(AiEffect::AiCancelDownload));
        }
        AppMessage::DiarizationDownloadCompleted(result) => {
            let auto_enable = std::mem::take(&mut state.diarization_enable_on_complete);
            state.diarization_download_active = None;
            match result {
                Ok(()) => {
                    state.diarization_models_installed = true;
                    state.diarization_error = None;
                    if auto_enable {
                        state.tape_diarization_enabled = true;
                        effects.push(AppEffect::StoreSaveTapeDiarizationEnabled { enabled: true });
                    }
                    effects.push(AppEffect::Ai(AiEffect::AiRefreshManagedStatus {
                        config: Box::new(state.managed_ai.config.clone()),
                    }));
                }
                Err(err) => {
                    if !err.to_lowercase().contains("cancel") {
                        state.diarization_error = Some(err);
                    }
                    state.tape_diarization_enabled = false;
                    effects.push(AppEffect::StoreSaveTapeDiarizationEnabled { enabled: false });
                }
            }
        }
        AppMessage::RequestDeleteDiarizationModels => {
            state.confirming_delete_diarization_models = true;
        }
        AppMessage::CancelDeleteDiarizationModels => {
            state.confirming_delete_diarization_models = false;
        }
        AppMessage::ConfirmDeleteDiarizationModels => {
            state.confirming_delete_diarization_models = false;
            state.diarization_error = None;
            effects.push(AppEffect::Ai(AiEffect::AiDeleteDiarizationModels));
        }
        AppMessage::DiarizationDeleteCompleted(result) => match result {
            Ok(()) => {
                state.diarization_models_installed = false;
                state.tape_diarization_enabled = false;
                state.diarization_error = None;
                effects.push(AppEffect::StoreSaveTapeDiarizationEnabled { enabled: false });
                effects.push(AppEffect::Ai(AiEffect::AiRefreshManagedStatus {
                    config: Box::new(state.managed_ai.config.clone()),
                }));
            }
            Err(err) => {
                state.diarization_error = Some(err);
            }
        },
        AppMessage::SpeakerProfilesLoaded(result) => match result {
            Ok(profiles) => {
                state.speaker_profiles = profiles;
                if let Some(armed) = state.confirming_delete_speaker_id.as_deref()
                    && !state.speaker_profiles.iter().any(|p| p.id == armed)
                {
                    state.confirming_delete_speaker_id = None;
                }
                if let Some(editing) = state.renaming_speaker_id.as_deref()
                    && !state.speaker_profiles.iter().any(|p| p.id == editing)
                {
                    state.renaming_speaker_id = None;
                    state.renaming_speaker_draft.clear();
                }
            }
            Err(err) => {
                state.persistence_error = Some(err);
            }
        },
        AppMessage::StartRenameSpeaker(id) => {
            if let Some(profile) = state.speaker_profiles.iter().find(|p| p.id == id) {
                state.confirming_delete_speaker_id = None;
                state.renaming_speaker_draft = profile.display_name.clone();
                state.renaming_speaker_id = Some(id);
            }
        }
        AppMessage::RenameSpeakerDraftChanged(draft) => {
            state.renaming_speaker_draft = draft;
        }
        AppMessage::CommitRenameSpeaker => {
            let trimmed = state.renaming_speaker_draft.trim().to_owned();
            if let Some(id) = state.renaming_speaker_id.clone()
                && !trimmed.is_empty()
            {
                if let Some(profile) = state.speaker_profiles.iter_mut().find(|p| p.id == id) {
                    profile.display_name = trimmed.clone();
                }
                state.renaming_speaker_id = None;
                state.renaming_speaker_draft.clear();
                effects.push(AppEffect::StoreRenameSpeakerProfile {
                    id,
                    new_display_name: trimmed,
                });
            }
        }
        AppMessage::CancelRenameSpeaker => {
            state.renaming_speaker_id = None;
            state.renaming_speaker_draft.clear();
        }
        AppMessage::RequestDeleteSpeaker(id) => {
            if state.speaker_profiles.iter().any(|p| p.id == id) {
                state.renaming_speaker_id = None;
                state.renaming_speaker_draft.clear();
                state.confirming_delete_speaker_id = Some(id);
            }
        }
        AppMessage::CancelDeleteSpeaker => {
            state.confirming_delete_speaker_id = None;
        }
        AppMessage::ConfirmDeleteSpeaker(id) => {
            if state.confirming_delete_speaker_id.as_deref() == Some(id.as_str()) {
                state.confirming_delete_speaker_id = None;
                state.speaker_profiles.retain(|p| p.id != id);
                effects.push(AppEffect::StoreDeleteSpeakerProfile { id });
            }
        }
        AppMessage::EnrollSelfVoice => {
            if state.self_voice_busy {
                return effects;
            }
            // Honesty rule (ADR-0011 Slice 3): candidates are real local
            // voice notes only — never tapes — and the runtime re-checks
            // the >= 5 s floor against the decoded WAV before enrolling.
            let candidates: Vec<(String, String)> = state
                .captures
                .iter()
                .filter(|capture| capture.kind == CaptureKind::Voice && !is_tape_capture(capture))
                .filter_map(|capture| {
                    capture
                        .audio_path
                        .as_deref()
                        .map(|path| (capture.id.clone(), path.to_owned()))
                })
                .take(ENROLL_MAX_NOTES)
                .collect();
            state.self_voice_status = None;
            if candidates.is_empty() {
                state.self_voice_status =
                    Some("No voice notes yet. Record a sample instead.".to_owned());
            } else {
                state.self_voice_busy = true;
                effects.push(AppEffect::Ai(AiEffect::AiEnrollSelfVoice {
                    candidates,
                    managed: Box::new(state.managed_ai.config.clone()),
                }));
            }
        }
        AppMessage::SelfVoiceEnrolled(result) => {
            state.self_voice_busy = false;
            match result {
                Ok(outcome) => {
                    state.self_voice_status = Some(if outcome.skipped > 0 {
                        format!(
                            "Enrolled from {} of {} samples ({} skipped).",
                            outcome.inliers, outcome.total, outcome.skipped
                        )
                    } else {
                        format!(
                            "Enrolled from {} of {} samples.",
                            outcome.inliers, outcome.total
                        )
                    });
                    let (existing_profile_id, display_name) = self_voice_target(state);
                    effects.push(AppEffect::StoreSaveSelfVoice {
                        existing_profile_id,
                        display_name,
                        embedding_bytes: outcome.embedding_bytes,
                        sample_count: outcome.inliers,
                    });
                }
                Err(err) => {
                    state.self_voice_status = Some(err);
                }
            }
        }
        AppMessage::OpenVoiceSampleRecorder => {
            if state.voice_sample.is_none() && !state.self_voice_busy {
                state.voice_sample = Some(VoiceSampleState::default());
            }
        }
        AppMessage::CloseVoiceSampleRecorder => {
            let sample = state
                .voice_sample
                .take()
                .expect("close only fires when the panel is open");
            // Never abandon a running extraction: the busy panel stays put
            // (with its busy flag intact) until the reply lands.
            if sample.busy {
                state.voice_sample = Some(sample);
                return effects;
            }
            if sample.recording {
                effects.push(AppEffect::Capture(CaptureEffect::MediaStopVoice {
                    discard: true,
                }));
            }
            state.quick_capture.voice_rms = 0.0;
            state.quick_capture.voice_elapsed_ms = 0;
        }
        AppMessage::ToggleVoiceSampleRecording => {
            let Some(sample) = &mut state.voice_sample else {
                return effects;
            };
            if sample.busy {
                return effects;
            }
            if sample.recording {
                sample.recording = false;
                effects.push(AppEffect::Capture(CaptureEffect::MediaStopVoice {
                    discard: false,
                }));
            } else {
                sample.recording = true;
                sample.started = true;
                sample.error = None;
                sample.status = None;
                state.media_request_seq += 1;
                let seq = state.media_request_seq;
                effects.push(AppEffect::Capture(CaptureEffect::MediaStartVoice {
                    stem: format!("voice-sample-{seq}"),
                }));
            }
        }
        AppMessage::VoiceSampleEmbedded(result) => {
            let Some(sample) = &mut state.voice_sample else {
                return effects;
            };
            sample.busy = false;
            match result {
                Ok(embedding_bytes) => {
                    sample.status = Some("Voice sample enrolled.".to_owned());
                    let (existing_profile_id, display_name) = self_voice_target(state);
                    effects.push(AppEffect::StoreRememberTapeSpeaker {
                        existing_profile_id,
                        display_name,
                        is_self: true,
                        embedding_bytes,
                    });
                }
                Err(err) => {
                    sample.error = Some(err);
                }
            }
        }
        AppMessage::SelectSpeakerChip {
            capture_id,
            cluster_id,
        } => {
            if state.speaker_action_busy {
                return effects;
            }
            let already_open = state
                .speaker_chip
                .as_ref()
                .is_some_and(|(id, cluster)| *id == capture_id && *cluster == cluster_id);
            if already_open {
                state.speaker_chip = None;
                state.speaker_rename_draft.clear();
                state.speaker_action_error = None;
            } else {
                state.speaker_rename_draft = state
                    .tape_segments
                    .get(&capture_id)
                    .and_then(|segments| {
                        segments
                            .iter()
                            .find(|seg| seg.cluster_id == cluster_id)
                            .map(|seg| seg.speaker_label.clone())
                    })
                    .unwrap_or_default();
                state.speaker_action_error = None;
                state.speaker_chip = Some((capture_id, cluster_id));
            }
        }
        AppMessage::SpeakerRenameDraftChanged(value) => {
            state.speaker_rename_draft = value;
        }
        AppMessage::CommitSpeakerRename => {
            let Some((capture_id, cluster_id)) = state.speaker_chip.clone() else {
                return effects;
            };
            let label = state.speaker_rename_draft.trim().to_owned();
            if label.is_empty() {
                state.speaker_action_error = Some("Enter a speaker name.".to_owned());
                return effects;
            }
            if state.speaker_action_busy {
                return effects;
            }
            state.speaker_action_busy = true;
            state.speaker_action_error = None;
            effects.push(AppEffect::StoreRenameTapeSpeaker {
                capture_id,
                cluster_id,
                label,
            });
        }
        AppMessage::RememberTapeSpeakerVoice => {
            let Some((capture_id, cluster_id)) = state.speaker_chip.clone() else {
                return effects;
            };
            if state.speaker_action_busy {
                return effects;
            }
            let wav_path = state
                .captures
                .iter()
                .find(|capture| capture.id == capture_id)
                .and_then(|capture| capture.audio_path.clone());
            let Some(wav_path) = wav_path else {
                state.speaker_action_error =
                    Some("This tape has no local audio to learn from.".to_owned());
                return effects;
            };
            let segments = state.tape_segments.get(&capture_id);
            let turns: Vec<(u64, u64)> = segments
                .map(|segments| {
                    segments
                        .iter()
                        .filter(|seg| seg.cluster_id == cluster_id)
                        .map(|seg| (seg.start_ms, seg.end_ms))
                        .collect()
                })
                .unwrap_or_default();
            if turns.is_empty() {
                state.speaker_action_error =
                    Some("This speaker has no segments on this tape.".to_owned());
                return effects;
            }
            let first_seg = segments
                .and_then(|segments| segments.iter().find(|seg| seg.cluster_id == cluster_id));
            let draft = state.speaker_rename_draft.trim();
            let label = if !draft.is_empty() {
                Some(draft.to_owned())
            } else {
                first_seg
                    .map(|seg| seg.speaker_label.clone())
                    .filter(|label| !label.trim().is_empty())
            };
            let Some(label) = label else {
                state.speaker_action_error =
                    Some("This speaker has no segments on this tape.".to_owned());
                return effects;
            };
            let existing_profile_id = first_seg.and_then(|seg| seg.speaker_profile_id.clone());
            state.speaker_action_busy = true;
            state.speaker_action_error = None;
            state.pending_tape_link = Some((capture_id.clone(), cluster_id, label.clone()));
            effects.push(AppEffect::Ai(AiEffect::AiRememberTapeSpeaker {
                capture_id,
                cluster_id,
                label,
                existing_profile_id,
                wav_path,
                turns,
                managed: Box::new(state.managed_ai.config.clone()),
            }));
        }
        AppMessage::MergeTapeSpeakerInto {
            capture_id,
            target_cluster_id,
        } => {
            let Some((source_capture, source_cluster)) = state.speaker_chip.clone() else {
                return effects;
            };
            if state.speaker_action_busy
                || source_capture != capture_id
                || source_cluster == target_cluster_id
            {
                return effects;
            }
            state.speaker_action_busy = true;
            state.speaker_action_error = None;
            effects.push(AppEffect::StoreMergeTapeSpeakers {
                capture_id,
                source_cluster_id: source_cluster,
                target_cluster_id,
            });
        }
        AppMessage::StoreTapeSegmentsLoaded { capture_id, result } => {
            if let Ok(segments) = result {
                state.tape_segments.insert(capture_id, segments);
            }
        }
        AppMessage::TapeSpeakerUpdated(result) => {
            state.speaker_action_busy = false;
            state.speaker_chip = None;
            state.speaker_rename_draft.clear();
            match result {
                Ok(data) => {
                    state.speaker_action_error = None;
                    if let Some(capture) =
                        state.captures.iter_mut().find(|c| c.id == data.capture_id)
                    {
                        capture.transcript = Some(data.transcript);
                    }
                    state.tape_segments.insert(data.capture_id, data.segments);
                }
                Err(err) => {
                    state.speaker_action_error = Some(err);
                }
            }
        }
        AppMessage::SpeakerProfileRemembered(result) => match result {
            Ok(profile_id) => {
                effects.push(AppEffect::StoreLoadSpeakerProfiles);
                // "Remember this voice" second step: the fresh profile id
                // links the tape cluster whose extraction armed the pending
                // link (mobile `rememberTapeVoice` parity).
                if let Some((capture_id, cluster_id, label)) = state.pending_tape_link.take() {
                    effects.push(AppEffect::StoreLinkTapeSpeakerProfile {
                        capture_id,
                        cluster_id,
                        profile_id,
                        label,
                    });
                }
            }
            Err(err) => {
                state.speaker_action_busy = false;
                state.pending_tape_link = None;
                state.speaker_action_error = Some(err);
            }
        },
        AppMessage::TapeVoiceRemembered(result) => match result {
            Ok(sample) => {
                // Reuses linked profile id (running-average update) when set;
                // otherwise creates a fresh profile. The reply id links the
                // tape cluster with the chosen label in the next step.
                effects.push(AppEffect::StoreRememberTapeSpeaker {
                    existing_profile_id: sample.existing_profile_id,
                    display_name: sample.label,
                    is_self: false,
                    embedding_bytes: sample.embedding_bytes,
                });
            }
            Err(err) => {
                debug!(error = %err, "tape voiceprint extraction failed");
                state.speaker_action_busy = false;
                state.pending_tape_link = None;
                state.speaker_action_error =
                    Some("Could not save this voice. Try again.".to_owned());
            }
        },
        AppMessage::SelectNav(view) => {
            if view != state.view
                || (view == WorkspaceView::Settings && state.settings_tab.is_some())
            {
                push_nav_history(state);
            }
            state.view = view;
            clear_pending_confirmations(state);
            if view == WorkspaceView::Settings {
                state.settings_tab = None;
            }
            debug!(view = ?view, "navigation view selected");
        }
        AppMessage::SelectSettingsTab(tab) => {
            if tab != state.settings_tab
                && tab.unwrap_or(SettingsTab::Appearance)
                    != state.settings_tab.unwrap_or(SettingsTab::Appearance)
            {
                push_nav_history(state);
            }
            state.settings_tab = tab;
            clear_pending_confirmations(state);
            on_enter_settings_tab(state, tab, &mut effects);
            debug!(tab = ?tab, "settings tab selected");
        }
        AppMessage::NavigateBack => {
            if state.context_menu.is_some() {
                state.context_menu = None;
                return effects;
            }
            if state.image_lightbox.is_some() {
                state.image_lightbox = None;
                return effects;
            }
            if let Some(target) = state.nav_back_stack.pop() {
                let current = current_nav_entry(state);
                if state.nav_forward_stack.len() >= MAX_NAV_HISTORY {
                    state.nav_forward_stack.remove(0);
                }
                state.nav_forward_stack.push(current);
                restore_nav_entry(state, target, &mut effects);
                debug!(view = ?state.view, tab = ?state.settings_tab, "navigated back");
            } else if state.view == WorkspaceView::Settings && state.settings_tab.is_some() {
                let current = current_nav_entry(state);
                state.nav_forward_stack.push(current);
                state.settings_tab = None;
                clear_pending_confirmations(state);
                debug!("navigated back to settings root");
            } else if state.selected_capture.is_some() {
                let current = current_nav_entry(state);
                state.nav_forward_stack.push(current);
                if state.audio_playback.is_active() {
                    state.audio_playback.clear();
                    effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
                }
                state.selected_capture = None;
                reset_inspector_disclosure(state, &mut effects);
                debug!("navigated back from inspector");
            }
        }
        AppMessage::NavigateForward => {
            if let Some(target) = state.nav_forward_stack.pop() {
                let current = current_nav_entry(state);
                if state.nav_back_stack.len() >= MAX_NAV_HISTORY {
                    state.nav_back_stack.remove(0);
                }
                state.nav_back_stack.push(current);
                restore_nav_entry(state, target, &mut effects);
                debug!(view = ?state.view, tab = ?state.settings_tab, "navigated forward");
            }
        }
        AppMessage::ToggleAboutLicenses => {
            state.about_licenses_expanded = !state.about_licenses_expanded;
        }
        AppMessage::SearchQueryChanged(query) => {
            // Non-mutating: typing a query never touches workspace data.
            debug!(query_len = query.chars().count(), "search query changed");
            apply_search_query(state, query, &mut effects);
        }
        AppMessage::SearchByTag(tag) => {
            // Tag-chip click: open the overlay when closed, then prefill the
            // query. Opening mirrors the `ToggleSearch` open branch.
            debug!(tag_len = tag.chars().count(), "search opened by tag chip");
            if !state.search_overlay.search_open {
                state.search_overlay.search_open = true;
                state.quick_capture_open = false;
                // Same auto-hide rule as ToggleSearch: the peeking floating
                // sidebar never overlaps a freshly opened modal.
                if state.sidebar_mode == SidebarMode::Overlay {
                    state.sidebar_mode = SidebarMode::Hidden;
                }
            }
            apply_search_query(state, tag, &mut effects);
        }
        AppMessage::ToggleForYouBucket(bucket) => {
            // Mobile pill semantics: tapping the selected pill again clears
            // the filter back to the full partitioned home.
            state.for_you_bucket = if state.for_you_bucket == Some(bucket) {
                None
            } else {
                Some(bucket)
            };
            debug!(bucket = ?bucket, filtered = ?state.for_you_bucket, "for-you filter pill toggled");
        }
        AppMessage::SetForYouFilterScrollEdges {
            can_scroll_left,
            can_scroll_right,
        } => {
            state.for_you_can_scroll_left = can_scroll_left;
            state.for_you_can_scroll_right = can_scroll_right;
        }
        AppMessage::SetLibraryFilterScrollEdges {
            can_scroll_left,
            can_scroll_right,
        } => {
            state.library_can_scroll_left = can_scroll_left;
            state.library_can_scroll_right = can_scroll_right;
        }
        AppMessage::ToggleSearch => {
            if state.search_overlay.search_open {
                // Closing Search always resets it to the clean idle state.
                close_search(state);
            } else {
                state.search_overlay.search_open = true;
                state.quick_capture_open = false;
                // Same auto-hide rule as Quick Capture: the peeking floating
                // sidebar never overlaps a freshly opened modal.
                if state.sidebar_mode == SidebarMode::Overlay {
                    state.sidebar_mode = SidebarMode::Hidden;
                }
                state.search_overlay.search_selected_index = 0;
            }
        }
        AppMessage::CloseOverlay => {
            if state.hotkey_rebind.rebinding_global_hotkey.take().is_some() {
                // Global rebind capture shares the top Esc tier with in-app
                // rebind: Esc cancels it before touching any overlay.
                state.hotkey_rebind.global_hotkey_rebind_feedback = None;
                return effects;
            }
            if state.hotkey_rebind.rebinding_hotkey.take().is_some() {
                // Esc cancels rebind capture before it touches any overlay
                // tier, so a stray Esc never closes Settings behind the row.
                state.hotkey_rebind.hotkey_rebind_feedback = None;
                return effects;
            }
            state.search_overlay.search_selected_index = 0;
            state.quick_capture_field = QuickCaptureField::Title;
            if state.meeting.open {
                // Top Esc tier: the Meeting overlay floats above every
                // other overlay. A start or stop handshake is never raced
                // by the close: `Starting` defers the discard until
                // `MeetingRecordingStarted` lands, `Stopping` is a no-op
                // so the markers/title survive until the commit. An active
                // recording past the 5 s threshold is never silently
                // discarded — the close is ignored and the user must Save
                // or Discard explicitly.
                if state.meeting.phase == MeetingPhase::Starting {
                    state.meeting.reset();
                    state.meeting.pending_discard_on_start = true;
                    debug!("Esc during start deferred the discard");
                    return effects;
                }
                if state.meeting.phase == MeetingPhase::Stopping {
                    debug!("Esc ignored while stopping");
                    return effects;
                }
                if state.meeting.recording_active() {
                    if state.meeting.elapsed_ms > tape::MEETING_ESC_DISCARD_THRESHOLD_MS {
                        debug!("meeting close ignored: active recording protected");
                        return effects;
                    }
                    effects.push(AppEffect::Capture(CaptureEffect::MediaMeetingStop {
                        discard: true,
                    }));
                }
                state.meeting.reset();
                debug!("meeting overlay closed via Esc");
            } else if state.context_menu.is_some() {
                // Top Esc tier: a right-click context menu floats above every
                // other overlay, so the first Esc closes only the menu.
                state.context_menu = None;
            } else if state.image_lightbox.is_some() {
                // Second Esc tier: the image lightbox floats above every
                // remaining overlay, so Esc closes only the lightbox.
                state.image_lightbox = None;
            } else if state.inspector_process_menu.open {
                // Third Esc tier: dismiss the inspector process override panel
                // before inline edit or deselecting the capture.
                state.inspector_process_menu.open = false;
            } else if state.inline_edit.editing_capture_id.is_some() {
                // Third Esc tier: inline capture editing is an in-place
                // overlay above the modal/sidebar tiers — Esc discards the
                // drafts without touching anything else.
                cancel_inline_edit(state);
            } else if state.quick_capture_open || state.search_overlay.search_open {
                // Fourth Esc tier: dismiss whichever modal is open, leaving
                // the sidebar layout and inspector selection untouched.
                state.quick_capture_open = false;
                if state.search_overlay.search_open {
                    close_search(state);
                }
            } else if state.sidebar_mode == SidebarMode::Overlay {
                // Fifth Esc tier: no modal or inline edit is open, so
                // collapse the floating sidebar overlay back to the hidden
                // edge strip.
                state.sidebar_mode = SidebarMode::Hidden;
            } else {
                // Sixth Esc tier: neither modal, inline edit, nor sidebar
                // overlay is open, so dismiss the detail inspector instead.
                if state.audio_playback.is_active() {
                    state.audio_playback.clear();
                    effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
                }
                state.selected_capture = None;
                reset_inspector_disclosure(state, &mut effects);
            }
        }
        AppMessage::HideSidebar => {
            state.sidebar_mode = SidebarMode::Hidden;
            debug!("sidebar collapsed to hidden");
            effects.push(AppEffect::StoreSaveSidebarMode {
                mode: SidebarMode::Hidden,
            });
        }
        AppMessage::OpenSidebarOverlay => {
            // Hover-revealed peek: presentation-only, never persisted.
            state.sidebar_mode = SidebarMode::Overlay;
            debug!("sidebar raised as overlay");
        }
        AppMessage::PinSidebar => {
            state.sidebar_mode = SidebarMode::Docked;
            debug!("sidebar pinned back to docked");
            effects.push(AppEffect::StoreSaveSidebarMode {
                mode: SidebarMode::Docked,
            });
        }
        AppMessage::ToggleSidebar => {
            state.sidebar_mode = match state.sidebar_mode {
                SidebarMode::Docked => SidebarMode::Hidden,
                SidebarMode::Hidden | SidebarMode::Overlay => SidebarMode::Docked,
            };
            debug!(sidebar_mode = ?state.sidebar_mode, "sidebar dock/undock toggled");
            effects.push(AppEffect::StoreSaveSidebarMode {
                mode: state.sidebar_mode,
            });
        }
        AppMessage::ToggleReducedMotion => {
            state.reduced_motion = !state.reduced_motion;
            debug!(
                reduced_motion = state.reduced_motion,
                "reduced-motion toggled"
            );
            effects.push(AppEffect::StoreSaveReducedMotion {
                on: state.reduced_motion,
            });
        }
        AppMessage::SearchMoveSelection(delta) => {
            // Keyboard navigation is pure presentation state: it never
            // mutates workspace data.
            if !state.search_overlay.search_open {
                return effects;
            }
            let query = state.search_overlay.search_query.trim().to_owned();
            if query.is_empty() {
                return effects;
            }
            let total = search_captures(state, &query).len() + search_tasks(state, &query).len();
            if total == 0 {
                state.search_overlay.search_selected_index = 0;
                return effects;
            }
            let current = state.search_overlay.search_selected_index.min(total - 1);
            let moved = (current as i32 + delta).clamp(0, total as i32 - 1);
            state.search_overlay.search_selected_index = moved as usize;
            debug!(
                index = state.search_overlay.search_selected_index,
                total, "search selection moved"
            );
        }
        AppMessage::SearchActivateSelected => {
            // Enter inside the Search overlay: resolve the highlighted row
            // against the live result lists, then delegate to the existing
            // transitions (capture open / task toggle).
            if !state.search_overlay.search_open {
                return effects;
            }
            let query = state.search_overlay.search_query.trim().to_owned();
            if query.is_empty() {
                return effects;
            }
            let activation = {
                let captures = search_captures(state, &query);
                let capture_count = captures.len();
                let total = capture_count + search_tasks(state, &query).len();
                if state.search_overlay.search_selected_index >= total {
                    None
                } else if state.search_overlay.search_selected_index < capture_count {
                    Some(AppMessage::OpenSearchResult(
                        captures[state.search_overlay.search_selected_index]
                            .id
                            .clone(),
                    ))
                } else {
                    let tasks = search_tasks(state, &query);
                    let task = &tasks[state.search_overlay.search_selected_index - capture_count];
                    task.capture_id
                        .clone()
                        .map(AppMessage::OpenSearchResult)
                        .or_else(|| {
                            Some(AppMessage::Capture(CaptureMessage::ToggleTaskComplete(
                                task.id.clone(),
                            )))
                        })
                }
            };
            match activation {
                Some(message) => {
                    // Activating a row always closes Search and resets it.
                    close_search(state);
                    effects.extend(update_with_effects(state, message));
                }
                None => {
                    state.search_overlay.search_selected_index = 0;
                }
            }
        }
        AppMessage::OpenSearchResult(id) => {
            close_search(state);
            if state.captures.iter().any(|c| c.id == id) {
                if matches!(state.view, WorkspaceView::Settings | WorkspaceView::Search) {
                    state.view = WorkspaceView::Library;
                }
                effects.extend(update_with_effects(
                    state,
                    AppMessage::Capture(CaptureMessage::SelectCapture(id)),
                ));
            }
        }
        AppMessage::SetTaskRemindersEnabled(on) => {
            state.task_reminders_enabled = on;
            debug!(task_reminders_enabled = on, "task due reminders toggled");
            effects.push(AppEffect::StoreSaveTaskReminders { on });
        }
        AppMessage::TaskReminderTick => {
            // Inert while the toggle is off (the shell only subscribes to
            // the timer while enabled; a racing tick still must never fire).
            let fired = fire_task_reminders(state, now_local());
            if fired.is_empty() {
                return effects;
            }
            show_info_toast(state, task_reminders_toast_text(&fired));
            for reminder in &fired {
                effects.push(AppEffect::NotifyTaskDue {
                    title: reminder.title.clone(),
                    due_label: reminder.due_label.clone(),
                });
            }
            debug!(fired = fired.len(), "task due reminders announced");
        }
        AppMessage::CursorMoved { x, y } => {
            state.cursor_position = (x, y);
        }
        AppMessage::OpenContextMenu(target) => {
            if !context_menu_target_present(state, &target) {
                return effects;
            }
            state.context_menu = Some(ContextMenuState {
                target,
                anchor: state.cursor_position,
                share_expanded: false,
            });
            debug!("context menu opened");
        }
        AppMessage::ToggleContextShareSubmenu => {
            if let Some(menu) = state.context_menu.as_mut() {
                menu.share_expanded = !menu.share_expanded;
            }
        }
        AppMessage::CloseContextMenu => {
            state.context_menu = None;
        }
        AppMessage::WorkspaceLoaded(result) => match result {
            Ok(data) => {
                let data = *data;
                state.captures = data.captures;
                state.tasks = data.tasks;
                state.events = data.events;
                state.collections = data.collections;
                state.trashed_captures = data.trashed_captures;
                state.clipboard_preview = data.clipboard_preview;
                state.theme = data.theme;
                state.extra_dark_preferred = data.extra_dark_preferred;
                state.icon_pack = data.icon_pack;
                state.tape_kind_default = data.tape_kind_default;
                state.tape_diarization_enabled = data.tape_diarization_enabled;
                state.speaker_profiles = data.speaker_profiles;
                state.sidebar_mode = data.sidebar_mode;
                state.reduced_motion = data.reduced_motion;
                state.clipboard_suggest_enabled = data.clipboard_suggest_enabled;
                state.task_reminders_enabled = data.task_reminders_enabled;
                state.hotkey_bindings = data.hotkeys;
                state.global_hotkey_bindings = data.global_hotkeys;
                state.managed_ai.ai_config = data.ai_config;
                state.managed_ai.config = data.managed_ai;
                refresh_custom_gguf_kinds(state);
                state.db_location = data.db_location;
                state.store_backed = true;
                state.status = store_status(&state.db_location);
                if let Some(selected) = state.selected_capture.as_deref()
                    && !state.captures.iter().any(|c| c.id == selected)
                {
                    state.selected_capture = None;
                    reset_inspector_disclosure(state, &mut effects);
                }
                state.selected_collection = state
                    .selected_collection
                    .take()
                    .filter(|cid| state.collections.iter().any(|c| &c.id == cid));
                if state.trashed_captures.is_empty() {
                    state.confirming_empty_trash = false;
                }
                if let Some(armed) = state.confirming_permanent_delete_id.clone()
                    && !state
                        .captures
                        .iter()
                        .chain(state.trashed_captures.iter())
                        .any(|capture| capture.id == armed)
                {
                    state.confirming_permanent_delete_id = None;
                }
                if let Some(armed) = state.confirming_collection_delete_id.clone()
                    && !state.collections.iter().any(|c| c.id == armed)
                {
                    state.confirming_collection_delete_id = None;
                }
                if let Some(editing) = state.inline_edit.editing_capture_id.clone()
                    && !state.captures.iter().any(|c| c.id == editing)
                {
                    cancel_inline_edit(state);
                }
                if let Some(menu) = state.context_menu.clone()
                    && !context_menu_target_present(state, &menu.target)
                {
                    state.context_menu = None;
                }
                state.load_state = ViewLoadState::Ready;
                // Boot-time peer-sync probe (once): with >= 1 paired
                // device the LAN listener auto-starts on the info reply.
                if !state.peer_sync.loaded && !state.peer_sync.loading {
                    state.peer_sync.loading = true;
                    effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
                }
                // persistence_error deliberately survives a successful reload:
                // the banner stays visible until DismissPersistenceError.
                debug!("local workspace loaded from store");
            }
            Err(err) => {
                state.persistence_error = Some(err);
            }
        },
        AppMessage::SearchResultsReady { seq, query, result } => {
            // Drop stale replies: only the current query's hits may reorder.
            if seq != state.search_overlay.search_seq
                || query != state.search_overlay.search_query.trim()
            {
                return effects;
            }
            match result {
                Ok(hits) => {
                    state.search_overlay.local_search_capture_ids = Some(hits.capture_ids);
                    state.search_overlay.local_search_task_ids = Some(hits.task_ids);
                }
                Err(err) => {
                    state.persistence_error = Some(err);
                }
            }
        }
        AppMessage::PersistenceFailed(err) => {
            state.persistence_error = Some(err);
            debug!("local persistence error recorded");
            // Re-sync in-memory state from the store so the UI never keeps
            // optimistic rows that failed to persist; the banner remains
            // visible until explicitly dismissed.
            effects.push(AppEffect::StoreReloadWorkspace);
        }
        AppMessage::DismissPersistenceError => {
            state.persistence_error = None;
        }
        AppMessage::RequestClearWorkspace => {
            state.confirming_clear_workspace = true;
            debug!("clear-workspace confirmation requested");
        }
        AppMessage::ConfirmClearWorkspace => {
            if !state.confirming_clear_workspace {
                return effects;
            }
            state.confirming_clear_workspace = false;
            state.captures.clear();
            state.tasks.clear();
            state.events.clear();
            state.collections.clear();
            state.selected_capture = None;
            state.selected_collection = None;
            reset_inspector_disclosure(state, &mut effects);
            state.confirming_permanent_delete_id = None;
            state.confirming_collection_delete_id = None;
            state.search_overlay.local_search_capture_ids = None;
            state.search_overlay.local_search_task_ids = None;
            effects.push(AppEffect::StoreClearWorkspace);
            debug!("local workspace cleared");
        }
        AppMessage::CancelClearWorkspace => {
            state.confirming_clear_workspace = false;
        }
        AppMessage::CopyToClipboard(_) => {}
        AppMessage::OpenExternalUrl(url) => {
            effects.push(AppEffect::OpenExternalUrl(url));
        }
        AppMessage::DismissToast => {
            state.toast = None;
        }
        AppMessage::ToastExpire(id) => {
            // Only the live info toast expires: a stale id (the toast was
            // replaced or dismissed meanwhile) is dropped, and a pinned
            // error toast ignores expiry until explicitly dismissed.
            if state
                .toast
                .as_ref()
                .is_some_and(|toast| toast.id == id && !toast.is_pinned())
            {
                state.toast = None;
            }
        }
    }
    effects
}
