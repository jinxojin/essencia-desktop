use super::*;

#[test]
fn quick_capture_save_creates_note() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged(
            "Sample idea".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureBodyChanged(
            "Generic synthetic body".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    assert_eq!(state.captures.len(), 29);
    let saved = state.captures.last().expect("saved capture");
    assert_eq!(saved.kind, CaptureKind::Note);
    assert_eq!(saved.title, "Sample idea");
    assert_eq!(saved.created_label, "just now");
    assert!(
        saved.created_at.is_some(),
        "capture must carry the real structured created_at stamp"
    );
    assert_eq!(state.quick_capture, QuickCaptureDraft::default());
}

#[test]
fn quick_capture_save_ignores_empty_draft() {
    let mut state = boot();
    let before = state.captures.len();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    assert_eq!(state.captures.len(), before);
}

#[test]
fn copy_to_clipboard_is_inert_in_the_core_transition() {
    let mut state = boot();
    let fx = update_with_effects(&mut state, AppMessage::CopyToClipboard("boom".to_owned()));
    assert!(fx.is_empty());
    // The shell raises the "Copied" toast around the write; the pure
    // core transition itself never shows one.
    assert!(state.toast.is_none());
}

/// Attach a local WAV path to the boot voice memo.
fn attach_memo(state: &mut AppState, path: &str) {
    let capture = state
        .captures
        .iter_mut()
        .find(|c| c.id == "cap-voice-1")
        .expect("boot has cap-voice-1");
    capture.audio_path = Some(path.to_owned());
}

#[test]
fn audio_toggle_play_resume_seek_stop_state_machine() {
    let mut state = boot();
    attach_memo(&mut state, "/tmp/media/memo.wav");

    // First play: loads the take and emits exactly one play effect.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioTogglePlay {
            capture_id: "cap-voice-1".to_owned(),
            path: "/tmp/media/memo.wav".to_owned(),
        }),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::MediaAudioPlay {
            path: "/tmp/media/memo.wav".to_owned(),
        })]
    );
    assert!(state.audio_playback.is_active());
    assert!(state.audio_playback.is_playing());
    assert_eq!(
        state.audio_playback.capture_id.as_deref(),
        Some("cap-voice-1")
    );

    // Ready result adopts the decoded duration.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioPlaybackReady(Ok(12_000))),
    );
    assert_eq!(state.audio_playback.duration_ms, 12_000);
    assert!((state.audio_playback.position_fraction() - 0.0).abs() < 1e-6);

    // Toggle while playing pauses the same take.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioTogglePlay {
            capture_id: "cap-voice-1".to_owned(),
            path: "/tmp/media/memo.wav".to_owned(),
        }),
    );
    assert_eq!(fx, vec![AppEffect::Capture(CaptureEffect::MediaAudioPause)]);
    assert!(state.audio_playback.is_active());
    assert!(!state.audio_playback.is_playing());

    // Toggle again on the same path resumes without reloading.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioTogglePlay {
            capture_id: "cap-voice-1".to_owned(),
            path: "/tmp/media/memo.wav".to_owned(),
        }),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::MediaAudioResume)]
    );
    assert!(state.audio_playback.is_playing());

    // Seek clamps and mirrors the position without touching play state.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioSeek { fraction: 1.75 }),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::MediaAudioSeek {
            fraction: 1.0
        })]
    );
    assert_eq!(state.audio_playback.position_ms, 12_000);

    // Seek while idle (nothing loaded) is inert.
    update(&mut state, AppMessage::Capture(CaptureMessage::AudioStop));
    assert!(!state.audio_playback.is_active());
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioSeek { fraction: 0.5 }),
    );
    assert!(fx.is_empty());
}

#[test]
fn audio_failed_open_surfaces_honest_status_and_clears() {
    let mut state = boot();
    attach_memo(&mut state, "/tmp/media/broken.wav");
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioTogglePlay {
            capture_id: "cap-voice-1".to_owned(),
            path: "/tmp/media/broken.wav".to_owned(),
        }),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioPlaybackReady(Err(
            "no output device".to_owned()
        ))),
    );
    assert!(!state.audio_playback.is_active());
    assert!(state.status.contains("no output device"));
}

#[test]
fn playback_auto_stops_on_capture_switch_close_and_delete() {
    let mut state = boot();
    attach_memo(&mut state, "/tmp/media/memo.wav");
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-voice-1".to_owned())),
    );
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioTogglePlay {
            capture_id: "cap-voice-1".to_owned(),
            path: "/tmp/media/memo.wav".to_owned(),
        }),
    );
    assert!(state.audio_playback.is_active());

    // Re-selecting the same capture must NOT stop playback.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-voice-1".to_owned())),
    );
    assert!(!fx.contains(&AppEffect::Capture(CaptureEffect::MediaAudioStop)));
    assert!(state.audio_playback.is_active());

    // Switching to another capture stops the take.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture(
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
        )),
    );
    assert!(fx.contains(&AppEffect::Capture(CaptureEffect::MediaAudioStop)));
    assert!(!state.audio_playback.is_active());

    // Deselect stops even when a take is loaded.
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioTogglePlay {
            capture_id: "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            path: "/tmp/media/memo.wav".to_owned(),
        }),
    );
    // 0192f1a2-3b4c-4d5e-8f90-1234567890ab has no audio_path, but the loaded take still belongs to
    // note-1's selection; deselect must release it.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeselectCapture),
    );
    assert!(fx.contains(&AppEffect::Capture(CaptureEffect::MediaAudioStop)));
    assert!(!state.audio_playback.is_active());

    // DeleteCapture on the owning capture stops; on others it is inert.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-voice-1".to_owned())),
    );
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioTogglePlay {
            capture_id: "cap-voice-1".to_owned(),
            path: "/tmp/media/memo.wav".to_owned(),
        }),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteCapture(
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
        )),
    );
    assert!(!fx.contains(&AppEffect::Capture(CaptureEffect::MediaAudioStop)));
    assert!(state.audio_playback.is_active());
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteCapture("cap-voice-1".to_owned())),
    );
    assert!(fx.contains(&AppEffect::Capture(CaptureEffect::MediaAudioStop)));
    assert!(!state.audio_playback.is_active());
}

#[test]
fn clipboard_capture_consumes_preview() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CaptureClipboard),
    );
    assert_eq!(state.captures.len(), 29);
    assert_eq!(
        state.captures.last().unwrap().title,
        CLIPBOARD_CAPTURE_TITLE
    );
    assert!(state.clipboard_preview.is_none());
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CaptureClipboard),
    );
    assert_eq!(state.captures.len(), 29);
}

#[test]
fn select_capture_sets_inspector_target() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-web-1".to_owned())),
    );
    assert_eq!(
        selected_capture(&state).map(|c| c.id.as_str()),
        Some("cap-web-1")
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("nonexistent".to_owned())),
    );
    assert_eq!(
        selected_capture(&state).map(|c| c.id.as_str()),
        Some("cap-web-1")
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeselectCapture),
    );
    assert!(selected_capture(&state).is_none());
}

#[test]
fn task_toggle_flips_completion_and_counts_open_tasks() {
    let mut state = boot();
    assert_eq!(open_task_count(&state), 8);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleTaskComplete("task-1".to_owned())),
    );
    assert_eq!(state.tasks[0].status, TaskStatus::Completed);
    assert_eq!(open_task_count(&state), 7);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleTaskComplete("task-1".to_owned())),
    );
    assert_eq!(state.tasks[0].status, TaskStatus::Upcoming);
    assert_eq!(open_task_count(&state), 8);
}

#[test]
fn collection_create_and_membership_toggle_round_trip() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CreateCollection("Sample pile".to_owned())),
    );
    let created_id = state.collections.last().unwrap().id.clone();
    assert!(!state.collections.last().unwrap().smart);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleCollectionMembership {
            capture_id: "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            collection_id: created_id.clone(),
        }),
    );
    assert!(
        captures_in_collection(&state, &created_id)
            .iter()
            .any(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleCollectionMembership {
            capture_id: "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            collection_id: created_id.clone(),
        }),
    );
    assert!(captures_in_collection(&state, &created_id).is_empty());
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleCollectionMembership {
            capture_id: "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            collection_id: "no-such-collection".to_owned(),
        }),
    );
}

#[test]
fn empty_collection_name_is_ignored() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CreateCollection("   ".to_owned())),
    );
    assert_eq!(state.collections.len(), 5);
}

#[test]
fn search_queries_match_captures_and_tasks() {
    let state = boot();
    assert_eq!(search_captures(&state, "example").len(), 7);
    assert_eq!(search_captures(&state, "VOICE").len(), 6);
    assert_eq!(search_captures(&state, "").len(), 0);
    assert_eq!(search_tasks(&state, "sample").len(), 10);
    let mut state = boot();
    update(
        &mut state,
        AppMessage::SearchQueryChanged("screenshot".to_owned()),
    );
    assert_eq!(filtered_captures(&state).len(), 7);
}

#[test]
fn delete_capture_cleans_all_references() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-shot-1".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteCapture("cap-shot-1".to_owned())),
    );
    assert_eq!(state.captures.len(), 27);
    assert!(state.selected_capture.is_none());
    assert!(
        !state
            .captures
            .iter()
            .any(|c| c.related_ids.iter().any(|r| r == "cap-shot-1"))
    );
    for collection in &state.collections {
        assert!(!collection.capture_ids.iter().any(|id| id == "cap-shot-1"));
    }
    for task in &state.tasks {
        assert_ne!(task.capture_id.as_deref(), Some("cap-shot-1"));
    }
    // Deleting `cap-shot-1` also removes its two linked tasks (`task-1`, `task-4`).
    assert_eq!(state.tasks.len(), 10);
}

#[test]
fn delete_unknown_capture_is_noop() {
    let mut state = boot();
    let before = state.clone();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteCapture("nope".to_owned())),
    );
    assert_eq!(state, before);
}

#[test]
fn capture_related_and_task_queries_resolve() {
    let state = boot();
    assert_eq!(
        related_captures(&state, "0192f1a2-3b4c-4d5e-8f90-1234567890ab").len(),
        2
    );
    assert!(related_captures(&state, "nonexistent").is_empty());
    assert_eq!(tasks_for_capture(&state, "cap-shot-1").len(), 2);
    assert_eq!(captures_in_collection(&state, "col-manual-1").len(), 3);
    assert!(captures_in_collection(&state, "nope").is_empty());
}

#[test]
fn library_source_counts_cover_all_kinds() {
    let state = boot();
    let counts = library_source_counts(&state);
    assert_eq!(counts.len(), 4);
    assert_eq!(counts.iter().map(|(_, n)| n).sum::<usize>(), 28);
    assert!(
        counts
            .iter()
            .any(|(k, n)| *k == CaptureKind::Web && *n == 7)
    );
}

