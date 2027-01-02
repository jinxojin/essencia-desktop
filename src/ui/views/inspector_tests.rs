use super::*;
use crate::app::{AiMessage, ThemeMode, boot_with_theme, update};

fn with_selection(mode: ThemeMode, capture_id: &str) -> AppState {
    let mut state = boot_with_theme(mode);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture(capture_id.to_owned())),
    );
    state
}

#[test]
fn inspector_constructs_for_every_capture_kind_across_both_themes() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        for id in [
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab",
            "cap-voice-1",
            "cap-shot-1",
            "cap-web-1",
        ] {
            let state = with_selection(mode, id);
            let capture = app::selected_capture(&state).unwrap();
            let _element: Element<'_, AppMessage> = inspector(&state, capture);
        }
    }
}

#[test]
fn inspector_preview_trigger_opens_lightbox_only_for_resolvable_assets() {
    // Slice 2B: the pure gate fires only when the capture's image asset
    // resolves, and dispatching the trigger raises the lightbox with the
    // capture's title and caption.
    let state = with_selection(ThemeMode::Light, "cap-shot-1");
    let capture = app::selected_capture(&state).expect("screenshot selected");
    let trigger = image_preview_trigger(capture).expect("preview trigger");
    let want_path = capture.image_asset.clone().expect("screenshot asset");
    let want_title = capture.title.clone();
    let want_caption = capture.image_caption.clone();
    let mut opened = state;
    update(&mut opened, trigger);
    let lightbox = opened
        .image_lightbox
        .clone()
        .expect("clicking the preview raises the lightbox");
    assert_eq!(lightbox.path, want_path);
    assert_eq!(lightbox.title, want_title);
    assert_eq!(lightbox.caption, want_caption);
    // A capture without an image asset offers no trigger at all.
    let voice = with_selection(ThemeMode::Light, "cap-voice-1");
    let voice_capture = app::selected_capture(&voice).unwrap();
    assert!(image_preview_trigger(voice_capture).is_none());
    // The clickable preview still constructs in both themes.
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let shot = with_selection(mode, "cap-shot-1");
        let shot_capture = app::selected_capture(&shot).unwrap();
        let _element: Element<'_, AppMessage> = inspector(&shot, shot_capture);
    }
}

#[test]
fn inspector_surfaces_processing_discarded_screen_transcript_and_local_memo() {
    // AI-processing badge + discarded-screen caption + local transcript.
    let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    if let Some(capture) = state
        .captures
        .iter_mut()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    {
        capture.ai_status = "processing".to_owned();
        capture.ai_discarded_image = true;
        capture.transcript = Some("  typed-once transcript line  ".to_owned());
    }
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let mut themed = with_selection(mode, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        if let Some(capture) = themed
            .captures
            .iter_mut()
            .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        {
            capture.ai_status = "processing".to_owned();
            capture.ai_discarded_image = true;
            capture.transcript = Some("  typed-once transcript line  ".to_owned());
        }
        let capture = app::selected_capture(&themed).unwrap();
        let _element: Element<'_, AppMessage> = inspector(&themed, capture);
    }
    assert!(state.captures.iter().any(|c| c.ai_discarded_image));

    // Whitespace-only transcripts stay hidden (no empty TRANSCRIPT panel).
    let mut blank = with_selection(ThemeMode::Light, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    if let Some(capture) = blank
        .captures
        .iter_mut()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    {
        capture.transcript = Some("   ".to_owned());
    }
    let capture = app::selected_capture(&blank).unwrap();
    let _element: Element<'_, AppMessage> = inspector(&blank, capture);

    // A locally saved memo shows the honest local copy.
    let mut voice = with_selection(ThemeMode::Light, "cap-voice-1");
    if let Some(capture) = voice.captures.iter_mut().find(|c| c.id == "cap-voice-1") {
        capture.audio_path = Some("/tmp/media/memo.wav".to_owned());
        capture.audio_duration = Some("0:12".to_owned());
    }
    let capture = app::selected_capture(&voice).unwrap();
    assert!(capture.audio_path.is_some() && capture.audio_duration.is_some());
    let _element: Element<'_, AppMessage> = inspector(&voice, capture);
}

#[test]
fn inspector_inline_player_constructs_across_idle_playing_and_paused_states() {
    // Slice 2A: the inline cpal player renders in all three transport
    // states (idle = nothing loaded, playing = live telemetry, paused =
    // held cursor, e.g. after EOF auto-pause) in both themes.
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let mut state = with_selection(mode, "cap-voice-1");
        if let Some(capture) = state.captures.iter_mut().find(|c| c.id == "cap-voice-1") {
            capture.audio_path = Some("/tmp/media/memo.wav".to_owned());
            capture.audio_duration = Some("0:12".to_owned());
        }
        let capture = app::selected_capture(&state).cloned().unwrap();

        // Idle: no take loaded.
        assert!(!state.audio_playback.is_active());
        let _: Element<'_, AppMessage> = inspector(&state, &capture);

        // Playing: the take is loaded and the frame poll advances it.
        state.audio_playback = app::AudioPlaybackState {
            playing: true,
            capture_id: Some("cap-voice-1".to_owned()),
            path: Some("/tmp/media/memo.wav".to_owned()),
            position_ms: 5_000,
            duration_ms: 12_000,
        };
        let _: Element<'_, AppMessage> = inspector(&state, &capture);

        // Paused at end of memo (EOF auto-pause keeps the cursor).
        state.audio_playback.playing = false;
        state.audio_playback.position_ms = 12_000;
        let _: Element<'_, AppMessage> = inspector(&state, &capture);

        // A different capture's take loaded: this memo shows idle state.
        state.audio_playback.capture_id = Some("0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned());
        let _: Element<'_, AppMessage> = inspector(&state, &capture);
    }
}

#[test]
fn inspector_renders_after_membership_and_task_changes() {
    let mut state = boot_with_theme(ThemeMode::Dark);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-voice-1".to_owned())),
    );
    let collection_id = state.collections[1].id.clone();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleCollectionMembership {
            capture_id: "cap-voice-1".to_owned(),
            collection_id,
        }),
    );
    let task_id = state.tasks[0].id.clone();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleTaskComplete(task_id)),
    );
    let capture = app::selected_capture(&state).unwrap();
    let _element: Element<'_, AppMessage> = inspector(&state, capture);
}

