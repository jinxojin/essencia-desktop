//! Shell runtime state, UI message enum, pointer/hotkey routing, and frame predicates.

use crate::app::ipc_runtime::{RebindOutcome, rebind_global_hotkeys};
use crate::app::{
    self, AiRuntime, AppMessage, AppState, CaptureMessage, GlobalHotkeyBackend,
    GlobalHotkeyBindings, HotkeyCombo, HotkeyMessage, SettingsTab, SidebarMode, StoreRuntime,
    TriggerCommand, VoiceCaptureMode, WorkspaceView, default_ipc_socket_path,
};
use crate::ui::keyboard::sidebar_nav_shortcut;
use crate::ui::motion::{MotionState, is_active_pulse};
use crate::ui::views;
use iced::Task;
use iced::window::{Event as WindowEventKind, Id as WindowId};
use std::time::{Duration, Instant};

use super::launch::LaunchOptions;
use super::update::{batch_effects, update_app};

/// The Iced shell state: the pure [`AppState`] core plus the [`MotionState`]
/// spring set mirroring it. Views read both; every spring target is synced
/// from app state inside [`update_shell`], so app-core stays animation-free.
#[derive(Debug, Clone)]
pub struct ShellState {
    /// The pure app-core state.
    pub app: AppState,
    /// Per-widget damped springs synced from `app` every transition.
    pub motion: MotionState,
    /// Optional opaque local SQLite + FTS5 runtime (`None` in pure unit
    /// tests, so [`ShellState::new`] stays zero-IO).
    pub(super) store: Option<StoreRuntime>,
    /// Opaque Local AI + media runtime (screen capture, voice recorder,
    /// capture pipeline). Zero-IO on construction; never `None`.
    pub ai_runtime: AiRuntime,
    /// Session-only launch overrides re-applied after every
    /// [`AppMessage::WorkspaceLoaded`], so `--dark`/`--no-motion` beat the
    /// persisted preferences without ever writing them back.
    pub(super) cli: LaunchOptions,
    /// Monotonic sequence stamping each Essential Key press: a hold-threshold
    /// reply carrying a stale sequence is dropped (the key was released or
    /// re-pressed since the timer was armed).
    pub(super) essential_hold_seq: u64,
    /// `true` while the Essential Key is physically held down.
    pub(super) essential_key_down: bool,
    /// `true` once the 300 ms threshold promoted this press into a
    /// hold-recording, so the release resolves as stop-and-process instead of
    /// a text tap.
    pub(super) essential_promoted_to_hold: bool,
    /// Path of the single-instance IPC socket this shell listens on
    /// (`$XDG_RUNTIME_DIR/essencia.sock`, OS data-dir fallback).
    /// Zero-IO on construction: env resolution only.
    pub ipc_socket_path: std::path::PathBuf,
    /// `true` once the Layer-4 global hotkey runtime boot has been
    /// dispatched (ADR-0007), so a repeated `WorkspaceLoaded` never starts a
    /// second manager (one process-global native hotkey bridge per process).
    pub(super) global_hotkey_runtime_started: bool,
    /// The opaque [`iced::window::Id`] of the main application window, opened
    /// at boot through the `iced::daemon` multi-window API (`None` in pure
    /// unit tests, which never run a runtime).
    pub main_window: Option<WindowId>,
    /// `true` while the MAIN window currently holds keyboard focus, tracked
    /// via per-window `iced::window::events()`. A global trigger arriving
    /// while the main window is unfocused opens the compact floating popup
    /// instead of stealing focus from the user's current workspace.
    pub main_window_focused: bool,
    /// The compact floating popup window opened for an unfocused global
    /// trigger (`None` = no overlay). Closing it — on modal dismissal or a
    /// close request — clears this field without quitting the daemon.
    pub overlay_window: Option<WindowId>,
    /// Active 3-frame Pica mascot animation frame (`0..=2`). Reset to `0` on
    /// view switches and forced to `0` under `reduced_motion`.
    pub mascot_frame: u8,
    /// Window focus flag controlling periodic mascot animation ticks
    /// (defaults to `true` so initial focused launches animate cleanly).
    pub window_focused: bool,
    /// Capture id requested via `--select <id>` waiting for the async
    /// `WorkspaceLoaded` snapshot before selecting.
    pub(super) pending_select_id: Option<String>,
}

