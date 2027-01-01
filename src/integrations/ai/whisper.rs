//! Layer 4 — Whisper large-v3-turbo ASR client.
//!
//! Primary path: OpenAI-compatible multipart `POST /audio/transcriptions`
//! against the local Whisper server. Secondary path: a spawned
//! `whisper-cli` subprocess when the HTTP endpoint is unreachable and
//! `AiConfig::whisper_cli_path` is configured. No UI, application,
//! service, or persistence-layer imports.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use reqwest::multipart::{Form, Part};

use crate::integrations::ai::{AiConfig, AiError};

/// Wall-clock budget for a full WAV transcription request.
const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(60);
/// Probe budget for health checks.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);

/// Meeting Mode (mobile ADR-0111 Phase 1): audio at or below this length is
/// transcribed in one whole-file pass; longer recordings are sliced into
/// overlapping windows so only one window is ever resident.
const CHUNKED_THRESHOLD_MS: u64 = 45_000;
/// One transcription window for long recordings: 60 s of audio.
const CHUNK_WINDOW_MS: u64 = 60_000;
/// Audio overlap shared between adjacent windows: whisper repeats the seam
/// phrase, and [`strip_overlap_prefix`] absorbs the repeat at the join.
const CHUNK_OVERLAP_MS: u64 = 2_000;
/// Last characters of a window kept as the next window's whisper hint, so
/// vocabulary carries across the overlap without dragging the whole
/// previous transcript into every decode.
const CHUNK_HINT_TAIL_CHARS: usize = 80;
/// Re-stamp a transcript block at least this often, even when no silence
/// was skipped, so a reader can always locate a moment in the recording.
const CHUNK_TIMESTAMP_INTERVAL_MS: u64 = 50_000;
/// Longest owner/action overlap considered when stitching two windows.
const STITCH_MAX_WORDS: usize = 14;
/// Shortest owner/action overlap accepted when stitching two windows — a
/// single shared word is usually coincidence, not a repeated phrase.
const STITCH_MIN_WORDS: usize = 2;
/// Shortest overlap accepted once the previous tail is skipped (1-2 words)
/// to line up: the skip loosens the match, so it demands more words.
const STITCH_MIN_WORDS_FUZZY: usize = 4;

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

/// POST one WAV to the OpenAI-compatible `/audio/transcriptions` endpoint
/// and return the raw response: transport-level failures (and the file
/// read) surface as `Err`, HTTP status failures as
/// [`AiError::Unavailable`]. Shared by the whole-file pass and every
/// Meeting Mode window.
async fn post_transcription(
    config: &AiConfig,
    wav_path: &Path,
    initial_prompt: Option<&str>,
) -> Result<reqwest::Response, AiError> {
    post_transcription_with_format(config, wav_path, initial_prompt, None).await
}

async fn post_transcription_with_format(
    config: &AiConfig,
    wav_path: &Path,
    initial_prompt: Option<&str>,
    response_format: Option<&str>,
) -> Result<reqwest::Response, AiError> {
    let bytes = tokio::fs::read(wav_path).await.map_err(AiError::Io)?;
    let hint = effective_initial_prompt(initial_prompt, &bytes);
    let part = Part::bytes(bytes)
        .file_name("capture.wav")
        .mime_str("audio/wav")
        .map_err(AiError::Http)?;
    let mut form = Form::new().text("model", config.whisper_model.clone());
    if let Some(fmt) = response_format {
        form = form.text("response_format", fmt.to_owned());
    }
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
    Ok(client.post(&url).multipart(form).send().await?)
}

async fn transcribe_via_http(
    config: &AiConfig,
    wav_path: &Path,
    initial_prompt: Option<&str>,
) -> Result<String, AiError> {
    let response = post_transcription(config, wav_path, initial_prompt).await?;
    if !response.status().is_success() {
        let url = format!(
            "{}/audio/transcriptions",
            config.whisper_base_url.trim_end_matches('/')
        );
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
    initial_prompt.filter(|_| match wav_pcm_samples_with_rate(bytes) {
        Some((samples, sample_rate)) => audio_has_speech_energy_for_rate(&samples, sample_rate),
        None => true,
    })
}

/// `true` when one slice carries at least [`SPEECH_RMS_THRESHOLD`] RMS
/// energy; empty audio never counts.
fn slice_has_speech_energy(samples: &[f32]) -> bool {
    let sum_sq: f64 = samples.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
    let rms = (sum_sq / samples.len() as f64).sqrt();
    rms >= f64::from(SPEECH_RMS_THRESHOLD)
}

/// Rate-aware speech-energy scan: checks per 500 ms sub-window
/// (`sample_rate / 2`) and accepts when ANY window qualifies, so a brief
/// quiet remark inside a long chunk is not diluted below threshold by the
/// surrounding silence (mobile parity: the `essencia-inference` wav
/// sub-window gate). Desktop preserves native container rates (48 kHz,
/// 16 kHz, …), so the sub-window scales with the rate instead of a fixed
/// 16 kHz constant.
pub fn audio_has_speech_energy_for_rate(samples: &[f32], sample_rate: u32) -> bool {
    if samples.is_empty() {
        return false;
    }
    let subwindow = usize::try_from(u64::from(sample_rate.max(1)) / 2)
        .unwrap_or(usize::MAX)
        .max(1);
    if samples.len() <= subwindow {
        return slice_has_speech_energy(samples);
    }
    samples.chunks(subwindow).any(slice_has_speech_energy)
}

/// [`audio_has_speech_energy_for_rate`] at the 16 kHz whisper default —
/// external callers keep the same signature.
pub fn audio_has_speech_energy(samples: &[f32]) -> bool {
    audio_has_speech_energy_for_rate(samples, 16_000)
}

/// Decode the samples of a standard WAV container into normalized f32
/// (`-1.0..=1.0`) and report the container sample rate — the chunked
/// Meeting Mode path needs the rate to slice absolute time windows and to
/// size the 500 ms speech-energy sub-windows. Supports PCM integer
/// (format 1: 8/16/24/32-bit) and IEEE float (format 3: 32/64-bit),
/// including `WAVE_FORMAT_EXTENSIBLE` wrappers (the real codec hides in
/// the subformat GUID). `None` when the container, `fmt `/`data` chunks,
/// or codec cannot be inspected as PCM.
fn wav_pcm_samples_with_rate(bytes: &[u8]) -> Option<(Vec<f32>, u32)> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut fmt: Option<(u16, u16, u32)> = None;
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
                let rate = read_u32_le(&bytes[start + 4..start + 8])?;
                let bits = read_u16_le(&bytes[start + 14..start + 16])?;
                let code = if code == 0xFFFE && end - start >= 26 {
                    read_u16_le(&bytes[start + 24..start + 26])?
                } else {
                    code
                };
                fmt = Some((code, bits, rate));
            }
            b"data" if data.is_none() => data = Some(&bytes[start..end]),
            _ => {}
        }
        cursor = end + (size & 1); // chunks are word-aligned
    }
    let (code, bits, rate) = fmt?;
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
    Some((samples, rate))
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