#[test]
fn inspector_with_motion_constructs_while_check_spring_draws_in() {
    let mut state = with_selection(ThemeMode::Light, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    let mut motion = MotionState::from_state(&state);
    if let Some(task) =
        app::tasks_for_capture(&state, "0192f1a2-3b4c-4d5e-8f90-1234567890ab").first()
    {
        let task_id = task.id.clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleTaskComplete(task_id.clone())),
        );
        motion.sync_targets(&state);
        motion.tick_dt(1.0 / 60.0);
        assert!(
            motion.task_check_progress(&task_id) > 0.0,
            "linked-task check must be mid-draw-in"
        );
        let capture = app::selected_capture(&state).unwrap();
        let _element: Element<'_, AppMessage> = inspector_with_motion(&state, capture, &motion);
    }
    let capture = app::selected_capture(&state).unwrap();
    let _element: Element<'_, AppMessage> = inspector(&state, capture);
}

#[test]
fn inspector_renders_smart_collections_read_only() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let state = with_selection(mode, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        assert!(
            state.collections.iter().any(|c| c.smart),
            "sample workspace seeds a smart collection"
        );
        let _element: Element<'_, AppMessage> =
            inspector(&state, app::selected_capture(&state).unwrap());
    }

    // Untitled captures fall back to "(untitled)" and blank edit drafts
    // construct cleanly with Save disabled.
    let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    if let Some(capture) = state
        .captures
        .iter_mut()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    {
        capture.title = "   ".to_owned();
    }
    assert_eq!(
        display_capture_title(&app::selected_capture(&state).unwrap().title),
        "(untitled)"
    );
    let capture = app::selected_capture(&state).unwrap();
    let _element: Element<'_, AppMessage> = inspector(&state, capture);
}

#[test]
fn inspector_linked_task_delete_dispatch_removes_local_task() {
    let mut state = with_selection(ThemeMode::Dark, "cap-voice-1");
    let task = app::tasks_for_capture(&state, "cap-voice-1")
        .first()
        .expect("cap-voice-1 has a linked task")
        .id
        .clone();
    let capture = app::selected_capture(&state).unwrap();
    let _: Element<'_, AppMessage> = inspector(&state, capture);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteTask(task.clone())),
    );
    assert!(!state.tasks.iter().any(|t| t.id == task));
    let capture = app::selected_capture(&state).unwrap();
    let _element: Element<'_, AppMessage> = inspector(&state, capture);
}

#[test]
fn inspector_tag_chips_render_in_every_theme_and_search_by_tag() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let mut state = with_selection(mode, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        if let Some(capture) = state
            .captures
            .iter_mut()
            .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        {
            capture.tags = vec!["design".to_owned(), "meeting".to_owned()];
        }
        let capture = app::selected_capture(&state).unwrap();
        let _element: Element<'_, AppMessage> = inspector(&state, capture);
    }
    // Untagged captures render without a chip row rather than an empty panel.
    let state = with_selection(ThemeMode::Light, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    let capture = app::selected_capture(&state).unwrap();
    assert!(capture.tags.is_empty(), "seeded captures start untagged");
    let _element: Element<'_, AppMessage> = inspector(&state, capture);
    // The chip's click message opens Spotlight prefilled with the tag.
    let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    update(&mut state, AppMessage::SearchByTag("design".to_owned()));
    assert!(state.search_overlay.search_open);
    assert_eq!(state.search_overlay.search_query, "design");
}

#[test]
fn inspector_inline_edit_mode_constructs_saves_and_cancels() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let mut state = with_selection(mode, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::StartEditCapture(
                "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            )),
        );
        assert_eq!(
            state.inline_edit.editing_capture_id.as_deref(),
            Some("0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        );
        let capture = app::selected_capture(&state).unwrap();
        let _element: Element<'_, AppMessage> = inspector(&state, capture);
    }

    // Typing edits the drafts; Save applies them to the capture.
    let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    let original_title = state
        .captures
        .iter()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        .unwrap()
        .title
        .clone();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::StartEditCapture(
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EditTitleChanged("Renamed Note".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EditBodyChanged("edited body".to_owned())),
    );
    let capture = app::selected_capture(&state).unwrap();
    let _: Element<'_, AppMessage> = inspector(&state, capture);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SaveCaptureEdit),
    );
    assert!(
        state.inline_edit.editing_capture_id.is_none(),
        "Save leaves edit mode"
    );
    let saved = state
        .captures
        .iter()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        .unwrap();
    assert_eq!(saved.title, "Renamed Note");
    assert_eq!(saved.body, "edited body");
    let _element: Element<'_, AppMessage> = inspector(&state, saved);

    // Cancel discards the drafts and exits edit mode untouched.
    let mut cancel = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    update(
        &mut cancel,
        AppMessage::Capture(CaptureMessage::StartEditCapture(
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
        )),
    );
    update(
        &mut cancel,
        AppMessage::Capture(CaptureMessage::EditTitleChanged("Discarded".to_owned())),
    );
    update(
        &mut cancel,
        AppMessage::Capture(CaptureMessage::CancelCaptureEdit),
    );
    assert!(cancel.inline_edit.editing_capture_id.is_none());
    let untouched = cancel
        .captures
        .iter()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        .unwrap();
    assert_eq!(untouched.title, original_title);
    let _element: Element<'_, AppMessage> = inspector(&cancel, untouched);
}

