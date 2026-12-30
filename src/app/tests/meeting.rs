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
    // The overlay stays up (`Stopping`) until the commit lands.
    assert_eq!(state.meeting.phase, MeetingPhase::Stopping);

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
    assert_eq!(state.meeting.phase, MeetingPhase::Stopping);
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
    assert_eq!(state.meeting.phase, MeetingPhase::Stopping);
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
fn marker_drops_arm_the_deck_pulse_and_every_reset_clears_it() {
    // A landed marker stamps the wall-clock pulse start (the deck's
    // 50ms-attack / 750ms-exit marker glow envelope).
    let mut state = recording_state(10_000);
    assert!(state.meeting.marker_pulse_started.is_none());
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AddMeetingMarker),
    );
    assert!(state.meeting.marker_pulse_started.is_some());

    // An idle session drops the marker AND never arms the pulse.
    let mut idle = boot();
    update_with_effects(
        &mut idle,
        AppMessage::Capture(CaptureMessage::AddMeetingMarker),
    );
    assert!(idle.meeting.marker_pulse_started.is_none());

    // The save hand-off resets the session, clearing the pulse.
    let mut saving = recording_state(30_000);
    update_with_effects(
        &mut saving,
        AppMessage::Capture(CaptureMessage::AddMeetingMarker),
    );
    assert!(saving.meeting.marker_pulse_started.is_some());
    update_with_effects(
        &mut saving,
        AppMessage::Capture(CaptureMessage::SaveMeetingRecording),
    );
    update_with_effects(
        &mut saving,
        AppMessage::Capture(CaptureMessage::MeetingRecordingStopped {
            result: Ok(Box::new(RecordedVoiceClip {
                path: "/tmp/tape.wav".to_owned(),
                duration_ms: 30_000,
            })),
            discard: false,
        }),
    );
    assert!(saving.meeting.marker_pulse_started.is_none());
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
    // Idle player: open the memo AT the marker position, paused (the
    // seek-only marker path never auto-plays).
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioSeekToMs {
            capture_id: "cap-meet".to_owned(),
            position_ms: 12_000,
            auto_play: false,
        }),
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Capture(CaptureEffect::MediaAudioPlayAt {
            start_position_ms: 12_000,
            auto_play: false,
            ..
        })
    )));
    assert_eq!(state.audio_playback.position_ms, 12_000);
    assert!(!state.audio_playback.is_playing());

    // Loaded player for the same capture: a live absolute seek that keeps
    // the paused player paused.
    state.audio_playback.capture_id = Some("cap-meet".to_owned());
    state.audio_playback.path = Some("/tmp/meeting.wav".to_owned());
    state.audio_playback.duration_ms = 90_000;
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioSeekToMs {
            capture_id: "cap-meet".to_owned(),
            position_ms: 45_000,
            auto_play: false,
        }),
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Capture(CaptureEffect::MediaAudioSeekMs {
            position_ms: 45_000
        })
    )));
    assert_eq!(state.audio_playback.position_ms, 45_000);
    assert!(
        !fx.iter()
            .any(|effect| matches!(effect, AppEffect::Capture(CaptureEffect::MediaAudioResume))),
        "seek-only marker taps never resume playback"
    );
}

#[test]
fn velocity_ramps_mirror_the_mobile_lock() {
    use crate::app::meeting::{TAPE_COAST_STOP_MS, TAPE_SPIN_UP_MS, tape_velocity_at};
    // Spin-up 0→1 over 180ms, coast 1→0 over 250ms (ease-out cubic).
    assert_eq!(tape_velocity_at(0.0, TAPE_SPIN_UP_MS, 0.0, 1.0), 0.0);
    assert_eq!(
        tape_velocity_at(TAPE_SPIN_UP_MS, TAPE_SPIN_UP_MS, 0.0, 1.0),
        1.0
    );
    assert_eq!(tape_velocity_at(0.0, TAPE_COAST_STOP_MS, 1.0, 0.0), 1.0);
    assert_eq!(
        tape_velocity_at(TAPE_COAST_STOP_MS, TAPE_COAST_STOP_MS, 1.0, 0.0),
        0.0
    );
    // Midpoints: easeOutCubic(0.5) = 0.875, mirrored for the coast.
    assert!(
        (tape_velocity_at(TAPE_SPIN_UP_MS / 2.0, TAPE_SPIN_UP_MS, 0.0, 1.0) - 0.875).abs() < 1e-5
    );
    assert!(
        (tape_velocity_at(TAPE_COAST_STOP_MS / 2.0, TAPE_COAST_STOP_MS, 1.0, 0.0) - 0.125).abs()
            < 1e-5
    );
    // Past the ramp the velocity holds at the target (no overshoot), and an
    // interrupted ramp eases from the live velocity, never a snap.
    assert_eq!(tape_velocity_at(900.0, TAPE_SPIN_UP_MS, 0.0, 1.0), 1.0);
    assert_eq!(tape_velocity_at(900.0, TAPE_COAST_STOP_MS, 0.4, 0.0), 0.0);
    assert_eq!(tape_velocity_at(0.0, TAPE_SPIN_UP_MS, 0.4, 1.0), 0.4);
}

