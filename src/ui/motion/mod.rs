//! Layer 2 motion engine — a pure, deterministic, interruptible
//! damped-spring solver driven exclusively by the token presets in
//! [`crate::ui::theme::motion::springs`].
//!
//! [`Spring`] integrates one scalar value toward its target with semi-implicit
//! Euler at a fixed numerical substep (frame-rate independent and stable even
//! on long frames), stops once the spring lands inside the token's settle
//! thresholds, and never hardcodes any stiffness/damping/mass/epsilon number.
//! [`MotionState`] owns the per-widget springs for the shell (sidebar,
//! inspector, modals, toggles, task checks), syncs its targets from
//! [`crate::app::AppState`], honours `reduced_motion` by snapping instantly,
//! and reports [`MotionState::is_animating`] so the shell can request
//! `iced::window::frames()` only while something is moving (0% CPU settled).

use crate::app::{AppState, MeetingPhase, SidebarMode, VoiceCaptureMode};
use crate::ui::theme::SpringToken;
use std::collections::HashMap;
use std::time::Instant;

// Re-export the token presets so the engine (and later view rounds) can use
// `motion::springs::{SNAPPY, DRAWER, MODAL}` without duplicating numbers.
pub use crate::ui::theme::motion::springs;

/// `ai_status` value set while the Local AI pipeline is still working on a
/// capture (mirrors `services::AI_STATUS_PROCESSING` without crossing the
/// layer boundary — Layer 2 must not import `crate::services`).
pub const AI_PROCESSING_STATUS: &str = "processing";

/// Duration of one frame of the 3-frame Pica mascot animation (ms).
pub const MASCOT_FRAME_MS: u64 = 900;

/// Mobile-parity task check completion beat duration (ms).
pub const CHECK_BEAT_MS: u64 = 180;

/// Mobile-parity EaseOut curve duration paired with [`CHECK_BEAT_MS`] (ms).
pub const CHECK_EASE_OUT_MS: u64 = 160;

/// Default auto-dismiss delay for transient info toasts (ms).
pub const TOAST_AUTO_HIDE_MS: u64 = 3000;

/// Tactile press scale factor matching Mobile controls.
pub const PRESS_SCALE: f32 = 0.97;

/// True exactly while the shell must keep the frame stream alive beyond
/// spring animation: a live voice recording (so `AiRuntime::live_voice_telemetry`
/// polls RMS/elapsed per frame), an open Tape Mode overlay whose deck needs
/// animation frames (recording spin-up, coast-to-stop inertia, or the
/// marker-glow pulse window — [`crate::app::MeetingState::needs_animation_frame`],
/// so the recorder polls `AiRuntime::live_meeting_telemetry` and the deck's
/// reels, envelope, and level meter advance), an active inline voice
/// memo playback (so `AiRuntime::live_audio_telemetry` advances the Detail
/// Inspector scrub bar), an active managed-model download (so
/// `AiRuntime::live_download_progress` animates the Essential Yellow bar),
/// a Tape Ask question in flight (so the inspector's `Thinking…` indicator
/// cycles its dots and breathes its pulse per frame), or any capture whose
/// Local AI pipeline is still [`AI_PROCESSING_STATUS`] (driving the Essential
/// Yellow activity badge). A settled, pulse-idle workspace returns `false` so
/// the frame subscription self-releases back to 0% idle CPU.
pub fn is_active_pulse(state: &AppState) -> bool {
    state.quick_capture.voice_mode != VoiceCaptureMode::Idle
        || (state.meeting.open && state.meeting.needs_animation_frame())
        || state.audio_playback.is_playing()
        || state.tape_ask.busy
        || state.managed_ai.ai_download_active.is_some()
        || state.diarization_download_active.is_some()
        || state
            .captures
            .iter()
            .any(|capture| capture.ai_status == AI_PROCESSING_STATUS)
}

/// Advance the tape deck reel inertia one frame (v5 physics lock): the dt
/// is the wall time since [`crate::app::MeetingState::last_anim_frame`],
/// clamped to [`MAX_FRAME_SECS`] like the spring solver, and the recording
/// flag mirrors the phase. The shell only calls this while the frame stream
/// is alive ([`is_active_pulse`] gates it on `needs_animation_frame`), so
/// the reels spin up, coast to rest, and the tick exits cleanly at rest.
pub fn tick_meeting_reels(state: &mut AppState, now: Instant) {
    let dt_s = state
        .meeting
        .last_anim_frame
        .and_then(|last| now.checked_duration_since(last))
        .map(|dt| dt.as_secs_f32().min(MAX_FRAME_SECS))
        .unwrap_or(0.0);
    let recording = state.meeting.phase == MeetingPhase::Recording;
    state.meeting.step_tape_reels(dt_s, recording);
}

/// Numerical integration substep (seconds). Semi-implicit Euler is stable for
/// every token preset at this step size; frames are subdivided into fixed
/// substeps so behaviour is identical at 30, 60 or 144 fps.
const SUBSTEP_SECS: f32 = 1.0 / 240.0;