#[test]
fn search_typing_stays_honestly_offline() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::SearchQueryChanged("voice".to_owned()),
    );
    update(&mut state, AppMessage::SearchQueryChanged(String::new()));
    assert!(!state.sync_status.connected);
}

#[test]
fn library_filter_narrows_the_grid_with_live_counts() {
    let mut state = boot();
    assert_eq!(
        library_filtered_captures(&state).len(),
        state.captures.len()
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectLibraryFilter(Some(
            CaptureKind::Voice,
        ))),
    );
    let voices = library_filtered_captures(&state);
    assert_eq!(voices.len(), 6);
    assert!(voices.iter().all(|c| c.kind == CaptureKind::Voice));
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectLibraryFilter(None)),
    );
    assert_eq!(
        library_filtered_captures(&state).len(),
        state.captures.len()
    );
}

#[test]
fn quick_capture_drawer_toggles_without_mutating() {
    let mut state = boot();
    assert!(!state.quick_capture_open);
    assert!(!state.search_overlay.search_open);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    assert!(state.quick_capture_open);
    assert!(!state.search_overlay.search_open);
    update(&mut state, AppMessage::ToggleSearch);
    assert!(state.search_overlay.search_open);
    assert!(!state.quick_capture_open);
    update(&mut state, AppMessage::CloseOverlay);
    assert!(!state.quick_capture_open);
    assert!(!state.search_overlay.search_open);
}

#[test]
fn quick_capture_with_due_creates_linked_task_and_closes_overlay() {
    let mut state = boot();
    let tasks_before = state.tasks.len();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged(
            "Sample task title".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureDueChanged(
            "Tomorrow 14:00".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    assert!(!state.quick_capture_open);
    assert_eq!(state.tasks.len(), tasks_before + 1);
    // The linked task appends (matching the store's rowid order) instead
    // of jumping to the front.
    let linked = state.tasks.last().expect("linked task");
    assert_eq!(linked.title, "Sample task title");
    assert_eq!(linked.due_label, "Tomorrow 14:00");
    assert!(linked.capture_id.is_some());
}

#[test]
fn open_search_result_selects_capture_and_closes_search_overlay() {
    let mut state = boot();
    update(&mut state, AppMessage::SelectNav(WorkspaceView::Settings));
    update(&mut state, AppMessage::ToggleSearch);
    assert!(state.search_overlay.search_open);
    update(
        &mut state,
        AppMessage::OpenSearchResult("0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned()),
    );
    assert!(!state.search_overlay.search_open);
    assert_eq!(
        state.selected_capture.as_deref(),
        Some("0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    );
    assert_eq!(state.view, WorkspaceView::Library);
}

#[test]
fn clipboard_banner_can_be_dismissed_without_capturing() {
    let mut state = boot();
    assert!(state.clipboard_preview.is_some());
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::DismissClipboardBanner),
    );
    assert!(state.clipboard_preview.is_none());
    assert_eq!(state.captures.len(), 28);
}

#[test]
fn live_clipboard_probe_flow_shows_banner_and_dedups_handled_text() {
    let mut state = boot();
    state.clipboard_preview = None;
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeRequested),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::ProbeClipboard { seq: 1 })]
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeReady {
            seq: 1,
            result: Ok(ClipboardProbeData::Text("  copied snippet \n".to_owned())),
        }),
    );
    let preview = state.clipboard_preview.clone().expect("live banner");
    assert_eq!(preview.text, "copied snippet");
    assert_eq!(preview.source_label, "Clipboard");
    assert_eq!(preview.kind, ClipboardPreviewKind::Text);
    assert_eq!(preview.fingerprint, None);

    // Dismissed text stays gone while the clipboard content is unchanged.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::DismissClipboardBanner),
    );
    assert!(state.clipboard_preview.is_none());
    let _ = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeRequested),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeReady {
            seq: 2,
            result: Ok(ClipboardProbeData::Text("copied snippet".to_owned())),
        }),
    );
    assert!(state.clipboard_preview.is_none(), "dismissed text dedups");

    // Changed clipboard content suggests again.
    let _ = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeRequested),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeReady {
            seq: 3,
            result: Ok(ClipboardProbeData::Text("new snippet".to_owned())),
        }),
    );
    assert_eq!(
        state.clipboard_preview.as_ref().expect("new banner").text,
        "new snippet"
    );

    // Captured text dedups the same way.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CaptureClipboard),
    );
    assert_eq!(state.clipboard_handled_text.as_deref(), Some("new snippet"));
    let _ = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeRequested),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeReady {
            seq: 4,
            result: Ok(ClipboardProbeData::Text("new snippet".to_owned())),
        }),
    );
    assert!(state.clipboard_preview.is_none(), "captured text dedups");
}

#[test]
fn image_clipboard_probe_dedups_by_fingerprint_and_captures_screenshot() {
    let mut state = boot();
    state.clipboard_preview = None;
    let initial_count = state.captures.len();

    let _ = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeRequested),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeReady {
            seq: 1,
            result: Ok(ClipboardProbeData::Image {
                fingerprint: "img-fp-1".to_owned(),
                dimensions: Some((800, 600)),
            }),
        }),
    );
    let preview = state.clipboard_preview.clone().expect("image banner");
    assert_eq!(preview.text, "Copied image · 800×600");
    assert_eq!(preview.source_label, "Clipboard");
    assert_eq!(preview.kind, ClipboardPreviewKind::Image);
    assert_eq!(preview.fingerprint.as_deref(), Some("img-fp-1"));

    // Dismissing stores the fingerprint so identical images stay deduplicated.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::DismissClipboardBanner),
    );
    assert_eq!(state.clipboard_handled_text.as_deref(), Some("img-fp-1"));
    let _ = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeRequested),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeReady {
            seq: 2,
            result: Ok(ClipboardProbeData::Image {
                fingerprint: "img-fp-1".to_owned(),
                dimensions: Some((800, 600)),
            }),
        }),
    );
    assert!(state.clipboard_preview.is_none(), "dismissed image dedups");

    // A new fingerprint without dimensions uses the fallback label.
    let _ = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeRequested),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeReady {
            seq: 3,
            result: Ok(ClipboardProbeData::Image {
                fingerprint: "img-fp-2".to_owned(),
                dimensions: None,
            }),
        }),
    );
    assert_eq!(
        state.clipboard_preview.as_ref().expect("image banner").text,
        "Copied image"
    );

    // Capturing an image preview emits CaptureClipboardImage (media, not store).
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::CaptureClipboard),
    );
    assert_eq!(state.clipboard_handled_text.as_deref(), Some("img-fp-2"));
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::CaptureClipboardImage)]
    );
    assert!(fx[0].is_media());
    assert!(!fx[0].is_store());
    assert_eq!(state.captures.len(), initial_count);

    // Reply creates a Screenshot capture with image_asset, saves it, and runs AI.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardImageCaptured {
            result: Ok(ClipboardAttach::Image("/media/clip.png".to_owned())),
        }),
    );
    assert_eq!(state.captures.len(), initial_count + 1);
    let saved = state.captures.last().expect("screenshot capture");
    assert_eq!(saved.kind, CaptureKind::Screenshot);
    assert_eq!(saved.image_asset.as_deref(), Some("/media/clip.png"));
    assert_eq!(saved.ai_status, AI_STATUS_PROCESSING);
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Capture(CaptureEffect::StoreSaveCapture { capture })
            if capture.id == saved.id && capture.image_asset.as_deref() == Some("/media/clip.png")
    )));
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Ai(AiEffect::AiProcessCapture { capture_id, image_path, .. })
            if capture_id == &saved.id && image_path.as_deref() == Some("/media/clip.png")
    )));

    // Errors surface via error toast without adding a capture.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardImageCaptured {
            result: Err("clipboard empty".to_owned()),
        }),
    );
    assert_eq!(state.captures.len(), initial_count + 1);
    assert_eq!(state.toast.as_ref().map(|t| t.tone), Some(ToastTone::Error));
}

#[test]
fn stale_and_failed_clipboard_probe_replies_are_dropped() {
    let mut state = boot();
    state.clipboard_preview = None;
    state.clipboard_probe_seq = 5;
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeReady {
            seq: 4,
            result: Ok(ClipboardProbeData::Text("stale".to_owned())),
        }),
    );
    assert!(state.clipboard_preview.is_none(), "stale seq dropped");
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeReady {
            seq: 5,
            result: Err("no clipboard backend".to_owned()),
        }),
    );
    assert!(
        state.clipboard_preview.is_none(),
        "probe failure stays quiet"
    );
}

#[test]
fn focus_probe_is_skipped_while_auto_detect_is_off() {
    let mut state = boot();
    state.clipboard_suggest_enabled = false;
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClipboardProbeRequested),
    );
    assert!(fx.is_empty(), "no probe effect while disabled");
    assert_eq!(
        state.clipboard_probe_seq, 0,
        "disabled probe never advances seq"
    );
}

#[test]
fn clipboard_auto_detect_toggle_persists_and_off_clears_banner() {
    let mut state = boot();
    assert!(state.clipboard_suggest_enabled, "toggle defaults on");
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SetClipboardSuggestEnabled(false)),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(
            CaptureEffect::StoreSaveClipboardSuggest { on: false }
        )]
    );
    assert!(
        state.clipboard_preview.is_none(),
        "turning auto-detect off clears the banner"
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SetClipboardSuggestEnabled(true)),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(
            CaptureEffect::StoreSaveClipboardSuggest { on: true }
        )]
    );
    assert!(state.clipboard_suggest_enabled);
}

#[test]
fn collection_draft_submit_creates_and_selects_with_fallback() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CollectionDraftChanged(
            "  Sample pile  ".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SubmitCollectionDraft),
    );
    let created = state.collections.last().unwrap().clone();
    assert_eq!(created.name, "Sample pile");
    assert_eq!(
        state.selected_collection.as_deref(),
        Some(created.id.as_str())
    );
    assert_eq!(state.collection_draft, "");

    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CollectionDraftChanged("   ".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SubmitCollectionDraft),
    );
    assert_eq!(
        state.collections.last().unwrap().name,
        NEW_COLLECTION_FALLBACK
    );

    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCollection(Some("missing".to_owned()))),
    );
    assert_eq!(state.selected_collection.as_deref(), None);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCollection(Some(created.id.clone()))),
    );
    assert_eq!(
        state.selected_collection.as_deref(),
        Some(created.id.as_str())
    );
}

