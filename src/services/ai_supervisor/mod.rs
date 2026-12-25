//! Layer 3 — managed Local AI supervisor (Milestone C Slice 2).
//!
//! [`AiSupervisor`] owns the on-demand lifecycle of `llama-server` and
//! `whisper-server`: it probes live hardware (RAM + free VRAM) to resolve
//! the GPU offload depth, launches engines only when a capture actually
//! needs them, auto-unloads engines after 2 minutes of idleness (unless
//! `keep_warm`), and streams preset downloads/deletions through
//! [`crate::integrations::ai::downloader`] with a live progress handle the
//! UI can poll synchronously via [`AiSupervisor::live_download_progress`].
//! A preset download is a full model+engine package: when no llama.cpp
//! or Whisper binary exists after the model artifacts land, the
//! llama.cpp / whisper.cpp builds fold into the same download slot with
//! coarse step progress.
//!
//! Imports only `std`, `tokio`, `crate::platform` (hardware probe + default
//! dirs), and `crate::integrations::ai` (catalog + downloader). No `iced`,
//! `ui`, or `app` imports. Every decision helper is pure and unit-tested;
//! no test spawns a real engine or touches the network.

use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::process::Child;
use tokio::sync::Notify;

use crate::integrations::ai::catalog::{
    ArtifactKind, ComputeTarget, LEGACY_LITE_LLM_FILENAME, ModelPreset, artifacts_for_preset,
    discover_binaries, inspect_preset_install, present_llm_path,
};
use crate::integrations::ai::downloader::{DownloadProgress, delete_file, download_file};
use crate::platform::hardware::{HardwareTier, SystemHardware, probe_hardware, recommend_hardware};
use crate::platform::{default_bin_dir, default_models_dir};

use super::ai::{AiConfig, check_ai_health};

mod llama_installer;
mod whisper_installer;

pub use llama_installer::{
    GITHUB_USER_AGENT, LLAMA_INSTALL_BINARIES, LLAMA_INSTALL_STEPS, LLAMA_RELEASE_API_URL,
    ReleaseAsset, find_extracted_binary, install_llama_from_extract,
    install_llama_from_extract_for_suffix, is_shared_library_name, llama_step_label,
    llama_step_progress, parse_github_release_assets, preset_needs_llama_install,
    select_llama_release_asset,
};
pub use whisper_installer::{
    WHISPER_BUILD_STEPS, WHISPER_CPP_GIT_URL, WHISPER_INSTALL_BINARIES, missing_build_tool_error,
    preset_needs_whisper_install, whisper_build_args, whisper_clone_args, whisper_configure_args,
    whisper_source_dir, whisper_step_label, whisper_step_progress,
};

/// Shared coarse step-progress descriptor for managed engine installs/builds.
/// Reuses the byte counters of a [`DownloadProgress`] as step counters:
/// `total_bytes` = number of steps, `downloaded_bytes` = current step index,
/// so [`DownloadProgress::fraction`] reads as step completion.
#[derive(Debug, Clone, Copy)]
pub(super) struct StepProgress {
    engine_label: &'static str,
    steps: &'static [&'static str],
    cancel_message: &'static str,
}

impl StepProgress {
    pub(super) const fn new(
        engine_label: &'static str,
        steps: &'static [&'static str],
        cancel_message: &'static str,
    ) -> Self {
        Self {
            engine_label,
            steps,
            cancel_message,
        }
    }

    /// Fresh step-progress handle with `total_bytes` set to the step count.
    pub(super) fn progress(&self) -> DownloadProgress {
        let progress = DownloadProgress::new();
        self.reset_total(&progress);
        progress
    }

    /// Restore step-count totals after a byte-counted download overwrote them.
    pub(super) fn reset_total(&self, progress: &DownloadProgress) {
        progress
            .total_bytes
            .store(self.steps.len() as u64, Ordering::Relaxed);
    }

    /// Number of coarse steps in this install/build.
    pub(super) fn len(&self) -> u64 {
        self.steps.len() as u64
    }

    /// Live UI label for step `index`, e.g. `"Whisper engine (clone)"`.
    pub(super) fn label(&self, index: usize) -> String {
        format!("{} ({})", self.engine_label, self.steps[index])
    }

    /// `Err` when the shared cancel flag was set between steps, so the
    /// download cancel button also aborts the engine install/build coarsely.
    pub(super) fn cancelled(&self, progress: &DownloadProgress) -> Result<(), String> {
        if progress.cancel.load(Ordering::Relaxed) {
            Err(self.cancel_message.to_owned())
        } else {
            Ok(())
        }
    }
}

/// How the app reaches the inference engines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiRuntimeMode {
    /// The supervisor installs and launches engines on demand.
    Managed,
    /// The user runs the engines externally; only endpoints are probed.
    External,
}

impl AiRuntimeMode {
    /// Stable settings id used in SQLite persistence.
    pub fn id(self) -> &'static str {
        match self {
            Self::Managed => "managed",
            Self::External => "external",
        }
    }

    /// Map a settings id back; unknown ids become [`AiRuntimeMode::Managed`].
    pub fn from_id(id: &str) -> Self {
        match id {
            "external" => Self::External,
            _ => Self::Managed,
        }
    }

    /// Short display label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Managed => "Managed",
            Self::External => "External",
        }
    }
}

/// Managed runtime configuration persisted in the `settings` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedAiConfig {
    /// Managed vs externally-hosted engines.
    pub mode: AiRuntimeMode,
    /// Curated preset the engines load.
    pub preset: ModelPreset,
    /// Where inference should run.
    pub compute_target: ComputeTarget,
    /// Keep engines warm after use instead of auto-unloading them.
    pub keep_warm: bool,
    /// Enable low-effort reasoning (`--reasoning auto --reasoning-effort low
    /// --reasoning-budget 192`) for non-Lite presets. Default `false` on
    /// desktop (opt-in); always forced `false` for `ModelPreset::Lite`.
    pub reasoning: bool,
    /// Explicit `llama-server` path overriding discovery.
    pub custom_llama_bin: Option<String>,
    /// Explicit `whisper-server`/`whisper-cli` path overriding discovery.
    pub custom_whisper_bin: Option<String>,
    /// `ModelPreset::Custom`: path to the user-supplied LLM `.gguf`
    /// model (required for Custom text/vision inference).
    pub custom_llm_model: Option<String>,
    /// `ModelPreset::Custom`: optional vision projector `.gguf` passed
    /// to `llama-server` as `--mmproj`; blank means a text-only model.
    pub custom_mmproj_model: Option<String>,
    /// `ModelPreset::Custom`: optional user-supplied whisper.cpp GGML
    /// `.bin` STT model (OpenAI Whisper, Distil-Whisper, fine-tuned
    /// Whisper); blank means the Custom preset runs without speech-to-
    /// text and STT startup is skipped rather than an error.
    pub custom_whisper_model: Option<String>,
}

impl Default for ManagedAiConfig {
    fn default() -> Self {
        Self {
            mode: AiRuntimeMode::Managed,
            preset: ModelPreset::Balanced,
            compute_target: ComputeTarget::Auto,
            keep_warm: false,
            reasoning: false,
            custom_llama_bin: None,
            custom_whisper_bin: None,
            custom_llm_model: None,
            custom_mmproj_model: None,
            custom_whisper_model: None,
        }
    }
}

/// Lifecycle state of one managed engine process.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum EngineRunState {
    /// No process; engines load on demand.
    #[default]
    Idle,
    /// Process launched, waiting for the health endpoint.
    Starting,
    /// Health endpoint answering; label is the loaded model filename.
    Running {
        /// Loaded model/binary label for the UI.
        label: String,
        /// Effective GPU offload layers (`0` = CPU/RAM).
        ngl: u32,
    },
    /// The last launch attempt failed with this message.
    Error(String),
}

/// Per-preset install status for the settings UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetStatusSummary {
    /// Catalog preset id (`"lite"`, `"balanced"`, `"quality"`).
    pub preset_id: String,
    /// Display label.
    pub label: String,
    /// One-line description.
    pub description: String,
    /// Curated artifacts present on disk.
    pub installed_files: usize,
    /// Total curated artifacts.
    pub total_files: usize,
    /// Nominal preset download size in MB.
    pub total_size_mb: u64,
    /// On-disk size of installed artifacts in bytes.
    pub installed_size_bytes: u64,
    /// `true` when every curated artifact is present.
    pub ready: bool,
}

/// Full managed-AI status snapshot: live hardware, binaries, presets,
/// and engine lifecycle states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedAiSnapshot {
    /// Total physical RAM in MiB.
    pub total_ram_mb: u64,
    /// Currently available RAM in MiB.
    pub available_ram_mb: u64,
    /// One-line GPU summary (`"no GPU detected"` when none).
    pub gpu_summary: String,
    /// Highest live free VRAM across discrete GPUs in MiB.
    pub free_vram_mb: u64,
    /// Capability tier label from the hardware recommendation.
    pub tier_label: String,
    /// Preset id recommended for this machine.
    pub suggested_preset_id: String,
    /// Human-readable recommendation explanation.
    pub recommendation_reason: String,
    /// `llama-server` was discovered.
    pub llama_bin_found: bool,
    /// `whisper-server` or `whisper-cli` was discovered.
    pub whisper_bin_found: bool,
    /// LLM engine lifecycle state.
    pub llm_state: EngineRunState,
    /// Whisper engine lifecycle state.
    pub whisper_state: EngineRunState,
    /// Install status of the three curated presets.
    pub presets: Vec<PresetStatusSummary>,
    /// `true` when the Custom preset is usable: its LLM `.gguf` path is
    /// set and present on disk, plus the vision projector when configured
    /// (see [`custom_llm_ready`]).
    pub custom_ready: bool,
}

/// Resolve the effective `llama-server -ngl` value for a compute target.
///
/// Pure and unit-tested: `CpuRam` always pins to CPU (`0`), `GpuVram`
/// always requests full offload (`99`), and `Auto` defers to the live
/// free-VRAM hardware recommendation.
pub fn resolve_ngl(target: ComputeTarget, hw: &SystemHardware) -> u32 {
    match target {
        ComputeTarget::CpuRam => 0,
        ComputeTarget::GpuVram => 99,
        ComputeTarget::Auto => recommend_hardware(hw).effective_ngl,
    }
}

/// Detect GPU out-of-memory errors in `llama-server` startup stderr so the
/// supervisor can automatically retry on CPU (`-ngl 0 --no-mmproj-offload`)
/// when another workload (e.g. a local coding LLM) is occupying VRAM.
pub fn is_gpu_oom_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("erroroutofdevicememory")
        || lower.contains("out of device memory")
        || lower.contains("out of memory")
        || lower.contains("failed to allocate vulkan")
        || lower.contains("failed to allocate cuda")
        || lower.contains("failed to allocate metal")
        || lower.contains("failed to allocate buffer for kv cache")
        || lower.contains("failed to fit params to free device memory")
}

/// Reasoning budget (tokens) for `llama-server --reasoning-budget` when
/// low-effort reasoning is active (bench-proven sweet spot on Qwen 3.5 2B).
pub const REASONING_BUDGET_TOKENS: u32 = 192;

/// Whether reasoning should actually be active for `preset` given the user's
/// `reasoning` preference: always `false` for [`ModelPreset::Lite`] (0.8B
/// degrades with thinking on), otherwise follows `reasoning`.
pub fn effective_reasoning(preset: ModelPreset, reasoning: bool) -> bool {
    preset != ModelPreset::Lite && reasoning
}

/// Build the `llama-server` argument vector (pure, unit-tested).
pub fn llama_server_args(
    model: &Path,
    mmproj: Option<&Path>,
    port: u16,
    ngl: u32,
    ctx_size: u32,
) -> Vec<String> {
    let mut args = vec!["-m".to_owned(), model.display().to_string()];
    if let Some(mmproj) = mmproj {
        args.push("--mmproj".to_owned());
        args.push(mmproj.display().to_string());
        if ngl == 0 {
            args.push("--no-mmproj-offload".to_owned());
        }
    }
    args.extend([
        "--host".to_owned(),
        "127.0.0.1".to_owned(),
        "--port".to_owned(),
        port.to_string(),
        "-ngl".to_owned(),
        ngl.to_string(),
        "--ctx-size".to_owned(),
        ctx_size.to_string(),
    ]);
    args
}

