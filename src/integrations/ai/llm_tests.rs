//! Unit tests for `llm.rs` — extracted verbatim
//! (Tier 3 split; `use super::*` resolves against the parent module).

use super::{
    EXTRACTION_JSON_SCHEMA, MEETING_MAP_JSON_SCHEMA, MEETING_MAP_PROMPT,
    MEETING_REDUCE_JSON_SCHEMA, MEETING_REDUCE_PROMPT, TAPE_CLASSIFY_JSON_SCHEMA,
    TAPE_CLASSIFY_PROMPT, TapeKind, json_schema_for_system_prompt, meeting_map_response_format,
    meeting_reduce_response_format, tape_map_prompt, tape_reduce_prompt,
};
use super::{
    GateDecision, MAX_HTTP_ERROR_DETAIL_CHARS, SYSTEM_PROMPT, TAPE_CLASSIFY_MAX_TOKENS,
    VISION_GATE_JSON_SCHEMA, VISION_GATE_PROMPT, VisionGateResult, apply_vision_gate,
    bearer_header_value, capture_extraction_response_format, chat_payload, check_llm_health,
    complete_structured_json, extract_capture, extract_json_object, format_http_error,
    format_llm_health_detail, image_only_discarded_extraction, llm_auth_headers,
    lock_text_only_extraction, parse_llm_json, parse_model_ids, parse_tape_classify_body,
    parse_vision_json, redact_secret, repair_unquoted_array_items, retriable_rejection,
    should_retry_text_only, sniff_image_mime, stage2_extraction, strip_image_context_labels,
    tape_classify_payload, tape_classify_response_format, user_references_visual,
    vision_gate_response_format, vision_gate_user_content,
};
use crate::integrations::ai::{AiError, LlmExtraction};

const SAMPLE: &str = r#"{"title":"Wireframe review","summary":"Notes on the desk blueprint.","tags":["design","studio"],"extracted_tasks":[{"title":"Email the studio","due_text":"tomorrow 14:00"}]}"#;

const EXPECTED_PROMPT_V9: &str = r#"Extract structured JSON from a personal note. Output ONLY one JSON object with keys: "title", "summary", "tags", "extracted_tasks" (array of {"title", "due_text"}).

RULES:
- Language: Write all fields in the SAME language as the input. Never translate.
- Voice: Write directly as a short personal note or imperative. Never write in third person, never add assistant framing ("Here is..."), and never mention extraction or notes.
- Accuracy: Keep key nouns, codes, IDs, numbers, addresses, and URLs verbatim in "summary". Fix obvious spelling/ASR typos (including misspelled leading verbs) and drop spoken filler words ("um", "uh"). Never invent facts, times, or actions, and NEVER copy words, names, or times from the EXAMPLES into your output. Keep questions as questions ending with "?" without answering them. When "Image text:" is present, use its exact spelling for names, titles, and codes over phonetic ASR typos.
- When "Image text:" or "Image scene:" is present alongside a brief remark, extract the concrete subject, names, and key facts from the image into title, summary, and tags instead of only repeating the spoken remark. If the spoken note is clearly unrelated to "Image text:"/"Image scene:", focus title, summary, tags, and tasks on the spoken note.
- Title: Short sentence-case phrase (2-6 words, no dates/times, no ending period). For actions or reminders, start with the action verb. When the spoken note is a generic capture pointer ("save this", "keep this", "check this out"), title the note from the concrete subject in "Image text:" / "Image scene:".
- Summary: 1-2 concise complete sentences ending with punctuation. Condense long "Image text:" or articles into 1-2 brief sentences (never paste multi-sentence OCR verbatim, never echo "Image text:" or "Image scene:" labels, and never write subjectless fragments), while keeping exact short lists, booking/confirmation/reference codes, times, and URLs.
- Tags: 2-4 lowercase topical words (hyphenate multiword topics). No dates, weekdays, clock times, or generic words.
- Tasks: Extract EVERY concrete personal action, imperative, reminder, scheduled meeting/appointment, spoken plan ("I need to...", "we should..."), or request (including from emails/messages) into "extracted_tasks" as a verb + object phrase, even if undated or already stated in "title"/"summary".
  - Emit separate entries for distinct actions (e.g. an errand followed by a call or email).
  - For ONE multi-item list (shopping/packing list), combine ALL named items into ONE task naming each item (never replace items with a category word like "groceries" or "supplies").
  - Treat capture-intent phrases ("save this", "keep this", "check this out") as instructions to store the note—never create a task from them, and never create booking tasks from already-confirmed receipts or tickets.
  - Leave "extracted_tasks": [] ONLY for pure reference info (passwords, standalone codes, URLs with no action), news, articles, social posts, web pages, announcements, product/model listings, abstract ideas with no concrete action ("someday"), or factual questions. Never turn article statements, headlines, or page items into tasks.
  - "due_text": include ONLY an explicit date, day, or clock time stated in the input (keep exact day/time); omit if none is stated.

EXAMPLES:
Input: buy tape, nails, and glue, then emial Sam friday 10:00
Output: {"title":"Buy tape, nails, and glue","summary":"Buy tape, nails, and glue, then email Sam on Friday at 10:00.","tags":["hardware","email"],"extracted_tasks":[{"title":"Buy tape, nails, and glue"},{"title":"Email Sam","due_text":"Friday 10:00"}]}

Input: what hours is the library open, ref code ab91-4402
Output: {"title":"Library hours and ref code","summary":"What hours is the library open? Ref code is ab91-4402.","tags":["library","reference"],"extracted_tasks":[]}

Input: Save this release
Image text: Kestrel 2.0 launched today with a faster incremental compiler. It cuts full rebuilds by 40% and runs offline on laptops. The CLI package is available under MIT license.
Output: {"title":"Kestrel 2.0 release","summary":"Kestrel 2.0 launched with a faster incremental compiler that cuts full rebuilds by 40%, runs offline, and uses an MIT license.","tags":["kestrel","release","compiler"],"extracted_tasks":[]}

Input: From: Maya — confirming review Monday 15:00 in Hall C, bring laptop
Output: {"title":"Attend review and bring laptop","summary":"Maya confirmed the review on Monday at 15:00 in Hall C; bring the laptop.","tags":["review","schedule"],"extracted_tasks":[{"title":"Attend review and bring laptop","due_text":"Monday 15:00"}]}

Input: rappelle-moi d'envoyer le contrat mardi à 10h
Output: {"title":"Envoyer le contrat","summary":"Envoyer le contrat mardi à 10h.","tags":["contrat","travail"],"extracted_tasks":[{"title":"Envoyer le contrat","due_text":"mardi à 10h"}]}"#;

const EXPECTED_VISION_GATE_PROMPT: &str = r#"Inspect the image and output ONLY one JSON object with keys: "screen_type", "discard_reason", "scene", "ocr_text".

RULES:
- "screen_type" must be one of: "lockscreen", "homescreen", "useful_content".
  - "lockscreen": phone/watch lock screen showing clock, date, weather widget, or lock icons (even with notification previews).
  - "homescreen": app launcher grid, empty desktop, or wallpaper.
  - "useful_content": receipt, event card, checklist, note, document, sign, photo, or app screen with real information.
- "discard_reason": null if "screen_type" is "useful_content"; otherwise a short phrase (e.g. "Phone lockscreen").
- "scene": one short plain sentence describing the main subject. Never start with "Screenshot of".
- "ocr_text": capture key visible text (headings, names, checklist items, codes, URLs, main points) rather than transcribing every comment or footer line verbatim. Prioritize the main headline and body text over navbars, sidebars, and related links. Skip UI buttons, menus, upvote counts, sort/filter controls, and status bars. Empty string if none.
- When in doubt, choose "useful_content". Only discard unambiguous lock screens or blank home screens."#;

const VISION_SAMPLE: &str = r#"{"screen_type":"useful_content","discard_reason":null,"ocr_text":"Buy milk\nEggs\nBread","scene":"A handwritten shopping list on a kitchen table."}"#;

#[test]
fn prompt_v9_matches_exact_mobile_text() {
    assert_eq!(SYSTEM_PROMPT, EXPECTED_PROMPT_V9);
}