#[test]
fn search_selection_starts_at_zero_and_resets_on_refresh() {
    let mut state = boot();
    assert_eq!(state.search_overlay.search_selected_index, 0);
    update(&mut state, AppMessage::ToggleSearch);
    update(
        &mut state,
        AppMessage::SearchQueryChanged("sample".to_owned()),
    );
    update(&mut state, AppMessage::SearchMoveSelection(2));
    assert_eq!(state.search_overlay.search_selected_index, 2);
    // Re-running the result list (typing) resets the highlight.
    update(
        &mut state,
        AppMessage::SearchQueryChanged("sampl".to_owned()),
    );
    assert_eq!(state.search_overlay.search_selected_index, 0);
    // Toggling Search resets the highlight on both open and close.
    update(&mut state, AppMessage::SearchMoveSelection(1));
    assert_eq!(state.search_overlay.search_selected_index, 1);
    update(&mut state, AppMessage::ToggleSearch);
    assert_eq!(state.search_overlay.search_selected_index, 0);
    // CloseOverlay resets the highlight too.
    update(&mut state, AppMessage::ToggleSearch);
    update(
        &mut state,
        AppMessage::SearchQueryChanged("sample".to_owned()),
    );
    update(&mut state, AppMessage::SearchMoveSelection(3));
    update(&mut state, AppMessage::CloseOverlay);
    assert_eq!(state.search_overlay.search_selected_index, 0);
    update(&mut state, AppMessage::ToggleSearch);
    update(
        &mut state,
        AppMessage::SearchQueryChanged("sample".to_owned()),
    );
    update(&mut state, AppMessage::SearchMoveSelection(3));
    update(&mut state, AppMessage::CloseOverlay);
    assert_eq!(state.search_overlay.search_selected_index, 0);
}

#[test]
fn search_close_paths_reset_query_selection_and_cached_hits() {
    let mut state = boot();

    // Seed an open Search with a query, a highlight, and cached hits.
    update(&mut state, AppMessage::ToggleSearch);
    update(
        &mut state,
        AppMessage::SearchQueryChanged("sample".to_owned()),
    );
    update(&mut state, AppMessage::SearchMoveSelection(2));
    state.search_overlay.local_search_capture_ids =
        Some(vec!["0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned()]);
    state.search_overlay.local_search_task_ids = Some(vec!["task-1".to_owned()]);

    // ToggleSearch (close) wipes everything back to the idle state.
    update(&mut state, AppMessage::ToggleSearch);
    assert!(!state.search_overlay.search_open);
    assert!(state.search_overlay.search_query.is_empty());
    assert_eq!(state.search_overlay.search_selected_index, 0);
    assert!(state.search_overlay.local_search_capture_ids.is_none());
    assert!(state.search_overlay.local_search_task_ids.is_none());

    // CloseOverlay wipes the same state.
    update(&mut state, AppMessage::ToggleSearch);
    update(
        &mut state,
        AppMessage::SearchQueryChanged("sample".to_owned()),
    );
    update(&mut state, AppMessage::SearchMoveSelection(1));
    state.search_overlay.local_search_capture_ids =
        Some(vec!["0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned()]);
    update(&mut state, AppMessage::CloseOverlay);
    assert!(!state.search_overlay.search_open);
    assert!(state.search_overlay.search_query.is_empty());
    assert_eq!(state.search_overlay.search_selected_index, 0);
    assert!(state.search_overlay.local_search_capture_ids.is_none());

    // OpenSearchResult wipes it too, and a known capture still opens.
    update(&mut state, AppMessage::ToggleSearch);
    update(
        &mut state,
        AppMessage::SearchQueryChanged("sample".to_owned()),
    );
    let target = state.captures[0].clone();
    update(&mut state, AppMessage::OpenSearchResult(target.id.clone()));
    assert!(!state.search_overlay.search_open);
    assert!(state.search_overlay.search_query.is_empty());
    assert_eq!(state.search_overlay.search_selected_index, 0);

    // SearchActivateSelected (Enter on the highlighted row) wipes it too.
    update(&mut state, AppMessage::ToggleSearch);
    update(
        &mut state,
        AppMessage::SearchQueryChanged("sample".to_owned()),
    );
    update(&mut state, AppMessage::SearchActivateSelected);
    assert!(!state.search_overlay.search_open);
    assert!(state.search_overlay.search_query.is_empty());
    assert_eq!(state.search_overlay.search_selected_index, 0);
}

#[test]
fn search_move_selection_clamps_at_top_and_bottom() {
    let mut state = boot();
    let query = "sample";
    let capture_count = search_captures(&state, query).len();
    let task_count = search_tasks(&state, query).len();
    assert!(capture_count > 0 && task_count > 0);
    let total = capture_count + task_count;
    update(&mut state, AppMessage::ToggleSearch);
    update(&mut state, AppMessage::SearchQueryChanged(query.to_owned()));
    // Up at the first row stays at the first row (no wraparound).
    update(&mut state, AppMessage::SearchMoveSelection(-1));
    assert_eq!(state.search_overlay.search_selected_index, 0);
    update(&mut state, AppMessage::SearchMoveSelection(-5));
    assert_eq!(state.search_overlay.search_selected_index, 0);
    // Down past the last row clamps at the last row (no wraparound).
    update(&mut state, AppMessage::SearchMoveSelection(total as i32));
    assert_eq!(state.search_overlay.search_selected_index, total - 1);
    update(&mut state, AppMessage::SearchMoveSelection(1));
    assert_eq!(state.search_overlay.search_selected_index, total - 1);
    update(&mut state, AppMessage::SearchMoveSelection(-1));
    assert_eq!(state.search_overlay.search_selected_index, total - 2);
    // In-range multi-step moves still land exactly (captures then tasks).
    update(
        &mut state,
        AppMessage::SearchMoveSelection(-((total - 2) as i32)),
    );
    assert_eq!(state.search_overlay.search_selected_index, 0);
    update(
        &mut state,
        AppMessage::SearchMoveSelection(capture_count as i32),
    );
    assert_eq!(state.search_overlay.search_selected_index, capture_count);
    // Overshooting forward from mid-list clamps at the bottom instead of
    // wrapping across captures and tasks.
    update(
        &mut state,
        AppMessage::SearchMoveSelection(total as i32 + 2),
    );
    assert_eq!(state.search_overlay.search_selected_index, total - 1);
    // Navigation never mutates workspace data.
    assert!(!state.sync_status.connected);
}

#[test]
fn quick_capture_cycle_field_walks_fields_forward_and_back() {
    let mut state = boot();
    assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
    // Closed modal: cycling is a no-op.
    let before = state.clone();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false }),
    );
    assert_eq!(state, before);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false }),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Details);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false }),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Due);
    // Forward cycle wraps back to the first field.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false }),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
    // Shift+Tab walks backwards: Title -> Due -> Details -> Title.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: true }),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Due);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: true }),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Details);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: true }),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
    // Tab cycling never mutates workspace data.
}

#[test]
fn quick_capture_field_syncs_with_text_changes_and_resets() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false }),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false }),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Due);
    // Typing in an input syncs the tracked field to that input.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged("Idea".to_owned())),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureBodyChanged("Body".to_owned())),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Details);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureDueChanged(
            "Tomorrow".to_owned(),
        )),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Due);
    // Saving resets to Title and closes the modal.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    assert!(!state.quick_capture_open);
    assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
    // CloseOverlay resets to Title.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: true }),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Due);
    update(&mut state, AppMessage::CloseOverlay);
    assert_eq!(state.quick_capture_field, QuickCaptureField::Title);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureCycleField { reverse: false }),
    );
    assert_eq!(state.quick_capture_field, QuickCaptureField::Details);
}

#[test]
fn search_move_selection_is_noop_outside_the_overlay() {
    let mut state = boot();
    let before = state.clone();
    update(&mut state, AppMessage::SearchMoveSelection(1));
    assert_eq!(state, before);
    update(&mut state, AppMessage::ToggleSearch);
    // Open but empty query: still a no-op.
    update(&mut state, AppMessage::SearchMoveSelection(1));
    assert_eq!(state.search_overlay.search_selected_index, 0);
}

#[test]
fn search_activate_selected_opens_highlighted_capture() {
    let mut state = boot();
    update(&mut state, AppMessage::SelectNav(WorkspaceView::Settings));
    update(&mut state, AppMessage::ToggleSearch);
    update(
        &mut state,
        AppMessage::SearchQueryChanged("voice".to_owned()),
    );
    let captures = search_captures(&state, "voice");
    assert!(captures.len() >= 2);
    let wanted = captures[1].id.clone();
    drop(captures);
    update(&mut state, AppMessage::SearchMoveSelection(1));
    update(&mut state, AppMessage::SearchActivateSelected);
    assert!(!state.search_overlay.search_open);
    assert_eq!(state.selected_capture.as_deref(), Some(wanted.as_str()));
    assert_eq!(state.view, WorkspaceView::Library);
    assert_eq!(state.search_overlay.search_selected_index, 0);
    // Opening a search result is presentation-only: nothing queued to sync.
}

#[test]
fn search_activate_selected_toggles_highlighted_task() {
    let mut state = boot();
    update(&mut state, AppMessage::ToggleSearch);
    update(
        &mut state,
        AppMessage::SearchQueryChanged("sample".to_owned()),
    );
    let capture_count = search_captures(&state, "sample").len();
    let tasks = search_tasks(&state, "sample");
    assert!(!tasks.is_empty());
    let wanted = tasks[0].id.clone();
    let expected_capture = tasks[0].capture_id.clone();
    let status_before = tasks[0].status;
    assert_ne!(status_before, TaskStatus::Completed);
    drop(tasks);
    update(
        &mut state,
        AppMessage::SearchMoveSelection(capture_count as i32),
    );
    assert_eq!(state.search_overlay.search_selected_index, capture_count);
    update(&mut state, AppMessage::SearchActivateSelected);
    assert!(!state.search_overlay.search_open);
    assert_eq!(state.search_overlay.search_selected_index, 0);
    let after = state
        .tasks
        .iter()
        .find(|t| t.id == wanted)
        .expect("highlighted task");
    if let Some(cid) = expected_capture {
        // Activating a linked task opens its parent capture instead of
        // mutating completion status directly from Spotlight.
        assert_eq!(after.status, status_before);
        assert_eq!(state.selected_capture.as_deref(), Some(cid.as_str()));
    } else {
        assert_eq!(after.status, TaskStatus::Completed);
    }
}

#[test]
fn search_activate_selected_is_noop_when_out_of_range_or_closed() {
    let mut state = boot();
    let before = state.clone();
    update(&mut state, AppMessage::SearchActivateSelected);
    assert_eq!(state, before);
    update(&mut state, AppMessage::ToggleSearch);
    update(
        &mut state,
        AppMessage::SearchQueryChanged("example".to_owned()),
    );
    let total = search_captures(&state, "example").len() + search_tasks(&state, "example").len();
    assert!(total > 0);
    // Move always keeps the highlight in range, so activation resolves a
    // capture; verify the out-of-range path by moving beyond the total
    // repeatedly and checking the highlight stays valid.
    update(&mut state, AppMessage::SearchMoveSelection(total as i32));
    assert!(state.search_overlay.search_selected_index < total);
}