/// Build the `llama-server` argument vector including explicit reasoning
/// flags: `--reasoning auto --reasoning-effort low --reasoning-budget 192`
/// when `reasoning` is true, or `--reasoning off` when false.
pub fn llama_server_args_with_reasoning(
    model: &Path,
    mmproj: Option<&Path>,
    port: u16,
    ngl: u32,
    ctx_size: u32,
    reasoning: bool,
) -> Vec<String> {
    let mut args = llama_server_args(model, mmproj, port, ngl, ctx_size);
    if reasoning {
        args.extend([
            "--reasoning".to_owned(),
            "auto".to_owned(),
            "--reasoning-effort".to_owned(),
            "low".to_owned(),
            "--reasoning-budget".to_owned(),
            REASONING_BUDGET_TOKENS.to_string(),
        ]);
    } else {
        args.extend(["--reasoning".to_owned(), "off".to_owned()]);
    }
    args
}

/// Build the `whisper-server` argument vector (pure, unit-tested).
pub fn whisper_server_args(model: &Path, port: u16, use_gpu: bool) -> Vec<String> {
    let mut args = vec![
        "-m".to_owned(),
        model.display().to_string(),
        "--host".to_owned(),
        "127.0.0.1".to_owned(),
        "--port".to_owned(),
        port.to_string(),
    ];
    if !use_gpu {
        args.push("--no-gpu".to_owned());
    }
    args
}

/// Parse the port out of an OpenAI-compatible base URL (pure); falls back
/// to `default_port` when the URL carries no explicit port.
pub fn port_from_base_url(url: &str, default_port: u16) -> u16 {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let authority = rest.split('/').next().unwrap_or(rest);
    authority
        .rsplit(':')
        .next()
        .and_then(|port| port.parse::<u16>().ok())
        .unwrap_or(default_port)
}

/// Full path of the preset's Whisper `.bin` artifact under `models_dir`,
/// the value `whisper-cli` needs via `-m` (pure — no filesystem access);
/// `None` when the preset bundles no Whisper artifact.
pub fn resolve_whisper_cli_model(preset: ModelPreset, models_dir: &Path) -> Option<String> {
    artifacts_for_preset(preset)
        .iter()
        .find(|artifact| artifact.kind == ArtifactKind::Whisper)
        .map(|artifact| models_dir.join(artifact.filename).display().to_string())
}

/// Resolve the `ModelPreset::Custom` GGML `.bin` STT model path
/// (pure — filesystem validation only): a blank/absent
/// `custom_whisper_model` yields `Ok(None)` so Custom text-only and
/// vision presets run without speech-to-text and STT startup is
/// skipped, while a configured path must exist on disk — a missing
/// file returns an actionable error pointing at Settings -> Local Models.
pub fn resolve_custom_whisper_path(cfg: &ManagedAiConfig) -> Result<Option<PathBuf>, String> {
    let raw_model = cfg.custom_whisper_model.as_deref().unwrap_or("").trim();
    if raw_model.is_empty() {
        return Ok(None);
    }
    let model = PathBuf::from(raw_model);
    if !model.is_file() {
        return Err(format!(
            "Custom STT model not found on disk: {} - fix or clear the path in Settings -> Local Models",
            model.display()
        ));
    }
    Ok(Some(model))
}

/// Resolve the concrete Whisper `.bin` path `whisper-cli` needs via
/// `-m` for the whole managed config (pure): `ModelPreset::Custom`
/// resolves and validates `custom_whisper_model` (`None` when blank —
/// no STT), curated presets resolve their bundled artifact under
/// `models_dir` via [`resolve_whisper_cli_model`].
pub fn resolve_whisper_cli_model_for(
    cfg: &ManagedAiConfig,
    models_dir: &Path,
) -> Result<Option<String>, String> {
    if cfg.preset == ModelPreset::Custom {
        return resolve_custom_whisper_path(cfg)
            .map(|path| path.map(|model| model.display().to_string()));
    }
    Ok(resolve_whisper_cli_model(cfg.preset, models_dir))
}

/// Resolve the `ModelPreset::Custom` `.gguf` paths (pure — filesystem
/// validation only, no downloads): the LLM model path is required, and
/// the vision projector is optional — a blank `custom_mmproj_model`
/// yields `None` so text-only GGUFs launch without `--mmproj` while a
/// configured projector yields `Some(path)` for vision GGUFs. Missing or
/// blank paths return actionable errors pointing at Settings -> Local Models.
pub fn resolve_custom_llm_paths(
    cfg: &ManagedAiConfig,
) -> Result<(PathBuf, Option<PathBuf>), String> {
    let raw_model = cfg.custom_llm_model.as_deref().unwrap_or("").trim();
    if raw_model.is_empty() {
        return Err(
            "Custom preset needs an LLM model path - pick a .gguf file in Settings -> Local Models"
                .to_owned(),
        );
    }
    let model = PathBuf::from(raw_model);
    if !model.is_file() {
        return Err(format!(
            "Custom LLM model not found on disk: {} - fix the path in Settings -> Local Models",
            model.display()
        ));
    }
    let raw_mmproj = cfg.custom_mmproj_model.as_deref().unwrap_or("").trim();
    let mmproj = if raw_mmproj.is_empty() {
        None
    } else {
        let mmproj = PathBuf::from(raw_mmproj);
        if !mmproj.is_file() {
            return Err(format!(
                "Custom vision projector not found on disk: {} - fix or clear the path in Settings -> Local Models",
                mmproj.display()
            ));
        }
        Some(mmproj)
    };
    Ok((model, mmproj))
}

/// `true` when [`resolve_custom_llm_paths`] succeeds for `cfg` — the
/// Custom readiness surfaced in [`ManagedAiSnapshot::custom_ready`].
pub fn custom_llm_ready(cfg: &ManagedAiConfig) -> bool {
    resolve_custom_llm_paths(cfg).is_ok()
}

/// Idle auto-unload timeout for engines when `keep_warm` is off.
pub const IDLE_UNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
/// How often the idle watcher checks engine staleness.
const IDLE_WATCHER_TICK: Duration = Duration::from_secs(10);
/// Health poll interval while an engine starts.
const HEALTH_POLL_INTERVAL: Duration = Duration::from_millis(500);
/// Max wall time spent waiting for a freshly spawned engine to answer.
const HEALTH_WAIT_TIMEOUT: Duration = Duration::from_secs(25);
/// Maximum bytes of engine stderr kept for fail-fast launch errors.
const STDERR_TAIL_LIMIT: usize = 2_000;
/// Context size requested from llama-server.
const DEFAULT_CTX_SIZE: u32 = 8_192;
/// Fallback llama-server port matching [`AiConfig::default()`].
const DEFAULT_LLM_PORT: u16 = 18_080;
/// Fallback whisper-server port matching [`AiConfig::default()`].
const DEFAULT_WHISPER_PORT: u16 = 18_178;

fn tier_label(tier: HardwareTier) -> &'static str {
    match tier {
        HardwareTier::UltraLowRam => "Ultra-low RAM",
        HardwareTier::Constrained => "Constrained",
        HardwareTier::TightVram => "Tight VRAM",
        HardwareTier::HighSpec => "High-spec",
    }
}

fn gpu_summary(hw: &SystemHardware) -> String {
    if hw.gpus.is_empty() {
        return "no GPU detected".to_owned();
    }
    hw.gpus
        .iter()
        .map(|gpu| {
            format!(
                "{} ({}, {} MB free{})",
                gpu.name,
                gpu.vendor,
                gpu.free_vram_mb,
                if gpu.integrated { ", integrated" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn preset_status(preset: ModelPreset, models_dir: &Path) -> PresetStatusSummary {
    let install = inspect_preset_install(preset, models_dir);
    PresetStatusSummary {
        preset_id: preset.id().to_owned(),
        label: preset.label().to_owned(),
        description: preset.description().to_owned(),
        installed_files: install.installed_files,
        total_files: install.total_files,
        total_size_mb: install.total_size_mb,
        installed_size_bytes: install.installed_size_bytes,
        ready: install.ready,
    }
}

/// Quality LLM filename retired when Quality moved from `Qwen3.5-2B-Q8_0`
/// to `Qwen3.5-4B-Q4_K_M`. Deleting the Quality preset sweeps a leftover
/// copy (mirrors [`LEGACY_LITE_LLM_FILENAME`]).
pub const LEGACY_QUALITY_LLM_FILENAME: &str = "Qwen3.5-2B-Q8_0.gguf";

/// Curated files to remove from `models_dir` when deleting `preset` (pure,
/// unit-tested): Lite deletion also sweeps the retired [`LEGACY_LITE_LLM_FILENAME`]
/// left over from the pre-Q6_K install, and Quality deletion sweeps the
/// retired [`LEGACY_QUALITY_LLM_FILENAME`] from the pre-4B install.
pub fn delete_plan(preset: ModelPreset, models_dir: &Path) -> Vec<PathBuf> {
    let mut plan = Vec::new();
    for artifact in artifacts_for_preset(preset) {
        let still_needed = [
            ModelPreset::Lite,
            ModelPreset::Balanced,
            ModelPreset::Quality,
        ]
        .into_iter()
        .any(|other| {
            other != preset
                && inspect_preset_install(other, models_dir).ready
                && artifacts_for_preset(other)
                    .iter()
                    .any(|a| a.filename == artifact.filename)
        });
        if !still_needed {
            plan.push(models_dir.join(artifact.filename));
        }
    }
    if preset == ModelPreset::Lite {
        plan.push(models_dir.join(LEGACY_LITE_LLM_FILENAME));
    }
    if preset == ModelPreset::Quality {
        plan.push(models_dir.join(LEGACY_QUALITY_LLM_FILENAME));
    }
    plan
}

/// Fingerprint of the configuration the live `llama-server` child was
/// launched with. A capture whose desired fingerprint differs restarts the
/// engine instead of reusing a warm-but-wrong server. Live `ngl` is
/// deliberately excluded: with [`ComputeTarget::Auto`] it fluctuates per
/// hardware probe, and such drift must never tear down a healthy engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningEngineConfig {
    /// Preset the engine loaded.
    pub preset: ModelPreset,
    /// Resolved `.gguf` model path passed as `-m`.
    pub llm_model: PathBuf,
    /// Vision projector `.gguf` passed as `--mmproj` (`None` = text-only).
    pub mmproj: Option<PathBuf>,
    /// Compute target the engine was launched with.
    pub compute_target: ComputeTarget,
    /// Effective reasoning flag (`--reasoning auto/off`).
    pub reasoning: bool,
    /// Resolved `llama-server` binary path.
    pub llama_bin: PathBuf,
}

/// Fingerprint of the configuration the live `whisper-server` child was
/// launched with — the Whisper counterpart of [`RunningEngineConfig`]. A
/// capture whose desired fingerprint differs (different STT model, port,
/// GPU flag, or binary) restarts the engine instead of reusing a
/// warm-but-wrong server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningWhisperConfig {
    /// Resolved `whisper-server` binary path.
    pub whisper_bin: PathBuf,
    /// Resolved whisper.cpp GGML `.bin` STT model passed as `-m`.
    pub model: PathBuf,
    /// Port the server was bound to.
    pub port: u16,
    /// GPU flag the engine was launched with (`--no-gpu` when `false`).
    pub use_gpu: bool,
}

/// RAII guard marking exactly one in-flight inference request. While any
/// guard is alive the idle watcher must not unload engines — a mid-inference
/// kill would abort the request. Dropping the guard decrements the count and
/// restarts the idle timer via [`IDLE_UNLOAD_TIMEOUT`].
pub struct InFlightGuard {
    inner: Arc<Mutex<SupervisorState>>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let mut st = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        st.in_flight_requests = st.in_flight_requests.saturating_sub(1);
        st.last_used = Some(Instant::now());
    }
}

/// RAII guard owning the single `download_preset` slot; releasing it on every
/// exit path lets a later call claim the slot again.
struct DownloadSlotGuard {
    inner: Arc<Mutex<SupervisorState>>,
}

impl Drop for DownloadSlotGuard {
    fn drop(&mut self) {
        let mut st = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        st.download_active = false;
    }
}

/// One-tick idle-watcher decision (pure, unit-tested).
#[derive(Debug, PartialEq, Eq)]
enum WatcherAction {
    /// `last_used` was cleared (engines stopped) or `keep_warm` was enabled:
    /// exit the watcher loop without killing anything.
    Exit,
    /// Idle timeout elapsed with no in-flight requests: unload the engines.
    Expire,
    /// Still within the idle window, or a request is in flight: keep waiting.
    Continue,
}

/// Pure decision behind [`AiSupervisor::spawn_idle_watcher`] for one tick:
/// `idle_for` is how long the engines have been unused (`None` after
/// [`AiSupervisor::stop_all`]), `keep_warm` mirrors the live config flag,
/// `in_flight_requests` counts requests holding the engines open, and
/// `unload_timeout` is the idle window in force ([`IDLE_UNLOAD_TIMEOUT`] in
/// production, shortened only by tests).
fn watcher_action(
    idle_for: Option<Duration>,
    keep_warm: bool,
    in_flight_requests: usize,
    unload_timeout: Duration,
) -> WatcherAction {
    match idle_for {
        None => WatcherAction::Exit,
        Some(_) if keep_warm => WatcherAction::Exit,
        Some(_) if in_flight_requests > 0 => WatcherAction::Continue,
        Some(elapsed) if elapsed >= unload_timeout => WatcherAction::Expire,
        Some(_) => WatcherAction::Continue,
    }
}

/// Mutable supervisor state behind one `Arc<Mutex<_>>` shared by all clones.
struct SupervisorState {
    llm_state: EngineRunState,
    whisper_state: EngineRunState,
    llm_child: Option<Child>,
    whisper_child: Option<Child>,
    /// Fingerprint the warm LLM engine was launched with (see [`RunningEngineConfig`]).
    llm_config: Option<RunningEngineConfig>,
    /// Fingerprint the warm Whisper engine was launched with (see [`RunningWhisperConfig`]).
    whisper_config: Option<RunningWhisperConfig>,
    last_used: Option<Instant>,
    /// Mirror of the latest [`ManagedAiConfig::keep_warm`]; lets a running
    /// idle watcher exit when the user flips the flag on mid-timer.
    keep_warm: bool,
    /// `true` while exactly one idle-watcher task is alive (no duplicate spawns).
    idle_watcher_running: bool,
    /// Idle-unload window in force: [`IDLE_UNLOAD_TIMEOUT`] in production,
    /// shortened only by tests so watcher races are observable in milliseconds.
    idle_unload_timeout: Duration,
    /// Wake handle of the idle watcher; [`AiSupervisor::set_keep_warm`]
    /// notifies it so enabling warmth stops the watcher immediately, and tests
    /// use it to drive a tick on demand.
    watcher_wake: Arc<Notify>,
    /// In-flight inference requests; engines are never killed while > 0.
    in_flight_requests: usize,
    /// `true` while `download_preset` owns the download slot (no concurrent installs).
    download_active: bool,
    download: Option<(String, DownloadProgress)>,
}

impl Default for SupervisorState {
    fn default() -> Self {
        Self {
            llm_state: EngineRunState::default(),
            whisper_state: EngineRunState::default(),
            llm_child: None,
            whisper_child: None,
            llm_config: None,
            whisper_config: None,
            last_used: None,
            keep_warm: false,
            idle_watcher_running: false,
            idle_unload_timeout: IDLE_UNLOAD_TIMEOUT,
            watcher_wake: Arc::new(Notify::new()),
            in_flight_requests: 0,
            download_active: false,
            download: None,
        }
    }
}

/// Cloneable handle owning managed `llama-server` / `whisper-server`
/// lifecycles and preset downloads. All state lives behind
/// `Arc<Mutex<SupervisorState>>`, so clones share one supervisor and
/// `live_download_progress` polls without blocking the UI frame loop.
#[derive(Clone, Default)]
pub struct AiSupervisor {
    inner: Arc<Mutex<SupervisorState>>,
}

impl std::fmt::Debug for AiSupervisor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (llm, whisper, downloading) = self
            .inner
            .lock()
            .map(|st| {
                (
                    st.llm_state.clone(),
                    st.whisper_state.clone(),
                    st.download.is_some(),
                )
            })
            .unwrap_or((EngineRunState::Idle, EngineRunState::Idle, false));
        f.debug_struct("AiSupervisor")
            .field("llm_state", &llm)
            .field("whisper_state", &whisper)
            .field("downloading", &downloading)
            .finish()
    }
}

