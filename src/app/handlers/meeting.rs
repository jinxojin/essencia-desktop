//! Layer 1 — Tape Mode session messages (mobile ADR-0111 parity, Tape Mode
//! slice 4 rebrand): the overlay open/close guard, pause/resume, `[MM:SS]`
//! markers, and the save/discard hand-off into the tape capture +
//! Map-Reduce AI queue.

use std::time::Instant;

use super::super::*;
use crate::services::ai_meeting::{TAPE_TAG, is_body_marker_line};

/// A take longer than this is never silently dropped: the guarded close (×)
/// arms the two-step discard confirm instead, and Esc is ignored outright
/// (the user must Save or Discard explicitly). Shorter accidental takes may
/// be dropped by either path.
pub(super) const MEETING_ESC_DISCARD_THRESHOLD_MS: u64 = 5_000;

/// `true` for the Tape Mode session messages routed to this handler
/// (everything else stays with [`super::captures`]).
pub(super) fn is_meeting_message(message: &CaptureMessage) -> bool {
    matches!(
        message,
        CaptureMessage::OpenMeetingRecorder
            | CaptureMessage::CloseMeetingRecorder
            | CaptureMessage::ToggleMeetingPause
            | CaptureMessage::AddMeetingMarker
            | CaptureMessage::TapeModeHotkey
            | CaptureMessage::MeetingTitleChanged(_)
            | CaptureMessage::MeetingBodyChanged(_)
            | CaptureMessage::SaveMeetingRecording
            | CaptureMessage::DiscardMeetingRecording
            | CaptureMessage::CancelMeetingDiscard
            | CaptureMessage::MeetingRecordingStarted(_)
            | CaptureMessage::MeetingRecordingStopped { .. }
            | CaptureMessage::AudioSeekToMs { .. }
            | CaptureMessage::AudioSeekRelativeMs { .. }
    )
}

/// Drop a bare `[MM:SS]` marker at the live elapsed position and flash the
/// deck's marker glow envelope (shared by the plain `M` and the Ctrl+M
/// context hotkey; a no-op while no take is live).
fn drop_meeting_marker(state: &mut AppState) {
    if !state.meeting.recording_active() {
        return;
    }
    if !meeting::insert_body_marker(&mut state.meeting.body, state.meeting.elapsed_ms) {
        return;
    }
    // The deck's marker glow envelope flashes on every marker that lands
    // (wall-clock pulse — it outlives a pause and keeps the frame gate
    // alive for its 800ms window).
    state.meeting.marker_pulse_started = Some(Instant::now());
    debug!(
        elapsed_ms = state.meeting.elapsed_ms,
        "meeting marker added"
    );
}

