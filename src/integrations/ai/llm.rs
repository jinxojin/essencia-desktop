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

/// System prompt: the model must answer with exactly one JSON object and
/// apply the screen-relevance gate before describing a screenshot.
const SYSTEM_PROMPT: &str = "You are the local capture assistant inside Open Essential, running as Gemma 4 E2B. Respond with ONLY one JSON object — never prose, never markdown fences, never backticks. The object must contain exactly these keys: \"keep_image\" (boolean), \"discard_reason\" (string or null), \"title\" (string), \"summary\" (string), \"tags\" (array of short strings), and \"extracted_tasks\" (array of objects with \"title\" and optional \"due_text\"). Set \"keep_image\" to false, with a short \"discard_reason\", whenever the attached screenshot is a lockscreen, a homescreen or otherwise empty desktop, the Open Essential application itself, or otherwise unrelated to the user's text or voice note; in that case describe only the user's note and keep \"extracted_tasks\" relevant to it. Extract every concrete to-do the user mentions into \"extracted_tasks\", giving a natural \"due_text\" such as \"tomorrow 14:00\" whenever a due time is implied.";

/// Run the Gemma 4 E2B vision+text extraction over the user's utterance
/// and optional screenshot. Returns the structured [`LlmExtraction`],
/// including the `keep_image` relevance gate.
pub async fn extract_capture(
    config: &AiConfig,
    user_text: &str,
    image_path: Option<&Path>,
) -> Result<LlmExtraction, AiError> {
    let mut user_content = Vec::new();
    if let Some(path) = image_path
        && let Ok(bytes) = tokio::fs::read(path).await
    {
        let data_url = format!("data:image/png;base64,{}", BASE64.encode(bytes));
        user_content.push(serde_json::json!({
            "type": "image_url",
            "image_url": { "url": data_url },
        }));
    }
    user_content.push(serde_json::json!({ "type": "text", "text": user_text }));

    let payload = serde_json::json!({
        "model": config.llm_model,
        "temperature": 0.1,
        "messages": [
            { "role": "system", "content": SYSTEM_PROMPT },
            { "role": "user", "content": user_content },
        ],
    });
    let url = format!(
        "{}/chat/completions",
        config.llm_base_url.trim_end_matches('/')
    );
    let client = reqwest::Client::builder()
        .timeout(EXTRACT_TIMEOUT)
        .build()
        .map_err(AiError::Http)?;
    let response = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .map_err(AiError::Http)?;
    if !response.status().is_success() {
        return Err(AiError::Unavailable(format!(
            "LLM endpoint {url} returned HTTP {}",
            response.status()
        )));
    }
    let body = response.text().await.map_err(AiError::Http)?;
    let value: serde_json::Value = serde_json::from_str(&body)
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

/// Parse the model's reply into an [`LlmExtraction`]: strips optional
/// ```` ```json ... ``` ```` fences, then reads the JSON object.
pub fn parse_llm_json(raw: &str) -> Result<LlmExtraction, AiError> {
    let candidate = extract_json_object(raw)
        .ok_or_else(|| AiError::Parse("no JSON object found in the model output".to_owned()))?;
    serde_json::from_str::<LlmExtraction>(candidate)
        .map_err(|err| AiError::Parse(format!("model JSON did not match the schema: {err}")))
}

fn extract_json_object(raw: &str) -> Option<&str> {
    let mut text = raw.trim();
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
    use super::{SYSTEM_PROMPT, parse_llm_json};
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
    }
}