impl AiSupervisor {
    /// Zero-IO constructor: no probe, download, or spawn happens here.
    pub fn new() -> Self {
        Self::default()
    }

    fn engine_states(&self) -> (EngineRunState, EngineRunState) {
        self.inner
            .lock()
            .map(|st| (st.llm_state.clone(), st.whisper_state.clone()))
            .unwrap_or((EngineRunState::Idle, EngineRunState::Idle))
    }

    fn llm_running(&self) -> bool {
        matches!(self.engine_states().0, EngineRunState::Running { .. })
    }

    fn whisper_running(&self) -> bool {
        matches!(self.engine_states().1, EngineRunState::Running { .. })
    }

    /// Mark the start of one inference request (an `llm::extract_capture` or
    /// STT call). The returned [`InFlightGuard`] decrements the count and
    /// re-arms the idle timer when dropped; while any guard is alive the idle
    /// watcher never unloads the engines.
    pub fn begin_inference(&self) -> InFlightGuard {
        let mut st = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        st.in_flight_requests += 1;
        st.last_used = Some(Instant::now());
        InFlightGuard {
            inner: Arc::clone(&self.inner),
        }
    }

    /// Live count of in-flight inference requests.
    pub fn in_flight_requests(&self) -> usize {
        self.inner
            .lock()
            .map(|st| st.in_flight_requests)
            .unwrap_or(0)
    }

    /// Claim the single idle-watcher slot: `Some(wake_handle)` only when the
    /// caller must spawn the watcher task, so repeated captures never leak
    /// watcher tasks. The wake handle ends the watcher's sleep when warmth is
    /// enabled or a decision is due.
    fn claim_watcher_slot(&self) -> Option<Arc<Notify>> {
        let mut st = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if st.idle_watcher_running {
            return None;
        }
        st.idle_watcher_running = true;
        Some(Arc::clone(&st.watcher_wake))
    }

    /// Mirror the settings `keep_warm` flag into the live supervisor.
    ///
    /// Enabling warmth wakes the running idle watcher so it exits on its next
    /// decision without killing anything — the user never has to run a capture
    /// first. Disabling warmth re-arms the watcher when engines are still
    /// loaded, so they unload after [`IDLE_UNLOAD_TIMEOUT`] again.
    pub fn set_keep_warm(&self, enabled: bool) {
        let rearm_watcher = {
            let mut st = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            st.keep_warm = enabled;
            if enabled {
                // Stop a ticking watcher at once instead of waiting for its
                // next 30s tick.
                st.watcher_wake.notify_one();
            }
            !enabled
                && st.last_used.is_some()
                && (matches!(st.llm_state, EngineRunState::Running { .. })
                    || matches!(st.whisper_state, EngineRunState::Running { .. }))
        };
        if rearm_watcher && tokio::runtime::Handle::try_current().is_ok() {
            self.spawn_idle_watcher();
        }
    }

    /// Live `keep_warm` mirror, so callers (Settings, tests) can confirm the
    /// supervisor picked up the latest [`ManagedAiConfig::keep_warm`].
    pub fn keep_warm_enabled(&self) -> bool {
        self.inner.lock().map(|st| st.keep_warm).unwrap_or(false)
    }

    /// Claim the single download slot (see [`AiSupervisor::download_preset`]);
    /// `None` when another download or engine install already owns it.
    fn try_claim_download_slot(&self) -> Option<DownloadSlotGuard> {
        let mut st = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if st.download_active {
            return None;
        }
        st.download_active = true;
        Some(DownloadSlotGuard {
            inner: Arc::clone(&self.inner),
        })
    }

    /// `true` when the warm LLM engine must be torn down before launching:
    /// its child already exited (`child.try_wait()` says so) or the stored
    /// [`RunningEngineConfig`] fingerprint differs from `desired`.
    fn llm_needs_restart(&self, desired: &RunningEngineConfig) -> bool {
        let mut st = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !matches!(st.llm_state, EngineRunState::Running { .. }) {
            return false;
        }
        match st.llm_child.as_mut() {
            None => true,
            Some(child) => match child.try_wait() {
                Ok(None) => st
                    .llm_config
                    .as_ref()
                    .is_none_or(|running| running != desired),
                Ok(Some(_)) | Err(_) => true,
            },
        }
    }

    /// Tear down only the LLM engine (config-change restart).
    async fn stop_llm(&self) {
        let child = {
            let mut st = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            st.llm_state = EngineRunState::Idle;
            st.llm_config = None;
            st.llm_child.take()
        };
        reap_child(child).await;
    }

    /// `true` when the warm `whisper-server` engine must be torn down before
    /// launching: its child already exited (`child.try_wait()` says so) or the
    /// stored [`RunningWhisperConfig`] fingerprint differs from `desired` —
    /// the same liveness/parity check [`AiSupervisor::llm_needs_restart`]
    /// applies to `llama-server`.
    fn whisper_needs_restart(&self, desired: &RunningWhisperConfig) -> bool {
        let mut st = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !matches!(st.whisper_state, EngineRunState::Running { .. }) {
            return false;
        }
        match st.whisper_child.as_mut() {
            None => true,
            Some(child) => match child.try_wait() {
                Ok(None) => st
                    .whisper_config
                    .as_ref()
                    .is_none_or(|running| running != desired),
                Ok(Some(_)) | Err(_) => true,
            },
        }
    }

    /// Probe live hardware, discover engine binaries, inspect all three
    /// curated presets in the default models directory, and report the
    /// current engine lifecycle states.
    pub async fn inspect_status(&self, cfg: &ManagedAiConfig) -> ManagedAiSnapshot {
        let hw = probe_hardware().await;
        let rec = recommend_hardware(&hw);
        let bins = discover_binaries(
            &default_bin_dir(),
            cfg.custom_llama_bin.as_deref(),
            cfg.custom_whisper_bin.as_deref(),
        );
        let models_dir = default_models_dir();
        let (llm_state, whisper_state) = self.engine_states();
        // A status refresh always mirrors the latest settings flag, so the
        // idle watcher agrees with `keep_warm` even without a capture.
        self.set_keep_warm(cfg.keep_warm);
        ManagedAiSnapshot {
            total_ram_mb: hw.total_ram_mb,
            available_ram_mb: hw.available_ram_mb,
            gpu_summary: gpu_summary(&hw),
            free_vram_mb: hw.best_free_vram_mb(),
            tier_label: tier_label(rec.tier).to_owned(),
            suggested_preset_id: rec.suggested_preset_id.to_owned(),
            recommendation_reason: rec.reason,
            llama_bin_found: bins.llama_server.is_some(),
            whisper_bin_found: bins.whisper_server.is_some() || bins.whisper_cli.is_some(),
            llm_state,
            whisper_state,
            presets: [
                ModelPreset::Lite,
                ModelPreset::Balanced,
                ModelPreset::Quality,
            ]
            .into_iter()
            .map(|preset| preset_status(preset, &models_dir))
            .collect(),
            custom_ready: custom_llm_ready(cfg),
        }
    }

