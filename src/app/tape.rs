//! Layer 1 — Tape Mode session state (mobile ADR-0111 parity, Tape Mode
//! slice 4 rebrand + v5 tape-deck visual lock parity).
//!
//! Pure state and marker helpers for the Tape recorder overlay: the
//! recorder phase, the elapsed/RMS telemetry mirrored from
//! [`super::AiRuntime`], the marker-augmented body draft, the saved
//! draft hand-off, and the EssenciaTapeDeck reel inertia physics
//! (26 RPM supply / 1.12x take-up, 180ms spin-up / 250ms coast-to-stop —
//! mobile `EssenciaTapeDeck` byte-for-byte). No IO, no iced, no services.
//!
//! Strict isolation: only `std` and `tracing`.

/// Reel physics lock (mobile `EssenciaTapeDeck` parity): the supply reel
/// turns at 26 RPM = 156°/s and the take-up reel at exactly 1.12x that
/// (174.72°/s); spin-up eases 0→1 over 180ms and coast-to-stop eases
/// 1→0 over 250ms (ease-out cubic), settling below the velocity epsilon.
pub const TAPE_SUPPLY_DEG_PER_SEC: f32 = 156.0;
pub const TAPE_TAKEUP_MULTIPLIER: f32 = 1.12;
pub const TAPE_TAKEUP_DEG_PER_SEC: f32 = TAPE_SUPPLY_DEG_PER_SEC * TAPE_TAKEUP_MULTIPLIER;
pub const TAPE_SPIN_UP_MS: f32 = 180.0;
pub const TAPE_COAST_STOP_MS: f32 = 250.0;
pub const TAPE_VELOCITY_EPSILON: f32 = 0.001;

/// Wall-clock window of the marker glow envelope (ms): the deck keeps
/// animation frames alive while a marker pulse is inside it (50ms attack
/// + 750ms exit — [`crate::ui::components::tape_deck`] mirrors the curve).
pub const MEETING_MARKER_PULSE_MS: u64 = 800;

/// Recorder phase of a Tape Mode session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MeetingPhase {
    /// Overlay idle: nothing is recording.
    #[default]
    Idle,
    /// Overlay opened and the recorder start handshake is in flight: the
    /// header shows `Starting…`, and a close defers its discard until
    /// [`super::CaptureMessage::MeetingRecordingStarted`] lands (a stop now
    /// would race the start).
    Starting,
    /// Microphone is streaming into the WAV draft.
    Recording,
    /// Capture paused: samples are discarded, elapsed time frozen.
    Paused,
    /// A save/discard stop is in flight: the overlay stays up (close paths
    /// are no-ops) so markers and the title survive until
    /// [`super::CaptureMessage::MeetingRecordingStopped`] commits.
    Stopping,
}

