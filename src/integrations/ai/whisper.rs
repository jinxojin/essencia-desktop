//! Layer 4 — Whisper large-v3-turbo ASR client.
//!
//! Primary path: OpenAI-compatible multipart `POST /audio/transcriptions`
//! against the local Whisper server. Secondary path: a spawned
//! `whisper-cli` subprocess when the HTTP endpoint is unreachable and
//! `AiConfig::whisper_cli_path` is configured. No UI, application,
//! service, or persistence-layer imports.

use std::path::Path;
use std::time::Duration;

use reqwest::multipart::{Form, Part};

use crate::integrations::ai::{AiConfig, AiError};

/// Wall-clock budget for a full WAV transcription request.
const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(60);
/// Probe budget for health checks.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);

/// Transcribe a WAV file: HTTP multipart POST first, then the configured
/// `whisper-cli` subprocess as fallback when the server is unavailable.
pub async fn transcribe_wav(config: &AiConfig, wav_path: &Path) -> Result<String, AiError> {
    match transcribe_via_http(config, wav_path).await {
        Ok(text) => Ok(text),
        Err(http_err) => {
            if let Some(cli) = config.whisper_cli_path.as_deref() {
                let model = cli_model_argument(&config.whisper_model);
                return transcribe_via_cli(cli, model, wav_path).await.map_err(|cli_err| {
                    AiError::Unavailable(format!(
                        "Whisper HTTP failed ({http_err}); whisper-cli fallback failed ({cli_err})"
                    ))
                });
            }
            Err(http_err)
        }
    }
}

async fn transcribe_via_http(config: &AiConfig, wav_path: &Path) -> Result<String, AiError> {
    let bytes = tokio::fs::read(wav_path).await.map_err(AiError::Io)?;
    let part = Part::bytes(bytes)
        .file_name("capture.wav")
        .mime_str("audio/wav")
        .map_err(AiError::Http)?;
    let form = Form::new()
        .text("model", config.whisper_model.clone())
        .part("file", part);
    let url = format!(
        "{}/audio/transcriptions",
        config.whisper_base_url.trim_end_matches('/')
    );
    let client = reqwest::Client::builder()
        .timeout(TRANSCRIBE_TIMEOUT)
        .build()
        .map_err(AiError::Http)?;
    let response = client
        .post(&url)
        .multipart(form)
        .send()
        .await
        .map_err(AiError::Http)?;
    if !response.status().is_success() {
        return Err(AiError::Unavailable(format!(
            "Whisper endpoint {url} returned HTTP {}",
            response.status()
        )));
    }
    let body = response.text().await.map_err(AiError::Http)?;
    parse_transcript_body(&body)
}

fn parse_transcript_body(body: &str) -> Result<String, AiError> {
    let trimmed = body.trim();
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
        let text = value
            .get("text")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        return normalize_transcript(text).ok_or_else(|| {
            AiError::Unavailable("Whisper reported blank audio — no speech detected".to_owned())
        });
    }
    normalize_transcript(trimmed).ok_or_else(|| {
        AiError::Unavailable("Whisper response was empty or reported blank audio".to_owned())
    })
}

async fn transcribe_via_cli(
    cli: &str,
    model: Option<&str>,
    wav_path: &Path,
) -> Result<String, AiError> {
    let args = whisper_cli_args(model, wav_path);
    let output = tokio::process::Command::new(cli)
        .args(&args)
        .output()
        .await
        .map_err(AiError::Io)?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if output.status.success() {
        if let Some(text) = normalize_transcript(&stdout) {
            return Ok(text);
        }
        return Err(AiError::Unavailable(format!(
            "whisper-cli '{cli}' reported blank audio — no speech detected"
        )));
    }
    Err(AiError::Unavailable(format!(
        "whisper-cli '{cli}' produced no usable transcript (exit {:?})",
        output.status.code()
    )))
}

/// Build the `whisper-cli` argument vector (pure). `-m` is only passed
/// when the config carries a concrete model file; without it whisper-cli
/// would hunt for a default model and fail offline.
fn whisper_cli_args(model: Option<&str>, wav_path: &Path) -> Vec<String> {
    let mut args = vec!["-f".to_owned(), wav_path.display().to_string()];
    if let Some(model) = model {
        args.push("-m".to_owned());
        args.push(model.to_owned());
    }
    args.push("--no-timestamps".to_owned());
    args
}

/// `Some(model)` when `whisper_model` names a concrete model file (a path
/// or a `.bin` filename) rather than a bare server-side model name (pure).
fn cli_model_argument(model: &str) -> Option<&str> {
    (model.ends_with(".bin") || model.contains('/')).then_some(model)
}