#[test]
fn inspector_move_to_trash_dispatches_trash_capture() {
    // The destructive row is the soft delete: Move to Trash -> TrashCapture.
    let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    let capture = app::selected_capture(&state).unwrap();
    let _: Element<'_, AppMessage> = inspector(&state, capture);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::TrashCapture(
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
        )),
    );
    assert!(
        state
            .captures
            .iter()
            .all(|c| c.id != "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    );
    assert!(
        state
            .trashed_captures
            .iter()
            .any(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    );
    assert!(
        state
            .trashed_captures
            .iter()
            .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
            .unwrap()
            .deleted_at
            .is_some(),
        "Trash carries a deleted_at stamp for the 30-day countdown"
    );
}

#[test]
fn inspector_ai_action_button_gates_stop_and_process() {
    // The action bar's Local AI job button: a queued/actively processed
    // capture offers Stop (cooperative cancellation + immediate idle
    // reset); an idle capture offers Process alongside Edit/Copy/Share/
    // Trash. The gate is pure so both states are assertable without
    // widget introspection, and both inspector forms still construct.
    let mut state = with_selection(ThemeMode::Light, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    if let Some(capture) = state
        .captures
        .iter_mut()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    {
        capture.ai_status = "processing".to_owned();
    }
    let capture = app::selected_capture(&state).unwrap();
    assert_eq!(
        inspector_ai_action(capture),
        AppMessage::Capture(CaptureMessage::StopAiProcessing(capture.id.clone())),
        "processing captures offer Stop"
    );
    let _element: Element<'_, AppMessage> = inspector(&state, capture);

    let idle = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    let idle_capture = app::selected_capture(&idle).unwrap();
    assert_ne!(idle_capture.ai_status, "processing");
    assert_eq!(
        inspector_ai_action(idle_capture),
        AppMessage::Capture(CaptureMessage::ProcessCaptureRequested(
            idle_capture.id.clone()
        )),
        "idle captures offer Process"
    );
    let _element: Element<'_, AppMessage> = inspector(&idle, idle_capture);
}

#[test]
fn inspector_process_label_variant_and_override_panel_construct() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let mut state = with_selection(mode, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        {
            let cap = state
                .captures
                .iter_mut()
                .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
                .unwrap();
            cap.ai_status = "idle".to_owned();
            assert_eq!(inspector_process_label(cap), "Process");
            assert_eq!(inspector_process_variant(cap), ButtonVariant::Execute);

            cap.ai_status = "fallback".to_owned();
            assert_eq!(inspector_process_label(cap), "Process");
            assert_eq!(inspector_process_variant(cap), ButtonVariant::Execute);

            cap.ai_status = "completed".to_owned();
            assert_eq!(inspector_process_label(cap), "Reprocess");
            assert_eq!(inspector_process_variant(cap), ButtonVariant::Secondary);
        }

        // Open override panel for note, voice (with transcript), and tape captures,
        // including unconfigured external endpoint.
        state.inspector_process_menu.open = true;
        state.managed_ai.ai_config.llm_base_url.clear();
        {
            let note = app::selected_capture(&state).unwrap();
            let _note_el: Element<'_, AppMessage> = inspector(&state, note);
        }

        state.selected_capture = Some("cap-voice-1".to_owned());
        state.managed_ai.ai_config.llm_base_url = "http://127.0.0.1:18080/v1".to_owned();
        if let Some(voice) = state.captures.iter_mut().find(|c| c.id == "cap-voice-1") {
            voice.transcript = Some("Existing transcript".to_owned());
            voice.tags.clear();
        }
        {
            let voice = app::selected_capture(&state).unwrap();
            let _voice_el: Element<'_, AppMessage> = inspector(&state, voice);
        }

        if let Some(tape) = state.captures.iter_mut().find(|c| c.id == "cap-voice-1") {
            tape.tags = vec!["tape".to_owned()];
        }
        let tape = app::selected_capture(&state).unwrap();
        let _tape_el: Element<'_, AppMessage> = inspector(&state, tape);
    }
}

/// Seeded voice capture with a local memo attached, for marker-pill tests.
fn memo_capture() -> Capture {
    let mut capture = boot_with_theme(ThemeMode::Light)
        .captures
        .into_iter()
        .find(|c| c.id == "cap-voice-1")
        .expect("cap-voice-1 seeded");
    capture.audio_path = Some("/tmp/media/memo.wav".to_owned());
    capture
}

#[test]
fn parse_summary_blocks_splits_tape_structure() {
    // Mobile parity: Tape Mode headings + bullets split into structured
    // blocks; the intro prose stays one paragraph.
    let blocks = parse_summary_blocks(
        "A tape of the review.\n\nKey decisions:\n- Ship the beta\n- Freeze scope\n\nHighlights:\n• Zero regressions",
    );
    assert_eq!(
        blocks,
        vec![
            SummaryBlock::Paragraph("A tape of the review.".to_owned()),
            SummaryBlock::Heading("Key decisions:".to_owned()),
            SummaryBlock::Bullet("Ship the beta".to_owned()),
            SummaryBlock::Bullet("Freeze scope".to_owned()),
            SummaryBlock::Heading("Highlights:".to_owned()),
            SummaryBlock::Bullet("Zero regressions".to_owned()),
        ]
    );
    // `* ` bullets strip their prefix too.
    assert_eq!(
        parse_summary_blocks("Decisions:\n* Ship it"),
        vec![
            SummaryBlock::Heading("Decisions:".to_owned()),
            SummaryBlock::Bullet("Ship it".to_owned()),
        ]
    );
}

#[test]
fn parse_summary_blocks_keeps_plain_and_multi_paragraph_summaries() {
    assert_eq!(
        parse_summary_blocks("One paragraph, no structure."),
        vec![SummaryBlock::Paragraph(
            "One paragraph, no structure.".to_owned()
        )]
    );
    assert_eq!(
        parse_summary_blocks("First para.\n\nSecond para."),
        vec![
            SummaryBlock::Paragraph("First para.".to_owned()),
            SummaryBlock::Paragraph("Second para.".to_owned()),
        ]
    );
}

#[test]
fn parse_summary_blocks_ignores_mid_sentence_colons_and_bold() {
    // A mid-sentence colon, a **bold** line, and a colon line whose next
    // non-blank line is prose all stay plain paragraphs (mobile parity).
    assert_eq!(
        parse_summary_blocks("We met: discussed.\n\n**Bold note**\n\nStill prose."),
        vec![
            SummaryBlock::Paragraph("We met: discussed.".to_owned()),
            SummaryBlock::Paragraph("**Bold note**".to_owned()),
            SummaryBlock::Paragraph("Still prose.".to_owned()),
        ]
    );
    assert_eq!(
        parse_summary_blocks("Note:\nstill prose, not bullets."),
        vec![SummaryBlock::Paragraph(
            "Note:\nstill prose, not bullets.".to_owned()
        )]
    );
    // A custom short heading counts only when a bullet follows.
    assert_eq!(
        parse_summary_blocks("Decisions:\n- Ship it\n\nMore:\n- Also ship"),
        vec![
            SummaryBlock::Heading("Decisions:".to_owned()),
            SummaryBlock::Bullet("Ship it".to_owned()),
            SummaryBlock::Heading("More:".to_owned()),
            SummaryBlock::Bullet("Also ship".to_owned()),
        ]
    );
    // Bullet gate: never `**...**` markdown-bold lines.
    assert!(is_summary_bullet_line("- item") && is_summary_bullet_line("• item"));
    assert!(!is_summary_bullet_line("**bold**"));
    // The six canonical headings match case-insensitively.
    assert!(is_structured_summary_heading("KEY DECISIONS:", None));
    assert!(is_structured_summary_heading("open items:", None));
    assert!(is_structured_summary_heading("Key points:", None));
    assert!(!is_structured_summary_heading(
        "Random:",
        Some("prose next")
    ));
}

#[test]
fn render_summary_blocks_constructs_for_every_block_kind() {
    let blocks = parse_summary_blocks(
        "Intro.\n\nKey decisions:\n- Ship it\n\nHighlights:\n• Zero regressions",
    );
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let _column: Column<'_, AppMessage> = render_summary_blocks(mode, &blocks);
    }
}

#[test]
fn inspector_transcript_disclosure_defaults_collapsed_toggles_and_resets() {
    // Default: collapsed at boot.
    let mut state = boot_with_theme(ThemeMode::Light);
    assert!(!state.inspector_transcript_expanded);
    // Toggle flips the flag both ways.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleInspectorTranscript),
    );
    assert!(state.inspector_transcript_expanded);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleInspectorTranscript),
    );
    assert!(!state.inspector_transcript_expanded);
    // Selecting a capture resets the disclosure to collapsed.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleInspectorTranscript),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-voice-1".to_owned())),
    );
    assert!(!state.inspector_transcript_expanded);
    // Deselecting resets it too.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleInspectorTranscript),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeselectCapture),
    );
    assert!(!state.inspector_transcript_expanded);

    // Both disclosure states render for a capture carrying a transcript.
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let mut themed = with_selection(mode, "cap-voice-1");
        if let Some(capture) = themed.captures.iter_mut().find(|c| c.id == "cap-voice-1") {
            capture.transcript = Some("[00:05] spoken line\nsecond line".to_owned());
        }
        {
            let capture = app::selected_capture(&themed).unwrap();
            let _collapsed: Element<'_, AppMessage> = inspector(&themed, capture);
        }
        update(
            &mut themed,
            AppMessage::Capture(CaptureMessage::ToggleInspectorTranscript),
        );
        assert!(themed.inspector_transcript_expanded);
        {
            let capture = app::selected_capture(&themed).unwrap();
            let _expanded: Element<'_, AppMessage> = inspector(&themed, capture);
        }
    }
}