#[test]
fn prompt_v9_has_no_framing_image_gate_or_music_prose() {
    for absent in [
        "You are",
        "User ",
        "IMAGE GATE",
        "[Music]",
        "keep_image",
        "discard_reason",
        "Qwen 3.5",
        "Screenshot of",
    ] {
        assert!(
            !SYSTEM_PROMPT.contains(absent),
            "prompt v8 must not contain: {absent}"
        );
    }
    for present in [
        "Language: Write all fields in the SAME language as the input. Never translate.",
        "Never write in third person",
        "Keep key nouns, codes, IDs, numbers, addresses, and URLs verbatim in \"summary\".",
        "including misspelled leading verbs",
        "Title: Short sentence-case phrase (2-6 words, no dates/times, no ending period).",
        "For actions or reminders, start with the action verb.",
        "Summary: 1-2 concise complete sentences ending with punctuation",
        "Condense long \"Image text:\" or articles into 1-2 brief sentences",
        "Tags: 2-4 lowercase topical words (hyphenate multiword topics).",
        "Extract EVERY concrete personal action",
        "When \"Image text:\" or \"Image scene:\" is present alongside a brief remark",
        "If the spoken note is clearly unrelated to \"Image text:\"/\"Image scene:\", focus title, summary, tags, and tasks on the spoken note.",
        "When the spoken note is a generic capture pointer (\"save this\", \"keep this\", \"check this out\"), title the note from the concrete subject in \"Image text:\" / \"Image scene:\".",
        "Treat capture-intent phrases (\"save this\", \"keep this\", \"check this out\") as instructions to store the note",
        "never create booking tasks from already-confirmed receipts or tickets.",
        "while keeping exact short lists, booking/confirmation/reference codes, times, and URLs.",
        "\"due_text\": include ONLY an explicit date, day, or clock time",
        "pure reference info",
        "news, articles, social posts, web pages, announcements, product/model listings",
        "Never turn article statements, headlines, or page items into tasks.",
        "Input: Save this release",
        "{\"title\":\"Kestrel 2.0 release\",\"summary\":\"Kestrel 2.0 launched with a faster incremental compiler that cuts full rebuilds by 40%, runs offline, and uses an MIT license.\",\"tags\":[\"kestrel\",\"release\",\"compiler\"],\"extracted_tasks\":[]}",
        "EXAMPLES:",
    ] {
        let present_lower = present.to_lowercase();
        assert!(
            SYSTEM_PROMPT.to_lowercase().contains(&present_lower),
            "prompt v8 missing: {present}"
        );
    }
}

#[test]
fn vision_gate_prompt_matches_exact_mobile_text() {
    assert_eq!(VISION_GATE_PROMPT, EXPECTED_VISION_GATE_PROMPT);
}

#[test]
fn vision_gate_prompt_names_all_screen_types_and_rules() {
    for needle in [
        "\"screen_type\" must be one of: \"lockscreen\", \"homescreen\", \"useful_content\".",
        "phone/watch lock screen",
        "app launcher grid, empty desktop, or wallpaper",
        "receipt, event card, checklist, note, document, sign, photo, or app screen",
        "\"discard_reason\": null if \"screen_type\" is \"useful_content\"",
        "capture key visible text (headings, names, checklist items, codes, URLs, main points)",
        "Prioritize the main headline and body text over navbars, sidebars, and related links.",
        "Skip UI buttons, menus, upvote counts, sort/filter controls, and status bars.",
        "Never start with \"Screenshot of\".",
    ] {
        assert!(
            VISION_GATE_PROMPT.contains(needle),
            "vision prompt missing: {needle}"
        );
    }
    assert!(
        !VISION_GATE_PROMPT.contains("essencia_ui"),
        "the 3-class gate must not mention essencia_ui"
    );
}

#[test]
fn plain_json_object_parses() {
    let extraction = parse_llm_json(SAMPLE).expect("plain JSON object");
    assert_eq!(extraction.title, "Wireframe review");
    assert_eq!(extraction.summary, "Notes on the desk blueprint.");
    assert_eq!(extraction.tags, vec!["design", "studio"]);
    assert_eq!(extraction.extracted_tasks.len(), 1);
    assert_eq!(
        extraction.extracted_tasks[0].due_text.as_deref(),
        Some("tomorrow 14:00")
    );
}

#[test]
fn summary_strips_leading_and_inline_image_context_labels() {
    // Leading "Image text:" leak: label + its space disappear, text stays.
    let leading = r#"{"title":"Kestrel 2.0 release","summary":"Image text: Kestrel 2.0 launched with a faster compiler.","tags":["kestrel"],"extracted_tasks":[]}"#;
    let extraction = parse_llm_json(leading).expect("leading label leak parses");
    assert_eq!(
        extraction.summary,
        "Kestrel 2.0 launched with a faster compiler."
    );

    // Inline leaks: both labels vanish without disturbing surrounding text.
    let inline = r#"{"title":"Widget note","summary":"Keep the Image scene: homescreen widget Image text: 12:30 layout.","tags":["widget"],"extracted_tasks":[]}"#;
    let extraction = parse_llm_json(inline).expect("inline label leaks parse");
    assert_eq!(
        extraction.summary,
        "Keep the homescreen widget 12:30 layout."
    );

    // Case-insensitive label matching.
    assert_eq!(
        strip_image_context_labels("image text: buy milk image scene: kitchen table"),
        "buy milk kitchen table"
    );

    // Non-ASCII characters whose lowercase expands in UTF-8 bytes
    // (e.g. 'İ' -> 3 bytes) must never panic or corrupt offsets.
    assert_eq!(
        strip_image_context_labels("İstanbul trip. Image text: Flight 42."),
        "İstanbul trip. Flight 42."
    );
    assert_eq!(
        strip_image_context_labels("İstanbul Image text: Kestrel 2.0."),
        "İstanbul Kestrel 2.0."
    );

    // Normal text passes through untouched.
    assert_eq!(
        strip_image_context_labels("Buy tape and nails, then email Sam."),
        "Buy tape and nails, then email Sam."
    );
}

#[test]
fn fenced_json_object_parses() {
    let fenced = format!("```json\n{SAMPLE}\n```");
    let extraction = parse_llm_json(&fenced).expect("fenced JSON object");
    assert_eq!(extraction.title, "Wireframe review");
    assert_eq!(extraction.extracted_tasks.len(), 1);

    let with_prose = format!("Here is the extraction:\n```json\n{SAMPLE}\n```");
    assert_eq!(
        parse_llm_json(&with_prose)
            .expect("prose-wrapped fence")
            .summary,
        "Notes on the desk blueprint."
    );
}

#[test]
fn irrelevant_screen_sets_keep_image_false_with_reason() {
    let raw = r#"{"keep_image": false, "discard_reason": "lockscreen", "title": "Coffee run", "summary": "Buy coffee beans.", "tags": [], "extracted_tasks": []}"#;
    let extraction = parse_llm_json(raw).expect("discarded-image extraction");
    assert!(!extraction.keep_image);
    assert_eq!(extraction.discard_reason.as_deref(), Some("lockscreen"));
    assert!(extraction.extracted_tasks.is_empty());
}

#[test]
fn non_json_output_is_a_parse_error() {
    let err = parse_llm_json("I can't help with that request.")
        .expect_err("prose without braces must fail");
    assert!(matches!(err, AiError::Parse(_)));

    let vision_err = parse_vision_json("I can't help with that request.")
        .expect_err("prose without braces must fail for vision too");
    assert!(matches!(vision_err, AiError::Parse(_)));
}

#[test]
fn think_block_is_stripped_before_json_extraction() {
    let leaked = format!(
        "<think>Let me look at the screen. The user wrote \"emial the studio\".</think>\n{SAMPLE}"
    );
    let extraction = parse_llm_json(&leaked).expect("JSON after a think block");
    assert_eq!(extraction.title, "Wireframe review");

    let fenced_with_think = format!("<think>planning</think>\n```json\n{SAMPLE}\n```");
    assert_eq!(
        parse_llm_json(&fenced_with_think)
            .expect("fenced JSON after think")
            .extracted_tasks
            .len(),
        1
    );
}

#[test]
fn trailing_extra_brace_from_doubled_token_parses() {
    // Qwen 3.5's merged `}}` token emits one extra closing brace after
    // valid JSON; the scanner must stop at the true object close instead
    // of letting serde_json fail with "trailing characters" (which wastes
    // a full grammar-enforced retry).
    let doubled = format!("{SAMPLE}}}");
    let extraction = parse_llm_json(&doubled).expect("trailing }} parses");
    assert_eq!(extraction.title, "Wireframe review");
    assert_eq!(extract_json_object(&doubled), Some(SAMPLE));
}

