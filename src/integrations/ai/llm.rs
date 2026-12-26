//! Layer 4 — local extraction client (Prompt v9 + 2-stage vision gate).
//!
//! OpenAI-compatible `POST /chat/completions` against the local
//! `llama-server` endpoint. Captures with an attached readable image run a
//! Stage 1 vision gate (thinking off + strict JSON schema) whose result is
//! resolved by a deterministic Rust gate, then a Stage 2 text-only Prompt
//! v9 extraction pass. Text-only captures skip Stage 1 and lock
//! `keep_image = false` / `discard_reason = None` in Rust. JSON parsing is
//! pure ([`parse_llm_json`], [`parse_vision_json`]) so it stays
//! unit-testable without a running model. No UI, application, service, or
//! persistence imports.

use std::path::Path;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

use crate::integrations::ai::{AiConfig, AiError, LlmExtraction};

/// Wall-clock budget for a single model request.
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(120);
/// Probe budget for health checks.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);

/// Prompt v9 — exact desktop↔mobile parity text (text-only Stage 2 pass).
pub const SYSTEM_PROMPT: &str = r#"Extract structured JSON from a personal note. Output ONLY one JSON object with keys: "title", "summary", "tags", "extracted_tasks" (array of {"title", "due_text"}).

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

/// Stage 1 vision gate prompt — exact desktop↔mobile parity text. Runs with
/// thinking off and the strict `vision_gate` JSON schema.
pub const VISION_GATE_PROMPT: &str = r#"Inspect the image and output ONLY one JSON object with keys: "screen_type", "discard_reason", "scene", "ocr_text".

RULES:
- "screen_type" must be one of: "lockscreen", "homescreen", "useful_content".
  - "lockscreen": phone/watch lock screen showing clock, date, weather widget, or lock icons (even with notification previews).
  - "homescreen": app launcher grid, empty desktop, or wallpaper.
  - "useful_content": receipt, event card, checklist, note, document, sign, photo, or app screen with real information.
- "discard_reason": null if "screen_type" is "useful_content"; otherwise a short phrase (e.g. "Phone lockscreen").
- "scene": one short plain sentence describing the main subject. Never start with "Screenshot of".
- "ocr_text": capture key visible text (headings, names, checklist items, codes, URLs, main points) rather than transcribing every comment or footer line verbatim. Prioritize the main headline and body text over navbars, sidebars, and related links. Skip UI buttons, menus, upvote counts, sort/filter controls, and status bars. Empty string if none.
- When in doubt, choose "useful_content". Only discard unambiguous lock screens or blank home screens."#;

/// Strict JSON schema for the Stage 2 text extraction reply.
fn capture_extraction_response_format() -> serde_json::Value {
    serde_json::json!({
        "type": "json_schema",
        "json_schema": {
            "name": "capture_extraction",
            "strict": true,
            "schema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "summary": { "type": "string" },
                    "tags": {
                        "type": "array",
                        "items": { "type": "string" },
                        "maxItems": 4
                    },
                    "extracted_tasks": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "title": { "type": "string" },
                                "due_text": { "type": ["string", "null"] }
                            },
                            "required": ["title"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["title", "summary", "tags", "extracted_tasks"],
                "additionalProperties": false
            }
        }
    })
}

/// Strict JSON schema for the Stage 1 vision gate reply.
fn vision_gate_response_format() -> serde_json::Value {
    serde_json::json!({
        "type": "json_schema",
        "json_schema": {
            "name": "vision_gate",
            "strict": true,
            "schema": {
                "type": "object",
                "properties": {
                    "screen_type": {
                        "type": "string",
                        "enum": ["lockscreen", "homescreen", "useful_content"]
                    },
                    "discard_reason": { "type": ["string", "null"] },
                    "scene": { "type": "string" },
                    "ocr_text": { "type": "string" }
                },
                "required": ["screen_type", "discard_reason", "scene", "ocr_text"],
                "additionalProperties": false
            }
        }
    })
}

/// Parsed Stage 1 vision gate reply.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct VisionGateResult {
    /// One of `lockscreen`, `homescreen`, `useful_content`.
    #[serde(default)]
    pub screen_type: String,
    /// Short discard reason when the screen is not useful content.
    #[serde(default)]
    pub discard_reason: Option<String>,
    /// Salient visible text transcribed verbatim.
    #[serde(default)]
    pub ocr_text: String,
    /// One short plain sentence describing the main subject.
    #[serde(default)]
    pub scene: String,
}

