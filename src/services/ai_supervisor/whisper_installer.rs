//! git/cmake build and binary placement for the managed whisper.cpp engine.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering;

use crate::integrations::ai::catalog::{ArtifactKind, ModelPreset, artifacts_for_preset};
use crate::integrations::ai::downloader::DownloadProgress;
use crate::platform::default_bin_dir;

use super::AiSupervisor;

impl AiSupervisor {
    /// 1-click Whisper binary builder (folded into the model package
    /// download flow): shallow-clones [`WHISPER_CPP_GIT_URL`] into the
    /// default binary directory, configures and builds it with cmake, and
    /// copies `whisper-server` / `whisper-cli` next to it. The three coarse
    /// steps (`clone -> configure -> build`) report through the caller's
    /// [`DownloadProgress`] handle — counters reused as step counters and
    /// the live download slot relabelled per step — so the shared progress
    /// bar, label, and cancel button keep working during the build.
    /// Returns an actionable error when `git` or `cmake` are missing.
    /// NEVER invoked from unit tests — only the pure command builders
    /// ([`whisper_clone_args`], [`whisper_configure_args`],
    /// [`whisper_build_args`]), the step helpers, and the error mapping
    /// are unit-tested.
    pub async fn install_whisper_binaries(
        &self,
        progress: &DownloadProgress,
    ) -> Result<(), String> {
        require_build_tool("git").await?;
        require_build_tool("cmake").await?;
        let bin_dir = default_bin_dir();
        std::fs::create_dir_all(&bin_dir).map_err(|err| err.to_string())?;
        let src = whisper_source_dir(&bin_dir);
        if src.exists() {
            std::fs::remove_dir_all(&src).map_err(|err| err.to_string())?;
        }
        self.report_whisper_step(progress, 0);
        whisper_step_cancelled(progress)?;
        run_build_tool(
            "git",
            &whisper_clone_args(WHISPER_CPP_GIT_URL, &src),
            "git clone whisper.cpp",
        )
        .await?;
        self.report_whisper_step(progress, 1);
        whisper_step_cancelled(progress)?;
        run_build_tool("cmake", &whisper_configure_args(&src), "cmake configure").await?;
        self.report_whisper_step(progress, 2);
        whisper_step_cancelled(progress)?;
        run_build_tool("cmake", &whisper_build_args(&src), "cmake build").await?;
        whisper_step_cancelled(progress)?;
        let build_bin = src.join("build").join("bin");
        let mut installed = 0;
        for name in WHISPER_INSTALL_BINARIES {
            let candidate = build_bin.join(name);
            if candidate.is_file() {
                std::fs::copy(&candidate, bin_dir.join(name))
                    .map_err(|err| format!("could not install {name}: {err}"))?;
                installed += 1;
            }
        }
        if installed == 0 {
            return Err(
                "whisper.cpp build produced no whisper-server / whisper-cli binaries".to_owned(),
            );
        }
        let _ = std::fs::remove_dir_all(&src);
        progress
            .downloaded_bytes
            .store(WHISPER_BUILD_STEPS.len() as u64, Ordering::Relaxed);
        Ok(())
    }

    /// Advance the Whisper build to step `index`: bumps the shared step
    /// counter and relabels the live download slot so the UI shows
    /// `clone -> configure -> build` in place of the last artifact name.
    fn report_whisper_step(&self, progress: &DownloadProgress, index: usize) {
        progress
            .downloaded_bytes
            .store(index as u64, Ordering::Relaxed);
        if let Ok(mut st) = self.inner.lock()
            && let Some((label, _)) = st.download.as_mut()
        {
            *label = whisper_step_label(index);
        }
    }
}