#[test]
fn reel_physics_spin_up_is_26_rpm_with_asymmetric_takeup() {
    use crate::app::meeting::{
        TAPE_SUPPLY_DEG_PER_SEC, TAPE_TAKEUP_DEG_PER_SEC, TAPE_TAKEUP_MULTIPLIER,
    };
    // 26 RPM supply (156°/s ÷ 6 = RPM), 1.12x take-up (174.72°/s).
    assert_eq!(TAPE_SUPPLY_DEG_PER_SEC / 6.0, 26.0);
    assert!((TAPE_TAKEUP_DEG_PER_SEC - 174.72).abs() < 1e-4);
    assert_eq!(TAPE_TAKEUP_MULTIPLIER, 1.12);

    let mut state = recording_state(0);
    // Spin-up: 30 frames of 6ms = the 180ms ramp → velocity lands exactly 1.
    for _ in 0..30 {
        state.meeting.step_tape_reels(0.006, true);
    }
    assert!((state.meeting.reel_velocity - 1.0).abs() < 1e-6);
    assert!(state.meeting.needs_animation_frame());
    // The take-up reel spins exactly 1.12x the supply: both start at 0 and
    // every step adds 1.12x the supply step (no wrap inside 180ms).
    let ratio = state.meeting.right_angle_deg / state.meeting.left_angle_deg;
    assert!((ratio - 1.12).abs() < 1e-3, "take-up ratio {ratio}");
}

#[test]
fn pause_coasts_the_reels_to_rest_and_releases_the_frame_gate() {
    let mut state = recording_state(0);
    for _ in 0..30 {
        state.meeting.step_tape_reels(0.006, true);
    }
    // Pause via the handler: the phase flips and the ramp re-anchors from
    // the live velocity (the coast starts where the spin-up left off).
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleMeetingPause),
    );
    assert_eq!(state.meeting.phase, MeetingPhase::Paused);
    assert!(
        state.meeting.needs_animation_frame(),
        "coasting still animates"
    );
    // Coast-to-stop: the 250ms ramp lands the velocity exactly at 0.
    for _ in 0..50 {
        state.meeting.step_tape_reels(0.006, false);
    }
    assert_eq!(state.meeting.reel_velocity, 0.0);
    assert!(!state.meeting.needs_animation_frame());
    // At rest the reels freeze: further stepping never moves the angles.
    let (left, right) = (state.meeting.left_angle_deg, state.meeting.right_angle_deg);
    state.meeting.step_tape_reels(0.006, false);
    assert_eq!(state.meeting.left_angle_deg, left);
    assert_eq!(state.meeting.right_angle_deg, right);
    assert!(!state.meeting.needs_animation_frame());
}

#[test]
fn an_interrupted_ramp_eases_from_the_live_velocity_never_a_snap() {
    let mut state = recording_state(0);
    // Spin up for only 60ms of the 180ms ramp — velocity is mid-ramp.
    for _ in 0..10 {
        state.meeting.step_tape_reels(0.006, true);
    }
    let mid = state.meeting.reel_velocity;
    assert!(mid > 0.0 && mid < 1.0);
    // A re-anchor holds the velocity on the first frame (dt 0), then eases.
    state.meeting.reanchor_reel_ramp();
    state.meeting.step_tape_reels(0.0, false);
    assert!((state.meeting.reel_velocity - mid).abs() < 1e-6);
}

#[test]
fn reanchor_clears_the_frame_stamp_so_a_resumed_ramp_never_jumps() {
    let mut state = MeetingState::default();
    state.step_tape_reels(0.016, true);
    assert!(state.last_anim_frame.is_some());
    state.reanchor_reel_ramp();
    // The stale frame stamp is dropped with the ramp: the next tick after a
    // post-idle resume computes a zero dt instead of a huge wall-clock jump.
    assert!(state.last_anim_frame.is_none());
    assert!(state.reel_ramp_ms.is_none());
}