impl ShellState {
    /// Wrap `app` with every spring already settled at its current target,
    /// so boot renders the final layout with no intro animation. Zero-IO:
    /// no runtime is constructed.
    pub fn new(app: AppState) -> Self {
        let motion = MotionState::from_state(&app);
        ShellState {
            app,
            motion,
            store: None,
            ai_runtime: AiRuntime::new(),
            cli: LaunchOptions::default(),
            essential_hold_seq: 0,
            essential_key_down: false,
            essential_promoted_to_hold: false,
            ipc_socket_path: default_ipc_socket_path(),
            global_hotkey_runtime_started: false,
            main_window: None,
            main_window_focused: false,
            overlay_window: None,
            mascot_frame: 0,
            window_focused: true,
            pending_select_id: None,
        }
    }

    /// Wrap `app` with the local [`StoreRuntime`] opened for
    /// `options.store_target()`.
    pub fn with_live_runtimes(app: AppState, options: &LaunchOptions) -> Self {
        let mut shell = Self::new(app);
        shell.cli = options.clone();
        shell.pending_select_id = options.selected_capture.clone();
        shell.store = Some(StoreRuntime::new(options.store_target()));
        shell
    }

    /// True while a Pica mascot empty state may be visible on screen, so the
    /// periodic mascot timer runs only when needed.
    pub fn mascot_visible(&self) -> bool {
        if self.app.search_overlay.search_open {
            let q = self.app.search_overlay.search_query.trim();
            if q.is_empty()
                || (app::search_captures(&self.app, q).is_empty()
                    && app::search_tasks(&self.app, q).is_empty())
            {
                return true;
            }
        }
        match self.app.view {
            WorkspaceView::ForYou => self.app.captures.is_empty() && self.app.tasks.is_empty(),
            WorkspaceView::Library => {
                self.app.captures.is_empty() || app::library_filtered_captures(&self.app).is_empty()
            }
            WorkspaceView::Collections => self.app.collections.is_empty(),
            WorkspaceView::Trash => self.app.trashed_captures.is_empty(),
            WorkspaceView::Search => {
                let q = self.app.search_overlay.search_query.trim();
                q.is_empty()
                    || (app::search_captures(&self.app, q).is_empty()
                        && app::search_tasks(&self.app, q).is_empty())
            }
            WorkspaceView::Settings => {
                self.app.settings_tab == Some(SettingsTab::PeerSync)
                    && self.app.peer_sync.paired_devices.is_empty()
            }
        }
    }
}

/// Shell-level message: app-core transitions, per-frame spring ticks, and
/// mouse pointer events forwarded ONLY while the sidebar is undocked.
/// `PartialEq` only — `PointerMoved` carries an `f32`, which is not `Eq`.
#[derive(Debug, Clone, PartialEq)]
pub enum UiMessage {
    /// Forwarded app-core transition.
    App(AppMessage),
    /// A window frame arrived: advance every spring by the frame delta.
    Frame(Instant),
    /// The cursor moved to `x` inside the window while undocked; feeds
    /// [`sidebar_hover_transition`].
    PointerMoved(f32),
    /// The cursor left the window while undocked; hides a peeking drawer.
    PointerLeft,
    /// Essential Key press (the combo bound in `app.hotkey_bindings`): arms
    /// the hold timer and resolves into a tap or a promoted hold on release.
    EssentialKeyPressed,
    /// Essential Key release: tap (< threshold) opens the text capture bar,
    /// hold (>= threshold) finishes the hold recording.
    EssentialKeyReleased,
    /// A key lift with its normalised label (emitted for every releasable
    /// key by the subscription): the shell resolves it against the Essential
    /// Key binding and ignores every other label, so tap-vs-hold keeps
    /// working on whatever key Essential Key is rebound to.
    KeyReleaseLabel(String),
    /// The hold threshold elapsed for `seq`; a stale `seq` (the key was
    /// released or re-pressed meanwhile) is dropped.
    EssentialKeyHoldThreshold(u64),
    /// The window lost focus: aborts an armed press or an in-flight hold
    /// recording so a stray capture never dangles.
    WindowUnfocused,
    /// `Ctrl/Cmd+V`: dispatches `QuickCapturePasteClipboard` only while the
    /// Essential Quick Capture bar is open — dropped otherwise so normal
    /// text-input paste keeps working.
    ClipboardPasteHotkey,
    /// Completed background task that had no message to emit.
    Noop,
    /// A semantic trigger arrived from an external `--trigger` invocation
    /// over the single-instance IPC socket: focus the window and apply the
    /// mapped app transition ([`trigger_to_app_message`]).
    IpcTrigger(TriggerCommand),
    /// A per-window event from `iced::window::events()`: main-window focus
    /// tracking, close requests, and the clean `iced::exit()` path. Tagged
    /// with the originating [`iced::window::Id`] so a floating overlay
    /// losing focus never aborts a capture the MAIN window holds.
    WindowEvent(WindowId, WindowEventKind),
    /// Periodic tick advancing the 3-frame Pica mascot animation when
    /// `!reduced_motion && window_focused && mascot_visible()`.
    MascotTick,
    /// Mouse side-button navigation (`Back` / `Forward`) on a window.
    MouseNavigate {
        /// Originating window; overlay popups ignore navigation clicks.
        window: WindowId,
        /// `true` for Forward, `false` for Back.
        forward: bool,
    },
}

