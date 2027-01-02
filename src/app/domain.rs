//! Pure application domain models for the Essential Space core (Phase 4C).
//!
//! std + `crate::services` only — no UI toolkit, no database, and no
//! integration imports. All types are owned, `Clone`, `Debug`, `PartialEq`
//! and `Eq` so UI messages and unit tests stay simple.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::services::{
    AiConfig, AiHealthStatus, AiRuntimeMode, CapturePipelineOutput, CaptureRecord, ClipboardRecord,
    CollectionRecord, ComputeTarget, EventRecord, ExtractedLinkRecord, ExtractedTaskSpec, GgufKind,
    LanFirewallKind, LanFirewallProbe, ManagedAiConfig, ManagedAiSnapshot, ModelPreset,
    RecoveryRestoreProbe, SearchHitIds, ServiceCaptureKind, ServiceTaskStatus, StoreOpenMode,
    SyncInfo, TaskRecord, VaultConflict, WorkspaceData,
};

use super::{SidebarMode, ThemeMode};

pub use crate::services::WorkspaceCapabilities;

/// Top-level navigation destination of the Essential Space shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceView {
    /// Personalized overview: events, tasks, and recent captures.
    ForYou,
    /// Capture library with a detail inspector.
    Library,
    /// Manual and smart collections.
    Collections,
    /// Search across captures and tasks.
    Search,
    /// Application settings (appearance, Local AI, hotkeys, storage, peer
    /// sync, and about).
    Settings,
    /// Trash: captures soft-deleted for 30 days before auto-purge (Slice 2).
    Trash,
}

/// Navigation destination of the Essential Space shell sidebar.
///
/// Alias of [`WorkspaceView`] so navigation-facing code (and Slice 3's
/// sidebar) can speak in `NavDestination` terms without a second enum.
pub type NavDestination = WorkspaceView;

/// Sub-menu destination inside the Settings view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    /// Theme, nested Extra Dark (OLED), and motion preferences.
    #[default]
    Appearance,
    /// Hardware probe, curated local model presets, and compute offload.
    LocalModels,
    /// Desktop Essential Key and workspace shortcut reference.
    Hotkeys,
    /// Default tape type override and live saved voice profiles (ADR-0011).
    Tape,
    /// Local SQLite + FTS5 storage location and workspace reset/clear controls.
    Storage,
    /// Device-to-device peer sync: ESSA1 pairing code, fingerprint, and the
    /// paired-devices list. Completely separate from cloud sync.
    PeerSync,
    /// Independent GPL-3.0 local-first info and dev load-state previews.
    About,
}

/// Snapshot of a navigable location for mouse Back / Forward history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavEntry {
    /// Top-level workspace view.
    pub view: WorkspaceView,
    /// Active Settings sub-menu tab (`None` = root index).
    pub settings_tab: Option<SettingsTab>,
    /// Selected collection id in Collections view, if any.
    pub selected_collection: Option<String>,
    /// Selected capture id in the detail inspector, if any.
    pub selected_capture: Option<String>,
}

/// Independent collapsible sections inside Settings → Sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerSyncSection {
    /// QR code and ESSA2 pairing input card.
    PairDevice,
    /// Device identity and Linux LAN firewall details card.
    Details,
}

impl SettingsTab {
    /// Ordered list of all Settings sub-menu tabs.
    pub const ALL: [Self; 7] = [
        Self::Appearance,
        Self::LocalModels,
        Self::Hotkeys,
        Self::Tape,
        Self::Storage,
        Self::PeerSync,
        Self::About,
    ];

    /// Human-readable label shown in the Settings sub-menu rail.
    pub fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::LocalModels => "Local Models",
            Self::Hotkeys => "Capture",
            Self::Tape => "Tape",
            Self::Storage => "Storage",
            Self::PeerSync => "Sync",
            Self::About => "About",
        }
    }
}

/// User-selectable `Default tape type` setting from `Settings > Tape`
/// (ADR-0011). `Auto` invokes `TAPE_CLASSIFY_PROMPT`; fixed kinds skip
/// classification and route straight into that kind's Map/Reduce prompts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TapeKindPreference {
    #[default]
    Auto,
    Meeting,
    Lecture,
    Interview,
    General,
}

impl TapeKindPreference {
    /// Ordered picker options.
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Meeting,
        Self::Lecture,
        Self::Interview,
        Self::General,
    ];

    /// Stable SQLite settings key value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Meeting => "meeting",
            Self::Lecture => "lecture",
            Self::Interview => "interview",
            Self::General => "general",
        }
    }

    /// Display label for pills and summary rows.
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Meeting => "Meeting",
            Self::Lecture => "Lecture",
            Self::Interview => "Interview",
            Self::General => "General",
        }
    }

    /// Parses a persisted string, falling back to [`Self::Auto`].
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "meeting" => Self::Meeting,
            "lecture" => Self::Lecture,
            "interview" => Self::Interview,
            "general" => Self::General,
            _ => Self::Auto,
        }
    }
}

/// App-layer summary of one active saved voice profile (`Settings > Tape`).
/// Raw voiceprint embedding bytes never leave the persistence layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeakerProfileSummary {
    pub id: String,
    pub display_name: String,
    pub is_self: bool,
    pub sample_count: u32,
    pub updated_at: String,
}

/// Bundled icon pack style selectable in Appearance settings.
///
/// Mirrors Mobile's `EssenciaIconPack` (`Classic` vector strokes vs
/// `DotMatrix` 11×11 dot-matrix glyphs). Persisted as `"classic"` /
/// `"dot_matrix"` in the existing SQLite `settings` KV table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IconPack {
    #[default]
    Classic,
    DotMatrix,
}

impl IconPack {
    /// Persisted settings key value (`"classic"` / `"dot_matrix"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::DotMatrix => "dot_matrix",
        }
    }

    /// Parse a persisted settings value (unknown values fall back to
    /// [`IconPack::Classic`]).
    pub fn parse(raw: &str) -> Self {
        match raw {
            "dot_matrix" => Self::DotMatrix,
            _ => Self::Classic,
        }
    }

    /// Human-readable UI label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classic",
            Self::DotMatrix => "Dot Matrix",
        }
    }
}

/// The kind of a capture in the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureKind {
    /// Text note.
    Note,
    /// Voice memo with a transcript placeholder.
    Voice,
    /// Screenshot with a caption placeholder.
    Screenshot,
    /// Saved web page with extracted links.
    Web,
}

impl CaptureKind {
    /// Lowercase label used in filters and search.
    pub fn label(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Voice => "voice",
            Self::Screenshot => "screenshot",
            Self::Web => "web",
        }
    }
}

impl From<ServiceCaptureKind> for CaptureKind {
    fn from(kind: ServiceCaptureKind) -> Self {
        match kind {
            ServiceCaptureKind::Note => Self::Note,
            ServiceCaptureKind::Voice => Self::Voice,
            ServiceCaptureKind::Screenshot => Self::Screenshot,
            ServiceCaptureKind::Web => Self::Web,
        }
    }
}

/// A link extracted from a captured page or note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedLink {
    /// Generic sample URL such as `https://example.com/...`.
    pub url: String,
    /// Link title.
    pub title: String,
    /// Host domain.
    pub domain: String,
}

impl From<ExtractedLinkRecord> for ExtractedLink {
    fn from(record: ExtractedLinkRecord) -> Self {
        ExtractedLink {
            url: record.url,
            title: record.title,
            domain: record.domain,
        }
    }
}

/// A capture in the Essential Space library (synthetic sample data).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    /// Stable identifier.
    pub id: String,
    /// Capture kind.
    pub kind: CaptureKind,
    /// Display title.
    pub title: String,
    /// Short summary line.
    pub summary: String,
    /// Full body text (may be empty).
    pub body: String,
    /// Duration label for voice captures.
    pub audio_duration: Option<String>,
    /// Caption for screenshot captures.
    pub image_caption: Option<String>,
    /// Key of a synthetic sample image asset, if any.
    pub image_asset: Option<String>,
    /// Disk path of recorded audio media, if a recording exists.
    pub audio_path: Option<String>,
    /// ASR/vision transcript text, if a pipeline produced one.
    pub transcript: Option<String>,
    /// AI pipeline status label; `idle` until a later milestone fills it.
    pub ai_status: String,
    /// `true` when an AI pass discarded its image input.
    pub ai_discarded_image: bool,
    /// Normalized topical tags from the AI pipeline (lowercased, deduped).
    pub tags: Vec<String>,
    /// Links extracted from the capture.
    pub links: Vec<ExtractedLink>,
    /// Assigned collection identifiers.
    pub collection_ids: Vec<String>,
    /// Related capture identifiers.
    pub related_ids: Vec<String>,
    /// Human-readable creation time.
    pub created_label: String,
    /// Structured creation timestamp (`YYYY-MM-DDTHH:MM:SS`, floating local).
    pub created_at: Option<String>,
    /// Trash stamp (`YYYY-MM-DDTHH:MM:SS`, floating local): `Some` while the
    /// capture sits in Trash, hidden from active lists, search, and linked
    /// task visibility until restored or purged (Slice 2).
    pub deleted_at: Option<String>,
}

impl From<CaptureRecord> for Capture {
    fn from(record: CaptureRecord) -> Self {
        Capture {
            id: record.id,
            kind: CaptureKind::from(record.kind),
            title: record.title,
            summary: record.summary,
            body: record.body,
            audio_duration: record.audio_duration,
            image_caption: record.image_caption,
            image_asset: record.image_asset,
            audio_path: record.audio_path,
            transcript: record.transcript,
            ai_status: record.ai_status,
            ai_discarded_image: record.ai_discarded_image,
            tags: record.tags,
            links: record.links.into_iter().map(ExtractedLink::from).collect(),
            collection_ids: record.collection_ids,
            related_ids: record.related_ids,
            created_label: record.created_label,
            created_at: record.created_at,
            deleted_at: record.deleted_at,
        }
    }
}

/// Task status within the app domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    /// Ahead of the due time.
    Upcoming,
    /// Past the due time.
    Overdue,
    /// Finished.
    Completed,
}

impl From<ServiceTaskStatus> for TaskStatus {
    fn from(status: ServiceTaskStatus) -> Self {
        match status {
            ServiceTaskStatus::Upcoming => Self::Upcoming,
            ServiceTaskStatus::Overdue => Self::Overdue,
            ServiceTaskStatus::Completed => Self::Completed,
        }
    }
}

/// A task tied (optionally) to a capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceTask {
    /// Stable identifier.
    pub id: String,
    /// Task title.
    pub title: String,
    /// Due label such as `"Tomorrow 10:00"` or `"Done"`.
    pub due_label: String,
    /// Status.
    pub status: TaskStatus,
    /// Capture identifier tied to this task, if any.
    pub capture_id: Option<String>,
    /// Optional priority label (`HIGH`, `MEDIUM`, `LOW`).
    pub priority: Option<String>,
    /// Last remote `updatedAt` (RFC3339) copied verbatim for `expectedUpdatedAt`.
    pub updated_at: Option<String>,
    /// Structured due timestamp (`YYYY-MM-DDTHH:MM:SS`, floating local) — the
    /// source of truth for dynamic Overdue recomputation and label refresh.
    pub due_at: Option<String>,
}

impl From<TaskRecord> for SpaceTask {
    fn from(record: TaskRecord) -> Self {
        SpaceTask {
            id: record.id,
            title: record.title,
            due_label: record.due_label,
            status: TaskStatus::from(record.status),
            capture_id: record.capture_id,
            priority: record.priority,
            updated_at: record.updated_at,
            due_at: record.due_at,
        }
    }
}

/// A calendar-style event shown on the For-you view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceEvent {
    /// Stable identifier.
    pub id: String,
    /// Event title.
    pub title: String,
    /// Time label such as `"Today 13:00"`.
    pub time_label: String,
    /// Generic location label.
    pub location: String,
}

impl From<EventRecord> for SpaceEvent {
    fn from(record: EventRecord) -> Self {
        SpaceEvent {
            id: record.id,
            title: record.title,
            time_label: record.time_label,
            location: record.location,
        }
    }
}

