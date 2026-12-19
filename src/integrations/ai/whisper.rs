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

/// Minimum RMS over normalized samples (`-1.0..=1.0`) that counts as
/// speech energy; below it a recording is treated as near-silent.
const SPEECH_RMS_THRESHOLD: f32 = 0.005;

/// Transcribe a WAV file: HTTP multipart POST first, then the configured
/// `whisper-cli` subprocess as fallback when the server is unavailable.
/// `initial_prompt` seeds the server's transcription `prompt` field
/// (`None` for audio-only captures); it is only attached when the decoded
/// WAV passes [`audio_has_speech_energy`]. The CLI fallback does not carry
/// the hint (whisper-cli has no prompt plumbing here by design).
pub async fn transcribe_wav(
    config: &AiConfig,
    wav_path: &Path,
    initial_prompt: Option<&str>,
) -> Result<String, AiError> {
    match transcribe_via_http(config, wav_path, initial_prompt).await {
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

async fn transcribe_via_http(
    config: &AiConfig,
    wav_path: &Path,
    initial_prompt: Option<&str>,
) -> Result<String, AiError> {
    let bytes = tokio::fs::read(wav_path).await.map_err(AiError::Io)?;
    let hint = effective_initial_prompt(initial_prompt, &bytes);
    let part = Part::bytes(bytes)
        .file_name("capture.wav")
        .mime_str("audio/wav")
        .map_err(AiError::Http)?;
    let mut form = Form::new().text("model", config.whisper_model.clone());
    if let Some(hint) = hint {
        form = form.text("prompt", hint.to_owned());
    }
    let form = form.part("file", part);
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

/// The `prompt` hint actually attached to the request: `None` when no hint
/// was given, and also `None` when the decoded WAV PCM is near-silent (a
/// blank recording must not be steered by OCR text). When the WAV cannot be
/// inspected as PCM the hint is kept (fail-open): an uninspectable file
/// cannot be proven silent, and dropping the seed on a parser edge case
/// would silently degrade multimodal captures.
fn effective_initial_prompt<'a>(initial_prompt: Option<&'a str>, bytes: &[u8]) -> Option<&'a str> {
    initial_prompt.filter(|_| match wav_pcm_samples(bytes) {
        Some(samples) => audio_has_speech_energy(&samples),
        None => true,
    })
}

/// `true` when the normalized samples carry at least
/// [`SPEECH_RMS_THRESHOLD`] RMS energy; empty audio never counts.
pub fn audio_has_speech_energy(samples: &[f32]) -> bool {
    if samples.is_empty() {
        return false;
    }
    let sum_sq: f64 = samples.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
    let rms = (sum_sq / samples.len() as f64).sqrt();
    rms >= f64::from(SPEECH_RMS_THRESHOLD)
}

/// Decode the samples of a standard WAV container into normalized f32
/// (`-1.0..=1.0`). Supports PCM integer (format 1: 8/16/24/32-bit) and
/// IEEE float (format 3: 32/64-bit), including `WAVE_FORMAT_EXTENSIBLE`
/// wrappers (the real codec hides in the subformat GUID). `None` when the
/// container, `fmt `/`data` chunks, or codec cannot be inspected as PCM.
fn wav_pcm_samples(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut fmt: Option<(u16, u16)> = None;
    let mut data: Option<&[u8]> = None;
    let mut cursor = 12;
    while cursor + 8 <= bytes.len() {
        let id = &bytes[cursor..cursor + 4];
        let size = read_u32_le(&bytes[cursor + 4..cursor + 8])? as usize;
        let start = cursor + 8;
        let end = start.checked_add(size)?.min(bytes.len());
        match id {
            b"fmt " if fmt.is_none() && end - start >= 16 => {
                let code = read_u16_le(&bytes[start..start + 2])?;
                let bits = read_u16_le(&bytes[start + 14..start + 16])?;
                let code = if code == 0xFFFE && end - start >= 26 {
                    read_u16_le(&bytes[start + 24..start + 26])?
                } else {
                    code
                };
                fmt = Some((code, bits));
            }
            b"data" if data.is_none() => data = Some(&bytes[start..end]),
            _ => {}
        }
        cursor = end + (size & 1); // chunks are word-aligned
    }
    let (code, bits) = fmt?;
    let data = data?;
    let mut samples = Vec::new();
    match code {
        1 => match bits {
            8 => samples.extend(data.iter().map(|&b| (f32::from(b) - 128.0) / 128.0)),
            16 => {
                for chunk in data.as_chunks::<2>().0 {
                    let value = read_i16_le(chunk)?;
                    samples.push(f32::from(value) / 32768.0);
                }
            }
            24 => {
                for chunk in data.as_chunks::<3>().0 {
                    let value = read_i24_le(chunk)?;
                    samples.push(value as f32 / 8388608.0);
                }
            }
            32 => {
                for chunk in data.as_chunks::<4>().0 {
                    let value = read_i32_le(chunk)?;
                    samples.push(value as f32 / 2147483648.0);
                }
            }
            _ => return None,
        },
        3 => match bits {
            32 => {
                for chunk in data.as_chunks::<4>().0 {
                    samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
                }
            }
            64 => {
                for chunk in data.as_chunks::<8>().0 {
                    samples.push(f64::from_le_bytes([
                        chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6],
                        chunk[7],
                    ]) as f32);
                }
            }
            _ => return None,
        },
        // Compressed containers (ADPCM, A-law, ...) are not PCM.
        _ => return None,
    }
    Some(samples)
}

fn read_u16_le(bytes: &[u8]) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

fn read_i16_le(bytes: &[u8]) -> Option<i16> {
    Some(i16::from_le_bytes(bytes.try_into().ok()?))
}