/// Upper bound on one frame delta (seconds). Long stalls (window resize,
/// debugger pause) are treated as this short frame instead of exploding the
/// solver, which keeps overshoot amplitudes bounded and finite.
const MAX_FRAME_SECS: f32 = 0.1;

/// One scalar damped spring parameterized by a [`SpringToken`] preset.
///
/// The solver integrates `value` toward `target` with
/// `a = (-stiffness·(value - target) - damping·velocity) / mass` using
/// semi-implicit Euler in fixed [`SUBSTEP_SECS`] substeps, then converges:
/// once the distance and speed fall below the token's `settle_epsilon` and
/// `velocity_epsilon`, the value snaps exactly to the target and
/// [`Spring::is_animating`] becomes false.
#[derive(Debug, Clone)]
pub struct Spring {
    token: SpringToken,
    value: f32,
    target: f32,
    velocity: f32,
    settled: bool,
}

impl Spring {
    /// A spring resting at `value` with its target equal to `value`
    /// (settled — `is_animating()` is false until [`Spring::set_target`]).
    pub fn new(token: SpringToken, value: f32) -> Self {
        Spring {
            token,
            value,
            target: value,
            velocity: 0.0,
            settled: true,
        }
    }

    /// The token preset driving this spring.
    pub fn token(&self) -> SpringToken {
        self.token
    }

    /// Raw integrated value — may exceed the target during entrance overshoot
    /// (the playful underdamped feel). Closing springs (`target == 0.0`)
    /// never dip below `0.0`: the solver stops cleanly at the floor, so a
    /// closed modal/panel can never phantom-flash from a negative rebound.
    pub fn value(&self) -> f32 {
        self.value
    }

    /// Value clamped into `[0.0, 1.0]` — for opacity/scale-style progress.
    pub fn clamped(&self) -> f32 {
        self.value.clamp(0.0, 1.0)
    }

    /// Value clamped from below at `0.0` — for widths/offsets that must never
    /// render negative even while the spring dips mid-retract.
    pub fn non_negative(&self) -> f32 {
        self.value.max(0.0)
    }

    /// Current velocity (units/second) — exposed for continuity assertions
    /// across mid-flight interruptions.
    pub fn velocity(&self) -> f32 {
        self.velocity
    }

    /// True while the spring has not yet converged onto its target.
    pub fn is_animating(&self) -> bool {
        !self.settled
    }

    /// Interruptible retarget: keeps the current value AND velocity, so the
    /// spring redirects from wherever it is mid-flight without a jump.
    pub fn set_target(&mut self, target: f32) {
        self.target = target;
        self.settled = self.is_converged();
    }

    /// Instant snap (0ms): value = target = `value`, velocity zeroed. Used
    /// for reduced motion and boot states.
    pub fn snap_to(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
        self.settled = true;
    }

    /// Instant snap onto the current target.
    pub fn snap_to_target(&mut self) {
        self.snap_to(self.target);
    }

    /// Advance the solver by `dt` seconds. The delta is capped to
    /// [`MAX_FRAME_SECS`] and subdivided into fixed [`SUBSTEP_SECS`]
    /// substeps; convergence is checked after the frame.
    ///
    /// Closing springs (`target == 0.0`) stop hard at the zero floor: the
    /// moment the integrated value reaches `<= 0.0` mid-substep it snaps to
    /// exactly `0.0`, the velocity is zeroed, and the spring settles. This
    /// kills the underdamped negative dip and the 1-frame positive rebound
    /// that used to flash closed modals/panels back on screen, while
    /// entrance springs (`target > 0.0`) keep their full playful overshoot.
    pub fn tick_dt(&mut self, dt: f32) {
        if self.settled {
            return;
        }
        let frame = if dt.is_finite() && dt > 0.0 {
            dt.min(MAX_FRAME_SECS)
        } else {
            0.0
        };
        let mut remaining = frame;
        while remaining > 0.0 {
            let h = remaining.min(SUBSTEP_SECS);
            let accel = (-self.token.stiffness * (self.value - self.target)
                - self.token.damping * self.velocity)
                / self.token.mass;
            self.velocity += accel * h;
            self.value += self.velocity * h;
            remaining -= h;
            if self.target == 0.0 && self.value <= 0.0 {
                self.value = 0.0;
                self.velocity = 0.0;
                self.settled = true;
                return;
            }
        }
        if self.is_converged() {
            self.value = self.target;
            self.velocity = 0.0;
            self.settled = true;
        }
    }

    fn is_converged(&self) -> bool {
        (self.value - self.target).abs() < self.token.settle_epsilon
            && self.velocity.abs() < self.token.velocity_epsilon
    }
}

