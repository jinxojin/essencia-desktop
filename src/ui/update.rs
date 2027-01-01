//! Shell and app state transition orchestration with side-effect batching.

use crate::app::ipc_runtime::{
    open_global_shortcut_portal, rebind_global_hotkeys, start_global_hotkey_runtime,
};
use crate::app::{
    self, AiMessage, AiRuntime, AppEffect, AppMessage, AppState, CaptureMessage, HotkeyEffect,
    HotkeyMessage, PeerSyncMessage, SettingsTab, StoreRuntime, ThemeMode, VoiceCaptureMode,
    WorkspaceView, trigger_to_app_message,
};
use crate::ui::motion;
use iced::Task;
use iced::window::{self, Event as WindowEventKind};
use std::time::Duration;

use super::focus::quick_capture_field_focus_task;
use super::focus::{
    focus_cycle_fallback, focus_cycle_task, focus_target, focus_task_for,
    search_scroll_follow_needed, search_scroll_ratio, search_scroll_snap_task,
};
use super::shell::{
    ShellState, UiMessage, dispatch_app, dispatch_hover, essential_press, essential_release,
    niri_apply_followup, route_hotkey_candidate, should_probe_clipboard_on_focus,
    should_probe_managed_status, should_reapply_global_hotkeys, should_start_global_hotkey_runtime,
    sidebar_hover_transition,
};
use super::windows::{
    overlay_kind_for_trigger, overlay_should_close, overlay_size_for, overlay_window_settings,
};

/// Bridges UI messages into the pure app-core transition and dispatches the
/// matching tasks: the Spotlight input focus whenever Search opens (sidebar
/// button, `Ctrl+K`) or the query is cleared to empty while open, the Quick
/// Capture field focus whenever the drawer opens (`Ctrl+N`, sidebar button,
/// `--overlay quick-capture`) or `Tab`/`Shift+Tab` cycles it, and a
/// [`iced::widget::operation::snap_to`] on the Spotlight results scrollable
/// whenever the highlighted row moves or resets, so the viewport always
/// follows the cursor. Ordinary typing never refocuses.
///
/// The Search result cursor and the Quick Capture `Tab` cycle are gated here:
/// while the matching overlay is closed the mapped messages are dropped (or,
/// for `Tab`/`Shift+Tab`, fall back to [`focus_cycle_task`]) before touching
/// app state — the focused widget still receives its own key event normally,
/// so nothing is ever swallowed.
#[cfg(test)]
pub(crate) fn update(state: &mut AppState, message: AppMessage) -> Task<AppMessage> {
    update_app(state, message).0
}

/// Pure lookup of the Share-copy body the shell must write to the clipboard
/// for [`AppMessage::CopyCaptureAs`] / [`AppMessage::CopyCollectionAs`]. The
/// core transition formats and records the same text (and closes the menu);
/// the clipboard write itself is a shell-only side effect via
/// `iced::clipboard::write`. Unknown targets yield `None`, mirroring the core
/// no-op, so a stale menu never writes garbage.
pub(super) fn share_clipboard_text(state: &AppState, message: &AppMessage) -> Option<String> {
    match message {
        AppMessage::Capture(CaptureMessage::CopyCaptureAs { capture_id, format }) => state
            .captures
            .iter()
            .chain(state.trashed_captures.iter())
            .find(|capture| capture.id == *capture_id)
            .map(|capture| app::format_capture_share_text(capture, *format)),
        AppMessage::Capture(CaptureMessage::CopyCollectionAs {
            collection_id,
            format,
        }) => {
            let collection = state
                .collections
                .iter()
                .find(|collection| collection.id == *collection_id)?;
            let members: Vec<app::Capture> = app::captures_in_collection(state, collection_id)
                .into_iter()
                .cloned()
                .collect();
            Some(app::format_collection_share_text(
                collection, &members, *format,
            ))
        }
        _ => None,
    }
}

