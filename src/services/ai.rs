//! Layer 5 — modular Quick Capture AI pipeline (ADR-0005).
//!
//! [`CaptureProcessor`] is the single interface shared by the local AI
//! stack ([`LocalAiProcessor`], delegating to `crate::integrations::ai`).
//! When the local models are unreachable the pipeline falls back to the
//! deterministic chrono-based extraction here so captures are never lost
//! (`ai_status = "fallback"`).
//!
//! Strict isolation: no `iced`, no UI layer, no application layer.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};

pub use crate::integrations::ai::ask::complete_tape_ask;
pub use crate::integrations::ai::{AiConfig, AiHealthStatus};
use crate::integrations::ai::{AiError, ExtractedTaskCandidate, LlmExtraction, llm, whisper};
use crate::services::ServiceTaskStatus;
use crate::services::ai_tape::{
    DEFAULT_CTX_SIZE, MEETING_SINGLE_PASS_CHARS, MeetingMapNotes, TAPE_TAG, TapeKind,
    assemble_meeting_summary, chunk_excerpt_fallback, classifier_transcript_excerpt,
    dedupe_highlights, first_transcript_sentence, format_chunk_with_markers, format_timestamp_ms,
    is_body_marker_line, map_chunk_char_budget, markers_for_chunks, meeting_reduce_user_text,
    merge_map_notes, normalize_tape_title, parse_map_notes, parse_reduce_notes, parse_tape_kind,
    sanitize_tape_tasks, split_transcript_chunks, tape_tags, user_marker_timestamps_ms,
};
use crate::services::datetime::{
    format_local_iso, format_relative_label, is_overdue, now_local, parse_due_input,
};

/// AI pipeline status label when a local model extraction succeeded.
pub const AI_STATUS_COMPLETED: &str = "completed";
/// AI pipeline status label when the deterministic chrono fallback ran.
pub const AI_STATUS_FALLBACK: &str = "fallback";

const UNTITLED_LABEL: &str = "Quick capture";
const NO_DUE_LABEL: &str = "No due date";
/// Honest title/summary for a voice capture whose audio carried no speech
/// (blank recordings must not be dressed up with a screenshot description).
pub const VOICE_NO_SPEECH_LABEL: &str = "Voice memo (no speech detected)";
/// Longest natural due phrase, in words (`"next friday 9 am"`).
const MAX_DUE_WORDS: usize = 4;

/// Title/summary returned by the pre-LLM bracket-only non-speech gate.
const NO_SPEECH_TITLE: &str = "No speech detected";
const NO_SPEECH_SUMMARY: &str = "No speech was detected in the audio.";
/// Maximum number of topical tags kept from model output.
const MAX_CAPTURE_AI_TAGS: usize = 4;
/// Whisper `initial_prompt` seed clamp, in characters (word-boundary safe).
const WHISPER_OCR_HINT_MAX_CHARS: usize = 170;

/// Filler due hints the model sometimes emits even when no real date/time is
/// stated; deterministic post-processing drops these to `None`.
const INVALID_DUE_TEXTS: &[&str] = &[
    "now",
    "right now",
    "right away",
    "immediately",
    "later",
    "someday",
    "soon",
    "asap",
    "as soon as possible",
    "eventually",
    "whenever",
    "none",
    "null",
    "n/a",
    "unspecified",
    "none stated",
    "not specified",
    "tbd",
    "unknown",
];

/// Words that count as genuine temporal cues in an unparsed due hint:
/// weekdays and relative/anchor keywords, matched whole-word.
const TEMPORAL_CUE_WORDS: &[&str] = &[
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "mon",
    "tue",
    "tues",
    "wed",
    "thu",
    "thur",
    "thurs",
    "fri",
    "sat",
    "sun",
    "today",
    "tonight",
    "tomorrow",
    "yesterday",
    "morning",
    "afternoon",
    "evening",
    "night",
    "lunch",
    "dinner",
    "weekend",
    "week",
    "month",
    "next",
    "this",
    "after",
    "before",
    "until",
    "by",
    "later",
    "soon",
    "eod",
    "asap",
];

/// Date/weekday/clock words that must never survive as topical tags.
const DATE_TIME_TAG_WORDS: &[&str] = &[
    "today",
    "tomorrow",
    "yesterday",
    "tonight",
    "morning",
    "afternoon",
    "evening",
    "night",
    "noon",
    "midnight",
    "week",
    "weekday",
    "weekend",
    "daily",
    "weekly",
    "monthly",
    "yearly",
    "date",
    "day",
    "time",
    "hour",
    "minute",
    "clock",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "mon",
    "tue",
    "tues",
    "wed",
    "thu",
    "thur",
    "fri",
    "sat",
    "sun",
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "jan",
    "feb",
    "mar",
    "apr",
    "jun",
    "jul",
    "aug",
    "sep",
    "sept",
    "oct",
    "nov",
    "dec",
];

/// Generic/process tag words that are not topical.
const GENERIC_TAG_WORDS: &[&str] = &[
    "app",
    "essencia",
    "screenshot",
    "screenshots",
    "note",
    "notes",
    "text",
    "time",
    "extraction",
    "capture",
    "captures",
    "content",
];

/// Bare single-word generic action verbs a small model sometimes emits as
/// whole task titles ("attend", "call", ...). Titles matching one of these
/// are enriched from the capture context by [`enrich_verb_only_task_title`].
const BARE_ACTION_VERBS: &[&str] = &[
    "attend", "call", "send", "buy", "email", "check", "review", "finish", "submit", "pay", "book",
    "schedule", "reply", "read", "write", "fix", "update", "clean", "pick", "drop", "meet",
];

/// Words that trail a task phrase as due-date noise (`"today 14:30"`,
/// `"friday"`, `"tomorrow 9am"`). Deterministic and clock-free.
const DUE_TRAILING_WORDS: &[&str] = &[
    "today",
    "tomorrow",
    "tonight",
    "next",
    "later",
    "soon",
    "week",
    "month",
    "morning",
    "evening",
    "afternoon",
    "noon",
    "midnight",
    "at",
    "by",
    "around",
    "this",
    "on",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "mon",
    "tue",
    "tues",
    "wed",
    "thu",
    "thur",
    "fri",
    "sat",
    "sun",
];

/// `true` when a trailing word looks like due-date noise (a weekday, a
/// modifier, or a time token carrying digits / `:` / `am` / `pm`).
fn is_due_trailing_word(word: &str) -> bool {
    let lowered = word.to_lowercase();
    if lowered.contains(':') || lowered.chars().any(|c| c.is_ascii_digit()) {
        return true;
    }
    DUE_TRAILING_WORDS.contains(&lowered.as_str())
        || lowered.ends_with("am")
        || lowered.ends_with("pm")
        || lowered == "o'clock"
}

/// Leading verbs that mark a repeated list or errand item (`"Get milk"`,
/// `"Buy eggs"`, `"Pick up the passports"`). Two or more extracted tasks
/// that share one of these verbs and the same normalized due key are one
/// shopping/packing list, not N separate tasks.
const LIST_ERRAND_VERBS: &[&str] = &[
    "get", "buy", "pick up", "grab", "pack", "bring", "order", "add", "find", "purchase",
];

/// Split a task title into a known leading list verb (case-insensitive,
/// longest match wins) and its item phrase; `None` when the title has no
/// list verb or nothing actionable after it.
fn split_list_verb(title: &str) -> Option<(&'static str, String)> {
    let trimmed = title.trim();
    let lowered = trimmed.to_lowercase();
    let mut best: Option<&'static str> = None;
    for verb in LIST_ERRAND_VERBS {
        let matched = lowered
            .strip_prefix(*verb)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '));
        if matched && best.is_none_or(|current| verb.len() > current.len()) {
            best = Some(verb);
        }
    }
    let verb = best?;
    let item: String = trimmed.chars().skip(verb.chars().count()).collect();
    let item = item.trim().trim_matches(['.', '!', '?', ',']).to_owned();
    (!item.is_empty()).then_some((verb, item))
}

