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

/// `Authorization: Bearer <key>` value for a configured (non-blank) API key,
/// or `None` when no key is set or the key is not a valid header value
/// (pure, unit-tested). The key is trimmed like the other config strings.
fn bearer_header_value(api_key: &str) -> Option<reqwest::header::HeaderValue> {
    let key = api_key.trim();
    if key.is_empty() {
        return None;
    }
    reqwest::header::HeaderValue::from_str(&format!("Bearer {key}")).ok()
}

/// Default request headers for LLM endpoint requests: the Bearer auth header
/// only when an API key is configured, an empty map otherwise (pure,
/// unit-tested). Shared by `/chat/completions` and the `/models` probe.
fn llm_auth_headers(config: &AiConfig) -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(value) = bearer_header_value(&config.llm_api_key) {
        headers.insert(reqwest::header::AUTHORIZATION, value);
    }
    headers
}

/// Replace every occurrence of the configured API key in an error string so
/// a server that echoes the Authorization header can never leak it into
/// logs or toasts (pure, unit-tested). A blank key leaves the text untouched.
fn redact_secret(text: &str, api_key: &str) -> String {
    let key = api_key.trim();
    if key.is_empty() || !text.contains(key) {
        return text.to_owned();
    }
    text.replace(key, "[redacted]")
}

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

/// JSON Schema for the Stage 2 extraction reply (mobile parity): the
/// string form of [`capture_extraction_response_format`], used by
/// [`json_schema_for_system_prompt`].
pub const EXTRACTION_JSON_SCHEMA: &str = r#"{"type":"object","additionalProperties":false,"required":["title","summary","tags","extracted_tasks"],"properties":{"title":{"type":"string"},"summary":{"type":"string"},"tags":{"type":"array","items":{"type":"string"},"maxItems":4},"extracted_tasks":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["title"],"properties":{"title":{"type":"string"},"due_text":{"type":["string","null"]}}}}}}"#;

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

/// JSON Schema for the Stage 1 vision gate reply (mobile parity): the
/// string form of [`vision_gate_response_format`], used by
/// [`json_schema_for_system_prompt`].
pub const VISION_GATE_JSON_SCHEMA: &str = r#"{"type":"object","additionalProperties":false,"required":["screen_type","discard_reason","scene","ocr_text"],"properties":{"screen_type":{"type":"string","enum":["lockscreen","homescreen","useful_content"]},"discard_reason":{"type":["string","null"]},"scene":{"type":"string"},"ocr_text":{"type":"string"}}}"#;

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

/// Tape Mode classifier (slice 1): one cheap pass over the recording
/// before Map decides which prompt variant to use. Fail-open in the
/// pipeline: any parse/backend failure degrades to `general`. Mirrors the
/// mobile `prompt.rs` text verbatim.
pub const TAPE_CLASSIFY_PROMPT: &str = r#"Classify one recording transcript into a single kind. Output ONLY one JSON object with key: "kind" (one of "meeting", "lecture", "interview", "general").

RULES:
- "meeting": a workplace, school, or project team sync, standup, postmortem, design review, or group planning session where teammates coordinate, decide, or assign work (even when teammates ask each other questions).
- "lecture": one instructor, professor, or presenter teaching concepts to an audience in a class, seminar, or workshop (even with an opening greeting like "Good morning everyone", a brief audience question, or an assignment at the end).
- "interview": a podcast, radio/journalism segment, job screen, user-research session, or fireside Q&A where a host or interviewer questions one guest about their experience or views.
- "general": solo voice memos, personal brain dumps or solo project brainstorms, errands, journals, casual rambling, personal or service phone calls (e.g. home repair, clinic, support), music, and ambient sound.
- Pick the single best kind. When unsure, choose "general".

EXAMPLES (format and boundary guide only — NEVER copy words from EXAMPLES):
"Alright team, sprint status — did QA clear the billing patch, and can Leo update the docs?" -> {"kind":"meeting"}
"Good morning everyone, today we cover photosynthesis and how chloroplasts convert light into ATP. Question in the back?" -> {"kind":"lecture"}
"Welcome to the show, Clara. What made you leave finance to open a ceramic studio?" -> {"kind":"interview"}
"Late-night brain dump for my woodworking shelf: the pine brackets feel flimsy, maybe switch to thicker oak and hide the screws." -> {"kind":"general"}
"Hi Sarah, my kitchen sink pipe has been dripping since morning, could the handyman stop by Tuesday?" -> {"kind":"general"}"#;

/// JSON Schema for the tape classifier output (mobile parity).
pub const TAPE_CLASSIFY_JSON_SCHEMA: &str = r#"{"type":"object","additionalProperties":false,"required":["kind"],"properties":{"kind":{"type":"string","enum":["meeting","lecture","interview","general"]}}}"#;

/// What the tape classifier judged the recording to be (Tape Mode slice 1).
/// Drives the Map/Reduce prompt variant and the summary heading; the
/// classifier is fail-open, so [`TapeKind::General`] doubles as the honest
/// "unknown" default. Defined in the integrations layer so the prompt and
/// schema routing below stay layer-pure; the services layer re-exports it
/// from `crate::services::ai_meeting`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TapeKind {
    /// People coordinating, deciding, or assigning work.
    Meeting,
    /// One speaker teaching, explaining, or presenting material.
    Lecture,
    /// Question-and-answer between an asker and a responder.
    Interview,
    /// Anything else — the fail-open default.
    #[default]
    General,
}

