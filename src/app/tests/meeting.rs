//! Layer 1 — Tape Mode session tests (mobile ADR-0111 parity, Tape Mode
//! slice 4 rebrand): open guard, pause/resume, pure `[MM:SS]` marker
//! gating, the Esc discard-protection rule, the canonical `tape` tag save
//! hand-off into the Map-Reduce queue, and the tape filter's dual-spelling
//! compatibility.

use super::*;
use crate::services::ai_meeting::TAPE_TAG;

/// A session with a live recording `elapsed_ms` deep.
fn recording_state(elapsed_ms: u64) -> AppState {
    let mut state = boot();
    state.meeting.open = true;
    state.meeting.phase = MeetingPhase::Recording;
    state.meeting.elapsed_ms = elapsed_ms;
    state.meeting.rms = 0.4;
    state.meeting.body = "[00:12] kickoff\n".to_owned();
    state
}

#[test]
fn open_starts_the_streaming_recorder_and_mounts_the_overlay() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::OpenMeetingRecorder),
    );
    assert!(state.meeting.open);
    assert_eq!(fx.len(), 1);
    assert!(matches!(
        &fx[0],
        AppEffect::Capture(CaptureEffect::MediaMeetingStart { stem }) if stem.starts_with("meeting-")
    ));
    // The runtime reply flips the phase once the device is live.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::MeetingRecordingStarted(Ok(()))),
    );
    assert_eq!(state.meeting.phase, MeetingPhase::Recording);
}

#[test]
fn start_failure_resets_the_session_honestly() {
    let mut state = recording_state(1_000);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::MeetingRecordingStarted(Err(
            "no input device".to_owned(),
        ))),
    );
    assert_eq!(state.meeting, MeetingState::default());
}

#[test]
fn pause_toggle_maps_to_pause_and_resume_effects() {
    let mut state = recording_state(2_000);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleMeetingPause),
    );
    assert_eq!(state.meeting.phase, MeetingPhase::Paused);
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::MediaMeetingPause)]
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleMeetingPause),
    );
    assert_eq!(state.meeting.phase, MeetingPhase::Recording);
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::MediaMeetingResume)]
    );
}

#[test]
fn markers_only_land_while_a_recording_is_active() {
    let mut idle = boot();
    update_with_effects(
        &mut idle,
        AppMessage::Capture(CaptureMessage::AddMeetingMarker),
    );
    assert!(
        idle.meeting.body.is_empty(),
        "idle session drops the marker"
    );

    let mut state = recording_state(65_000);
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AddMeetingMarker),
    );
    // Tape Mode slice 3: the new marker is a bare `[MM:SS]` line — no
    // trailing space, no label; the legacy seeded line survives verbatim.
    assert_eq!(state.meeting.body, "[00:12] kickoff\n[01:05]");
}

#[test]
fn esc_never_silently_discards_a_take_older_than_five_seconds() {
    let mut state = recording_state(5_001);
    let fx = update_with_effects(&mut state, AppMessage::CloseOverlay);
    assert!(fx.is_empty(), "the guarded close emits nothing");
    assert!(state.meeting.open, "the overlay stays up");
    assert_eq!(state.meeting.phase, MeetingPhase::Recording);

    // A shorter accidental take may be dropped by the close.
    let mut short = recording_state(4_999);
    let fx = update_with_effects(&mut short, AppMessage::CloseOverlay);
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::MediaMeetingStop {
            discard: true
        })]
    );
    assert!(!short.meeting.open);
    assert_eq!(short.meeting, MeetingState::default());
}