/// Deterministic grouping key for a task's due text: the resolved instant
/// when one exists, otherwise the lowercased raw label. Tasks sharing a key
/// are due at the same time (`NO_DUE_LABEL` groups everything undated).
fn due_group_key(task: &ExtractedTaskSpec) -> String {
    match task.due_at.as_deref() {
        Some(iso) => format!("resolved:{iso}"),
        None => format!("label:{}", task.due_label.trim().to_lowercase()),
    }
}

/// Deterministic post-processor for the prompt's list-grouping rule: small
/// models split a shopping list into `("Get milk", "Get eggs", "Get bread",
/// "Get coffee")`, so tasks sharing the same leading list verb and the same
/// normalized due key collapse into one combined task
/// (`"Get milk, eggs, bread, coffee"`) that keeps the group's due text.
/// Groups keep their first-appearance order; tasks with a different verb, a
/// different due text, or no list verb stay separate. Pure and clock-free.
pub fn collapse_repeated_list_tasks(tasks: &[ExtractedTaskSpec]) -> Vec<ExtractedTaskSpec> {
    struct Group {
        verb: &'static str,
        due: String,
        items: Vec<String>,
        first: ExtractedTaskSpec,
    }
    let mut groups: Vec<Group> = Vec::new();
    for task in tasks {
        let due = due_group_key(task);
        match split_list_verb(&task.title) {
            Some((verb, item)) => {
                if let Some(group) = groups.iter_mut().find(|g| g.verb == verb && g.due == due) {
                    if !group
                        .items
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(&item))
                    {
                        group.items.push(item);
                    }
                } else {
                    groups.push(Group {
                        verb,
                        due,
                        items: vec![item],
                        first: task.clone(),
                    });
                }
            }
            None => groups.push(Group {
                verb: "",
                due,
                items: Vec::new(),
                first: task.clone(),
            }),
        }
    }
    groups
        .into_iter()
        .map(|group| {
            if group.verb.is_empty() || group.items.len() < 2 {
                return group.first;
            }
            let combined = format!(
                "{} {}",
                capitalize_first(group.verb),
                group.items.join(", ")
            );
            ExtractedTaskSpec {
                title: truncate_label(&combined, 160),
                due_label: group.first.due_label.clone(),
                due_at: group.first.due_at.clone(),
                status: group.first.status,
            }
        })
        .collect()
}

/// Deterministic post-processor for bare verb-only task titles:
/// `("attend", "Reminder: Annual meeting today 14:30", _)` becomes
/// `"Attend annual meeting"`. Multi-word titles and single words that are
/// not generic action verbs stay untouched.
pub fn enrich_verb_only_task_title(
    task_title: &str,
    capture_title: &str,
    utterance: &str,
) -> String {
    let title = task_title.trim();
    if title.split_whitespace().count() != 1 {
        return task_title.to_owned();
    }
    let verb = title.to_lowercase();
    if !BARE_ACTION_VERBS.contains(&verb.as_str()) {
        return task_title.to_owned();
    }
    let phrase = match clean_task_phrase(capture_title).or_else(|| clean_task_phrase(utterance)) {
        Some(phrase) => {
            let lowered = phrase.to_lowercase();
            if lowered == verb {
                return task_title.to_owned();
            }
            if lowered.starts_with(&format!("{verb} ")) {
                let rest = phrase[verb.len() + 1..].trim();
                if rest.is_empty() {
                    return task_title.to_owned();
                }
                rest.to_owned()
            } else {
                phrase
            }
        }
        None => return task_title.to_owned(),
    };
    let mut enriched = capitalize_first(&verb);
    enriched.push(' ');
    enriched.push_str(&phrase.to_lowercase());
    truncate_label(&enriched, 80)
}

/// Strip leading reminder phrasing and trailing due-date words from a
/// capture title or utterance; `None` when nothing actionable remains.
fn clean_task_phrase(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lowered = trimmed.to_lowercase();
    let mut rest = trimmed;
    if lowered.starts_with("reminder:") {
        rest = &trimmed["reminder:".len()..];
    } else {
        for prefix in [
            "remind me to ",
            "remind to ",
            "remember to ",
            "don't forget to ",
            "note to self: ",
            "todo: ",
            "task: ",
            "add a task: ",
            "add task: ",
            "note: ",
        ] {
            if lowered.starts_with(prefix) {
                rest = &trimmed[prefix.len()..];
                break;
            }
        }
    }
    let words: Vec<&str> = rest.split_whitespace().collect();
    let mut end = words.len();
    while end > 0 && is_due_trailing_word(words[end - 1]) {
        end -= 1;
    }
    let kept = words[..end]
        .join(" ")
        .trim_matches(['.', '!', '?', ',', ';'])
        .to_owned();
    (!kept.is_empty()).then_some(kept)
}

fn capitalize_first(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

/// Validates a leading `[MM:SS]` or `[H:MM:SS]` timestamp bracket on a trimmed
/// line and returns the remainder after stripping the timestamp and an optional
/// following `<SpeakerLabel>:` prefix. Returns `None` when the line does not
/// begin with a valid timestamp bracket.
fn strip_leading_timestamp_and_speaker(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('[')?;
    let close = rest.find(']')?;
    let stamp = &rest[..close];
    let mut parts = stamp.split(':');
    let valid_stamp = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(mins), Some(secs), None, None) => {
            mins.len() >= 2
                && mins.chars().all(|c| c.is_ascii_digit())
                && secs.len() == 2
                && secs.chars().all(|c| c.is_ascii_digit())
        }
        (Some(hours), Some(mins), Some(secs), None) => {
            !hours.is_empty()
                && hours.chars().all(|c| c.is_ascii_digit())
                && mins.len() == 2
                && mins.chars().all(|c| c.is_ascii_digit())
                && secs.len() == 2
                && secs.chars().all(|c| c.is_ascii_digit())
        }
        _ => false,
    };
    if !valid_stamp {
        return None;
    }
    let after_ts = &rest[close + 1..];
    let trimmed_after = after_ts.trim_start();
    if trimmed_after.len() < after_ts.len()
        && let Some(colon) = trimmed_after.find(':')
    {
        let label = &trimmed_after[..colon];
        if !label.is_empty() && !label.contains(['[', ']', '\n', '\r']) {
            return Some(&trimmed_after[colon + 1..]);
        }
    }
    Some(after_ts)
}

/// `true` when the text contains only bracketed non-speech markers
/// (`[Music]`, `[BLANK_AUDIO]`, `[silence]`, `[music playing]`, ...) and
/// whitespace — optionally preceded per line by a valid `[MM:SS]` or
/// `[H:MM:SS]` timestamp and `<SpeakerLabel>:` attribution. Plain `<Label>:`
/// prefixes without a leading timestamp bracket are normal text, never
/// non-speech.
pub fn is_bracket_only_non_speech(text: &str) -> bool {
    let mut saw_non_blank_line = false;
    let mut saw_bracket = false;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        saw_non_blank_line = true;
        let body = strip_leading_timestamp_and_speaker(line).unwrap_or(line);
        let mut chars = body.chars();
        while let Some(c) = chars.next() {
            if c == '[' {
                saw_bracket = true;
                let mut closed = false;
                for inner in chars.by_ref() {
                    if inner == '[' {
                        return false;
                    }
                    if inner == ']' {
                        closed = true;
                        break;
                    }
                }
                if !closed {
                    return false;
                }
            } else if !c.is_whitespace() {
                return false;
            }
        }
    }
    saw_non_blank_line && saw_bracket
}