/// Per-widget spring set for the whole shell, synced from [`AppState`].
///
/// All springs are interrupted-safe: [`MotionState::sync_targets`] only
/// retargets what changed, so a sidebar mid-slide keeps its momentum when a
/// modal opens in the same frame. With `state.reduced_motion` every spring
/// snaps instantly, keeping [`MotionState::is_animating`] false.
#[derive(Debug, Clone)]
pub struct MotionState {
    /// Docked sidebar width progress (`1.0` = Docked, else `0.0`).
    pub sidebar_docked: Spring,
    /// Floating sidebar overlay visibility (`1.0` = Overlay mode).
    pub sidebar_overlay: Spring,
    /// Detail inspector visibility (`1.0` = a capture is selected).
    pub inspector: Spring,
    /// Centered Search modal visibility.
    pub search_modal: Spring,
    /// Spotlight results panel expansion (`1.0` while the query is active).
    pub search_results: Spring,
    /// Quick Capture modal drawer visibility.
    pub quick_capture_modal: Spring,
    /// Theme switch progress (`1.0` = either dark tier).
    pub theme_toggle: Spring,
    /// Nested Extra Dark (OLED) switch progress (`1.0` = OLED preferred).
    pub extra_dark_toggle: Spring,
    /// Reduced-motion switch progress.
    pub reduced_motion_toggle: Spring,
    /// Per-task completion check progress, keyed by task id.
    pub task_checks: HashMap<String, Spring>,
    /// Mirror of `AppState::reduced_motion` — snaps everything when true.
    reduced_motion: bool,
    /// Inspector capture tracked since the last sync.
    selected_capture: Option<String>,
    /// Capture retained while the inspector slides out after deselection;
    /// cleared once the inspector spring settles at `0.0`.
    departing_capture: Option<String>,
    /// Timestamp of the last [`MotionState::tick`] for frame deltas.
    last_frame: Option<Instant>,
}

impl MotionState {
    /// Build every spring already at its current target (settled) so boot
    /// renders the final layout without an intro animation.
    pub fn from_state(state: &AppState) -> Self {
        let mut motion = MotionState {
            sidebar_docked: Spring::new(springs::DRAWER, sidebar_docked_target(state)),
            sidebar_overlay: Spring::new(springs::DRAWER, sidebar_overlay_target(state)),
            inspector: Spring::new(springs::MODAL, flag(state.selected_capture.is_some())),
            search_modal: Spring::new(springs::MODAL, flag(state.search_overlay.search_open)),
            search_results: Spring::new(springs::SNAPPY, search_results_target(state)),
            quick_capture_modal: Spring::new(springs::MODAL, flag(state.quick_capture_open)),
            theme_toggle: Spring::new(springs::SNAPPY, theme_toggle_target(state)),
            extra_dark_toggle: Spring::new(springs::SNAPPY, extra_dark_toggle_target(state)),
            reduced_motion_toggle: Spring::new(springs::SNAPPY, flag(state.reduced_motion)),
            task_checks: HashMap::new(),
            reduced_motion: state.reduced_motion,
            selected_capture: state.selected_capture.clone(),
            departing_capture: None,
            last_frame: None,
        };
        for task in &state.tasks {
            motion.task_checks.insert(
                task.id.clone(),
                Spring::new(springs::SNAPPY, task_target(task)),
            );
        }
        motion
    }

    /// Sync every spring target from the app state (interruptible — running
    /// springs redirect without losing value or velocity) and refresh the
    /// departing-capture retention. With reduced motion, everything snaps.
    pub fn sync_targets(&mut self, state: &AppState) {
        let was_animating = self.is_animating();
        self.reduced_motion = state.reduced_motion;

        self.sidebar_docked.set_target(sidebar_docked_target(state));
        self.sidebar_overlay
            .set_target(sidebar_overlay_target(state));
        self.inspector
            .set_target(flag(state.selected_capture.is_some()));
        self.search_modal
            .set_target(flag(state.search_overlay.search_open));
        self.search_results.set_target(search_results_target(state));
        self.quick_capture_modal
            .set_target(flag(state.quick_capture_open));
        self.theme_toggle.set_target(theme_toggle_target(state));
        self.extra_dark_toggle
            .set_target(extra_dark_toggle_target(state));
        self.reduced_motion_toggle
            .set_target(flag(state.reduced_motion));

        // Inspector capture lifecycle: retain the departing capture while the
        // slide-out is still visible, drop retention when a new capture takes
        // over or when reduced motion collapses the inspector instantly.
        if self.selected_capture != state.selected_capture {
            if state.selected_capture.is_none()
                && self.inspector.value() > 0.0
                && let Some(prev) = &self.selected_capture
            {
                self.departing_capture = Some(prev.clone());
            }
            if state.selected_capture.is_some() {
                self.departing_capture = None;
            }
            self.selected_capture = state.selected_capture.clone();
        }

        // Task check springs: keep existing momentum, add unseen tasks
        // already settled at their current state, drop removed tasks.
        self.task_checks
            .retain(|id, _| state.tasks.iter().any(|task| &task.id == id));
        for task in &state.tasks {
            match self.task_checks.get_mut(&task.id) {
                Some(spring) => spring.set_target(task_target(task)),
                None => {
                    self.task_checks.insert(
                        task.id.clone(),
                        Spring::new(springs::SNAPPY, task_target(task)),
                    );
                }
            }
        }

        if self.reduced_motion {
            self.snap_all();
            self.last_frame = None;
        } else if !was_animating && self.is_animating() {
            // Starting a fresh animation burst from idle: clear any stale
            // frame timestamp so the first tick starts cleanly at dt=0 instead
            // of taking a capped 50ms jump.
            self.last_frame = None;
        }
    }