#[test]
fn close_past_the_threshold_arms_the_confirm_instead_of_ignoring() {
    // Deep-sweep fix: the guarded close (×) past the 5s threshold arms the
    // inline two-step discard confirm and keeps the overlay up — the user
    // chooses Save or Discard; a silent no-op close is retired.
    let mut state = recording_state(5_001);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::CloseMeetingRecorder),
    );
    assert!(fx.is_empty(), "arming the confirm emits nothing");
    assert!(state.meeting.confirm_discard);
    assert!(state.meeting.open, "the overlay stays up");
    assert_eq!(state.meeting.phase, MeetingPhase::Recording);
    // Confirm discard then executes the drop.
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
    // Below the threshold a close stays a quiet immediate drop.
    let mut state = recording_state(1_000);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::CloseMeetingRecorder),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::MediaMeetingStop {
            discard: true
        })]
    );
    assert!(!state.meeting.confirm_discard);
    assert!(!state.meeting.open);
}

#[test]
fn a_failed_save_toasts_the_reason_and_marker_only_summaries_stay_clean() {
    // Deep-sweep fix: a failed keep is never silent.
    let mut state = recording_state(30_000);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::MeetingRecordingStopped {
            result: Err("disk full".to_owned()),
            discard: false,
        }),
    );
    assert!(fx.is_empty());
    let toast = state.toast.expect("the failed save surfaces a toast");
    assert_eq!(toast.text, "Failed to save tape: disk full");
    assert_eq!(toast.tone, ToastTone::Error);

    // The pre-AI placeholder summary strips bare marker lines; a
    // marker-only take falls back to the title.
    let mut state = recording_state(30_000);
    state.meeting.body = "[00:12]\n[01:05]\n".to_owned();
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SaveMeetingRecording),
    );
    update_with_effects(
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
    assert_eq!(capture.summary, capture.title);
}

#[test]
fn the_marker_pulse_window_keeps_frames_alive_and_expires_at_800ms() {
    let mut state = recording_state(10_000);
    state.meeting.phase = MeetingPhase::Paused;
    assert!(!state.meeting.needs_animation_frame());
    // A landed marker arms the wall-clock pulse: the frame gate stays alive
    // (the envelope renders) even while the take is paused.
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AddMeetingMarker),
    );
    assert!(state.meeting.needs_animation_frame());
    // Past the 800ms window the gate releases (settled → 0% idle CPU).
    state.meeting.marker_pulse_started = Some(
        std::time::Instant::now()
            .checked_sub(std::time::Duration::from_millis(900))
            .expect("the monotonic clock is older than 900ms"),
    );
    assert!(!state.meeting.needs_animation_frame());
}

#[test]
fn ctrl_m_hotkey_opens_tape_mode_when_closed() {
    // Closed session: the context hotkey mounts the deck, dismissing the
    // non-recording Quick Capture / Search modals for a clean slate.
    let mut state = boot();
    state.quick_capture_open = true;
    state.search_overlay.search_open = true;
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::TapeModeHotkey),
    );
    assert!(state.meeting.open);
    assert_eq!(state.meeting.phase, MeetingPhase::Starting);
    assert!(
        !state.quick_capture_open,
        "the idle Quick Capture modal closes"
    );
    assert!(!state.search_overlay.search_open, "Search closes clean");
    assert_eq!(fx.len(), 1);
    assert!(matches!(
        &fx[0],
        AppEffect::Capture(CaptureEffect::MediaMeetingStart { stem }) if stem.starts_with("meeting-")
    ));
}

#[test]
fn ctrl_m_hotkey_drops_a_marker_while_recording_and_spares_live_voice_capture() {
    // A live take: the hotkey drops the bare `[MM:SS]` marker, never
    // re-opens, and flashes the deck glow envelope.
    let mut state = recording_state(65_000);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::TapeModeHotkey),
    );
    assert!(fx.is_empty());
    assert_eq!(state.meeting.body, "[00:12] kickoff\n[01:05]");
    assert!(state.meeting.marker_pulse_started.is_some());

    // A hold-recording Quick Capture overlay is never dismissed behind
    // the deck: the hotkey still opens Tape, the voice overlay survives.
    let mut voice = boot();
    voice.quick_capture_open = true;
    voice.quick_capture.voice_mode = VoiceCaptureMode::HoldRecording;
    update_with_effects(
        &mut voice,
        AppMessage::Capture(CaptureMessage::TapeModeHotkey),
    );
    assert!(voice.meeting.open);
    assert!(
        voice.quick_capture_open,
        "the hold recording overlay survives"
    );
}

