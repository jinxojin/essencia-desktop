use super::*;
use crate::app::{
    self, APP_TITLE, AiMessage, AppMessage, CaptureMessage, ClipboardPreview, HotkeyCombo,
    HotkeyMessage, LocalWorkspaceData, QuickCaptureField, SettingsTab, SidebarMode,
    StoreOpenTarget, StoreRuntime, ThemeMode, TriggerCommand, VoiceCaptureMode, WorkspaceView,
};
use crate::ui::motion::is_active_pulse;
use crate::ui::views;
use iced::Size;
use iced::window::{self, Event as WindowEventKind, Id as WindowId};
use std::time::Instant;

fn args(values: &[&str]) -> impl Iterator<Item = String> {
    values
        .iter()
        .map(|value| value.to_string())
        .collect::<Vec<String>>()
        .into_iter()
}

#[test]
fn defaults_are_light_and_for_you() {
    let options = LaunchOptions::default();
    assert!(!options.dark);
    assert_eq!(options.view, WorkspaceView::ForYou);
    assert_eq!(LaunchOptions::parse(std::iter::empty()), options);
}

#[test]
fn trigger_flags_parse_aliases_and_reject_unknown_values() {
    assert_eq!(
        LaunchOptions::parse(args(&["--trigger", "capture"])).trigger,
        Some(TriggerCommand::Capture)
    );
    assert_eq!(
        LaunchOptions::parse(args(&["-t", "search"])).trigger,
        Some(TriggerCommand::Search)
    );
    assert_eq!(
        LaunchOptions::parse(args(&["--trigger", "bogus"])).trigger,
        None
    );
    assert_eq!(LaunchOptions::parse(args(&["--trigger"])).trigger, None);
    assert!(LaunchOptions::parse(args(&["--new-instance"])).new_instance);
    assert!(!LaunchOptions::default().new_instance);
}

#[test]
fn ipc_trigger_capture_opens_quick_capture_with_screen_grab() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let task = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Capture));
    assert!(shell.app.quick_capture_open);
    assert!(shell.app.quick_capture.screen_capturing);
    assert!(
        task.units() > 0,
        "window focus + capture effects are dispatched"
    );
}

#[test]
fn ipc_trigger_voice_toggles_long_recording() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Voice));
    assert_eq!(
        shell.app.quick_capture.voice_mode,
        VoiceCaptureMode::LongRecording
    );
    let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Voice));
    assert_eq!(shell.app.quick_capture.voice_mode, VoiceCaptureMode::Idle);
}

#[test]
fn ipc_trigger_search_opens_spotlight_but_leaves_it_open_when_already_open() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Search));
    assert!(shell.app.search_overlay.search_open);
    shell.app.search_overlay.search_query = "held".to_owned();
    let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Search));
    assert!(
        shell.app.search_overlay.search_open,
        "an open Spotlight stays untouched"
    );
    assert_eq!(shell.app.search_overlay.search_query, "held");
}

#[test]
fn ipc_trigger_focus_changes_no_app_state() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Focus));
    assert!(!shell.app.quick_capture_open);
    assert!(!shell.app.search_overlay.search_open);
    assert_eq!(shell.app.quick_capture.voice_mode, VoiceCaptureMode::Idle);
}

#[test]
fn dark_flag_sets_dark_theme() {
    let options = LaunchOptions::parse(args(&["--dark"]));
    assert!(options.dark);
    assert_eq!(options.view, WorkspaceView::ForYou);
    assert_eq!(options.boot().theme, ThemeMode::Dark);
}

#[test]
fn view_flag_parses_every_destination() {
    for (flag, view) in [
        ("for-you", WorkspaceView::ForYou),
        ("library", WorkspaceView::Library),
        ("collections", WorkspaceView::Collections),
        ("search", WorkspaceView::Search),
        ("settings", WorkspaceView::Settings),
    ] {
        assert_eq!(LaunchOptions::parse(args(&["--view", flag])).view, view);
        assert_eq!(LaunchOptions::parse_view(flag), Some(view));
    }
}

#[test]
fn combined_flags_apply_theme_and_view_to_boot() {
    let options = LaunchOptions::parse(args(&["--dark", "--view", "settings"]));
    assert!(options.dark);
    assert_eq!(options.view, WorkspaceView::Settings);
    let state = options.boot();
    assert_eq!(state.theme, ThemeMode::Dark);
    assert_eq!(state.view, WorkspaceView::Settings);
    assert_eq!(state.status, app::INITIAL_STATUS);
    assert!(!state.sync_status.connected);
}

#[test]
fn unknown_view_value_and_unknown_args_fall_back_to_defaults() {
    let options = LaunchOptions::parse(args(&["--view", "bogus", "--wat"]));
    assert_eq!(options, LaunchOptions::default());
    assert!(LaunchOptions::parse_view("bogus").is_none());
    assert!(LaunchOptions::parse_view("Settings").is_none());
    assert!(LaunchOptions::parse_view("conversations").is_none());
}

#[test]
fn missing_view_value_keeps_default_view() {
    let options = LaunchOptions::parse(args(&["--dark", "--view"]));
    assert!(options.dark);
    assert_eq!(options.view, WorkspaceView::ForYou);
}

#[test]
fn overlay_flag_opens_quick_capture_or_search_on_boot() {
    let qc = LaunchOptions::parse(args(&["--overlay", "quick-capture"]));
    assert_eq!(qc.overlay, LaunchOverlay::QuickCapture);
    assert!(qc.boot().quick_capture_open);
    assert!(!qc.boot().search_overlay.search_open);

    let search = LaunchOptions::parse(args(&["--dark", "--overlay", "search"]));
    assert_eq!(search.overlay, LaunchOverlay::Search);
    assert!(search.boot().search_overlay.search_open);
    assert!(!search.boot().quick_capture_open);
    assert!(search.boot().search_overlay.search_query.is_empty());
}

#[test]
fn query_flag_prefills_the_search_dialog_on_boot() {
    let expanded = LaunchOptions::parse(args(&["--overlay", "search", "--query", "launch"]));
    assert_eq!(expanded.query, "launch");
    let state = expanded.boot();
    assert!(state.search_overlay.search_open);
    assert_eq!(state.search_overlay.search_query, "launch");
}

#[test]
fn query_flag_without_value_or_unknown_args_keep_defaults() {
    let missing = LaunchOptions::parse(args(&["--query"]));
    assert_eq!(missing, LaunchOptions::default());
    assert!(missing.boot().search_overlay.search_query.is_empty());

    let combined = LaunchOptions::parse(args(&["--dark", "--query", "voice", "--wat"]));
    assert!(combined.dark);
    assert_eq!(combined.query, "voice");
    assert_eq!(combined.overlay, LaunchOverlay::None);
}

#[test]
fn select_flag_defaults_none_and_opens_the_inspector_on_boot() {
    assert_eq!(LaunchOptions::default().selected_capture, None);

    let options = LaunchOptions::parse(args(&["--dark", "--select", "cap-shot-1"]));
    assert_eq!(options.selected_capture.as_deref(), Some("cap-shot-1"));
    let state = options.boot();
    assert_eq!(state.selected_capture.as_deref(), Some("cap-shot-1"));
    assert_eq!(state.theme, ThemeMode::Dark);
}

#[test]
fn select_flag_missing_or_blank_value_keeps_default_and_combines_with_view() {
    let missing = LaunchOptions::parse(args(&["--select"]));
    assert_eq!(missing, LaunchOptions::default());
    assert!(missing.boot().selected_capture.is_none());

    let blank = LaunchOptions::parse(args(&["--select", "   "]));
    assert_eq!(blank.selected_capture, None);

    let combined = LaunchOptions::parse(args(&["--view", "library", "--select", "cap-web-1"]));
    assert_eq!(combined.view, WorkspaceView::Library);
    assert_eq!(combined.selected_capture.as_deref(), Some("cap-web-1"));
    let state = combined.boot();
    assert_eq!(state.view, WorkspaceView::Library);
    assert_eq!(state.selected_capture.as_deref(), Some("cap-web-1"));
}

#[test]
fn search_input_id_is_stable_and_shared_across_modules() {
    assert_eq!(views::search_input_id(), views::search_input_id());
    assert_eq!(
        views::search_input_id(),
        iced::widget::Id::new(views::SEARCH_INPUT_ID)
    );
    assert_eq!(views::search_input_id(), views::modals::search_input_id());
    assert_eq!(views::SEARCH_INPUT_ID, "spotlight-search-input");
}