#[test]
fn braces_and_escaped_quotes_in_strings_do_not_end_object_early() {
    // `}` and escaped quotes inside a string value must not terminate the
    // scan; the trailing `}}` after the true close is dropped.
    let tricky =
        r#"{"title":"Tricky","summary":"a } \" b }","tags":["plants"],"extracted_tasks":[]}}"#;
    let expected =
        r#"{"title":"Tricky","summary":"a } \" b }","tags":["plants"],"extracted_tasks":[]}"#;
    assert_eq!(extract_json_object(tricky), Some(expected));
    let extraction = parse_llm_json(tricky).expect("escaped braces parse");
    assert_eq!(extraction.summary, "a } \" b }");
}

#[test]
fn truncated_unbalanced_json_stays_a_parse_error() {
    // Braces never balance -> None, so the grammar-enforced retry fires.
    assert_eq!(extract_json_object(r#"{"title":"cut"#), None);
    assert!(matches!(
        parse_llm_json(r#"{"title":"cut"#),
        Err(AiError::Parse(_))
    ));
}

#[test]
fn second_trailing_object_is_not_returned() {
    // `{...}{...}` returns only the first complete object.
    let second = r#"{"title":"Second","summary":"x.","tags":[],"extracted_tasks":[]}"#;
    let both = format!("{SAMPLE}{second}");
    assert_eq!(extract_json_object(&both), Some(SAMPLE));
    let extraction = parse_llm_json(&both).expect("first object only");
    assert_eq!(extraction.title, "Wireframe review");
}

#[test]
fn vision_json_parses_with_defensive_cleanup() {
    let gate = parse_vision_json(VISION_SAMPLE).expect("plain vision JSON");
    assert_eq!(gate.screen_type, "useful_content");
    assert_eq!(gate.discard_reason, None);
    assert_eq!(gate.ocr_text, "Buy milk\nEggs\nBread");
    assert_eq!(
        gate.scene,
        "A handwritten shopping list on a kitchen table."
    );

    let wrapped = format!("<think>classify</think>\n```json\n{VISION_SAMPLE}\n```");
    assert_eq!(
        parse_vision_json(&wrapped)
            .expect("think + fence vision")
            .screen_type,
        "useful_content"
    );
}

#[test]
fn extended_payload_carries_thinking_flag_and_capture_json_schema() {
    let content = serde_json::json!([{ "type": "text", "text": "note" }]);
    let response_format = capture_extraction_response_format();
    assert_eq!(response_format["type"], "json_schema");
    assert_eq!(response_format["json_schema"]["name"], "capture_extraction");
    assert_eq!(response_format["json_schema"]["strict"], true);
    assert_eq!(
        response_format["json_schema"]["schema"]["additionalProperties"],
        false
    );
    assert_eq!(
        response_format["json_schema"]["schema"]["properties"]["extracted_tasks"]["items"]["additionalProperties"],
        false
    );
    assert_eq!(
        response_format["json_schema"]["schema"]["properties"]["tags"]["maxItems"],
        4
    );
    assert_eq!(
        response_format["json_schema"]["schema"]["properties"]["extracted_tasks"]["items"]["properties"]
            ["due_text"]["type"],
        serde_json::json!(["string", "null"])
    );
    for key in ["title", "summary", "tags", "extracted_tasks"] {
        assert!(
            response_format["json_schema"]["schema"]["required"]
                .as_array()
                .is_some_and(|required| required.iter().any(|value| value == key)),
            "capture schema missing required key {key}"
        );
    }

    let extended_off = chat_payload(
        "test-model",
        SYSTEM_PROMPT,
        content.clone(),
        true,
        false,
        &response_format,
    );
    assert_eq!(extended_off["model"], "test-model");
    assert_eq!(extended_off["messages"][0]["content"], SYSTEM_PROMPT);
    assert_eq!(
        extended_off["chat_template_kwargs"]["enable_thinking"],
        false
    );
    assert!(extended_off.get("reasoning_effort").is_none());
    assert_eq!(extended_off["response_format"]["type"], "json_schema");
    assert_eq!(
        extended_off["response_format"]["json_schema"]["name"],
        "capture_extraction"
    );
    assert!(
        !serde_json::to_string(&extended_off)
            .expect("serialize payload")
            .contains("json_object")
    );

    let extended_on = chat_payload(
        "test-model",
        SYSTEM_PROMPT,
        content.clone(),
        true,
        true,
        &response_format,
    );
    assert_eq!(extended_on["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(extended_on["reasoning_effort"], "low");
    assert_eq!(extended_on["response_format"]["type"], "json_schema");

    let plain = chat_payload(
        "test-model",
        SYSTEM_PROMPT,
        content,
        false,
        true,
        &response_format,
    );
    assert!(plain.get("chat_template_kwargs").is_none());
    assert!(plain.get("reasoning_effort").is_none());
    assert!(plain.get("response_format").is_none());
}

#[test]
fn tape_classify_payload_turns_thinking_off_on_the_extended_attempt() {
    // Qwen 3.5 must never reason inside the 24-token classifier cap: the
    // extended attempt pins `enable_thinking: false` + the strict schema,
    // and both attempts keep temperature 0.0.
    let extended = tape_classify_payload("test-model", "roadmap sync", true);
    assert_eq!(extended["model"], "test-model");
    assert_eq!(extended["temperature"], 0.0);
    assert_eq!(extended["max_tokens"], TAPE_CLASSIFY_MAX_TOKENS);
    assert_eq!(TAPE_CLASSIFY_MAX_TOKENS, 24);
    assert_eq!(extended["chat_template_kwargs"]["enable_thinking"], false);
    assert!(extended.get("reasoning_effort").is_none());
    assert_eq!(extended["response_format"]["type"], "json_schema");
    assert_eq!(
        extended["response_format"]["json_schema"]["name"],
        "tape_classify"
    );
    assert_eq!(extended["messages"][0]["content"], TAPE_CLASSIFY_PROMPT);
    // The plain retry (older llama.cpp builds reject the hardening fields)
    // keeps the deterministic knobs but drops both extended fields.
    let plain = tape_classify_payload("test-model", "roadmap sync", false);
    assert_eq!(plain["temperature"], 0.0);
    assert_eq!(plain["max_tokens"], TAPE_CLASSIFY_MAX_TOKENS);
    assert!(plain.get("chat_template_kwargs").is_none());
    assert!(plain.get("response_format").is_none());
    // The strict classifier format mirrors the shared schema string.
    let schema: serde_json::Value =
        serde_json::from_str(TAPE_CLASSIFY_JSON_SCHEMA).expect("classify schema JSON");
    assert_eq!(
        tape_classify_response_format()["json_schema"]["schema"],
        schema
    );
}

#[tokio::test]
async fn tape_map_reduce_payloads_force_thinking_off_even_when_config_enables_it() {
    // The Tape Map/Reduce override pins `enable_thinking: false` on the wire
    // even when the global config enables it: a deterministic note must never
    // spend tokens on a reasoning trace.
    use std::sync::Arc;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::integrations::ai::AiConfig;

    let ok_body = serde_json::json!({
        "choices": [{ "message": { "content": r#"{"title":"t","overview":"o"}"# } }]
    })
    .to_string();
    let captured: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let requests = Arc::clone(&captured);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0_u8; 8192];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            requests
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                ok_body.len(),
                ok_body
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let config = AiConfig {
        llm_base_url: format!("http://{addr}/v1"),
        enable_thinking: true,
        ..AiConfig::default()
    };
    let value = complete_structured_json(
        &config,
        "map prompt",
        &meeting_map_response_format(),
        "chunk text",
        false,
    )
    .await
    .expect("structured reply parses");
    assert_eq!(value["title"], "t");
    let bodies = captured.lock().unwrap();
    assert_eq!(bodies.len(), 1, "a successful attempt is never retried");
    assert!(
        bodies[0].contains("\"enable_thinking\":false"),
        "the Tape payload pins thinking off on the wire"
    );
    assert!(!bodies[0].contains("\"enable_thinking\":true"));
    assert!(
        !bodies[0].contains("reasoning_effort"),
        "no reasoning effort rides a thinking-off payload"
    );
}

#[tokio::test]
async fn structured_reply_with_trailing_commas_still_parses() {
    // Grammar-less engines emit trailing commas before `}` / `]`: the scrub
    // repairs them outside strings so the reply still parses.
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::integrations::ai::AiConfig;

    let ok_body = serde_json::json!({
        "choices": [{
            "message": {
                "content": r#"{"key_points": ["Ship Friday", "Legal signed",], "tasks": [],}"#
            },
            "finish_reason": "stop"
        }]
    })
    .to_string();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0_u8; 8192];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let _ = n;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                ok_body.len(),
                ok_body
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let config = AiConfig {
        llm_base_url: format!("http://{addr}/v1"),
        ..AiConfig::default()
    };
    let value = complete_structured_json(
        &config,
        "map prompt",
        &meeting_map_response_format(),
        "chunk text",
        false,
    )
    .await
    .expect("scrubbed trailing commas parse");
    assert_eq!(
        value["key_points"],
        serde_json::json!(["Ship Friday", "Legal signed"])
    );
}

#[tokio::test]
async fn structured_reply_truncation_surfaces_len_and_finish_reason() {
    // A truncated reply (finish_reason=length, no JSON object) reports the
    // metadata — never the reply text itself — in the Parse error.
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::integrations::ai::AiConfig;

    let ok_body = serde_json::json!({
        "choices": [{
            "message": { "content": "a partial note that never closes its JSON" },
            "finish_reason": "length"
        }]
    })
    .to_string();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0_u8; 8192];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let _ = n;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                ok_body.len(),
                ok_body
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let config = AiConfig {
        llm_base_url: format!("http://{addr}/v1"),
        ..AiConfig::default()
    };
    let err = complete_structured_json(
        &config,
        "map prompt",
        &meeting_map_response_format(),
        "chunk text",
        false,
    )
    .await
    .expect_err("a reply with no JSON object is a Parse error");
    let AiError::Parse(message) = &err else {
        panic!("expected a Parse error, got {err:?}");
    };
    assert!(message.contains("len="), "{message}");
    assert!(message.contains("finish_reason=length"), "{message}");
    assert!(
        !message.contains("partial note"),
        "the reply text never rides in the error"
    );
}

#[test]
fn vision_gate_schema_is_strict_and_uses_thinking_off_payload() {
    let response_format = vision_gate_response_format();
    assert_eq!(response_format["type"], "json_schema");
    assert_eq!(response_format["json_schema"]["name"], "vision_gate");
    assert_eq!(response_format["json_schema"]["strict"], true);
    assert_eq!(
        response_format["json_schema"]["schema"]["additionalProperties"],
        false
    );
    assert_eq!(
        response_format["json_schema"]["schema"]["properties"]["screen_type"]["enum"],
        serde_json::json!(["lockscreen", "homescreen", "useful_content"])
    );
    assert_eq!(
        response_format["json_schema"]["schema"]["required"],
        serde_json::json!(["screen_type", "discard_reason", "scene", "ocr_text"])
    );

    let content = vision_gate_user_content("data:image/png;base64,AA==");
    assert_eq!(
        content,
        serde_json::json!([
            {
                "type": "image_url",
                "image_url": { "url": "data:image/png;base64,AA==" }
            },
            { "type": "text", "text": "Inspect the image." }
        ])
    );
    let payload = chat_payload(
        "test-model",
        VISION_GATE_PROMPT,
        content,
        true,
        false,
        &response_format,
    );
    assert_eq!(payload["messages"][0]["content"], VISION_GATE_PROMPT);
    assert_eq!(payload["chat_template_kwargs"]["enable_thinking"], false);
    assert!(payload.get("reasoning_effort").is_none());
    assert_eq!(payload["response_format"]["type"], "json_schema");
    assert_eq!(
        payload["response_format"]["json_schema"]["name"],
        "vision_gate"
    );
}

#[test]
fn discarded_image_only_capture_short_circuits_with_deterministic_fields() {
    let gate = VisionGateResult {
        screen_type: "lockscreen".to_owned(),
        discard_reason: Some("Phone lock screen with clock".to_owned()),
        ocr_text: "10:42".to_owned(),
        scene: "A phone lock screen showing the time".to_owned(),
    };
    let decision = apply_vision_gate("   ", &gate);
    let extraction = image_only_discarded_extraction(&gate, &decision, "   ")
        .expect("discarded image-only capture must skip Stage 2");
    assert!(!extraction.keep_image);
    assert_eq!(
        extraction.discard_reason.as_deref(),
        Some("Phone lock screen with clock")
    );
    assert_eq!(extraction.title, "Phone lock screen with clock");
    assert_eq!(extraction.summary, "A phone lock screen showing the time.");
    assert!(extraction.tags.is_empty());
    assert!(extraction.extracted_tasks.is_empty());

    // A typed note or a useful screen still goes through Stage 2.
    assert!(image_only_discarded_extraction(&gate, &decision, "call mom").is_none());
    let useful = VisionGateResult {
        screen_type: "useful_content".to_owned(),
        discard_reason: None,
        ocr_text: "Tent".to_owned(),
        scene: "A packing checklist.".to_owned(),
    };
    let useful_decision = apply_vision_gate("   ", &useful);
    assert!(image_only_discarded_extraction(&useful, &useful_decision, "   ").is_none());

    // Missing discard reason falls back to the generic discard title.
    let no_reason = GateDecision {
        keep_image: false,
        discard_reason: None,
        stage2_text: String::new(),
    };
    let fallback = image_only_discarded_extraction(&gate, &no_reason, "")
        .expect("missing reason still short-circuits");
    assert_eq!(fallback.title, "Discarded screenshot");
    assert_eq!(
        fallback.discard_reason.as_deref(),
        Some("Discarded screenshot")
    );
}

#[tokio::test]
async fn discarded_image_only_capture_makes_no_stage2_request() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::integrations::ai::AiConfig;

    let gate_json = r#"{"screen_type":"lockscreen","discard_reason":"Phone lockscreen","ocr_text":"12:30","scene":"A phone lock screen showing the time"}"#;
    let response_body = serde_json::json!({
        "choices": [{
            "message": { "content": gate_json }
        }]
    })
    .to_string();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let requests = Arc::new(AtomicUsize::new(0));
    let server_requests = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            server_requests.fetch_add(1, Ordering::SeqCst);
            let mut drain = [0_u8; 4096];
            let _ = socket.read(&mut drain).await;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let image_path = std::env::temp_dir().join(format!(
        "oe-llm-stage2-skip-{}-{nanos}.png",
        std::process::id()
    ));
    std::fs::write(
        &image_path,
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
    )
    .expect("write temp image");
    let config = AiConfig {
        llm_base_url: format!("http://{addr}/v1"),
        ..AiConfig::default()
    };
    let extraction = extract_capture(&config, "   ", Some(&image_path))
        .await
        .expect("discarded image-only extraction");
    let _ = std::fs::remove_file(&image_path);

    assert_eq!(
        requests.load(Ordering::SeqCst),
        1,
        "Stage 1 only: Stage 2 must not be requested"
    );
    assert!(!extraction.keep_image);
    assert_eq!(
        extraction.discard_reason.as_deref(),
        Some("Phone lockscreen")
    );
    assert_eq!(extraction.title, "Phone lockscreen");
    assert_eq!(extraction.summary, "A phone lock screen showing the time.");
    assert!(extraction.tags.is_empty());
    assert!(extraction.extracted_tasks.is_empty());
}

#[tokio::test]
async fn degraded_stage1_preserves_attached_image() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::integrations::ai::AiConfig;

    let text_json = r#"{"title":"Note with screenshot","summary":"Keep the attached screenshot.","tags":["note"],"extracted_tasks":[]}"#;
    let ok_body = serde_json::json!({
        "choices": [{ "message": { "content": text_json } }]
    })
    .to_string();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0_u8; 8192];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let response = if req.contains("\"image_url\"") {
                "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_owned()
            } else {
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    ok_body.len(),
                    ok_body
                )
            };
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let image_path = std::env::temp_dir().join(format!(
        "oe-llm-stage1-reject-{}-{nanos}.png",
        std::process::id()
    ));
    std::fs::write(
        &image_path,
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
    )
    .expect("write temp image");
    let config = AiConfig {
        llm_base_url: format!("http://{addr}/v1"),
        ..AiConfig::default()
    };
    let extraction = extract_capture(&config, "note with screenshot", Some(&image_path))
        .await
        .expect("degraded Stage 1 still falls back to text extraction");
    let _ = std::fs::remove_file(&image_path);

    assert!(extraction.keep_image);
    assert_eq!(extraction.discard_reason, None);
}

#[tokio::test]
async fn stage1_parse_error_degrades_to_stage2_and_preserves_image() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::integrations::ai::AiConfig;

    let text_json = r#"{"title":"Stage 2 title","summary":"Stage 2 summary.","tags":["note"],"extracted_tasks":[]}"#;
    let ok_body = serde_json::json!({
        "choices": [{ "message": { "content": text_json } }]
    })
    .to_string();
    let malformed_body = "{not valid json";
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let requests = Arc::new(AtomicUsize::new(0));
    let server_requests = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let index = server_requests.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0_u8; 8192];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let body = if index == 0 && req.contains("\"image_url\"") {
                malformed_body.to_owned()
            } else {
                ok_body.clone()
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let image_path = std::env::temp_dir().join(format!(
        "oe-llm-stage1-parse-{}-{nanos}.png",
        std::process::id()
    ));
    std::fs::write(
        &image_path,
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
    )
    .expect("write temp image");
    let config = AiConfig {
        llm_base_url: format!("http://{addr}/v1"),
        ..AiConfig::default()
    };
    let extraction = extract_capture(&config, "typed note", Some(&image_path))
        .await
        .expect("malformed Stage 1 JSON degrades to Stage 2");
    let _ = std::fs::remove_file(&image_path);

    assert_eq!(requests.load(Ordering::SeqCst), 2);
    assert_eq!(extraction.title, "Stage 2 title");
    assert_eq!(extraction.summary, "Stage 2 summary.");
    assert!(extraction.keep_image);
    assert_eq!(extraction.discard_reason, None);
}

