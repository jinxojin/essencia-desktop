//! Layer 5 — modular Quick Capture AI pipeline (ADR-0005).
//!
//! [`CaptureProcessor`] is the single interface shared by the local AI
//! stack ([`LocalAiProcessor`], delegating to `crate::integrations::ai`)
//! and the future Nothing Essential Space MCP upload adapter
//! ([`McpUploadSlot`]). When the local models are unreachable the pipeline
//! falls back to the deterministic chrono-based extraction here so
//! captures are never lost (`ai_status = "fallback"`).
//!
//! Strict isolation: no `iced`, no UI layer, no application layer.

use std::path::Path;

use chrono::NaiveDateTime;

pub use crate::integrations::ai::{AiConfig, AiHealthStatus};
use crate::integrations::ai::{ExtractedTaskCandidate, LlmExtraction, llm, whisper};
use crate::services::ServiceTaskStatus;
use crate::services::datetime::{
    format_local_iso, format_relative_label, is_overdue, now_local, parse_due_input,
};

/// AI pipeline status label when a local model extraction succeeded.
pub const AI_STATUS_COMPLETED: &str = "completed";
/// AI pipeline status label when the deterministic chrono fallback ran.
pub const AI_STATUS_FALLBACK: &str = "fallback";

const UNTITLED_LABEL: &str = "Quick capture";
const NO_DUE_LABEL: &str = "No due date";
/// Longest natural due phrase, in words (`"next friday 9 am"`).
const MAX_DUE_WORDS: usize = 4;

/// One capture ready for AI processing, produced by the capture hotkeys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CapturePipelineInput {
    /// Capture identifier the output will be written back to.
    pub capture_id: String,
    /// Typed quick-note text (may be empty for voice-only captures).
    pub text: String,
    /// Path of the captured screenshot PNG, if one was taken.
    pub image_path: Option<String>,
    /// Path of the recorded WAV audio, if a voice note was recorded.
    pub audio_path: Option<String>,
}

/// A task extracted by the pipeline, with structured due resolution
/// already applied via the shared datetime helpers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedTaskSpec {
    /// Task title.
    pub title: String,
    /// Relative due label (`Tomorrow 14:00`) or a raw hint / no-due label.
    pub due_label: String,
    /// Structured floating-local due timestamp, when resolvable.
    pub due_at: Option<String>,
    /// Upcoming/overdue status evaluated against the processing clock.
    pub status: ServiceTaskStatus,
}

/// Fully processed capture handed back to the store layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturePipelineOutput {
    /// Capture identifier this output belongs to.
    pub capture_id: String,
    /// Clean display title.
    pub title: String,
    /// Summary line.
    pub summary: String,
    /// Full body (user text plus transcript when present).
    pub body: String,
    /// Whisper transcript when audio was transcribed.
    pub transcript: Option<String>,
    /// Kept screenshot path; `None` when the image was discarded.
    pub image_asset: Option<String>,
    /// Pipeline status (`completed` or `fallback`).
    pub ai_status: String,
    /// `true` when the pipeline deleted an irrelevant screenshot.
    pub ai_discarded_image: bool,
    /// Structured task candidates with resolved due dates.
    pub extracted_tasks: Vec<ExtractedTaskSpec>,
}

/// Shared interface for every capture-intelligence backend: the local AI
/// stack today and a future MCP upload adapter tomorrow (ADR-0005 § 1).
/// Note: `async fn` in a trait makes this interface non-object-safe; use
/// enum dispatch through [`CapturePipeline`] instead of `dyn`.
pub trait CaptureProcessor {
    /// Process one capture and return its enriched output.
    fn process(
        &self,
        input: CapturePipelineInput,
    ) -> impl std::future::Future<Output = CapturePipelineOutput> + Send;
}

/// Default desktop processor: Whisper ASR + Gemma 4 E2B multimodal
/// extraction, with the deterministic chrono fallback offline.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalAiProcessor {
    /// Endpoint configuration for the local model servers.
    pub config: AiConfig,
}

