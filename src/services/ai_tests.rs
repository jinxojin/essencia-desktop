//! Unit tests for `ai.rs` — extracted verbatim
//! (Tier 3 split; `use super::*` resolves against the parent module).

use super::*;
use chrono::{NaiveDate, NaiveTime};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};

fn fixed_now() -> NaiveDateTime {
    // Monday, 2026-12-07, 11:00:00 local (same fixture clock as datetime.rs).
    NaiveDateTime::new(
        NaiveDate::from_ymd_opt(2026, 12, 7).expect("fixture date"),
        NaiveTime::from_hms_opt(11, 0, 0).expect("fixture time"),
    )
}

#[test]
fn offline_fallback_resolves_a_natural_due_utterance() {
    let input = CapturePipelineInput {
        capture_id: "cap-1".to_owned(),
        text: "Remind me to buy coffee tomorrow 14:00".to_owned(),
        image_path: None,
        audio_path: None,

        cancellation: None,

        ..Default::default()
    };
    let output = fallback_process(&input, fixed_now());
    assert_eq!(output.ai_status, AI_STATUS_FALLBACK);
    assert_eq!(output.title, "Buy coffee");
    assert_eq!(output.summary, "Buy coffee");
    assert_eq!(output.extracted_tasks.len(), 1);
    let task = &output.extracted_tasks[0];
    assert_eq!(task.title, "Buy coffee");
    assert_eq!(task.due_label, "Tomorrow 14:00");
    assert_eq!(task.due_at.as_deref(), Some("2026-12-08T14:00:00"));
    assert_eq!(task.status, ServiceTaskStatus::Upcoming);
    assert!(!output.ai_discarded_image);
}

#[test]
fn fallback_without_a_due_phrase_keeps_a_clean_title() {
    let input = CapturePipelineInput {
        capture_id: "cap-2".to_owned(),
        text: "remember to water the plants".to_owned(),
        image_path: None,
        audio_path: None,

        cancellation: None,

        ..Default::default()
    };
    let output = fallback_process(&input, fixed_now());
    assert_eq!(output.title, "Water the plants");
    assert!(output.extracted_tasks.is_empty());
    assert_eq!(output.ai_status, AI_STATUS_FALLBACK);
}

#[test]
fn llm_task_candidates_resolve_due_text() {
    let candidates = vec![
        ExtractedTaskCandidate {
            title: "Call the plumber".to_owned(),
            due_text: Some("friday 9:00".to_owned()),
        },
        ExtractedTaskCandidate {
            title: "Sketch the landing".to_owned(),
            due_text: None,
        },
        ExtractedTaskCandidate {
            title: "   ".to_owned(),
            due_text: Some("14:00".to_owned()),
        },
    ];
    let tasks = tasks_from_candidates(&candidates, fixed_now());
    assert_eq!(tasks.len(), 2, "blank candidate dropped");
    assert_eq!(tasks[0].due_at.as_deref(), Some("2026-12-11T09:00:00"));
    assert_eq!(tasks[0].due_label, "Friday 09:00");
    assert_eq!(tasks[0].status, ServiceTaskStatus::Upcoming);
    assert_eq!(tasks[1].due_label, NO_DUE_LABEL);
    assert_eq!(tasks[1].due_at, None);
}

#[tokio::test]
async fn keep_image_false_deletes_the_png_on_disk() {
    let dir = std::env::temp_dir();
    let tag = std::process::id();
    let png = dir.join(format!("essencia-ai-keep-{tag}.png"));
    let _ = tokio::fs::remove_file(&png).await;
    tokio::fs::write(&png, b"\x89PNG fake")
        .await
        .expect("fixture png");
    let (asset, discarded) = discard_unneeded_image(png.to_str(), false).await;
    assert_eq!(asset, None);
    assert!(discarded);
    assert!(!png.exists(), "irrelevant screenshot must be deleted");

    let kept = dir.join(format!("essencia-ai-kept-{tag}.png"));
    tokio::fs::write(&kept, b"\x89PNG fake")
        .await
        .expect("fixture png");
    let (asset, discarded) = discard_unneeded_image(kept.to_str(), true).await;
    assert_eq!(asset.as_deref(), kept.to_str());
    assert!(!discarded);
    assert!(kept.exists());
    let _ = tokio::fs::remove_file(&kept).await;
}

#[tokio::test]
async fn keep_image_false_with_a_missing_file_is_still_discarded() {
    let (asset, discarded) = discard_unneeded_image(Some("/nonexistent/capture.png"), false).await;
    assert_eq!(asset, None);
    assert!(discarded);
}

#[tokio::test]
async fn unreachable_local_models_falls_back_and_keeps_the_screenshot() {
    let dir = std::env::temp_dir();
    let tag = std::process::id();
    let png = dir.join(format!("essencia-ai-offline-{tag}.png"));
    let _ = tokio::fs::remove_file(&png).await;
    tokio::fs::write(&png, b"\x89PNG fake")
        .await
        .expect("fixture png");
    let config = AiConfig {
        llm_base_url: "http://127.0.0.1:1/v1".to_owned(),
        ..AiConfig::default()
    };
    let processor = LocalAiProcessor { config };
    let input = CapturePipelineInput {
        capture_id: "cap-offline".to_owned(),
        text: "Remind me to buy coffee tomorrow 14:00".to_owned(),
        image_path: Some(png.to_str().expect("utf-8 path").to_owned()),
        audio_path: None,

        cancellation: None,

        ..Default::default()
    };
    let output = processor.process(input).await;
    assert_eq!(output.ai_status, AI_STATUS_FALLBACK);
    assert_eq!(output.title, "Buy coffee");
    assert_eq!(output.extracted_tasks.len(), 1);
    assert_eq!(output.extracted_tasks[0].due_label, "Tomorrow 14:00");
    assert_eq!(output.image_asset.as_deref(), png.to_str());
    assert!(!output.ai_discarded_image);
    assert!(png.exists(), "fallback preserves the raw screenshot");
    let _ = tokio::fs::remove_file(&png).await;
}

#[tokio::test]
async fn extraction_tags_propagate_normalized_into_the_output() {
    let input = CapturePipelineInput {
        capture_id: "cap-tags".to_owned(),
        text: "Wireframe review".to_owned(),
        image_path: None,
        audio_path: None,

        cancellation: None,

        ..Default::default()
    };
    let extraction = LlmExtraction {
        keep_image: true,
        discard_reason: None,
        title: "Wireframe review".to_owned(),
        summary: "Notes on the desk blueprint.".to_owned(),
        tags: vec![
            "#Design".to_owned(),
            " STUDIO ".to_owned(),
            "design".to_owned(),
            String::new(),
            "ui".to_owned(),
        ],
        extracted_tasks: Vec::new(),
    };
    let output = from_extraction(&input, extraction, None, "Wireframe review", fixed_now()).await;
    assert_eq!(output.ai_status, AI_STATUS_COMPLETED);
    assert_eq!(
        output.tags,
        vec!["design".to_owned(), "studio".to_owned(), "ui".to_owned()],
        "model tags are normalized before they leave the pipeline"
    );
}

#[test]
fn fallback_output_carries_no_tags() {
    let input = CapturePipelineInput {
        capture_id: "cap-3".to_owned(),
        text: "note the shelf".to_owned(),
        ..CapturePipelineInput::default()
    };
    let output = fallback_process(&input, fixed_now());
    assert!(output.tags.is_empty(), "fallback invents no tags");
}

#[test]
fn meeting_fallback_titles_from_transcript_then_free_text_never_markers() {
    // Deep-sweep fix: the fallback title prefers the first transcript
    // sentence, then a free-text body line, then "Tape" — a bare
    // `[MM:SS]` marker stamp never titles a tape.
    let mut input = CapturePipelineInput {
        capture_id: "cap-tape".to_owned(),
        text: "[00:12]\n[01:05]\n".to_owned(),
        audio_path: Some("/tmp/tape.wav".to_owned()),
        is_meeting: true,
        ..CapturePipelineInput::default()
    };
    let output = meeting_fallback(
        &input,
        Some("Kickoff went well.".to_owned()),
        Vec::new(),
        fixed_now(),
    );
    assert_eq!(output.title, "Kickoff went well");
    assert_eq!(output.tags, vec![TAPE_TAG.to_owned()]);
    assert_eq!(output.body, "[00:12]\n[01:05]");

    // No transcript: the first free-text body line titles the tape,
    // skipping the marker lines above it.
    input.text = "[00:12] kickoff\nRoadmap decided\n".to_owned();
    let output = meeting_fallback(&input, None, Vec::new(), fixed_now());
    assert_eq!(output.title, "Roadmap decided");

    // Marker-only body with no transcript: the honest "Tape" label.
    input.text = "[00:12]\n[01:05]\n".to_owned();
    let output = meeting_fallback(&input, None, Vec::new(), fixed_now());
    assert_eq!(output.title, "Tape");
}

#[test]
fn verb_only_task_titles_are_enriched_from_the_capture() {
    assert_eq!(
        enrich_verb_only_task_title("attend", "Reminder: Annual meeting today 14:30", ""),
        "Attend annual meeting",
    );
    assert_eq!(
        enrich_verb_only_task_title("call", "", "Remind me to call the plumber tomorrow",),
        "Call the plumber",
    );
    assert_eq!(
        enrich_verb_only_task_title("send", "Send the invoice friday", ""),
        "Send the invoice",
    );
    assert_eq!(
        enrich_verb_only_task_title("pay", "Reminder: rent by friday", ""),
        "Pay rent",
        "trailing due noise (including the `by` preposition) is stripped"
    );
}

#[test]
fn normal_task_titles_and_non_verb_words_stay_untouched() {
    assert_eq!(
        enrich_verb_only_task_title("Email the studio", "Reminder: Annual meeting", ""),
        "Email the studio",
    );
    assert_eq!(
        enrich_verb_only_task_title("Wireframe review", "Reminder: Annual meeting", ""),
        "Wireframe review",
    );
    assert_eq!(
        enrich_verb_only_task_title("lunch", "Reminder: Annual meeting today", ""),
        "lunch",
        "single words outside the verb list are left alone",
    );
    assert_eq!(
        enrich_verb_only_task_title("attend", "attend", ""),
        "attend",
        "nothing to enrich without a distinct object phrase",
    );
    assert_eq!(
        enrich_verb_only_task_title("attend", "", ""),
        "attend",
        "an empty capture context never invents an object",
    );
}

