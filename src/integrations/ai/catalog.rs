//! Curated local-model catalog: three install presets, compute targets,
//! preset download-status inspection, engine-binary discovery, and upstream
//! runtime release descriptors.
//!
//! Strict isolation: this module never imports the platform, UI,
//! application, service, or persistence layers — callers pass the models
//! and bin directories in explicitly.

use std::path::{Path, PathBuf};

/// Curated model preset tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelPreset {
    /// Small text model + base Whisper (~904 MB total, Q6_K since ADR-0098).
    Lite,
    /// Qwen 3.5 2B Q4_K_M + fp16 vision projector + Whisper small (~2.1 GB).
    Balanced,
    /// Qwen 3.5 4B Q4_K_M + fp16 vision projector + Whisper turbo Q8 (~4.25 GB).
    Quality,
    /// Nothing curated: the user supplies model paths or URLs manually.
    Custom,
}

impl ModelPreset {
    /// Stable catalog id used in recommendations and persistence.
    pub fn id(self) -> &'static str {
        match self {
            Self::Lite => "lite",
            Self::Balanced => "balanced",
            Self::Quality => "quality",
            Self::Custom => "custom",
        }
    }

    /// Map a catalog id back to a preset; unknown ids become [`ModelPreset::Custom`].
    pub fn from_id(id: &str) -> Self {
        match id {
            "lite" => Self::Lite,
            "balanced" | "standard" => Self::Balanced,
            "quality" => Self::Quality,
            _ => Self::Custom,
        }
    }

    /// Short display label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Lite => "Lite",
            Self::Balanced => "Standard",
            Self::Quality => "Quality",
            Self::Custom => "Custom",
        }
    }

    /// One-line description for the settings UI.
    pub fn description(self) -> &'static str {
        match self {
            Self::Lite => "Qwen 3.5 0.8B Q6_K + Whisper base — runs on 4 GB machines",
            Self::Balanced => "Qwen 3.5 2B Q4_K_M + vision + Whisper small",
            Self::Quality => {
                "Qwen 3.5 4B Q4_K_M + vision + Whisper turbo Q8 — ~4.25 GB, 8 GB+ VRAM"
            }
            Self::Custom => "Bring your own model files or URLs",
        }
    }
}

/// Where inference should run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComputeTarget {
    /// Decide from the hardware probe (`recommend_hardware`).
    Auto,
    /// CPU/RAM inference (`-ngl 0`).
    CpuRam,
    /// GPU VRAM offload.
    GpuVram,
}

impl ComputeTarget {
    /// Stable id.
    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::CpuRam => "cpu",
            Self::GpuVram => "gpu",
        }
    }

    /// Map an id back, defaulting to [`ComputeTarget::Auto`].
    pub fn from_id(id: &str) -> Self {
        match id {
            "cpu" => Self::CpuRam,
            "gpu" => Self::GpuVram,
            _ => Self::Auto,
        }
    }

    /// Short display label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::CpuRam => "CPU / RAM",
            Self::GpuVram => "GPU VRAM",
        }
    }
}

/// Active source for speaker diarization models (Desktop ADR-0011 /
/// Mobile ADR-0112 Pass 1.7): the downloaded built-in ONNX pair or
/// user-selected custom ONNX files (with per-slot built-in fallback).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiarizationModelMode {
    /// Downloaded Pyannote 3.0 + WeSpeaker ResNet34-LM pair.
    #[default]
    BuiltIn,
    /// User-selected ONNX paths falling back per slot to built-ins.
    Custom,
}

impl DiarizationModelMode {
    /// Stable settings id used in SQLite persistence.
    pub fn id(self) -> &'static str {
        match self {
            Self::BuiltIn => "built_in",
            Self::Custom => "custom",
        }
    }

    /// Map a settings id back; unknown ids become [`DiarizationModelMode::BuiltIn`].
    pub fn from_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "custom" => Self::Custom,
            _ => Self::BuiltIn,
        }
    }

    /// Short display label.
    pub fn label(self) -> &'static str {
        match self {
            Self::BuiltIn => "Built-in",
            Self::Custom => "Custom",
        }
    }
}

/// Artifact role inside a preset install.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactKind {
    /// LLM/MLA GGUF weights.
    Llm,
    /// Vision projector mmproj GGUF.
    Mmproj,
    /// Whisper.cpp ggml model binary.
    Whisper,
    /// Standalone opt-in speaker diarization ONNX models (ADR-0011).
    Diarization,
    /// Engine runtime executable.
    Binary,
}

/// One downloadable file belonging to a curated preset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelArtifact {
    /// Stable artifact id.
    pub id: &'static str,
    /// Display name for the UI.
    pub display_name: &'static str,
    /// Destination filename inside the models directory.
    pub filename: &'static str,
    /// Download URL.
    pub url: &'static str,
    /// Nominal size in MB (from the upstream listing).
    pub size_mb: u64,
    /// Expected SHA-256 hex digest when known; `None` skips verification.
    pub sha256: Option<&'static str>,
    /// Artifact role.
    pub kind: ArtifactKind,
}

/// Nominal size and SHA-256 of the Qwen 3.5 0.8B vision projector in bytes,
/// taken from the upstream Hugging Face listing (`mmproj-F16.gguf`) — identical
/// to mobile's `ModelCatalog.kt`.
const QWEN_MMPROJ_BYTES: u64 = 204_987_232;
const QWEN_MMPROJ_SHA256: &str = "56e4c6cfe73b0c82e3e82bc518d7591997e61d81f723fc41a586f4fa69ea2453";

