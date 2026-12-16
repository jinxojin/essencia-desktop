//! Layer 4 — Gemma 4 E2B multimodal extraction client.
//!
//! OpenAI-compatible `POST /chat/completions` with an inline base64 PNG
//! `image_url` content part, a strict JSON-only system prompt, and the
//! irrelevant-screen `keep_image` gate from ADR-0005. JSON parsing is a
//! pure function ([`parse_llm_json`]) so it stays unit-testable without a
//! running model. No UI, application, service, or persistence imports.

use std::path::Path;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

use crate::integrations::ai::{AiConfig, AiError, LlmExtraction};

/// Wall-clock budget for a multimodal extraction request.
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(120);
/// Probe budget for health checks.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);

/// System prompt (Prompt v6 — surgical bench-driven refinement on ADR-0098
/// Prompt v5): removes leaking concrete clock-time examples (`"today 14:35"` /
/// `"tomorrow 07:00"`), explicitly omits `due_text` on untimed notes, adds a
/// positive `keep_image: true` branch when the note refers to or depends on
/// the image, and preserves verbatim codes/numbers/addresses/URLs + input
/// language. Bench on Qwen3.5-0.8B-Q6_K (seed 42): 25/35 orig (+1), 21/38
/// strict (+3), 19/38 clean-style (+6), zero clock-time leaks (5 → 0).
/// Residual narrator voice is stripped deterministically in the services
/// pipeline (`strip_narrator_prefix`, `services::ai`).
const SYSTEM_PROMPT: &str = "You are the local capture assistant inside Essencia, running as a local model (Gemma 4 E2B or Qwen 3.5). Respond with ONLY one JSON object — never prose, never markdown fences, never backticks. The object must contain exactly these keys: \"keep_image\" (boolean), \"discard_reason\" (string or null), \"title\" (string), \"summary\" (string), \"tags\" (array of short strings), and \"extracted_tasks\" (array of objects with \"title\" and optional \"due_text\"). WRITING STYLE for title, summary, and tags: write only about the content of the note or image. NEVER refer to \"the user\" or \"User\", and never mention screenshots, extraction, keeping or discarding images, or whether a task was extracted — never narrate the process, only the content. Write summaries as plain imperatives or first-person statements in the user's own voice; never start a title or summary with \"User \" or \"The user \". Title: a short phrase in sentence case (capitalize only the first word and proper nouns), at most about 8 words, with no ending period; never begin with \"Screenshot of\". Summary: one complete sentence (two at most) ending with a period, written as a plain note stating the content, request, or facts; it must add information beyond the title, must not copy the user's words verbatim (except itemized lists, below), and must not simply repeat the title with a period added. For voice notes, clean spoken disfluencies, filler words, and false starts into clean written sentences, and fix obvious grammar slips from transcription. Tags: 2 to 4 short lowercase topic words (hyphenate multiword topics, e.g. \"plant-care\"); never use time or date words (today, tomorrow, weekday names, clock times) and never generic or process words (app, essencia, screenshot, note, text, time). When the user's text is empty or only whitespace, this is an intentional image-only capture: set \"keep_image\": true (unless it is a blank lockscreen), describe the gist of the screenshot and any salient text in the style above — name the main subject, do not inventory every icon, clock, or widget — into \"title\" and \"summary\", and set \"extracted_tasks\": [] unless the image explicitly lists a to-do. If the note consists solely of bracketed non-speech markers like \"[Music]\" or \"[silence]\" (square brackets and no other text), set \"title\": \"No speech detected\", \"summary\": \"No speech was detected in the audio.\", \"tags\": [], and \"extracted_tasks\": []. A note containing any other words, codes, or identifiers is a normal note: process its content, never as no-speech. When the user provided a text or voice note, apply the relevance gate strictly: set \"keep_image\": false with a short \"discard_reason\" whenever the screenshot is a lockscreen, homescreen, the Essencia application window itself, or an app unrelated to the user's note. If the note refers to or depends on the image (e.g. saving a list or screen shown), set \"keep_image\": true. CRITICAL: whenever \"keep_image\" is false, completely ignore the screenshot — write \"title\", \"summary\", and \"tags\" ONLY about the user's note, never about the Essencia window or desktop. Fix obvious spelling typos from the user's note in \"title\", \"summary\", and \"extracted_tasks\" (e.g. \"attent\" -> \"attend\"). Never invent actions, people, or times that are not stated in the note or image; if a word is unclear, keep it as written rather than guessing a different action (for example, do not turn a reminder into a phone call). Extract concrete to-dos into \"extracted_tasks\" preserving the exact day and time stated (never change \"today\" to \"tomorrow\"); if no day or time is stated, omit \"due_text\". A reminder, request, or errand in the note MUST also appear as an entry in \"extracted_tasks\" with its stated due time — never leave a concrete to-do only in the title and summary. Every \"extracted_tasks\" title must be a concrete verb + object phrase naming the real to-do, derived from the user's note (e.g. \"Attend annual meeting\", \"Call the plumber\") — NEVER a bare one-word verb like \"attend\" or \"call\" on its own; the capture \"title\" must likewise never be a single bare verb. MULTI-ITEM LISTS: whenever the user's note lists several items for one errand (a shopping list, a packing list, a checklist, a list of errands), emit exactly ONE entry in \"extracted_tasks\" that combines the items into a single task with the same leading verb and every item named (e.g. \"Get milk, eggs, bread, coffee\") — never one task per item — and keep the full itemized list with every item named in \"summary\". Keep exact codes, numbers, addresses, and URLs verbatim in \"summary\", and write in the same language as the note. Follow this style: concrete sentence-case title, complete-sentence summary, topical tags only.";

