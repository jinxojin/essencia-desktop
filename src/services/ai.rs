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

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};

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

/// `true` when the text contains only bracketed non-speech markers
/// (`[Music]`, `[BLANK_AUDIO]`, `[silence]`, `[music playing]`, ...) and
/// whitespace. Codes and words outside brackets are normal text, never
/// non-speech.
pub fn is_bracket_only_non_speech(text: &str) -> bool {
    let mut rest = String::new();
    let mut saw_bracket = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '[' {
            saw_bracket = true;
            let mut closed = false;
            for inner in chars.by_ref() {
                if inner == ']' {
                    closed = true;
                    break;
                }
            }
            if !closed {
                return false;
            }
        } else {
            rest.push(c);
        }
    }
    saw_bracket && rest.chars().all(char::is_whitespace)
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
fn is_capture_meta_task(title: &str) -> bool {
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
    /// Normalized topical tags (lowercased, filtered, deduplicated, capped at 4).
    pub tags: Vec<String>,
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
        let transcript = match input.audio_path.as_deref() {
            Some(path) => {
                whisper::transcribe_wav(&self.config, Path::new(path), ocr_seed.as_deref())
                    .await
                    .ok()
            }
            None => None,
        };
        let utterance = utterance_text(&input.text, transcript.as_deref());
        let stage2_utterance = sanitize_stage2_utterance(&input.text, &utterance, had_image);
        // The pre-LLM non-speech gate only fires for captures without an
        // attached image; images get the full vision-gated path.
        let extraction_result = match pre_llm_non_speech_extraction(&stage2_utterance, had_image) {
            Some(extraction) => Ok(extraction),
            None => {
                llm::stage2_extraction(&self.config, &stage2_utterance, image, gate.as_ref()).await
            }
        };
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDate, NaiveTime};
    use std::sync::{Arc, Mutex};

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
        let png = dir.join(format!("essencia-ai-keep-{tag}.png"));
        let _ = tokio::fs::remove_file(&png).await;
        tokio::fs::write(&png, b"\x89PNG fake")
            .await
            .expect("fixture png");
        let (asset, discarded) = discard_unneeded_image(png.to_str(), false).await;
        assert_eq!(asset, None);
        assert!(discarded);
        assert!(!png.exists(), "irrelevant screenshot must be deleted");

        let kept = dir.join(format!("essencia-ai-kept-{tag}.png"));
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
        let png = dir.join(format!("essencia-ai-offline-{tag}.png"));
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

    #[tokio::test]
    async fn extraction_tags_propagate_normalized_into_the_output() {
        let input = CapturePipelineInput {
            capture_id: "cap-tags".to_owned(),
            text: "Wireframe review".to_owned(),
            image_path: None,
            audio_path: None,
        };
        let extraction = LlmExtraction {
            keep_image: true,
            discard_reason: None,
            title: "Wireframe review".to_owned(),
            summary: "Notes on the desk blueprint.".to_owned(),
            tags: vec![
                "#Design".to_owned(),
                " STUDIO ".to_owned(),
                "design".to_owned(),
                String::new(),
                "ui".to_owned(),
            ],
            extracted_tasks: Vec::new(),
        };
        let output =
            from_extraction(&input, extraction, None, "Wireframe review", fixed_now()).await;
        assert_eq!(output.ai_status, AI_STATUS_COMPLETED);
        assert_eq!(
            output.tags,
            vec!["design".to_owned(), "studio".to_owned(), "ui".to_owned()],
            "model tags are normalized before they leave the pipeline"
        );
    }

    #[test]
    fn fallback_output_carries_no_tags() {
        let input = CapturePipelineInput {
            capture_id: "cap-3".to_owned(),
            text: "note the shelf".to_owned(),
            ..CapturePipelineInput::default()
        };
        let output = fallback_process(&input, fixed_now());
        assert!(output.tags.is_empty(), "fallback invents no tags");
    }

    #[test]
    fn verb_only_task_titles_are_enriched_from_the_capture() {
        assert_eq!(
            enrich_verb_only_task_title("attend", "Reminder: Annual meeting today 14:30", ""),
            "Attend annual meeting",
        );
        assert_eq!(
            enrich_verb_only_task_title("call", "", "Remind me to call the plumber tomorrow",),
            "Call the plumber",
        );
        assert_eq!(
            enrich_verb_only_task_title("send", "Send the invoice friday", ""),
            "Send the invoice",
        );
        assert_eq!(
            enrich_verb_only_task_title("pay", "Reminder: rent by friday", ""),
            "Pay rent",
            "trailing due noise (including the `by` preposition) is stripped"
        );
    }

    #[test]
    fn normal_task_titles_and_non_verb_words_stay_untouched() {
        assert_eq!(
            enrich_verb_only_task_title("Email the studio", "Reminder: Annual meeting", ""),
            "Email the studio",
        );
        assert_eq!(
            enrich_verb_only_task_title("Wireframe review", "Reminder: Annual meeting", ""),
            "Wireframe review",
        );
        assert_eq!(
            enrich_verb_only_task_title("lunch", "Reminder: Annual meeting today", ""),
            "lunch",
            "single words outside the verb list are left alone",
        );
        assert_eq!(
            enrich_verb_only_task_title("attend", "attend", ""),
            "attend",
            "nothing to enrich without a distinct object phrase",
        );
        assert_eq!(
            enrich_verb_only_task_title("attend", "", ""),
            "attend",
            "an empty capture context never invents an object",
        );
    }

    #[tokio::test]
    async fn voice_capture_without_speech_gets_an_honest_label() {
        let input = CapturePipelineInput {
            capture_id: "cap-voice".to_owned(),
            text: String::new(),
            image_path: None,
            audio_path: Some("/recordings/memo.wav".to_owned()),
        };
        let extraction = LlmExtraction {
            keep_image: true,
            discard_reason: None,
            title: "Essencia settings screen".to_owned(),
            summary: "A screenshot of the settings window.".to_owned(),
            tags: Vec::new(),
            extracted_tasks: Vec::new(),
        };
        let output = from_extraction(&input, extraction, None, "", fixed_now()).await;
        assert_eq!(output.title, VOICE_NO_SPEECH_LABEL);
        assert_eq!(output.summary, VOICE_NO_SPEECH_LABEL);
        assert_eq!(output.transcript, None);
        assert_eq!(output.ai_status, AI_STATUS_COMPLETED);
    }

    #[test]
    fn blank_voice_fallback_is_honest_too() {
        let input = CapturePipelineInput {
            capture_id: "cap-voice-fb".to_owned(),
            audio_path: Some("/recordings/memo.wav".to_owned()),
            ..CapturePipelineInput::default()
        };
        let output = fallback_output(&input, "", None, fixed_now());
        assert_eq!(output.title, VOICE_NO_SPEECH_LABEL);
        assert_eq!(output.summary, VOICE_NO_SPEECH_LABEL);
    }

    #[test]
    fn bracket_only_fallback_transcript_is_treated_as_no_speech() {
        let input = CapturePipelineInput {
            capture_id: "cap-voice-music-fb".to_owned(),
            audio_path: Some("/recordings/memo.wav".to_owned()),
            ..CapturePipelineInput::default()
        };
        let output = fallback_output(&input, "[Music]", Some("[Music]".to_owned()), fixed_now());
        assert_eq!(output.title, VOICE_NO_SPEECH_LABEL);
        assert_eq!(output.summary, VOICE_NO_SPEECH_LABEL);
    }

    #[tokio::test]
    async fn bare_verb_llm_task_is_enriched_through_the_pipeline() {
        let input = CapturePipelineInput {
            capture_id: "cap-verb".to_owned(),
            text: "Reminder: Annual meeting today 14:30".to_owned(),
            ..CapturePipelineInput::default()
        };
        let extraction = LlmExtraction {
            keep_image: true,
            discard_reason: None,
            title: "Annual meeting".to_owned(),
            summary: "Annual meeting today at 14:30.".to_owned(),
            tags: Vec::new(),
            extracted_tasks: vec![ExtractedTaskCandidate {
                title: "attend".to_owned(),
                due_text: Some("today 14:30".to_owned()),
            }],
        };
        let output =
            from_extraction(&input, extraction, None, input.text.as_str(), fixed_now()).await;
        assert_eq!(output.extracted_tasks.len(), 1);
        assert_eq!(output.extracted_tasks[0].title, "Attend annual meeting");
        assert_eq!(
            output.extracted_tasks[0].due_at.as_deref(),
            Some("2026-12-07T14:30:00"),
            "enrichment must not disturb the resolved due date"
        );
    }

    #[test]
    fn narrator_prefixes_are_stripped_from_model_fields() {
        // Mirror of mobile's strip_narrator_prefix cases (ADR-0098 v5).
        assert_eq!(
            strip_narrator_prefix("User requests to call the dentist tomorrow."),
            "Call the dentist tomorrow."
        );
        assert_eq!(
            strip_narrator_prefix("The user wants to buy milk today."),
            "Buy milk today."
        );
        assert_eq!(
            strip_narrator_prefix("User missed the dentist yesterday and needs to rebook."),
            "Missed the dentist yesterday and needs to rebook."
        );
        assert_eq!(
            strip_narrator_prefix("Remind user to purchase sweets for their girlfriend."),
            "Remind me to purchase sweets for their girlfriend."
        );
        // Untouched: ordinary field text and bare words.
        assert_eq!(
            strip_narrator_prefix("Call the dentist tomorrow."),
            "Call the dentist tomorrow."
        );
        assert_eq!(strip_narrator_prefix("User"), "User");
    }

    #[tokio::test]
    async fn narrator_voice_is_stripped_from_extraction_fields() {
        let input = CapturePipelineInput {
            capture_id: "cap-narrator".to_owned(),
            text: "Call the dentist tomorrow".to_owned(),
            ..CapturePipelineInput::default()
        };
        let extraction = LlmExtraction {
            keep_image: true,
            discard_reason: None,
            title: "User requests to call the dentist tomorrow".to_owned(),
            summary: "The user wants to call the dentist tomorrow.".to_owned(),
            tags: Vec::new(),
            extracted_tasks: vec![ExtractedTaskCandidate {
                title: "Remind user to call the dentist tomorrow".to_owned(),
                due_text: Some("tomorrow 09:00".to_owned()),
            }],
        };
        let output =
            from_extraction(&input, extraction, None, input.text.as_str(), fixed_now()).await;
        assert_eq!(output.title, "Call the dentist tomorrow");
        assert_eq!(output.summary, "Call the dentist tomorrow.");
        assert_eq!(output.extracted_tasks.len(), 1);
        assert_eq!(
            output.extracted_tasks[0].title,
            "Remind me to call the dentist tomorrow"
        );
    }

    #[test]
    fn shopping_list_tasks_collapse_into_one_combined_task() {
        let candidates = vec![
            ExtractedTaskCandidate {
                title: "Get milk".to_owned(),
                due_text: Some("tomorrow 09:00".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Get eggs".to_owned(),
                due_text: Some("tomorrow 09:00".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Get bread".to_owned(),
                due_text: Some("tomorrow 09:00".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Get coffee".to_owned(),
                due_text: Some("tomorrow 09:00".to_owned()),
            },
        ];
        let tasks = collapse_repeated_list_tasks(&tasks_from_candidates(&candidates, fixed_now()));
        assert_eq!(tasks.len(), 1, "one errand, one task");
        assert_eq!(tasks[0].title, "Get milk, eggs, bread, coffee");
        assert_eq!(tasks[0].due_label, "Tomorrow 09:00");
        assert_eq!(tasks[0].due_at.as_deref(), Some("2026-12-08T09:00:00"));
        assert_eq!(tasks[0].status, ServiceTaskStatus::Upcoming);
    }

    #[test]
    fn multi_word_list_verb_groups_undated_items_and_deduplicates() {
        let candidates = vec![
            ExtractedTaskCandidate {
                title: "Pick up the passports".to_owned(),
                due_text: None,
            },
            ExtractedTaskCandidate {
                title: "pick up batteries".to_owned(),
                due_text: None,
            },
            ExtractedTaskCandidate {
                title: "Pick up the passports.".to_owned(),
                due_text: None,
            },
        ];
        let tasks = collapse_repeated_list_tasks(&tasks_from_candidates(&candidates, fixed_now()));
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].title, "Pick up the passports, batteries");
        assert_eq!(tasks[0].due_label, NO_DUE_LABEL);
        assert_eq!(tasks[0].due_at, None);
    }

    #[test]
    fn tasks_with_different_verbs_stay_separate() {
        let candidates = vec![
            ExtractedTaskCandidate {
                title: "Get milk".to_owned(),
                due_text: Some("tomorrow".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Buy eggs".to_owned(),
                due_text: Some("tomorrow".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Pack the suitcase".to_owned(),
                due_text: Some("tomorrow".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Water the plants".to_owned(),
                due_text: Some("tomorrow".to_owned()),
            },
        ];
        let tasks = collapse_repeated_list_tasks(&tasks_from_candidates(&candidates, fixed_now()));
        assert_eq!(
            tasks.len(),
            4,
            "distinct verbs and non-list verbs are never merged"
        );
        assert_eq!(tasks[0].title, "Get milk");
        assert_eq!(tasks[1].title, "Buy eggs");
        assert_eq!(tasks[2].title, "Pack the suitcase");
        assert_eq!(tasks[3].title, "Water the plants");
    }

    #[test]
    fn tasks_with_different_due_texts_stay_separate() {
        let candidates = vec![
            ExtractedTaskCandidate {
                title: "Get milk".to_owned(),
                due_text: Some("today 14:00".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Get eggs".to_owned(),
                due_text: Some("tomorrow 09:00".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "Get bread".to_owned(),
                due_text: Some("today 14:00".to_owned()),
            },
            ExtractedTaskCandidate {
                title: "get coffee".to_owned(),
                due_text: None,
            },
        ];
        let tasks = collapse_repeated_list_tasks(&tasks_from_candidates(&candidates, fixed_now()));
        assert_eq!(tasks.len(), 3, "each distinct due text is its own group");
        assert_eq!(tasks[0].title, "Get milk, bread");
        assert_eq!(tasks[0].due_at.as_deref(), Some("2026-12-07T14:00:00"));
        assert_eq!(tasks[1].title, "Get eggs");
        assert_eq!(tasks[1].due_at.as_deref(), Some("2026-12-08T09:00:00"));
        assert_eq!(
            tasks[2].title, "get coffee",
            "a single undated item is left untouched"
        );
    }

    #[test]
    fn bare_list_verb_without_an_object_is_never_collapsed() {
        let candidates = vec![
            ExtractedTaskCandidate {
                title: "Get".to_owned(),
                due_text: None,
            },
            ExtractedTaskCandidate {
                title: "Get".to_owned(),
                due_text: None,
            },
        ];
        let tasks = collapse_repeated_list_tasks(&tasks_from_candidates(&candidates, fixed_now()));
        assert_eq!(
            tasks.len(),
            2,
            "an objectless verb invents no combined item"
        );
    }

    #[tokio::test]
    async fn llm_shopping_list_groups_through_the_pipeline() {
        let input = CapturePipelineInput {
            capture_id: "cap-list".to_owned(),
            text: "Shopping list: milk, eggs, bread, coffee".to_owned(),
            ..CapturePipelineInput::default()
        };
        let extraction = LlmExtraction {
            keep_image: true,
            discard_reason: None,
            title: "Shopping list".to_owned(),
            summary: "Buy milk, eggs, bread, coffee.".to_owned(),
            tags: Vec::new(),
            extracted_tasks: vec![
                ExtractedTaskCandidate {
                    title: "Get milk".to_owned(),
                    due_text: None,
                },
                ExtractedTaskCandidate {
                    title: "Get eggs".to_owned(),
                    due_text: None,
                },
                ExtractedTaskCandidate {
                    title: "Get bread".to_owned(),
                    due_text: None,
                },
                ExtractedTaskCandidate {
                    title: "Get coffee".to_owned(),
                    due_text: None,
                },
            ],
        };
        let output =
            from_extraction(&input, extraction, None, input.text.as_str(), fixed_now()).await;
        assert_eq!(output.extracted_tasks.len(), 1);
        assert_eq!(
            output.extracted_tasks[0].title,
            "Get milk, eggs, bread, coffee"
        );
        assert!(
            output.summary.contains("milk, eggs, bread, coffee"),
            "the itemized list stays in the summary"
        );
        assert!(output.body.contains("milk, eggs, bread, coffee"));
    }

    #[test]
    fn pre_llm_non_speech_gate_matches_acceptance_cases() {
        for text in [
            "[Music]",
            "[BLANK_AUDIO]",
            "[silence]",
            "[music playing]",
            "  [Music] \n\t[silence]  ",
        ] {
            assert!(is_bracket_only_non_speech(text), "{text}");
            let extraction = pre_llm_non_speech_extraction(text, false)
                .expect("bracket-only text without image short-circuits");
            assert_eq!(extraction.title, "No speech detected");
            assert_eq!(extraction.summary, "No speech was detected in the audio.");
            assert!(extraction.tags.is_empty());
            assert!(extraction.extracted_tasks.is_empty());
            assert!(!extraction.keep_image);
            assert_eq!(extraction.discard_reason, None);
            assert!(
                pre_llm_non_speech_extraction(text, true).is_none(),
                "an attached image still runs the vision pipeline"
            );
        }
        for text in [
            "e6d4-0638",
            "[Music] call mom",
            "[music playing] call mom",
            "call mom",
            "",
        ] {
            assert!(!is_bracket_only_non_speech(text), "{text}");
            assert!(
                pre_llm_non_speech_extraction(text, false).is_none(),
                "{text}"
            );
        }
    }

    #[tokio::test]
    async fn bracket_only_text_short_circuits_before_llm_call() {
        let processor = LocalAiProcessor {
            config: AiConfig {
                llm_base_url: "http://127.0.0.1:1/v1".to_owned(),
                ..AiConfig::default()
            },
        };
        let input = CapturePipelineInput {
            capture_id: "cap-music".to_owned(),
            text: "[Music]".to_owned(),
            ..CapturePipelineInput::default()
        };
        let output = processor.process(input).await;
        assert_eq!(output.ai_status, AI_STATUS_COMPLETED);
        assert_eq!(output.title, "No speech detected");
        assert_eq!(output.summary, "No speech was detected in the audio.");
        assert!(output.tags.is_empty());
        assert!(output.extracted_tasks.is_empty());
        assert_eq!(output.image_asset, None);
        assert!(!output.ai_discarded_image);
    }

    #[test]
    fn deterministic_trailing_period_is_added_when_missing() {
        assert_eq!(ensure_trailing_period("Buy milk"), "Buy milk.");
        assert_eq!(ensure_trailing_period("Buy milk."), "Buy milk.");
        assert_eq!(ensure_trailing_period("What time?"), "What time?");
        assert_eq!(ensure_trailing_period("Wow!"), "Wow!");
        assert_eq!(ensure_trailing_period("  "), "");
    }

    #[test]
    fn invalid_filler_and_invalid_due_dates_drop_to_no_due() {
        for raw in [
            "now",
            "immediately",
            "later",
            "someday",
            "soon",
            "asap",
            "RIGHT NOW",
            "none",
            "None",
            "null",
            "N/A",
            "unspecified",
            "2026-02-30",
            "2026-13-45",
            "Feb 30",
            "tomorrow 25:00",
        ] {
            assert_eq!(
                sanitize_due_text(Some(raw), fixed_now()),
                None,
                "filler/invalid due_text must drop: {raw}"
            );
            let candidates = vec![ExtractedTaskCandidate {
                title: "Call the plumber".to_owned(),
                due_text: Some(raw.to_owned()),
            }];
            let tasks = tasks_from_candidates(&candidates, fixed_now());
            assert_eq!(tasks.len(), 1);
            assert_eq!(tasks[0].due_at, None, "{raw}");
            assert_eq!(tasks[0].due_label, NO_DUE_LABEL, "{raw}");
        }
        assert_eq!(
            sanitize_due_text(Some("tomorrow 14:00"), fixed_now()).as_deref(),
            Some("tomorrow 14:00")
        );
        let valid = tasks_from_candidates(
            &[ExtractedTaskCandidate {
                title: "Call the plumber".to_owned(),
                due_text: Some("tomorrow 14:00".to_owned()),
            }],
            fixed_now(),
        );
        assert_eq!(valid[0].due_at.as_deref(), Some("2026-12-08T14:00:00"));
    }

    #[test]
    fn plausible_natural_due_phrases_are_preserved() {
        for raw in [
            "after work",
            "this week",
            "every day at 8am and 8pm",
            "Dec 20 at 5pm",
            "next friday morning",
            "tomorrow 7:30 AM",
            "tomorrow 9 p.m.",
        ] {
            assert_eq!(
                sanitize_due_text(Some(raw), fixed_now()).as_deref(),
                Some(raw),
                "plausible natural due phrase must be preserved: {raw}"
            );
            let tasks = tasks_from_candidates(
                &[ExtractedTaskCandidate {
                    title: "Call the plumber".to_owned(),
                    due_text: Some(raw.to_owned()),
                }],
                fixed_now(),
            );
            assert_eq!(tasks.len(), 1, "{raw}");
            if parse_due_input(raw, fixed_now()).is_none() {
                assert_eq!(tasks[0].due_label, raw, "{raw}");
                assert_eq!(tasks[0].due_at, None, "{raw}");
            }
        }
    }

    #[test]
    fn sanitize_due_text_requires_temporal_cue() {
        let now = fixed_now();
        for rejected in [
            "about the card",
            "14 Rosewood Lane",
            "None stated",
            "Snapdragon 7s",
            "p99 dropped from 18ms to 2.4ms",
            "not specified",
            "tbd",
            "unknown",
        ] {
            assert_eq!(
                sanitize_due_text(Some(rejected), now),
                None,
                "non-temporal due_text must drop: {rejected}"
            );
        }
        for preserved in [
            "tomorrow morning",
            "Friday 14:30",
            "Dec 20 at 5pm",
            "23/04",
            "after work",
            "6pm",
        ] {
            assert_eq!(
                sanitize_due_text(Some(preserved), now).as_deref(),
                Some(preserved),
                "temporal due phrase must be preserved: {preserved}"
            );
        }
    }

    #[test]
    fn capture_meta_tasks_are_filtered() {
        for dropped in [
            "Save this booking confirmation",
            "Save this homescreen widget layout",
            "Keep this note",
            "Bookmark this page",
            "Check this out",
        ] {
            assert!(is_capture_meta_task(dropped), "{dropped}");
        }
        for preserved in [
            "Save the Q4 report and email Sarah",
            "Save this link for later review",
            "Book train to Cork",
        ] {
            assert!(!is_capture_meta_task(preserved), "{preserved}");
        }
    }

    #[tokio::test]
    async fn voice_with_music_transcript_and_no_image_clears_tags_and_tasks() {
        let input = CapturePipelineInput {
            capture_id: "cap-voice-music".to_owned(),
            text: String::new(),
            image_path: None,
            audio_path: Some("/tmp/voice.wav".to_owned()),
        };
        let extraction = LlmExtraction {
            keep_image: true,
            discard_reason: None,
            title: "Screen description".to_owned(),
            summary: "Screenshot summary.".to_owned(),
            tags: vec!["day-trip".to_owned(), "night-shift".to_owned()],
            extracted_tasks: vec![ExtractedTaskCandidate {
                title: "Book the venue".to_owned(),
                due_text: None,
            }],
        };
        let out = from_extraction(
            &input,
            extraction,
            Some("[Music]".to_owned()),
            "[Music]",
            fixed_now(),
        )
        .await;
        assert_eq!(out.title, VOICE_NO_SPEECH_LABEL);
        assert_eq!(out.summary, VOICE_NO_SPEECH_LABEL);
        assert!(out.tags.is_empty());
        assert!(out.extracted_tasks.is_empty());
    }

    #[tokio::test]
    async fn voice_with_music_transcript_and_useful_image_preserves_extraction() {
        let input = CapturePipelineInput {
            capture_id: "cap-voice-img".to_owned(),
            text: String::new(),
            image_path: Some("/tmp/useful-shot.png".to_owned()),
            audio_path: Some("/tmp/voice.wav".to_owned()),
        };
        let extraction = LlmExtraction {
            keep_image: true,
            discard_reason: None,
            title: "Screen description".to_owned(),
            summary: "Screenshot summary.".to_owned(),
            tags: vec!["day-trip".to_owned(), "night-shift".to_owned()],
            extracted_tasks: vec![ExtractedTaskCandidate {
                title: "Book the venue".to_owned(),
                due_text: None,
            }],
        };
        let out = from_extraction(
            &input,
            extraction,
            Some("[Music]".to_owned()),
            "[Music]",
            fixed_now(),
        )
        .await;
        assert_eq!(out.title, "Screen description");
        assert_eq!(out.summary, "Screenshot summary.");
        assert_eq!(out.tags, vec!["day-trip", "night-shift"]);
        assert_eq!(out.extracted_tasks.len(), 1);
        assert_eq!(out.extracted_tasks[0].title, "Book the venue");
        assert_eq!(out.image_asset.as_deref(), Some("/tmp/useful-shot.png"));
    }

    #[test]
    fn compound_hyphenated_and_topical_tags_are_preserved() {
        let raw: Vec<String> = [
            "day-trip",
            "night-shift",
            "task",
            "reminder",
            "today",
            "app",
            "extraction",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(
            normalize_capture_tags(&raw),
            vec!["day-trip", "night-shift", "task", "reminder"]
        );
    }

    #[test]
    fn alphanumeric_topical_tags_survive_while_numbers_and_times_drop() {
        let raw: Vec<String> = [
            "q3",
            "4b",
            "e6d4",
            "123",
            "14:00",
            "5pm",
            "2026-12-18",
            "12/25",
            "Monday",
            "today",
            "app",
            "q3",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(normalize_capture_tags(&raw), vec!["q3", "4b", "e6d4"]);
    }

    #[test]
    fn tags_normalize_filter_dedupe_and_cap_at_four() {
        let raw: Vec<String> = [
            "#Design",
            " STUDIO ",
            "design",
            "today",
            "Monday",
            "14:00",
            "2026-12-07",
            "app",
            "essencia",
            "screenshot",
            "note",
            "text",
            "time",
            "Work",
            "Home",
            "Friends",
            "Extra",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(
            normalize_capture_tags(&raw),
            vec!["design", "studio", "work", "home"]
        );
        let multiword = vec![
            "Plant Care".to_owned(),
            "plant care".to_owned(),
            "#PLANT-CARE".to_owned(),
        ];
        assert_eq!(normalize_capture_tags(&multiword), vec!["plant-care"]);
    }

    #[tokio::test]
    async fn extraction_post_processing_adds_period_and_filters_tags() {
        let input = CapturePipelineInput {
            capture_id: "cap-post".to_owned(),
            text: "buy coffee tomorrow".to_owned(),
            ..CapturePipelineInput::default()
        };
        let extraction = LlmExtraction {
            keep_image: true,
            discard_reason: None,
            title: "Buy coffee".to_owned(),
            summary: "Buy coffee tomorrow".to_owned(),
            tags: vec![
                "today".to_owned(),
                "Coffee".to_owned(),
                "Shopping".to_owned(),
                "Errands".to_owned(),
                "Home".to_owned(),
                "Extra".to_owned(),
            ],
            extracted_tasks: vec![ExtractedTaskCandidate {
                title: "Buy coffee".to_owned(),
                due_text: Some("later".to_owned()),
            }],
        };
        let output =
            from_extraction(&input, extraction, None, input.text.as_str(), fixed_now()).await;
        assert_eq!(output.summary, "Buy coffee tomorrow.");
        assert_eq!(output.tags, vec!["coffee", "shopping", "errands", "home"]);
        assert_eq!(output.extracted_tasks.len(), 1);
        assert_eq!(output.extracted_tasks[0].due_at, None);
        assert_eq!(output.extracted_tasks[0].due_label, NO_DUE_LABEL);
    }

    #[test]
    fn whisper_ocr_hint_cleans_dedupes_and_clamps_on_word_boundaries() {
        assert_eq!(whisper_ocr_hint(""), None);
        assert_eq!(
            whisper_ocr_hint("   \n\t "),
            None,
            "blank OCR never seeds ASR"
        );

        assert_eq!(
            whisper_ocr_hint("Buy milk\n\n Eggs\nbread  "),
            Some("Buy milk Eggs bread".to_owned()),
            "newlines collapse to single spaces"
        );
        assert_eq!(
            whisper_ocr_hint("Buy milk\nBuy milk\nEggs"),
            Some("Buy milk Eggs".to_owned()),
            "repeated lines and tokens are deduplicated"
        );

        let words: Vec<String> = (0..40).map(|i| format!("token{i:02}")).collect();
        let long_text = words.join(" ");
        let hint = whisper_ocr_hint(&long_text).expect("long OCR clamps to a hint");
        assert!(hint.chars().count() <= WHISPER_OCR_HINT_MAX_CHARS);
        assert!(
            hint.ends_with("token20"),
            "clamped on a word boundary: {hint}"
        );
        assert!(
            !hint.contains("token21"),
            "words past the clamp are dropped"
        );

        // A single oversized word cannot fit the clamp: nothing remains, so
        // no hint (strict word-boundary clamp, never a truncated token).
        let huge = "x".repeat(WHISPER_OCR_HINT_MAX_CHARS + 50);
        assert_eq!(whisper_ocr_hint(&huge), None);
    }

    fn whisper_speech_wav() -> Vec<u8> {
        let samples: Vec<i16> = (0..1600)
            .map(|i| if i % 2 == 0 { 8192 } else { -8192 })
            .collect();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&((36 + samples.len() * 2) as u32).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&16000u32.to_le_bytes());
        bytes.extend_from_slice(&32000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&((samples.len() * 2) as u32).to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        bytes
    }

    /// Spawn a mock HTTP endpoint on a thread: each request body goes
    /// through `on_request`, whose returned string is the JSON response.
    fn spawn_mock_endpoint(on_request: Arc<dyn Fn(String) -> String + Send + Sync>) -> String {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock endpoint");
        let addr = listener.local_addr().expect("mock addr");
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut buf = Vec::new();
                let mut chunk = [0_u8; 8192];
                let mut expected: Option<usize> = None;
                loop {
                    let read = stream.read(&mut chunk).unwrap_or(0);
                    if read == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..read]);
                    if expected.is_none()
                        && let Some(headers_end) =
                            buf.windows(4).position(|window| window == b"\r\n\r\n")
                    {
                        let head = String::from_utf8_lossy(&buf[..headers_end]).to_string();
                        let body_len = head
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        expected = Some(headers_end + 4 + body_len);
                    }
                    if expected.is_some_and(|total| buf.len() >= total) {
                        break;
                    }
                }
                let body = on_request(String::from_utf8_lossy(&buf).to_string());
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        format!("http://{addr}")
    }

    fn chat_body(content: &str) -> String {
        serde_json::json!({ "choices": [{ "message": { "content": content } }] }).to_string()
    }

    fn write_capture_media(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir();
        let image = dir.join(format!("essencia-vision-{tag}-{}.png", std::process::id()));
        let audio = dir.join(format!("essencia-vision-{tag}-{}.wav", std::process::id()));
        std::fs::write(&image, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
            .expect("png fixture");
        std::fs::write(&audio, whisper_speech_wav()).expect("wav fixture");
        (image, audio)
    }

    #[tokio::test]
    async fn multimodal_useful_content_runs_vision_gate_first_and_seeds_whisper() {
        let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let prompts: Arc<Mutex<Vec<bool>>> = Arc::new(Mutex::new(Vec::new()));

        let gate_handler = {
            let events = Arc::clone(&events);
            move |_request: String| {
                events
                    .lock()
                    .expect("events")
                    .push("vision-gate".to_owned());
                chat_body(
                    &serde_json::json!({
                        "screen_type": "useful_content",
                        "discard_reason": null,
                        "ocr_text": "Buy milk eggs bread",
                        "scene": "A handwritten list."
                    })
                    .to_string(),
                )
            }
        };
        let stage2_handler = {
            let events = Arc::clone(&events);
            move |_request: String| {
                events.lock().expect("events").push("stage2".to_owned());
                chat_body(
                    &serde_json::json!({
                        "title": "Buy milk eggs bread",
                        "summary": "Buy milk, eggs, and bread.",
                        "tags": ["shopping"],
                        "extracted_tasks": []
                    })
                    .to_string(),
                )
            }
        };
        let llm_url = spawn_mock_endpoint(Arc::new(move |request: String| {
            if request.contains("\"image_url\"") {
                gate_handler(request)
            } else {
                stage2_handler(request)
            }
        }));
        let whisper_url = spawn_mock_endpoint(Arc::new({
            let events = Arc::clone(&events);
            let prompts = Arc::clone(&prompts);
            move |request: String| {
                events.lock().expect("events").push("whisper".to_owned());
                prompts
                    .lock()
                    .expect("prompts")
                    .push(request.contains("name=\"prompt\""));
                serde_json::json!({ "text": "and eggs tomorrow" }).to_string()
            }
        }));

        let (image, audio) = write_capture_media("seeded");
        let processor = LocalAiProcessor {
            config: AiConfig {
                llm_base_url: format!("{llm_url}/v1"),
                whisper_base_url: format!("{whisper_url}/v1"),
                ..AiConfig::default()
            },
        };
        let output = processor
            .process(CapturePipelineInput {
                capture_id: "cap-seeded".to_owned(),
                text: "Buy milk".to_owned(),
                image_path: Some(image.to_str().expect("utf-8").to_owned()),
                audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            })
            .await;
        let _ = std::fs::remove_file(&image);
        let _ = std::fs::remove_file(&audio);

        assert_eq!(
            *events.lock().expect("events"),
            ["vision-gate", "whisper", "stage2"],
            "Stage 1 runs ahead of Whisper, Whisper ahead of Stage 2"
        );
        assert_eq!(
            *prompts.lock().expect("prompts"),
            [true],
            "OCR text seeds Whisper"
        );
        assert_eq!(output.ai_status, AI_STATUS_COMPLETED);
        assert_eq!(
            output.transcript.as_deref(),
            Some("and eggs tomorrow"),
            "seeded Whisper transcript flows through the pipeline"
        );
        assert!(
            output.image_asset.is_some(),
            "useful_content keeps the image"
        );
    }

    #[tokio::test]
    async fn multimodal_lockscreen_stays_unseeded_and_user_intent_wins() {
        let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let prompts: Arc<Mutex<Vec<bool>>> = Arc::new(Mutex::new(Vec::new()));
        let stage2_requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

        let llm_url = spawn_mock_endpoint(Arc::new({
            let events = Arc::clone(&events);
            let stage2_requests = Arc::clone(&stage2_requests);
            move |request: String| {
                if request.contains("\"image_url\"") {
                    events
                        .lock()
                        .expect("events")
                        .push("vision-gate".to_owned());
                    chat_body(
                        &serde_json::json!({
                            "screen_type": "lockscreen",
                            "discard_reason": "Phone lockscreen",
                            "ocr_text": "12:30",
                            "scene": "A phone lock screen showing the time"
                        })
                        .to_string(),
                    )
                } else {
                    events.lock().expect("events").push("stage2".to_owned());
                    stage2_requests
                        .lock()
                        .expect("stage2")
                        .push(request.clone());
                    chat_body(
                        &serde_json::json!({
                            "title": "Save this screen",
                            "summary": "The user asked to save the screen.",
                            "tags": ["screen"],
                            "extracted_tasks": []
                        })
                        .to_string(),
                    )
                }
            }
        }));
        let whisper_url = spawn_mock_endpoint(Arc::new({
            let events = Arc::clone(&events);
            let prompts = Arc::clone(&prompts);
            move |_request: String| {
                events.lock().expect("events").push("whisper".to_owned());
                prompts.lock().expect("prompts").push(false);
                serde_json::json!({ "text": "save this screen please" }).to_string()
            }
        }));

        let (image, audio) = write_capture_media("lockscreen");
        let processor = LocalAiProcessor {
            config: AiConfig {
                llm_base_url: format!("{llm_url}/v1"),
                whisper_base_url: format!("{whisper_url}/v1"),
                ..AiConfig::default()
            },
        };
        let output = processor
            .process(CapturePipelineInput {
                capture_id: "cap-lockscreen".to_owned(),
                text: "save this screen".to_owned(),
                image_path: Some(image.to_str().expect("utf-8").to_owned()),
                audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            })
            .await;
        let _ = std::fs::remove_file(&image);
        let _ = std::fs::remove_file(&audio);

        assert_eq!(
            *events.lock().expect("events"),
            ["vision-gate", "whisper", "stage2"]
        );
        assert_eq!(
            *prompts.lock().expect("prompts"),
            [false],
            "discard-class screens never seed Whisper"
        );
        assert_eq!(
            output.transcript.as_deref(),
            Some("save this screen please")
        );
        assert!(
            output.image_asset.is_some(),
            "user intent overrides the lockscreen discard"
        );
        let stage2 = stage2_requests.lock().expect("stage2").join("\n");
        assert!(
            stage2.contains("save this screen"),
            "utterance reaches Stage 2"
        );
        assert!(
            stage2.contains("Image text: 12:30"),
            "override folds the OCR into Stage 2: {stage2}"
        );
    }

    /// VoiceImage sanitization: a bracket-only non-speech utterance with an
    /// attached image and no typed note becomes `""` for Stage 2; typed notes,
    /// real utterances, and image-less captures pass through untouched.
    #[test]
    fn sanitize_stage2_utterance_drops_blank_audio_markers_for_image_captures() {
        assert_eq!(
            sanitize_stage2_utterance("", "[BLANK_AUDIO]", true),
            "",
            "blank-audio marker is sanitized away for image captures"
        );
        assert_eq!(
            sanitize_stage2_utterance("  ", "[Music] [BLANK_AUDIO]", true),
            "",
            "stacked markers sanitize too"
        );
        assert_eq!(
            sanitize_stage2_utterance("", "[BLANK_AUDIO]", false),
            "[BLANK_AUDIO]",
            "image-less captures keep the pre-LLM gate path"
        );
        assert_eq!(
            sanitize_stage2_utterance("save this", "[BLANK_AUDIO]", true),
            "[BLANK_AUDIO]",
            "a typed note is never sanitized away"
        );
        assert_eq!(
            sanitize_stage2_utterance("", "buy milk", true),
            "buy milk",
            "real utterances pass through"
        );
    }

    /// Whisper blank-audio marker with an attached image: Stage 2 must see a
    /// clean image-only context — never the blank-audio marker.
    #[tokio::test]
    async fn blank_audio_with_kept_useful_image_sends_clean_image_only_stage2_context() {
        let stage2_requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

        let llm_url = spawn_mock_endpoint(Arc::new({
            let stage2_requests = Arc::clone(&stage2_requests);
            move |request: String| {
                if request.contains("\"image_url\"") {
                    chat_body(
                        &serde_json::json!({
                            "screen_type": "useful_content",
                            "discard_reason": null,
                            "scene": "A packing checklist.",
                            "ocr_text": "Tent\nStove"
                        })
                        .to_string(),
                    )
                } else {
                    stage2_requests
                        .lock()
                        .expect("stage2")
                        .push(request.clone());
                    chat_body(
                        &serde_json::json!({
                            "title": "Packing checklist",
                            "summary": "Tent and stove are on the packing list.",
                            "tags": ["packing"],
                            "extracted_tasks": []
                        })
                        .to_string(),
                    )
                }
            }
        }));
        let whisper_url = spawn_mock_endpoint(Arc::new(|_request: String| {
            serde_json::json!({ "text": "[BLANK_AUDIO]" }).to_string()
        }));

        let (image, audio) = write_capture_media("blank-kept");
        let processor = LocalAiProcessor {
            config: AiConfig {
                llm_base_url: format!("{llm_url}/v1"),
                whisper_base_url: format!("{whisper_url}/v1"),
                ..AiConfig::default()
            },
        };
        let output = processor
            .process(CapturePipelineInput {
                capture_id: "cap-blank-kept".to_owned(),
                text: String::new(),
                image_path: Some(image.to_str().expect("utf-8").to_owned()),
                audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            })
            .await;
        let _ = std::fs::remove_file(&image);
        let _ = std::fs::remove_file(&audio);

        let stage2 = stage2_requests.lock().expect("stage2").join("\n");
        assert_eq!(
            stage2_requests.lock().expect("stage2").len(),
            1,
            "kept useful_content still runs exactly one Stage 2 call"
        );
        assert!(
            !stage2.contains("[BLANK_AUDIO]"),
            "sanitized Stage 2 context must not contain the blank-audio marker: {stage2}"
        );
        assert!(
            stage2.contains("Tent\nStove") || stage2.contains("Tent\\nStove"),
            "OCR context reaches Stage 2: {stage2}"
        );
        assert!(
            stage2.contains("A packing checklist."),
            "scene context reaches Stage 2: {stage2}"
        );
        assert_eq!(output.ai_status, AI_STATUS_COMPLETED);
        assert!(
            output.image_asset.is_some(),
            "useful_content keeps the image"
        );
        assert_eq!(
            output.transcript.as_deref(),
            None,
            "blank audio normalizes to no transcript, never fabricated speech"
        );
    }

    /// Whisper blank-audio marker over a discarded lockscreen: the empty
    /// effective utterance short-circuits Stage 2 with the deterministic
    /// discard extraction — no extra LLM call.
    #[tokio::test]
    async fn blank_audio_with_discarded_lockscreen_short_circuits_stage2() {
        let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

        let llm_url = spawn_mock_endpoint(Arc::new({
            let events = Arc::clone(&events);
            move |request: String| {
                if request.contains("\"image_url\"") {
                    events
                        .lock()
                        .expect("events")
                        .push("vision-gate".to_owned());
                    chat_body(
                        &serde_json::json!({
                            "screen_type": "lockscreen",
                            "discard_reason": "Phone lockscreen",
                            "scene": "A phone lock screen showing the time",
                            "ocr_text": "12:30"
                        })
                        .to_string(),
                    )
                } else {
                    events.lock().expect("events").push("stage2".to_owned());
                    chat_body(
                        &serde_json::json!({
                            "title": "Should not happen",
                            "summary": "Stage 2 must not run.",
                            "tags": [],
                            "extracted_tasks": []
                        })
                        .to_string(),
                    )
                }
            }
        }));
        let whisper_url = spawn_mock_endpoint(Arc::new({
            let events = Arc::clone(&events);
            move |_request: String| {
                events.lock().expect("events").push("whisper".to_owned());
                serde_json::json!({ "text": "[BLANK_AUDIO]" }).to_string()
            }
        }));

        let (image, audio) = write_capture_media("blank-discarded");
        let processor = LocalAiProcessor {
            config: AiConfig {
                llm_base_url: format!("{llm_url}/v1"),
                whisper_base_url: format!("{whisper_url}/v1"),
                ..AiConfig::default()
            },
        };
        let output = processor
            .process(CapturePipelineInput {
                capture_id: "cap-blank-discarded".to_owned(),
                text: String::new(),
                image_path: Some(image.to_str().expect("utf-8").to_owned()),
                audio_path: Some(audio.to_str().expect("utf-8").to_owned()),
            })
            .await;
        let _ = std::fs::remove_file(&image);
        let _ = std::fs::remove_file(&audio);

        assert_eq!(
            *events.lock().expect("events"),
            ["vision-gate", "whisper"],
            "discarded lockscreen with blank audio must skip Stage 2 entirely"
        );
        assert!(
            output.image_asset.is_none(),
            "lockscreen image is discarded"
        );
        assert!(output.ai_discarded_image);
        assert_eq!(
            output.transcript.as_deref(),
            None,
            "blank audio normalizes to no transcript, never fabricated speech"
        );
    }
}