#[test]
fn search_dialog_constructs_one_tree_for_idle_and_active_states() {
    // Idle: unified tree with zero-height result and footer slots.
    let idle = LaunchOptions::default().boot();
    let _ = views::modals::search_dialog(&idle);
    // Active (typing): the SAME tree expands downward with results.
    let mut typing = LaunchOptions::default().boot();
    let _ = update(&mut typing, AppMessage::ToggleSearch);
    let _ = update(
        &mut typing,
        AppMessage::SearchQueryChanged("launch".to_owned()),
    );
    let _ = views::modals::search_dialog(&typing);
    // Whitespace-only query renders the idle collapse again.
    let blank = LaunchOptions::parse(args(&["--overlay", "search", "--query", "   "]));
    let blank_state = blank.boot();
    let _ = views::modals::search_dialog(&blank_state);
    // Non-matching query renders the empty-match state inside the tree.
    let _ = update(
        &mut typing,
        AppMessage::SearchQueryChanged("zzz-no-match".to_owned()),
    );
    let _ = views::modals::search_dialog(&typing);
}

#[test]
fn refocus_dispatches_on_open_and_clear_but_never_on_typing() {
    // Sidebar Search button / Ctrl+K: closed → open refocuses.
    let mut state = LaunchOptions::default().boot();
    let open_before = state.search_overlay.search_open;
    let query_before = state.search_overlay.search_query.clone();
    let _ = update(&mut state, AppMessage::ToggleSearch);
    assert!(state.search_overlay.search_open);
    assert!(search_should_refocus(open_before, &query_before, &state));

    // Ordinary typing while open never refocuses (caret stays put).
    let open_before = state.search_overlay.search_open;
    let query_before = state.search_overlay.search_query.clone();
    let _ = update(
        &mut state,
        AppMessage::SearchQueryChanged("launch".to_owned()),
    );
    assert!(state.search_overlay.search_open);
    assert!(!search_should_refocus(open_before, &query_before, &state));

    // More typing ("launch" → "launch pad") also never refocuses.
    let open_before = state.search_overlay.search_open;
    let query_before = state.search_overlay.search_query.clone();
    let _ = update(
        &mut state,
        AppMessage::SearchQueryChanged("launch pad".to_owned()),
    );
    assert!(!search_should_refocus(open_before, &query_before, &state));

    // Clear inside Search (query → empty while open) refocuses.
    let open_before = state.search_overlay.search_open;
    let query_before = state.search_overlay.search_query.clone();
    let _ = update(&mut state, AppMessage::SearchQueryChanged(String::new()));
    assert!(state.search_overlay.search_open);
    assert!(search_should_refocus(open_before, &query_before, &state));

    // Closing paths never refocus: ToggleSearch close, ESC, result open.
    let open_before = state.search_overlay.search_open;
    let query_before = state.search_overlay.search_query.clone();
    let _ = update(&mut state, AppMessage::ToggleSearch);
    assert!(!state.search_overlay.search_open);
    assert!(!search_should_refocus(open_before, &query_before, &state));

    let _ = update(&mut state, AppMessage::ToggleSearch);
    let _ = update(
        &mut state,
        AppMessage::SearchQueryChanged("note".to_owned()),
    );
    let open_before = state.search_overlay.search_open;
    let query_before = state.search_overlay.search_query.clone();
    let _ = update(&mut state, AppMessage::CloseOverlay);
    assert!(!search_should_refocus(open_before, &query_before, &state));

    let _ = update(&mut state, AppMessage::ToggleSearch);
    let _ = update(
        &mut state,
        AppMessage::SearchQueryChanged("note".to_owned()),
    );
    let open_before = state.search_overlay.search_open;
    let query_before = state.search_overlay.search_query.clone();
    let first_capture = state.captures[0].id.clone();
    let _ = update(&mut state, AppMessage::OpenSearchResult(first_capture));
    assert!(!search_should_refocus(open_before, &query_before, &state));
}

#[test]
fn boot_focus_task_only_for_search_overlay() {
    assert!(!LaunchOptions::default().boots_search_focused());
    assert!(!LaunchOptions::parse(args(&["--overlay", "quick-capture"])).boots_search_focused());
    let search = LaunchOptions::parse(args(&["--overlay", "search"]));
    assert!(search.boots_search_focused());
    // The paired boot task builds without panicking for every overlay.
    let _none_task = LaunchOptions::default().boot_task();
    let _search_task = search.boot_task();
    let _focus_task = focus_search_task();
}

#[test]
fn boot_task_focuses_quick_capture_title_only_for_its_overlay() {
    // Boot tasks build without panicking for every overlay; the Quick
    // Capture overlay boot pairs with the TITLE focus task.
    let qc = LaunchOptions::parse(args(&["--overlay", "quick-capture"]));
    assert!(qc.boot().quick_capture_open);
    let _qc_task = qc.boot_task();
    let _search_task = LaunchOptions::parse(args(&["--overlay", "search"])).boot_task();
    let _none_task = LaunchOptions::default().boot_task();
    let _qc_focus = focus_task_for(FocusTarget::QuickCapture);
    let _search_focus = focus_task_for(FocusTarget::Search);
}

#[test]
fn quick_capture_open_focuses_title_but_typing_never_refocuses() {
    // Idle: nothing to focus.
    let mut state = LaunchOptions::default().boot();
    assert_eq!(focus_target(false, false, "", &state), None);

    // Ctrl+N / sidebar button: closed → open dispatches the TITLE focus.
    let _ = update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    assert!(state.quick_capture_open);
    assert_eq!(
        focus_target(false, false, "", &state),
        Some(FocusTarget::QuickCapture),
        "opening Quick Capture must focus TITLE"
    );

    // Typing inside the drawer never refocuses (caret stays put).
    let _ = update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged("Idea".to_owned())),
    );
    assert_eq!(
        focus_target(false, true, "", &state),
        None,
        "typing must never steal focus back to TITLE"
    );

    // Closing dispatches nothing.
    let _ = update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    assert!(!state.quick_capture_open);
    assert_eq!(focus_target(false, true, "", &state), None);

    // Switching from Search to Quick Capture refocuses onto TITLE.
    let mut state = LaunchOptions::default().boot();
    let _ = update(&mut state, AppMessage::ToggleSearch);
    let _ = update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    assert!(state.quick_capture_open && !state.search_overlay.search_open);
    assert_eq!(
        focus_target(true, false, "", &state),
        Some(FocusTarget::QuickCapture)
    );
}

#[test]
fn tab_falls_back_to_native_focus_cycle_outside_quick_capture() {
    // Routing gate (pure): closed → fallback with the keystroke's
    // direction, open → the drawer keeps owning Tab/Shift+Tab.
    assert_eq!(
        focus_cycle_fallback(
            false,
            &AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false })
        ),
        Some(false),
        "Tab while closed must fall forward to focus_next"
    );
    assert_eq!(
        focus_cycle_fallback(
            false,
            &AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: true })
        ),
        Some(true),
        "Shift+Tab while closed must fall back to focus_previous"
    );
    assert_eq!(
        focus_cycle_fallback(
            true,
            &AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false })
        ),
        None,
        "the open drawer owns the cycle"
    );
    assert_eq!(
        focus_cycle_fallback(false, &AppMessage::CloseOverlay),
        None,
        "only cycle messages trigger the fallback"
    );

    // Closed drawer: exactly the focus operation is dispatched and app
    // state stays untouched (the keystroke is never swallowed).
    let mut state = LaunchOptions::default().boot();
    let task = update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false }),
    );
    assert!(task.units() > 0, "Tab while closed dispatches focus_next");
    assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
    let task = update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: true }),
    );
    assert!(
        task.units() > 0,
        "Shift+Tab while closed dispatches focus_previous"
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
    assert!(!state.quick_capture_open && !state.search_overlay.search_open);

    // Open drawer: unchanged Quick Capture field cycle (Title→Details→Due
    // forward, reverse rewinds), driven by core state, not Iced ops.
    let _ = update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    assert!(state.quick_capture_open);
    let _ = update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false }),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Details);
    let _ = update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: true }),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
}

#[test]
fn quick_capture_title_id_is_stable_and_shared_across_modules() {
    assert_eq!(
        views::quick_capture_title_id(),
        iced::widget::Id::new(views::QUICK_CAPTURE_TITLE_ID)
    );
    assert_eq!(
        views::quick_capture_title_id(),
        views::modals::quick_capture_title_id()
    );
    assert_eq!(views::QUICK_CAPTURE_TITLE_ID, "quick-capture-title-input");
    // The id differs from the Spotlight input so focus targets are distinct.
    assert_ne!(views::quick_capture_title_id(), views::search_input_id());
}

