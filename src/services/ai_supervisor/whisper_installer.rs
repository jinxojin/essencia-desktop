//! git/cmake build and binary placement for the managed whisper.cpp engine.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering;

use crate::integrations::ai::catalog::{
    ArtifactKind, ModelPreset, artifacts_for_preset, with_exe_suffix,
};
use crate::integrations::ai::downloader::DownloadProgress;
use crate::platform::default_bin_dir;

use super::{AiSupervisor, StepProgress};

impl AiSupervisor {
    /// 1-click Whisper binary builder (folded into the model package
    /// download flow): shallow-clones [`WHISPER_CPP_GIT_URL`] into the
    /// default binary directory, configures and builds it with cmake, and
    /// copies `whisper-server` / `whisper-cli` next to it via
    /// [`install_whisper_from_build_for_suffix`] (platform-suffixed name
    /// first, recursive search under `build/` so the MSVC
    /// `build/bin/Release/` layout works too). The three coarse
    /// steps (`clone -> configure -> build`) report through the caller's
    /// [`DownloadProgress`] handle — counters reused as step counters and
    /// the live download slot relabelled per step — so the shared progress
    /// bar, label, and cancel button keep working during the build.
    /// Returns an actionable error when `git` or `cmake` are missing.
    /// NEVER invoked from unit tests — only the pure command builders
    /// ([`whisper_clone_args`], [`whisper_configure_args`],
    /// [`whisper_build_args`], [`install_whisper_from_build_for_suffix`]),
    /// the step helpers, and the error mapping are unit-tested.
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
        self.report_step(&WHISPER_STEP_PROGRESS, progress, 0);
        WHISPER_STEP_PROGRESS.cancelled(progress)?;
        run_build_tool(
            "git",
            &whisper_clone_args(WHISPER_CPP_GIT_URL, &src),
            "git clone whisper.cpp",
        )
        .await?;
        self.report_step(&WHISPER_STEP_PROGRESS, progress, 1);
        WHISPER_STEP_PROGRESS.cancelled(progress)?;
        run_build_tool("cmake", &whisper_configure_args(&src), "cmake configure").await?;
        self.report_step(&WHISPER_STEP_PROGRESS, progress, 2);
        WHISPER_STEP_PROGRESS.cancelled(progress)?;
        run_build_tool("cmake", &whisper_build_args(&src), "cmake build").await?;
        WHISPER_STEP_PROGRESS.cancelled(progress)?;
        install_whisper_from_build_for_suffix(
            &src.join("build"),
            &bin_dir,
            std::env::consts::EXE_SUFFIX,
        )?;
        let _ = std::fs::remove_dir_all(&src);
        progress
            .downloaded_bytes
            .store(WHISPER_STEP_PROGRESS.len(), Ordering::Relaxed);
        Ok(())
    }
}

/// Pure installer step (no cmake or network): for each
/// [`WHISPER_INSTALL_BINARIES`] name, look up the platform-suffixed binary
/// (`whisper-server.exe` on Windows) first, then the bare name, with a
/// recursive search under `build_root` — the Unix Makefiles/Ninja generators
/// place outputs in `build/bin/`, while MSVC nests them under
/// `build/bin/Release/` — and copy the hit into `bin_dir` (`0o755` on Unix).
/// Returns the number of binaries installed; `Err` when nothing was found.
/// Unit-tested against fake Unix `build/bin/` and MSVC `build/bin/Release/`
/// trees with injected executable suffixes.
pub fn install_whisper_from_build_for_suffix(
    build_root: &Path,
    bin_dir: &Path,
    exe_suffix: &str,
) -> Result<usize, String> {
    let mut installed = 0;
    for name in WHISPER_INSTALL_BINARIES {
        let suffixed = with_exe_suffix(name, exe_suffix);
        let Some(found) = super::llama_installer::find_extracted_binary(build_root, &suffixed)
            .or_else(|| super::llama_installer::find_extracted_binary(build_root, name))
        else {
            continue;
        };
        let dest = bin_dir.join(found.file_name().unwrap_or(std::ffi::OsStr::new(name)));
        std::fs::copy(&found, &dest)
            .map_err(|err| format!("could not install {}: {err}", dest.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755))
                .map_err(|err| format!("could not make {} executable: {err}", dest.display()))?;
        }
        installed += 1;
    }
    if installed == 0 {
        return Err(
            "whisper.cpp build produced no whisper-server / whisper-cli binaries".to_owned(),
        );
    }
    Ok(installed)
}