/// Hold duration (ms) after which an Essential Key press promotes from tap
/// to hold-recording voice capture.
pub const ESSENTIAL_HOLD_THRESHOLD_MS: u64 = 300;

/// True exactly while the shell must subscribe to `iced::event::listen()`
/// mouse events: the sidebar is NOT Docked. While Docked the layout is
/// static, so the shell subscribes to nothing mouse-related and pays zero
/// mouse-move overhead.
pub fn should_track_sidebar_hover(shell: &ShellState) -> bool {
    shell.app.sidebar_mode != SidebarMode::Docked
}

/// Focus-time clipboard auto-probing dispatches only on the MAIN window's
/// `Focused` window event while the persisted `clipboard_suggest_enabled`
/// toggle is on; the predicate reads the app state OUTSIDE the mapping
/// closure so the closure stays zero-sized, and the disabled case produces
/// no effects on focus.
pub fn should_probe_clipboard_on_focus(shell: &ShellState) -> bool {
    shell.app.clipboard_suggest_enabled
}

/// The 30-second task-reminder timer is subscribed ONLY while the persisted
/// `task_reminders_enabled` toggle is on (mobile ADR-0099 parity, ADR-0010):
/// a disabled toggle polls nothing. The predicate reads the app state
/// OUTSIDE the mapping closure so the closure stays zero-sized.
pub fn should_poll_task_reminders(shell: &ShellState) -> bool {
    shell.app.task_reminders_enabled
}

/// Width of the left-edge hot zone that reveals the undocked sidebar.
pub const SIDEBAR_HOVER_TRIGGER_X: f32 = 14.0;

/// Hysteresis band past the drawer's right edge: the peeking drawer only
/// slides away once the cursor crosses `SIDEBAR_WIDTH + MARGIN`, so moving
/// within the drawer never dismisses it.
pub const SIDEBAR_HOVER_DISMISS_MARGIN: f32 = 12.0;

/// Pure left-edge hover rule under test — no iced, no state mutation:
/// * `cursor_x <= SIDEBAR_HOVER_TRIGGER_X` reveals the sidebar as a
///   floating Overlay, but only while Hidden (undocked) AND no modal is
///   open — a Search/Quick Capture dialog keeps the drawer suppressed.
/// * `cursor_x > views::SIDEBAR_WIDTH + SIDEBAR_HOVER_DISMISS_MARGIN` (or
///   `f32::INFINITY` for CursorLeft) slides a peeking Overlay back to
///   Hidden.
/// * Every other cursor position — and every move while Docked — returns
///   `None`, so unrelated cursor moves cause zero state updates.
pub fn sidebar_hover_transition(state: &AppState, cursor_x: f32) -> Option<AppMessage> {
    if state.sidebar_mode == SidebarMode::Docked {
        return None;
    }
    if cursor_x <= SIDEBAR_HOVER_TRIGGER_X {
        if state.sidebar_mode == SidebarMode::Hidden
            && !state.search_overlay.search_open
            && !state.quick_capture_open
            && state.image_lightbox.is_none()
            && state.context_menu.is_none()
        {
            Some(AppMessage::OpenSidebarOverlay)
        } else {
            None
        }
    } else if cursor_x > views::SIDEBAR_WIDTH + SIDEBAR_HOVER_DISMISS_MARGIN {
        if state.sidebar_mode == SidebarMode::Overlay {
            Some(AppMessage::HideSidebar)
        } else {
            None
        }
    } else {
        None
    }
}