/// Build the `chat/completions` payload. `extended` adds the Qwen 3.5 /
/// Gemma 4 hardening fields — thinking disabled via
/// `chat_template_kwargs.enable_thinking` and strict JSON via
/// `response_format` — which older llama.cpp builds may reject; the caller
/// then retries with the plain payload.
fn chat_payload(model: &str, user_content: serde_json::Value, extended: bool) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "model": model,
        "temperature": 0.1,
        "messages": [
            { "role": "system", "content": SYSTEM_PROMPT },
            { "role": "user", "content": user_content },
        ],
    });
    if extended {
        payload["chat_template_kwargs"] = serde_json::json!({ "enable_thinking": false });
        payload["response_format"] = serde_json::json!({ "type": "json_object" });
    }
    payload
}

/// Run the Gemma 4 E2B vision+text extraction over the user's utterance
/// and optional screenshot. Returns the structured [`LlmExtraction`],
/// including the `keep_image` relevance gate.
pub async fn extract_capture(
    config: &AiConfig,
    user_text: &str,
    image_path: Option<&Path>,
) -> Result<LlmExtraction, AiError> {
    let text_part = serde_json::json!({ "type": "text", "text": user_text });
    let mut user_content = Vec::new();
    let mut had_image = false;
    if let Some(path) = image_path
        && let Ok(bytes) = tokio::fs::read(path).await
    {
        let data_url = format!("data:image/png;base64,{}", BASE64.encode(bytes));
        user_content.push(serde_json::json!({
            "type": "image_url",
            "image_url": { "url": data_url },
        }));
        had_image = true;
    }
    user_content.push(text_part.clone());

    let url = format!(
        "{}/chat/completions",
        config.llm_base_url.trim_end_matches('/')
    );
    let client = reqwest::Client::builder()
        .timeout(EXTRACT_TIMEOUT)
        .build()
        .map_err(AiError::Http)?;

    // Degraded-retry ladder (Milestone C5): extended payload (thinking off +
    // json_object) -> plain payload -> text-only plain payload. Engines
    // without a loaded vision projector and older llama.cpp builds that
    // reject the extra fields answer with HTTP 400/500, which is the only
    // status worth retrying; anything else fails immediately.
    let text_only_content = vec![serde_json::json!({ "type": "text", "text": user_text })];
    let mut attempts: Vec<(bool, bool)> = vec![(true, had_image), (false, had_image)];
    if had_image {
        attempts.push((false, false));
    }
    let mut last_status: Option<reqwest::StatusCode> = None;
    for (extended, with_image) in attempts {
        let content = if with_image {
            user_content.clone()
        } else {
            text_only_content.clone()
        };
        let payload = chat_payload(
            &config.llm_model,
            serde_json::Value::Array(content),
            extended,
        );
        let response = client
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(AiError::Http)?;
        let status = response.status();
        if status.is_success() {
            let body = response.text().await.map_err(AiError::Http)?;
            return parse_completion_body(&body);
        }
        if !retriable_rejection(status.as_u16()) {
            return Err(AiError::Unavailable(format!(
                "LLM endpoint {url} returned HTTP {status}"
            )));
        }
        last_status = Some(status);
    }
    Err(AiError::Unavailable(format!(
        "LLM endpoint {url} returned HTTP {} on every retry",
        last_status
            .map(|status| status.to_string())
            .unwrap_or_default()
    )))
}

/// `true` when a failed `chat/completions` request is worth a degraded
/// retry: HTTP 400/500 covers both vision-payload and extra-field
/// rejections (pure, unit-tested).
fn retriable_rejection(status_code: u16) -> bool {
    status_code == 400 || status_code == 500
}