/// Upstream whisper.cpp source repository used by the 1-click installer.
pub const WHISPER_CPP_GIT_URL: &str = "https://github.com/ggml-org/whisper.cpp.git";
/// Binaries the installer copies into [`default_bin_dir`] after a build.
pub const WHISPER_INSTALL_BINARIES: [&str; 2] = ["whisper-server", "whisper-cli"];
/// Coarse steps of the Whisper engine build, reported through the shared
/// download progress handle in this order: `clone -> configure -> build`.
pub const WHISPER_BUILD_STEPS: [&str; 3] = ["clone", "configure", "build"];

/// Fresh step-progress handle for the Whisper build: the byte counters are
/// reused as step counters (`total_bytes` = number of [`WHISPER_BUILD_STEPS`]),
/// so [`DownloadProgress::fraction`] reads as step completion.
pub fn whisper_step_progress() -> DownloadProgress {
    let progress = DownloadProgress::new();
    progress
        .total_bytes
        .store(WHISPER_BUILD_STEPS.len() as u64, Ordering::Relaxed);
    progress
}

/// Live UI label for Whisper build step `index`, e.g. `"Whisper engine (clone)"`.
pub fn whisper_step_label(index: usize) -> String {
    format!("Whisper engine ({})", WHISPER_BUILD_STEPS[index])
}

/// `Err` when the shared cancel flag was set between build steps, so the
/// download cancel button also aborts the engine build coarsely.
fn whisper_step_cancelled(progress: &DownloadProgress) -> Result<(), String> {
    if progress.cancel.load(Ordering::Relaxed) {
        Err("Whisper build cancelled".to_owned())
    } else {
        Ok(())
    }
}

/// Checkout directory the installer builds inside (pure).
pub fn whisper_source_dir(bin_dir: &Path) -> PathBuf {
    bin_dir.join("whisper.cpp")
}

/// Pure decision helper behind the automatic engine install in
/// [`AiSupervisor::download_preset`]: the managed whisper.cpp build runs
/// only when `preset` bundles a `ArtifactKind::Whisper` artifact AND no
/// whisper engine binary was discovered yet (`whisper_engine_found` comes
/// from [`discover_binaries`]). Unit-tested without network or binaries.
pub fn preset_needs_whisper_install(preset: ModelPreset, whisper_engine_found: bool) -> bool {
    !whisper_engine_found
        && artifacts_for_preset(preset)
            .iter()
            .any(|artifact| artifact.kind == ArtifactKind::Whisper)
}

/// Pure builder: `git clone --depth 1 <url> <src>`.
pub fn whisper_clone_args(url: &str, src: &Path) -> Vec<String> {
    vec![
        "clone".to_owned(),
        "--depth".to_owned(),
        "1".to_owned(),
        url.to_owned(),
        src.display().to_string(),
    ]
}

/// Pure builder: `cmake -S <src> -B <src>/build` with a release build, the
/// server target enabled, and tests disabled.
pub fn whisper_configure_args(src: &Path) -> Vec<String> {
    vec![
        "-S".to_owned(),
        src.display().to_string(),
        "-B".to_owned(),
        src.join("build").display().to_string(),
        "-DCMAKE_BUILD_TYPE=Release".to_owned(),
        "-DBUILD_SHARED_LIBS=OFF".to_owned(),
        "-DWHISPER_BUILD_SERVER=ON".to_owned(),
        "-DWHISPER_BUILD_TESTS=OFF".to_owned(),
    ]
}

/// Pure builder: `cmake --build <src>/build --config Release --target whisper-server whisper-cli -j`.
pub fn whisper_build_args(src: &Path) -> Vec<String> {
    vec![
        "--build".to_owned(),
        src.join("build").display().to_string(),
        "--config".to_owned(),
        "Release".to_owned(),
        "--target".to_owned(),
        "whisper-server".to_owned(),
        "whisper-cli".to_owned(),
        "-j".to_owned(),
    ]
}

/// Actionable error text when a required build tool is unavailable.
pub fn missing_build_tool_error(tool: &str) -> String {
    format!("{tool} is not installed — install {tool} and retry the Whisper build")
}