    /// Launch the engines a capture needs and return the [`AiConfig`] the
    /// pipeline should use. In [`AiRuntimeMode::External`] the base config
    /// passes through untouched. Failures return `Err(message)` so the
    /// caller falls back to the plain base config (the pipeline then hits
    /// its offline chrono fallback).
    pub async fn ensure_engines_for_capture(
        &self,
        cfg: &ManagedAiConfig,
        base_ai_cfg: &AiConfig,
        needs_audio: bool,
    ) -> Result<AiConfig, String> {
        if cfg.mode == AiRuntimeMode::External {
            return Ok(base_ai_cfg.clone());
        }

        let models_dir = default_models_dir();
        let artifacts = artifacts_for_preset(cfg.preset);
        let (llm_path, mmproj_path) = if cfg.preset == ModelPreset::Custom {
            // Custom resolves user-supplied `.gguf` paths (text-only when
            // no vision projector is configured); no curated artifacts or
            // preset install inspection apply.
            resolve_custom_llm_paths(cfg)?
        } else {
            if artifacts.is_empty() {
                return Err(format!(
                    "preset '{}' has no curated model files — download a preset or switch the runtime mode",
                    cfg.preset.id()
                ));
            }
            let install = inspect_preset_install(cfg.preset, &models_dir);
            if !install.ready {
                return Err(format!(
                    "preset '{}' is incomplete: {} of {} files installed — download it first",
                    cfg.preset.label(),
                    install.installed_files,
                    install.total_files
                ));
            }
            // `present_llm_path` prefers the curated file but, for Lite,
            // still resolves an already-downloaded legacy Q4_K_M file so
            // existing installs keep launching after the Q6_K upgrade.
            let llm_path =
                present_llm_path(cfg.preset, &models_dir).ok_or("preset has no LLM artifact")?;
            let mmproj_name = artifacts
                .iter()
                .find(|a| a.kind == ArtifactKind::Mmproj)
                .map(|a| a.filename);
            (llm_path, mmproj_name.map(|name| models_dir.join(name)))
        };
        let bins = discover_binaries(
            &default_bin_dir(),
            cfg.custom_llama_bin.as_deref(),
            cfg.custom_whisper_bin.as_deref(),
        );
        // Custom validates the user-supplied GGML `.bin` STT model up
        // front: a missing file is an actionable error even before any
        // engine launches, a blank path means no STT (startup skipped).
        let custom_whisper = if cfg.preset == ModelPreset::Custom {
            resolve_custom_whisper_path(cfg)?
        } else {
            None
        };
        let llama_bin = bins
            .llama_server
            .ok_or("llama-server binary not found — install the runtime or set a custom path")?;

        let hw = probe_hardware().await;
        let rec = recommend_hardware(&hw);
        let ngl = resolve_ngl(cfg.compute_target, &hw);
        let use_gpu = ngl > 0;

        // Constrained tiers (Lite / UltraLowRam / TightVram) must not hold
        // both engines at once: tear Whisper down before launching the LLM.
        if rec.sequential_execution {
            self.stop_whisper().await;
        }

        let enable_reasoning = effective_reasoning(cfg.preset, cfg.reasoning);

        // Restart a warm engine whose child process has already exited or
        // whose launch fingerprint no longer matches the desired config
        // (preset/model, mmproj, compute target, reasoning, custom binary).
        let desired = RunningEngineConfig {
            preset: cfg.preset,
            llm_model: llm_path.clone(),
            mmproj: mmproj_path.clone(),
            compute_target: cfg.compute_target,
            reasoning: enable_reasoning,
            llama_bin: llama_bin.clone(),
        };
        if self.llm_needs_restart(&desired) {
            tracing::info!(
                preset = cfg.preset.id(),
                "restarting warm llama-server: child exited or config changed"
            );
            self.stop_llm().await;
        }

        if !self.llm_running() {
            let port = port_from_base_url(&base_ai_cfg.llm_base_url, DEFAULT_LLM_PORT);
            let args = llama_server_args_with_reasoning(
                &llm_path,
                mmproj_path.as_deref(),
                port,
                ngl,
                DEFAULT_CTX_SIZE,
                enable_reasoning,
            );
            let label = llm_path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| llm_path.display().to_string());
            if let Err(err) = self
                .launch_llm(&llama_bin, &args, &label, ngl, base_ai_cfg, &desired)
                .await
            {
                if ngl > 0 && is_gpu_oom_error(&err) {
                    tracing::warn!(
                        ngl,
                        "llama-server hit GPU OOM; retrying on CPU (-ngl 0 --no-mmproj-offload)"
                    );
                    let cpu_args = llama_server_args_with_reasoning(
                        &llm_path,
                        mmproj_path.as_deref(),
                        port,
                        0,
                        DEFAULT_CTX_SIZE,
                        enable_reasoning,
                    );
                    self.launch_llm(&llama_bin, &cpu_args, &label, 0, base_ai_cfg, &desired)
                        .await?;
                } else {
                    return Err(err);
                }
            }
        }

        let mut config = base_ai_cfg.clone();
        config.enable_thinking = enable_reasoning;
        if let Some(cli) = bins.whisper_cli {
            // whisper-cli offline transcription supersedes the HTTP server.
            config.whisper_cli_path = Some(cli.display().to_string());
            // whisper-cli loads the concrete `.bin` model file, not a bare
            // server model name: Custom resolves the validated user
            // `.bin` (already done above — blank means no STT model),
            // curated presets resolve their Whisper artifact to its full
            // path under the managed models dir.
            let cli_model = if cfg.preset == ModelPreset::Custom {
                custom_whisper
                    .as_ref()
                    .map(|model| model.display().to_string())
            } else {
                resolve_whisper_cli_model(cfg.preset, &models_dir)
            };
            if let Some(model_path) = cli_model {
                config.whisper_model = model_path;
            }
        } else if needs_audio {
            let whisper_bin = bins.whisper_server.ok_or(
                "whisper-server binary not found — install the runtime or set a custom path",
            )?;
            // Custom STT uses the validated user `.bin`; a blank
            // `custom_whisper_model` runs text-only/vision and skips STT
            // startup cleanly (no engine launched).
            let whisper_model = if cfg.preset == ModelPreset::Custom {
                custom_whisper.clone()
            } else {
                let whisper_name = artifacts
                    .iter()
                    .find(|a| a.kind == ArtifactKind::Whisper)
                    .map(|a| a.filename)
                    .ok_or("preset has no Whisper artifact")?;
                Some(models_dir.join(whisper_name))
            };
            if let Some(model_path) = whisper_model {
                let port = port_from_base_url(&base_ai_cfg.whisper_base_url, DEFAULT_WHISPER_PORT);
                // Launch fingerprint, mirrored exactly like `llama-server`:
                // a warm engine whose child died or whose model, port, GPU
                // flag, or binary changed is torn down before the relaunch.
                let desired_whisper = RunningWhisperConfig {
                    whisper_bin: whisper_bin.clone(),
                    model: model_path.clone(),
                    port,
                    use_gpu,
                };
                if self.whisper_needs_restart(&desired_whisper) {
                    tracing::info!(
                        "restarting warm whisper-server: child exited or config changed"
                    );
                    self.stop_whisper().await;
                }
                if !self.whisper_running() {
                    let args = whisper_server_args(&model_path, port, use_gpu);
                    let label = model_path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| model_path.display().to_string());
                    self.launch_whisper(&whisper_bin, &args, &label, base_ai_cfg, &desired_whisper)
                        .await?;
                }
            }
        }

        self.touch_last_used();
        // Mirror the live keep_warm flag (and re-arm or stop the idle watcher
        // to match) so a Settings toggle takes effect without another capture.
        self.set_keep_warm(cfg.keep_warm);
        Ok(config)
    }

    /// Kill every managed engine process and reset states to `Idle`.
    pub async fn stop_all(&self) {
        let (llm_child, whisper_child) = {
            let mut st = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            st.llm_state = EngineRunState::Idle;
            st.whisper_state = EngineRunState::Idle;
            st.last_used = None;
            st.llm_config = None;
            st.whisper_config = None;
            // `last_used = None` is the watcher's exit signal, but it only
            // takes effect on a wake: without this the task keeps sleeping
            // until its next `IDLE_WATCHER_TICK`, holding the slot.
            st.watcher_wake.notify_one();
            (st.llm_child.take(), st.whisper_child.take())
        };
        reap_child(llm_child).await;
        reap_child(whisper_child).await;
    }

    /// Tear down only the Whisper engine (sequential constrained mode).
    async fn stop_whisper(&self) {
        let child = {
            let mut st = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            st.whisper_state = EngineRunState::Idle;
            st.whisper_config = None;
            st.whisper_child.take()
        };
        reap_child(child).await;
    }

    /// Stream the missing artifacts of `preset` into the default models
    /// directory sequentially, storing the active `(artifact_name,
    /// DownloadProgress)` for live UI polling. Afterwards — when the
    /// preset bundles an LLM artifact but no `llama-server` is
    /// discovered, or a Whisper artifact but no `whisper-server`/
    /// `whisper-cli` is discovered (honouring `custom_llama_bin` /
    /// `custom_whisper_bin`, else the default bin dir) — automatically
    /// build the missing engine via [`AiSupervisor::install_llama_binaries`]
    /// (official GitHub release download) or
    /// [`AiSupervisor::install_whisper_binaries`] (cmake auto-build)
    /// through the same download slot, so the unified model+engine package keeps the live
    /// progress bar and cancel button working end to end.
    pub async fn download_preset(
        &self,
        preset: ModelPreset,
        custom_llama_bin: Option<&str>,
        custom_whisper_bin: Option<&str>,
    ) -> Result<(), String> {
        // Reject concurrent invocations: two overlapping package installs
        // would fight over the shared download slot and the engine installs.
        let _slot = self.try_claim_download_slot().ok_or_else(|| {
            "a preset download or engine install is already in progress".to_owned()
        })?;
        let models_dir = default_models_dir();
        std::fs::create_dir_all(&models_dir).map_err(|err| err.to_string())?;
        for artifact in artifacts_for_preset(preset) {
            let dest = models_dir.join(artifact.filename);
            if std::fs::metadata(&dest)
                .map(|meta| meta.is_file())
                .unwrap_or(false)
            {
                continue;
            }
            let progress = DownloadProgress::new();
            {
                let mut st = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                st.download = Some((artifact.display_name.to_owned(), progress.clone()));
            }
            let result = download_file(artifact.url, &dest, artifact.sha256, progress).await;
            {
                let mut st = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                st.download = None;
            }
            result.map_err(|err| err.to_string())?;
        }
        let bins = discover_binaries(&default_bin_dir(), custom_llama_bin, custom_whisper_bin);
        if preset_needs_llama_install(preset, bins.llama_server.is_some()) {
            let hw = probe_hardware().await;
            let has_gpu = !hw.gpus.is_empty() || hw.best_free_vram_mb() > 0;
            let progress = llama_step_progress();
            {
                let mut st = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                st.download = Some(("Installing llama.cpp engine…".to_owned(), progress.clone()));
            }
            let result = self.install_llama_binaries(&progress, has_gpu).await;
            {
                let mut st = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                st.download = None;
            }
            result?;
        }
        if preset_needs_whisper_install(
            preset,
            bins.whisper_server.is_some() || bins.whisper_cli.is_some(),
        ) {
            let progress = whisper_step_progress();
            {
                let mut st = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                st.download = Some(("Installing Whisper engine…".to_owned(), progress.clone()));
            }
            let result = self.install_whisper_binaries(&progress).await;
            {
                let mut st = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                st.download = None;
            }
            result?;
        }
        Ok(())
    }

    /// Request cooperative cancellation of the active download (if any).
    pub fn cancel_download(&self) {
        if let Ok(st) = self.inner.try_lock()
            && let Some((_, progress)) = st.download.as_ref()
        {
            progress.cancel();
        }
    }

    /// Delete every file belonging to `preset` from the models directory,
    /// keeping artifacts still needed by another installed preset (see
    /// [`delete_plan`]).
    pub async fn delete_preset(&self, preset: ModelPreset) -> Result<(), String> {
        let models_dir = default_models_dir();
        for path in delete_plan(preset, &models_dir) {
            delete_file(&path).await.map_err(|err| err.to_string())?;
        }
        Ok(())
    }

    /// Non-blocking live download poll: `(artifact label, fraction 0..=1)`,
    /// `None` when nothing is downloading or the lock is momentarily held.
    pub fn live_download_progress(&self) -> Option<(String, f32)> {
        let st = self.inner.try_lock().ok()?;
        let (label, progress) = st.download.as_ref()?;
        Some((label.clone(), progress.fraction()))
    }

    fn touch_last_used(&self) {
        let mut st = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        st.last_used = Some(Instant::now());
    }

    /// Lightweight background watcher: unloads engines once
    /// [`IDLE_UNLOAD_TIMEOUT`] has elapsed without another capture. Spawns at
    /// most one task at a time ([`AiSupervisor::claim_watcher_slot`]) and
    /// exits without killing whenever `last_used` is cleared (engines were
    /// stopped) or `keep_warm` is enabled; a tick with in-flight requests
    /// merely postpones the unload. [`AiSupervisor::set_keep_warm`] wakes the
    /// sleep early so a Settings toggle takes effect without a capture.
    fn spawn_idle_watcher(&self) {
        let Some(wake) = self.claim_watcher_slot() else {
            return;
        };
        let supervisor = self.clone();
        tokio::spawn(async move {
            let inner = Arc::clone(&supervisor.inner);
            loop {
                tokio::select! {
                    () = tokio::time::sleep(IDLE_WATCHER_TICK) => {}
                    () = wake.notified() => {}
                }
                // Decide *and* hand over the engines under one lock
                // acquisition: releasing it between `watcher_action` and the
                // Idle transition let `begin_inference` slip into the gap and
                // have its engines killed mid-request.
                let teardown = {
                    let mut st = inner
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    match watcher_action(
                        st.last_used.map(|last| last.elapsed()),
                        st.keep_warm,
                        st.in_flight_requests,
                        st.idle_unload_timeout,
                    ) {
                        WatcherAction::Continue => continue,
                        WatcherAction::Exit => {
                            st.idle_watcher_running = false;
                            break;
                        }
                        WatcherAction::Expire => {
                            st.idle_watcher_running = false;
                            st.llm_state = EngineRunState::Idle;
                            st.whisper_state = EngineRunState::Idle;
                            st.last_used = None;
                            st.llm_config = None;
                            st.whisper_config = None;
                            // Taking the children out of the state lets the
                            // lock go before the kill+wait below; holding it
                            // through the reap would block `begin_inference`
                            // for the whole engine shutdown.
                            (st.llm_child.take(), st.whisper_child.take())
                        }
                    }
                };
                // Reaping happens outside the lock so a slow engine exit never
                // blocks `begin_inference`, a launch, or a status poll.
                let (llm_child, whisper_child) = teardown;
                reap_child(llm_child).await;
                reap_child(whisper_child).await;
                break;
            }
        });
    }

    /// Advance a coarse engine step to `index`: bumps the shared step counter
    /// and relabels the live download slot so the UI shows the engine's steps.
    fn report_step(&self, step: &StepProgress, progress: &DownloadProgress, index: usize) {
        progress
            .downloaded_bytes
            .store(index as u64, Ordering::Relaxed);
        if let Ok(mut st) = self.inner.lock()
            && let Some((label, _)) = st.download.as_mut()
        {
            *label = step.label(index);
        }
    }

    /// Shared child-launch + readiness-wait routine for both managed engines.
    async fn launch_engine_child(
        &self,
        binary: &Path,
        args: &[String],
        want_llm: bool,
        engine_label: &str,
        base_ai_cfg: &AiConfig,
    ) -> Result<(Child, String), String> {
        let (mut child, stderr_tail) = spawn_engine(binary, args)?;
        match wait_engine_ready(
            base_ai_cfg,
            want_llm,
            &mut child,
            &stderr_tail,
            engine_label,
        )
        .await
        {
            EngineWait::Ready(detail) => Ok((child, detail)),
            EngineWait::Exited(detail) => Err(detail),
            EngineWait::TimedOut => {
                drop(child); // kill_on_drop reaps the unresponsive engine
                Err(format!(
                    "{engine_label} did not answer within {}s",
                    HEALTH_WAIT_TIMEOUT.as_secs()
                ))
            }
        }
    }

    async fn launch_llm(
        &self,
        binary: &Path,
        args: &[String],
        model_label: &str,
        ngl: u32,
        base_ai_cfg: &AiConfig,
        fingerprint: &RunningEngineConfig,
    ) -> Result<(), String> {
        {
            let mut st = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            st.llm_state = EngineRunState::Starting;
        }
        match self
            .launch_engine_child(binary, args, true, "llama-server", base_ai_cfg)
            .await
        {
            Ok((child, detail)) => {
                let mut st = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                st.llm_state = EngineRunState::Running {
                    label: format!("{model_label} ({detail})"),
                    ngl,
                };
                st.llm_config = Some(fingerprint.clone());
                if let Some(old) = st.llm_child.replace(child) {
                    drop(old);
                }
                Ok(())
            }
            Err(err) => {
                self.set_llm_error(err.clone());
                Err(err)
            }
        }
    }

    async fn launch_whisper(
        &self,
        binary: &Path,
        args: &[String],
        model_label: &str,
        base_ai_cfg: &AiConfig,
        fingerprint: &RunningWhisperConfig,
    ) -> Result<(), String> {
        {
            let mut st = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            st.whisper_state = EngineRunState::Starting;
        }
        match self
            .launch_engine_child(binary, args, false, "whisper-server", base_ai_cfg)
            .await
        {
            Ok((child, detail)) => {
                let mut st = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                st.whisper_state = EngineRunState::Running {
                    label: format!("{model_label} ({detail})"),
                    ngl: 0,
                };
                st.whisper_config = Some(fingerprint.clone());
                if let Some(old) = st.whisper_child.replace(child) {
                    drop(old);
                }
                Ok(())
            }
            Err(err) => {
                self.set_whisper_error(err.clone());
                Err(err)
            }
        }
    }

    fn set_llm_error(&self, message: String) {
        let mut st = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        st.llm_state = EngineRunState::Error(message);
    }

    fn set_whisper_error(&self, message: String) {
        let mut st = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        st.whisper_state = EngineRunState::Error(message);
    }
}