/// A manual or smart collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    /// Stable identifier.
    pub id: String,
    /// Collection name.
    pub name: String,
    /// `true` for rule-driven smart collections.
    pub smart: bool,
    /// Rule label for smart collections.
    pub rule: Option<String>,
    /// Assigned capture identifiers.
    pub capture_ids: Vec<String>,
}

impl From<CollectionRecord> for Collection {
    fn from(record: CollectionRecord) -> Self {
        Collection {
            id: record.id,
            name: record.name,
            smart: record.smart,
            rule: record.rule,
            capture_ids: record.capture_ids,
        }
    }
}

/// Kind of preview carried by the floating clipboard suggestion banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClipboardPreviewKind {
    /// Plain text snippet.
    #[default]
    Text,
    /// Copied image detected on the OS clipboard.
    Image,
}

/// App-domain mirror of the service-layer clipboard probe payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardProbeData {
    /// Plain clipboard text (already trimmed and capped).
    Text(String),
    /// Copied image detected on the clipboard with a dedup fingerprint and
    /// optional pixel dimensions `(width, height)`.
    Image {
        /// Stable content fingerprint used for banner deduplication.
        fingerprint: String,
        /// Image pixel dimensions `(width, height)` when available.
        dimensions: Option<(u32, u32)>,
    },
}

/// Preview of the current clipboard content (text snippet or image label).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardPreview {
    /// Clipboard preview text (snippet text or `"Copied image · W×H"`).
    pub text: String,
    /// Source label such as `"Clipboard · sample"`.
    pub source_label: String,
    /// Whether this preview represents copied text or a copied image.
    pub kind: ClipboardPreviewKind,
    /// Content fingerprint used to deduplicate image clipboard previews.
    pub fingerprint: Option<String>,
}

impl From<ClipboardRecord> for ClipboardPreview {
    fn from(record: ClipboardRecord) -> Self {
        ClipboardPreview {
            text: record.text,
            source_label: record.source_label,
            kind: ClipboardPreviewKind::Text,
            fingerprint: None,
        }
    }
}

/// Draft body for a quick capture (with optional task due label and the
/// media-capture state driven by the Essential key / media runtime).
///
/// `voice_rms` is an `f32`, so this struct is `PartialEq` only — the app
/// state that embeds it drops `Eq` accordingly.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QuickCaptureDraft {
    /// Draft title text.
    pub title: String,
    /// Draft body text.
    pub body: String,
    /// Optional due label — when non-empty, also creates a linked task.
    pub due_label: String,
    /// Path of the attached screenshot (screen capture or clipboard image).
    pub attached_image: Option<String>,
    /// `true` while a screen capture request is in flight.
    pub screen_capturing: bool,
    /// Voice capture lifecycle of the open draft.
    pub voice_mode: VoiceCaptureMode,
    /// Milliseconds elapsed on the active recording (telemetry).
    pub voice_elapsed_ms: u64,
    /// Live input RMS level `0.0..=1.0` of the active recording.
    pub voice_rms: f32,
}

/// Voice capture lifecycle of the Quick Capture draft.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VoiceCaptureMode {
    /// No recording active.
    #[default]
    Idle,
    /// Recording held via the Essential key hold gesture until release.
    HoldRecording,
    /// Tap-to-toggle long recording.
    LongRecording,
}

/// Clipboard media attached to the Quick Capture draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardAttach {
    /// Path of the clipboard image PNG in the media directory.
    Image(String),
    /// Plain clipboard text (appended to the draft body).
    Text(String),
}

/// A finished voice recording kept after Quick Capture released/stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedVoiceClip {
    /// Path of the WAV file inside the media directory.
    pub path: String,
    /// Recording length in milliseconds.
    pub duration_ms: u64,
}

/// Opened image lightbox modal (Slice 2B): the centered dark-scrim viewer
/// raised when a Detail Inspector screenshot preview is clicked.
/// Presentation-only — never mutates workspace data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageLightboxState {
    /// Image asset path (or embedded sample key) being viewed full-size.
    pub path: String,
    /// Capture title shown in the lightbox header bar.
    pub title: String,
    /// Optional image caption shown in the footer bar above the filename.
    pub caption: Option<String>,
}

/// What a right-click context menu targets (Slice 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextMenuTarget {
    /// A capture (active or trashed) by identifier.
    Capture(String),
    /// A collection by identifier.
    Collection(String),
}

/// Open right-click context menu: the target, the viewport `(x, y)` anchor
/// of the opening cursor, and whether the Share submenu is expanded.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextMenuState {
    /// Menu target (capture or collection).
    pub target: ContextMenuTarget,
    /// Viewport anchor of the cursor at open time.
    pub anchor: (f32, f32),
    /// `true` while the Share submenu (Copy as Plain Text / Markdown) is
    /// expanded.
    pub share_expanded: bool,
}

/// App-domain Local AI endpoint configuration (mirrors the service
/// [`AiConfig`] without exposing service/integration types to Layer 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiConfigData {
    /// OpenAI-compatible base URL for the local vision+text LLM.
    pub llm_base_url: String,
    /// Model name sent to the local LLM.
    pub llm_model: String,
    /// Optional OpenAI-compatible API key sent as `Authorization: Bearer
    /// <key>` on LLM requests; blank means no auth header. Session-scoped
    /// only: never persisted to settings, logs, or workspace backups.
    pub llm_api_key: String,
    /// OpenAI-compatible base URL for the local Whisper ASR server.
    pub whisper_base_url: String,
    /// Model name sent to the Whisper server.
    pub whisper_model: String,
    /// Optional `whisper-cli` binary used when the ASR server is off.
    pub whisper_cli_path: Option<String>,
}

impl Default for AiConfigData {
    fn default() -> Self {
        AiConfig::default().into()
    }
}

impl From<&AiConfigData> for AiConfig {
    fn from(config: &AiConfigData) -> Self {
        AiConfig {
            llm_base_url: config.llm_base_url.clone(),
            llm_model: config.llm_model.clone(),
            llm_api_key: config.llm_api_key.clone(),
            whisper_base_url: config.whisper_base_url.clone(),
            whisper_model: config.whisper_model.clone(),
            whisper_cli_path: config.whisper_cli_path.clone(),
            enable_thinking: false,
        }
    }
}

impl From<AiConfig> for AiConfigData {
    fn from(config: AiConfig) -> Self {
        AiConfigData {
            llm_base_url: config.llm_base_url,
            llm_model: config.llm_model,
            llm_api_key: config.llm_api_key,
            whisper_base_url: config.whisper_base_url,
            whisper_model: config.whisper_model,
            whisper_cli_path: config.whisper_cli_path,
        }
    }
}

/// App-domain mirror of the service-layer [`ManagedAiConfig`] (Milestone
/// C2): runtime mode, curated preset, compute target, keep-warm flag, and
/// optional custom engine paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedAiConfigData {
    /// Managed vs externally-hosted engines.
    pub mode: AiRuntimeMode,
    /// Curated preset the engines load.
    pub preset: ModelPreset,
    /// Where inference should run.
    pub compute_target: ComputeTarget,
    /// Keep engines warm after use instead of auto-unloading them.
    pub keep_warm: bool,
    /// Enable low-effort reasoning for non-Lite presets (default `false`).
    pub reasoning: bool,
    /// Explicit `llama-server` path overriding discovery.
    pub custom_llama_bin: Option<String>,
    /// Explicit `whisper-server`/`whisper-cli` path overriding discovery.
    pub custom_whisper_bin: Option<String>,
    /// `ModelPreset::Custom`: path to the user-supplied LLM `.gguf` model.
    pub custom_llm_model: Option<String>,
    /// `ModelPreset::Custom`: optional vision projector `.gguf`
    /// (`--mmproj`); blank means the model runs text-only.
    pub custom_mmproj_model: Option<String>,
    /// `ModelPreset::Custom`: optional whisper.cpp GGML `.bin` STT
    /// model; blank means the Custom preset runs without speech-to-text.
    pub custom_whisper_model: Option<String>,
    /// Active speaker diarization model source (`BuiltIn` / `Custom`).
    pub custom_diarization_mode: crate::services::DiarizationModelMode,
    /// Optional custom speaker segmentation `.onnx` path.
    pub custom_diarization_seg_model: Option<String>,
    /// Optional custom speaker embedding `.onnx` path.
    pub custom_diarization_emb_model: Option<String>,
}

impl Default for ManagedAiConfigData {
    fn default() -> Self {
        ManagedAiConfig::default().into()
    }
}

impl From<&ManagedAiConfigData> for ManagedAiConfig {
    fn from(config: &ManagedAiConfigData) -> Self {
        ManagedAiConfig {
            mode: config.mode,
            preset: config.preset,
            compute_target: config.compute_target,
            keep_warm: config.keep_warm,
            reasoning: config.reasoning,
            custom_llama_bin: config.custom_llama_bin.clone(),
            custom_whisper_bin: config.custom_whisper_bin.clone(),
            custom_llm_model: config.custom_llm_model.clone(),
            custom_mmproj_model: config.custom_mmproj_model.clone(),
            custom_whisper_model: config.custom_whisper_model.clone(),
            custom_diarization_mode: config.custom_diarization_mode,
            custom_diarization_seg_model: config.custom_diarization_seg_model.clone(),
            custom_diarization_emb_model: config.custom_diarization_emb_model.clone(),
        }
    }
}

impl From<ManagedAiConfig> for ManagedAiConfigData {
    fn from(config: ManagedAiConfig) -> Self {
        ManagedAiConfigData {
            mode: config.mode,
            preset: config.preset,
            compute_target: config.compute_target,
            keep_warm: config.keep_warm,
            reasoning: config.reasoning,
            custom_llama_bin: config.custom_llama_bin,
            custom_whisper_bin: config.custom_whisper_bin,
            custom_llm_model: config.custom_llm_model,
            custom_mmproj_model: config.custom_mmproj_model,
            custom_whisper_model: config.custom_whisper_model,
            custom_diarization_mode: config.custom_diarization_mode,
            custom_diarization_seg_model: config.custom_diarization_seg_model,
            custom_diarization_emb_model: config.custom_diarization_emb_model,
        }
    }
}

/// One of the six AI path fields whose in-progress text is buffered as a
/// session-only draft while typing ([`crate::AppState::ai_path_drafts`]).
/// Drafts are never trimmed mid-edit — file paths may contain spaces — and
/// are trimmed, persisted, and re-probed only when explicitly applied
/// (Enter-submit or the Apply button).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AiCustomPathField {
    /// Custom preset LLM `.gguf` model path (`ManagedAiConfigData::custom_llm_model`).
    CustomLlmModel,
    /// Custom preset vision projector `.gguf` path
    /// (`ManagedAiConfigData::custom_mmproj_model`).
    CustomMmprojModel,
    /// Custom preset whisper.cpp GGML `.bin` STT path
    /// (`ManagedAiConfigData::custom_whisper_model`).
    CustomWhisperModel,
    /// Explicit `llama-server` binary override
    /// (`ManagedAiConfigData::custom_llama_bin`).
    CustomLlamaBin,
    /// Explicit `whisper-server`/`whisper-cli` binary override
    /// (`ManagedAiConfigData::custom_whisper_bin`).
    CustomWhisperBin,
    /// External-mode `whisper-cli` fallback path
    /// (`AiConfigData::whisper_cli_path`). Buffered like every other path
    /// field but persisted into the external `AiConfig`, not the managed one.
    ExternalWhisperCli,
    /// Custom speaker segmentation `.onnx` path
    /// (`ManagedAiConfigData::custom_diarization_seg_model`).
    CustomDiarizationSegModel,
    /// Custom speaker embedding `.onnx` path
    /// (`ManagedAiConfigData::custom_diarization_emb_model`).
    CustomDiarizationEmbModel,
}

/// App-domain mirror of the service-layer [`GgufKind`] probe outcome for a
/// Custom preset file (Layer 5 probes the header; Layer 1 only carries the
/// verdict into state so Settings can badge the LLM/mmproj fields).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GgufKindData {
    /// Text LLM GGUF (header carries `token_embd.weight`).
    Text,
    /// Vision projector GGUF (`--mmproj`).
    Vision,
    /// Truncated, non-GGUF, unsupported, or tensor-name silent.
    Unknown,
}