#[test]
fn quiet_clear_button_is_muted_and_constructs_in_all_modes() {
    use iced::widget::button::Status as ButtonStatus;
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let theme = theme::theme_for(mode);
        let tokens = theme::tokens_for(mode);
        let idle = theme::styles::quiet_button(mode)(&theme, ButtonStatus::Active);
        assert_eq!(idle.background, None);
        assert_eq!(idle.text_color, theme::parse_hex(tokens.text_muted));
        let hovered = theme::styles::quiet_button(mode)(&theme, ButtonStatus::Hovered);
        assert_eq!(
            hovered.background,
            Some(iced::Background::Color(theme::parse_hex(
                tokens.surface_raised
            )))
        );
        let _enabled: iced::widget::Button<'static, AppMessage> =
            components::controls::quiet_text_button(mode, "Clear", Some(AppMessage::CloseOverlay));
        let _disabled: iced::widget::Button<'static, AppMessage> =
            components::controls::quiet_text_button(mode, "Clear", None);
    }
}

#[test]
fn search_scroll_ratio_clamps_proportionally_across_bounds() {
    assert_eq!(search_scroll_ratio(0, 0), 0.0);
    assert_eq!(search_scroll_ratio(0, 1), 0.0);
    assert_eq!(search_scroll_ratio(0, 5), 0.0);
    assert_eq!(search_scroll_ratio(2, 5), 0.5);
    assert_eq!(search_scroll_ratio(4, 5), 1.0);
    assert_eq!(search_scroll_ratio(99, 5), 1.0);
    assert_eq!(
        views::search_results_scroll_id(),
        iced::widget::Id::new(views::SEARCH_RESULTS_SCROLL_ID)
    );
}

#[test]
fn responsive_max_width_caps_keep_reading_narrower_than_library() {
    assert_eq!(views::CONTENT_MAX_WIDTH, 900.0);
    assert_eq!(views::LIBRARY_MAX_WIDTH, 1160.0);
    const {
        assert!(views::CONTENT_MAX_WIDTH < views::LIBRARY_MAX_WIDTH);
    }
}

#[test]
fn no_motion_flag_enables_reduced_motion_on_boot() {
    assert!(!LaunchOptions::default().no_motion);
    assert!(!LaunchOptions::default().boot().reduced_motion);

    let options = LaunchOptions::parse(args(&["--no-motion"]));
    assert!(options.no_motion);
    assert!(options.boot().reduced_motion);

    // Combines with every other flag and stays purely local.
    let combined = LaunchOptions::parse(args(&[
        "--dark",
        "--no-motion",
        "--overlay",
        "search",
        "--query",
        "voice",
    ]));
    let state = combined.boot();
    assert!(state.reduced_motion);
    assert_eq!(state.theme, ThemeMode::Dark);
    assert!(state.search_overlay.search_open);
    assert_eq!(state.search_overlay.search_query, "voice");
}

#[test]
fn shell_state_boots_settled_and_requests_no_frames() {
    let shell = ShellState::new(LaunchOptions::default().boot());
    assert!(!shell.motion.is_animating(), "boot must render settled");
    assert!(
        !should_request_frames(&shell),
        "settled shell must idle at 0%"
    );
    assert_eq!(shell.motion.sidebar_docked.value(), 1.0);
}

#[test]
fn animating_shell_subscribes_frames_until_settled() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let _ = update_shell(&mut shell, UiMessage::App(AppMessage::ToggleSidebar));
    assert_eq!(shell.app.sidebar_mode, app::SidebarMode::Hidden);
    assert!(
        shell.motion.is_animating(),
        "retargeted sidebar spring must animate"
    );
    assert!(should_request_frames(&shell));

    // Frame ticks advance the solver without touching app state.
    let app_before = shell.app.clone();
    let now = Instant::now();
    let _ = update_shell(&mut shell, UiMessage::Frame(now));
    let _ = update_shell(
        &mut shell,
        UiMessage::Frame(now + std::time::Duration::from_millis(16)),
    );
    assert_eq!(shell.app, app_before, "frames must never touch app-core");
    assert!(
        shell.motion.sidebar_docked.value() < 1.0,
        "sidebar spring must have advanced toward hidden"
    );

    // Long frame streams converge: eventually settled → frames off.
    let mut t = now + std::time::Duration::from_millis(32);
    for _ in 0..600 {
        t += std::time::Duration::from_millis(16);
        let _ = update_shell(&mut shell, UiMessage::Frame(t));
    }
    assert!(!shell.motion.is_animating());
    assert!(
        !should_request_frames(&shell),
        "settled shell re-leases frames"
    );
    assert_eq!(shell.motion.sidebar_docked.value(), 0.0);
}

#[test]
fn reduced_motion_snaps_instantly_and_never_subscribes_frames() {
    let mut shell = ShellState::new(LaunchOptions::parse(args(&["--no-motion"])).boot());
    let _ = update_shell(&mut shell, UiMessage::App(AppMessage::ToggleSidebar));
    assert!(
        !shell.motion.is_animating(),
        "reduced motion must snap instantly"
    );
    assert_eq!(shell.motion.sidebar_docked.value(), 0.0);
    assert!(!should_request_frames(&shell));

    // Even mid-session toggling of Reduce motion snaps and idles.
    let mut live = ShellState::new(LaunchOptions::default().boot());
    let _ = update_shell(&mut live, UiMessage::App(AppMessage::ToggleSidebar));
    assert!(should_request_frames(&live));
    let _ = update_shell(&mut live, UiMessage::App(AppMessage::ToggleReducedMotion));
    assert!(!live.motion.is_animating());
    assert!(!should_request_frames(&live));
}

#[test]
fn shell_copy_action_raises_an_expiring_info_toast() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    assert!(shell.app.toast.is_none());
    // The shell executes the clipboard write and confirms with the
    // global info toast (expiry armed by its deferred task).
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::CopyToClipboard("boom".to_owned())),
    );
    let toast = shell.app.toast.clone().expect("copy raises an info toast");
    assert_eq!(toast.tone, app::ToastTone::Info);
    assert!(!toast.is_pinned());
    assert!(toast.text.contains("Copied"));
    // Matching deferred expiry clears it.
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::ToastExpire(toast.id)),
    );
    assert!(shell.app.toast.is_none());
}

#[test]
fn update_shell_forwards_app_messages_and_syncs_every_spring() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let _ = update_shell(&mut shell, UiMessage::App(AppMessage::ToggleSearch));
    assert!(shell.app.search_overlay.search_open);
    assert!(
        shell.motion.search_modal.is_animating(),
        "opening Search retargets the modal spring"
    );
    assert_eq!(shell.motion.search_modal.target(), 1.0);

    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::SearchQueryChanged("launch".to_owned())),
    );
    assert_eq!(shell.motion.search_results.target(), 1.0);

    let task_id = shell.app.tasks[0].id.clone();
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleTaskComplete(
            task_id.clone(),
        ))),
    );
    assert_eq!(shell.app.tasks[0].status, app::TaskStatus::Completed);
    assert_eq!(
        shell.motion.task_checks[&task_id].target(),
        1.0,
        "task completion retargets the check spring"
    );
}

#[test]
fn sidebar_hover_transition_triggers_only_in_the_left_edge_hot_zone() {
    let mut state = LaunchOptions::default().boot();
    // Docked: every cursor position yields None — zero mouse-move work.
    assert_eq!(sidebar_hover_transition(&state, 0.0), None);
    assert_eq!(sidebar_hover_transition(&state, f32::INFINITY), None);
    let _ = update(&mut state, AppMessage::ToggleSidebar);
    assert_eq!(state.sidebar_mode, app::SidebarMode::Hidden);
    // Hot zone edge: x <= 14 reveals; x = 14.1 does not.
    assert_eq!(
        sidebar_hover_transition(&state, SIDEBAR_HOVER_TRIGGER_X),
        Some(AppMessage::OpenSidebarOverlay)
    );
    assert_eq!(sidebar_hover_transition(&state, 14.1), None);
    // Middle band on a Hidden sidebar: nothing to reveal or hide.
    assert_eq!(sidebar_hover_transition(&state, 200.0), None);
    assert_eq!(sidebar_hover_transition(&state, 1000.0), None);
}