/// Deterministic extraction returned by the pre-LLM non-speech gate.
pub fn non_speech_extraction() -> LlmExtraction {
    LlmExtraction {
        keep_image: false,
        discard_reason: None,
        title: NO_SPEECH_TITLE.to_owned(),
        summary: NO_SPEECH_SUMMARY.to_owned(),
        tags: Vec::new(),
        extracted_tasks: Vec::new(),
    }
}

/// Pre-LLM short-circuit: bracket-only non-speech text with no attached image
/// skips the model entirely and returns the honest no-speech extraction.
pub fn pre_llm_non_speech_extraction(text: &str, has_image: bool) -> Option<LlmExtraction> {
    (!has_image && is_bracket_only_non_speech(text)).then(non_speech_extraction)
}

/// Deterministic post-processing: ensure a summary ends with sentence
/// punctuation, appending a period when it does not.
pub fn ensure_trailing_period(text: &str) -> String {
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

/// True when `text` carries at least one genuine temporal cue: a clock
/// (`HH:MM`), a numeric date (`D/D`), an am/pm time, a standalone 4-digit
/// year (`20xx`), a weekday or month word, or a relative temporal keyword.
/// Pure Rust, no crates: guards against non-date filler ("about the card",
/// "14 Rosewood Lane", "Snapdragon 7s") surviving `sanitize_due_text`.
fn has_temporal_cue(text: &str) -> bool {
    let lower = text.to_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == ':' || chars[i] == '/' {
            // HH:MM or D/D
            if i > 0
                && i + 1 < chars.len()
                && chars[i - 1].is_ascii_digit()
                && chars[i + 1].is_ascii_digit()
            {
                return true;
            }
        }
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let run_len = i - start;
            // Standalone 4-digit year 20xx.
            if run_len == 4 && chars[start] == '2' && chars[start + 1] == '0' {
                return true;
            }
            // \d+\s*(am|pm)\b
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if chars[j..].len() >= 2
                && (chars[j..j + 2] == ['a', 'm'] || chars[j..j + 2] == ['p', 'm'])
                && (j + 2 >= chars.len() || !chars[j + 2].is_alphabetic())
            {
                return true;
            }
            continue;
        }
        if chars[i].is_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i].is_alphabetic() {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if TEMPORAL_CUE_WORDS.contains(&word.as_str()) || month_number(&word).is_some() {
                return true;
            }
            continue;
        }
        i += 1;
    }
    false
}

/// True when a task title is pure capture bookkeeping ("Save this …",
/// "Keep this …", "Bookmark this …", "Check this out") with no separate
/// action clause, so it should not become an extracted task.
pub(crate) fn is_capture_meta_task(title: &str) -> bool {
    let lower = title.trim().to_lowercase();
    let meta = [
        "save this ",
        "keep this ",
        "bookmark this ",
        "check this out",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix));
    if !meta {
        return false;
    }
    let action_clause = [
        " and call",
        " and email",
        " and send",
        " and text",
        " and book",
        " and buy",
        " and remind",
        " for later review",
        " to review",
    ]
    .iter()
    .any(|clause| lower.contains(clause));
    !action_clause
}

/// Deterministic post-processing for model due hints: drop filler/invalid
/// values and clearly invalid dates/clock tokens to `None`, while keeping
/// valid parsed hints and unresolved-but-plausible natural phrases (e.g.
/// `"after work"`, `"this week"`), matching Mobile `pipeline.rs`.
pub fn sanitize_due_text(due_text: Option<&str>, now: NaiveDateTime) -> Option<String> {
    let trimmed = due_text?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    let key = lower
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ',' | ';' | '!' | '?'))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if INVALID_DUE_TEXTS.contains(&key.as_str()) {
        return None;
    }
    if parse_due_input(trimmed, now).is_some() {
        return Some(trimmed.to_owned());
    }
    if is_invalid_date_text(trimmed, now) {
        return None;
    }
    if !has_temporal_cue(&lower) {
        return None;
    }
    Some(trimmed.to_owned())
}

fn month_number(token: &str) -> Option<u32> {
    match token {
        "january" | "jan" => Some(1),
        "february" | "feb" => Some(2),
        "march" | "mar" => Some(3),
        "april" | "apr" => Some(4),
        "may" => Some(5),
        "june" | "jun" => Some(6),
        "july" | "jul" => Some(7),
        "august" | "aug" => Some(8),
        "september" | "sep" | "sept" => Some(9),
        "october" | "oct" => Some(10),
        "november" | "nov" => Some(11),
        "december" | "dec" => Some(12),
        _ => None,
    }
}

fn looks_like_clock_token(token: &str) -> bool {
    let cleaned = token.trim_matches(|c: char| matches!(c, '.' | ',' | ';'));
    cleaned.chars().any(|c| c.is_ascii_digit())
        && (cleaned.contains(':')
            || cleaned.ends_with("am")
            || cleaned.ends_with("pm")
            || cleaned.ends_with("a.m.")
            || cleaned.ends_with("p.m."))
}

fn is_valid_clock_token(raw: &str) -> bool {
    let token = raw
        .trim_matches(|c: char| matches!(c, '.' | ',' | ';'))
        .to_lowercase();
    if token.is_empty() {
        return false;
    }
    if NaiveTime::parse_from_str(&token, "%H:%M:%S").is_ok()
        || NaiveTime::parse_from_str(&token, "%H:%M").is_ok()
    {
        return true;
    }
    let normalized = token.replace("a.m.", "am").replace("p.m.", "pm");
    let (digits, pm) = if let Some(rest) = normalized.strip_suffix("pm") {
        (rest, true)
    } else if let Some(rest) = normalized.strip_suffix("am") {
        (rest, false)
    } else {
        return false;
    };
    let digits = digits.trim();
    let (hour, minute) = match digits.split_once(':') {
        Some((h, m)) => (h.parse::<u32>().ok(), m.parse::<u32>().ok()),
        None => (digits.parse::<u32>().ok(), Some(0)),
    };
    let (Some(hour), Some(minute)) = (hour, minute) else {
        return false;
    };
    if minute > 59 {
        return false;
    }
    let hour_24h = pm && (13..=23).contains(&hour);
    (1..=12).contains(&hour) || hour_24h
}

fn is_valid_numeric_date_token(token: &str, now: NaiveDateTime) -> bool {
    let (date_part, time_part) = match token.split_once('t') {
        Some((date, time)) => (date, Some(time)),
        None => (token, None),
    };
    if let Some(time) = time_part
        && !is_valid_clock_token(time)
    {
        return false;
    }
    if date_part.contains('/') {
        let parts: Vec<&str> = date_part.split('/').filter(|p| !p.is_empty()).collect();
        return match parts.as_slice() {
            [y, m, d] if y.len() == 4 => {
                let (Ok(y), Ok(m), Ok(d)) = (y.parse::<i32>(), m.parse::<u32>(), d.parse::<u32>())
                else {
                    return false;
                };
                NaiveDate::from_ymd_opt(y, m, d).is_some()
            }
            [a, b, c] => {
                let (Some(a), Some(b), Some(c)) = (
                    a.parse::<u32>().ok(),
                    b.parse::<u32>().ok(),
                    c.parse::<u32>().ok(),
                ) else {
                    return false;
                };
                NaiveDate::from_ymd_opt(c as i32, a, b).is_some()
                    || NaiveDate::from_ymd_opt(c as i32, b, a).is_some()
            }
            [a, b] => {
                let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) else {
                    return false;
                };
                let year = now.year();
                NaiveDate::from_ymd_opt(year, a, b).is_some()
                    || NaiveDate::from_ymd_opt(year, b, a).is_some()
            }
            _ => false,
        };
    }
    let parts: Vec<&str> = date_part.split('-').filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        [y, m, d] if y.len() == 4 => y
            .parse::<i32>()
            .ok()
            .zip(m.parse::<u32>().ok())
            .zip(d.parse::<u32>().ok())
            .and_then(|((y, m), d)| NaiveDate::from_ymd_opt(y, m, d))
            .is_some(),
        [a, b] => {
            let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) else {
                return false;
            };
            let year = now.year();
            NaiveDate::from_ymd_opt(year, a, b).is_some()
                || NaiveDate::from_ymd_opt(year, b, a).is_some()
        }
        _ => false,
    }
}