impl GgufKindData {
    /// Human badge label shared with the service-layer probe.
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Text GGUF",
            Self::Vision => "Vision GGUF",
            Self::Unknown => "Unknown GGUF",
        }
    }
}

impl From<GgufKind> for GgufKindData {
    fn from(kind: GgufKind) -> Self {
        match kind {
            GgufKind::Text => Self::Text,
            GgufKind::Vision => Self::Vision,
            GgufKind::Unknown => Self::Unknown,
        }
    }
}

/// Tone of the global floating toast (§0: red is a signal color only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastTone {
    /// Transient confirmation ("Backup exported…", "Copied…"): the shell
    /// expires it after [`INFO_TOAST_TTL_MS`]; Dismiss hides it sooner.
    Info,
    /// Positive completion confirmation (green signal border).
    Success,
    /// Caution / non-fatal alert (amber signal border).
    Warning,
    /// Failure the user must acknowledge: **pinned** until explicitly
    /// dismissed — never auto-expired, never cleared by Esc tiers.
    Error,
}

/// How long an info toast stays up before the shell expires it (mirrors
/// Mobile's ~3 s one-shot `notify`).
pub const INFO_TOAST_TTL_MS: u64 = 3_000;

/// The single global floating toast: one message, one slot, visible on
/// every tab. `id` is a per-show sequence (minted by the app core) so the
/// shell's deferred expiry reply can be matched to its toast — a stale
/// reply for a replaced toast is dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastState {
    /// Monotonic per-show id guarding the deferred expiry.
    pub id: u64,
    /// Full message text (copyable verbatim from the toast's Copy action).
    pub text: String,
    /// Info (auto-expires) vs error (pinned until dismissed).
    pub tone: ToastTone,
}

impl ToastState {
    /// `true` while this toast must never auto-expire: errors stay pinned
    /// until [`AppMessage::DismissToast`](super::AppMessage::DismissToast).
    pub fn is_pinned(&self) -> bool {
        matches!(self.tone, ToastTone::Error)
    }
}

/// App-domain wrapper of the service-layer [`ManagedAiSnapshot`]: live
/// hardware (RAM + free VRAM), binary discovery, preset install status,
/// and engine lifecycle states for the managed-AI settings screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedAiStatusData {
    /// The full status snapshot produced by `AiSupervisor::inspect_status`.
    pub snapshot: ManagedAiSnapshot,
}

impl From<ManagedAiSnapshot> for ManagedAiStatusData {
    fn from(snapshot: ManagedAiSnapshot) -> Self {
        ManagedAiStatusData { snapshot }
    }
}

/// App-domain Local AI health readout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiHealthData {
    /// `true` when the LLM `/models` endpoint answered.
    pub llm_ok: bool,
    /// Detail line for the LLM probe.
    pub llm_detail: String,
    /// `true` when the Whisper health endpoint answered.
    pub whisper_ok: bool,
    /// Detail line for the Whisper probe.
    pub whisper_detail: String,
}

impl From<AiHealthStatus> for AiHealthData {
    fn from(status: AiHealthStatus) -> Self {
        AiHealthData {
            llm_ok: status.llm_ok,
            llm_detail: status.llm_detail,
            whisper_ok: status.whisper_ok,
            whisper_detail: status.whisper_detail,
        }
    }
}

/// A task candidate extracted by the Local AI capture pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiExtractedTask {
    /// Task title.
    pub title: String,
    /// Relative due label, raw hint, or the no-due label.
    pub due_label: String,
    /// Structured floating-local due timestamp, when resolvable.
    pub due_at: Option<String>,
    /// Upcoming/overdue status evaluated at processing time.
    pub status: TaskStatus,
}

impl From<ExtractedTaskSpec> for AiExtractedTask {
    fn from(spec: ExtractedTaskSpec) -> Self {
        AiExtractedTask {
            title: spec.title,
            due_label: spec.due_label,
            due_at: spec.due_at,
            status: TaskStatus::from(spec.status),
        }
    }
}

/// One speaker-attributed segment carried from the AI pipeline into `StoreSaveAiResult`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapeSegmentData {
    pub seq: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    pub cluster_id: u32,
    pub speaker_profile_id: Option<String>,
    pub speaker_label: String,
    pub text: String,
}

/// Outcome of one "Enroll from voice notes" consensus pass (ADR-0011 Slice
/// 3): the encoded L2-normalized centroid ready for the self-profile save
/// plus honest enrolled / skipped counts for the status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfVoiceEnrollOutcome {
    /// L2-normalized 256-dim centroid (LE f32, 1024 bytes).
    pub embedding_bytes: Vec<u8>,
    /// Samples the consensus kept.
    pub inliers: u32,
    /// Samples the consensus considered.
    pub total: u32,
    /// Samples dropped as outliers or unreadable.
    pub skipped: u32,
}

/// Payload of one extracted tape-cluster voiceprint awaiting its profile
/// save ("Remember this voice", ADR-0011 Slice 3/3.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapeVoiceSample {
    /// Capture carrying the cluster.
    pub capture_id: String,
    /// Cluster the voiceprint belongs to.
    pub cluster_id: u32,
    /// Cluster label used as the profile display name.
    pub label: String,
    /// Linked profile id to update via running average (`None` creates a new one).
    pub existing_profile_id: Option<String>,
    /// L2-normalized 256-dim voiceprint (LE f32, 1024 bytes).
    pub embedding_bytes: Vec<u8>,
}

/// Payload of one landed tape speaker write (rename / merge / link).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapeSpeakerUpdatedData {
    /// Capture the write belongs to.
    pub capture_id: String,
    /// Re-materialized attributed transcript.
    pub transcript: String,
    /// Updated attributed segments.
    pub segments: Vec<TapeSegmentData>,
}

/// Live state of the "Capture 10 seconds" sample recorder panel
/// (`Settings > Tape`, ADR-0011 Slice 3). `None` in [`super::AppState`]
/// means the panel is closed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VoiceSampleState {
    /// `true` while the mic records.
    pub recording: bool,
    /// `true` while the voiceprint extraction runs.
    pub busy: bool,
    /// Started at least once (drives Start vs Record again).
    pub started: bool,
    /// Honest status line after a finished pass.
    pub status: Option<String>,
    /// Honest error line (too short, mic failure, extraction failure).
    pub error: Option<String>,
}

/// App-domain payload of a fully processed capture (mapped from the
/// service-layer [`CapturePipelineOutput`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiProcessedCapture {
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
    pub extracted_tasks: Vec<AiExtractedTask>,
    /// Normalized topical tags produced by the pipeline.
    pub tags: Vec<String>,
    /// Optional speaker-attributed Tape segments from diarization.
    pub tape_segments: Vec<TapeSegmentData>,
}

impl From<CapturePipelineOutput> for AiProcessedCapture {
    fn from(output: CapturePipelineOutput) -> Self {
        AiProcessedCapture {
            capture_id: output.capture_id,
            title: output.title,
            summary: output.summary,
            body: output.body,
            transcript: output.transcript,
            image_asset: output.image_asset,
            ai_status: output.ai_status,
            ai_discarded_image: output.ai_discarded_image,
            extracted_tasks: output
                .extracted_tasks
                .into_iter()
                .map(AiExtractedTask::from)
                .collect(),
            tags: output.tags,
            tape_segments: output
                .tape_segments
                .into_iter()
                .map(|s| TapeSegmentData {
                    seq: s.seq,
                    start_ms: s.start_ms,
                    end_ms: s.end_ms,
                    cluster_id: s.cluster_id,
                    speaker_profile_id: s.speaker_profile_id,
                    speaker_label: s.speaker_label,
                    text: s.text,
                })
                .collect(),
        }
    }
}

/// Honest local sync status held in app state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncStatus {
    /// `true` while a live remote workspace source is connected (never in
    /// the local-first build).
    pub connected: bool,
    /// Mode label such as `"LOCAL · OFFLINE"`.
    pub mode_label: &'static str,
    /// Honest explanation note.
    pub note: &'static str,
    /// Capability flags of the active workspace source.
    pub capabilities: WorkspaceCapabilities,
}

impl From<SyncInfo> for SyncStatus {
    fn from(info: SyncInfo) -> Self {
        SyncStatus {
            connected: info.connected,
            mode_label: info.mode_label,
            note: info.note,
            capabilities: info.capabilities,
        }
    }
}

/// One paired peer as the app layer sees it (public material only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedDeviceSummary {
    /// Peer device id (16-hex).
    pub device_id: String,
    /// Human label carried by the peer's pairing payload.
    pub label: String,
    /// Iroh-style node id, when the peer announced one.
    pub node_id: Option<String>,
    /// Self-hosted mailbox URL, when configured.
    pub server_url: Option<String>,
}

/// App-domain mirror of the service-layer LAN firewall kind: which host
/// firewall (if any) the non-privileged probe detected on Linux.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LanFirewallKindData {
    /// No supported firewall detected.
    #[default]
    Unknown,
    /// UFW.
    Ufw,
    /// firewalld.
    Firewalld,
}

impl LanFirewallKindData {
    /// Human label shown in Settings → Peer Sync.
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Not detected",
            Self::Ufw => "UFW",
            Self::Firewalld => "firewalld",
        }
    }

    /// `true` when a supported firewall was detected.
    pub fn is_supported(self) -> bool {
        !matches!(self, Self::Unknown)
    }
}

impl From<LanFirewallKind> for LanFirewallKindData {
    fn from(kind: LanFirewallKind) -> Self {
        match kind {
            LanFirewallKind::Ufw => Self::Ufw,
            LanFirewallKind::Firewalld => Self::Firewalld,
            LanFirewallKind::Unknown => Self::Unknown,
        }
    }
}

impl From<LanFirewallKindData> for LanFirewallKind {
    fn from(kind: LanFirewallKindData) -> Self {
        match kind {
            LanFirewallKindData::Ufw => Self::Ufw,
            LanFirewallKindData::Firewalld => Self::Firewalld,
            LanFirewallKindData::Unknown => Self::Unknown,
        }
    }
}

/// App-domain LAN firewall probe snapshot (Settings → Peer Sync helper):
/// detected firewall, LAN subnet, and the exact `pkexec` command preview
/// shown to the user (and copied by the Copy command fallback).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanFirewallInfoData {
    /// Detected firewall kind.
    pub kind: LanFirewallKindData,
    /// Detected LAN subnet network CIDR, when found.
    pub lan_cidr: Option<String>,
    /// Exact command preview, when kind + subnet are known.
    pub command_preview: Option<String>,
    /// `true` when `pkexec` is available on PATH.
    pub pkexec_available: bool,
    /// Honest one-line probe explanation.
    pub detail: String,
}

impl LanFirewallInfoData {
    /// `true` when the opt-in Apply action can run.
    pub fn can_apply(&self) -> bool {
        self.kind.is_supported() && self.lan_cidr.is_some() && self.command_preview.is_some()
    }
}

impl From<LanFirewallProbe> for LanFirewallInfoData {
    fn from(probe: LanFirewallProbe) -> Self {
        Self {
            kind: probe.kind.into(),
            lan_cidr: probe.lan_cidr,
            command_preview: probe.command_preview,
            pkexec_available: probe.pkexec_available,
            detail: probe.detail,
        }
    }
}

/// Peer-sync identity snapshot loaded from the store (Phase B4a / D11).
/// `pairing_code` embeds vault material (`ESSA1:...`), so `Debug` is
/// redacted — it must never reach logs or panic messages.
#[derive(Clone, PartialEq, Eq)]
pub struct PeerSyncInfoData {
    /// This device's 16-hex id.
    pub device_id: String,
    /// Human-comparable fingerprint (`abcd-ef01`, 8 hex chars + dash).
    pub fingerprint: String,
    /// Copyable `ESSA1:...` pairing code for this device.
    pub pairing_code: String,
    /// Currently paired devices.
    pub paired_devices: Vec<PairedDeviceSummary>,
    /// Sealed sync events recorded locally.
    pub sealed_event_count: i64,
    /// This device's stable iroh `EndpointId` (`node_id`), when minted.
    pub node_id: Option<String>,
    /// QR rendering of `pairing_code` as SVG bytes for display.
    pub pairing_qr_svg: Vec<u8>,
    /// Non-privileged Linux LAN firewall probe for the helper panel.
    pub lan_firewall: LanFirewallInfoData,
    /// Sync image/screenshot blobs (`image_asset` hashes); default `true`.
    pub sync_images: bool,
    /// Sync voice-memo audio blobs (`audio_asset` hashes); default `true`.
    pub sync_audio: bool,
    /// Opt-in iroh relay for VPN / 5G sync (`SyncPrefs.allow_relay`);
    /// default `false` (LAN-only).
    pub allow_relay: bool,
}