/// Lite text-model size in bytes and SHA-256 for `Qwen3.5-0.8B-Q6_K.gguf`,
/// from the upstream `unsloth/Qwen3.5-0.8B-GGUF` listing (same verified
/// record as mobile's catalog v3, ADR-0098: Q6_K is the bench-best Lite
/// quant at 24.3/35 with the rules-only Prompt v5).
const QWEN_Q6_BYTES: u64 = 639_029_504;
const QWEN_Q6_SHA256: &str = "8408c5c222111cec253682b49eece2a02ed641ded68490001ec4ee160e71098e";

/// Standard pack (`ModelPreset::Balanced`) verified sizes and SHA-256s —
/// identical to mobile's `ModelCatalog.kt` Standard pack (`Qwen 3.5 2B Q4_K_M`
/// + `mmproj-Qwen3.5-2B-F16.gguf` + `ggml-small-q5_1.bin`).
const QWEN_2B_Q4_BYTES: u64 = 1_280_835_840;
const QWEN_2B_Q4_SHA256: &str = "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223";
const QWEN_2B_MMPROJ_BYTES: u64 = 668_227_264;
const QWEN_2B_MMPROJ_SHA256: &str =
    "7035e9cb8d7c6a9681d07eef9a364783e86ea4cd73faab2eabb4f43a101830c7";
const WHISPER_SMALL_Q5_BYTES: u64 = 190_085_487;
const WHISPER_SMALL_Q5_SHA256: &str =
    "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb";
const WHISPER_BASE_Q5_SHA256: &str =
    "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898";

/// Quality pack (`ModelPreset::Quality`) verified sizes and SHA-256s —
/// `Qwen 3.5 4B Q4_K_M` + `mmproj-F16.gguf` + `ggml-large-v3-turbo-q8_0.bin`
/// (~4.25 GB total, 8 GB+ VRAM recommended).
const QWEN_4B_Q4_BYTES: u64 = 2_740_937_888;
const QWEN_4B_Q4_SHA256: &str = "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4";
const QWEN_4B_MMPROJ_BYTES: u64 = 672_423_616;
const QWEN_4B_MMPROJ_SHA256: &str =
    "cd88edcf8d031894960bb0c9c5b9b7e1fea6ebee02b9f7ce925a00d12891f864";

/// Standalone opt-in speaker diarization model pack (Desktop ADR-0011 /
/// Mobile ADR-0112) — verified live upstream bytes on 2026-12-30. Never part
/// of `artifacts_for_preset`.
pub const DIARIZATION_SEG_ID: &str = "diarization-pyannote-seg-3";
pub const DIARIZATION_SEG_FILENAME: &str = "sherpa-onnx-pyannote-segmentation-3-0.onnx";
pub const DIARIZATION_SEG_URL: &str = "https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0/resolve/main/model.onnx";
pub const DIARIZATION_SEG_BYTES: u64 = 5_992_913;
pub const DIARIZATION_SEG_SHA256: &str =
    "220ad67ca923bef2fa91f2390c786097bf305bceb5e261d4af67b38e938e1079";

pub const DIARIZATION_EMB_ID: &str = "diarization-wespeaker-resnet34";
pub const DIARIZATION_EMB_FILENAME: &str = "wespeaker_en_voxceleb_resnet34_LM.onnx";
pub const DIARIZATION_EMB_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/wespeaker_en_voxceleb_resnet34_LM.onnx";
pub const DIARIZATION_EMB_BYTES: u64 = 26_530_589;
pub const DIARIZATION_EMB_SHA256: &str =
    "ce2c5db3fb2c438f1d58de35577c951bc27ea0d41ef74968de4a480a1a59e39b";

pub const DIARIZATION_TOTAL_BYTES: u64 = DIARIZATION_SEG_BYTES + DIARIZATION_EMB_BYTES;

/// Standalone opt-in speaker diarization artifacts (never part of any preset).
pub fn diarization_artifacts() -> Vec<ModelArtifact> {
    vec![
        ModelArtifact {
            id: DIARIZATION_SEG_ID,
            display_name: "Pyannote Segmentation 3.0 (ONNX)",
            filename: DIARIZATION_SEG_FILENAME,
            url: DIARIZATION_SEG_URL,
            size_mb: DIARIZATION_SEG_BYTES.div_ceil(1_048_576),
            sha256: Some(DIARIZATION_SEG_SHA256),
            kind: ArtifactKind::Diarization,
        },
        ModelArtifact {
            id: DIARIZATION_EMB_ID,
            display_name: "WeSpeaker ResNet34-LM (ONNX)",
            filename: DIARIZATION_EMB_FILENAME,
            url: DIARIZATION_EMB_URL,
            size_mb: DIARIZATION_EMB_BYTES.div_ceil(1_048_576),
            sha256: Some(DIARIZATION_EMB_SHA256),
            kind: ArtifactKind::Diarization,
        },
    ]
}

/// Destination paths `(segmentation_onnx, embedding_onnx)` under `models_dir`.
pub fn diarization_model_paths(models_dir: &Path) -> (PathBuf, PathBuf) {
    (
        models_dir.join(DIARIZATION_SEG_FILENAME),
        models_dir.join(DIARIZATION_EMB_FILENAME),
    )
}