/// Deterministic Rust gate output feeding the Stage 2 text pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateDecision {
    /// `true` for `useful_content`, or when the user's text overrides a
    /// Stage 1 discard class via [`user_references_visual`].
    pub keep_image: bool,
    /// Reason recorded when the image is discarded.
    pub discard_reason: Option<String>,
    /// Combined text handed to the Stage 2 Prompt v9 text pass.
    pub stage2_text: String,
}

/// Build the `chat/completions` payload. `extended` adds the Qwen 3.5
/// hardening fields — `chat_template_kwargs.enable_thinking` (with
/// `reasoning_effort: "low"` when enabled) and strict JSON via
/// `response_format` — which older llama.cpp builds may reject; the caller
/// then retries with the plain payload.
fn chat_payload(
    model: &str,
    system_prompt: &str,
    user_content: serde_json::Value,
    extended: bool,
    enable_thinking: bool,
    response_format: &serde_json::Value,
) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "model": model,
        "temperature": 0.1,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_content },
        ],
    });
    if extended {
        payload["chat_template_kwargs"] = serde_json::json!({ "enable_thinking": enable_thinking });
        if enable_thinking {
            payload["reasoning_effort"] = serde_json::json!("low");
        }
        payload["response_format"] = response_format.clone();
    }
    payload
}