#[tokio::test]
async fn voice_capture_without_speech_gets_an_honest_label() {
    let input = CapturePipelineInput {
        capture_id: "cap-voice".to_owned(),
        text: String::new(),
        image_path: None,
        audio_path: Some("/recordings/memo.wav".to_owned()),

        cancellation: None,

        ..Default::default()
    };
    let extraction = LlmExtraction {
        keep_image: true,
        discard_reason: None,
        title: "Essencia settings screen".to_owned(),
        summary: "A screenshot of the settings window.".to_owned(),
        tags: Vec::new(),
        extracted_tasks: Vec::new(),
    };
    let output = from_extraction(&input, extraction, None, "", fixed_now()).await;
    assert_eq!(output.title, VOICE_NO_SPEECH_LABEL);
    assert_eq!(output.summary, VOICE_NO_SPEECH_LABEL);
    assert_eq!(output.transcript, None);
    assert_eq!(output.ai_status, AI_STATUS_COMPLETED);
}

#[test]
fn blank_voice_fallback_is_honest_too() {
    let input = CapturePipelineInput {
        capture_id: "cap-voice-fb".to_owned(),
        audio_path: Some("/recordings/memo.wav".to_owned()),
        ..CapturePipelineInput::default()
    };
    let output = fallback_output(&input, "", None, fixed_now());
    assert_eq!(output.title, VOICE_NO_SPEECH_LABEL);
    assert_eq!(output.summary, VOICE_NO_SPEECH_LABEL);
}

#[test]
fn bracket_only_fallback_transcript_is_treated_as_no_speech() {
    let input = CapturePipelineInput {
        capture_id: "cap-voice-music-fb".to_owned(),
        audio_path: Some("/recordings/memo.wav".to_owned()),
        ..CapturePipelineInput::default()
    };
    let output = fallback_output(&input, "[Music]", Some("[Music]".to_owned()), fixed_now());
    assert_eq!(output.title, VOICE_NO_SPEECH_LABEL);
    assert_eq!(output.summary, VOICE_NO_SPEECH_LABEL);
}

#[tokio::test]
async fn bare_verb_llm_task_is_enriched_through_the_pipeline() {
    let input = CapturePipelineInput {
        capture_id: "cap-verb".to_owned(),
        text: "Reminder: Annual meeting today 14:30".to_owned(),
        ..CapturePipelineInput::default()
    };
    let extraction = LlmExtraction {
        keep_image: true,
        discard_reason: None,
        title: "Annual meeting".to_owned(),
        summary: "Annual meeting today at 14:30.".to_owned(),
        tags: Vec::new(),
        extracted_tasks: vec![ExtractedTaskCandidate {
            title: "attend".to_owned(),
            due_text: Some("today 14:30".to_owned()),
        }],
    };
    let output = from_extraction(&input, extraction, None, input.text.as_str(), fixed_now()).await;
    assert_eq!(output.extracted_tasks.len(), 1);
    assert_eq!(output.extracted_tasks[0].title, "Attend annual meeting");
    assert_eq!(
        output.extracted_tasks[0].due_at.as_deref(),
        Some("2026-12-07T14:30:00"),
        "enrichment must not disturb the resolved due date"
    );
}

#[test]
fn narrator_prefixes_are_stripped_from_model_fields() {
    // Mirror of mobile's strip_narrator_prefix cases (ADR-0098 v5).
    assert_eq!(
        strip_narrator_prefix("User requests to call the dentist tomorrow."),
        "Call the dentist tomorrow."
    );
    assert_eq!(
        strip_narrator_prefix("The user wants to buy milk today."),
        "Buy milk today."
    );
    assert_eq!(
        strip_narrator_prefix("User missed the dentist yesterday and needs to rebook."),
        "Missed the dentist yesterday and needs to rebook."
    );
    assert_eq!(
        strip_narrator_prefix("Remind user to purchase sweets for their girlfriend."),
        "Remind me to purchase sweets for their girlfriend."
    );
    // Untouched: ordinary field text and bare words.
    assert_eq!(
        strip_narrator_prefix("Call the dentist tomorrow."),
        "Call the dentist tomorrow."
    );
    assert_eq!(strip_narrator_prefix("User"), "User");
}

#[tokio::test]
async fn narrator_voice_is_stripped_from_extraction_fields() {
    let input = CapturePipelineInput {
        capture_id: "cap-narrator".to_owned(),
        text: "Call the dentist tomorrow".to_owned(),
        ..CapturePipelineInput::default()
    };
    let extraction = LlmExtraction {
        keep_image: true,
        discard_reason: None,
        title: "User requests to call the dentist tomorrow".to_owned(),
        summary: "The user wants to call the dentist tomorrow.".to_owned(),
        tags: Vec::new(),
        extracted_tasks: vec![ExtractedTaskCandidate {
            title: "Remind user to call the dentist tomorrow".to_owned(),
            due_text: Some("tomorrow 09:00".to_owned()),
        }],
    };
    let output = from_extraction(&input, extraction, None, input.text.as_str(), fixed_now()).await;
    assert_eq!(output.title, "Call the dentist tomorrow");
    assert_eq!(output.summary, "Call the dentist tomorrow.");
    assert_eq!(output.extracted_tasks.len(), 1);
    assert_eq!(
        output.extracted_tasks[0].title,
        "Remind me to call the dentist tomorrow"
    );
}

#[test]
fn shopping_list_tasks_collapse_into_one_combined_task() {
    let candidates = vec![
        ExtractedTaskCandidate {
            title: "Get milk".to_owned(),
            due_text: Some("tomorrow 09:00".to_owned()),
        },
        ExtractedTaskCandidate {
            title: "Get eggs".to_owned(),
            due_text: Some("tomorrow 09:00".to_owned()),
        },
        ExtractedTaskCandidate {
            title: "Get bread".to_owned(),
            due_text: Some("tomorrow 09:00".to_owned()),
        },
        ExtractedTaskCandidate {
            title: "Get coffee".to_owned(),
            due_text: Some("tomorrow 09:00".to_owned()),
        },
    ];
    let tasks = collapse_repeated_list_tasks(&tasks_from_candidates(&candidates, fixed_now()));
    assert_eq!(tasks.len(), 1, "one errand, one task");
    assert_eq!(tasks[0].title, "Get milk, eggs, bread, coffee");
    assert_eq!(tasks[0].due_label, "Tomorrow 09:00");
    assert_eq!(tasks[0].due_at.as_deref(), Some("2026-12-08T09:00:00"));
    assert_eq!(tasks[0].status, ServiceTaskStatus::Upcoming);
}

#[test]
fn multi_word_list_verb_groups_undated_items_and_deduplicates() {
    let candidates = vec![
        ExtractedTaskCandidate {
            title: "Pick up the passports".to_owned(),
            due_text: None,
        },
        ExtractedTaskCandidate {
            title: "pick up batteries".to_owned(),
            due_text: None,
        },
        ExtractedTaskCandidate {
            title: "Pick up the passports.".to_owned(),
            due_text: None,
        },
    ];
    let tasks = collapse_repeated_list_tasks(&tasks_from_candidates(&candidates, fixed_now()));
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].title, "Pick up the passports, batteries");
    assert_eq!(tasks[0].due_label, NO_DUE_LABEL);
    assert_eq!(tasks[0].due_at, None);
}

#[test]
fn tasks_with_different_verbs_stay_separate() {
    let candidates = vec![
        ExtractedTaskCandidate {
            title: "Get milk".to_owned(),
            due_text: Some("tomorrow".to_owned()),
        },
        ExtractedTaskCandidate {
            title: "Buy eggs".to_owned(),
            due_text: Some("tomorrow".to_owned()),
        },
        ExtractedTaskCandidate {
            title: "Pack the suitcase".to_owned(),
            due_text: Some("tomorrow".to_owned()),
        },
        ExtractedTaskCandidate {
            title: "Water the plants".to_owned(),
            due_text: Some("tomorrow".to_owned()),
        },
    ];
    let tasks = collapse_repeated_list_tasks(&tasks_from_candidates(&candidates, fixed_now()));
    assert_eq!(
        tasks.len(),
        4,
        "distinct verbs and non-list verbs are never merged"
    );
    assert_eq!(tasks[0].title, "Get milk");
    assert_eq!(tasks[1].title, "Buy eggs");
    assert_eq!(tasks[2].title, "Pack the suitcase");
    assert_eq!(tasks[3].title, "Water the plants");
}

#[test]
fn tasks_with_different_due_texts_stay_separate() {
    let candidates = vec![
        ExtractedTaskCandidate {
            title: "Get milk".to_owned(),
            due_text: Some("today 14:00".to_owned()),
        },
        ExtractedTaskCandidate {
            title: "Get eggs".to_owned(),
            due_text: Some("tomorrow 09:00".to_owned()),
        },
        ExtractedTaskCandidate {
            title: "Get bread".to_owned(),
            due_text: Some("today 14:00".to_owned()),
        },
        ExtractedTaskCandidate {
            title: "get coffee".to_owned(),
            due_text: None,
        },
    ];
    let tasks = collapse_repeated_list_tasks(&tasks_from_candidates(&candidates, fixed_now()));
    assert_eq!(tasks.len(), 3, "each distinct due text is its own group");
    assert_eq!(tasks[0].title, "Get milk, bread");
    assert_eq!(tasks[0].due_at.as_deref(), Some("2026-12-07T14:00:00"));
    assert_eq!(tasks[1].title, "Get eggs");
    assert_eq!(tasks[1].due_at.as_deref(), Some("2026-12-08T09:00:00"));
    assert_eq!(
        tasks[2].title, "get coffee",
        "a single undated item is left untouched"
    );
}