#[tokio::test]
async fn empty_image_only_capture_skips_stage2_after_failed_gate() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::integrations::ai::AiConfig;

    // Every Stage 1 vision attempt is rejected (HTTP 400), so the gate
    // degrades to `None` and the image-only capture must short-circuit
    // Stage 2 with the deterministic "Screenshot captured" fallback.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let requests = Arc::new(AtomicUsize::new(0));
    let server_requests = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            server_requests.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0_u8; 8192];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let response = if req.contains("\"image_url\"") {
                "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_owned()
            } else {
                // Stage 2 must never be reached: fail loudly if it is.
                "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_owned()
            };
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let image_path = std::env::temp_dir().join(format!(
        "oe-llm-stage2-empty-{}-{nanos}.png",
        std::process::id()
    ));
    std::fs::write(
        &image_path,
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
    )
    .expect("write temp image");
    let config = AiConfig {
        llm_base_url: format!("http://{addr}/v1"),
        ..AiConfig::default()
    };
    let extraction = extract_capture(&config, "   ", Some(&image_path))
        .await
        .expect("empty image-only capture returns the deterministic fallback");
    let _ = std::fs::remove_file(&image_path);

    assert_eq!(
        requests.load(Ordering::SeqCst),
        2,
        "only the two failed Stage 1 vision attempts may reach the server"
    );
    assert!(extraction.keep_image);
    assert_eq!(extraction.discard_reason, None);
    assert_eq!(extraction.title, "Screenshot captured");
    assert_eq!(extraction.summary, "Screenshot captured.");
    assert!(extraction.tags.is_empty());
    assert!(extraction.extracted_tasks.is_empty());
}