#[test]
fn open_while_starting_or_recording_is_a_noop() {
    // Start handshake in flight: a second open is a no-op — no reset, no
    // duplicate MediaMeetingStart; the draft telemetry survives verbatim.
    let mut state = boot();
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::OpenMeetingRecorder),
    );
    state.meeting.body = "[00:03] intro\n".to_owned();
    state.meeting.elapsed_ms = 3_000;
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::OpenMeetingRecorder),
    );
    assert!(fx.is_empty(), "the second open emits nothing");
    assert_eq!(state.meeting.phase, MeetingPhase::Starting);
    assert_eq!(state.meeting.elapsed_ms, 3_000);
    assert_eq!(state.meeting.body, "[00:03] intro\n");

    // Live recording: the same guard keeps the take intact — phase, clock,
    // and body are preserved untouched.
    let mut live = recording_state(65_000);
    let fx = update_with_effects(
        &mut live,
        AppMessage::Capture(CaptureMessage::OpenMeetingRecorder),
    );
    assert!(fx.is_empty());
    assert_eq!(live.meeting.phase, MeetingPhase::Recording);
    assert_eq!(live.meeting.elapsed_ms, 65_000);
    assert_eq!(live.meeting.body, "[00:12] kickoff\n");
}

#[test]
fn ctrl_m_during_hotkey_rebind_captures_combo_instead_of_opening_tape() {
    // A rebind row owns every key while armed: Ctrl+M must not open Tape
    // Mode behind the Settings dialog — the capture row stays armed and
    // keeps waiting for the real combo.
    let mut state = boot();
    state.hotkey_rebind.rebinding_hotkey = Some(HotkeyAction::Search);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::TapeModeHotkey),
    );
    assert!(fx.is_empty(), "the hotkey is swallowed by the rebind row");
    assert!(!state.meeting.open);
    assert_eq!(state.meeting.phase, MeetingPhase::Idle);
    assert_eq!(
        state.hotkey_rebind.rebinding_hotkey,
        Some(HotkeyAction::Search),
        "the rebind capture survives for the real combo"
    );

    // The global rebind capture arm behaves the same.
    let mut global = boot();
    global.hotkey_rebind.rebinding_global_hotkey = Some(GlobalHotkeyAction::Capture);
    let fx = update_with_effects(
        &mut global,
        AppMessage::Capture(CaptureMessage::TapeModeHotkey),
    );
    assert!(fx.is_empty());
    assert!(!global.meeting.open);
    assert_eq!(
        global.hotkey_rebind.rebinding_global_hotkey,
        Some(GlobalHotkeyAction::Capture)
    );
}

#[test]
fn closing_during_start_defers_the_discard_until_the_start_confirms() {
    let mut state = boot();
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::OpenMeetingRecorder),
    );
    assert_eq!(state.meeting.phase, MeetingPhase::Starting);
    // Close mid-start: no stop may race the handshake, so the discard is
    // deferred and the overlay unmounts immediately.
    let fx = update_with_effects(&mut state, AppMessage::CloseOverlay);
    assert!(fx.is_empty(), "the deferred close emits nothing yet");
    assert!(!state.meeting.open);
    assert!(state.meeting.pending_discard_on_start);
    // The start confirmation lands on the closed overlay: the deferred
    // discard fires now and the flag is consumed.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::MeetingRecordingStarted(Ok(()))),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::MediaMeetingStop {
            discard: true
        })]
    );
    assert!(!state.meeting.pending_discard_on_start);
}