#[test]
fn dedup_body_markers_keeps_first_per_formatted_stamp() {
    // Mobile `inspectorDisplayMarkers` parity: twin `[MM:SS]` lines in the
    // same formatted second collapse to the first (first wins), order is
    // preserved, and non-marker lines never ride.
    let body = "[00:12] Intro\nTalked about the plan.\n[00:12] Intro again\n[0:30] Second take\n[00:30] Second twin\n[01:05] Outro";
    let markers = dedup_body_markers(body);
    assert_eq!(
        markers,
        vec![
            ("[00:12]".to_owned(), "Intro".to_owned(), 12_000),
            ("[0:30]".to_owned(), "Second take".to_owned(), 30_000),
            ("[01:05]".to_owned(), "Outro".to_owned(), 65_000),
        ]
    );
    assert!(dedup_body_markers("plain prose, no markers").is_empty());
}

#[test]
fn body_marker_pills_dedup_twins_and_gate_on_audio() {
    let capture = memo_capture();
    let body = "[00:12] Intro\n[00:12] Intro twin\n[01:05] Outro";
    let idle_edit = crate::app::MarkerEditState::default();
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        for pack in [IconPack::Classic, IconPack::DotMatrix] {
            let pills = body_marker_pills(mode, pack, &capture, body, &[], &idle_edit, true)
                .expect("seekable capture renders pills");
            let _element: Element<'_, AppMessage> = pills;
        }
    }
    // Unplayable captures never offer dead seek pills.
    let mut silent = capture.clone();
    silent.audio_path = None;
    assert!(
        body_marker_pills(
            ThemeMode::Light,
            IconPack::Classic,
            &silent,
            body,
            &[],
            &idle_edit,
            false
        )
        .is_none()
    );
    // Marker-less bodies render no pill row.
    assert!(
        body_marker_pills(
            ThemeMode::Light,
            IconPack::Classic,
            &capture,
            "plain prose",
            &[],
            &idle_edit,
            true
        )
        .is_none()
    );
    // An armed marker on this capture appends the inline label editor.
    let armed = crate::app::MarkerEditState {
        editing_capture_id: Some(capture.id.clone()),
        editing_marker_ms: 12_000,
        draft: "Intro".to_owned(),
    };
    let with_editor = body_marker_pills(
        ThemeMode::Light,
        IconPack::Classic,
        &capture,
        body,
        &[],
        &armed,
        true,
    )
    .expect("pills + editor");
    let _element: Element<'_, AppMessage> = with_editor;
    // An armed marker on another capture stays inert here.
    let mut other = capture.clone();
    other.id = "other-capture".to_owned();
    let other_pills = body_marker_pills(
        ThemeMode::Light,
        IconPack::Classic,
        &other,
        body,
        &[],
        &armed,
        true,
    )
    .expect("pills only");
    let _element: Element<'_, AppMessage> = other_pills;
}

