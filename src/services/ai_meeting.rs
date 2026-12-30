//! Meeting Mode Phase 1 (mobile ADR-0111 parity) + Tape Mode slice 1: pure
//! Map-Reduce helpers over a long transcript, the tape classifier helpers,
//! timestamp formatting, marker-emphasis signals, and the deterministic
//! fallback assembly.
//!
//! A meeting recording is far longer than one prompt's context window, so
//! the transcript is split into chunks, each chunk is condensed by the Map
//! stage ([`crate::integrations::ai::llm::tape_map_prompt`]), and the notes
//! are merged by the Reduce stage ([`crate::integrations::ai::llm::tape_reduce_prompt`]).
//! Everything here is pure: no backend calls, no disk. The orchestration
//! lives in [`crate::services::ai`] (`LocalAiProcessor::process`).
//!
//! Hard invariants (ADR-0111 §3, Tape Mode slice 1):
//! - the user's `[MM:SS]` body markers are never overwritten by the
//!   transcript — the transcript travels in its own field,
//! - the canonical `tape` tag always survives tag normalization (the legacy
//!   `meeting` spelling is read-compat only, never forced onto new runs),
//! - marker emphasis travels as the per-chunk "Marked moments:" header —
//!   never into the multi-chunk Reduce input, never prepended to Highlights,
//! - a failed or cancelled run keeps the *full* transcript plus markers
//!   rather than dropping either.
//!
//! Strict isolation: no `iced`, no UI layer, no application layer.

use std::collections::HashSet;

use serde::Deserialize;

pub use crate::integrations::ai::llm::TapeKind;
use crate::integrations::ai::{AiError, ExtractedTaskCandidate};
use crate::services::ai::{is_capture_meta_task, normalize_capture_tags};

/// Above this transcript length a capture is processed with Map-Reduce
/// instead of one Stage 2 pass: a single prompt cannot hold a meeting.
pub const MEETING_SINGLE_PASS_CHARS: usize = 2400;
/// Characters of overlap carried between transcript chunks so a sentence
/// cut at a chunk edge is still summarized with its context.
pub const MEETING_CHUNK_OVERLAP_CHARS: usize = 300;
/// Default local engine context window (tokens) when the config does not
/// state one: `llama.cpp`'s usual default. 8192 → 9000-char Map budget.
pub const DEFAULT_CTX_SIZE: u32 = 8192;
/// Canonical tag that marks a Tape/Meeting Mode capture (Tape Mode slice 1).
/// Always present after Reduce — the only tag normalization exception in
/// the crate, written at index 0 by [`tape_tags`].
pub const TAPE_TAG: &str = "tape";
/// Legacy spelling of the Tape Mode invariant tag (Phase 1 shipped
/// `meeting`). Kept exported for read-compat helpers and tests: new
/// captures always carry [`TAPE_TAG`]; [`is_tape_tag`] matches both.
pub const MEETING_TAG: &str = "meeting";
/// Total character budget for the classifier excerpt (trimmed, marker-
/// agnostic); above it the excerpt is head + ellipsis + midpoint tail.
const CLASSIFIER_EXCERPT_CHARS: usize = 1800;
/// Head size of an over-budget classifier excerpt.
const CLASSIFIER_HEAD_CHARS: usize = 1200;
/// Midpoint tail size of an over-budget classifier excerpt.
const CLASSIFIER_TAIL_CHARS: usize = 600;
/// A user marker matches a chunk when the chunk's first stamp starts at
/// most this far after the marker moment (±15 s covers stamp rounding and
/// marker placement just inside a chunk edge).
pub const MARKER_CHUNK_TOLERANCE_MS: u64 = 15_000;
/// Longest owner/action overlap considered when stitching two chunks.
const STITCH_MAX_WORDS: usize = 14;
/// Shortest owner/action overlap accepted when stitching two chunks — a
/// single shared word is usually coincidence, not a repeated phrase.
const STITCH_MIN_WORDS: usize = 2;
/// Shortest overlap accepted once the previous tail is skipped (1-2 words)
/// to line up: the skip loosens the match, so it demands more words.
const STITCH_MIN_WORDS_FUZZY: usize = 4;

/// True when `tag` identifies a Tape/Meeting Mode capture: a
/// case-insensitive match on the canonical `tape` or the legacy `meeting`
/// spelling (Tape Mode slice 1 read-compat).
pub fn is_tape_tag(tag: &str) -> bool {
    tag.eq_ignore_ascii_case(TAPE_TAG) || tag.eq_ignore_ascii_case(MEETING_TAG)
}

/// Parses one classifier `kind` value: case-insensitive match on the four
/// known labels, [`TapeKind::General`] for anything else (fail-open).
pub fn parse_tape_kind(raw: &str) -> TapeKind {
    match raw.trim().to_lowercase().as_str() {
        "meeting" => TapeKind::Meeting,
        "lecture" => TapeKind::Lecture,
        "interview" => TapeKind::Interview,
        _ => TapeKind::General,
    }
}

fn strip_markdown_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(after_open) = trimmed.strip_prefix("```") {
        let body = after_open
            .find('\n')
            .map(|idx| &after_open[idx + 1..])
            .unwrap_or(after_open);
        body.trim_end().strip_suffix("```").unwrap_or(body).trim()
    } else {
        trimmed
    }
}

/// Parses one raw classifier reply into a [`TapeKind`]: accepts strict
/// `{"kind": "..."}` JSON first, then falls back to bare-word replies
/// (`"interview"`, ``"`lecture`"``, `"kind: general"`). Returns `None` for
/// anything else.
pub fn parse_tape_kind_reply(raw: &str) -> Option<TapeKind> {
    if let Some(kind_str) = crate::integrations::ai::llm::extract_json_object(raw)
        .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
        .and_then(|val| val.get("kind")?.as_str().map(str::to_owned))
    {
        return Some(parse_tape_kind(&kind_str));
    }
    const PUNCT: &[char] = &['"', '\'', '`', '.', ',', ':', ';'];
    let stripped = strip_markdown_fence(raw).trim().trim_matches(PUNCT).trim();
    let lower = stripped.to_lowercase();
    let candidate = if let Some(rest) = lower.strip_prefix("kind") {
        let after_ws = rest.trim_start();
        if let Some(val) = after_ws
            .strip_prefix(':')
            .or_else(|| after_ws.strip_prefix('='))
        {
            val.trim().trim_matches(PUNCT).trim()
        } else {
            lower.as_str()
        }
    } else {
        lower.as_str()
    };
    match candidate {
        "meeting" => Some(TapeKind::Meeting),
        "lecture" => Some(TapeKind::Lecture),
        "interview" => Some(TapeKind::Interview),
        "general" => Some(TapeKind::General),
        _ => None,
    }
}