#[test]
fn bare_list_verb_without_an_object_is_never_collapsed() {
    let candidates = vec![
        ExtractedTaskCandidate {
            title: "Get".to_owned(),
            due_text: None,
        },
        ExtractedTaskCandidate {
            title: "Get".to_owned(),
            due_text: None,
        },
    ];
    let tasks = collapse_repeated_list_tasks(&tasks_from_candidates(&candidates, fixed_now()));
    assert_eq!(
        tasks.len(),
        2,
        "an objectless verb invents no combined item"
    );
}

#[tokio::test]
async fn llm_shopping_list_groups_through_the_pipeline() {
    let input = CapturePipelineInput {
        capture_id: "cap-list".to_owned(),
        text: "Shopping list: milk, eggs, bread, coffee".to_owned(),
        ..CapturePipelineInput::default()
    };
    let extraction = LlmExtraction {
        keep_image: true,
        discard_reason: None,
        title: "Shopping list".to_owned(),
        summary: "Buy milk, eggs, bread, coffee.".to_owned(),
        tags: Vec::new(),
        extracted_tasks: vec![
            ExtractedTaskCandidate {
                title: "Get milk".to_owned(),
                due_text: None,
            },
            ExtractedTaskCandidate {
                title: "Get eggs".to_owned(),
                due_text: None,
            },
            ExtractedTaskCandidate {
                title: "Get bread".to_owned(),
                due_text: None,
            },
            ExtractedTaskCandidate {
                title: "Get coffee".to_owned(),
                due_text: None,
            },
        ],
    };
    let output = from_extraction(&input, extraction, None, input.text.as_str(), fixed_now()).await;
    assert_eq!(output.extracted_tasks.len(), 1);
    assert_eq!(
        output.extracted_tasks[0].title,
        "Get milk, eggs, bread, coffee"
    );
    assert!(
        output.summary.contains("milk, eggs, bread, coffee"),
        "the itemized list stays in the summary"
    );
    assert!(output.body.contains("milk, eggs, bread, coffee"));
}

#[test]
fn pre_llm_non_speech_gate_matches_acceptance_cases() {
    for text in [
        "[Music]",
        "[BLANK_AUDIO]",
        "[silence]",
        "[music playing]",
        "  [Music] \n\t[silence]  ",
    ] {
        assert!(is_bracket_only_non_speech(text), "{text}");
        let extraction = pre_llm_non_speech_extraction(text, false)
            .expect("bracket-only text without image short-circuits");
        assert_eq!(extraction.title, "No speech detected");
        assert_eq!(extraction.summary, "No speech was detected in the audio.");
        assert!(extraction.tags.is_empty());
        assert!(extraction.extracted_tasks.is_empty());
        assert!(!extraction.keep_image);
        assert_eq!(extraction.discard_reason, None);
        assert!(
            pre_llm_non_speech_extraction(text, true).is_none(),
            "an attached image still runs the vision pipeline"
        );
    }
    for text in [
        "e6d4-0638",
        "[Music] call mom",
        "[music playing] call mom",
        "call mom",
        "",
    ] {
        assert!(!is_bracket_only_non_speech(text), "{text}");
        assert!(
            pre_llm_non_speech_extraction(text, false).is_none(),
            "{text}"
        );
    }
}

#[tokio::test]
async fn bracket_only_text_short_circuits_before_llm_call() {
    let processor = LocalAiProcessor {
        config: AiConfig {
            llm_base_url: "http://127.0.0.1:1/v1".to_owned(),
            ..AiConfig::default()
        },
    };
    let input = CapturePipelineInput {
        capture_id: "cap-music".to_owned(),
        text: "[Music]".to_owned(),
        ..CapturePipelineInput::default()
    };
    let output = processor.process(input).await;
    assert_eq!(output.ai_status, AI_STATUS_COMPLETED);
    assert_eq!(output.title, "No speech detected");
    assert_eq!(output.summary, "No speech was detected in the audio.");
    assert!(output.tags.is_empty());
    assert!(output.extracted_tasks.is_empty());
    assert_eq!(output.image_asset, None);
    assert!(!output.ai_discarded_image);
}

/// Shared tape-gate fixture: a mock LLM endpoint that counts every request,
/// so the "zero LLM calls" pins are exact instead of inferred from an
/// unreachable URL. The `{}` reply fails classify/reduce parsing (both fail
/// open), which is enough to prove a request was made — or that none was.
fn counting_mock_endpoint(calls: Arc<AtomicUsize>) -> String {
    spawn_mock_endpoint(Arc::new(move |_request: String| {
        calls.fetch_add(1, Ordering::SeqCst);
        chat_body("{}")
    }))
}

#[tokio::test]
async fn bracket_only_tape_falls_back_with_zero_llm_calls() {
    let calls = Arc::new(AtomicUsize::new(0));
    let processor = LocalAiProcessor {
        config: AiConfig {
            llm_base_url: counting_mock_endpoint(Arc::clone(&calls)),
            ..AiConfig::default()
        },
    };
    let input = CapturePipelineInput {
        capture_id: "cap-blank-tape".to_owned(),
        text: String::new(),
        audio_path: Some("/nonexistent/silent-tape.wav".to_owned()),
        is_meeting: true,
        // Whisper never runs: the stored transcript is reused verbatim.
        existing_transcript: Some("[BLANK_AUDIO]".to_owned()),
        ..CapturePipelineInput::default()
    };
    let output = processor.process(input).await;
    assert_eq!(output.ai_status, AI_STATUS_FALLBACK);
    assert_eq!(
        output.transcript, None,
        "the bracket marker never becomes a transcript"
    );
    assert_eq!(output.tags, vec![TAPE_TAG.to_owned()]);
    assert_eq!(output.title, VOICE_NO_SPEECH_LABEL);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "the bracket-only gate fires before any LLM call"
    );
}

#[tokio::test]
async fn timestamped_bracket_only_tape_keeps_body_markers() {
    let calls = Arc::new(AtomicUsize::new(0));
    let processor = LocalAiProcessor {
        config: AiConfig {
            llm_base_url: counting_mock_endpoint(Arc::clone(&calls)),
            ..AiConfig::default()
        },
    };
    let input = CapturePipelineInput {
        capture_id: "cap-marker-tape".to_owned(),
        text: "[00:14]\n[00:39]".to_owned(),
        is_meeting: true,
        existing_transcript: Some("[00:00] [music playing]".to_owned()),
        ..CapturePipelineInput::default()
    };
    let output = processor.process(input).await;
    assert_eq!(
        output.body, "[00:14]\n[00:39]",
        "the user's markers stay verbatim"
    );
    assert_eq!(
        output.title, "Tape",
        "a marker-only body still titles from the fallback"
    );
    assert_eq!(output.transcript, None);
    assert_eq!(output.tags, vec![TAPE_TAG.to_owned()]);
    assert_eq!(output.ai_status, AI_STATUS_FALLBACK);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn spoken_words_after_a_marker_still_run_map_reduce() {
    let calls = Arc::new(AtomicUsize::new(0));
    let processor = LocalAiProcessor {
        config: AiConfig {
            llm_base_url: counting_mock_endpoint(Arc::clone(&calls)),
            ..AiConfig::default()
        },
    };
    let input = CapturePipelineInput {
        capture_id: "cap-spoken-tape".to_owned(),
        text: String::new(),
        is_meeting: true,
        existing_transcript: Some("[Music] actual spoken meeting words".to_owned()),
        ..CapturePipelineInput::default()
    };
    let output = processor.process(input).await;
    assert!(
        calls.load(Ordering::SeqCst) >= 1,
        "a real transcript must still reach the map-reduce pipeline (classify alone is one call)"
    );
    // The gate must not misfire: the spoken words stay the transcript.
    assert_eq!(
        output.transcript.as_deref(),
        Some("[Music] actual spoken meeting words")
    );
}

/// 46 s of digital silence at 16 kHz (16-bit mono PCM) — past
/// CHUNKED_THRESHOLD_MS so the chunked path runs; every 500 ms sub-window
/// is silent, so whisper is never called and the joined transcript is
/// Ok("") — which the pipeline must normalize to None.
fn silent_wav_16bit(total_samples: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&((36 + total_samples * 2) as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
    bytes.extend_from_slice(&16000u32.to_le_bytes()); // sample rate
    bytes.extend_from_slice(&32000u32.to_le_bytes()); // byte rate
    bytes.extend_from_slice(&2u16.to_le_bytes()); // block align
    bytes.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(total_samples as u32 * 2).to_le_bytes());
    bytes.extend(std::iter::repeat_n(0u8, total_samples * 2));
    bytes
}

#[tokio::test]
async fn silent_long_tape_stores_no_transcript_and_labels_no_speech() {
    let wav_path =
        std::env::temp_dir().join(format!("essencia-silent-tape-{}.wav", std::process::id()));
    tokio::fs::write(&wav_path, silent_wav_16bit(46 * 16_000))
        .await
        .expect("silent wav fixture");
    let calls = Arc::new(AtomicUsize::new(0));
    let processor = LocalAiProcessor {
        config: AiConfig {
            llm_base_url: counting_mock_endpoint(Arc::clone(&calls)),
            ..AiConfig::default()
        },
    };
    let input = CapturePipelineInput {
        capture_id: "cap-silent-tape".to_owned(),
        text: String::new(),
        audio_path: Some(wav_path.to_str().expect("utf-8 path").to_owned()),
        is_meeting: true,
        ..CapturePipelineInput::default()
    };
    let output = processor.process(input).await;
    assert_eq!(
        output.transcript, None,
        "an empty chunked transcript must not store Some(\"\")"
    );
    assert_eq!(output.title, VOICE_NO_SPEECH_LABEL);
    assert_eq!(output.ai_status, AI_STATUS_FALLBACK);
    assert_eq!(output.tags, vec![TAPE_TAG.to_owned()]);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "a silent tape with no transcript never reaches the LLM"
    );
    let _ = tokio::fs::remove_file(&wav_path).await;
}