impl CaptureProcessor for LocalAiProcessor {
    async fn process(&self, input: CapturePipelineInput) -> CapturePipelineOutput {
        let now = now_local();
        let transcript = match input.audio_path.as_deref() {
            Some(path) => whisper::transcribe_wav(&self.config, Path::new(path))
                .await
                .ok(),
            None => None,
        };
        let utterance = utterance_text(&input.text, transcript.as_deref());
        let image = input.image_path.as_deref().map(Path::new);
        match llm::extract_capture(&self.config, &utterance, image).await {
            Ok(extraction) => {
                from_extraction(&input, extraction, transcript, &utterance, now).await
            }
            Err(_) => fallback_output(&input, &utterance, transcript, now),
        }
    }
}

/// Documented extension point for the Nothing Essential Space MCP upload
/// adapter (ADR-0005 § 1): when a future MCP v1.1 exposes
/// `create_recording` / `create_note`, a new adapter in the integrations
/// layer implements [`CaptureProcessor`] and swaps in through
/// [`CapturePipeline::Mcp`] without touching the UI or app state. Until
/// then this slot honestly stays on the deterministic fallback path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpUploadSlot;

impl CaptureProcessor for McpUploadSlot {
    async fn process(&self, input: CapturePipelineInput) -> CapturePipelineOutput {
        fallback_process(&input, now_local())
    }
}

/// Enum-dispatched pipeline selector so callers stay object-safe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapturePipeline {
    /// Local Gemma 4 E2B + Whisper stack (default desktop capture path).
    Local(LocalAiProcessor),
    /// Reserved Nothing Essential Space MCP upload slot.
    Mcp(McpUploadSlot),
}

impl Default for CapturePipeline {
    fn default() -> Self {
        Self::Local(LocalAiProcessor::default())
    }
}

impl CaptureProcessor for CapturePipeline {
    async fn process(&self, input: CapturePipelineInput) -> CapturePipelineOutput {
        match self {
            Self::Local(processor) => processor.process(input).await,
            Self::Mcp(processor) => processor.process(input).await,
        }
    }
}

/// Deterministic chrono-based extraction used when no local model is
/// reachable: cleans a title from reminder phrasing, finds a natural due
/// phrase, and resolves it through the shared datetime parser.
pub fn fallback_process(input: &CapturePipelineInput, now: NaiveDateTime) -> CapturePipelineOutput {
    fallback_output(input, input.text.trim(), None, now)
}

fn fallback_output(
    input: &CapturePipelineInput,
    utterance: &str,
    transcript: Option<String>,
    now: NaiveDateTime,
) -> CapturePipelineOutput {
    let due = find_due_phrase(utterance, now);
    let title = match due {
        Some((_, cut)) => title_from_words(utterance, cut),
        None => fallback_title(utterance),
    };
    let extracted_tasks = due
        .map(|(due_at, _)| {
            let due_stamp = format_local_iso(due_at);
            ExtractedTaskSpec {
                title: title.clone(),
                due_label: format_relative_label(due_at, now),
                due_at: Some(due_stamp.clone()),
                status: if is_overdue(&due_stamp, now) {
                    ServiceTaskStatus::Overdue
                } else {
                    ServiceTaskStatus::Upcoming
                },
            }
        })
        .into_iter()
        .collect();
    CapturePipelineOutput {
        capture_id: input.capture_id.clone(),
        title: title.clone(),
        summary: title,
        body: compose_body(&input.text, transcript.as_deref()),
        transcript,
        // Fallback keeps every raw asset (ADR-0005 § 1 offline capture).
        image_asset: input.image_path.clone(),
        ai_status: AI_STATUS_FALLBACK.to_owned(),
        ai_discarded_image: false,
        extracted_tasks,
    }
}