#[test]
fn handshakes_never_look_live_to_the_save_discard_marker_gates() {
    // Starting: the stream is still being built — save/discard/marker/
    // hotkey are all no-ops (no stop may race the start handshake, no
    // marker may land before the stream is live).
    let mut state = boot();
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::OpenMeetingRecorder),
    );
    assert_eq!(state.meeting.phase, MeetingPhase::Starting);
    state.meeting.body = "[00:02] keep\n".to_owned();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SaveMeetingRecording),
    );
    assert!(fx.is_empty(), "no stop may race the start handshake");
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DiscardMeetingRecording),
    );
    assert!(fx.is_empty());
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AddMeetingMarker),
    );
    assert!(
        fx.is_empty(),
        "no marker may land before the stream is live"
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::TapeModeHotkey),
    );
    assert!(fx.is_empty());
    assert_eq!(state.meeting.phase, MeetingPhase::Starting);
    assert_eq!(state.meeting.body, "[00:02] keep\n");

    // Stopping: the stop is already in flight — nothing re-fires a stop,
    // arms a discard, or drops a stray marker until the commit lands.
    let mut stopping = recording_state(9_000);
    update_with_effects(
        &mut stopping,
        AppMessage::Capture(CaptureMessage::SaveMeetingRecording),
    );
    assert_eq!(stopping.meeting.phase, MeetingPhase::Stopping);
    let fx = update_with_effects(
        &mut stopping,
        AppMessage::Capture(CaptureMessage::SaveMeetingRecording),
    );
    assert!(fx.is_empty(), "no duplicate stop while stopping");
    let fx = update_with_effects(
        &mut stopping,
        AppMessage::Capture(CaptureMessage::DiscardMeetingRecording),
    );
    assert!(fx.is_empty());
    let fx = update_with_effects(
        &mut stopping,
        AppMessage::Capture(CaptureMessage::AddMeetingMarker),
    );
    assert!(fx.is_empty(), "no stray marker while stopping");
    let fx = update_with_effects(
        &mut stopping,
        AppMessage::Capture(CaptureMessage::TapeModeHotkey),
    );
    assert!(fx.is_empty());
    assert_eq!(stopping.meeting.phase, MeetingPhase::Stopping);
}

#[test]
fn stopping_makes_the_close_paths_no_ops_until_the_commit() {
    let mut state = recording_state(30_000);
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::MeetingTitleChanged("Standup".to_owned())),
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
    assert_eq!(state.meeting.phase, MeetingPhase::Stopping);
    // Esc and the header × are no-ops while the stop is in flight: the
    // markers/title survive until `MeetingRecordingStopped` commits.
    let fx = update_with_effects(&mut state, AppMessage::CloseOverlay);
    assert!(fx.is_empty(), "Esc during stopping is a no-op");
    assert!(state.meeting.open);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::CloseMeetingRecorder),
    );
    assert!(fx.is_empty(), "the header close during stopping is a no-op");
    assert_eq!(state.meeting.title, "Standup");
    assert_eq!(state.meeting.body, "[00:12] kickoff\n");
    // The commit closes the overlay for real and creates the tape capture.
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::MeetingRecordingStopped {
            result: Ok(Box::new(RecordedVoiceClip {
                path: "/tmp/tape.wav".to_owned(),
                duration_ms: 30_000,
            })),
            discard: false,
        }),
    );
    assert!(!state.meeting.open);
    assert_eq!(state.meeting, MeetingState::default());
    let capture = state.captures.last().expect("tape capture created");
    assert_eq!(capture.title, "Standup");
}

#[test]
fn start_failure_pins_an_error_toast_and_resets_the_session() {
    let mut state = boot();
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::OpenMeetingRecorder),
    );
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::MeetingRecordingStarted(Err(
            "no input device".to_owned(),
        ))),
    );
    assert_eq!(state.meeting, MeetingState::default());
    let toast = state.toast.expect("the start failure pins an error toast");
    assert_eq!(toast.text, "Tape recording failed: no input device");
    assert_eq!(toast.tone, ToastTone::Error);
    assert!(toast.is_pinned());
}

#[test]
fn duplicate_marker_while_paused_is_ignored() {
    let mut state = boot();
    state.meeting.open = true;
    state.meeting.phase = MeetingPhase::Paused;
    state.meeting.elapsed_ms = 9_000;
    state.meeting.body.clear();

    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AddMeetingMarker),
    );
    assert_eq!(state.meeting.body, "[00:09]");
    assert!(state.meeting.marker_pulse_started.is_some());

    let earlier_pulse = std::time::Instant::now() - std::time::Duration::from_millis(250);
    state.meeting.marker_pulse_started = Some(earlier_pulse);

    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AddMeetingMarker),
    );
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::TapeModeHotkey),
    );
    state.meeting.elapsed_ms = 9_400;
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AddMeetingMarker),
    );
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::TapeModeHotkey),
    );

    assert_eq!(state.meeting.body, "[00:09]");
    assert_eq!(state.meeting.marker_pulse_started, Some(earlier_pulse));
}