    /// Advance every spring by the wall-clock delta since the previous tick.
    /// The first tick after an idle pause advances 0 seconds, and deltas are
    /// capped inside [`Spring::tick_dt`], so any frame length stays finite.
    /// Clears `last_frame` as soon as all springs settle. Reduced motion snaps
    /// instead of animating.
    pub fn tick(&mut self, now: Instant) {
        let dt = self
            .last_frame
            .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
            .unwrap_or(0.0);
        self.last_frame = Some(now);
        if self.reduced_motion {
            self.snap_all();
            self.last_frame = None;
            return;
        }
        self.tick_dt(dt);
        if !self.is_animating() {
            self.last_frame = None;
        }
    }

    /// Deterministic frame advance (used by tests and by any caller that
    /// already computed a frame delta).
    pub fn tick_dt(&mut self, dt: f32) {
        self.sidebar_docked.tick_dt(dt);
        self.sidebar_overlay.tick_dt(dt);
        self.inspector.tick_dt(dt);
        self.search_modal.tick_dt(dt);
        self.search_results.tick_dt(dt);
        self.quick_capture_modal.tick_dt(dt);
        self.theme_toggle.tick_dt(dt);
        self.extra_dark_toggle.tick_dt(dt);
        self.reduced_motion_toggle.tick_dt(dt);
        for spring in self.task_checks.values_mut() {
            spring.tick_dt(dt);
        }
        if !self.inspector.is_animating() && self.inspector.target() <= 0.0 {
            self.departing_capture = None;
        }
    }

    /// True while any spring is still converging — the shell requests window
    /// frames only in this state and idles at 0% CPU once settled.
    pub fn is_animating(&self) -> bool {
        self.sidebar_docked.is_animating()
            || self.sidebar_overlay.is_animating()
            || self.inspector.is_animating()
            || self.search_modal.is_animating()
            || self.search_results.is_animating()
            || self.quick_capture_modal.is_animating()
            || self.theme_toggle.is_animating()
            || self.extra_dark_toggle.is_animating()
            || self.reduced_motion_toggle.is_animating()
            || self.task_checks.values().any(Spring::is_animating)
    }

    /// Completion-check progress for a task (`0.0` for an unknown id),
    /// clamped into `[0.0, 1.0]` for checkmark draw-in rendering. Driven by
    /// the snappy spring aligned with Mobile's [`CHECK_BEAT_MS`] (180 ms)
    /// beat / [`CHECK_EASE_OUT_MS`] (160 ms) EaseOut curve.
    pub fn task_check_progress(&self, task_id: &str) -> f32 {
        self.task_checks
            .get(task_id)
            .map(Spring::clamped)
            .unwrap_or(0.0)
    }

    /// Which capture id the inspector should still render: the selected
    /// capture while selected, or the retained departing capture while the
    /// slide-out is still visible; `None` once fully retracted.
    pub fn visible_inspector_capture_id(&self) -> Option<&str> {
        if let Some(id) = &self.selected_capture {
            return Some(id.as_str());
        }
        if self.inspector.is_animating() || self.inspector.value() > 0.0 {
            return self.departing_capture.as_deref();
        }
        None
    }

    fn snap_all(&mut self) {
        self.sidebar_docked.snap_to_target();
        self.sidebar_overlay.snap_to_target();
        self.inspector.snap_to_target();
        self.search_modal.snap_to_target();
        self.search_results.snap_to_target();
        self.quick_capture_modal.snap_to_target();
        self.theme_toggle.snap_to_target();
        self.extra_dark_toggle.snap_to_target();
        self.reduced_motion_toggle.snap_to_target();
        for spring in self.task_checks.values_mut() {
            spring.snap_to_target();
        }
        if self.inspector.value() <= 0.0 {
            self.departing_capture = None;
        }
    }
}

impl Spring {
    /// Current target.
    pub fn target(&self) -> f32 {
        self.target
    }
}

/// Edition-2024-safe boolean-to-f32 target mapping.
fn flag(on: bool) -> f32 {
    if on { 1.0 } else { 0.0 }
}

fn sidebar_docked_target(state: &AppState) -> f32 {
    flag(state.sidebar_mode == SidebarMode::Docked)
}

fn sidebar_overlay_target(state: &AppState) -> f32 {
    flag(state.sidebar_mode == SidebarMode::Overlay)
}

fn search_results_target(state: &AppState) -> f32 {
    flag(state.search_overlay.search_open && !state.search_overlay.search_query.trim().is_empty())
}

fn theme_toggle_target(state: &AppState) -> f32 {
    flag(state.theme.is_dark())
}

fn extra_dark_toggle_target(state: &AppState) -> f32 {
    flag(state.extra_dark_preferred)
}