/// Upstream whisper.cpp source repository used by the 1-click installer.
pub const WHISPER_CPP_GIT_URL: &str = "https://github.com/ggml-org/whisper.cpp.git";
/// Binaries the installer copies into [`default_bin_dir`] after a build.
pub const WHISPER_INSTALL_BINARIES: [&str; 2] = ["whisper-server", "whisper-cli"];
/// Coarse steps of the Whisper engine build, reported through the shared
/// download progress handle in this order: `clone -> configure -> build`.
pub const WHISPER_BUILD_STEPS: [&str; 3] = ["clone", "configure", "build"];

const WHISPER_STEP_PROGRESS: StepProgress = StepProgress::new(
    "Whisper engine",
    &WHISPER_BUILD_STEPS,
    "Whisper build cancelled",
);

/// Fresh step-progress handle for the Whisper build: the byte counters are
/// reused as step counters (`total_bytes` = number of [`WHISPER_BUILD_STEPS`]),
/// so [`DownloadProgress::fraction`] reads as step completion.
pub fn whisper_step_progress() -> DownloadProgress {
    WHISPER_STEP_PROGRESS.progress()
}

/// Live UI label for Whisper build step `index`, e.g. `"Whisper engine (clone)"`.
pub fn whisper_step_label(index: usize) -> String {
    WHISPER_STEP_PROGRESS.label(index)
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
        // Platform-native separators (Windows joins with `\`), not literals.
        let build_dir = src.join("build").display().to_string();
        assert_eq!(
            whisper_configure_args(src),
            [
                "-S",
                "/opt/oe-bin/whisper.cpp",
                "-B",
                build_dir.as_str(),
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
                build_dir.as_str(),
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
        assert!(WHISPER_STEP_PROGRESS.cancelled(&progress).is_ok());
        progress.cancel();
        assert_eq!(
            WHISPER_STEP_PROGRESS.cancelled(&progress),
            Err("Whisper build cancelled".to_owned())
        );
    }

    #[test]
    fn install_whisper_from_build_unix_layout_copies_flat_bin_dir() {
        // Unix Makefiles/Ninja generator: `build/bin/whisper-server` +
        // `whisper-cli`, extension-less, found by the bare-name search.
        let root = crate::test_support::unique_temp_dir("whisper-build-unix");
        let build_bin = root.join("build").join("bin");
        std::fs::create_dir_all(&build_bin).expect("create unix build bin dir");
        std::fs::write(build_bin.join("whisper-server"), b"elf").expect("write server");
        std::fs::write(build_bin.join("whisper-cli"), b"elf").expect("write cli");
        std::fs::write(build_bin.join("README.md"), b"doc").expect("write doc");
        let dest = root.join("bin-dir");
        std::fs::create_dir_all(&dest).expect("create dest dir");

        assert_eq!(
            install_whisper_from_build_for_suffix(&root.join("build"), &dest, "")
                .expect("install unix whisper build"),
            2
        );
        assert!(dest.join("whisper-server").is_file());
        assert!(dest.join("whisper-cli").is_file());
        assert!(!dest.join("README.md").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = dest
                .join("whisper-server")
                .metadata()
                .unwrap()
                .permissions()
                .mode();
            assert!(mode & 0o111 > 0, "whisper-server must be executable");
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn install_whisper_from_build_windows_msvc_layout_finds_release_dir() {
        // MSVC generator: outputs nest under `build/bin/Release/` and carry
        // the `.exe` suffix — the recursive suffixed-first search must find
        // them wherever cmake placed the configuration directory.
        let root = crate::test_support::unique_temp_dir("whisper-build-win");
        let release_bin = root.join("build").join("bin").join("Release");
        std::fs::create_dir_all(&release_bin).expect("create msvc release bin dir");
        std::fs::write(release_bin.join("whisper-server.exe"), b"pe").expect("write server");
        std::fs::write(release_bin.join("whisper-cli.exe"), b"pe").expect("write cli");
        std::fs::write(release_bin.join("ggml.dll"), b"lib").expect("write dll");
        let dest = root.join("bin-dir");
        std::fs::create_dir_all(&dest).expect("create dest dir");

        assert_eq!(
            install_whisper_from_build_for_suffix(&root.join("build"), &dest, ".exe")
                .expect("install windows whisper build"),
            2
        );
        assert!(dest.join("whisper-server.exe").is_file());
        assert!(dest.join("whisper-cli.exe").is_file());
        // The suffixed name wins, and non-engine extras stay behind.
        assert!(!dest.join("whisper-server").exists());
        assert!(!dest.join("ggml.dll").exists());

        // A build tree without either binary is an actionable error.
        let empty = root.join("empty-build");
        std::fs::create_dir_all(&empty).expect("create empty build dir");
        assert_eq!(
            install_whisper_from_build_for_suffix(&empty, &dest, ".exe"),
            Err("whisper.cpp build produced no whisper-server / whisper-cli binaries".to_owned())
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
