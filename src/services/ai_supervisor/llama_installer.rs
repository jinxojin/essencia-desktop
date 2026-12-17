//! GitHub Releases download and extraction for the managed llama.cpp engine.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering;

use crate::integrations::ai::catalog::{
    ArtifactKind, ModelPreset, artifacts_for_preset, with_exe_suffix,
};
use crate::integrations::ai::downloader::{DownloadProgress, download_file};
use crate::platform::default_bin_dir;

use super::AiSupervisor;

impl AiSupervisor {
    /// 1-click llama.cpp binary installer (folded into the model package
    /// download flow): fetches the newest official
    /// [`LLAMA_RELEASE_API_URL`] GitHub release, selects the matching
    /// prebuilt Linux `.tar.gz` asset via [`select_llama_release_asset`]
    /// (Vulkan build on GPU machines, plain CPU build otherwise, honouring
    /// `has_gpu`), streams the archive through [`download_file`] with the
    /// live [`DownloadProgress`] handle, extracts it with `tar -xzf` into a
    /// temporary directory under the default binary directory, copies
    /// `llama-server` plus its sibling `*.so` / `*.so.*` shared libraries
    /// into [`default_bin_dir`], marks `llama-server` executable, and
    /// removes the archive and extract directory. The three coarse steps
    /// (`release lookup -> download archive -> extract`) report through
    /// the caller's [`DownloadProgress`] handle so the shared progress bar,
    /// label, and cancel button keep working end to end. Returns an
    /// actionable error when `tar` is missing or no asset matches. NEVER
    /// invoked from unit tests — only the pure helpers
    /// ([`parse_github_release_assets`], [`select_llama_release_asset`],
    /// [`find_extracted_binary`], [`install_llama_from_extract`]) and the
    /// step helpers are unit-tested.
    pub async fn install_llama_binaries(
        &self,
        progress: &DownloadProgress,
        has_gpu: bool,
    ) -> Result<(), String> {
        self.report_llama_step(progress, 0);
        llama_step_cancelled(progress)?;
        let client = reqwest::Client::builder()
            .user_agent(GITHUB_USER_AGENT)
            .build()
            .map_err(|err| format!("llama.cpp release lookup failed: {err}"))?;
        let response = client
            .get(LLAMA_RELEASE_API_URL)
            .send()
            .await
            .map_err(|err| format!("llama.cpp release lookup failed: {err}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "llama.cpp release lookup failed: HTTP {}",
                response.status()
            ));
        }
        let release: serde_json::Value = response
            .json()
            .await
            .map_err(|err| format!("llama.cpp release lookup failed: {err}"))?;
        let assets = parse_github_release_assets(&release);
        let arch = std::env::consts::ARCH;
        let asset = select_llama_release_asset(&assets, has_gpu, arch).ok_or_else(|| {
            format!("no official llama.cpp release archive matches this machine ({arch})")
        })?;
        self.report_llama_step(progress, 1);
        llama_step_cancelled(progress)?;
        let bin_dir = default_bin_dir();
        std::fs::create_dir_all(&bin_dir).map_err(|err| err.to_string())?;
        let archive = bin_dir.join(&asset.name);
        download_file(&asset.download_url, &archive, None, progress.clone())
            .await
            .map_err(|err| err.to_string())?;
        // The archive download overwrote the counters with live byte counts;
        // switch back to step semantics before reporting the extract step so
        // the shared progress bar never drops from ~100% to ~0% mid-extract.
        progress
            .total_bytes
            .store(LLAMA_INSTALL_STEPS.len() as u64, Ordering::Relaxed);
        self.report_llama_step(progress, 2);
        llama_step_cancelled(progress)?;
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.subsec_nanos())
            .unwrap_or(0);
        let extract_dir = bin_dir.join(format!(".llama-extract-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&extract_dir).map_err(|err| err.to_string())?;
        let tar_output = tokio::process::Command::new("tar")
            .args([
                "-xzf",
                &archive.display().to_string(),
                "-C",
                &extract_dir.display().to_string(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await;
        let tar_result = match tar_output {
            Err(err) => Err(format!(
                "tar is not installed — install tar and retry the llama.cpp install: {err}"
            )),
            Ok(output) if output.status.success() => Ok(()),
            Ok(output) => Err(format!(
                "tar extract failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )),
        };
        let install_result =
            tar_result.and_then(|()| install_llama_from_extract(&extract_dir, &bin_dir));
        let _ = std::fs::remove_file(&archive);
        let _ = std::fs::remove_dir_all(&extract_dir);
        install_result?;
        progress.downloaded_bytes.store(
            progress.total_bytes.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
        Ok(())
    }

    /// Advance the llama.cpp install to step `index`: bumps the shared
    /// step counter and relabels the live download slot so the UI shows
    /// `release lookup -> download archive -> extract` in place of the
    /// last artifact name.
    fn report_llama_step(&self, progress: &DownloadProgress, index: usize) {
        progress
            .downloaded_bytes
            .store(index as u64, Ordering::Relaxed);
        if let Ok(mut st) = self.inner.lock()
            && let Some((label, _)) = st.download.as_mut()
        {
            *label = llama_step_label(index);
        }
    }
}

/// GitHub Releases API endpoint the llama.cpp installer queries for the
/// newest official prebuilt binary archive (`releases?per_page=10` rather
/// than `releases/latest` because upstream sometimes tags a metadata-only
/// `v1.x` release as latest while the prebuilt `bXXXX` tarballs live on the
/// recent releases list).
pub const LLAMA_RELEASE_API_URL: &str =
    "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=10";
/// `User-Agent` sent with GitHub API requests (required by the GitHub API).
pub const GITHUB_USER_AGENT: &str = "essencia";
/// Binaries the llama.cpp installer copies into [`default_bin_dir`] after
/// extracting a release archive.
pub const LLAMA_INSTALL_BINARIES: [&str; 1] = ["llama-server"];
/// Coarse steps of the llama.cpp engine install, reported through the
/// shared download progress handle in this order:
/// `release lookup -> download archive -> extract`.
pub const LLAMA_INSTALL_STEPS: [&str; 3] = ["release lookup", "download archive", "extract"];

/// Fresh step-progress handle for the llama.cpp install: the byte counters
/// are reused as step counters (`total_bytes` = number of
/// [`LLAMA_INSTALL_STEPS`]), so [`DownloadProgress::fraction`] reads as step
/// completion (the archive download overwrites them with live byte counts
/// while it streams).
pub fn llama_step_progress() -> DownloadProgress {
    let progress = DownloadProgress::new();
    progress
        .total_bytes
        .store(LLAMA_INSTALL_STEPS.len() as u64, Ordering::Relaxed);
    progress
}

/// Live UI label for llama.cpp install step `index`,
/// e.g. `"llama.cpp engine (release lookup)"`.
pub fn llama_step_label(index: usize) -> String {
    format!("llama.cpp engine ({})", LLAMA_INSTALL_STEPS[index])
}

/// `Err` when the shared cancel flag was set between install steps, so the
/// download cancel button also aborts the llama.cpp install coarsely.
fn llama_step_cancelled(progress: &DownloadProgress) -> Result<(), String> {
    if progress.cancel.load(Ordering::Relaxed) {
        Err("llama.cpp install cancelled".to_owned())
    } else {
        Ok(())
    }
}

/// Pure decision helper behind the automatic llama.cpp engine install in
/// [`AiSupervisor::download_preset`]: the managed llama.cpp release install
/// runs only when `preset` bundles an `ArtifactKind::Llm` artifact AND no
/// llama engine binary was discovered yet (`llama_engine_found` comes from
/// [`discover_binaries`]). Unit-tested without network or binaries.
pub fn preset_needs_llama_install(preset: ModelPreset, llama_engine_found: bool) -> bool {
    !llama_engine_found
        && artifacts_for_preset(preset)
            .iter()
            .any(|artifact| artifact.kind == ArtifactKind::Llm)
}

/// One downloadable file of a GitHub release, as reported by the
/// `releases/latest` API response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    /// Asset file name, e.g. `llama-b9999-bin-ubuntu-vulkan-x64.tar.gz`.
    pub name: String,
    /// Direct download URL (`browser_download_url`).
    pub download_url: String,
}

/// Pure parser: extracts every `{ name, browser_download_url }` asset from
/// either a single GitHub release object OR a `releases?per_page=N` array
/// (in newest-first order so `select_llama_release_asset` skips metadata-only
/// releases like `v1.1.1`). Malformed entries are skipped.
pub fn parse_github_release_assets(release: &serde_json::Value) -> Vec<ReleaseAsset> {
    fn from_single(obj: &serde_json::Value) -> Vec<ReleaseAsset> {
        obj.get("assets")
            .and_then(|assets| assets.as_array())
            .map(|assets| {
                assets
                    .iter()
                    .filter_map(|asset| {
                        let name = asset.get("name")?.as_str()?.to_owned();
                        let download_url = asset.get("browser_download_url")?.as_str()?.to_owned();
                        Some(ReleaseAsset { name, download_url })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
    if let Some(list) = release.as_array() {
        list.iter().flat_map(from_single).collect()
    } else {
        from_single(release)
    }
}

/// Pure selection helper: picks the official llama.cpp Linux `.tar.gz`
/// release asset for `arch` (`std::env::consts::ARCH`), preferring the
/// Vulkan build (`bin-ubuntu-vulkan-x64` / `bin-ubuntu-vulkan-arm64`)
/// when `has_gpu` is true and falling back to the plain CPU build
/// (`bin-ubuntu-x64` / `bin-ubuntu-arm64`) on CPU-only machines or when a
/// GPU machine has no matching Vulkan asset.
pub fn select_llama_release_asset<'a>(
    assets: &'a [ReleaseAsset],
    has_gpu: bool,
    arch: &str,
) -> Option<&'a ReleaseAsset> {
    let arch_token = match arch {
        "aarch64" => "arm64",
        _ => "x64",
    };
    if has_gpu
        && let Some(asset) = assets.iter().find(|asset| {
            asset.name.ends_with(".tar.gz")
                && asset.name.contains("bin-ubuntu-vulkan-")
                && asset.name.contains(arch_token)
        })
    {
        return Some(asset);
    }
    assets.iter().find(|asset| {
        asset.name.ends_with(".tar.gz")
            && asset.name.contains("bin-ubuntu-")
            && asset.name.contains(arch_token)
            && !asset.name.contains("vulkan")
    })
}

/// Pure lookup: recursively finds a file named `name` inside an extracted
/// release tree (official archives nest everything under `llama_<build>/bin/`).
pub fn find_extracted_binary(extract_root: &Path, name: &str) -> Option<PathBuf> {
    let mut dirs = vec![extract_root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path
                .file_name()
                .map(|file_name| file_name == name)
                .unwrap_or(false)
            {
                return Some(path);
            }
        }
    }
    None
}

/// Pure predicate: does `file_name` name a shared library an engine binary
/// needs beside it? Covers the three platform layouts of the official
/// llama.cpp / whisper.cpp archives: Linux `lib*.so` and versioned
/// `lib*.so.0.0.0`, Windows `*.dll` in any casing (`ggml.dll`, `GGML.DLL`),
/// and macOS `*.dylib` plus versioned `lib*.dylib.1`.
pub fn is_shared_library_name(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    if name.ends_with(".so") || name.ends_with(".dll") || name.ends_with(".dylib") {
        return true;
    }
    // Versioned Unix library names end in a numeric release suffix:
    // `libggml-base.so.0.0.0`, `libggml-base.dylib.1`. Anything else after the
    // marker (`.so.exe`, `.so.txt`) is not a library and must stay behind.
    [".so.", ".dylib."]
        .iter()
        .filter_map(|marker| name.rsplit_once(*marker))
        .any(|(_, version)| {
            !version.is_empty() && version.chars().all(|ch| ch.is_ascii_digit() || ch == '.')
        })
}

/// Pure installer step (no network): finds every [`LLAMA_INSTALL_BINARIES`]
/// inside `extract_root`, copies it together with its sibling shared
/// libraries (`.so`, `.so.*`, `.dll`, `.dylib` — see
/// [`is_shared_library_name`]) into `bin_dir`, and marks the binaries
/// executable. Returns the installed `llama-server` path. Unit-tested
/// against a fake extracted tree in a temp directory.
pub fn install_llama_from_extract(extract_root: &Path, bin_dir: &Path) -> Result<PathBuf, String> {
    install_llama_from_extract_for_suffix(extract_root, bin_dir, std::env::consts::EXE_SUFFIX)
}

/// Same install step as [`install_llama_from_extract`], but with
/// `exe_suffix` injected instead of read from the environment: the
/// platform-suffixed name (`llama-server.exe` on Windows) is looked for
/// first, the bare name second, so the Linux, macOS and Windows extract
/// layouts are all unit-testable on any host.
pub fn install_llama_from_extract_for_suffix(
    extract_root: &Path,
    bin_dir: &Path,
    exe_suffix: &str,
) -> Result<PathBuf, String> {
    let mut installed: Option<PathBuf> = None;
    for name in LLAMA_INSTALL_BINARIES {
        let suffixed = with_exe_suffix(name, exe_suffix);
        let found = find_extracted_binary(extract_root, &suffixed)
            .or_else(|| find_extracted_binary(extract_root, name))
            .ok_or_else(|| format!("llama.cpp archive did not contain a {suffixed} binary"))?;
        let dest = bin_dir.join(found.file_name().unwrap_or(std::ffi::OsStr::new(name)));
        std::fs::copy(&found, &dest)
            .map_err(|err| format!("could not install {}: {err}", dest.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755))
                .map_err(|err| format!("could not make {} executable: {err}", dest.display()))?;
        }
        if let Some(parent) = found.parent()
            && let Ok(entries) = std::fs::read_dir(parent)
        {
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(file_name) = path.file_name().and_then(|file_name| file_name.to_str())
                else {
                    continue;
                };
                if file_name == suffixed || file_name == name || !is_shared_library_name(file_name)
                {
                    continue;
                }
                if path.is_file() {
                    std::fs::copy(&path, bin_dir.join(file_name))
                        .map_err(|err| format!("could not install {file_name}: {err}"))?;
                }
            }
        }
        installed = Some(dest);
    }
    installed.ok_or_else(|| "llama.cpp archive contained no installable binary".to_owned())
}

#[cfg(test)]
mod tests {
    use super::super::missing_build_tool_error;
    use super::super::temp_test_dir;
    use super::*;

    #[test]
    fn preset_needs_llama_install_covers_llm_presets_only() {
        // Every curated preset bundles an Llm artifact, so a missing
        // llama-server triggers the automatic build; a discovered engine
        // (or the artifact-free Custom preset) never does. Pure — no
        // binaries or network involved.
        for preset in [
            ModelPreset::Lite,
            ModelPreset::Balanced,
            ModelPreset::Quality,
        ] {
            assert!(preset_needs_llama_install(preset, false));
            assert!(!preset_needs_llama_install(preset, true));
        }
        assert!(!preset_needs_llama_install(ModelPreset::Custom, false));
    }

    #[test]
    fn llama_release_install_constants_are_exact() {
        assert_eq!(
            LLAMA_RELEASE_API_URL,
            "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=10"
        );
        assert_eq!(GITHUB_USER_AGENT, "essencia");
        assert_eq!(LLAMA_INSTALL_BINARIES, ["llama-server"]);
        let missing = missing_build_tool_error("git");
        assert!(missing.contains("git is not installed"));
    }

    fn release_fixture() -> serde_json::Value {
        serde_json::json!({
            "tag_name": "b9999",
            "assets": [
                { "name": "llama-b9999-bin-cuda-cu12.8-x64.tar.gz", "browser_download_url": "https://example.test/cuda-x64" },
                { "name": "llama-b9999-bin-ubuntu-x64.tar.gz", "browser_download_url": "https://example.test/cpu-x64" },
                { "name": "llama-b9999-bin-ubuntu-vulkan-x64.tar.gz", "browser_download_url": "https://example.test/vulkan-x64" },
                { "name": "llama-b9999-bin-ubuntu-arm64.tar.gz", "browser_download_url": "https://example.test/cpu-arm64" },
                { "name": "llama-b9999-bin-ubuntu-vulkan-arm64.tar.gz", "browser_download_url": "https://example.test/vulkan-arm64" },
                { "name": "llama-b9999.tar.gz", "browser_download_url": "https://example.test/source" },
                { "name": "asset-missing-url" },
            ]
        })
    }

    #[test]
    fn parse_github_release_assets_skips_malformed_entries() {
        let assets = parse_github_release_assets(&release_fixture());
        assert_eq!(assets.len(), 6);
        assert_eq!(assets[1].name, "llama-b9999-bin-ubuntu-x64.tar.gz");
        assert_eq!(assets[1].download_url, "https://example.test/cpu-x64");
        assert!(parse_github_release_assets(&serde_json::json!({})).is_empty());
        assert!(parse_github_release_assets(&serde_json::json!({ "assets": [] })).is_empty());
    }

    #[test]
    fn select_llama_release_asset_prefers_vulkan_on_gpu_with_cpu_fallback() {
        let assets = parse_github_release_assets(&release_fixture());
        // x86_64 + GPU: Vulkan build wins over plain CPU and CUDA builds.
        assert_eq!(
            select_llama_release_asset(&assets, true, "x86_64")
                .map(|asset| asset.download_url.as_str()),
            Some("https://example.test/vulkan-x64")
        );
        // x86_64 without GPU: plain Ubuntu CPU build (source archive and
        // CUDA assets are never selected).
        assert_eq!(
            select_llama_release_asset(&assets, false, "x86_64")
                .map(|asset| asset.download_url.as_str()),
            Some("https://example.test/cpu-x64")
        );
        // GPU machine whose release has no Vulkan asset: CPU fallback.
        let cpu_only: Vec<ReleaseAsset> = assets
            .iter()
            .filter(|asset| !asset.name.contains("vulkan"))
            .cloned()
            .collect();
        assert_eq!(
            select_llama_release_asset(&cpu_only, true, "x86_64")
                .map(|asset| asset.download_url.as_str()),
            Some("https://example.test/cpu-x64")
        );
        // aarch64 mirrors the x86_64 mapping with arm64 assets.
        assert_eq!(
            select_llama_release_asset(&assets, true, "aarch64")
                .map(|asset| asset.download_url.as_str()),
            Some("https://example.test/vulkan-arm64")
        );
        assert_eq!(
            select_llama_release_asset(&assets, false, "aarch64")
                .map(|asset| asset.download_url.as_str()),
            Some("https://example.test/cpu-arm64")
        );
        assert!(select_llama_release_asset(&[], true, "x86_64").is_none());
    }

    #[test]
    fn install_llama_from_extract_copies_binary_and_sibling_shared_libs() {
        // Fake extracted release tree — no network, no tar involved.
        let root = temp_test_dir("llama-extract");
        let bin_root = root.join("llama_b9999").join("bin");
        std::fs::create_dir_all(&bin_root).expect("create extracted bin dir");
        std::fs::write(bin_root.join("llama-server"), b"#!/bin/sh\n").expect("write fake binary");
        std::fs::write(bin_root.join("libggml.so"), b"lib").expect("write fake lib");
        std::fs::write(bin_root.join("libggml-base.so.0.0.0"), b"lib")
            .expect("write fake versioned lib");
        std::fs::write(bin_root.join("README.md"), b"doc").expect("write fake doc");
        let dest = root.join("bin-dir");
        std::fs::create_dir_all(&dest).expect("create dest dir");

        assert_eq!(
            find_extracted_binary(&root, "llama-server"),
            Some(bin_root.join("llama-server"))
        );
        assert!(find_extracted_binary(&root, "llama-bench").is_none());

        let installed =
            install_llama_from_extract(&root, &dest).expect("install from fake extract");
        assert_eq!(installed, dest.join("llama-server"));
        assert!(dest.join("llama-server").is_file());
        assert!(dest.join("libggml.so").is_file());
        assert!(dest.join("libggml-base.so.0.0.0").is_file());
        assert!(!dest.join("README.md").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = dest
                .join("llama-server")
                .metadata()
                .unwrap()
                .permissions()
                .mode();
            assert!(mode & 0o111 > 0, "llama-server must be executable");
        }

        // An extract tree without llama-server is an actionable error.
        let empty = root.join("empty");
        std::fs::create_dir_all(&empty).expect("create empty dir");
        let err =
            install_llama_from_extract(&empty, &dest).expect_err("empty extract tree must fail");
        assert!(err.contains("did not contain a llama-server"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn is_shared_library_name_covers_all_platform_layouts() {
        // Linux: plain and versioned `.so`.
        assert!(is_shared_library_name("libggml.so"));
        assert!(is_shared_library_name("libggml-base.so.0.0.0"));
        assert!(is_shared_library_name("libcudart.so.13"));
        // Windows: `.dll` in any casing.
        assert!(is_shared_library_name("ggml.dll"));
        assert!(is_shared_library_name("libggml-base.dll"));
        assert!(is_shared_library_name("GGML.CPU.DLL"));
        assert!(is_shared_library_name("libomp140.x86_64.dll"));
        // macOS: plain and versioned `.dylib`.
        assert!(is_shared_library_name("libggml.dylib"));
        assert!(is_shared_library_name("libggml-base.0.0.0.dylib"));
        assert!(is_shared_library_name("libggml-base.dylib.1"));
        // Not libraries: the binaries themselves and archive extras.
        assert!(!is_shared_library_name("llama-server"));
        assert!(!is_shared_library_name("llama-server.exe"));
        assert!(!is_shared_library_name("libggml.h"));
        assert!(!is_shared_library_name("README.md"));
        assert!(!is_shared_library_name("models"));
        // Non-numeric junk after a library marker is not a library either.
        assert!(!is_shared_library_name("libggml.so.exe"));
        assert!(!is_shared_library_name("libggml.so.txt"));
        assert!(!is_shared_library_name("libggml.dylib.bak"));
    }

    #[test]
    fn install_llama_from_extract_for_suffix_installs_windows_exe_and_dlls() {
        // Official `llama-bXXXX-bin-win-cpu-x64.zip` layout: everything flat
        // in `bin/`, binaries carry `.exe`, libraries `.dll`.
        let root = temp_test_dir("llama-extract-win");
        let bin_root = root.join("llama_b9999").join("bin");
        std::fs::create_dir_all(&bin_root).expect("create extracted bin dir");
        std::fs::write(bin_root.join("llama-server.exe"), b"pe").expect("write fake exe");
        std::fs::write(bin_root.join("ggml.dll"), b"lib").expect("write fake dll");
        std::fs::write(bin_root.join("libggml-base.dll"), b"lib").expect("write fake dll");
        std::fs::write(bin_root.join("llama-bench.exe"), b"pe").expect("write extra exe");
        std::fs::write(bin_root.join("README.md"), b"doc").expect("write fake doc");
        let dest = root.join("bin-dir");
        std::fs::create_dir_all(&dest).expect("create dest dir");

        assert_eq!(
            find_extracted_binary(&root, "llama-server.exe"),
            Some(bin_root.join("llama-server.exe"))
        );
        assert_eq!(find_extracted_binary(&root, "llama-server"), None);

        let installed = install_llama_from_extract_for_suffix(&root, &dest, ".exe")
            .expect("install from fake Windows extract");
        assert_eq!(installed, dest.join("llama-server.exe"));
        assert!(dest.join("llama-server.exe").is_file());
        assert!(dest.join("ggml.dll").is_file());
        assert!(dest.join("libggml-base.dll").is_file());
        // Only the installed engine binary and its libraries land in bin_dir.
        assert!(!dest.join("llama-bench.exe").exists());
        assert!(!dest.join("README.md").exists());
        // The bare Linux name is never installed from a Windows archive.
        assert!(!dest.join("llama-server").exists());

        // Missing `.exe` but bare binary present: still installs (Unix-style
        // tree read with a Windows suffix), and the library filter applies.
        let unix_tree = root.join("unix");
        let unix_bin = unix_tree.join("llama_b9999").join("bin");
        std::fs::create_dir_all(&unix_bin).expect("create unix-style bin dir");
        std::fs::write(unix_bin.join("llama-server"), b"elf").expect("write bare binary");
        std::fs::write(unix_bin.join("libggml.so.1"), b"lib").expect("write fake so");
        std::fs::write(unix_bin.join("libggml.so.exe"), b"lib").expect("write fake so exe");
        let unix_dest = root.join("unix-bin-dir");
        std::fs::create_dir_all(&unix_dest).expect("create unix dest dir");
        assert_eq!(
            install_llama_from_extract_for_suffix(&unix_tree, &unix_dest, ".exe"),
            Ok(unix_dest.join("llama-server"))
        );
        assert!(unix_dest.join("libggml.so.1").is_file());
        assert!(!unix_dest.join("libggml.so.exe").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn install_llama_from_extract_for_suffix_installs_macos_dylibs() {
        // macOS release archives nest `llama_<build>/bin/` with extension-less
        // binaries plus sibling `*.dylib` libraries.
        let root = temp_test_dir("llama-extract-mac");
        let bin_root = root.join("llama_b9999").join("bin");
        std::fs::create_dir_all(&bin_root).expect("create extracted bin dir");
        std::fs::write(bin_root.join("llama-server"), b"macho").expect("write fake binary");
        std::fs::write(bin_root.join("libggml.dylib"), b"lib").expect("write fake dylib");
        std::fs::write(bin_root.join("libggml-base.0.0.0.dylib"), b"lib")
            .expect("write fake versioned dylib");
        std::fs::write(bin_root.join("LICENSE"), b"doc").expect("write fake license");
        let dest = root.join("bin-dir");
        std::fs::create_dir_all(&dest).expect("create dest dir");

        let installed = install_llama_from_extract_for_suffix(&root, &dest, "")
            .expect("install from fake macOS extract");
        assert_eq!(installed, dest.join("llama-server"));
        assert!(dest.join("llama-server").is_file());
        assert!(dest.join("libggml.dylib").is_file());
        assert!(dest.join("libggml-base.0.0.0.dylib").is_file());
        assert!(!dest.join("LICENSE").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = dest
                .join("llama-server")
                .metadata()
                .unwrap()
                .permissions()
                .mode();
            assert!(mode & 0o111 > 0, "llama-server must be executable");
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn install_llama_from_extract_uses_exe_suffix_on_windows() {
        // Exercises the real `std::env::consts::EXE_SUFFIX` path.
        let root = temp_test_dir("llama-extract-host-suffix");
        let bin_root = root.join("llama_b9999").join("bin");
        std::fs::create_dir_all(&bin_root).expect("create extracted bin dir");
        std::fs::write(bin_root.join("llama-server.exe"), b"pe").expect("write fake exe");
        std::fs::write(bin_root.join("ggml.dll"), b"lib").expect("write fake dll");
        let dest = root.join("bin-dir");
        std::fs::create_dir_all(&dest).expect("create dest dir");

        let installed =
            install_llama_from_extract(&root, &dest).expect("install from fake Windows extract");
        assert_eq!(installed, dest.join("llama-server.exe"));
        assert!(dest.join("ggml.dll").is_file());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn llama_install_steps_report_as_step_progress() {
        assert_eq!(
            LLAMA_INSTALL_STEPS,
            ["release lookup", "download archive", "extract"]
        );
        assert_eq!(llama_step_label(0), "llama.cpp engine (release lookup)");
        assert_eq!(llama_step_label(1), "llama.cpp engine (download archive)");
        assert_eq!(llama_step_label(2), "llama.cpp engine (extract)");
        let progress = llama_step_progress();
        assert_eq!(progress.fraction(), 0.0);
        progress.downloaded_bytes.store(2, Ordering::Relaxed);
        assert!((progress.fraction() - 2.0 / 3.0).abs() < 1e-6);
        progress.downloaded_bytes.store(3, Ordering::Relaxed);
        assert!((progress.fraction() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn llama_install_cancel_flag_is_actionable() {
        let progress = llama_step_progress();
        assert!(llama_step_cancelled(&progress).is_ok());
        progress.cancel();
        assert_eq!(
            llama_step_cancelled(&progress),
            Err("llama.cpp install cancelled".to_owned())
        );
    }

    #[test]
    fn llama_extract_step_restores_step_progress_after_byte_counters() {
        // Mirror install_llama_binaries: the archive download overwrites the
        // counters with multi-GB byte counts; the extract step must reset the
        // total so the shared bar never drops from ~100% to ~0%.
        let supervisor = AiSupervisor::new();
        let progress = llama_step_progress();
        progress.total_bytes.store(4_000_000_000, Ordering::Relaxed);
        progress
            .downloaded_bytes
            .store(4_000_000_000, Ordering::Relaxed);
        assert!((progress.fraction() - 1.0).abs() < f32::EPSILON);

        progress
            .total_bytes
            .store(LLAMA_INSTALL_STEPS.len() as u64, Ordering::Relaxed);
        supervisor.report_llama_step(&progress, 2);
        assert!((progress.fraction() - 2.0 / 3.0).abs() < 1e-6);

        progress
            .downloaded_bytes
            .store(LLAMA_INSTALL_STEPS.len() as u64, Ordering::Relaxed);
        assert!((progress.fraction() - 1.0).abs() < f32::EPSILON);
    }
}