/// Deferred expiry for one info toast, armed whenever a *new* info toast
/// appears through [`update_app`]. The sleep is created inside the async
/// block (deferred), mirroring the Essential Key hold timer, so building
/// the task in headless unit tests never needs a live reactor.
pub(super) fn toast_expire_task(id: u64) -> Task<AppMessage> {
    const {
        assert!(motion::TOAST_AUTO_HIDE_MS == crate::app::INFO_TOAST_TTL_MS);
    }
    Task::perform(
        async move {
            tokio::time::sleep(Duration::from_millis(motion::TOAST_AUTO_HIDE_MS)).await;
            AppMessage::ToastExpire(id)
        },
        |message| message,
    )
}

/// Best-effort cross-platform OS notification for one fired task reminder
/// (ADR-0010): dispatched via [`crate::app::ipc_runtime::send_os_notification`]
/// with every failure ignored — the in-app info toast raised by the core
/// transition is the authoritative announcement. Compiled out under
/// `cfg(test)` so unit tests never spawn a real notification.
pub(super) fn os_notify_task_due(title: &str, due_label: &str) {
    #[cfg(not(test))]
    {
        crate::app::ipc_runtime::send_os_notification(
            "Essencia task reminder",
            &format!("{title} · due {due_label}"),
        );
    }
    #[cfg(test)]
    {
        let _ = (title, due_label);
    }
}

pub(super) fn update_app(
    state: &mut AppState,
    message: AppMessage,
) -> (Task<AppMessage>, Vec<AppEffect>) {
    // Copy-to-clipboard is executed by the shell (the core transition is a
    // deliberate no-op): iced text is not mouse-selectable, so this is the
    // only way users can lift error strings out of banners. The write is
    // confirmed with the global info toast (which expires on its own).
    if let AppMessage::CopyToClipboard(text) = message {
        crate::app::show_info_toast(state, "Copied to clipboard.".to_owned());
        let id = state.toast.as_ref().map_or(0, |toast| toast.id);
        return (
            Task::batch(vec![iced::clipboard::write(text), toast_expire_task(id)]),
            Vec::new(),
        );
    }
    // Slice 3: the Share submenu's Copy as Plaintext / Markdown is formatted
    // by the pure core and written here — capture BEFORE the core transition
    // mutates state (the copy messages close the menu but leave lists intact).
    let share_copy = share_clipboard_text(state, &message);
    // Peer-sync pairing-code copy (Phase B4a): the pure core records the
    // copied feedback; the shell performs the clipboard write here.
    let peer_copy = if matches!(
        message,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncCopyCodeRequested)
    ) && !state.peer_sync.pairing_code.is_empty()
    {
        Some(state.peer_sync.pairing_code.clone())
    } else {
        None
    };
    // LAN firewall Copy command fallback: capture the exact previewed
    // command before the core transition records the copied feedback.
    let firewall_copy = if matches!(
        message,
        AppMessage::PeerSync(PeerSyncMessage::PeerSyncCopyLanFirewallCommandRequested)
    ) {
        state
            .peer_sync
            .lan_firewall
            .command_preview
            .clone()
            .filter(|preview| !preview.trim().is_empty())
    } else {
        None
    };
    if !state.search_overlay.search_open
        && matches!(
            message,
            AppMessage::SearchMoveSelection(_) | AppMessage::SearchActivateSelected
        )
    {
        return (Task::none(), Vec::new());
    }
    if let Some(reverse) = focus_cycle_fallback(state.quick_capture_open, &message) {
        // Quick Capture CLOSED: the `Tab`/`Shift+Tab` keystroke falls back to
        // Iced's native focus traversal instead of being dropped, giving the
        // main views keyboard-only focus cycling (Phase 7). App state is
        // untouched — only the focus operation is dispatched.
        return (focus_cycle_task(reverse), Vec::new());
    }
    let open_before = state.search_overlay.search_open;
    let capture_before = state.quick_capture_open;
    let query_before = state.search_overlay.search_query.clone();
    let index_before = state.search_overlay.search_selected_index;
    // Global toast: remember the showing toast id so a transition that
    // raises a fresh info toast arms exactly one deferred expiry for it
    // (pinned error toasts never expire; a replaced toast's stale expiry
    // is dropped by the core id match).
    let toast_before = state.toast.as_ref().map(|toast| toast.id);
    let query_changed = matches!(message, AppMessage::SearchQueryChanged(_));
    let field_cycled = matches!(
        message,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { .. })
    );
    let effects = crate::app::update_with_effects(state, message);

    let mut tasks: Vec<Task<AppMessage>> = Vec::new();
    if let Some(toast) = &state.toast
        && !toast.is_pinned()
        && Some(toast.id) != toast_before
    {
        tasks.push(toast_expire_task(toast.id));
    }
    if let Some(text) = share_copy {
        tasks.push(iced::clipboard::write(text));
    }
    if let Some(text) = peer_copy {
        tasks.push(iced::clipboard::write(text));
    }
    if let Some(text) = firewall_copy {
        tasks.push(iced::clipboard::write(text));
    }
    if let Some(target) = focus_target(open_before, capture_before, &query_before, state) {
        tasks.push(focus_task_for(target));
    }
    if field_cycled && state.quick_capture_open {
        tasks.push(quick_capture_field_focus_task(state.quick_capture_field));
    }
    if search_scroll_follow_needed(index_before, query_changed, state) {
        let query = state.search_overlay.search_query.trim();
        let total =
            app::search_captures(state, query).len() + app::search_tasks(state, query).len();
        tasks.push(search_scroll_snap_task(search_scroll_ratio(
            state.search_overlay.search_selected_index,
            total,
        )));
    }
    (Task::batch(tasks), effects)
}