impl TapeKind {
    /// The lowercase wire label used by the classifier JSON contract.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Meeting => "meeting",
            Self::Lecture => "lecture",
            Self::Interview => "interview",
            Self::General => "general",
        }
    }
}

/// Meeting Map stage (mobile ADR-0111 Phase 1, Tape Mode slice 1 unified
/// schema): condense ONE transcript chunk. Runs once per chunk, so it must
/// stay cheap and never invent facts outside its slice. Kept as the Meeting
/// variant of [`tape_map_prompt`] for backward-compatible callers; the
/// `decisions` key became `key_points`. Mirrors the mobile `prompt.rs` text
/// verbatim.
pub const MEETING_MAP_PROMPT: &str = r#"Summarize one chunk of a long meeting transcript. Output ONLY one JSON object with keys: "summary", "key_points", "open_items", "tasks" (array of {"title", "due_text"}).

RULES:
- Language: Write every field in the SAME language as the chunk. Never translate.
- Voice: Write direct, factual notes. Never write "The user...", "The author...", or "This recording...".
- Accuracy: Keep names, numbers, codes, dates, and URLs exactly as spoken. Never invent facts, times, or actions.
- "summary": 1-2 concise sentences covering what this chunk decided or discussed. No preamble, no speaker labels.
- "key_points": up to 4 concrete choices or plans agreed in this chunk (state outcomes directly, not "Proposed..."), empty array when none.
- "open_items": up to 3 questions, blockers, or decisions explicitly left UNRESOLVED in this chunk, [] when none — never invent questions or list items already answered.
- "tasks": up to 4 concrete future actions assigned, requested ("can you..."), or agreed to do ("let's...", "we should...", "I'll...") — extract EVERY real follow-up even if already in "key_points". Write each task "title" as a concrete verb-first action (if a person is named, write "Name: action" — NEVER output just a person's name, repeat the name twice, or write the literal word "Owner" or a timestamp). Return [] ONLY when no future action was agreed or requested — never turn past/completed actions or brainstorm ideas into tasks. "due_text": ONLY when a real day, date, or time is explicitly spoken in this chunk (short 1-4 word time phrase only, never the task action; omit/null if none — NEVER invent "tomorrow", "next week", "next meeting", or durations, and never copy recording timestamps).
- When the chunk starts with "Marked moments:", treat those timestamps as silent importance hints only — weight them in "summary" and "key_points", and NEVER quote "Marked moments:" or copy any "[MM:SS]" timestamp into any field.
- Ignore filler, small talk, and transcription noise."#;

/// Lecture Map variant of [`MEETING_MAP_PROMPT`]: the chunk is taught
/// material, so key points are concepts and facts.
const TAPE_MAP_LECTURE_PROMPT: &str = r#"Summarize one chunk of a long lecture transcript. Output ONLY one JSON object with keys: "summary", "key_points", "open_items", "tasks" (array of {"title", "due_text"}).

RULES:
- Language: Write every field in the SAME language as the chunk. Never translate.
- Voice: Write direct, factual study notes. Never write "The speaker...", "The user...", or "This recording...".
- Accuracy: Keep names, numbers, codes, dates, and URLs exactly as spoken. Never invent facts, times, or actions.
- "summary": 1-2 concise sentences covering what this chunk taught or explained. No preamble, no speaker labels.
- "key_points": up to 4 key concepts, definitions, and facts taught in this chunk (not homework/assignments), empty array when none.
- "open_items": usually []. Include an item (up to 3) ONLY if the instructor or a student explicitly leaves a question unanswered in this chunk — never invent study or follow-up questions.
- "tasks": usually []. Extract a task ONLY when the instructor explicitly assigns homework, reading, a problem set, lab, or hands-on practice/submission exercise for listeners to complete or bring — extract it even if mentioned elsewhere. Never invent study or analysis tasks. "due_text": ONLY when a real day, date, or time is explicitly spoken in this chunk (short 1-4 word phrase, no verbs; omit/null if none — NEVER invent deadlines or copy recording timestamps).
- When the chunk starts with "Marked moments:", treat those timestamps as silent importance hints only — weight them in "summary" and "key_points", and NEVER quote "Marked moments:" or copy any "[MM:SS]" timestamp into any field.
- Ignore filler, small talk, and transcription noise."#;

/// Interview Map variant of [`MEETING_MAP_PROMPT`]: the chunk is
/// question-and-answer, so key points are answers and positions.
const TAPE_MAP_INTERVIEW_PROMPT: &str = r#"Summarize one chunk of a long interview transcript. Output ONLY one JSON object with keys: "summary", "key_points", "open_items", "tasks" (array of {"title", "due_text"}).

RULES:
- Language: Write every field in the SAME language as the chunk. Never translate.
- Voice: Write direct, factual notes using the guest's name when known. Never write "The user..." or "This recording...".
- Accuracy: Keep names, numbers, codes, dates, and URLs exactly as spoken. Never invent facts, times, or actions.
- "summary": 1-2 concise sentences covering what this chunk asked or answered. No preamble, no speaker labels.
- "key_points": up to 4 key answers, positions, and claims stated in this chunk, empty array when none.
- "open_items": usually []. Include an item (up to 3) ONLY if a question or disagreement is explicitly left unanswered in this chunk — never copy answered interview questions or invent follow-up questions.
- "tasks": usually []. Never turn a guest's advice, tips, past work, opinions, or recommendations to listeners into tasks. Extract a task ONLY when the host or guest explicitly promises a concrete personal follow-up action between themselves after the conversation, even if mentioned in "key_points". "due_text": ONLY when a real day, date, or time is explicitly spoken in this chunk (short 1-4 word phrase, no verbs; omit/null if none — NEVER invent deadlines or copy recording timestamps).
- When the chunk starts with "Marked moments:", treat those timestamps as silent importance hints only — weight them in "summary" and "key_points", and NEVER quote "Marked moments:" or copy any "[MM:SS]" timestamp into any field.
- Ignore filler, small talk, and transcription noise."#;

/// General Map variant of [`MEETING_MAP_PROMPT`]: the fail-open kind —
/// key points are simply the main points covered.
const TAPE_MAP_GENERAL_PROMPT: &str = r#"Summarize one chunk of a long recording transcript. Output ONLY one JSON object with keys: "summary", "key_points", "open_items", "tasks" (array of {"title", "due_text"}).

RULES:
- Language: Write every field in the SAME language as the chunk. Never translate.
- Voice: Write direct, factual notes. Never write "The speaker...", "The user...", or "This recording...".
- Accuracy: Keep names, numbers, codes, dates, and URLs exactly as spoken. Never invent facts, times, or actions.
- "summary": 1-2 concise sentences covering what this chunk discussed. No preamble, no speaker labels.
- "key_points": up to 4 main points covered in this chunk, empty array when none.
- "open_items": up to 3 questions, blockers, or checks explicitly left UNRESOLVED in this chunk, [] when none — never invent questions.
- "tasks": Return [] for brainstorms or creative/product/game design ideas ("what if...", "maybe...", "we could...") — never turn hypothetical ideas into "Implement/Design/Develop" tasks. Otherwise, extract up to 4 concrete real-life errands, bills, calls, messages, appointments, or reminders the speaker commits to doing ("need to...", "remember to...", "I'll..."), writing each "title" as a verb phrase (never just a place or name) and combining multi-item shopping or packing lists into one errand; extract EVERY real commitment even if undated or already in "key_points". "due_text": ONLY when a real day, date, or time is explicitly spoken in this chunk (short 1-4 word phrase, no verbs; omit/null if none — NEVER invent "tomorrow", "next session", "night", or durations, and never copy recording timestamps).
- When the chunk starts with "Marked moments:", treat those timestamps as silent importance hints only — weight them in "summary" and "key_points", and NEVER quote "Marked moments:" or copy any "[MM:SS]" timestamp into any field.
- Ignore filler, small talk, and transcription noise."#;

/// JSON Schema for the Map stage output (shared by all four tape kinds,
/// mobile parity).
pub const MEETING_MAP_JSON_SCHEMA: &str = r#"{"type":"object","additionalProperties":false,"required":["summary","key_points","open_items","tasks"],"properties":{"summary":{"type":"string"},"key_points":{"type":"array","items":{"type":"string"}},"open_items":{"type":"array","items":{"type":"string"}},"tasks":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["title"],"properties":{"title":{"type":"string"},"due_text":{"type":["string","null"]}}}}}}"#;

/// Meeting Reduce stage (mobile ADR-0111 Phase 1, Tape Mode slice 1 unified
/// schema): merge the per-chunk Map notes into one record. The Rust
/// assembly owns the marker and tag invariants; the model only writes
/// prose. Kept as the Meeting variant of [`tape_reduce_prompt`] for
/// backward-compatible callers; `key_decisions` became `key_points`.
/// Mirrors the mobile `prompt.rs` text verbatim.
pub const MEETING_REDUCE_PROMPT: &str = r#"Distill one meeting (transcript or per-chunk notes) into a single record. Output ONLY one JSON object with keys: "title", "overview", "key_points", "highlights", "open_items", "tags", "tasks" (array of {"title", "due_text"}).

RULES:
- Language: Write every field in the SAME language as the input. Never translate.
- Voice: Write direct, factual notes. Never write "The user...", "The author...", or "This recording...".
- Accuracy: Keep names, numbers, codes, dates, and URLs exactly as written. Never invent facts, times, or actions, and never merge two different decisions into one.
- "title": short capitalized phrase (2-6 words, no ending period) naming the meeting's main subject.
- "overview": 2-3 concise sentences of plain prose summarizing the whole meeting (no section headers, bullet lists, or field labels inside overview).
- "key_points": up to 5 concise, deduplicated concrete decisions or agreed plans, most important first; state each outcome directly (e.g. "Organize X to achieve Y", not "Proposed X" or "Suggested X").
- "highlights": up to 3 notable quotes, numbers, or outcomes NOT already in "key_points" (empty array when none).
- "open_items": up to 3 questions, blockers, or decisions explicitly left UNRESOLVED and NOT already in "key_points" or "tasks". Return [] when none — never invent questions or placeholder text.
- "tags": 2-4 lowercase topical words. No dates, weekday names, or clock times.
- "tasks": up to 6 deduplicated concrete future actions assigned, requested ("can you..."), or agreed to do ("let's...", "we should...", "I'll...") — keep all concrete tasks from the input and extract EVERY real follow-up even if already in "key_points". Write each task "title" as a concrete verb-first action (if a person is named, write "Name: action" — NEVER output just a person's name, repeat the name twice, or write the literal word "Owner" or a timestamp). Return [] ONLY when no future action was agreed or requested — never turn past/completed actions, observations, or brainstorm ideas into tasks. "due_text": ONLY when a real day, date, or time is explicitly stated in the input (short 1-4 word time phrase only, never the task action; omit/null if none — NEVER invent "tomorrow", "next week", "next meeting", or durations, and never copy recording timestamps).
- When the input contains "Marked moments:", treat those timestamps as silent importance hints only — weight them in "overview" and "key_points", and NEVER quote "Marked moments:" or copy any "[MM:SS]" timestamp into any field."#;

/// Lecture Reduce variant of [`MEETING_REDUCE_PROMPT`].
const TAPE_REDUCE_LECTURE_PROMPT: &str = r#"Distill one lecture (transcript or per-chunk notes) into a single record. Output ONLY one JSON object with keys: "title", "overview", "key_points", "highlights", "open_items", "tags", "tasks" (array of {"title", "due_text"}).

RULES:
- Language: Write every field in the SAME language as the input. Never translate.
- Voice: Write direct, factual study notes. Never write "The speaker...", "The user...", or "This recording...".
- Accuracy: Keep names, numbers, codes, dates, and URLs exactly as written. Never invent facts, times, or actions, and never merge two different points into one.
- "title": short capitalized phrase (2-6 words, no ending period) naming the lecture's main subject.
- "overview": 2-3 concise sentences of plain prose summarizing the whole lecture (no section headers, bullet lists, or field labels inside overview).
- "key_points": up to 5 concise, deduplicated key concepts taught (not homework/assignments), most important first.
- "highlights": up to 3 notable quotes, numbers, or examples NOT already in "key_points" (empty array when none).
- "open_items": usually []. Include an item (up to 3) ONLY if the instructor or a student explicitly left a question unanswered — never invent study/follow-up questions or write placeholder text.
- "tags": 2-4 lowercase topical words. No dates, weekday names, or clock times.
- "tasks": usually []. Extract a task ONLY when the instructor explicitly assigns homework, reading, a problem set, lab, or hands-on practice/submission exercise for listeners to complete or bring (often given near the end of the lecture) — extract it even if mentioned elsewhere. Never invent study or analysis tasks. "due_text": ONLY when a real day, date, or time is explicitly stated in the input (short 1-4 word phrase, no verbs; omit/null if none — NEVER invent deadlines or copy recording timestamps).
- When the input contains "Marked moments:", treat those timestamps as silent importance hints only — weight them in "overview" and "key_points", and NEVER quote "Marked moments:" or copy any "[MM:SS]" timestamp into any field."#;

/// Interview Reduce variant of [`MEETING_REDUCE_PROMPT`].
const TAPE_REDUCE_INTERVIEW_PROMPT: &str = r#"Distill one interview (transcript or per-chunk notes) into a single record. Output ONLY one JSON object with keys: "title", "overview", "key_points", "highlights", "open_items", "tags", "tasks" (array of {"title", "due_text"}).

RULES:
- Language: Write every field in the SAME language as the input. Never translate.
- Voice: Write direct, factual notes using the guest's name when known. Never write "The user..." or "This recording...".
- Accuracy: Keep names, numbers, codes, dates, and URLs exactly as written. Never invent facts, times, or actions, and never merge two different answers into one.
- "title": short capitalized phrase (2-6 words, no ending period) naming the interview's main subject.
- "overview": 2-3 concise sentences of plain prose summarizing the whole interview (no section headers, bullet lists, or field labels inside overview).
- "key_points": up to 5 concise, deduplicated key answers and positions, most important first.
- "highlights": up to 3 notable quotes, numbers, or claims NOT already in "key_points" (empty array when none).
- "open_items": usually []. Include an item (up to 3) ONLY if a question or disagreement was explicitly left unanswered — never copy answered interview questions, invent follow-up questions, or write placeholder text.
- "tags": 2-4 lowercase topical words. No dates, weekday names, or clock times.
- "tasks": usually []. Never turn a guest's advice, tips, past work, opinions, or recommendations to listeners into tasks. Extract a task ONLY when the host or guest explicitly promises a concrete personal follow-up action between themselves after the conversation, even if already in "key_points" (never write the literal word "Owner" or a timestamp). "due_text": ONLY when a real day, date, or time is explicitly stated in the input (short 1-4 word phrase, no verbs; omit/null if none — NEVER invent deadlines or copy recording timestamps).
- When the input contains "Marked moments:", treat those timestamps as silent importance hints only — weight them in "overview" and "key_points", and NEVER quote "Marked moments:" or copy any "[MM:SS]" timestamp into any field."#;

/// General Reduce variant of [`MEETING_REDUCE_PROMPT`].
const TAPE_REDUCE_GENERAL_PROMPT: &str = r#"Distill one recording (transcript or per-chunk notes) into a single record. Output ONLY one JSON object with keys: "title", "overview", "key_points", "highlights", "open_items", "tags", "tasks" (array of {"title", "due_text"}).

RULES:
- Language: Write every field in the SAME language as the input. Never translate.
- Voice: Write direct, factual notes. Never write "The speaker...", "The user...", or "This recording...".
- Accuracy: Keep names, numbers, codes, dates, and URLs exactly as written. Never invent facts, times, or actions, and never merge two different points into one.
- "title": short capitalized phrase (2-6 words, no ending period) naming the recording's main subject.
- "overview": 2-3 concise sentences of plain prose summarizing the whole recording (no section headers, bullet lists, or field labels inside overview).
- "key_points": up to 5 concise, deduplicated main points, most important first.
- "highlights": up to 3 notable quotes, numbers, or outcomes NOT already in "key_points" (empty array when none).
- "open_items": up to 3 questions, blockers, or checks explicitly left UNRESOLVED and NOT already in "key_points" or "tasks". Return [] when none — never invent questions or placeholder text.
- "tags": 2-4 lowercase topical words. No dates, weekday names, or clock times.
- "tasks": Return [] for brainstorms or creative/product/game design ideas ("what if...", "maybe...", "we could...") — never turn hypothetical ideas into "Implement/Design/Develop" tasks. Otherwise, extract up to 6 deduplicated concrete real-life errands, bills, calls, messages, appointments, or reminders the speaker commits to doing ("need to...", "remember to...", "I'll..."), writing each "title" as a verb phrase (never just a place or name) and combining multi-item shopping or packing lists into one errand; extract EVERY real commitment even if undated or already in "key_points" (never write the literal word "Owner" or a timestamp). "due_text": ONLY when a real day, date, or time is explicitly stated in the input (short 1-4 word phrase, no verbs; omit/null if none — NEVER invent "tomorrow", "next session", "night", or durations, and never copy recording timestamps).
- When the input contains "Marked moments:", treat those timestamps as silent importance hints only — weight them in "overview" and "key_points", and NEVER quote "Marked moments:" or copy any "[MM:SS]" timestamp into any field."#;

/// JSON Schema for the Reduce stage output (shared by all four tape kinds,
/// mobile parity).
pub const MEETING_REDUCE_JSON_SCHEMA: &str = r#"{"type":"object","additionalProperties":false,"required":["title","overview","key_points","highlights","open_items","tags","tasks"],"properties":{"title":{"type":"string"},"overview":{"type":"string"},"key_points":{"type":"array","items":{"type":"string"}},"highlights":{"type":"array","items":{"type":"string"}},"open_items":{"type":"array","items":{"type":"string"}},"tags":{"type":"array","items":{"type":"string"}},"tasks":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["title"],"properties":{"title":{"type":"string"},"due_text":{"type":["string","null"]}}}}}}"#;

/// Strict JSON schema for the Map stage reply (mirrors
/// [`MEETING_MAP_JSON_SCHEMA`]; shared by all four tape kinds).
pub fn meeting_map_response_format() -> serde_json::Value {
    serde_json::json!({
        "type": "json_schema",
        "json_schema": {
            "name": "meeting_map",
            "strict": true,
            "schema": {
                "type": "object",
                "properties": {
                    "summary": { "type": "string" },
                    "key_points": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "open_items": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "tasks": {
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
                "required": ["summary", "key_points", "open_items", "tasks"],
                "additionalProperties": false
            }
        }
    })
}

/// Strict JSON schema for the Reduce stage reply (mirrors
/// [`MEETING_REDUCE_JSON_SCHEMA`]; shared by all four tape kinds).
pub fn meeting_reduce_response_format() -> serde_json::Value {
    serde_json::json!({
        "type": "json_schema",
        "json_schema": {
            "name": "meeting_reduce",
            "strict": true,
            "schema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "overview": { "type": "string" },
                    "key_points": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "highlights": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "open_items": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "tags": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "tasks": {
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
                "required": [
                    "title",
                    "overview",
                    "key_points",
                    "highlights",
                    "open_items",
                    "tags",
                    "tasks"
                ],
                "additionalProperties": false
            }
        }
    })
}

/// The Map stage prompt for one tape kind (Tape Mode slice 1). The four
/// variants share the JSON contract and differ only in the transcript
/// description and the "key_points" wording; the Meeting variant is
/// [`MEETING_MAP_PROMPT`] verbatim.
pub fn tape_map_prompt(kind: TapeKind) -> String {
    match kind {
        TapeKind::Meeting => MEETING_MAP_PROMPT.to_owned(),
        TapeKind::Lecture => TAPE_MAP_LECTURE_PROMPT.to_owned(),
        TapeKind::Interview => TAPE_MAP_INTERVIEW_PROMPT.to_owned(),
        TapeKind::General => TAPE_MAP_GENERAL_PROMPT.to_owned(),
    }
}

/// The Reduce stage prompt for one tape kind (Tape Mode slice 1); the
/// Meeting variant is [`MEETING_REDUCE_PROMPT`] verbatim.
pub fn tape_reduce_prompt(kind: TapeKind) -> String {
    match kind {
        TapeKind::Meeting => MEETING_REDUCE_PROMPT.to_owned(),
        TapeKind::Lecture => TAPE_REDUCE_LECTURE_PROMPT.to_owned(),
        TapeKind::Interview => TAPE_REDUCE_INTERVIEW_PROMPT.to_owned(),
        TapeKind::General => TAPE_REDUCE_GENERAL_PROMPT.to_owned(),
    }
}

/// Select the JSON schema matching a known system prompt (Tape Mode slice
/// 1 parity): the classify prompt, all four Map variants, and all four
/// Reduce variants route to their shared schema; custom prompts get none.
pub fn json_schema_for_system_prompt(system_prompt: &str) -> Option<&'static str> {
    let trimmed = system_prompt.trim_start();
    if trimmed.starts_with(TAPE_CLASSIFY_PROMPT) {
        Some(TAPE_CLASSIFY_JSON_SCHEMA)
    } else if trimmed.starts_with(VISION_GATE_PROMPT) {
        Some(VISION_GATE_JSON_SCHEMA)
    } else if trimmed.starts_with(MEETING_MAP_PROMPT)
        || trimmed.starts_with(TAPE_MAP_LECTURE_PROMPT)
        || trimmed.starts_with(TAPE_MAP_INTERVIEW_PROMPT)
        || trimmed.starts_with(TAPE_MAP_GENERAL_PROMPT)
    {
        Some(MEETING_MAP_JSON_SCHEMA)
    } else if trimmed.starts_with(MEETING_REDUCE_PROMPT)
        || trimmed.starts_with(TAPE_REDUCE_LECTURE_PROMPT)
        || trimmed.starts_with(TAPE_REDUCE_INTERVIEW_PROMPT)
        || trimmed.starts_with(TAPE_REDUCE_GENERAL_PROMPT)
    {
        Some(MEETING_REDUCE_JSON_SCHEMA)
    } else if trimmed.starts_with(SYSTEM_PROMPT) {
        Some(EXTRACTION_JSON_SCHEMA)
    } else {
        None
    }
}

/// Meeting Mode (mobile ADR-0111 Phase 1): one structured-JSON chat call for
/// a Map or Reduce stage. Reuses the same auth headers, extended→plain
/// retry ladder, secret redaction, and think-block/fence stripping as
/// [`stage2_extraction`], but returns the raw JSON object so the caller
/// parses it into its stage-specific notes type (an unreadable reply is a
/// `Parse` error the Map-Reduce orchestration degrades, never a silent
/// empty note). `enable_thinking` overrides `config.enable_thinking` for
/// the extended attempt — the Tape Map/Reduce stages pass `false` (a
/// deterministic note must never spend tokens on a reasoning trace).
pub async fn complete_structured_json(
    config: &AiConfig,
    system_prompt: &str,
    response_format: &serde_json::Value,
    user_text: &str,
    enable_thinking: bool,
) -> Result<serde_json::Value, AiError> {
    let url = format!(
        "{}/chat/completions",
        config.llm_base_url.trim_end_matches('/')
    );
    let client = reqwest::Client::builder()
        .timeout(EXTRACT_TIMEOUT)
        .default_headers(llm_auth_headers(config))
        .build()
        .map_err(AiError::Http)?;
    let content = serde_json::json!([{ "type": "text", "text": user_text }]);
    let mut last_status: Option<reqwest::StatusCode> = None;
    for extended in [true, false] {
        let payload = chat_payload(
            &config.llm_model,
            system_prompt,
            content.clone(),
            extended,
            enable_thinking,
            response_format,
        );
        let response = client
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(AiError::Http)?;
        let status = response.status();
        if status.is_success() {
            let body = response.text().await.map_err(AiError::Http)?;
            let (raw, finish_reason) = completion_content(&body)?;
            if finish_reason.as_deref() == Some("length") {
                // Metadata only — never the reply text itself.
                tracing::warn!(
                    chars = raw.len(),
                    "ai: meeting structured reply truncated (finish_reason=length)"
                );
            }
            let candidate = extract_json_object(&raw).ok_or_else(|| {
                AiError::Parse(format!(
                    "no JSON object found in the meeting output (len={}, finish_reason={})",
                    raw.len(),
                    finish_reason.as_deref().unwrap_or("unknown")
                ))
            })?;
            // Grammar-less engines emit trailing commas before `}` / `]`
            // and unquoted bare identifiers in arrays (e.g., Gemma 4 E2B
            // `"tags": [attendance, health]`). Repair only as a fallback.
            let cleaned = strip_trailing_commas(candidate);
            return serde_json::from_str(&cleaned)
                .or_else(|_| serde_json::from_str(&repair_unquoted_array_items(&cleaned)))
                .map_err(|err| {
                    AiError::Parse(format!("meeting JSON did not match the schema: {err}"))
                });
        }
        if !retriable_rejection(status.as_u16()) {
            let err_body = response.text().await.unwrap_or_default();
            return Err(AiError::Unavailable(redact_secret(
                &format_http_error(&url, status, &err_body),
                &config.llm_api_key,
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

/// Strip trailing commas immediately before `}` / `]` outside quoted
/// strings: grammar-less engines (Gemma / LiteRT-LM class) emit
/// `"a", "b", }` and serde_json rejects the whole reply. The scan is
/// quote/escape-aware, so commas inside string content stay verbatim.
fn strip_trailing_commas(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_string = false;
    let mut escaped = false;
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            continue;
        }
        if ch != ',' {
            out.push(ch);
            continue;
        }
        // Keep the comma unless a `}` / `]` follows (ignoring whitespace).
        // Lookahead clones the peekable so the main stream stays in sync —
        // consuming here would desync the string state machine (a consumed
        // opening `"` would later be mistaken for a closing one).
        let mut closer = None;
        let mut lookahead = chars.clone();
        while let Some(&next) = lookahead.peek() {
            if next.is_whitespace() {
                lookahead.next();
                continue;
            }
            closer = Some(next);
            break;
        }
        if !matches!(closer, Some('}' | ']')) {
            out.push(',');
        }
    }
    out
}

/// Fallback repair for grammar-less engines (Gemma 4 E2B / LiteRT-LM)
/// that emit unquoted bare identifiers inside JSON arrays such as
/// `"tags": [attendance, health, student support]`. Only called when
/// standard JSON parsing (after `strip_trailing_commas`) fails.
fn repair_unquoted_array_items(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_string = false;
    let mut escaped = false;
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = input[i..].chars().next().unwrap();
        let ch_len = ch.len_utf8();
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += ch_len;
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            i += ch_len;
            continue;
        }
        if ch != '[' {
            out.push(ch);
            i += ch_len;
            continue;
        }
        let inner_start = i + 1;
        let mut j = inner_start;
        let mut bracket_depth = 1usize;
        let mut brace_depth = 0usize;
        let mut arr_in_str = false;
        let mut arr_esc = false;
        let mut commas = Vec::new();
        let mut close_pos = None;
        while j < bytes.len() {
            let c = input[j..].chars().next().unwrap();
            let c_len = c.len_utf8();
            if arr_in_str {
                if arr_esc {
                    arr_esc = false;
                } else if c == '\\' {
                    arr_esc = true;
                } else if c == '"' {
                    arr_in_str = false;
                }
            } else {
                match c {
                    '"' => arr_in_str = true,
                    '{' => brace_depth += 1,
                    '}' => brace_depth = brace_depth.saturating_sub(1),
                    '[' => bracket_depth += 1,
                    ']' => {
                        bracket_depth -= 1;
                        if bracket_depth == 0 {
                            close_pos = Some(j);
                            break;
                        }
                    }
                    ',' if bracket_depth == 1 && brace_depth == 0 => commas.push(j),
                    _ => {}
                }
            }
            j += c_len;
        }
        let Some(end) = close_pos else {
            out.push('[');
            i += 1;
            continue;
        };
        out.push('[');
        let mut seg_start = inner_start;
        let mut first = true;
        for comma_idx in commas.into_iter().chain(std::iter::once(end)) {
            let trimmed = input[seg_start..comma_idx].trim();
            seg_start = comma_idx + 1;
            if trimmed.is_empty() {
                continue;
            }
            if !first {
                out.push_str(", ");
            }
            first = false;
            if trimmed.starts_with('"')
                || matches!(trimmed, "true" | "false" | "null")
                || serde_json::from_str::<serde_json::Number>(trimmed).is_ok()
            {
                out.push_str(trimmed);
            } else if trimmed.starts_with('{') || trimmed.starts_with('[') {
                out.push_str(&repair_unquoted_array_items(trimmed));
            } else {
                out.push_str(
                    &serde_json::to_string(trimmed).unwrap_or_else(|_| format!("\"{trimmed}\"")),
                );
            }
        }
        out.push(']');
        i = end + 1;
    }
    out
}
/// the reply is one JSON object holding one short word.
const TAPE_CLASSIFY_MAX_TOKENS: u32 = 24;

/// Strict JSON schema for the tape classifier reply (mirrors
/// [`TAPE_CLASSIFY_JSON_SCHEMA`]).
fn tape_classify_response_format() -> serde_json::Value {
    serde_json::json!({
        "type": "json_schema",
        "json_schema": {
            "name": "tape_classify",
            "strict": true,
            "schema": {
                "type": "object",
                "properties": {
                    "kind": {
                        "type": "string",
                        "enum": ["meeting", "lecture", "interview", "general"]
                    }
                },
                "required": ["kind"],
                "additionalProperties": false
            }
        }
    })
}

/// Build the tape-classifier payload: temperature 0.0 + the 24-token cap on
/// both attempts; the extended attempt adds the thinking-OFF template kwargs
/// and the strict JSON `response_format` (older llama.cpp builds reject them
/// and get the plain retry). Pure — unit-tested in `llm_tests.rs`.
fn tape_classify_payload(model: &str, user_text: &str, extended: bool) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "model": model,
        "temperature": 0.0,
        "max_tokens": TAPE_CLASSIFY_MAX_TOKENS,
        "messages": [
            { "role": "system", "content": TAPE_CLASSIFY_PROMPT },
            { "role": "user", "content": [{ "type": "text", "text": user_text }] },
        ],
    });
    if extended {
        payload["chat_template_kwargs"] = serde_json::json!({ "enable_thinking": false });
        payload["response_format"] = tape_classify_response_format();
    }
    payload
}

fn parse_bare_tape_kind(raw: &str) -> Option<&'static str> {
    const PUNCT: &[char] = &['"', '\'', '`', '.', ',', ':', ';'];
    let stripped = strip_markdown_fence(raw)
        .unwrap_or(raw)
        .trim()
        .trim_matches(PUNCT)
        .trim();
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
        "meeting" => Some("meeting"),
        "lecture" => Some("lecture"),
        "interview" => Some("interview"),
        "general" => Some("general"),
        _ => None,
    }
}