#[test]
fn body_marker_pills_bare_stamp_arms_editor_and_empty_draft_clears() {
    // Bare `[MM:SS]` stamps ride a muted edit affordance alongside the
    // seek chip (no label text to tap), and arming the bare marker seeds
    // an empty draft whose Save clears the label back to a bare stamp.
    let capture = memo_capture();
    let body = "[00:29]\nplain prose";
    let idle_edit = crate::app::MarkerEditState::default();
    let pills = body_marker_pills(
        ThemeMode::Light,
        IconPack::Classic,
        &capture,
        body,
        &[],
        &idle_edit,
        true,
    )
    .expect("bare stamp renders pills");
    let _element: Element<'_, AppMessage> = pills;
    // Arming the bare marker seeds an empty draft; the editor's Save stays
    // enabled (the empty-draft save clears the label back to a bare stamp).
    let armed = crate::app::MarkerEditState {
        editing_capture_id: Some(capture.id.clone()),
        editing_marker_ms: 29_000,
        draft: String::new(),
    };
    let editor = marker_label_editor(ThemeMode::Light, &armed);
    let _element: Element<'_, AppMessage> = editor.into();
    let pills_with_editor = body_marker_pills(
        ThemeMode::Light,
        IconPack::DotMatrix,
        &capture,
        body,
        &[],
        &armed,
        true,
    )
    .expect("bare stamp + editor");
    let _element: Element<'_, AppMessage> = pills_with_editor;
}