/// One decoded transcript window with its absolute position in the meeting
/// timeline (mirror of the pure `essencia-inference` meeting block).
struct TranscriptBlock {
    /// Position of the window's first sample, in milliseconds.
    start_ms: u64,
    /// Decoded text (already trimmed; empty blocks are never pushed).
    text: String,
    /// True when silent windows were skipped immediately before this one:
    /// the timeline jumped, so the block is re-stamped even inside
    /// [`CHUNK_TIMESTAMP_INTERVAL_MS`].
    after_silence: bool,
}

/// `[MM:SS]` for a meeting under an hour, `[H:MM:SS]` past it — the same
/// shape as the recorder's duration label, so body markers and transcript
/// stamps read identically (mirror of the pure meeting formatter).
fn format_timestamp_ms(duration_ms: u64) -> String {
    let total_seconds = duration_ms / 1000;
    let hours = total_seconds / 3600;
    let minutes = (total_seconds / 60) % 60;
    let seconds = total_seconds % 60;
    if hours > 0 {
        format!("[{hours}:{minutes:02}:{seconds:02}]")
    } else {
        format!("[{minutes:02}:{seconds:02}]")
    }
}

/// Case- and punctuation-insensitive word key: lowercased letters and
/// digits only, so "Decisions." and "decisions" stitch as the same word.
fn word_key(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Strips the seam words whisper repeats between two adjacent windows: the
/// 2 s audio overlap makes the tail of `previous` reappear at the front of
/// `next`. Exact seam first — the last [`STITCH_MAX_WORDS`] words of
/// `previous` must equal the first words of `next` verbatim (case- and
/// punctuation-insensitive). When that misses, whisper re-words 1-2 words
/// around the overlap: skip that many trailing words of `previous` and
/// demand a longer run of at least [`STITCH_MIN_WORDS_FUZZY`] fully-keyed
/// words. Drops `next_words[..count]`; returns the remaining tail of `next`
/// (empty when `next` is all seam repeat).
fn strip_overlap_prefix(previous: &str, next: &str) -> String {
    let next = next.trim();
    if previous.trim().is_empty() || next.is_empty() {
        return next.to_owned();
    }
    let prev_words: Vec<&str> = previous.split_whitespace().collect();
    let next_words: Vec<&str> = next.split_whitespace().collect();
    let prev_keys: Vec<String> = prev_words.iter().map(|word| word_key(word)).collect();
    let next_keys: Vec<String> = next_words.iter().map(|word| word_key(word)).collect();
    let limit = STITCH_MAX_WORDS.min(prev_words.len()).min(next_words.len());
    for count in (STITCH_MIN_WORDS..=limit).rev() {
        if prev_keys[prev_keys.len() - count..] == next_keys[..count] {
            return next_words[count..].join(" ");
        }
    }
    for skip_tail in 1..=2 {
        let prev_len = prev_words.len();
        if prev_len < skip_tail + STITCH_MIN_WORDS_FUZZY {
            continue;
        }
        let fuzzy_limit = STITCH_MAX_WORDS
            .min(prev_len - skip_tail)
            .min(next_words.len());
        for count in (STITCH_MIN_WORDS_FUZZY..=fuzzy_limit).rev() {
            let window = &prev_keys[prev_len - skip_tail - count..prev_len - skip_tail];
            if window
                .iter()
                .chain(next_keys[..count].iter())
                .any(|key| key.is_empty())
            {
                continue;
            }
            if *window == next_keys[..count] {
                return next_words[count..].join(" ");
            }
        }
    }
    next_words.join(" ")
}

/// Renders decoded windows as one timestamped transcript. A block is
/// stamped when it is first, when [`CHUNK_TIMESTAMP_INTERVAL_MS`] have
/// passed since the last stamp, or when skipped silence moved the
/// timeline. Adjacent windows share 2 s of audio, so
/// [`strip_overlap_prefix`] removes the repeated seam words between
/// consecutive blocks a silence skip did not separate; a block that is pure
/// seam repeat is skipped entirely.
fn format_chunked_transcript(blocks: &[TranscriptBlock]) -> String {
    let mut out = String::new();
    let mut last_stamped_ms: Option<u64> = None;
    let mut previous_raw = String::new();
    for block in blocks {
        let raw = block.text.trim();
        if raw.is_empty() {
            continue;
        }
        // A silence skip breaks contiguity, so its block keeps every word.
        let text = if previous_raw.is_empty() || block.after_silence {
            raw.to_owned()
        } else {
            strip_overlap_prefix(&previous_raw, raw)
        };
        previous_raw = raw.to_owned();
        if text.is_empty() {
            continue;
        }
        let stamp = out.is_empty()
            || block.after_silence
            || last_stamped_ms.is_none_or(|last| {
                block.start_ms.saturating_sub(last) >= CHUNK_TIMESTAMP_INTERVAL_MS
            });
        if !out.is_empty() {
            out.push('\n');
        }
        if stamp {
            out.push_str(&format_timestamp_ms(block.start_ms));
            out.push(' ');
            last_stamped_ms = Some(block.start_ms);
        }
        out.push_str(&text);
    }
    out
}

/// Write one window of normalized f32 samples as a standard 44-byte-header
/// 16-bit PCM WAV at `sample_rate` (the source container rate — the server
/// resamples on its side).
fn write_chunk_wav(path: &Path, samples: &[f32], sample_rate: u32) -> Result<(), AiError> {
    let data_len = (samples.len() * 2) as u32;
    let mut out: Vec<u8> = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &sample in samples {
        let clamped = sample.clamp(-1.0, 1.0) * 32_767.0;
        out.extend_from_slice(&(clamped as i16).to_le_bytes());
    }
    std::fs::write(path, out)?;
    Ok(())
}

/// Transcribe one window leniently: `Ok(None)` for blank/silent windows
/// (skip and advance the timeline), `Err` for endpoint or transport
/// failures (the run aborts honestly). HTTP multipart first, then the
/// configured `whisper-cli` fallback on transport failure — the same
/// composition as [`transcribe_wav`].
async fn transcribe_window(
    config: &AiConfig,
    wav_path: &Path,
    hint: Option<&str>,
) -> Result<Option<String>, AiError> {
    let response = match post_transcription(config, wav_path, hint).await {
        Ok(response) => response,
        // Transport-level failure: try the CLI fallback when configured.
        Err(err) => {
            let Some(cli) = config.whisper_cli_path.as_deref() else {
                return Err(err);
            };
            let model = cli_model_argument(&config.whisper_model);
            let text = transcribe_via_cli(cli, model, wav_path)
                .await
                .map_err(|cli_err| {
                    AiError::Unavailable(format!(
                        "Whisper HTTP failed ({err}); whisper-cli fallback failed ({cli_err})"
                    ))
                })?;
            return Ok(normalize_transcript(&text));
        }
    };
    if !response.status().is_success() {
        return Err(AiError::Unavailable(format!(
            "Whisper endpoint returned HTTP {} for a meeting window",
            response.status()
        )));
    }
    let body = response.text().await.map_err(AiError::Http)?;
    // Tolerant read: the JSON `text` field when present, else the raw body.
    let text = serde_json::from_str::<serde_json::Value>(body.trim())
        .ok()
        .and_then(|value| {
            value
                .get("text")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or(body);
    Ok(normalize_transcript(text.trim()))
}

/// Meeting Mode (mobile ADR-0111 Phase 1): transcribes a long recording one
/// 60 s window at a time with a 2 s overlap, so only one window of samples
/// is ever resident in a request. Audio at or below [`CHUNKED_THRESHOLD_MS`]
/// delegates to the single whole-file [`transcribe_wav`] pass. Checks
/// `cancel` before every window (Stop lands between windows, never
/// mid-request), skips windows with no speech energy, stitches the seam
/// repeats, and stamps the joined transcript with absolute meeting time via
/// [`format_chunked_transcript`]. Each window is seeded with the tail of the
/// previous window's text so the seam vocabulary survives. `on_window`
/// (optional) reports `(windows_finished, total_windows)` after every
/// window — silent windows included, they cost a window too.
pub async fn transcribe_wav_chunked(
    config: &AiConfig,
    wav_path: &Path,
    initial_prompt: Option<&str>,
    cancel: &AtomicBool,
    mut on_window: Option<&mut (dyn FnMut(u64, u64) + Send)>,
) -> Result<String, AiError> {
    let bytes = tokio::fs::read(wav_path).await.map_err(AiError::Io)?;
    let Some((samples, sample_rate)) = wav_pcm_samples_with_rate(&bytes) else {
        // Uninspectable container: fall back to the single whole-file pass
        // and let the server/CLI judge it (honest error surface).
        return transcribe_wav(config, wav_path, initial_prompt).await;
    };
    let rate = u64::from(sample_rate.max(1));
    let duration_ms = samples.len() as u64 * 1_000 / rate;
    if duration_ms <= CHUNKED_THRESHOLD_MS {
        return transcribe_wav(config, wav_path, initial_prompt).await;
    }
    let window_samples = usize::try_from(CHUNK_WINDOW_MS * rate / 1_000).unwrap_or(usize::MAX);
    let overlap_samples = usize::try_from(CHUNK_OVERLAP_MS * rate / 1_000).unwrap_or(usize::MAX);
    let step_samples = window_samples.saturating_sub(overlap_samples).max(1);
    let total_windows =
        u64::try_from(samples.len().saturating_sub(1) / step_samples + 1).unwrap_or(u64::MAX);
    let mut blocks: Vec<TranscriptBlock> = Vec::new();
    // Tail of the previous non-empty window: whisper's continuity hint.
    let mut previous_tail = String::new();
    // True when the previous window was silent (or decoded blank), so the
    // next block re-stamps its absolute position even inside the window.
    let mut prev_skipped = false;
    let mut windows_done: u64 = 0;
    let mut start_sample = 0usize;
    while start_sample < samples.len() {
        if cancel.load(Ordering::Acquire) {
            return Err(AiError::Cancelled("transcription cancelled".to_owned()));
        }
        windows_done = windows_done.saturating_add(1);
        if let Some(report) = on_window.as_mut() {
            report(windows_done, total_windows);
        }
        let end_sample = (start_sample + window_samples).min(samples.len());
        let start_ms = start_sample as u64 * 1_000 / rate;
        let window = &samples[start_sample..end_sample];
        if !audio_has_speech_energy_for_rate(window, sample_rate) {
            prev_skipped = true;
        } else {
            let hint = if previous_tail.is_empty() {
                initial_prompt
            } else {
                Some(previous_tail.as_str())
            };
            let chunk_path = std::env::temp_dir().join(format!(
                "essencia-meeting-chunk-{}-{}.wav",
                uuid::Uuid::now_v7(),
                windows_done
            ));
            let decoded = match write_chunk_wav(&chunk_path, window, sample_rate.max(1)) {
                Ok(()) => transcribe_window(config, &chunk_path, hint).await,
                Err(err) => Err(err),
            };
            let _ = std::fs::remove_file(&chunk_path);
            match decoded {
                Ok(Some(text)) => {
                    let text = text.trim().to_owned();
                    blocks.push(TranscriptBlock {
                        start_ms,
                        text: text.clone(),
                        after_silence: prev_skipped,
                    });
                    prev_skipped = false;
                    previous_tail = text
                        .chars()
                        .rev()
                        .take(CHUNK_HINT_TAIL_CHARS)
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                }
                // Blank window (or seam-only repeat): skip, re-stamp next.
                Ok(None) => prev_skipped = true,
                Err(err) => return Err(err),
            }
        }
        if end_sample >= samples.len() {
            break;
        }
        start_sample += step_samples;
    }
    Ok(format_chunked_transcript(&blocks))
}

/// Drops repeated 2 s seam words at the front of a contiguous window's timed
/// segments while keeping timestamps on every surviving segment.
pub fn dedupe_window_segments(
    previous_raw: &str,
    segments: Vec<essencia_core::diarization::TimedTranscriptSegment>,
) -> Vec<essencia_core::diarization::TimedTranscriptSegment> {
    if previous_raw.trim().is_empty() || segments.is_empty() {
        return segments;
    }
    let joined = segments
        .iter()
        .map(|seg| seg.text.trim())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let joined_words: Vec<&str> = joined.split_whitespace().collect();
    let stripped = strip_overlap_prefix(previous_raw, &joined);
    let stripped_words: Vec<&str> = stripped.split_whitespace().collect();
    let mut words_to_drop = joined_words.len().saturating_sub(stripped_words.len());
    if words_to_drop == 0 {
        return segments;
    }
    let mut out = Vec::with_capacity(segments.len());
    for seg in segments {
        if words_to_drop == 0 {
            out.push(seg);
            continue;
        }
        let words: Vec<&str> = seg.text.split_whitespace().collect();
        if words.len() <= words_to_drop {
            words_to_drop -= words.len();
            continue;
        }
        let kept = words[words_to_drop..].join(" ");
        words_to_drop = 0;
        if !kept.is_empty() {
            out.push(essencia_core::diarization::TimedTranscriptSegment {
                start_ms: seg.start_ms,
                end_ms: seg.end_ms,
                text: kept,
            });
        }
    }
    out
}

/// Formats timed Whisper segments into the standard `[MM:SS]` timestamped
/// transcript (used as fail-open fallback when diarization fails or finds 0 turns).
pub fn format_plain_timed_segments(
    segments: &[essencia_core::diarization::TimedTranscriptSegment],
) -> String {
    format_plain_timed_segments_with_markers(segments, &[])
}

/// Formats timed Whisper segments into `[MM:SS]` lines, forcing an extra inline
/// timestamp anchor near each user marker timestamp.
pub fn format_plain_timed_segments_with_markers(
    segments: &[essencia_core::diarization::TimedTranscriptSegment],
    marker_ms: &[u64],
) -> String {
    use std::collections::BTreeSet;
    let blocks: Vec<TranscriptBlock> = segments
        .iter()
        .filter(|seg| !seg.text.trim().is_empty())
        .map(|seg| TranscriptBlock {
            start_ms: seg.start_ms,
            text: seg.text.trim().to_owned(),
            after_silence: false,
        })
        .collect();
    let nonempty: Vec<&essencia_core::diarization::TimedTranscriptSegment> = segments
        .iter()
        .filter(|seg| !seg.text.trim().is_empty())
        .collect();
    let mut marker_anchors: BTreeSet<usize> = BTreeSet::new();
    let window_before = essencia_core::tape_markers::MARKER_WINDOW_BEFORE_MS;
    for &m in marker_ms {
        let hit = nonempty
            .iter()
            .enumerate()
            .find(|(_, seg)| seg.end_ms >= m.saturating_sub(window_before) && seg.start_ms <= m)
            .map(|(idx, _)| idx)
            .or_else(|| {
                nonempty
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, seg)| seg.start_ms.abs_diff(m))
                    .map(|(idx, _)| idx)
            });
        if let Some(idx) = hit {
            marker_anchors.insert(idx);
        }
    }
    // Skip re-stripping overlap: timed segments are already seam-deduped.
    let mut out = String::new();
    let mut last_stamped_ms: Option<u64> = None;
    for (idx, block) in blocks.iter().enumerate() {
        let stamp = out.is_empty()
            || marker_anchors.contains(&idx)
            || last_stamped_ms.is_none_or(|last| {
                block.start_ms.saturating_sub(last) >= CHUNK_TIMESTAMP_INTERVAL_MS
            });
        if !out.is_empty() {
            out.push('\n');
        }
        if stamp {
            out.push_str(&format_timestamp_ms(block.start_ms));
            out.push(' ');
            last_stamped_ms = Some(block.start_ms);
        }
        out.push_str(&block.text);
    }
    out
}

/// Parses OpenAI/whisper-server `verbose_json` segments (seconds -> `ms`,
/// offset by `window_start_ms`), falling back to one window-level segment when
/// `segments` is absent or empty.
fn parse_verbose_json_segments(
    body: &str,
    window_start_ms: u64,
    window_duration_ms: u64,
) -> Vec<essencia_core::diarization::TimedTranscriptSegment> {
    let trimmed = body.trim();
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed)
        && let Some(items) = value.get("segments").and_then(serde_json::Value::as_array)
    {
        let mut out = Vec::new();
        for item in items {
            let Some(raw_text) = item.get("text").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let Some(text) = normalize_transcript(raw_text) else {
                continue;
            };
            let start_sec = item
                .get("start")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0)
                .max(0.0);
            let end_sec = item
                .get("end")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(start_sec)
                .max(start_sec);
            let start_ms = window_start_ms.saturating_add((start_sec * 1_000.0).round() as u64);
            let end_ms = window_start_ms
                .saturating_add((end_sec * 1_000.0).round() as u64)
                .max(start_ms);
            out.push(essencia_core::diarization::TimedTranscriptSegment {
                start_ms,
                end_ms,
                text,
            });
        }
        if !out.is_empty() {
            return out;
        }
    }
    match parse_transcript_body(trimmed) {
        Ok(text) => vec![essencia_core::diarization::TimedTranscriptSegment {
            start_ms: window_start_ms,
            end_ms: window_start_ms.saturating_add(window_duration_ms),
            text,
        }],
        Err(_) => Vec::new(),
    }
}