/// Dispatch the [`AppMessage`] produced by a pointer hover transition: the
/// spring targets are resynced only when the transition actually changed
/// app state, so `None` returns instantly with zero updates.
pub(super) fn dispatch_hover(
    shell: &mut ShellState,
    target: Option<AppMessage>,
) -> Task<UiMessage> {
    let Some(message) = target else {
        return Task::none();
    };
    let (ui_task, effects) = update_app(&mut shell.app, message);
    shell.motion.sync_targets(&shell.app);
    batch_effects(
        shell.store.as_ref(),
        &shell.ai_runtime,
        ui_task.map(UiMessage::App),
        effects,
        false,
        false,
    )
}

/// Dispatches a single [`AppMessage`] through the same shell transition path
/// as hover dispatch (spring resync + effect batching): used by the Essential
/// Key gesture handlers so tap/hold/abort transitions animate and dispatch
/// media effects exactly like a keyboard-driven app message.
pub(super) fn dispatch_app(shell: &mut ShellState, message: AppMessage) -> Task<UiMessage> {
    dispatch_hover(shell, Some(message))
}

/// Arm the Essential Key hold timer for THIS press; the release resolves
/// the gesture either way, and the threshold only promotes while the same
/// press is still held (`seq` guards stale timer replies).
pub(super) fn essential_press(shell: &mut ShellState) -> Task<UiMessage> {
    shell.essential_key_down = true;
    shell.essential_promoted_to_hold = false;
    shell.essential_hold_seq += 1;
    let seq = shell.essential_hold_seq;
    // The sleep is created INSIDE the async block (deferred): calling
    // `tokio::time::sleep` eagerly would need a live reactor and panic
    // in headless unit tests — polled by Iced's tokio runtime in the
    // real shell.
    Task::perform(
        async move {
            tokio::time::sleep(Duration::from_millis(ESSENTIAL_HOLD_THRESHOLD_MS)).await;
            UiMessage::EssentialKeyHoldThreshold(seq)
        },
        |message| message,
    )
}

/// Resolve an Essential Key lift: tap (< threshold) opens the text capture
/// bar, hold (>= threshold) finishes the hold recording. A lift while no
/// gesture is armed is a plain keystroke — dropped untouched.
pub(super) fn essential_release(shell: &mut ShellState) -> Task<UiMessage> {
    if !shell.essential_key_down {
        // Plain key typed into an input: no gesture was armed.
        return Task::none();
    }
    shell.essential_key_down = false;
    if shell.essential_promoted_to_hold {
        shell.essential_promoted_to_hold = false;
        dispatch_app(
            shell,
            AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceRelease),
        )
    } else if shell.app.quick_capture_open
        && shell.app.quick_capture.voice_mode == VoiceCaptureMode::Idle
    {
        // Tap toggle: a second tap closes an open Idle text bar.
        dispatch_app(shell, AppMessage::CloseOverlay)
    } else {
        dispatch_app(
            shell,
            AppMessage::Capture(CaptureMessage::EssentialKeyTapText),
        )
    }
}