#[test]
fn deterministic_trailing_period_is_added_when_missing() {
    assert_eq!(ensure_trailing_period("Buy milk"), "Buy milk.");
    assert_eq!(ensure_trailing_period("Buy milk."), "Buy milk.");
    assert_eq!(ensure_trailing_period("What time?"), "What time?");
    assert_eq!(ensure_trailing_period("Wow!"), "Wow!");
    assert_eq!(ensure_trailing_period("  "), "");
}

#[test]
fn invalid_filler_and_invalid_due_dates_drop_to_no_due() {
    for raw in [
        "now",
        "immediately",
        "later",
        "someday",
        "soon",
        "asap",
        "RIGHT NOW",
        "none",
        "None",
        "null",
        "N/A",
        "unspecified",
        "2026-02-30",
        "2026-13-45",
        "Feb 30",
        "tomorrow 25:00",
    ] {
        assert_eq!(
            sanitize_due_text(Some(raw), fixed_now()),
            None,
            "filler/invalid due_text must drop: {raw}"
        );
        let candidates = vec![ExtractedTaskCandidate {
            title: "Call the plumber".to_owned(),
            due_text: Some(raw.to_owned()),
        }];
        let tasks = tasks_from_candidates(&candidates, fixed_now());
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].due_at, None, "{raw}");
        assert_eq!(tasks[0].due_label, NO_DUE_LABEL, "{raw}");
    }
    assert_eq!(
        sanitize_due_text(Some("tomorrow 14:00"), fixed_now()).as_deref(),
        Some("tomorrow 14:00")
    );
    let valid = tasks_from_candidates(
        &[ExtractedTaskCandidate {
            title: "Call the plumber".to_owned(),
            due_text: Some("tomorrow 14:00".to_owned()),
        }],
        fixed_now(),
    );
    assert_eq!(valid[0].due_at.as_deref(), Some("2026-12-08T14:00:00"));
}

#[test]
fn plausible_natural_due_phrases_are_preserved() {
    for raw in [
        "after work",
        "this week",
        "every day at 8am and 8pm",
        "Dec 20 at 5pm",
        "next friday morning",
        "tomorrow 7:30 AM",
        "tomorrow 9 p.m.",
    ] {
        assert_eq!(
            sanitize_due_text(Some(raw), fixed_now()).as_deref(),
            Some(raw),
            "plausible natural due phrase must be preserved: {raw}"
        );
        let tasks = tasks_from_candidates(
            &[ExtractedTaskCandidate {
                title: "Call the plumber".to_owned(),
                due_text: Some(raw.to_owned()),
            }],
            fixed_now(),
        );
        assert_eq!(tasks.len(), 1, "{raw}");
        if parse_due_input(raw, fixed_now()).is_none() {
            assert_eq!(tasks[0].due_label, raw, "{raw}");
            assert_eq!(tasks[0].due_at, None, "{raw}");
        }
    }
}

#[test]
fn sanitize_due_text_requires_temporal_cue() {
    let now = fixed_now();
    for rejected in [
        "about the card",
        "14 Rosewood Lane",
        "None stated",
        "Snapdragon 7s",
        "p99 dropped from 18ms to 2.4ms",
        "not specified",
        "tbd",
        "unknown",
    ] {
        assert_eq!(
            sanitize_due_text(Some(rejected), now),
            None,
            "non-temporal due_text must drop: {rejected}"
        );
    }
    for preserved in [
        "tomorrow morning",
        "Friday 14:30",
        "Dec 20 at 5pm",
        "23/04",
        "after work",
        "6pm",
    ] {
        assert_eq!(
            sanitize_due_text(Some(preserved), now).as_deref(),
            Some(preserved),
            "temporal due phrase must be preserved: {preserved}"
        );
    }
}

#[test]
fn capture_meta_tasks_are_filtered() {
    for dropped in [
        "Save this booking confirmation",
        "Save this homescreen widget layout",
        "Keep this note",
        "Bookmark this page",
        "Check this out",
    ] {
        assert!(is_capture_meta_task(dropped), "{dropped}");
    }
    for preserved in [
        "Save the Q4 report and email Sarah",
        "Save this link for later review",
        "Book train to Cork",
    ] {
        assert!(!is_capture_meta_task(preserved), "{preserved}");
    }
}

#[tokio::test]
async fn voice_with_music_transcript_and_no_image_clears_tags_and_tasks() {
    let input = CapturePipelineInput {
        capture_id: "cap-voice-music".to_owned(),
        text: String::new(),
        image_path: None,
        audio_path: Some("/tmp/voice.wav".to_owned()),

        cancellation: None,

        ..Default::default()
    };
    let extraction = LlmExtraction {
        keep_image: true,
        discard_reason: None,
        title: "Screen description".to_owned(),
        summary: "Screenshot summary.".to_owned(),
        tags: vec!["day-trip".to_owned(), "night-shift".to_owned()],
        extracted_tasks: vec![ExtractedTaskCandidate {
            title: "Book the venue".to_owned(),
            due_text: None,
        }],
    };
    let out = from_extraction(
        &input,
        extraction,
        Some("[Music]".to_owned()),
        "[Music]",
        fixed_now(),
    )
    .await;
    assert_eq!(out.title, VOICE_NO_SPEECH_LABEL);
    assert_eq!(out.summary, VOICE_NO_SPEECH_LABEL);
    assert!(out.tags.is_empty());
    assert!(out.extracted_tasks.is_empty());
}

#[tokio::test]
async fn voice_with_music_transcript_and_useful_image_preserves_extraction() {
    let input = CapturePipelineInput {
        capture_id: "cap-voice-img".to_owned(),
        text: String::new(),
        image_path: Some("/tmp/useful-shot.png".to_owned()),
        audio_path: Some("/tmp/voice.wav".to_owned()),

        cancellation: None,

        ..Default::default()
    };
    let extraction = LlmExtraction {
        keep_image: true,
        discard_reason: None,
        title: "Screen description".to_owned(),
        summary: "Screenshot summary.".to_owned(),
        tags: vec!["day-trip".to_owned(), "night-shift".to_owned()],
        extracted_tasks: vec![ExtractedTaskCandidate {
            title: "Book the venue".to_owned(),
            due_text: None,
        }],
    };
    let out = from_extraction(
        &input,
        extraction,
        Some("[Music]".to_owned()),
        "[Music]",
        fixed_now(),
    )
    .await;
    assert_eq!(out.title, "Screen description");
    assert_eq!(out.summary, "Screenshot summary.");
    assert_eq!(out.tags, vec!["day-trip", "night-shift"]);
    assert_eq!(out.extracted_tasks.len(), 1);
    assert_eq!(out.extracted_tasks[0].title, "Book the venue");
    assert_eq!(out.image_asset.as_deref(), Some("/tmp/useful-shot.png"));
}

