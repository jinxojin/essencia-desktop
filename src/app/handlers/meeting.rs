//! Layer 1 — Tape Mode session messages (mobile ADR-0111 parity, Tape Mode
//! slice 4 rebrand): the overlay open/close guard, pause/resume, `[MM:SS]`
//! markers, and the save/discard hand-off into the tape capture +
//! Map-Reduce AI queue.

use super::super::*;
use crate::services::ai_meeting::TAPE_TAG;

/// Esc never silently drops a take longer than this: a close request while
/// a recording is live past the threshold is ignored (the user must Save or
/// Discard explicitly). Shorter accidental takes may be dropped.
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
            | CaptureMessage::MeetingTitleChanged(_)
            | CaptureMessage::MeetingBodyChanged(_)
            | CaptureMessage::SaveMeetingRecording
            | CaptureMessage::DiscardMeetingRecording
            | CaptureMessage::CancelMeetingDiscard
            | CaptureMessage::MeetingRecordingStarted(_)
            | CaptureMessage::MeetingRecordingStopped { .. }
            | CaptureMessage::AudioSeekToMs { .. }
    )
}

pub(super) fn update(state: &mut AppState, message: CaptureMessage) -> Vec<AppEffect> {
    let mut effects = Vec::new();
    match message {
        CaptureMessage::OpenMeetingRecorder => {
            // Fresh session: any stale telemetry/draft is dropped, and the
            // streaming recorder starts immediately on open.
            state.meeting.reset();
            state.meeting.open = true;
            state.media_request_seq += 1;
            let stem = format!("meeting-{}", uuid::Uuid::now_v7());
            effects.push(AppEffect::Capture(CaptureEffect::MediaMeetingStart {
                stem,
            }));
            debug!("meeting recorder overlay opened");
        }
        CaptureMessage::CloseMeetingRecorder => {
            if state.meeting.recording_active() {
                if state.meeting.elapsed_ms > MEETING_ESC_DISCARD_THRESHOLD_MS {
                    // A real take is never silently discarded: Esc is
                    // ignored and the user must Save or Discard.
                    debug!("meeting close ignored: active recording protected");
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
                effects.push(AppEffect::Capture(CaptureEffect::MediaMeetingPause));
                debug!("meeting recording paused");
            }
            MeetingPhase::Paused => {
                state.meeting.phase = MeetingPhase::Recording;
                // Resuming disarms any pending two-step discard confirm.
                state.meeting.confirm_discard = false;
                effects.push(AppEffect::Capture(CaptureEffect::MediaMeetingResume));
                debug!("meeting recording resumed");
            }
            MeetingPhase::Idle => {}
        },
        CaptureMessage::AddMeetingMarker => {
            if state.meeting.recording_active() {
                meeting::insert_body_marker(&mut state.meeting.body, state.meeting.elapsed_ms);
                debug!(
                    elapsed_ms = state.meeting.elapsed_ms,
                    "meeting marker added"
                );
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
            // the kept draft through `MeetingRecordingStopped`.
            state.meeting.phase = MeetingPhase::Idle;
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
            state.meeting.phase = MeetingPhase::Idle;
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
                state.meeting.phase = MeetingPhase::Recording;
                state.status = "Recording tape".to_owned();
            }
            Err(reason) => {
                state.meeting.reset();
                state.status = format!("Tape recording failed: {reason}");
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
            let Ok(clip) = result else {
                state.meeting.reset();
                return effects;
            };
            let clip = *clip;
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
            let summary = if note.is_empty() {
                title.clone()
            } else {
                note.chars().take(60).collect()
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
            state.meeting.reset();
            effects.push(AppEffect::Ai(AiEffect::AiProcessCapture {
                capture_id: id,
                text: note,
                image_path: None,
                audio_path: Some(clip.path),
                config: Box::new(state.managed_ai.ai_config.clone()),
                managed: Box::new(state.managed_ai.config.clone()),
                is_meeting: true,
            }));
            debug!("tape recording stopped: tape capture queued for AI");
        }
        CaptureMessage::AudioSeekToMs {
            capture_id,
            position_ms,
        } => {
            // Clickable `[MM:SS]` marker: seek the loaded memo when it is
            // the same capture, else open it at the marker position.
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
                state.audio_playback.position_ms = position_ms;
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioSeekMs {
                    position_ms,
                }));
                debug!(position_ms, "voice memo seeked to marker");
            } else {
                if state.audio_playback.is_active() {
                    effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
                }
                state.audio_playback.clear();
                state.audio_playback.capture_id = Some(capture_id);
                state.audio_playback.path = Some(path.clone());
                state.audio_playback.playing = true;
                state.audio_playback.position_ms = position_ms;
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioPlayAt {
                    path,
                    start_position_ms: position_ms,
                }));
                debug!(position_ms, "voice memo opened at marker");
            }
        }
        _ => return Vec::new(),
    }
    effects
}
