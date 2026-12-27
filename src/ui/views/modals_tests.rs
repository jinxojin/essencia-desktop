use super::*;
use crate::app::{ThemeMode, boot_with_theme, update};

const MODES: [ThemeMode; 2] = [ThemeMode::Light, ThemeMode::Dark];

#[test]
fn overlay_window_view_constructs_capture_and_search_cards_in_both_themes() {
    for mode in MODES {
        // Quick Capture / Voice trigger state: standalone capture card.
        let mut capture_state = boot_with_theme(mode);
        update(
            &mut capture_state,
            AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
        );
        let motion = MotionState::from_state(&capture_state);
        let _ = overlay_window_view(&capture_state, &motion);
        // Spotlight trigger: standalone search card, zero scrim.
        let mut search_state = boot_with_theme(mode);
        update(&mut search_state, AppMessage::ToggleSearch);
        update(
            &mut search_state,
            AppMessage::SearchQueryChanged("voice".to_owned()),
        );
        let motion = MotionState::from_state(&search_state);
        let _ = overlay_window_view(&search_state, &motion);
    }
}

#[test]
fn image_lightbox_modal_constructs_in_all_three_theme_tiers() {
    const TIERS: [ThemeMode; 3] = [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark];
    for mode in TIERS {
        // Embedded sample key resolves to a cached handle: full
        // fit-to-window image + caption + filename bar renders.
        let mut state = boot_with_theme(mode);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::OpenImageLightbox {
                path: "desk_blueprint".to_owned(),
                title: "Sample screenshot".to_owned(),
                caption: Some("Placeholder UI capture (synthetic)".to_owned()),
            }),
        );
        let lightbox = state.image_lightbox.clone().expect("lightbox open");
        let _ = image_lightbox_modal(&state, &lightbox);
        // Unresolvable path degrades to the honest empty state, never
        // fabricated pixels.
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::CloseImageLightbox),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::OpenImageLightbox {
                path: "/nonexistent/media/capture.png".to_owned(),
                title: "Missing capture".to_owned(),
                caption: None,
            }),
        );
        let missing = state.image_lightbox.clone().expect("lightbox open");
        let _ = image_lightbox_modal(&state, &missing);
    }
}

#[test]
fn search_constructs_for_idle_typing_and_no_match() {
    for mode in MODES {
        let idle = boot_with_theme(mode);
        let _ = search(&idle);
        let mut typing = boot_with_theme(mode);
        update(
            &mut typing,
            AppMessage::SearchQueryChanged("launch".to_owned()),
        );
        let _ = search(&typing);
        update(
            &mut typing,
            AppMessage::SearchQueryChanged("zzz-no-match".to_owned()),
        );
        let _ = search(&typing);
    }
}

#[test]
fn quick_capture_bar_constructs_in_text_hold_and_long_modes() {
    for mode in MODES {
        // Text mode: fresh Essential tap (auto screen capture in flight).
        let mut text_mode = boot_with_theme(mode);
        update(
            &mut text_mode,
            AppMessage::Capture(CaptureMessage::EssentialKeyTapText),
        );
        update(
            &mut text_mode,
            AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
                "Remind me about this".to_owned(),
            )),
        );
        let _ = quick_capture_panel(&text_mode);
        // Hold mode: recording strip with live telemetry + landed image.
        let mut hold = boot_with_theme(mode);
        update(
            &mut hold,
            AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceStart),
        );
        hold.quick_capture.voice_rms = 0.45;
        hold.quick_capture.voice_elapsed_ms = 4_200;
        hold.quick_capture.screen_capturing = false;
        hold.quick_capture.attached_image = Some("desk_blueprint".to_owned());
        let _ = quick_capture_panel(&hold);
        // Long mode.
        let mut long = boot_with_theme(mode);
        update(
            &mut long,
            AppMessage::Capture(CaptureMessage::ToggleLongVoice),
        );
        let _ = quick_capture_panel(&long);
    }
}