async fn transcribe_window_timed(
    config: &AiConfig,
    wav_path: &Path,
    hint: Option<&str>,
    window_start_ms: u64,
    window_duration_ms: u64,
) -> Result<Vec<essencia_core::diarization::TimedTranscriptSegment>, AiError> {
    let response =
        match post_transcription_with_format(config, wav_path, hint, Some("verbose_json")).await {
            Ok(response) => response,
            Err(err) => {
                let Some(cli) = config.whisper_cli_path.as_deref() else {
                    return Err(err);
                };
                let model = cli_model_argument(&config.whisper_model);
                let text = transcribe_via_cli(cli, model, wav_path)
                    .await
                    .map_err(|cli_err| {
                        AiError::Unavailable(format!(
                            "Whisper HTTP failed ({err}); whisper-cli fallback failed ({cli_err})"
                        ))
                    })?;
                return Ok(normalize_transcript(&text)
                    .map(|clean| {
                        vec![essencia_core::diarization::TimedTranscriptSegment {
                            start_ms: window_start_ms,
                            end_ms: window_start_ms.saturating_add(window_duration_ms),
                            text: clean,
                        }]
                    })
                    .unwrap_or_default());
            }
        };
    if !response.status().is_success() {
        return Err(AiError::Unavailable(format!(
            "Whisper endpoint returned HTTP {} for a timed window",
            response.status()
        )));
    }
    let body = response.text().await.map_err(AiError::Http)?;
    Ok(parse_verbose_json_segments(
        &body,
        window_start_ms,
        window_duration_ms,
    ))
}