/// `Ok(())` when `tool --version` succeeds; otherwise the actionable
/// [`missing_build_tool_error`] message.
async fn require_build_tool(tool: &str) -> Result<(), String> {
    let output = tokio::process::Command::new(tool)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await;
    match output {
        Ok(output) if output.status.success() => Ok(()),
        _ => Err(missing_build_tool_error(tool)),
    }
}

/// Run one build step, mapping failures to `<step> failed: <stderr>`.
async fn run_build_tool(tool: &str, args: &[String], step: &str) -> Result<(), String> {
    let output = tokio::process::Command::new(tool)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|err| format!("{step} failed to start: {err}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{step} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_needs_whisper_install_covers_whisper_presets_only() {
        // Every curated preset bundles a Whisper artifact, so a missing
        // engine triggers the automatic build; a discovered engine (or the
        // artifact-free Custom preset) never does. Pure — no binaries or
        // network involved.
        for preset in [
            ModelPreset::Lite,
            ModelPreset::Balanced,
            ModelPreset::Quality,
        ] {
            assert!(preset_needs_whisper_install(preset, false));
            assert!(!preset_needs_whisper_install(preset, true));
        }
        assert!(!preset_needs_whisper_install(ModelPreset::Custom, false));
    }

    #[test]
    fn whisper_installer_commands_are_exact() {
        let src = Path::new("/opt/oe-bin/whisper.cpp");
        assert_eq!(
            whisper_source_dir(Path::new("/opt/oe-bin")),
            src.to_path_buf()
        );
        assert_eq!(
            whisper_clone_args(WHISPER_CPP_GIT_URL, src),
            [
                "clone",
                "--depth",
                "1",
                "https://github.com/ggml-org/whisper.cpp.git",
                "/opt/oe-bin/whisper.cpp",
            ]
        );
        assert_eq!(
            whisper_configure_args(src),
            [
                "-S",
                "/opt/oe-bin/whisper.cpp",
                "-B",
                "/opt/oe-bin/whisper.cpp/build",
                "-DCMAKE_BUILD_TYPE=Release",
                "-DBUILD_SHARED_LIBS=OFF",
                "-DWHISPER_BUILD_SERVER=ON",
                "-DWHISPER_BUILD_TESTS=OFF",
            ]
        );
        assert_eq!(
            whisper_build_args(src),
            [
                "--build",
                "/opt/oe-bin/whisper.cpp/build",
                "--config",
                "Release",
                "--target",
                "whisper-server",
                "whisper-cli",
                "-j",
            ]
        );
        assert_eq!(WHISPER_INSTALL_BINARIES, ["whisper-server", "whisper-cli"]);
        let missing = missing_build_tool_error("cmake");
        assert!(missing.contains("cmake is not installed"));
        assert!(missing.contains("retry the Whisper build"));
    }

    #[test]
    fn whisper_build_steps_report_as_step_progress() {
        assert_eq!(WHISPER_BUILD_STEPS, ["clone", "configure", "build"]);
        assert_eq!(whisper_step_label(0), "Whisper engine (clone)");
        assert_eq!(whisper_step_label(1), "Whisper engine (configure)");
        assert_eq!(whisper_step_label(2), "Whisper engine (build)");
        let progress = whisper_step_progress();
        assert_eq!(progress.fraction(), 0.0);
        progress.downloaded_bytes.store(1, Ordering::Relaxed);
        assert!((progress.fraction() - 1.0 / 3.0).abs() < 1e-6);
        progress.downloaded_bytes.store(3, Ordering::Relaxed);
        assert!((progress.fraction() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn whisper_build_cancel_flag_is_actionable() {
        let progress = whisper_step_progress();
        assert!(whisper_step_cancelled(&progress).is_ok());
        progress.cancel();
        assert_eq!(
            whisper_step_cancelled(&progress),
            Err("Whisper build cancelled".to_owned())
        );
    }
}