fn is_invalid_date_text(raw: &str, now: NaiveDateTime) -> bool {
    let tokens: Vec<String> = raw
        .split_whitespace()
        .map(|token| {
            token
                .trim_matches(|c: char| matches!(c, ',' | ';' | '(' | ')' | '"' | '\''))
                .to_lowercase()
        })
        .filter(|token| !token.is_empty())
        .collect();

    let mut month: Option<u32> = None;
    let mut day_numbers: Vec<u32> = Vec::new();
    for token in &tokens {
        if looks_like_clock_token(token) {
            if !is_valid_clock_token(token) {
                return true;
            }
            continue;
        }
        if (token.contains('-') || token.contains('/'))
            && token.chars().any(|c| c.is_ascii_digit())
            && token
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '-' | '/' | '.' | 't' | ':'))
        {
            if !is_valid_numeric_date_token(token, now) {
                return true;
            }
            continue;
        }
        let alphabetic: String = token.chars().filter(|c| c.is_ascii_alphabetic()).collect();
        if month.is_none()
            && let Some(number) = month_number(&alphabetic)
        {
            month = Some(number);
            continue;
        }
        let core = token.trim_matches(|c: char| !c.is_ascii_digit());
        if !core.is_empty()
            && core.chars().all(|c| c.is_ascii_digit())
            && let Ok(number) = core.parse::<u32>()
        {
            day_numbers.push(number);
        }
    }

    if let Some(month) = month {
        let year = day_numbers
            .iter()
            .copied()
            .find(|&number| number >= 1000)
            .unwrap_or(now.year() as u32);
        let day = day_numbers
            .iter()
            .copied()
            .find(|&number| number <= 31)
            .or_else(|| day_numbers.iter().copied().find(|&number| number < 1000));
        if let Some(day) = day
            && NaiveDate::from_ymd_opt(year as i32, month, day).is_none()
        {
            return true;
        }
        if day_numbers
            .iter()
            .any(|&number| number < 1000 && number != day.unwrap_or(number) && number > 31)
        {
            return true;
        }
    }
    false
}

fn is_time_or_date_tag(tag: &str) -> bool {
    if DATE_TIME_TAG_WORDS.contains(&tag) {
        return true;
    }
    if !tag.chars().any(|c| c.is_ascii_digit()) {
        return false;
    }
    // Bare numbers and clock/date-like tokens such as 14:30, 5pm,
    // 2026-12-18, 12/25.
    if tag
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, ':' | '-' | '/' | '.' | 'a' | 'm' | 'p'))
    {
        return true;
    }
    tag.split(|c: char| !c.is_ascii_alphabetic())
        .filter(|part| !part.is_empty())
        .any(|part| month_number(part).is_some() || DATE_TIME_TAG_WORDS.contains(&part))
}

fn is_filtered_tag(tag: &str) -> bool {
    GENERIC_TAG_WORDS.contains(&tag) || is_time_or_date_tag(tag)
}

fn normalize_tag(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_start_matches('#')
        .trim()
        .trim_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?'));
    if trimmed.is_empty() {
        return None;
    }
    let lowered = trimmed.to_lowercase().replace('_', " ");
    let joined = lowered.split_whitespace().collect::<Vec<_>>().join("-");
    let label = joined
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if label.is_empty() || is_filtered_tag(&label) {
        None
    } else {
        Some(label)
    }
}

/// Deterministic post-processing for model tags: lowercase, hyphenate
/// multiword topics, drop time/date/generic words, dedupe, and cap at 4.
pub fn normalize_capture_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in tags {
        let Some(label) = normalize_tag(raw) else {
            continue;
        };
        if out.iter().any(|existing| existing == &label) {
            continue;
        }
        if out.len() >= MAX_CAPTURE_AI_TAGS {
            break;
        }
        out.push(label);
    }
    out
}

/// One capture ready for AI processing, produced by the capture hotkeys.
/// No `PartialEq`/`Eq`: the shared cancellation flag is an `Arc<AtomicBool>`,
/// which is neither — pipeline outputs carry the comparison surface.
#[derive(Clone, Default)]
pub struct CapturePipelineInput {
    /// Capture identifier the output will be written back to.
    pub capture_id: String,
    /// Typed quick-note text (may be empty for voice-only captures).
    pub text: String,
    /// Path of the captured screenshot PNG, if one was taken.
    pub image_path: Option<String>,
    /// Path of the recorded WAV audio, if a voice note was recorded.
    pub audio_path: Option<String>,
    /// Shared cooperative-cancellation flag: when set, the pipeline stops
    /// at the next stage boundary (before any further LLM/Whisper HTTP call)
    /// and the runtime discards the output instead of committing it.
    pub cancellation: Option<Arc<AtomicBool>>,
    /// Meeting/Tape Mode (mobile ADR-0111 parity, Tape Mode slice 1): force
    /// the classifier + chunked Map-Reduce pipeline even for a short
    /// transcript. Set by the shell from a capture tagged `tape`
    /// (canonical) or `meeting` (legacy spelling); transcripts longer than
    /// [`MEETING_SINGLE_PASS_CHARS`] route there automatically.
    pub is_meeting: bool,
    /// Transcript stored on the capture from a previous run (re-process):
    /// when non-blank the pipeline reuses it verbatim instead of paying for
    /// Whisper again — the audio file never changes between runs.
    pub existing_transcript: Option<String>,
    /// Live stage-progress observer
    /// (`"transcribe"`/`"processing"`/`"classify"`/`"map"`/`"reduce"`,
    /// completed, total) — the runtime mirrors it into the inspector
    /// telemetry strip.
    pub progress: Option<AiProgressObserver>,
    /// Optional `Default tape type` override from `Settings > Tape`
    /// (Desktop ADR-0011). When `Some(kind)`, skips `TAPE_CLASSIFY_PROMPT`
    /// and routes straight into that kind's Map/Reduce prompts.
    pub tape_kind_override: Option<TapeKind>,
    /// Automatic on-device speaker separation toggle (`Settings > Tape`).
    pub tape_diarization_enabled: bool,
    /// Resolved optional speaker diarization ONNX paths
    /// `(segmentation, embedding)` for the active Built-in/custom setup.
    pub diarization_model_paths: Option<(std::path::PathBuf, std::path::PathBuf)>,
    /// Active saved voice profiles loaded from SQLite for cluster matching.
    pub speaker_profiles: Vec<essencia_core::diarization::SpeakerProfileRef>,
}

/// Live pipeline progress callback: `(stage, completed, total)` ticks the
/// runtime mirrors into the inspector telemetry strip per poll.
pub type AiProgressObserver = Arc<dyn Fn(&'static str, u64, u64) + Send + Sync>;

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
    /// Normalized topical tags (lowercased, filtered, deduplicated, capped at 4).
    pub tags: Vec<String>,
    /// Structured task candidates with resolved due dates.
    pub extracted_tasks: Vec<ExtractedTaskSpec>,
    /// Speaker-attributed transcript segments produced by Tape diarization.
    pub tape_segments: Vec<essencia_core::diarization::AttributedSegment>,
}

/// Shared interface for every capture-intelligence backend: the local AI
/// stack (ADR-0005 § 1).
/// Note: `async fn` in a trait makes this interface non-object-safe; use
/// enum dispatch through [`CapturePipeline`] instead of `dyn`.
pub trait CaptureProcessor {
    /// Process one capture and return its enriched output.
    fn process(
        &self,
        input: CapturePipelineInput,
    ) -> impl std::future::Future<Output = CapturePipelineOutput> + Send;
}