#[test]
fn sidebar_hover_transition_hysteresis_and_modal_suppression() {
    let mut state = LaunchOptions::default().boot();
    let _ = update(&mut state, AppMessage::ToggleSidebar);
    let _ = update(&mut state, AppMessage::OpenSidebarOverlay);
    assert_eq!(state.sidebar_mode, app::SidebarMode::Overlay);
    // Inside the revealed drawer and up to right edge + 12px: keep it.
    assert_eq!(sidebar_hover_transition(&state, 5.0), None);
    assert_eq!(sidebar_hover_transition(&state, 260.0), None);
    assert_eq!(
        sidebar_hover_transition(&state, views::SIDEBAR_WIDTH + SIDEBAR_HOVER_DISMISS_MARGIN),
        None
    );
    // Crossing the boundary slides it away.
    assert_eq!(
        sidebar_hover_transition(&state, 272.1),
        Some(AppMessage::HideSidebar)
    );
    // An open Search dialog suppresses the reveal of a Hidden sidebar.
    let mut searching = LaunchOptions::default().boot();
    let _ = update(&mut searching, AppMessage::ToggleSidebar);
    let _ = update(&mut searching, AppMessage::ToggleSearch);
    assert_eq!(searching.sidebar_mode, app::SidebarMode::Hidden);
    assert_eq!(sidebar_hover_transition(&searching, 0.0), None);
    // So does an open Quick Capture drawer.
    let mut capturing = LaunchOptions::default().boot();
    let _ = update(&mut capturing, AppMessage::ToggleSidebar);
    let _ = update(
        &mut capturing,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    assert_eq!(sidebar_hover_transition(&capturing, 0.0), None);
}

#[test]
fn cursor_left_hides_a_peeking_drawer_and_nothing_else() {
    let mut state = LaunchOptions::default().boot();
    let _ = update(&mut state, AppMessage::ToggleSidebar);
    let _ = update(&mut state, AppMessage::OpenSidebarOverlay);
    assert_eq!(
        sidebar_hover_transition(&state, f32::INFINITY),
        Some(AppMessage::HideSidebar)
    );
    // CursorLeft on a settled Hidden sidebar is a no-op.
    let mut hidden = LaunchOptions::default().boot();
    let _ = update(&mut hidden, AppMessage::ToggleSidebar);
    assert_eq!(sidebar_hover_transition(&hidden, f32::INFINITY), None);
}

#[test]
fn pointer_messages_flow_only_while_undocked_with_zero_wasted_updates() {
    // Docked: the hover subscription predicate is false and stray
    // pointer messages never touch app state.
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    assert!(!should_track_sidebar_hover(&shell));
    let app_before = shell.app.clone();
    let _ = update_shell(&mut shell, UiMessage::PointerMoved(0.0));
    let _ = update_shell(&mut shell, UiMessage::PointerLeft);
    assert_eq!(shell.app, app_before, "Docked must ignore pointer events");
    assert!(!shell.motion.is_animating());

    // Undocked: predicate true; edge hover reveals Overlay with the
    // drawer spring animating.
    let _ = update_shell(&mut shell, UiMessage::App(AppMessage::ToggleSidebar));
    assert_eq!(shell.app.sidebar_mode, app::SidebarMode::Hidden);
    assert!(should_track_sidebar_hover(&shell));
    let _ = update_shell(&mut shell, UiMessage::PointerMoved(8.0));
    assert_eq!(shell.app.sidebar_mode, app::SidebarMode::Overlay);
    assert!(shell.motion.sidebar_overlay.is_animating());

    // Moves inside the hysteresis band cause zero wasted state updates.
    let app_mid = shell.app.clone();
    let _ = update_shell(&mut shell, UiMessage::PointerMoved(150.0));
    assert_eq!(shell.app, app_mid, "in-band moves must not update state");

    // Leaving the drawer past its right edge slides it back to Hidden.
    let _ = update_shell(&mut shell, UiMessage::PointerMoved(300.0));
    assert_eq!(shell.app.sidebar_mode, app::SidebarMode::Hidden);
    // And CursorLeft from a revealed drawer does the same.
    let _ = update_shell(&mut shell, UiMessage::PointerMoved(8.0));
    assert_eq!(shell.app.sidebar_mode, app::SidebarMode::Overlay);
    let _ = update_shell(&mut shell, UiMessage::PointerLeft);
    assert_eq!(shell.app.sidebar_mode, app::SidebarMode::Hidden);
}

#[test]
fn db_and_memory_flags_parse_and_map_to_store_targets() {
    assert_eq!(
        LaunchOptions::default().store_target(),
        StoreOpenTarget::DefaultFile
    );

    let db = LaunchOptions::parse(args(&["--db", "/tmp/space.db"]));
    assert_eq!(db.db_path.as_deref(), Some("/tmp/space.db"));
    assert!(!db.memory);
    match db.store_target() {
        StoreOpenTarget::File(path) => {
            assert_eq!(path, std::path::PathBuf::from("/tmp/space.db"));
        }
        other => panic!("expected File target, got {other:?}"),
    }

    let mem = LaunchOptions::parse(args(&["--memory"]));
    assert!(mem.memory);
    assert_eq!(mem.store_target(), StoreOpenTarget::InMemory);

    // --memory wins over --db when both are given.
    let both = LaunchOptions::parse(args(&["--db", "/tmp/space.db", "--memory"]));
    assert_eq!(both.store_target(), StoreOpenTarget::InMemory);

    // Missing or blank --db values fall back to the default target.
    assert_eq!(
        LaunchOptions::parse(args(&["--db"])),
        LaunchOptions::default()
    );
    assert_eq!(
        LaunchOptions::parse(args(&["--db", "   "])),
        LaunchOptions::default()
    );

    // Combines with every other flag.
    let combined = LaunchOptions::parse(args(&["--dark", "--memory", "--view", "settings"]));
    assert!(combined.dark);
    assert!(combined.memory);
    assert_eq!(combined.view, WorkspaceView::Settings);
}

#[test]
fn shell_state_new_is_zero_io_with_no_runtimes() {
    let shell = ShellState::new(LaunchOptions::default().boot());
    assert!(shell.store.is_none(), "new() must not open the store");
    assert_eq!(shell.cli, LaunchOptions::default());
    assert_eq!(shell.essential_hold_seq, 0);
    assert!(!shell.essential_key_down);
    assert!(!shell.essential_promoted_to_hold);
}

#[test]
fn essential_key_tap_opens_the_capture_bar_and_second_tap_closes_it() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
    assert!(shell.essential_key_down, "press arms the gesture");
    assert_eq!(shell.essential_hold_seq, 1, "press stamps a fresh sequence");
    assert!(!shell.essential_promoted_to_hold);
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyReleased);
    assert!(!shell.essential_key_down);
    assert!(shell.app.quick_capture_open, "tap opens the Essential bar");
    assert_eq!(shell.app.quick_capture.voice_mode, VoiceCaptureMode::Idle);
    assert!(
        shell.app.quick_capture.screen_capturing,
        "tap auto-captures the screen"
    );
    // Second tap toggles the open Idle text bar cleanly closed.
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyReleased);
    assert!(!shell.app.quick_capture_open);
    // A release with no armed press (plain `n` typed in an input) is a
    // no-op that touches nothing.
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyReleased);
    assert!(!shell.app.quick_capture_open);
}

#[test]
fn essential_key_hold_promotes_at_threshold_and_release_finishes() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
    let seq = shell.essential_hold_seq;
    // A stale threshold must never promote the current press.
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyHoldThreshold(seq - 1));
    assert!(!shell.essential_promoted_to_hold);
    // Releasing before the threshold stays a tap, not a hold.
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyReleased);
    assert!(!shell.essential_promoted_to_hold);
    // Press-and-hold past the threshold promotes into HoldRecording.
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
    let seq = shell.essential_hold_seq;
    assert_eq!(seq, 2, "every press bumps the sequence");
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyHoldThreshold(seq));
    assert!(shell.essential_promoted_to_hold);
    assert_eq!(
        shell.app.quick_capture.voice_mode,
        VoiceCaptureMode::HoldRecording
    );
    // A duplicate threshold never re-promotes (no double screen capture).
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyHoldThreshold(seq));
    assert_eq!(
        shell.app.quick_capture.voice_mode,
        VoiceCaptureMode::HoldRecording
    );
    // Release resolves the hold as stop-and-process, back to text Idle.
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyReleased);
    assert!(!shell.essential_promoted_to_hold);
    assert_eq!(shell.app.quick_capture.voice_mode, VoiceCaptureMode::Idle);
    assert!(
        shell.app.quick_capture_open,
        "the released hold stays open for processing"
    );
}

#[test]
fn window_unfocus_aborts_armed_and_promoted_holds() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    // Armed press without promotion: focus loss just disarms.
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
    let _ = update_shell(&mut shell, UiMessage::WindowUnfocused);
    assert!(!shell.essential_key_down);
    assert!(!shell.app.quick_capture_open);
    // Promoted hold: focus loss must stop the recording safely.
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
    let seq = shell.essential_hold_seq;
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyHoldThreshold(seq));
    assert_eq!(
        shell.app.quick_capture.voice_mode,
        VoiceCaptureMode::HoldRecording
    );
    let _ = update_shell(&mut shell, UiMessage::WindowUnfocused);
    assert!(!shell.essential_key_down);
    assert!(!shell.essential_promoted_to_hold);
    assert_eq!(
        shell.app.quick_capture.voice_mode,
        VoiceCaptureMode::Idle,
        "focus loss must not leave a dangling hold recording"
    );
}

