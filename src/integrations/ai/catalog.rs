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
    /// Tiny text model + base Whisper (~590 MB total).
    Lite,
    /// Gemma 4 E2B Q4 + fp16 vision projector + turbo Whisper (~4.1 GB).
    Balanced,
    /// Gemma 4 E2B Q8 + fp16 vision projector + turbo Whisper Q8 (~5.5 GB).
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
            "balanced" => Self::Balanced,
            "quality" => Self::Quality,
            _ => Self::Custom,
        }
    }

    /// Short display label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Lite => "Lite",
            Self::Balanced => "Balanced",
            Self::Quality => "Quality",
            Self::Custom => "Custom",
        }
    }

    /// One-line description for the settings UI.
    pub fn description(self) -> &'static str {
        match self {
            Self::Lite => "Qwen 3.5 0.8B Q4_K_M + Whisper base — runs on 4 GB machines",
            Self::Balanced => "Gemma 4 E2B Q4_K_M + vision + Whisper large-v3-turbo",
            Self::Quality => "Gemma 4 E2B Q8_K_M quant + vision + Whisper turbo Q8 — 8 GB+ VRAM",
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

/// Artifact role inside a preset install.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactKind {
    /// LLM/MLA GGUF weights.
    Llm,
    /// Vision projector mmproj GGUF.
    Mmproj,
    /// Whisper.cpp ggml model binary.
    Whisper,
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

/// Nominal size of the Qwen 3.5 0.8B vision projector in bytes, taken from
/// the upstream Hugging Face listing (`mmproj-F16.gguf`).
const QWEN_MMPROJ_BYTES: u64 = 204_987_232;

/// Curated artifacts for a preset ([`ModelPreset::Custom`] yields none).
pub fn artifacts_for_preset(preset: ModelPreset) -> Vec<ModelArtifact> {
    match preset {
        ModelPreset::Lite => vec![
            ModelArtifact {
                id: "qwen3.5-0.8b-q4",
                display_name: "Qwen 3.5 0.8B Q4_K_M",
                filename: "Qwen3.5-0.8B-Q4_K_M.gguf",
                url: "https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/main/Qwen3.5-0.8B-Q4_K_M.gguf",
                size_mb: 508,
                sha256: None,
                kind: ArtifactKind::Llm,
            },
            ModelArtifact {
                id: "qwen3.5-0.8b-mmproj-f16",
                display_name: "Qwen 3.5 0.8B vision projector (fp16)",
                filename: "mmproj-Qwen3.5-0.8B-F16.gguf",
                url: "https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/main/mmproj-F16.gguf",
                size_mb: QWEN_MMPROJ_BYTES.div_ceil(1_048_576),
                sha256: None,
                kind: ArtifactKind::Mmproj,
            },
            ModelArtifact {
                id: "whisper-base-q5",
                display_name: "Whisper base Q5_1",
                filename: "ggml-base-q5_1.bin",
                url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin",
                size_mb: 57,
                sha256: None,
                kind: ArtifactKind::Whisper,
            },
        ],
        ModelPreset::Balanced => vec![
            ModelArtifact {
                id: "gemma-4-e2b-q4",
                display_name: "Gemma 4 E2B IT Q4_K_M",
                filename: "gemma-4-E2B-it-Q4_K_M.gguf",
                url: "https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF/resolve/main/gemma-4-E2B-it-Q4_K_M.gguf",
                size_mb: 2963,
                sha256: None,
                kind: ArtifactKind::Llm,
            },
            ModelArtifact {
                id: "gemma-4-e2b-mmproj-f16",
                display_name: "Gemma 4 E2B vision projector (fp16)",
                filename: "mmproj-gemma-4-E2B-F16.gguf",
                url: "https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF/resolve/main/mmproj-F16.gguf",
                size_mb: 940,
                sha256: None,
                kind: ArtifactKind::Mmproj,
            },
            ModelArtifact {
                id: "whisper-turbo-q5",
                display_name: "Whisper large-v3-turbo Q5_0",
                filename: "ggml-large-v3-turbo-q5_0.bin",
                url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
                size_mb: 547,
                sha256: None,
                kind: ArtifactKind::Whisper,
            },
        ],
        ModelPreset::Quality => vec![
            ModelArtifact {
                id: "gemma-4-e2b-q8",
                display_name: "Gemma 4 E2B IT Q8_0",
                filename: "gemma-4-E2B-it-Q8_0.gguf",
                url: "https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF/resolve/main/gemma-4-E2B-it-Q8_0.gguf",
                size_mb: 4814,
                sha256: None,
                kind: ArtifactKind::Llm,
            },
            ModelArtifact {
                id: "gemma-4-e2b-mmproj-f16",
                display_name: "Gemma 4 E2B vision projector (fp16)",
                filename: "mmproj-gemma-4-E2B-F16.gguf",
                url: "https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF/resolve/main/mmproj-F16.gguf",
                size_mb: 940,
                sha256: None,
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
        if let Ok(meta) = std::fs::metadata(models_dir.join(artifact.filename))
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
    if let Some(path) = custom.map(str::trim).filter(|p| !p.is_empty()) {
        let candidate = PathBuf::from(path);
        if is_executable(&candidate) {
            return Some(candidate);
        }
        // A custom bare command name (not a path) resolves via PATH.
        if !path.contains(std::path::MAIN_SEPARATOR)
            && let Some(found) = search_path(path)
        {
            return Some(found);
        }
    }
    let in_dir = bin_dir.join(binary);
    if is_executable(&in_dir) {
        return Some(in_dir);
    }
    // A PATH fallback must be RUNNABLE, not merely executable: a broken
    // install (e.g. llama-server failing on a missing libcudart.so.13)
    // would otherwise shadow the self-contained official Vulkan release
    // auto-downloaded into default_bin_dir().
    search_path(binary).filter(|candidate| runs_version_probe(candidate))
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

fn search_path(binary: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(binary))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    true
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
        assert_eq!(lite[0].filename, "Qwen3.5-0.8B-Q4_K_M.gguf");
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
        assert_eq!(balanced[0].filename, "gemma-4-E2B-it-Q4_K_M.gguf");
        assert_eq!(balanced[1].filename, "mmproj-gemma-4-E2B-F16.gguf");
        assert_eq!(balanced[1].kind, ArtifactKind::Mmproj);
        assert_eq!(balanced[2].filename, "ggml-large-v3-turbo-q5_0.bin");
        assert_eq!(balanced[2].size_mb, 547);

        let quality = artifacts_for_preset(ModelPreset::Quality);
        assert_eq!(quality.len(), 3);
        assert_eq!(quality[0].filename, "gemma-4-E2B-it-Q8_0.gguf");
        assert_eq!(quality[2].filename, "ggml-large-v3-turbo-q8_0.bin");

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
        assert_eq!(empty.total_size_mb, 2963 + 940 + 547);
        assert!(!empty.ready);

        std::fs::write(dir.join("gemma-4-E2B-it-Q4_K_M.gguf"), b"fake").unwrap();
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
}
