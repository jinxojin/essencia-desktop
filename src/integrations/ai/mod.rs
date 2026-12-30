//! Layer 4 — local AI integrations (ADR-0005): an OpenAI-compatible
//! Gemma 4 E2B vision+text endpoint ([`llm`]) and a Whisper
//! large-v3-turbo ASR endpoint ([`whisper`]), both expected on localhost.
//!
//! Strict isolation: this module never imports the UI, application,
//! service, or persistence layers.

pub mod ask;
pub mod catalog;
pub mod diarization;
pub mod downloader;
pub mod llm;
pub mod whisper;

use serde::{Deserialize, Serialize};

/// Connection settings for the local AI stack: a local `llama-server` /
/// Ollama OpenAI-compatible endpoint and a local Whisper server, with an
/// optional `whisper-cli` subprocess fallback when the ASR server is off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    /// OpenAI-compatible base URL for the vision+text LLM (includes `/v1`).
    pub llm_base_url: String,
    /// Model name sent to the LLM.
    pub llm_model: String,
    /// Optional OpenAI-compatible API key sent as `Authorization: Bearer
    /// <key>` on LLM `/chat/completions` and `/models` requests (mobile
    /// parity); blank means no auth header. Never log or export this value.
    pub llm_api_key: String,
    /// OpenAI-compatible base URL for the Whisper ASR server (includes `/v1`).
    pub whisper_base_url: String,
    /// Model name sent to the Whisper server.
    pub whisper_model: String,
    /// Optional `whisper-cli` binary used when the ASR HTTP server is off.
    pub whisper_cli_path: Option<String>,
    /// Enable low-effort reasoning (`enable_thinking: true`, `reasoning_effort: "low"`)
    /// on the LLM extraction request. Set by `AiSupervisor` from the active preset
    /// and user setting (always false for Lite).
    pub enable_thinking: bool,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            llm_base_url: "http://127.0.0.1:18080/v1".to_owned(),
            llm_model: "qwen3.5-2b".to_owned(),
            llm_api_key: String::new(),
            whisper_base_url: "http://127.0.0.1:18178/v1".to_owned(),
            whisper_model: "whisper-small".to_owned(),
            whisper_cli_path: None,
            enable_thinking: false,
        }
    }
}

/// Errors shared by the local AI clients.
#[derive(Debug)]
pub enum AiError {
    /// Transport-level HTTP failure (connection refused, timeout, ...).
    Http(reqwest::Error),
    /// Filesystem I/O failure reading or sending capture media.
    Io(std::io::Error),
    /// Malformed model output or unexpected JSON shape.
    Parse(String),
    /// No local endpoint answered or no usable result was produced.
    Unavailable(String),
    /// The user stopped the job (cooperative cancellation, mobile
    /// ADR-0111): the run ends between stages and any late output is
    /// discarded, never committed.
    Cancelled(String),
}

impl std::fmt::Display for AiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http(err) => write!(f, "local AI HTTP failure: {err}"),
            Self::Io(err) => write!(f, "local AI file I/O failure: {err}"),
            Self::Parse(msg) => write!(f, "local AI response parse failure: {msg}"),
            Self::Unavailable(msg) => write!(f, "local AI unavailable: {msg}"),
            Self::Cancelled(msg) => write!(f, "local AI job cancelled: {msg}"),
        }
    }
}

impl std::error::Error for AiError {}

impl From<reqwest::Error> for AiError {
    fn from(err: reqwest::Error) -> Self {
        Self::Http(err)
    }
}

impl From<std::io::Error> for AiError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

/// Vision relevance gate plus structured extraction returned by the local
/// multimodal model. `keep_image == false` marks a screenshot the pipeline
/// should drop (lockscreen, empty desktop, the app itself, or a screen
/// unrelated to the user's note).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmExtraction {
    /// `false` when the screenshot should be discarded.
    #[serde(default = "keep_image_kept")]
    pub keep_image: bool,
    /// Short human reason recorded when the image is discarded.
    #[serde(default)]
    pub discard_reason: Option<String>,
    /// Extraction title.
    #[serde(default)]
    pub title: String,
    /// Extraction summary line.
    #[serde(default)]
    pub summary: String,
    /// Short topical tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// To-do candidates found in the note (natural-language due text).
    #[serde(default)]
    pub extracted_tasks: Vec<ExtractedTaskCandidate>,
}

fn keep_image_kept() -> bool {
    true
}

/// A single to-do candidate extracted by the local model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedTaskCandidate {
    /// Task title.
    #[serde(default)]
    pub title: String,
    /// Natural-language due hint such as `tomorrow 14:00` or `friday`.
    #[serde(default)]
    pub due_text: Option<String>,
}

/// Combined reachability report for the two local AI endpoints.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiHealthStatus {
    /// `true` when the LLM `/models` endpoint answered.
    pub llm_ok: bool,
    /// Detail line for the LLM probe.
    pub llm_detail: String,
    /// `true` when the Whisper health/models endpoint answered.
    pub whisper_ok: bool,
    /// Detail line for the Whisper probe.
    pub whisper_detail: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_defaults_match_adr_0005() {
        let config = AiConfig::default();
        assert_eq!(config.llm_base_url, "http://127.0.0.1:18080/v1");
        assert_eq!(config.llm_model, "qwen3.5-2b");
        assert_eq!(config.whisper_base_url, "http://127.0.0.1:18178/v1");
        assert_eq!(config.whisper_model, "whisper-small");
        assert_eq!(config.whisper_cli_path, None);
    }

    #[test]
    fn config_round_trips_through_json_with_partial_input() {
        let partial = serde_json::from_str::<AiConfig>(r#"{"llm_model": "local-test"}"#)
            .expect("partial config fills defaults");
        assert_eq!(partial.llm_model, "local-test");
        assert_eq!(partial.whisper_model, "whisper-small");
        let json = serde_json::to_string(&partial).expect("serialize");
        assert_eq!(
            serde_json::from_str::<AiConfig>(&json).expect("round trip"),
            partial
        );
    }

    #[test]
    fn extraction_defaults_keep_image_when_missing() {
        let extraction = serde_json::from_str::<LlmExtraction>(r#"{"title": "Note"}"#)
            .expect("minimal extraction");
        assert!(extraction.keep_image);
        assert!(extraction.extracted_tasks.is_empty());
    }
}