#[allow(
    clippy::too_many_arguments,
    reason = "runtime handles plus two edge-triggered await arms; grouping would obscure the dispatch"
)]
pub(super) fn batch_effects(
    store: Option<&StoreRuntime>,
    ai: &AiRuntime,
    ui_task: Task<UiMessage>,
    effects: Vec<AppEffect>,
    start_lan_listen: bool,
    start_auto_sync: bool,
) -> Task<UiMessage> {
    let mut tasks = vec![ui_task];
    if let Some(runtime) = store {
        if start_lan_listen {
            // Foreground LAN listener (re)armed: await its next lane
            // event and deliver it back into the pure app core.
            let rt = runtime.clone();
            tasks.push(Task::perform(rt.await_lan_listen(), |opt| {
                opt.map_or(UiMessage::Noop, UiMessage::App)
            }));
        }
        if start_auto_sync {
            // Debounced silent auto-sync finishes (after local writes):
            // await the next one and deliver it into the pure core.
            let rt = runtime.clone();
            tasks.push(Task::perform(rt.await_auto_sync_event(), |opt| {
                opt.map_or(UiMessage::Noop, UiMessage::App)
            }));
        }
        // Chain local SQLite effects sequentially so dependent writes from one
        // transition (e.g. `StoreSaveCapture` followed by `StoreSaveTask` with a
        // `capture_id` FK) always commit in emission order instead of racing.
        let mut store_chain = Task::none();
        for effect in effects.iter().filter(|effect| effect.is_store()) {
            let rt = runtime.clone();
            let next = Task::perform(rt.execute(effect.clone()), |opt| {
                opt.map_or(UiMessage::Noop, UiMessage::App)
            });
            store_chain = store_chain.chain(next);
        }
        tasks.push(store_chain);
    }
    // Media effects (screen capture, clipboard paste, voice start/stop) and
    // Local AI effects (pipeline + health probe) run through the opaque
    // AiRuntime; independent captures may race freely, so they batch instead
    // of chaining.
    for effect in effects.iter().filter(|effect| effect.is_media()) {
        let rt = ai.clone();
        tasks.push(Task::perform(rt.execute_media(effect.clone()), |opt| {
            opt.map_or(UiMessage::Noop, UiMessage::App)
        }));
    }
    for effect in effects.iter().filter(|effect| effect.is_ai()) {
        let rt = ai.clone();
        let store_opt = store.cloned();
        tasks.push(Task::perform(
            rt.execute_ai(effect.clone(), store_opt),
            |opt| opt.map_or(UiMessage::Noop, UiMessage::App),
        ));
    }
    // Task due reminders (ADR-0010): each fired reminder also sends a
    // best-effort OS notification directly here — no runtime owns Notify
    // effects, and the helper is a compile-time no-op under `cfg(test)`.
    for effect in effects.iter().filter(|effect| effect.is_notify()) {
        if let AppEffect::NotifyTaskDue { title, due_label } = effect {
            os_notify_task_due(title, due_label);
        }
    }
    Task::batch(tasks)
}