/// `[MM:SS]` for a meeting under an hour, `[H:MM:SS]` past it — the same
/// shape as the recorder's duration label, so body markers and transcript
/// stamps read identically (mirror of the whisper window formatter).
pub fn format_timestamp_ms(duration_ms: u64) -> String {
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

/// Strips the seam words whisper repeats between two adjacent texts: the
/// 2 s audio overlap makes the tail of `previous` reappear at the front of
/// `next`. Exact seam first — the last [`STITCH_MAX_WORDS`] words of
/// `previous` must equal the first words of `next` verbatim (case- and
/// punctuation-insensitive). When that misses, whisper re-words 1-2 words
/// around the overlap: skip that many trailing words of `previous` and
/// demand a longer run of at least [`STITCH_MIN_WORDS_FUZZY`] fully-keyed
/// words. Drops `next_words[..count]`; returns the remaining tail of `next`
/// (empty when `next` is all seam repeat).
pub fn strip_overlap_prefix(previous: &str, next: &str) -> String {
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

/// Joins two chunks whose 2 s audio overlap made whisper repeat a phrase
/// at the seam, via [`strip_overlap_prefix`].
pub fn stitch_chunk_overlap(previous: &str, next: &str) -> String {
    let stripped = strip_overlap_prefix(previous, next);
    let previous = previous.trim();
    if previous.is_empty() {
        return stripped;
    }
    if stripped.is_empty() {
        return previous.to_owned();
    }
    let mut joined = String::from(previous);
    joined.push(' ');
    joined.push_str(&stripped);
    joined.trim().to_owned()
}

/// Character budget for one Map chunk given the engine's context window.
/// 4500 characters at 4096 tokens, scaling linearly above that and capped
/// at 12000 so a huge context never turns one Map call into a stall.
pub fn map_chunk_char_budget(n_ctx: u32) -> usize {
    const BASE_TOKENS: u32 = 4096;
    const BASE_CHARS: usize = 4500;
    const MAX_CHARS: usize = 12_000;
    if n_ctx <= BASE_TOKENS {
        return BASE_CHARS;
    }
    let scaled = BASE_CHARS.saturating_mul(usize::try_from(n_ctx).unwrap_or(usize::MAX))
        / usize::try_from(BASE_TOKENS).unwrap_or(usize::MAX);
    scaled.min(MAX_CHARS)
}

/// Splits a transcript into chunks of at most `budget` characters, breaking
/// at the finest boundary that fits: paragraph, then line, then sentence,
/// then word, then character. Consecutive chunks carry
/// [`MEETING_CHUNK_OVERLAP_CHARS`] characters of tail so the Map stage sees
/// the sentence it continues.
pub fn split_transcript_chunks(text: &str, budget: usize) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    if budget == 0 {
        return vec![text.to_owned()];
    }
    // The carried tail is capped to the budget so a chunk — carry included
    // — never exceeds it.
    let carry_chars = MEETING_CHUNK_OVERLAP_CHARS.min(budget);
    let mut chunks: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0usize;
    for line in split_paragraphs(text) {
        for piece in split_pieces(line) {
            // A piece longer than the budget is cut on word, then character,
            // boundaries so no chunk ever exceeds it.
            for part in split_oversized(&piece, budget) {
                let part_chars = part.chars().count();
                // Flush until the part fits, seeding each new chunk with the
                // previous tail so the Map stage keeps the seam in context.
                // A part that still cannot fit after the carry starts a chunk
                // alone — the budget is never exceeded.
                loop {
                    if current_chars == 0 || current_chars + part_chars <= budget {
                        break;
                    }
                    let carry: String = current
                        .chars()
                        .rev()
                        .take(carry_chars)
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    chunks.push(std::mem::take(&mut current));
                    current = carry;
                    current_chars = current.chars().count();
                    if current_chars + part_chars > budget {
                        current.clear();
                        current_chars = 0;
                    }
                }
                if current_chars > 0 && !current.ends_with(' ') {
                    current.push(' ');
                    current_chars += 1;
                }
                current.push_str(&part);
                current_chars += part_chars;
            }
        }
    }
    if !current.trim().is_empty() {
        chunks.push(current.trim().to_owned());
    }
    chunks
}

/// Line split: a transcript line is one paragraph unit here (whitespace is
/// normalized away downstream), so blank lines simply drop out.
fn split_paragraphs(text: &str) -> Vec<&str> {
    text.split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect()
}

/// Splits one line into sentence-sized pieces (`.`, `!`, `?` plus any
/// trailing closing punctuation). A line with no sentence punctuation is
/// returned whole and split further downstream.
fn split_pieces(line: &str) -> Vec<String> {
    let mut pieces: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        current.push(ch);
        if matches!(ch, '.' | '!' | '?') {
            // Consume a trailing run of closing punctuation.
            while let Some(&next) = chars.peek() {
                if matches!(next, '.' | '!' | '?' | '"' | ')' | '\'') {
                    current.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            pieces.push(current.trim().to_owned());
            current.clear();
        }
    }
    if !current.trim().is_empty() {
        pieces.push(current.trim().to_owned());
    }
    if pieces.is_empty() {
        pieces.push(line.to_owned());
    }
    pieces
}

/// Cuts one oversized piece down to `budget`: first on word boundaries,
/// then — for a word longer than the budget — on character boundaries.
fn split_oversized(piece: &str, budget: usize) -> Vec<String> {
    if piece.len() <= budget {
        return vec![piece.to_owned()];
    }
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in piece.split_whitespace() {
        if word.len() > budget {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            let mut start = 0usize;
            while start < word.len() {
                let mut end = (start + budget).min(word.len());
                while end > start && !word.is_char_boundary(end) {
                    end -= 1;
                }
                parts.push(word[start..end].to_owned());
                start = end;
            }
            continue;
        }
        if !current.is_empty() && current.len() + 1 + word.len() > budget {
            parts.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    if !current.is_empty() {
        parts.push(current);
    }
    if parts.is_empty() {
        parts.push(piece.to_owned());
    }
    parts
}

/// Deserializes a JSON string, `null` (→ empty), or an array of strings
/// (joined with `" "`) into a `String`: grammar-less engines wrap prose in
/// arrays more often than the schema promises.
fn deserialize_null_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    match value {
        serde_json::Value::Null => Ok(String::new()),
        serde_json::Value::String(text) => Ok(text),
        serde_json::Value::Array(items) => Ok(items
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>()
            .join(" ")),
        other => Err(serde::de::Error::custom(format!(
            "expected a string, null, or array of strings, got {other}"
        ))),
    }
}

/// Deserializes a JSON array of strings, `null` (→ empty), or a bare string
/// into `Vec<String>` tolerantly: bare strings become one element, `null`
/// items drop, and object items contribute their first present text field
/// (`text`/`point`/`item`/`summary`/`title`). Empty/whitespace entries and
/// the literal `none`/`n/a` placeholders drop (case-insensitive).
fn deserialize_null_string_vec<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    match value {
        serde_json::Value::Null => Ok(Vec::new()),
        serde_json::Value::String(text) => Ok(filter_text_items(vec![text])),
        serde_json::Value::Array(items) => {
            let mut out = Vec::new();
            for item in items {
                match item {
                    serde_json::Value::String(text) => {
                        out.extend(filter_text_items(vec![text.to_owned()]));
                    }
                    serde_json::Value::Null => {}
                    other => {
                        if let Some(text) = ["text", "point", "item", "summary", "title"]
                            .iter()
                            .find_map(|key| other.get(*key).and_then(|value| value.as_str()))
                        {
                            out.extend(filter_text_items(vec![text.to_owned()]));
                        }
                    }
                }
            }
            Ok(out)
        }
        other => Err(serde::de::Error::custom(format!(
            "expected an array of strings, null, or a bare string, got {other}"
        ))),
    }
}

/// Trims entries and drops empty/whitespace plus the `none`/`n/a`
/// placeholders grammar-less engines emit for "no value".
fn filter_text_items(items: Vec<String>) -> Vec<String> {
    items
        .into_iter()
        .map(|item| item.trim().to_owned())
        .filter(|item| !item.is_empty())
        .filter(|item| !item.eq_ignore_ascii_case("none") && !item.eq_ignore_ascii_case("n/a"))
        .collect()
}

/// Deserializes Tape Map/Reduce tasks tolerantly for grammar-less engines
/// (LiteRT-LM / Gemma / Custom Endpoints): accepts `null` → empty, bare
/// strings, or objects with extra unknown keys (`owner`, `assignee`,
/// `priority`, …). When an `owner` string is present and not already
/// prefixed onto `title`, formats `"{owner}: {title}"`.
fn deserialize_tape_tasks<'de, D>(deserializer: D) -> Result<Vec<ExtractedTaskCandidate>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw: Option<Vec<serde_json::Value>> = Option::deserialize(deserializer)?;
    let Some(items) = raw else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in items {
        match item {
            serde_json::Value::String(text) => {
                let title = text.trim();
                if !title.is_empty() {
                    out.push(ExtractedTaskCandidate {
                        title: title.to_owned(),
                        due_text: None,
                    });
                }
            }
            serde_json::Value::Object(map) => {
                let raw_title = ["title", "task", "action"]
                    .iter()
                    .find_map(|key| map.get(*key).and_then(|value| value.as_str()))
                    .map(str::trim)
                    .unwrap_or("");
                if raw_title.is_empty() {
                    continue;
                }
                let owner = map
                    .get("owner")
                    .and_then(|value| value.as_str())
                    .map(str::trim)
                    .filter(|owner| !owner.is_empty());
                let title = match owner {
                    Some(owner) => {
                        let prefix = format!("{owner}:");
                        if raw_title
                            .get(..prefix.len())
                            .is_some_and(|head| head.eq_ignore_ascii_case(&prefix))
                        {
                            raw_title.to_owned()
                        } else {
                            format!("{owner}: {raw_title}")
                        }
                    }
                    None => raw_title.to_owned(),
                };
                let due_text = ["due_text", "due"]
                    .iter()
                    .find_map(|key| map.get(*key).and_then(|value| value.as_str()))
                    .map(str::trim)
                    .filter(|due| !due.is_empty())
                    .map(str::to_owned);
                out.push(ExtractedTaskCandidate { title, due_text });
            }
            _ => {}
        }
    }
    Ok(out)
}

/// One Map stage result: the condensed notes for a single chunk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct MeetingMapNotes {
    /// What this chunk covered.
    #[serde(deserialize_with = "deserialize_null_string")]
    pub summary: String,
    /// Unified key points for this chunk (concrete choices in a meeting,
    /// key concepts in a lecture, …). `decisions` is accepted as a legacy
    /// alias so pre-slice replies still parse.
    #[serde(alias = "decisions", deserialize_with = "deserialize_null_string_vec")]
    pub key_points: Vec<String>,
    /// Unresolved questions, blockers, and follow-ups.
    #[serde(deserialize_with = "deserialize_null_string_vec")]
    pub open_items: Vec<String>,
    /// Explicit personal actions named in this chunk.
    #[serde(deserialize_with = "deserialize_tape_tasks")]
    pub tasks: Vec<ExtractedTaskCandidate>,
}

/// Reduce stage result: the merged meeting record.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct MeetingReduceNotes {
    /// Short name for the meeting.
    #[serde(deserialize_with = "deserialize_null_string")]
    pub title: String,
    /// Whole-meeting overview prose.
    #[serde(deserialize_with = "deserialize_null_string")]
    pub overview: String,
    /// Deduplicated unified key points. `key_decisions` is accepted as a
    /// legacy alias so pre-slice replies still parse.
    #[serde(
        alias = "key_decisions",
        deserialize_with = "deserialize_null_string_vec"
    )]
    pub key_points: Vec<String>,
    /// Notable quotes, numbers, and outcomes.
    #[serde(deserialize_with = "deserialize_null_string_vec")]
    pub highlights: Vec<String>,
    /// Unresolved questions, blockers, and follow-ups.
    #[serde(deserialize_with = "deserialize_null_string_vec")]
    pub open_items: Vec<String>,
    /// Model topical tags (the `tape` tag is added by assembly).
    #[serde(deserialize_with = "deserialize_null_string_vec")]
    pub tags: Vec<String>,
    /// Deduplicated personal actions.
    #[serde(deserialize_with = "deserialize_tape_tasks")]
    pub tasks: Vec<ExtractedTaskCandidate>,
}

/// Normalized tags with the canonical `tape` tag guaranteed present at
/// index 0 (Tape Mode slice 1): the model's tags are normalized first, the
/// legacy `meeting` spelling is dropped as a duplicate of the invariant,
/// and [`TAPE_TAG`] leads. The list keeps the normalization cap (4) by
/// trimming the *last* topical tag, never the invariant one. The legacy
/// spelling is never forced onto lectures or interviews — only the
/// canonical tag is inserted.
pub fn tape_tags(model_tags: &[String]) -> Vec<String> {
    let mut tags = normalize_capture_tags(model_tags);
    tags.retain(|tag| {
        !tag.eq_ignore_ascii_case(MEETING_TAG) && !tag.eq_ignore_ascii_case("meetings")
    });
    match tags
        .iter()
        .position(|tag| tag.eq_ignore_ascii_case(TAPE_TAG))
    {
        Some(0) => {}
        Some(index) => {
            let canonical = tags.remove(index);
            tags.insert(0, canonical);
        }
        None => tags.insert(0, TAPE_TAG.to_owned()),
    }
    // `normalize_capture_tags` caps at 4; keep that cap by trimming the
    // tail so the invariant tag always survives.
    tags.truncate(4);
    tags
}

/// Backward-compat alias for [`tape_tags`] (Phase 1 name): the canonical
/// `tape` tag leads the list either way.
pub fn meeting_tags(model_tags: &[String]) -> Vec<String> {
    tape_tags(model_tags)
}