/// Unique temp directory per test tag.
#[cfg(test)]
pub(super) fn temp_test_dir(tag: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.subsec_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("essencia-{tag}-{}-{unique}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

/// Spawn a managed engine child: no stdin/stdout pipes, stderr piped into a
/// bounded tail buffer so an immediate crash (e.g. a missing
/// `libcudart.so.13`) can be reported fail-fast (Milestone C5). Killed when
/// dropped.
fn spawn_engine(binary: &Path, args: &[String]) -> Result<(Child, Arc<Mutex<String>>), String> {
    let mut command = tokio::process::Command::new(binary);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|err| format!("failed to spawn {}: {err}", binary.display()))?;
    let tail: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    if let Some(mut pipe) = child.stderr.take() {
        let sink = Arc::clone(&tail);
        tokio::spawn(async move {
            let mut chunk = [0_u8; 4096];
            loop {
                match tokio::io::AsyncReadExt::read(&mut pipe, &mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut held = sink.lock().unwrap_or_else(|p| p.into_inner());
                        held.push_str(&String::from_utf8_lossy(&chunk[..n]));
                        if held.len() > STDERR_TAIL_LIMIT {
                            let mut cut = held.len() - STDERR_TAIL_LIMIT;
                            while !held.is_char_boundary(cut) {
                                cut += 1;
                            }
                            held.drain(..cut);
                        }
                    }
                }
            }
        });
    }
    Ok((child, tail))
}