#[test]
fn capture_audio_playable_gates_missing_loaded_and_real_files() {
    let mut state = with_selection(ThemeMode::Light, "cap-voice-1");
    let mut capture = app::selected_capture(&state)
        .expect("voice selected")
        .clone();
    // Missing file, nothing loaded -> not playable.
    capture.audio_path = Some("/tmp/opencode/definitely-missing-memo.wav".to_owned());
    assert!(capture_audio_playable(&state, &capture).is_none());
    // No path at all -> not playable.
    capture.audio_path = None;
    assert!(capture_audio_playable(&state, &capture).is_none());
    // Loaded playback of this capture's memo -> playable even when the
    // file itself is gone (the player still holds it).
    capture.audio_path = Some("/tmp/opencode/loaded-memo.wav".to_owned());
    state.audio_playback.path = Some("/tmp/opencode/loaded-memo.wav".to_owned());
    state.audio_playback.capture_id = Some(capture.id.clone());
    assert_eq!(
        capture_audio_playable(&state, &capture),
        Some("/tmp/opencode/loaded-memo.wav")
    );
    // A real temp file on disk -> playable.
    let path = std::env::temp_dir().join("essencia_inspector_audio_playable_test.wav");
    std::fs::write(&path, b"").expect("write temp wav");
    let path_str = path.to_string_lossy().into_owned();
    capture.audio_path = Some(path_str.clone());
    state.audio_playback = crate::app::AudioPlaybackState::default();
    assert_eq!(
        capture_audio_playable(&state, &capture),
        Some(path_str.as_str())
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn inspector_has_pinned_band_gates_trailing_divider() {
    // No playable audio, no Ask tab, no processing -> no pinned band, no
    // trailing divider (no double divider under the action bar).
    assert!(!inspector_has_pinned_band(false, false, false));
    // Any band alone carries the trailing divider (2027-01-01: the
    // processing telemetry strip counts as a band).
    assert!(inspector_has_pinned_band(true, false, false));
    assert!(inspector_has_pinned_band(false, true, false));
    assert!(inspector_has_pinned_band(false, false, true));
    assert!(inspector_has_pinned_band(true, true, true));
}

#[test]
fn thinking_indicator_cycles_dots_and_pulses_smoothly() {
    // Dot cycle: one dot per 400 ms, wrapping after three steps.
    assert_eq!(thinking_indicator_text(0).0, "Thinking.");
    assert_eq!(thinking_indicator_text(399).0, "Thinking.");
    assert_eq!(thinking_indicator_text(400).0, "Thinking..");
    assert_eq!(thinking_indicator_text(799).0, "Thinking..");
    assert_eq!(thinking_indicator_text(800).0, "Thinking...");
    assert_eq!(thinking_indicator_text(1199).0, "Thinking...");
    assert_eq!(thinking_indicator_text(1200).0, "Thinking.");
    // Cosine pulse: peaks at step boundaries, troughs mid-step, and stays
    // inside 0.45..=1.0 across two full cycles.
    for ms in (0..=2_400_u64).step_by(13) {
        let alpha = thinking_indicator_text(ms).1;
        assert!(
            (0.45..=1.0).contains(&alpha),
            "alpha {alpha} out of range at {ms} ms"
        );
    }
    assert!((thinking_indicator_text(0).1 - 1.0).abs() < 1e-6);
    assert!((thinking_indicator_text(200).1 - 0.45).abs() < 1e-3);
    assert!((thinking_indicator_text(400).1 - 1.0).abs() < 1e-6);
    // Smoothness: a 10 ms sample moves alpha by less than 0.05 (the cosine
    // derivative is bounded), so the label never snaps.
    for ms in (0..2_400_u64).step_by(10) {
        let a = thinking_indicator_text(ms).1;
        let b = thinking_indicator_text(ms + 10).1;
        assert!((a - b).abs() < 0.05, "alpha jumps at {ms} ms");
    }
}

#[test]
fn tape_ask_tab_shows_pending_question_while_busy_over_missing_audio() {
    // A busy Ask tab renders the in-flight question above `Thinking…`,
    // and the inspector stays honest when the memo WAV is missing.
    let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    if let Some(capture) = state
        .captures
        .iter_mut()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    {
        capture.tags = vec!["tape".to_owned()];
        capture.transcript = Some("typed tape transcript".to_owned());
        capture.audio_path = Some("/tmp/opencode/missing-ask-memo.wav".to_owned());
    }
    state.tape_ask.busy = true;
    state.tape_ask.pending_question = Some("What did we decide?".to_owned());
    state.inspector_tab = crate::app::InspectorTab::Ask;
    let capture = app::selected_capture(&state)
        .cloned()
        .expect("tape selected");
    {
        let _element: Element<'_, AppMessage> = inspector(&state, &capture);
        let _ask: Element<'_, AppMessage> =
            tape_ask_tab(ThemeMode::Dark, IconPack::Classic, &state, &capture, false);
    }
    // Blank pending questions stay hidden (no empty line above Thinking…).
    state.tape_ask.pending_question = Some("   ".to_owned());
    let _blank: Element<'_, AppMessage> =
        tape_ask_tab(ThemeMode::Dark, IconPack::Classic, &state, &capture, false);
}

#[test]
fn tape_ask_tab_option_a_chat_layout_covers_idle_turns_and_citation_rail() {
    // Option A minimal chat grammar: idle prompt, completed turn (user
    // bubble above frameless answer), live busy turn, and the single-row
    // horizontal citation rail in both playable and non-playable states.
    let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    if let Some(capture) = state
        .captures
        .iter_mut()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    {
        capture.tags = vec!["tape".to_owned()];
        capture.transcript = Some("typed tape transcript".to_owned());
        capture.audio_path = Some("/tmp/opencode/missing-chat-memo.wav".to_owned());
    }
    let capture = app::selected_capture(&state)
        .cloned()
        .expect("tape selected");
    // Idle: the calm offline prompt while nothing exists yet.
    {
        let _idle: Element<'_, AppMessage> =
            tape_ask_tab(ThemeMode::Dark, IconPack::Classic, &state, &capture, false);
    }
    // Completed turn: user bubble above the frameless answer.
    state.tape_ask.turns.push((
        "What did we decide?".to_owned(),
        "We decided to ship.".to_owned(),
    ));
    {
        let _turn: Element<'_, AppMessage> =
            tape_ask_tab(ThemeMode::Dark, IconPack::Classic, &state, &capture, false);
    }
    // Live in-flight turn: pending question bubble + Thinking… line.
    state.tape_ask.busy = true;
    state.tape_ask.pending_question = Some("And the budget?".to_owned());
    {
        let _busy: Element<'_, AppMessage> =
            tape_ask_tab(ThemeMode::Dark, IconPack::Classic, &state, &capture, false);
    }
    state.tape_ask.busy = false;
    state.tape_ask.pending_question = None;
    // Standalone answer + citations: the horizontal rail renders seek-only
    // chips when playable and muted text otherwise.
    state.tape_ask.answer = Some("It rides the 00:12 take.".to_owned());
    state.tape_ask.cited_timestamps_ms = vec![5_000, 12_000];
    {
        let _muted: Element<'_, AppMessage> =
            tape_ask_tab(ThemeMode::Dark, IconPack::Classic, &state, &capture, false);
        let _seek: Element<'_, AppMessage> =
            tape_ask_tab(ThemeMode::Dark, IconPack::Classic, &state, &capture, true);
    }
}

#[test]
fn tape_ask_new_vocabulary_and_copy_gates_match_mobile_parity() {
    // Vocabulary parity: resetting the Ask session is New, never Clear.
    assert_eq!(TAPE_ASK_NEW_LABEL, "New");
    assert_ne!(TAPE_ASK_NEW_LABEL, "Clear");
    assert_eq!(TAPE_ASK_COPY_TOOLTIP, "Copy answer");
    // Empty session hides New; a turn, answer, or error reveals it.
    let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    assert!(!tape_ask_has_chat(&state.tape_ask));
    state.tape_ask.turns.push(("Q".to_owned(), "A".to_owned()));
    assert!(tape_ask_has_chat(&state.tape_ask));
    state.tape_ask.turns.clear();
    state.tape_ask.answer = Some("A".to_owned());
    assert!(tape_ask_has_chat(&state.tape_ask));
    state.tape_ask.answer = None;
    state.tape_ask.error = Some("failed".to_owned());
    assert!(tape_ask_has_chat(&state.tape_ask));
    // Copy is hidden while busy or for a blank answer, visible when settled.
    assert!(tape_ask_copy_available(false, "Ship Friday."));
    assert!(!tape_ask_copy_available(true, "Ship Friday."));
    assert!(!tape_ask_copy_available(false, "   "));
    assert!(!tape_ask_copy_available(false, ""));
}

#[test]
fn tape_ask_tab_renders_settled_copy_and_hides_it_while_busy() {
    // Settled turns + citations route through the quiet Copy action;
    // busy keeps every Copy hidden (no actions on a streaming turn).
    let mut state = with_selection(ThemeMode::Dark, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
    if let Some(capture) = state
        .captures
        .iter_mut()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    {
        capture.tags = vec!["tape".to_owned()];
        capture.transcript = Some("typed tape transcript".to_owned());
    }
    let capture = app::selected_capture(&state)
        .cloned()
        .expect("tape selected");
    state.tape_ask.turns.push((
        "What did we decide?".to_owned(),
        "We decided to ship.".to_owned(),
    ));
    state.tape_ask.answer = Some("We decided to ship.".to_owned());
    state.tape_ask.cited_timestamps_ms = vec![5_000, 12_000];
    {
        let _settled: Element<'_, AppMessage> =
            tape_ask_tab(ThemeMode::Dark, IconPack::Classic, &state, &capture, false);
    }
    state.tape_ask.busy = true;
    {
        let _busy: Element<'_, AppMessage> =
            tape_ask_tab(ThemeMode::Dark, IconPack::Classic, &state, &capture, false);
    }
}

#[test]
fn tape_citation_chip_label_prefers_start_second_then_containment() {
    fn seg(seq: u32, start_ms: u64, end_ms: u64, label: &str) -> crate::app::TapeSegmentData {
        crate::app::TapeSegmentData {
            seq,
            start_ms,
            end_ms,
            cluster_id: seq,
            speaker_profile_id: None,
            speaker_label: label.to_owned(),
            text: String::new(),
        }
    }
    // Adjacent segments: the cite at a boundary second belongs to the
    // speaker whose segment starts there, never the one ending there.
    let adjacent = vec![
        seg(0, 0, 12_000, "Speaker 1"),
        seg(1, 12_000, 21_000, "Norman"),
    ];
    assert_eq!(
        tape_citation_chip_label(12_000, &adjacent),
        "Norman · 00:12"
    );
    // Overlapping segments: start-second still wins over the earlier
    // segment that merely contains the cite.
    let overlapping = vec![
        seg(0, 0, 12_200, "Speaker 1"),
        seg(1, 12_300, 21_000, "Norman"),
    ];
    assert_eq!(
        tape_citation_chip_label(12_000, &overlapping),
        "Norman · 00:12"
    );
    // Half-open containment wins when no start-second match exists.
    assert_eq!(
        tape_citation_chip_label(13_000, &adjacent),
        "Norman · 00:13"
    );
    // Closest start within 2,000 ms is the last resort.
    let gap = vec![seg(0, 10_000, 10_500, "Speaker 1")];
    assert_eq!(tape_citation_chip_label(11_500, &gap), "Speaker 1 · 00:11");
    // No segments at all: plain stamp.
    assert_eq!(tape_citation_chip_label(65_000, &[]), "01:05");
}

#[test]
fn is_tape_capture_badges_tagged_voice_only() {
    // Voice + canonical `tape` tag badges TAPE.
    let mut tape = memo_capture();
    tape.tags = vec!["tape".to_owned()];
    assert!(is_tape_capture(&tape));
    // Legacy `meeting` spelling stays read-compatible (trimmed, case-insensitive).
    tape.tags = vec![" Meeting ".to_owned()];
    assert!(is_tape_capture(&tape));
    tape.tags = vec!["TAPE".to_owned()];
    assert!(is_tape_capture(&tape));
    // Plain voice without tape/meeting tags keeps its kind badge.
    tape.tags = vec!["design".to_owned()];
    assert!(!is_tape_capture(&tape));
    tape.tags.clear();
    assert!(!is_tape_capture(&tape));
    // Typed captures never badge as tape whatever their tags.
    let mut note = memo_capture();
    note.kind = CaptureKind::Note;
    note.tags = vec!["tape".to_owned()];
    assert!(!is_tape_capture(&note));
    // The TAPE badge renders through the inspector for tagged voice captures.
    let mut state = boot_with_theme(ThemeMode::Dark);
    if let Some(capture) = state.captures.iter_mut().find(|c| c.id == "cap-voice-1") {
        capture.tags = vec!["tape".to_owned()];
    }
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-voice-1".to_owned())),
    );
    let capture = app::selected_capture(&state).unwrap();
    assert!(is_tape_capture(capture));
    let _element: Element<'_, AppMessage> = inspector(&state, capture);
}

#[test]
fn inspector_speaker_chip_strip_and_actions_construct_for_tapes() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let mut state = boot_with_theme(mode);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectCapture("cap-voice-1".to_owned())),
        );
        let capture_id = "cap-voice-1".to_owned();
        // Plain voice memo: no speaker strip.
        {
            let capture = app::selected_capture(&state).unwrap();
            let _element: Element<'_, AppMessage> = inspector(&state, capture);
        }

        // Tape-tagged with loaded segments: the chip strip renders.
        state
            .captures
            .iter_mut()
            .find(|c| c.id == capture_id)
            .expect("boot has cap-voice-1")
            .tags
            .push("tape".to_owned());
        state.tape_segments.insert(
            capture_id.clone(),
            vec![
                crate::app::TapeSegmentData {
                    seq: 0,
                    start_ms: 0,
                    end_ms: 5_000,
                    cluster_id: 1,
                    speaker_profile_id: None,
                    speaker_label: "Speaker 1".to_owned(),
                    text: "Kickoff notes.".to_owned(),
                },
                crate::app::TapeSegmentData {
                    seq: 1,
                    start_ms: 35_000,
                    end_ms: 40_000,
                    cluster_id: 2,
                    speaker_profile_id: None,
                    speaker_label: "Speaker 2".to_owned(),
                    text: "Budget update.".to_owned(),
                },
            ],
        );
        {
            let capture = app::selected_capture(&state).unwrap();
            let _element: Element<'_, AppMessage> = inspector(&state, capture);
        }

        // Open the actions panel on chip 1 (rename draft + merge targets).
        update(
            &mut state,
            AppMessage::SelectSpeakerChip {
                capture_id: capture_id.clone(),
                cluster_id: 1,
            },
        );
        {
            let capture = app::selected_capture(&state).unwrap();
            let _element: Element<'_, AppMessage> = inspector(&state, capture);
        }

        // Busy + honest error shapes still construct.
        state.speaker_action_busy = true;
        state.speaker_action_error = Some("Could not save this voice. Try again.".to_owned());
        {
            let capture = app::selected_capture(&state).unwrap();
            let _element: Element<'_, AppMessage> = inspector(&state, capture);
        }
    }
}