/// `true` when a failed request carrying an inline `image_url` part should
/// be retried text-only: the endpoint rejected the vision payload with
/// HTTP 400 or 500 (pure, unit-tested).
pub fn should_retry_text_only(status_code: u16, had_image: bool) -> bool {
    had_image && (status_code == 400 || status_code == 500)
}

/// Read the assistant message out of a `chat/completions` JSON body and
/// parse it into an [`LlmExtraction`].
fn parse_completion_body(body: &str) -> Result<LlmExtraction, AiError> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|err| AiError::Parse(format!("chat/completions response is not JSON: {err}")))?;
    let raw = value
        .get("choices")
        .and_then(serde_json::Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| AiError::Parse("no assistant message content in response".to_owned()))?;
    parse_llm_json(raw)
}

/// Parse the model's reply into an [`LlmExtraction`]: strips a stray
/// `<think>...</think>` reasoning block (Qwen 3.5 leaks it even with
/// thinking disabled), optional ```` ```json ... ``` ```` fences, then reads
/// the JSON object.
pub fn parse_llm_json(raw: &str) -> Result<LlmExtraction, AiError> {
    let candidate = extract_json_object(raw)
        .ok_or_else(|| AiError::Parse("no JSON object found in the model output".to_owned()))?;
    serde_json::from_str::<LlmExtraction>(candidate)
        .map_err(|err| AiError::Parse(format!("model JSON did not match the schema: {err}")))
}

fn extract_json_object(raw: &str) -> Option<&str> {
    let mut text = raw.trim();
    if let Some(stripped) = strip_think_block(text) {
        text = stripped;
    }
    if let Some(fenced) = strip_markdown_fence(text) {
        text = fenced;
    }
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end < start {
        return None;
    }
    Some(&text[start..=end])
}

/// Drop a leading `<think>...</think>` reasoning block, returning the text
/// after it; `None` when no complete block is present.
fn strip_think_block(text: &str) -> Option<&str> {
    let open = text.find("<think>")?;
    let after_open = &text[open + "<think>".len()..];
    let close = after_open.find("</think>")?;
    Some(after_open[close + "</think>".len()..].trim_start())
}

fn strip_markdown_fence(text: &str) -> Option<&str> {
    let open = text.find("```")?;
    let after_open = &text[open + 3..];
    let body_start = after_open
        .find('\n')
        .map(|newline| open + 3 + newline + 1)
        .unwrap_or(text.len());
    let rest = &text[body_start..];
    let close = rest
        .find("```")
        .map(|index| body_start + index)
        .unwrap_or(text.len());
    Some(text[body_start..close].trim())
}