/// True when both speaker diarization ONNX models are present and non-empty.
pub fn diarization_models_installed(models_dir: &Path) -> bool {
    let (seg, emb) = diarization_model_paths(models_dir);
    [seg, emb].iter().all(|path| {
        std::fs::metadata(path)
            .map(|meta| meta.is_file() && meta.len() > 0)
            .unwrap_or(false)
    })
}

/// Removes both speaker diarization ONNX files (and any `.part` staging files).
pub fn delete_diarization_models(models_dir: &Path) -> Result<(), std::io::Error> {
    let (seg, emb) = diarization_model_paths(models_dir);
    for path in [seg, emb] {
        for candidate in [
            path.clone(),
            PathBuf::from(format!("{}.part", path.display())),
        ] {
            match std::fs::remove_file(&candidate) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
    }
    Ok(())
}

/// Lite LLM filename retired when Lite moved from Q4_K_M to Q6_K. An
/// already-downloaded copy is still recognized (see
/// [`inspect_preset_install`] / [`present_llm_path`]) so existing Lite
/// installs keep working until the user re-downloads the preset.
pub const LEGACY_LITE_LLM_FILENAME: &str = "Qwen3.5-0.8B-Q4_K_M.gguf";

/// Curated artifacts for a preset ([`ModelPreset::Custom`] yields none).
pub fn artifacts_for_preset(preset: ModelPreset) -> Vec<ModelArtifact> {
    match preset {
        ModelPreset::Lite => vec![
            ModelArtifact {
                id: "qwen3.5-0.8b-q6",
                display_name: "Qwen 3.5 0.8B Q6_K",
                filename: "Qwen3.5-0.8B-Q6_K.gguf",
                url: "https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/main/Qwen3.5-0.8B-Q6_K.gguf",
                size_mb: QWEN_Q6_BYTES.div_ceil(1_048_576),
                sha256: Some(QWEN_Q6_SHA256),
                kind: ArtifactKind::Llm,
            },
            ModelArtifact {
                id: "qwen3.5-0.8b-mmproj-f16",
                display_name: "Qwen 3.5 0.8B vision projector (fp16)",
                filename: "mmproj-Qwen3.5-0.8B-F16.gguf",
                url: "https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/main/mmproj-F16.gguf",
                size_mb: QWEN_MMPROJ_BYTES.div_ceil(1_048_576),
                sha256: Some(QWEN_MMPROJ_SHA256),
                kind: ArtifactKind::Mmproj,
            },
            ModelArtifact {
                id: "whisper-base-q5",
                display_name: "Whisper base Q5_1",
                filename: "ggml-base-q5_1.bin",
                url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin",
                size_mb: 57,
                sha256: Some(WHISPER_BASE_Q5_SHA256),
                kind: ArtifactKind::Whisper,
            },
        ],
        ModelPreset::Balanced => vec![
            ModelArtifact {
                id: "qwen3.5-2b-q4",
                display_name: "Qwen 3.5 2B Q4_K_M",
                filename: "Qwen3.5-2B-Q4_K_M.gguf",
                url: "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/main/Qwen3.5-2B-Q4_K_M.gguf",
                size_mb: QWEN_2B_Q4_BYTES.div_ceil(1_048_576),
                sha256: Some(QWEN_2B_Q4_SHA256),
                kind: ArtifactKind::Llm,
            },
            ModelArtifact {
                id: "qwen3.5-2b-mmproj-f16",
                display_name: "Qwen 3.5 2B vision projector (fp16)",
                filename: "mmproj-Qwen3.5-2B-F16.gguf",
                url: "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/main/mmproj-F16.gguf",
                size_mb: QWEN_2B_MMPROJ_BYTES.div_ceil(1_048_576),
                sha256: Some(QWEN_2B_MMPROJ_SHA256),
                kind: ArtifactKind::Mmproj,
            },
            ModelArtifact {
                id: "whisper-small-q5",
                display_name: "Whisper small Q5_1",
                filename: "ggml-small-q5_1.bin",
                url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin",
                size_mb: WHISPER_SMALL_Q5_BYTES.div_ceil(1_048_576),
                sha256: Some(WHISPER_SMALL_Q5_SHA256),
                kind: ArtifactKind::Whisper,
            },
        ],
        ModelPreset::Quality => vec![
            ModelArtifact {
                id: "qwen3.5-4b-q4",
                display_name: "Qwen 3.5 4B Q4_K_M",
                filename: "Qwen3.5-4B-Q4_K_M.gguf",
                url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/main/Qwen3.5-4B-Q4_K_M.gguf",
                size_mb: QWEN_4B_Q4_BYTES.div_ceil(1_048_576),
                sha256: Some(QWEN_4B_Q4_SHA256),
                kind: ArtifactKind::Llm,
            },
            ModelArtifact {
                id: "qwen3.5-4b-mmproj-f16",
                display_name: "Qwen 3.5 4B vision projector (fp16)",
                filename: "mmproj-Qwen3.5-4B-F16.gguf",
                url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/main/mmproj-F16.gguf",
                size_mb: QWEN_4B_MMPROJ_BYTES.div_ceil(1_048_576),
                sha256: Some(QWEN_4B_MMPROJ_SHA256),
                kind: ArtifactKind::Mmproj,
            },
            ModelArtifact {
                id: "whisper-turbo-q8",
                display_name: "Whisper large-v3-turbo Q8_0",
                filename: "ggml-large-v3-turbo-q8_0.bin",
                url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q8_0.bin",
                size_mb: 834,
                sha256: None,
                kind: ArtifactKind::Whisper,
            },
        ],
        ModelPreset::Custom => vec![],
    }
}

/// How much of a preset is already present on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresetInstallStatus {
    /// Artifacts whose file exists in the models directory.
    pub installed_files: usize,
    /// Total artifacts in the preset.
    pub total_files: usize,
    /// Nominal preset download size in MB.
    pub total_size_mb: u64,
    /// On-disk size of installed artifact files in bytes.
    pub installed_size_bytes: u64,
    /// True when every curated artifact is present (Custom never is).
    pub ready: bool,
}