/// Default desktop processor: Whisper ASR + `llama.cpp` (Qwen 3.5) multimodal
/// extraction, with the deterministic chrono fallback offline.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalAiProcessor {
    /// Endpoint configuration for the local model servers.
    pub config: AiConfig,
}

/// Cooperative-cancellation check for the shared job flag: `true` once the
/// user stopped this capture's AI job.
fn cancelled(input: &CapturePipelineInput) -> bool {
    input
        .cancellation
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Acquire))
}

impl CaptureProcessor for LocalAiProcessor {
    async fn process(&self, input: CapturePipelineInput) -> CapturePipelineOutput {
        let now = now_local();
        // Cooperative cancellation: a stopped job never reaches the LLM /
        // Whisper HTTP path — every stage boundary re-checks the shared flag
        // first and short-circuits to the deterministic output, which the
        // runtime discards instead of committing.
        if cancelled(&input) {
            return fallback_output(&input, &input.text, None, now);
        }
        let image = input.image_path.as_deref().map(Path::new);
        let had_image = image.is_some();
        // Vision-first: the Stage 1 gate runs ahead of Whisper whenever an
        // image is attached, so its OCR text can seed the ASR pass. Hard
        // gate failures degrade the extraction to the deterministic
        // fallback, exactly like the legacy single-call path.
        let gate = match llm::vision_gate(&self.config, image).await {
            Ok(gate) => gate,
            Err(err) => {
                tracing::warn!(
                    %err,
                    "ai: Stage 1 vision gate failed — falling back to the deterministic capture output"
                );
                None
            }
        };
        let ocr_seed = gate.as_ref().and_then(useful_content_ocr_seed);
        if cancelled(&input) {
            return fallback_output(&input, &input.text, None, now);
        }
        let mut tape_segments: Vec<essencia_core::diarization::AttributedSegment> = Vec::new();
        let transcript = match input.existing_transcript.as_deref() {
            // Re-process: a stored transcript is reused verbatim — the audio
            // file never changes between runs, so Whisper never re-runs.
            Some(existing) if !existing.trim().is_empty() => Some(existing.to_owned()),
            _ => match input.audio_path.as_deref() {
                Some(path) => {
                    let cancel = input.cancellation.clone().unwrap_or_default();
                    let progress = input.progress.clone();
                    let mut callback = move |done: u64, total: u64| {
                        if let Some(progress) = &progress {
                            progress("transcribe", done, total);
                        }
                    };
                    if input.is_meeting
                        && input.tape_diarization_enabled
                        && let Some((seg_path, emb_path)) = input.diarization_model_paths.clone()
                    {
                        match whisper::transcribe_wav_chunked_timed(
                            &self.config,
                            Path::new(path),
                            ocr_seed.as_deref(),
                            &cancel,
                            Some(&mut callback),
                        )
                        .await
                        {
                            Ok(timed_segments)
                                if !timed_segments.is_empty() && !cancelled(&input) =>
                            {
                                let joined = timed_segments
                                    .iter()
                                    .map(|s| s.text.trim())
                                    .filter(|s| !s.is_empty())
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                if is_bracket_only_non_speech(&joined) {
                                    Some(joined)
                                } else {
                                    report_progress(&input, "diarize", 0, 1);
                                    let wav_buf = std::path::PathBuf::from(path);
                                    let diarize_res = tokio::task::spawn_blocking(move || {
                                        crate::integrations::ai::diarization::diarize_wav(
                                            &seg_path, &emb_path, &wav_buf, 4,
                                        )
                                    })
                                    .await;
                                    report_progress(&input, "diarize", 1, 1);
                                    match diarize_res {
                                        Ok(Ok(out)) if !out.turns.is_empty() => {
                                            let matches =
                                                essencia_core::diarization::match_clusters_to_profiles(
                                                    &out.clusters,
                                                    &input.speaker_profiles,
                                                    essencia_core::diarization::DEFAULT_VOICE_MATCH_THRESHOLD,
                                                );
                                            let attributed =
                                                essencia_core::diarization::align_transcript_with_turns(
                                                    &timed_segments,
                                                    &out.turns,
                                                    &matches,
                                                );
                                            let formatted =
                                                essencia_core::diarization::format_attributed_transcript(
                                                    &attributed,
                                                );
                                            tape_segments = attributed;
                                            Some(formatted)
                                        }
                                        Ok(Ok(_)) => {
                                            tracing::warn!(
                                                "ai: speaker diarization returned 0 turns — falling back to plain transcript"
                                            );
                                            let marker_ms = user_marker_timestamps_ms(&input.text);
                                            Some(whisper::format_plain_timed_segments_with_markers(
                                                &timed_segments,
                                                &marker_ms,
                                            ))
                                        }
                                        Ok(Err(err)) => {
                                            tracing::warn!(%err, "ai: speaker diarization failed — falling back to plain transcript");
                                            let marker_ms = user_marker_timestamps_ms(&input.text);
                                            Some(whisper::format_plain_timed_segments_with_markers(
                                                &timed_segments,
                                                &marker_ms,
                                            ))
                                        }
                                        Err(err) => {
                                            tracing::warn!(%err, "ai: speaker diarization task panicked — falling back to plain transcript");
                                            let marker_ms = user_marker_timestamps_ms(&input.text);
                                            Some(whisper::format_plain_timed_segments_with_markers(
                                                &timed_segments,
                                                &marker_ms,
                                            ))
                                        }
                                    }
                                }
                            }
                            Ok(_) if cancelled(&input) => None,
                            Ok(_) => None,
                            Err(err) if cancelled(&input) => {
                                tracing::debug!(%err, "ai: timed transcription cancelled");
                                None
                            }
                            Err(err) => {
                                tracing::warn!(%err, "ai: timed whisper failed — falling back to standard chunked transcribe");
                                let progress2 = input.progress.clone();
                                let mut callback2 = move |done: u64, total: u64| {
                                    if let Some(progress) = &progress2 {
                                        progress("transcribe", done, total);
                                    }
                                };
                                whisper::transcribe_wav_chunked(
                                    &self.config,
                                    Path::new(path),
                                    ocr_seed.as_deref(),
                                    &cancel,
                                    Some(&mut callback2),
                                )
                                .await
                                .ok()
                                .map(|text| text.trim().to_owned())
                                .filter(|text| !text.is_empty())
                            }
                        }
                    } else {
                        // Blank normalization (mobile parity): a fully
                        // silent chunked run decodes to Ok(""), which must
                        // become None so the no-speech fallback labels the
                        // capture instead of storing an empty transcript.
                        whisper::transcribe_wav_chunked(
                            &self.config,
                            Path::new(path),
                            ocr_seed.as_deref(),
                            &cancel,
                            Some(&mut callback),
                        )
                        .await
                        .ok()
                        .map(|text| text.trim().to_owned())
                        .filter(|text| !text.is_empty())
                    }
                }
                None => None,
            },
        };
        let utterance = utterance_text(&input.text, transcript.as_deref());
        // Meeting/Tape Mode (ADR-0111 Phase 1, Tape Mode slice 1): a long
        // recording cannot fit one Stage 2 prompt, and captures tagged
        // `tape` (canonical) or `meeting` (legacy) route here via the
        // shell-set `is_meeting` flag. The user's body markers stay
        // untouched and the full transcript travels in its own field.
        let meeting = input.is_meeting
            || transcript
                .as_deref()
                .is_some_and(|text| text.chars().count() > MEETING_SINGLE_PASS_CHARS);
        if meeting {
            if cancelled(&input) {
                return meeting_fallback(&input, transcript, tape_segments, now);
            }
            // Tape-path bracket-only no-speech gate (mobile parity): a
            // whisper "[BLANK_AUDIO]" / "[music playing]" marker carries no
            // spoken words, and map-reduce would narrate a fabricated
            // meeting summary from it. Return the deterministic fallback
            // with zero LLM calls; the raw marker never reaches the title or
            // the stored transcript, and the user's body markers stay
            // untouched. Real speech after a marker still runs map-reduce.
            if transcript
                .as_deref()
                .is_some_and(is_bracket_only_non_speech)
            {
                return meeting_fallback(&input, None, Vec::new(), now);
            }
            if let Some(mut out) =
                run_meeting_map_reduce(&input, &self.config, transcript.clone(), now).await
            {
                out.tape_segments = tape_segments;
                return out;
            }
            // Cancelled or every stage failed: keep the honest deterministic
            // result rather than dropping the transcript or the markers.
            return meeting_fallback(&input, transcript, tape_segments, now);
        }
        let stage2_utterance = sanitize_stage2_utterance(&input.text, &utterance, had_image);
        if cancelled(&input) {
            return fallback_output(&input, &utterance, transcript, now);
        }
        // The pre-LLM non-speech gate only fires for captures without an
        // attached image; images get the full vision-gated path.
        let extraction_result = match pre_llm_non_speech_extraction(&stage2_utterance, had_image) {
            Some(extraction) => Ok(extraction),
            None => {
                // Flip the telemetry strip from "Transcribing" to the
                // generic "Processing" label once Whisper finishes and
                // Stage 2 actually runs.
                report_progress(&input, "processing", 0, 1);
                llm::stage2_extraction(&self.config, &stage2_utterance, image, gate.as_ref()).await
            }
        };
        if cancelled(&input) {
            return fallback_output(&input, &utterance, transcript, now);
        }
        match extraction_result {
            Ok(extraction) => {
                from_extraction(&input, extraction, transcript, &utterance, now).await
            }
            Err(err) => {
                tracing::warn!(
                    %err,
                    "ai: llm extraction failed — falling back to the deterministic capture output"
                );
                fallback_output(&input, &utterance, transcript, now)
            }
        }
    }
}