#[test]
fn compound_hyphenated_and_topical_tags_are_preserved() {
    let raw: Vec<String> = [
        "day-trip",
        "night-shift",
        "task",
        "reminder",
        "today",
        "app",
        "extraction",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(
        normalize_capture_tags(&raw),
        vec!["day-trip", "night-shift", "task", "reminder"]
    );
}

#[test]
fn alphanumeric_topical_tags_survive_while_numbers_and_times_drop() {
    let raw: Vec<String> = [
        "q3",
        "4b",
        "e6d4",
        "123",
        "14:00",
        "5pm",
        "2026-12-18",
        "12/25",
        "Monday",
        "today",
        "app",
        "q3",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(normalize_capture_tags(&raw), vec!["q3", "4b", "e6d4"]);
}

#[test]
fn tags_normalize_filter_dedupe_and_cap_at_four() {
    let raw: Vec<String> = [
        "#Design",
        " STUDIO ",
        "design",
        "today",
        "Monday",
        "14:00",
        "2026-12-07",
        "app",
        "essencia",
        "screenshot",
        "note",
        "text",
        "time",
        "Work",
        "Home",
        "Friends",
        "Extra",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(
        normalize_capture_tags(&raw),
        vec!["design", "studio", "work", "home"]
    );
    let multiword = vec![
        "Plant Care".to_owned(),
        "plant care".to_owned(),
        "#PLANT-CARE".to_owned(),
    ];
    assert_eq!(normalize_capture_tags(&multiword), vec!["plant-care"]);
}

#[tokio::test]
async fn extraction_post_processing_adds_period_and_filters_tags() {
    let input = CapturePipelineInput {
        capture_id: "cap-post".to_owned(),
        text: "buy coffee tomorrow".to_owned(),
        ..CapturePipelineInput::default()
    };
    let extraction = LlmExtraction {
        keep_image: true,
        discard_reason: None,
        title: "Buy coffee".to_owned(),
        summary: "Buy coffee tomorrow".to_owned(),
        tags: vec![
            "today".to_owned(),
            "Coffee".to_owned(),
            "Shopping".to_owned(),
            "Errands".to_owned(),
            "Home".to_owned(),
            "Extra".to_owned(),
        ],
        extracted_tasks: vec![ExtractedTaskCandidate {
            title: "Buy coffee".to_owned(),
            due_text: Some("later".to_owned()),
        }],
    };
    let output = from_extraction(&input, extraction, None, input.text.as_str(), fixed_now()).await;
    assert_eq!(output.summary, "Buy coffee tomorrow.");
    assert_eq!(output.tags, vec!["coffee", "shopping", "errands", "home"]);
    assert_eq!(output.extracted_tasks.len(), 1);
    assert_eq!(output.extracted_tasks[0].due_at, None);
    assert_eq!(output.extracted_tasks[0].due_label, NO_DUE_LABEL);
}

#[test]
fn whisper_ocr_hint_cleans_dedupes_and_clamps_on_word_boundaries() {
    assert_eq!(whisper_ocr_hint(""), None);
    assert_eq!(
        whisper_ocr_hint("   \n\t "),
        None,
        "blank OCR never seeds ASR"
    );

    assert_eq!(
        whisper_ocr_hint("Buy milk\n\n Eggs\nbread  "),
        Some("Buy milk Eggs bread".to_owned()),
        "newlines collapse to single spaces"
    );
    assert_eq!(
        whisper_ocr_hint("Buy milk\nBuy milk\nEggs"),
        Some("Buy milk Eggs".to_owned()),
        "repeated lines and tokens are deduplicated"
    );

    let words: Vec<String> = (0..40).map(|i| format!("token{i:02}")).collect();
    let long_text = words.join(" ");
    let hint = whisper_ocr_hint(&long_text).expect("long OCR clamps to a hint");
    assert!(hint.chars().count() <= WHISPER_OCR_HINT_MAX_CHARS);
    assert!(
        hint.ends_with("token20"),
        "clamped on a word boundary: {hint}"
    );
    assert!(
        !hint.contains("token21"),
        "words past the clamp are dropped"
    );

    // A single oversized word cannot fit the clamp: nothing remains, so
    // no hint (strict word-boundary clamp, never a truncated token).
    let huge = "x".repeat(WHISPER_OCR_HINT_MAX_CHARS + 50);
    assert_eq!(whisper_ocr_hint(&huge), None);
}

fn whisper_speech_wav() -> Vec<u8> {
    let samples: Vec<i16> = (0..1600)
        .map(|i| if i % 2 == 0 { 8192 } else { -8192 })
        .collect();
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&((36 + samples.len() * 2) as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&16000u32.to_le_bytes());
    bytes.extend_from_slice(&32000u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&((samples.len() * 2) as u32).to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    bytes
}

/// Spawn a mock HTTP endpoint on a thread: each request body goes
/// through `on_request`, whose returned string is the JSON response.
fn spawn_mock_endpoint(on_request: Arc<dyn Fn(String) -> String + Send + Sync>) -> String {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock endpoint");
    let addr = listener.local_addr().expect("mock addr");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = Vec::new();
            let mut chunk = [0_u8; 8192];
            let mut expected: Option<usize> = None;
            loop {
                let read = stream.read(&mut chunk).unwrap_or(0);
                if read == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..read]);
                if expected.is_none()
                    && let Some(headers_end) =
                        buf.windows(4).position(|window| window == b"\r\n\r\n")
                {
                    let head = String::from_utf8_lossy(&buf[..headers_end]).to_string();
                    let body_len = head
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    expected = Some(headers_end + 4 + body_len);
                }
                if expected.is_some_and(|total| buf.len() >= total) {
                    break;
                }
            }
            let body = on_request(String::from_utf8_lossy(&buf).to_string());
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    format!("http://{addr}")
}

fn chat_body(content: &str) -> String {
    serde_json::json!({ "choices": [{ "message": { "content": content } }] }).to_string()
}

fn write_capture_media(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir();
    let image = dir.join(format!("essencia-vision-{tag}-{}.png", std::process::id()));
    let audio = dir.join(format!("essencia-vision-{tag}-{}.wav", std::process::id()));
    std::fs::write(&image, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).expect("png fixture");
    std::fs::write(&audio, whisper_speech_wav()).expect("wav fixture");
    (image, audio)
}

#[tokio::test]
async fn multimodal_useful_content_runs_vision_gate_first_and_seeds_whisper() {
    let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let prompts: Arc<Mutex<Vec<bool>>> = Arc::new(Mutex::new(Vec::new()));

    let gate_handler = {
        let events = Arc::clone(&events);
        move |_request: String| {
            events
                .lock()
                .expect("events")
                .push("vision-gate".to_owned());
            chat_body(
                &serde_json::json!({
                    "screen_type": "useful_content",
                    "discard_reason": null,
                    "ocr_text": "Buy milk eggs bread",
                    "scene": "A handwritten list."
                })
                .to_string(),
            )
        }
    };
    let stage2_handler = {
        let events = Arc::clone(&events);
        move |_request: String| {
            events.lock().expect("events").push("stage2".to_owned());
            chat_body(
                &serde_json::json!({
                    "title": "Buy milk eggs bread",
                    "summary": "Buy milk, eggs, and bread.",
                    "tags": ["shopping"],
                    "extracted_tasks": []
                })
                .to_string(),
            )
        }
    };
    let llm_url = spawn_mock_endpoint(Arc::new(move |request: String| {
        if request.contains("\"image_url\"") {
            gate_handler(request)
        } else {
            stage2_handler(request)
        }
    }));
    let whisper_url = spawn_mock_endpoint(Arc::new({
        let events = Arc::clone(&events);
        let prompts = Arc::clone(&prompts);
        move |request: String| {
            events.lock().expect("events").push("whisper".to_owned());
            prompts
                .lock()
                .expect("prompts")
                .push(request.contains("name=\"prompt\""));
            serde_json::json!({ "text": "and eggs tomorrow" }).to_string()
        }
    }));

    let (image, audio) = write_capture_media("seeded");
    let processor = LocalAiProcessor {
        config: AiConfig {
            llm_base_url: format!("{llm_url}/v1"),
            whisper_base_url: format!("{whisper_url}/v1"),
            ..AiConfig::default()
        },
    };
    let output = processor
        .process(CapturePipelineInput {
            capture_id: "cap-seeded".to_owned(),
            text: "Buy milk".to_owned(),
            image_path: Some(image.to_str().expect("utf-8").to_owned()),
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),

            cancellation: None,

            ..Default::default()
        })
        .await;
    let _ = std::fs::remove_file(&image);
    let _ = std::fs::remove_file(&audio);

    assert_eq!(
        *events.lock().expect("events"),
        ["vision-gate", "whisper", "stage2"],
        "Stage 1 runs ahead of Whisper, Whisper ahead of Stage 2"
    );
    assert_eq!(
        *prompts.lock().expect("prompts"),
        [true],
        "OCR text seeds Whisper"
    );
    assert_eq!(output.ai_status, AI_STATUS_COMPLETED);
    assert_eq!(
        output.transcript.as_deref(),
        Some("and eggs tomorrow"),
        "seeded Whisper transcript flows through the pipeline"
    );
    assert!(
        output.image_asset.is_some(),
        "useful_content keeps the image"
    );
}

#[tokio::test]
async fn multimodal_lockscreen_stays_unseeded_and_user_intent_wins() {
    let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let prompts: Arc<Mutex<Vec<bool>>> = Arc::new(Mutex::new(Vec::new()));
    let stage2_requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let llm_url = spawn_mock_endpoint(Arc::new({
        let events = Arc::clone(&events);
        let stage2_requests = Arc::clone(&stage2_requests);
        move |request: String| {
            if request.contains("\"image_url\"") {
                events
                    .lock()
                    .expect("events")
                    .push("vision-gate".to_owned());
                chat_body(
                    &serde_json::json!({
                        "screen_type": "lockscreen",
                        "discard_reason": "Phone lockscreen",
                        "ocr_text": "12:30",
                        "scene": "A phone lock screen showing the time"
                    })
                    .to_string(),
                )
            } else {
                events.lock().expect("events").push("stage2".to_owned());
                stage2_requests
                    .lock()
                    .expect("stage2")
                    .push(request.clone());
                chat_body(
                    &serde_json::json!({
                        "title": "Save this screen",
                        "summary": "The user asked to save the screen.",
                        "tags": ["screen"],
                        "extracted_tasks": []
                    })
                    .to_string(),
                )
            }
        }
    }));
    let whisper_url = spawn_mock_endpoint(Arc::new({
        let events = Arc::clone(&events);
        let prompts = Arc::clone(&prompts);
        move |_request: String| {
            events.lock().expect("events").push("whisper".to_owned());
            prompts.lock().expect("prompts").push(false);
            serde_json::json!({ "text": "save this screen please" }).to_string()
        }
    }));

    let (image, audio) = write_capture_media("lockscreen");
    let processor = LocalAiProcessor {
        config: AiConfig {
            llm_base_url: format!("{llm_url}/v1"),
            whisper_base_url: format!("{whisper_url}/v1"),
            ..AiConfig::default()
        },
    };
    let output = processor
        .process(CapturePipelineInput {
            capture_id: "cap-lockscreen".to_owned(),
            text: "save this screen".to_owned(),
            image_path: Some(image.to_str().expect("utf-8").to_owned()),
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),

            cancellation: None,

            ..Default::default()
        })
        .await;
    let _ = std::fs::remove_file(&image);
    let _ = std::fs::remove_file(&audio);

    assert_eq!(
        *events.lock().expect("events"),
        ["vision-gate", "whisper", "stage2"]
    );
    assert_eq!(
        *prompts.lock().expect("prompts"),
        [false],
        "discard-class screens never seed Whisper"
    );
    assert_eq!(
        output.transcript.as_deref(),
        Some("save this screen please")
    );
    assert!(
        output.image_asset.is_some(),
        "user intent overrides the lockscreen discard"
    );
    let stage2 = stage2_requests.lock().expect("stage2").join("\n");
    assert!(
        stage2.contains("save this screen"),
        "utterance reaches Stage 2"
    );
    assert!(
        stage2.contains("Image text: 12:30"),
        "override folds the OCR into Stage 2: {stage2}"
    );
}

/// VoiceImage sanitization: a bracket-only non-speech utterance with an
/// attached image and no typed note becomes `""` for Stage 2; typed notes,
/// real utterances, and image-less captures pass through untouched.
#[test]
fn sanitize_stage2_utterance_drops_blank_audio_markers_for_image_captures() {
    assert_eq!(
        sanitize_stage2_utterance("", "[BLANK_AUDIO]", true),
        "",
        "blank-audio marker is sanitized away for image captures"
    );
    assert_eq!(
        sanitize_stage2_utterance("  ", "[Music] [BLANK_AUDIO]", true),
        "",
        "stacked markers sanitize too"
    );
    assert_eq!(
        sanitize_stage2_utterance("", "[BLANK_AUDIO]", false),
        "[BLANK_AUDIO]",
        "image-less captures keep the pre-LLM gate path"
    );
    assert_eq!(
        sanitize_stage2_utterance("save this", "[BLANK_AUDIO]", true),
        "[BLANK_AUDIO]",
        "a typed note is never sanitized away"
    );
    assert_eq!(
        sanitize_stage2_utterance("", "buy milk", true),
        "buy milk",
        "real utterances pass through"
    );
}