/// Run Stage 2 Prompt v9 text extraction. Sends only text content (never an
/// image), with the strict `capture_extraction` schema in the extended
/// attempt and a plain retry for older llama.cpp builds.
async fn request_extraction(
    client: &reqwest::Client,
    url: &str,
    config: &AiConfig,
    text: &str,
) -> Result<LlmExtraction, AiError> {
    let content = serde_json::json!([{ "type": "text", "text": text }]);
    let response_format = capture_extraction_response_format();
    let mut last_status: Option<reqwest::StatusCode> = None;
    for extended in [true, false] {
        let payload = chat_payload(
            &config.llm_model,
            SYSTEM_PROMPT,
            content.clone(),
            extended,
            config.enable_thinking,
            &response_format,
        );
        let response = client
            .post(url)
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
            let err_body = response.text().await.unwrap_or_default();
            return Err(AiError::Unavailable(format_http_error(
                url, status, &err_body,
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

/// User content sent with the Stage 1 vision gate image: the inline
/// `image_url` plus an explicit text instruction, matching Mobile.
fn vision_gate_user_content(image_data_url: &str) -> serde_json::Value {
    serde_json::json!([
        {
            "type": "image_url",
            "image_url": { "url": image_data_url },
        },
        {
            "type": "text",
            "text": "Inspect the image.",
        },
    ])
}

/// Run Stage 1 vision gate over the inline image. Thinking is always OFF
/// here regardless of the user's Stage 2 reasoning setting. Returns
/// `Ok(None)` when both the extended and plain vision payloads are rejected
/// with a retriable status (the caller then degrades to text-only Stage 2).
async fn request_vision_gate(
    client: &reqwest::Client,
    url: &str,
    config: &AiConfig,
    image_data_url: &str,
) -> Result<Option<VisionGateResult>, AiError> {
    let content = vision_gate_user_content(image_data_url);
    let response_format = vision_gate_response_format();
    for extended in [true, false] {
        let payload = chat_payload(
            &config.llm_model,
            VISION_GATE_PROMPT,
            content.clone(),
            extended,
            false,
            &response_format,
        );
        let response = client
            .post(url)
            .json(&payload)
            .send()
            .await
            .map_err(AiError::Http)?;
        let status = response.status();
        if status.is_success() {
            let body = response.text().await.map_err(AiError::Http)?;
            return parse_vision_completion_body(&body).map(Some);
        }
        if !retriable_rejection(status.as_u16()) {
            let err_body = response.text().await.unwrap_or_default();
            return Err(AiError::Unavailable(format_http_error(
                url, status, &err_body,
            )));
        }
    }
    Ok(None)
}

/// Deterministic Rust gate between Stage 1 vision classification and the
/// Stage 2 text pass. Pure and unit-tested. Explicit user intent overrides a
/// Stage 1 discard class: a note that names visual content ("save this",
/// "look at this screen") keeps the image and folds Stage 1 scene/OCR into
/// Stage 2 (mobile parity).
pub fn apply_vision_gate(user_text: &str, gate: &VisionGateResult) -> GateDecision {
    let screen_type = gate.screen_type.trim().to_ascii_lowercase();
    let useful = screen_type == "useful_content";
    let overridden = !useful && user_references_visual(user_text);
    let keep = useful || overridden;
    let user = user_text.trim();
    let ocr = gate.ocr_text.trim();
    let scene = gate.scene.trim();
    let stage2_text = if keep {
        if user.is_empty() {
            combine_scene_ocr(scene, ocr)
        } else {
            combine_user_ocr_scene(user, ocr, scene)
        }
    } else if user.is_empty() {
        combine_scene_ocr(scene, ocr)
    } else {
        user.to_owned()
    };
    let discard_reason = if keep {
        None
    } else {
        gate.discard_reason
            .as_deref()
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .map(str::to_owned)
            .or_else(|| Some(default_discard_reason(&screen_type).to_owned()))
    };
    GateDecision {
        keep_image: keep,
        discard_reason,
        stage2_text,
    }
}

/// True when the user's text explicitly references visual/screen content.
/// Case-insensitive whole-word/phrase matching over a fixed term list
/// (no substring hits inside larger words, e.g. "screensaver" does not
/// match "screen"). Deterministic; no model involved.
pub fn user_references_visual(text: &str) -> bool {
    const VISUAL_TERMS: &[&str] = &[
        "screenshot",
        "screen",
        "widget",
        "widgets",
        "photo",
        "image",
        "picture",
        "wallpaper",
        "homescreen",
        "home screen",
        "lockscreen",
        "lock screen",
        "layout",
        "theme",
        "icon",
        "icons",
        "look at",
        "save this",
        "this list",
        "this page",
        "this screen",
    ];
    let haystack = text.to_ascii_lowercase();
    VISUAL_TERMS
        .iter()
        .any(|term| contains_whole_phrase(&haystack, term))
}

/// Whole-word/phrase occurrence check: the characters immediately around
/// the match must not be alphanumeric (pure, unit-tested).
fn contains_whole_phrase(haystack: &str, phrase: &str) -> bool {
    let mut start = 0;
    while let Some(offset) = haystack[start..].find(phrase) {
        let from = start + offset;
        let to = from + phrase.len();
        let before_is_word = haystack[..from]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric());
        let after_is_word = haystack[to..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric());
        if !before_is_word && !after_is_word {
            return true;
        }
        start = from + 1;
    }
    false
}

/// Deterministic summary punctuation: keep `!`/`?`/ellipsis, otherwise
/// append a trailing period.
fn ensure_trailing_period(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.ends_with(['.', '!', '?', '…']) {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.")
    }
}

/// Short-circuit for an image-only capture whose Stage 1 gate discarded the
/// screen: there is no typed note to extract and no useful image content, so
/// Stage 2 is skipped entirely and the deterministic discard extraction is
/// returned directly. Returns `None` when Stage 2 should still run.
fn image_only_discarded_extraction(
    gate: &VisionGateResult,
    decision: &GateDecision,
    user_text: &str,
) -> Option<LlmExtraction> {
    if decision.keep_image || !user_text.trim().is_empty() {
        return None;
    }
    let reason = decision
        .discard_reason
        .as_deref()
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| "Discarded screenshot".to_owned());
    Some(LlmExtraction {
        keep_image: false,
        discard_reason: Some(reason.clone()),
        title: reason,
        summary: ensure_trailing_period(&gate.scene),
        tags: Vec::new(),
        extracted_tasks: Vec::new(),
    })
}

fn combine_scene_ocr(scene: &str, ocr: &str) -> String {
    match (scene.is_empty(), ocr.is_empty()) {
        (true, true) => String::new(),
        (false, true) => scene.to_owned(),
        (true, false) => ocr.to_owned(),
        (false, false) => format!("{scene}\n{ocr}"),
    }
}

fn combine_user_ocr_scene(user: &str, ocr: &str, scene: &str) -> String {
    let mut sections = vec![user.to_owned()];
    if !ocr.is_empty() {
        sections.push(format!("Image text: {ocr}"));
    }
    if !scene.is_empty() {
        sections.push(format!("Image scene: {scene}"));
    }
    sections.join("\n")
}

fn default_discard_reason(screen_type: &str) -> &'static str {
    match screen_type {
        "lockscreen" => "Phone lockscreen",
        "homescreen" => "Phone homescreen",
        _ => "Unrelated screen",
    }
}

/// Text-only captures carry no image gate from the model: lock the gate off
/// with no discard reason in Rust.
pub fn lock_text_only_extraction(extraction: &mut LlmExtraction) {
    extraction.keep_image = false;
    extraction.discard_reason = None;
}

/// Run the 2-stage extraction flow: Stage 1 vision gate -> deterministic
/// Rust gate -> Stage 2 Prompt v9 text pass. Text-only captures (or an
/// unreadable image) skip Stage 1 and lock `keep_image = false` /
/// `discard_reason = None` in Rust. Image-only captures whose screen was
/// discarded skip Stage 2 via [`image_only_discarded_extraction`].
pub async fn extract_capture(
    config: &AiConfig,
    user_text: &str,
    image_path: Option<&Path>,
) -> Result<LlmExtraction, AiError> {
    let gate = vision_gate(config, image_path).await?;
    stage2_extraction(config, user_text, image_path, gate.as_ref()).await
}

/// Stage 1: inspect the attached screenshot with the vision gate. `Ok(None)`
/// when no image is attached, the file is unreadable, or the endpoint
/// rejects the vision payload on every retry (the caller then degrades to
/// the text-only Stage 2 pass); hard transport/HTTP errors propagate.
pub async fn vision_gate(
    config: &AiConfig,
    image_path: Option<&Path>,
) -> Result<Option<VisionGateResult>, AiError> {
    let Some(path) = image_path else {
        return Ok(None);
    };
    let bytes = match tokio::fs::read(path).await {
        Ok(bytes) => bytes,
        Err(_) => return Ok(None),
    };
    let mime = sniff_image_mime(&bytes);
    let data_url = format!("data:{mime};base64,{}", BASE64.encode(bytes));
    let url = format!(
        "{}/chat/completions",
        config.llm_base_url.trim_end_matches('/')
    );
    let client = reqwest::Client::builder()
        .timeout(EXTRACT_TIMEOUT)
        .build()
        .map_err(AiError::Http)?;
    match request_vision_gate(&client, &url, config, &data_url).await {
        Ok(gate) => Ok(gate),
        Err(AiError::Parse(err)) => {
            tracing::warn!(
                %err,
                "vision gate returned malformed JSON; degrading to Stage 2 without gate"
            );
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

/// Deterministic fallback for an image-only capture with no usable Stage 2
/// text (failed/empty Stage 1 gate, or nothing typed): keep the screenshot,
/// skip Stage 2 entirely, and return a stable "Screenshot captured" note
/// (mobile parity).
fn screenshot_captured_extraction() -> LlmExtraction {
    LlmExtraction {
        keep_image: true,
        discard_reason: None,
        title: "Screenshot captured".to_owned(),
        summary: "Screenshot captured.".to_owned(),
        tags: Vec::new(),
        extracted_tasks: Vec::new(),
    }
}

/// Apply the deterministic Rust gate (with the explicit user-intent
/// override) and run the Stage 2 Prompt v9 text pass over
/// [`GateDecision::stage2_text`]. With `gate = None` (text-only capture or
/// degraded/unreadable image) the pass runs on `user_text` and locks
/// `keep_image` per the attached-image rule. An image-only capture whose
/// Stage 2 text would be empty never reaches the model — it returns the
/// deterministic [`screenshot_captured_extraction`] fallback instead.
pub async fn stage2_extraction(
    config: &AiConfig,
    user_text: &str,
    image_path: Option<&Path>,
    gate: Option<&VisionGateResult>,
) -> Result<LlmExtraction, AiError> {
    let url = format!(
        "{}/chat/completions",
        config.llm_base_url.trim_end_matches('/')
    );
    let client = reqwest::Client::builder()
        .timeout(EXTRACT_TIMEOUT)
        .build()
        .map_err(AiError::Http)?;

    if let Some(gate) = gate {
        let decision = apply_vision_gate(user_text, gate);
        if let Some(extraction) = image_only_discarded_extraction(gate, &decision, user_text) {
            return Ok(extraction);
        }
        if image_path.is_some() && decision.stage2_text.trim().is_empty() {
            return Ok(screenshot_captured_extraction());
        }
        let mut extraction =
            request_extraction(&client, &url, config, &decision.stage2_text).await?;
        extraction.keep_image = decision.keep_image;
        extraction.discard_reason = decision.discard_reason;
        return Ok(extraction);
    }

    if image_path.is_some() && user_text.trim().is_empty() {
        return Ok(screenshot_captured_extraction());
    }
    let mut extraction = request_extraction(&client, &url, config, user_text).await?;
    // When an image was attached but Stage 1 could not inspect it (e.g.
    // text-only custom GGUF without --mmproj or unreadable file), keep the
    // screenshot instead of deleting uninspected user data.
    if image_path.is_some() {
        extraction.keep_image = true;
        extraction.discard_reason = None;
    } else {
        lock_text_only_extraction(&mut extraction);
    }
    Ok(extraction)
}

/// `true` when a failed `chat/completions` request is worth a degraded
/// retry: HTTP 400/500 covers both vision-payload and extra-field
/// rejections (pure, unit-tested).
fn retriable_rejection(status_code: u16) -> bool {
    status_code == 400 || status_code == 500
}

/// MIME type sniffed from image magic bytes: JPEG (`FF D8 FF`), PNG
/// (`89 50 4E 47`), and WEBP (`RIFF....WEBP`), falling back to PNG — the
/// screenshot format this app produces (pure, unit-tested).
fn sniff_image_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        "image/png"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "image/png"
    }
}

/// `true` when a failed request carrying an inline `image_url` part should
/// be retried text-only: the endpoint rejected the vision payload with
/// HTTP 400 or 500 (pure, unit-tested).
pub fn should_retry_text_only(status_code: u16, had_image: bool) -> bool {
    had_image && (status_code == 400 || status_code == 500)
}

/// Read the assistant message content out of a `chat/completions` body.
fn completion_content(body: &str) -> Result<String, AiError> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|err| AiError::Parse(format!("chat/completions response is not JSON: {err}")))?;
    value
        .get("choices")
        .and_then(serde_json::Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| AiError::Parse("no assistant message content in response".to_owned()))
}

/// Read the assistant message out of a `chat/completions` JSON body and
/// parse it into an [`LlmExtraction`].
fn parse_completion_body(body: &str) -> Result<LlmExtraction, AiError> {
    let raw = completion_content(body)?;
    parse_llm_json(&raw)
}

/// Read the assistant message out of a `chat/completions` JSON body and
/// parse it into a [`VisionGateResult`].
fn parse_vision_completion_body(body: &str) -> Result<VisionGateResult, AiError> {
    let raw = completion_content(body)?;
    parse_vision_json(&raw)
}

/// Parse the model's reply into an [`LlmExtraction`]: strips a stray
/// `<think>...</think>` reasoning block (Qwen 3.5 leaks it even with
/// thinking disabled), optional ```` ```json ... ``` ```` fences, then reads
/// the JSON object.
pub fn parse_llm_json(raw: &str) -> Result<LlmExtraction, AiError> {
    let candidate = extract_json_object(raw)
        .ok_or_else(|| AiError::Parse("no JSON object found in the model output".to_owned()))?;
    let mut extraction: LlmExtraction = serde_json::from_str(candidate)
        .map_err(|err| AiError::Parse(format!("model JSON did not match the schema: {err}")))?;
    extraction.summary = strip_image_context_labels(&extraction.summary);
    Ok(extraction)
}

/// Remove accidental `"Image text:"` / `"Image scene:"` label leaks from a
/// model summary: the model sometimes echoes the Stage 2 context headers
/// verbatim instead of condensing them. Allocation-free `&str` prefix scan
/// (labels matched ASCII-case-insensitively, advanced by `label.len()`; other
/// characters copied one `char` at a time and advanced by `ch.len_utf8()`, so
/// multi-byte UTF-8 like 'İ' never panics), then collapse whitespace runs
/// and trim the ends.
fn strip_image_context_labels(summary: &str) -> String {
    const LABELS: [&str; 2] = ["image text:", "image scene:"];
    let mut out = String::with_capacity(summary.len());
    let mut rest = summary;
    while !rest.is_empty() {
        if let Some(label) = LABELS.iter().find(|label| {
            rest.get(..label.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(label))
        }) {
            rest = rest[label.len()..].trim_start();
            continue;
        }
        let ch = rest.chars().next().expect("non-empty rest");
        out.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    // Collapse whitespace runs left where labels (and their spaces) were
    // removed, and trim the ends.
    let mut collapsed = String::with_capacity(out.len());
    let mut in_space = false;
    for c in out.chars() {
        if c.is_whitespace() {
            in_space = true;
            continue;
        }
        if in_space && !collapsed.is_empty() {
            collapsed.push(' ');
        }
        in_space = false;
        collapsed.push(c);
    }
    collapsed.trim().to_owned()
}

/// Parse the Stage 1 vision gate reply with the same defensive cleanup.
/// A `screen_type` outside the three exact gate values is a parse error so the
/// caller's fail-open degrade fires instead of silently mapping a variant
/// label ("widget", "screenshot", ...) to a discard decision (mobile parity).
pub fn parse_vision_json(raw: &str) -> Result<VisionGateResult, AiError> {
    match parse_vision_json_strict(raw) {
        Ok(gate) => Ok(gate),
        // Dense-OCR salvage: a reply truncated mid-`ocr_text` still carries a
        // cleanly parsed `screen_type` — recover it instead of degrading the
        // whole capture to text-only Stage 2.
        Err(strict_err) => salvage_vision_json(raw).ok_or(strict_err),
    }
}

/// Strict Stage 1 vision gate parse: defensive cleanup, schema deserialize,
/// and the exact three-value `screen_type` check.
fn parse_vision_json_strict(raw: &str) -> Result<VisionGateResult, AiError> {
    let candidate = extract_json_object(raw)
        .ok_or_else(|| AiError::Parse("no JSON object found in the model output".to_owned()))?;
    let gate: VisionGateResult = serde_json::from_str(candidate)
        .map_err(|err| AiError::Parse(format!("vision JSON did not match the schema: {err}")))?;
    if !is_valid_screen_type(&gate.screen_type) {
        return Err(AiError::Parse(format!(
            "vision gate screen_type {:?} is not one of the three gate values",
            gate.screen_type
        )));
    }
    Ok(gate)
}

/// Salvage a truncated Stage 1 vision gate reply: scan only the leading
/// `"screen_type"`, `"discard_reason"`, and `"scene"` string fields (all
/// ordered before `"ocr_text"` in the gate schema) plus a partial
/// `"ocr_text"` prefix, so a reply cut off mid-OCR still yields a usable
/// gate. Returns `None` when `"screen_type"` is missing or is not one of the
/// three exact gate values — the strict parse error then stands.
fn salvage_vision_json(raw: &str) -> Option<VisionGateResult> {
    let text = strip_think_block(raw.trim()).unwrap_or(raw.trim());
    let text = strip_markdown_fence(text).unwrap_or(text);
    let screen_type = scan_json_string_field(text, "screen_type")?;
    if !is_valid_screen_type(&screen_type) {
        return None;
    }
    let discard_reason =
        scan_json_string_field(text, "discard_reason").filter(|reason| !reason.trim().is_empty());
    let scene = scan_json_string_field(text, "scene").unwrap_or_default();
    let ocr_text = scan_json_string_field(text, "ocr_text").unwrap_or_default();
    Some(VisionGateResult {
        screen_type,
        discard_reason,
        scene,
        ocr_text,
    })
}

/// Scan a truncated JSON body for the value of `key`: `"key": "..."` when the
/// string closes, or the open prefix when the reply was cut off mid-value.
/// Returns `None` when the key is absent, its value is JSON `null`, or the
/// key is not a string at all.
fn scan_json_string_field(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let key_at = text.find(&needle)? + needle.len();
    let mut cursor = key_at;
    let mut opened = false;
    while cursor < text.len() {
        let ch = text[cursor..].chars().next()?;
        cursor += ch.len_utf8();
        match ch {
            ':' | ' ' | '\n' | '\t' | '\r' => {}
            '"' => {
                opened = true;
                break;
            }
            _ => return None,
        }
    }
    if !opened {
        return None;
    }
    let mut value = String::new();
    let mut escaped = false;
    while cursor < text.len() {
        let ch = text[cursor..].chars().next()?;
        cursor += ch.len_utf8();
        if escaped {
            value.push(match ch {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                other => other,
            });
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(value);
        } else {
            value.push(ch);
        }
    }
    // Truncated mid-value: keep the partial text collected so far.
    Some(value)
}

/// `true` when the raw Stage 1 label is one of the three exact gate values
/// (trimmed and case-folded; anything else is a parse error upstream).
fn is_valid_screen_type(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "lockscreen" | "homescreen" | "useful_content"
    )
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
    // Balanced-brace scan from the first '{': track depth plus in_string /
    // escaped state so braces inside string values never terminate the
    // object, and a stray trailing '}' (Qwen 3.5's merged `}}` token) is
    // dropped instead of poisoning serde_json. Byte scan is UTF-8 safe:
    // '{', '}', '"', '\\' never occur inside multi-byte sequences.
    // Returns None when braces never balance, so truncated JSON still
    // triggers the grammar-enforced retry.
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (cursor, &byte) in bytes.iter().enumerate().skip(start) {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[start..=cursor]);
                }
            }
            b'"' => in_string = true,
            _ => {}
        }
    }
    None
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