/// Inspect `models_dir` for the preset's curated files.
pub fn inspect_preset_install(preset: ModelPreset, models_dir: &Path) -> PresetInstallStatus {
    let artifacts = artifacts_for_preset(preset);
    let mut installed_files = 0_usize;
    let mut installed_size_bytes = 0_u64;
    let mut total_size_mb = 0_u64;
    for artifact in &artifacts {
        total_size_mb += artifact.size_mb;
        // Graceful legacy recognition: a Lite install still holding the
        // retired Q4_K_M LLM counts as having its LLM file (and its size);
        // `present_llm_path` resolves the legacy file for launch.
        let legacy_path = models_dir.join(LEGACY_LITE_LLM_FILENAME);
        let mut present_path = models_dir.join(artifact.filename);
        if preset == ModelPreset::Lite
            && artifact.kind == ArtifactKind::Llm
            && !present_path.is_file()
            && legacy_path.is_file()
        {
            present_path = legacy_path;
        }
        if let Ok(meta) = std::fs::metadata(&present_path)
            && meta.is_file()
        {
            installed_files += 1;
            installed_size_bytes += meta.len();
        }
    }
    PresetInstallStatus {
        installed_files,
        total_files: artifacts.len(),
        total_size_mb,
        installed_size_bytes,
        ready: !artifacts.is_empty() && installed_files == artifacts.len(),
    }
}

/// Path of the preset's LLM file present in `models_dir`, preferring the
/// curated artifact. For Lite, an already-downloaded legacy Q4_K_M file
/// (see [`LEGACY_LITE_LLM_FILENAME`]) resolves when the Q6_K file is
/// absent, so existing installs keep launching. `None` when neither the
/// curated file nor (for Lite) the legacy file is present.
pub fn present_llm_path(preset: ModelPreset, models_dir: &Path) -> Option<PathBuf> {
    let current = artifacts_for_preset(preset)
        .into_iter()
        .find(|a| a.kind == ArtifactKind::Llm)
        .map(|a| models_dir.join(a.filename))?;
    if current.is_file() {
        return Some(current);
    }
    if preset == ModelPreset::Lite {
        let legacy = models_dir.join(LEGACY_LITE_LLM_FILENAME);
        if legacy.is_file() {
            return Some(legacy);
        }
    }
    None
}

/// Discovered engine runtime executables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EngineBinaries {
    /// `llama-server` OpenAI-compatible server.
    pub llama_server: Option<PathBuf>,
    /// whisper.cpp HTTP server.
    pub whisper_server: Option<PathBuf>,
    /// whisper.cpp CLI (offline transcription fallback).
    pub whisper_cli: Option<PathBuf>,
}

/// Locate engine binaries: explicit custom paths first, then `bin_dir`,
/// then the `PATH` — a PATH candidate is accepted only when it actually
/// runs (`--version` exits 0), so a broken install cannot masquerade as an
/// installed engine. Missing binaries stay `None`.
pub fn discover_binaries(
    bin_dir: &Path,
    custom_llama: Option<&str>,
    custom_whisper: Option<&str>,
) -> EngineBinaries {
    EngineBinaries {
        llama_server: discover("llama-server", bin_dir, custom_llama),
        whisper_server: discover("whisper-server", bin_dir, custom_whisper),
        whisper_cli: discover("whisper-cli", bin_dir, custom_whisper),
    }
}

fn discover(binary: &str, bin_dir: &Path, custom: Option<&str>) -> Option<PathBuf> {
    discover_for_suffix(binary, bin_dir, custom, std::env::consts::EXE_SUFFIX)
}

/// Same discovery rules as [`discover`], but with `exe_suffix` injected
/// instead of read from the environment, so the Windows (`.exe`) and Unix
/// (`""`) layouts are unit-testable on any host.
fn discover_for_suffix(
    binary: &str,
    bin_dir: &Path,
    custom: Option<&str>,
    exe_suffix: &str,
) -> Option<PathBuf> {
    if let Some(path) = custom.map(str::trim).filter(|p| !p.is_empty()) {
        let candidate = PathBuf::from(path);
        if is_executable(&candidate) {
            return Some(candidate);
        }
        // A custom path written without the platform extension (a common
        // habit on Windows, where `llama-server` really is `llama-server.exe`)
        // still resolves to the suffixed file.
        let suffixed = PathBuf::from(with_exe_suffix(path, exe_suffix));
        if suffixed != candidate && is_executable(&suffixed) {
            return Some(suffixed);
        }
        // A custom bare command name (not a path) resolves via PATH.
        if !path.contains(std::path::MAIN_SEPARATOR)
            && let Some(found) = search_path_for_suffix(path, exe_suffix)
        {
            return Some(found);
        }
    }
    let in_dir = bin_dir.join(with_exe_suffix(binary, exe_suffix));
    if is_executable(&in_dir) {
        return Some(in_dir);
    }
    if !exe_suffix.is_empty() {
        // Extension-less helpers occasionally ship next to the `.exe` entry
        // point (or a Unix-style install was copied onto Windows).
        let bare = bin_dir.join(binary);
        if is_executable(&bare) {
            return Some(bare);
        }
    }
    // A PATH fallback must be RUNNABLE, not merely executable: a broken
    // install (e.g. llama-server failing on a missing libcudart.so.13)
    // would otherwise shadow the self-contained official Vulkan release
    // auto-downloaded into default_bin_dir().
    search_path_for_suffix(binary, exe_suffix).filter(|candidate| runs_version_probe(candidate))
}