impl std::fmt::Debug for PeerSyncInfoData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PeerSyncInfoData")
            .field("device_id", &self.device_id)
            .field("fingerprint", &self.fingerprint)
            .field("pairing_code", &"[redacted]")
            .field("paired_devices", &self.paired_devices)
            .field("sealed_event_count", &self.sealed_event_count)
            .field("node_id", &self.node_id)
            .field(
                "pairing_qr_svg",
                &format!("[{} bytes]", self.pairing_qr_svg.len()),
            )
            .field("lan_firewall", &self.lan_firewall)
            .field("sync_images", &self.sync_images)
            .field("sync_audio", &self.sync_audio)
            .field("allow_relay", &self.allow_relay)
            .finish()
    }
}

/// Honest record of the most recent peer-sync session (Sync now or a
/// LAN-listener session): counters plus a human summary and timestamp.
/// Pure data — the runtime formats `at`/`summary` strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerSyncLastSync {
    /// Human-readable one-line summary of the session.
    pub summary: String,
    /// Inbound events merged locally.
    pub applied: usize,
    /// Outbound events sent to peers.
    pub sent: usize,
    /// Blobs sent and ACKed by peers.
    pub blobs_sent: usize,
    /// Blobs received and verified locally.
    pub blobs_received: usize,
    /// Wall-clock label when the session finished.
    pub at: String,
}

/// Aggregate outcome of one Sync now run (all paired peers) or one
/// LAN-listener session, mapped from the transport's `SessionStats`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerSyncSyncOutcome {
    /// Inbound events merged locally across sessions.
    pub applied: usize,
    /// Inbound events older than local rows.
    pub stale: usize,
    /// Inbound events that failed to open/validate.
    pub failed: usize,
    /// Outbound events sent across sessions.
    pub events_sent: usize,
    /// Outbound batch frames sent.
    pub batches_sent: usize,
    /// Blobs sent and ACKed by peers.
    pub blobs_sent: usize,
    /// Blobs received and verified.
    pub blobs_received: usize,
    /// Blobs that failed verification or never arrived.
    pub blob_failed: usize,
    /// Peers contacted successfully.
    pub peers_contacted: usize,
    /// Peers whose session failed (errors are collected, not fatal).
    pub peers_failed: usize,
    /// Human-readable one-line summary.
    pub summary: String,
    /// Wall-clock label when the run finished.
    pub at: String,
    /// `true` when inbound events/blobs landed and the workspace should
    /// reload before the panel refreshes.
    pub workspace_changed: bool,
}

/// Paste-to-pair reply payload: the paired device plus whether pairing
/// adopted the peer's vault (ADR-0007 §4 pristine-device adoption).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerSyncPairOutcome {
    /// The newly paired device.
    pub device: PairedDeviceSummary,
    /// `true` when this device adopted the peer's vault key in place.
    pub vault_adopted: bool,
}

/// App-domain mirror of the service-layer vault conflict (ADR-0090):
/// the pasted code carries a different vault while this device holds
/// local user data. Public peer identity only — never vault material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultConflictData {
    /// Human label carried by the peer's pairing payload.
    pub label: String,
    /// Peer device id (16-hex).
    pub device_id: String,
    /// Human-comparable fingerprint (`abcd-ef01`) of the peer's code.
    pub fingerprint: String,
}

impl From<VaultConflict> for VaultConflictData {
    fn from(conflict: VaultConflict) -> Self {
        Self {
            label: conflict.label,
            device_id: conflict.device_id,
            fingerprint: conflict.fingerprint,
        }
    }
}

/// ADR-0110 (mobile) recovery reply payload: how an ESSAKEY1 restore
/// resolved. Public export metadata only — never vault material, and the
/// passphrase never appears in any message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerSyncRestoreOutcomeData {
    /// A pristine workspace adopted the restored key directly.
    Adopted {
        /// Exporting device id (16-hex) from the recovery file.
        source_device: String,
        /// RFC 3339 UTC export timestamp from the recovery file.
        created_at: String,
    },
    /// This device holds local user data — the ADR-0090-style choice
    /// (merge re-seal vs erase & adopt) is raised; nothing changed yet
    /// (ADR-0110 invariant 5).
    NeedsChoice {
        /// Exporting device id (16-hex) from the recovery file.
        source_device: String,
        /// RFC 3339 UTC export timestamp from the recovery file.
        created_at: String,
        /// Sealed events a merge would re-seal under the restored key.
        sealed_events: i64,
    },
    /// Merge choice: the local log was re-sealed under the restored key.
    Merged {
        /// Number of sealed events re-sealed.
        resealed: usize,
    },
    /// Erase choice: the local workspace was wiped and the restored key adopted.
    Erased,
}

impl From<RecoveryRestoreProbe> for PeerSyncRestoreOutcomeData {
    fn from(probe: RecoveryRestoreProbe) -> Self {
        match probe {
            RecoveryRestoreProbe::Adopted {
                source_device,
                created_at,
            } => Self::Adopted {
                source_device,
                created_at,
            },
            RecoveryRestoreProbe::NeedsChoice {
                source_device,
                created_at,
                sealed_events,
            } => Self::NeedsChoice {
                source_device,
                created_at,
                sealed_events,
            },
        }
    }
}

/// Backup export reply payload (ADR-0075/0096): exported folder plus
/// honest media-sidecar counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupExportOutcome {
    /// Exported backup folder path.
    pub folder: String,
    /// Distinct referenced media hashes in the workspace.
    pub media_referenced: usize,
    /// Blobs verified and copied into `media/<hash>`.
    pub media_exported: usize,
    /// Referenced blobs skipped (missing/tampered, or media off).
    pub media_skipped: usize,
}

/// Backup import-merge reply payload (ADR-0075): records actually
/// applied plus media ingest counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackupImportOutcome {
    /// Active captures applied.
    pub captures: usize,
    /// Trashed captures applied.
    pub trashed_captures: usize,
    /// Tasks applied.
    pub tasks: usize,
    /// Collections applied.
    pub collections: usize,
    /// Calendar events applied.
    pub events: usize,
    /// Distinct media hashes referenced by the imported captures.
    pub media_referenced: usize,
    /// Blobs newly ingested into the blob store (verified).
    pub media_imported: usize,
    /// Referenced blobs skipped (missing/corrupt/already present).
    pub media_skipped: usize,
}

impl BackupImportOutcome {
    /// One-line honest summary for the Settings status copy.
    pub fn summary_line(&self) -> String {
        format!(
            "Imported {} captures, {} tasks, {} collections, {} events · media {}/{} files ({} skipped)",
            self.captures,
            self.tasks,
            self.collections,
            self.events,
            self.media_imported,
            self.media_referenced,
            self.media_skipped
        )
    }
}

/// Vault-conflict resolution reply payload (ADR-0090): the newly paired
/// device plus how the conflict was resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerSyncVaultResolveOutcome {
    /// The newly paired device.
    pub device: PairedDeviceSummary,
    /// `true` when resolution erased the local workspace (`false` =
    /// merged by re-sealing the log under the peer vault).
    pub erased: bool,
}

/// A vault-authenticated pair request awaiting the user's decision
/// (`essencia-pair/v1`). Set by the LAN listener only after the
/// transport vault-opens the sealed payload and verifies the claimed
/// node id — unauthenticated requests never reach this state. Shown
/// as a global banner on every tab until answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPairRequest {
    /// Requesting device's id (16-hex).
    pub device_id: String,
    /// Human label carried by the requesting device.
    pub label: String,
    /// Requesting endpoint's id string (verified against the QUIC
    /// remote endpoint by the transport).
    pub node_id: String,
}

/// Pure Layer-1 peer-sync state (Settings -> Peer Sync). Deliberately
/// separate from [`SyncStatus`]: neither ever drives this panel, and this
/// panel never claims a cloud connection. `Debug` redacts the pairing code
/// and paste draft, both of which can carry vault material.
#[derive(Clone, PartialEq, Eq)]
pub struct PeerSyncState {
    /// `true` once an info payload has loaded successfully.
    pub loaded: bool,
    /// `true` while an info load is in flight.
    pub loading: bool,
    /// This device's 16-hex id (empty until loaded).
    pub device_id: String,
    /// Human-comparable fingerprint (empty until loaded).
    pub fingerprint: String,
    /// Copyable `ESSA1:...` pairing code (empty until loaded).
    pub pairing_code: String,
    /// `true` after the user pressed Copy for the pairing code.
    pub pairing_code_copied: bool,
    /// Paired devices.
    pub paired_devices: Vec<PairedDeviceSummary>,
    /// Sealed sync events recorded locally.
    pub sealed_event_count: i64,
    /// Paste-to-pair input draft (`ESSA1:...` text).
    pub paste_draft: String,
    /// `true` while a paste-to-pair request is in flight.
    pub pairing_in_progress: bool,
    /// Device id whose unpair request is in flight, if any.
    pub unpairing_device_id: Option<String>,
    /// Device id armed for the inline unpair confirmation, if any.
    pub pending_unpair_device_id: Option<String>,
    /// Honest peer-sync status line (never claims a cloud connection).
    pub status: String,
    /// Recoverable peer-sync error banner, if any.
    pub error: Option<String>,
    /// This device's stable iroh `EndpointId` (empty until loaded).
    pub node_id: Option<String>,
    /// QR SVG bytes for `pairing_code` (empty until loaded).
    pub pairing_qr_svg: Vec<u8>,
    /// `true` while the foreground LAN listener is active.
    pub lan_listening: bool,
    /// `true` while a LAN listen toggle request is in flight.
    pub lan_listen_pending: bool,
    /// `true` while a Sync now run is in flight.
    pub syncing: bool,
    /// Most recent finished session, if any.
    pub last_sync: Option<PeerSyncLastSync>,
    /// Vault-adoption feedback after a pristine-device pair, if any.
    pub vault_notice: Option<String>,
    /// Linux LAN firewall probe (detected firewall + subnet + preview).
    pub lan_firewall: LanFirewallInfoData,
    /// `true` while a `pkexec` firewall apply is in flight.
    pub lan_firewall_applying: bool,
    /// `true` after the Copy command fallback copied the preview.
    pub lan_firewall_copied: bool,
    /// Honest firewall-helper feedback (success/info line), if any.
    pub lan_firewall_feedback: Option<String>,
    /// Vault-authenticated inbound pair request awaiting the user's
    /// Accept/Decline (global banner, any tab), if any.
    pub pending_pair_request: Option<PendingPairRequest>,
    /// Sync image/screenshot blobs with peers (`SyncPrefs.sync_images`).
    pub sync_images: bool,
    /// Sync voice-memo audio blobs with peers (`SyncPrefs.sync_audio`).
    pub sync_audio: bool,
    /// Opt-in iroh relay (VPN & 5G) with peers (`SyncPrefs.allow_relay`);
    /// default OFF (LAN-only).
    pub allow_relay: bool,
    /// `true` after the user toggles `Listen on LAN` OFF: auto-listen
    /// stays paused until the toggle is switched back on.
    pub lan_paused_by_user: bool,
    /// ADR-0090 vault conflict awaiting the user's choice (merge or
    /// two-step erase), if the last pairing attempt hit one.
    pub vault_conflict: Option<VaultConflictData>,
    /// `true` after the first Erase click armed the destructive
    /// confirm; the second click executes.
    pub vault_erase_armed: bool,
    /// `true` while a merge/erase resolution is in flight.
    pub vault_resolving: bool,
    /// `true` while the collapsible Pair device card is expanded.
    pub pair_section_expanded: bool,
    /// `true` while the collapsible Device & network details card is expanded.
    pub details_expanded: bool,
    /// ADR-0110 export: `.essencia-key` save location picked in the native
    /// save dialog (`None` = dialog not completed yet).
    pub recovery_export_path: Option<String>,
    /// ADR-0110 export/restore passphrase — redacted in `Debug`, never
    /// persisted, never logged, cleared after use (invariant 2).
    pub recovery_passphrase: String,
    /// Confirmation copy of `recovery_passphrase` (redacted in `Debug`).
    pub recovery_confirm: String,
    /// `true` while a recovery export seal + file write is in flight.
    pub recovery_export_in_progress: bool,
    /// ADR-0110 restore: `.essencia-key` picked in the native open dialog
    /// (`None` = dialog not completed yet).
    pub recovery_restore_path: Option<String>,
    /// `true` while a restore probe is in flight.
    pub recovery_restore_in_progress: bool,
    /// ADR-0090-style choice raised when restore finds local user data
    /// (invariant 5): merge re-seal vs erase & adopt, if raised.
    pub recovery_restore_choice: Option<PeerSyncRestoreChoice>,
    /// `true` after the first Erase & adopt click armed the destructive
    /// confirm; the second click executes.
    pub recovery_choice_armed: bool,
    /// `true` while a merge/erase recovery choice is in flight.
    pub recovery_choice_in_progress: bool,
    /// `true` after the first Rotate click armed the two-step rotation
    /// confirm (invariant 3 honest caveat); the second click executes.
    pub recovery_rotate_armed: bool,
    /// `true` while a vault rotation is in flight.
    pub recovery_rotate_in_progress: bool,
    /// Honest recovery feedback line (export/restore/rotate summary), if any.
    pub recovery_notice: Option<String>,
}