#[test]
fn resolve_marker_seek_ms_snaps_bare_tap_and_keeps_labeled() {
    let segments = vec![app::TapeSegmentData {
        seq: 0,
        start_ms: 10_000,
        end_ms: 18_000,
        cluster_id: 0,
        speaker_profile_id: None,
        speaker_label: "Speaker 1".to_owned(),
        text: "Key point".to_owned(),
    }];
    assert_eq!(
        app::resolve_marker_seek_ms(15_000, false, &segments),
        10_000
    );
    assert_eq!(app::resolve_marker_seek_ms(15_000, true, &segments), 15_000);
}

/// The citation rail wraps in the sidebar-surface edge fades: multiple
/// citations must construct in all three themes for every
/// `(fade_left, fade_right)` state, in both the seekable (playable) and
/// muted (non-playable) chip forms.
#[test]
fn tape_ask_citation_rail_fades_match_the_sidebar_surface_in_every_state() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        for (fade_left, fade_right) in [(false, false), (true, false), (false, true), (true, true)]
        {
            let mut state = with_selection(mode, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
            if let Some(capture) = state
                .captures
                .iter_mut()
                .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
            {
                capture.tags = vec!["tape".to_owned()];
                capture.transcript = Some("typed tape transcript".to_owned());
                capture.audio_path = Some("/tmp/opencode/missing-fade-memo.wav".to_owned());
            }
            state.tape_ask.answer = Some("It rides the 00:12 take.".to_owned());
            state.tape_ask.cited_timestamps_ms = vec![5_000, 12_000];
            state.tape_ask.citation_can_scroll_left = fade_left;
            state.tape_ask.citation_can_scroll_right = fade_right;
            let capture = app::selected_capture(&state)
                .cloned()
                .expect("tape selected");
            let _muted: Element<'_, AppMessage> =
                tape_ask_tab(mode, IconPack::Classic, &state, &capture, false);
            let _seek: Element<'_, AppMessage> =
                tape_ask_tab(mode, IconPack::Classic, &state, &capture, true);
        }
    }
}