fn read_u32_le(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn read_i32_le(bytes: &[u8]) -> Option<i32> {
    Some(i32::from_le_bytes(bytes.try_into().ok()?))
}

fn read_i24_le(bytes: &[u8]) -> Option<i32> {
    Some(i32::from_le_bytes([
        bytes[0],
        bytes[1],
        bytes[2],
        if bytes[2] & 0x80 != 0 { 0xFF } else { 0x00 },
    ]))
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
            Some("/home/tester/.local/share/essencia/models/ggml-base-q5_1.bin"),
            Path::new("/tmp/capture.wav"),
        );
        assert_eq!(
            args,
            [
                "-f",
                "/tmp/capture.wav",
                "-m",
                "/home/tester/.local/share/essencia/models/ggml-base-q5_1.bin",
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
        let err = transcribe_wav(&config, Path::new("/nonexistent/capture.wav"), None)
            .await
            .expect_err("missing file must fail");
        assert!(matches!(err, AiError::Io(_)));
    }

    #[test]
    fn speech_energy_guard_uses_the_rms_threshold() {
        assert!(!audio_has_speech_energy(&[]), "empty audio is never speech");
        assert!(
            !audio_has_speech_energy(&[0.0; 64]),
            "digital silence is below the threshold"
        );
        assert!(
            !audio_has_speech_energy(&[0.001; 64]),
            "near-silent noise stays below the threshold"
        );
        assert!(
            audio_has_speech_energy(&[0.005; 64]),
            "exactly at the threshold counts as speech"
        );
        assert!(audio_has_speech_energy(&[0.25, -0.25, 0.25, -0.25]));
    }

    fn wav_16bit_pcm(samples: &[i16]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&((36 + samples.len() * 2) as u32).to_le_bytes());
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
        bytes.extend_from_slice(&((samples.len() * 2) as u32).to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn wav_decoder_reads_pcm_and_rejects_non_pcm_containers() {
        let loud = wav_16bit_pcm(&[8192, -8192, 8192]);
        let samples = wav_pcm_samples(&loud).expect("16-bit PCM decodes");
        assert_eq!(samples.len(), 3);
        assert!((samples[0] - 0.25).abs() < 1e-6);
        assert!(audio_has_speech_energy(&samples));
        assert!(wav_pcm_samples(b"not a wav at all").is_none());
        assert!(
            wav_pcm_samples(&[0u8; 12]).is_none(),
            "RIFF shell without chunks"
        );

        let mut adpcm = wav_16bit_pcm(&[0, 0]);
        adpcm[20] = 0x02; // format code 2 = ADPCM, not PCM
        assert!(wav_pcm_samples(&adpcm).is_none());
    }

    #[test]
    fn initial_prompt_follows_the_speech_guard() {
        let loud = wav_16bit_pcm(&[8192, -8192]);
        let silent = wav_16bit_pcm(&[0, 0]);
        assert_eq!(
            effective_initial_prompt(Some("Buy milk"), &loud),
            Some("Buy milk")
        );
        assert_eq!(
            effective_initial_prompt(Some("Buy milk"), &silent),
            None,
            "near-silent WAV must not be steered by the hint"
        );
        assert_eq!(
            effective_initial_prompt(Some("Buy milk"), b"broken"),
            Some("Buy milk"),
            "uninspectable WAV fails open"
        );
        assert_eq!(effective_initial_prompt(None, &loud), None);
    }

    #[tokio::test]
    async fn multipart_prompt_field_is_attached_only_for_a_usable_hint() {
        use std::sync::{Arc, Mutex};

        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let ok_body = r#"{"text": "buy milk"}"#.to_owned();
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&prompts);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = Vec::new();
                let mut chunk = [0_u8; 8192];
                loop {
                    let n = socket.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let headers_end = buf
                        .windows(4)
                        .position(|w| w == b"\r\n\r\n")
                        .map(|pos| pos + 4);
                    let Some(headers_end) = headers_end else {
                        continue;
                    };
                    let head = String::from_utf8_lossy(&buf[..headers_end]).to_string();
                    let body_len: usize = head
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if buf.len() >= headers_end + body_len {
                        break;
                    }
                }
                let body = String::from_utf8_lossy(&buf).to_string();
                sink.lock()
                    .expect("prompt log")
                    .push(body.contains("name=\"prompt\""));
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
            whisper_base_url: format!("http://{addr}/v1"),
            ..AiConfig::default()
        };
        let dir = std::env::temp_dir();
        let tag = std::process::id();
        let loud_path = dir.join(format!("essencia-whisper-loud-{tag}.wav"));
        let silent_path = dir.join(format!("essencia-whisper-silent-{tag}.wav"));
        tokio::fs::write(&loud_path, wav_16bit_pcm(&[8192, -8192]))
            .await
            .expect("loud wav fixture");
        tokio::fs::write(&silent_path, wav_16bit_pcm(&[0, 0]))
            .await
            .expect("silent wav fixture");

        let text = transcribe_via_http(&config, &loud_path, Some("Buy milk"))
            .await
            .expect("loud transcription");
        assert_eq!(text, "buy milk");
        let text = transcribe_via_http(&config, &silent_path, Some("Buy milk"))
            .await
            .expect("silent transcription");
        assert_eq!(text, "buy milk");
        let _ = tokio::fs::remove_file(&loud_path).await;
        let _ = tokio::fs::remove_file(&silent_path).await;

        assert_eq!(
            *prompts.lock().expect("prompt log"),
            [true, false],
            "prompt field rides only when the hint passes the RMS guard"
        );
    }
}