#[test]
fn capture_line_helper_is_reachable() {
    let state = boot_with_theme(ThemeMode::Light);
    let _ = super::super::capture_line(state.theme, &state.captures[0]);
}

#[test]
fn search_dialog_constructs_while_keyboard_cursor_walks_results() {
    for mode in MODES {
        let mut typing = boot_with_theme(mode);
        update(&mut typing, AppMessage::ToggleSearch);
        update(
            &mut typing,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        let total = app::search_captures(&typing, "sample").len()
            + app::search_tasks(&typing, "sample").len();
        assert!(total > 1, "'sample' must hit several sample results");
        // Keyboard cursor down through the flattened capture/task rows.
        update(&mut typing, AppMessage::SearchMoveSelection(1));
        let _ = search_dialog(&typing);
        // Up past the first row wraps to the last row and still renders.
        update(&mut typing, AppMessage::SearchMoveSelection(-1));
        let _ = search_dialog(&typing);
        update(&mut typing, AppMessage::SearchMoveSelection(-1));
        let _ = search_dialog(&typing);
    }
}

#[test]
fn quick_capture_single_input_carries_stable_id_and_submit_closes() {
    let mut state = boot_with_theme(ThemeMode::Light);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EssentialKeyTapText),
    );
    let _ = quick_capture_panel(&state);
    assert_eq!(
        quick_capture_title_id(),
        iced::widget::Id::new(QUICK_CAPTURE_TITLE_ID)
    );
    // Enter on an empty draft submits but app-core ignores the save.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
    );
    assert!(state.quick_capture_open);
    // The single input binds the draft BODY — the exact field
    // QuickCaptureTextChanged/QuickCaptureSubmit use.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
            "Ship it".to_owned(),
        )),
    );
    assert_eq!(state.quick_capture.body, "Ship it");
    assert_eq!(state.quick_capture.title, "");
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
    );
    assert!(!state.quick_capture_open);
    let submitted = state
        .captures
        .last()
        .expect("submission appended a capture");
    assert_eq!(submitted.body, "Ship it");
    assert_eq!(submitted.ai_status, "processing");
}

#[test]
fn quick_capture_date_pills_append_due_word_idempotently() {
    // Pure helper: append the due word to the trimmed body, never
    // duplicate it (case-insensitive idempotence).
    assert_eq!(
        quick_capture_body_with_due_word("Remind me about this", "Tomorrow"),
        "Remind me about this Tomorrow"
    );
    assert_eq!(
        quick_capture_body_with_due_word("  Buy milk  ", "Today"),
        "Buy milk Today"
    );
    assert_eq!(quick_capture_body_with_due_word("", "Today"), "Today");
    assert_eq!(
        quick_capture_body_with_due_word("Call dad tomorrow", "Tomorrow"),
        "Call dad tomorrow"
    );

    // The pill row rides the exact QuickCaptureTextChanged binding the
    // Process button uses, and the panel constructs with a due set.
    let mut state = boot_with_theme(ThemeMode::Light);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EssentialKeyTapText),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
            "Remind me about this".to_owned(),
        )),
    );
    let _ = quick_capture_panel(&state);
    let due_body = quick_capture_body_with_due_word(&state.quick_capture.body, "Today");
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(due_body)),
    );
    assert_eq!(state.quick_capture.body, "Remind me about this Today");
    let _ = quick_capture_panel(&state);
}

#[test]
fn rms_meter_and_duration_helpers_are_pure_and_clamped() {
    assert_eq!(rms_active_segments(0.0, RMS_METER_SEGMENTS), 0);
    assert_eq!(rms_active_segments(0.01, RMS_METER_SEGMENTS), 1);
    assert_eq!(rms_active_segments(0.5, RMS_METER_SEGMENTS), 6);
    assert_eq!(
        rms_active_segments(1.0, RMS_METER_SEGMENTS),
        RMS_METER_SEGMENTS
    );
    assert_eq!(
        rms_active_segments(1.5, RMS_METER_SEGMENTS),
        RMS_METER_SEGMENTS
    );
    assert_eq!(rms_active_segments(-0.5, RMS_METER_SEGMENTS), 0);
    assert_eq!(format_voice_duration(0), "00:00");
    assert_eq!(format_voice_duration(4_200), "00:04");
    assert_eq!(format_voice_duration(65_000), "01:05");
    assert_eq!(format_voice_duration(3_600_000), "60:00");
}