pub(super) fn update(state: &mut AppState, message: CaptureMessage) -> Vec<AppEffect> {
    let mut effects = Vec::new();
    match message {
        CaptureMessage::OpenMeetingRecorder => {
            // Double-open guard: a second open while a session is live (the
            // start handshake or a recording) is a no-op — never wipe the
            // draft or emit a duplicate MediaMeetingStart.
            if state.meeting.open {
                return effects;
            }
            // Fresh session: any stale telemetry/draft is dropped, and the
            // streaming recorder starts immediately on open. The phase is
            // `Starting` until the runtime confirms the stream is live.
            state.meeting.reset();
            state.meeting.open = true;
            state.meeting.phase = MeetingPhase::Starting;
            state.media_request_seq += 1;
            let stem = format!("meeting-{}", uuid::Uuid::now_v7());
            effects.push(AppEffect::Capture(CaptureEffect::MediaMeetingStart {
                stem,
            }));
            debug!("meeting recorder overlay opened");
        }
        CaptureMessage::CloseMeetingRecorder => {
            if state.meeting.phase == MeetingPhase::Starting {
                // The start handshake hasn't confirmed yet: defer the
                // discard until `MeetingRecordingStarted` lands — a stop
                // emitted now would race the start.
                state.meeting.reset();
                state.meeting.pending_discard_on_start = true;
                debug!("meeting close during start deferred the discard");
                return effects;
            }
            if state.meeting.phase == MeetingPhase::Stopping {
                // A stop is already in flight: the overlay stays up so the
                // markers/title survive until `MeetingRecordingStopped`
                // commits.
                debug!("meeting close ignored while stopping");
                return effects;
            }
            if state.meeting.recording_active() {
                if state.meeting.elapsed_ms > MEETING_ESC_DISCARD_THRESHOLD_MS {
                    // A real take is never dropped by a close: the guarded
                    // close arms the inline two-step discard confirm
                    // (Cancel / Confirm discard) and keeps the overlay up —
                    // the user chooses Save or Discard.
                    state.meeting.confirm_discard = true;
                    debug!("meeting close armed the discard confirmation");
                    return effects;
                }
                effects.push(AppEffect::Capture(CaptureEffect::MediaMeetingStop {
                    discard: true,
                }));
            }
            state.meeting.reset();
            debug!("meeting overlay closed");
        }
        CaptureMessage::ToggleMeetingPause => match state.meeting.phase {
            MeetingPhase::Recording => {
                state.meeting.phase = MeetingPhase::Paused;
                // Reel inertia re-anchors: the reels coast 1→0 from the
                // live velocity over 250ms (v5 lock parity).
                state.meeting.reanchor_reel_ramp();
                effects.push(AppEffect::Capture(CaptureEffect::MediaMeetingPause));
                debug!("meeting recording paused");
            }
            MeetingPhase::Paused => {
                state.meeting.phase = MeetingPhase::Recording;
                // Resuming disarms any pending two-step discard confirm.
                state.meeting.confirm_discard = false;
                // Reel inertia re-anchors: spin-up eases from the live
                // velocity (a mid-coast resume never snaps).
                state.meeting.reanchor_reel_ramp();
                effects.push(AppEffect::Capture(CaptureEffect::MediaMeetingResume));
                debug!("meeting recording resumed");
            }
            MeetingPhase::Idle => {}
            // A start or stop handshake is in flight: pause toggling is a
            // no-op until the runtime settles the phase.
            MeetingPhase::Starting | MeetingPhase::Stopping => {}
        },
        CaptureMessage::AddMeetingMarker => {
            drop_meeting_marker(state);
        }
        CaptureMessage::TapeModeHotkey => {
            if state.meeting.recording_active() {
                // A take is live: same bare `[MM:SS]` marker drop as the
                // plain `M` hotkey.
                drop_meeting_marker(state);
            } else if !state.meeting.open
                // Rebind capture owns every key while a rebinding row is
                // armed: never open Tape Mode behind the Settings dialog.
                && state.hotkey_rebind.rebinding_hotkey.is_none()
                && state.hotkey_rebind.rebinding_global_hotkey.is_none()
            {
                // Clean slate: dismiss a non-recording Quick Capture /
                // Search modal so the deck never stacks on a half-filled
                // draft (a hold/long recording keeps its overlay).
                if state.quick_capture_open
                    && state.quick_capture.voice_mode == VoiceCaptureMode::Idle
                {
                    state.quick_capture_open = false;
                }
                if state.search_overlay.search_open {
                    close_search(state);
                }
                state.meeting.reset();
                state.meeting.open = true;
                state.meeting.phase = MeetingPhase::Starting;
                state.media_request_seq += 1;
                let stem = format!("meeting-{}", uuid::Uuid::now_v7());
                effects.push(AppEffect::Capture(CaptureEffect::MediaMeetingStart {
                    stem,
                }));
                debug!("tape mode opened via Ctrl+M");
            }
        }
        CaptureMessage::MeetingTitleChanged(title) => {
            state.meeting.title = title;
        }
        CaptureMessage::MeetingBodyChanged(body) => {
            state.meeting.body = body;
        }
        CaptureMessage::SaveMeetingRecording => {
            if !state.meeting.recording_active() {
                return effects;
            }
            // Saving disarms any pending two-step discard confirm.
            state.meeting.confirm_discard = false;
            // Freeze the session clock at the stop edge; the runtime returns
            // the kept draft through `MeetingRecordingStopped`. The overlay
            // stays up (`Stopping`) so markers/title survive until the
            // commit; the reels re-anchor so they coast 1→0 from the live
            // velocity to rest.
            state.meeting.phase = MeetingPhase::Stopping;
            state.meeting.reanchor_reel_ramp();
            effects.push(AppEffect::Capture(CaptureEffect::MediaMeetingStop {
                discard: false,
            }));
            debug!("meeting recording saved");
        }
        CaptureMessage::DiscardMeetingRecording => {
            if !state.meeting.recording_active() {
                return effects;
            }
            // Two-step guard: a take longer than the 5 s threshold arms an
            // inline confirmation instead of dropping the draft on the
            // first press; the second press (Confirm discard) executes.
            // Short accidental takes discard immediately.
            if state.meeting.elapsed_ms > MEETING_ESC_DISCARD_THRESHOLD_MS
                && !state.meeting.confirm_discard
            {
                state.meeting.confirm_discard = true;
                debug!("meeting discard confirmation armed");
                return effects;
            }
            state.meeting.confirm_discard = false;
            // The overlay stays up (`Stopping`) until `MeetingRecordingStopped`
            // commits the drop; the reels re-anchor to rest.
            state.meeting.phase = MeetingPhase::Stopping;
            state.meeting.reanchor_reel_ramp();
            effects.push(AppEffect::Capture(CaptureEffect::MediaMeetingStop {
                discard: true,
            }));
            debug!("meeting recording discarded");
        }
        CaptureMessage::CancelMeetingDiscard => {
            state.meeting.confirm_discard = false;
            debug!("meeting discard confirmation cancelled");
        }
        CaptureMessage::MeetingRecordingStarted(result) => match result {
            Ok(()) => {
                if !state.meeting.open {
                    // The overlay closed while the start handshake was in
                    // flight: honor the deferred discard now that the
                    // recorder is live (the session is already reset).
                    state.meeting.pending_discard_on_start = false;
                    effects.push(AppEffect::Capture(CaptureEffect::MediaMeetingStop {
                        discard: true,
                    }));
                    debug!("deferred start discard fired on a closed overlay");
                    return effects;
                }
                state.meeting.phase = MeetingPhase::Recording;
                state.status = "Recording tape".to_owned();
            }
            Err(reason) => {
                // A real startup failure is never silent: warn log + pinned
                // error toast + honest reset (the overlay closes with it).
                tracing::warn!(%reason, "tape recorder failed to start");
                show_error_toast(state, format!("Tape recording failed: {reason}"));
                state.meeting.reset();
                debug!("meeting recorder failed to start");
            }
        },
        CaptureMessage::MeetingRecordingStopped { result, discard } => {
            state.meeting.elapsed_ms = 0;
            state.meeting.rms = 0.0;
            if discard {
                state.meeting.reset();
                return effects;
            }
            let clip = match result {
                Ok(clip) => *clip,
                Err(err) => {
                    // A failed save is never silent: the user keeps the
                    // reason (a discard is an intentional drop — quiet).
                    show_error_toast(state, format!("Failed to save tape: {err}"));
                    state.meeting.reset();
                    return effects;
                }
            };
            let now = now_local();
            // Markers only: the body (with bare `[MM:SS]` lines) is
            // preserved verbatim; the transcript arrives later via the AI
            // pipeline.
            let note = state.meeting.body.trim().to_owned();
            let title = {
                let typed = state.meeting.title.trim().to_owned();
                if typed.is_empty() {
                    TAPE_CAPTURE_TITLE.to_owned()
                } else {
                    typed
                }
            };
            let id = new_local_id();
            // Pre-AI placeholder summary: free-text lines only — bare
            // `[MM:SS]` stamps and legacy labelled marker lines never leak
            // into the summary (the AI transcript arrives later); a
            // marker-only take falls back to the title.
            let summary = {
                let free_text: Vec<&str> = note
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty() && !is_body_marker_line(line))
                    .collect();
                if free_text.is_empty() {
                    title.clone()
                } else {
                    free_text.join(" ").chars().take(60).collect()
                }
            };
            let capture = Capture {
                id: id.clone(),
                kind: CaptureKind::Voice,
                title,
                summary,
                body: note.clone(),
                audio_duration: Some(format_duration_ms(clip.duration_ms)),
                image_caption: None,
                image_asset: None,
                audio_path: Some(clip.path.clone()),
                transcript: None,
                ai_status: AI_STATUS_PROCESSING.to_owned(),
                ai_discarded_image: false,
                tags: vec![TAPE_TAG.to_owned()],
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: format_created_label(now, now),
                created_at: Some(format_local_iso(now)),
                deleted_at: None,
            };
            state.captures.push(capture.clone());
            effects.push(AppEffect::Capture(CaptureEffect::StoreSaveCapture {
                capture: Box::new(capture),
            }));
            state.selected_capture = Some(id.clone());
            super::reset_inspector_disclosure(state, &mut effects);
            state.meeting.reset();
            effects.push(AppEffect::Ai(AiEffect::AiProcessCapture {
                capture_id: id,
                text: note,
                image_path: None,
                audio_path: Some(clip.path),
                config: Box::new(state.managed_ai.ai_config.clone()),
                managed: Box::new(state.managed_ai.config.clone()),
                is_meeting: true,
                existing_transcript: None,
                tape_kind_default: state.tape_kind_default,
                tape_diarization_enabled: state.tape_diarization_enabled,
            }));
            debug!("tape recording stopped: tape capture queued for AI");
        }
        CaptureMessage::AudioSeekRelativeMs { delta_ms } => {
            if !state.audio_playback.is_active() || state.audio_playback.duration_ms == 0 {
                return effects;
            }
            let max_ms = state.audio_playback.duration_ms as i64;
            let current = state.audio_playback.position_ms as i64;
            let target = (current.saturating_add(delta_ms)).clamp(0, max_ms) as u64;
            state.audio_playback.position_ms = target;
            effects.push(AppEffect::Capture(CaptureEffect::MediaAudioSeekMs {
                position_ms: target,
            }));
        }
        CaptureMessage::AudioSeekToMs {
            capture_id,
            position_ms,
            auto_play,
        } => {
            // Clickable `[MM:SS]` marker: seek the loaded memo when it is
            // the same capture, else open it at the marker position.
            // `auto_play = false` is seek-only: a loaded player keeps its
            // play state and an unloaded memo opens paused at the stamp.
            let path = state
                .captures
                .iter()
                .find(|capture| capture.id == capture_id)
                .and_then(|capture| capture.audio_path.clone());
            let Some(path) = path else {
                return effects;
            };
            if state.audio_playback.capture_id.as_deref() == Some(capture_id.as_str())
                && state.audio_playback.is_active()
            {
                let was_paused = !state.audio_playback.playing;
                state.audio_playback.position_ms = position_ms;
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioSeekMs {
                    position_ms,
                }));
                if auto_play && was_paused {
                    state.audio_playback.playing = true;
                    effects.push(AppEffect::Capture(CaptureEffect::MediaAudioResume));
                }
                debug!(position_ms, auto_play, "voice memo seeked to marker");
            } else {
                if state.audio_playback.is_active() {
                    effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
                }
                state.audio_playback.clear();
                state.audio_playback.capture_id = Some(capture_id);
                state.audio_playback.path = Some(path.clone());
                state.audio_playback.playing = auto_play;
                state.audio_playback.position_ms = position_ms;
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioPlayAt {
                    path,
                    start_position_ms: position_ms,
                    auto_play,
                }));
                debug!(position_ms, auto_play, "voice memo opened at marker");
            }
        }
        _ => return Vec::new(),
    }
    effects
}
