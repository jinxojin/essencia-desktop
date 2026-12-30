//! Layer 4 — single-tape grounded Q&A completion client (ADR-0012 Slice 2).
//!
//! Kept in a separate file from `llm.rs` so the frozen Tape Prompt v3.3 and
//! extraction/summarization guards remain verbatim.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use super::{AiConfig, AiError};

const TAPE_ASK_TIMEOUT: Duration = Duration::from_secs(90);
const TAPE_ASK_MAX_TOKENS: u32 = 512;

fn redact_secret(text: &str, api_key: &str) -> String {
    let key = api_key.trim();
    if key.is_empty() {
        return text.to_owned();
    }
    text.replace(key, "[redacted]")
}

fn build_tape_ask_payload(model: &str, system_prompt: &str, user_prompt: &str) -> Value {
    json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ],
        "temperature": 0.2,
        "max_tokens": TAPE_ASK_MAX_TOKENS,
        "stream": false
    })
}

/// Strip stray `<think>...</think>` blocks emitted by reasoning models.
fn strip_think_blocks(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + "<think>".len()..];
        if let Some(end) = after_open.find("</think>") {
            rest = &after_open[end + "</think>".len()..];
        } else {
            return out.trim().to_owned();
        }
    }
    out.push_str(rest);
    out.trim().to_owned()
}

fn extract_reply_content(body: &Value) -> Result<String, AiError> {
    let raw = body
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|msg| msg.get("content"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            AiError::Parse("tape ask response missing choices[0].message.content".to_owned())
        })?;
    let cleaned = strip_think_blocks(raw);
    if cleaned.is_empty() {
        return Err(AiError::Parse(
            "tape ask returned an empty answer".to_owned(),
        ));
    }
    Ok(cleaned)
}

fn is_cancelled(cancel: Option<&Arc<AtomicBool>>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::SeqCst))
}

/// Send one non-streaming OpenAI-compatible `/chat/completions` request for
/// inline "Ask this tape" (ADR-0012 Slice 2).
pub async fn complete_tape_ask(
    config: &AiConfig,
    system_prompt: &str,
    user_prompt: &str,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<String, AiError> {
    if is_cancelled(cancel) {
        return Err(AiError::Cancelled(
            "tape ask cancelled before request".to_owned(),
        ));
    }
    let client = reqwest::Client::builder()
        .timeout(TAPE_ASK_TIMEOUT)
        .build()
        .map_err(|err| {
            AiError::Unavailable(redact_secret(&err.to_string(), &config.llm_api_key))
        })?;
    let url = format!(
        "{}/chat/completions",
        config.llm_base_url.trim_end_matches('/')
    );
    let payload = build_tape_ask_payload(&config.llm_model, system_prompt, user_prompt);
    let mut request = client.post(&url).json(&payload);
    let api_key = config.llm_api_key.trim();
    if !api_key.is_empty() {
        request = request.bearer_auth(api_key);
    }
    let response = request.send().await.map_err(|err| {
        AiError::Unavailable(redact_secret(
            &format!("{url} unreachable: {err}"),
            &config.llm_api_key,
        ))
    })?;
    if is_cancelled(cancel) {
        return Err(AiError::Cancelled(
            "tape ask cancelled after response".to_owned(),
        ));
    }
    let status = response.status();
    if !status.is_success() {
        let body_text = response.text().await.unwrap_or_default();
        return Err(AiError::Unavailable(redact_secret(
            &format!("LLM endpoint returned HTTP {status}: {body_text}"),
            &config.llm_api_key,
        )));
    }
    let body: Value = response
        .json()
        .await
        .map_err(|err| AiError::Parse(redact_secret(&err.to_string(), &config.llm_api_key)))?;
    if is_cancelled(cancel) {
        return Err(AiError::Cancelled("tape ask cancelled".to_owned()));
    }
    extract_reply_content(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_uses_expected_chat_completion_shape() {
        let payload = build_tape_ask_payload("qwen3.5-2b", "sys", "usr");
        assert_eq!(payload["model"], "qwen3.5-2b");
        assert_eq!(payload["temperature"], 0.2);
        assert_eq!(payload["max_tokens"], 512);
        assert_eq!(payload["stream"], false);
        assert_eq!(payload["messages"][0]["role"], "system");
        assert_eq!(payload["messages"][0]["content"], "sys");
        assert_eq!(payload["messages"][1]["role"], "user");
        assert_eq!(payload["messages"][1]["content"], "usr");
    }

    #[test]
    fn strip_think_blocks_removes_reasoning_tags() {
        assert_eq!(
            strip_think_blocks("<think>checking turns...</think>\nBudget approved [00:29]."),
            "Budget approved [00:29]."
        );
        assert_eq!(strip_think_blocks("Answer <think>unclosed"), "Answer");
    }

    #[test]
    fn extract_reply_content_rejects_blank_and_think_only() {
        let blank = json!({ "choices": [{ "message": { "content": "   " } }] });
        assert!(matches!(
            extract_reply_content(&blank),
            Err(AiError::Parse(_))
        ));
        let think_only =
            json!({ "choices": [{ "message": { "content": "<think>only</think>" } }] });
        assert!(matches!(
            extract_reply_content(&think_only),
            Err(AiError::Parse(_))
        ));
    }

    #[test]
    fn redact_secret_masks_api_key() {
        let msg = "HTTP 401 invalid bearer sk-secret-99";
        assert_eq!(
            redact_secret(msg, "sk-secret-99"),
            "HTTP 401 invalid bearer [redacted]"
        );
        assert_eq!(redact_secret(msg, ""), msg);
    }
}