#[tokio::test]
async fn empty_gate_stage2_text_skips_request_for_image_only_capture() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::integrations::ai::AiConfig;

    // A successful Stage 1 gate with an empty scene/OCR yields empty
    // `stage2_text` for an image-only capture: Stage 2 must be skipped.
    let gate_json =
        r#"{"screen_type":"useful_content","discard_reason":null,"scene":"","ocr_text":""}"#;
    let response_body = serde_json::json!({
        "choices": [{
            "message": { "content": gate_json }
        }]
    })
    .to_string();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let requests = Arc::new(AtomicUsize::new(0));
    let server_requests = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            server_requests.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0_u8; 8192];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let response = if req.contains("\"image_url\"") {
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    response_body.len(),
                    response_body
                )
            } else {
                // Stage 2 must never be reached: fail loudly if it is.
                "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_owned()
            };
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let image_path = std::env::temp_dir().join(format!(
        "oe-llm-stage2-emptygate-{}-{nanos}.png",
        std::process::id()
    ));
    std::fs::write(
        &image_path,
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
    )
    .expect("write temp image");
    let config = AiConfig {
        llm_base_url: format!("http://{addr}/v1"),
        ..AiConfig::default()
    };
    let extraction = extract_capture(&config, "", Some(&image_path))
        .await
        .expect("empty gate text returns the deterministic fallback");
    let _ = std::fs::remove_file(&image_path);

    assert_eq!(
        requests.load(Ordering::SeqCst),
        1,
        "only the Stage 1 vision call may reach the server"
    );
    assert!(extraction.keep_image);
    assert_eq!(extraction.discard_reason, None);
    assert_eq!(extraction.title, "Screenshot captured");
    assert_eq!(extraction.summary, "Screenshot captured.");
    assert!(extraction.tags.is_empty());
    assert!(extraction.extracted_tasks.is_empty());
}

#[tokio::test]
async fn stage1_non_parse_error_propagates() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::integrations::ai::AiConfig;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let requests = Arc::new(AtomicUsize::new(0));
    let server_requests = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            server_requests.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0_u8; 8192];
            let _ = socket.read(&mut buf).await;
            let response =
                "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let image_path = std::env::temp_dir().join(format!(
        "oe-llm-stage1-error-{}-{nanos}.png",
        std::process::id()
    ));
    std::fs::write(
        &image_path,
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
    )
    .expect("write temp image");
    let config = AiConfig {
        llm_base_url: format!("http://{addr}/v1"),
        ..AiConfig::default()
    };
    let err = extract_capture(&config, "typed note", Some(&image_path))
        .await
        .expect_err("non-parse Stage 1 failure must propagate");
    let _ = std::fs::remove_file(&image_path);

    assert!(matches!(err, AiError::Unavailable(_)));
    assert_eq!(requests.load(Ordering::SeqCst), 1);
}

#[test]
fn vision_gate_keeps_useful_content_and_combines_texts() {
    let gate = VisionGateResult {
        screen_type: "useful_content".to_owned(),
        discard_reason: Some("ignored".to_owned()),
        ocr_text: "Milk\nEggs".to_owned(),
        scene: "A shopping list on a table.".to_owned(),
    };
    let decision: GateDecision = apply_vision_gate("buy groceries tomorrow", &gate);
    assert!(decision.keep_image);
    assert_eq!(decision.discard_reason, None);
    assert!(decision.stage2_text.contains("buy groceries tomorrow"));
    assert!(decision.stage2_text.contains("Milk\nEggs"));
    assert!(decision.stage2_text.contains("A shopping list on a table."));
}

#[test]
fn vision_gate_passes_scene_and_ocr_for_image_only_capture() {
    let gate = VisionGateResult {
        screen_type: "useful_content".to_owned(),
        discard_reason: None,
        ocr_text: "Event: Friday 19:00".to_owned(),
        scene: "A concert ticket on a desk.".to_owned(),
    };
    let decision = apply_vision_gate("   ", &gate);
    assert!(decision.keep_image);
    assert_eq!(decision.discard_reason, None);
    assert!(decision.stage2_text.contains("A concert ticket on a desk."));
    assert!(decision.stage2_text.contains("Event: Friday 19:00"));
}

#[test]
fn vision_gate_discards_non_useful_screens_and_ignores_image_text_with_note() {
    for (screen_type, reason) in [
        ("lockscreen", "Phone lockscreen"),
        ("homescreen", "Phone homescreen"),
    ] {
        let gate = VisionGateResult {
            screen_type: screen_type.to_owned(),
            discard_reason: None,
            ocr_text: "SHOULD NOT LEAK".to_owned(),
            scene: "A phone lock screen.".to_owned(),
        };
        let decision = apply_vision_gate("call mom friday", &gate);
        assert!(!decision.keep_image);
        assert_eq!(decision.discard_reason.as_deref(), Some(reason));
        assert_eq!(decision.stage2_text, "call mom friday");
    }
}