/// Whisper emits bracket/paren sentinel tokens (`[BLANK_AUDIO]`,
/// `(silence)`, `[Silence]`, ...) on silent or non-speech audio. Drop
/// those tokens; `None` when nothing real remains, so blank recordings
/// normalize to no transcript instead of bogus text.
pub fn normalize_transcript(text: &str) -> Option<String> {
    const SENTINELS: &[&str] = &[
        "blank_audio",
        "silence",
        "music",
        "noise",
        "sound",
        "no_speech",
        "nospeech",
    ];
    let kept: Vec<&str> = text
        .split_whitespace()
        .filter(|word| {
            let wrapped = word.starts_with(['[', '(']) && word.ends_with([']', ')']);
            if !wrapped {
                return true;
            }
            let core = word[1..word.len() - 1].trim().to_lowercase();
            !SENTINELS.contains(&core.as_str())
        })
        .collect();
    (!kept.is_empty()).then_some(kept.join(" "))
}

/// `true` when the local Whisper server answers within 2s at `/health`
/// (preferred) or `/models`, with a detail line explaining any failure.
pub async fn check_whisper_health(config: &AiConfig) -> (bool, String) {
    let base = config.whisper_base_url.trim_end_matches('/');
    let client = match reqwest::Client::builder().timeout(HEALTH_TIMEOUT).build() {
        Ok(client) => client,
        Err(err) => return (false, format!("cannot build HTTP client: {err}")),
    };
    let mut last_detail = String::new();
    for path in ["/health", "/models"] {
        let url = format!("{base}{path}");
        match client.get(&url).send().await {
            Ok(response) if response.status().is_success() => {
                return (
                    true,
                    format!("Whisper reachable at {url} (HTTP {})", response.status()),
                );
            }
            Ok(response) => last_detail = format!("{url} returned HTTP {}", response.status()),
            Err(err) => last_detail = format!("{url} unreachable: {err}"),
        }
    }
    (false, last_detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_transcript_body_is_unwrapped() {
        assert_eq!(
            parse_transcript_body(r#"{"text": "  buy coffee  "}"#).expect("json text"),
            "buy coffee"
        );
    }

    #[test]
    fn plain_text_body_passes_through() {
        assert_eq!(
            parse_transcript_body("Reminder: call the studio tomorrow").expect("plain text"),
            "Reminder: call the studio tomorrow"
        );
    }

    #[test]
    fn empty_or_textless_bodies_are_unavailable() {
        assert!(matches!(
            parse_transcript_body(""),
            Err(AiError::Unavailable(_))
        ));
        assert!(matches!(
            parse_transcript_body(r#"{"language": "en"}"#),
            Err(AiError::Unavailable(_))
        ));
    }

    #[test]
    fn blank_audio_sentinels_normalize_to_no_transcript() {
        assert_eq!(normalize_transcript("[BLANK_AUDIO]"), None);
        assert_eq!(normalize_transcript("  (silence)  "), None);
        assert_eq!(normalize_transcript("[Silence] [BLANK_AUDIO]"), None);
        assert_eq!(
            normalize_transcript("buy coffee [silence]"),
            Some("buy coffee".to_owned()),
            "real speech survives with only the sentinel dropped"
        );
        assert_eq!(
            normalize_transcript("silence is golden"),
            Some("silence is golden".to_owned()),
            "unwrapped words are never treated as sentinels"
        );
        assert!(matches!(
            parse_transcript_body(r#"{"text": "[BLANK_AUDIO]"}"#),
            Err(AiError::Unavailable(_))
        ));
    }

    #[test]
    fn cli_args_pass_the_model_file_only_when_it_is_a_path() {
        let args = whisper_cli_args(
            Some("/home/tester/.local/share/open-essential/models/ggml-base-q5_1.bin"),
            Path::new("/tmp/capture.wav"),
        );
        assert_eq!(
            args,
            [
                "-f",
                "/tmp/capture.wav",
                "-m",
                "/home/tester/.local/share/open-essential/models/ggml-base-q5_1.bin",
                "--no-timestamps",
            ]
        );
        let bare = whisper_cli_args(None, Path::new("/tmp/capture.wav"));
        assert!(!bare.iter().any(|arg| arg == "-m"));
        assert_eq!(
            cli_model_argument("/models/ggml-base-q5_1.bin"),
            Some("/models/ggml-base-q5_1.bin")
        );
        assert_eq!(
            cli_model_argument("ggml-base-q5_1.bin"),
            Some("ggml-base-q5_1.bin")
        );
        assert_eq!(cli_model_argument("whisper-large-v3-turbo"), None);
    }

    #[tokio::test]
    async fn health_check_reports_unreachable_endpoint_fast() {
        let config = AiConfig {
            whisper_base_url: "http://127.0.0.1:1/v1".to_owned(),
            ..AiConfig::default()
        };
        let (ok, detail) = check_whisper_health(&config).await;
        assert!(!ok);
        assert!(detail.contains("127.0.0.1:1"));
    }

    #[tokio::test]
    async fn missing_wav_without_cli_is_an_io_error() {
        let config = AiConfig::default();
        let err = transcribe_wav(&config, Path::new("/nonexistent/capture.wav"))
            .await
            .expect_err("missing file must fail");
        assert!(matches!(err, AiError::Io(_)));
    }
}