/// Resolve a Command/Alt hotkey candidate against `shell.app.hotkey_bindings`
/// (the binding table lives in app state, so this lives in the shell — the
/// subscription closure stays zero-sized): rebind capture intercepts every
/// candidate first, then the Essential Key gesture, the focus-gated paste,
/// the fixed dynamic `Ctrl+1..=N` sidebar navigation, and finally the four
/// remaining workspace shortcuts. Unbound combos touch nothing.
pub(super) fn route_hotkey_candidate(
    shell: &mut ShellState,
    combo: &HotkeyCombo,
) -> Task<UiMessage> {
    if shell.app.hotkey_rebind.rebinding_global_hotkey.is_some() {
        // Global rebind capture outranks live dispatch: the captured combo
        // (Super combos included) commits through app-core validation, which
        // owns the conflict feedback copy.
        return dispatch_app(
            shell,
            AppMessage::Hotkey(HotkeyMessage::CommitGlobalHotkeyRebind {
                combo: combo.clone(),
            }),
        );
    }
    if shell.app.hotkey_rebind.rebinding_hotkey.is_some() {
        return dispatch_app(
            shell,
            AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
                combo: combo.clone(),
            }),
        );
    }
    if *combo == shell.app.hotkey_bindings.essential_key {
        return essential_press(shell);
    }
    if *combo == shell.app.hotkey_bindings.paste {
        return if shell.app.quick_capture_open {
            dispatch_app(
                shell,
                AppMessage::Capture(CaptureMessage::QuickCapturePasteClipboard),
            )
        } else {
            Task::none()
        };
    }
    if combo.command
        && !combo.alt
        && !combo.shift
        && let Some(view) = sidebar_nav_shortcut(&combo.key)
    {
        return dispatch_app(shell, AppMessage::SelectNav(view));
    }
    let target = if *combo == shell.app.hotkey_bindings.long_voice {
        AppMessage::Capture(CaptureMessage::ToggleLongVoice)
    } else if *combo == shell.app.hotkey_bindings.search {
        AppMessage::ToggleSearch
    } else if *combo == shell.app.hotkey_bindings.sidebar {
        AppMessage::ToggleSidebar
    } else if *combo == shell.app.hotkey_bindings.settings {
        AppMessage::SelectNav(WorkspaceView::Settings)
    } else if is_unbound_ctrl_m(combo) {
        // Unbound Ctrl+M is the context tape hotkey: after rebind capture
        // and every user binding had their chance, dispatch the tape message
        // (the handler drops a marker while a take is live, opens the deck
        // otherwise).
        AppMessage::Capture(CaptureMessage::TapeModeHotkey)
    } else {
        return Task::none();
    };
    dispatch_app(shell, target)
}

/// True exactly for the unbound Ctrl+M context tape hotkey: Ctrl-only `m`
/// off macOS, where the candidate gate claims Ctrl combos (`command()`
/// aliases `control()` there). On macOS Ctrl+M never reaches the candidate
/// route — the keyboard layer dispatches the tape hotkey directly — and
/// Cmd+M stays inert (Command folds into the Logo bit, so it is excluded
/// from the Ctrl form upstream).
fn is_unbound_ctrl_m(combo: &HotkeyCombo) -> bool {
    combo.command
        && !combo.super_key
        && !combo.alt
        && !combo.shift
        && combo.key == "m"
        && !cfg!(target_os = "macos")
}

/// True while opening Settings must immediately probe hardware & preset
/// installs: the shell dispatches a follow-up `AiRefreshManagedStatus`
/// exactly when a `SelectNav(WorkspaceView::Settings)` lands while the live
/// managed-AI status snapshot is still unknown. Pure and testable.
pub fn should_probe_managed_status(message: &AppMessage, state: &AppState) -> bool {
    matches!(message, AppMessage::SelectNav(WorkspaceView::Settings))
        && state.managed_ai.managed_ai_status.is_none()
}

/// True exactly when the shell boots the Layer-4 global hotkey runtime
/// (ADR-0007): once when a `WorkspaceLoaded` settles (success or failure —
/// the built-in defaults are still a valid binding table to register).
pub fn should_start_global_hotkey_runtime(message: &AppMessage, started: bool) -> bool {
    matches!(message, AppMessage::WorkspaceLoaded(_)) && !started
}

/// True when a saved global rebind/Reset changed the binding table while the
/// native runtime is live — the shell re-registers the OS hotkeys in place
/// (executing "ApplyGlobalHotkeys"). Wayland-portal bindings are user-owned
/// (the Configure button opens the portal dialog) and Tier-3 snippets
/// regenerate live in Settings, so neither re-applies here; the Tier-3
/// `config.kdl` write stays behind the explicit opt-in Apply button.
pub fn should_reapply_global_hotkeys(
    before: &GlobalHotkeyBindings,
    state: &AppState,
    started: bool,
) -> bool {
    started
        && state.global_hotkey_status.backend == GlobalHotkeyBackend::Native
        && *before != state.global_hotkey_bindings
}