#[test]
fn clipboard_paste_hotkey_is_gated_to_the_open_capture_bar() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let seq_before = shell.app.media_request_seq;
    let _ = update_shell(&mut shell, UiMessage::ClipboardPasteHotkey);
    assert_eq!(
        shell.app.media_request_seq, seq_before,
        "closed bar: paste drops and normal input paste is untouched"
    );
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyPressed);
    let _ = update_shell(&mut shell, UiMessage::EssentialKeyReleased);
    assert!(shell.app.quick_capture_open);
    // The tap already bumped the seq for its screen capture: measure the
    // paste delta from the open state.
    let open_seq = shell.app.media_request_seq;
    assert_eq!(open_seq, seq_before + 1, "tap armed a screen-capture seq");
    let _ = update_shell(&mut shell, UiMessage::ClipboardPasteHotkey);
    assert_eq!(
        shell.app.media_request_seq,
        open_seq + 1,
        "open bar: paste dispatches a media request"
    );
}

#[test]
fn long_voice_toggle_alternates_through_the_shell() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleLongVoice)),
    );
    assert_eq!(
        shell.app.quick_capture.voice_mode,
        VoiceCaptureMode::LongRecording
    );
    assert!(shell.app.quick_capture_open);
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleLongVoice)),
    );
    assert_eq!(shell.app.quick_capture.voice_mode, VoiceCaptureMode::Idle);
}

#[test]
fn frames_run_only_for_animation_voice_telemetry_or_ai_processing_pulse() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    assert!(
        !should_request_frames(&shell),
        "settled boot with no pulse subscribes no frames"
    );
    // Voice recording keeps the frame stream alive for telemetry polling.
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleLongVoice)),
    );
    assert!(is_active_pulse(&shell.app));
    assert!(should_request_frames(&shell));
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleLongVoice)),
    );
    assert!(!is_active_pulse(&shell.app));
    // An AI-processing capture drives the Essential Yellow pulse cue.
    let original = shell.app.captures[0].ai_status.clone();
    shell.app.captures[0].ai_status = "processing".to_owned();
    assert!(is_active_pulse(&shell.app));
    assert!(should_request_frames(&shell));
    // A frame while recording polls telemetry without panicking even
    // with no live recorder (headless tests).
    shell.app.quick_capture.voice_mode = VoiceCaptureMode::LongRecording;
    let _ = update_shell(&mut shell, UiMessage::Frame(Instant::now()));
    shell.app.quick_capture.voice_mode = VoiceCaptureMode::Idle;
    shell.app.captures[0].ai_status = original;
    // Let the springs the toggles moved settle, so "settled" is exact.
    for _ in 0..600 {
        shell.motion.tick_dt(1.0 / 60.0);
    }
    assert!(!shell.motion.is_animating());
    assert!(
        !should_request_frames(&shell),
        "settled + idle pulse self-releases the frame subscription"
    );
    // Reduced motion never subscribes to frames, pulse or not.
    shell.app.captures[0].ai_status = "processing".to_owned();
    shell.app.reduced_motion = true;
    assert!(!should_request_frames(&shell));
}

#[test]
fn active_download_keeps_frames_alive_and_polls_live_progress() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    assert!(!is_active_pulse(&shell.app));
    shell.app.managed_ai.ai_download_active = Some(("gemma-4-e2b-q4.gguf".to_owned(), 0.0));
    assert!(is_active_pulse(&shell.app));
    assert!(should_request_frames(&shell));
    // A frame polls the live download headlessly: the supervisor is not
    // actually downloading, so the poll yields `None` and the last known
    // `(label, fraction)` pair survives the tick.
    let _ = update_shell(&mut shell, UiMessage::Frame(Instant::now()));
    assert_eq!(
        shell.app.managed_ai.ai_download_active,
        Some(("gemma-4-e2b-q4.gguf".to_owned(), 0.0))
    );
    // Once the download finishes the pulse self-releases to 0% idle CPU.
    shell.app.managed_ai.ai_download_active = None;
    for _ in 0..600 {
        shell.motion.tick_dt(1.0 / 60.0);
    }
    assert!(!shell.motion.is_animating());
    assert!(!is_active_pulse(&shell.app));
    assert!(
        !should_request_frames(&shell),
        "finished download self-releases the frame subscription"
    );
}

#[test]
fn opening_settings_probes_managed_status_exactly_when_unknown() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    assert!(shell.app.managed_ai.managed_ai_status.is_none());
    assert!(
        should_probe_managed_status(&AppMessage::SelectNav(WorkspaceView::Settings), &shell.app),
        "Settings with no live snapshot must trigger the hardware probe"
    );
    assert!(
        !should_probe_managed_status(&AppMessage::SelectNav(WorkspaceView::Library), &shell.app),
        "other destinations never probe"
    );
    // The real shell transition dispatches the follow-up probe headlessly
    // without panicking (the probe Task is deferred; the snapshot arrives
    // asynchronously via `AiManagedStatusLoaded`).
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::SelectNav(WorkspaceView::Settings)),
    );
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Ai(AiMessage::AiRefreshManagedStatus)),
    );
    assert_eq!(shell.app.view, WorkspaceView::Settings);
}

fn sample_store_data(
    theme: ThemeMode,
    sidebar_mode: SidebarMode,
    reduced_motion: bool,
) -> Box<LocalWorkspaceData> {
    Box::new(LocalWorkspaceData {
        hotkeys: crate::app::HotkeyBindings::default(),
        global_hotkeys: crate::app::GlobalHotkeyBindings::default(),
        captures: Vec::new(),
        tasks: Vec::new(),
        events: Vec::new(),
        collections: Vec::new(),
        trashed_captures: Vec::new(),
        clipboard_preview: Some(ClipboardPreview {
            text: "copied snippet".to_owned(),
            source_label: "Clipboard · store".to_owned(),
            kind: crate::app::ClipboardPreviewKind::Text,
            fingerprint: None,
        }),
        theme,
        extra_dark_preferred: theme == ThemeMode::ExtraDark,
        icon_pack: crate::app::IconPack::Classic,
        tape_kind_default: crate::app::TapeKindPreference::Auto,
        tape_diarization_enabled: false,
        speaker_profiles: Vec::new(),
        sidebar_mode,
        reduced_motion,
        clipboard_suggest_enabled: true,
        task_reminders_enabled: false,
        ai_config: crate::app::AiConfigData::default(),
        managed_ai: crate::app::ManagedAiConfigData::default(),
        db_location: "in-memory".to_owned(),
    })
}

#[test]
fn session_cli_overrides_survive_workspace_loaded_without_touching_saved_prefs() {
    let options = LaunchOptions::parse(args(&["--dark", "--no-motion"]));
    let mut shell = ShellState::new(options.boot());
    shell.cli = options.clone();
    assert_eq!(shell.app.theme, ThemeMode::Dark);
    assert!(shell.app.reduced_motion);

    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::WorkspaceLoaded(Ok(sample_store_data(
            ThemeMode::Light,
            SidebarMode::Hidden,
            false,
        )))),
    );
    // Persisted, non-overridden preferences ARE applied from the store…
    assert_eq!(shell.app.sidebar_mode, SidebarMode::Hidden);
    assert_eq!(shell.app.db_location, "in-memory");
    // …but the session-only --dark/--no-motion overrides survive the load.
    assert_eq!(shell.app.theme, ThemeMode::Dark, "--dark must win");
    assert!(shell.app.reduced_motion, "--no-motion must win");
    // Reduced motion snaps after the override resync: no boot intro.
    assert!(
        !shell.motion.is_animating(),
        "boot load must render settled"
    );
    assert!(!should_request_frames(&shell));
}

#[test]
fn workspace_loaded_without_cli_overrides_applies_saved_prefs() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::WorkspaceLoaded(Ok(sample_store_data(
            ThemeMode::Dark,
            SidebarMode::Hidden,
            true,
        )))),
    );
    assert_eq!(shell.app.theme, ThemeMode::Dark);
    assert!(shell.app.reduced_motion);
    assert_eq!(shell.app.db_location, "in-memory");
    assert!(
        !shell.motion.is_animating(),
        "reduced motion snaps the load"
    );
}

#[test]
fn failed_workspace_load_surfaces_persistence_error() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::WorkspaceLoaded(Err("db locked".to_owned()))),
    );
    assert_eq!(shell.app.persistence_error.as_deref(), Some("db locked"));
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::DismissPersistenceError),
    );
    assert!(shell.app.persistence_error.is_none());
}