/// Hard cap on Tape Mode extracted tasks after sanitization and dedup.
pub const MAX_TAPE_TASKS: usize = 8;
/// Per-section bullet caps inside [`assemble_meeting_summary`].
const MAX_SUMMARY_KEY_POINTS: usize = 8;
const MAX_SUMMARY_OPEN_ITEMS: usize = 5;
const MAX_SUMMARY_HIGHLIGHTS: usize = 5;
/// Common English stopwords ignored during near-duplicate bullet overlap.
const CONTENT_TOKEN_STOPWORDS: &[&str] = &[
    "the", "a", "an", "to", "of", "in", "on", "for", "is", "are", "was", "were", "be", "and", "or",
    "that", "this", "with", "from", "by", "as", "at", "it", "its", "will", "should", "can",
    "could", "would", "has", "have", "had",
];
/// Field labels that small models sometimes leak into `overview`.
const LEAKED_OVERVIEW_LABELS: &[&str] = &[
    "key points:",
    "highlights:",
    "open items:",
    "tags:",
    "tasks:",
    "key_points:",
    "open_items:",
];

/// Cuts `overview` at the earliest leaked field label preceded by
/// whitespace or sentence punctuation (Guard B).
fn strip_leaked_overview_labels(text: &str) -> &str {
    let mut prev: Option<char> = None;
    for (idx, ch) in text.char_indices() {
        if idx > 0
            && let Some(p) = prev
            && (p.is_whitespace() || matches!(p, '.' | '!' | '?' | ';'))
        {
            let rest = &text[idx..];
            if LEAKED_OVERVIEW_LABELS.iter().any(|label| {
                rest.len() >= label.len()
                    && rest.is_char_boundary(label.len())
                    && rest[..label.len()].eq_ignore_ascii_case(label)
            }) {
                return text[..idx].trim();
            }
        }
        prev = Some(ch);
    }
    text.trim()
}

/// Removes any case-insensitive `"marked moments:"` phrase safely without
/// byte-offset slicing on lowercased UTF-8 strings (Guard A).
fn strip_marked_moments_phrase(text: &str) -> String {
    const NEEDLE: &str = "marked moments:";
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        if rest.len() >= NEEDLE.len()
            && rest.is_char_boundary(NEEDLE.len())
            && rest[..NEEDLE.len()].eq_ignore_ascii_case(NEEDLE)
        {
            out.push(' ');
            i += NEEDLE.len();
        } else if let Some(ch) = rest.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

/// Scrubs inline `[MM:SS]` / `[H:MM:SS]` stamps, collapses whitespace, and
/// trims empty wrappers or dangling punctuation left behind (Guard A).
fn clean_summary_text(text: &str) -> String {
    let mut s = strip_inline_timestamps(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    loop {
        let next = s
            .replace("( )", "")
            .replace("()", "")
            .replace("[ ]", "")
            .replace("[]", "")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if next == s {
            break;
        }
        s = next;
    }
    loop {
        let next = s
            .replace(" .", ".")
            .replace(" ,", ",")
            .replace(" ;", ";")
            .replace(" :", ":")
            .replace(" !", "!")
            .replace(" ?", "?")
            .replace(" )", ")")
            .replace("( ", "(");
        if next == s {
            break;
        }
        s = next;
    }
    let trimmed = s
        .trim_start_matches(|c: char| {
            c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-' | '–' | '—' | '/' | '|')
        })
        .trim_end_matches(|c: char| {
            c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-' | '–' | '—' | '/' | '|')
        });
    let trimmed = trimmed.strip_prefix(". ").unwrap_or(trimmed).trim();
    if !trimmed.chars().any(|c| c.is_alphanumeric()) {
        return String::new();
    }
    trimmed.to_owned()
}

/// Normalized exact-dedup key: lowercased alphanumeric words joined by single space.
fn normalize_for_dedup(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Lowercased alphanumeric content tokens (`len >= 2`, stopwords removed)
/// for soft near-duplicate suppression across summary sections (Guard B).
fn content_tokens(text: &str) -> HashSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|tok| tok.chars().count() >= 2 && !CONTENT_TOKEN_STOPWORDS.contains(tok))
        .map(str::to_owned)
        .collect()
}

/// Deterministic summary body: Overview, then the kind-specific key
/// points section, then Open items, then Highlights. Empty sections are
/// omitted so a short recording never renders empty headers. Applies
/// Guards A (marker/`Marked moments:` scrub) and B (exact + >=80%
/// content-token near-duplicate suppression, section caps 8/5/5, leaked
/// overview label trim). The heading follows the classifier verdict (Tape
/// Mode slice 1); raw `[MM:SS]` markers never appear here.
/// True when a bullet is empty-state filler emitted by a model instead of
/// returning `[]` (e.g. `"No open items identified."`).
fn is_placeholder_bullet(text: &str) -> bool {
    let norm = text
        .trim()
        .to_lowercase()
        .trim_end_matches(['.', '!', ';', ':'])
        .trim()
        .to_owned();
    if norm.is_empty() {
        return true;
    }
    const EXACT: &[&str] = &[
        "none",
        "n/a",
        "na",
        "nil",
        "nothing",
        "none stated",
        "none identified",
        "none mentioned",
        "none explicitly stated",
        "none raised",
        "no open items",
        "no unresolved questions",
        "no highlights",
        "no key points",
        "no decisions",
    ];
    if EXACT.contains(&norm.as_str()) {
        return true;
    }
    const PREFIXES: &[&str] = &[
        "no open items",
        "no specific open items",
        "no other unresolved",
        "no unresolved ",
        "no explicit open items",
        "no further open items",
        "no additional open items",
        "none explicitly stated",
        "none identified",
        "none mentioned",
        "nothing unresolved",
    ];
    PREFIXES.iter().any(|prefix| norm.starts_with(prefix))
}

/// Capitalize the leading character when a title is entirely lowercase,
/// preserving mixed-case technical names like `iOS` or `gRPC`.
pub fn normalize_tape_title(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.chars().any(char::is_uppercase) {
        return trimmed.to_owned();
    }
    let mut chars = trimmed.chars();
    match chars.next() {
        Some(first) => {
            let mut out = String::with_capacity(trimmed.len());
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
            out
        }
        None => String::new(),
    }
}

pub fn assemble_meeting_summary(
    kind: TapeKind,
    overview: &str,
    key_points: &[String],
    open_items: &[String],
    highlights: &[String],
) -> String {
    let key_heading = match kind {
        TapeKind::Meeting => "Key decisions",
        TapeKind::Lecture => "Key concepts",
        TapeKind::Interview => "Key answers",
        TapeKind::General => "Key points",
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut kept_token_sets: Vec<HashSet<String>> = Vec::new();
    let mut sections: Vec<(&str, Vec<String>)> = Vec::new();
    for (heading, items, cap) in [
        (key_heading, key_points, MAX_SUMMARY_KEY_POINTS),
        ("Open items", open_items, MAX_SUMMARY_OPEN_ITEMS),
        ("Highlights", highlights, MAX_SUMMARY_HIGHLIGHTS),
    ] {
        let mut kept: Vec<String> = Vec::new();
        for item in items {
            let trimmed = item.trim();
            if trimmed.is_empty() || trimmed.to_lowercase().contains("marked moments:") {
                continue;
            }
            let cleaned = clean_summary_text(trimmed);
            if cleaned.is_empty() || is_placeholder_bullet(&cleaned) {
                continue;
            }
            let normalized = normalize_for_dedup(&cleaned);
            if normalized.is_empty() || seen.contains(&normalized) {
                continue;
            }
            let tokens = content_tokens(&cleaned);
            if tokens.len() >= 4
                && kept_token_sets
                    .iter()
                    .any(|prev| tokens.intersection(prev).count() * 5 >= tokens.len() * 4)
            {
                continue;
            }
            seen.insert(normalized);
            kept_token_sets.push(tokens);
            kept.push(cleaned);
            if kept.len() >= cap {
                break;
            }
        }
        if !kept.is_empty() {
            sections.push((heading, kept));
        }
    }
    let mut out = String::new();
    let overview = clean_summary_text(&strip_marked_moments_phrase(strip_leaked_overview_labels(
        overview,
    )));
    if !overview.is_empty() {
        out.push_str(&overview);
    }
    for (heading, items) in sections {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(heading);
        out.push(':');
        for item in items {
            out.push_str("\n- ");
            out.push_str(&item);
        }
    }
    out
}

/// Deduplicated model highlights: trimmed, empty entries dropped,
/// case-insensitive duplicates removed, first spelling wins. No raw
/// `[MM:SS]` marker is ever prepended (Tape Mode slice 1): the moments the
/// user marked are emphasized through the per-chunk "Marked moments:"
/// header instead, so Highlights stay clean prose.
pub fn dedupe_highlights(model_highlights: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for highlight in model_highlights {
        push_unique(&mut out, highlight);
    }
    out
}

/// The `[MM:SS]` / `[H:MM:SS]` marker lines the user typed into the body,
/// in order. These are preserved verbatim and never replaced by the
/// transcript (ADR-0111 §3).
pub fn user_body_markers(body: &str) -> Vec<String> {
    let mut markers: Vec<String> = Vec::new();
    for line in body.lines() {
        let line = line.trim();
        if !is_body_marker_line(line) {
            continue;
        }
        if !markers.iter().any(|existing: &String| *existing == line) {
            markers.push(line.to_owned());
        }
    }
    markers
}

/// `true` when the trimmed `line` is a `[MM:SS]` / `[H:MM:SS]` marker stamp
/// line — bare slice-3 stamps and legacy labelled lines alike. Marker lines
/// never feed fallback titles or pre-AI summaries (deep-sweep fix).
pub fn is_body_marker_line(line: &str) -> bool {
    if !line.starts_with('[') {
        return false;
    }
    let Some(close) = line.find(']') else {
        return false;
    };
    let stamp = &line[1..close];
    // A marker is digits and colons only.
    !stamp.is_empty() && stamp.chars().all(|c| c.is_ascii_digit() || c == ':')
}

/// Parses one `[MM:SS]` / `[H:MM:SS]` stamp to milliseconds. Surrounding
/// brackets are optional; every part must be non-empty ASCII digits.
/// `None` for anything else (words, empty parts, overflow).
pub fn parse_timestamp_ms(stamp: &str) -> Option<u64> {
    let trimmed = stamp.trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(trimmed);
    let parts: Vec<&str> = inner.split(':').collect();
    let (hours, minutes, seconds) = match parts.len() {
        2 => (
            0u64,
            parts[0].parse::<u64>().ok()?,
            parts[1].parse::<u64>().ok()?,
        ),
        3 => (
            parts[0].parse::<u64>().ok()?,
            parts[1].parse::<u64>().ok()?,
            parts[2].parse::<u64>().ok()?,
        ),
        _ => return None,
    };
    Some(
        hours.saturating_mul(3_600_000)
            + minutes.saturating_mul(60_000)
            + seconds.saturating_mul(1_000),
    )
}

/// The user's body marker timestamps in milliseconds, in marker order
/// (unparseable markers drop out; [`user_body_markers`] already deduped
/// lines, and equal timestamps dedupe here too).
pub fn user_marker_timestamps_ms(body: &str) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    for marker in user_body_markers(body) {
        // A marker line is "[MM:SS] text": parse the bracketed stamp.
        let Some(stamp) = marker
            .strip_prefix('[')
            .and_then(|rest| rest.split_once(']').map(|(stamp, _)| stamp))
        else {
            continue;
        };
        let Some(ms) = parse_timestamp_ms(stamp) else {
            continue;
        };
        if !out.contains(&ms) {
            out.push(ms);
        }
    }
    out
}

/// Byte index of the `char_count`-th character (or the end of the string).
fn byte_index_of_char(text: &str, char_count: usize) -> usize {
    text.char_indices()
        .nth(char_count)
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

/// Extends `idx` forward to the end of the word it lands in, so a cut
/// never splits a word (Tape Mode slice 1 classifier excerpt shaping).
fn word_end_at(text: &str, idx: usize) -> usize {
    let mut end = idx.min(text.len());
    while end < text.len() && !text.as_bytes()[end].is_ascii_whitespace() {
        end += 1;
    }
    end
}

/// Retreats `idx` to the start of the word it lands in, so a cut never
/// starts mid-word.
fn word_start_at(text: &str, idx: usize) -> usize {
    let mut start = idx.min(text.len());
    while start > 0 && !text.as_bytes()[start - 1].is_ascii_whitespace() {
        start -= 1;
    }
    start
}

/// Drops every inline `[MM:SS]` / `[H:MM:SS]` timestamp stamp (digits and
/// colons inside brackets) so classifier shaping sees prose, not stamps.
/// Non-timestamp brackets ("[BLANK_AUDIO]") are kept.
fn strip_inline_timestamps(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let run: String = after
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == ':')
            .collect();
        let tail = &after[run.len()..];
        if !run.is_empty() && run.contains(':') && tail.starts_with(']') {
            // A timestamp stamp: drop it, keep one separating space.
            out.push(' ');
            rest = &tail[1..];
        } else {
            out.push('[');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Marker-agnostic classifier input (Tape Mode slice 1): inline stamps
/// stripped, whitespace normalized, trimmed. At or below the 1800-char
/// budget the whole text goes; above it, ~1200 head chars + `\n...\n` +
/// ~600 chars from the midpoint, each cut clamped to a word boundary.
pub fn classifier_transcript_excerpt(transcript: &str) -> String {
    let stripped = strip_inline_timestamps(transcript);
    let text = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    let total = text.chars().count();
    if total <= CLASSIFIER_EXCERPT_CHARS {
        return text;
    }
    let head_end = word_end_at(&text, byte_index_of_char(&text, CLASSIFIER_HEAD_CHARS));
    let head = text[..head_end].trim_end();
    let tail_start = word_start_at(&text, byte_index_of_char(&text, total / 2));
    let tail_end = word_end_at(
        &text,
        byte_index_of_char(&text, total / 2 + CLASSIFIER_TAIL_CHARS),
    );
    let tail = text[tail_start..tail_end.max(tail_start)].trim();
    format!("{head}\n...\n{tail}")
}

/// The first `[MM:SS]` / `[H:MM:SS]` stamp inside one chunk, if any —
/// the chunk's approximate start on the recording timeline.
fn chunk_first_stamp_ms(chunk: &str) -> Option<u64> {
    let mut rest = chunk;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let run: String = after
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == ':')
            .collect();
        let tail = &after[run.len()..];
        if !run.is_empty() && run.contains(':') && tail.starts_with(']') {
            return parse_timestamp_ms(&run);
        }
        rest = after;
    }
    None
}

/// Assigns each user marker timestamp to a transcript chunk (Tape Mode
/// slice 1 marker emphasis). A chunk's first inline stamp is its start; a
/// marker belongs to the last chunk whose start is at most
/// [`MARKER_CHUNK_TOLERANCE_MS`] after the marker moment. A single chunk,
/// no stamps anywhere, or no markers yields everything in chunk 0. The
/// result has one entry per chunk, in chunk order.
pub fn markers_for_chunks(marker_ms: &[u64], chunks: &[String]) -> Vec<Vec<u64>> {
    let mut assigned: Vec<Vec<u64>> = vec![Vec::new(); chunks.len()];
    if marker_ms.is_empty() || chunks.is_empty() {
        return assigned;
    }
    if chunks.len() == 1 {
        assigned[0] = marker_ms.to_vec();
        return assigned;
    }
    let starts: Vec<Option<u64>> = chunks
        .iter()
        .map(|chunk| chunk_first_stamp_ms(chunk))
        .collect();
    let stamped: Vec<(usize, u64)> = starts
        .iter()
        .enumerate()
        .filter_map(|(index, start)| start.map(|start| (index, start)))
        .collect();
    if stamped.is_empty() {
        assigned[0] = marker_ms.to_vec();
        return assigned;
    }
    for &moment in marker_ms {
        let index = stamped
            .iter()
            .take_while(|(_, start)| *start <= moment.saturating_add(MARKER_CHUNK_TOLERANCE_MS))
            .last()
            .map(|(index, _)| *index)
            .unwrap_or(0);
        assigned[index].push(moment);
    }
    assigned
}

/// Renders one chunk for the Map/Reduce stage with its user markers:
/// `Marked moments: [00:41], [01:15]\n\n<chunk>` when markers exist,
/// else the chunk untouched. The header is emphasis only — the chunk body
/// is never rewritten, and raw markers must never be copied into any
/// output field (prompt rule).
pub fn format_chunk_with_markers(chunk: &str, markers: &[String]) -> String {
    let mut rendered: Vec<&str> = Vec::new();
    for marker in markers {
        let marker = marker.trim();
        if marker.is_empty()
            || rendered
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(marker))
        {
            continue;
        }
        rendered.push(marker);
    }
    if rendered.is_empty() {
        return chunk.to_owned();
    }
    format!("Marked moments: {}\n\n{}", rendered.join(", "), chunk)
}