/// Pure outcome mapping for [`AppEffect::ApplyNiriGlobalHotkeys`]: decode
/// the persisted binding table, apply the managed Niri block through the
/// live runtime, and report it as [`AppMessage::NiriConfigApplied`] (the
/// feedback copy lives in app-core). A runtime that never started maps to
/// honest failure feedback instead of a silent no-op.
pub fn niri_apply_followup(encoded: &str) -> AppMessage {
    let bindings = GlobalHotkeyBindings::decode(encoded);
    match rebind_global_hotkeys(&bindings) {
        Some(Ok(RebindOutcome::Snippets { applied, .. })) => {
            AppMessage::Hotkey(HotkeyMessage::NiriConfigApplied {
                applied: applied.is_some(),
                detail: applied
                    .map(|outcome| format!("Niri global hotkey block applied ({outcome:?}).")),
            })
        }
        Some(Ok(_)) => AppMessage::Hotkey(HotkeyMessage::NiriConfigApplied {
            applied: false,
            detail: Some("this backend does not write the Niri config".to_owned()),
        }),
        Some(Err(err)) => AppMessage::Hotkey(HotkeyMessage::NiriConfigApplied {
            applied: false,
            detail: Some(err),
        }),
        None => AppMessage::Hotkey(HotkeyMessage::NiriConfigApplied {
            applied: false,
            detail: Some("global hotkey runtime is not running in this window".to_owned()),
        }),
    }
}

/// True exactly while the shell must subscribe to `iced::window::frames()`:
/// a spring is still converging OR a live pulse needs per-frame polling
/// (voice recording telemetry / AI-processing cue) AND reduced motion is
/// off. Settled, pulse-idle or reduced-motion shells subscribe to nothing
/// but the keyboard (0% idle CPU).
pub fn should_request_frames(shell: &ShellState) -> bool {
    (shell.motion.is_animating() || is_active_pulse(&shell.app)) && !shell.app.reduced_motion
}

/// True exactly while a reduced-motion shell still needs a slow live poll:
/// an active Meeting recording (meter/clock) or an in-flight Local AI job
/// (inspector telemetry strip). The shell subscribes a single 200 ms timer instead of
/// the frame stream, so reduced motion keeps its snap-instant rendering
/// while live telemetry stays honest (ADR-0111 parity).
pub fn should_poll_live_timer(shell: &ShellState) -> bool {
    shell.app.reduced_motion
        && (shell.app.meeting.recording_active() || shell.app.live_ai_progress.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::MeetingPhase;
    use crate::ui::LaunchOptions;

    /// Reduced motion + no live telemetry → the slow 200 ms timer stays
    /// subscribed to nothing (0% idle CPU).
    #[test]
    fn live_timer_is_dark_when_reduced_motion_has_nothing_live() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.app.reduced_motion = true;
        assert!(!should_poll_live_timer(&shell));

        // Full motion: the frame stream drives telemetry instead.
        let mut full = ShellState::new(LaunchOptions::default().boot());
        full.app.meeting.phase = MeetingPhase::Recording;
        assert!(!should_poll_live_timer(&full));
    }

    /// An active (non-paused) meeting recording or an in-flight AI progress
    /// tick both arm the slow timer even under reduced motion.
    #[test]
    fn live_timer_arms_for_meeting_and_ai_telemetry() {
        let mut shell = ShellState::new(LaunchOptions::default().boot());
        shell.app.reduced_motion = true;

        shell.app.meeting.phase = MeetingPhase::Recording;
        assert!(should_poll_live_timer(&shell));

        // Paused sessions still gate the Esc guard as active, so the slow
        // timer stays armed (the pill shows frozen telemetry).
        shell.app.meeting.phase = MeetingPhase::Paused;
        assert!(should_poll_live_timer(&shell));

        shell.app.meeting.phase = MeetingPhase::Idle;
        assert!(!should_poll_live_timer(&shell));

        shell.app.live_ai_progress = Some(("map".to_owned(), 2, 5));
        assert!(should_poll_live_timer(&shell));
    }
}