#[test]
fn image_lightbox_open_and_close_are_presentation_only() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-shot-1".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::OpenImageLightbox {
            path: "desk_blueprint".to_owned(),
            title: "Sample screenshot".to_owned(),
            caption: Some("Desk setup".to_owned()),
        }),
    );
    let lightbox = state.image_lightbox.clone().expect("lightbox open");
    assert_eq!(lightbox.path, "desk_blueprint");
    assert_eq!(lightbox.title, "Sample screenshot");
    assert_eq!(lightbox.caption.as_deref(), Some("Desk setup"));
    // Presentation-only: raising the viewer queues no sync change.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CloseImageLightbox),
    );
    assert!(state.image_lightbox.is_none());
    // Closing the lightbox keeps the inspector selection intact.
    assert_eq!(state.selected_capture.as_deref(), Some("cap-shot-1"));
    assert!(!state.sync_status.connected);
}

#[test]
fn close_overlay_closes_image_lightbox_before_every_other_tier() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-shot-1".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    state.sidebar_mode = SidebarMode::Overlay;
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::OpenImageLightbox {
            path: "benchmark_chart".to_owned(),
            title: "Sample screenshot".to_owned(),
            caption: None,
        }),
    );
    // Top tier: Esc closes ONLY the lightbox — modal, sidebar, and
    // inspector selection all survive.
    update(&mut state, AppMessage::CloseOverlay);
    assert!(state.image_lightbox.is_none());
    assert!(state.quick_capture_open);
    assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
    assert_eq!(state.selected_capture.as_deref(), Some("cap-shot-1"));
    // Second tier: the modal goes next.
    update(&mut state, AppMessage::CloseOverlay);
    assert!(!state.quick_capture_open);
    assert_eq!(state.sidebar_mode, SidebarMode::Overlay);
    // Third tier: the sidebar overlay collapses.
    update(&mut state, AppMessage::CloseOverlay);
    assert_eq!(state.sidebar_mode, SidebarMode::Hidden);
    // Fourth tier: the inspector is dismissed last.
    update(&mut state, AppMessage::CloseOverlay);
    assert_eq!(state.selected_capture, None);
}

#[test]
fn deselect_capture_clears_the_image_lightbox() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-shot-1".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::OpenImageLightbox {
            path: "desk_blueprint".to_owned(),
            title: "Sample screenshot".to_owned(),
            caption: Some("Desk setup".to_owned()),
        }),
    );
    assert!(state.image_lightbox.is_some());
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeselectCapture),
    );
    assert!(state.image_lightbox.is_none());
    assert_eq!(state.selected_capture, None);
}

#[test]
fn quick_capture_with_due_persists_capture_and_task() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged(
            "Due note".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureDueChanged(
            "Tomorrow 14:00".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    assert_eq!(fx.len(), 2);
    assert!(matches!(
        &fx[0],
        AppEffect::Capture(CaptureEffect::StoreSaveCapture { .. })
    ));
    assert!(
        matches!(&fx[1], AppEffect::Capture(CaptureEffect::StoreSaveTask{ task }) if task.due_label == "Tomorrow 14:00")
    );
}

#[test]
fn fts_hits_reorder_results_and_stale_seq_replies_are_dropped() {
    let mut state = boot();
    update(&mut state, AppMessage::ToggleSearch);
    update(
        &mut state,
        AppMessage::SearchQueryChanged("sample".to_owned()),
    );
    update(
        &mut state,
        AppMessage::SearchQueryChanged("sampl".to_owned()),
    );
    assert_eq!(state.search_overlay.search_seq, 2);
    // Stale seq=1 reply (and mismatched query) must be ignored.
    let _ = update_with_effects(
        &mut state,
        AppMessage::SearchResultsReady {
            seq: 1,
            query: "sample".to_owned(),
            result: Ok(Box::new(LocalSearchHits {
                capture_ids: vec!["0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned()],
                task_ids: Vec::new(),
            })),
        },
    );
    assert!(state.search_overlay.local_search_capture_ids.is_none());
    // Matching seq + query is accepted and reorders by BM25 ids.
    let _ = update_with_effects(
        &mut state,
        AppMessage::SearchResultsReady {
            seq: 2,
            query: "sampl".to_owned(),
            result: Ok(Box::new(LocalSearchHits {
                capture_ids: vec![
                    "cap-web-1".to_owned(),
                    "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
                ],
                task_ids: vec!["task-1".to_owned()],
            })),
        },
    );
    let capture_ids: Vec<&str> = search_captures(&state, "sampl")
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(
        capture_ids,
        vec!["cap-web-1", "0192f1a2-3b4c-4d5e-8f90-1234567890ab"]
    );
    let task_ids: Vec<&str> = search_tasks(&state, "sampl")
        .iter()
        .map(|t| t.id.as_str())
        .collect();
    assert_eq!(task_ids, vec!["task-1"]);
    // Unknown ids in the hit list resolve to nothing.
    let _ = update_with_effects(
        &mut state,
        AppMessage::SearchResultsReady {
            seq: 2,
            query: "sampl".to_owned(),
            result: Ok(Box::new(LocalSearchHits {
                capture_ids: vec!["cap-ghost-9".to_owned()],
                task_ids: Vec::new(),
            })),
        },
    );
    assert!(search_captures(&state, "sampl").is_empty());
    // Typing a fresh query drops the ordering back to the substring
    // filter and stays non-mutating.
    update(
        &mut state,
        AppMessage::SearchQueryChanged("sample".to_owned()),
    );
    assert!(state.search_overlay.local_search_capture_ids.is_none());
    assert!(!search_captures(&state, "sample").is_empty());
}

#[test]
fn quick_capture_sets_real_created_at_and_structured_due() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged(
            "Due both orders".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureDueChanged(
            "Tomorrow 16:00".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    let capture = state.captures.last().expect("saved capture");
    assert!(capture.created_at.is_some());
    assert_eq!(capture.created_label, "just now");
    let task = state.tasks.last().expect("linked task");
    assert_eq!(task.status, TaskStatus::Upcoming);
    assert_eq!(task.due_label, "Tomorrow 16:00");
    let due_at = task.due_at.as_deref().expect("structured due timestamp");
    assert_eq!(due_at.len(), 19, "expected YYYY-MM-DDTHH:MM:SS: {due_at}");
}

#[test]
fn past_due_opens_immediately_overdue_in_both_word_orders() {
    for input in ["Yesterday 09:00", "09:00 yesterday", "2026-01-02T08:00:00"] {
        let mut state = boot();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged(
                "Late work".to_owned(),
            )),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::QuickCaptureDueChanged(input.to_owned())),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::QuickCaptureSave),
        );
        let task = state.tasks.last().expect("linked task");
        assert_eq!(task.status, TaskStatus::Overdue, "due input: {input}");
        assert!(task.due_at.is_some(), "structured due for: {input}");
    }
}

#[test]
fn toggle_never_overwrites_due_label_and_recomputes_overdue_on_uncheck() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged(
            "Late task".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureDueChanged(
            "Yesterday 09:00".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSave),
    );
    let id = state.tasks.last().expect("linked task").id.clone();
    let label_before = state.tasks.last().unwrap().due_label.clone();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleTaskComplete(id.clone())),
    );
    let task = state.tasks.iter().find(|t| t.id == id).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(
        task.due_label, label_before,
        "completion must not rewrite the label"
    );
    // Unchecking a past-due task recomputes Overdue from due_at.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleTaskComplete(id.clone())),
    );
    let task = state.tasks.iter().find(|t| t.id == id).expect("task");
    assert_eq!(task.status, TaskStatus::Overdue);
    assert_eq!(task.due_label, label_before);
    // A task without a structured due reopens as Upcoming, label intact.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleTaskComplete("task-1".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleTaskComplete("task-1".to_owned())),
    );
    let plain = state
        .tasks
        .iter()
        .find(|t| t.id == "task-1")
        .expect("task-1");
    assert_eq!(plain.status, TaskStatus::Upcoming);
    assert_eq!(plain.due_label, "Today 17:00");
}

#[test]
fn delete_task_and_collection_are_wired_end_to_end() {
    let mut state = boot();
    state.selected_collection = Some("col-manual-1".to_owned());
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteCollection("col-manual-1".to_owned())),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::StoreDeleteCollection {
            collection_id: "col-manual-1".to_owned()
        })]
    );
    assert!(!state.collections.iter().any(|c| c.id == "col-manual-1"));
    assert!(
        state
            .captures
            .iter()
            .all(|c| !c.collection_ids.iter().any(|cid| cid == "col-manual-1")),
        "memberships must be cleaned from every capture"
    );
    assert!(state.selected_collection.is_none());
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteTask("task-2".to_owned())),
    );
    assert_eq!(
        fx,
        vec![AppEffect::Capture(CaptureEffect::StoreDeleteTask {
            task_id: "task-2".to_owned()
        })]
    );
    assert!(!state.tasks.iter().any(|t| t.id == "task-2"));
    // Unknown ids are honest no-ops.
    assert!(
        update_with_effects(
            &mut state,
            AppMessage::Capture(CaptureMessage::DeleteTask("nope".to_owned()))
        )
        .is_empty()
    );
    assert!(
        update_with_effects(
            &mut state,
            AppMessage::Capture(CaptureMessage::DeleteCollection("nope".to_owned()))
        )
        .is_empty()
    );
}

#[test]
fn smart_collections_refuse_manual_toggles_and_evaluate_rules_live() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleCollectionMembership {
            capture_id: "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            collection_id: "col-smart-1".to_owned(),
        }),
    );
    assert!(
        fx.is_empty(),
        "manual toggles on smart collections are refused"
    );
    let web_total = state
        .captures
        .iter()
        .filter(|c| c.kind == CaptureKind::Web)
        .count();
    assert!(web_total > 0);
    let smart_web = captures_in_collection(&state, "col-smart-1");
    assert_eq!(
        smart_web
            .iter()
            .filter(|c| c.kind == CaptureKind::Web)
            .count(),
        web_total,
        "the web rule must match every current web capture"
    );
    let img_total = state
        .captures
        .iter()
        .filter(|c| c.image_asset.is_some())
        .count();
    assert!(img_total > 0);
    assert_eq!(
        captures_in_collection(&state, "col-smart-2").len(),
        img_total,
        "the image rule must match every current image capture"
    );
}

#[test]
fn essential_key_tap_opens_quick_capture_with_screen_capture() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::EssentialKeyTapText),
    );
    assert!(state.quick_capture_open);
    assert!(state.quick_capture.screen_capturing);
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Capture(CaptureEffect::MediaCaptureScreen {
            seq: 1,
            ..
        })]
    ));
}