/// OCR text of a `useful_content` Stage 1 gate, cleaned into a Whisper
/// `initial_prompt` seed ([`whisper_ocr_hint`]); `None` for every other
/// screen class (`None` for lockscreen/homescreen).
fn useful_content_ocr_seed(gate: &llm::VisionGateResult) -> Option<String> {
    (gate
        .screen_type
        .trim()
        .eq_ignore_ascii_case("useful_content"))
    .then(|| whisper_ocr_hint(&gate.ocr_text))?
}

/// Clean Stage 1 OCR text into a Whisper `initial_prompt` seed: collapse
/// whitespace/newlines, deduplicate repeated lines and tokens, and clamp at
/// a word boundary to [`WHISPER_OCR_HINT_MAX_CHARS`]. `None` when nothing
/// meaningful remains, so empty OCR never seeds the ASR pass.
fn whisper_ocr_hint(ocr_text: &str) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in ocr_text.lines() {
        let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            continue;
        }
        if !lines.contains(&collapsed) {
            lines.push(collapsed);
        }
    }
    if lines.is_empty() {
        return None;
    }
    let mut seen_tokens: Vec<&str> = Vec::new();
    let mut kept_words: Vec<&str> = Vec::new();
    let mut used_chars = 0usize;
    'lines: for line in &lines {
        let mut separator = if kept_words.is_empty() { 0 } else { 1 };
        for word in line.split_whitespace() {
            if seen_tokens.contains(&word) {
                continue;
            }
            let overflow = used_chars + separator + word.chars().count();
            if overflow > WHISPER_OCR_HINT_MAX_CHARS {
                break 'lines;
            }
            used_chars = overflow;
            separator = 1;
            seen_tokens.push(word);
            kept_words.push(word);
        }
    }
    let hint = kept_words.join(" ");
    (!hint.is_empty()).then_some(hint)
}

/// Enum-dispatched pipeline selector so callers stay object-safe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapturePipeline {
    /// Local `llama.cpp` (Qwen 3.5) + Whisper stack (default desktop capture path).
    Local(LocalAiProcessor),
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
    // Voice-only capture with no transcript: the fallback has nothing to
    // extract, so label it honestly rather than "Quick capture".
    let title = if input.audio_path.is_some()
        && transcript.as_deref().is_none_or(is_bracket_only_non_speech)
        && input.text.trim().is_empty()
    {
        VOICE_NO_SPEECH_LABEL.to_owned()
    } else {
        match due {
            Some((_, cut)) => title_from_words(utterance, cut),
            None => fallback_title(utterance),
        }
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
        tags: Vec::new(),
        extracted_tasks,
        tape_segments: Vec::new(),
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

/// Report one Meeting Mode stage-progress tick through the input's observer
/// (a no-op when the caller has no observer attached).
fn report_progress(input: &CapturePipelineInput, stage: &'static str, completed: u64, total: u64) {
    if let Some(progress) = &input.progress {
        progress(stage, completed, total);
    }
}

/// Structured metrics for the headless long-audio Tape bench
/// (`src/bin/long_tape_bench.rs`): the classify + Map-Reduce run outcome of
/// the production pipeline, so the bench can score every stage without
/// re-implementing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapeBenchExtraction {
    /// Kind the classifier judged (or the Settings override), `None` when
    /// the run stopped before the classify stage.
    pub got_kind: Option<TapeKind>,
    /// Transcript chunks the Map stage condensed (0 before chunking).
    pub map_chunk_count: usize,
    /// `true` when the Reduce JSON parsed — first attempt or the single
    /// formatting retry (Map parse failures degrade per chunk instead).
    pub parse_ok: bool,
    /// Honest failure reason when `output` is `None` (cancelled, empty
    /// chunks, or a failed Reduce).
    pub error: Option<String>,
    /// Fully processed output when the run completed.
    pub output: Option<CapturePipelineOutput>,
}