#[test]
fn save_queues_the_meeting_capture_for_map_reduce_processing() {
    let mut state = recording_state(90_000);
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::MeetingTitleChanged(
            "Roadmap sync".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SaveMeetingRecording),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::MediaMeetingStop {
            discard: false
        })]
    );
    assert_eq!(state.meeting.phase, MeetingPhase::Idle);

    // The kept draft becomes a canonical `tape`-tagged capture in
    // processing (Tape Mode slice 1: the legacy `meeting` spelling is
    // never forced onto new runs).
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::MeetingRecordingStopped {
            result: Ok(Box::new(RecordedVoiceClip {
                path: "/tmp/meeting.wav".to_owned(),
                duration_ms: 90_000,
            })),
            discard: false,
        }),
    );
    let capture = state.captures.last().expect("tape capture created");
    assert_eq!(capture.title, "Roadmap sync");
    assert_eq!(capture.body, "[00:12] kickoff");
    assert_eq!(capture.tags, vec![TAPE_TAG.to_owned()]);
    assert_eq!(capture.ai_status, AI_STATUS_PROCESSING);
    assert_eq!(capture.audio_path.as_deref(), Some("/tmp/meeting.wav"));
    assert_eq!(state.meeting, MeetingState::default());
    assert!(
        fx.iter().any(|effect| matches!(
            effect,
            AppEffect::Ai(AiEffect::AiProcessCapture {
                is_meeting: true,
                ..
            })
        )),
        "the tape capture routes through the Map-Reduce pipeline"
    );
}

#[test]
fn discard_drops_the_draft_and_closes_the_overlay() {
    let mut state = recording_state(30_000);
    // A take past the threshold arms the confirm first; the second press
    // (Confirm discard) executes the drop.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DiscardMeetingRecording),
    );
    assert!(fx.is_empty(), "arming the confirm emits nothing");
    assert!(state.meeting.confirm_discard);
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DiscardMeetingRecording),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::MeetingRecordingStopped {
            result: Err("meeting recording discarded".to_owned()),
            discard: true,
        }),
    );
    assert!(fx.is_empty());
    assert_eq!(state.meeting, MeetingState::default());
    assert!(
        !state
            .captures
            .iter()
            .any(|c| c.tags.iter().any(|t| t == TAPE_TAG)),
        "a discarded take commits nothing tagged `tape`"
    );
}

#[test]
fn untitled_takes_save_with_the_tape_default_title() {
    // Tape Mode slice 4 rebrand: an untitled take saves as "Tape" with
    // the canonical `tape` tag.
    let mut state = recording_state(20_000);
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SaveMeetingRecording),
    );
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::MeetingRecordingStopped {
            result: Ok(Box::new(RecordedVoiceClip {
                path: "/tmp/tape.wav".to_owned(),
                duration_ms: 20_000,
            })),
            discard: false,
        }),
    );
    let capture = state.captures.last().expect("tape capture created");
    assert_eq!(capture.title, TAPE_CAPTURE_TITLE);
    assert_eq!(TAPE_CAPTURE_TITLE, "Tape");
    assert_eq!(capture.tags, vec![TAPE_TAG.to_owned()]);
}

#[test]
fn tape_filter_matches_both_spellings_and_stays_exclusive_with_kind() {
    let mut state = boot();
    let mut canonical = capture("cap-tape-canonical", "Canonical tape");
    canonical.tags = vec![TAPE_TAG.to_owned()];
    let mut legacy = capture("cap-tape-legacy", "Legacy meeting");
    legacy.tags = vec!["meeting".to_owned()];
    let plain = capture("cap-plain", "Plain note");
    state.captures.extend([canonical, legacy, plain]);

    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleLibraryTapeFilter),
    );
    assert!(state.library_tape_filter);
    let ids: Vec<&str> = library_filtered_captures(&state)
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert!(
        ids.contains(&"cap-tape-canonical"),
        "canonical tape tag matches"
    );
    assert!(
        ids.contains(&"cap-tape-legacy"),
        "legacy meeting tag matches"
    );
    assert!(!ids.contains(&"cap-plain"), "untagged capture stays out");
    assert_eq!(tape_capture_count(&state), 2);

    // The kind chip and the tape filter are mutually exclusive (mobile
    // LibraryScreen parity): picking a kind disarms the tape filter...
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectLibraryFilter(Some(CaptureKind::Note))),
    );
    assert!(!state.library_tape_filter);
    // ...and arming the tape filter clears the kind selection.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleLibraryTapeFilter),
    );
    assert!(state.library_tape_filter);
    assert!(state.library_filter.is_none());
}