/// The pending ADR-0110 restore choice: what the recovery file carried and
/// how much local data a merge would re-seal. Public metadata only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerSyncRestoreChoice {
    /// Exporting device id (16-hex) from the recovery file.
    pub source_device: String,
    /// RFC 3339 UTC export timestamp from the recovery file.
    pub created_at: String,
    /// Sealed events a merge would re-seal under the restored key.
    pub sealed_events: i64,
}

impl Default for PeerSyncState {
    fn default() -> Self {
        Self {
            loaded: false,
            loading: false,
            device_id: String::new(),
            fingerprint: String::new(),
            pairing_code: String::new(),
            pairing_code_copied: false,
            paired_devices: Vec::new(),
            sealed_event_count: 0,
            paste_draft: String::new(),
            pairing_in_progress: false,
            unpairing_device_id: None,
            pending_unpair_device_id: None,
            status: "Peer sync not loaded yet".to_owned(),
            error: None,
            node_id: None,
            pairing_qr_svg: Vec::new(),
            lan_listening: false,
            lan_listen_pending: false,
            syncing: false,
            last_sync: None,
            vault_notice: None,
            lan_firewall: LanFirewallInfoData::default(),
            lan_firewall_applying: false,
            lan_firewall_copied: false,
            lan_firewall_feedback: None,
            pending_pair_request: None,
            sync_images: true,
            sync_audio: true,
            allow_relay: false,
            lan_paused_by_user: false,
            vault_conflict: None,
            vault_erase_armed: false,
            vault_resolving: false,
            pair_section_expanded: false,
            details_expanded: false,
            recovery_export_path: None,
            recovery_passphrase: String::new(),
            recovery_confirm: String::new(),
            recovery_export_in_progress: false,
            recovery_restore_path: None,
            recovery_restore_in_progress: false,
            recovery_restore_choice: None,
            recovery_choice_armed: false,
            recovery_choice_in_progress: false,
            recovery_rotate_armed: false,
            recovery_rotate_in_progress: false,
            recovery_notice: None,
        }
    }
}

impl std::fmt::Debug for PeerSyncState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PeerSyncState")
            .field("loaded", &self.loaded)
            .field("loading", &self.loading)
            .field("device_id", &self.device_id)
            .field("fingerprint", &self.fingerprint)
            .field("pairing_code", &"[redacted]")
            .field("pairing_code_copied", &self.pairing_code_copied)
            .field("paired_devices", &self.paired_devices)
            .field("sealed_event_count", &self.sealed_event_count)
            .field("paste_draft", &"[redacted]")
            .field("pairing_in_progress", &self.pairing_in_progress)
            .field("unpairing_device_id", &self.unpairing_device_id)
            .field("pending_unpair_device_id", &self.pending_unpair_device_id)
            .field("status", &self.status)
            .field("error", &self.error)
            .field("node_id", &self.node_id)
            .field(
                "pairing_qr_svg",
                &format!("[{} bytes]", self.pairing_qr_svg.len()),
            )
            .field("lan_listening", &self.lan_listening)
            .field("lan_listen_pending", &self.lan_listen_pending)
            .field("syncing", &self.syncing)
            .field("last_sync", &self.last_sync)
            .field("vault_notice", &self.vault_notice)
            .field("lan_firewall", &self.lan_firewall)
            .field("lan_firewall_applying", &self.lan_firewall_applying)
            .field("lan_firewall_copied", &self.lan_firewall_copied)
            .field("lan_firewall_feedback", &self.lan_firewall_feedback)
            .field("pending_pair_request", &self.pending_pair_request)
            .field("sync_images", &self.sync_images)
            .field("sync_audio", &self.sync_audio)
            .field("allow_relay", &self.allow_relay)
            .field("lan_paused_by_user", &self.lan_paused_by_user)
            .field("vault_conflict", &self.vault_conflict)
            .field("vault_erase_armed", &self.vault_erase_armed)
            .field("vault_resolving", &self.vault_resolving)
            .field("pair_section_expanded", &self.pair_section_expanded)
            .field("details_expanded", &self.details_expanded)
            .field("recovery_export_path", &self.recovery_export_path)
            .field("recovery_passphrase", &"[redacted]")
            .field("recovery_confirm", &"[redacted]")
            .field(
                "recovery_export_in_progress",
                &self.recovery_export_in_progress,
            )
            .field("recovery_restore_path", &self.recovery_restore_path)
            .field(
                "recovery_restore_in_progress",
                &self.recovery_restore_in_progress,
            )
            .field("recovery_restore_choice", &self.recovery_restore_choice)
            .field("recovery_choice_armed", &self.recovery_choice_armed)
            .field(
                "recovery_choice_in_progress",
                &self.recovery_choice_in_progress,
            )
            .field("recovery_rotate_armed", &self.recovery_rotate_armed)
            .field(
                "recovery_rotate_in_progress",
                &self.recovery_rotate_in_progress,
            )
            .field("recovery_notice", &self.recovery_notice)
            .finish()
    }
}

/// Honest peer-sync status line derived from loaded counts. Direct
/// iroh/LAN transport (Phase B4b) runs only on demand (Sync now or the
/// foreground LAN listener) — this line never claims a live connection.
pub fn peer_sync_status_line(paired_count: usize, sealed_event_count: i64) -> String {
    if paired_count == 0 {
        format!(
            "No paired devices · {sealed_event_count} sealed events queued locally · pair a device, then use Sync now"
        )
    } else {
        format!(
            "{paired_count} paired device(s) · {sealed_event_count} sealed events · Sync now dials paired devices directly"
        )
    }
}

/// How the local SQLite workspace store should be opened (Phase 5D).
///
/// Mirrors [`StoreOpenMode`] without exposing it: the UI layer only ever
/// sees this app-domain enum, never `crate::services` store types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreOpenTarget {
    /// Open the OS-native default database file.
    DefaultFile,
    /// Open (creating if missing) a specific database file.
    File(PathBuf),
    /// Open a shared in-memory database (tests).
    InMemory,
}

impl From<StoreOpenTarget> for StoreOpenMode {
    fn from(target: StoreOpenTarget) -> Self {
        match target {
            StoreOpenTarget::DefaultFile => StoreOpenMode::DefaultFile,
            StoreOpenTarget::File(path) => StoreOpenMode::File(path),
            StoreOpenTarget::InMemory => StoreOpenMode::InMemory,
        }
    }
}

/// Identifier-only FTS5 search hits in BM25 order (best match first).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalSearchHits {
    /// Matching capture ids, best match first.
    pub capture_ids: Vec<String>,
    /// Matching task ids, best match first.
    pub task_ids: Vec<String>,
}

impl From<SearchHitIds> for LocalSearchHits {
    fn from(hits: SearchHitIds) -> Self {
        LocalSearchHits {
            capture_ids: hits.capture_ids,
            task_ids: hits.task_ids,
        }
    }
}

/// The full local SQLite workspace as the app layer sees it (Phase 5D).
///
/// Carries the persisted rows plus the stored UI preferences, so a single
/// [`AppMessage::WorkspaceLoaded`](super::AppMessage::WorkspaceLoaded)
/// hydrates both content and presentation settings on boot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalWorkspaceData {
    /// Local captures with collection memberships populated.
    pub captures: Vec<Capture>,
    /// Local tasks.
    pub tasks: Vec<SpaceTask>,
    /// Local events.
    pub events: Vec<SpaceEvent>,
    /// Local collections with capture memberships.
    pub collections: Vec<Collection>,
    /// Trash captures (`deleted_at` set), newest trashed first; never part
    /// of `captures` (Slice 2).
    pub trashed_captures: Vec<Capture>,
    /// Clipboard preview, `None` when the active workspace source does not
    /// provide one (a loaded SQLite store never fabricates a mock banner).
    pub clipboard_preview: Option<ClipboardPreview>,
    /// Persisted theme.
    pub theme: ThemeMode,
    /// Persisted nested Extra Dark (OLED) preference.
    pub extra_dark_preferred: bool,
    /// Persisted icon pack selection (Classic or Dot Matrix).
    pub icon_pack: IconPack,
    /// Persisted `Default tape type` override (`Auto` by default).
    pub tape_kind_default: TapeKindPreference,
    /// Persisted `Identify speakers` toggle (`false` by default).
    pub tape_diarization_enabled: bool,
    /// Active saved voice profiles loaded from SQLite (`Settings > Tape`).
    pub speaker_profiles: Vec<SpeakerProfileSummary>,
    /// Persisted sidebar layout (never `Overlay` — hover peeks are not stored).
    pub sidebar_mode: SidebarMode,
    /// Persisted reduced-motion preference.
    pub reduced_motion: bool,
    /// Persisted clipboard auto-detect toggle (`true` = suggest capture on
    /// window focus; unset settings rows load as `true`).
    pub clipboard_suggest_enabled: bool,
    /// Persisted opt-in task due reminders toggle (mobile ADR-0099 parity,
    /// ADR-0010; unset settings rows load as `false` — reminders stay off
    /// until the user opts in).
    pub task_reminders_enabled: bool,
    /// Persisted customisable hotkey table (an unset settings row decodes
    /// to the bundled defaults).
    pub hotkeys: HotkeyBindings,
    /// Persisted OS global shortcut table (ADR-0007; an unset settings row
    /// decodes to the `Super+Alt+E/R/K` defaults).
    pub global_hotkeys: GlobalHotkeyBindings,
    /// Persisted Local AI endpoint configuration.
    pub ai_config: AiConfigData,
    /// Persisted managed-AI configuration (Milestone C2).
    pub managed_ai: ManagedAiConfigData,
    /// Human-readable database location (`<path>` or `"in-memory"`).
    pub db_location: String,
}