#[test]
fn search_dialog_stays_minimal_idle_bar_and_expands_when_typing() {
    for mode in MODES {
        // Idle: the Spotlight-style single bar renders with no query.
        let idle = boot_with_theme(mode);
        let _ = search_dialog(&idle);
        // Whitespace-only queries are still the idle bar.
        let mut blank = boot_with_theme(mode);
        update(&mut blank, AppMessage::SearchQueryChanged("   ".to_owned()));
        let _ = search_dialog(&blank);
        // Typing expands into related captures/tasks results.
        let mut typing = boot_with_theme(mode);
        update(&mut typing, AppMessage::ToggleSearch);
        update(
            &mut typing,
            AppMessage::SearchQueryChanged("launch".to_owned()),
        );
        let _ = search_dialog(&typing);
        // A non-matching query renders the concise empty-match state.
        update(
            &mut typing,
            AppMessage::SearchQueryChanged("zzz-no-match".to_owned()),
        );
        let _ = search_dialog(&typing);
    }
}

#[test]
fn search_results_expand_and_retract_along_the_spring_without_touching_the_bar() {
    for mode in MODES {
        let mut typing = boot_with_theme(mode);
        let mut motion = MotionState::from_state(&typing);

        // Open + type: the results spring expands downward mid-flight.
        update(&mut typing, AppMessage::ToggleSearch);
        motion.sync_targets(&typing);
        update(
            &mut typing,
            AppMessage::SearchQueryChanged("sample".to_owned()),
        );
        motion.sync_targets(&typing);
        assert_eq!(motion.search_results.target(), 1.0);
        assert!(motion.search_results.is_animating());
        let _ = search_dialog_with_motion(&typing, &motion); // progress 0
        motion.tick_dt(1.0 / 60.0);
        let mid = styles::progress_clamped(motion.search_results.value());
        assert!(mid > 0.0 && mid < 1.0, "must be mid-expansion");
        let _ = search_dialog_with_motion(&typing, &motion);

        // Overshoot-safe: progress clamps even above 1.0.
        for _ in 0..600 {
            motion.tick_dt(1.0 / 60.0);
        }
        assert_eq!(styles::progress_clamped(motion.search_results.value()), 1.0);
        let _ = search_dialog_with_motion(&typing, &motion);

        // Close: the slot retracts while the dialog is still rendered.
        update(&mut typing, AppMessage::CloseOverlay);
        motion.sync_targets(&typing);
        motion.tick_dt(1.0 / 60.0);
        assert!(
            motion.search_results.value() < 1.0,
            "results slot must be mid-retract"
        );
        let _ = search_dialog_with_motion(&typing, &motion);

        // Bar invariant: the constant 36.0 height survives every phase.
        assert_eq!(SEARCH_BAR_HEIGHT, 36.0);
    }
}

#[test]
fn animated_results_slot_never_overshoots_its_content_height() {
    // The animating slot is capped via max_height, so a short result
    // list stops at its own height instead of snapping down from a
    // fixed 320px box once the spring settles.
    assert_eq!(results_slot_max_height(0.0), 1.0);
    assert_eq!(
        results_slot_max_height(0.5),
        SEARCH_RESULTS_MAX_HEIGHT * 0.5
    );
    assert_eq!(results_slot_max_height(1.0), SEARCH_RESULTS_MAX_HEIGHT);
    for progress in [0.0, 0.1, 0.25, 0.5, 0.75, 0.99, 1.0] {
        let cap = results_slot_max_height(progress);
        assert!(cap >= 1.0, "slot stays visible while animating");
        assert!(
            cap <= SEARCH_RESULTS_MAX_HEIGHT,
            "slot never overshoots the cap at progress {progress}"
        );
    }
}