#[test]
fn store_effects_route_without_runtimes_and_with_a_live_store_runtime() {
    // No runtime wired (ShellState::new): the emitted store effects are
    // simply dropped — zero IO, state still transitions normally.
    let mut plain = ShellState::new(LaunchOptions::default().boot());
    let task_id = plain.app.tasks[0].id.clone();
    let _ = update_shell(
        &mut plain,
        UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleTaskComplete(
            task_id,
        ))),
    );
    assert_eq!(plain.app.tasks[0].status, app::TaskStatus::Completed);

    // Live store handle (lazy in-memory, opens only when the task runs):
    // routing store effects through it constructs without panicking and
    // app-core transitions stay identical.
    let mut live = ShellState::new(LaunchOptions::default().boot());
    live.store = Some(StoreRuntime::new(StoreOpenTarget::InMemory));
    let task_id = live.app.tasks[0].id.clone();
    let _ = update_shell(
        &mut live,
        UiMessage::App(AppMessage::Capture(CaptureMessage::ToggleTaskComplete(
            task_id,
        ))),
    );
    assert_eq!(live.app.tasks[0].status, app::TaskStatus::Completed);
}

#[test]
fn clipboard_focus_probe_subscribed_only_while_auto_detect_enabled() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    assert!(
        shell.app.clipboard_suggest_enabled,
        "auto-detect defaults on, so focus probing is subscribed"
    );
    assert!(should_probe_clipboard_on_focus(&shell));
    shell.app.clipboard_suggest_enabled = false;
    assert!(
        !should_probe_clipboard_on_focus(&shell),
        "off releases the focus subscription on the next rebuild"
    );
}

#[test]
fn task_reminder_timer_subscribed_only_while_reminders_enabled() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    assert!(
        !shell.app.task_reminders_enabled,
        "reminders are opt-in, so nothing polls at boot"
    );
    assert!(
        !should_poll_task_reminders(&shell),
        "a disabled toggle subscribes to zero timers"
    );
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::SetTaskRemindersEnabled(true)),
    );
    assert!(
        should_poll_task_reminders(&shell),
        "opting in arms the 30-second reminder timer"
    );
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::SetTaskRemindersEnabled(false)),
    );
    assert!(
        !should_poll_task_reminders(&shell),
        "opting out releases the timer on the next rebuild"
    );
}

#[test]
fn task_reminder_tick_dispatches_notify_effects_without_spawning() {
    // Under cfg(test) `os_notify_task_due` is compiled out, so the real
    // shell transition never spawns `notify-send`; the toast is raised.
    let now = chrono::Local::now().naive_local();
    let due = (now + chrono::Duration::minutes(12))
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string();
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    shell.app.task_reminders_enabled = true;
    shell.app.tasks = vec![app::SpaceTask {
        id: "t-shell".to_owned(),
        title: "Ship the release".to_owned(),
        due_label: String::new(),
        status: app::TaskStatus::Upcoming,
        capture_id: None,
        priority: None,
        updated_at: None,
        due_at: Some(due),
    }];
    let _ = update_shell(&mut shell, UiMessage::App(AppMessage::TaskReminderTick));
    let toast = shell.app.toast.clone().expect("global toast raised");
    assert!(toast.text.contains("Task due soon: Ship the release"));
    assert_eq!(shell.app.task_reminders_fired.len(), 1);
    let _ = update_shell(&mut shell, UiMessage::App(AppMessage::TaskReminderTick));
    assert_eq!(
        shell.app.task_reminders_fired.len(),
        1,
        "the second tick stays deduplicated"
    );
}

#[test]
fn focus_probe_dispatch_routes_media_effect_and_off_never_advances_seq() {
    // Enabled: the probe effect routes through the media runtime and the
    // probe sequence advances, so the reply will be accepted.
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let task = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Capture(CaptureMessage::ClipboardProbeRequested)),
    );
    assert_eq!(shell.app.clipboard_probe_seq, 1);
    assert!(task.units() > 0, "probe effect produced a runtime task");

    // Disabled: no effect, no task, and the sequence never advances.
    let mut off = ShellState::new(LaunchOptions::default().boot());
    off.app.clipboard_suggest_enabled = false;
    let task = update_shell(
        &mut off,
        UiMessage::App(AppMessage::Capture(CaptureMessage::ClipboardProbeRequested)),
    );
    assert_eq!(off.app.clipboard_probe_seq, 0);
    assert_eq!(task.units(), 0, "disabled probe produces no task");
}

#[test]
fn cursor_subscription_maps_only_idle_cursor_moved_events() {
    let win = WindowId::unique();
    let moved = iced::Event::Mouse(iced::mouse::Event::CursorMoved {
        position: iced::Point::new(120.0, 64.0),
    });
    assert!(matches!(
        pointer_event_message(moved.clone(), iced::event::Status::Ignored, win),
        Some(UiMessage::App(AppMessage::CursorMoved {
            x: 120.0,
            y: 64.0
        }))
    ));
    // A widget-captured move must not double-anchor the menu.
    assert!(pointer_event_message(moved, iced::event::Status::Captured, win).is_none());
    assert!(
        pointer_event_message(
            iced::Event::Mouse(iced::mouse::Event::CursorLeft),
            iced::event::Status::Ignored,
            win,
        )
        .is_none()
    );
}

#[test]
fn pointer_event_message_maps_mouse_back_and_forward() {
    let win = WindowId::unique();
    let back = iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Back));
    let forward = iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
        iced::mouse::Button::Forward,
    ));
    assert!(matches!(
        pointer_event_message(back.clone(), iced::event::Status::Ignored, win),
        Some(UiMessage::MouseNavigate { window, forward: false }) if window == win
    ));
    assert!(matches!(
        pointer_event_message(forward.clone(), iced::event::Status::Ignored, win),
        Some(UiMessage::MouseNavigate { window, forward: true }) if window == win
    ));
    assert!(pointer_event_message(back, iced::event::Status::Captured, win).is_none());
    assert!(pointer_event_message(forward, iced::event::Status::Captured, win).is_none());
}

#[test]
fn cursor_moved_message_flows_into_app_state_anchor() {
    let mut state = app::boot();
    let _ = update(&mut state, AppMessage::CursorMoved { x: 440.0, y: 220.0 });
    assert_eq!(state.cursor_position, (440.0, 220.0));
}

#[test]
fn share_clipboard_text_mirrors_the_core_formatters_for_both_targets() {
    let state = app::boot();
    let capture = state
        .captures
        .iter()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        .expect("seeded note");
    assert_eq!(
        share_clipboard_text(
            &state,
            &AppMessage::Capture(CaptureMessage::CopyCaptureAs {
                capture_id: "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
                format: app::ShareFormat::Markdown,
            }),
        ),
        Some(app::format_capture_share_text(
            capture,
            app::ShareFormat::Markdown
        ))
    );
    let collection = state
        .collections
        .iter()
        .find(|c| c.id == "col-manual-1")
        .expect("seeded manual collection");
    let members: Vec<app::Capture> = app::captures_in_collection(&state, "col-manual-1")
        .into_iter()
        .cloned()
        .collect();
    assert_eq!(
        share_clipboard_text(
            &state,
            &AppMessage::Capture(CaptureMessage::CopyCollectionAs {
                collection_id: "col-manual-1".to_owned(),
                format: app::ShareFormat::Plaintext,
            }),
        ),
        Some(app::format_collection_share_text(
            collection,
            &members,
            app::ShareFormat::Plaintext,
        ))
    );
    // Unknown targets yield None — a stale menu writes nothing.
    assert_eq!(
        share_clipboard_text(
            &state,
            &AppMessage::Capture(CaptureMessage::CopyCaptureAs {
                capture_id: "nope".to_owned(),
                format: app::ShareFormat::Plaintext,
            }),
        ),
        None
    );
    assert_eq!(
        share_clipboard_text(
            &state,
            &AppMessage::Capture(CaptureMessage::CopyCollectionAs {
                collection_id: "nope".to_owned(),
                format: app::ShareFormat::Markdown,
            }),
        ),
        None
    );
    // Trashed captures copy too (the menu stays available inside Trash).
    let mut trashed = app::boot();
    let id = trashed.captures[0].id.clone();
    app::update(
        &mut trashed,
        AppMessage::Capture(CaptureMessage::TrashCapture(id.clone())),
    );
    let body = share_clipboard_text(
        &trashed,
        &AppMessage::Capture(CaptureMessage::CopyCaptureAs {
            capture_id: id,
            format: app::ShareFormat::Plaintext,
        }),
    );
    assert!(body.is_some_and(|text| text.contains(&trashed.trashed_captures[0].title)));
}