fn task_target(task: &crate::app::SpaceTask) -> f32 {
    flag(task.status == crate::app::TaskStatus::Completed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{AppMessage, CaptureMessage, boot, update};
    use crate::ui::theme::motion::springs::{DRAWER, MODAL, SNAPPY};
    use std::time::Duration;

    const FRAME: f32 = 1.0 / 60.0;

    /// Advance a spring in 60fps frames, returning the total simulated
    /// seconds and the peak value seen.
    fn simulate(spring: &mut Spring, frames: usize) -> (f32, f32) {
        let mut peak = spring.value();
        for i in 0..frames {
            spring.tick_dt(FRAME);
            peak = peak.max(spring.value());
            let _ = i;
        }
        (frames as f32 * FRAME, peak)
    }

    #[test]
    fn token_presets_are_underdamped_for_playful_overshoot() {
        for token in [SNAPPY, DRAWER, MODAL] {
            assert!(token.damping_ratio() < 1.0, "{token:?} must overshoot");
        }
    }

    #[test]
    fn snappy_spring_overshoots_past_target_then_settles_finite() {
        let mut spring = Spring::new(SNAPPY, 0.0);
        assert!(!spring.is_animating(), "a spring at target is settled");
        spring.set_target(1.0);
        assert!(spring.is_animating());
        let (elapsed, peak) = simulate(&mut spring, 48); // 48 frames = 0.8s
        assert!(
            peak > 1.0,
            "underdamped overshoot must exceed 1.0, got {peak}"
        );
        assert!(!spring.is_animating(), "must settle within {elapsed}s");
        assert_eq!(spring.value(), 1.0, "settle snaps exactly onto target");
        assert_eq!(spring.velocity(), 0.0);
    }

    #[test]
    fn drawer_and_modal_springs_settle_within_budget() {
        for token in [DRAWER, MODAL] {
            let mut spring = Spring::new(token, 0.0);
            spring.set_target(1.0);
            simulate(&mut spring, 48);
            assert!(
                !spring.is_animating(),
                "{token:?} must settle in under 0.8s"
            );
        }
    }

    #[test]
    fn mid_flight_interruption_keeps_value_and_velocity_continuous() {
        let mut spring = Spring::new(DRAWER, 0.0);
        spring.set_target(1.0);
        simulate(&mut spring, 5);
        let value_at_interrupt = spring.value();
        let velocity_at_interrupt = spring.velocity();
        assert!(spring.is_animating());
        assert!(value_at_interrupt > 0.0 && value_at_interrupt < 1.0);

        // Redirect mid-flight: value and velocity survive the retarget.
        spring.set_target(0.0);
        assert_eq!(spring.value(), value_at_interrupt, "no jump on retarget");
        assert_eq!(spring.velocity(), velocity_at_interrupt);

        let value_before_step = spring.value();
        spring.tick_dt(FRAME);
        assert!(
            (spring.value() - value_before_step).abs() < 0.2,
            "one frame must move smoothly, not teleport"
        );
        simulate(&mut spring, 60);
        assert!(!spring.is_animating());
        assert_eq!(spring.value(), 0.0);
    }

    #[test]
    fn clamped_and_non_negative_accessors_guard_raw_overshoot() {
        let mut spring = Spring::new(SNAPPY, 0.0);
        spring.set_target(1.0);
        let mut saw_clamp = false;
        let mut raw_peak: f32 = 0.0;
        for _ in 0..12 {
            spring.tick_dt(FRAME);
            raw_peak = raw_peak.max(spring.value());
            if spring.value() > 1.0 {
                assert_eq!(spring.clamped(), 1.0);
                saw_clamp = true;
            }
        }
        assert!(saw_clamp, "raw peak {raw_peak} must cross 1.0");

        // Closing is floor-stopped: the raw value never dips below 0.0, so
        // the accessors are pass-through and every frame stays non-negative.
        let mut retract = Spring::new(MODAL, 1.0);
        retract.set_target(0.0);
        let mut saw_zero = false;
        for _ in 0..30 {
            retract.tick_dt(FRAME);
            assert!(
                retract.value() >= 0.0,
                "closing spring must never dip below 0.0, got {}",
                retract.value()
            );
            assert_eq!(retract.non_negative(), retract.value());
            assert_eq!(retract.clamped(), retract.value());
            if retract.value() == 0.0 {
                saw_zero = true;
            }
        }
        assert!(saw_zero, "retract must reach the 0.0 floor and stop");
    }

    #[test]
    fn closing_springs_settle_at_zero_with_no_phantom_rebound() {
        for token in [SNAPPY, DRAWER, MODAL] {
            let mut spring = Spring::new(token, 1.0);
            spring.set_target(0.0);
            let mut reached_zero = false;
            let mut max_after_zero: f32 = 0.0;
            for _ in 0..120 {
                spring.tick_dt(FRAME);
                assert!(
                    spring.value() >= 0.0,
                    "{token:?} closing value dipped to {}",
                    spring.value()
                );
                if reached_zero {
                    max_after_zero = max_after_zero.max(spring.value());
                } else if spring.value() == 0.0 {
                    reached_zero = true;
                }
            }
            assert!(reached_zero, "{token:?} must reach the 0.0 floor");
            assert_eq!(
                max_after_zero, 0.0,
                "{token:?} rebounded above 0.0 after closing — phantom flash"
            );
            assert_eq!(spring.value(), 0.0);
            assert_eq!(spring.velocity(), 0.0);
            assert!(!spring.is_animating(), "{token:?} must stay settled");
        }
    }

    #[test]
    fn reopening_a_floored_spring_resumes_from_clean_zero() {
        let mut spring = Spring::new(MODAL, 1.0);
        spring.set_target(0.0);
        for _ in 0..120 {
            spring.tick_dt(FRAME);
        }
        assert_eq!(spring.value(), 0.0);
        assert!(!spring.is_animating());

        // Re-open: the spring animates again from exactly 0 with full
        // underdamped entrance overshoot.
        spring.set_target(1.0);
        assert!(spring.is_animating());
        let (_elapsed, peak) = simulate(&mut spring, 48);
        assert!(
            peak > 1.0,
            "entrance overshoot preserved after floored exit"
        );
        assert_eq!(spring.value(), 1.0);
    }

    #[test]
    fn caps_keep_long_frames_finite() {
        let mut spring = Spring::new(SNAPPY, 0.0);
        spring.set_target(1.0);
        spring.tick_dt(10.0); // simulated stall — capped, never NaN/inf
        assert!(spring.value().is_finite());
        assert!(spring.velocity().is_finite());
        spring.tick_dt(-5.0); // negative deltas are treated as zero
        assert!(spring.value().is_finite());
    }

    fn open_all(state: &mut crate::app::AppState) -> MotionState {
        let mut motion = MotionState::from_state(state);
        update(state, AppMessage::ToggleSearch);
        update(state, AppMessage::SearchQueryChanged("note".to_owned()));
        let cap_id_0 = state.captures[0].id.clone();
        update(
            state,
            AppMessage::Capture(CaptureMessage::SelectCapture(cap_id_0)),
        );
        motion.sync_targets(state);
        motion
    }

    #[test]
    fn boot_state_is_settled_everywhere() {
        let state = boot();
        let motion = MotionState::from_state(&state);
        assert!(!motion.is_animating());
        assert_eq!(motion.sidebar_docked.value(), 1.0, "boots Docked");
        assert_eq!(motion.sidebar_overlay.value(), 0.0);
        assert_eq!(motion.inspector.value(), 0.0);
        assert_eq!(motion.search_modal.value(), 0.0);
        assert_eq!(motion.quick_capture_modal.value(), 0.0);
        assert_eq!(motion.theme_toggle.value(), 0.0);
        assert_eq!(motion.extra_dark_toggle.value(), 0.0);
        assert_eq!(motion.reduced_motion_toggle.value(), 0.0);
        for task in &state.tasks {
            assert_eq!(
                motion.task_check_progress(&task.id),
                if task.status == crate::app::TaskStatus::Completed {
                    1.0
                } else {
                    0.0
                },
                "booted task checks must be pre-settled at their state"
            );
        }
    }

    #[test]
    fn sync_targets_animate_the_matching_springs_from_app_transitions() {
        let mut state = boot();
        let mut motion = MotionState::from_state(&state);
        update(&mut state, AppMessage::ToggleTheme);
        update(&mut state, AppMessage::ToggleSidebar); // Docked -> Hidden
        motion.sync_targets(&state);
        assert!(motion.is_animating());
        assert_eq!(motion.theme_toggle.target(), 1.0);
        assert_eq!(motion.sidebar_docked.target(), 0.0);
        assert_eq!(motion.sidebar_overlay.target(), 0.0);
        // Overlay raises the floating sidebar spring (Round 4N hover-reveal
        // dispatches OpenSidebarOverlay; ToggleSidebar now flips undocked
        // states back to Docked instead).
        update(&mut state, AppMessage::OpenSidebarOverlay); // Hidden -> Overlay
        motion.sync_targets(&state);
        assert_eq!(motion.sidebar_overlay.target(), 1.0);
        motion.tick_dt(FRAME);
        assert!(motion.sidebar_overlay.value() > 0.0);

        // Simulate to settle: everything rests exactly on target.
        for _ in 0..60 {
            motion.tick_dt(FRAME);
        }
        assert!(!motion.is_animating());
        assert_eq!(motion.theme_toggle.value(), 1.0);
        assert_eq!(motion.sidebar_docked.value(), 0.0);
        assert_eq!(motion.sidebar_overlay.value(), 1.0);
    }

    #[test]
    fn extra_dark_toggle_drives_its_own_spring_under_dark() {
        let mut state = boot();
        let mut motion = MotionState::from_state(&state);
        assert_eq!(motion.extra_dark_toggle.value(), 0.0);

        update(&mut state, AppMessage::ToggleTheme); // Light -> Dark
        update(&mut state, AppMessage::ToggleExtraDark); // Dark -> Extra Dark
        motion.sync_targets(&state);
        assert_eq!(motion.theme_toggle.target(), 1.0, "still a dark tier");
        assert_eq!(motion.extra_dark_toggle.target(), 1.0);
        assert!(motion.is_animating());
        motion.tick_dt(FRAME);
        assert!(motion.extra_dark_toggle.value() > 0.0);
        for _ in 0..60 {
            motion.tick_dt(FRAME);
        }
        assert_eq!(motion.extra_dark_toggle.value(), 1.0);

        // Reduced motion snaps the tier switch instantly.
        update(&mut state, AppMessage::ToggleReducedMotion);
        update(&mut state, AppMessage::ToggleExtraDark); // Extra Dark -> Dark
        motion.sync_targets(&state);
        assert!(!motion.is_animating());
        assert_eq!(motion.extra_dark_toggle.value(), 0.0);
    }

    #[test]
    fn reduced_motion_snaps_all_springs_at_zero_ms() {
        let mut state = boot();
        let mut motion = open_all(&mut state);
        // Open modals/inspector animate for a few frames first.
        motion.tick_dt(FRAME);
        motion.tick_dt(FRAME);
        assert!(motion.is_animating());
        assert!(motion.search_modal.value() < 1.0);

        // Toggle reduced motion mid-flight, then sync: instant snap, 0ms.
        update(&mut state, AppMessage::ToggleReducedMotion);
        motion.sync_targets(&state);
        assert!(!motion.is_animating(), "reduced motion must snap instantly");
        assert_eq!(motion.search_modal.value(), 1.0);
        assert_eq!(motion.search_results.value(), 1.0);
        assert_eq!(motion.inspector.value(), 1.0);
        assert_eq!(motion.reduced_motion_toggle.value(), 1.0);
        // Swapping Search -> Quick Capture under reduced motion snaps both
        // drawers instantly (the core keeps the two modals exclusive).
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
        );
        motion.sync_targets(&state);
        assert!(!motion.is_animating());
        assert_eq!(motion.quick_capture_modal.value(), 1.0);
        assert_eq!(motion.search_modal.value(), 0.0);
        assert_eq!(motion.search_results.value(), 0.0);
        // Ticking under reduced motion stays snapped with zero motion.
        let before = motion.search_modal.value();
        motion.tick(Instant::now() + Duration::from_millis(200));
        assert_eq!(motion.search_modal.value(), before);
        assert!(!motion.is_animating());
    }

    #[test]
    fn reduced_motion_boot_builds_snapped_springs() {
        let mut state = boot();
        update(&mut state, AppMessage::ToggleReducedMotion);
        update(&mut state, AppMessage::ToggleSearch);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("note".to_owned()),
        );
        let motion = MotionState::from_state(&state);
        assert!(!motion.is_animating());
        assert_eq!(motion.search_modal.value(), 1.0);
        assert_eq!(motion.search_results.value(), 1.0);
        assert_eq!(motion.reduced_motion_toggle.value(), 1.0);
    }

    #[test]
    fn departing_capture_is_retained_while_inspector_slides_out() {
        let mut state = boot();
        let cap_id_0 = state.captures[0].id.clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectCapture(cap_id_0)),
        );
        let mut motion = MotionState::from_state(&state);
        assert_eq!(
            motion.visible_inspector_capture_id(),
            state.selected_capture.as_deref()
        );

        // Deselect mid-inspector-life: the capture stays rendered while the
        // spring retracts.
        motion.tick_dt(FRAME);
        assert!(motion.inspector.value() > 0.0);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::DeselectCapture),
        );
        motion.sync_targets(&state);
        let departing = state.captures[0].id.clone();
        assert_eq!(
            motion.visible_inspector_capture_id(),
            Some(departing.as_str()),
            "departing capture must be retained while sliding out"
        );

        // Once the spring settles at 0.0 the retention is dropped.
        for _ in 0..60 {
            motion.tick_dt(FRAME);
        }
        assert!(!motion.inspector.is_animating());
        assert_eq!(motion.inspector.value(), 0.0);
        assert_eq!(motion.visible_inspector_capture_id(), None);
    }

    #[test]
    fn selecting_a_new_capture_replaces_departing_retention() {
        let mut state = boot();
        let cap_id_0 = state.captures[0].id.clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectCapture(cap_id_0)),
        );
        let mut motion = MotionState::from_state(&state);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::DeselectCapture),
        );
        motion.sync_targets(&state);
        assert!(motion.visible_inspector_capture_id().is_some());

        let cap_id_1 = state.captures[1].id.clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectCapture(cap_id_1)),
        );
        motion.sync_targets(&state);
        assert_eq!(
            motion.visible_inspector_capture_id(),
            Some(state.captures[1].id.as_str())
        );
    }

    #[test]
    fn reduced_motion_deselect_clears_departing_immediately() {
        let mut state = boot();
        let cap_id_0 = state.captures[0].id.clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectCapture(cap_id_0)),
        );
        update(&mut state, AppMessage::ToggleReducedMotion);
        let mut motion = MotionState::from_state(&state);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::DeselectCapture),
        );
        motion.sync_targets(&state);
        assert!(!motion.is_animating());
        assert_eq!(motion.inspector.value(), 0.0);
        assert_eq!(motion.visible_inspector_capture_id(), None);
    }

    #[test]
    fn task_check_progress_animates_to_complete_and_back() {
        let mut state = boot();
        let mut motion = MotionState::from_state(&state.clone());
        let task = state
            .tasks
            .iter()
            .find(|t| t.status != crate::app::TaskStatus::Completed)
            .expect("boot has an open task")
            .id
            .clone();
        assert_eq!(motion.task_check_progress(&task), 0.0);

        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleTaskComplete(task.clone())),
        );
        motion.sync_targets(&state);
        assert!(motion.is_animating());
        motion.tick_dt(FRAME);
        let partial = motion.task_check_progress(&task);
        assert!(
            partial > 0.0 && partial <= 1.0,
            "partial progress {partial}"
        );
        assert_eq!(motion.task_check_progress("no-such-task"), 0.0);

        for _ in 0..60 {
            motion.tick_dt(FRAME);
        }
        assert!(!motion.is_animating());
        assert_eq!(motion.task_check_progress(&task), 1.0);

        // Untoggle retracts the checkmark with the same spring.
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleTaskComplete(task.clone())),
        );
        motion.sync_targets(&state);
        assert!(motion.is_animating());
        for _ in 0..60 {
            motion.tick_dt(FRAME);
        }
        assert_eq!(motion.task_check_progress(&task), 0.0);
    }

    #[test]
    fn tick_with_instant_advances_frames_and_first_tick_is_zero() {
        let mut state = boot();
        let mut motion = MotionState::from_state(&state);
        update(&mut state, AppMessage::ToggleTheme);
        motion.sync_targets(&state);
        let t0 = Instant::now();
        // First tick at (or before) the boot instant advances 0 seconds.
        motion.tick(t0);
        assert_eq!(motion.theme_toggle.value(), 0.0);
        // A 1/60s frame moves the theme spring off its resting value.
        motion.tick(t0 + Duration::from_nanos((FRAME * 1e9) as u64));
        assert!(motion.theme_toggle.value() > 0.0);
        // An out-of-order (earlier) instant must not panic or rewind.
        motion.tick(t0);
        assert!(motion.theme_toggle.value() > 0.0);
    }

    #[test]
    fn frame_rate_independence_under_fixed_substeps() {
        // 240 tiny frames vs 24 big frames of equal total time land together.
        let mut slow = Spring::new(DRAWER, 0.0);
        let mut fast = Spring::new(DRAWER, 0.0);
        slow.set_target(1.0);
        fast.set_target(1.0);
        for _ in 0..24 {
            slow.tick_dt(1.0 / 24.0);
        }
        for _ in 0..240 {
            fast.tick_dt(1.0 / 240.0);
        }
        assert!(!slow.is_animating());
        assert!(!fast.is_animating());
        assert_eq!(slow.value(), fast.value());
    }

    #[test]
    fn springs_come_from_the_theme_tokens_only() {
        assert_eq!(SNAPPY.stiffness, 520.0);
        assert_eq!(DRAWER.stiffness, 380.0);
        assert_eq!(MODAL.stiffness, 440.0);
        // The re-exported alias resolves to the same theme presets.
        assert_eq!(springs::SNAPPY, SNAPPY);
        assert_eq!(springs::DRAWER, DRAWER);
        assert_eq!(springs::MODAL, MODAL);
    }

    #[test]
    fn mobile_parity_timing_and_press_constants_match_spec() {
        assert_eq!(MASCOT_FRAME_MS, 900);
        assert_eq!(CHECK_BEAT_MS, 180);
        assert_eq!(CHECK_EASE_OUT_MS, 160);
        assert_eq!(TOAST_AUTO_HIDE_MS, 3000);
        assert!((PRESS_SCALE - 0.97).abs() < 1e-6);
    }

    #[test]
    fn tick_meeting_reels_advances_the_deck_only_while_it_needs_frames() {
        let mut state = crate::app::boot();
        // A closed overlay never pulses the frame stream.
        assert!(!is_active_pulse(&state));
        state.meeting.open = true;
        state.meeting.phase = MeetingPhase::Recording;
        assert!(is_active_pulse(&state));
        let now = Instant::now();
        // First tick: no prior frame stamp → dt 0, the ramp anchors from rest.
        tick_meeting_reels(&mut state, now);
        assert_eq!(state.meeting.left_angle_deg, 0.0);
        // A later tick steps both reels forward (the take-up faster).
        let later = now
            .checked_add(std::time::Duration::from_millis(16))
            .expect("monotonic clock has 16ms of headroom");
        tick_meeting_reels(&mut state, later);
        assert!(state.meeting.left_angle_deg > 0.0);
        assert!(state.meeting.right_angle_deg > state.meeting.left_angle_deg);
        // Paused at rest with no pulse: the gate releases (0% idle CPU).
        state.meeting.phase = MeetingPhase::Paused;
        state.meeting.reel_velocity = 0.0;
        assert!(!is_active_pulse(&state));
    }

    #[test]
    fn tape_ask_busy_keeps_the_frame_stream_alive() {
        let mut state = crate::app::boot();
        // A settled Ask session never pulses the frame stream.
        assert!(!is_active_pulse(&state));
        state.tape_ask.busy = true;
        // The animated `Thinking…` indicator needs the frame stream.
        assert!(is_active_pulse(&state));
        state.tape_ask.busy = false;
        assert!(!is_active_pulse(&state));
    }
}
