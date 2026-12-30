use super::*;
use crate::app::{ThemeMode, boot_with_theme, update};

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
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let pills =
            body_marker_pills(mode, &capture, body, &[]).expect("seekable capture renders pills");
        let _element: Element<'_, AppMessage> = pills;
    }
    // Audio-less captures never offer dead seek pills.
    let mut silent = capture.clone();
    silent.audio_path = None;
    assert!(body_marker_pills(ThemeMode::Light, &silent, body, &[]).is_none());
    // Marker-less bodies render no pill row.
    assert!(body_marker_pills(ThemeMode::Light, &capture, "plain prose", &[]).is_none());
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