/// Pure helper: append the platform executable suffix (`std::env::consts::
/// EXE_SUFFIX`: `.exe` on Windows, empty on Unix/macOS) unless `name` already
/// carries it, so `llama-server` becomes `llama-server.exe` on Windows while
/// extension-qualified paths stay untouched. Shared by the llama.cpp
/// installer in `crate::services::ai_supervisor`.
pub fn with_exe_suffix(name: &str, exe_suffix: &str) -> String {
    if exe_suffix.is_empty() || name.ends_with(exe_suffix) {
        name.to_owned()
    } else {
        format!("{name}{exe_suffix}")
    }
}

/// Cheap liveness probe: `<path> --version` must exit with status 0. A
/// binary that cannot even print its version (missing shared libraries,
/// wrong architecture) must not count as an installed engine.
fn runs_version_probe(path: &std::path::Path) -> bool {
    match std::process::Command::new(path).arg("--version").output() {
        Ok(output) => output.status.success(),
        Err(_) => false,
    }
}

fn search_path_for_suffix(binary: &str, exe_suffix: &str) -> Option<PathBuf> {
    search_path_in(std::env::var_os("PATH").as_deref(), binary, exe_suffix)
}

/// Discovery over an explicit `PATH` value (instead of the process
/// environment), so both executable suffixes are unit-testable anywhere.
fn search_path_in(
    path_env: Option<&std::ffi::OsStr>,
    binary: &str,
    exe_suffix: &str,
) -> Option<PathBuf> {
    let path_env = path_env?;
    path_candidates(path_env, binary, exe_suffix)
        .into_iter()
        .find(|candidate| is_executable(candidate))
}

/// Pure helper: candidate paths for `binary` inside every `PATH` entry,
/// platform-suffixed name first (`llama-server.exe`), bare name second
/// (identical on Unix, so only one candidate is produced there).
fn path_candidates(path_env: &std::ffi::OsStr, binary: &str, exe_suffix: &str) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    for dir in std::env::split_paths(path_env) {
        let suffixed = dir.join(with_exe_suffix(binary, exe_suffix));
        let bare = dir.join(binary);
        candidates.push(suffixed.clone());
        if bare != suffixed {
            candidates.push(bare);
        }
    }
    candidates
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    meta.is_file()
}

/// Official upstream runtime release descriptor for one engine repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeReleaseSource {
    /// `owner/repo` on GitHub.
    pub repo: &'static str,
    /// GitHub Releases page for manual download.
    pub releases_url: &'static str,
    /// GitHub API endpoint for the newest release's asset list.
    pub latest_api_url: &'static str,
    /// Glob-ish asset-name pattern matching the platform build.
    pub asset_pattern: &'static str,
}