#[test]
fn essential_key_hold_starts_and_releases_hold_recording() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceStart),
    );
    assert_eq!(
        state.quick_capture.voice_mode,
        VoiceCaptureMode::HoldRecording
    );
    assert!(state.quick_capture.screen_capturing);
    assert_eq!(fx.len(), 2, "screen capture + voice start");
    assert!(matches!(
        fx[1],
        AppEffect::Capture(CaptureEffect::MediaStartVoice { .. })
    ));
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceRelease),
    );
    assert_eq!(state.quick_capture.voice_mode, VoiceCaptureMode::Idle);
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Capture(CaptureEffect::MediaStopVoice {
            discard: false
        })]
    ));
}

#[test]
fn toggle_long_voice_toggles_between_start_and_stop() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleLongVoice),
    );
    assert_eq!(
        state.quick_capture.voice_mode,
        VoiceCaptureMode::LongRecording
    );
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Capture(CaptureEffect::MediaStartVoice { .. })]
    ));
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleLongVoice),
    );
    assert_eq!(state.quick_capture.voice_mode, VoiceCaptureMode::Idle);
    assert!(matches!(
        fx.as_slice(),
        [AppEffect::Capture(CaptureEffect::MediaStopVoice {
            discard: false
        })]
    ));
}

#[test]
fn stale_media_replies_are_dropped_by_sequence_gate() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EssentialKeyTapText),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureScreenReady {
            seq: 1,
            result: Ok("/tmp/capture-1.png".to_owned()),
        }),
    );
    assert!(fx.is_empty());
    assert_eq!(
        state.quick_capture.attached_image.as_deref(),
        Some("/tmp/capture-1.png")
    );
    // A second request supersedes the first; its stale reply is ignored.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCapturePasteClipboard),
    );
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureScreenReady {
            seq: 1,
            result: Ok("/tmp/stale.png".to_owned()),
        }),
    );
    assert_eq!(
        state.quick_capture.attached_image.as_deref(),
        Some("/tmp/capture-1.png"),
        "stale media replies must never overwrite the newest attachment"
    );
}

#[test]
fn clipboard_text_pastes_into_quick_capture_body() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EssentialKeyTapText),
    );
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureClipboardReady {
            seq: 1,
            result: Ok(ClipboardAttach::Text("pasted note".to_owned())),
        }),
    );
    assert_eq!(state.quick_capture.body, "pasted note");
}

#[test]
fn quick_capture_submit_creates_processing_capture_and_ai_effect() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
            "buy coffee".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTitleChanged(
            "Coffee run".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
    );
    assert_eq!(state.captures.len(), 29);
    let saved = state.captures.last().expect("submitted capture");
    assert_eq!(saved.title, "Coffee run");
    assert_eq!(saved.ai_status, AI_STATUS_PROCESSING);
    assert_eq!(saved.audio_path, None);
    assert!(!state.quick_capture_open);
    assert_eq!(state.selected_capture.as_deref(), Some(saved.id.as_str()));
    assert!(matches!(
        fx.as_slice(),
        [
            AppEffect::Capture(CaptureEffect::StoreSaveCapture { .. }),
            AppEffect::Ai(AiEffect::AiProcessCapture { .. })
        ]
    ));
}

#[test]
fn quick_capture_submit_ignores_empty_draft() {
    let mut state = boot();
    let before = state.captures.len();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
    );
    assert_eq!(state.captures.len(), before);
    assert!(fx.is_empty());
}

#[test]
fn voice_stop_creates_voice_capture_and_queues_ai_processing() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceStart),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::VoiceRecordingStopped {
            result: Ok(Box::new(RecordedVoiceClip {
                path: "/tmp/voice-1.wav".to_owned(),
                duration_ms: 65_400,
            })),
            discard: false,
        }),
    );
    let saved = state.captures.last().expect("voice capture");
    assert_eq!(saved.kind, CaptureKind::Voice);
    assert_eq!(saved.title, VOICE_CAPTURE_TITLE);
    assert_eq!(saved.audio_duration.as_deref(), Some("01:05"));
    assert_eq!(saved.audio_path.as_deref(), Some("/tmp/voice-1.wav"));
    assert_eq!(saved.ai_status, AI_STATUS_PROCESSING);
    assert_eq!(state.quick_capture.voice_mode, VoiceCaptureMode::Idle);
    assert!(!state.quick_capture_open);
    assert!(fx.iter().any(|e| matches!(
        e,
        AppEffect::Capture(CaptureEffect::StoreSaveCapture { .. })
    )));
    assert!(
        fx.iter()
            .any(|e| matches!(e, AppEffect::Ai(AiEffect::AiProcessCapture { .. })))
    );
}

#[test]
fn discarded_voice_creates_no_capture() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceStart),
    );
    let before = state.captures.len();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::VoiceRecordingStopped {
            result: Ok(Box::new(RecordedVoiceClip {
                path: "/tmp/voice-discard.wav".to_owned(),
                duration_ms: 1_000,
            })),
            discard: true,
        }),
    );
    assert_eq!(state.captures.len(), before);
    assert!(fx.is_empty());
}

#[test]
fn failed_voice_stop_creates_no_capture() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EssentialKeyHoldVoiceStart),
    );
    let before = state.captures.len();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::VoiceRecordingStopped {
            result: Err("recorder died".to_owned()),
            discard: false,
        }),
    );
    assert_eq!(state.captures.len(), before);
    assert!(fx.is_empty());
    assert_eq!(state.quick_capture.voice_mode, VoiceCaptureMode::Idle);
}

#[test]
fn smart_collections_match_tag_hash_and_voice_rules_case_insensitively() {
    let mut state = boot();
    for (id, tags) in [
        (
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab",
            vec!["Design".to_owned()],
        ),
        ("cap-shot-1", vec!["meeting".to_owned()]),
    ] {
        if let Some(capture) = state.captures.iter_mut().find(|c| c.id == id) {
            capture.tags = tags;
        }
    }
    let mut audio = capture("cap-audio-x", "Voice memo with a recording path");
    audio.audio_path = Some("/tmp/voice-2.wav".to_owned());
    state.captures.push(audio);
    state.collections.push(Collection {
        id: "col-design".to_owned(),
        name: "Design".to_owned(),
        smart: true,
        rule: Some("tag:DESIGN".to_owned()),
        capture_ids: Vec::new(),
    });
    state.collections.push(Collection {
        id: "col-meet".to_owned(),
        name: "Meetings".to_owned(),
        smart: true,
        rule: Some("#meeting".to_owned()),
        capture_ids: Vec::new(),
    });
    state.collections.push(Collection {
        id: "col-voice".to_owned(),
        name: "Voice".to_owned(),
        smart: true,
        rule: Some("voice memos".to_owned()),
        capture_ids: Vec::new(),
    });
    let ids = |collection_id: &str| {
        captures_in_collection(&state, collection_id)
            .iter()
            .map(|c| c.id.clone())
            .collect::<Vec<_>>()
    };
    assert!(ids("col-design").contains(&"0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned()));
    assert!(ids("col-meet").contains(&"cap-shot-1".to_owned()));
    assert!(!ids("col-meet").contains(&"0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned()));
    let voice = ids("col-voice");
    assert!(voice.contains(&"cap-voice-1".to_owned()));
    assert!(voice.contains(&"cap-audio-x".to_owned()));
}

#[test]
fn search_captures_matches_tag_substrings_case_insensitively() {
    let mut state = boot();
    if let Some(note) = state
        .captures
        .iter_mut()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    {
        note.tags = vec!["gyrate".to_owned()];
    }
    let hits = search_captures(&state, "GYRAT");
    assert!(
        hits.iter()
            .any(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    );
    assert!(
        !search_captures(&state, "gyratnope")
            .iter()
            .any(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    );
}

#[test]
fn search_by_tag_opens_the_overlay_and_prefills_the_query() {
    let mut state = boot();
    let fx = update_with_effects(&mut state, AppMessage::SearchByTag("design".to_owned()));
    assert!(state.search_overlay.search_open);
    assert_eq!(state.search_overlay.search_query, "design");
    assert_eq!(state.search_overlay.search_selected_index, 0);
    assert!(matches!(&fx[0], AppEffect::StoreSearch { query, .. } if query == "design"));
    // Already open: the chip prefills without closing or toggling.
    let fx = update_with_effects(&mut state, AppMessage::SearchByTag("meeting".to_owned()));
    assert!(state.search_overlay.search_open);
    assert_eq!(state.search_overlay.search_query, "meeting");
    assert!(
        fx.iter()
            .any(|e| matches!(e, AppEffect::StoreSearch { .. }))
    );
}

#[test]
fn trash_capture_hides_capture_and_linked_task_visibility() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-shot-1".to_owned())),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::TrashCapture("cap-shot-1".to_owned())),
    );
    assert!(
        fx.contains(&AppEffect::Capture(CaptureEffect::StoreTrashCapture {
            capture_id: "cap-shot-1".to_owned()
        }))
    );
    assert_eq!(state.captures.len(), 27);
    assert_eq!(state.trashed_captures.len(), 1);
    assert_eq!(state.trashed_captures[0].id, "cap-shot-1");
    assert!(state.trashed_captures[0].deleted_at.is_some());
    assert!(state.selected_capture.is_none());
    // Linked tasks stay in state.tasks but are hidden until restore.
    assert_eq!(state.tasks.len(), 12);
    assert_eq!(visible_tasks(&state).len(), 10);
    assert!(
        tasks_for_capture(&state, "cap-shot-1")
            .iter()
            .all(|t| task_hidden_by_trash(&state, t))
    );
    // Trash keeps memberships/related edges; only visibility drops out.
    assert!(
        state
            .collections
            .iter()
            .find(|c| c.id == "col-manual-1")
            .unwrap()
            .capture_ids
            .contains(&"cap-shot-1".to_owned())
    );
    assert_eq!(captures_in_collection(&state, "col-manual-1").len(), 2);
}

#[test]
fn trash_unknown_capture_is_noop() {
    let mut state = boot();
    let before = state.clone();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::TrashCapture("nope".to_owned())),
    );
    assert_eq!(state, before);
}

#[test]
fn restore_capture_reveals_capture_and_linked_tasks_again() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::TrashCapture("cap-shot-1".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::RestoreCapture("cap-shot-1".to_owned())),
    );
    assert_eq!(state.captures.len(), 28);
    assert!(state.trashed_captures.is_empty());
    assert!(state.captures.iter().any(|c| c.id == "cap-shot-1"));
    assert!(
        state
            .captures
            .iter()
            .find(|c| c.id == "cap-shot-1")
            .unwrap()
            .deleted_at
            .is_none()
    );
    assert_eq!(visible_tasks(&state).len(), 12);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::RestoreCapture("nope".to_owned())),
    );
    assert!(fx.is_empty());
}