/// Apply the `keep_image` gate: delete the screenshot from disk when the
/// model judged it irrelevant (a missing file is not an error), and report
/// the resulting asset reference plus the discarded flag.
pub async fn discard_unneeded_image(
    image_path: Option<&str>,
    keep_image: bool,
) -> (Option<String>, bool) {
    let Some(path) = image_path else {
        return (None, false);
    };
    if keep_image {
        return (Some(path.to_owned()), false);
    }
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => tracing::debug!(%err, path, "ai: screenshot removal failed"),
    }
    (None, true)
}

/// Resolve model-extracted task candidates into structured specs using
/// the shared natural due-date parser against an explicit clock.
pub fn tasks_from_candidates(
    candidates: &[ExtractedTaskCandidate],
    now: NaiveDateTime,
) -> Vec<ExtractedTaskSpec> {
    candidates
        .iter()
        .filter_map(|candidate| {
            let title = candidate.title.trim();
            if title.is_empty() {
                return None;
            }
            let hint = candidate
                .due_text
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty());
            let Some(hint) = hint else {
                return Some(ExtractedTaskSpec {
                    title: title.to_owned(),
                    due_label: NO_DUE_LABEL.to_owned(),
                    due_at: None,
                    status: ServiceTaskStatus::Upcoming,
                });
            };
            match parse_due_input(hint, now) {
                Some(due) => {
                    let due_at = format_local_iso(due);
                    Some(ExtractedTaskSpec {
                        title: title.to_owned(),
                        due_label: format_relative_label(due, now),
                        due_at: Some(due_at.clone()),
                        status: if is_overdue(&due_at, now) {
                            ServiceTaskStatus::Overdue
                        } else {
                            ServiceTaskStatus::Upcoming
                        },
                    })
                }
                None => Some(ExtractedTaskSpec {
                    title: title.to_owned(),
                    due_label: hint.to_owned(),
                    due_at: None,
                    status: ServiceTaskStatus::Upcoming,
                }),
            }
        })
        .collect()
}

async fn from_extraction(
    input: &CapturePipelineInput,
    extraction: LlmExtraction,
    transcript: Option<String>,
    utterance: &str,
    now: NaiveDateTime,
) -> CapturePipelineOutput {
    let (image_asset, discarded) =
        discard_unneeded_image(input.image_path.as_deref(), extraction.keep_image).await;
    let title = if extraction.title.trim().is_empty() {
        fallback_title(utterance)
    } else {
        extraction.title.trim().to_owned()
    };
    let summary = if extraction.summary.trim().is_empty() {
        title.clone()
    } else {
        extraction.summary.trim().to_owned()
    };
    CapturePipelineOutput {
        capture_id: input.capture_id.clone(),
        title,
        summary,
        body: compose_body(&input.text, transcript.as_deref()),
        transcript,
        image_asset,
        ai_status: AI_STATUS_COMPLETED.to_owned(),
        ai_discarded_image: discarded,
        extracted_tasks: tasks_from_candidates(&extraction.extracted_tasks, now),
    }
}

/// The utterance the model sees: the typed note, or the transcript when
/// the capture was voice-only.
fn utterance_text(text: &str, transcript: Option<&str>) -> String {
    let text = text.trim();
    if !text.is_empty() {
        return text.to_owned();
    }
    transcript
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .unwrap_or("")
        .to_owned()
}

/// Stored capture body: the typed note with the transcript appended when
/// both exist.
fn compose_body(text: &str, transcript: Option<&str>) -> String {
    let text = text.trim();
    match transcript.map(str::trim).filter(|line| !line.is_empty()) {
        Some(voice) if text.is_empty() => voice.to_owned(),
        Some(voice) => format!("{text}\n\nTranscript: {voice}"),
        None => text.to_owned(),
    }
}