/// Trims a Map reply that failed to parse down to a usable excerpt so one
/// bad chunk degrades instead of losing the whole meeting.
pub fn chunk_excerpt_fallback(chunk: &str) -> MeetingMapNotes {
    let trimmed = chunk.trim();
    let excerpt: String = trimmed.chars().take(400).collect();
    MeetingMapNotes {
        summary: excerpt,
        key_points: Vec::new(),
        open_items: Vec::new(),
        tasks: Vec::new(),
    }
}

/// Deduplicates Reduce task candidates across chunks: case-insensitive on
/// the title, first spelling wins, owner prefixes ("Kaiya: ship Phase 1")
/// preserved verbatim, and pure capture-bookkeeping titles ("Save this …")
/// dropped so a meeting never spawns bookkeeping tasks.
pub fn dedupe_task_candidates(
    candidates: &[ExtractedTaskCandidate],
) -> Vec<ExtractedTaskCandidate> {
    let mut out: Vec<ExtractedTaskCandidate> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for candidate in candidates {
        let title = candidate.title.trim();
        if title.is_empty() || is_capture_meta_task(title) {
            continue;
        }
        let key = title.to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        out.push(ExtractedTaskCandidate {
            title: title.to_owned(),
            due_text: candidate
                .due_text
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(ToOwned::to_owned),
        });
    }
    out
}

fn strip_due_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 4
        && trimmed.is_char_boundary(4)
        && (trimmed[..4].eq_ignore_ascii_case("due:") || trimmed[..4].eq_ignore_ascii_case("due "))
    {
        trimmed[4..].trim()
    } else {
        trimmed
    }
}

fn is_pure_digits_colon(s: &str) -> bool {
    !s.is_empty() && s.contains(':') && s.chars().all(|c| c.is_ascii_digit() || c == ':')
}

fn is_zero_recording_stamp(s: &str) -> bool {
    if !is_pure_digits_colon(s) {
        return false;
    }
    let parts: Vec<&str> = s.split(':').collect();
    match parts.as_slice() {
        [mm, ss] => {
            !mm.is_empty()
                && !ss.is_empty()
                && mm.parse::<u64>().ok() == Some(0)
                && ss.parse::<u64>().is_ok_and(|sec| sec < 60)
        }
        [hh, mm, ss] => {
            !hh.is_empty()
                && !mm.is_empty()
                && !ss.is_empty()
                && hh.parse::<u64>().ok() == Some(0)
                && mm.parse::<u64>().ok() == Some(0)
                && ss.parse::<u64>().is_ok_and(|sec| sec < 60)
        }
        _ => false,
    }
}

fn contains_standalone_digits_token(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut search_start = 0;
    while let Some(rel) = haystack[search_start..].find(needle) {
        let start = search_start + rel;
        let end = start + needle.len();
        let before_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_digit() && c != ':');
        let after_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_digit() && c != ':');
        if before_ok && after_ok {
            return true;
        }
        search_start = end;
    }
    false
}

fn has_hallucinated_year(due: &str, transcript: &str) -> bool {
    let bytes = due.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i - start == 4 {
                let year = &due[start..i];
                if (year.starts_with("19") || year.starts_with("20")) && !transcript.contains(year)
                {
                    return true;
                }
            }
        } else {
            i += 1;
        }
    }
    false
}

const PLACEHOLDER_TASK_TITLES: &[&str] = &[
    "none",
    "n/a",
    "na",
    "null",
    "nil",
    "nothing",
    "no task",
    "no tasks",
    "no action",
    "no actions",
    "no action items",
    "no follow-up",
    "no follow-ups",
    "no assignments",
    "no homework",
    "none explicitly stated",
    "none identified",
    "none mentioned",
];