/// Whisper blank-audio marker with an attached image: Stage 2 must see a
/// clean image-only context — never the blank-audio marker.
#[tokio::test]
async fn blank_audio_with_kept_useful_image_sends_clean_image_only_stage2_context() {
    let stage2_requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let llm_url = spawn_mock_endpoint(Arc::new({
        let stage2_requests = Arc::clone(&stage2_requests);
        move |request: String| {
            if request.contains("\"image_url\"") {
                chat_body(
                    &serde_json::json!({
                        "screen_type": "useful_content",
                        "discard_reason": null,
                        "scene": "A packing checklist.",
                        "ocr_text": "Tent\nStove"
                    })
                    .to_string(),
                )
            } else {
                stage2_requests
                    .lock()
                    .expect("stage2")
                    .push(request.clone());
                chat_body(
                    &serde_json::json!({
                        "title": "Packing checklist",
                        "summary": "Tent and stove are on the packing list.",
                        "tags": ["packing"],
                        "extracted_tasks": []
                    })
                    .to_string(),
                )
            }
        }
    }));
    let whisper_url = spawn_mock_endpoint(Arc::new(|_request: String| {
        serde_json::json!({ "text": "[BLANK_AUDIO]" }).to_string()
    }));

    let (image, audio) = write_capture_media("blank-kept");
    let processor = LocalAiProcessor {
        config: AiConfig {
            llm_base_url: format!("{llm_url}/v1"),
            whisper_base_url: format!("{whisper_url}/v1"),
            ..AiConfig::default()
        },
    };
    let output = processor
        .process(CapturePipelineInput {
            capture_id: "cap-blank-kept".to_owned(),
            text: String::new(),
            image_path: Some(image.to_str().expect("utf-8").to_owned()),
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),

            cancellation: None,

            ..Default::default()
        })
        .await;
    let _ = std::fs::remove_file(&image);
    let _ = std::fs::remove_file(&audio);

    let stage2 = stage2_requests.lock().expect("stage2").join("\n");
    assert_eq!(
        stage2_requests.lock().expect("stage2").len(),
        1,
        "kept useful_content still runs exactly one Stage 2 call"
    );
    assert!(
        !stage2.contains("[BLANK_AUDIO]"),
        "sanitized Stage 2 context must not contain the blank-audio marker: {stage2}"
    );
    assert!(
        stage2.contains("Tent\nStove") || stage2.contains("Tent\\nStove"),
        "OCR context reaches Stage 2: {stage2}"
    );
    assert!(
        stage2.contains("A packing checklist."),
        "scene context reaches Stage 2: {stage2}"
    );
    assert_eq!(output.ai_status, AI_STATUS_COMPLETED);
    assert!(
        output.image_asset.is_some(),
        "useful_content keeps the image"
    );
    assert_eq!(
        output.transcript.as_deref(),
        None,
        "blank audio normalizes to no transcript, never fabricated speech"
    );
}

/// Whisper blank-audio marker over a discarded lockscreen: the empty
/// effective utterance short-circuits Stage 2 with the deterministic
/// discard extraction — no extra LLM call.
#[tokio::test]
async fn blank_audio_with_discarded_lockscreen_short_circuits_stage2() {
    let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let llm_url = spawn_mock_endpoint(Arc::new({
        let events = Arc::clone(&events);
        move |request: String| {
            if request.contains("\"image_url\"") {
                events
                    .lock()
                    .expect("events")
                    .push("vision-gate".to_owned());
                chat_body(
                    &serde_json::json!({
                        "screen_type": "lockscreen",
                        "discard_reason": "Phone lockscreen",
                        "scene": "A phone lock screen showing the time",
                        "ocr_text": "12:30"
                    })
                    .to_string(),
                )
            } else {
                events.lock().expect("events").push("stage2".to_owned());
                chat_body(
                    &serde_json::json!({
                        "title": "Should not happen",
                        "summary": "Stage 2 must not run.",
                        "tags": [],
                        "extracted_tasks": []
                    })
                    .to_string(),
                )
            }
        }
    }));
    let whisper_url = spawn_mock_endpoint(Arc::new({
        let events = Arc::clone(&events);
        move |_request: String| {
            events.lock().expect("events").push("whisper".to_owned());
            serde_json::json!({ "text": "[BLANK_AUDIO]" }).to_string()
        }
    }));

    let (image, audio) = write_capture_media("blank-discarded");
    let processor = LocalAiProcessor {
        config: AiConfig {
            llm_base_url: format!("{llm_url}/v1"),
            whisper_base_url: format!("{whisper_url}/v1"),
            ..AiConfig::default()
        },
    };
    let output = processor
        .process(CapturePipelineInput {
            capture_id: "cap-blank-discarded".to_owned(),
            text: String::new(),
            image_path: Some(image.to_str().expect("utf-8").to_owned()),
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),

            cancellation: None,

            ..Default::default()
        })
        .await;
    let _ = std::fs::remove_file(&image);
    let _ = std::fs::remove_file(&audio);

    assert_eq!(
        *events.lock().expect("events"),
        ["vision-gate", "whisper"],
        "discarded lockscreen with blank audio must skip Stage 2 entirely"
    );
    assert!(
        output.image_asset.is_none(),
        "lockscreen image is discarded"
    );
    assert!(output.ai_discarded_image);
    assert_eq!(
        output.transcript.as_deref(),
        None,
        "blank audio normalizes to no transcript, never fabricated speech"
    );
}

#[tokio::test]
async fn cancelled_pipeline_never_reaches_the_http_endpoints() {
    // Cooperative cancellation: a stopped job's shared flag is checked
    // before every LLM/Whisper call, so the mock endpoints record zero
    // requests and the pipeline short-circuits to the deterministic
    // fallback — which the runtime discards instead of committing.
    let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let url = spawn_mock_endpoint(Arc::new({
        let requests = Arc::clone(&requests);
        move |request: String| {
            requests.lock().expect("requests").push(request);
            serde_json::json!({ "choices": [{ "message": { "content": "{}" } }] }).to_string()
        }
    }));
    let processor = LocalAiProcessor {
        config: AiConfig {
            llm_base_url: format!("{url}/v1"),
            whisper_base_url: format!("{url}/v1"),
            ..AiConfig::default()
        },
    };
    let cancel = Arc::new(AtomicBool::new(false));
    cancel.store(true, Ordering::Release);
    let output = processor
        .process(CapturePipelineInput {
            capture_id: "cap-cancelled".to_owned(),
            text: "Buy milk tomorrow".to_owned(),
            image_path: None,
            audio_path: None,
            cancellation: Some(cancel),
            ..Default::default()
        })
        .await;
    assert_eq!(output.ai_status, AI_STATUS_FALLBACK);
    assert!(
        requests.lock().expect("requests").is_empty(),
        "a cancelled job issues no HTTP request"
    );

    // Control: the same endpoint IS reached when the job is not cancelled.
    processor
        .process(CapturePipelineInput {
            capture_id: "cap-live".to_owned(),
            text: "Buy milk tomorrow".to_owned(),
            image_path: None,
            audio_path: None,
            cancellation: None,
            ..Default::default()
        })
        .await;
    assert!(
        !requests.lock().expect("requests").is_empty(),
        "an uncancelled job reaches the endpoint"
    );
}

// ---- Tape Mode slice 1: scripted classifier + Map-Reduce runs ----

/// Scripted tape endpoint: classify → (map)* → reduce, recording every raw
/// request so tests can assert prompt variants, marker injection, and the
/// fail-open classifier path.
fn spawn_tape_endpoint(
    requests: Arc<Mutex<Vec<String>>>,
    classify: &str,
    map: &str,
    reduce: &str,
) -> String {
    let classify = classify.to_owned();
    let map = map.to_owned();
    let reduce = reduce.to_owned();
    spawn_mock_endpoint(Arc::new(move |request: String| {
        requests.lock().expect("requests").push(request.clone());
        let reply = if request.contains("Classify one recording transcript") {
            classify.clone()
        } else if request.contains("Summarize one chunk") {
            map.clone()
        } else {
            reduce.clone()
        };
        chat_body(&reply)
    }))
}

fn write_tape_wav(tag: &str) -> std::path::PathBuf {
    let audio =
        std::env::temp_dir().join(format!("essencia-tape-{tag}-{}.wav", std::process::id()));
    std::fs::write(&audio, whisper_speech_wav()).expect("wav fixture");
    audio
}

fn tape_processor(llm_url: String, whisper_url: String) -> LocalAiProcessor {
    LocalAiProcessor {
        config: AiConfig {
            llm_base_url: format!("{llm_url}/v1"),
            whisper_base_url: format!("{whisper_url}/v1"),
            ..AiConfig::default()
        },
    }
}

#[tokio::test]
async fn tape_lecture_routing_uses_lecture_prompts_and_key_concepts_heading() {
    let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let llm_url = spawn_tape_endpoint(
        Arc::clone(&requests),
        r#"{"kind":"lecture"}"#,
        r#"{"summary":"unused","key_points":[],"open_items":[],"tasks":[]}"#,
        &serde_json::json!({
            "title": "Photosynthesis basics",
            "overview": "A lecture on photosynthesis.",
            "key_points": ["Light drives the light reactions"],
            "highlights": ["The Calvin cycle fixes carbon"],
            "open_items": [],
            "tags": ["meeting", "biology"],
            "tasks": [],
        })
        .to_string(),
    );
    let whisper_url = spawn_mock_endpoint(Arc::new(|_request: String| {
        serde_json::json!({
            "text": "[00:41] Today we cover photosynthesis. Plants convert light into energy."
        })
        .to_string()
    }));
    let audio = write_tape_wav("lecture");
    let output = tape_processor(llm_url, whisper_url)
        .process(CapturePipelineInput {
            capture_id: "cap-tape-lecture".to_owned(),
            text: "[00:41] lecture note".to_owned(),
            image_path: None,
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            cancellation: None,
            is_meeting: true,
            existing_transcript: None,
            progress: None,
            tape_kind_override: None,
            tape_diarization_enabled: false,
            diarization_model_paths: None,
            speaker_profiles: Vec::new(),
        })
        .await;
    let _ = std::fs::remove_file(&audio);

    let requests = requests.lock().expect("requests");
    assert_eq!(requests.len(), 2, "classify + reduce; one chunk skips Map");
    assert!(requests[0].contains("Classify one recording transcript"));
    assert!(
        !requests[0].contains("[00:41]"),
        "classifier input is marker-agnostic"
    );
    assert!(
        requests[1].contains("Distill one lecture"),
        "lecture Reduce variant"
    );
    assert!(
        requests[1].contains("Marked moments: [00:41]"),
        "single-chunk Reduce carries the marker header"
    );
    assert_eq!(output.title, "Photosynthesis basics");
    assert!(
        output
            .summary
            .contains("Key concepts:\n- Light drives the light reactions")
    );
    assert!(
        !output.summary.contains("[00:41]"),
        "no raw markers in the summary"
    );
    // The legacy `meeting` model tag is dropped; the canonical tag leads.
    assert_eq!(output.tags, vec!["tape".to_owned(), "biology".to_owned()]);
    assert_eq!(output.body, "[00:41] lecture note", "body stays untouched");
}