#[test]
fn permanently_delete_capture_purges_trashed_capture_everywhere() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::TrashCapture("cap-shot-1".to_owned())),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::RequestPermanentlyDeleteCapture(
            "cap-shot-1".to_owned(),
        )),
    );
    assert!(fx.is_empty(), "request only arms confirmation");
    assert_eq!(
        state.confirming_permanent_delete_id.as_deref(),
        Some("cap-shot-1")
    );
    assert_eq!(state.trashed_captures.len(), 1);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::CancelPermanentlyDeleteCapture),
    );
    assert!(fx.is_empty());
    assert!(state.confirming_permanent_delete_id.is_none());
    assert_eq!(state.trashed_captures.len(), 1);
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ConfirmPermanentlyDeleteCapture(
            "cap-shot-1".to_owned(),
        )),
    );
    assert!(fx.is_empty(), "confirm without request is inert");
    assert_eq!(state.trashed_captures.len(), 1);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::RequestPermanentlyDeleteCapture(
            "cap-shot-1".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::ConfirmPermanentlyDeleteCapture(
            "cap-shot-1".to_owned(),
        )),
    );
    assert!(state.trashed_captures.is_empty());
    assert!(!state.captures.iter().any(|c| c.id == "cap-shot-1"));
    assert_eq!(state.tasks.len(), 10);
    for collection in &state.collections {
        assert!(!collection.capture_ids.iter().any(|id| id == "cap-shot-1"));
    }
    assert!(
        !state
            .captures
            .iter()
            .any(|c| c.related_ids.iter().any(|r| r == "cap-shot-1"))
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::RequestPermanentlyDeleteCapture(
            "cap-shot-1".to_owned(),
        )),
    );
    assert!(fx.is_empty(), "unknown purge stays quiet");
    assert!(state.confirming_permanent_delete_id.is_none());
}

#[test]
fn empty_trash_requires_confirmation() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::RequestEmptyTrash),
    );
    assert!(
        !state.confirming_empty_trash,
        "empty Trash cannot raise the dialog"
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::TrashCapture("cap-shot-1".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::TrashCapture("cap-web-1".to_owned())),
    );
    assert_eq!(state.trashed_captures.len(), 2);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::RequestEmptyTrash),
    );
    assert!(state.confirming_empty_trash);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CancelEmptyTrash),
    );
    assert!(!state.confirming_empty_trash);
    assert_eq!(state.trashed_captures.len(), 2, "cancel keeps Trash rows");
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::RequestEmptyTrash),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ConfirmEmptyTrash),
    );
    assert!(fx.contains(&AppEffect::Capture(CaptureEffect::StoreEmptyTrash)));
    assert!(!state.confirming_empty_trash);
    assert!(state.trashed_captures.is_empty());
}

#[test]
fn inline_edit_lifecycle_updates_and_persists_title_and_body() {
    let mut state = boot();
    let original = state
        .captures
        .iter()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        .unwrap()
        .title
        .clone();
    assert!(state.selected_capture.is_none());
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::StartEditCapture(
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
        )),
    );
    assert_eq!(
        state.selected_capture.as_deref(),
        Some("0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    );
    assert_eq!(
        state.inline_edit.editing_capture_id.as_deref(),
        Some("0192f1a2-3b4c-4d5e-8f90-1234567890ab")
    );
    assert!(state.inline_edit.edit_title_draft == original);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EditTitleChanged(String::new())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EditBodyChanged("Draft only".to_owned())),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SaveCaptureEdit),
    );
    // An empty title draft keeps the stored title.
    assert!(fx.contains(&AppEffect::Capture(
        CaptureEffect::StoreUpdateCaptureContent {
            capture_id: "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            title: String::new(),
            body: "Draft only".to_owned(),
        }
    )));
    let capture = state
        .captures
        .iter()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        .unwrap();
    assert_eq!(capture.title, original);
    assert_eq!(capture.body, "Draft only");
    assert!(state.inline_edit.editing_capture_id.is_none());
    assert!(
        state.inline_edit.edit_title_draft.is_empty()
            && state.inline_edit.edit_body_draft.is_empty()
    );

    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::StartEditCapture(
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EditTitleChanged("Renamed note".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EditBodyChanged("Edited body".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::SaveCaptureEdit),
    );
    let capture = state
        .captures
        .iter()
        .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        .unwrap();
    assert_eq!(capture.title, "Renamed note");
    assert_eq!(capture.body, "Edited body");
}

#[test]
fn cancel_capture_edit_discards_drafts_and_unknown_start_is_noop() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::StartEditCapture(
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EditTitleChanged("Never saved".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CancelCaptureEdit),
    );
    assert!(state.inline_edit.editing_capture_id.is_none());
    assert!(state.inline_edit.edit_title_draft.is_empty());
    assert!(
        state
            .captures
            .iter()
            .find(|c| c.id == "0192f1a2-3b4c-4d5e-8f90-1234567890ab")
            .unwrap()
            .title
            != "Never saved"
    );
    let before = state.clone();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::StartEditCapture("nope".to_owned())),
    );
    assert_eq!(state, before);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EditTitleChanged("ignored".to_owned())),
    );
    assert_eq!(state, before);
}

#[test]
fn context_menu_lifecycle_anchors_at_cursor_and_toggles_share() {
    let mut state = boot();
    update(&mut state, AppMessage::CursorMoved { x: 120.0, y: 80.0 });
    assert_eq!(state.cursor_position, (120.0, 80.0));
    update(
        &mut state,
        AppMessage::OpenContextMenu(ContextMenuTarget::Capture(
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
        )),
    );
    let menu = state.context_menu.clone().expect("menu opened");
    assert_eq!(menu.anchor, (120.0, 80.0));
    assert!(!menu.share_expanded);
    update(&mut state, AppMessage::ToggleContextShareSubmenu);
    assert!(state.context_menu.as_ref().unwrap().share_expanded);
    update(&mut state, AppMessage::CloseContextMenu);
    assert!(state.context_menu.is_none());
    let before = state.clone();
    update(
        &mut state,
        AppMessage::OpenContextMenu(ContextMenuTarget::Collection("nope".to_owned())),
    );
    assert_eq!(state, before, "unknown collection target ignored");
    update(&mut state, AppMessage::ToggleContextShareSubmenu);
    assert_eq!(state, before, "share toggle is a no-op with no menu");
    update(
        &mut state,
        AppMessage::OpenContextMenu(ContextMenuTarget::Collection("col-manual-1".to_owned())),
    );
    assert!(state.context_menu.is_some());
    // A trashed capture can still be targeted (restore/purge menu).
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::TrashCapture("cap-shot-1".to_owned())),
    );
    update(
        &mut state,
        AppMessage::OpenContextMenu(ContextMenuTarget::Capture("cap-shot-1".to_owned())),
    );
    assert!(state.context_menu.is_some());
    // Trashing a targeted capture closes its menu.
    update(
        &mut state,
        AppMessage::OpenContextMenu(ContextMenuTarget::Capture("cap-web-1".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::TrashCapture("cap-web-1".to_owned())),
    );
    assert!(state.context_menu.is_none());
}

#[test]
fn copy_capture_and_collection_as_close_the_menu_and_report_status() {
    let mut state = boot();
    update(
        &mut state,
        AppMessage::OpenContextMenu(ContextMenuTarget::Capture(
            "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CopyCaptureAs {
            capture_id: "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            format: ShareFormat::Markdown,
        }),
    );
    assert!(state.context_menu.is_none());
    assert!(state.status.contains("Markdown"));
    update(
        &mut state,
        AppMessage::OpenContextMenu(ContextMenuTarget::Collection("col-manual-1".to_owned())),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CopyCollectionAs {
            collection_id: "col-manual-1".to_owned(),
            format: ShareFormat::Plaintext,
        }),
    );
    assert!(state.context_menu.is_none());
    assert!(state.status.contains("Plain Text"));
    let before = state.clone();
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CopyCaptureAs {
            capture_id: "nope".to_owned(),
            format: ShareFormat::Plaintext,
        }),
    );
    assert_eq!(state, before, "unknown copy target is a noop");
}

fn share_capture() -> Capture {
    Capture {
        id: "cap-share".to_owned(),
        kind: CaptureKind::Web,
        title: "Launch checklist".to_owned(),
        summary: "Ship checklist".to_owned(),
        body: "Step 1\nStep 2".to_owned(),
        audio_duration: None,
        image_caption: None,
        image_asset: None,
        audio_path: None,
        transcript: None,
        ai_status: crate::services::DEFAULT_AI_STATUS.to_owned(),
        ai_discarded_image: false,
        tags: vec!["launch".to_owned(), "ghoul".to_owned()],
        links: vec![ExtractedLink {
            url: "https://example.com/x".to_owned(),
            title: "Doc".to_owned(),
            domain: "example.com".to_owned(),
        }],
        collection_ids: Vec::new(),
        related_ids: Vec::new(),
        created_label: "2 hours ago".to_owned(),
        created_at: None,
        deleted_at: None,
    }
}

#[test]
fn share_formatters_render_plaintext_and_markdown_for_captures() {
    let capture = share_capture();
    let plaintext = format_capture_share_text(&capture, ShareFormat::Plaintext);
    assert!(plaintext.starts_with("Launch checklist\nweb · 2 hours ago\n\nStep 1\nStep 2"));
    assert!(plaintext.contains("\n\nTags: launch, ghoul"));
    assert!(plaintext.contains("- https://example.com/x (Doc)"));
    let markdown = format_capture_share_text(&capture, ShareFormat::Markdown);
    assert!(markdown.starts_with("# Launch checklist\n\n*web · 2 hours ago*\n\nStep 1\nStep 2"));
    assert!(markdown.contains("**Tags**: `launch`, `ghoul`"));
    assert!(markdown.contains("- [Doc](https://example.com/x)"));

    // Empty body falls back to the summary; missing tags/links stay out.
    let bare = Capture {
        body: String::new(),
        tags: Vec::new(),
        links: Vec::new(),
        ..share_capture()
    };
    let plain_bare = format_capture_share_text(&bare, ShareFormat::Plaintext);
    assert!(plain_bare.contains("Ship checklist"));
    assert!(!plain_bare.contains("Tags:"));
    assert!(!plain_bare.contains("Links:"));
    assert!(!format_capture_share_text(&bare, ShareFormat::Markdown).contains("**Tags**"));
}