fn trim_task_title_start(text: &str) -> &str {
    text.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '-' | ':' | '—'))
}

fn trim_task_title_edges(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | ':' | '—'))
}

fn scrub_tape_task_title(raw: &str) -> String {
    let no_stamps = strip_inline_timestamps(raw);
    let collapsed = no_stamps.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut s = trim_task_title_start(&collapsed);
    loop {
        if s.len() >= 5 && s.is_char_boundary(5) && s[..5].eq_ignore_ascii_case("owner") {
            let after = &s[5..];
            if let Some(rest) = after.strip_prefix(':') {
                s = trim_task_title_start(rest);
                continue;
            }
            if after.starts_with(' ') {
                let after_ws = after.trim_start();
                if let Some(rest) = after_ws
                    .strip_prefix(':')
                    .or_else(|| after_ws.strip_prefix('-'))
                    .or_else(|| after_ws.strip_prefix('—'))
                {
                    s = trim_task_title_start(rest);
                    continue;
                }
            }
        }
        break;
    }
    trim_task_title_edges(s).to_owned()
}

fn is_placeholder_task_title(title: &str) -> bool {
    let lower = title.trim().to_lowercase();
    let norm = lower.trim_end_matches(['.', '!', '?']).trim();
    norm.is_empty()
        || PLACEHOLDER_TASK_TITLES.contains(&norm)
        || norm.starts_with("no tasks ")
        || norm.starts_with("no action items ")
        || norm.starts_with("no follow-ups ")
        || norm.starts_with("none ")
}

/// Tape Mode Guard C: scrubs stray inline timestamps and literal `"Owner:"`
/// prefixes, drops placeholder/empty titles, deduplicates candidates, strips
/// leading `"due:"` / `"due "`, drops prose/marker/recording-timestamp/
/// hallucinated-year `due_text` values to `None`, and caps the list at
/// [`MAX_TAPE_TASKS`].
pub fn sanitize_tape_tasks(
    candidates: &[ExtractedTaskCandidate],
    transcript: &str,
    marker_timestamps_ms: &[u64],
) -> Vec<ExtractedTaskCandidate> {
    let stripped_transcript = strip_inline_timestamps(transcript);
    let mut marker_stamps: HashSet<String> = HashSet::new();
    for &ms in marker_timestamps_ms {
        let formatted = format_timestamp_ms(ms);
        let inner = formatted
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or(&formatted)
            .to_owned();
        marker_stamps.insert(formatted);
        marker_stamps.insert(inner);
    }

    let sanitize_due = |raw: &str| -> Option<String> {
        let due = strip_due_prefix(raw);
        if due.is_empty() || due.chars().count() > 60 || due.split_whitespace().count() > 8 {
            return None;
        }
        let is_bracketed = due.starts_with('[') && due.ends_with(']');
        let unbracketed = if is_bracketed {
            due[1..due.len() - 1].trim()
        } else {
            due
        };
        if is_bracketed && parse_timestamp_ms(unbracketed).is_some() {
            return None;
        }
        if marker_stamps.contains(due) || marker_stamps.contains(unbracketed) {
            return None;
        }
        if is_pure_digits_colon(unbracketed)
            && parse_timestamp_ms(unbracketed).is_some_and(|ms| marker_timestamps_ms.contains(&ms))
        {
            return None;
        }
        if is_zero_recording_stamp(unbracketed)
            && !contains_standalone_digits_token(&stripped_transcript, unbracketed)
        {
            return None;
        }
        if has_hallucinated_year(due, transcript) {
            return None;
        }
        Some(due.to_owned())
    };

    let mut out: Vec<ExtractedTaskCandidate> = Vec::new();
    let mut seen_norm: Vec<String> = Vec::new();
    let mut seen_tokens: Vec<HashSet<String>> = Vec::new();

    for candidate in dedupe_task_candidates(candidates) {
        let title = scrub_tape_task_title(&candidate.title);
        if is_placeholder_task_title(&title) {
            continue;
        }
        let cleaned_due = candidate.due_text.as_deref().and_then(sanitize_due);
        let norm = normalize_for_dedup(&title);
        if norm.is_empty() {
            continue;
        }
        let tokens = content_tokens(&title);

        let dup_idx = seen_norm.iter().position(|prev| prev == &norm).or_else(|| {
            if tokens.len() < 3 {
                return None;
            }
            seen_tokens.iter().position(|prev_tokens| {
                let min_len = tokens.len().min(prev_tokens.len());
                min_len >= 3 && tokens.intersection(prev_tokens).count() * 5 >= min_len * 4
            })
        });

        if let Some(idx) = dup_idx {
            if out[idx].due_text.is_none() && cleaned_due.is_some() {
                out[idx].due_text = cleaned_due;
            }
            continue;
        }

        seen_norm.push(norm);
        seen_tokens.push(tokens);
        out.push(ExtractedTaskCandidate {
            title,
            due_text: cleaned_due,
        });
        if out.len() >= MAX_TAPE_TASKS {
            break;
        }
    }
    out
}

/// Merges the per-chunk Map notes into one Reduce input: every chunk's
/// summary, key points, open items, and tasks in chunk order, deduplicated
/// on the normalized line so repeated seams do not triple-list.
pub fn merge_map_notes(notes: &[MeetingMapNotes]) -> MeetingReduceNotes {
    let mut key_points: Vec<String> = Vec::new();
    let mut open_items: Vec<String> = Vec::new();
    let highlights: Vec<String> = Vec::new();
    let mut tasks: Vec<ExtractedTaskCandidate> = Vec::new();
    let mut overview_parts: Vec<String> = Vec::new();
    for note in notes {
        let summary = note.summary.trim();
        if !summary.is_empty()
            && !overview_parts
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(summary))
        {
            overview_parts.push(summary.to_owned());
        }
        for key_point in &note.key_points {
            push_unique(&mut key_points, key_point);
        }
        for item in &note.open_items {
            push_unique(&mut open_items, item);
        }
        tasks.extend_from_slice(&note.tasks);
    }
    MeetingReduceNotes {
        title: String::new(),
        overview: overview_parts.join(" "),
        key_points,
        highlights,
        open_items,
        tags: Vec::new(),
        tasks: dedupe_task_candidates(&tasks),
    }
}

/// Appends `value` to `out` unless an equal (trimmed, case-insensitive)
/// line is already there.
fn push_unique(out: &mut Vec<String>, value: &str) {
    let value = value.trim();
    if value.is_empty()
        || out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(value))
    {
        return;
    }
    out.push(value.to_owned());
}

/// First sentence of a transcript (up to the first terminator), so the
/// fallback title stays a short label. A leading `[MM:SS]` / `[H:MM:SS]`
/// stamp (plus whitespace) is dropped first — whisper sometimes opens the
/// transcript with the window stamp, and a title must never start on it.
/// Non-empty input stays non-empty: a transcript with no terminator
/// contributes its whole trimmed text.
pub fn first_transcript_sentence(transcript: &str) -> String {
    let text = strip_leading_timestamps(transcript.trim());
    if text.is_empty() {
        return String::new();
    }
    let sentence = match text.find(['.', '!', '?', '\n']) {
        Some(end) if end > 0 => &text[..end],
        _ => text,
    };
    let sentence = sentence.trim();
    if sentence.is_empty() {
        text.to_owned()
    } else {
        sentence.to_owned()
    }
}

/// Drops one or more leading `[MM:SS]` / `[H:MM:SS]` stamps and any
/// following whitespace. The bracket contents must contain `:` and consist
/// of ASCII digits/colons only (matching Mobile `pipeline.rs`), so
/// ordinary prose brackets and plain numbers like `[123]` stay intact.
fn strip_leading_timestamps(text: &str) -> &str {
    let mut rest = text.trim_start();
    while let Some(after_open) = rest.strip_prefix('[') {
        let Some(close) = after_open.find(']') else {
            break;
        };
        let inside = &after_open[..close];
        if !inside.is_empty()
            && inside.contains(':')
            && inside.bytes().all(|b| b.is_ascii_digit() || b == b':')
        {
            rest = after_open[close + 1..].trim_start();
        } else {
            break;
        }
    }
    rest
}

/// Reduce prompt body: the chunk notes to merge (single-chunk runs hand
/// the raw chunk over; multi-chunk runs hand the merged notes). The user's
/// markers are no longer injected here (Tape Mode slice 1): they travel as
/// the per-chunk "Marked moments:" header instead.
pub fn meeting_reduce_user_text(source: &str, merged: &MeetingReduceNotes) -> String {
    let mut out = String::new();
    out.push_str("Notes:\n");
    if merged.key_points.is_empty() && merged.open_items.is_empty() && merged.tasks.is_empty() {
        // Single-chunk short-circuit: hand the raw transcript over.
        out.push_str(source.trim());
    } else {
        if !source.trim().is_empty() {
            out.push_str(source.trim());
            out.push('\n');
        }
        if !merged.key_points.is_empty() {
            out.push_str("Key points: ");
            out.push_str(&merged.key_points.join("; "));
            out.push('\n');
        }
        if !merged.open_items.is_empty() {
            out.push_str("Open items: ");
            out.push_str(&merged.open_items.join("; "));
            out.push('\n');
        }
        if !merged.tasks.is_empty() {
            let formatted: Vec<String> = merged
                .tasks
                .iter()
                .map(|task| match task.due_text.as_deref().map(str::trim) {
                    Some(due) if !due.is_empty() => format!("{} (due: {due})", task.title),
                    _ => task.title.clone(),
                })
                .collect();
            out.push_str("Tasks: ");
            out.push_str(&formatted.join("; "));
        }
    }
    out
}

/// Parse a Map/Reduce JSON value into the matching notes type, wrapping the
/// schema mismatch as a [`AiError::Parse`] the orchestration degrades.
pub fn parse_map_notes(value: serde_json::Value) -> Result<MeetingMapNotes, AiError> {
    serde_json::from_value(value)
        .map_err(|err| AiError::Parse(format!("meeting map JSON did not match the schema: {err}")))
}

