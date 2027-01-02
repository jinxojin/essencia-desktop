//! Layer 1 — capture, task, collection, trash, edit, clipboard, media, and audio messages.

use super::super::*;

fn enqueue_capture_process(
    state: &mut AppState,
    effects: &mut Vec<AppEffect>,
    id: String,
    options: ProcessCaptureOverride,
) {
    let Some(capture) = state.captures.iter_mut().find(|c| c.id == id) else {
        return;
    };
    // Never reprocess a trashed capture or double-start an active job.
    if capture.deleted_at.is_some() || capture.ai_status == AI_STATUS_PROCESSING {
        return;
    }
    state
        .prior_ai_status
        .insert(id.clone(), capture.ai_status.clone());
    state.inspector_process_menu.open = false;
    // Tape captures keep the Map-Reduce contract: the bare `[MM:SS]`
    // body markers ARE the user text (the title is never stacked on
    // top), the tape tag forces the chunked pipeline, and a stored
    // transcript is reused unless `retranscribe_audio` opts into
    // re-running Whisper.
    let is_meeting = capture
        .tags
        .iter()
        .any(|tag| crate::services::ai_tape::is_tape_tag(tag));
    let title = capture.title.trim().to_owned();
    let body = capture.body.trim().to_owned();
    let text = if is_meeting {
        body
    } else {
        // Mirror the Quick Capture submit text rule: title + body
        // stacked when both exist, whichever exists otherwise.
        match (title.is_empty(), body.is_empty()) {
            (false, false) => format!("{title}\n{body}"),
            (false, true) => title,
            (true, false) => body,
            (true, true) => String::new(),
        }
    };
    let existing_transcript = if options.retranscribe_audio {
        state.retranscribe_capture_ids.insert(id.clone());
        None
    } else {
        state.retranscribe_capture_ids.remove(&id);
        capture.transcript.clone()
    };
    let image_path = capture.image_asset.clone();
    let audio_path = capture.audio_path.clone();
    let config = state.managed_ai.ai_config.clone();
    let mut managed = state.managed_ai.config.clone();
    if let Some(mode) = options.engine_mode {
        managed.mode = mode;
    }
    let tape_kind_default = options
        .tape_kind_override
        .unwrap_or(state.tape_kind_default);
    // A fresh run supersedes any earlier stop for the same capture.
    state.ai_cancelled_jobs.remove(&id);
    capture.ai_status = AI_STATUS_PROCESSING.to_owned();
    effects.push(AppEffect::Capture(CaptureEffect::StoreSaveCapture {
        capture: Box::new(capture.clone()),
    }));
    effects.push(AppEffect::Ai(AiEffect::AiProcessCapture {
        capture_id: id.clone(),
        text,
        image_path,
        audio_path,
        config: Box::new(config),
        managed: Box::new(managed),
        is_meeting,
        existing_transcript,
        tape_kind_default,
        tape_diarization_enabled: state.tape_diarization_enabled,
    }));
    debug!(capture_id = %id, "capture re-queued for local AI processing");
}