/// Full Tape Mode overlay session state (lives on [`super::AppState`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MeetingState {
    /// Overlay is mounted above the workspace.
    pub open: bool,
    /// Recorder phase (drives the meter, buttons, and Esc guard).
    pub phase: MeetingPhase,
    /// Sample-counted elapsed duration in ms, polled from the runtime.
    pub elapsed_ms: u64,
    /// Live input RMS level `0.0..=1.0` for the meter, polled per frame.
    pub rms: f32,
    /// Body draft: bare `[MM:SS]` marker lines (M / Ctrl+M, Tape Mode
    /// slice 3 pure stamps) plus any legacy free text. The overlay renders
    /// it read-only as a timestamp pill strip; the saved capture keeps the
    /// lines verbatim (ADR-0111 invariant 1).
    pub body: String,
    /// Optional title override; empty falls back to the model/first-sentence
    /// title during AI processing.
    pub title: String,
    /// Saved draft path once the take stopped (pending AI processing).
    pub audio_path: Option<String>,
    /// Recorded duration of the stopped draft, in ms.
    pub audio_duration_ms: u64,
    /// Two-step Discard armed for a take longer than the 5 s threshold:
    /// the first Discard press only arms this flag (the UI swaps the
    /// Discard slot to Cancel / Confirm discard); the second press drops
    /// the draft. Cleared by `reset()`, Save, Resume, and Cancel — never
    /// persists across sessions.
    pub confirm_discard: bool,
    /// A close landed while the recorder start handshake was in flight
    /// ([`MeetingPhase::Starting`]): the draft discard is deferred until
    /// `MeetingRecordingStarted(Ok(()))` arrives, because a stop emitted
    /// now would race the start. Consumed by the Started handler; cleared
    /// by `reset()`.
    pub pending_discard_on_start: bool,
    /// Wall-clock start of the live marker glow pulse (EssenciaTapeDeck):
    /// stamped whenever a marker lands, so the deck's 50ms-attack /
    /// 750ms-exit Essential Yellow envelope runs on wall time even while
    /// the take is paused (the elapsed clock freezes). Cleared by every
    /// `reset()`; the frame gate keeps rendering while the pulse is
    /// inside its [`MEETING_MARKER_PULSE_MS`] window.
    pub marker_pulse_started: Option<std::time::Instant>,
    /// Supply-reel rotation in degrees (clockwise), advanced per frame by
    /// [`MeetingState::step_tape_reels`] — wraps at 360, freezes at rest.
    pub left_angle_deg: f32,
    /// Take-up-reel rotation in degrees: every step adds exactly
    /// [`TAPE_TAKEUP_MULTIPLIER`] times the supply step (asymmetric lock).
    pub right_angle_deg: f32,
    /// Reel inertia velocity `0.0..=1.0` — eased toward 1 while recording
    /// and toward 0 while coasting (the mobile `spinVelocity` twin).
    pub reel_velocity: f32,
    /// Stamp of the last reel step, the dt source for the next one
    /// ( [`crate::ui::motion::tick_meeting_reels`] computes the delta).
    pub last_anim_frame: Option<std::time::Instant>,
    /// Inertia-ramp anchor: progress in ms into the current ramp, or
    /// `None` = re-anchor from the live velocity on the next step (the
    /// handlers re-anchor on every phase flip, mirroring the mobile
    /// `LaunchedEffect(recording, ...)` restart).
    pub reel_ramp_ms: Option<f32>,
    /// Reel velocity at the current ramp anchor — an interrupted ramp
    /// eases from the live velocity, never a snap.
    pub reel_ramp_from: f32,
}

impl MeetingState {
    /// `true` while a take is live (recording or paused) — the Esc guard
    /// and the marker hotkeys gate on this. The start/stop handshakes
    /// (`Starting`/`Stopping`) are NOT live: no marker may land and no
    /// stop may be emitted while a stream is still being built or torn
    /// down.
    pub fn recording_active(&self) -> bool {
        matches!(self.phase, MeetingPhase::Recording | MeetingPhase::Paused)
    }

    /// Reset to a fresh idle session (close/discard paths).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Re-anchor the reel inertia ramp from the live velocity (the mobile
    /// `LaunchedEffect(recording, ...)` restart): the next
    /// [`MeetingState::step_tape_reels`] call captures the current
    /// [`MeetingState::reel_velocity`] as the ramp start, so an interrupted
    /// spin-up/coast eases on instead of snapping. The frame stamp is
    /// dropped with it — a ramp resumed after the overlay idled (frames
    /// released, stamp stale) computes a zero dt on its first frame
    /// instead of jumping by the whole stale wall-clock delta.
    pub fn reanchor_reel_ramp(&mut self) {
        self.reel_ramp_ms = None;
        self.last_anim_frame = None;
    }

