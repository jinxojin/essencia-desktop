//! Layer 1 — Tape Mode session state (mobile ADR-0111 parity, Tape Mode
//! slice 4 rebrand).
//!
//! Pure state and marker helpers for the Tape recorder overlay: the
//! recorder phase, the elapsed/RMS telemetry mirrored from
//! [`super::AiRuntime`], the marker-augmented body draft, and the saved
//! draft hand-off. No IO, no iced, no services.
//!
//! Strict isolation: only `std` and `tracing`.

/// Recorder phase of a Tape Mode session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MeetingPhase {
    /// Overlay idle: nothing is recording.
    #[default]
    Idle,
    /// Microphone is streaming into the WAV draft.
    Recording,
    /// Capture paused: samples are discarded, elapsed time frozen.
    Paused,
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
}

impl MeetingState {
    /// `true` while a take is live (recording or paused) — the Esc guard
    /// and the marker hotkeys gate on this.
    pub fn recording_active(&self) -> bool {
        self.phase != MeetingPhase::Idle
    }

    /// Reset to a fresh idle session (close/discard paths).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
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
/// after them.
pub fn insert_body_marker(body: &mut String, position_ms: u64) {
    if !body.is_empty() && !body.ends_with('\n') {
        body.push('\n');
    }
    body.push_str(&format_marker_stamp(position_ms));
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
        insert_body_marker(&mut body, 12_000);
        assert_eq!(body, "notes\n[00:12]");
        insert_body_marker(&mut body, 75_000);
        assert_eq!(body, "notes\n[00:12]\n[01:15]");
        let mut empty = String::new();
        insert_body_marker(&mut empty, 5_000);
        assert_eq!(empty, "[00:05]");
        // A legacy labelled line keeps its text; the new marker still opens
        // a fresh bare line.
        let mut legacy = "[00:12] kickoff\n".to_owned();
        insert_body_marker(&mut legacy, 65_000);
        assert_eq!(legacy, "[00:12] kickoff\n[01:05]");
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
        state.reset();
        assert!(!state.recording_active());
        assert_eq!(state, MeetingState::default());
    }
}