/// Meeting/Tape Mode Map-Reduce, measured (mobile ADR-0111 Phase 1, Tape
/// Mode slice 1): classify the transcript, chunk it, condense each chunk
/// with the Map stage (user markers injected as a "Marked moments:"
/// header), merge the notes, and finish with one Reduce call. `output`
/// stays `None` when the run was cancelled or Reduce produced nothing
/// usable, so the caller falls back honestly instead of dropping the
/// transcript; `error` records why. Map replies that fail to parse degrade
/// to a raw chunk excerpt individually; Reduce earns exactly one retry.
async fn run_meeting_map_reduce_measured(
    input: &CapturePipelineInput,
    config: &AiConfig,
    transcript: Option<String>,
    now: NaiveDateTime,
) -> TapeBenchExtraction {
    let mut measured = TapeBenchExtraction {
        got_kind: None,
        map_chunk_count: 0,
        parse_ok: false,
        error: None,
        output: None,
    };
    let Some(transcript) = transcript else {
        measured.error = Some("no transcript supplied".to_owned());
        return measured;
    };
    if cancelled(input) {
        measured.error = Some("run cancelled before classify".to_owned());
        return measured;
    }
    let budget = map_chunk_char_budget(DEFAULT_CTX_SIZE);
    let chunks = split_transcript_chunks(&transcript, budget);
    if chunks.is_empty() {
        measured.error = Some("transcript produced no chunks".to_owned());
        return measured;
    }
    measured.map_chunk_count = chunks.len();

    // Classify before Map unless Settings > Tape pins a fixed tape type
    // (ADR-0011). Marker-agnostic input; fail-open to General on any error.
    let kind = if let Some(forced) = input.tape_kind_override {
        forced
    } else {
        report_progress(input, "classify", 0, 1);
        let classified = run_tape_classify(config, &transcript).await;
        report_progress(input, "classify", 1, 1);
        classified
    };
    measured.got_kind = Some(kind);

    // Marker emphasis: the user's `[MM:SS]` body markers are injected
    // per chunk as a "Marked moments:" header — never into the Reduce
    // input for multi-chunk runs and never prepended to Highlights.
    let marker_ms = user_marker_timestamps_ms(&input.text);
    let chunk_markers = markers_for_chunks(&marker_ms, &chunks);
    let chunk_marker_headers: Vec<Vec<String>> = chunk_markers
        .iter()
        .map(|markers| {
            markers
                .iter()
                .map(|&moment| format_timestamp_ms(moment))
                .collect()
        })
        .collect();

    // Map: one condensed note per chunk. A single chunk short-circuits
    // straight to Reduce — summarizing a chunk that already fits is waste.
    let mut notes: Vec<MeetingMapNotes> = Vec::new();
    if chunks.len() > 1 {
        for (index, chunk) in chunks.iter().enumerate() {
            if cancelled(input) {
                measured.error = Some("run cancelled during Map".to_owned());
                return measured;
            }
            report_progress(
                input,
                "map",
                u64::try_from(index).unwrap_or(0),
                chunks.len() as u64,
            );
            let chunk_input = format_chunk_with_markers(chunk, &chunk_marker_headers[index]);
            let reply = llm::complete_structured_json(
                config,
                &llm::tape_map_prompt(kind),
                &llm::meeting_map_response_format(),
                &chunk_input,
                // Tape Map notes are deterministic: thinking stays OFF
                // even when the global config enables it.
                false,
            )
            .await;
            notes.push(match reply {
                Ok(value) => {
                    parse_map_notes(value).unwrap_or_else(|_| chunk_excerpt_fallback(chunk))
                }
                // An unreadable chunk keeps its own text as the note.
                Err(err) => {
                    tracing::warn!(%err, "ai: meeting map chunk failed — keeping the excerpt");
                    chunk_excerpt_fallback(chunk)
                }
            });
        }
    }
    report_progress(input, "map", chunks.len() as u64, chunks.len() as u64);

    // Reduce: merge the notes (or the single chunk itself) into one record.
    if cancelled(input) {
        measured.error = Some("run cancelled before Reduce".to_owned());
        return measured;
    }
    report_progress(input, "reduce", 0, 1);
    let merged = merge_map_notes(&notes);
    // Single-chunk short-circuit: hand the chunk — with its marker header
    // — straight to Reduce. Multi-chunk Reduce sees only the merged
    // notes; raw markers never re-enter its input.
    let reduce_source = if chunks.len() == 1 {
        format_chunk_with_markers(&chunks[0], &chunk_marker_headers[0])
    } else {
        merged.overview.clone()
    };
    let user_text = meeting_reduce_user_text(&reduce_source, &merged);
    let reduce = match llm::complete_structured_json(
        config,
        &llm::tape_reduce_prompt(kind),
        &llm::meeting_reduce_response_format(),
        &user_text,
        // Tape Reduce is deterministic like Map: thinking stays OFF.
        false,
    )
    .await
    .and_then(parse_reduce_notes)
    {
        Ok(reduce) => reduce,
        Err(first_err) => {
            // Reduce is the one call whose parse failure sinks the whole run
            // (Map chunks degrade individually), so a PARSE failure earns
            // exactly one retry with a formatting nudge; transport /
            // availability failures (HTTP 5xx, unreachable) never retry.
            if !matches!(first_err, AiError::Parse(_)) {
                tracing::warn!(%first_err, "ai: meeting reduce failed — not retried");
                measured.error = Some(format!("meeting reduce failed: {first_err}"));
                return measured;
            }
            if cancelled(input) {
                measured.error = Some("run cancelled before the Reduce retry".to_owned());
                return measured;
            }
            tracing::warn!(%first_err, "ai: meeting reduce parse failed — retrying once");
            let nudged = format!(
                "{user_text}\n\nReturn ONLY a single valid JSON object matching the required keys."
            );
            match llm::complete_structured_json(
                config,
                &llm::tape_reduce_prompt(kind),
                &llm::meeting_reduce_response_format(),
                &nudged,
                // The retry mirrors the first attempt: thinking stays OFF.
                false,
            )
            .await
            .and_then(parse_reduce_notes)
            {
                Ok(reduced) => reduced,
                Err(retry_err) => {
                    measured.error =
                        Some(format!("meeting reduce parse failed twice: {retry_err}"));
                    return measured;
                }
            }
        }
    };
    measured.parse_ok = true;
    report_progress(input, "reduce", 1, 1);

    let title = if reduce.title.trim().is_empty() {
        // Transcript-backed title: the first spoken sentence, never the
        // user's bare `[MM:SS]` marker line (Tape Mode slice 1).
        let sentence = first_transcript_sentence(&transcript);
        let sentence = sentence.trim();
        if sentence.is_empty() {
            fallback_title(&transcript)
        } else {
            truncate_label(sentence, 80)
        }
    } else {
        normalize_tape_title(&strip_narrator_prefix(reduce.title.trim()))
    };
    // Highlights stay clean prose: no raw marker prepending.
    let highlights = dedupe_highlights(&reduce.highlights);
    let summary = assemble_meeting_summary(
        kind,
        &reduce.overview,
        &reduce.key_points,
        &reduce.open_items,
        &highlights,
    );
    let summary = if summary.trim().is_empty() {
        title.clone()
    } else {
        ensure_trailing_period(&summary)
    };
    let extracted_tasks = tasks_from_candidates(
        &sanitize_tape_tasks(&reduce.tasks, &transcript, &marker_ms),
        now,
    );
    measured.output = Some(CapturePipelineOutput {
        capture_id: input.capture_id.clone(),
        title,
        summary,
        // Markers only: the transcript never overwrites the user's body.
        body: input.text.trim().to_owned(),
        transcript: Some(transcript),
        image_asset: input.image_path.clone(),
        ai_status: AI_STATUS_COMPLETED.to_owned(),
        ai_discarded_image: false,
        tags: tape_tags(&reduce.tags),
        extracted_tasks,
        tape_segments: Vec::new(),
    });
    measured
}

/// Meeting/Tape Mode Map-Reduce entry point for production callers: the
/// measured run's `output` — `None` when the run was cancelled or Reduce
/// produced nothing usable, so the caller falls back honestly instead of
/// dropping the transcript.
async fn run_meeting_map_reduce(
    input: &CapturePipelineInput,
    config: &AiConfig,
    transcript: Option<String>,
    now: NaiveDateTime,
) -> Option<CapturePipelineOutput> {
    run_meeting_map_reduce_measured(input, config, transcript, now)
        .await
        .output
}

/// Tape bench hook (`src/bin/long_tape_bench.rs`): runs the exact production
/// classify + Map-Reduce + guards flow — identical prompts and LLM calls,
/// zero prompt changes — and additionally reports structured metrics for the
/// bench scoreboard.
pub async fn run_meeting_map_reduce_bench(
    input: &CapturePipelineInput,
    config: &AiConfig,
    transcript: Option<String>,
    now: NaiveDateTime,
) -> TapeBenchExtraction {
    run_meeting_map_reduce_measured(input, config, transcript, now).await
}

/// Tape Mode classifier (slice 1): one cheap call over the marker-agnostic
/// transcript excerpt (temperature 0.0 and a 24-token cap inside the LLM
/// call). Any backend/parse failure degrades honestly to
/// [`TapeKind::General`] (fail-open) — a classifier hiccup never sinks a
/// meeting run.
async fn run_tape_classify(config: &AiConfig, transcript: &str) -> TapeKind {
    let excerpt = classifier_transcript_excerpt(transcript);
    match llm::complete_tape_classify(config, &excerpt).await {
        Ok(kind) => parse_tape_kind(&kind),
        Err(err) => {
            tracing::warn!(%err, "ai: tape classify failed — defaulting to general");
            TapeKind::General
        }
    }
}