/// Parse one tape-classifier reply: strict JSON `{ "kind": ... }` first,
/// falling back to bare-word replies (`"interview"`, ``"`lecture`"``,
/// `"kind: general"`) emitted by grammar-less engines.
fn parse_tape_classify_body(body: &str) -> Result<String, AiError> {
    let raw = completion_content(body)?.0;
    if let Some(kind) = extract_json_object(&raw)
        .and_then(|candidate| serde_json::from_str::<serde_json::Value>(candidate).ok())
        .and_then(|value| value.get("kind")?.as_str().map(str::to_owned))
    {
        return Ok(kind);
    }
    if let Some(bare) = parse_bare_tape_kind(&raw) {
        return Ok(bare.to_owned());
    }
    Err(AiError::Parse(
        "no JSON object or known kind found in the tape classify output".to_owned(),
    ))
}

/// One tape-classifier chat call (Tape Mode slice 1): temperature 0.0 and a
/// 24-token cap, thinking explicitly OFF (`enable_thinking: false` — Qwen
/// 3.5 otherwise burns the cap on reasoning), strict JSON via the extended
/// attempt's `response_format`, and a plain retry for older llama.cpp builds.
/// A classifier hiccup degrades fail-open to [`TapeKind::General`] in the
/// caller, so a degraded reply never sinks a meeting run. Returns the raw
/// `kind` value; the caller maps it through `parse_tape_kind`.
pub async fn complete_tape_classify(config: &AiConfig, user_text: &str) -> Result<String, AiError> {
    let url = format!(
        "{}/chat/completions",
        config.llm_base_url.trim_end_matches('/')
    );
    let client = reqwest::Client::builder()
        .timeout(EXTRACT_TIMEOUT)
        .default_headers(llm_auth_headers(config))
        .build()
        .map_err(AiError::Http)?;
    let mut last_status: Option<reqwest::StatusCode> = None;
    for extended in [true, false] {
        let payload = tape_classify_payload(&config.llm_model, user_text, extended);
        let response = client
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(AiError::Http)?;
        let status = response.status();
        if status.is_success() {
            let body = response.text().await.map_err(AiError::Http)?;
            return parse_tape_classify_body(&body);
        }
        if !retriable_rejection(status.as_u16()) {
            let err_body = response.text().await.unwrap_or_default();
            return Err(AiError::Unavailable(redact_secret(
                &format_http_error(&url, status, &err_body),
                &config.llm_api_key,
            )));
        }
        last_status = Some(status);
    }
    Err(AiError::Unavailable(format!(
        "tape classify endpoint {url} returned HTTP {} on every retry",
        last_status
            .map(|status| status.to_string())
            .unwrap_or_default()
    )))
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
            return Err(AiError::Unavailable(redact_secret(
                &format_http_error(url, status, &err_body),
                &config.llm_api_key,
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
            return Err(AiError::Unavailable(redact_secret(
                &format_http_error(url, status, &err_body),
                &config.llm_api_key,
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
        .default_headers(llm_auth_headers(config))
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
        .default_headers(llm_auth_headers(config))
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

/// Read the assistant message content and the `finish_reason` out of a
/// `chat/completions` JSON body. The reason drives honest truncation
/// diagnostics: `length` means the reply hit the token cap mid-JSON.
fn completion_content(body: &str) -> Result<(String, Option<String>), AiError> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|err| AiError::Parse(format!("chat/completions response is not JSON: {err}")))?;
    let choice = value
        .get("choices")
        .and_then(serde_json::Value::as_array)
        .and_then(|choices| choices.first());
    let content = choice
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| AiError::Parse("no assistant message content in response".to_owned()))?;
    let finish_reason = choice
        .and_then(|choice| choice.get("finish_reason"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    Ok((content, finish_reason))
}

/// Read the assistant message out of a `chat/completions` JSON body and
/// parse it into an [`LlmExtraction`].
fn parse_completion_body(body: &str) -> Result<LlmExtraction, AiError> {
    let raw = completion_content(body)?.0;
    parse_llm_json(&raw)
}

/// Read the assistant message out of a `chat/completions` JSON body and
/// parse it into a [`VisionGateResult`].
fn parse_vision_completion_body(body: &str) -> Result<VisionGateResult, AiError> {
    let raw = completion_content(body)?.0;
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

pub(crate) fn extract_json_object(raw: &str) -> Option<&str> {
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
    let client = match reqwest::Client::builder()
        .timeout(HEALTH_TIMEOUT)
        .default_headers(llm_auth_headers(config))
        .build()
    {
        Ok(client) => client,
        Err(err) => {
            return (
                false,
                redact_secret(
                    &format!("cannot build HTTP client: {err}"),
                    &config.llm_api_key,
                ),
            );
        }
    };
    match client.get(&url).send().await {
        Ok(response) if response.status().is_success() => {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            (
                true,
                redact_secret(
                    &format_llm_health_detail(&url, status, &config.llm_model, &body),
                    &config.llm_api_key,
                ),
            )
        }
        Ok(response) => (
            false,
            redact_secret(
                &format!("{url} returned HTTP {}", response.status()),
                &config.llm_api_key,
            ),
        ),
        Err(err) => (
            false,
            redact_secret(&format!("{url} unreachable: {err}"), &config.llm_api_key),
        ),
    }
}

#[cfg(test)]
#[path = "llm_tests.rs"]
mod tests;