/// Abort an armed Essential Key press / in-flight hold recording so a stray
/// capture never dangles when the window actually HOLDING the capture loses
/// focus (the main window, or the floating popup while one is open).
pub(super) fn abort_capture_hold(shell: &mut ShellState) -> Task<UiMessage> {
    if shell.essential_key_down
        || shell.app.quick_capture.voice_mode == VoiceCaptureMode::HoldRecording
    {
        shell.essential_key_down = false;
        shell.essential_promoted_to_hold = false;
        dispatch_app(
            shell,
            AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceRelease),
        )
    } else {
        Task::none()
    }
}

/// Shell transition: [`UiMessage::App`] forwards through [`update_app`] and then
/// syncs every spring target from the evolved app state (interruptible —
/// running springs redirect without losing momentum), [`UiMessage::Frame`]
/// advances the solver by the frame delta and touches no app state, and
/// [`UiMessage::PointerMoved`] / [`UiMessage::PointerLeft`] feed the pure
/// [`sidebar_hover_transition`] — leaving app state untouched (`None`) unless
/// the left-edge hover rule actually fires. Reduced motion snaps instead of
/// animating inside [`MotionState`].
pub fn update_shell(shell: &mut ShellState, message: UiMessage) -> Task<UiMessage> {
    match message {
        UiMessage::Noop => Task::none(),
        UiMessage::MascotTick => {
            if !shell.app.reduced_motion && shell.window_focused && shell.mascot_visible() {
                shell.mascot_frame = (shell.mascot_frame + 1) % 3;
            } else {
                shell.mascot_frame = 0;
            }
            Task::none()
        }
        UiMessage::IpcTrigger(cmd) => {
            // A global desktop hotkey fired from an external `--trigger`
            // process. While the MAIN window is unfocused the user works in
            // another app/workspace, and Wayland compositors never honor
            // `gain_focus` from a background window — so instead open (or
            // reuse/resize) the compact floating popup and render the modal
            // there. Only the focused main window raises itself.
            if let Some(kind) = overlay_kind_for_trigger(cmd)
                && !shell.main_window_focused
            {
                let mut tasks: Vec<Task<UiMessage>> = Vec::new();
                match shell.overlay_window {
                    Some(existing) => {
                        tasks.push(window::resize::<UiMessage>(
                            existing,
                            overlay_size_for(kind),
                        ));
                        tasks.push(window::gain_focus::<UiMessage>(existing));
                    }
                    None => {
                        let (id, open) = window::open(overlay_window_settings(kind));
                        shell.overlay_window = Some(id);
                        tasks.push(open.map(|_| UiMessage::Noop));
                    }
                }
                if let Some(message) = trigger_to_app_message(cmd, &shell.app) {
                    tasks.push(dispatch_app(shell, message));
                }
                return Task::batch(tasks);
            }
            // Focused main window (or a `Focus` trigger): raise/focus the
            // existing window and dispatch the mapped core transition.
            let focus = window::oldest().and_then(window::gain_focus::<UiMessage>);
            match trigger_to_app_message(cmd, &shell.app) {
                Some(message) => Task::batch(vec![focus, dispatch_app(shell, message)]),
                None => focus,
            }
        }
        UiMessage::Frame(now) => {
            shell.motion.tick(now);
            // Poll the live voice recorder while a capture is recording so
            // the waveform telemetry (RMS + elapsed) stays fresh per frame.
            // The "Capture 10 seconds" enrollment sample shares the recorder
            // (ADR-0011 Slice 3), so its panel polls the same telemetry.
            let sample_recording = shell
                .app
                .voice_sample
                .as_ref()
                .is_some_and(|sample| sample.recording);
            if (shell.app.quick_capture.voice_mode != VoiceCaptureMode::Idle || sample_recording)
                && let Some((rms, elapsed_ms)) = shell.ai_runtime.live_voice_telemetry()
            {
                shell.app.quick_capture.voice_rms = rms;
                shell.app.quick_capture.voice_elapsed_ms = elapsed_ms;
            }
            // Poll the streaming Meeting recorder while a take is live so
            // the overlay meter/clock advance (ADR-0111 parity). The phase
            // is owned by the handler (pause/resume are user intent — the
            // runtime's paused flag lags a fresh toggle and would fight
            // it), so telemetry only refreshes values: a paused take
            // zeroes the meter, and the marker pulse window expires on
            // wall time. A runtime miss keeps the last known values.
            if shell.app.meeting.recording_active()
                && let Some((rms, elapsed_ms, _runtime_paused)) =
                    shell.ai_runtime.live_meeting_telemetry()
            {
                shell.app.meeting.rms =
                    if shell.app.meeting.phase == crate::app::MeetingPhase::Paused {
                        0.0
                    } else {
                        rms
                    };
                shell.app.meeting.elapsed_ms = elapsed_ms;
                if shell.app.meeting.marker_pulse_started.is_some_and(|start| {
                    start.elapsed().as_millis() >= crate::app::tape::MEETING_MARKER_PULSE_MS as u128
                }) {
                    shell.app.meeting.marker_pulse_started = None;
                }
            }
            // Reel inertia ticks only while the Tape overlay is open AND the
            // deck needs animation frames (spin-up, coast-to-stop, or the
            // marker-glow window) — `is_active_pulse` gates the frame stream,
            // so a settled overlay releases the tick with the frames (0% CPU).
            if shell.app.meeting.open && shell.app.meeting.needs_animation_frame() {
                motion::tick_meeting_reels(&mut shell.app, now);
            }
            // Mirror the in-flight Local AI stage progress into the state
            // so the inspector telemetry strip stays live (a miss keeps
            // the last known tick; the entry is dropped by the runtime
            // when the job ends).
            if let Some(progress) = shell.ai_runtime.live_ai_progress() {
                shell.app.live_ai_progress = Some(progress);
            }
            // Poll the live managed-model download while one is active so the
            // Essential Yellow progress bar animates smoothly every frame
            // (`live_download_progress` is `None` while the supervisor lock
            // is momentarily held, so a miss keeps the last known value).
            if shell.app.managed_ai.ai_download_active.is_some()
                && let Some((label, fraction)) = shell.ai_runtime.live_download_progress()
            {
                shell.app.managed_ai.ai_download_active = Some((label, fraction));
            }
            if shell.app.diarization_download_active.is_some()
                && let Some((label, fraction)) = shell.ai_runtime.live_download_progress()
            {
                shell.app.diarization_download_active = Some((label, fraction));
            }
            // Poll the inline voice memo player while playback is active so
            // the Detail Inspector scrub bar and MM:SS time advance every
            // frame; EOF auto-pause in the engine flows back through
            // telemetry, dropping the pulse and the frame stream to idle.
            if shell.app.audio_playback.is_playing()
                && let Some(telemetry) = shell.ai_runtime.live_audio_telemetry()
            {
                shell.app.audio_playback.playing = telemetry.playing;
                shell.app.audio_playback.position_ms = telemetry.position_ms;
                if telemetry.duration_ms > 0 {
                    shell.app.audio_playback.duration_ms = telemetry.duration_ms;
                }
            }
            Task::none()
        }
        UiMessage::PointerMoved(x) => {
            let target = sidebar_hover_transition(&shell.app, x);
            dispatch_hover(shell, target)
        }
        UiMessage::PointerLeft => {
            let target = sidebar_hover_transition(&shell.app, f32::INFINITY);
            dispatch_hover(shell, target)
        }
        UiMessage::MouseNavigate { window, forward } => {
            if shell.overlay_window == Some(window) {
                return Task::none();
            }
            let message = if forward {
                AppMessage::NavigateForward
            } else {
                AppMessage::NavigateBack
            };
            dispatch_app(shell, message)
        }
        UiMessage::EssentialKeyPressed => essential_press(shell),
        UiMessage::EssentialKeyHoldThreshold(seq) => {
            if shell.essential_key_down
                && seq == shell.essential_hold_seq
                && !shell.essential_promoted_to_hold
            {
                shell.essential_promoted_to_hold = true;
                dispatch_app(
                    shell,
                    AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceStart),
                )
            } else {
                Task::none()
            }
        }
        UiMessage::EssentialKeyReleased => essential_release(shell),
        UiMessage::WindowUnfocused => abort_capture_hold(shell),
        UiMessage::WindowEvent(id, event) => match event {
            WindowEventKind::Focused => {
                if shell.main_window == Some(id) {
                    shell.main_window_focused = true;
                    shell.window_focused = true;
                    // The focus-time clipboard auto-probe fires only when the
                    // MAIN window gains focus (never the floating popup), and
                    // stays gated by the persisted toggle.
                    if should_probe_clipboard_on_focus(shell) {
                        dispatch_app(
                            shell,
                            AppMessage::Capture(CaptureMessage::ClipboardProbeRequested),
                        )
                    } else {
                        Task::none()
                    }
                } else {
                    Task::none()
                }
            }
            WindowEventKind::Unfocused => {
                if shell.main_window == Some(id) {
                    shell.main_window_focused = false;
                    shell.window_focused = false;
                }
                // The Essential Key hold aborts only when the window HOLDING
                // the capture (the popup while one is open, else the main
                // window) is the one that lost focus.
                let capture_window = shell.overlay_window.or(shell.main_window);
                if Some(id) == capture_window {
                    abort_capture_hold(shell)
                } else {
                    Task::none()
                }
            }
            WindowEventKind::CloseRequested => {
                // Neither window auto-exits (`exit_on_close_request` is
                // false): the CloseRequested→Closed round trip routes through
                // the arm below, where MAIN closes exit the daemon and popup
                // closes only clear overlay state.
                if shell.main_window == Some(id) || shell.overlay_window == Some(id) {
                    window::close::<UiMessage>(id)
                } else {
                    Task::none()
                }
            }
            WindowEventKind::Closed => {
                if shell.main_window == Some(id) {
                    iced::exit::<UiMessage>()
                } else if shell.overlay_window == Some(id) {
                    shell.overlay_window = None;
                    Task::none()
                } else {
                    Task::none()
                }
            }
            _ => Task::none(),
        },
        UiMessage::ClipboardPasteHotkey => {
            if shell.app.quick_capture_open {
                dispatch_app(
                    shell,
                    AppMessage::Capture(CaptureMessage::QuickCapturePasteClipboard),
                )
            } else {
                Task::none()
            }
        }
        UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate { combo })) => {
            route_hotkey_candidate(shell, &combo)
        }
        UiMessage::KeyReleaseLabel(label) => {
            // Tap-vs-hold on whatever key Essential Key is bound to: only a
            // lift of the bound key while a gesture is armed resolves.
            if shell.essential_key_down && label == shell.app.hotkey_bindings.essential_key.key {
                essential_release(shell)
            } else {
                Task::none()
            }
        }
        UiMessage::App(message) => {
            // Edge-triggered: a LAN listener that
            // just started gets its await task, and every lane event the
            // await delivers (pair prompt, accepted-peer notice, expiry
            // clear, session finish) re-arms it so the next event (e.g.
            // the follow-up sync after Accept) is never missed. After a
            // finished session the re-armed await resolves to `None`.
            let start_lan_listen = matches!(
                message,
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenFinished(Ok(true)))
                    | AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestReceived(_))
                    | AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestAccepted(_))
                    | AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestCleared(_))
                    | AppMessage::PeerSync(PeerSyncMessage::PeerSyncListenSessionFinished(_))
            );
            let workspace_loaded_ok = matches!(message, AppMessage::WorkspaceLoaded(Ok(_)));
            // Silent auto-sync await arms at boot (first workspace load)
            // and re-arms on every finished debounced sync.
            let start_auto_sync = workspace_loaded_ok
                || matches!(
                    message,
                    AppMessage::PeerSync(PeerSyncMessage::PeerSyncAutoSyncFinished(_))
                );
            // Captured BEFORE the message moves into the core update: opening
            // Settings with an unknown managed status probes hardware & preset
            // installs immediately instead of waiting for a manual Refresh.
            let probe_managed_status = should_probe_managed_status(&message, &shell.app);
            // Also captured BEFORE the core transition so a saved global
            // rebind/Reset can be diffed against the previous binding table,
            // and the Layer-4 runtime boot is decided once (Slice 3, ADR-0007).
            let hotkey_bindings_before = shell.app.global_hotkey_bindings.clone();
            let start_hotkey_runtime =
                should_start_global_hotkey_runtime(&message, shell.global_hotkey_runtime_started);
            // Captured BEFORE the core transition moves `message`: activating
            // a Spotlight hit hands keyboard focus back to the main window
            // once the floating popup closes.
            let search_hit_activated = matches!(message, AppMessage::OpenSearchResult(_));
            let view_before = shell.app.view;
            let (ui_task, effects) = update_app(&mut shell.app, message);
            if shell.app.view != view_before || shell.app.reduced_motion {
                shell.mascot_frame = 0;
            }
            let mut deferred_tasks: Vec<Task<UiMessage>> = Vec::new();
            if workspace_loaded_ok {
                // Session-only CLI overrides beat the persisted preferences
                // loaded from the store, without touching what is saved.
                if shell.cli.dark {
                    shell.app.theme = ThemeMode::dark_tier(shell.app.extra_dark_preferred);
                }
                if shell.cli.no_motion {
                    shell.app.reduced_motion = true;
                    shell.mascot_frame = 0;
                }
                if let Some(tab) = shell.cli.settings_tab {
                    shell.app.view = WorkspaceView::Settings;
                    shell.app.settings_tab = Some(tab);
                    if tab == SettingsTab::LocalAi
                        && shell.app.managed_ai.managed_ai_status.is_none()
                    {
                        deferred_tasks.push(dispatch_app(
                            shell,
                            AppMessage::Ai(AiMessage::AiRefreshManagedStatus),
                        ));
                    }
                }
                if let Some(id) = shell.pending_select_id.take()
                    && shell
                        .app
                        .captures
                        .iter()
                        .chain(shell.app.trashed_captures.iter())
                        .any(|c| c.id == id)
                {
                    deferred_tasks.push(dispatch_app(
                        shell,
                        AppMessage::Capture(CaptureMessage::SelectCapture(id)),
                    ));
                }
            }
            // Resync after any override; reduced motion snaps so the boot
            // load never plays an intro animation.
            shell.motion.sync_targets(&shell.app);
            // Layer-2 execution of Hotkey-family effects (Slice 3, ADR-0007):
            // the portal dialog runs against the live runtime, and the Niri
            // Apply maps its outcome back into app-core feedback.
            let mut tasks: Vec<Task<UiMessage>> = deferred_tasks;
            // Overlay lifecycle: once BOTH modal dialogs are closed (Esc,
            // Close, Submit, voice stop-and-process, or an activated Search
            // hit), the standalone card the popup renders is gone, so the
            // popup window closes itself and `overlay_window` clears without
            // quitting the daemon. An activated Search hit additionally
            // focuses the main window.
            if shell.overlay_window.is_some()
                && overlay_should_close(&shell.app)
                && let Some(id) = shell.overlay_window.take()
            {
                tasks.push(window::close::<UiMessage>(id));
            }
            if search_hit_activated && let Some(main) = shell.main_window {
                tasks.push(window::gain_focus::<UiMessage>(main));
            }
            for effect in effects.iter().filter(|effect| effect.is_hotkey()) {
                if matches!(
                    effect,
                    AppEffect::Hotkey(HotkeyEffect::OpenGlobalShortcutPortal)
                ) {
                    tasks.push(Task::perform(open_global_shortcut_portal(), |outcome| {
                        if let Err(err) = outcome {
                            tracing::warn!(%err, "global shortcut portal request failed");
                        }
                        UiMessage::Noop
                    }));
                } else if let AppEffect::Hotkey(HotkeyEffect::ApplyNiriGlobalHotkeys { bindings }) =
                    effect
                {
                    tasks.push(dispatch_app(shell, niri_apply_followup(bindings)));
                }
            }
            // ApplyGlobalHotkeys semantics: a saved rebind/Reset that landed
            // while the native runtime is live re-registers the OS hotkeys in
            // place. Tier 2 bindings are user-owned; Tier 3 regenerates its
            // snippet live in Settings (opt-in Apply runs through the effect).
            if should_reapply_global_hotkeys(
                &hotkey_bindings_before,
                &shell.app,
                shell.global_hotkey_runtime_started,
            ) && let Some(Err(err)) = rebind_global_hotkeys(&shell.app.global_hotkey_bindings)
            {
                tracing::warn!(%err, "global hotkey re-register failed");
            }
            if start_hotkey_runtime {
                shell.global_hotkey_runtime_started = true;
                let bindings = shell.app.global_hotkey_bindings.clone();
                #[cfg(all(any(target_os = "windows", target_os = "macos"), not(test)))]
                let sync_status =
                    crate::app::ipc_runtime::try_start_native_global_hotkeys_on_main_thread(
                        bindings.clone(),
                    );
                #[cfg(not(all(any(target_os = "windows", target_os = "macos"), not(test))))]
                let sync_status: Option<crate::app::GlobalHotkeyStatus> = None;

                if let Some(status) = sync_status {
                    tasks.push(Task::done(UiMessage::App(AppMessage::Hotkey(
                        HotkeyMessage::GlobalHotkeyStatusUpdated(status),
                    ))));
                } else {
                    tasks.push(Task::perform(
                        start_global_hotkey_runtime(bindings),
                        |status| {
                            UiMessage::App(AppMessage::Hotkey(
                                HotkeyMessage::GlobalHotkeyStatusUpdated(status),
                            ))
                        },
                    ));
                }
            }
            tasks.push(batch_effects(
                shell.store.as_ref(),
                &shell.ai_runtime,
                ui_task.map(UiMessage::App),
                effects,
                start_lan_listen,
                start_auto_sync,
            ));
            if probe_managed_status {
                tasks.push(dispatch_app(
                    shell,
                    AppMessage::Ai(AiMessage::AiRefreshManagedStatus),
                ));
            }
            Task::batch(tasks)
        }
    }
}