/// `SetTapeAskCitationScrollEdges` lands on `state.tape_ask`, and the
/// flags reset on submit, on a matching finished reply, and on clear —
/// a stale fade over a rebuilt rail would hide fully visible chips.
#[test]
fn tape_ask_citation_scroll_edges_update_and_reset_on_submit_clear_finish() {
    let capture_id = "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned();
    let mut state = with_selection(ThemeMode::Dark, &capture_id);
    // Viewport edges land on state.tape_ask.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SetTapeAskCitationScrollEdges {
            can_scroll_left: true,
            can_scroll_right: false,
        }),
    );
    assert!(state.tape_ask.citation_can_scroll_left);
    assert!(!state.tape_ask.citation_can_scroll_right);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SetTapeAskCitationScrollEdges {
            can_scroll_left: false,
            can_scroll_right: true,
        }),
    );
    assert!(!state.tape_ask.citation_can_scroll_left);
    assert!(state.tape_ask.citation_can_scroll_right);

    // Submit resets both flags alongside the parsed citations.
    state.tape_ask.citation_can_scroll_left = true;
    state.tape_ask.citation_can_scroll_right = true;
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::TapeAskDraftChanged(
            "What did we decide?".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SubmitTapeAsk),
    );
    assert!(state.tape_ask.busy);
    assert!(!state.tape_ask.citation_can_scroll_left);
    assert!(!state.tape_ask.citation_can_scroll_right);

    // A matching finished reply resets again.
    let seq = state.tape_ask.seq;
    update(
        &mut state,
        AppMessage::Ai(AiMessage::TapeAskFinished {
            capture_id: capture_id.clone(),
            seq,
            result: Ok("It rides the 00:12 take.".to_owned()),
        }),
    );
    assert!(!state.tape_ask.busy);
    assert!(!state.tape_ask.citation_can_scroll_left);
    assert!(!state.tape_ask.citation_can_scroll_right);

    // Clear resets the whole session (both flags default to false).
    state.tape_ask.citation_can_scroll_left = true;
    state.tape_ask.citation_can_scroll_right = true;
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClearTapeAsk),
    );
    assert!(!state.tape_ask.citation_can_scroll_left);
    assert!(!state.tape_ask.citation_can_scroll_right);
}

/// The honest audio caption gate: playable audio carries NO redundant cue
/// (the pinned player already says it), unavailable audio keeps the
/// duration cue or the bare missing-file line.
#[test]
fn audio_status_caption_drops_the_redundant_cue_when_playable() {
    assert_eq!(audio_status_caption(true, Some("0:12"), true), None);
    assert_eq!(audio_status_caption(true, None, false), None);
    assert_eq!(
        audio_status_caption(false, Some("0:12"), true),
        Some("0:12 voice memo · audio unavailable".to_owned())
    );
    assert_eq!(
        audio_status_caption(false, None, true),
        Some("Audio file unavailable".to_owned())
    );
    assert_eq!(audio_status_caption(false, None, false), None);
}