/// Honest Meeting/Tape Mode result when Map-Reduce was cancelled or produced
/// nothing usable: the full transcript and the user's markers are kept, and
/// the canonical `tape` tag is applied. Never fabricated model output. The
/// title derives from the first transcript sentence, else the first
/// free-text body line, else `"Tape"` — never a bare `[MM:SS]` marker stamp
/// (deep-sweep fix: markers are moments, not titles).
fn meeting_fallback(
    input: &CapturePipelineInput,
    transcript: Option<String>,
    tape_segments: Vec<essencia_core::diarization::AttributedSegment>,
    now: NaiveDateTime,
) -> CapturePipelineOutput {
    let utterance = transcript
        .as_deref()
        .map(first_transcript_sentence)
        .filter(|sentence| !sentence.trim().is_empty())
        .or_else(|| {
            input
                .text
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty() && !is_body_marker_line(line))
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "Tape".to_owned());
    let mut out = fallback_output(input, &utterance, transcript, now);
    // Markers only: the fallback never pastes the transcript over the
    // user's body either — it travels in `transcript`.
    out.body = input.text.trim().to_owned();
    out.tags = vec![TAPE_TAG.to_owned()];
    out.tape_segments = tape_segments;
    out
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
            let Some(hint) = sanitize_due_text(candidate.due_text.as_deref(), now) else {
                return Some(ExtractedTaskSpec {
                    title: title.to_owned(),
                    due_label: NO_DUE_LABEL.to_owned(),
                    due_at: None,
                    status: ServiceTaskStatus::Upcoming,
                });
            };
            match parse_due_input(&hint, now) {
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
                    due_label: hint,
                    due_at: None,
                    status: ServiceTaskStatus::Upcoming,
                }),
            }
        })
        .collect()
}

/// Deterministic narrator-voice strip for model-written fields
/// (title/summary/task titles), mirroring mobile's `strip_narrator_prefix`
/// (ADR-0098 v5): small models still slip into "User requests to …" /
/// "Remind user to …" despite the prompt's positive-voice rule
/// (bench-measured residual), so the pipeline rewrites those leading
/// patterns instead of trusting compliance. Only leading prefixes are
/// touched; mid-sentence pronouns stay.
fn strip_narrator_prefix(text: &str) -> String {
    let trimmed = text.trim();
    let lower = trimmed.to_lowercase();
    let capitalize = |rest: &str| -> String {
        let mut chars = rest.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => String::new(),
        }
    };
    if lower.starts_with("remind user to ") {
        return format!("Remind me to {}", &trimmed["remind user to ".len()..]);
    }
    for verb in [
        "requests",
        "wants",
        "needs",
        "asks",
        "requested",
        "wanted",
        "needed",
        "asked",
    ] {
        for lead in ["the user ", "user "] {
            let pattern = format!("{lead}{verb} to ");
            if lower.starts_with(&pattern) {
                return capitalize(&trimmed[pattern.len()..]);
            }
        }
    }
    for lead in ["the user ", "user "] {
        if lower.starts_with(lead) {
            return capitalize(&trimmed[lead.len()..]);
        }
    }
    trimmed.to_string()
}

async fn from_extraction(
    input: &CapturePipelineInput,
    extraction: LlmExtraction,
    transcript: Option<String>,
    utterance: &str,
    now: NaiveDateTime,
) -> CapturePipelineOutput {
    // The two-stage Rust gate has already resolved the image decision
    // (Stage 1 `useful_content` + Rust lock for text-only); respect it here.
    let keep_image = extraction.keep_image;
    let (image_asset, discarded) =
        discard_unneeded_image(input.image_path.as_deref(), keep_image).await;
    // A voice capture with no transcript and no typed text has nothing the
    // model could honestly summarize: label it plainly instead of letting a
    // screenshot description masquerade as its content (its audio stays).
    let useful_image = input.image_path.is_some() && extraction.keep_image;
    let voice_no_speech = input.audio_path.is_some()
        && input.text.trim().is_empty()
        && transcript.as_deref().is_none_or(is_bracket_only_non_speech)
        && !useful_image
        && extraction.title.trim() != NO_SPEECH_TITLE;
    let (title, summary) = if voice_no_speech {
        (
            VOICE_NO_SPEECH_LABEL.to_owned(),
            VOICE_NO_SPEECH_LABEL.to_owned(),
        )
    } else {
        let title = if extraction.title.trim().is_empty() {
            fallback_title(utterance)
        } else {
            strip_narrator_prefix(extraction.title.trim())
        };
        let summary = if extraction.summary.trim().is_empty() {
            title.clone()
        } else {
            ensure_trailing_period(&strip_narrator_prefix(extraction.summary.trim()))
        };
        (title, summary)
    };
    let (tags, extracted_tasks) = if voice_no_speech {
        (Vec::new(), Vec::new())
    } else {
        let mut extracted_tasks = tasks_from_candidates(&extraction.extracted_tasks, now);
        for task in &mut extracted_tasks {
            task.title = strip_narrator_prefix(&task.title);
            task.title = enrich_verb_only_task_title(&task.title, &title, utterance);
        }
        extracted_tasks.retain(|task| !is_capture_meta_task(&task.title));
        // A small model splits a shopping/packing list into one task per item;
        // group them back into one combined task before the output leaves here.
        (
            normalize_capture_tags(&extraction.tags),
            collapse_repeated_list_tasks(&extracted_tasks),
        )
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
        tags,
        extracted_tasks,
        tape_segments: Vec::new(),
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

/// VoiceImage sanitization for the Stage 2 utterance: with an attached image
/// and no typed note, a bracket-only non-speech utterance (`[BLANK_AUDIO]`,
/// `[Music]`, ...) is not speech — hand Stage 2 `""` so only the image context
/// drives extraction (and a discarded screen short-circuits cleanly). The raw
/// transcript on the output is never touched.
fn sanitize_stage2_utterance(typed_text: &str, utterance: &str, had_image: bool) -> String {
    if had_image && typed_text.trim().is_empty() && is_bracket_only_non_speech(utterance) {
        String::new()
    } else {
        utterance.to_owned()
    }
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

// ---- Layer-5 voiceprint wrappers (ADR-0011 Slice 3) ----
// The Layer-1 app runtime reaches speaker-embedding extraction exclusively
// through these `crate::services` functions — it never imports
// `crate::integrations` directly (strict 5-layer boundary).

/// Decode one WAV and report its length in seconds at the canonical 16 kHz
/// mono rate (`None` when the file does not decode).
pub fn wav_duration_secs(wav_path: &Path) -> Option<f64> {
    crate::integrations::ai::diarization::decode_wav_16k_mono(wav_path)
        .ok()
        .map(|samples| {
            samples.len() as f64
                / f64::from(crate::integrations::ai::diarization::DIARIZATION_SAMPLE_RATE)
        })
}

/// Extract one L2-normalized 256-dim voiceprint from a single WAV file
/// ("Enroll from voice notes" / 10-second sample).
pub fn extract_voiceprint(emb_model: &Path, wav_path: &Path) -> Result<Vec<f32>, String> {
    crate::integrations::ai::diarization::extract_voice_embedding(emb_model, wav_path, 4)
        .map_err(|err| err.to_string())
}

/// Extract one L2-normalized 256-dim voiceprint for a single speaker cluster
/// from a tape WAV over the cluster's turn window ("Remember this voice").
pub fn extract_cluster_voiceprint(
    emb_model: &Path,
    wav_path: &Path,
    turns: &[crate::services::core::diarization::SpeakerTurn],
) -> Result<Vec<f32>, String> {
    crate::integrations::ai::diarization::extract_cluster_embedding(emb_model, wav_path, turns, 4)
        .map_err(|err| err.to_string())
}

#[cfg(test)]
#[path = "ai_tests.rs"]
mod tests;