#[test]
fn copy_capture_as_dispatch_writes_clipboard_and_closes_the_menu() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    shell.app.context_menu = Some(app::ContextMenuState {
        target: app::ContextMenuTarget::Capture("0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned()),
        anchor: (10.0, 10.0),
        share_expanded: true,
    });
    let task = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Capture(CaptureMessage::CopyCaptureAs {
            capture_id: "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            format: app::ShareFormat::Markdown,
        })),
    );
    assert!(shell.app.context_menu.is_none(), "menu closes after copy");
    assert!(
        task.units() > 0,
        "clipboard write + core effects are dispatched"
    );
}

#[test]
fn shell_hotkey_candidates_follow_saved_bindings_and_ignores_are_inert() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    // Rebind Search to Ctrl+J through the shell routing itself.
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(
            crate::app::HotkeyAction::Search,
        ))),
    );
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
            combo: HotkeyCombo {
                command: true,
                alt: false,
                super_key: false,
                shift: false,
                key: "j".to_owned(),
            },
        })),
    );
    assert_eq!(shell.app.hotkey_bindings.search.key, "j");
    // The new combo opens Search; the old default is inert.
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
            combo: HotkeyCombo {
                command: true,
                alt: false,
                super_key: false,
                shift: false,
                key: "j".to_owned(),
            },
        })),
    );
    assert!(shell.app.search_overlay.search_open);
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
            combo: HotkeyCombo {
                command: true,
                alt: false,
                super_key: false,
                shift: false,
                key: "k".to_owned(),
            },
        })),
    );
    assert!(
        shell.app.search_overlay.search_open,
        "Ctrl+K is no longer bound — toggle must not fire"
    );
    // A lift label that does not match the Essential Key binding is inert.
    let _ = update_shell(&mut shell, UiMessage::KeyReleaseLabel("x".to_owned()));
    assert!(!shell.app.quick_capture_open);
}

#[test]
fn workspace_loaded_boots_the_global_hotkey_runtime_once() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    assert!(!shell.global_hotkey_runtime_started);
    let task = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::WorkspaceLoaded(Err("offline".to_owned()))),
    );
    assert!(
        shell.global_hotkey_runtime_started,
        "a failed load still registers the built-in defaults"
    );
    assert!(task.units() > 0, "the runtime boot task was dispatched");
    assert!(!should_start_global_hotkey_runtime(
        &AppMessage::WorkspaceLoaded(Err("offline".to_owned())),
        true
    ));
    assert!(should_start_global_hotkey_runtime(
        &AppMessage::WorkspaceLoaded(Err("offline".to_owned())),
        false
    ));
    assert!(!should_start_global_hotkey_runtime(
        &AppMessage::ToggleSearch,
        false
    ));
}

#[test]
fn global_hotkey_status_message_updates_the_backend_state() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Hotkey(
            HotkeyMessage::GlobalHotkeyStatusUpdated(crate::app::GlobalHotkeyStatus {
                backend: crate::app::GlobalHotkeyBackend::CompositorConfig,
                detail: Some("niri".to_owned()),
            }),
        )),
    );
    assert_eq!(
        shell.app.global_hotkey_status.summary(),
        "Compositor config · niri"
    );
}

#[test]
fn portal_and_niri_messages_dispatch_hotkey_family_tasks() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    let task = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Hotkey(HotkeyMessage::OpenGlobalShortcutPortal)),
    );
    assert!(task.units() > 0, "portal effect dispatches a runtime task");
    assert_eq!(
        shell.app.global_hotkey_status,
        crate::app::GlobalHotkeyStatus::default()
    );
    // Niri Apply without a live runtime must land as honest feedback in
    // app-core state — never a silent no-op, never a config write.
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::Hotkey(HotkeyMessage::ApplyNiriGlobalHotkeys)),
    );
    let feedback = shell
        .app
        .hotkey_rebind
        .global_hotkey_rebind_feedback
        .clone()
        .expect("apply feedback");
    assert!(feedback.contains("not running"));
}

#[test]
fn reapply_predicate_only_fires_for_native_backend_on_saved_changes() {
    let state = LaunchOptions::default().boot();
    let before = state.global_hotkey_bindings.clone();
    assert!(!should_reapply_global_hotkeys(&before, &state, false));
    let mut state = state;
    state.global_hotkey_status.backend = crate::app::GlobalHotkeyBackend::Native;
    assert!(
        !should_reapply_global_hotkeys(&before, &state, true),
        "unchanged table → no re-register"
    );
    state.global_hotkey_bindings.set(
        crate::app::GlobalHotkeyAction::Search,
        HotkeyCombo {
            command: false,
            super_key: true,
            alt: true,
            shift: false,
            key: "j".to_owned(),
        },
    );
    assert!(should_reapply_global_hotkeys(&before, &state, true));
    state.global_hotkey_status.backend = crate::app::GlobalHotkeyBackend::WaylandPortal;
    assert!(
        !should_reapply_global_hotkeys(&before, &state, true),
        "portal bindings stay user-owned until Configure opens the dialog"
    );
}

#[test]
fn unfocused_ipc_trigger_opens_floating_overlay_instead_of_stealing_focus() {
    let main = iced::window::Id::unique();
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    shell.main_window = Some(main);
    shell.main_window_focused = false;
    let task = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Capture));
    assert!(task.units() > 0, "popup open + capture dispatch tasks");
    assert!(shell.overlay_window.is_some(), "compact popup opens");
    assert!(shell.app.quick_capture_open, "Quick Capture card active");
    assert!(
        shell.app.quick_capture.screen_capturing,
        "screen grab still armed"
    );
    assert_eq!(
        window_title(&shell, shell.overlay_window.expect("overlay")),
        "Essencia Quick Capture",
    );
    assert_eq!(window_title(&shell, main), APP_TITLE);
}

#[test]
fn second_unfocused_trigger_reuses_and_resizes_the_existing_popup() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    shell.main_window = Some(iced::window::Id::unique());
    shell.main_window_focused = false;
    let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Capture));
    let overlay = shell.overlay_window.expect("capture popup");
    let task = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Search));
    assert!(task.units() > 0, "resize + gain_focus + ToggleSearch tasks");
    assert_eq!(shell.overlay_window, Some(overlay), "popup reused");
    assert!(
        shell.app.search_overlay.search_open,
        "Spotlight card active"
    );
    assert_eq!(window_title(&shell, overlay), "Essencia Search");
}

#[test]
fn focused_trigger_keeps_in_app_modal_behavior_and_never_opens_a_popup() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    shell.main_window = Some(iced::window::Id::unique());
    shell.main_window_focused = true;
    let task = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Voice));
    assert!(task.units() > 0, "focus raise + dictation dispatch tasks");
    assert!(
        shell.overlay_window.is_none(),
        "focused main keeps the in-app modal",
    );
    assert_eq!(
        shell.app.quick_capture.voice_mode,
        VoiceCaptureMode::LongRecording,
        "Voice trigger starts long dictation in-app",
    );
}

#[test]
fn focus_trigger_never_opens_an_overlay() {
    assert_eq!(overlay_kind_for_trigger(TriggerCommand::Focus), None);
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    shell.main_window_focused = false;
    let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Focus));
    assert!(shell.overlay_window.is_none());
}

#[test]
fn overlay_settings_are_compact_borderless_always_on_top_on_the_grid() {
    let capture = overlay_window_settings(OverlayKind::QuickCapture);
    assert_eq!(capture.size, Size::new(640.0, 400.0));
    let search = overlay_window_settings(OverlayKind::Search);
    assert_eq!(search.size, Size::new(680.0, 480.0));
    for settings in [capture, search] {
        assert!(!settings.decorations, "borderless popup");
        assert!(!settings.resizable, "fixed compact size");
        assert_eq!(settings.level, window::Level::AlwaysOnTop);
        assert!(matches!(settings.position, window::Position::Centered));
        assert!(
            !settings.exit_on_close_request,
            "overlay close is shell-owned, never auto-exits the daemon"
        );
        for dim in [settings.size.width, settings.size.height] {
            assert_eq!(dim % 4.0, 0.0, "window size rides the 4px grid");
        }
    }
    assert!(
        !main_window_settings().exit_on_close_request,
        "MAIN close routes through UiMessage::WindowEvent + iced::exit()"
    );
}