impl LocalWorkspaceData {
    /// Convert a service-layer [`WorkspaceData`] payload plus the store's
    /// location label into the app-domain workspace payload.
    pub fn from_store(data: WorkspaceData, db_location: String) -> Self {
        LocalWorkspaceData {
            captures: data.captures.into_iter().map(Capture::from).collect(),
            tasks: data.tasks.into_iter().map(SpaceTask::from).collect(),
            events: data.events.into_iter().map(SpaceEvent::from).collect(),
            collections: data.collections.into_iter().map(Collection::from).collect(),
            trashed_captures: data
                .trashed_captures
                .into_iter()
                .map(Capture::from)
                .collect(),
            clipboard_preview: data.clipboard.map(ClipboardPreview::from),
            theme: ThemeMode::from_label(&data.preferences.theme),
            extra_dark_preferred: data.preferences.extra_dark,
            icon_pack: IconPack::parse(&data.preferences.icon_pack),
            tape_kind_default: TapeKindPreference::parse(&data.preferences.tape_kind_default),
            tape_diarization_enabled: data.preferences.tape_diarization_enabled,
            speaker_profiles: data
                .speaker_profiles
                .into_iter()
                .map(|p| SpeakerProfileSummary {
                    id: p.id,
                    display_name: p.display_name,
                    is_self: p.is_self,
                    sample_count: p.sample_count,
                    updated_at: p.updated_at,
                })
                .collect(),
            sidebar_mode: SidebarMode::from_label(&data.preferences.sidebar_mode),
            reduced_motion: data.preferences.reduced_motion,
            clipboard_suggest_enabled: data.preferences.clipboard_suggest_enabled,
            task_reminders_enabled: data.preferences.task_reminders_enabled,
            hotkeys: HotkeyBindings::decode(&data.preferences.hotkeys),
            global_hotkeys: GlobalHotkeyBindings::decode(&data.preferences.global_hotkeys),
            ai_config: AiConfigData {
                llm_base_url: data.preferences.ai_llm_base_url,
                llm_model: data.preferences.ai_llm_model,
                // Session-scoped by design: the API key is never persisted
                // to settings rows, logs, or workspace backups.
                llm_api_key: String::new(),
                whisper_base_url: data.preferences.ai_whisper_base_url,
                whisper_model: data.preferences.ai_whisper_model,
                whisper_cli_path: data.preferences.ai_whisper_cli_path,
            },
            managed_ai: ManagedAiConfigData {
                mode: AiRuntimeMode::from_id(&data.preferences.ai_runtime_mode),
                preset: ModelPreset::from_id(&data.preferences.ai_preset),
                compute_target: ComputeTarget::from_id(&data.preferences.ai_compute_target),
                keep_warm: data.preferences.ai_keep_warm,
                reasoning: data.preferences.ai_reasoning,
                custom_llama_bin: data.preferences.ai_llama_bin.clone(),
                custom_whisper_bin: data.preferences.ai_whisper_bin.clone(),
                custom_llm_model: data.preferences.ai_custom_llm_model.clone(),
                custom_mmproj_model: data.preferences.ai_custom_mmproj_model.clone(),
                custom_whisper_model: data.preferences.ai_custom_whisper_model.clone(),
                custom_diarization_mode: crate::services::DiarizationModelMode::from_id(
                    &data.preferences.ai_custom_diarization_mode,
                ),
                custom_diarization_seg_model: data
                    .preferences
                    .ai_custom_diarization_seg_model
                    .clone(),
                custom_diarization_emb_model: data
                    .preferences
                    .ai_custom_diarization_emb_model
                    .clone(),
            },
            db_location,
        }
    }
}

/// App-domain capture → service record (used by the store runtime to
/// persist optimistic local writes).
impl From<&Capture> for CaptureRecord {
    fn from(capture: &Capture) -> Self {
        CaptureRecord {
            id: capture.id.clone(),
            kind: ServiceCaptureKind::from(capture.kind),
            title: capture.title.clone(),
            summary: capture.summary.clone(),
            body: capture.body.clone(),
            audio_duration: capture.audio_duration.clone(),
            image_caption: capture.image_caption.clone(),
            image_asset: capture.image_asset.clone(),
            audio_path: capture.audio_path.clone(),
            transcript: capture.transcript.clone(),
            ai_status: capture.ai_status.clone(),
            ai_discarded_image: capture.ai_discarded_image,
            tags: capture.tags.clone(),
            links: capture
                .links
                .iter()
                .map(|link| ExtractedLinkRecord {
                    url: link.url.clone(),
                    title: link.title.clone(),
                    domain: link.domain.clone(),
                })
                .collect(),
            collection_ids: capture.collection_ids.clone(),
            related_ids: capture.related_ids.clone(),
            created_label: capture.created_label.clone(),
            created_at: capture.created_at.clone(),
            deleted_at: capture.deleted_at.clone(),
        }
    }
}

impl From<CaptureKind> for ServiceCaptureKind {
    fn from(kind: CaptureKind) -> Self {
        match kind {
            CaptureKind::Note => ServiceCaptureKind::Note,
            CaptureKind::Voice => ServiceCaptureKind::Voice,
            CaptureKind::Screenshot => ServiceCaptureKind::Screenshot,
            CaptureKind::Web => ServiceCaptureKind::Web,
        }
    }
}

/// App-domain task → service record.
impl From<&SpaceTask> for TaskRecord {
    fn from(task: &SpaceTask) -> Self {
        TaskRecord {
            id: task.id.clone(),
            title: task.title.clone(),
            due_label: task.due_label.clone(),
            status: ServiceTaskStatus::from(task.status),
            capture_id: task.capture_id.clone(),
            priority: task.priority.clone(),
            updated_at: task.updated_at.clone(),
            due_at: task.due_at.clone(),
        }
    }
}

impl From<TaskStatus> for ServiceTaskStatus {
    fn from(status: TaskStatus) -> Self {
        match status {
            TaskStatus::Upcoming => ServiceTaskStatus::Upcoming,
            TaskStatus::Overdue => ServiceTaskStatus::Overdue,
            TaskStatus::Completed => ServiceTaskStatus::Completed,
        }
    }
}

/// App-domain collection → service record.
impl From<&Collection> for CollectionRecord {
    fn from(collection: &Collection) -> Self {
        CollectionRecord {
            id: collection.id.clone(),
            name: collection.name.clone(),
            smart: collection.smart,
            rule: collection.rule.clone(),
            capture_ids: collection.capture_ids.clone(),
        }
    }
}

/// Load state of the currently selected view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewLoadState {
    /// Content is available and rendered.
    Ready,
    /// The view has no content yet.
    Empty,
    /// Content is being fetched (simulated in Phase 4).
    Loading,
    /// A recoverable error message.
    Error(String),
}

/// One customisable in-app shortcut: a normalised key label plus the
/// modifier flags it must be pressed with. Labels are lowercase: single
/// characters (`"n"`, `","`) or named-key words (`"space"`, `"f5"`),
/// produced by the Layer 2 key normalisation in `crate::ui::keyboard`.
/// Combos serialize to JSON for snapshot payloads; payloads written before
/// `super_key` existed deserialize with `super_key = false`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyCombo {
    /// `true` when Ctrl (Linux/Windows) or Cmd (macOS) must be held.
    pub command: bool,
    /// `true` when the Super key (Windows/Cmd key) must be held. Global
    /// shortcuts (ADR-0007) lead with this modifier.
    #[serde(default)]
    pub super_key: bool,
    /// `true` when Alt/Option must be held.
    pub alt: bool,
    /// `true` when Shift must be held.
    pub shift: bool,
    /// Normalised lowercase key label.
    pub key: String,
}

/// Esc stays reserved: it cancels rebind capture and closes overlays.
pub const RESERVED_ESCAPE_LABEL: &str = "escape";

impl HotkeyCombo {
    /// Keycap display copy, e.g. `SUPER+ALT+E` or `CTRL+SHIFT+R`.
    pub fn label(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.super_key {
            parts.push("super");
        }
        if self.command {
            parts.push("ctrl");
        }
        if self.alt {
            parts.push("alt");
        }
        if self.shift {
            parts.push("shift");
        }
        parts.push(&self.key);
        // Keycap copy uppercases every part; punctuation such as `,` survives.
        parts.join("+").to_uppercase()
    }

    /// Rebind validation: a combo must carry Ctrl/Cmd or Alt, and the two
    /// reserved families (Esc, plain Ctrl+digit workspace navigation) can
    /// never be bound. Errors carry user-facing conflict copy.
    pub fn validate(&self) -> Result<(), String> {
        if !self.command && !self.alt && !self.super_key {
            return Err(
                "A hotkey needs Ctrl/Cmd, Alt, or Super — plain keys stay in the focused input."
                    .to_owned(),
            );
        }
        if self.key == RESERVED_ESCAPE_LABEL {
            return Err("Esc stays reserved: it cancels rebinding and closes overlays.".to_owned());
        }
        if self.command
            && !self.alt
            && !self.shift
            && self.key.chars().count() == 1
            && let Some(digit) = self.key.chars().next()
            && ('1'..='9').contains(&digit)
        {
            return Err(format!(
                "Ctrl+{digit} stays reserved for workspace navigation (Ctrl+1 to Ctrl+N)."
            ));
        }
        Ok(())
    }
}

/// A user-rebindable in-app shortcut (Settings → Hotkeys). `Ctrl+1..=N`
/// workspace navigation, `Esc`, and the compositor global-shortcut IPC are
/// deliberately NOT part of this enum — they stay fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    /// Essential Key tap/hold gesture (tap = text capture, hold = voice).
    EssentialKey,
    /// Long Voice Recording toggle.
    LongVoice,
    /// Paste clipboard into the open Quick Capture bar.
    PasteIntoCapture,
    /// Spotlight Search toggle.
    Search,
    /// Sidebar dock/undock cycle.
    ToggleSidebar,
    /// Open Settings.
    Settings,
}

impl HotkeyAction {
    /// Every rebindable action, in Settings → Hotkeys render order.
    pub const ALL: [Self; 6] = [
        Self::EssentialKey,
        Self::LongVoice,
        Self::PasteIntoCapture,
        Self::Search,
        Self::ToggleSidebar,
        Self::Settings,
    ];

    /// Human label shown in the Settings row / conflict copy.
    pub fn label(self) -> &'static str {
        match self {
            Self::EssentialKey => "Quick Capture (Tap & Hold)",
            Self::LongVoice => "Long Voice Recording",
            Self::PasteIntoCapture => "Paste into Quick Capture",
            Self::Search => "Spotlight Search",
            Self::ToggleSidebar => "Dock / Undock Sidebar",
            Self::Settings => "Open Settings",
        }
    }

    /// Stable settings-encoding entry name for one persisted binding.
    fn entry(self) -> &'static str {
        match self {
            Self::EssentialKey => "essential",
            Self::LongVoice => "long_voice",
            Self::PasteIntoCapture => "paste",
            Self::Search => "search",
            Self::ToggleSidebar => "sidebar",
            Self::Settings => "settings",
        }
    }
}

/// The full table of user-customisable in-app shortcuts. The `Default`
/// implementation matches the original hardcoded shell shortcuts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyBindings {
    /// Essential Key tap/hold combo (press + release share this key).
    pub essential_key: HotkeyCombo,
    /// Long Voice Recording toggle combo.
    pub long_voice: HotkeyCombo,
    /// Paste-into-Quick-Capture combo.
    pub paste: HotkeyCombo,
    /// Spotlight Search toggle combo.
    pub search: HotkeyCombo,
    /// Sidebar dock/undock combo.
    pub sidebar: HotkeyCombo,
    /// Open Settings combo.
    pub settings: HotkeyCombo,
}

fn command_combo(key: &str) -> HotkeyCombo {
    HotkeyCombo {
        command: true,
        super_key: false,
        alt: false,
        shift: false,
        key: key.to_owned(),
    }
}

fn command_shift_combo(key: &str) -> HotkeyCombo {
    HotkeyCombo {
        command: true,
        super_key: false,
        alt: false,
        shift: true,
        key: key.to_owned(),
    }
}

impl Default for HotkeyBindings {
    /// Bundled defaults: the exact shortcuts the shell hardcoded before
    /// hotkeys became customisable.
    fn default() -> Self {
        Self {
            essential_key: command_combo("n"),
            long_voice: command_shift_combo("r"),
            paste: command_combo("v"),
            search: command_combo("k"),
            sidebar: command_combo("b"),
            settings: command_combo(","),
        }
    }
}

impl HotkeyBindings {
    /// The combo currently bound to one action.
    pub fn combo(&self, action: HotkeyAction) -> &HotkeyCombo {
        match action {
            HotkeyAction::EssentialKey => &self.essential_key,
            HotkeyAction::LongVoice => &self.long_voice,
            HotkeyAction::PasteIntoCapture => &self.paste,
            HotkeyAction::Search => &self.search,
            HotkeyAction::ToggleSidebar => &self.sidebar,
            HotkeyAction::Settings => &self.settings,
        }
    }