    /// Advance the twin reels one frame (v5 physics lock): the velocity
    /// eases toward the target along the ease-out-cubic ramp
    /// ([`TAPE_SPIN_UP_MS`] spin-up while recording, [`TAPE_COAST_STOP_MS`]
    /// coast-to-stop otherwise), then both reels step by
    /// [`tape_reel_step_degrees`] — the take-up reel by exactly
    /// [`TAPE_TAKEUP_MULTIPLIER`] the supply step. `dt_s <= 0` (the first
    /// frame after a re-anchor) updates the ramp without moving the
    /// angles. Pure math — the wall-clock stamp rides along for the next
    /// frame's dt. Unit-tested.
    pub fn step_tape_reels(&mut self, dt_s: f32, recording: bool) {
        let ramp_ms = if recording {
            TAPE_SPIN_UP_MS
        } else {
            TAPE_COAST_STOP_MS
        };
        let target = if recording { 1.0 } else { 0.0 };
        if self.reel_ramp_ms.is_none() {
            self.reel_ramp_ms = Some(0.0);
            self.reel_ramp_from = self.reel_velocity;
        }
        let elapsed_ms = self.reel_ramp_ms.unwrap_or(0.0) + dt_s.max(0.0) * 1000.0;
        self.reel_ramp_ms = Some(elapsed_ms);
        self.reel_velocity = tape_velocity_at(elapsed_ms, ramp_ms, self.reel_ramp_from, target);
        self.last_anim_frame = Some(std::time::Instant::now());
        self.left_angle_deg = (self.left_angle_deg
            + tape_reel_step_degrees(self.reel_velocity, dt_s, 1.0))
        .rem_euclid(360.0);
        self.right_angle_deg = (self.right_angle_deg
            + tape_reel_step_degrees(self.reel_velocity, dt_s, TAPE_TAKEUP_MULTIPLIER))
        .rem_euclid(360.0);
    }

    /// `true` exactly while the deck needs animation frames: a recording
    /// is live (spin-up + meter), the reels are still coasting above
    /// [`TAPE_VELOCITY_EPSILON`], or a marker glow pulse is inside its
    /// [`MEETING_MARKER_PULSE_MS`] window (the pulse outlives a pause —
    /// it runs on wall time). The shell gates `frames()` and the reel
    /// tick on this, so a settled overlay releases the frame stream.
    pub fn needs_animation_frame(&self) -> bool {
        self.phase == MeetingPhase::Recording
            || self.reel_velocity > TAPE_VELOCITY_EPSILON
            || self
                .marker_pulse_started
                .is_some_and(|start| start.elapsed().as_millis() < MEETING_MARKER_PULSE_MS as u128)
    }
}

/// Ease-out cubic on a clamped `0..1` progress: 0 → 1, fast start, soft
/// land (the mobile `easeOutCubic` twin — the ramp and envelope share the
/// exact curve). Pure — unit-tested.
pub fn ease_out_cubic(progress: f32) -> f32 {
    let remaining = (1.0 - progress).clamp(0.0, 1.0);
    1.0 - remaining * remaining * remaining
}

/// Reel inertia velocity for `elapsed_ms` into a `ramp_ms` ramp from
/// `from` toward `target` — spin-up is 0→1 over 180ms, coast-to-stop is
/// 1→0 over 250ms; an interrupted ramp eases from the live velocity and
/// lands exactly on the target (no overshoot). Pure — unit-tested.
pub fn tape_velocity_at(elapsed_ms: f32, ramp_ms: f32, from: f32, target: f32) -> f32 {
    if ramp_ms <= 0.0 {
        return target;
    }
    from + (target - from) * ease_out_cubic(elapsed_ms / ramp_ms)
}

/// One reel's rotation step in degrees for a frame: 26 RPM supply scaled
/// by the velocity and `multiplier` (1.0 supply, 1.12 take-up). Pure —
/// unit-tested.
pub fn tape_reel_step_degrees(velocity: f32, delta_seconds: f32, multiplier: f32) -> f32 {
    TAPE_SUPPLY_DEG_PER_SEC * velocity * delta_seconds * multiplier
}

/// `[MM:SS]` (under an hour) / `[H:MM:SS]` (past it) marker stamp — the
/// same shape as the transcript stamps and the inspector's clickable
/// timestamps, so body markers and transcript lines read identically.
pub fn format_marker_stamp(duration_ms: u64) -> String {
    let total_seconds = duration_ms / 1000;
    let hours = total_seconds / 3600;
    let minutes = (total_seconds / 60) % 60;
    let seconds = total_seconds % 60;
    if hours > 0 {
        format!("[{hours}:{minutes:02}:{seconds:02}]")
    } else {
        format!("[{minutes:02}:{seconds:02}]")
    }
}

/// Append a bare `[MM:SS]` marker line for `position_ms` to the body draft:
/// the marker opens a fresh line (after a newline when the body already has
/// content) and carries no label (Tape Mode slice 3 pure timestamp marker) —
/// the overlay's read-only strip renders the stamps, so nothing is typed
/// after them. Returns `false` without mutating `body` when the formatted
/// second is already marked.
pub fn insert_body_marker(body: &mut String, position_ms: u64) -> bool {
    if body_marker_stamps(body)
        .iter()
        .any(|&ms| ms / 1000 == position_ms / 1000)
    {
        return false;
    }
    if !body.is_empty() && !body.ends_with('\n') {
        body.push('\n');
    }
    body.push_str(&format_marker_stamp(position_ms));
    true
}