#[test]
fn modal_dismissal_closes_the_overlay_window_and_never_quits() {
    let main = iced::window::Id::unique();
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    shell.main_window = Some(main);
    shell.main_window_focused = false;
    let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Search));
    assert!(shell.overlay_window.is_some());
    // Esc (CloseOverlay) closes the Spotlight card → the popup closes
    // with it and overlay state clears WITHOUT exiting the daemon.
    let task = update_shell(&mut shell, UiMessage::App(AppMessage::CloseOverlay));
    assert!(!shell.app.search_overlay.search_open);
    assert!(task.units() > 0, "popup close task emitted");
    assert!(shell.overlay_window.is_none(), "overlay state cleared");
    assert!(overlay_should_close(&shell.app));
}

#[test]
fn activating_a_search_hit_closes_the_overlay_and_refocuses_main() {
    let main = iced::window::Id::unique();
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    shell.main_window = Some(main);
    shell.main_window_focused = false;
    let _ = update_shell(&mut shell, UiMessage::IpcTrigger(TriggerCommand::Search));
    let overlay = shell.overlay_window.expect("search popup");
    let task = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::OpenSearchResult("hit-1".to_owned())),
    );
    assert!(
        !shell.app.search_overlay.search_open,
        "hit activation closes Spotlight"
    );
    assert!(
        shell.overlay_window.is_none(),
        "popup closed with the modal"
    );
    assert!(
        task.units() > 0,
        "popup close + gain_focus(main) tasks emitted",
    );
    assert_ne!(overlay, main);
}

#[test]
fn per_window_focus_events_track_main_and_abort_holds_only_for_the_holder() {
    let main = iced::window::Id::unique();
    let overlay = iced::window::Id::unique();
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    shell.main_window = Some(main);
    shell.overlay_window = Some(overlay);
    shell.app.quick_capture.voice_mode = VoiceCaptureMode::HoldRecording;
    // With the popup OPEN the capture lives there: the popup IS the
    // holder, so ITS unfocus aborts the in-flight hold recording
    // (per-window stream, gated on the window HOLDING the capture).
    let task = update_shell(
        &mut shell,
        UiMessage::WindowEvent(overlay, WindowEventKind::Unfocused),
    );
    assert!(
        task.units() > 0,
        "popup holds the capture → unfocus releases the hold recording",
    );
    assert_ne!(
        shell.app.quick_capture.voice_mode,
        VoiceCaptureMode::HoldRecording,
        "hold recording released",
    );
    assert!(!shell.main_window_focused, "popup focus never touches main");
    // With the popup gone, the MAIN window is the capture holder again:
    // its unfocus flips the flag AND aborts a freshly promoted hold.
    shell.overlay_window = None;
    shell.main_window_focused = true;
    shell.app.quick_capture.voice_mode = VoiceCaptureMode::HoldRecording;
    let task = update_shell(
        &mut shell,
        UiMessage::WindowEvent(main, WindowEventKind::Unfocused),
    );
    assert!(!shell.main_window_focused);
    assert!(task.units() > 0, "capture-holding window aborts the hold");
    assert_ne!(
        shell.app.quick_capture.voice_mode,
        VoiceCaptureMode::HoldRecording,
        "hold recording released",
    );
    // MAIN regains focus: tracked again + clipboard auto-probe dispatched
    // (toggle defaults ON in `LaunchOptions::boot()` state).
    let task = update_shell(
        &mut shell,
        UiMessage::WindowEvent(main, WindowEventKind::Focused),
    );
    assert!(shell.main_window_focused);
    assert!(
        task.units() > 0,
        "main-window focus triggers clipboard probe"
    );
    // Popup focus changes nothing.
    let task = update_shell(
        &mut shell,
        UiMessage::WindowEvent(overlay, WindowEventKind::Focused),
    );
    assert_eq!(task.units(), 0);
    assert!(shell.main_window_focused, "popup focus does not unset main");
}

#[test]
fn main_window_close_exits_the_daemon_and_overlay_close_only_clears_state() {
    let main = iced::window::Id::unique();
    let overlay = iced::window::Id::unique();
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    shell.main_window = Some(main);
    shell.overlay_window = Some(overlay);
    // CloseRequested is answered with a close task for either window.
    let task = update_shell(
        &mut shell,
        UiMessage::WindowEvent(overlay, WindowEventKind::CloseRequested),
    );
    assert!(task.units() > 0, "overlay close request honored");
    let task = update_shell(
        &mut shell,
        UiMessage::WindowEvent(overlay, WindowEventKind::Closed),
    );
    assert_eq!(task.units(), 0, "overlay Closed must NOT exit the daemon");
    assert!(shell.overlay_window.is_none(), "overlay state cleared");
    assert_eq!(shell.main_window, Some(main), "main window untouched");
    let task = update_shell(
        &mut shell,
        UiMessage::WindowEvent(main, WindowEventKind::Closed),
    );
    assert!(task.units() > 0, "main-window Closed emits the exit task");
}

#[test]
fn overlay_close_predicate_follows_both_modal_dialogs() {
    let mut shell = ShellState::new(LaunchOptions::default().boot());
    assert!(overlay_should_close(&shell.app), "boot state has no modals");
    shell.app.quick_capture_open = true;
    assert!(!overlay_should_close(&shell.app));
    shell.app.quick_capture_open = false;
    shell.app.search_overlay.search_open = true;
    assert!(!overlay_should_close(&shell.app));
    shell.app.search_overlay.search_open = false;
    assert!(overlay_should_close(&shell.app));
}

#[test]
fn settings_tab_flag_parses_all_tabs_and_selects_settings_view() {
    let cases = [
        ("appearance", SettingsTab::Appearance),
        ("local-ai", SettingsTab::LocalModels),
        ("local-models", SettingsTab::LocalModels),
        ("hotkeys", SettingsTab::Hotkeys),
        ("storage", SettingsTab::Storage),
        ("peer-sync", SettingsTab::PeerSync),
        ("sync", SettingsTab::PeerSync),
        ("about", SettingsTab::About),
    ];
    for (flag, expected) in cases {
        let options = LaunchOptions::parse(args(&["--settings-tab", flag]));
        assert_eq!(options.settings_tab, Some(expected));
        let state = options.boot();
        assert_eq!(state.view, WorkspaceView::Settings);
        assert_eq!(state.settings_tab, Some(expected));
    }
    let invalid = LaunchOptions::parse(args(&["--settings-tab", "bogus"]));
    assert_eq!(invalid.settings_tab, None);
}

#[test]
fn mascot_tick_advances_only_when_visible_focused_and_motion_enabled() {
    let mut app = LaunchOptions::default().boot();
    app.view = WorkspaceView::Trash;
    app.trashed_captures.clear();
    let mut shell = ShellState::new(app);
    assert!(shell.window_focused);
    assert!(shell.mascot_visible());

    let _ = update_shell(&mut shell, UiMessage::MascotTick);
    assert_eq!(shell.mascot_frame, 1);
    let _ = update_shell(&mut shell, UiMessage::MascotTick);
    assert_eq!(shell.mascot_frame, 2);
    let _ = update_shell(&mut shell, UiMessage::MascotTick);
    assert_eq!(shell.mascot_frame, 0);

    // View change resets mascot frame to 0.
    let _ = update_shell(&mut shell, UiMessage::MascotTick);
    assert_eq!(shell.mascot_frame, 1);
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::SelectNav(WorkspaceView::Library)),
    );
    assert_eq!(shell.mascot_frame, 0);

    // Reduced motion forces frame 0.
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::SelectNav(WorkspaceView::Trash)),
    );
    shell.app.reduced_motion = true;
    let _ = update_shell(&mut shell, UiMessage::MascotTick);
    assert_eq!(shell.mascot_frame, 0);

    // Unfocused window pauses mascot tick and resets frame.
    shell.app.reduced_motion = false;
    let main = WindowId::unique();
    shell.main_window = Some(main);
    let _ = update_shell(
        &mut shell,
        UiMessage::WindowEvent(main, WindowEventKind::Unfocused),
    );
    assert!(!shell.window_focused);
    let _ = update_shell(&mut shell, UiMessage::MascotTick);
    assert_eq!(shell.mascot_frame, 0);
}

#[test]
fn pending_select_id_applies_after_workspace_loaded() {
    let mut capture = app::boot().captures[0].clone();
    capture.id = "cap-loaded-1".to_owned();
    let options = LaunchOptions::parse(args(&["--select", "cap-loaded-1"]));
    let mut shell = ShellState::with_live_runtimes(options.boot(), &options);
    let mut loaded = sample_store_data(ThemeMode::Light, SidebarMode::Docked, false);
    loaded.captures.push(capture);
    let _ = update_shell(
        &mut shell,
        UiMessage::App(AppMessage::WorkspaceLoaded(Ok(loaded))),
    );
    assert_eq!(
        shell.app.selected_capture.as_deref(),
        Some("cap-loaded-1"),
        "pending --select id must apply once WorkspaceLoaded arrives"
    );
}