#[test]
fn vision_gate_preserves_stage1_discard_reason_and_image_only_scene() {
    let gate = VisionGateResult {
        screen_type: "lockscreen".to_owned(),
        discard_reason: Some("Phone lock screen with clock".to_owned()),
        ocr_text: "10:42".to_owned(),
        scene: "A phone lock screen showing the time.".to_owned(),
    };
    let decision = apply_vision_gate("", &gate);
    assert!(!decision.keep_image);
    assert_eq!(
        decision.discard_reason.as_deref(),
        Some("Phone lock screen with clock")
    );
    assert!(
        decision
            .stage2_text
            .contains("A phone lock screen showing the time.")
    );
    assert!(decision.stage2_text.contains("10:42"));
}

#[test]
fn vision_gate_rejects_unknown_screen_type() {
    let gate = VisionGateResult {
        screen_type: "something_else".to_owned(),
        discard_reason: None,
        ocr_text: String::new(),
        scene: String::new(),
    };
    let decision = apply_vision_gate("note", &gate);
    assert!(!decision.keep_image);
    assert_eq!(decision.discard_reason.as_deref(), Some("Unrelated screen"));
}

#[test]
fn text_only_extraction_locks_image_gate_off() {
    let mut extraction: LlmExtraction = parse_llm_json(SAMPLE).expect("sample");
    extraction.keep_image = true;
    extraction.discard_reason = Some("stale".to_owned());
    lock_text_only_extraction(&mut extraction);
    assert!(!extraction.keep_image);
    assert_eq!(extraction.discard_reason, None);
}

#[test]
fn degraded_retry_covers_field_and_vision_rejections() {
    assert!(retriable_rejection(400));
    assert!(retriable_rejection(500));
    assert!(!retriable_rejection(404));
    assert!(!retriable_rejection(429));
    assert!(!retriable_rejection(503));
}

#[test]
fn text_only_retry_covers_vision_rejection_codes() {
    assert!(should_retry_text_only(400, true));
    assert!(should_retry_text_only(500, true));
    assert!(!should_retry_text_only(404, true));
    assert!(!should_retry_text_only(429, true));
    assert!(!should_retry_text_only(503, true));
    assert!(!should_retry_text_only(400, false));
    assert!(!should_retry_text_only(200, true));
}

#[test]
fn image_mime_sniffing_covers_jpeg_png_webp_and_fallback() {
    assert_eq!(
        sniff_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00]),
        "image/jpeg"
    );
    assert_eq!(
        sniff_image_mime(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]),
        "image/png"
    );
    assert_eq!(
        sniff_image_mime(b"RIFF\x00\x10\x00\x00WEBPVP8 "),
        "image/webp"
    );
    // Too short for a WEBP container, and a RIFF that is not WEBP.
    assert_eq!(sniff_image_mime(b"RIFFshort"), "image/png");
    assert_eq!(sniff_image_mime(b"RIFF\x00\x10\x00\x00AVI "), "image/png");
    // Unknown bytes and empty input fall back to PNG (screenshot default).
    assert_eq!(sniff_image_mime(b"GIF89a?"), "image/png");
    assert_eq!(sniff_image_mime(&[]), "image/png");
}