/// Additive Tape Mode diarization path (Desktop ADR-0011): requests
/// `verbose_json` segments across the same 60 s / 2 s overlap windows, offsets
/// timestamps, strips seam overlap, and gracefully emits a window-level segment
/// if an endpoint or `whisper-cli` returns plain text JSON without `segments`.
pub async fn transcribe_wav_chunked_timed(
    config: &AiConfig,
    wav_path: &Path,
    initial_prompt: Option<&str>,
    cancel: &AtomicBool,
    mut on_window: Option<&mut (dyn FnMut(u64, u64) + Send)>,
) -> Result<Vec<essencia_core::diarization::TimedTranscriptSegment>, AiError> {
    if cancel.load(Ordering::Acquire) {
        return Err(AiError::Cancelled("transcription cancelled".to_owned()));
    }
    let bytes = tokio::fs::read(wav_path).await.map_err(AiError::Io)?;
    let Some((samples, sample_rate)) = wav_pcm_samples_with_rate(&bytes) else {
        if let Some(report) = on_window.as_mut() {
            report(1, 1);
        }
        return transcribe_window_timed(config, wav_path, initial_prompt, 0, 0).await;
    };
    let rate = u64::from(sample_rate.max(1));
    let duration_ms = samples.len() as u64 * 1_000 / rate;
    if duration_ms <= CHUNKED_THRESHOLD_MS {
        if let Some(report) = on_window.as_mut() {
            report(1, 1);
        }
        return transcribe_window_timed(config, wav_path, initial_prompt, 0, duration_ms).await;
    }
    let window_samples = usize::try_from(CHUNK_WINDOW_MS * rate / 1_000).unwrap_or(usize::MAX);
    let overlap_samples = usize::try_from(CHUNK_OVERLAP_MS * rate / 1_000).unwrap_or(usize::MAX);
    let step_samples = window_samples.saturating_sub(overlap_samples).max(1);
    let total_windows =
        u64::try_from(samples.len().saturating_sub(1) / step_samples + 1).unwrap_or(u64::MAX);
    let mut out: Vec<essencia_core::diarization::TimedTranscriptSegment> = Vec::new();
    let mut previous_tail = String::new();
    let mut previous_raw = String::new();
    let mut prev_skipped = false;
    let mut windows_done: u64 = 0;
    let mut start_sample = 0usize;
    while start_sample < samples.len() {
        if cancel.load(Ordering::Acquire) {
            return Err(AiError::Cancelled("transcription cancelled".to_owned()));
        }
        windows_done = windows_done.saturating_add(1);
        if let Some(report) = on_window.as_mut() {
            report(windows_done, total_windows);
        }
        let end_sample = (start_sample + window_samples).min(samples.len());
        let start_ms = start_sample as u64 * 1_000 / rate;
        let window_duration_ms = (end_sample - start_sample) as u64 * 1_000 / rate;
        let window = &samples[start_sample..end_sample];
        if !audio_has_speech_energy_for_rate(window, sample_rate) {
            prev_skipped = true;
        } else {
            let hint = if previous_tail.is_empty() {
                initial_prompt
            } else {
                Some(previous_tail.as_str())
            };
            let chunk_path = std::env::temp_dir().join(format!(
                "essencia-meeting-timed-chunk-{}-{}.wav",
                uuid::Uuid::now_v7(),
                windows_done
            ));
            let decoded = match write_chunk_wav(&chunk_path, window, sample_rate.max(1)) {
                Ok(()) => {
                    transcribe_window_timed(config, &chunk_path, hint, start_ms, window_duration_ms)
                        .await
                }
                Err(err) => Err(err),
            };
            let _ = std::fs::remove_file(&chunk_path);
            match decoded {
                Ok(window_segments) if !window_segments.is_empty() => {
                    let raw_joined = window_segments
                        .iter()
                        .map(|seg| seg.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let raw_trimmed = raw_joined.trim();
                    let deduped = if previous_raw.is_empty() || prev_skipped {
                        window_segments
                    } else {
                        dedupe_window_segments(&previous_raw, window_segments)
                    };
                    out.extend(deduped);
                    previous_raw = raw_trimmed.to_owned();
                    prev_skipped = false;
                    previous_tail = raw_trimmed
                        .chars()
                        .rev()
                        .take(CHUNK_HINT_TAIL_CHARS)
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                }
                Ok(_) => prev_skipped = true,
                Err(err) => return Err(err),
            }
        }
        if end_sample >= samples.len() {
            break;
        }
        start_sample += step_samples;
    }
    Ok(out)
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
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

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

    /// Sub-window gate (mobile parity): a 2 s quiet remark (0.015 sine) at
    /// the end of a 60 s window must survive the rate-sized 500 ms scan —
    /// the whole-window RMS (≈1.9e-3) sits below [`SPEECH_RMS_THRESHOLD`],
    /// so the old whole-chunk average diluted it into silence — while 60 s
    /// of steady low room noise (±3e-4) stays rejected (no sub-window ever
    /// clears the threshold).
    #[test]
    fn speech_energy_subwindows_rescue_brief_quiet_remark() {
        // 60 s at 16 kHz: 58 s of silence, then 2 s of quiet speech.
        let total = 60 * 16_000usize;
        let speech_start = 58 * 16_000usize;
        let mut window: Vec<f32> = vec![0.0; total];
        for (i, sample) in window[speech_start..].iter_mut().enumerate() {
            *sample = ((i as f32) * 0.05).sin() * 0.015;
        }
        assert!(
            audio_has_speech_energy_for_rate(&window, 16_000),
            "a quiet remark inside a long quiet chunk must pass"
        );
        // Sanity: the same signal over the whole window (old behaviour)
        // really is below the RMS threshold — the sub-window scan is what
        // rescues it.
        let sum_sq: f64 = window.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        let whole_rms = (sum_sq / window.len() as f64).sqrt();
        assert!(whole_rms < f64::from(SPEECH_RMS_THRESHOLD));

        let room_noise: Vec<f32> = (0..total)
            .map(|i| (((i % 11) as f32) - 5.0) * 6e-5)
            .collect();
        assert!(
            !audio_has_speech_energy_for_rate(&room_noise, 16_000),
            "steady low room noise must stay rejected"
        );
    }

    /// Sub-window sizing scales with `sample_rate`: the same 12,000-sample
    /// clip (11,000 silent samples + 1,000 quiet-speech samples over 50
    /// whole periods, so the burst RMS is exact) passes at 16 kHz — the
    /// speech-filled 4,000-sample tail sub-window clears the threshold —
    /// but fails at 48 kHz, where one 24,000-sample sub-window dilutes the
    /// same remark below threshold. Proof the window follows the container
    /// rate instead of a fixed 16 kHz constant.
    #[test]
    fn speech_energy_subwindow_scales_with_sample_rate() {
        let speech_len = 1_000usize;
        let mut samples: Vec<f32> = vec![0.0; 12_000];
        let phase_step = std::f32::consts::TAU * 50.0 / speech_len as f32;
        for (i, sample) in samples[12_000 - speech_len..].iter_mut().enumerate() {
            *sample = ((i as f32) * phase_step).sin() * 0.015;
        }
        assert!(
            audio_has_speech_energy_for_rate(&samples, 16_000),
            "16 kHz: the 8,000-sample sub-windows keep the tail burst above threshold"
        );
        assert!(
            !audio_has_speech_energy_for_rate(&samples, 48_000),
            "48 kHz: the 24,000-sample sub-window dilutes the same burst below threshold"
        );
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
        let (samples, _rate) = wav_pcm_samples_with_rate(&loud).expect("16-bit PCM decodes");
        assert_eq!(samples.len(), 3);
        assert!((samples[0] - 0.25).abs() < 1e-6);
        assert!(audio_has_speech_energy(&samples));
        assert!(wav_pcm_samples_with_rate(b"not a wav at all").is_none());
        assert!(
            wav_pcm_samples_with_rate(&[0u8; 12]).is_none(),
            "RIFF shell without chunks"
        );

        let mut adpcm = wav_16bit_pcm(&[0, 0]);
        adpcm[20] = 0x02; // format code 2 = ADPCM, not PCM
        assert!(wav_pcm_samples_with_rate(&adpcm).is_none());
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

    /// Spawn a mock `/audio/transcriptions` server that answers each request
    /// with the next canned body (the last one repeats) and records the
    /// request count. Mirrors the prompt-field test's TcpListener harness —
    /// no new test dependencies.
    async fn spawn_transcript_server(
        responses: Vec<String>,
    ) -> (String, std::sync::Arc<std::sync::Mutex<usize>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let responses = std::sync::Arc::new(std::sync::Mutex::new(responses));
        let requests = std::sync::Arc::new(std::sync::Mutex::new(0usize));
        let requests_for_server = std::sync::Arc::clone(&requests);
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
                {
                    let response = {
                        let mut count = requests_for_server.lock().expect("request count");
                        *count += 1;
                        let index =
                            (*count - 1).min(responses.lock().expect("responses").len() - 1);
                        let body = responses.lock().expect("responses")[index].clone();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.shutdown().await;
                }
            }
        });
        (format!("http://{addr}/v1"), requests)
    }

    /// A loud (or silent) 16 kHz mono PCM16 WAV of `seconds` length.
    fn meeting_wav(seconds: u64, loud: bool) -> Vec<u8> {
        let samples: Vec<i16> = (0..seconds * 16_000)
            .map(|i| {
                if loud {
                    (((i % 500) as i16) - 250) * 32
                } else {
                    0
                }
            })
            .collect();
        wav_16bit_pcm(&samples)
    }

    async fn write_temp_wav(bytes: &[u8], tag: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("essencia-chunk-test-{tag}.wav"));
        tokio::fs::write(&path, bytes)
            .await
            .expect("write fixture wav");
        path
    }

    #[tokio::test]
    async fn chunked_transcribe_splits_long_wav_into_overlapping_stitched_windows() {
        // 150 s at 16 kHz = 2 400 000 samples; 60 s windows with a 2 s
        // overlap step 58 s → three windows.
        let path = write_temp_wav(&meeting_wav(150, true), "multi").await;
        let (base, requests) = spawn_transcript_server(vec![
            r#"{"text": "alpha beta gamma delta"}"#.to_owned(),
            r#"{"text": "gamma delta epsilon"}"#.to_owned(),
            r#"{"text": "zeta eta"}"#.to_owned(),
        ])
        .await;
        let config = AiConfig {
            whisper_base_url: base,
            ..AiConfig::default()
        };
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        let transcript = transcribe_wav_chunked(
            &config,
            &path,
            None,
            &cancel,
            Some(&mut |done, total| seen.push((done, total))),
        )
        .await
        .expect("chunked transcription");
        let _ = tokio::fs::remove_file(&path).await;
        assert_eq!(
            *requests.lock().expect("count"),
            3,
            "one request per window"
        );
        assert_eq!(seen, vec![(1, 3), (2, 3), (3, 3)], "progress per window");
        // Window 2 starts at 58 s (≥ the 50 s stamp interval): it is
        // re-stamped, and the seam repeat "gamma delta" is stitched away.
        assert_eq!(
            transcript,
            "[00:00] alpha beta gamma delta\n[00:58] epsilon\n[01:56] zeta eta"
        );
    }

    #[tokio::test]
    async fn chunked_transcribe_skips_silent_windows_without_requests() {
        let path = write_temp_wav(&meeting_wav(100, false), "silent").await;
        let (base, requests) =
            spawn_transcript_server(vec![r#"{"text": "never reached"}"#.to_owned()]).await;
        let config = AiConfig {
            whisper_base_url: base,
            ..AiConfig::default()
        };
        let cancel = AtomicBool::new(false);
        let transcript = transcribe_wav_chunked(&config, &path, None, &cancel, None)
            .await
            .expect("silent recording transcribes to empty");
        let _ = tokio::fs::remove_file(&path).await;
        assert_eq!(
            *requests.lock().expect("count"),
            0,
            "silence is never decoded"
        );
        assert_eq!(transcript, "");
    }

    #[tokio::test]
    async fn chunked_transcribe_checks_cancel_before_every_window() {
        let path = write_temp_wav(&meeting_wav(150, true), "cancel").await;
        let (base, requests) =
            spawn_transcript_server(vec![r#"{"text": "never reached"}"#.to_owned()]).await;
        let config = AiConfig {
            whisper_base_url: base,
            ..AiConfig::default()
        };
        let cancel = AtomicBool::new(true);
        let err = transcribe_wav_chunked(&config, &path, None, &cancel, None)
            .await
            .expect_err("cancelled run must not transcribe");
        let _ = tokio::fs::remove_file(&path).await;
        assert!(matches!(err, AiError::Cancelled(_)));
        assert_eq!(*requests.lock().expect("count"), 0);
    }

    #[tokio::test]
    async fn short_wav_delegates_to_the_single_whole_file_pass() {
        let path = write_temp_wav(&meeting_wav(10, true), "short").await;
        let (base, requests) =
            spawn_transcript_server(vec![r#"{"text": "hello world"}"#.to_owned()]).await;
        let config = AiConfig {
            whisper_base_url: base,
            ..AiConfig::default()
        };
        let cancel = AtomicBool::new(false);
        let transcript = transcribe_wav_chunked(&config, &path, None, &cancel, None)
            .await
            .expect("single pass");
        let _ = tokio::fs::remove_file(&path).await;
        assert_eq!(*requests.lock().expect("count"), 1, "no window slicing");
        assert_eq!(transcript, "hello world");
    }

    #[test]
    fn chunked_helpers_mirror_the_pure_meeting_math() {
        assert_eq!(format_timestamp_ms(5_000), "[00:05]");
        assert_eq!(format_timestamp_ms(65_000), "[01:05]");
        assert_eq!(format_timestamp_ms(3_725_000), "[1:02:05]");
        assert_eq!(
            strip_overlap_prefix("alpha beta gamma delta", "gamma delta epsilon"),
            "epsilon"
        );
        assert_eq!(
            strip_overlap_prefix("one two", "totally different"),
            "totally different"
        );
        let blocks = vec![
            TranscriptBlock {
                start_ms: 0,
                text: "alpha beta gamma delta".to_owned(),
                after_silence: false,
            },
            TranscriptBlock {
                start_ms: 58_000,
                text: "gamma delta".to_owned(),
                after_silence: false,
            },
            TranscriptBlock {
                start_ms: 130_000,
                text: "epsilon".to_owned(),
                after_silence: true,
            },
        ];
        assert_eq!(
            format_chunked_transcript(&blocks),
            "[00:00] alpha beta gamma delta\n[02:10] epsilon"
        );
    }

    #[test]
    fn real_recording_seams_stitch_without_losing_new_words() {
        // Real 2 s overlap seam: the exact repeat is 9 words but whisper
        // re-words the tail ("this." vs "a pancake…") — the fuzzy skip-1
        // path drops the repeat and keeps every new word.
        assert_eq!(
            strip_overlap_prefix(
                "It might be good if we did something like this.",
                "It might be good if we did something like a pancake breakfast to encourage them to come."
            ),
            "a pancake breakfast to encourage them to come."
        );
        // Real seam with a divergent tail word ("him." vs "middle"): skip
        // 1 previous word, match the 7-word overlap, keep the new tail.
        assert_eq!(
            strip_overlap_prefix(
                "It's a lot to deal with for him.",
                "It's a lot to deal with for middle schooler."
            ),
            "middle schooler."
        );
    }

    #[test]
    fn fuzzy_stitch_matches_exact_four_words_on_five_word_block() {
        assert_eq!(
            strip_overlap_prefix("one two three four tail.", "one two three four five six."),
            "five six."
        );
    }

    #[test]
    fn wav_rate_is_read_for_window_slicing() {
        let (samples, rate) = wav_pcm_samples_with_rate(&wav_16bit_pcm(&[1, 2, 3])).expect("rate");
        assert_eq!(rate, 16_000);
        assert_eq!(samples.len(), 3);
        assert!(wav_pcm_samples_with_rate(b"nope").is_none());
    }

    #[test]
    fn parse_verbose_json_offsets_segments_and_falls_back_to_plain_json() {
        let verbose = r#"{
            "text": "Hello world. Next turn.",
            "segments": [
                {"start": 0.5, "end": 2.25, "text": " Hello world. "},
                {"start": 2.25, "end": 3.0, "text": "[BLANK_AUDIO]"},
                {"start": 3.1, "end": 5.4, "text": "Next turn."}
            ]
        }"#;
        let segs = parse_verbose_json_segments(verbose, 58_000, 60_000);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].start_ms, 58_500);
        assert_eq!(segs[0].end_ms, 60_250);
        assert_eq!(segs[0].text, "Hello world.");
        assert_eq!(segs[1].start_ms, 61_100);
        assert_eq!(segs[1].end_ms, 63_400);
        assert_eq!(segs[1].text, "Next turn.");

        let plain = r#"{"text": "Fallback sentence."}"#;
        let fb = parse_verbose_json_segments(plain, 10_000, 20_000);
        assert_eq!(fb.len(), 1);
        assert_eq!(fb[0].start_ms, 10_000);
        assert_eq!(fb[0].end_ms, 30_000);
        assert_eq!(fb[0].text, "Fallback sentence.");
    }

    #[test]
    fn dedupe_window_segments_strips_seam_words_and_preserves_timestamps() {
        use essencia_core::diarization::TimedTranscriptSegment;
        let segs = vec![
            TimedTranscriptSegment {
                start_ms: 58_000,
                end_ms: 59_500,
                text: "one two three".to_owned(),
            },
            TimedTranscriptSegment {
                start_ms: 59_500,
                end_ms: 62_000,
                text: "four five six".to_owned(),
            },
        ];
        let deduped = dedupe_window_segments("alpha one two three four", segs);
        assert_eq!(deduped.len(), 1);
        assert_eq!(deduped[0].start_ms, 59_500);
        assert_eq!(deduped[0].end_ms, 62_000);
        assert_eq!(deduped[0].text, "five six");
        assert_eq!(format_plain_timed_segments(&deduped), "[00:59] five six");
    }
}