#[test]
fn short_takes_discard_immediately_without_confirmation() {
    // The 5 s threshold is inclusive: exactly 5_000 ms still drops at once.
    let mut state = recording_state(5_000);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DiscardMeetingRecording),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::MediaMeetingStop {
            discard: true
        })]
    );
    assert!(!state.meeting.confirm_discard);
    assert_eq!(state.meeting.phase, MeetingPhase::Idle);
}

#[test]
fn takes_past_five_seconds_arm_a_two_step_discard_confirmation() {
    let mut state = recording_state(5_001);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DiscardMeetingRecording),
    );
    assert!(fx.is_empty(), "the first press only arms the confirm");
    assert!(state.meeting.confirm_discard);
    assert_eq!(
        state.meeting.phase,
        MeetingPhase::Recording,
        "take keeps running"
    );

    // The second press executes the drop and clears the armed flag.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DiscardMeetingRecording),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::MediaMeetingStop {
            discard: true
        })]
    );
    assert!(!state.meeting.confirm_discard);
    assert_eq!(state.meeting.phase, MeetingPhase::Idle);
}

#[test]
fn cancel_disarms_the_discard_confirmation_without_touching_the_take() {
    let mut state = recording_state(30_000);
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DiscardMeetingRecording),
    );
    assert!(state.meeting.confirm_discard);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::CancelMeetingDiscard),
    );
    assert!(fx.is_empty(), "cancel emits no media effect");
    assert!(!state.meeting.confirm_discard);
    assert_eq!(state.meeting.phase, MeetingPhase::Recording);
    assert_eq!(state.meeting.elapsed_ms, 30_000);
}

#[test]
fn save_and_resume_clear_an_armed_discard_confirmation() {
    // Save disarms: the pending confirm can never survive into the keep path.
    let mut state = recording_state(30_000);
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DiscardMeetingRecording),
    );
    assert!(state.meeting.confirm_discard);
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SaveMeetingRecording),
    );
    assert!(!state.meeting.confirm_discard);

    // Resume disarms: pausing then resuming cancels the pending confirm.
    let mut state = recording_state(30_000);
    state.meeting.phase = MeetingPhase::Paused;
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DiscardMeetingRecording),
    );
    assert!(state.meeting.confirm_discard);
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleMeetingPause),
    );
    assert!(!state.meeting.confirm_discard);
    assert_eq!(state.meeting.phase, MeetingPhase::Recording);
}

#[test]
fn marker_seek_opens_at_position_or_seeks_the_loaded_player() {
    let mut state = boot();
    state.captures.push(Capture {
        id: "cap-meet".to_owned(),
        kind: CaptureKind::Voice,
        title: "Meeting".to_owned(),
        summary: "Meeting".to_owned(),
        body: "[00:12] kickoff".to_owned(),
        audio_duration: Some("01:30".to_owned()),
        image_caption: None,
        image_asset: None,
        audio_path: Some("/tmp/meeting.wav".to_owned()),
        transcript: None,
        ai_status: AI_STATUS_PROCESSING.to_owned(),
        ai_discarded_image: false,
        tags: Vec::new(),
        links: Vec::new(),
        collection_ids: Vec::new(),
        related_ids: Vec::new(),
        created_label: "just now".to_owned(),
        created_at: None,
        deleted_at: None,
    });
    // Idle player: open the memo AT the marker position.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioSeekToMs {
            capture_id: "cap-meet".to_owned(),
            position_ms: 12_000,
        }),
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Capture(CaptureEffect::MediaAudioPlayAt {
            start_position_ms: 12_000,
            ..
        })
    )));
    assert_eq!(state.audio_playback.position_ms, 12_000);

    // Loaded player for the same capture: a live absolute seek.
    state.audio_playback.capture_id = Some("cap-meet".to_owned());
    state.audio_playback.path = Some("/tmp/meeting.wav".to_owned());
    state.audio_playback.duration_ms = 90_000;
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioSeekToMs {
            capture_id: "cap-meet".to_owned(),
            position_ms: 45_000,
        }),
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Capture(CaptureEffect::MediaAudioSeekMs {
            position_ms: 45_000
        })
    )));
    assert_eq!(state.audio_playback.position_ms, 45_000);
}
