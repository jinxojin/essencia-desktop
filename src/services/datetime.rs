//! Layer 5 — pure chrono timestamp helpers for the service layer.
//!
//! Natural local due-date parsing (both word orders), dynamic overdue
//! evaluation, and relative label formatting. Imports only `chrono` —
//! never `iced`, `sqlx`, `crate::ui`, or `crate::app`. Every natural
//! parser takes an explicit `now: NaiveDateTime` so unit tests stay
//! deterministic against a fixed wall clock.
//!
//! Stored timestamp format is the floating local `YYYY-MM-DDTHH:MM:SS`
//! wire shape used by Essential Space MCP `dueDate` (ADR-0004).

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime, Weekday};

/// Default clock time for a bare day word such as "Tomorrow" (no time given).
const DEFAULT_HOUR: u32 = 9;

/// Current local wall-clock time, floating (no offset).
pub fn now_local() -> NaiveDateTime {
    Local::now().naive_local()
}

/// Render a local wall-clock timestamp as `YYYY-MM-DDTHH:MM:SS`.
pub fn format_local_iso(dt: NaiveDateTime) -> String {
    dt.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// Parse `YYYY-MM-DD[THH:MM[:SS]]` (T or space separator) or an RFC 3339
/// wire timestamp (converted to the local wall clock). Freeform text
/// returns `None`.
pub fn parse_local_iso(raw: &str) -> Option<NaiveDateTime> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Local).naive_local());
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return Some(dt);
        }
    }
    if let Ok(date) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        return Some(NaiveDateTime::new(date, NaiveTime::MIN));
    }
    None
}

/// Normalize any supported timestamp string (RFC 3339 or ISO variants) into
/// the canonical floating-local `YYYY-MM-DDTHH:MM:SS` form. Freeform input
/// returns `None`.
pub fn normalize_timestamp(raw: &str) -> Option<String> {
    parse_local_iso(raw).map(format_local_iso)
}

/// `true` when a structured `due_at` string parses and lies strictly
/// before `now`. Unparseable values are never overdue.
pub fn is_overdue(due_at: &str, now: NaiveDateTime) -> bool {
    parse_local_iso(due_at).is_some_and(|due| due < now)
}

/// Calm relative label for a due timestamp: `Today 18:00`, `Tomorrow 14:00`,
/// `Yesterday 15:00`, a weekday name within the next week, otherwise
/// `YYYY-MM-DD HH:MM`.
pub fn format_relative_label(due: NaiveDateTime, now: NaiveDateTime) -> String {
    let clock = due.format("%H:%M").to_string();
    match (due.date() - now.date()).num_days() {
        0 => format!("Today {clock}"),
        1 => format!("Tomorrow {clock}"),
        -1 => format!("Yesterday {clock}"),
        2..=6 => format!("{} {clock}", due.format("%A")),
        _ => due.format("%Y-%m-%d %H:%M").to_string(),
    }
}

/// Relative label for a creation timestamp: `just now` (< 1 min), `N min
/// ago` / `N hr ago` while still on the current day, otherwise the same
/// relative day label as [`format_relative_label`].
pub fn format_created_label(created: NaiveDateTime, now: NaiveDateTime) -> String {
    let secs = (now - created).num_seconds();
    if secs < 60 {
        return "just now".to_owned();
    }
    if created.date() == now.date() {
        if secs < 3_600 {
            return format!("{} min ago", secs / 60);
        }
        return format!("{} hr ago", secs / 3_600);
    }
    format_relative_label(created, now)
}