    /// Bind one action to a combo (already validated by the caller).
    pub fn set(&mut self, action: HotkeyAction, combo: HotkeyCombo) {
        match action {
            HotkeyAction::EssentialKey => self.essential_key = combo,
            HotkeyAction::LongVoice => self.long_voice = combo,
            HotkeyAction::PasteIntoCapture => self.paste = combo,
            HotkeyAction::Search => self.search = combo,
            HotkeyAction::ToggleSidebar => self.sidebar = combo,
            HotkeyAction::Settings => self.settings = combo,
        }
    }

    /// First OTHER action already using this exact combo — the collision
    /// check run during rebind (the action being rebound is excluded).
    pub fn find_conflict(
        &self,
        combo: &HotkeyCombo,
        for_action: HotkeyAction,
    ) -> Option<HotkeyAction> {
        HotkeyAction::ALL
            .into_iter()
            .find(|action| *action != for_action && self.combo(*action) == combo)
    }

    /// Deterministic settings-row encoding: `name=mods+key` entries joined
    /// with `|`, modifiers in ctrl/alt/shift order. Written verbatim into
    /// the SQLite settings table by `SpaceStore::save_hotkeys`.
    pub fn encode(&self) -> String {
        HotkeyAction::ALL
            .iter()
            .map(|action| format!("{}={}", action.entry(), encode_combo(self.combo(*action))))
            .collect::<Vec<String>>()
            .join("|")
    }

    /// Lenient decode: unknown, missing, or malformed entries fall back to
    /// the bundled default for THAT action only, so a partial or corrupted
    /// settings row never wipes the whole table. An empty string decodes to
    /// the full defaults.
    pub fn decode(raw: &str) -> Self {
        let mut bindings = Self::default();
        for entry in raw.split('|') {
            if let Some((action, combo)) = parse_binding_entry(entry) {
                bindings.set(action, combo);
            }
        }
        bindings
    }
}

/// One rebindable OS-level global shortcut (ADR-0007). These fire through
/// the Layer-4 three-tier runtime (`Super+Alt+E/R/K` defaults) and arrive as
/// `TriggerCommand` IPC values; they never shadow in-app `HotkeyAction`s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalHotkeyAction {
    /// Global Essential Key tap: screen grab + quick capture.
    Capture,
    /// Global long-voice recording toggle.
    Voice,
    /// Global spotlight search toggle.
    Search,
}

impl GlobalHotkeyAction {
    /// Every global action, in Settings → Hotkeys render order.
    pub const ALL: [Self; 3] = [Self::Capture, Self::Voice, Self::Search];

    /// Human label shown in the Settings row / conflict copy.
    pub fn label(self) -> &'static str {
        match self {
            Self::Capture => "Global Capture",
            Self::Voice => "Global Voice Recording",
            Self::Search => "Global Search",
        }
    }

    /// Stable settings-encoding entry name for one persisted binding.
    fn entry(self) -> &'static str {
        match self {
            Self::Capture => "capture",
            Self::Voice => "voice",
            Self::Search => "search",
        }
    }
}

/// The user-customisable OS global shortcut table (Settings → Hotkeys,
/// ADR-0007). Defaults: Capture `Super+Alt+E`, Voice `Super+Alt+R`,
/// Search `Super+Alt+K`. Global combos must lead with Super and never use
/// Ctrl — the Layer-4 runtime cannot express Ctrl-only global grabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalHotkeyBindings {
    /// Global Essential Key tap combo.
    pub capture: HotkeyCombo,
    /// Global long-voice toggle combo.
    pub voice: HotkeyCombo,
    /// Global spotlight search toggle combo.
    pub search: HotkeyCombo,
}

fn super_alt_combo(key: &str) -> HotkeyCombo {
    HotkeyCombo {
        command: false,
        super_key: true,
        alt: true,
        shift: false,
        key: key.to_owned(),
    }
}

impl Default for GlobalHotkeyBindings {
    /// Bundled defaults requested by the product: Super+Alt+E/R/K.
    fn default() -> Self {
        Self {
            capture: super_alt_combo("e"),
            voice: super_alt_combo("r"),
            search: super_alt_combo("k"),
        }
    }
}

impl GlobalHotkeyBindings {
    /// The combo currently bound to one global action.
    pub fn combo(&self, action: GlobalHotkeyAction) -> &HotkeyCombo {
        match action {
            GlobalHotkeyAction::Capture => &self.capture,
            GlobalHotkeyAction::Voice => &self.voice,
            GlobalHotkeyAction::Search => &self.search,
        }
    }

    /// Bind one global action to a combo (already validated by the caller).
    pub fn set(&mut self, action: GlobalHotkeyAction, combo: HotkeyCombo) {
        match action {
            GlobalHotkeyAction::Capture => self.capture = combo,
            GlobalHotkeyAction::Voice => self.voice = combo,
            GlobalHotkeyAction::Search => self.search = combo,
        }
    }

    /// First OTHER global action already using this exact combo.
    pub fn find_conflict(
        &self,
        combo: &HotkeyCombo,
        for_action: GlobalHotkeyAction,
    ) -> Option<GlobalHotkeyAction> {
        GlobalHotkeyAction::ALL
            .into_iter()
            .find(|action| *action != for_action && self.combo(*action) == combo)
    }

    /// Validate a candidate global combo: it must pass the base rebind
    /// validation (never Esc, never Ctrl+digit), lead with Super, avoid
    /// Ctrl (unsupported by the Layer-4 runtime), and carry Alt or Shift so
    /// it cannot shadow a plain typing key. Errors carry user-facing copy.
    pub fn validate_combo(combo: &HotkeyCombo) -> Result<(), String> {
        combo.validate()?;
        if !combo.super_key {
            return Err(
                "A global shortcut must lead with Super — the OS global-key modifier.".to_owned(),
            );
        }
        if combo.command {
            return Err(
                "Global shortcuts can't use Ctrl/Cmd — pick a Super+Alt or Super+Shift combo."
                    .to_owned(),
            );
        }
        if !combo.alt && !combo.shift {
            return Err(
                "A global shortcut also needs Alt or Shift so it can't shadow typing.".to_owned(),
            );
        }
        Ok(())
    }

    /// Deterministic settings-row encoding shared with [`HotkeyBindings`]:
    /// `name=super+alt+key` entries joined with `|`. Written verbatim into
    /// the SQLite settings row `global_hotkey_bindings`.
    pub fn encode(&self) -> String {
        GlobalHotkeyAction::ALL
            .iter()
            .map(|action| format!("{}={}", action.entry(), encode_combo(self.combo(*action))))
            .collect::<Vec<String>>()
            .join("|")
    }

    /// Lenient decode: entries that fail global validation or are malformed
    /// fall back to the bundled default for THAT action only; an empty
    /// string decodes to the full defaults.
    pub fn decode(raw: &str) -> Self {
        let mut bindings = Self::default();
        for entry in raw.split('|') {
            let Some((name, value)) = entry.split_once('=') else {
                continue;
            };
            let Some(action) = GlobalHotkeyAction::ALL
                .iter()
                .copied()
                .find(|a| a.entry() == name)
            else {
                continue;
            };
            let parts: Vec<&str> = value.split('+').collect();
            let Some(key) = parts.last() else {
                continue;
            };
            if key.is_empty() {
                continue;
            }
            let mut combo = HotkeyCombo {
                command: false,
                super_key: false,
                alt: false,
                shift: false,
                key: (*key).to_owned(),
            };
            for part in &parts[..parts.len() - 1] {
                match *part {
                    "ctrl" => combo.command = true,
                    "super" => combo.super_key = true,
                    "alt" => combo.alt = true,
                    "shift" => combo.shift = true,
                    _ => {
                        combo = bindings.combo(action).clone();
                        break;
                    }
                }
            }
            if Self::validate_combo(&combo).is_ok() {
                bindings.set(action, combo);
            }
        }
        bindings
    }
}

/// Which Layer-4 backend currently serves the OS global shortcuts
/// (ADR-0007). `Inactive` until the runtime reports its capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalHotkeyBackend {
    /// Native OS hotkeys: Windows / macOS / Linux X11 (Tier 1).
    Native,
    /// XDG Desktop Portal GlobalShortcuts on Wayland (Tier 2).
    WaylandPortal,
    /// Compositor configuration + `--trigger` IPC fallback (Tier 3).
    CompositorConfig,
    /// No runtime has reported a capability yet.
    Inactive,
}

impl GlobalHotkeyBackend {
    /// Stable display label for the Settings → Hotkeys status row.
    pub fn label(self) -> &'static str {
        match self {
            Self::Native => "Native OS hotkeys",
            Self::WaylandPortal => "Wayland portal",
            Self::CompositorConfig => "Compositor config",
            Self::Inactive => "Inactive",
        }
    }
}

/// Runtime-reported status of the global hotkey backend. `detail` carries
/// the concrete compositor for `CompositorConfig` (e.g. `"niri"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalHotkeyStatus {
    /// The active backend tier.
    pub backend: GlobalHotkeyBackend,
    /// Optional backend detail (compositor name).
    pub detail: Option<String>,
}

impl Default for GlobalHotkeyStatus {
    fn default() -> Self {
        Self {
            backend: GlobalHotkeyBackend::Inactive,
            detail: None,
        }
    }
}

impl GlobalHotkeyStatus {
    /// One-line Settings display, e.g. `Wayland portal` or
    /// `Compositor config · niri`.
    pub fn summary(&self) -> String {
        match &self.detail {
            Some(detail) => format!("{} · {}", self.backend.label(), detail),
            None => self.backend.label().to_owned(),
        }
    }
}

fn encode_combo(combo: &HotkeyCombo) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if combo.super_key {
        parts.push("super");
    }
    if combo.command {
        parts.push("ctrl");
    }
    if combo.alt {
        parts.push("alt");
    }
    if combo.shift {
        parts.push("shift");
    }
    parts.push(&combo.key);
    parts.join("+")
}