/// Send SIGTERM and reap a child if one exists.
async fn reap_child(child: Option<Child>) {
    if let Some(mut child) = child {
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
}

/// Outcome of waiting for a freshly spawned managed engine.
#[derive(Debug)]
enum EngineWait {
    /// The engine answered its health endpoint; carries the probe detail.
    Ready(String),
    /// The child exited before becoming ready; carries exit code plus the
    /// captured stderr tail.
    Exited(String),
    /// The wait budget ran out while the child stayed alive.
    TimedOut,
}

/// Poll the local health endpoints until the wanted engine answers, the wait
/// budget runs out, or the spawned child dies — e.g. a missing shared
/// library like `libcudart.so.13` — in which case the exit status and the
/// captured stderr are returned so the launch fails fast (Milestone C5).
async fn wait_engine_ready(
    config: &AiConfig,
    want_llm: bool,
    child: &mut Child,
    stderr_tail: &Mutex<String>,
    engine_label: &str,
) -> EngineWait {
    let polls = HEALTH_WAIT_TIMEOUT.as_millis() / HEALTH_POLL_INTERVAL.as_millis();
    for _ in 0..polls {
        if let Ok(Some(exit)) = child.try_wait() {
            // Let the stderr reader drain the final crash message first.
            tokio::time::sleep(Duration::from_millis(50)).await;
            let tail = stderr_tail
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .trim()
                .to_owned();
            return EngineWait::Exited(if tail.is_empty() {
                format!("{engine_label} exited ({exit}) without any stderr output")
            } else {
                format!("{engine_label} exited ({exit}): {tail}")
            });
        }
        let status = check_ai_health(config).await;
        if want_llm && status.llm_ok {
            return EngineWait::Ready(status.llm_detail);
        }
        if !want_llm && status.whisper_ok {
            return EngineWait::Ready(status.whisper_detail);
        }
        tokio::time::sleep(HEALTH_POLL_INTERVAL).await;
    }
    EngineWait::TimedOut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_progress_tracks_labels_counters_and_cancel() {
        const STEPS: &[&str] = &["fetch", "install"];
        let step = StepProgress::new("Test engine", STEPS, "Test cancelled");
        let progress = step.progress();
        assert_eq!(step.len(), 2);
        assert_eq!(progress.fraction(), 0.0);
        assert_eq!(step.label(0), "Test engine (fetch)");
        assert_eq!(step.label(1), "Test engine (install)");
        progress.total_bytes.store(99, Ordering::Relaxed);
        step.reset_total(&progress);
        assert_eq!(progress.total_bytes.load(Ordering::Relaxed), 2);
        assert!(step.cancelled(&progress).is_ok());
        progress.cancel();
        assert_eq!(step.cancelled(&progress), Err("Test cancelled".to_owned()));
    }

    #[test]
    fn report_step_updates_live_download_label() {
        const STEPS: &[&str] = &["fetch", "install"];
        let step = StepProgress::new("Test engine", STEPS, "Test cancelled");
        let supervisor = AiSupervisor::new();
        let progress = step.progress();
        {
            let mut st = supervisor.inner.lock().unwrap();
            st.download = Some(("initial".to_owned(), progress.clone()));
        }
        supervisor.report_step(&step, &progress, 1);
        assert_eq!(progress.downloaded_bytes.load(Ordering::Relaxed), 1);
        assert_eq!(
            supervisor.live_download_progress(),
            Some(("Test engine (install)".to_owned(), 0.5))
        );
    }

    fn hw(total_ram_mb: u64, available_ram_mb: u64, free_vram_mb: u64) -> SystemHardware {
        SystemHardware {
            total_ram_mb,
            available_ram_mb,
            gpus: if free_vram_mb > 0 {
                vec![crate::platform::hardware::GpuInfo {
                    name: "Test GPU".to_owned(),
                    vendor: "NVIDIA".to_owned(),
                    total_vram_mb: free_vram_mb + 4_000,
                    free_vram_mb,
                    integrated: false,
                }]
            } else {
                Vec::new()
            },
        }
    }

    #[test]
    fn effective_reasoning_forces_off_for_lite_and_follows_setting_otherwise() {
        assert!(!effective_reasoning(ModelPreset::Lite, true));
        assert!(!effective_reasoning(ModelPreset::Lite, false));
        assert!(effective_reasoning(ModelPreset::Balanced, true));
        assert!(!effective_reasoning(ModelPreset::Balanced, false));
        assert!(effective_reasoning(ModelPreset::Quality, true));
        assert!(effective_reasoning(ModelPreset::Custom, true));

        let on = llama_server_args_with_reasoning(
            Path::new("/models/qwen2b.gguf"),
            None,
            18080,
            99,
            4096,
            true,
        );
        assert!(on.windows(2).any(|w| w == ["--reasoning", "auto"]));
        assert!(on.windows(2).any(|w| w == ["--reasoning-effort", "low"]));
        assert!(on.windows(2).any(|w| w == ["--reasoning-budget", "192"]));

        let off = llama_server_args_with_reasoning(
            Path::new("/models/lite.gguf"),
            None,
            18080,
            0,
            4096,
            false,
        );
        assert!(off.windows(2).any(|w| w == ["--reasoning", "off"]));
        assert!(!off.iter().any(|a| a == "--reasoning-budget"));
    }

    #[test]
    fn resolve_ngl_pins_explicit_targets() {
        let roomy = hw(32_000, 20_000, 12_000);
        assert_eq!(resolve_ngl(ComputeTarget::CpuRam, &roomy), 0);
        let busy = hw(32_000, 20_000, 200);
        assert_eq!(resolve_ngl(ComputeTarget::GpuVram, &busy), 99);
    }

    #[test]
    fn resolve_ngl_auto_follows_live_vram() {
        // Plenty of live free VRAM: full offload.
        assert_eq!(
            resolve_ngl(ComputeTarget::Auto, &hw(16_000, 10_000, 12_000)),
            99
        );
        // Discrete GPU present but VRAM busy: CPU fallback (0), not 99.
        assert_eq!(
            resolve_ngl(ComputeTarget::Auto, &hw(16_000, 10_000, 200)),
            0
        );
        // No GPU at all: CPU inference.
        assert_eq!(resolve_ngl(ComputeTarget::Auto, &hw(16_000, 10_000, 0)), 0);
    }

    #[test]
    fn llama_server_args_are_exact() {
        let args = llama_server_args(
            Path::new("/models/gemma.gguf"),
            Some(Path::new("/models/mmproj.gguf")),
            18_080,
            99,
            8192,
        );
        assert_eq!(
            args,
            [
                "-m",
                "/models/gemma.gguf",
                "--mmproj",
                "/models/mmproj.gguf",
                "--host",
                "127.0.0.1",
                "--port",
                "18080",
                "-ngl",
                "99",
                "--ctx-size",
                "8192",
            ]
        );
        let no_mmproj = llama_server_args(Path::new("/models/lite.gguf"), None, 8081, 0, 4096);
        assert!(!no_mmproj.iter().any(|arg| arg == "--mmproj"));
        assert_eq!(no_mmproj.len(), 10);
    }

    #[test]
    fn whisper_server_args_toggle_gpu_flag() {
        let cpu = whisper_server_args(Path::new("/models/whisper.bin"), 18_178, false);
        assert_eq!(
            cpu,
            [
                "-m",
                "/models/whisper.bin",
                "--host",
                "127.0.0.1",
                "--port",
                "18178",
                "--no-gpu",
            ]
        );
        let gpu = whisper_server_args(Path::new("/models/whisper.bin"), 18_178, true);
        assert!(!gpu.iter().any(|arg| arg == "--no-gpu"));
    }

    #[test]
    fn resolve_whisper_cli_model_resolves_the_preset_bin_path() {
        // Managed mode hands whisper-cli the full .bin file, not a bare name.
        let models_dir = Path::new("/home/tester/.local/share/essencia/models");
        for preset in [
            ModelPreset::Lite,
            ModelPreset::Balanced,
            ModelPreset::Quality,
        ] {
            let expected = artifacts_for_preset(preset)
                .into_iter()
                .find(|artifact| artifact.kind == ArtifactKind::Whisper)
                .expect("curated presets bundle a Whisper artifact")
                .filename;
            let resolved =
                resolve_whisper_cli_model(preset, models_dir).expect("preset model path resolves");
            assert_eq!(resolved, models_dir.join(expected).display().to_string());
            assert!(
                resolved.ends_with(".bin"),
                "{preset:?} artifact must be a .bin file"
            );
        }
        assert_eq!(
            resolve_whisper_cli_model(ModelPreset::Custom, models_dir),
            None
        );
    }

    #[test]
    fn port_from_base_url_parses_or_defaults() {
        assert_eq!(
            port_from_base_url("http://127.0.0.1:18080/v1", 18_080),
            18_080
        );
        assert_eq!(port_from_base_url("http://127.0.0.1:9090/v1", 18_080), 9090);
        assert_eq!(port_from_base_url("http://localhost/v1", 18_080), 18_080);
        assert_eq!(port_from_base_url("http://127.0.0.1/v1", 18_178), 18_178);
    }

    #[test]
    fn runtime_mode_ids_round_trip() {
        assert_eq!(AiRuntimeMode::Managed.id(), "managed");
        assert_eq!(AiRuntimeMode::External.id(), "external");
        assert_eq!(AiRuntimeMode::from_id("external"), AiRuntimeMode::External);
        assert_eq!(AiRuntimeMode::from_id("??"), AiRuntimeMode::Managed);
        assert_eq!(AiRuntimeMode::Managed.label(), "Managed");
        assert_eq!(AiRuntimeMode::External.label(), "External");
    }

    #[test]
    fn managed_config_defaults_to_managed_balanced_auto() {
        let cfg = ManagedAiConfig::default();
        assert_eq!(cfg.mode, AiRuntimeMode::Managed);
        assert_eq!(cfg.preset, ModelPreset::Balanced);
        assert_eq!(cfg.compute_target, ComputeTarget::Auto);
        assert!(!cfg.keep_warm);
        assert!(
            !cfg.reasoning,
            "reasoning is opt-in (default off) on desktop"
        );
        assert_eq!(cfg.custom_llama_bin, None);
        assert_eq!(cfg.custom_whisper_bin, None);
    }

    #[test]
    fn idle_unload_timeout_is_two_minutes() {
        assert_eq!(IDLE_UNLOAD_TIMEOUT, Duration::from_secs(120));
    }

    #[test]
    fn gpu_summary_is_honest_when_empty() {
        assert_eq!(gpu_summary(&hw(8_000, 4_000, 0)), "no GPU detected");
        let one = gpu_summary(&hw(8_000, 4_000, 1_500));
        assert!(one.contains("Test GPU"));
        assert!(one.contains("1500 MB free"));
    }

    #[test]
    fn supervisor_starts_idle_and_cancels_without_download() {
        let supervisor = AiSupervisor::new();
        let (llm, whisper) = supervisor.engine_states();
        assert_eq!(llm, EngineRunState::Idle);
        assert_eq!(whisper, EngineRunState::Idle);
        assert!(supervisor.live_download_progress().is_none());
        supervisor.cancel_download(); // must be a silent no-op
        assert!(supervisor.live_download_progress().is_none());
    }

    #[test]
    fn supervisor_is_clone_send_sync() {
        fn assert_send_sync<T: Send + Sync + Clone>() {}
        assert_send_sync::<AiSupervisor>();
    }

    #[tokio::test]
    async fn stop_all_without_children_is_safe() {
        let supervisor = AiSupervisor::new();
        supervisor.stop_all().await;
        let (llm, whisper) = supervisor.engine_states();
        assert_eq!(llm, EngineRunState::Idle);
        assert_eq!(whisper, EngineRunState::Idle);
    }

    /// C5 fail-fast: a managed engine child that dies immediately (e.g. a
    /// missing `libcudart.so.13`) must surface its exit status and stderr
    /// tail instead of waiting out the health timeout. The health probes
    /// point at a closed port so the test never reaches the network.
    #[tokio::test]
    #[cfg(unix)] // spawns /bin/sh as the fake engine; no POSIX shell on Windows
    async fn wait_engine_ready_reports_early_exit_with_stderr() {
        let config = AiConfig {
            llm_base_url: "http://127.0.0.1:1".to_owned(),
            whisper_base_url: "http://127.0.0.1:1".to_owned(),
            ..AiConfig::default()
        };
        let (mut child, tail) = spawn_engine(
            Path::new("/bin/sh"),
            &[
                "-c".to_owned(),
                "echo 'libcudart.so.13: cannot open shared object file' >&2; exit 127".to_owned(),
            ],
        )
        .expect("spawn fake engine");
        let result = wait_engine_ready(&config, true, &mut child, &tail, "llama-server").await;
        match result {
            EngineWait::Exited(message) => {
                assert!(message.contains("llama-server exited"), "{message}");
                assert!(message.contains("libcudart.so.13"), "{message}");
            }
            other => panic!("expected Exited, got {other:?}"),
        }
    }

    #[test]
    fn custom_text_only_resolves_model_and_omits_mmproj() {
        let dir = temp_test_dir("custom-text");
        let model = dir.join("my-model.gguf");
        std::fs::write(&model, b"gguf").expect("write fake gguf");
        let cfg = ManagedAiConfig {
            preset: ModelPreset::Custom,
            custom_llm_model: Some(model.display().to_string()),
            ..ManagedAiConfig::default()
        };
        let (llm, mmproj) = resolve_custom_llm_paths(&cfg).expect("text-only custom resolves");
        assert_eq!(llm, model);
        assert_eq!(mmproj, None);
        assert!(custom_llm_ready(&cfg));
        let args = llama_server_args(
            &llm,
            mmproj.as_deref(),
            DEFAULT_LLM_PORT,
            0,
            DEFAULT_CTX_SIZE,
        );
        assert_eq!(args[0], "-m");
        assert_eq!(args[1], model.display().to_string());
        assert!(
            !args.iter().any(|arg| arg == "--mmproj"),
            "text-only models must launch without --mmproj"
        );
        std::fs::remove_dir_all(&dir).expect("clean temp dir");
    }

    #[test]
    fn custom_vision_passes_mmproj() {
        let dir = temp_test_dir("custom-vision");
        let model = dir.join("vision.gguf");
        let mmproj = dir.join("mmproj.gguf");
        std::fs::write(&model, b"gguf").expect("write model");
        std::fs::write(&mmproj, b"mmproj").expect("write mmproj");
        let cfg = ManagedAiConfig {
            preset: ModelPreset::Custom,
            custom_llm_model: Some(model.display().to_string()),
            custom_mmproj_model: Some(mmproj.display().to_string()),
            ..ManagedAiConfig::default()
        };
        let (llm, resolved) = resolve_custom_llm_paths(&cfg).expect("vision custom resolves");
        assert_eq!(llm, model);
        assert_eq!(resolved, Some(mmproj.clone()));
        assert!(custom_llm_ready(&cfg));
        let args = llama_server_args(
            &llm,
            resolved.as_deref(),
            DEFAULT_LLM_PORT,
            0,
            DEFAULT_CTX_SIZE,
        );
        let index = args
            .iter()
            .position(|arg| arg == "--mmproj")
            .expect("vision models must pass --mmproj");
        assert_eq!(args[index + 1], mmproj.display().to_string());
        assert!(args.iter().any(|arg| arg == "--no-mmproj-offload"));
        std::fs::remove_dir_all(&dir).expect("clean temp dir");
    }

    #[test]
    fn custom_missing_or_blank_paths_report_actionable_errors() {
        let dir = temp_test_dir("custom-missing");
        let model = dir.join("present.gguf");
        std::fs::write(&model, b"gguf").expect("write model");
        let missing = dir.join("gone.gguf");

        let blank = ManagedAiConfig {
            preset: ModelPreset::Custom,
            ..ManagedAiConfig::default()
        };
        let err = resolve_custom_llm_paths(&blank).expect_err("blank path must not resolve");
        assert!(err.contains("needs an LLM model path"), "{err}");
        assert!(!custom_llm_ready(&blank));

        let absent = ManagedAiConfig {
            preset: ModelPreset::Custom,
            custom_llm_model: Some(missing.display().to_string()),
            ..ManagedAiConfig::default()
        };
        let err = resolve_custom_llm_paths(&absent).expect_err("absent model must not resolve");
        assert!(err.contains("not found on disk"), "{err}");
        assert!(err.contains(&missing.display().to_string()), "{err}");

        let bad_mmproj = ManagedAiConfig {
            preset: ModelPreset::Custom,
            custom_llm_model: Some(model.display().to_string()),
            custom_mmproj_model: Some(missing.display().to_string()),
            ..ManagedAiConfig::default()
        };
        let err =
            resolve_custom_llm_paths(&bad_mmproj).expect_err("absent mmproj must not resolve");
        assert!(err.contains("vision projector"), "{err}");
        assert!(!custom_llm_ready(&bad_mmproj));

        // A blank-but-set projector alongside a valid model stays text-only.
        let text_only = ManagedAiConfig {
            custom_mmproj_model: Some("   ".to_owned()),
            ..bad_mmproj
        };
        let (_, mmproj) = resolve_custom_llm_paths(&text_only).expect("blank mmproj is text-only");
        assert_eq!(mmproj, None);
        assert!(custom_llm_ready(&text_only));
        std::fs::remove_dir_all(&dir).expect("clean temp dir");
    }

    #[test]
    fn custom_whisper_blank_skips_absent_errors_present_resolves() {
        let dir = temp_test_dir("custom-whisper");
        let model = dir.join("ggml-model.bin");
        std::fs::write(&model, b"ggml").expect("write fake ggml bin");
        let missing = dir.join("gone.bin");

        // Unset and blank-but-set paths both resolve to `None`: Custom
        // runs without STT and engine startup is skipped, not errored.
        let unset = ManagedAiConfig {
            preset: ModelPreset::Custom,
            ..ManagedAiConfig::default()
        };
        assert_eq!(resolve_custom_whisper_path(&unset), Ok(None));
        let blank = ManagedAiConfig {
            custom_whisper_model: Some("   ".to_owned()),
            ..unset.clone()
        };
        assert_eq!(resolve_custom_whisper_path(&blank), Ok(None));

        let absent = ManagedAiConfig {
            custom_whisper_model: Some(missing.display().to_string()),
            ..unset.clone()
        };
        let err = resolve_custom_whisper_path(&absent).expect_err("absent .bin must not resolve");
        assert!(err.contains("Custom STT model not found on disk"), "{err}");
        assert!(err.contains(&missing.display().to_string()), "{err}");
        assert!(err.contains("Settings -> Local Models"), "{err}");

        let present = ManagedAiConfig {
            custom_whisper_model: Some(model.display().to_string()),
            ..unset
        };
        assert_eq!(resolve_custom_whisper_path(&present), Ok(Some(model)));
        std::fs::remove_dir_all(&dir).expect("clean temp dir");
    }

    #[test]
    fn custom_whisper_server_args_pass_user_bin() {
        let dir = temp_test_dir("custom-whisper-args");
        let model = dir.join("distil-whisper.bin");
        std::fs::write(&model, b"ggml").expect("write fake ggml bin");
        let cfg = ManagedAiConfig {
            preset: ModelPreset::Custom,
            custom_whisper_model: Some(model.display().to_string()),
            ..ManagedAiConfig::default()
        };
        let resolved = resolve_custom_whisper_path(&cfg)
            .expect("present custom STT resolves")
            .expect("configured path yields a path");
        let args = whisper_server_args(&resolved, DEFAULT_WHISPER_PORT, false);
        assert_eq!(args[0], "-m");
        assert_eq!(args[1], model.display().to_string());
        assert!(args.iter().any(|arg| arg == "--host"));
        assert!(args.iter().any(|arg| arg == "--port"));
        assert!(args.iter().any(|arg| arg == "--no-gpu"));
        std::fs::remove_dir_all(&dir).expect("clean temp dir");
    }

    #[test]
    fn whisper_cli_model_resolution_covers_custom_and_curated() {
        let dir = temp_test_dir("whisper-cli-resolve");
        let models_dir = dir.join("models");
        std::fs::create_dir_all(&models_dir).expect("create models dir");
        let model = models_dir.join("my-whisper.bin");
        std::fs::write(&model, b"ggml").expect("write fake ggml bin");

        // Custom with a configured `.bin` hands whisper-cli the full path.
        let custom = ManagedAiConfig {
            preset: ModelPreset::Custom,
            custom_whisper_model: Some(model.display().to_string()),
            ..ManagedAiConfig::default()
        };
        assert_eq!(
            resolve_whisper_cli_model_for(&custom, &models_dir),
            Ok(Some(model.display().to_string()))
        );

        // Custom with a missing `.bin` surfaces the actionable error.
        let broken = ManagedAiConfig {
            custom_whisper_model: Some(dir.join("gone.bin").display().to_string()),
            ..custom.clone()
        };
        let err =
            resolve_whisper_cli_model_for(&broken, &models_dir).expect_err("missing file errors");
        assert!(err.contains("Custom STT model not found on disk"), "{err}");

        // Custom without STT resolves to `None` (no `-m` forwarded).
        let no_stt = ManagedAiConfig {
            custom_whisper_model: None,
            ..custom.clone()
        };
        assert_eq!(
            resolve_whisper_cli_model_for(&no_stt, &models_dir),
            Ok(None)
        );

        // Curated presets keep resolving their bundled artifact under the
        // managed models dir.
        let curated = ManagedAiConfig {
            preset: ModelPreset::Balanced,
            ..ManagedAiConfig::default()
        };
        let expected = artifacts_for_preset(ModelPreset::Balanced)
            .into_iter()
            .find(|artifact| artifact.kind == ArtifactKind::Whisper)
            .expect("Balanced bundles a Whisper artifact");
        assert_eq!(
            resolve_whisper_cli_model_for(&curated, &models_dir),
            Ok(Some(
                models_dir.join(expected.filename).display().to_string()
            ))
        );
        std::fs::remove_dir_all(&dir).expect("clean temp dir");
    }

    #[test]
    fn is_gpu_oom_error_detects_vulkan_and_kv_cache_oom_stderr() {
        let vulkan_stderr = "\
0.00.424.223 W common_fit_params: failed to fit params to free device memory: n_gpu_layers already set by user to 99, abort
ggml_vulkan: vk::Device::allocateMemory: ErrorOutOfDeviceMemory
0.00.731.216 E llama_init_from_model: failed to initialize the context: failed to allocate buffer for kv cache";
        assert!(is_gpu_oom_error(vulkan_stderr));
        assert!(is_gpu_oom_error(
            "failed to allocate CUDA0 buffer of size 100"
        ));
        assert!(!is_gpu_oom_error(
            "error loading model: file not found '/tmp/missing.gguf'"
        ));
    }

    #[test]
    fn idle_watcher_action_exits_on_stop_and_keep_warm_and_holds_for_in_flight() {
        // Engines stopped (`last_used` cleared) or warmth enabled: exit.
        assert_eq!(
            watcher_action(None, false, 0, IDLE_UNLOAD_TIMEOUT),
            WatcherAction::Exit
        );
        assert_eq!(
            watcher_action(Some(Duration::from_secs(300)), true, 0, IDLE_UNLOAD_TIMEOUT),
            WatcherAction::Exit
        );
        // Mid-inference must never be killed, even past the idle timeout.
        assert_eq!(
            watcher_action(
                Some(Duration::from_secs(300)),
                false,
                1,
                IDLE_UNLOAD_TIMEOUT
            ),
            WatcherAction::Continue
        );
        // Expire only once the idle window elapsed with nothing in flight.
        assert_eq!(
            watcher_action(Some(IDLE_UNLOAD_TIMEOUT), false, 0, IDLE_UNLOAD_TIMEOUT),
            WatcherAction::Expire
        );
        assert_eq!(
            watcher_action(Some(Duration::from_secs(60)), false, 0, IDLE_UNLOAD_TIMEOUT),
            WatcherAction::Continue
        );
    }

    #[test]
    fn in_flight_guard_counts_requests_and_rearms_the_idle_timer() {
        let supervisor = AiSupervisor::new();
        assert_eq!(supervisor.in_flight_requests(), 0);
        let first = supervisor.begin_inference();
        let second = supervisor.begin_inference();
        assert_eq!(supervisor.in_flight_requests(), 2);
        {
            let st = supervisor.inner.lock().unwrap();
            assert!(
                st.last_used.is_some(),
                "in-flight request touches last_used"
            );
        }
        drop(first);
        assert_eq!(supervisor.in_flight_requests(), 1);
        drop(second);
        assert_eq!(supervisor.in_flight_requests(), 0);
    }

    #[test]
    fn idle_watcher_slot_is_claimed_only_once() {
        let supervisor = AiSupervisor::new();
        assert!(
            supervisor.claim_watcher_slot().is_some(),
            "first spawn claims the slot"
        );
        assert!(
            supervisor.claim_watcher_slot().is_none(),
            "a second capture must not spawn a duplicate watcher"
        );
        {
            let mut st = supervisor.inner.lock().unwrap();
            st.idle_watcher_running = false; // the watcher releases the slot on exit
        }
        assert!(
            supervisor.claim_watcher_slot().is_some(),
            "the slot is reusable once the watcher exits"
        );
    }

    #[tokio::test]
    async fn download_slot_rejects_concurrent_calls_and_releases_on_exit() {
        let supervisor = AiSupervisor::new();
        let slot = supervisor
            .try_claim_download_slot()
            .expect("first download claims the slot");
        assert!(
            supervisor.try_claim_download_slot().is_none(),
            "a concurrent download_preset must be rejected"
        );
        drop(slot);
        assert!(
            supervisor.try_claim_download_slot().is_some(),
            "the slot is released when the download returns"
        );
    }

    fn sample_engine_config() -> RunningEngineConfig {
        RunningEngineConfig {
            preset: ModelPreset::Balanced,
            llm_model: PathBuf::from("/models/Qwen3.5-2B-Q4_K_M.gguf"),
            mmproj: Some(PathBuf::from("/models/mmproj-Qwen3.5-2B-F16.gguf")),
            compute_target: ComputeTarget::Auto,
            reasoning: true,
            llama_bin: PathBuf::from("/bin/llama-server"),
        }
    }

    #[test]
    fn running_engine_config_fingerprint_detects_config_changes() {
        let base = sample_engine_config();
        assert_eq!(base, base.clone());
        assert_ne!(
            base,
            RunningEngineConfig {
                preset: ModelPreset::Quality,
                ..base.clone()
            }
        );
        assert_ne!(
            base,
            RunningEngineConfig {
                llm_model: PathBuf::from("/models/Qwen3.5-4B-Q4_K_M.gguf"),
                ..base.clone()
            }
        );
        assert_ne!(
            base,
            RunningEngineConfig {
                mmproj: None,
                ..base.clone()
            }
        );
        assert_ne!(
            base,
            RunningEngineConfig {
                compute_target: ComputeTarget::CpuRam,
                ..base.clone()
            }
        );
        assert_ne!(
            base,
            RunningEngineConfig {
                reasoning: false,
                ..base.clone()
            }
        );
        assert_ne!(
            base.clone(),
            RunningEngineConfig {
                llama_bin: PathBuf::from("/opt/custom/llama-server"),
                ..base
            }
        );
    }

    #[tokio::test]
    #[cfg(unix)] // spawns /bin/sh as the fake engine; no POSIX shell on Windows
    async fn warm_llm_survives_while_child_lives_and_fingerprint_matches() {
        let supervisor = AiSupervisor::new();
        let desired = sample_engine_config();
        assert!(
            !supervisor.llm_needs_restart(&desired),
            "an idle supervisor never restarts"
        );

        let child = tokio::process::Command::new("/bin/sh")
            .args(["-c", "sleep 5"])
            .spawn()
            .expect("spawn live fake engine");
        {
            let mut st = supervisor.inner.lock().unwrap();
            st.llm_state = EngineRunState::Running {
                label: "fake".to_owned(),
                ngl: 0,
            };
            st.llm_config = Some(desired.clone());
            st.llm_child = Some(child);
        }
        assert!(
            !supervisor.llm_needs_restart(&desired),
            "a live child with the matching fingerprint stays warm"
        );
        let changed = RunningEngineConfig {
            compute_target: ComputeTarget::CpuRam,
            ..desired.clone()
        };
        assert!(
            supervisor.llm_needs_restart(&changed),
            "a config change must restart the warm engine"
        );
        supervisor.stop_llm().await;
    }

    #[tokio::test]
    #[cfg(unix)] // spawns /bin/sh as the fake engine; no POSIX shell on Windows
    async fn warm_llm_restarts_once_its_child_has_exited() {
        let supervisor = AiSupervisor::new();
        let desired = sample_engine_config();
        let child = tokio::process::Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .spawn()
            .expect("spawn exiting fake engine");
        {
            let mut st = supervisor.inner.lock().unwrap();
            st.llm_state = EngineRunState::Running {
                label: "fake".to_owned(),
                ngl: 0,
            };
            st.llm_config = Some(desired.clone());
            st.llm_child = Some(child);
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(
            supervisor.llm_needs_restart(&desired),
            "a dead child must restart even with the same fingerprint"
        );
        supervisor.stop_llm().await;
    }

    #[test]
    fn delete_plan_sweeps_retired_quality_file_and_curated_artifacts() {
        let dir = temp_test_dir("delete-plan");
        std::fs::write(dir.join("Qwen3.5-2B-Q4_K_M.gguf"), b"fake").expect("write q4");
        std::fs::write(dir.join("mmproj-Qwen3.5-2B-F16.gguf"), b"fake").expect("write mmproj");
        std::fs::write(dir.join("ggml-small-q5_1.bin"), b"fake").expect("write whisper small");
        std::fs::write(dir.join("Qwen3.5-4B-Q4_K_M.gguf"), b"fake").expect("write 4b");
        std::fs::write(dir.join("mmproj-Qwen3.5-4B-F16.gguf"), b"fake").expect("write 4b mmproj");
        std::fs::write(dir.join("ggml-large-v3-turbo-q8_0.bin"), b"fake")
            .expect("write whisper turbo");
        std::fs::write(dir.join(LEGACY_QUALITY_LLM_FILENAME), b"legacy").expect("write legacy q8");

        // Standard (2B) and Quality (4B) no longer share an mmproj: every
        // Balanced artifact is swept even with Quality installed.
        let plan = delete_plan(ModelPreset::Balanced, &dir);
        assert!(plan.contains(&dir.join("Qwen3.5-2B-Q4_K_M.gguf")));
        assert!(plan.contains(&dir.join("mmproj-Qwen3.5-2B-F16.gguf")));
        assert!(plan.contains(&dir.join("ggml-small-q5_1.bin")));

        // Quality deletion takes its own 4B artifacts plus the retired 2B-Q8_0.
        let plan = delete_plan(ModelPreset::Quality, &dir);
        assert!(plan.contains(&dir.join("Qwen3.5-4B-Q4_K_M.gguf")));
        assert!(plan.contains(&dir.join("mmproj-Qwen3.5-4B-F16.gguf")));
        assert!(plan.contains(&dir.join("ggml-large-v3-turbo-q8_0.bin")));
        assert!(plan.contains(&dir.join(LEGACY_QUALITY_LLM_FILENAME)));

        // Lite deletion also sweeps the retired legacy Q4_K_M file.
        std::fs::write(dir.join("Qwen3.5-0.8B-Q6_K.gguf"), b"fake").expect("write q6");
        std::fs::write(dir.join("mmproj-Qwen3.5-0.8B-F16.gguf"), b"fake")
            .expect("write 0.8b mmproj");
        std::fs::write(dir.join("ggml-base-q5_1.bin"), b"fake").expect("write whisper base");
        std::fs::write(dir.join(LEGACY_LITE_LLM_FILENAME), b"legacy").expect("write legacy");
        let plan = delete_plan(ModelPreset::Lite, &dir);
        assert!(plan.contains(&dir.join(LEGACY_LITE_LLM_FILENAME)));
        assert!(plan.contains(&dir.join("Qwen3.5-0.8B-Q6_K.gguf")));
        assert!(plan.contains(&dir.join("mmproj-Qwen3.5-0.8B-F16.gguf")));

        std::fs::remove_dir_all(&dir).expect("clean temp dir");
    }

    fn sample_whisper_config() -> RunningWhisperConfig {
        RunningWhisperConfig {
            whisper_bin: PathBuf::from("/usr/local/bin/whisper-server"),
            model: PathBuf::from("/models/ggml-small-q5_1.bin"),
            port: DEFAULT_WHISPER_PORT,
            use_gpu: false,
        }
    }

    #[test]
    fn running_whisper_config_fingerprint_detects_config_changes() {
        let base = sample_whisper_config();
        assert_eq!(base, base.clone());
        assert_ne!(
            base,
            RunningWhisperConfig {
                whisper_bin: PathBuf::from("/opt/custom/whisper-server"),
                ..base.clone()
            },
            "a custom whisper binary must restart the engine"
        );
        assert_ne!(
            base,
            RunningWhisperConfig {
                model: PathBuf::from("/models/ggml-large-v3-turbo-q8_0.bin"),
                ..base.clone()
            },
            "a different STT model must restart the engine"
        );
        assert_ne!(
            base,
            RunningWhisperConfig {
                port: DEFAULT_WHISPER_PORT + 1,
                ..base.clone()
            },
            "a different port must restart the engine"
        );
        assert_ne!(
            base.clone(),
            RunningWhisperConfig {
                use_gpu: true,
                ..base
            },
            "a GPU/CPU flip must restart the engine"
        );
    }

    #[tokio::test]
    #[cfg(unix)] // spawns /bin/sh as the fake engine; no POSIX shell on Windows
    async fn warm_whisper_survives_while_child_lives_and_fingerprint_matches() {
        let supervisor = AiSupervisor::new();
        let desired = sample_whisper_config();
        assert!(
            !supervisor.whisper_needs_restart(&desired),
            "an idle supervisor never restarts whisper"
        );

        let child = tokio::process::Command::new("/bin/sh")
            .args(["-c", "sleep 5"])
            .spawn()
            .expect("spawn live fake whisper-server");
        {
            let mut st = supervisor.inner.lock().unwrap();
            st.whisper_state = EngineRunState::Running {
                label: "fake".to_owned(),
                ngl: 0,
            };
            st.whisper_config = Some(desired.clone());
            st.whisper_child = Some(child);
        }
        assert!(
            !supervisor.whisper_needs_restart(&desired),
            "a live child with the matching fingerprint stays warm"
        );
        assert!(
            supervisor.whisper_needs_restart(&RunningWhisperConfig {
                use_gpu: true,
                ..desired.clone()
            }),
            "a whisper config change must restart the warm engine"
        );
        supervisor.stop_whisper().await;
        assert!(
            supervisor.inner.lock().unwrap().whisper_config.is_none(),
            "tearing whisper down clears its stored fingerprint, like stop_llm"
        );
    }

    #[tokio::test]
    #[cfg(unix)] // spawns /bin/sh as the fake engine; no POSIX shell on Windows
    async fn warm_whisper_restarts_once_its_child_has_exited() {
        let supervisor = AiSupervisor::new();
        let desired = sample_whisper_config();
        let child = tokio::process::Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .spawn()
            .expect("spawn exiting fake whisper-server");
        {
            let mut st = supervisor.inner.lock().unwrap();
            st.whisper_state = EngineRunState::Running {
                label: "fake".to_owned(),
                ngl: 0,
            };
            st.whisper_config = Some(desired.clone());
            st.whisper_child = Some(child);
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(
            supervisor.whisper_needs_restart(&desired),
            "a dead whisper child must restart even with the same fingerprint"
        );
        supervisor.stop_whisper().await;
    }

    #[tokio::test]
    async fn keep_warm_enabled_never_unloads_warm_engines_on_a_tick() {
        let supervisor = AiSupervisor::new();
        {
            let mut st = supervisor.inner.lock().unwrap();
            st.llm_state = EngineRunState::Running {
                label: "fake".to_owned(),
                ngl: 0,
            };
            st.last_used = Some(Instant::now());
            st.idle_unload_timeout = Duration::from_millis(0);
        }
        supervisor.spawn_idle_watcher();
        let wake = Arc::clone(&supervisor.inner.lock().unwrap().watcher_wake);

        supervisor.set_keep_warm(true);
        wake.notify_one();

        tokio::time::sleep(Duration::from_millis(200)).await;
        let st = supervisor.inner.lock().unwrap();
        assert!(!st.idle_watcher_running, "warmth releases the watcher slot");
        assert!(
            matches!(st.llm_state, EngineRunState::Running { .. }),
            "an enabled keep_warm toggle must never unload the engines"
        );
    }

    #[tokio::test]
    async fn enabling_keep_warm_stops_a_ticking_watcher_without_waiting_for_a_capture() {
        let supervisor = AiSupervisor::new();
        {
            let mut st = supervisor.inner.lock().unwrap();
            st.llm_state = EngineRunState::Running {
                label: "fake".to_owned(),
                ngl: 0,
            };
            st.keep_warm = false;
            st.last_used = Some(Instant::now());
        }
        supervisor.spawn_idle_watcher();
        assert!(
            supervisor.inner.lock().unwrap().idle_watcher_running,
            "the idle watcher is ticking before the toggle"
        );

        supervisor.set_keep_warm(true);

        let started = Instant::now();
        while supervisor.inner.lock().unwrap().idle_watcher_running {
            assert!(
                started.elapsed() < IDLE_WATCHER_TICK / 2,
                "toggling keep_warm on must stop the running watcher at once, \
                 not only when the next capture mirrors the flag"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let st = supervisor.inner.lock().unwrap();
        assert!(st.keep_warm, "the live flag mirrors the settings toggle");
        assert!(
            matches!(st.llm_state, EngineRunState::Running { .. }),
            "the stopped watcher must leave the warm engine loaded"
        );
    }

    #[tokio::test]
    async fn stop_all_wakes_the_idle_watcher_instead_of_parking_it_for_a_tick() {
        let supervisor = AiSupervisor::new();
        {
            let mut st = supervisor.inner.lock().unwrap();
            st.llm_state = EngineRunState::Running {
                label: "fake".to_owned(),
                ngl: 0,
            };
            st.keep_warm = false;
            st.last_used = Some(Instant::now());
            // Far-off idle window: only an explicit wake can end this tick.
            st.idle_unload_timeout = Duration::from_secs(3_600);
        }
        supervisor.spawn_idle_watcher();
        assert!(
            supervisor.inner.lock().unwrap().idle_watcher_running,
            "the idle watcher is ticking before stop_all"
        );

        supervisor.stop_all().await;

        let started = Instant::now();
        while supervisor.inner.lock().unwrap().idle_watcher_running {
            assert!(
                started.elapsed() < IDLE_WATCHER_TICK / 2,
                "stop_all must wake the sleeping watcher at once instead of \
                 leaving it parked until the next {IDLE_WATCHER_TICK:?} tick"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let st = supervisor.inner.lock().unwrap();
        assert!(
            st.last_used.is_none(),
            "stop_all clears the idle timestamp the watcher reads"
        );
        assert!(
            matches!(st.llm_state, EngineRunState::Idle),
            "stop_all leaves every engine Idle"
        );
    }

    #[tokio::test]
    async fn disabling_keep_warm_rearms_the_idle_watcher_for_warm_engines() {
        let supervisor = AiSupervisor::new();
        {
            let mut st = supervisor.inner.lock().unwrap();
            st.llm_state = EngineRunState::Running {
                label: "fake".to_owned(),
                ngl: 0,
            };
            st.keep_warm = true;
            st.last_used = Some(Instant::now());
        }
        supervisor.set_keep_warm(false);
        assert!(
            supervisor.inner.lock().unwrap().idle_watcher_running,
            "un-warming a live engine needs a watcher again, without a capture"
        );
    }

    #[tokio::test]
    async fn disabling_keep_warm_without_warm_engines_starts_no_watcher() {
        let supervisor = AiSupervisor::new();
        supervisor.set_keep_warm(false);
        let st = supervisor.inner.lock().unwrap();
        assert!(!st.keep_warm);
        assert!(
            !st.idle_watcher_running,
            "nothing is loaded, so there is nothing to unload: no watcher"
        );
    }

    /// Holding the state lock across `watcher_action` and child extraction
    /// guarantees `begin_inference()` and watcher expiry never interleave into
    /// a torn state (`Running` with `None` children): an active `InFlightGuard`
    /// postpones expiry and keeps the live child running, while once dropped,
    /// expiry transitions states to `Idle` in the exact lock step that takes
    /// the child out for reaping.
    #[tokio::test]
    #[cfg(unix)] // spawns /bin/sh as the fake engine; no POSIX shell on Windows
    async fn idle_watcher_holds_lock_across_expiry_decision_and_child_extraction() {
        let supervisor = AiSupervisor::new();
        let child = tokio::process::Command::new("/bin/sh")
            .args(["-c", "trap '' TERM; sleep 0.5"])
            .spawn()
            .expect("spawn fake engine");
        {
            let mut st = supervisor.inner.lock().unwrap();
            st.llm_state = EngineRunState::Running {
                label: "fake".to_owned(),
                ngl: 0,
            };
            st.whisper_state = EngineRunState::Running {
                label: "fake".to_owned(),
                ngl: 0,
            };
            st.llm_config = Some(sample_engine_config());
            st.llm_child = Some(child);
            st.last_used = Some(Instant::now());
            st.idle_unload_timeout = Duration::ZERO;
        }

        let guard = supervisor.begin_inference();
        supervisor.spawn_idle_watcher();
        let wake = Arc::clone(&supervisor.inner.lock().unwrap().watcher_wake);
        wake.notify_one();
        tokio::time::sleep(Duration::from_millis(40)).await;

        {
            let st = supervisor.inner.lock().unwrap();
            assert_eq!(st.in_flight_requests, 1);
            assert!(st.idle_watcher_running);
            assert!(matches!(st.llm_state, EngineRunState::Running { .. }));
            assert!(st.llm_child.is_some());
        }

        drop(guard);
        wake.notify_one();
        let started = Instant::now();
        while supervisor.inner.lock().unwrap().idle_watcher_running {
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "watcher must expire and release slot once idle and no longer in flight"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let st = supervisor.inner.lock().unwrap();
        assert_eq!(st.llm_state, EngineRunState::Idle);
        assert_eq!(st.whisper_state, EngineRunState::Idle);
        assert!(st.last_used.is_none());
        assert!(st.llm_child.is_none());
        assert!(st.llm_config.is_none());
        assert!(st.whisper_config.is_none());
    }
}