#[tokio::test]
async fn reprocess_reuses_a_stored_transcript_without_touching_whisper() {
    // A re-process run carries the previous transcript: Whisper is never
    // re-run (the audio file never changes), and the classifier sees the
    // stored text verbatim.
    let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let whisper_hits: Arc<Mutex<usize>> = Arc::new(Mutex::new(0));
    let llm_url = spawn_tape_endpoint(
        Arc::clone(&requests),
        r#"{"kind":"general"}"#,
        r#"{"summary":"unused","key_points":[],"open_items":[],"tasks":[]}"#,
        &serde_json::json!({
            "title": "Standup",
            "overview": "Daily sync.",
            "key_points": ["CI is green"],
            "highlights": [],
            "open_items": [],
            "tags": [],
            "tasks": [],
        })
        .to_string(),
    );
    let whisper_url = spawn_mock_endpoint(Arc::new({
        let whisper_hits = Arc::clone(&whisper_hits);
        move |_request: String| {
            *whisper_hits.lock().expect("whisper hits") += 1;
            serde_json::json!({ "text": "fresh transcription" }).to_string()
        }
    }));
    let audio = write_tape_wav("reused");
    let output = tape_processor(llm_url.clone(), whisper_url.clone())
        .process(CapturePipelineInput {
            capture_id: "cap-tape-reused".to_owned(),
            text: "[00:41] standup note".to_owned(),
            image_path: None,
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            cancellation: None,
            is_meeting: true,
            existing_transcript: Some("[00:41] Standup transcript".to_owned()),
            progress: None,
            tape_kind_override: None,
            tape_diarization_enabled: false,
            diarization_model_paths: None,
            speaker_profiles: Vec::new(),
        })
        .await;
    let _ = std::fs::remove_file(&audio);

    assert_eq!(
        *whisper_hits.lock().expect("whisper hits"),
        0,
        "a stored transcript is reused instead of re-running Whisper"
    );
    {
        let requests = requests.lock().expect("requests");
        assert!(
            requests[0].contains("Standup transcript"),
            "the classifier sees the stored transcript verbatim"
        );
    }
    assert_eq!(output.title, "Standup");

    // A blank stored transcript carries nothing: Whisper still runs.
    let audio = write_tape_wav("reused-blank");
    tape_processor(llm_url.clone(), whisper_url.clone())
        .process(CapturePipelineInput {
            capture_id: "cap-tape-blank".to_owned(),
            text: "[00:41] standup note".to_owned(),
            image_path: None,
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            cancellation: None,
            is_meeting: true,
            existing_transcript: Some("   ".to_owned()),
            progress: None,
            tape_kind_override: None,
            tape_diarization_enabled: false,
            diarization_model_paths: None,
            speaker_profiles: Vec::new(),
        })
        .await;
    let _ = std::fs::remove_file(&audio);
    assert_eq!(
        *whisper_hits.lock().expect("whisper hits"),
        1,
        "a blank stored transcript falls through to Whisper"
    );
}

#[tokio::test]
async fn tape_classifier_failure_fails_open_to_general_and_long_transcripts_auto_route() {
    let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let llm_url = spawn_tape_endpoint(
        Arc::clone(&requests),
        "not json at all",
        r#"{"summary":"unused","key_points":[],"open_items":[],"tasks":[]}"#,
        &serde_json::json!({
            "title": "",
            "overview": "The release shipped today.",
            "key_points": ["Release shipped"],
            "highlights": [],
            "open_items": [],
            "tags": [],
            "tasks": [],
        })
        .to_string(),
    );
    // Over TAPE_SINGLE_PASS_CHARS: routes to Map-Reduce without the
    // shell's is_meeting flag.
    let transcript = "The release shipped today. ".repeat(120);
    let whisper_url = spawn_mock_endpoint(Arc::new(move |_request: String| {
        serde_json::json!({ "text": transcript.clone() }).to_string()
    }));
    let audio = write_tape_wav("failopen");
    let output = tape_processor(llm_url, whisper_url)
        .process(CapturePipelineInput {
            capture_id: "cap-tape-failopen".to_owned(),
            text: String::new(),
            image_path: None,
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            cancellation: None,
            is_meeting: false,
            existing_transcript: None,
            progress: None,
            tape_kind_override: None,
            tape_diarization_enabled: false,
            diarization_model_paths: None,
            speaker_profiles: Vec::new(),
        })
        .await;
    let _ = std::fs::remove_file(&audio);

    let requests = requests.lock().expect("requests");
    assert_eq!(
        requests.len(),
        2,
        "long transcript auto-routes: classify + reduce"
    );
    assert!(
        requests[1].contains("Distill one recording"),
        "fail-open General Reduce variant"
    );
    assert!(output.summary.contains("Key points:\n- Release shipped"));
    // Empty model title: the first transcript sentence names the capture.
    assert_eq!(output.title, "The release shipped today");
    assert_eq!(output.tags, vec!["tape".to_owned()]);
}

#[tokio::test]
async fn tape_markers_inject_per_chunk_and_never_duplicate_into_reduce_or_summary() {
    let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let llm_url = spawn_tape_endpoint(
        Arc::clone(&requests),
        r#"{"kind":"meeting"}"#,
        r#"{"summary":"Chunk covered the budget.","key_points":["Budget approved"],"open_items":[],"tasks":[]}"#,
        &serde_json::json!({
            "title": "Budget sync",
            "overview": "The team approved the budget.",
            "key_points": ["Budget approved"],
            "highlights": ["Legal signed off"],
            "open_items": [],
            "tags": ["finance"],
            "tasks": [],
        })
        .to_string(),
    );
    // ~12.8k chars: two chunks at the 9000-char Map budget; only chunk 0
    // carries an inline stamp, so both body markers land there.
    let mut transcript = String::from("[00:00] kickoff words. ");
    for index in 0..400 {
        transcript.push_str(&format!("sentence number {index} follows here. "));
    }
    let whisper_url = spawn_mock_endpoint(Arc::new(move |_request: String| {
        serde_json::json!({ "text": transcript.clone() }).to_string()
    }));
    let audio = write_tape_wav("markers");
    let body = "[00:41] budget decision\n[01:15] legal signed\nplain note".to_owned();
    let output = tape_processor(llm_url, whisper_url)
        .process(CapturePipelineInput {
            capture_id: "cap-tape-markers".to_owned(),
            text: body.clone(),
            image_path: None,
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            cancellation: None,
            is_meeting: true,
            existing_transcript: None,
            progress: None,
            tape_kind_override: None,
            tape_diarization_enabled: false,
            diarization_model_paths: None,
            speaker_profiles: Vec::new(),
        })
        .await;
    let _ = std::fs::remove_file(&audio);

    let requests = requests.lock().expect("requests");
    assert_eq!(requests.len(), 4, "classify + two Map chunks + reduce");
    let map_requests: Vec<&String> = requests
        .iter()
        .filter(|request| request.contains("Summarize one chunk"))
        .collect();
    assert_eq!(map_requests.len(), 2);
    assert!(
        map_requests[0].contains("Marked moments: [00:41], [01:15]"),
        "chunk 0 carries both user markers as the emphasis header"
    );
    assert!(
        !map_requests[1].contains("Marked moments: ["),
        "the unstamped chunk gets no header"
    );
    let reduce_request = requests
        .iter()
        .find(|request| request.contains("Distill one meeting"))
        .expect("reduce request");
    assert!(
        !reduce_request.contains("User markers:"),
        "multi-chunk Reduce never sees the marker block"
    );
    assert!(
        !reduce_request.contains("[00:41]"),
        "raw markers never re-enter the Reduce input"
    );
    assert!(output.summary.contains("Key decisions:\n- Budget approved"));
    assert!(output.summary.contains("Highlights:\n- Legal signed off"));
    assert!(
        !output.summary.contains("[00:41]") && !output.summary.contains("[01:15]"),
        "Highlights stay clean prose"
    );
    assert_eq!(output.title, "Budget sync");
    assert_eq!(output.tags, vec!["tape".to_owned(), "finance".to_owned()]);
    assert_eq!(output.body, body, "body keeps the user's markers verbatim");
}

#[tokio::test]
async fn tape_fallback_title_uses_first_sentence_not_a_bare_marker() {
    let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let llm_url = spawn_tape_endpoint(
        Arc::clone(&requests),
        r#"{"kind":"general"}"#,
        r#"{"summary":"unused","key_points":[],"open_items":[],"tasks":[]}"#,
        &serde_json::json!({
            "title": "   ",
            "overview": "Roadmap talk.",
            "key_points": [],
            "highlights": [],
            "open_items": [],
            "tags": [],
            "tasks": [],
        })
        .to_string(),
    );
    let whisper_url = spawn_mock_endpoint(Arc::new(|_request: String| {
        serde_json::json!({ "text": "We discussed the roadmap and shipped." }).to_string()
    }));
    let audio = write_tape_wav("title");
    let output = tape_processor(llm_url, whisper_url)
        .process(CapturePipelineInput {
            capture_id: "cap-tape-title".to_owned(),
            text: "[03:20]".to_owned(),
            image_path: None,
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            cancellation: None,
            is_meeting: true,
            existing_transcript: None,
            progress: None,
            tape_kind_override: None,
            tape_diarization_enabled: false,
            diarization_model_paths: None,
            speaker_profiles: Vec::new(),
        })
        .await;
    let _ = std::fs::remove_file(&audio);

    // Blank model title: the transcript's first sentence names the capture,
    // never the user's bare `[MM:SS]` marker line.
    assert_eq!(output.title, "We discussed the roadmap and shipped");
    assert_ne!(output.title, "[03:20]");
    assert_eq!(output.body, "[03:20]", "the bare marker stays in the body");
    assert!(!requests.lock().expect("requests").is_empty());
}