/// Parse a natural-language due input against an explicit `now`, supporting
/// both word orders (`"Yesterday 15:00"` and `"15:00 Yesterday"`),
/// `Today/Tomorrow/Yesterday`, weekday (with optional `next`) + time,
/// 24h and 12h AM/PM times, bare times (rolled forward when already past),
/// and ISO dates/datetimes. Freeform text returns `None`.
pub fn parse_due_input(input: &str, now: NaiveDateTime) -> Option<NaiveDateTime> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(dt) = parse_local_iso(trimmed) {
        return Some(dt);
    }
    let lowered = trimmed.to_lowercase();
    let words: Vec<&str> = lowered.split_whitespace().collect();
    if words.is_empty() || words.len() > 4 {
        return None;
    }

    let mut time: Option<NaiveTime> = None;
    let mut day: Option<DayWord> = None;
    let mut i = 0;
    while i < words.len() {
        let token = words[i];
        if matches!(token, "next" | "this" | "at" | "on" | "the" | "by") {
            i += 1;
            continue;
        }
        if let Some(word) = day_word(token) {
            if day.replace(word).is_some() {
                return None; // two different day words are contradictory
            }
            i += 1;
            continue;
        }
        // A bare "3 pm" is one time token split across two words.
        if time.is_none() {
            let candidate = match words.get(i + 1) {
                Some(&suffix) if suffix == "am" || suffix == "pm" => format!("{token}{suffix}"),
                _ => token.to_owned(),
            };
            if let Some(parsed) = parse_time_token(&candidate) {
                time = Some(parsed);
                i += if candidate.len() != token.len() { 2 } else { 1 };
                continue;
            }
        }
        return None; // freeform word
    }

    match (day, time) {
        (Some(word), Some(clock)) => Some(NaiveDateTime::new(resolve_day(word, now)?, clock)),
        (Some(word), None) => {
            let default = NaiveTime::from_hms_opt(DEFAULT_HOUR, 0, 0)?;
            Some(NaiveDateTime::new(resolve_day(word, now)?, default))
        }
        (None, Some(clock)) => {
            let today = NaiveDateTime::new(now.date(), clock);
            if today > now {
                Some(today)
            } else {
                today.checked_add_signed(chrono::Duration::days(1))
            }
        }
        (None, None) => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DayWord {
    Today,
    Tomorrow,
    Yesterday,
    Weekday(Weekday),
}

fn day_word(token: &str) -> Option<DayWord> {
    match token {
        "today" => Some(DayWord::Today),
        "tomorrow" => Some(DayWord::Tomorrow),
        "yesterday" => Some(DayWord::Yesterday),
        "monday" | "mon" => Some(DayWord::Weekday(Weekday::Mon)),
        "tuesday" | "tue" => Some(DayWord::Weekday(Weekday::Tue)),
        "wednesday" | "wed" => Some(DayWord::Weekday(Weekday::Wed)),
        "thursday" | "thu" => Some(DayWord::Weekday(Weekday::Thu)),
        "friday" | "fri" => Some(DayWord::Weekday(Weekday::Fri)),
        "saturday" | "sat" => Some(DayWord::Weekday(Weekday::Sat)),
        "sunday" | "sun" => Some(DayWord::Weekday(Weekday::Sun)),
        _ => None,
    }
}

fn resolve_day(word: DayWord, now: NaiveDateTime) -> Option<NaiveDate> {
    match word {
        DayWord::Today => Some(now.date()),
        DayWord::Tomorrow => now.date().checked_add_signed(chrono::Duration::days(1)),
        DayWord::Yesterday => now.date().checked_add_signed(chrono::Duration::days(-1)),
        DayWord::Weekday(target) => {
            // Strictly the next occurrence: a weekday named today resolves to
            // seven days ahead, matching the spoken "Friday" convention.
            let delta = (target.num_days_from_monday() as i64
                - now.weekday().num_days_from_monday() as i64)
                .rem_euclid(7);
            let offset = if delta == 0 { 7 } else { delta };
            now.date()
                .checked_add_signed(chrono::Duration::days(offset))
        }
    }
}

fn parse_time_token(raw: &str) -> Option<NaiveTime> {
    let token = raw.trim();
    if token.is_empty() {
        return None;
    }
    if let Ok(t) = NaiveTime::parse_from_str(token, "%H:%M:%S") {
        return Some(t);
    }
    if let Ok(t) = NaiveTime::parse_from_str(token, "%H:%M") {
        return Some(t);
    }
    // 12h forms: "3pm", "11:30pm", "7 a.m."-style already lowered to am/pm.
    let pm = token.ends_with("pm");
    let digits = token.strip_suffix(if pm { "pm" } else { "am" })?;
    let digits = digits.trim();
    let (hour, minute) = match digits.split_once(':') {
        Some((h, m)) => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
        None => (digits.parse::<u32>().ok()?, 0),
    };
    if minute > 59 {
        return None;
    }
    // A redundant "pm" on a 24-hour hour ("14:35pm", "18pm") is a common
    // spoken form — keep the hour as-is instead of rejecting the token.
    let hour_24h = pm && (13..=23).contains(&hour);
    if !(1..=12).contains(&hour) && !hour_24h {
        return None;
    }
    let hour = if hour_24h {
        hour
    } else {
        (if hour == 12 { 0 } else { hour }) + if pm { 12 } else { 0 }
    };
    NaiveTime::from_hms_opt(hour, minute, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> NaiveDateTime {
        // Monday, 2026-12-07, 11:00:00 local.
        NaiveDateTime::new(
            NaiveDate::from_ymd_opt(2026, 12, 7).expect("valid date"),
            NaiveTime::from_hms_opt(11, 0, 0).expect("valid time"),
        )
    }

    fn iso(y: i32, mo: u32, d: u32, hh: u32, mm: u32) -> NaiveDateTime {
        NaiveDateTime::new(
            NaiveDate::from_ymd_opt(y, mo, d).expect("valid date"),
            NaiveTime::from_hms_opt(hh, mm, 0).expect("valid time"),
        )
    }

    #[test]
    fn now_local_round_trips_through_format_local_iso() {
        let stamp = format_local_iso(now_local());
        assert_eq!(
            parse_local_iso(&stamp).map(format_local_iso).as_deref(),
            Some(stamp.as_str())
        );
    }

    #[test]
    fn parses_day_then_time_and_time_then_day_for_relative_words() {
        assert_eq!(
            parse_due_input("Yesterday 15:00", now()),
            Some(iso(2026, 12, 6, 15, 0))
        );
        assert_eq!(
            parse_due_input("15:00 Yesterday", now()),
            Some(iso(2026, 12, 6, 15, 0))
        );
        assert_eq!(
            parse_due_input("Tomorrow 14:00", now()),
            Some(iso(2026, 12, 8, 14, 0))
        );
        assert_eq!(
            parse_due_input("14:00 Tomorrow", now()),
            Some(iso(2026, 12, 8, 14, 0))
        );
        assert_eq!(
            parse_due_input("Today 18:00", now()),
            Some(iso(2026, 12, 7, 18, 0))
        );
        assert_eq!(
            parse_due_input("TODAY 07:30", now()),
            Some(iso(2026, 12, 7, 7, 30))
        );
    }

    #[test]
    fn bare_day_word_gets_default_morning_time() {
        assert_eq!(
            parse_due_input("Tomorrow", now()),
            Some(iso(2026, 12, 8, 9, 0))
        );
        assert_eq!(
            parse_due_input("today", now()),
            Some(iso(2026, 12, 7, 9, 0))
        );
    }

    #[test]
    fn parses_weekday_both_orders_with_optional_next() {
        // now() is Monday 2026-12-07, so Friday resolves to 2026-12-11.
        assert_eq!(
            parse_due_input("Friday 14:00", now()),
            Some(iso(2026, 12, 11, 14, 0))
        );
        assert_eq!(
            parse_due_input("14:00 Friday", now()),
            Some(iso(2026, 12, 11, 14, 0))
        );
        assert_eq!(
            parse_due_input("next monday 9:00", now()),
            Some(iso(2026, 12, 14, 9, 0))
        );
        assert_eq!(
            parse_due_input("fri 8:00", now()),
            Some(iso(2026, 12, 11, 8, 0))
        );
        // A weekday named today is strictly the next occurrence (+7 days).
        assert_eq!(
            parse_due_input("Monday 10:00", now()),
            Some(iso(2026, 12, 14, 10, 0))
        );
    }

    #[test]
    fn parses_12h_am_pm_forms() {
        assert_eq!(
            parse_due_input("Tomorrow 3pm", now()),
            Some(iso(2026, 12, 8, 15, 0))
        );
        assert_eq!(
            parse_due_input("3pm Tomorrow", now()),
            Some(iso(2026, 12, 8, 15, 0))
        );
        assert_eq!(
            parse_due_input("Tomorrow 11:30 pm", now()),
            Some(iso(2026, 12, 8, 23, 30))
        );
        assert_eq!(
            parse_due_input("Today 12am", now()),
            Some(iso(2026, 12, 7, 0, 0))
        );
        assert_eq!(
            parse_due_input("Today 12pm", now()),
            Some(iso(2026, 12, 7, 12, 0))
        );
    }

    #[test]
    fn redundant_pm_on_24h_hours_is_accepted() {
        // "14:35pm" and "18pm" are spoken 24h forms with a redundant suffix.
        assert_eq!(
            parse_due_input("14:35pm", now()),
            Some(iso(2026, 12, 7, 14, 35))
        );
        assert_eq!(
            parse_due_input("Today 14:35 pm", now()),
            Some(iso(2026, 12, 7, 14, 35))
        );
        assert_eq!(
            parse_due_input("today at 14:35pm", now()),
            Some(iso(2026, 12, 7, 14, 35))
        );
        assert_eq!(
            parse_due_input("Tomorrow 18pm", now()),
            Some(iso(2026, 12, 8, 18, 0))
        );
        assert_eq!(
            parse_due_input("Today 23:59pm", now()),
            Some(iso(2026, 12, 7, 23, 59))
        );
        // A redundant "am" on a 24h hour stays contradictory and is rejected.
        assert_eq!(parse_due_input("Today 14:35am", now()), None);
        assert_eq!(parse_due_input("Today 24pm", now()), None);
    }

    #[test]
    fn bare_time_uses_today_and_rolls_forward_when_already_past() {
        assert_eq!(
            parse_due_input("18:00", now()),
            Some(iso(2026, 12, 7, 18, 0))
        );
        assert_eq!(
            parse_due_input("09:30", now()),
            Some(iso(2026, 12, 8, 9, 30))
        );
        assert_eq!(parse_due_input("6pm", now()), Some(iso(2026, 12, 7, 18, 0)));
    }

    #[test]
    fn parses_iso_dates_and_datetimes() {
        assert_eq!(
            parse_due_input("2026-12-10", now()),
            Some(iso(2026, 12, 10, 0, 0))
        );
        assert_eq!(
            parse_due_input("2026-12-10T14:30", now()),
            Some(iso(2026, 12, 10, 14, 30))
        );
        assert_eq!(
            parse_due_input("2026-12-10T14:30:45", now()),
            Some(iso(2026, 12, 10, 14, 30) + chrono::Duration::seconds(45))
        );
        assert_eq!(
            parse_due_input("2026-12-10 14:30", now()),
            Some(iso(2026, 12, 10, 14, 30))
        );
    }

    #[test]
    fn parse_local_iso_accepts_rfc3339_wire_converted_to_local() {
        let parsed = parse_local_iso("2026-12-07T11:10:11Z");
        let expected = DateTime::parse_from_rfc3339("2026-12-07T11:10:11Z")
            .expect("valid wire")
            .with_timezone(&Local)
            .naive_local();
        assert_eq!(parsed, Some(expected));
        assert_eq!(
            normalize_timestamp("2026-12-08T14:30:00"),
            Some("2026-12-08T14:30:00".to_owned())
        );
    }

    #[test]
    fn freeform_and_empty_inputs_return_none() {
        assert_eq!(parse_due_input("", now()), None);
        assert_eq!(parse_due_input("   ", now()), None);
        assert_eq!(parse_due_input("banana", now()), None);
        assert_eq!(parse_due_input("see you soon", now()), None);
        assert_eq!(parse_due_input("15:00 banana", now()), None);
        assert_eq!(parse_due_input("Today Tomorrow", now()), None);
        assert_eq!(parse_local_iso("not a date"), None);
    }

    #[test]
    fn is_overdue_compares_structured_due_at_against_now() {
        assert!(is_overdue("2026-12-07T10:59:59", now()));
        assert!(!is_overdue("2026-12-07T11:00:00", now()));
        assert!(!is_overdue("2026-12-08T14:00:00", now()));
        assert!(!is_overdue("sometime soon", now()));
    }

    #[test]
    fn format_relative_label_covers_day_buckets() {
        assert_eq!(
            format_relative_label(iso(2026, 12, 7, 18, 0), now()),
            "Today 18:00"
        );
        assert_eq!(
            format_relative_label(iso(2026, 12, 8, 14, 0), now()),
            "Tomorrow 14:00"
        );
        assert_eq!(
            format_relative_label(iso(2026, 12, 6, 15, 0), now()),
            "Yesterday 15:00"
        );
        assert_eq!(
            format_relative_label(iso(2026, 12, 11, 14, 0), now()),
            "Friday 14:00"
        );
        assert_eq!(
            format_relative_label(iso(2027, 1, 2, 8, 0), now()),
            "2027-01-02 08:00"
        );
    }

    #[test]
    fn format_created_label_buckets_elapsed_time() {
        assert_eq!(format_created_label(now(), now()), "just now");
        assert_eq!(
            format_created_label(now() - chrono::Duration::minutes(5), now()),
            "5 min ago"
        );
        assert_eq!(
            format_created_label(now() - chrono::Duration::hours(3), now()),
            "3 hr ago"
        );
        assert_eq!(
            format_created_label(iso(2026, 12, 6, 15, 0), now()),
            "Yesterday 15:00"
        );
    }
}