#[test]
fn share_formatters_render_plaintext_and_markdown_for_collections() {
    let collection = Collection {
        id: "col-share".to_owned(),
        name: "Ghoul plans".to_owned(),
        smart: false,
        rule: None,
        capture_ids: vec!["cap-share".to_owned()],
    };
    let members = vec![share_capture()];
    let plaintext = format_collection_share_text(&collection, &members, ShareFormat::Plaintext);
    assert!(plaintext.starts_with("Ghoul plans\n1 captures\n"));
    assert!(plaintext.contains("- Launch checklist (web): Ship checklist"));
    let markdown = format_collection_share_text(&collection, &members, ShareFormat::Markdown);
    assert!(markdown.starts_with("# Ghoul plans\n\n1 captures\n"));
    assert!(markdown.contains("- **Launch checklist** — web · Ship checklist"));
    let empty = format_collection_share_text(&collection, &[], ShareFormat::Markdown);
    assert!(empty.contains("0 captures"));
    assert!(!empty.contains("- **"));
}

#[test]
fn trash_days_remaining_counts_down_the_30_day_window() {
    let now = parse_local_iso("2026-12-09T10:00:00").expect("parse now");
    assert_eq!(
        trash_days_remaining(Some("2026-12-01T10:00:00"), now),
        Some(22)
    );
    assert_eq!(
        trash_days_remaining(Some("2026-12-09T16:00:00"), now),
        Some(30)
    );
    assert_eq!(
        trash_days_remaining(Some("2026-11-08T10:00:00"), now),
        Some(0)
    );
    assert_eq!(trash_days_remaining(None, now), None);
    assert_eq!(trash_days_remaining(Some("garbage"), now), None);
}

// ---- ADR-0011 Slice 3: Tape inspector speaker chips ----

fn tape_test_segments() -> Vec<TapeSegmentData> {
    vec![
        TapeSegmentData {
            seq: 0,
            start_ms: 0,
            end_ms: 5_000,
            cluster_id: 1,
            speaker_profile_id: None,
            speaker_label: "Speaker 1".to_owned(),
            text: "Kickoff notes.".to_owned(),
        },
        TapeSegmentData {
            seq: 1,
            start_ms: 35_000,
            end_ms: 40_000,
            cluster_id: 2,
            speaker_profile_id: None,
            speaker_label: "Speaker 2".to_owned(),
            text: "Budget update.".to_owned(),
        },
    ]
}

#[test]
fn tape_selection_lazy_loads_segments_and_chip_actions_flow() {
    let mut state = boot();
    let capture_id = "cap-voice-1".to_owned();
    {
        let capture = state
            .captures
            .iter_mut()
            .find(|c| c.id == capture_id)
            .expect("boot has cap-voice-1");
        capture.kind = CaptureKind::Voice;
        capture.tags = vec!["tape".to_owned()];
        capture.audio_path = Some("/tmp/tape.wav".to_owned());
    }

    // Selecting a tape with no loaded segments lazy-loads them.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture(capture_id.clone())),
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::StoreLoadTapeSegments { capture_id: id } if *id == capture_id
    )));
    update(
        &mut state,
        AppMessage::StoreTapeSegmentsLoaded {
            capture_id: capture_id.clone(),
            result: Ok(tape_test_segments()),
        },
    );
    assert_eq!(state.tape_segments.get(&capture_id).map(Vec::len), Some(2));

    // Tapping a chip seeds the rename draft from the cluster's label.
    update(
        &mut state,
        AppMessage::SelectSpeakerChip {
            capture_id: capture_id.clone(),
            cluster_id: 1,
        },
    );
    assert_eq!(state.speaker_rename_draft, "Speaker 1");
    assert_eq!(state.speaker_chip, Some((capture_id.clone(), 1)));

    // A blank rename is rejected honestly; a real one emits the store write.
    state.speaker_rename_draft = "   ".to_owned();
    let fx = update_with_effects(&mut state, AppMessage::CommitSpeakerRename);
    assert!(fx.is_empty());
    assert_eq!(
        state.speaker_action_error.as_deref(),
        Some("Enter a speaker name.")
    );
    state.speaker_rename_draft = "Alicia".to_owned();
    let fx = update_with_effects(&mut state, AppMessage::CommitSpeakerRename);
    assert!(state.speaker_action_busy);
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::StoreRenameTapeSpeaker { label, .. } if label == "Alicia"
    )));

    // The landed write updates transcript + segments and closes the panel.
    update(
        &mut state,
        AppMessage::TapeSpeakerUpdated(Ok(TapeSpeakerUpdatedData {
            capture_id: capture_id.clone(),
            transcript: "[00:00] Alicia: Kickoff notes.\n[00:35] Speaker 2: Budget update."
                .to_owned(),
            segments: vec![
                TapeSegmentData {
                    seq: 0,
                    start_ms: 0,
                    end_ms: 5_000,
                    cluster_id: 1,
                    speaker_profile_id: None,
                    speaker_label: "Alicia".to_owned(),
                    text: "Kickoff notes.".to_owned(),
                },
                TapeSegmentData {
                    seq: 1,
                    start_ms: 35_000,
                    end_ms: 40_000,
                    cluster_id: 2,
                    speaker_profile_id: None,
                    speaker_label: "Speaker 2".to_owned(),
                    text: "Budget update.".to_owned(),
                },
            ],
        })),
    );
    assert!(!state.speaker_action_busy);
    assert!(state.speaker_chip.is_none());
    assert_eq!(
        state
            .captures
            .iter()
            .find(|c| c.id == capture_id)
            .and_then(|c| c.transcript.as_deref()),
        Some("[00:00] Alicia: Kickoff notes.\n[00:35] Speaker 2: Budget update.")
    );

    // Merge: the open chip folds into the tapped target cluster.
    update(
        &mut state,
        AppMessage::SelectSpeakerChip {
            capture_id: capture_id.clone(),
            cluster_id: 1,
        },
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::MergeTapeSpeakerInto {
            capture_id: capture_id.clone(),
            target_cluster_id: 2,
        },
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::StoreMergeTapeSpeakers {
            source_cluster_id: 1,
            target_cluster_id: 2,
            ..
        }
    )));
    update(
        &mut state,
        AppMessage::TapeSpeakerUpdated(Err("Merge failed. Try again.".to_owned())),
    );
    assert!(!state.speaker_action_busy);
    assert_eq!(
        state.speaker_action_error.as_deref(),
        Some("Merge failed. Try again.")
    );

    // Remember this voice: honors unsaved draft rename + linked profile id,
    // arms the pending link with the chosen label, and chains the link write.
    state.speaker_action_error = None;
    state
        .tape_segments
        .get_mut(&capture_id)
        .expect("segments present")
        .iter_mut()
        .filter(|s| s.cluster_id == 1)
        .for_each(|s| s.speaker_profile_id = Some("sp-existing".to_owned()));
    update(
        &mut state,
        AppMessage::SelectSpeakerChip {
            capture_id: capture_id.clone(),
            cluster_id: 1,
        },
    );
    update(
        &mut state,
        AppMessage::SpeakerRenameDraftChanged("Norman".to_owned()),
    );
    let fx = update_with_effects(&mut state, AppMessage::RememberTapeSpeakerVoice);
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Ai(AiEffect::AiRememberTapeSpeaker {
            cluster_id: 1,
            label,
            existing_profile_id: Some(profile_id),
            ..
        }) if label == "Norman" && profile_id == "sp-existing"
    )));
    assert_eq!(
        state.pending_tape_link,
        Some((capture_id.clone(), 1, "Norman".to_owned()))
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::TapeVoiceRemembered(Ok(TapeVoiceSample {
            capture_id: capture_id.clone(),
            cluster_id: 1,
            label: "Norman".to_owned(),
            existing_profile_id: Some("sp-existing".to_owned()),
            embedding_bytes: vec![3u8; 1024],
        })),
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::StoreRememberTapeSpeaker {
            existing_profile_id: Some(profile_id),
            display_name,
            is_self: false,
            ..
        } if profile_id == "sp-existing" && display_name == "Norman"
    )));
    let fx = update_with_effects(
        &mut state,
        AppMessage::SpeakerProfileRemembered(Ok("sp-existing".to_owned())),
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::StoreLinkTapeSpeakerProfile {
            profile_id,
            label,
            ..
        } if profile_id == "sp-existing" && label == "Norman"
    )));
    assert!(state.pending_tape_link.is_none());
    // The link write lands: busy clears and the panel closes.
    update(
        &mut state,
        AppMessage::TapeSpeakerUpdated(Ok(TapeSpeakerUpdatedData {
            capture_id: capture_id.clone(),
            transcript: "[00:00] Alicia: Kickoff notes.\n[00:35] Speaker 2: Budget update."
                .to_owned(),
            segments: tape_test_segments(),
        })),
    );

    // A tape without local audio cannot "Remember this voice".
    state
        .captures
        .iter_mut()
        .find(|c| c.id == capture_id)
        .expect("boot has cap-voice-1")
        .audio_path = None;
    update(
        &mut state,
        AppMessage::SelectSpeakerChip {
            capture_id: capture_id.clone(),
            cluster_id: 1,
        },
    );
    let fx = update_with_effects(&mut state, AppMessage::RememberTapeSpeakerVoice);
    assert!(fx.is_empty());
    assert_eq!(
        state.speaker_action_error.as_deref(),
        Some("This tape has no local audio to learn from.")
    );
}

// ---- ADR-0012 Slice 1: SelectCaptureAt citation seek ----

#[test]
fn select_capture_at_selects_seeks_and_lazy_loads_tape_segments() {
    let mut state = boot();
    let capture_id = "cap-voice-1".to_owned();
    {
        let capture = state
            .captures
            .iter_mut()
            .find(|c| c.id == capture_id)
            .expect("boot has cap-voice-1");
        capture.kind = CaptureKind::Voice;
        capture.tags = vec!["tape".to_owned()];
        capture.audio_path = Some("/tmp/tape.wav".to_owned());
    }

    // Citation tap: select + lazy-load segments + marker-open at seek_ms.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCaptureAt {
            id: capture_id.clone(),
            seek_ms: 65_000,
            auto_play: true,
        }),
    );
    assert_eq!(state.selected_capture.as_deref(), Some(capture_id.as_str()));
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::StoreLoadTapeSegments { capture_id: id } if *id == capture_id
    )));
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Capture(CaptureEffect::MediaAudioPlayAt {
            path,
            start_position_ms,
            auto_play: true
        }) if path == "/tmp/tape.wav" && *start_position_ms == 65_000
    )));
    assert_eq!(
        state.audio_playback.capture_id.as_deref(),
        Some(capture_id.as_str())
    );
    assert_eq!(state.audio_playback.position_ms, 65_000);
    assert!(state.audio_playback.is_playing());

    // Segments arrive through the usual lazy-load reply.
    update(
        &mut state,
        AppMessage::StoreTapeSegmentsLoaded {
            capture_id: capture_id.clone(),
            result: Ok(tape_test_segments()),
        },
    );
    assert_eq!(state.tape_segments.get(&capture_id).map(Vec::len), Some(2));

    // Second citation tap on the loaded player: seek in place, never reload.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCaptureAt {
            id: capture_id.clone(),
            seek_ms: 5_000,
            auto_play: false,
        }),
    );
    assert!(
        !fx.iter().any(|effect| matches!(
            effect,
            AppEffect::Capture(CaptureEffect::MediaAudioPlayAt { .. })
        )),
        "loaded player must seek in place, never reload"
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Capture(CaptureEffect::MediaAudioSeekMs { position_ms })
            if *position_ms == 5_000
    )));
    assert_eq!(state.audio_playback.position_ms, 5_000);
    assert!(
        !fx.iter()
            .any(|effect| matches!(effect, AppEffect::Capture(CaptureEffect::MediaAudioResume))),
        "seek-only citation taps never resume playback"
    );

    // Unknown ids are honest no-ops.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCaptureAt {
            id: "nope".to_owned(),
            seek_ms: 1_000,
            auto_play: false,
        }),
    );
    assert!(fx.is_empty());
    assert_eq!(state.selected_capture.as_deref(), Some(capture_id.as_str()));
    assert_eq!(state.audio_playback.position_ms, 5_000);
}