/// `true` when the local LLM answers its `/models` endpoint within 2s,
/// with a detail line explaining any failure.
pub async fn check_llm_health(config: &AiConfig) -> (bool, String) {
    let url = format!("{}/models", config.llm_base_url.trim_end_matches('/'));
    let client = match reqwest::Client::builder().timeout(HEALTH_TIMEOUT).build() {
        Ok(client) => client,
        Err(err) => return (false, format!("cannot build HTTP client: {err}")),
    };
    match client.get(&url).send().await {
        Ok(response) if response.status().is_success() => (
            true,
            format!("LLM reachable at {url} (HTTP {})", response.status()),
        ),
        Ok(response) => (false, format!("{url} returned HTTP {}", response.status())),
        Err(err) => (false, format!("{url} unreachable: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SYSTEM_PROMPT, chat_payload, parse_llm_json, retriable_rejection, should_retry_text_only,
    };
    use crate::integrations::ai::AiError;

    const SAMPLE: &str = r#"{"keep_image": true, "discard_reason": null, "title": "Wireframe review", "summary": "Notes on the desk blueprint.", "tags": ["design", "studio"], "extracted_tasks": [{"title": "Email the studio", "due_text": "tomorrow 14:00"}]}"#;

    #[test]
    fn plain_json_object_parses() {
        let extraction = parse_llm_json(SAMPLE).expect("plain JSON object");
        assert!(extraction.keep_image);
        assert!(extraction.discard_reason.is_none());
        assert_eq!(extraction.title, "Wireframe review");
        assert_eq!(extraction.tags, vec!["design", "studio"]);
        assert_eq!(extraction.extracted_tasks.len(), 1);
        assert_eq!(
            extraction.extracted_tasks[0].due_text.as_deref(),
            Some("tomorrow 14:00")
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
    }

    #[test]
    fn system_prompt_names_every_schema_key_and_the_gate() {
        for key in [
            "keep_image",
            "discard_reason",
            "title",
            "summary",
            "tags",
            "extracted_tasks",
        ] {
            assert!(SYSTEM_PROMPT.contains(key), "prompt missing key {key}");
        }
        assert!(SYSTEM_PROMPT.contains("lockscreen"));
        assert!(SYSTEM_PROMPT.contains("homescreen"));
        assert!(SYSTEM_PROMPT.contains("unrelated"));
        assert!(SYSTEM_PROMPT.contains("Essencia application window itself"));
        assert!(SYSTEM_PROMPT.contains("If the note refers to or depends on the image"));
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
    fn extended_payload_carries_thinking_off_and_json_mode() {
        let content = serde_json::json!([{ "type": "text", "text": "note" }]);
        let extended = chat_payload("test-model", content.clone(), true);
        assert_eq!(extended["model"], "test-model");
        assert_eq!(extended["chat_template_kwargs"]["enable_thinking"], false);
        assert_eq!(extended["response_format"]["type"], "json_object");
        let plain = chat_payload("test-model", content, false);
        assert!(plain.get("chat_template_kwargs").is_none());
        assert!(plain.get("response_format").is_none());
    }

    #[test]
    fn prompt_fixes_typos_and_describes_image_only_captures() {
        assert!(SYSTEM_PROMPT.contains("spelling typos"));
        assert!(SYSTEM_PROMPT.contains("image-only capture"));
        assert!(SYSTEM_PROMPT.contains("empty or only whitespace"));
        assert!(SYSTEM_PROMPT.contains("Qwen 3.5"));
    }

    #[test]
    fn prompt_requires_concrete_verb_plus_object_task_titles() {
        assert!(SYSTEM_PROMPT.contains("verb + object"));
        assert!(SYSTEM_PROMPT.contains("Attend annual meeting"));
        assert!(SYSTEM_PROMPT.contains("Call the plumber"));
        assert!(SYSTEM_PROMPT.contains("NEVER a bare one-word verb"));
        assert!(SYSTEM_PROMPT.contains("\"attend\" or \"call\""));
    }

    #[test]
    fn prompt_v5_carries_the_writing_style_and_positive_voice_rules() {
        // ADR-0098 Prompt v5 (mobile bench-proven): writing-style block,
        // abstract positive-voice rule, bracket-only non-speech rule,
        // must-extract-reminders rule, and anti-invention clause — all
        // rules-only, with Desktop's model-name clause preserved.
        for needle in [
            "Gemma 4 E2B or Qwen 3.5",
            "WRITING STYLE",
            "NEVER refer to \"the user\"",
            "never narrate the process",
            "plain imperatives or first-person statements",
            "never start a title or summary with \"User \"",
            "sentence case",
            "never begin with \"Screenshot of\"",
            "do not inventory every icon",
            "No speech detected",
            "hyphenate multiword topics",
            "must not simply repeat the title",
            "solely of bracketed non-speech markers",
            "never leave a concrete to-do only in the title and summary",
            "do not turn a reminder into a phone call",
            "never use time or date words",
        ] {
            assert!(SYSTEM_PROMPT.contains(needle), "prompt missing: {needle}");
        }
    }

    #[test]
    fn prompt_v5_has_no_worked_examples() {
        // v4/v5 (ADR-0098): worked examples hijack high-fidelity quants
        // (verbatim entity/task regurgitation on the bench).
        assert!(!SYSTEM_PROMPT.contains("EXAMPLE of correct output"));
        assert!(!SYSTEM_PROMPT.contains("EXAMPLE for the note"));
    }

    #[test]
    fn prompt_v6_avoids_leaking_clock_times_and_preserves_verbatim_and_language() {
        // Prompt v6: remove concrete clock-time examples that 0.8B copied onto
        // untimed notes, explicitly omit due_text when untimed, and preserve
        // verbatim codes/addresses/URLs plus the note's language.
        assert!(!SYSTEM_PROMPT.contains("14:35"));
        assert!(!SYSTEM_PROMPT.contains("07:00"));
        assert!(SYSTEM_PROMPT.contains("if no day or time is stated, omit \"due_text\""));
        assert!(SYSTEM_PROMPT.contains("Keep exact codes, numbers, addresses, and URLs verbatim"));
        assert!(SYSTEM_PROMPT.contains("write in the same language as the note"));
    }

    #[test]
    fn prompt_groups_multi_item_lists_into_one_combined_task() {
        assert!(SYSTEM_PROMPT.contains("MULTI-ITEM LISTS"));
        assert!(SYSTEM_PROMPT.contains("shopping list"));
        assert!(SYSTEM_PROMPT.contains("packing list"));
        assert!(SYSTEM_PROMPT.contains("checklist"));
        assert!(SYSTEM_PROMPT.contains("ONE entry in "));
        assert!(SYSTEM_PROMPT.contains("never one task per item"));
        assert!(SYSTEM_PROMPT.contains("Get milk, eggs, bread, coffee"));
        assert!(SYSTEM_PROMPT.contains("full itemized list"));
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
}