/// The `[MM:SS]` / `[H:MM:SS]` marker stamps in `body`, in order — bare
/// slice-3 stamps and legacy `[MM:SS] label` lines alike. Used by the
/// recorder's read-only pill strip and the inspector's clickable seek
/// pills over the body text.
pub fn body_marker_stamps(body: &str) -> Vec<u64> {
    let mut stamps = Vec::new();
    for line in body.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix('[') else {
            continue;
        };
        let Some(close) = rest.find(']') else {
            continue;
        };
        let stamp = &rest[..close];
        if stamp.is_empty() || !stamp.chars().all(|c| c.is_ascii_digit() || c == ':') {
            continue;
        }
        let parts: Vec<&str> = stamp.split(':').collect();
        if parts.is_empty() || parts.len() > 3 {
            continue;
        }
        let mut ms: u64 = 0;
        let mut valid = true;
        for part in &parts {
            let Ok(value) = part.parse::<u64>() else {
                valid = false;
                break;
            };
            ms = ms.saturating_mul(60).saturating_add(value);
        }
        if valid {
            stamps.push(ms * 1000);
        }
    }
    stamps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_stamps_mirror_the_transcript_shape() {
        assert_eq!(format_marker_stamp(0), "[00:00]");
        assert_eq!(format_marker_stamp(65_000), "[01:05]");
        assert_eq!(format_marker_stamp(3_725_000), "[1:02:05]");
    }

    #[test]
    fn markers_open_their_own_line_as_bare_stamps() {
        // Tape Mode slice 3: a marker is a pure `[MM:SS]` line — no trailing
        // space, no label to type after it.
        let mut body = "notes".to_owned();
        assert!(insert_body_marker(&mut body, 12_000));
        assert_eq!(body, "notes\n[00:12]");
        assert!(insert_body_marker(&mut body, 75_000));
        assert_eq!(body, "notes\n[00:12]\n[01:15]");
        let mut empty = String::new();
        assert!(insert_body_marker(&mut empty, 5_000));
        assert_eq!(empty, "[00:05]");
        // A legacy labelled line keeps its text; the new marker still opens
        // a fresh bare line.
        let mut legacy = "[00:12] kickoff\n".to_owned();
        assert!(insert_body_marker(&mut legacy, 65_000));
        assert_eq!(legacy, "[00:12] kickoff\n[01:05]");
    }

    #[test]
    fn duplicate_second_marker_is_ignored() {
        let mut body = String::new();
        assert!(insert_body_marker(&mut body, 9_000));
        assert_eq!(body, "[00:09]");
        assert!(!insert_body_marker(&mut body, 9_400));
        assert!(!insert_body_marker(&mut body, 9_000));
        assert_eq!(body, "[00:09]");
        assert!(insert_body_marker(&mut body, 10_000));
        assert_eq!(body, "[00:09]\n[00:10]");
    }

    #[test]
    fn body_marker_stamps_parse_hour_and_minute_forms() {
        let body = "[00:12] start\nplain line\n[1:02:03] decision\n[bad] nope";
        assert_eq!(body_marker_stamps(body), vec![12_000, 3_723_000]);
    }

    #[test]
    fn recording_active_gates_the_escalation_and_hotkeys() {
        let mut state = MeetingState::default();
        assert!(!state.recording_active());
        state.phase = MeetingPhase::Recording;
        assert!(state.recording_active());
        state.phase = MeetingPhase::Paused;
        assert!(state.recording_active());
        // The start/stop handshakes are never "live": no marker, stop, or
        // escalation may fire while a stream is being built or torn down.
        state.phase = MeetingPhase::Starting;
        assert!(!state.recording_active());
        state.phase = MeetingPhase::Stopping;
        assert!(!state.recording_active());
        state.reset();
        assert!(!state.recording_active());
        assert_eq!(state, MeetingState::default());
    }
}