#[test]
fn select_capture_at_stops_another_capture_player_before_seeking() {
    let mut state = boot();
    let tape_id = "cap-voice-1".to_owned();
    let memo_id = "cap-note-2".to_owned();
    {
        let tape = state
            .captures
            .iter_mut()
            .find(|c| c.id == tape_id)
            .expect("boot has cap-voice-1");
        tape.kind = CaptureKind::Voice;
        tape.tags = vec!["tape".to_owned()];
        tape.audio_path = Some("/tmp/tape.wav".to_owned());
        let memo = state
            .captures
            .iter_mut()
            .find(|c| c.id == memo_id)
            .expect("boot has cap-note-2");
        memo.audio_path = Some("/tmp/memo.wav".to_owned());
    }

    // Load the other memo's player first.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioTogglePlay {
            capture_id: memo_id.clone(),
            path: "/tmp/memo.wav".to_owned(),
        }),
    );
    assert_eq!(
        state.audio_playback.capture_id.as_deref(),
        Some(memo_id.as_str())
    );

    // Citation tap on the tape: the other player stops, then marker-open.
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCaptureAt {
            id: tape_id.clone(),
            seek_ms: 30_000,
            auto_play: true,
        }),
    );
    assert!(
        fx.iter()
            .any(|effect| matches!(effect, AppEffect::Capture(CaptureEffect::MediaAudioStop))),
        "the other capture's player stops first"
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Capture(CaptureEffect::MediaAudioPlayAt { start_position_ms, .. })
            if *start_position_ms == 30_000
    )));
    assert_eq!(state.selected_capture.as_deref(), Some(tape_id.as_str()));
    assert_eq!(
        state.audio_playback.capture_id.as_deref(),
        Some(tape_id.as_str())
    );
    assert_eq!(state.audio_playback.position_ms, 30_000);
}

#[test]
fn select_capture_at_without_memo_just_selects() {
    let mut state = boot();
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCaptureAt {
            id: "cap-note-3".to_owned(),
            seek_ms: 12_000,
            auto_play: false,
        }),
    );
    assert_eq!(state.selected_capture.as_deref(), Some("cap-note-3"));
    assert!(
        !fx.iter().any(|effect| matches!(
            effect,
            AppEffect::Capture(CaptureEffect::MediaAudioPlayAt { .. })
                | AppEffect::Capture(CaptureEffect::MediaAudioSeekMs { .. })
        )),
        "no memo means no seek effect"
    );
}

fn make_tape_with_memo(state: &mut AppState, path: &str) -> String {
    let tape_id = "cap-voice-1".to_owned();
    let capture = state
        .captures
        .iter_mut()
        .find(|c| c.id == tape_id)
        .expect("boot has cap-voice-1");
    capture.kind = CaptureKind::Voice;
    capture.tags = vec!["tape".to_owned()];
    capture.audio_path = Some(path.to_owned());
    tape_id
}

#[test]
fn select_capture_at_clamps_and_resumes_when_paused() {
    let mut state = boot();
    let tape_id = make_tape_with_memo(&mut state, "/tmp/clamp-tape.wav");
    state.audio_playback.capture_id = Some(tape_id.clone());
    state.audio_playback.path = Some("/tmp/clamp-tape.wav".to_owned());
    state.audio_playback.duration_ms = 45_000;
    state.audio_playback.position_ms = 10_000;
    state.audio_playback.playing = false;

    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCaptureAt {
            id: tape_id,
            seek_ms: 99_000,
            auto_play: true,
        }),
    );
    assert_eq!(state.audio_playback.position_ms, 45_000);
    assert!(state.audio_playback.playing);
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Capture(CaptureEffect::MediaAudioSeekMs {
            position_ms: 45_000
        })
    )));
    assert!(
        fx.iter()
            .any(|effect| matches!(effect, AppEffect::Capture(CaptureEffect::MediaAudioResume)))
    );
}

#[test]
fn select_capture_at_seek_only_keeps_the_paused_player_paused() {
    let mut state = boot();
    let tape_id = make_tape_with_memo(&mut state, "/tmp/seek-only-tape.wav");
    state.audio_playback.capture_id = Some(tape_id.clone());
    state.audio_playback.path = Some("/tmp/seek-only-tape.wav".to_owned());
    state.audio_playback.duration_ms = 45_000;
    state.audio_playback.position_ms = 10_000;
    state.audio_playback.playing = false;

    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCaptureAt {
            id: tape_id,
            seek_ms: 30_000,
            auto_play: false,
        }),
    );
    assert_eq!(state.audio_playback.position_ms, 30_000);
    assert!(!state.audio_playback.playing);
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Capture(CaptureEffect::MediaAudioSeekMs {
            position_ms: 30_000
        })
    )));
    assert!(
        !fx.iter()
            .any(|effect| matches!(effect, AppEffect::Capture(CaptureEffect::MediaAudioResume))),
        "seek-only never resumes"
    );
}

#[test]
fn tape_ask_lifecycle_citations_cancel_clear_and_reset() {
    let mut state = boot();
    let tape_id = make_tape_with_memo(&mut state, "/tmp/ask-tape.wav");
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture(tape_id.clone())),
    );
    assert_eq!(state.inspector_tab, InspectorTab::Overview);
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectInspectorTab(InspectorTab::Ask)),
    );
    assert_eq!(state.inspector_tab, InspectorTab::Ask);

    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::TapeAskDraftChanged(
            "What did we decide?".to_owned(),
        )),
    );
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SubmitTapeAsk),
    );
    assert!(state.tape_ask.busy);
    let seq = state.tape_ask.seq;
    assert!(fx.iter().any(|effect| matches!(
        effect,
        AppEffect::Ai(AiEffect::AiAskTape { capture_id, seq: s, .. })
            if *capture_id == tape_id && *s == seq
    )));

    // Stale seq is discarded.
    update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::TapeAskFinished {
            capture_id: tape_id.clone(),
            seq: seq.wrapping_sub(1),
            result: Ok("Stale [00:10]".to_owned()),
        }),
    );
    assert!(state.tape_ask.busy);
    assert!(state.tape_ask.answer.is_none());

    // Matching seq lands answer + parsed citations.
    update_with_effects(
        &mut state,
        AppMessage::Ai(AiMessage::TapeAskFinished {
            capture_id: tape_id.clone(),
            seq,
            result: Ok("Launch approved at [00:29].".to_owned()),
        }),
    );
    assert!(!state.tape_ask.busy);
    assert_eq!(state.tape_ask.cited_timestamps_ms, vec![29_000]);
    assert_eq!(state.tape_ask.turns.len(), 1);

    // Cancel while busy emits AiCancelTapeAsk.
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::TapeAskDraftChanged("Follow up?".to_owned())),
    );
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SubmitTapeAsk),
    );
    let cancel_fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::CancelTapeAsk),
    );
    assert!(!state.tape_ask.busy);
    assert!(
        cancel_fx
            .iter()
            .any(|effect| matches!(effect, AppEffect::Ai(AiEffect::AiCancelTapeAsk)))
    );

    // Clear resets answer and turns while keeping the Ask tab active.
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::ClearTapeAsk),
    );
    assert_eq!(state.inspector_tab, InspectorTab::Ask);
    assert!(state.tape_ask.answer.is_none());
    assert!(state.tape_ask.turns.is_empty());

    // DeselectCapture resets the inspector tab and bumps seq.
    let seq_before = state.tape_ask.seq;
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeselectCapture),
    );
    assert_eq!(state.inspector_tab, InspectorTab::Overview);
    assert_eq!(state.tape_ask.seq, seq_before.wrapping_add(1));
}

#[test]
fn reset_inspector_disclosure_cancels_busy_tape_ask() {
    let mut state = boot();
    let tape_id = make_tape_with_memo(&mut state, "/tmp/cancel-tape.wav");
    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture(tape_id.clone())),
    );
    state.tape_ask.busy = true;
    let fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeselectCapture),
    );
    assert!(!state.tape_ask.busy);
    assert!(
        fx.iter()
            .any(|effect| matches!(effect, AppEffect::Ai(AiEffect::AiCancelTapeAsk)))
    );

    update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture(tape_id)),
    );
    state.tape_ask.busy = true;
    let switch_fx = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::SelectCapture("cap-note-3".to_owned())),
    );
    assert!(!state.tape_ask.busy);
    assert!(
        switch_fx
            .iter()
            .any(|effect| matches!(effect, AppEffect::Ai(AiEffect::AiCancelTapeAsk)))
    );
}

#[test]
fn audio_seek_relative_ms_clamps_to_duration_bounds() {
    let mut state = boot();
    let tape_id = make_tape_with_memo(&mut state, "/tmp/rel-seek.wav");
    state.audio_playback.capture_id = Some(tape_id);
    state.audio_playback.path = Some("/tmp/rel-seek.wav".to_owned());
    state.audio_playback.duration_ms = 25_000;
    state.audio_playback.position_ms = 12_000;
    state.audio_playback.playing = true;

    let fwd = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioSeekRelativeMs { delta_ms: 20_000 }),
    );
    assert_eq!(state.audio_playback.position_ms, 25_000);
    assert!(fwd.iter().any(|effect| matches!(
        effect,
        AppEffect::Capture(CaptureEffect::MediaAudioSeekMs {
            position_ms: 25_000
        })
    )));

    let back = update_with_effects(
        &mut state,
        AppMessage::Capture(CaptureMessage::AudioSeekRelativeMs { delta_ms: -40_000 }),
    );
    assert_eq!(state.audio_playback.position_ms, 0);
    assert!(back.iter().any(|effect| matches!(
        effect,
        AppEffect::Capture(CaptureEffect::MediaAudioSeekMs { position_ms: 0 })
    )));
}