pub(super) fn update(state: &mut AppState, message: CaptureMessage) -> Vec<AppEffect> {
    let mut effects = Vec::new();
    match message {
        CaptureMessage::QuickCaptureTitleChanged(title) => {
            state.quick_capture.title = title;
            state.quick_capture_field = QuickCaptureField::Title;
        }
        CaptureMessage::QuickCaptureBodyChanged(body) => {
            state.quick_capture.body = body;
            state.quick_capture_field = QuickCaptureField::Details;
        }
        CaptureMessage::QuickCaptureDueChanged(due) => {
            state.quick_capture.due_label = due;
            state.quick_capture_field = QuickCaptureField::Due;
        }
        CaptureMessage::QuickCaptureCycleField { reverse } => {
            // Tab focus cycling inside the Quick Capture modal is pure
            // presentation state: it never mutates workspace data.
            if !state.quick_capture_open {
                return effects;
            }
            state.quick_capture_field = match (state.quick_capture_field, reverse) {
                (QuickCaptureField::Title, false) | (QuickCaptureField::Due, true) => {
                    QuickCaptureField::Details
                }
                (QuickCaptureField::Details, false) | (QuickCaptureField::Title, true) => {
                    QuickCaptureField::Due
                }
                (QuickCaptureField::Details, true) | (QuickCaptureField::Due, false) => {
                    QuickCaptureField::Title
                }
            };
            debug!(
                field = ?state.quick_capture_field,
                "quick capture tab focus cycled"
            );
        }
        CaptureMessage::QuickCaptureSave => {
            let title = state.quick_capture.title.trim().to_owned();
            let body = state.quick_capture.body.trim().to_owned();
            let due = state.quick_capture.due_label.trim().to_owned();
            if title.is_empty() && body.is_empty() {
                return effects;
            }
            let id = new_local_id();
            let now = now_local();
            let created_at = Some(format_local_iso(now));
            let created_label = format_created_label(now, now);
            let final_title = if title.is_empty() {
                if state.store_backed {
                    UNTITLED_NOTE_TITLE.to_owned()
                } else {
                    QUICK_CAPTURE_TITLE.to_owned()
                }
            } else {
                title
            };
            let summary = if body.is_empty() {
                final_title.clone()
            } else {
                body.chars().take(60).collect()
            };
            let capture = Capture {
                id: id.clone(),
                kind: CaptureKind::Note,
                title: final_title.clone(),
                summary,
                body,
                audio_duration: None,
                image_caption: None,
                image_asset: None,
                audio_path: None,
                transcript: None,
                ai_status: crate::services::DEFAULT_AI_STATUS.to_owned(),
                ai_discarded_image: false,
                tags: Vec::new(),
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label,
                created_at,
                deleted_at: None,
            };
            state.captures.push(capture.clone());
            effects.push(AppEffect::Capture(CaptureEffect::StoreSaveCapture {
                capture: Box::new(capture),
            }));
            if !due.is_empty() {
                let task_id = new_local_id();
                // Parse the natural due input (both word orders) against the
                // local clock; a due that already lies in the past opens as
                // Overdue immediately instead of pretending to be upcoming.
                let parsed_due = parse_due_input(&due, now);
                let (status, due_label, due_at) = match parsed_due {
                    Some(due_at) => (
                        if due_at < now {
                            TaskStatus::Overdue
                        } else {
                            TaskStatus::Upcoming
                        },
                        format_relative_label(due_at, now),
                        Some(format_local_iso(due_at)),
                    ),
                    None => (TaskStatus::Upcoming, due.clone(), None),
                };
                let task = SpaceTask {
                    id: task_id,
                    title: final_title,
                    due_label,
                    status,
                    capture_id: Some(id.clone()),
                    priority: None,
                    updated_at: None,
                    due_at,
                };
                // Appending mirrors the store's rowid order so the optimistic
                // in-memory ordering matches the SQLite reload ordering.
                state.tasks.push(task.clone());
                effects.push(AppEffect::Capture(CaptureEffect::StoreSaveTask {
                    task: Box::new(task),
                }));
            }
            state.quick_capture = QuickCaptureDraft::default();
            state.quick_capture_field = QuickCaptureField::Title;
            state.quick_capture_open = false;
            state.selected_capture = Some(id.clone());
            super::reset_inspector_disclosure(state, &mut effects);
            debug!("quick capture saved");
        }
        CaptureMessage::CaptureClipboard => {
            let Some(preview) = state.clipboard_preview.take() else {
                return effects;
            };
            state.clipboard_handled_text = Some(
                preview
                    .fingerprint
                    .clone()
                    .unwrap_or_else(|| preview.text.clone()),
            );
            if preview.kind == ClipboardPreviewKind::Image {
                effects.push(AppEffect::Capture(CaptureEffect::CaptureClipboardImage));
                debug!("clipboard image capture requested");
                return effects;
            }
            let now = now_local();
            let id = new_local_id();
            let capture = Capture {
                id: id.clone(),
                kind: CaptureKind::Note,
                title: if state.store_backed {
                    CLIPBOARD_NOTE_TITLE.to_owned()
                } else {
                    CLIPBOARD_CAPTURE_TITLE.to_owned()
                },
                summary: preview.text.chars().take(60).collect(),
                body: preview.text,
                audio_duration: None,
                image_caption: None,
                image_asset: None,
                audio_path: None,
                transcript: None,
                ai_status: crate::services::DEFAULT_AI_STATUS.to_owned(),
                ai_discarded_image: false,
                tags: Vec::new(),
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: format_created_label(now, now),
                created_at: Some(format_local_iso(now)),
                deleted_at: None,
            };
            state.captures.push(capture.clone());
            effects.push(AppEffect::Capture(CaptureEffect::StoreSaveCapture {
                capture: Box::new(capture),
            }));
            debug!("clipboard captured");
        }
        CaptureMessage::SelectCapture(id) => {
            if state.captures.iter().any(|c| c.id == id) {
                if state.selected_capture.as_deref() != Some(id.as_str()) {
                    super::push_nav_history(state);
                }
                // Switching to another capture always stops the inline
                // voice memo player: the inspector belongs to one capture.
                if state.audio_playback.is_active()
                    && state.audio_playback.capture_id.as_deref() != Some(id.as_str())
                {
                    state.audio_playback.clear();
                    effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
                }
                state.selected_capture = Some(id.clone());
                super::reset_inspector_disclosure(state, &mut effects);
                // Lazy-load attributed segments for tape captures so the
                // inspector's speaker chip strip works from real data
                // (ADR-0011 Slice 3); a loaded strip is never re-fetched.
                if let Some(capture) = state.captures.iter().find(|c| c.id == id)
                    && super::is_tape_capture(capture)
                    && !state.tape_segments.contains_key(&capture.id)
                {
                    effects.push(AppEffect::StoreLoadTapeSegments {
                        capture_id: capture.id.clone(),
                    });
                }
                debug!("capture selected for inspector");
            }
        }
        CaptureMessage::SelectCaptureAt {
            id,
            seek_ms,
            auto_play,
        } => {
            if !state.captures.iter().any(|c| c.id == id) {
                return effects;
            }
            if state.selected_capture.as_deref() != Some(id.as_str()) {
                super::push_nav_history(state);
            }
            // Same player hygiene as SelectCapture: switching to another
            // capture stops the inline memo player first — the citation
            // seek below then owns the player slot.
            if state.audio_playback.is_active()
                && state.audio_playback.capture_id.as_deref() != Some(id.as_str())
            {
                state.audio_playback.clear();
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
            }
            state.selected_capture = Some(id.clone());
            super::reset_inspector_disclosure(state, &mut effects);
            // Lazy-load attributed segments for tape captures (same gate
            // as SelectCapture): the Ask grounding needs the real turns.
            if let Some(capture) = state.captures.iter().find(|c| c.id == id)
                && super::is_tape_capture(capture)
                && !state.tape_segments.contains_key(&capture.id)
            {
                effects.push(AppEffect::StoreLoadTapeSegments {
                    capture_id: capture.id.clone(),
                });
            }
            // Land the seek without racing audio startup: a player already
            // loaded for THIS capture seeks in place; otherwise the memo
            // opens through the marker path (`open_voice_player_at` seeds
            // the cursor at open). Captures without a memo just select.
            // `auto_play = false` is seek-only: a loaded player keeps its
            // play state and an unloaded memo opens paused at the seek.
            if let Some(path) = state
                .captures
                .iter()
                .find(|capture| capture.id == id)
                .and_then(|capture| capture.audio_path.clone())
            {
                if state.audio_playback.capture_id.as_deref() == Some(id.as_str())
                    && state.audio_playback.is_active()
                {
                    let clamped = if state.audio_playback.duration_ms > 0 {
                        seek_ms.min(state.audio_playback.duration_ms)
                    } else {
                        seek_ms
                    };
                    let was_paused = !state.audio_playback.playing;
                    state.audio_playback.position_ms = clamped;
                    if auto_play {
                        state.audio_playback.playing = true;
                        effects.push(AppEffect::Capture(CaptureEffect::MediaAudioSeekMs {
                            position_ms: clamped,
                        }));
                        if was_paused {
                            effects.push(AppEffect::Capture(CaptureEffect::MediaAudioResume));
                        }
                    } else {
                        effects.push(AppEffect::Capture(CaptureEffect::MediaAudioSeekMs {
                            position_ms: clamped,
                        }));
                    }
                    debug!(
                        seek_ms = clamped,
                        auto_play, "citation seek on loaded tape player"
                    );
                } else {
                    state.audio_playback.clear();
                    state.audio_playback.capture_id = Some(id.clone());
                    state.audio_playback.path = Some(path.clone());
                    state.audio_playback.playing = auto_play;
                    state.audio_playback.position_ms = seek_ms;
                    effects.push(AppEffect::Capture(CaptureEffect::MediaAudioPlayAt {
                        path,
                        start_position_ms: seek_ms,
                        auto_play,
                    }));
                    debug!(seek_ms, auto_play, "tape opened at citation seek");
                }
            }
            debug!("capture selected at tape seek");
        }
        CaptureMessage::DeselectCapture => {
            if state.selected_capture.is_some() {
                super::push_nav_history(state);
            }
            // Closing the inspector always releases the inline player and
            // any image lightbox opened from it.
            if state.audio_playback.is_active() {
                state.audio_playback.clear();
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
            }
            state.image_lightbox = None;
            state.selected_capture = None;
            super::reset_inspector_disclosure(state, &mut effects);
        }
        CaptureMessage::ToggleInspectorTranscript => {
            state.inspector_transcript_expanded = !state.inspector_transcript_expanded;
        }
        CaptureMessage::SelectInspectorTab(tab) => {
            state.inspector_tab = tab;
        }
        CaptureMessage::TapeAskDraftChanged(draft) => {
            state.tape_ask.draft = draft;
        }
        CaptureMessage::SetTapeAskCitationScrollEdges {
            can_scroll_left,
            can_scroll_right,
        } => {
            state.tape_ask.citation_can_scroll_left = can_scroll_left;
            state.tape_ask.citation_can_scroll_right = can_scroll_right;
        }
        CaptureMessage::SubmitTapeAsk => {
            let Some(capture_id) = state.selected_capture.clone() else {
                return effects;
            };
            let question = state.tape_ask.draft.trim().to_owned();
            if question.is_empty() || state.tape_ask.busy {
                return effects;
            }
            let seq = state.tape_ask.seq.wrapping_add(1);
            let prior_turns = state.tape_ask.turns.clone();
            state.tape_ask.seq = seq;
            state.tape_ask.busy = true;
            state.tape_ask.busy_started = Some(std::time::Instant::now());
            state.tape_ask.capture_id = Some(capture_id.clone());
            state.tape_ask.pending_question = Some(question.clone());
            state.tape_ask.draft.clear();
            state.tape_ask.answer = None;
            state.tape_ask.cited_timestamps_ms.clear();
            // The citation rail is rebuilt empty: a stale scroll-edge fade
            // would hide chips that are fully visible on the new rail.
            state.tape_ask.citation_can_scroll_left = false;
            state.tape_ask.citation_can_scroll_right = false;
            state.tape_ask.error = None;
            effects.push(AppEffect::Ai(AiEffect::AiAskTape {
                capture_id,
                seq,
                question,
                prior_turns,
                config: Box::new(state.managed_ai.ai_config.clone()),
                managed: Box::new(state.managed_ai.config.clone()),
            }));
        }
        CaptureMessage::CancelTapeAsk => {
            if state.tape_ask.busy {
                state.tape_ask.seq = state.tape_ask.seq.wrapping_add(1);
                state.tape_ask.busy = false;
                state.tape_ask.busy_started = None;
                state.tape_ask.pending_question = None;
                effects.push(AppEffect::Ai(AiEffect::AiCancelTapeAsk));
            }
        }
        CaptureMessage::ClearTapeAsk => {
            let was_busy = state.tape_ask.busy;
            let next_seq = state.tape_ask.seq.wrapping_add(1);
            state.tape_ask = TapeAskState {
                seq: next_seq,
                ..TapeAskState::default()
            };
            if was_busy {
                effects.push(AppEffect::Ai(AiEffect::AiCancelTapeAsk));
            }
        }
        CaptureMessage::ToggleTaskComplete(id) => {
            let mut toggled_status: Option<TaskStatus> = None;
            if let Some(task) = state.tasks.iter_mut().find(|t| t.id == id) {
                task.status = match task.status {
                    TaskStatus::Completed => {
                        // Re-opening recomputes Overdue vs Upcoming from the
                        // structured due timestamp instead of blindly claiming
                        // Upcoming; the due label is never overwritten.
                        match task.due_at.as_deref() {
                            Some(due_at) if is_overdue(due_at, now_local()) => TaskStatus::Overdue,
                            _ => TaskStatus::Upcoming,
                        }
                    }
                    _ => TaskStatus::Completed,
                };
                toggled_status = Some(task.status);
            }
            if let Some(status) = toggled_status {
                effects.push(AppEffect::Capture(CaptureEffect::StoreToggleTask {
                    task_id: id,
                    status,
                }));
                debug!("task completion toggled");
            }
        }
        CaptureMessage::CreateCollection(name) => {
            let id = create_collection(state, name);
            if let Some(collection) = state.collections.iter().find(|c| c.id == id).cloned() {
                effects.push(AppEffect::Capture(CaptureEffect::StoreSaveCollection {
                    collection: Box::new(collection),
                }));
            }
        }
        CaptureMessage::ToggleCollectionMembership {
            capture_id,
            collection_id,
        } => {
            // Smart collections are rule-driven: a manual membership toggle
            // would fight the rule, so it is refused.
            if state
                .collections
                .iter()
                .any(|c| c.id == collection_id && c.smart)
            {
                debug!("manual membership toggle refused on smart collection");
                return effects;
            }
            if state.collections.iter().any(|c| c.id == collection_id)
                && state.captures.iter().any(|c| c.id == capture_id)
            {
                if let Some(collection) =
                    state.collections.iter_mut().find(|c| c.id == collection_id)
                {
                    if collection.capture_ids.iter().any(|id| id == &capture_id) {
                        collection.capture_ids.retain(|id| id != &capture_id);
                    } else {
                        collection.capture_ids.push(capture_id.clone());
                    }
                }
                if let Some(capture) = state.captures.iter_mut().find(|c| c.id == capture_id) {
                    if capture.collection_ids.iter().any(|id| id == &collection_id) {
                        capture.collection_ids.retain(|id| id != &collection_id);
                    } else {
                        capture.collection_ids.push(collection_id.clone());
                    }
                }
                debug!("collection membership toggled");
                effects.push(AppEffect::Capture(
                    CaptureEffect::StoreToggleCollectionMembership {
                        capture_id,
                        collection_id,
                    },
                ));
            }
        }
        CaptureMessage::SelectLibraryFilter(kind) => {
            state.library_filter = kind;
            // Kind chips and the Tape filter are mutually exclusive
            // (mobile LibraryScreen parity): picking a kind disarms it.
            state.library_tape_filter = false;
        }
        CaptureMessage::ToggleLibraryTapeFilter => {
            state.library_tape_filter = !state.library_tape_filter;
            if state.library_tape_filter {
                // Arming the Tape filter clears any kind selection so the
                // grid never shows a kind∩tape intersection by surprise.
                state.library_filter = None;
            }
        }
        CaptureMessage::ToggleQuickCapture => {
            state.quick_capture_open = !state.quick_capture_open;
            if state.quick_capture_open {
                state.search_overlay.search_open = false;
                // A hover-revealed peeking sidebar steps out of the way of
                // the modal (Docked layouts are never touched).
                if state.sidebar_mode == SidebarMode::Overlay {
                    state.sidebar_mode = SidebarMode::Hidden;
                }
            }
            state.quick_capture_field = QuickCaptureField::Title;
        }
        CaptureMessage::DismissClipboardBanner => {
            state.clipboard_handled_text = state
                .clipboard_preview
                .take()
                .map(|preview| preview.fingerprint.unwrap_or(preview.text));
        }
        CaptureMessage::ClipboardProbeRequested => {
            if !state.clipboard_suggest_enabled {
                return effects;
            }
            state.clipboard_probe_seq += 1;
            effects.push(AppEffect::Capture(CaptureEffect::ProbeClipboard {
                seq: state.clipboard_probe_seq,
            }));
        }
        CaptureMessage::ClipboardProbeReady { seq, result } => {
            if seq != state.clipboard_probe_seq {
                return effects;
            }
            let Ok(payload) = result else {
                return effects;
            };
            match payload {
                ClipboardProbeData::Text(text) => {
                    // Defensive trim: the platform probe already trims, but core
                    // state must never show whitespace-only suggestions.
                    let text = text.trim().to_owned();
                    if text.is_empty() || Some(&text) == state.clipboard_handled_text.as_ref() {
                        return effects;
                    }
                    state.clipboard_preview = Some(ClipboardPreview {
                        text,
                        source_label: "Clipboard".to_owned(),
                        kind: ClipboardPreviewKind::Text,
                        fingerprint: None,
                    });
                }
                ClipboardProbeData::Image {
                    fingerprint,
                    dimensions,
                } => {
                    if fingerprint.is_empty()
                        || Some(&fingerprint) == state.clipboard_handled_text.as_ref()
                    {
                        return effects;
                    }
                    let text = dimensions
                        .map(|(w, h)| format!("Copied image · {w}×{h}"))
                        .unwrap_or_else(|| "Copied image".to_owned());
                    state.clipboard_preview = Some(ClipboardPreview {
                        text,
                        source_label: "Clipboard".to_owned(),
                        kind: ClipboardPreviewKind::Image,
                        fingerprint: Some(fingerprint),
                    });
                }
            }
        }
        CaptureMessage::ClipboardImageCaptured { result } => match result {
            Ok(ClipboardAttach::Image(path)) => {
                let now = now_local();
                let id = new_local_id();
                let title = "Clipboard image".to_owned();
                let capture = Capture {
                    id: id.clone(),
                    kind: CaptureKind::Screenshot,
                    title: title.clone(),
                    summary: title,
                    body: String::new(),
                    audio_duration: None,
                    image_caption: None,
                    image_asset: Some(path.clone()),
                    audio_path: None,
                    transcript: None,
                    ai_status: AI_STATUS_PROCESSING.to_owned(),
                    ai_discarded_image: false,
                    tags: Vec::new(),
                    links: Vec::new(),
                    collection_ids: Vec::new(),
                    related_ids: Vec::new(),
                    created_label: format_created_label(now, now),
                    created_at: Some(format_local_iso(now)),
                    deleted_at: None,
                };
                state.captures.push(capture.clone());
                effects.push(AppEffect::Capture(CaptureEffect::StoreSaveCapture {
                    capture: Box::new(capture),
                }));
                effects.push(AppEffect::Ai(AiEffect::AiProcessCapture {
                    capture_id: id,
                    text: String::new(),
                    image_path: Some(path),
                    audio_path: None,
                    config: Box::new(state.managed_ai.ai_config.clone()),
                    managed: Box::new(state.managed_ai.config.clone()),
                    is_meeting: false,
                    existing_transcript: None,
                    tape_kind_default: state.tape_kind_default,
                    tape_diarization_enabled: false,
                }));
                debug!("clipboard image captured and queued for AI");
            }
            Ok(ClipboardAttach::Text(_)) => {
                show_error_toast(state, "Clipboard no longer contains an image".to_owned());
            }
            Err(err) => {
                show_error_toast(state, format!("Clipboard image capture failed: {err}"));
            }
        },
        CaptureMessage::SetClipboardSuggestEnabled(on) => {
            state.clipboard_suggest_enabled = on;
            if !on {
                state.clipboard_preview = None;
            }
            debug!(
                clipboard_suggest_enabled = on,
                "clipboard auto-detect toggled"
            );
            effects.push(AppEffect::Capture(
                CaptureEffect::StoreSaveClipboardSuggest { on },
            ));
        }
        CaptureMessage::SelectCollection(id) => {
            let next = id.filter(|id| state.collections.iter().any(|c| &c.id == id));
            if next != state.selected_collection {
                super::push_nav_history(state);
            }
            state.selected_collection = next;
        }
        CaptureMessage::CollectionDraftChanged(value) => {
            state.collection_draft = value;
        }
        CaptureMessage::SubmitCollectionDraft => {
            let trimmed = state.collection_draft.trim();
            let name = if trimmed.is_empty() {
                if state.store_backed {
                    UNTITLED_COLLECTION_NAME.to_owned()
                } else {
                    NEW_COLLECTION_FALLBACK.to_owned()
                }
            } else {
                trimmed.to_owned()
            };
            state.collection_draft = String::new();
            let id = create_collection(state, name);
            if !id.is_empty() {
                if let Some(collection) = state.collections.iter().find(|c| c.id == id).cloned() {
                    effects.push(AppEffect::Capture(CaptureEffect::StoreSaveCollection {
                        collection: Box::new(collection),
                    }));
                }
                state.selected_collection = Some(id);
            }
        }
        CaptureMessage::DeleteCapture(id) => {
            if !state.captures.iter().any(|c| c.id == id) {
                return effects;
            }
            // Deleting the capture whose memo is playing (or loaded) must
            // release the inline player before its file reference disappears.
            if state.audio_playback.capture_id.as_deref() == Some(id.as_str()) {
                state.audio_playback.clear();
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
            }
            state.captures.retain(|c| c.id != id);
            for collection in &mut state.collections {
                collection.capture_ids.retain(|cid| cid != &id);
            }
            for capture in &mut state.captures {
                capture.related_ids.retain(|rid| rid != &id);
            }
            state
                .tasks
                .retain(|task| task.capture_id.as_deref() != Some(id.as_str()));
            if state.selected_capture.as_deref() == Some(id.as_str()) {
                state.selected_capture = None;
                super::reset_inspector_disclosure(state, &mut effects);
            }
            effects.push(AppEffect::Capture(CaptureEffect::StoreDeleteCapture {
                capture_id: id,
            }));
            debug!("capture deleted across all references");
        }
        CaptureMessage::TrashCapture(id) => {
            let Some(capture) = state.captures.iter().find(|c| c.id == id).cloned() else {
                return effects;
            };
            // The capture's loaded memo must release the player before its
            // file reference leaves the active library.
            if state.audio_playback.capture_id.as_deref() == Some(id.as_str()) {
                state.audio_playback.clear();
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
            }
            if state.confirming_permanent_delete_id.as_deref() == Some(id.as_str()) {
                state.confirming_permanent_delete_id = None;
            }
            state.captures.retain(|c| c.id != id);
            let trashed = Capture {
                deleted_at: Some(format_local_iso(now_local())),
                ..capture
            };
            state.trashed_captures.insert(0, trashed);
            if state.selected_capture.as_deref() == Some(id.as_str()) {
                state.selected_capture = None;
                super::reset_inspector_disclosure(state, &mut effects);
            }
            cancel_inline_edit(state);
            close_context_menu_for(state, &ContextMenuTarget::Capture(id.clone()));
            // Trash keeps collection memberships and related-link edges
            // intact so a restore re-presents them; linked tasks stay in
            // state.tasks but are hidden via [`task_hidden_by_trash`] until
            // the store reload (and restore) rewrite the active lists.
            effects.push(AppEffect::Capture(CaptureEffect::StoreTrashCapture {
                capture_id: id,
            }));
            debug!("capture moved to trash");
        }
        CaptureMessage::RestoreCapture(id) => {
            let Some(pos) = state.trashed_captures.iter().position(|c| c.id == id) else {
                return effects;
            };
            if state.confirming_permanent_delete_id.as_deref() == Some(id.as_str()) {
                state.confirming_permanent_delete_id = None;
            }
            let trashed = state.trashed_captures.remove(pos);
            let restored = Capture {
                deleted_at: None,
                ..trashed
            };
            state.captures.insert(0, restored);
            if state.trashed_captures.is_empty() {
                state.confirming_empty_trash = false;
            }
            close_context_menu_for(state, &ContextMenuTarget::Capture(id.clone()));
            effects.push(AppEffect::Capture(CaptureEffect::StoreRestoreCapture {
                capture_id: id,
            }));
            debug!("capture restored from trash");
        }
        CaptureMessage::ProcessCaptureRequested(id) => {
            enqueue_capture_process(state, &mut effects, id, ProcessCaptureOverride::default());
        }
        CaptureMessage::ProcessCaptureWithOptions {
            capture_id,
            options,
        } => {
            enqueue_capture_process(state, &mut effects, capture_id, options);
        }
        CaptureMessage::ToggleInspectorProcessMenu => {
            if state.inspector_process_menu.open {
                state.inspector_process_menu.open = false;
            } else {
                state.inspector_process_menu = InspectorProcessMenuState {
                    open: true,
                    engine_mode: state.managed_ai.config.mode,
                    retranscribe_audio: false,
                    tape_kind: state.tape_kind_default,
                };
            }
        }
        CaptureMessage::CloseInspectorProcessMenu => {
            state.inspector_process_menu.open = false;
        }
        CaptureMessage::SetInspectorProcessEngine(mode) => {
            state.inspector_process_menu.engine_mode = mode;
        }
        CaptureMessage::ToggleInspectorRetranscribe => {
            state.inspector_process_menu.retranscribe_audio =
                !state.inspector_process_menu.retranscribe_audio;
        }
        CaptureMessage::SetInspectorProcessTapeKind(kind) => {
            state.inspector_process_menu.tape_kind = kind;
        }
        CaptureMessage::StopAiProcessing(id) => {
            let Some(capture) = state.captures.iter_mut().find(|c| c.id == id) else {
                return effects;
            };
            if capture.ai_status != AI_STATUS_PROCESSING {
                return effects;
            }
            // Restore the status recorded before this job started (preserving
            // `"completed"` when stopping a reprocess), cancel the worker
            // cooperatively, and mark the job so late output is discarded.
            capture.ai_status = state
                .prior_ai_status
                .remove(&id)
                .filter(|status| status != AI_STATUS_PROCESSING)
                .unwrap_or_else(|| AI_STATUS_IDLE.to_owned());
            state.retranscribe_capture_ids.remove(&id);
            state.ai_cancelled_jobs.insert(id.clone());
            effects.push(AppEffect::Capture(CaptureEffect::StoreSaveCapture {
                capture: Box::new(capture.clone()),
            }));
            effects.push(AppEffect::Ai(AiEffect::AiCancelProcessing {
                capture_id: id,
            }));
            debug!("local AI processing stopped by user");
        }
        CaptureMessage::RequestPermanentlyDeleteCapture(id) => {
            let known = state.captures.iter().any(|c| c.id == id)
                || state.trashed_captures.iter().any(|c| c.id == id);
            if !known {
                state.confirming_permanent_delete_id = None;
                return effects;
            }
            state.confirming_permanent_delete_id = Some(id);
            debug!("permanent-delete confirmation requested");
        }
        CaptureMessage::ConfirmPermanentlyDeleteCapture(id) => {
            if state.confirming_permanent_delete_id.as_deref() != Some(id.as_str()) {
                return effects;
            }
            state.confirming_permanent_delete_id = None;
            let known = state.captures.iter().any(|c| c.id == id)
                || state.trashed_captures.iter().any(|c| c.id == id);
            if !known {
                return effects;
            }
            if state.audio_playback.capture_id.as_deref() == Some(id.as_str()) {
                state.audio_playback.clear();
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
            }
            state.captures.retain(|c| c.id != id);
            state.trashed_captures.retain(|c| c.id != id);
            for collection in &mut state.collections {
                collection.capture_ids.retain(|cid| cid != &id);
            }
            for capture in &mut state.captures {
                capture.related_ids.retain(|rid| rid != &id);
            }
            state
                .tasks
                .retain(|task| task.capture_id.as_deref() != Some(id.as_str()));
            if state.selected_capture.as_deref() == Some(id.as_str()) {
                state.selected_capture = None;
                super::reset_inspector_disclosure(state, &mut effects);
            }
            cancel_inline_edit(state);
            if state.trashed_captures.is_empty() {
                state.confirming_empty_trash = false;
            }
            close_context_menu_for(state, &ContextMenuTarget::Capture(id.clone()));
            effects.push(AppEffect::Capture(
                CaptureEffect::StorePermanentlyDeleteCapture { capture_id: id },
            ));
            debug!("capture permanently deleted");
        }
        CaptureMessage::CancelPermanentlyDeleteCapture => {
            state.confirming_permanent_delete_id = None;
        }
        CaptureMessage::RequestEmptyTrash => {
            if state.trashed_captures.is_empty() {
                return effects;
            }
            state.confirming_empty_trash = true;
            debug!("empty-trash confirmation requested");
        }
        CaptureMessage::ConfirmEmptyTrash => {
            if !state.confirming_empty_trash {
                return effects;
            }
            state.confirming_empty_trash = false;
            state.confirming_permanent_delete_id = None;
            state.trashed_captures.clear();
            cancel_inline_edit(state);
            state.context_menu = None;
            effects.push(AppEffect::Capture(CaptureEffect::StoreEmptyTrash));
            debug!("trash emptied");
        }
        CaptureMessage::CancelEmptyTrash => {
            state.confirming_empty_trash = false;
        }
        CaptureMessage::StartEditCapture(id) => {
            let Some(capture) = state.captures.iter().find(|c| c.id == id) else {
                return effects;
            };
            let title = capture.title.clone();
            let body = capture.body.clone();
            // Opening inline edit from the right-click context menu must also
            // open the detail inspector for that capture (and stop any audio
            // playing for a previously inspected capture).
            if state.audio_playback.is_active()
                && state.audio_playback.capture_id.as_deref() != Some(id.as_str())
            {
                state.audio_playback.clear();
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
            }
            if state.selected_capture.as_deref() != Some(id.as_str()) {
                super::push_nav_history(state);
            }
            state.selected_capture = Some(id.clone());
            super::reset_inspector_disclosure(state, &mut effects);
            state.inline_edit.editing_capture_id = Some(id.clone());
            state.inline_edit.edit_title_draft = title;
            state.inline_edit.edit_body_draft = body;
            state.context_menu = None;
            debug!("inline capture edit started");
        }
        CaptureMessage::EditTitleChanged(title) => {
            if state.inline_edit.editing_capture_id.is_some() {
                state.inline_edit.edit_title_draft = title;
            }
        }
        CaptureMessage::EditBodyChanged(body) => {
            if state.inline_edit.editing_capture_id.is_some() {
                state.inline_edit.edit_body_draft = body;
            }
        }
        CaptureMessage::SaveCaptureEdit => {
            let Some(id) = state.inline_edit.editing_capture_id.clone() else {
                return effects;
            };
            let title = state.inline_edit.edit_title_draft.trim().to_owned();
            let body = state.inline_edit.edit_body_draft.clone();
            let edited = if let Some(capture) = state.captures.iter_mut().find(|c| c.id == id) {
                // An empty title draft keeps the stored title honest.
                if !title.is_empty() {
                    capture.title = title.clone();
                }
                capture.body = body.clone();
                true
            } else {
                false
            };
            if edited {
                effects.push(AppEffect::Capture(
                    CaptureEffect::StoreUpdateCaptureContent {
                        capture_id: id,
                        title,
                        body,
                    },
                ));
            }
            cancel_inline_edit(state);
            debug!("inline capture edit saved");
        }
        CaptureMessage::CancelCaptureEdit => {
            cancel_inline_edit(state);
        }
        CaptureMessage::StartEditMarker {
            capture_id,
            marker_ms,
        } => {
            // Arm the inline label editor seeded from the marker line's
            // existing label (bare stamps seed an empty draft).
            let Some(capture) = state.captures.iter().find(|c| c.id == capture_id) else {
                return effects;
            };
            state.marker_edit = MarkerEditState {
                editing_capture_id: Some(capture_id),
                editing_marker_ms: marker_ms,
                draft: marker_label_at(&capture.body, marker_ms),
            };
            debug!(marker_ms, "marker label editor armed");
        }
        CaptureMessage::MarkerLabelDraftChanged(draft) => {
            if state.marker_edit.editing_capture_id.is_some() {
                state.marker_edit.draft = draft;
            }
        }
        CaptureMessage::SaveMarkerLabel => {
            let Some(id) = state.marker_edit.editing_capture_id.clone() else {
                return effects;
            };
            let marker_ms = state.marker_edit.editing_marker_ms;
            let label = state.marker_edit.draft.clone();
            let edited = if let Some(capture) = state.captures.iter_mut().find(|c| c.id == id) {
                // The core rewrite keeps the original stamp token, every
                // other line, and all line endings verbatim (ADR-0111
                // Invariant 1) — only the matched line's label changes.
                let body = update_marker_label_in_body(&capture.body, marker_ms, &label);
                capture.body = body;
                true
            } else {
                false
            };
            if edited {
                let (title, body) = state
                    .captures
                    .iter()
                    .find(|c| c.id == id)
                    .map(|c| (c.title.clone(), c.body.clone()))
                    .expect("capture just edited");
                effects.push(AppEffect::Capture(
                    CaptureEffect::StoreUpdateCaptureContent {
                        capture_id: id,
                        title,
                        body,
                    },
                ));
            }
            state.marker_edit = MarkerEditState::default();
            debug!(marker_ms, "marker label saved");
        }
        CaptureMessage::CancelMarkerLabel => {
            state.marker_edit = MarkerEditState::default();
        }
        CaptureMessage::CopyCaptureAs { capture_id, format } => {
            let found = state
                .captures
                .iter()
                .chain(state.trashed_captures.iter())
                .find(|c| c.id == capture_id)
                .cloned();
            let Some(capture) = found else {
                return effects;
            };
            let text = format_capture_share_text(&capture, format);
            state.context_menu = None;
            state.status = format!("Copied '{}' as {}", capture.title, format.label());
            debug!(
                chars = text.chars().count(),
                share_format = format.label(),
                "capture share text formatted (clipboard write runs in the UI shell)"
            );
        }
        CaptureMessage::CopyCollectionAs {
            collection_id,
            format,
        } => {
            let collection = state
                .collections
                .iter()
                .find(|c| c.id == collection_id)
                .cloned();
            let Some(collection) = collection else {
                return effects;
            };
            let members: Vec<Capture> = captures_in_collection(state, &collection_id)
                .into_iter()
                .cloned()
                .collect();
            let text = format_collection_share_text(&collection, &members, format);
            state.context_menu = None;
            state.status = format!("Copied '{}' as {}", collection.name, format.label());
            debug!(
                chars = text.chars().count(),
                share_format = format.label(),
                "collection share text formatted (clipboard write runs in the UI shell)"
            );
        }
        CaptureMessage::DeleteTask(id) => {
            if !state.tasks.iter().any(|t| t.id == id) {
                return effects;
            }
            state.tasks.retain(|t| t.id != id);
            effects.push(AppEffect::Capture(CaptureEffect::StoreDeleteTask {
                task_id: id,
            }));
            debug!("task deleted");
        }
        CaptureMessage::DeleteEvent(id) => {
            if !state.events.iter().any(|e| e.id == id) {
                return effects;
            }
            state.events.retain(|e| e.id != id);
            effects.push(AppEffect::Capture(CaptureEffect::StoreDeleteEvent {
                event_id: id,
            }));
            debug!("event deleted");
        }
        CaptureMessage::RequestDeleteCollection(id) => {
            if !state.collections.iter().any(|c| c.id == id && !c.smart) {
                state.confirming_collection_delete_id = None;
                return effects;
            }
            state.confirming_collection_delete_id = Some(id);
        }
        CaptureMessage::CancelDeleteCollection => {
            state.confirming_collection_delete_id = None;
        }
        CaptureMessage::DeleteCollection(id) => {
            if state.confirming_collection_delete_id.as_deref() == Some(id.as_str()) {
                state.confirming_collection_delete_id = None;
            }
            if !state.collections.iter().any(|c| c.id == id) {
                return effects;
            }
            state.collections.retain(|c| c.id != id);
            for capture in &mut state.captures {
                capture.collection_ids.retain(|cid| cid != &id);
            }
            if state.selected_collection.as_deref() == Some(id.as_str()) {
                state.selected_collection = None;
            }
            effects.push(AppEffect::Capture(CaptureEffect::StoreDeleteCollection {
                collection_id: id,
            }));
            debug!("collection deleted across all references");
        }
        CaptureMessage::EssentialKeyTapText => {
            open_quick_capture_media(state);
            state.quick_capture.screen_capturing = true;
            state.media_request_seq += 1;
            let seq = state.media_request_seq;
            effects.push(AppEffect::Capture(CaptureEffect::MediaCaptureScreen {
                seq,
                stem: format!("capture-{seq}"),
            }));
            debug!("essential key tap: text capture with screen attachment");
        }
        CaptureMessage::EssentialKeyHoldVoiceStart => {
            open_quick_capture_media(state);
            state.quick_capture.voice_mode = VoiceCaptureMode::HoldRecording;
            state.quick_capture.screen_capturing = true;
            state.media_request_seq += 1;
            let seq = state.media_request_seq;
            effects.push(AppEffect::Capture(CaptureEffect::MediaCaptureScreen {
                seq,
                stem: format!("capture-{seq}"),
            }));
            effects.push(AppEffect::Capture(CaptureEffect::MediaStartVoice {
                stem: format!("voice-{seq}"),
            }));
            debug!("essential key hold: hold-recording voice capture started");
        }
        CaptureMessage::EssentialKeyHoldVoiceRelease => {
            if state.quick_capture.voice_mode != VoiceCaptureMode::HoldRecording {
                return effects;
            }
            state.quick_capture.voice_mode = VoiceCaptureMode::Idle;
            state.quick_capture.voice_rms = 0.0;
            state.quick_capture.voice_elapsed_ms = 0;
            effects.push(AppEffect::Capture(CaptureEffect::MediaStopVoice {
                discard: false,
            }));
            debug!("essential key release: held recording stopped");
        }
        CaptureMessage::ToggleLongVoice => {
            match state.quick_capture.voice_mode {
                VoiceCaptureMode::Idle => {
                    open_quick_capture_media(state);
                    state.quick_capture.voice_mode = VoiceCaptureMode::LongRecording;
                    state.media_request_seq += 1;
                    let seq = state.media_request_seq;
                    effects.push(AppEffect::Capture(CaptureEffect::MediaStartVoice {
                        stem: format!("voice-{seq}"),
                    }));
                }
                VoiceCaptureMode::LongRecording => {
                    state.quick_capture.voice_mode = VoiceCaptureMode::Idle;
                    state.quick_capture.voice_rms = 0.0;
                    state.quick_capture.voice_elapsed_ms = 0;
                    effects.push(AppEffect::Capture(CaptureEffect::MediaStopVoice {
                        discard: false,
                    }));
                }
                VoiceCaptureMode::HoldRecording => {}
            }
            debug!("long-voice toggle applied");
        }
        CaptureMessage::QuickCaptureTextChanged(body) => {
            state.quick_capture.body = body;
            state.quick_capture_field = QuickCaptureField::Details;
        }
        CaptureMessage::QuickCaptureDiscardImage => {
            state.quick_capture.attached_image = None;
            state.quick_capture.screen_capturing = false;
        }
        CaptureMessage::QuickCapturePasteClipboard => {
            state.media_request_seq += 1;
            let seq = state.media_request_seq;
            effects.push(AppEffect::Capture(CaptureEffect::MediaPasteClipboard {
                seq,
                stem: format!("clipboard-{seq}"),
            }));
        }
        CaptureMessage::QuickCaptureScreenReady { seq, result } => {
            // Drop stale replies: only the latest media request attaches.
            if seq != state.media_request_seq {
                return effects;
            }
            state.quick_capture.screen_capturing = false;
            if let Ok(path) = result {
                state.quick_capture.attached_image = Some(path);
            }
        }
        CaptureMessage::QuickCaptureClipboardReady { seq, result } => {
            if seq != state.media_request_seq {
                return effects;
            }
            match result {
                Ok(ClipboardAttach::Image(path)) => {
                    state.quick_capture.attached_image = Some(path);
                }
                Ok(ClipboardAttach::Text(text)) => {
                    if state.quick_capture.body.trim().is_empty() {
                        state.quick_capture.body = text;
                    } else {
                        state.quick_capture.body.push('\n');
                        state.quick_capture.body.push_str(&text);
                    }
                }
                Err(_) => {}
            }
        }
        CaptureMessage::VoiceRecordingStarted(result) => {
            if result.is_err() {
                state.quick_capture.voice_mode = VoiceCaptureMode::Idle;
                state.quick_capture.voice_rms = 0.0;
                state.quick_capture.voice_elapsed_ms = 0;
            }
        }
        CaptureMessage::VoiceRecordingStopped { result, discard } => {
            state.quick_capture.voice_mode = VoiceCaptureMode::Idle;
            state.quick_capture.voice_rms = 0.0;
            state.quick_capture.voice_elapsed_ms = 0;
            // The 10-second enrollment sample owns the recorder while its
            // panel is open: honest minimum-length check, then voiceprint
            // extraction (never a quick-capture capture in this mode).
            if let Some(sample) = &mut state.voice_sample {
                sample.recording = false;
                if discard {
                    return effects;
                }
                match result {
                    Err(err) => sample.error = Some(err),
                    Ok(clip) => {
                        if clip.duration_ms < super::VOICE_SAMPLE_MIN_ACTIVE_MS {
                            sample.error =
                                Some("Too short. Capture at least 6 seconds.".to_owned());
                        } else {
                            sample.busy = true;
                            sample.status = None;
                            effects.push(AppEffect::Ai(AiEffect::AiEmbedVoiceSample {
                                path: clip.path.clone(),
                                managed: Box::new(state.managed_ai.config.clone()),
                            }));
                        }
                    }
                }
                return effects;
            }
            if discard {
                return effects;
            }
            let Ok(clip) = result else {
                return effects;
            };
            let clip = *clip;
            let now = now_local();
            let note = state.quick_capture.body.trim().to_owned();
            let attached = state.quick_capture.attached_image.clone();
            let title = {
                let typed = state.quick_capture.title.trim().to_owned();
                if typed.is_empty() {
                    VOICE_CAPTURE_TITLE.to_owned()
                } else {
                    typed
                }
            };
            let id = new_local_id();
            let summary = if note.is_empty() {
                title.clone()
            } else {
                note.chars().take(60).collect()
            };
            let capture = Capture {
                id: id.clone(),
                kind: CaptureKind::Voice,
                title,
                summary,
                body: note.clone(),
                audio_duration: Some(format_duration_ms(clip.duration_ms)),
                image_caption: None,
                image_asset: attached.clone(),
                audio_path: Some(clip.path.clone()),
                transcript: None,
                ai_status: AI_STATUS_PROCESSING.to_owned(),
                ai_discarded_image: false,
                tags: Vec::new(),
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: format_created_label(now, now),
                created_at: Some(format_local_iso(now)),
                deleted_at: None,
            };
            state.captures.push(capture.clone());
            effects.push(AppEffect::Capture(CaptureEffect::StoreSaveCapture {
                capture: Box::new(capture),
            }));
            state.quick_capture = QuickCaptureDraft::default();
            state.quick_capture_field = QuickCaptureField::Title;
            state.quick_capture_open = false;
            state.selected_capture = Some(id.clone());
            super::reset_inspector_disclosure(state, &mut effects);
            effects.push(AppEffect::Ai(AiEffect::AiProcessCapture {
                capture_id: id,
                text: note,
                image_path: attached,
                audio_path: Some(clip.path),
                config: Box::new(state.managed_ai.ai_config.clone()),
                managed: Box::new(state.managed_ai.config.clone()),
                is_meeting: false,
                existing_transcript: None,
                tape_kind_default: state.tape_kind_default,
                tape_diarization_enabled: false,
            }));
            debug!("voice recording stopped: capture queued for AI");
        }
        CaptureMessage::AudioTogglePlay { capture_id, path } => {
            if state.audio_playback.playing {
                state.audio_playback.playing = false;
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioPause));
                debug!("voice memo playback paused");
            } else if state.audio_playback.path.as_deref() == Some(path.as_str()) {
                // The same memo is already loaded: resume from position.
                state.audio_playback.playing = true;
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioResume));
                debug!("voice memo playback resumed");
            } else {
                // Different memo (or first play): replace the active player.
                if state.audio_playback.is_active() {
                    effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
                }
                state.audio_playback.clear();
                state.audio_playback.capture_id = Some(capture_id);
                state.audio_playback.path = Some(path.clone());
                state.audio_playback.playing = true;
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioPlay { path }));
                debug!("voice memo playback started");
            }
        }
        CaptureMessage::AudioSeek { fraction } => {
            if state.audio_playback.is_active() {
                let fraction = fraction.clamp(0.0, 1.0);
                state.audio_playback.position_ms =
                    (fraction * state.audio_playback.duration_ms as f32) as u64;
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioSeek {
                    fraction,
                }));
            }
        }
        CaptureMessage::AudioStop => {
            if state.audio_playback.is_active() {
                state.audio_playback.clear();
                effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
                debug!("voice memo playback stopped");
            }
        }
        CaptureMessage::OpenImageLightbox {
            path,
            title,
            caption,
        } => {
            // Presentation-only: raising the lightbox queues no sync change.
            state.image_lightbox = Some(ImageLightboxState {
                path,
                title,
                caption,
            });
            debug!("image lightbox opened");
        }
        CaptureMessage::CloseImageLightbox => {
            state.image_lightbox = None;
        }
        CaptureMessage::AudioPlaybackReady(result) => match result {
            Ok(duration_ms) => {
                state.audio_playback.duration_ms = duration_ms;
                // The play intent was already recorded by the dispatching
                // handler (`AudioTogglePlay` → true, seek-only marker open →
                // false), so the ready reply only fills in the duration.
            }
            Err(reason) => {
                state.audio_playback.clear();
                state.status = format!("Voice memo playback failed: {reason}");
                debug!("voice memo playback failed");
            }
        },
        CaptureMessage::QuickCaptureSubmit => {
            let title = state.quick_capture.title.trim().to_owned();
            let note = state.quick_capture.body.trim().to_owned();
            let attached = state.quick_capture.attached_image.clone();
            if title.is_empty() && note.is_empty() && attached.is_none() {
                return effects;
            }
            let now = now_local();
            let id = new_local_id();
            let final_title = if title.is_empty() {
                if state.store_backed {
                    UNTITLED_NOTE_TITLE.to_owned()
                } else {
                    QUICK_CAPTURE_TITLE.to_owned()
                }
            } else {
                title.clone()
            };
            let summary = if note.is_empty() {
                final_title.clone()
            } else {
                note.chars().take(60).collect()
            };
            let ai_text = if note.is_empty() {
                title.clone()
            } else if title.is_empty() {
                note.clone()
            } else {
                format!("{title}\n{note}")
            };
            let capture = Capture {
                id: id.clone(),
                kind: CaptureKind::Note,
                title: final_title,
                summary,
                body: note.clone(),
                audio_duration: None,
                image_caption: None,
                image_asset: attached.clone(),
                audio_path: None,
                transcript: None,
                ai_status: AI_STATUS_PROCESSING.to_owned(),
                ai_discarded_image: false,
                tags: Vec::new(),
                links: Vec::new(),
                collection_ids: Vec::new(),
                related_ids: Vec::new(),
                created_label: format_created_label(now, now),
                created_at: Some(format_local_iso(now)),
                deleted_at: None,
            };
            state.captures.push(capture.clone());
            effects.push(AppEffect::Capture(CaptureEffect::StoreSaveCapture {
                capture: Box::new(capture),
            }));
            state.quick_capture = QuickCaptureDraft::default();
            state.quick_capture_field = QuickCaptureField::Title;
            state.quick_capture_open = false;
            state.selected_capture = Some(id.clone());
            super::reset_inspector_disclosure(state, &mut effects);
            effects.push(AppEffect::Ai(AiEffect::AiProcessCapture {
                capture_id: id,
                text: ai_text,
                image_path: attached,
                audio_path: None,
                config: Box::new(state.managed_ai.ai_config.clone()),
                managed: Box::new(state.managed_ai.config.clone()),
                is_meeting: false,
                existing_transcript: None,
                tape_kind_default: state.tape_kind_default,
                tape_diarization_enabled: false,
            }));
            debug!("quick capture submitted: capture queued for AI");
        }
        // Tape session messages are routed to `super::meeting` before
        // they ever reach this handler; the arm only keeps the match
        // exhaustive.
        CaptureMessage::OpenMeetingRecorder
        | CaptureMessage::CloseMeetingRecorder
        | CaptureMessage::ToggleMeetingPause
        | CaptureMessage::AddMeetingMarker
        | CaptureMessage::TapeModeHotkey
        | CaptureMessage::MeetingTitleChanged(_)
        | CaptureMessage::MeetingBodyChanged(_)
        | CaptureMessage::SaveMeetingRecording
        | CaptureMessage::DiscardMeetingRecording
        | CaptureMessage::CancelMeetingDiscard
        | CaptureMessage::MeetingRecordingStarted(_)
        | CaptureMessage::MeetingRecordingStopped { .. }
        | CaptureMessage::AudioSeekToMs { .. }
        | CaptureMessage::AudioSeekRelativeMs { .. } => {}
    }
    effects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_capture_submit_passes_title_only_to_ai() {
        let mut state = crate::app::boot();
        state.quick_capture_open = true;
        state.quick_capture.title = "Call dentist tomorrow".to_owned();
        state.quick_capture.body.clear();

        let effects = update(&mut state, CaptureMessage::QuickCaptureSubmit);

        let text = effects.iter().find_map(|effect| match effect {
            AppEffect::Ai(AiEffect::AiProcessCapture { text, .. }) => Some(text.as_str()),
            _ => None,
        });
        assert_eq!(text, Some("Call dentist tomorrow"));
    }
}