fn parse_binding_entry(entry: &str) -> Option<(HotkeyAction, HotkeyCombo)> {
    let (name, value) = entry.split_once('=')?;
    let action = HotkeyAction::ALL
        .iter()
        .copied()
        .find(|a| a.entry() == name)?;
    let mut parts: Vec<&str> = value.split('+').collect();
    let key = parts.pop()?;
    if key.is_empty() {
        return None;
    }
    let mut command = false;
    let mut super_key = false;
    let mut alt = false;
    let mut shift = false;
    for part in parts {
        match part {
            "ctrl" => command = true,
            "super" => super_key = true,
            "alt" => alt = true,
            "shift" => shift = true,
            _ => return None,
        }
    }
    let combo = HotkeyCombo {
        command,
        super_key,
        alt,
        shift,
        key: key.to_owned(),
    };
    // Persisted rows must also satisfy the live rebind validation, so a
    // hand-edited reserved combo decodes back to its default.
    if combo.validate().is_err() {
        return None;
    }
    Some((action, combo))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::SpaceService;

    #[test]
    fn capture_record_converts_preserving_fields() {
        let record = SpaceService::new().captures().remove(0);
        let capture = Capture::from(record);
        assert_eq!(capture.id, "0192f1a2-3b4c-4d5e-8f90-1234567890ab");
        assert_eq!(capture.kind, CaptureKind::Note);
        assert_eq!(capture.kind.label(), "note");
        assert!(capture.collection_ids.contains(&"col-manual-1".to_owned()));
        assert!(capture.related_ids.contains(&"cap-web-1".to_owned()));
    }

    #[test]
    fn web_capture_converts_with_extracted_links() {
        let mut records = SpaceService::new().captures();
        let web = records
            .iter()
            .position(|r| r.kind == ServiceCaptureKind::Web)
            .map(|i| records.remove(i))
            .expect("web sample capture");
        let capture = Capture::from(web);
        assert_eq!(capture.links.len(), 1);
        assert_eq!(capture.links[0].domain, "example.com");
    }

    #[test]
    fn task_status_conversion_covers_all_states() {
        let tasks: Vec<SpaceTask> = SpaceService::new()
            .tasks()
            .into_iter()
            .map(SpaceTask::from)
            .collect();
        assert!(tasks.iter().any(|t| t.status == TaskStatus::Upcoming));
        assert!(tasks.iter().any(|t| t.status == TaskStatus::Overdue));
        assert!(tasks.iter().any(|t| t.status == TaskStatus::Completed));
    }

    #[test]
    fn collection_conversion_marks_smart_rule() {
        let collections: Vec<Collection> = SpaceService::new()
            .collections()
            .into_iter()
            .map(Collection::from)
            .collect();
        let smart = collections.iter().find(|c| c.smart).expect("smart sample");
        assert!(smart.rule.is_some());
        let manual = collections
            .iter()
            .find(|c| !c.smart)
            .expect("manual sample");
        assert!(manual.rule.is_none());
    }

    #[test]
    fn sync_status_conversion_is_honestly_offline() {
        let status = SyncStatus::from(SpaceService::new().sync_status());
        assert!(!status.connected);
        assert_eq!(status.mode_label, "LOCAL · OFFLINE");
    }

    #[test]
    fn load_state_error_carries_message() {
        let state = ViewLoadState::Error("sync server unreachable".to_owned());
        match &state {
            ViewLoadState::Error(msg) => assert_eq!(msg, "sync server unreachable"),
            other => panic!("expected error state, got {other:?}"),
        }
    }

    #[test]
    fn domain_types_are_clone_and_eq() {
        let draft = QuickCaptureDraft {
            title: "Sample".to_owned(),
            body: "Generic body".to_owned(),
            due_label: "Tomorrow 14:00".to_owned(),
            ..QuickCaptureDraft::default()
        };
        assert_eq!(draft.clone(), draft);
        assert_eq!(WorkspaceView::Settings, WorkspaceView::Settings);
    }

    #[test]
    fn capture_and_task_conversions_carry_structured_timestamps() {
        let service = SpaceService::new();

        let mut record = service.captures().remove(0);
        record.created_at = Some("2026-12-07T10:00:00".to_owned());
        let capture = Capture::from(record.clone());
        assert_eq!(capture.created_at, record.created_at);
        // App-domain → service record round trip must never drop the stamp.
        let back = CaptureRecord::from(&capture);
        assert_eq!(back.created_at, record.created_at);

        let mut task = service.tasks().remove(0);
        task.due_at = Some("2026-12-08T09:00:00".to_owned());
        let space = SpaceTask::from(task.clone());
        assert_eq!(space.due_at, task.due_at);
        let back = TaskRecord::from(&space);
        assert_eq!(back.due_at, task.due_at);
    }

    #[test]
    fn store_clipboard_maps_to_optional_preview() {
        // A loaded store workspace carries no clipboard → no ghost banner.
        let local =
            LocalWorkspaceData::from_store(WorkspaceData::default(), "in-memory".to_owned());
        assert!(local.clipboard_preview.is_none());

        let data = WorkspaceData {
            clipboard: Some(ClipboardRecord {
                text: "copied snippet".to_owned(),
                source_label: "Clipboard · store".to_owned(),
            }),
            ..WorkspaceData::default()
        };
        let local = LocalWorkspaceData::from_store(data, "in-memory".to_owned());
        assert_eq!(
            local.clipboard_preview.as_ref().map(|p| p.text.as_str()),
            Some("copied snippet")
        );
    }

    #[test]
    fn default_hotkeys_match_the_original_hardcoded_shell_shortcuts() {
        let bindings = HotkeyBindings::default();
        assert_eq!(bindings.combo(HotkeyAction::EssentialKey).label(), "CTRL+N");
        assert_eq!(
            bindings.combo(HotkeyAction::LongVoice).label(),
            "CTRL+SHIFT+R"
        );
        assert_eq!(
            bindings.combo(HotkeyAction::PasteIntoCapture).label(),
            "CTRL+V"
        );
        assert_eq!(bindings.combo(HotkeyAction::Search).label(), "CTRL+K");
        assert_eq!(
            bindings.combo(HotkeyAction::ToggleSidebar).label(),
            "CTRL+B"
        );
        assert_eq!(bindings.combo(HotkeyAction::Settings).label(), "CTRL+,");
    }

    #[test]
    fn hotkey_validation_requires_a_modifier_and_rejects_reserved_combos() {
        let ok = HotkeyCombo {
            command: true,
            super_key: false,
            alt: false,
            shift: false,
            key: "j".to_owned(),
        };
        assert!(ok.validate().is_ok());
        let alt_only = HotkeyCombo {
            command: false,
            super_key: false,
            alt: true,
            shift: false,
            key: "j".to_owned(),
        };
        assert!(alt_only.validate().is_ok());
        // Plain keys without Ctrl/Cmd or Alt are rejected.
        let plain = HotkeyCombo {
            command: false,
            super_key: false,
            alt: false,
            shift: false,
            key: "j".to_owned(),
        };
        assert!(plain.validate().is_err());
        // Esc stays reserved for overlay/rebind cancel.
        let esc = HotkeyCombo {
            command: true,
            super_key: false,
            alt: false,
            shift: false,
            key: "escape".to_owned(),
        };
        assert!(esc.validate().is_err());
        // Ctrl+1..=9 stay reserved for workspace navigation.
        for digit in ["1", "4", "9"] {
            let nav = HotkeyCombo {
                command: true,
                super_key: false,
                alt: false,
                shift: false,
                key: digit.to_owned(),
            };
            assert!(nav.validate().is_err(), "Ctrl+{digit} must be rejected");
        }
        // Ctrl+0 is outside the nav range and binds fine.
        let zero = HotkeyCombo {
            command: true,
            super_key: false,
            alt: false,
            shift: false,
            key: "0".to_owned(),
        };
        assert!(zero.validate().is_ok());
    }

    #[test]
    fn hotkey_conflict_detection_excludes_the_rebinding_action() {
        let bindings = HotkeyBindings::default();
        // Ctrl+K collides with Search when rebinding anything else.
        assert_eq!(
            bindings.find_conflict(&command_combo("k"), HotkeyAction::EssentialKey),
            Some(HotkeyAction::Search)
        );
        // The action already owning the combo is never reported.
        assert_eq!(
            bindings.find_conflict(&command_combo("k"), HotkeyAction::Search),
            None
        );
        // A free combo conflicts with nothing.
        assert_eq!(
            bindings.find_conflict(&command_combo("j"), HotkeyAction::Settings),
            None
        );
    }

    #[test]
    fn hotkey_encoding_round_trips_and_decodes_leniently() {
        let encoded = HotkeyBindings::default().encode();
        assert_eq!(HotkeyBindings::decode(&encoded), HotkeyBindings::default());
        // Empty settings rows (pre-feature snapshots) decode to defaults.
        assert_eq!(HotkeyBindings::decode(""), HotkeyBindings::default());
        // A rebound table round-trips exactly.
        let mut rebound = HotkeyBindings::default();
        rebound.set(
            HotkeyAction::EssentialKey,
            HotkeyCombo {
                command: true,
                super_key: false,
                alt: false,
                shift: false,
                key: "space".to_owned(),
            },
        );
        rebound.set(
            HotkeyAction::Settings,
            HotkeyCombo {
                command: false,
                super_key: false,
                alt: true,
                shift: false,
                key: "f12".to_owned(),
            },
        );
        assert_eq!(HotkeyBindings::decode(&rebound.encode()), rebound);
        // Malformed or reserved entries fall back per-action, never wholesale.
        let partial = format!("{encoded}|essential=ctrl+1|bogus=ctrl+x|search=ctrl+q|garbage");
        let decoded = HotkeyBindings::decode(&partial);
        assert_eq!(decoded.search.key, "q", "the one valid entry survives");
        assert_eq!(
            decoded.essential_key,
            HotkeyBindings::default().essential_key,
            "a reserved Ctrl+1 entry decodes back to the default"
        );
    }

    #[test]
    fn hotkey_combo_label_renders_super_and_stays_backward_compatible() {
        let combo = HotkeyCombo {
            command: false,
            super_key: true,
            alt: true,
            shift: false,
            key: "e".to_owned(),
        };
        assert_eq!(combo.label(), "SUPER+ALT+E");
        // Payloads saved before `super_key` existed decode with Super off.
        let legacy = r#"{"command":true,"alt":false,"shift":false,"key":"n"}"#;
        let decoded: HotkeyCombo = serde_json::from_str(legacy).expect("legacy combo");
        assert!(!decoded.super_key);
        assert_eq!(decoded.label(), "CTRL+N");
    }

    #[test]
    fn global_hotkey_defaults_are_super_alt_e_r_k() {
        let bindings = GlobalHotkeyBindings::default();
        assert_eq!(bindings.capture.label(), "SUPER+ALT+E");
        assert_eq!(bindings.voice.label(), "SUPER+ALT+R");
        assert_eq!(bindings.search.label(), "SUPER+ALT+K");
        assert_eq!(
            bindings.encode(),
            "capture=super+alt+e|voice=super+alt+r|search=super+alt+k"
        );
        assert_eq!(GlobalHotkeyBindings::decode(&bindings.encode()), bindings);
    }

    #[test]
    fn global_hotkey_validation_requires_super_and_rejects_ctrl_or_bare_combos() {
        assert!(
            GlobalHotkeyBindings::validate_combo(&HotkeyCombo {
                command: false,
                super_key: true,
                alt: true,
                shift: false,
                key: "e".to_owned(),
            })
            .is_ok()
        );
        // Missing Super (an in-app-style combo) is not a valid global combo.
        assert!(
            GlobalHotkeyBindings::validate_combo(&HotkeyCombo {
                command: true,
                super_key: false,
                alt: false,
                shift: false,
                key: "n".to_owned(),
            })
            .is_err()
        );
        // Ctrl is unsupported by the Layer-4 global runtime.
        assert!(
            GlobalHotkeyBindings::validate_combo(&HotkeyCombo {
                command: true,
                super_key: true,
                alt: true,
                shift: false,
                key: "e".to_owned(),
            })
            .is_err()
        );
        // Super alone could shadow typing.
        assert!(
            GlobalHotkeyBindings::validate_combo(&HotkeyCombo {
                command: false,
                super_key: true,
                alt: false,
                shift: false,
                key: "e".to_owned(),
            })
            .is_err()
        );
        // Reserved combos stay reserved even with Super.
        assert!(
            GlobalHotkeyBindings::validate_combo(&HotkeyCombo {
                command: false,
                super_key: true,
                alt: true,
                shift: false,
                key: "escape".to_owned(),
            })
            .is_err()
        );
    }

    #[test]
    fn global_hotkey_conflict_detection_excludes_the_rebinding_action() {
        let bindings = GlobalHotkeyBindings::default();
        assert_eq!(
            bindings.find_conflict(
                &HotkeyCombo {
                    command: false,
                    super_key: true,
                    alt: true,
                    shift: false,
                    key: "r".to_owned(),
                },
                GlobalHotkeyAction::Capture
            ),
            Some(GlobalHotkeyAction::Voice)
        );
        assert_eq!(
            bindings.find_conflict(
                bindings.combo(GlobalHotkeyAction::Voice),
                GlobalHotkeyAction::Voice
            ),
            None
        );
    }

    #[test]
    fn global_hotkey_encoding_decodes_leniently_per_action() {
        let partial = "capture=super+shift+e|voice=ctrl+alt+d|bogus=super+alt+x|garbage";
        let decoded = GlobalHotkeyBindings::decode(partial);
        assert_eq!(decoded.capture.label(), "SUPER+SHIFT+E");
        assert_eq!(
            decoded.voice,
            GlobalHotkeyBindings::default().voice,
            "a ctrl-bearing entry falls back to the default"
        );
        assert_eq!(decoded.search, GlobalHotkeyBindings::default().search);
        assert_eq!(
            GlobalHotkeyBindings::decode("").search,
            GlobalHotkeyBindings::default().search
        );
    }

    #[test]
    fn global_hotkey_status_summary_is_stable() {
        assert_eq!(GlobalHotkeyStatus::default().summary(), "Inactive");
        let status = GlobalHotkeyStatus {
            backend: GlobalHotkeyBackend::CompositorConfig,
            detail: Some("niri".to_owned()),
        };
        assert_eq!(status.summary(), "Compositor config · niri");
    }
}