/// Upstream prebuilt runtime release metadata for the local AI engines,
/// keyed by `std::env::consts::OS` and `std::env::consts::ARCH`.
pub fn upstream_runtime_release_urls(os: &str, arch: &str) -> Vec<RuntimeReleaseSource> {
    // Asset-name patterns for the official release archives, keyed by
    // (OS, arch). Build/version stamps are wildcards; the 1-click installer
    // matches assets from the latest-release API against these patterns.
    let llama_pattern: &'static str = match (os, arch) {
        ("linux", "aarch64") => "*-bin-ubuntu-arm64.zip",
        ("linux", _) => "*-bin-ubuntu-x64.zip",
        ("macos", "aarch64") => "*-bin-macos-arm64.zip",
        ("macos", _) => "*-bin-macos-x64.zip",
        ("windows", _) => "*-bin-win-x64.zip",
        _ => "*-bin-*",
    };
    let whisper_pattern: &'static str = match (os, arch) {
        ("linux", "aarch64") => "whisper-cpp-*-linux-arm64.zip",
        ("linux", _) => "whisper-cpp-*-linux-x64.zip",
        ("macos", "aarch64") => "whisper-cpp-*-macos-arm64.zip",
        ("macos", _) => "whisper-cpp-*-macos-x64.zip",
        ("windows", _) => "whisper-cpp-*-win-x64.zip",
        _ => "whisper-cpp-*",
    };
    vec![
        RuntimeReleaseSource {
            repo: "ggml-org/llama.cpp",
            releases_url: "https://github.com/ggml-org/llama.cpp/releases",
            latest_api_url: "https://api.github.com/repos/ggml-org/llama.cpp/releases/latest",
            asset_pattern: llama_pattern,
        },
        RuntimeReleaseSource {
            repo: "ggml-org/whisper.cpp",
            releases_url: "https://github.com/ggml-org/whisper.cpp/releases",
            latest_api_url: "https://api.github.com/repos/ggml-org/whisper.cpp/releases/latest",
            asset_pattern: whisper_pattern,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_ids_roundtrip() {
        for preset in [
            ModelPreset::Lite,
            ModelPreset::Balanced,
            ModelPreset::Quality,
            ModelPreset::Custom,
        ] {
            assert_eq!(ModelPreset::from_id(preset.id()), preset);
            assert!(!preset.label().is_empty());
            assert!(!preset.description().is_empty());
        }
        assert_eq!(ModelPreset::from_id("nonsense"), ModelPreset::Custom);
        assert_eq!(ComputeTarget::from_id("gpu"), ComputeTarget::GpuVram);
        assert_eq!(ComputeTarget::from_id("??"), ComputeTarget::Auto);
    }

    #[test]
    fn curated_presets_have_expected_files() {
        let lite = artifacts_for_preset(ModelPreset::Lite);
        assert_eq!(lite.len(), 3);
        // ADR-0098: Lite upgraded Q4_K_M -> Q6_K (mobile-verified record).
        assert_eq!(lite[0].id, "qwen3.5-0.8b-q6");
        assert_eq!(lite[0].display_name, "Qwen 3.5 0.8B Q6_K");
        assert_eq!(lite[0].filename, "Qwen3.5-0.8B-Q6_K.gguf");
        assert_eq!(
            lite[0].url,
            "https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/main/Qwen3.5-0.8B-Q6_K.gguf"
        );
        assert_eq!(lite[0].size_mb, 639_029_504_u64.div_ceil(1_048_576));
        assert_eq!(
            lite[0].sha256,
            Some("8408c5c222111cec253682b49eece2a02ed641ded68490001ec4ee160e71098e")
        );
        assert_eq!(lite[0].kind, ArtifactKind::Llm);
        assert_eq!(lite[1].filename, "mmproj-Qwen3.5-0.8B-F16.gguf");
        assert_eq!(
            lite[1].url,
            "https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/main/mmproj-F16.gguf"
        );
        assert_eq!(lite[1].kind, ArtifactKind::Mmproj);
        assert_eq!(lite[1].size_mb, 204_987_232_u64.div_ceil(1_048_576));
        assert_eq!(lite[2].filename, "ggml-base-q5_1.bin");
        assert_eq!(lite[2].kind, ArtifactKind::Whisper);

        let balanced = artifacts_for_preset(ModelPreset::Balanced);
        assert_eq!(balanced.len(), 3);
        assert_eq!(balanced[0].filename, "Qwen3.5-2B-Q4_K_M.gguf");
        assert_eq!(balanced[0].sha256, Some(QWEN_2B_Q4_SHA256));
        assert_eq!(balanced[1].filename, "mmproj-Qwen3.5-2B-F16.gguf");
        assert_eq!(balanced[1].kind, ArtifactKind::Mmproj);
        assert_eq!(balanced[1].sha256, Some(QWEN_2B_MMPROJ_SHA256));
        assert_eq!(balanced[2].filename, "ggml-small-q5_1.bin");
        assert_eq!(
            balanced[2].size_mb,
            WHISPER_SMALL_Q5_BYTES.div_ceil(1_048_576)
        );
        assert_eq!(balanced[2].sha256, Some(WHISPER_SMALL_Q5_SHA256));

        let quality = artifacts_for_preset(ModelPreset::Quality);
        assert_eq!(quality.len(), 3);
        assert_eq!(quality[0].filename, "Qwen3.5-4B-Q4_K_M.gguf");
        assert_eq!(quality[0].sha256, Some(QWEN_4B_Q4_SHA256));
        assert_eq!(quality[1].filename, "mmproj-Qwen3.5-4B-F16.gguf");
        assert_eq!(quality[1].sha256, Some(QWEN_4B_MMPROJ_SHA256));
        assert_eq!(quality[2].filename, "ggml-large-v3-turbo-q8_0.bin");
        assert_eq!(quality[2].sha256, None);

        assert!(artifacts_for_preset(ModelPreset::Custom).is_empty());
        for artifact in artifacts_for_preset(ModelPreset::Quality)
            .into_iter()
            .chain(artifacts_for_preset(ModelPreset::Balanced))
            .chain(artifacts_for_preset(ModelPreset::Lite))
        {
            assert!(artifact.url.starts_with("https://"), "{}", artifact.id);
            assert!(artifact.size_mb > 0);
        }
    }

    #[test]
    fn install_status_counts_present_files() {
        let dir = std::env::temp_dir().join("oe-catalog-test-installs");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let empty = inspect_preset_install(ModelPreset::Balanced, &dir);
        assert_eq!(empty.installed_files, 0);
        assert_eq!(empty.total_files, 3);
        assert_eq!(
            empty.total_size_mb,
            QWEN_2B_Q4_BYTES.div_ceil(1_048_576)
                + QWEN_2B_MMPROJ_BYTES.div_ceil(1_048_576)
                + WHISPER_SMALL_Q5_BYTES.div_ceil(1_048_576)
        );
        assert!(!empty.ready);

        std::fs::write(dir.join("Qwen3.5-2B-Q4_K_M.gguf"), b"fake").unwrap();
        let partial = inspect_preset_install(ModelPreset::Balanced, &dir);
        assert_eq!(partial.installed_files, 1);
        assert_eq!(partial.installed_size_bytes, 4);
        assert!(!partial.ready);

        for artifact in artifacts_for_preset(ModelPreset::Balanced) {
            std::fs::write(dir.join(artifact.filename), b"fake").unwrap();
        }
        let done = inspect_preset_install(ModelPreset::Balanced, &dir);
        assert_eq!(done.installed_files, 3);
        assert!(done.ready);

        let custom = inspect_preset_install(ModelPreset::Custom, &dir);
        assert_eq!(custom.total_files, 0);
        assert!(!custom.ready);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_lite_q4_file_still_resolves_and_counts_installed() {
        // An existing Lite install holding only the retired Q4_K_M file
        // must keep resolving (and count) until re-downloaded as Q6_K.
        let dir = std::env::temp_dir().join("oe-catalog-test-legacy");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(dir.join(LEGACY_LITE_LLM_FILENAME), b"legacy").unwrap();
        assert_eq!(
            present_llm_path(ModelPreset::Lite, &dir),
            Some(dir.join(LEGACY_LITE_LLM_FILENAME))
        );
        let status = inspect_preset_install(ModelPreset::Lite, &dir);
        assert_eq!(status.installed_files, 1);
        assert_eq!(status.installed_size_bytes, 6);
        assert!(!status.ready);

        // The current Q6_K file wins when both are present.
        std::fs::write(dir.join("Qwen3.5-0.8B-Q6_K.gguf"), b"current").unwrap();
        assert_eq!(
            present_llm_path(ModelPreset::Lite, &dir),
            Some(dir.join("Qwen3.5-0.8B-Q6_K.gguf"))
        );

        // Other presets never fall back to the legacy Lite filename.
        assert_eq!(present_llm_path(ModelPreset::Balanced, &dir), None);
        assert_eq!(present_llm_path(ModelPreset::Custom, &dir), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn binary_discovery_prefers_custom_then_bin_dir() {
        let dir = std::env::temp_dir().join("oe-catalog-test-bins");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let llama = dir.join("llama-server");
        std::fs::write(&llama, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&llama, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let found = discover_binaries(&dir, None, None);
        assert_eq!(found.llama_server, Some(llama.clone()));
        // whisper binaries are absent; PATH lookup may find real ones but
        // must never report a nonexistent custom path.
        assert_eq!(
            discover_binaries(&dir, Some("/nonexistent/llama-server"), None).llama_server,
            found.llama_server
        );

        #[cfg(unix)]
        {
            // A non-executable file must not count as a binary.
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&llama, std::fs::Permissions::from_mode(0o644)).unwrap();
            let none = discover_binaries(&dir, None, None);
            assert!(
                none.llama_server.is_none()
                    || none.llama_server.as_deref() != Some(llama.as_path())
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn make_executable(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        #[cfg(not(unix))]
        {
            let _ = path;
        }
    }

    #[test]
    fn exe_suffix_helper_is_platform_aware_and_idempotent() {
        assert_eq!(with_exe_suffix("llama-server", ""), "llama-server");
        assert_eq!(with_exe_suffix("llama-server", ".exe"), "llama-server.exe");
        assert_eq!(
            with_exe_suffix("whisper-server", ".exe"),
            "whisper-server.exe"
        );
        // Already-suffixed or extension-qualified names are never doubled.
        assert_eq!(
            with_exe_suffix("llama-server.exe", ".exe"),
            "llama-server.exe"
        );
        assert_eq!(
            with_exe_suffix("/opt/llama/llama-server.exe", ".exe"),
            "/opt/llama/llama-server.exe"
        );
        assert_eq!(with_exe_suffix("llama-server.exe", ""), "llama-server.exe");
    }

    #[test]
    fn path_candidates_prefer_suffixed_name_then_bare() {
        let dir = std::env::temp_dir().join("oe-catalog-test-pathcand");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path_env = std::env::join_paths([&dir]).unwrap();

        // Windows layout: `llama-server.exe` probed first, bare name second.
        assert_eq!(
            path_candidates(&path_env, "llama-server", ".exe"),
            [dir.join("llama-server.exe"), dir.join("llama-server")]
        );
        // Unix layout: empty suffix, so only the bare name is probed.
        assert_eq!(
            path_candidates(&path_env, "whisper-cli", ""),
            [dir.join("whisper-cli")]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_path_in_resolves_windows_exe_and_bare_custom_names() {
        let dir = std::env::temp_dir().join("oe-catalog-test-search");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("llama-server.exe");
        std::fs::write(&exe, b"fake").unwrap();
        make_executable(&exe);
        let path_env = std::env::join_paths([&dir]).unwrap();

        // A bare custom command name (what the settings field stores) resolves
        // to the `.exe` file on a Windows-style install.
        assert_eq!(
            search_path_in(Some(&path_env), "llama-server", ".exe"),
            Some(exe.clone())
        );
        // The Unix suffix must never match the extension-qualified file.
        assert_eq!(search_path_in(Some(&path_env), "llama-server", ""), None);
        // Missing PATH: nothing to search.
        assert_eq!(search_path_in(None, "llama-server", ".exe"), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn discover_for_suffix_matches_windows_and_unix_layouts() {
        let dir = std::env::temp_dir().join("oe-catalog-test-suffix");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // A Windows-style runtime dir ships `llama-server.exe` only.
        let exe = dir.join("llama-server.exe");
        std::fs::write(&exe, b"fake").unwrap();
        make_executable(&exe);
        assert_eq!(
            discover_for_suffix("llama-server", &dir, None, ".exe"),
            Some(exe.clone())
        );
        // Custom paths are resolved both exactly and extension-agnostically.
        assert_eq!(
            discover_for_suffix(
                "llama-server",
                &dir,
                Some(&dir.join("llama-server").display().to_string()),
                ".exe",
            ),
            Some(exe.clone())
        );
        assert_eq!(
            discover_for_suffix("llama-server", &dir, Some(&exe.display().to_string()), "",),
            Some(exe.clone())
        );
        // With the Unix suffix the `.exe` file is not picked from `bin_dir`;
        // only a genuinely runnable PATH binary could still be reported.
        let unix_layout = discover_for_suffix("llama-server", &dir, None, "");
        assert!(
            unix_layout
                .as_deref()
                .is_none_or(|found| found.parent() != Some(dir.as_path()))
        );

        // A Unix-style install keeps resolving bare names (both on Unix and,
        // as an extension-less fallback, on Windows).
        let bare = dir.join("whisper-cli");
        std::fs::write(&bare, b"fake").unwrap();
        make_executable(&bare);
        assert_eq!(
            discover_for_suffix("whisper-cli", &dir, None, ""),
            Some(bare.clone())
        );
        assert_eq!(
            discover_for_suffix("whisper-cli", &dir, None, ".exe"),
            Some(bare.clone())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn discover_binaries_finds_exe_binaries_on_windows() {
        let dir = std::env::temp_dir().join("oe-catalog-test-win-bins");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("llama-server.exe");
        std::fs::write(&exe, b"fake").unwrap();

        let found = discover_binaries(&dir, None, None);
        assert_eq!(found.llama_server, Some(exe.clone()));
        // A custom bare command name must still resolve to the `.exe` file.
        assert_eq!(
            discover_binaries(
                &dir,
                Some(&dir.join("llama-server").display().to_string()),
                None
            )
            .llama_server,
            Some(exe)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn version_probe_rejects_broken_binaries() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join("oe-catalog-test-probe");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Executable but broken (missing shared library): exit != 0.
        let broken = dir.join("llama-server");
        std::fs::write(&broken, "#!/bin/sh\nexit 127\n").unwrap();
        std::fs::set_permissions(&broken, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(is_executable(&broken));
        assert!(!runs_version_probe(&broken));
        // Runnable: `--version` exits 0.
        let healthy = dir.join("ok-server");
        std::fs::write(&healthy, "#!/bin/sh\necho llama-server v1\nexit 0\n").unwrap();
        std::fs::set_permissions(&healthy, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(runs_version_probe(&healthy));
        // Not executable at all: spawn fails, so the probe reports false.
        std::fs::set_permissions(&healthy, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!runs_version_probe(&healthy));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn upstream_release_descriptors_cover_platforms() {
        let linux = upstream_runtime_release_urls("linux", "x86_64");
        assert_eq!(linux.len(), 2);
        assert_eq!(linux[0].repo, "ggml-org/llama.cpp");
        assert_eq!(linux[1].repo, "ggml-org/whisper.cpp");
        assert!(linux[0].asset_pattern.contains("x64"));
        assert!(linux[1].asset_pattern.contains("linux"));

        let mac = upstream_runtime_release_urls("macos", "aarch64");
        assert!(mac[0].asset_pattern.contains("macos"));
        assert!(mac[1].asset_pattern.contains("arm64"));

        let arm = upstream_runtime_release_urls("linux", "aarch64");
        assert!(arm[0].asset_pattern.contains("arm64"));
        assert!(arm[1].asset_pattern.contains("arm64"));
        for source in upstream_runtime_release_urls("windows", "x86_64") {
            assert!(source.latest_api_url.starts_with("https://api.github.com/"));
        }
    }

    #[test]
    fn diarization_artifacts_stay_standalone_and_verified() {
        let artifacts = diarization_artifacts();
        assert_eq!(artifacts.len(), 2);
        assert!(
            artifacts
                .iter()
                .all(|a| a.kind == ArtifactKind::Diarization)
        );
        assert!(artifacts.iter().all(|a| a.sha256.is_some()));
        for preset in [
            ModelPreset::Lite,
            ModelPreset::Balanced,
            ModelPreset::Quality,
            ModelPreset::Custom,
        ] {
            assert!(
                artifacts_for_preset(preset)
                    .iter()
                    .all(|a| a.kind != ArtifactKind::Diarization)
            );
        }
        let dir = std::env::temp_dir().join(format!("essencia-diar-cat-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!diarization_models_installed(&dir));
        let (seg, emb) = diarization_model_paths(&dir);
        std::fs::write(&seg, b"seg").unwrap();
        assert!(!diarization_models_installed(&dir));
        std::fs::write(&emb, b"emb").unwrap();
        assert!(diarization_models_installed(&dir));
        let part = dir.join(format!("{DIARIZATION_EMB_FILENAME}.part"));
        std::fs::write(&part, b"partial").unwrap();
        delete_diarization_models(&dir).unwrap();
        assert!(!diarization_models_installed(&dir));
        assert!(!part.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