/// Parse a Reduce JSON value into the merged-notes type.
pub fn parse_reduce_notes(value: serde_json::Value) -> Result<MeetingReduceNotes, AiError> {
    serde_json::from_value(value).map_err(|err| {
        AiError::Parse(format!(
            "meeting reduce JSON did not match the schema: {err}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_formats_minutes_and_hours() {
        assert_eq!(format_timestamp_ms(0), "[00:00]");
        assert_eq!(format_timestamp_ms(65_000), "[01:05]");
        assert_eq!(format_timestamp_ms(599_000), "[09:59]");
        assert_eq!(format_timestamp_ms(3_600_000), "[1:00:00]");
        assert_eq!(format_timestamp_ms(3_725_000), "[1:02:05]");
    }

    #[test]
    fn stitch_dedupes_repeated_seam_words() {
        // The 2 s audio overlap makes whisper repeat "release notes today"
        // at the seam; the repeat is dropped, case/punctuation ignored.
        assert_eq!(
            stitch_chunk_overlap(
                "we will ship the release notes today",
                "Release notes, today! Kaiya owns it."
            ),
            "we will ship the release notes today Kaiya owns it."
        );
        // No overlap: both sides are kept.
        assert_eq!(
            stitch_chunk_overlap("buy tape and nails", "then email Sam"),
            "buy tape and nails then email Sam"
        );
        // A single shared word is coincidence, not a repeated phrase.
        assert_eq!(
            stitch_chunk_overlap("call mom tonight", "tomorrow we meet"),
            "call mom tonight tomorrow we meet"
        );
        // Empty sides degrade honestly.
        assert_eq!(stitch_chunk_overlap("", "next chunk"), "next chunk");
        assert_eq!(stitch_chunk_overlap("prev chunk", "   "), "prev chunk");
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
    fn chunk_budget_scales_and_caps() {
        assert_eq!(map_chunk_char_budget(0), 4500);
        assert_eq!(map_chunk_char_budget(4096), 4500);
        assert_eq!(map_chunk_char_budget(2048), 4500);
        assert_eq!(map_chunk_char_budget(DEFAULT_CTX_SIZE), 9000);
        assert_eq!(map_chunk_char_budget(16_384), 12_000);
        assert_eq!(map_chunk_char_budget(u32::MAX), 12_000);
    }

    #[test]
    fn chunk_split_respects_budget_and_carry() {
        let text = "First sentence here. Second sentence here. Third sentence follows.";
        let chunks = split_transcript_chunks(text, 40);
        assert!(!chunks.is_empty());
        for chunk in &chunks {
            assert!(chunk.len() <= 40, "chunk over budget: {chunk:?}");
        }
        // Every source sentence survives somewhere across the chunks.
        let joined = chunks.join(" ");
        for word in ["First", "sentence", "Third", "follows."] {
            assert!(joined.contains(word), "lost {word}");
        }
        // A long single word is cut on a char boundary, never dropped.
        let long = "x".repeat(95);
        let cut = split_transcript_chunks(&long, 40);
        assert_eq!(cut.iter().map(|c| c.len()).sum::<usize>(), 95);
        assert!(cut.iter().all(|chunk| chunk.len() <= 40));
        // Empty input yields no chunks.
        assert!(split_transcript_chunks("   ", 100).is_empty());
    }

    #[test]
    fn excerpt_fallback_keeps_chunk_text() {
        let notes = chunk_excerpt_fallback("  a long rambling chunk  ");
        assert_eq!(notes.summary, "a long rambling chunk");
        assert!(notes.tasks.is_empty());
    }

    #[test]
    fn tape_tag_survives_normalization_and_leads() {
        let tags = tape_tags(&["Meeting".to_owned(), "roadmap".to_owned()]);
        assert_eq!(tags.first().map(String::as_str), Some("tape"));
        assert!(tags.contains(&"roadmap".to_owned()));
        // The legacy spelling is dropped as a duplicate, never forced.
        assert!(!tags.iter().any(|tag| is_tape_tag(tag) && tag != "tape"));
        // The model already asked for it: no duplicate, canonical leads.
        let again = tape_tags(&["roadmap".to_owned(), "tape".to_owned()]);
        assert_eq!(again, vec!["tape".to_owned(), "roadmap".to_owned()]);
        // A legacy-only model reply normalizes to the canonical tag.
        let legacy = tape_tags(&["MEETING".to_owned(), "roadmap".to_owned()]);
        assert_eq!(legacy.first().map(String::as_str), Some("tape"));
        assert_eq!(legacy, vec!["tape".to_owned(), "roadmap".to_owned()]);
        // The Phase 1 alias behaves identically.
        assert_eq!(
            meeting_tags(&["Planning".to_owned()]),
            tape_tags(&["Planning".to_owned()])
        );
        // A full topical list is trimmed at the tail, never at the tag.
        let crowded = tape_tags(&[
            "alpha".to_owned(),
            "beta".to_owned(),
            "gamma".to_owned(),
            "delta".to_owned(),
        ]);
        assert_eq!(crowded.len(), 4);
        assert_eq!(crowded.first().map(String::as_str), Some("tape"));
        assert!(!crowded.contains(&"delta".to_owned()));
    }

    #[test]
    fn is_tape_tag_matches_both_spellings_case_insensitively() {
        assert!(is_tape_tag("tape"));
        assert!(is_tape_tag("TAPE"));
        assert!(is_tape_tag("meeting"));
        assert!(is_tape_tag("MEETING"));
        assert!(!is_tape_tag("lecture"));
        assert!(!is_tape_tag(""));
    }

    #[test]
    fn parse_tape_kind_covers_all_labels_and_defaults() {
        assert_eq!(parse_tape_kind("meeting"), TapeKind::Meeting);
        assert_eq!(parse_tape_kind("LECTURE"), TapeKind::Lecture);
        assert_eq!(parse_tape_kind(" interview "), TapeKind::Interview);
        assert_eq!(parse_tape_kind("general"), TapeKind::General);
        // Fail-open: anything unknown is the honest default.
        assert_eq!(parse_tape_kind("podcast"), TapeKind::General);
        assert_eq!(parse_tape_kind(""), TapeKind::General);
        assert_eq!(TapeKind::default(), TapeKind::General);
        assert_eq!(TapeKind::Lecture.as_str(), "lecture");
        assert_eq!(TapeKind::Interview.as_str(), "interview");
        assert_eq!(TapeKind::Meeting.as_str(), "meeting");
        assert_eq!(TapeKind::General.as_str(), "general");
    }

    #[test]
    fn parse_tape_kind_accepts_bare_word_replies() {
        assert_eq!(
            parse_tape_kind_reply("interview"),
            Some(TapeKind::Interview)
        );
        assert_eq!(
            parse_tape_kind_reply("  Meeting.\n"),
            Some(TapeKind::Meeting)
        );
        assert_eq!(parse_tape_kind_reply("`lecture`"), Some(TapeKind::Lecture));
        assert_eq!(
            parse_tape_kind_reply("kind: general"),
            Some(TapeKind::General)
        );
        assert_eq!(
            parse_tape_kind_reply("kind = interview"),
            Some(TapeKind::Interview)
        );
        assert_eq!(
            parse_tape_kind_reply("```text\nlecture\n```"),
            Some(TapeKind::Lecture)
        );
        assert_eq!(
            parse_tape_kind_reply(r#"{"kind":"meeting"}"#),
            Some(TapeKind::Meeting)
        );
        assert_eq!(parse_tape_kind_reply("unknown"), None);
    }

    #[test]
    fn map_notes_accept_key_points_and_legacy_alias() {
        let notes = parse_map_notes(serde_json::json!({
            "summary": "Shipped phase 1.",
            "key_points": ["Ship Friday"],
            "open_items": [],
            "tasks": [],
        }))
        .expect("parse");
        assert_eq!(notes.key_points, vec!["Ship Friday".to_owned()]);
        // Legacy alias: pre-slice replies spelling the field "decisions"
        // still parse into key_points.
        let legacy = parse_map_notes(serde_json::json!({
            "summary": "Shipped phase 1.",
            "decisions": ["Ship Friday"],
            "open_items": [],
            "tasks": [],
        }))
        .expect("legacy alias parse");
        assert_eq!(legacy.key_points, vec!["Ship Friday".to_owned()]);
    }

    #[test]
    fn reduce_notes_accept_key_points_and_legacy_alias() {
        let notes = parse_reduce_notes(serde_json::json!({
            "title": "Standup",
            "overview": "Short sync.",
            "key_points": ["Ship Friday"],
            "highlights": [],
            "open_items": [],
            "tags": [],
            "tasks": [],
        }))
        .expect("parse");
        assert_eq!(notes.key_points, vec!["Ship Friday".to_owned()]);
        let legacy = parse_reduce_notes(serde_json::json!({
            "title": "Standup",
            "overview": "Short sync.",
            "key_decisions": ["Ship Friday"],
            "highlights": [],
            "open_items": [],
            "tags": [],
            "tasks": [],
        }))
        .expect("legacy alias parse");
        assert_eq!(legacy.key_points, vec!["Ship Friday".to_owned()]);
    }

    #[test]
    fn markers_are_read_from_the_body() {
        let body = "[00:12] start\nnotes\n[1:02:03] decision\nnot a marker";
        assert_eq!(
            user_body_markers(body),
            vec!["[00:12] start".to_owned(), "[1:02:03] decision".to_owned()]
        );
    }

    #[test]
    fn summary_omits_empty_sections() {
        assert_eq!(
            assemble_meeting_summary(
                TapeKind::Meeting,
                "Overview.",
                &["Ship Friday".to_owned()],
                &[],
                &[]
            ),
            "Overview.\n\nKey decisions:\n- Ship Friday"
        );
        assert_eq!(
            assemble_meeting_summary(
                TapeKind::Lecture,
                "",
                &["Photosynthesis".to_owned()],
                &[],
                &[]
            ),
            "Key concepts:\n- Photosynthesis"
        );
        assert_eq!(
            assemble_meeting_summary(
                TapeKind::Interview,
                "",
                &["Always ship".to_owned()],
                &[],
                &[]
            ),
            "Key answers:\n- Always ship"
        );
        assert_eq!(
            assemble_meeting_summary(
                TapeKind::General,
                "",
                &["Mixed topics".to_owned()],
                &[],
                &[]
            ),
            "Key points:\n- Mixed topics"
        );
        assert_eq!(
            assemble_meeting_summary(TapeKind::Meeting, "", &[], &[], &[]),
            ""
        );
        assert_eq!(
            assemble_meeting_summary(TapeKind::Meeting, "", &[], &["Ask legal".to_owned()], &[]),
            "Open items:\n- Ask legal"
        );
        assert_eq!(
            assemble_meeting_summary(
                TapeKind::Meeting,
                "",
                &[],
                &[],
                &["budget approved".to_owned()]
            ),
            "Highlights:\n- budget approved"
        );
    }

    #[test]
    fn summary_dedupes_bullets_across_sections_and_omits_fully_deduped_headers() {
        // "Budget approved" repeats in key_points and open_items (and the
        // highlight is a punctuation/case variant): the repeats drop and
        // the Open items header vanishes entirely — no empty section.
        assert_eq!(
            assemble_meeting_summary(
                TapeKind::Meeting,
                "Overview.",
                &["Budget approved".to_owned()],
                &["Budget approved".to_owned(), "budget approved!".to_owned()],
                &["Budget APPROVED".to_owned()]
            ),
            "Overview.\n\nKey decisions:\n- Budget approved"
        );
        // A section whose bullets are ALL duplicates of an earlier section
        // is omitted; a partially-deduped section keeps only its new bullet.
        assert_eq!(
            assemble_meeting_summary(
                TapeKind::Lecture,
                "",
                &["Light drives the light reactions".to_owned()],
                &[
                    "Light drives the light reactions".to_owned(),
                    "Calvin cycle".to_owned()
                ],
                &[]
            ),
            "Key concepts:\n- Light drives the light reactions\n\nOpen items:\n- Calvin cycle"
        );
    }

    #[test]
    fn summary_scrubs_marked_moments_and_inline_timestamps() {
        let out = assemble_meeting_summary(
            TapeKind::Meeting,
            "Marked moments: [00:18], [00:54]. Budget passed ([00:50]).",
            &[
                "Marked moments: [00:18], [00:54]".to_owned(),
                "Ship API [00:50]".to_owned(),
                "[00:18], [00:54]".to_owned(),
            ],
            &["Check rollout [1:02:03]".to_owned()],
            &[],
        );
        assert_eq!(
            out,
            "Budget passed.\n\nKey decisions:\n- Ship API\n\nOpen items:\n- Check rollout"
        );
        assert!(!out.to_lowercase().contains("marked moments:"));
        assert!(!out.contains("[00:18]") && !out.contains("[00:50]") && !out.contains("[1:02:03]"));
    }

    #[test]
    fn summary_suppresses_near_duplicate_bullets_across_sections() {
        let mut many_kp: Vec<String> =
            vec!["Finalize budget allocation with finance team".to_owned()];
        many_kp.extend((1..=9).map(|i| format!("Unique decision alpha{i} beta{i} gamma{i}")));
        let open = vec![
            "Finalize the budget allocation with finance team".to_owned(),
            "Confirm warehouse lease renewal terms".to_owned(),
            "Open item delta1".to_owned(),
            "Open item delta2".to_owned(),
            "Open item delta3".to_owned(),
            "Open item delta4".to_owned(),
            "Open item delta5".to_owned(),
        ];
        let highlights = vec![
            "Finalize budget allocation with the finance team".to_owned(),
            "Highlight epsilon1".to_owned(),
            "Highlight epsilon2".to_owned(),
            "Highlight epsilon3".to_owned(),
            "Highlight epsilon4".to_owned(),
            "Highlight epsilon5".to_owned(),
            "Highlight epsilon6".to_owned(),
        ];
        let out = assemble_meeting_summary(TapeKind::Meeting, "", &many_kp, &open, &highlights);
        assert!(out.contains("Confirm warehouse lease renewal terms"));
        assert!(!out.contains("Finalize the budget allocation"));
        assert!(!out.contains("Finalize budget allocation with the finance team"));
        let section_counts: Vec<usize> = out
            .split("\n\n")
            .map(|block| block.lines().skip(1).count())
            .collect();
        assert_eq!(section_counts, vec![8, 5, 5]);
    }

    #[test]
    fn summary_strips_leaked_overview_field_labels() {
        let out = assemble_meeting_summary(
            TapeKind::General,
            "Short summary of the call. Tags: phone, lease Tasks: call back",
            &["Replace kitchen faucet".to_owned()],
            &[],
            &[],
        );
        assert_eq!(
            out,
            "Short summary of the call.\n\nKey points:\n- Replace kitchen faucet"
        );
    }

    #[test]
    fn sanitize_tape_tasks_drops_marker_stamps_prose_and_hallucinated_years() {
        let transcript = "[00:44] Let us ship the update on 2027-02-06.";
        let candidates = vec![
            ExtractedTaskCandidate {
                title: "Task 1".to_owned(),
                due_text: Some("00:15".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Task 2".to_owned(),
                due_text: Some("[00:44]".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Task 3".to_owned(),
                due_text: Some("Due: 2024-01-15".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Task 4".to_owned(),
                due_text: Some(
                    "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen"
                        .to_owned(),
                ),
            },
            ExtractedTaskCandidate {
                title: "Task 5".to_owned(),
                due_text: Some("Due: Friday".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Task 6".to_owned(),
                due_text: Some("2027-02-06".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Task 7".to_owned(),
                due_text: Some("00:44".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Task 8".to_owned(),
                due_text: Some("1:20".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Task 9".to_owned(),
                due_text: Some("tomorrow".to_owned()),
            },
        ];
        let out = sanitize_tape_tasks(&candidates, transcript, &[44_000, 80_000]);
        assert_eq!(out.len(), MAX_TAPE_TASKS);
        assert_eq!(out[0].due_text, None, "00:15 dropped");
        assert_eq!(out[1].due_text, None, "[00:44] dropped");
        assert_eq!(out[2].due_text, None, "hallucinated 2024 dropped");
        assert_eq!(out[3].due_text, None, "15-word prose dropped");
        assert_eq!(out[4].due_text.as_deref(), Some("Friday"));
        assert_eq!(out[5].due_text.as_deref(), Some("2027-02-06"));
        assert_eq!(out[6].due_text, None, "marker 00:44 dropped");
        assert_eq!(out[7].due_text, None, "marker 1:20 dropped");
    }

    #[test]
    fn sanitize_tape_tasks_drops_placeholders_and_strips_owner_and_timestamps() {
        let candidates = vec![
            ExtractedTaskCandidate {
                title: "None".to_owned(),
                due_text: None,
            },
            ExtractedTaskCandidate {
                title: "N/A".to_owned(),
                due_text: None,
            },
            ExtractedTaskCandidate {
                title: "No action items.".to_owned(),
                due_text: None,
            },
            ExtractedTaskCandidate {
                title: "No tasks were assigned.".to_owned(),
                due_text: None,
            },
            ExtractedTaskCandidate {
                title: "Owner: [00:15] - Confirm timeline".to_owned(),
                due_text: None,
            },
            ExtractedTaskCandidate {
                title: "Owner: [00:44]".to_owned(),
                due_text: None,
            },
            ExtractedTaskCandidate {
                title: "Maya: lower statement timeout".to_owned(),
                due_text: Some("tomorrow".to_owned()),
            },
        ];
        let out = sanitize_tape_tasks(&candidates, "", &[]);
        let titles: Vec<&str> = out.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["Confirm timeline", "Maya: lower statement timeout"]
        );
    }

    #[test]
    fn first_sentence_drops_a_leading_window_stamp() {
        assert_eq!(
            first_transcript_sentence("[00:00] hello everyone. Second sentence."),
            "hello everyone"
        );
        // Hour-form stamp and extra whitespace drop too.
        assert_eq!(
            first_transcript_sentence("[1:02:03]   decision made. Next."),
            "decision made"
        );
        // Prose brackets are never mistaken for a stamp.
        assert_eq!(
            first_transcript_sentence("[note] keep this line. Next."),
            "[note] keep this line"
        );
        // Multiple stacked leading stamps drop cleanly.
        assert_eq!(
            first_transcript_sentence("[00:00] [00:01] hello. Next."),
            "hello"
        );
        // Non-timestamp bracketed words and bare numbers stay intact.
        assert_eq!(
            first_transcript_sentence("[draft] hello. Next."),
            "[draft] hello"
        );
        assert_eq!(
            first_transcript_sentence("[123] hello. Next."),
            "[123] hello"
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
    fn map_reduce_notes_tolerate_null_bare_and_object_replies() {
        // Nulls, a bare-string open_items, object items in highlights, and
        // owner-keyed + bare-string tasks all parse without a schema error.
        let value: serde_json::Value = serde_json::from_str(
            r#"{
                "title": null,
                "overview": ["Budget", "review"],
                "key_decisions": [{"text": "Ship Friday"}, {"point": "Legal signed"}],
                "highlights": [{"item": "Q3 closed"}, null, "none"],
                "open_items": "Budget approval",
                "tags": null,
                "tasks": ["Email Sam", {"owner": "Kaiya", "title": "Ship the release notes", "due": "Friday"}, {"owner": "Kaiya", "title": "Kaiya: review draft"}]
            }"#,
        )
        .expect("valid JSON");
        let notes = parse_reduce_notes(value).expect("tolerant reduce parse");
        assert_eq!(notes.title, "");
        assert_eq!(notes.overview, "Budget review");
        assert_eq!(notes.key_points, vec!["Ship Friday", "Legal signed"]);
        assert_eq!(notes.highlights, vec!["Q3 closed"]);
        assert_eq!(notes.open_items, vec!["Budget approval"]);
        assert!(notes.tags.is_empty());
        assert_eq!(
            notes.tasks,
            vec![
                ExtractedTaskCandidate {
                    title: "Email Sam".to_owned(),
                    due_text: None,
                },
                ExtractedTaskCandidate {
                    title: "Kaiya: Ship the release notes".to_owned(),
                    due_text: Some("Friday".to_owned()),
                },
                ExtractedTaskCandidate {
                    title: "Kaiya: review draft".to_owned(),
                    due_text: None,
                },
            ]
        );

        // The Map type shares the helpers: null summary + bare-string vec.
        let map: serde_json::Value =
            serde_json::from_str(r#"{"summary": null, "decisions": "Budget approved", "open_items": null, "tasks": null}"#)
                .expect("valid JSON");
        let map_notes = parse_map_notes(map).expect("tolerant map parse");
        assert_eq!(map_notes.summary, "");
        assert_eq!(map_notes.key_points, vec!["Budget approved"]);
        assert!(map_notes.open_items.is_empty());
        assert!(map_notes.tasks.is_empty());
    }

    #[test]
    fn dedupe_highlights_never_prepends_raw_markers() {
        let highlights = dedupe_highlights(&[
            "Budget approved".to_owned(),
            " budget approved ".to_owned(),
            String::new(),
            "  ".to_owned(),
            "Legal signed".to_owned(),
        ]);
        assert_eq!(
            highlights,
            vec!["Budget approved".to_owned(), "Legal signed".to_owned()]
        );
        // Empty input stays empty: no fabricated marker lines.
        assert!(dedupe_highlights(&[]).is_empty());
    }

    #[test]
    fn timestamps_parse_with_and_without_brackets() {
        assert_eq!(parse_timestamp_ms("[00:41]"), Some(41_000));
        assert_eq!(parse_timestamp_ms("00:41"), Some(41_000));
        assert_eq!(parse_timestamp_ms("[1:02:03]"), Some(3_723_000));
        assert_eq!(parse_timestamp_ms("[00:00]"), Some(0));
        assert_eq!(parse_timestamp_ms("not a stamp"), None);
        assert_eq!(parse_timestamp_ms("[BLANK_AUDIO]"), None);
        assert_eq!(parse_timestamp_ms("[12:]"), None);
        assert_eq!(parse_timestamp_ms(":41"), None);
        assert_eq!(parse_timestamp_ms("[00:41:02:03]"), None);
        assert_eq!(parse_timestamp_ms("[99999999999999999999:00]"), None);
    }

    #[test]
    fn marker_timestamps_come_from_body_markers() {
        let body = "[00:12] kickoff\nnotes\n[1:02:03] decision\nnot a marker\n[00:12] dup";
        assert_eq!(user_marker_timestamps_ms(body), vec![12_000, 3_723_000]);
        assert!(user_marker_timestamps_ms("").is_empty());
    }

    #[test]
    fn markers_map_to_chunks_with_tolerance_and_defaults() {
        // Single chunk: everything lands in chunk 0.
        let single = vec!["only chunk".to_owned()];
        assert_eq!(
            markers_for_chunks(&[41_000, 75_000], &single),
            vec![vec![41_000, 75_000]]
        );
        // No stamps anywhere: everything lands in chunk 0.
        let unstamped = vec!["chunk a".to_owned(), "chunk b".to_owned()];
        assert_eq!(
            markers_for_chunks(&[41_000], &unstamped),
            vec![vec![41_000], Vec::new()]
        );
        // Stamped chunks: a marker follows the last chunk whose first
        // stamp starts within 15 s after it (tolerance covers markers
        // placed just inside a chunk edge).
        let chunks = vec![
            "[00:00] opening words".to_owned(),
            "[01:00] middle words".to_owned(),
            "[02:00] closing words".to_owned(),
        ];
        assert_eq!(
            markers_for_chunks(&[10_000, 65_000, 100_000, 121_000], &chunks),
            vec![vec![10_000], vec![65_000, 100_000], vec![121_000]]
        );
        // A marker before the first stamp defaults to chunk 0.
        assert_eq!(
            markers_for_chunks(&[1_000], &chunks),
            vec![vec![1_000], Vec::new(), Vec::new()]
        );
        // No markers: one empty entry per chunk.
        assert_eq!(
            markers_for_chunks(&[], &chunks),
            vec![Vec::<u64>::new(), Vec::<u64>::new(), Vec::<u64>::new()]
        );
    }

    #[test]
    fn chunk_marker_header_is_exact_and_body_untouched() {
        let chunk = "the team discussed the roadmap";
        assert_eq!(
            format_chunk_with_markers(chunk, &["[00:41]".to_owned(), "[01:15]".to_owned()]),
            "Marked moments: [00:41], [01:15]\n\nthe team discussed the roadmap"
        );
        // Empty/blank markers leave the chunk byte-identical.
        assert_eq!(format_chunk_with_markers(chunk, &[]), chunk);
        assert_eq!(format_chunk_with_markers(chunk, &["  ".to_owned()]), chunk);
        // Duplicates drop, first spelling wins.
        assert_eq!(
            format_chunk_with_markers(chunk, &["[00:41]".to_owned(), "[00:41]".to_owned()]),
            "Marked moments: [00:41]\n\nthe team discussed the roadmap"
        );
    }

    #[test]
    fn classifier_excerpt_strips_markers_and_shapes_long_text() {
        // Short text: stamps stripped, whitespace normalized, verbatim.
        assert_eq!(
            classifier_transcript_excerpt("[00:41] we shipped [1:02:03] the roadmap."),
            "we shipped the roadmap."
        );
        // Non-timestamp brackets are kept.
        assert_eq!(
            classifier_transcript_excerpt("[BLANK_AUDIO] okay"),
            "[BLANK_AUDIO] okay"
        );
        // Over budget: head + ellipsis + midpoint tail, no stamps, no
        // partial words at either cut.
        let words: Vec<String> = (0..600).map(|i| format!("word{i}")).collect();
        let transcript = format!("{} {}", words.join(" "), "[05:00] marked moment here");
        let excerpt = classifier_transcript_excerpt(&transcript);
        assert!(excerpt.contains("\n...\n"), "missing ellipsis seam");
        assert!(!excerpt.contains("[05:00]"), "stamp leaked into excerpt");
        let parts: Vec<&str> = excerpt.split("\n...\n").collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0], parts[0].trim_end());
        assert!(!parts[0].ends_with('-'));
        // Every emitted fragment is a whole word (the ellipsis seam is
        // the only non-word token).
        for fragment in excerpt.split_whitespace().filter(|f| *f != "...") {
            assert!(
                words.contains(&fragment.to_owned()),
                "partial word {fragment}"
            );
        }
        // Empty transcript stays empty.
        assert!(classifier_transcript_excerpt("   ").is_empty());
    }

    #[test]
    fn merged_notes_dedupe_and_drop_meta_tasks() {
        let notes = vec![
            MeetingMapNotes {
                summary: "Phase 1 scoped.".to_owned(),
                key_points: vec!["Ship Friday".to_owned()],
                open_items: vec!["Ask legal".to_owned()],
                tasks: vec![
                    ExtractedTaskCandidate {
                        title: "Kaiya: ship Phase 1".to_owned(),
                        due_text: Some("Friday".to_owned()),
                    },
                    ExtractedTaskCandidate {
                        title: "save this note".to_owned(),
                        due_text: None,
                    },
                ],
            },
            MeetingMapNotes {
                summary: "Phase 1 scoped.".to_owned(),
                key_points: vec!["ship friday".to_owned()],
                open_items: Vec::new(),
                tasks: vec![ExtractedTaskCandidate {
                    title: "kaiya: ship phase 1".to_owned(),
                    due_text: None,
                }],
            },
        ];
        let merged = merge_map_notes(&notes);
        assert_eq!(merged.overview, "Phase 1 scoped.");
        assert_eq!(merged.key_points, vec!["Ship Friday".to_owned()]);
        assert_eq!(merged.open_items, vec!["Ask legal".to_owned()]);
        // Owner prefix kept verbatim, case-duplicate dropped, meta-task gone.
        assert_eq!(merged.tasks.len(), 1);
        assert_eq!(merged.tasks[0].title, "Kaiya: ship Phase 1");
        assert_eq!(merged.tasks[0].due_text.as_deref(), Some("Friday"));
    }

    #[test]
    fn first_sentence_keeps_a_nonempty_label() {
        assert_eq!(
            first_transcript_sentence("Ship the notes. Then rest."),
            "Ship the notes"
        );
        assert_eq!(first_transcript_sentence("no terminator"), "no terminator");
        assert_eq!(first_transcript_sentence("   "), "");
    }

    #[test]
    fn reduce_user_text_no_longer_injects_markers() {
        let merged = MeetingReduceNotes {
            key_points: vec!["Ship Friday".to_owned()],
            ..MeetingReduceNotes::default()
        };
        let text = meeting_reduce_user_text("overview prose", &merged);
        // Tape Mode slice 1: markers travel as the per-chunk "Marked
        // moments:" header, never as a "User markers:" Reduce block.
        assert!(text.starts_with("Notes:\n"));
        assert!(!text.contains("User markers:"));
        assert!(text.contains("Key points: Ship Friday"));
    }

    #[test]
    fn wave_a_preserves_due_drops_placeholders_and_meetings_dedupes_tasks_and_normalizes_title() {
        let merged = MeetingReduceNotes {
            tasks: vec![
                ExtractedTaskCandidate {
                    title: "Submit lab report".to_owned(),
                    due_text: Some("Thursday".to_owned()),
                },
                ExtractedTaskCandidate {
                    title: "Read chapter 3".to_owned(),
                    due_text: None,
                },
            ],
            ..MeetingReduceNotes::default()
        };
        let text = meeting_reduce_user_text("overview", &merged);
        assert!(text.contains("Tasks: Submit lab report (due: Thursday); Read chapter 3"));

        let summary = assemble_meeting_summary(
            TapeKind::Meeting,
            "Overview line.",
            &["Ship checkout config".to_owned()],
            &[
                "No open items identified.".to_owned(),
                "No other unresolved questions were raised".to_owned(),
                "None explicitly stated.".to_owned(),
            ],
            &[],
        );
        assert!(!summary.contains("Open items:"), "{summary}");

        let tags = tape_tags(&["Meetings".to_owned(), "backend".to_owned()]);
        assert_eq!(tags, vec!["tape", "backend"]);

        let deduped = sanitize_tape_tasks(
            &[
                ExtractedTaskCandidate {
                    title: "Ship CI explain check".to_owned(),
                    due_text: None,
                },
                ExtractedTaskCandidate {
                    title: "Ship CI explain check runner".to_owned(),
                    due_text: Some("next Wednesday".to_owned()),
                },
            ],
            "Ship CI explain check next Wednesday.",
            &[],
        );
        assert_eq!(deduped.len(), 1);
        assert_eq!(deduped[0].due_text.as_deref(), Some("next Wednesday"));

        assert_eq!(
            normalize_tape_title("weekly student success meeting"),
            "Weekly student success meeting"
        );
        assert_eq!(normalize_tape_title("iOS sync check"), "iOS sync check");
    }
}