/// Maximum length of the server error snippet included in [`format_http_error`].
const MAX_HTTP_ERROR_DETAIL_CHARS: usize = 240;

/// Format a non-retriable HTTP error with OpenAI-style `error.message` (or a
/// trimmed UTF-8-safe snippet of the raw body) so operators see actionable
/// diagnostics such as a server's loaded model name on HTTP 404.
fn format_http_error(url: &str, status: reqwest::StatusCode, body: &str) -> String {
    let raw_detail = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(|err| err.get("message"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| body.split_whitespace().collect::<Vec<_>>().join(" "));
    let trimmed = raw_detail.trim();
    if trimmed.is_empty() {
        return format!("LLM endpoint {url} returned HTTP {status}");
    }
    let detail = if trimmed.chars().count() > MAX_HTTP_ERROR_DETAIL_CHARS {
        let head: String = trimmed.chars().take(MAX_HTTP_ERROR_DETAIL_CHARS).collect();
        format!("{head}...")
    } else {
        trimmed.to_owned()
    };
    format!("LLM endpoint {url} returned HTTP {status}: {detail}")
}

/// Extract non-empty model ids from an OpenAI-compatible `/models` response.
fn parse_model_ids(body: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    value
        .get("data")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("id").and_then(serde_json::Value::as_str))
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Build the health-check detail line from a successful `/models` response,
/// surfacing loaded model ids when the configured model is absent so external
/// engine mismatches (e.g. default `qwen3.5-2b` against Strata) are obvious.
fn format_llm_health_detail(
    url: &str,
    status: reqwest::StatusCode,
    configured_model: &str,
    body: &str,
) -> String {
    let ids = parse_model_ids(body);
    if ids.is_empty() {
        return format!("LLM reachable at {url} (HTTP {status})");
    }
    let configured = configured_model.trim();
    if !configured.is_empty() && ids.iter().any(|id| id == configured) {
        return format!("LLM reachable at {url} (HTTP {status}; model '{configured}' loaded)");
    }
    let preview = ids
        .iter()
        .take(5)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let suffix = if ids.len() > 5 { ", ..." } else { "" };
    if configured.is_empty() {
        format!("LLM reachable at {url} (HTTP {status}; loaded: {preview}{suffix})")
    } else {
        format!(
            "LLM reachable at {url} (HTTP {status}) — loaded: {preview}{suffix}; configured '{configured}' not listed"
        )
    }
}

/// `true` when the local LLM answers its `/models` endpoint within 2s,
/// with a detail line explaining any failure or loaded-model mismatch.
pub async fn check_llm_health(config: &AiConfig) -> (bool, String) {
    let url = format!("{}/models", config.llm_base_url.trim_end_matches('/'));
    let client = match reqwest::Client::builder().timeout(HEALTH_TIMEOUT).build() {
        Ok(client) => client,
        Err(err) => return (false, format!("cannot build HTTP client: {err}")),
    };
    match client.get(&url).send().await {
        Ok(response) if response.status().is_success() => {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            (
                true,
                format_llm_health_detail(&url, status, &config.llm_model, &body),
            )
        }
        Ok(response) => (false, format!("{url} returned HTTP {}", response.status())),
        Err(err) => (false, format!("{url} unreachable: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GateDecision, MAX_HTTP_ERROR_DETAIL_CHARS, SYSTEM_PROMPT, VISION_GATE_PROMPT,
        VisionGateResult, apply_vision_gate, capture_extraction_response_format, chat_payload,
        extract_capture, extract_json_object, format_http_error, format_llm_health_detail,
        image_only_discarded_extraction, lock_text_only_extraction, parse_llm_json,
        parse_model_ids, parse_vision_json, retriable_rejection, should_retry_text_only,
        sniff_image_mime, strip_image_context_labels, user_references_visual,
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
            let raw = format!(
                r#"{{"screen_type":"{bad}","discard_reason":null,"ocr_text":"","scene":"x"}}"#
            );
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
}