#[test]
fn parse_vision_json_rejects_unknown_screen_type_variants() {
    for bad in ["widget", "useful", "screenshot", "photo", "essencia_ui", ""] {
        let raw =
            format!(r#"{{"screen_type":"{bad}","discard_reason":null,"ocr_text":"","scene":"x"}}"#);
        assert!(
            matches!(parse_vision_json(&raw), Err(AiError::Parse(_))),
            "expected Parse error for screen_type={bad:?}"
        );
    }
}

#[test]
fn truncated_vision_json_salvages_clean_screen_type_and_partial_ocr() {
    // Cut off mid-`ocr_text`: scene + partial OCR are recovered.
    let truncated = r#"{"screen_type":"useful_content","discard_reason":null,"scene":"A concert ticket","ocr_text":"Event: Friday 19:0"#;
    let gate = parse_vision_json(truncated).expect("truncated JSON salvages");
    assert_eq!(gate.screen_type, "useful_content");
    assert_eq!(gate.discard_reason, None);
    assert_eq!(gate.scene, "A concert ticket");
    assert_eq!(gate.ocr_text, "Event: Friday 19:0");

    // Cut off mid-`scene` (before any OCR): salvage still succeeds.
    let cut_in_scene = r#"{"screen_type":"lockscreen","discard_reason":"Phone lockscreen","scene":"A phone lock s"#;
    let gate = parse_vision_json(cut_in_scene).expect("truncation before OCR salvages");
    assert_eq!(gate.screen_type, "lockscreen");
    assert_eq!(gate.discard_reason.as_deref(), Some("Phone lockscreen"));
    assert_eq!(gate.scene, "A phone lock s");
    assert!(gate.ocr_text.is_empty());

    // Think block + fence wrapper around a truncated reply.
    let wrapped = format!(
        "<think>classify</think>\n```json\n{}\n```",
        r#"{"screen_type":"homescreen","discard_reason":null,"scene":"Empty home"#
    );
    let gate = parse_vision_json(&wrapped).expect("wrapped truncation salvages");
    assert_eq!(gate.screen_type, "homescreen");
}

#[test]
fn spaced_json_truncated_vision_reply_salvages() {
    // Standard spaced JSON (`"key": "value"`) cut off mid-`ocr_text`.
    let spaced = r#"{"screen_type": "useful_content", "discard_reason": null, "scene": "A transit card", "ocr_text": "Zone 2 to central, fare 2.50"#;
    let gate = parse_vision_json(spaced).expect("spaced truncated JSON salvages");
    assert_eq!(gate.screen_type, "useful_content");
    assert_eq!(gate.discard_reason, None);
    assert_eq!(gate.scene, "A transit card");
    assert_eq!(gate.ocr_text, "Zone 2 to central, fare 2.50");

    // Cut off mid-`scene` with spaced separators: salvage still succeeds.
    let cut_in_scene = r#"{"screen_type": "lockscreen", "discard_reason": "Phone lockscreen", "scene": "A phone lock s"#;
    let gate = parse_vision_json(cut_in_scene).expect("spaced truncation before OCR salvages");
    assert_eq!(gate.screen_type, "lockscreen");
    assert_eq!(gate.discard_reason.as_deref(), Some("Phone lockscreen"));
    assert_eq!(gate.scene, "A phone lock s");
    assert!(gate.ocr_text.is_empty());
}

#[test]
fn truncated_vision_json_without_clean_screen_type_stays_a_parse_error() {
    for bad in [
        r#"{"screen_typ":"useful_content","scene":"x"#,
        r#"{"screen_type":null,"scene":"x"#,
        r#"{"screen_type":"essencia_ui","scene":"x"#,
        r#"{"discard_reason":null,"scene":"x"#,
    ] {
        assert!(
            matches!(parse_vision_json(bad), Err(AiError::Parse(_))),
            "expected Parse error for truncated reply {bad:?}"
        );
    }
}

#[test]
fn user_references_visual_overrides_discard_gate_but_not_unrelated_notes() {
    let gate = VisionGateResult {
        screen_type: "homescreen".to_owned(),
        discard_reason: Some("Phone homescreen".to_owned()),
        ocr_text: "20:15".to_owned(),
        scene: "A dark theme widget grid with a photo.".to_owned(),
    };

    let visual_note = "screenshot with clock, weather, dark theme widgets and a photo";
    assert!(user_references_visual(visual_note));
    let overridden = apply_vision_gate(visual_note, &gate);
    assert!(overridden.keep_image);
    assert_eq!(overridden.discard_reason, None);
    assert!(overridden.stage2_text.contains("Image scene:"));
    assert!(overridden.stage2_text.contains("Image text:"));

    let unrelated = "call the dentist tomorrow about moving my appointment";
    assert!(!user_references_visual(unrelated));
    let discarded = apply_vision_gate(unrelated, &gate);
    assert!(!discarded.keep_image);
    assert_eq!(
        discarded.discard_reason.as_deref(),
        Some("Phone homescreen")
    );

    // Substring inside a larger word must not trigger the override.
    assert!(!user_references_visual("turn off screensaver"));
}

#[test]
fn parse_model_ids_reads_openai_models_list_and_skips_blanks() {
    let body = r#"{"object":"list","data":[{"id":"qwen4-35b-a3b-ukisai-gsq-rco-iq3_s"},{"id":"  "},{"other":1}]}"#;
    assert_eq!(
        parse_model_ids(body),
        vec!["qwen4-35b-a3b-ukisai-gsq-rco-iq3_s"]
    );
    assert!(parse_model_ids("not json").is_empty());
    assert!(parse_model_ids(r#"{"data":[]}"#).is_empty());
}

#[test]
fn format_llm_health_detail_surfaces_loaded_model_or_mismatch() {
    let url = "http://127.0.0.1:8080/v1/models";
    let body = r#"{"data":[{"id":"qwen4-35b-a3b-ukisai-gsq-rco-iq3_s"}]}"#;
    let matched = format_llm_health_detail(
        url,
        reqwest::StatusCode::OK,
        "qwen4-35b-a3b-ukisai-gsq-rco-iq3_s",
        body,
    );
    assert!(matched.contains("model 'qwen4-35b-a3b-ukisai-gsq-rco-iq3_s' loaded"));

    let mismatch = format_llm_health_detail(url, reqwest::StatusCode::OK, "qwen3.5-2b", body);
    assert!(mismatch.contains("loaded: qwen4-35b-a3b-ukisai-gsq-rco-iq3_s"));
    assert!(mismatch.contains("configured 'qwen3.5-2b' not listed"));

    let plain = format_llm_health_detail(url, reqwest::StatusCode::OK, "qwen3.5-2b", "ok");
    assert_eq!(
        plain,
        "LLM reachable at http://127.0.0.1:8080/v1/models (HTTP 200 OK)"
    );

    let no_cfg = format_llm_health_detail(url, reqwest::StatusCode::OK, "  ", body);
    assert!(no_cfg.contains("loaded: qwen4-35b-a3b-ukisai-gsq-rco-iq3_s"));
    assert!(!no_cfg.contains("configured"));
}

#[test]
fn format_http_error_extracts_openai_message_and_truncates_utf8_safely() {
    let url = "http://127.0.0.1:8080/v1/chat/completions";
    let strata_404 = r#"{"error":{"message":"The model 'qwen3.5-2b' is not loaded; currently serving 'qwen4-35b-a3b-ukisai-gsq-rco-iq3_s'","code":"model_not_found"}}"#;
    let formatted = format_http_error(url, reqwest::StatusCode::NOT_FOUND, strata_404);
    assert_eq!(
        formatted,
        "LLM endpoint http://127.0.0.1:8080/v1/chat/completions returned HTTP 404 Not Found: The model 'qwen3.5-2b' is not loaded; currently serving 'qwen4-35b-a3b-ukisai-gsq-rco-iq3_s'"
    );

    let empty = format_http_error(url, reqwest::StatusCode::BAD_GATEWAY, "   ");
    assert_eq!(
        empty,
        "LLM endpoint http://127.0.0.1:8080/v1/chat/completions returned HTTP 502 Bad Gateway"
    );

    let long_utf8 = "é".repeat(300);
    let truncated = format_http_error(url, reqwest::StatusCode::NOT_FOUND, &long_utf8);
    assert!(truncated.ends_with("..."));
    assert!(truncated.contains(&"é".repeat(MAX_HTTP_ERROR_DETAIL_CHARS)));
}

#[test]
fn bearer_header_value_tracks_configured_api_key() {
    let keyed = bearer_header_value("sk-test-123").expect("configured key builds a header");
    assert_eq!(keyed, "Bearer sk-test-123");
    // Surrounding whitespace is trimmed like the other config strings.
    let padded = bearer_header_value("  sk-test-123  ").expect("padded key trims");
    assert_eq!(padded, "Bearer sk-test-123");
    // Blank keys never produce an auth header.
    assert_eq!(bearer_header_value(""), None);
    assert_eq!(bearer_header_value("   "), None);
    // Characters illegal in a header value drop the header instead of panicking.
    assert_eq!(bearer_header_value("sk\nbad"), None);
}

#[test]
fn llm_auth_headers_present_only_with_api_key() {
    use crate::integrations::ai::AiConfig;

    let keyed = AiConfig {
        llm_api_key: "sk-test-123".to_owned(),
        ..AiConfig::default()
    };
    let headers = llm_auth_headers(&keyed);
    assert_eq!(
        headers
            .get(reqwest::header::AUTHORIZATION)
            .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned()),
        Some("Bearer sk-test-123".to_owned())
    );

    let blank = AiConfig::default();
    assert!(blank.llm_api_key.is_empty());
    assert!(llm_auth_headers(&blank).is_empty());
}

#[test]
fn legacy_ai_config_json_without_api_key_deserializes_cleanly() {
    use crate::integrations::ai::AiConfig;

    // Pre-existing persisted configs lack `llm_api_key`; the struct-level
    // `#[serde(default)]` must fill the empty-string default, not fail.
    let config: AiConfig = serde_json::from_str(r#"{"llm_base_url":"http://127.0.0.1:1/v1"}"#)
        .expect("legacy config deserializes");
    assert!(config.llm_api_key.is_empty());
    assert_eq!(config.llm_base_url, "http://127.0.0.1:1/v1");
}

#[test]
fn redact_secret_strips_api_key_from_error_text() {
    let leaked = "LLM endpoint returned HTTP 401: invalid token sk-test-123";
    let redacted = redact_secret(leaked, "sk-test-123");
    assert_eq!(
        redacted,
        "LLM endpoint returned HTTP 401: invalid token [redacted]"
    );
    assert!(!redacted.contains("sk-test-123"));

    // A blank key or an absent key leaves the text untouched.
    assert_eq!(redact_secret(leaked, ""), leaked);
    assert_eq!(redact_secret(leaked, "sk-other"), leaked);

    // End-to-end: a server echoing the key in `error.message` never leaks it
    // through the formatted HTTP error either.
    let url = "http://127.0.0.1:8080/v1/chat/completions";
    let echoed = r#"{"error":{"message":"Authorization header contains sk-test-123"}}"#;
    let formatted = redact_secret(
        &format_http_error(url, reqwest::StatusCode::UNAUTHORIZED, echoed),
        "sk-test-123",
    );
    assert!(formatted.contains("[redacted]"));
    assert!(!formatted.contains("sk-test-123"));
}

#[tokio::test]
async fn bearer_header_sent_only_when_api_key_configured() {
    use std::sync::Arc;
    use std::sync::Mutex;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::integrations::ai::AiConfig;

    // Captured `authorization` header value per received request (None = absent).
    let seen: Arc<Mutex<Vec<Option<String>>>> = Arc::new(Mutex::new(Vec::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let seen_server = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            // Read until the header block terminates so headers are captured
            // even when the request line and headers split across reads.
            let mut head = Vec::new();
            let mut buf = [0_u8; 4096];
            while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = match socket.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(count) => count,
                };
                head.extend_from_slice(&buf[..read]);
            }
            let head_text = String::from_utf8_lossy(&head).to_string();
            let path = head_text
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("")
                .to_owned();
            let auth = head_text
                .lines()
                .find(|line| line.to_ascii_lowercase().starts_with("authorization:"))
                .and_then(|line| {
                    line.split_once(':')
                        .map(|(_, value)| value.trim().to_owned())
                });
            seen_server.lock().expect("capture lock").push(auth);
            let body = if path.ends_with("/models") {
                serde_json::json!({ "data": [{ "id": "qwen3.5-2b" }] })
            } else {
                serde_json::json!({ "choices": [{ "message": { "content": SAMPLE } }] })
            };
            let body = body.to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let base = format!("http://{addr}/v1");
    let keyed = AiConfig {
        llm_base_url: base.clone(),
        llm_api_key: "sk-test-123".to_owned(),
        ..AiConfig::default()
    };
    let (ok, detail) = check_llm_health(&keyed).await;
    assert!(ok, "keyed /models probe must succeed: {detail}");
    let extraction = stage2_extraction(&keyed, "note", None, None)
        .await
        .expect("keyed /chat/completions extraction");
    assert_eq!(extraction.title, "Wireframe review");

    let plain = AiConfig {
        llm_base_url: base,
        ..AiConfig::default()
    };
    let (ok, detail) = check_llm_health(&plain).await;
    assert!(ok, "keyless /models probe must succeed: {detail}");
    let _ = stage2_extraction(&plain, "note", None, None)
        .await
        .expect("keyless /chat/completions extraction");

    let seen = seen.lock().expect("capture lock");
    assert_eq!(seen.len(), 4, "one request per probe/extraction pair");
    assert_eq!(seen[0].as_deref(), Some("Bearer sk-test-123"));
    assert_eq!(seen[1].as_deref(), Some("Bearer sk-test-123"));
    assert_eq!(seen[2], None, "blank key omits the header on /models");
    assert_eq!(
        seen[3], None,
        "blank key omits the header on /chat/completions"
    );
}

#[test]
fn llm_json_schemas_parse_as_valid_json() {
    // Every schema constant must be valid JSON (contract gate): parse each
    // one and spot-check the Tape Mode slice 1 unified key_points keys.
    for schema in [
        EXTRACTION_JSON_SCHEMA,
        VISION_GATE_JSON_SCHEMA,
        TAPE_CLASSIFY_JSON_SCHEMA,
        MEETING_MAP_JSON_SCHEMA,
        MEETING_REDUCE_JSON_SCHEMA,
    ] {
        let parsed: serde_json::Value = serde_json::from_str(schema).expect("schema JSON");
        assert_eq!(parsed["type"], "object");
        assert_eq!(parsed["additionalProperties"], false);
    }
    // Unified key_points schemas: no legacy decisions/key_decisions keys.
    for schema in [MEETING_MAP_JSON_SCHEMA, MEETING_REDUCE_JSON_SCHEMA] {
        let parsed: serde_json::Value = serde_json::from_str(schema).expect("schema JSON");
        let required = parsed["required"].as_array().expect("required");
        assert!(required.iter().any(|key| key == "key_points"));
        assert!(
            !required
                .iter()
                .any(|key| key == "decisions" || key == "key_decisions")
        );
    }
    // The strict response formats mirror the shared schema strings.
    let map: serde_json::Value = serde_json::from_str(MEETING_MAP_JSON_SCHEMA).expect("map schema");
    assert_eq!(
        meeting_map_response_format()["json_schema"]["schema"],
        map,
        "map response format must mirror MEETING_MAP_JSON_SCHEMA"
    );
    let reduce: serde_json::Value =
        serde_json::from_str(MEETING_REDUCE_JSON_SCHEMA).expect("reduce schema");
    assert_eq!(
        meeting_reduce_response_format()["json_schema"]["schema"],
        reduce,
        "reduce response format must mirror MEETING_REDUCE_JSON_SCHEMA"
    );
}

#[test]
fn tape_prompts_and_schemas_cover_all_four_kinds() {
    // Classifier schema: strict single-key object with the four kinds.
    let classify: serde_json::Value =
        serde_json::from_str(TAPE_CLASSIFY_JSON_SCHEMA).expect("classify schema JSON");
    assert_eq!(classify["additionalProperties"], false);
    let kinds = classify["properties"]["kind"]["enum"]
        .as_array()
        .expect("enum");
    assert_eq!(
        kinds,
        &vec![
            serde_json::json!("meeting"),
            serde_json::json!("lecture"),
            serde_json::json!("interview"),
            serde_json::json!("general"),
        ]
    );

    // Every prompt selects its schema, and every variant carries the
    // Marked moments emphasis rule.
    for kind in [
        TapeKind::Meeting,
        TapeKind::Lecture,
        TapeKind::Interview,
        TapeKind::General,
    ] {
        assert_eq!(
            json_schema_for_system_prompt(&tape_map_prompt(kind)),
            Some(MEETING_MAP_JSON_SCHEMA),
            "map {kind:?}"
        );
        assert_eq!(
            json_schema_for_system_prompt(&tape_reduce_prompt(kind)),
            Some(MEETING_REDUCE_JSON_SCHEMA),
            "reduce {kind:?}"
        );
        assert!(tape_map_prompt(kind).contains("Marked moments:"));
        assert!(tape_reduce_prompt(kind).contains("Marked moments:"));
        assert!(tape_map_prompt(kind).contains("key_points"));
        assert!(tape_reduce_prompt(kind).contains("key_points"));
    }
    assert_eq!(
        json_schema_for_system_prompt(TAPE_CLASSIFY_PROMPT),
        Some(TAPE_CLASSIFY_JSON_SCHEMA)
    );
    // The Meeting variants stay byte-identical to the legacy aliases.
    assert_eq!(tape_map_prompt(TapeKind::Meeting), MEETING_MAP_PROMPT);
    assert_eq!(tape_reduce_prompt(TapeKind::Meeting), MEETING_REDUCE_PROMPT);
    // The kinds differ where it matters.
    assert!(tape_map_prompt(TapeKind::Lecture).contains("lecture transcript"));
    assert!(tape_map_prompt(TapeKind::Interview).contains("interview transcript"));
    assert!(tape_map_prompt(TapeKind::General).contains("recording transcript"));
    assert!(
        tape_reduce_prompt(TapeKind::Lecture).contains("Key concepts")
            || tape_reduce_prompt(TapeKind::Lecture).contains("lecture")
    );
    // Pre-existing routing stays intact.
    assert_eq!(
        json_schema_for_system_prompt(VISION_GATE_PROMPT),
        Some(VISION_GATE_JSON_SCHEMA)
    );
    assert_eq!(
        json_schema_for_system_prompt(SYSTEM_PROMPT),
        Some(EXTRACTION_JSON_SCHEMA)
    );
    assert_eq!(json_schema_for_system_prompt("custom"), None);
}

#[test]
fn parse_tape_classify_body_accepts_bare_word_replies() {
    let body_for = |content: &str| {
        serde_json::json!({
            "choices": [{ "message": { "content": content }, "finish_reason": "stop" }]
        })
        .to_string()
    };
    assert_eq!(
        parse_tape_classify_body(&body_for("interview")).expect("bare interview"),
        "interview"
    );
    assert_eq!(
        parse_tape_classify_body(&body_for("  Meeting.\n")).expect("bare meeting"),
        "meeting"
    );
    assert_eq!(
        parse_tape_classify_body(&body_for("`lecture`")).expect("backtick lecture"),
        "lecture"
    );
    assert_eq!(
        parse_tape_classify_body(&body_for("kind: general")).expect("kind: general"),
        "general"
    );
    assert_eq!(
        parse_tape_classify_body(&body_for(r#"{"kind":"interview"}"#)).expect("json"),
        "interview"
    );
    assert!(parse_tape_classify_body(&body_for("unknown")).is_err());
}

#[tokio::test]
async fn complete_structured_json_repairs_unquoted_tags_array() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let raw = "```json\n{\n  \"title\": \"weekly student success meeting\",\n  \"overview\": \"Discussed attendance.\",\n  \"key_points\": [\"Check Friday absences\"],\n  \"open_items\": [],\n  \"highlights\": [],\n  \"tags\": [\n    attendance, health, student support, family issues\n  ],\n  \"tasks\": [\n    {\n      \"title\": \"Organize a pancake breakfast\",\n      \"due_text\": \"\"\n    }\n  ]\n}\n```";
    let repaired = repair_unquoted_array_items(extract_json_object(raw).expect("json obj"));
    let parsed_local: serde_json::Value =
        serde_json::from_str(&repaired).expect("repaired local JSON");
    assert_eq!(
        parsed_local["tags"],
        serde_json::json!(["attendance", "health", "student support", "family issues"])
    );

    let ok_body = serde_json::json!({
        "choices": [{ "message": { "content": raw }, "finish_reason": "stop" }]
    })
    .to_string();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0_u8; 8192];
            let _ = socket.read(&mut buf).await;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                ok_body.len(),
                ok_body
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let config = crate::integrations::ai::AiConfig {
        llm_base_url: format!("http://{addr}/v1"),
        ..crate::integrations::ai::AiConfig::default()
    };
    let value = complete_structured_json(
        &config,
        "reduce prompt",
        &meeting_reduce_response_format(),
        "merged text",
        false,
    )
    .await
    .expect("complete_structured_json repairs unquoted tags array");
    assert_eq!(
        value["tags"],
        serde_json::json!(["attendance", "health", "student support", "family issues"])
    );
    assert_eq!(
        value["tasks"],
        serde_json::json!([{ "title": "Organize a pancake breakfast", "due_text": "" }])
    );
}