#[tokio::test]
async fn tape_reduce_parse_failure_retries_once_with_a_formatting_nudge() {
    // A Reduce reply with no JSON object at all earns exactly one retry,
    // carrying the formatting nudge; the retried reply commits normally.
    let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let llm_url = {
        let requests = Arc::clone(&requests);
        let attempts = Arc::clone(&attempts);
        spawn_mock_endpoint(Arc::new(move |request: String| {
            requests.lock().expect("requests").push(request.clone());
            if request.contains("Classify one recording transcript") {
                return chat_body(r#"{"kind":"general"}"#);
            }
            let attempt = attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if attempt == 0 {
                chat_body("Sorry, I cannot summarize that.")
            } else {
                chat_body(
                    &serde_json::json!({
                        "title": "Roadmap sync",
                        "overview": "Shipped.",
                        "key_points": [],
                        "highlights": [],
                        "open_items": [],
                        "tags": [],
                        "tasks": []
                    })
                    .to_string(),
                )
            }
        }))
    };
    let whisper_url = spawn_mock_endpoint(Arc::new(|_request: String| {
        serde_json::json!({ "text": "We discussed the roadmap and shipped." }).to_string()
    }));
    let audio = write_tape_wav("retry");
    let output = tape_processor(llm_url, whisper_url)
        .process(CapturePipelineInput {
            capture_id: "cap-tape-retry".to_owned(),
            text: "quick sync".to_owned(),
            image_path: None,
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            cancellation: None,
            is_meeting: true,
            existing_transcript: None,
            progress: None,
            tape_kind_override: None,
            tape_diarization_enabled: false,
            diarization_model_paths: None,
            speaker_profiles: Vec::new(),
        })
        .await;
    let _ = std::fs::remove_file(&audio);

    // classify + the parse-failed Reduce + exactly one retry.
    let requests = requests.lock().expect("requests");
    assert_eq!(requests.len(), 3, "classify + reduce + one parse retry");
    let reduce_requests: Vec<&String> = requests
        .iter()
        .filter(|request| request.contains("Distill one recording"))
        .collect();
    assert_eq!(reduce_requests.len(), 2);
    assert!(
        reduce_requests[1]
            .contains("Return ONLY a single valid JSON object matching the required keys."),
        "the retry carries the formatting nudge"
    );
    assert_eq!(output.ai_status, AI_STATUS_COMPLETED);
    assert_eq!(output.title, "Roadmap sync");
}

#[tokio::test]
async fn tape_reduce_http_failure_never_retries() {
    // An HTTP 500 Reduce exhausts the internal extended→plain ladder and
    // stops: the parse-only retry gate never fires, and the run falls back
    // honestly instead of hammering the endpoint.
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let count = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&count);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind failing endpoint");
    let addr = listener.local_addr().expect("failing addr");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = Vec::new();
            let mut chunk = [0_u8; 8192];
            let mut expected: Option<usize> = None;
            loop {
                let read = stream.read(&mut chunk).unwrap_or(0);
                if read == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..read]);
                if expected.is_none()
                    && let Some(headers_end) =
                        buf.windows(4).position(|window| window == b"\r\n\r\n")
                {
                    let head = String::from_utf8_lossy(&buf[..headers_end]).to_string();
                    let body_len = head
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    expected = Some(headers_end + 4 + body_len);
                }
                if expected.is_some_and(|total| buf.len() >= total) {
                    break;
                }
            }
            let attempt = counter.fetch_add(1, Ordering::SeqCst);
            let (status, body) = if attempt == 0 {
                ("200 OK", chat_body(r#"{"kind":"general"}"#))
            } else {
                ("500 Internal Server Error", "{}".to_owned())
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    let whisper_url = spawn_mock_endpoint(Arc::new(|_request: String| {
        serde_json::json!({ "text": "We discussed the roadmap and shipped." }).to_string()
    }));
    let audio = write_tape_wav("no-retry");
    let output = tape_processor(format!("http://{addr}/v1"), whisper_url)
        .process(CapturePipelineInput {
            capture_id: "cap-tape-no-retry".to_owned(),
            text: "quick sync".to_owned(),
            image_path: None,
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            cancellation: None,
            is_meeting: true,
            existing_transcript: None,
            progress: None,
            tape_kind_override: None,
            tape_diarization_enabled: false,
            diarization_model_paths: None,
            speaker_profiles: Vec::new(),
        })
        .await;
    let _ = std::fs::remove_file(&audio);

    assert_eq!(
        count.load(Ordering::SeqCst),
        3,
        "classify + the extended→plain ladder — the parse-only retry never fires"
    );
    assert_eq!(output.ai_status, AI_STATUS_FALLBACK);
}

#[tokio::test]
async fn tape_kind_override_skips_classifier_and_routes_directly() {
    let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let llm_url = spawn_tape_endpoint(
        Arc::clone(&requests),
        r#"{"kind":"general"}"#,
        r#"{"summary":"unused","key_points":[],"open_items":[],"tasks":[]}"#,
        &serde_json::json!({
            "title": "Founders Q&A",
            "overview": "Host asked about hiring.",
            "key_points": ["Hire slowly"],
            "highlights": [],
            "open_items": [],
            "tags": ["hiring"],
            "tasks": [],
        })
        .to_string(),
    );
    let whisper_url = spawn_mock_endpoint(Arc::new(|_request: String| {
        serde_json::json!({ "text": "Why do you hire slowly? Because culture matters." })
            .to_string()
    }));
    let audio = write_tape_wav("override");
    let output = tape_processor(llm_url, whisper_url)
        .process(CapturePipelineInput {
            capture_id: "cap-tape-override".to_owned(),
            text: "qa".to_owned(),
            image_path: None,
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            cancellation: None,
            is_meeting: true,
            existing_transcript: None,
            progress: None,
            tape_kind_override: Some(TapeKind::Interview),
            tape_diarization_enabled: false,
            diarization_model_paths: None,
            speaker_profiles: Vec::new(),
        })
        .await;
    let _ = std::fs::remove_file(&audio);

    let requests = requests.lock().expect("requests");
    assert_eq!(
        requests.len(),
        1,
        "fixed tape_kind_override skips classifier call"
    );
    assert!(
        !requests[0].contains("Classify one recording transcript"),
        "classifier prompt must not be sent when overridden"
    );
    assert!(
        requests[0].contains("Distill one interview"),
        "uses interview Reduce prompt"
    );
    assert!(
        output.summary.contains("Key answers:"),
        "summary: {}",
        output.summary
    );
}

#[test]
fn bracket_only_non_speech_handles_timestamp_speaker_lines_strictly() {
    assert!(is_bracket_only_non_speech(
        "[00:00] Speaker 1: [Music]\n[00:12] Speaker 2: [Coughing]"
    ));
    assert!(is_bracket_only_non_speech("[1:02:03] Alice: [BLANK_AUDIO]"));
    assert!(!is_bracket_only_non_speech(
        "[00:00] Speaker 1: [Music] Let's start the meeting."
    ));
    assert!(!is_bracket_only_non_speech("Note: [draft]"));
    assert!(!is_bracket_only_non_speech("[00:00] Speaker 1:"));
    assert!(!is_bracket_only_non_speech("[[Music]]"));
    assert!(!is_bracket_only_non_speech("[Music]]"));
}

#[tokio::test]
async fn diarized_tape_bracket_only_transcript_skips_diarization_and_llm() {
    let llm_calls = Arc::new(AtomicUsize::new(0));
    let llm_url = counting_mock_endpoint(Arc::clone(&llm_calls));
    let whisper_url = spawn_mock_endpoint(Arc::new(|_request: String| {
        serde_json::json!({
            "text": "[Music] [Coughing]",
            "segments": [
                { "start": 0.0, "end": 1.2, "text": "[Music]" },
                { "start": 1.2, "end": 2.4, "text": "[Coughing]" }
            ]
        })
        .to_string()
    }));
    let audio = write_tape_wav("diarized-non-speech");
    let stages: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let progress_stages = Arc::clone(&stages);
    let progress: Arc<dyn Fn(&'static str, u64, u64) + Send + Sync> =
        Arc::new(move |stage, _, _| {
            progress_stages
                .lock()
                .expect("progress stages")
                .push(stage.to_owned());
        });
    let output = tape_processor(llm_url, whisper_url)
        .process(CapturePipelineInput {
            capture_id: "cap-tape-diarized-non-speech".to_owned(),
            text: String::new(),
            image_path: None,
            audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            cancellation: None,
            is_meeting: true,
            existing_transcript: None,
            progress: Some(progress),
            tape_kind_override: None,
            tape_diarization_enabled: true,
            diarization_model_paths: Some((
                std::path::PathBuf::from("/nonexistent/seg.onnx"),
                std::path::PathBuf::from("/nonexistent/emb.onnx"),
            )),
            speaker_profiles: Vec::new(),
        })
        .await;
    let _ = std::fs::remove_file(&audio);

    assert_eq!(output.ai_status, AI_STATUS_FALLBACK);
    assert!(output.transcript.is_none());
    assert!(output.tape_segments.is_empty());
    assert_eq!(llm_calls.load(Ordering::SeqCst), 0);
    assert!(
        !stages
            .lock()
            .expect("stages")
            .iter()
            .any(|s| s == "diarize"),
        "diarization must not start for bracket-only non-speech"
    );
}