/// Scan for the longest natural due phrase (`≤ 4 words`) that
/// `parse_due_input` accepts; returns the resolved instant and the word
/// index where the phrase starts so the title can drop it.
fn find_due_phrase(text: &str, now: NaiveDateTime) -> Option<(NaiveDateTime, usize)> {
    let words: Vec<&str> = text.split_whitespace().collect();
    for (start, _head) in words.iter().enumerate() {
        for size in (1..=MAX_DUE_WORDS).rev() {
            let Some(slice) = words.get(start..start + size) else {
                continue;
            };
            if slice.is_empty() {
                continue;
            }
            if let Some(due) = parse_due_input(&slice.join(" "), now) {
                return Some((due, start));
            }
        }
    }
    None
}

fn title_from_words(text: &str, cut_words: usize) -> String {
    let head: Vec<&str> = text.split_whitespace().take(cut_words).collect();
    fallback_title(&head.join(" "))
}

fn fallback_title(text: &str) -> String {
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim();
    let lowered = line.to_lowercase();
    let mut rest = lowered.as_str();
    for prefix in [
        "remind me to ",
        "remember to ",
        "note to self: ",
        "add a task: ",
        "add task: ",
        "todo: ",
        "task: ",
        "note: ",
    ] {
        if rest.starts_with(prefix) {
            rest = &rest[prefix.len()..];
            break;
        }
    }
    let trimmed = rest.trim();
    if trimmed.is_empty() {
        return UNTITLED_LABEL.to_owned();
    }
    let mut chars = trimmed.chars();
    let first = chars.next().map(|c| c.to_ascii_uppercase()).unwrap_or('Q');
    let title: String = first.to_string() + chars.as_str();
    truncate_label(&title, 80)
}

fn truncate_label(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_owned();
    }
    let cut: String = value.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{cut}…")
}

/// Probe both local AI endpoints and return the combined reachability
/// report (`llm` = OpenAI-compatible `/models`, whisper = `/health` fallback
/// `/models`). Never raises: an unreachable endpoint reports `false`.
pub async fn check_ai_health(config: &AiConfig) -> AiHealthStatus {
    let (llm_ok, llm_detail) = llm::check_llm_health(config).await;
    let (whisper_ok, whisper_detail) = whisper::check_whisper_health(config).await;
    AiHealthStatus {
        llm_ok,
        llm_detail,
        whisper_ok,
        whisper_detail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDate, NaiveTime};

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
        let png = dir.join(format!("open-essential-ai-keep-{tag}.png"));
        let _ = tokio::fs::remove_file(&png).await;
        tokio::fs::write(&png, b"\x89PNG fake")
            .await
            .expect("fixture png");
        let (asset, discarded) = discard_unneeded_image(png.to_str(), false).await;
        assert_eq!(asset, None);
        assert!(discarded);
        assert!(!png.exists(), "irrelevant screenshot must be deleted");

        let kept = dir.join(format!("open-essential-ai-kept-{tag}.png"));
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
        let (asset, discarded) =
            discard_unneeded_image(Some("/nonexistent/capture.png"), false).await;
        assert_eq!(asset, None);
        assert!(discarded);
    }

    #[tokio::test]
    async fn unreachable_local_ai_falls_back_and_keeps_the_screenshot() {
        let dir = std::env::temp_dir();
        let tag = std::process::id();
        let png = dir.join(format!("open-essential-ai-offline-{tag}.png"));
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
    async fn mcp_upload_slot_placeholder_falls_back() {
        let input = CapturePipelineInput {
            capture_id: "cap-slot".to_owned(),
            text: "todo: file the receipt friday".to_owned(),
            image_path: None,
            audio_path: None,
        };
        let pipeline = CapturePipeline::Mcp(McpUploadSlot);
        let output = pipeline.process(input).await;
        assert_eq!(output.ai_status, AI_STATUS_FALLBACK);
        assert_eq!(output.title, "File the receipt");
        assert_eq!(output.extracted_tasks.len(), 1);
    }
}
